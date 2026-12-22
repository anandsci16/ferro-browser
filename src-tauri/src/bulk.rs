//! "Download all" (like DownThemAll! for Firefox).
//!
//! * Collects every link, picture and media file on the page (and its frames), and on
//!   request also looks inside the linked pages one level down for their attachments.
//! * You tick what you want (type filters, wildcard / regex filter), choose a folder and a
//!   renaming mask (*name*, *ext*, *text*, *title*, *num*, *date*, *host*, *subdirs* …).
//! * A queue downloads several at once, with pause / resume (continues where it stopped),
//!   cancel and retry. Ferro downloads with your browser sign-in (cookies).

use crate::state::AppState;
use crate::util::{now_secs, percent_decode, sanitize_filename, short_id};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, Url};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DtaRequest {
    pub url: String,
    /// link text / picture description
    pub text: String,
    /// title of the page the link is on
    pub title: String,
    pub referer: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DtaOptions {
    pub folder: String,
    pub mask: String,
    /// "rename" | "skip" | "overwrite"
    pub conflict: String,
    pub concurrency: u32,
}

impl Default for DtaOptions {
    fn default() -> Self {
        Self {
            folder: String::new(),
            mask: "*name*.*ext*".into(),
            conflict: "rename".into(),
            concurrency: 4,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    Queued,
    Running,
    Paused,
    Done,
    Failed,
    Skipped,
    Cancelled,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobView {
    pub id: u64,
    pub url: String,
    pub name: String,
    pub path: String,
    pub state: JobState,
    pub got: u64,
    pub total: u64,
    pub speed: u64,
    pub error: String,
}

struct Job {
    view: JobView,
    req: DtaRequest,
    opts: DtaOptions,
    num: u32,
    stop: Arc<AtomicBool>,
}

pub struct Dta {
    jobs: Mutex<Vec<Job>>,
    next_id: AtomicU64,
    next_num: Mutex<u32>,
    concurrency: Mutex<u32>,
    dirty: AtomicBool,
    emitter: AtomicBool,
    client: reqwest::Client,
    /// tab label -> nonce of the link collection Ferro asked for
    pending: Mutex<HashMap<String, (String, Instant)>>,
    scan_gen: AtomicU64,
}

impl Default for Dta {
    fn default() -> Self {
        Self::new()
    }
}

impl Dta {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .danger_accept_invalid_certs(true) // intranet servers with their own certificates
            .build()
            .unwrap_or_default();
        Self {
            jobs: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(1),
            next_num: Mutex::new(1),
            concurrency: Mutex::new(4),
            dirty: AtomicBool::new(false),
            emitter: AtomicBool::new(false),
            client,
            pending: Mutex::new(HashMap::new()),
            scan_gen: AtomicU64::new(0),
        }
    }

    pub fn list(&self) -> Vec<JobView> {
        self.jobs.lock().iter().map(|j| j.view.clone()).collect()
    }

    fn update(&self, id: u64, f: impl FnOnce(&mut Job)) {
        if let Some(j) = self.jobs.lock().iter_mut().find(|j| j.view.id == id) {
            f(j);
        }
        self.dirty.store(true, Ordering::SeqCst);
    }
}

fn dta(app: &AppHandle) -> tauri::State<'_, AppState> {
    app.state::<AppState>()
}

// ------------------------------------------------------------------ collecting links

/// Ask the page in this tab for its links; it answers through `page_links`.
pub fn request_links(app: &AppHandle, label: &str) -> Result<(), String> {
    let wv = app.get_webview(label).ok_or("no tab")?;
    let nonce = short_id();
    dta(app)
        .dta
        .pending
        .lock()
        .insert(label.to_string(), (nonce.clone(), Instant::now()));
    wv.eval(format!(
        "window.__ferroDtaCollect ? window.__ferroDtaCollect({}) : 0",
        serde_json::to_string(&nonce).unwrap_or_default()
    ))
    .map_err(|e| e.to_string())
}

/// The page's answer (only accepted when Ferro asked this tab for it).
pub fn page_links(app: &AppHandle, label: &str, page_url: &str, nonce: &str, page: Value) {
    let ok = {
        let st = dta(app);
        let mut p = st.dta.pending.lock();
        let valid = matches!(p.get(label), Some((n, at)) if n == nonce && at.elapsed() < Duration::from_secs(120));
        if valid {
            p.remove(label);
        }
        valid
    };
    if !ok {
        return;
    }
    let _ = app.emit_to(
        crate::browser::UI_LABEL,
        "dta-links",
        json!({ "url": page_url, "title": page["title"], "links": page["links"] }),
    );
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundLink {
    pub url: String,
    pub text: String,
    pub kind: String,
}

/// Links, pictures and media in an HTML page (for looking inside linked pages).
pub fn extract_links(html: &str, base: &Url) -> Vec<FoundLink> {
    use scraper::{Html, Selector};
    let doc = Html::parse_document(html);
    let mut out: Vec<FoundLink> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut push = |raw: &str, text: String, kind: &str| {
        let raw = raw.trim();
        if raw.is_empty()
            || raw.starts_with('#')
            || raw.to_ascii_lowercase().starts_with("javascript:")
            || raw.to_ascii_lowercase().starts_with("mailto:")
        {
            return;
        }
        let Ok(mut u) = base.join(raw) else {
            return;
        };
        if !matches!(u.scheme(), "http" | "https") {
            return;
        }
        u.set_fragment(None);
        let s = u.to_string();
        if seen.insert(s.clone()) {
            out.push(FoundLink {
                url: s,
                text: crate::util::truncate_chars(&crate::util::collapse_ws(&text), 200),
                kind: kind.into(),
            });
        }
    };
    let sel = |s: &str| Selector::parse(s).ok();
    if let Some(s) = sel("a[href], area[href]") {
        for e in doc.select(&s) {
            let mut text: String = e.text().collect();
            if text.trim().is_empty() {
                text = e.value().attr("title").unwrap_or("").to_string();
            }
            push(e.value().attr("href").unwrap_or(""), text, "link");
        }
    }
    if let Some(s) = sel("img[src]") {
        for e in doc.select(&s) {
            let text = e.value().attr("alt").unwrap_or("").to_string();
            push(e.value().attr("src").unwrap_or(""), text, "image");
        }
    }
    if let Some(s) = sel("video[src], audio[src], source[src], embed[src]") {
        for e in doc.select(&s) {
            push(e.value().attr("src").unwrap_or(""), String::new(), "media");
        }
    }
    if let Some(s) = sel("object[data]") {
        for e in doc.select(&s) {
            push(e.value().attr("data").unwrap_or(""), String::new(), "media");
        }
    }
    if let Some(s) = sel("iframe[src], frame[src]") {
        for e in doc.select(&s) {
            push(
                e.value().attr("src").unwrap_or(""),
                "(frame)".into(),
                "link",
            );
        }
    }
    out
}

/// Look inside each of these pages (one level down) for their links and attachments.
/// Results arrive as "dta-more-links" events, progress as "dta-scan".
pub async fn scan_pages(app: AppHandle, pages: Vec<String>, referer: String) {
    let st = dta(&app);
    let gen = st.dta.scan_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let total = pages.len();
    let done = Arc::new(AtomicU64::new(0));
    let sem = Arc::new(tokio::sync::Semaphore::new(4));
    let mut tasks = Vec::new();
    for page in pages.into_iter().take(500) {
        let app = app.clone();
        let sem = sem.clone();
        let done = done.clone();
        let referer = referer.clone();
        tasks.push(tauri::async_runtime::spawn(async move {
            let Ok(_permit) = sem.acquire().await else {
                return;
            };
            let st = app.state::<AppState>();
            if st.dta.scan_gen.load(Ordering::SeqCst) != gen {
                return; // a newer scan started
            }
            let client = st.dta.client.clone();
            let links = fetch_page_links(&app, &client, &page, &referer).await;
            let n = done.fetch_add(1, Ordering::SeqCst) + 1;
            let _ = app.emit_to(
                crate::browser::UI_LABEL,
                "dta-more-links",
                json!({ "foundOn": page, "links": links.unwrap_or_default(), "done": n, "total": total }),
            );
        }));
    }
    for t in tasks {
        let _ = t.await;
    }
    let _ = app.emit_to(
        crate::browser::UI_LABEL,
        "dta-scan",
        json!({ "done": total, "total": total, "finished": true }),
    );
}

pub fn cancel_scan(app: &AppHandle) {
    dta(app).dta.scan_gen.fetch_add(1, Ordering::SeqCst);
}

async fn fetch_page_links(
    app: &AppHandle,
    client: &reqwest::Client,
    page: &str,
    referer: &str,
) -> Option<Vec<FoundLink>> {
    let base = Url::parse(page).ok()?;
    let resp = crate::webcookies::get(app, client, page, Some(referer))
        .await
        .timeout(Duration::from_secs(40))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let ctype = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !ctype.contains("html") {
        return None; // a file, not a page
    }
    if resp.content_length().unwrap_or(0) > 12 * 1024 * 1024 {
        return None;
    }
    let final_url = resp.url().clone();
    let body = resp.text().await.ok()?;
    let _ = base;
    Some(extract_links(&body, &final_url))
}

// ------------------------------------------------------------------ the download queue

pub fn add_jobs(app: &AppHandle, items: Vec<DtaRequest>, mut opts: DtaOptions) -> usize {
    let st = dta(app);
    if opts.folder.trim().is_empty() {
        opts.folder = st.dirs.downloads.to_string_lossy().to_string();
    }
    if opts.mask.trim().is_empty() {
        opts.mask = "*name*.*ext*".into();
    }
    opts.concurrency = opts.concurrency.clamp(1, 10);
    *st.dta.concurrency.lock() = opts.concurrency;
    let mut added = 0;
    {
        let mut jobs = st.dta.jobs.lock();
        let mut num = st.dta.next_num.lock();
        for req in items.into_iter().take(5000) {
            if !req.url.starts_with("http://") && !req.url.starts_with("https://") {
                continue;
            }
            // the same file into the same folder only once
            if jobs.iter().any(|j| {
                j.req.url == req.url
                    && j.opts.folder == opts.folder
                    && matches!(j.view.state, JobState::Queued | JobState::Running)
            }) {
                continue;
            }
            let id = st.dta.next_id.fetch_add(1, Ordering::SeqCst);
            let name = Url::parse(&req.url)
                .map(|u| crate::util::file_name_from_url(&u))
                .unwrap_or_default();
            jobs.push(Job {
                view: JobView {
                    id,
                    url: req.url.clone(),
                    name,
                    path: String::new(),
                    state: JobState::Queued,
                    got: 0,
                    total: 0,
                    speed: 0,
                    error: String::new(),
                },
                req,
                opts: opts.clone(),
                num: *num,
                stop: Arc::new(AtomicBool::new(false)),
            });
            *num += 1;
            added += 1;
        }
    }
    st.dta.dirty.store(true, Ordering::SeqCst);
    start_emitter(app);
    pump(app);
    added
}

/// Start queued downloads while fewer than the chosen number are running.
fn pump(app: &AppHandle) {
    let st = dta(app);
    let max = *st.dta.concurrency.lock() as usize;
    let to_start: Vec<u64> = {
        let mut jobs = st.dta.jobs.lock();
        let running = jobs
            .iter()
            .filter(|j| j.view.state == JobState::Running)
            .count();
        let mut ids = Vec::new();
        for j in jobs.iter_mut() {
            if running + ids.len() >= max {
                break;
            }
            if j.view.state == JobState::Queued {
                j.view.state = JobState::Running;
                j.view.error.clear();
                j.stop.store(false, Ordering::SeqCst);
                ids.push(j.view.id);
            }
        }
        ids
    };
    st.dta.dirty.store(true, Ordering::SeqCst);
    for id in to_start {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let result = run_job(&app, id).await;
            let st = app.state::<AppState>();
            st.dta.update(id, |j| {
                if j.view.state != JobState::Running {
                    return; // paused / cancelled meanwhile
                }
                match &result {
                    Ok(Outcome::Done) => j.view.state = JobState::Done,
                    Ok(Outcome::Skipped) => {
                        j.view.state = JobState::Skipped;
                        j.view.error = "A file with this name already exists".into();
                    }
                    Err(e) => {
                        j.view.state = JobState::Failed;
                        j.view.error = e.clone();
                    }
                }
                j.view.speed = 0;
            });
            pump(&app);
        });
    }
}

fn start_emitter(app: &AppHandle) {
    let st = dta(app);
    if st.dta.emitter.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::Builder::new()
        .name("ferro-dta-progress".into())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_millis(400));
            let st = app.state::<AppState>();
            if st.dta.dirty.swap(false, Ordering::SeqCst) {
                let _ = app.emit_to(crate::browser::UI_LABEL, "dta-progress", st.dta.list());
            }
        })
        .ok();
}

