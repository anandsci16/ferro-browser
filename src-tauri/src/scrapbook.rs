//! ScrapBook (like ScrapBook X for Firefox): keep pages for good, offline.
//!
//! * Capture the whole page or only the selected part, with its pictures and styles saved
//!   next to it (scripts removed), and optionally the pages it links to (1–3 levels deep,
//!   same site), with the links between them working offline.
//! * Folders, notes, search through everything saved (titles, notes and page text).
//! * Captured pages open in a tab with a small toolbar: highlighter, sticky notes, remove
//!   parts of the page, save.
//!
//! Everything lives in data\scrapbook (in FerroData when portable): one folder per item.

use crate::state::AppState;
use crate::util::{now_secs, short_id};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, Url, WebviewUrl};
use tokio::sync::oneshot;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScrapItem {
    pub id: String,
    /// "folder" | "page" | "note"
    pub kind: String,
    pub title: String,
    pub url: String,
    /// id of the folder it is in ("" = top level)
    pub parent: String,
    pub created: i64,
    pub notes: String,
    pub pages: u32,
    pub size: u64,
    pub icon: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CaptureOptions {
    pub folder: String,
    pub selection: bool,
    pub depth: u32,
    pub same_site: bool,
    pub max_pages: u32,
    pub title: String,
}

pub struct ScrapBook {
    pub dir: PathBuf,
    items: RwLock<Vec<ScrapItem>>,
    /// guards "save my highlights" requests from captured pages
    pub token: String,
    pending: Mutex<HashMap<String, (String, oneshot::Sender<Value>)>>,
    loaded: Mutex<HashMap<String, oneshot::Sender<()>>>,
    texts: Mutex<HashMap<String, String>>,
}

impl ScrapBook {
    pub fn open(data_dir: &Path) -> Self {
        let dir = data_dir.join("scrapbook");
        let _ = std::fs::create_dir_all(&dir);
        let items: Vec<ScrapItem> = crate::settings::load_json(&dir.join("scrapbook.json"));
        Self {
            dir,
            items: RwLock::new(items),
            token: short_id() + &short_id(),
            pending: Mutex::new(HashMap::new()),
            loaded: Mutex::new(HashMap::new()),
            texts: Mutex::new(HashMap::new()),
        }
    }

    pub fn list(&self) -> Vec<ScrapItem> {
        self.items.read().clone()
    }

    fn save(&self) {
        let items = self.items.read().clone();
        let _ = crate::settings::save_json(&self.dir.join("scrapbook.json"), &items);
    }

    pub fn item_dir(&self, id: &str) -> Option<PathBuf> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        Some(self.dir.join(id))
    }

    pub fn new_folder(&self, title: &str, parent: &str) -> ScrapItem {
        let it = ScrapItem {
            id: short_id(),
            kind: "folder".into(),
            title: if title.trim().is_empty() {
                "New folder".into()
            } else {
                title.trim().to_string()
            },
            parent: parent.to_string(),
            created: now_secs(),
            ..Default::default()
        };
        self.items.write().push(it.clone());
        self.save();
        it
    }

    pub fn new_note(&self, title: &str, parent: &str, notes: &str) -> ScrapItem {
        let it = ScrapItem {
            id: short_id(),
            kind: "note".into(),
            title: if title.trim().is_empty() {
                "Note".into()
            } else {
                title.trim().to_string()
            },
            parent: parent.to_string(),
            notes: notes.to_string(),
            created: now_secs(),
            ..Default::default()
        };
        self.items.write().push(it.clone());
        self.save();
        it
    }

    fn descendants(items: &[ScrapItem], id: &str) -> HashSet<String> {
        let mut out = HashSet::new();
        let mut stack = vec![id.to_string()];
        while let Some(cur) = stack.pop() {
            for it in items.iter().filter(|i| i.parent == cur) {
                if out.insert(it.id.clone()) {
                    stack.push(it.id.clone());
                }
            }
        }
        out
    }

    pub fn update(
        &self,
        id: &str,
        title: Option<String>,
        notes: Option<String>,
        parent: Option<String>,
    ) -> Result<(), String> {
        let mut items = self.items.write();
        if let Some(p) = &parent {
            if p == id || Self::descendants(&items, id).contains(p) {
                return Err("A folder can't go inside itself.".into());
            }
            if !p.is_empty() && !items.iter().any(|i| i.id == *p && i.kind == "folder") {
                return Err("That folder doesn't exist.".into());
            }
        }
        let it = items.iter_mut().find(|i| i.id == id).ok_or("not found")?;
        if let Some(t) = title {
            if !t.trim().is_empty() {
                it.title = t.trim().to_string();
            }
        }
        if let Some(n) = notes {
            it.notes = n;
        }
        if let Some(p) = parent {
            it.parent = p;
        }
        drop(items);
        self.save();
        Ok(())
    }

    /// Delete an item (a folder with everything in it).
    pub fn delete(&self, id: &str) {
        let gone: Vec<String> = {
            let items = self.items.read();
            let mut ids: Vec<String> = Self::descendants(&items, id).into_iter().collect();
            ids.push(id.to_string());
            ids
        };
        for g in &gone {
            if let Some(d) = self.item_dir(g) {
                let _ = std::fs::remove_dir_all(d);
            }
            self.texts.lock().remove(g);
        }
        self.items.write().retain(|i| !gone.contains(&i.id));
        self.save();
    }

    /// Items whose title, address, notes or saved text contain every word of the query.
    pub fn search(&self, query: &str) -> Vec<Value> {
        let words: Vec<String> = query
            .to_lowercase()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        if words.is_empty() {
            return vec![];
        }
        let items = self.list();
        let mut out = Vec::new();
        for it in items.iter().filter(|i| i.kind != "folder") {
            let text = self.text_of(&it.id);
            let head = format!("{} {} {}", it.title, it.url, it.notes).to_lowercase();
            if words.iter().all(|w| head.contains(w) || text.contains(w)) {
                // a little text around the first word found in the page
                let snippet = text
                    .find(&words[0])
                    .map(|pos| {
                        let start = text[..pos]
                            .char_indices()
                            .rev()
                            .nth(60)
                            .map(|(i, _)| i)
                            .unwrap_or(0);
                        let s: String = text[start..].chars().take(180).collect();
                        s
                    })
                    .unwrap_or_default();
                out.push(json!({ "id": it.id, "snippet": snippet }));
            }
            if out.len() >= 300 {
                break;
            }
        }
        out
    }

    fn text_of(&self, id: &str) -> String {
        if let Some(t) = self.texts.lock().get(id) {
            return t.clone();
        }
        let t = self
            .item_dir(id)
            .and_then(|d| std::fs::read_to_string(d.join("text.txt")).ok())
            .unwrap_or_default()
            .to_lowercase();
        self.texts.lock().insert(id.to_string(), t.clone());
        t
    }
}

