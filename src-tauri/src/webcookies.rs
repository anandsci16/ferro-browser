//! Your browser sign-in (cookies) for Ferro's own downloads: Download all, ScrapBook
//! pictures and linked pages are fetched by Ferro itself, so they need the same session
//! cookies as the tab (e.g. your VMA login).

use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, Url};

type Cache = Mutex<HashMap<String, (Instant, Option<String>)>>;

fn cache() -> &'static Cache {
    static C: OnceLock<Cache> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// "name=value; name2=value2" for this URL, or None. Must not run on the main thread
/// (WebView2 answers there), so it is always called from async code.
pub async fn cookie_header(app: &AppHandle, url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let key = format!(
        "{}://{}:{}",
        parsed.scheme(),
        parsed.host_str().unwrap_or(""),
        parsed.port_or_known_default().unwrap_or(0)
    );
    if let Some((at, v)) = cache().lock().get(&key).cloned() {
        if at.elapsed() < Duration::from_secs(20) {
            return v;
        }
    }
    let app2 = app.clone();
    let value = tauri::async_runtime::spawn_blocking(move || {
        let wv = app2.get_webview(crate::browser::UI_LABEL)?;
        let cookies = wv.cookies_for_url(parsed).ok()?;
        if cookies.is_empty() {
            return None;
        }
        Some(
            cookies
                .iter()
                .map(|c| format!("{}={}", c.name(), c.value()))
                .collect::<Vec<_>>()
                .join("; "),
        )
    })
    .await
    .ok()
    .flatten();
    cache().lock().insert(key, (Instant::now(), value.clone()));
    value
}

/// A request with your cookies and a normal browser identity.
pub async fn get(
    app: &AppHandle,
    client: &reqwest::Client,
    url: &str,
    referer: Option<&str>,
) -> reqwest::RequestBuilder {
    let mut rb = client.get(url).header(
        reqwest::header::USER_AGENT,
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36 Edg/131.0 Ferro",
    );
    if let Some(c) = cookie_header(app, url).await {
        rb = rb.header(reqwest::header::COOKIE, c);
    }
    if let Some(r) = referer.filter(|r| r.starts_with("http")) {
        rb = rb.header(reqwest::header::REFERER, r);
    }
    rb
}