/// pause | resume | cancel | retry | remove (ids empty = all that apply)
pub fn control(app: &AppHandle, action: &str, ids: &[u64]) {
    let st = dta(app);
    {
        let mut jobs = st.dta.jobs.lock();
        let pick = |j: &Job| ids.is_empty() || ids.contains(&j.view.id);
        match action {
            "pause" => {
                for j in jobs.iter_mut().filter(|j| pick(j)) {
                    if matches!(j.view.state, JobState::Queued | JobState::Running) {
                        j.stop.store(true, Ordering::SeqCst);
                        j.view.state = JobState::Paused;
                        j.view.speed = 0;
                    }
                }
            }
            "resume" | "retry" => {
                for j in jobs.iter_mut().filter(|j| pick(j)) {
                    let again = match action {
                        "resume" => j.view.state == JobState::Paused,
                        _ => matches!(
                            j.view.state,
                            JobState::Failed | JobState::Cancelled | JobState::Paused
                        ),
                    };
                    if again {
                        j.view.state = JobState::Queued;
                        j.view.error.clear();
                    }
                }
            }
            "cancel" => {
                for j in jobs.iter_mut().filter(|j| pick(j)) {
                    if matches!(
                        j.view.state,
                        JobState::Queued | JobState::Running | JobState::Paused
                    ) {
                        j.stop.store(true, Ordering::SeqCst);
                        j.view.state = JobState::Cancelled;
                        j.view.speed = 0;
                        if !j.view.path.is_empty() {
                            let _ = std::fs::remove_file(part_path(Path::new(&j.view.path)));
                        }
                    }
                }
            }
            "remove" => jobs.retain(|j| {
                !(pick(j)
                    && matches!(
                        j.view.state,
                        JobState::Done | JobState::Skipped | JobState::Cancelled | JobState::Failed
                    ))
            }),
            _ => {}
        }
    }
    st.dta.dirty.store(true, Ordering::SeqCst);
    pump(app);
}