fn sb(app: &AppHandle) -> tauri::State<'_, AppState> {
    app.state::<AppState>()
}

// ------------------------------------------------------------------ talking to the page

/// Ask the page in this webview to serialise itself; waits for its answer.
async fn capture_from(
    app: &AppHandle,
    label: &str,
    selection: bool,
    wait: Duration,
) -> Result<Value, String> {
    let wv = app.get_webview(label).ok_or("The tab is gone.")?;
    let nonce = short_id();
    let (tx, rx) = oneshot::channel();
    sb(app)
        .scrap
        .pending
        .lock()
        .insert(nonce.clone(), (label.to_string(), tx));
    wv.eval(format!(
        "window.__ferroScrapCapture ? window.__ferroScrapCapture({}, {}) : 0",
        serde_json::to_string(&nonce).unwrap_or_default(),
        selection
    ))
    .map_err(|e| e.to_string())?;
    let res = tokio::time::timeout(wait, rx).await;
    sb(app).scrap.pending.lock().remove(&nonce);
    match res {
        Ok(Ok(v)) => Ok(v),
        _ => Err("The page did not answer. Wait until it has loaded and try again.".into()),
    }
}

/// The page's answer (only accepted for a capture Ferro asked this webview for).
pub fn page_data(app: &AppHandle, label: &str, nonce: &str, page: Value) {
    let tx = {
        let st = sb(app);
        let mut p = st.scrap.pending.lock();
        let valid = matches!(p.get(nonce), Some((l, _)) if l == label);
        let tx = if valid {
            p.remove(nonce).map(|(_, tx)| tx)
        } else {
            None
        };
        tx
    };
    if let Some(tx) = tx {
        let _ = tx.send(page);
    }
}

