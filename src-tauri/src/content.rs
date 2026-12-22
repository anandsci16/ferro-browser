//! Commands called by the content script running inside web pages, plus the
//! indexing / one-level-down crawl logic. Every command identifies the calling tab by
//! its webview and checks the tab's *real* URL; page-supplied URLs are never trusted.

use crate::extract;
use crate::indexer::PageDoc;
use crate::settings::Settings;
use crate::state::AppState;
use crate::util::{
    ext_of, file_name_from_url, host_matches, is_app_url, normalize_url, same_origin,
    truncate_chars,
};
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, Url, Webview};
use tokio::sync::Semaphore;

const CONTENT_JS: &str = include_str!("../scripts/content.js");
/// The user's VMA Search v10.5 bookmarklet, built in (defines window.__ferroVmaSearch).
const VMA_JS: &str = include_str!("../scripts/vma_search.js");
const MAX_DOC_BYTES: usize = 15 * 1024 * 1024;

/// Extensions never worth fetching for the index.
const SKIP_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "bmp", "svg", "webp", "ico", "tif", "tiff", "mp3", "mp4", "avi",
    "mov", "wmv", "mkv", "wav", "ogg", "webm", "zip", "rar", "7z", "gz", "tgz", "tar", "iso",
    "exe", "msi", "dll", "bin", "dmg", "css", "js", "mjs", "map", "woff", "woff2", "ttf", "otf",
    "eot", "json", "xml", "rss", "atom", "ics", "vcf", "jar", "apk", "lnk", "bat", "cmd", "ps1",
];
const DOC_EXTS: &[&str] = &[
    "pdf", "docx", "docm", "xlsx", "xlsm", "xls", "xlsb", "ods", "csv", "tsv",
];

pub fn build_content_script(s: &Settings) -> String {
    let cfg = serde_json::json!({
        "indexing": s.indexing_enabled,
        "indexDocs": s.index_documents,
        "maxTextChars": 400_000,
        "maxDocBytes": MAX_DOC_BYTES,
        "prefetch": s.prefetch_links,
        "prerenderTrusted": s.prerender_trusted,
        "trusted": s.trusted_hosts,
        "indexExclude": s.index_exclude_hosts,
        "skip": s.crawl_skip_patterns,
        "offerSaveLogins": s.offer_save_logins,
        "neverSave": s.never_save_hosts,
        "snapshots": s.snapshots_enabled,
        "snapMinMs": s.snapshot_min_load_ms,
        "vmaAuto": s.vma_search_auto,
        "vmaHosts": s.vma_search_hosts,
    });
    CONTENT_JS
        .replace("__FERRO_CONFIG__", &cfg.to_string())
        .replace("/*__FERRO_VMA__*/", VMA_JS)
}

fn page_url(webview: &Webview) -> Result<Url, String> {
    webview.url().map_err(|e| e.to_string())
}