fn part_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_os_string();
    s.push(".part");
    PathBuf::from(s)
}

enum Outcome {
    Done,
    Skipped,
}

const FILE_EXTS: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "xlsm", "ppt", "pptx", "csv", "txt", "rtf", "odt", "ods",
    "zip", "rar", "7z", "gz", "jpg", "jpeg", "png", "gif", "bmp", "tif", "tiff", "mp4", "mp3",
    "msg", "eml", "dwg", "xml",
];

async fn run_job(app: &AppHandle, id: u64) -> Result<Outcome, String> {
    let st = dta(app);
    let (req, opts, num, stop, known_path) = {
        let jobs = st.dta.jobs.lock();
        let j = jobs.iter().find(|j| j.view.id == id).ok_or("job gone")?;
        (
            j.req.clone(),
            j.opts.clone(),
            j.num,
            j.stop.clone(),
            Some(j.view.path.clone()).filter(|p| !p.is_empty()),
        )
    };
    let client = st.dta.client.clone();
    // continue a paused / broken download where it stopped
    let resume_from = known_path
        .as_ref()
        .and_then(|p| std::fs::metadata(part_path(Path::new(p))).ok())
        .map(|m| m.len())
        .unwrap_or(0);
    let mut rb = crate::webcookies::get(app, &client, &req.url, Some(&req.referer)).await;
    if resume_from > 0 {
        rb = rb.header(reqwest::header::RANGE, format!("bytes={resume_from}-"));
    }
    let mut resp = rb.send().await.map_err(|e| short_err(&e))?;
    let status = resp.status();
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err(format!(
            "Not allowed (HTTP {}). Sign in on the page first.",
            status.as_u16()
        ));
    }
    if status.as_u16() == 404 {
        return Err("Not found on the server (404)".into());
    }
    if status.as_u16() == 416 && known_path.is_some() {
        // the part file is already complete
        let p = PathBuf::from(known_path.unwrap_or_default());
        std::fs::rename(part_path(&p), &p).map_err(|e| e.to_string())?;
        return Ok(Outcome::Done);
    }
    if !status.is_success() {
        return Err(format!("Server answered HTTP {}", status.as_u16()));
    }
    let headers = resp.headers().clone();
    let header = |n: reqwest::header::HeaderName| {
        headers
            .get(n)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string()
    };
    let ctype = header(reqwest::header::CONTENT_TYPE).to_ascii_lowercase();
    let final_url = resp.url().clone();
    let url_ext = crate::util::ext_of(&crate::util::file_name_from_url(&final_url));
    if ctype.contains("text/html") && FILE_EXTS.contains(&url_ext.as_str()) {
        return Err("Got a web page instead of the file. Are you still signed in?".into());
    }
    let partial = status.as_u16() == 206 && resume_from > 0;

    // decide the file name and folder
    let path = match known_path {
        Some(p) => PathBuf::from(p),
        None => {
            let (stem, ext) = name_parts(
                &final_url,
                &header(reqwest::header::CONTENT_DISPOSITION),
                &ctype,
            );
            let rel = apply_mask(&opts.mask, &stem, &ext, &req, num, &final_url);
            let mut path = PathBuf::from(&opts.folder).join(rel);
            if path.exists() {
                match opts.conflict.as_str() {
                    "skip" => return Ok(Outcome::Skipped),
                    "overwrite" => {}
                    _ => path = unique_path(&path),
                }
            }
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("Folder: {e}"))?;
            }
            let shown = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let ps = path.to_string_lossy().to_string();
            st.dta.update(id, |j| {
                j.view.name = shown;
                j.view.path = ps;
            });
            path
        }
    };
    let total = resp
        .content_length()
        .map(|l| l + if partial { resume_from } else { 0 });
    let part = part_path(&path);
    let mut file = if partial {
        std::fs::OpenOptions::new()
            .append(true)
            .open(&part)
            .map_err(|e| e.to_string())?
    } else {
        std::fs::File::create(&part).map_err(|e| format!("Can't write the file: {e}"))?
    };
    let mut got = if partial { resume_from } else { 0 };
    st.dta.update(id, |j| {
        j.view.got = got;
        j.view.total = total.unwrap_or(0);
    });
    let mut window_start = Instant::now();
    let mut window_bytes = 0u64;
    loop {
        if stop.load(Ordering::SeqCst) {
            return Err("stopped".into()); // state already set to paused / cancelled
        }
        let chunk = tokio::time::timeout(Duration::from_secs(90), resp.chunk())
            .await
            .map_err(|_| {
                "The server stopped sending (timeout). Press Retry to continue.".to_string()
            })?
            .map_err(|e| short_err(&e))?;
        let Some(chunk) = chunk else {
            break;
        };
        file.write_all(&chunk)
            .map_err(|e| format!("Can't write the file: {e}"))?;
        got += chunk.len() as u64;
        window_bytes += chunk.len() as u64;
        let el = window_start.elapsed();
        if el >= Duration::from_millis(700) {
            let speed = (window_bytes as f64 / el.as_secs_f64()) as u64;
            window_start = Instant::now();
            window_bytes = 0;
            st.dta.update(id, |j| {
                j.view.got = got;
                j.view.speed = speed;
            });
        }
    }
    drop(file);
    if let Some(t) = total {
        if got < t {
            return Err(format!(
                "Only {got} of {t} bytes arrived. Press Retry to continue."
            ));
        }
    }
    if path.exists() {
        let _ = std::fs::remove_file(&path); // "overwrite"
    }
    std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
    st.dta.update(id, |j| {
        j.view.got = got;
        j.view.total = total.unwrap_or(got);
    });
    Ok(Outcome::Done)
}