/// browser.rs calls this when a hidden capture webview ("tab-s…") finished loading.
pub fn page_loaded(app: &AppHandle, label: &str) {
    if let Some(tx) = sb(app).scrap.loaded.lock().remove(label) {
        let _ = tx.send(());
    }
}

// ------------------------------------------------------------------ capturing

fn progress(app: &AppHandle, id: &str, done: usize, total: usize, current: &str) {
    let _ = app.emit_to(
        crate::browser::UI_LABEL,
        "scrap-progress",
        json!({ "id": id, "done": done, "total": total, "current": current }),
    );
}

/// Capture the page in this tab (and the pages it links to, if asked).
pub async fn capture(
    app: &AppHandle,
    label: &str,
    page_url: &str,
    opts: CaptureOptions,
) -> Result<ScrapItem, String> {
    let st = sb(app);
    let id = short_id();
    let dir = st.scrap.item_dir(&id).ok_or("bad id")?;
    std::fs::create_dir_all(dir.join("files")).map_err(|e| e.to_string())?;
    progress(app, &id, 0, 1, page_url);
    let first = capture_from(app, label, opts.selection, Duration::from_secs(120)).await;
    let first = match first {
        Ok(v) => v,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
    };
    let main_url = Url::parse(page_url).map_err(|e| e.to_string())?;
    let mut texts = vec![first["text"].as_str().unwrap_or("").to_string()];
    let mut saved: Vec<(String, String)> = vec![(strip_frag(page_url), "index.html".into())];
    save_page(app, &dir, "index.html", &first, page_url).await;

    // in-depth capture: open each linked page in a hidden tab and capture it too
    if opts.depth > 0 && !opts.selection {
        let max = opts.max_pages.clamp(1, 300) as usize;
        let skip = st.settings.read().crawl_skip_patterns.clone();
        let mut seen: HashSet<String> = HashSet::new();
        seen.insert(strip_frag(page_url));
        let mut queue: VecDeque<(String, u32)> = VecDeque::new();
        let push_links = |v: &Value,
                          level: u32,
                          queue: &mut VecDeque<(String, u32)>,
                          seen: &mut HashSet<String>| {
            if level > opts.depth {
                return;
            }
            for l in v["links"].as_array().into_iter().flatten() {
                let Some(s) = l.as_str() else { continue };
                let Ok(u) = Url::parse(s) else { continue };
                if !matches!(u.scheme(), "http" | "https") {
                    continue;
                }
                if opts.same_site && u.host_str() != main_url.host_str() {
                    continue;
                }
                let key = strip_frag(s);
                let lower = key.to_lowercase();
                if skip.iter().any(|p| crate::util::glob_match(p, &lower))
                    || lower.contains("logout")
                    || lower.contains("logoff")
                    || lower.contains("signout")
                {
                    continue;
                }
                // files are not pages
                let ext = crate::util::ext_of(&crate::util::file_name_from_url(&u));
                if matches!(
                    ext.as_str(),
                    "pdf"
                        | "doc"
                        | "docx"
                        | "xls"
                        | "xlsx"
                        | "zip"
                        | "rar"
                        | "7z"
                        | "jpg"
                        | "jpeg"
                        | "png"
                        | "gif"
                        | "exe"
                        | "msi"
                        | "mp4"
                        | "mp3"
                        | "ppt"
                        | "pptx"
                        | "csv"
                ) {
                    continue;
                }
                if seen.insert(key.clone()) {
                    queue.push_back((key, level));
                }
            }
        };
        push_links(&first, 1, &mut queue, &mut seen);
        let mut n = 0usize;
        while let Some((url, level)) = queue.pop_front() {
            if n >= max {
                break;
            }
            n += 1;
            progress(app, &id, n, (n + queue.len()).min(max) + 1, &url);
            match capture_hidden(app, &url).await {
                Ok(v) => {
                    let file = format!("page_{n}.html");
                    save_page(app, &dir, &file, &v, &url).await;
                    texts.push(v["text"].as_str().unwrap_or("").to_string());
                    saved.push((url.clone(), file));
                    push_links(&v, level + 1, &mut queue, &mut seen);
                }
                Err(e) => eprintln!("scrapbook: {url}: {e}"),
            }
        }
        link_pages(&dir, &saved);
    }

    let _ = std::fs::write(dir.join("text.txt"), texts.join("\n\n"));
    let title = if !opts.title.trim().is_empty() {
        opts.title.trim().to_string()
    } else {
        first["title"]
            .as_str()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(page_url)
            .to_string()
    };
    let item = ScrapItem {
        id: id.clone(),
        kind: "page".into(),
        title: if opts.selection {
            format!("{title} (selection)")
        } else {
            title
        },
        url: page_url.to_string(),
        parent: opts.folder.clone(),
        created: now_secs(),
        notes: String::new(),
        pages: saved.len() as u32,
        size: dir_size(&dir),
        icon: first["icon"].as_str().unwrap_or("").to_string(),
    };
    st.scrap.items.write().push(item.clone());
    st.scrap.save();
    let _ = app.emit_to(crate::browser::UI_LABEL, "scrap-saved", item.clone());
    Ok(item)
}