// ------------------------------------------------------------------ indexing

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkInfo {
    pub url: String,
    #[serde(default)]
    pub text: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageReport {
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub links: Vec<LinkInfo>,
    /// true when you pressed "Index linked pages" (crawl now, ignore the host cool-down)
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrawlPlan {
    /// Same-site links the page should fetch (with its own cookies / Windows sign-in).
    pub fetch: Vec<String>,
    /// Links still waiting to be indexed after this batch (press the button again).
    pub remaining: usize,
}

/// One automatic crawl per host at a time, so a slow intranet server is never flooded.
const HOST_COOLDOWN: Duration = Duration::from_secs(120);

fn skip_link(u: &Url, s: &Settings) -> bool {
    let ext = ext_of(u.path());
    if SKIP_EXTS.contains(&ext.as_str()) {
        return true;
    }
    if DOC_EXTS.contains(&ext.as_str()) && !s.index_documents {
        return true;
    }
    let lower = format!("{}?{}", u.path(), u.query().unwrap_or("")).to_ascii_lowercase();
    s.crawl_skip_patterns
        .iter()
        .map(|p| p.trim().to_ascii_lowercase())
        .any(|p| !p.is_empty() && lower.contains(&p))
}

/// A page you are viewing finished loading: index it and plan the crawl of its links.
#[tauri::command]
pub async fn ingest_page(
    app: AppHandle,
    webview: Webview,
    page: PageReport,
) -> Result<CrawlPlan, String> {
    let current = page_url(&webview)?;
    let reported = Url::parse(&page.url).map_err(|e| e.to_string())?;
    if !same_origin(&current, &reported) {
        return Err("origin mismatch".into());
    }
    let st = app.state::<AppState>();
    let s = st.settings.read().clone();
    let host = reported.host_str().unwrap_or("").to_string();
    if !s.indexing_enabled || host_matches(&s.index_exclude_hosts, &host) {
        return Ok(CrawlPlan::default());
    }
    let mut url = reported.clone();
    url.set_fragment(None);
    let url_s = url.to_string();
    let title = if page.title.trim().is_empty() {
        file_name_from_url(&url)
    } else {
        truncate_chars(page.title.trim(), 300)
    };
    st.indexer.upsert(PageDoc {
        url: url_s.clone(),
        title,
        body: page.text,
        host: host.clone(),
        depth: 0,
        parent: String::new(),
    })?;
    st.history.mark_indexed(&url_s, "", 0);

    if !(page.force || s.auto_crawl) {
        return Ok(CrawlPlan::default());
    }
    if !page.force {
        let mut hosts = st.crawl_hosts.lock();
        if hosts
            .get(&host)
            .is_some_and(|t| t.elapsed() < HOST_COOLDOWN)
        {
            return Ok(CrawlPlan::default());
        }
        hosts.insert(host.clone(), Instant::now());
    }
    let max_age = s.crawl_refresh_hours.max(1) as i64 * 3600;
    let limit = s.crawl_max_links.max(1) as usize;
    let mut same = Vec::new();
    let mut cross = Vec::new();
    let mut remaining = 0usize;
    let mut seen = HashSet::new();
    {
        let now = Instant::now();
        let mut inflight = st.crawl_inflight.lock();
        inflight.retain(|_, t| now.duration_since(*t) < Duration::from_secs(300));
        for l in page.links.iter().take(25_000) {
            let Ok(mut lu) = Url::parse(&l.url) else {
                continue;
            };
            if !matches!(lu.scheme(), "http" | "https") {
                continue;
            }
            lu.set_fragment(None);
            let ls = lu.to_string();
            if ls == url_s || !seen.insert(ls.clone()) || inflight.contains_key(&ls) {
                continue;
            }
            let same_site = same_origin(&lu, &url);
            // Same report with other parameters (e.g. ?expandall=yes&viewby=...) is just
            // another copy of this heavy page: never crawl those.
            if same_site && lu.path() == url.path() {
                continue;
            }
            if !same_site && !s.crawl_cross_origin {
                continue;
            }
            if skip_link(&lu, &s) || st.history.indexed_within(&ls, max_age) {
                continue;
            }
            if same.len() + cross.len() >= limit {
                remaining += 1;
                continue;
            }
            inflight.insert(ls.clone(), now);
            if same_site {
                same.push(ls);
            } else {
                cross.push(ls);
            }
        }
    }
    if !cross.is_empty() {
        let app2 = app.clone();
        let parent = url_s.clone();
        tauri::async_runtime::spawn(async move { crawl_remote(app2, parent, cross).await });
    }
    Ok(CrawlPlan {
        fetch: same,
        remaining,
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildReport {
    pub parent: String,
    pub url: String,
    #[serde(default)]
    pub content_type: String,
    pub html: Option<String>,
    pub data_b64: Option<String>,
}

fn index_child(
    app: &AppHandle,
    url: Url,
    parent: &str,
    content_type: &str,
    html: Option<String>,
    bytes: Option<Vec<u8>>,
) -> Result<(), String> {
    let st = app.state::<AppState>();
    let mut clean = url.clone();
    clean.set_fragment(None);
    let url_s = clean.to_string();
    let name = file_name_from_url(&clean);
    let (title, text) = if let Some(html) = html {
        let ex = extract::html(&html);
        (ex.title, ex.text)
    } else if let Some(bytes) = bytes {
        (
            name.clone(),
            extract::document_text(&bytes, content_type, &name)?,
        )
    } else {
        return Ok(());
    };
    if text.trim().is_empty() && title.trim().is_empty() {
        return Ok(());
    }
    st.indexer.upsert(PageDoc {
        url: url_s.clone(),
        title: if title.trim().is_empty() {
            name
        } else {
            truncate_chars(title.trim(), 300)
        },
        body: text,
        host: clean.host_str().unwrap_or("").to_string(),
        depth: 1,
        parent: parent.to_string(),
    })?;
    st.history.mark_indexed(&url_s, parent, 1);
    Ok(())
}

/// A linked page fetched by the content script (same site, your credentials).
#[tauri::command]
pub async fn ingest_child(
    app: AppHandle,
    webview: Webview,
    child: ChildReport,
) -> Result<(), String> {
    let current = page_url(&webview)?;
    let url = Url::parse(&child.url).map_err(|e| e.to_string())?;
    if !same_origin(&current, &url) {
        return Err("origin mismatch".into());
    }
    let parent = normalize_url(&child.parent)
        .filter(|p| {
            Url::parse(p)
                .map(|pu| same_origin(&pu, &current))
                .unwrap_or(false)
        })
        .unwrap_or_else(|| current.to_string());
    let bytes = match &child.data_b64 {
        Some(b64) if b64.len() <= MAX_DOC_BYTES * 4 / 3 + 16 => Some(
            base64::engine::general_purpose::STANDARD
                .decode(b64)
                .map_err(|e| e.to_string())?,
        ),
        Some(_) => return Ok(()),
        None => None,
    };
    let html = child.html.map(|h| truncate_chars(&h, 3_000_000));
    let ct = child.content_type;
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || index_child(&app2, url, &parent, &ct, html, bytes))
        .await
        .map_err(|e| e.to_string())?
}

/// Links to *other* sites are fetched by Rust (no cookies) when enabled in settings.
async fn crawl_remote(app: AppHandle, parent: String, urls: Vec<String>) {
    let client = app.state::<AppState>().http.clone();
    let sem = Arc::new(Semaphore::new(2));
    let mut handles = Vec::new();
    for u in urls {
        let Ok(permit) = sem.clone().acquire_owned().await else {
            break;
        };
        let (client, app, parent) = (client.clone(), app.clone(), parent.clone());
        handles.push(tauri::async_runtime::spawn(async move {
            let _permit = permit;
            if let Err(e) = fetch_and_index(&app, &client, &u, &parent).await {
                eprintln!("crawl {u}: {e}");
            }
        }));
    }
    for h in handles {
        let _ = h.await;
    }
}

async fn fetch_and_index(
    app: &AppHandle,
    client: &reqwest::Client,
    u: &str,
    parent: &str,
) -> Result<(), String> {
    let resp = client.get(u).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Ok(());
    }
    if resp.content_length().unwrap_or(0) as usize > MAX_DOC_BYTES {
        return Ok(());
    }
    let ct = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let final_url = resp.url().clone();
    let (html, bytes) = if ct.contains("html") || ct.starts_with("text/") {
        (Some(resp.text().await.map_err(|e| e.to_string())?), None)
    } else if extract::doc_type(&ct, final_url.path()).is_some() {
        let b = resp.bytes().await.map_err(|e| e.to_string())?;
        if b.len() > MAX_DOC_BYTES {
            return Ok(());
        }
        (None, Some(b.to_vec()))
    } else {
        return Ok(());
    };
    let (app2, parent) = (app.clone(), parent.to_string());
    tauri::async_runtime::spawn_blocking(move || {
        index_child(&app2, final_url, &parent, &ct, html, bytes)
    })
    .await
    .map_err(|e| e.to_string())?
}

// ------------------------------------------------------------------ tab title / icon

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabMeta {
    #[serde(default)]
    pub title: String,
    pub favicon: Option<String>,
    /// How long the page took to load (sent once per page load).
    #[serde(default)]
    pub load_ms: Option<f64>,
    /// Number of elements on the page (sent with load_ms).
    #[serde(default)]
    pub nodes: Option<f64>,
    /// Current scroll position (kept so the live page can open at the same place).
    #[serde(default)]
    pub scroll_y: Option<f64>,
}

#[tauri::command]
pub async fn tab_meta(app: AppHandle, webview: Webview, meta: TabMeta) -> Result<(), String> {
    let url = page_url(&webview)?.to_string();
    let label = webview.label().to_string();
    let title = truncate_chars(meta.title.trim(), 300);
    let favicon = meta.favicon.filter(|f| {
        (f.starts_with("https://") || f.starts_with("http://") || f.starts_with("data:image/"))
            && f.len() < 64 * 1024
    });
    let st = app.state::<AppState>();
    let (is_tab, changed) = {
        let mut b = st.browser.lock();
        if let Some(t) = b.tab_by_label_mut(&label) {
            let new_title = if title.is_empty() {
                t.title.clone()
            } else {
                title.clone()
            };
            let changed = t.url != url || t.title != new_title || t.favicon != favicon;
            t.url = url.clone();
            t.title = new_title;
            t.favicon = favicon;
            if let Some(y) = meta.scroll_y.filter(|y| y.is_finite() && *y >= 0.0) {
                t.scroll_y = y;
            }
            (true, changed)
        } else {
            if let Some(w) = b.warm.iter_mut().find(|w| w.label == label) {
                w.title = title.clone();
                w.favicon = favicon;
            }
            (false, false)
        }
    };
    if is_tab && changed {
        crate::browser::emit_tabs(&app);
        if !is_app_url(&url) {
            st.history.set_title(&url, &title);
        }
    }
    if let Some(ms) = meta
        .load_ms
        .filter(|m| m.is_finite() && *m > 0.0 && *m < 600_000.0)
    {
        if !is_app_url(&url) {
            let nodes = meta.nodes.unwrap_or(0.0).clamp(0.0, 1e9) as i64;
            st.history.set_page_stats(&url, ms as i64, nodes);
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ saved copies of slow pages

/// Should this page send its HTML for a saved copy? Only slow intranet pages, at most
/// once every 2 minutes. (The page asks first so it doesn't serialise 15 MB for nothing.)
#[tauri::command]
pub async fn snapshot_check(app: AppHandle, webview: Webview) -> Result<bool, String> {
    let url = page_url(&webview)?;
    let trusted = app
        .state::<AppState>()
        .settings
        .read()
        .trusted_hosts
        .clone();
    let ok = matches!(url.scheme(), "http" | "https")
        && !is_app_url(url.as_str())
        && url
            .host_str()
            .map(|h| crate::util::is_intranet_host(h, &trusted))
            .unwrap_or(false)
        && crate::snapshot::wanted(&app, url.as_str());
    Ok(ok)
}

#[tauri::command]
pub async fn save_snapshot(
    app: AppHandle,
    webview: Webview,
    title: String,
    html: String,
) -> Result<(), String> {
    let url = page_url(&webview)?;
    if html.len() > 80 * 1024 * 1024 || !crate::snapshot::wanted(&app, url.as_str()) {
        return Ok(());
    }
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        crate::snapshot::save(&app2, url.as_str(), &title, &html)
    })
    .await
    .map_err(|e| e.to_string())?
}

// ------------------------------------------------------------------ shortcuts from inside pages

#[tauri::command]
pub async fn content_shortcut(
    app: AppHandle,
    webview: Webview,
    action: String,
    url: Option<String>,
) -> Result<(), String> {
    let label = webview.label().to_string();
    let is_tab = app
        .state::<AppState>()
        .browser
        .lock()
        .tabs
        .iter()
        .any(|t| t.label == label);
    if !is_tab {
        return Ok(()); // hidden warm page: ignore
    }
    match action.as_str() {
        "focus" => crate::browser::pane_focused(&app, &label),
        "ai" => crate::browser::focus_ui(&app, "ai"),
        "download-all" => crate::browser::focus_ui(&app, "download-all"),
        "scrap-capture" => crate::browser::focus_ui(&app, "scrap-capture"),
        "attach-ok" | "attach-one" | "attach-none" => {
            use tauri::Emitter;
            let message = match action.as_str() {
                "attach-ok" => "📎 Attached — check the page, then press its Upload / Send button.",
                "attach-one" => "📎 This upload box takes one file: the first one was attached.",
                _ => "📎 No upload box on this page. Click the page's Browse / Attach button first, or use “Show in folder” (Downloads\\LocalSend).",
            };
            let _ = app.emit_to(
                crate::browser::UI_LABEL,
                "toast",
                serde_json::json!({ "message": message, "path": null }),
            );
        }
        "new-tab" => {
            crate::browser::create_tab(&app, None, true)?;
        }
        "close-tab" => {
            let id = app
                .state::<AppState>()
                .browser
                .lock()
                .tabs
                .iter()
                .find(|t| t.label == label)
                .map(|t| t.id);
            if let Some(id) = id {
                crate::browser::close_tab(&app, id)?;
            }
        }
        "focus-address" => crate::browser::focus_ui(&app, "focus-address"),
        "search" => crate::browser::focus_ui(&app, "search"),
        "add-favorite" => crate::browser::focus_ui(&app, "add-favorite"),
        "ferro-search" => crate::browser::focus_ui(&app, "ferro-search"),
        "clipboard" => crate::browser::focus_ui(&app, "clipboard"),
        "split" => crate::browser::split_toggle(&app)?,
        "next-tab" => crate::browser::cycle_tab(&app, 1),
        "prev-tab" => crate::browser::cycle_tab(&app, -1),
        "open-tab" | "open-tab-bg" => {
            let Some(u) = url.filter(|u| u.starts_with("http://") || u.starts_with("https://"))
            else {
                return Ok(());
            };
            // a page may not open more than 6 tabs per 10 seconds
            {
                let st = app.state::<AppState>();
                let mut opens = st.content_tab_opens.lock();
                opens.retain(|t| t.elapsed() < Duration::from_secs(10));
                if opens.len() >= 6 {
                    return Ok(());
                }
                opens.push(Instant::now());
            }
            crate::browser::create_tab(&app, Some(u), action == "open-tab")?;
        }
        a if a.starts_with("fav-") => {
            let idx: usize = a[4..].parse().unwrap_or(0);
            let fav = app
                .state::<AppState>()
                .favorites
                .read()
                .get(idx.saturating_sub(1))
                .map(|f| f.id.clone());
            if let (true, Some(id)) = (idx > 0, fav) {
                crate::commands::open_favorite_by_id(&app, &id, false).await?;
            }
        }
        _ => {}
    }
    Ok(())
}

// ------------------------------------------------------------------ attachment buttons

pub struct DownloadIntent {
    pub url: String,
    pub label: String,
    pub intent: String,
    pub at: Instant,
}

/// The View / Save / Open buttons next to an attachment: remember what to do with the
/// download that the page starts next. The download itself is done by WebView2 so your
/// login cookies apply. "open" never auto-opens program files (see downloads.rs).
#[tauri::command]
pub async fn download_intent(
    app: AppHandle,
    webview: Webview,
    url: String,
    intent: String,
) -> Result<(), String> {
    if !matches!(intent.as_str(), "view" | "save" | "open") {
        return Err("unknown action".into());
    }
    let u = Url::parse(&url).map_err(|e| e.to_string())?;
    if !matches!(u.scheme(), "http" | "https") {
        return Err("only web links".into());
    }
    let st = app.state::<AppState>();
    let mut intents = st.download_intents.lock();
    intents.retain(|i| i.at.elapsed() < Duration::from_secs(60));
    if intents.len() >= 50 {
        intents.remove(0);
    }
    intents.push(DownloadIntent {
        url: u.to_string(),
        label: webview.label().to_string(),
        intent,
        at: Instant::now(),
    });
    Ok(())
}

// ------------------------------------------------------------------ file:// links, logins

#[tauri::command]
pub async fn request_open_path(
    app: AppHandle,
    webview: Webview,
    target: String,
) -> Result<(), String> {
    if target.len() > 2048 {
        return Ok(());
    }
    let origin = webview.url().ok();
    tauri::async_runtime::spawn(crate::launcher::request_from_page(app, origin, target));
    Ok(())
}

#[tauri::command]
pub async fn offer_save_login(
    app: AppHandle,
    webview: Webview,
    offer: crate::autologin::LoginOffer,
) -> Result<(), String> {
    let url = page_url(&webview)?;
    crate::autologin::offer(app, url, offer).await;
    Ok(())
}

// ------------------------------------------------------------------ clipboard & shortcut words

/// Text copied inside a page goes into the clipboard history.
#[tauri::command]
pub async fn clip_add(app: AppHandle, webview: Webview, text: String) -> Result<(), String> {
    let _ = webview; // any tab may report a copy; the text is only stored locally
    if text.len() <= 200_000 {
        app.state::<AppState>().clips.is_new_clipboard_text(&text);
        crate::clips::add_and_notify(&app, &text, "page");
    }
    Ok(())
}

/// Shortcut words for the text box you are typing in. Only intranet pages get them
/// (unless "on all sites" is switched on), so other websites can't read your texts.
#[tauri::command]
pub async fn get_shortcuts(
    app: AppHandle,
    webview: Webview,
) -> Result<Vec<crate::clips::Shortcut>, String> {
    let url = page_url(&webview)?;
    let st = app.state::<AppState>();
    let (all, trusted) = {
        let s = st.settings.read();
        (s.shortcuts_all_sites, s.trusted_hosts.clone())
    };
    let intranet = url
        .host_str()
        .map(|h| crate::util::is_intranet_host(h, &trusted))
        .unwrap_or(false);
    if all || intranet || is_app_url(url.as_str()) {
        Ok(st.clips.shortcuts())
    } else {
        Ok(vec![])
    }
}

// ------------------------------------------------------------------ answers Ferro asked a page for

/// Download all: the links of this page.
#[tauri::command]
pub async fn dta_page_links(
    app: AppHandle,
    webview: Webview,
    nonce: String,
    page: serde_json::Value,
) -> Result<(), String> {
    let url = page_url(&webview)?;
    crate::bulk::page_links(&app, webview.label(), url.as_str(), &nonce, page);
    Ok(())
}

/// ScrapBook: the page, serialised.
#[tauri::command]
pub async fn scrap_page_data(
    app: AppHandle,
    webview: Webview,
    nonce: String,
    page: serde_json::Value,
) -> Result<(), String> {
    crate::scrapbook::page_data(&app, webview.label(), &nonce, page);
    Ok(())
}

/// AI: the text box / selection.
#[tauri::command]
pub async fn ai_source(
    app: AppHandle,
    webview: Webview,
    nonce: String,
    text: String,
    kind: String,
    editable: bool,
) -> Result<(), String> {
    crate::ai::source(&app, webview.label(), &nonce, text, kind, editable);
    Ok(())
}