fn short_err(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "Timed out".into()
    } else if e.is_connect() {
        "Can't connect to the server".into()
    } else {
        let s = e.to_string();
        crate::util::truncate_chars(&s, 160)
    }
}

/// (name without extension, extension) from the server's file name or the URL.
pub fn name_parts(url: &Url, disposition: &str, ctype: &str) -> (String, String) {
    let mut name = disposition_name(disposition).unwrap_or_default();
    if name.is_empty() {
        name = crate::util::file_name_from_url(url);
        if url.path().ends_with('/') || name == url.host_str().unwrap_or("") {
            name = "index".into();
        }
    }
    let name = sanitize_filename(&name);
    let (mut stem, mut ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() && e.len() <= 8 && !e.contains(' ') => {
            (s.to_string(), e.to_string())
        }
        _ => (name.clone(), String::new()),
    };
    let guessed = ext_for_type(ctype);
    // "attachment.jsp?id=5" sent as PDF -> .pdf
    let dynamic = matches!(
        ext.to_ascii_lowercase().as_str(),
        "jsp" | "asp" | "aspx" | "php" | "cgi" | "do" | "action" | "ashx"
    );
    if (ext.is_empty() || dynamic) && !guessed.is_empty() {
        if dynamic {
            stem = format!("{stem}_{}", short_query(url));
        }
        ext = guessed.to_string();
    }
    if stem.is_empty() {
        stem = "download".into();
    }
    (stem, ext)
}