/// Load a page in an invisible tab, let it render, capture it, close the tab.
async fn capture_hidden(app: &AppHandle, url: &str) -> Result<Value, String> {
    let parsed = Url::parse(url).map_err(|e| e.to_string())?;
    let label = format!("tab-s{}", short_id());
    let (tx, rx) = oneshot::channel();
    sb(app).scrap.loaded.lock().insert(label.clone(), tx);
    let wv = crate::browser::create_hidden_webview(app, &label, WebviewUrl::External(parsed))?;
    let loaded = tokio::time::timeout(Duration::from_secs(90), rx).await;
    sb(app).scrap.loaded.lock().remove(&label);
    let result = if loaded.is_ok() {
        tokio::time::sleep(Duration::from_millis(900)).await; // late scripts / pictures
        capture_from(app, &label, false, Duration::from_secs(90)).await
    } else {
        Err("did not load in time".into())
    };
    let _ = wv.close();
    result
}

fn strip_frag(u: &str) -> String {
    u.split('#').next().unwrap_or(u).to_string()
}

/// Save one captured page: download its pictures / styles into files\ and point the page
/// at them (anything that can't be fetched keeps its web address).
async fn save_page(app: &AppHandle, dir: &Path, file: &str, page: &Value, page_url: &str) {
    let resources: Vec<String> = page["resources"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let local = download_resources(app, dir, &resources, page_url).await;
    let fill = |html: &str| -> String {
        replace_tokens(html, "ferro-res:", |n| {
            local
                .get(n)
                .cloned()
                .flatten()
                .or_else(|| resources.get(n).cloned())
        })
    };
    let stem = file.trim_end_matches(".html");
    let frames: Vec<String> = page["frames"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|v| v.as_str().unwrap_or("").to_string())
                .collect()
        })
        .unwrap_or_default();
    for (k, f) in frames.iter().enumerate() {
        let html = replace_tokens(&fill(f), "ferro-frame:", |n| {
            Some(format!("{stem}_f{n}.html"))
        });
        let _ = std::fs::write(dir.join(format!("{stem}_f{k}.html")), html);
    }
    let html = page["html"].as_str().unwrap_or("");
    let html = replace_tokens(&fill(html), "ferro-frame:", |n| {
        Some(format!("{stem}_f{n}.html"))
    });
    let _ = std::fs::write(dir.join(file), html);
}

async fn download_resources(
    app: &AppHandle,
    dir: &Path,
    urls: &[String],
    referer: &str,
) -> Vec<Option<String>> {
    let client = app.state::<AppState>().http.clone();
    let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(6));
    let mut tasks = Vec::new();
    for u in urls.iter().take(3000) {
        let app = app.clone();
        let client = client.clone();
        let sem = sem.clone();
        let dir = dir.to_path_buf();
        let u = u.clone();
        let referer = referer.to_string();
        tasks.push(tauri::async_runtime::spawn(async move {
            let _permit = sem.acquire().await.ok()?;
            fetch_resource(&app, &client, &dir, &u, &referer).await
        }));
    }
    let mut out = Vec::with_capacity(urls.len());
    for t in tasks {
        out.push(t.await.ok().flatten());
    }
    out
}

async fn fetch_resource(
    app: &AppHandle,
    client: &reqwest::Client,
    dir: &Path,
    url: &str,
    referer: &str,
) -> Option<String> {
    let hash = crate::snapshot::id_for(url);
    // already saved by another page of this capture
    if let Ok(rd) = std::fs::read_dir(dir.join("files")) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.starts_with(&hash) {
                return Some(format!("files/{n}"));
            }
        }
    }
    let resp = crate::webcookies::get(app, client, url, Some(referer))
        .await
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    if resp.content_length().unwrap_or(0) > 40 * 1024 * 1024 {
        return None;
    }
    let ctype = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ctype.contains("text/html") {
        return None; // a sign-in page instead of a picture
    }
    let mut ext = crate::util::ext_of(&crate::util::file_name_from_url(resp.url()));
    if ext.is_empty() || ext.len() > 5 || !ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        ext = match ctype.split(';').next().unwrap_or("").trim() {
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            "image/svg+xml" => "svg",
            "image/webp" => "webp",
            "image/x-icon" | "image/vnd.microsoft.icon" => "ico",
            "text/css" => "css",
            "font/woff2" => "woff2",
            "font/woff" | "application/font-woff" => "woff",
            _ => "bin",
        }
        .to_string();
    }
    let bytes = resp.bytes().await.ok()?;
    let name = format!("{hash}.{ext}");
    std::fs::write(dir.join("files").join(&name), &bytes).ok()?;
    Some(format!("files/{name}"))
}