fn short_query(url: &Url) -> String {
    let q = url.query().unwrap_or("");
    let v: String = q
        .split('&')
        .filter_map(|kv| kv.split_once('=').map(|(_, v)| v))
        .collect::<Vec<_>>()
        .join("_");
    let v = sanitize_filename(&percent_decode(&v));
    crate::util::truncate_chars(if v == "download" { "file" } else { &v }, 40)
}

fn ext_for_type(ctype: &str) -> &'static str {
    let t = ctype.split(';').next().unwrap_or("").trim();
    match t {
        "application/pdf" => "pdf",
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        "image/tiff" => "tif",
        "text/html" => "htm",
        "text/plain" => "txt",
        "text/csv" => "csv",
        "application/zip" | "application/x-zip-compressed" => "zip",
        "application/msword" => "doc",
        "application/vnd.ms-excel" => "xls",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => "docx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => "xlsx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => "pptx",
        "application/vnd.ms-powerpoint" => "ppt",
        "application/vnd.ms-outlook" => "msg",
        "message/rfc822" => "eml",
        "application/xml" | "text/xml" => "xml",
        "video/mp4" => "mp4",
        "audio/mpeg" => "mp3",
        _ => "",
    }
}

/// filename*=UTF-8''… or filename="…" from a Content-Disposition header.
pub fn disposition_name(h: &str) -> Option<String> {
    let mut plain = None;
    for part in h.split(';') {
        let part = part.trim();
        let lower = part.to_ascii_lowercase();
        if let Some(v) = lower.strip_prefix("filename*=").map(|_| &part[10..]) {
            let v = v.trim().trim_matches('"');
            let v = v.split_once("''").map(|(_, rest)| rest).unwrap_or(v);
            let n = percent_decode(v);
            if !n.trim().is_empty() {
                return Some(n);
            }
        } else if lower.starts_with("filename=") {
            let v = part[9..].trim().trim_matches('"').to_string();
            if !v.trim().is_empty() {
                plain = Some(v);
            }
        }
    }
    plain
}

/// DownThemAll-style renaming mask -> relative path ("\" or "/" make sub-folders).
pub fn apply_mask(
    mask: &str,
    stem: &str,
    ext: &str,
    req: &DtaRequest,
    num: u32,
    url: &Url,
) -> PathBuf {
    let (y, m, d) = ymd(now_secs().max(0) as u64);
    let dirs: Vec<String> = url
        .path_segments()
        .map(|s| {
            let v: Vec<&str> = s.collect();
            v[..v.len().saturating_sub(1)]
                .iter()
                .filter(|x| !x.is_empty())
                .map(|x| sanitize_filename(&percent_decode(x)))
                .collect()
        })
        .unwrap_or_default();
    let text = crate::util::truncate_chars(&crate::util::collapse_ws(&req.text), 80);
    let title = crate::util::truncate_chars(&crate::util::collapse_ws(&req.title), 80);
    let filled = mask
        .replace("*name*", stem)
        .replace("*ext*", ext)
        .replace("*text*", if text.is_empty() { stem } else { &text })
        .replace("*title*", if title.is_empty() { "page" } else { &title })
        .replace("*num*", &format!("{num:03}"))
        .replace("*date*", &format!("{y:04}-{m:02}-{d:02}"))
        .replace("*host*", url.host_str().unwrap_or("host"))
        .replace("*subdirs*", &dirs.join("\\"))
        .replace("*flatsubdirs*", &dirs.join("-"));
    let mut out = PathBuf::new();
    let parts: Vec<&str> = filled
        .split(['\\', '/'])
        .filter(|p| !p.trim().is_empty())
        .collect();
    for (i, p) in parts.iter().enumerate() {
        let mut clean = sanitize_filename(p);
        if i + 1 == parts.len() {
            clean = clean.trim_end_matches('.').to_string();
        }
        if clean != "." && clean != ".." && !clean.is_empty() {
            out.push(clean);
        }
    }
    if out.as_os_str().is_empty() {
        out.push(if ext.is_empty() {
            stem.to_string()
        } else {
            format!("{stem}.{ext}")
        });
    }
    out
}