/// Replace "prefix123" tokens using the lookup.
pub fn replace_tokens(s: &str, prefix: &str, look: impl Fn(usize) -> Option<String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find(prefix) {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + prefix.len()..];
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        match digits.parse::<usize>().ok().and_then(&look) {
            Some(v) if !digits.is_empty() => {
                out.push_str(&v);
                rest = &after[digits.len()..];
            }
            _ => {
                out.push_str(prefix);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Make links between the captured pages work offline.
fn link_pages(dir: &Path, saved: &[(String, String)]) {
    let map: HashMap<&str, &str> = saved
        .iter()
        .map(|(u, f)| (u.as_str(), f.as_str()))
        .collect();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("html") {
            continue;
        }
        let Ok(html) = std::fs::read_to_string(&p) else {
            continue;
        };
        let new = relink(&html, &map);
        if new != html {
            let _ = std::fs::write(&p, new);
        }
    }
}

pub fn relink(html: &str, map: &HashMap<&str, &str>) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(pos) = rest.find("href=\"") {
        let start = pos + 6;
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        let end = after.find('"').unwrap_or(after.len());
        let value = &after[..end];
        let unescaped = value.replace("&amp;", "&");
        let (base, frag) = match unescaped.split_once('#') {
            Some((b, f)) => (b.to_string(), format!("#{f}")),
            None => (unescaped.clone(), String::new()),
        };
        match map.get(base.as_str()) {
            Some(file) => {
                out.push_str(file);
                out.push_str(&frag);
            }
            None => out.push_str(value),
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

fn dir_size(dir: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                match e.metadata() {
                    Ok(m) if m.is_dir() => stack.push(e.path()),
                    Ok(m) => total += m.len(),
                    _ => {}
                }
            }
        }
    }
    total
}

// ------------------------------------------------------------------ serving captured pages

const TOOL_JS: &str = include_str!("../scripts/scrap_tool.js");

/// rbdoc …/scrap/<id>/<file> and the edit toolbar's save requests.
pub fn serve(
    app: &AppHandle,
    method: &str,
    rest: &str,
    headers: &tauri::http::HeaderMap,
    body: &[u8],
) -> (u16, &'static str, Vec<u8>, bool) {
    let st = sb(app);
    let (id, file) = rest.split_once('/').unwrap_or((rest, "index.html"));
    let file = if file.is_empty() { "index.html" } else { file };
    let Some(dir) = st.scrap.item_dir(id) else {
        return (404, "text/plain", b"not found".to_vec(), false);
    };
    let file = crate::util::percent_decode(file);
    if file.contains("..") || file.starts_with('/') || file.starts_with('\\') || file.contains(':')
    {
        return (400, "text/plain", b"bad path".to_vec(), false);
    }
    let path = dir.join(file.replace('/', std::path::MAIN_SEPARATOR_STR));
    if method == "POST" {
        // the toolbar saves highlights / notes / removed parts
        let ok = headers
            .get("x-ferro-token")
            .and_then(|v| v.to_str().ok())
            .map(|t| t == st.scrap.token)
            .unwrap_or(false);
        if !ok || !file.ends_with(".html") || !path.exists() {
            return (403, "text/plain", b"not allowed".to_vec(), false);
        }
        let html = String::from_utf8_lossy(body).to_string();
        let html = strip_tool(&html);
        return match std::fs::write(&path, html) {
            Ok(()) => (200, "text/plain", b"saved".to_vec(), false),
            Err(e) => (500, "text/plain", e.to_string().into_bytes(), false),
        };
    }
    let Ok(bytes) = std::fs::read(&path) else {
        return (
            404,
            "text/html; charset=utf-8",
            b"<h3 style='font-family:sans-serif'>This ScrapBook page is missing.</h3>".to_vec(),
            false,
        );
    };
    let ext = crate::util::ext_of(&file);
    if ext == "html" {
        let item = st.scrap.list().into_iter().find(|i| i.id == id);
        let orig = item.map(|i| i.url).unwrap_or_default();
        let inject = format!(
            "<!--ferro-tool--><meta charset=\"utf-8\"><meta name=\"ferro-scrap\" content=\"{}\" data-file=\"{}\" data-url=\"{}\" data-save=\"{}\"><script src=\"{}\" defer></script><!--/ferro-tool-->",
            crate::util::esc(&st.scrap.token),
            crate::util::esc(&file),
            crate::util::esc(&orig),
            crate::util::esc(&crate::viewer::doc_url(&format!("scrap/{id}/{file}"))),
            crate::util::esc(&crate::viewer::doc_url("_ferro/scrap-tool.js")),
        );
        let html = String::from_utf8_lossy(&bytes);
        let html = crate::snapshot::insert_after_open(&html, "head", &inject);
        return (200, "text/html; charset=utf-8", html.into_bytes(), true);
    }
    let ctype = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "css" => "text/css",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    };
    (200, ctype, bytes, false)
}

pub fn tool_js() -> &'static str {
    TOOL_JS
}

fn strip_tool(html: &str) -> String {
    let mut s = html.to_string();
    while let (Some(a), Some(b)) = (s.find("<!--ferro-tool-->"), s.find("<!--/ferro-tool-->")) {
        if b < a {
            break;
        }
        s.replace_range(a..b + "<!--/ferro-tool-->".len(), "");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tokens_and_links() {
        let s = replace_tokens(
            "<img src=\"ferro-res:12\"> url(\"ferro-res:3\") ferro-res:x",
            "ferro-res:",
            |n| Some(format!("files/{n}.png")),
        );
        assert_eq!(
            s,
            "<img src=\"files/12.png\"> url(\"files/3.png\") ferro-res:x"
        );
        let mut m = HashMap::new();
        m.insert("http://vma/a.jsp?x=1&y=2", "page_1.html");
        let h = relink(
            "<a href=\"http://vma/a.jsp?x=1&amp;y=2#top\">a</a><a href=\"http://o\">",
            &m,
        );
        assert_eq!(h, "<a href=\"page_1.html#top\">a</a><a href=\"http://o\">");
        assert_eq!(
            strip_tool("<head><!--ferro-tool--><meta x><!--/ferro-tool--><title>"),
            "<head><title>"
        );
    }
}