fn unique_path(p: &Path) -> PathBuf {
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let ext = p
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
    for n in 2..10_000 {
        let c = dir.join(format!("{stem} ({n}){ext}"));
        if !c.exists() && !part_path(&c).exists() {
            return c;
        }
    }
    p.to_path_buf()
}

/// (year, month, day) in UTC for a Unix time.
pub fn ymd(secs: u64) -> (i64, u32, u32) {
    let days = (secs / 86_400) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Native "choose folder" dialog.
pub fn pick_folder(app: &AppHandle, start: Option<String>) -> Option<String> {
    #[cfg(windows)]
    {
        let mut dlg = rfd::FileDialog::new();
        if let Some(s) = start.filter(|s| Path::new(s).is_dir()) {
            dlg = dlg.set_directory(s);
        }
        if let Some(w) = app.get_window(crate::browser::MAIN_WINDOW) {
            dlg = dlg.set_parent(&w);
        }
        dlg.pick_folder().map(|p| p.to_string_lossy().to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = (app, start);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        let u = Url::parse("http://vma/vma/attach.jsp?id=55&x=2").unwrap();
        let (s, e) = name_parts(&u, "", "application/pdf");
        assert_eq!(e, "pdf");
        assert!(s.starts_with("attach_55"));
        let (s, e) = name_parts(&u, "attachment; filename=\"Boiler report.pdf\"", "");
        assert_eq!((s.as_str(), e.as_str()), ("Boiler report", "pdf"));
        let (s, _) = name_parts(&u, "attachment; filename*=UTF-8''M%C3%BCller.xlsx", "");
        assert_eq!(s, "Müller");
        let req = DtaRequest {
            text: "Main engine".into(),
            title: "ISM".into(),
            ..Default::default()
        };
        let p = apply_mask("*title*\\*num* *text*.*ext*", "x", "pdf", &req, 7, &u);
        assert_eq!(p, PathBuf::from("ISM").join("007 Main engine.pdf"));
        assert_eq!(ymd(0), (1970, 1, 1));
        assert_eq!(ymd(1_766_400_000), (2025, 12, 22));
    }
}
