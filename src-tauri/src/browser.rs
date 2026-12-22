//! Window, tabs and "warm" pages.
//!
//! One native window holds one small UI webview (tab strip + address bar + favourites bar)
//! and one WebView2 per tab underneath it. Pages you open most (or favourites marked
//! "keep warm") are loaded into hidden webviews ahead of time and refreshed in the
//! background, so opening them is just *showing* an already-rendered page.

use crate::state::AppState;
use crate::util::{
    host_matches, is_app_url, is_http, is_intranet_host, looks_like_url_host, short_id, url_encode,
    warm_key,
};
use serde::Serialize;
use std::time::Duration;
use tauri::webview::{PageLoadEvent, PageLoadPayload, WebviewBuilder};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Url, Webview, WebviewUrl, Window,
    WindowEvent, Wry,
};

pub const MAIN_WINDOW: &str = "main";
pub const UI_LABEL: &str = "ui";
/// Height of tab strip (38) + toolbar (42) + favourites bar (30). Must match ui/style.css.
pub const UI_HEIGHT: f64 = 110.0;
/// Extra row with a small navigation bar for each pane in split view (ui/style.css).
pub const SPLIT_BAR: f64 = 30.0;
/// Gap between the two panes in split view.
const SPLIT_GAP: f64 = 4.0;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tab {
    pub id: u32,
    pub label: String,
    pub url: String,
    pub title: String,
    pub favicon: Option<String>,
    pub loading: bool,
    /// Set while the tab shows a saved copy: the live page's address.
    pub snapshot_of: Option<String>,
    /// When that saved copy was made (unix seconds).
    pub snapshot_saved: Option<i64>,
    /// Last reported scroll position (to open the live page at the same place).
    #[serde(skip)]
    pub scroll_y: f64,
}

pub struct WarmEntry {
    pub key: String,
    pub url: String,
    pub label: String,
    pub title: String,
    pub favicon: Option<String>,
    /// when the hidden copy last finished loading (None = still loading)
    pub loaded_at: Option<std::time::Instant>,
    /// Loading the live page for a tab that shows a saved copy: swap into this tab label.
    pub swap_into: Option<String>,
}

#[derive(Default)]
pub struct Browser {
    pub tabs: Vec<Tab>,
    pub active: Option<u32>,
    pub next_id: u32,
    pub overlay: bool,
    pub warm: Vec<WarmEntry>,
    /// Split view: (left tab id, right tab id). The active tab is one of the two.
    pub split: Option<(u32, u32)>,
}

impl Browser {
    /// Height of the browser UI strip at the top (taller in split view).
    pub fn ui_height(&self) -> f64 {
        if self.split.is_some() {
            UI_HEIGHT + SPLIT_BAR
        } else {
            UI_HEIGHT
        }
    }
    /// Drop the split if one of its tabs is gone.
    fn check_split(&mut self) {
        if let Some((l, r)) = self.split {
            let ok = l != r
                && self.tabs.iter().any(|t| t.id == l)
                && self.tabs.iter().any(|t| t.id == r);
            if !ok {
                self.split = None;
            }
        }
    }
    fn alloc_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }
    fn active_index(&self) -> Option<usize> {
        self.active
            .and_then(|id| self.tabs.iter().position(|t| t.id == id))
    }
    pub fn active_tab(&self) -> Option<&Tab> {
        self.active_index().map(|i| &self.tabs[i])
    }
    pub fn tab_by_label_mut(&mut self, label: &str) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.label == label)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TabsPayload {
    pub tabs: Vec<Tab>,
    pub active: Option<u32>,
    /// [left, right] tab ids in split view
    pub split: Option<[u32; 2]>,
}

/// Address of the built-in new-tab page.
pub fn newtab_url() -> String {
    if cfg!(windows) {
        "http://tauri.localhost/newtab.html".into()
    } else {
        "tauri://localhost/newtab.html".into()
    }
}

// ------------------------------------------------------------------ WebView2 flags

/// Identical for every webview (WebView2 requires one environment per profile).
pub fn browser_args(s: &crate::settings::Settings) -> String {
    // Keep Tauri's defaults, then add speed / single-sign-on flags.
    let mut args = vec![
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection".to_string(),
        format!(
            "--disk-cache-size={}",
            (s.disk_cache_mb.max(64) as u64) * 1024 * 1024
        ),
        "--enable-quic".to_string(),
    ];
    if s.gpu_flags {
        args.push("--enable-gpu-rasterization".into());
        args.push("--enable-zero-copy".into());
    }
    let sso: Vec<String> = s
        .integrated_auth_hosts
        .iter()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty() && !h.contains(char::is_whitespace))
        .collect();
    if !sso.is_empty() {
        let list = sso.join(",");
        args.push(format!("--auth-server-allowlist={list}"));
        args.push(format!("--auth-negotiate-delegate-allowlist={list}"));
    }
    args.join(" ")
}

// ------------------------------------------------------------------ layout

fn window_logical_size(window: &Window) -> (f64, f64) {
    match (window.inner_size(), window.scale_factor()) {
        (Ok(s), Ok(f)) if f > 0.0 => (s.width as f64 / f, s.height as f64 / f),
        _ => (1280.0, 800.0),
    }
}

/// Position the UI webview and show only the active tab.
pub fn layout(app: &AppHandle) {
    let Some(window) = app.get_window(MAIN_WINDOW) else {
        return;
    };
    let (w, h) = window_logical_size(&window);
    // (label, x, width) for each visible pane
    let (overlay, top, panes, labels) = {
        let st = app.state::<AppState>();
        let mut b = st.browser.lock();
        b.check_split();
        let top = b.ui_height();
        let label_of = |id: u32| b.tabs.iter().find(|t| t.id == id).map(|t| t.label.clone());
        let panes: Vec<(String, f64, f64)> = match b.split {
            Some((l, r)) => {
                let half = ((w - SPLIT_GAP) / 2.0).floor().max(1.0);
                [
                    (label_of(l), 0.0, half),
                    (label_of(r), half + SPLIT_GAP, w - half - SPLIT_GAP),
                ]
                .into_iter()
                .filter_map(|(lab, x, pw)| lab.map(|lab| (lab, x, pw)))
                .collect()
            }
            None => b
                .active_tab()
                .map(|t| vec![(t.label.clone(), 0.0, w)])
                .unwrap_or_default(),
        };
        (
            b.overlay,
            top,
            panes,
            b.tabs.iter().map(|t| t.label.clone()).collect::<Vec<_>>(),
        )
    };
    if let Some(ui) = app.get_webview(UI_LABEL) {
        let _ = ui.set_position(LogicalPosition::new(0.0, 0.0));
        let _ = ui.set_size(LogicalSize::new(w, if overlay { h } else { top }));
    }
    let ch = (h - top).max(1.0);
    // show the visible pane(s) first, then hide the rest (no flicker)
    for (label, x, pw) in &panes {
        if let Some(wv) = app.get_webview(label) {
            let _ = wv.set_position(LogicalPosition::new(*x, top));
            let _ = wv.set_size(LogicalSize::new(*pw, ch));
            let _ = if overlay { wv.hide() } else { wv.show() };
        }
    }
    for label in labels
        .iter()
        .filter(|l| !panes.iter().any(|(p, _, _)| p == *l))
    {
        if let Some(wv) = app.get_webview(label) {
            let _ = wv.hide();
            let _ = wv.set_position(LogicalPosition::new(0.0, top));
            let _ = wv.set_size(LogicalSize::new(w, ch));
        }
    }
}

// ------------------------------------------------------------------ split view

/// Split button: open a copy of the current page on the right (or leave split view).
pub fn split_toggle(app: &AppHandle) -> Result<(), String> {
    let (active, url) = {
        let st = app.state::<AppState>();
        let mut b = st.browser.lock();
        if b.split.is_some() {
            b.split = None;
            drop(b);
            layout(app);
            emit_tabs(app);
            focus_active(app);
            return Ok(());
        }
        let t = b.active_tab().ok_or("no tab")?;
        (t.id, t.snapshot_of.clone().unwrap_or_else(|| t.url.clone()))
    };
    let url = if url.is_empty() || (is_app_url(&url) && !url.contains("rbdoc")) {
        None
    } else {
        Some(url)
    };
    let right = create_tab(app, url, true)?;
    {
        let st = app.state::<AppState>();
        let mut b = st.browser.lock();
        b.split = Some((active, right));
        b.active = Some(right);
    }
    layout(app);
    emit_tabs(app);
    Ok(())
}

pub fn split_swap(app: &AppHandle) {
    {
        let st = app.state::<AppState>();
        let mut b = st.browser.lock();
        if let Some((l, r)) = b.split {
            b.split = Some((r, l));
        }
    }
    layout(app);
    emit_tabs(app);
}

/// You clicked inside a pane: it becomes the active tab (toolbar follows it).
pub fn pane_focused(app: &AppHandle, label: &str) {
    let changed = {
        let st = app.state::<AppState>();
        let mut b = st.browser.lock();
        let Some(id) = b.tabs.iter().find(|t| t.label == label).map(|t| t.id) else {
            return;
        };
        match b.split {
            Some((l, r)) if (id == l || id == r) && b.active != Some(id) => {
                b.active = Some(id);
                true
            }
            _ => false,
        }
    };
    if changed {
        emit_tabs(app);
    }
}

pub fn emit_tabs(app: &AppHandle) {
    let st = app.state::<AppState>();
    let payload = {
        let b = st.browser.lock();
        TabsPayload {
            tabs: b.tabs.clone(),
            active: b.active,
            split: b.split.map(|(l, r)| [l, r]),
        }
    };
    // Remember open tabs for "restore session" (skip document previews: they are in-memory).
    let session = crate::settings::Session {
        urls: payload
            .tabs
            .iter()
            .filter(|t| t.snapshot_of.is_some() || !t.url.contains("rbdoc"))
            .map(|t| match &t.snapshot_of {
                Some(live) => live.clone(),
                None if is_app_url(&t.url) => String::new(),
                None => t.url.clone(),
            })
            .collect(),
        active: payload
            .active
            .and_then(|id| payload.tabs.iter().position(|t| t.id == id))
            .unwrap_or(0),
    };
    if let Ok(json) = serde_json::to_string(&session) {
        let mut last = st.last_session.lock();
        if *last != json {
            *last = json;
            let path = st.dirs.config.join("session.json");
            std::thread::spawn(move || {
                let _ = crate::settings::save_json(&path, &session);
            });
        }
    }
    let _ = app.emit_to(UI_LABEL, "tabs", payload);
}

fn focus_label(app: &AppHandle, label: &str) {
    if let Some(wv) = app.get_webview(label) {
        let _ = wv.set_focus();
    }
}

pub fn focus_active(app: &AppHandle) {
    let label = app
        .state::<AppState>()
        .browser
        .lock()
        .active_tab()
        .map(|t| t.label.clone());
    if let Some(l) = label {
        focus_label(app, &l);
    }
}

pub fn focus_ui(app: &AppHandle, action: &str) {
    focus_label(app, UI_LABEL);
    let _ = app.emit_to(
        UI_LABEL,
        "ui-action",
        serde_json::json!({ "action": action }),
    );
}

// ------------------------------------------------------------------ webview creation

fn content_builder(app: &AppHandle, label: &str, url: WebviewUrl) -> WebviewBuilder<Wry> {
    let st = app.state::<AppState>();
    let script = crate::content::build_content_script(&st.settings.read());
    let nav_app = app.clone();
    let nav_label = label.to_string();
    let load_app = app.clone();
    let dl_app = app.clone();
    #[allow(unused_mut)]
    let mut builder = WebviewBuilder::new(label, url)
        .initialization_script(script)
        .zoom_hotkeys_enabled(true)
        .devtools(true)
        .on_navigation(move |u| allow_navigation(&nav_app, &nav_label, u))
        .on_page_load(move |wv, payload| on_page_load(&load_app, wv, payload))
        .on_download(move |wv, ev| crate::downloads::handle(&dl_app, wv, ev));
    #[cfg(windows)]
    {
        builder = builder.additional_browser_args(&st.session_args);
    }
    if let Some(dir) = &st.dirs.webview {
        builder = builder.data_directory(dir.clone()); // portable profile
    }
    builder
}

/// An invisible webview (ScrapBook in-depth capture). The caller closes it.
pub fn create_hidden_webview(
    app: &AppHandle,
    label: &str,
    url: WebviewUrl,
) -> Result<Webview, String> {
    let wv = create_webview_ex(app, label, url, true)?;
    let _ = wv.hide();
    Ok(wv)
}

fn create_webview(app: &AppHandle, label: &str, url: WebviewUrl) -> Result<Webview, String> {
    create_webview_ex(app, label, url, false)
}

/// `background`: pre-loaded / live-loading webviews must not take keyboard focus.
fn create_webview_ex(
    app: &AppHandle,
    label: &str,
    url: WebviewUrl,
    background: bool,
) -> Result<Webview, String> {
    let window = app
        .get_window(MAIN_WINDOW)
        .ok_or_else(|| "main window is gone".to_string())?;
    let (w, h) = window_logical_size(&window);
    let top = app.state::<AppState>().browser.lock().ui_height();
    let mut builder = content_builder(app, label, url);
    if background {
        builder = builder.focused(false);
    }
    window
        .add_child(
            builder,
            LogicalPosition::new(0.0, top),
            LogicalSize::new(w, (h - top).max(1.0)),
        )
        .map_err(|e| e.to_string())
}

fn webview_url(url: Option<&str>) -> Result<WebviewUrl, String> {
    match url.map(str::trim).filter(|u| !u.is_empty()) {
        // document previews live on our rbdoc:// protocol and are loaded like external pages
        Some(u) if !is_app_url(u) || u.contains("rbdoc") => Ok(WebviewUrl::External(
            Url::parse(u).map_err(|e| e.to_string())?,
        )),
        _ => Ok(WebviewUrl::App("newtab.html".into())),
    }
}

/// Create a tab. Must NOT run on the main thread (WebView2 deadlock): call from async code.
pub fn create_tab(app: &AppHandle, url: Option<String>, activate: bool) -> Result<u32, String> {
    let wurl = webview_url(url.as_deref())?;
    let (id, label) = {
        let st = app.state::<AppState>();
        let mut b = st.browser.lock();
        let id = b.alloc_id();
        (id, format!("tab-{id}"))
    };
    let wv = create_webview(app, &label, wurl)?;
    {
        let st = app.state::<AppState>();
        let mut b = st.browser.lock();
        let at = b.active_index().map(|i| i + 1).unwrap_or(b.tabs.len());
        b.tabs.insert(
            at,
            Tab {
                id,
                label: label.clone(),
                url: url.clone().unwrap_or_default(),
                title: if url.is_some() {
                    "Loading…".into()
                } else {
                    "New tab".into()
                },
                favicon: None,
                loading: true,
                snapshot_of: None,
                snapshot_saved: None,
                scroll_y: 0.0,
            },
        );
        if activate || b.active.is_none() {
            if let (Some((l, r)), Some(cur)) = (b.split, b.active) {
                b.split = Some(if cur == l { (id, r) } else { (l, id) });
            }
            b.active = Some(id);
        }
    }
    if !activate {
        let _ = wv.hide();
    }
    layout(app);
    emit_tabs(app);
    if activate {
        let _ = wv.set_focus();
    }
    Ok(id)
}

pub fn close_tab(app: &AppHandle, id: u32) -> Result<(), String> {
    let (label, now_empty) = {
        let st = app.state::<AppState>();
        let mut b = st.browser.lock();
        let Some(idx) = b.tabs.iter().position(|t| t.id == id) else {
            return Ok(());
        };
        let tab = b.tabs.remove(idx);
        if b.active == Some(id) {
            let right = b.tabs.get(idx).map(|t| t.id);
            let left = idx.checked_sub(1).and_then(|i| b.tabs.get(i)).map(|t| t.id);
            b.active = right.or(left);
        }
        (tab.label, b.tabs.is_empty())
    };
    if let Some(wv) = app.get_webview(&label) {
        let _ = wv.close();
    }
    cancel_live_load(app, &label);
    if now_empty {
        create_tab(app, None, true)?;
    } else {
        layout(app);
        emit_tabs(app);
        focus_active(app);
    }
    Ok(())
}

pub fn activate_tab(app: &AppHandle, id: u32) {
    {
        let st = app.state::<AppState>();
        let mut b = st.browser.lock();
        if b.tabs.iter().any(|t| t.id == id) {
            if let (Some((l, r)), Some(cur)) = (b.split, b.active) {
                if id != l && id != r {
                    // show the chosen tab in the pane you were using
                    b.split = Some(if cur == l { (id, r) } else { (l, id) });
                }
            }
            b.active = Some(id);
        }
    }
    layout(app);
    emit_tabs(app);
    focus_active(app);
}

pub fn cycle_tab(app: &AppHandle, delta: i32) {
    let next = {
        let st = app.state::<AppState>();
        let b = st.browser.lock();
        let n = b.tabs.len() as i32;
        if n == 0 {
            return;
        }
        let cur = b.active_index().unwrap_or(0) as i32;
        b.tabs[((cur + delta).rem_euclid(n)) as usize].id
    };
    activate_tab(app, next);
}

pub fn active_label(app: &AppHandle) -> Option<String> {
    app.state::<AppState>()
        .browser
        .lock()
        .active_tab()
        .map(|t| t.label.clone())
}

pub fn active_webview(app: &AppHandle) -> Option<Webview> {
    active_label(app).and_then(|l| app.get_webview(&l))
}

/// Run a bookmarklet ("javascript:…") on the page in the active tab, like clicking it
/// on a bookmarks bar. Only ever runs because you clicked it.
pub fn run_bookmarklet(app: &AppHandle, code: &str) -> Result<(), String> {
    let trimmed = code.trim();
    let body = trimmed
        .get(..11)
        .filter(|p| p.eq_ignore_ascii_case("javascript:"))
        .map(|_| &trimmed[11..])
        .ok_or("Not a bookmarklet (it must start with javascript:)")?;
    // bookmarklets are URL-encoded (%7B…); browsers decode them once before running
    let js = crate::util::percent_decode(body);
    let tab = app
        .state::<AppState>()
        .browser
        .lock()
        .active_tab()
        .cloned()
        .ok_or("no tab")?;
    if !is_http(&tab.url) || is_app_url(&tab.url) {
        return Err("Open the web page first, then run the bookmarklet on it.".into());
    }
    let wv = app.get_webview(&tab.label).ok_or("tab is gone")?;
    let _ = wv.set_focus();
    // same as a bookmark click; errors go to the page console (F12)
    wv.eval(format!(
        "try{{\n{js}\n}}catch(e){{console.error('Bookmarklet:',e)}}"
    ))
    .map_err(|e| e.to_string())
}

fn navigate_label(app: &AppHandle, label: &str, url: &str) -> Result<(), String> {
    let parsed = Url::parse(url).map_err(|e| e.to_string())?;
    let wv = app
        .get_webview(label)
        .ok_or_else(|| "tab is gone".to_string())?;
    wv.navigate(parsed).map_err(|e| e.to_string())?;
    {
        let st = app.state::<AppState>();
        let mut b = st.browser.lock();
        if let Some(t) = b.tab_by_label_mut(label) {
            t.url = url.to_string();
            t.loading = true;
        }
    }
    emit_tabs(app);
    let _ = wv.set_focus();
    Ok(())
}

/// Open a URL: reuse a warm (pre-loaded) page if we have one, else load it.
pub async fn open_url(app: &AppHandle, url: &str, new_tab: bool) -> Result<(), String> {
    if adopt_warm(app, url, new_tab) {
        return Ok(());
    }
    if is_http(url) {
        if let Some(meta) = crate::snapshot::find(app, url) {
            let target = if new_tab { None } else { active_label(app) };
            return open_with_snapshot(app, target, url, &meta);
        }
    }
    let active = active_label(app);
    match active {
        Some(label) if !new_tab => navigate_label(app, &label, url),
        _ => create_tab(app, Some(url.to_string()), true).map(|_| ()),
    }
}

// ------------------------------------------------------------------ saved copies (snapshots)

fn label_of(app: &AppHandle, id: u32) -> Option<String> {
    app.state::<AppState>()
        .browser
        .lock()
        .tabs
        .iter()
        .find(|t| t.id == id)
        .map(|t| t.label.clone())
}

fn rbdoc_path(u: &str) -> Option<String> {
    let url = Url::parse(u).ok()?;
    let ours = url.scheme() == "rbdoc" || url.host_str() == Some("rbdoc.localhost");
    ours.then(|| url.path().to_string())
}

fn is_snapshot_url(u: &str) -> bool {
    rbdoc_path(u).is_some_and(|p| p.starts_with("/snap/"))
}

/// Show the saved copy of `url` at once (in tab `label`, or a new tab) and load the live
/// page in a hidden webview. When it has loaded it replaces the copy (see on_page_load).
fn open_with_snapshot(
    app: &AppHandle,
    label: Option<String>,
    url: &str,
    meta: &crate::snapshot::SnapMeta,
) -> Result<(), String> {
    let snap = crate::viewer::doc_url(&format!("snap/{}", meta.id));
    let label = match label {
        Some(l) => {
            navigate_label(app, &l, &snap)?;
            l
        }
        None => {
            let id = create_tab(app, Some(snap), true)?;
            label_of(app, id).ok_or_else(|| "tab is gone".to_string())?
        }
    };
    {
        let st = app.state::<AppState>();
        let mut b = st.browser.lock();
        if let Some(t) = b.tab_by_label_mut(&label) {
            t.snapshot_of = Some(url.to_string());
            t.snapshot_saved = Some(meta.saved_at);
            t.title = meta.title.clone();
            t.scroll_y = 0.0;
        }
    }
    emit_tabs(app);
    start_live_load(app, &label, url)
}

fn start_live_load(app: &AppHandle, tab_label: &str, url: &str) -> Result<(), String> {
    cancel_live_load(app, tab_label);
    let parsed = Url::parse(url).map_err(|e| e.to_string())?;
    let live_label = format!("tab-w{}", short_id());
    let wv = create_webview_ex(app, &live_label, WebviewUrl::External(parsed), true)?;
    let _ = wv.hide();
    app.state::<AppState>().browser.lock().warm.push(WarmEntry {
        key: warm_key(url),
        url: url.to_string(),
        label: live_label,
        title: String::new(),
        favicon: None,
        loaded_at: None,
        swap_into: Some(tab_label.to_string()),
    });
    Ok(())
}

/// Drop the background live load for a tab (tab closed, or you went elsewhere).
fn cancel_live_load(app: &AppHandle, tab_label: &str) {
    let gone: Vec<String> = {
        let st = app.state::<AppState>();
        let mut b = st.browser.lock();
        let mut gone = Vec::new();
        b.warm.retain(|w| {
            let pending = w.swap_into.as_deref() == Some(tab_label);
            if pending {
                gone.push(w.label.clone());
            }
            !pending
        });
        gone
    };
    for l in gone {
        if let Some(wv) = app.get_webview(&l) {
            let _ = wv.close();
        }
    }
}

enum Swap {
    Done {
        new_label: String,
        old_label: String,
        url: String,
        scroll: f64,
        active: bool,
    },
    Drop(String),
    Nothing,
}

/// The live page finished loading in the background: put it in place of the saved copy,
/// at the same scroll position.
fn finish_live_swap(app: &AppHandle, live_label: &str) {
    let result = {
        let st = app.state::<AppState>();
        let mut b = st.browser.lock();
        let overlay = b.overlay;
        let active_id = b.active;
        match b.warm.iter().position(|w| w.label == live_label) {
            None => Swap::Nothing,
            Some(pos) => {
                let target = b.warm[pos].swap_into.clone().unwrap_or_default();
                let tab_ok = b
                    .tabs
                    .iter()
                    .any(|t| t.label == target && t.snapshot_of.is_some());
                let entry = b.warm.remove(pos);
                if !tab_ok {
                    Swap::Drop(entry.label)
                } else {
                    let mut out = Swap::Nothing;
                    if let Some(tab) = b.tabs.iter_mut().find(|t| t.label == target) {
                        tab.label = entry.label.clone();
                        tab.url = entry.url.clone();
                        if !entry.title.is_empty() {
                            tab.title = entry.title.clone();
                        }
                        if entry.favicon.is_some() {
                            tab.favicon = entry.favicon.clone();
                        }
                        tab.loading = entry.loaded_at.is_none();
                        tab.snapshot_of = None;
                        tab.snapshot_saved = None;
                        out = Swap::Done {
                            new_label: entry.label.clone(),
                            old_label: target.clone(),
                            url: entry.url.clone(),
                            scroll: tab.scroll_y,
                            active: active_id == Some(tab.id) && !overlay,
                        };
                    }
                    out
                }
            }
        }
    };
    match result {
        Swap::Nothing => {}
        Swap::Drop(label) => {
            if let Some(wv) = app.get_webview(&label) {
                let _ = wv.close();
            }
        }
        Swap::Done {
            new_label,
            old_label,
            url,
            scroll,
            active,
        } => {
            layout(app);
            if let Some(old) = app.get_webview(&old_label) {
                let _ = old.close();
            }
            emit_tabs(app);
            if let Some(wv) = app.get_webview(&new_label) {
                // the saved copy had a ~28 px banner on top
                let y = (scroll - 28.0).max(0.0) as i64;
                if y > 0 {
                    let _ = wv.eval(format!("window.scrollTo(0,{y})"));
                }
                if active {
                    let _ = wv.set_focus();
                }
            }
            let app2 = app.clone();
            std::thread::spawn(move || app2.state::<AppState>().history.record_visit(&url));
            let _ = app.emit_to(
                UI_LABEL,
                "toast",
                serde_json::json!({ "message": "✓ Live page loaded", "path": null }),
            );
        }
    }
}

fn snapshot_status(app: &AppHandle, tab_label: &str, text: &str) {
    if let (Some(wv), Ok(t)) = (app.get_webview(tab_label), serde_json::to_string(text)) {
        let _ = wv.eval(format!(
            "(function(t){{var e=document.getElementById('ferro-snap-status');if(e)e.textContent=t;}})({t})"
        ));
    }
}

/// "Open live page now" / F5 on a saved copy.
pub fn load_live_now(app: &AppHandle, tab_label: &str) {
    let (pending, live_url) = {
        let st = app.state::<AppState>();
        let b = st.browser.lock();
        (
            b.warm
                .iter()
                .find(|w| w.swap_into.as_deref() == Some(tab_label))
                .map(|w| w.label.clone()),
            b.tabs
                .iter()
                .find(|t| t.label == tab_label)
                .and_then(|t| t.snapshot_of.clone()),
        )
    };
    if let Some(live) = pending {
        // it is already loading in the background: show it right away
        finish_live_swap(app, &live);
        return;
    }
    if let Some(u) = live_url {
        {
            let st = app.state::<AppState>();
            st.live_bypass.lock().insert(tab_label.to_string());
            let mut b = st.browser.lock();
            if let Some(t) = b.tab_by_label_mut(tab_label) {
                t.snapshot_of = None;
                t.snapshot_saved = None;
            }
        }
        let _ = navigate_label(app, tab_label, &u);
    }
}

/// Navigation inside a tab to a page we have a saved copy of?
fn snapshot_candidate(
    app: &AppHandle,
    label: &str,
    url: &Url,
) -> Option<crate::snapshot::SnapMeta> {
    if !is_http(url.as_str()) {
        return None;
    }
    let key = warm_key(url.as_str());
    {
        let st = app.state::<AppState>();
        let b = st.browser.lock();
        let tab = b.tabs.iter().find(|t| t.label == label)?;
        if tab.url.is_empty() || warm_key(&tab.url) == key {
            return None;
        }
        if tab.snapshot_of.as_deref().map(warm_key) == Some(key.clone()) {
            return None;
        }
    }
    crate::snapshot::find(app, url.as_str())
}

// ------------------------------------------------------------------ warm pages

/// If `url` is already pre-loaded, turn that hidden webview into a visible tab. Instant.
fn adopt_warm(app: &AppHandle, url: &str, new_tab: bool) -> bool {
    let key = warm_key(url);
    let (adopted, replaced) = {
        let st = app.state::<AppState>();
        let mut b = st.browser.lock();
        let Some(pos) = b
            .warm
            .iter()
            .position(|w| w.key == key && w.swap_into.is_none())
        else {
            return false;
        };
        let entry = b.warm.remove(pos);
        let id = b.alloc_id();
        let mut insert_at = b.active_index().map(|i| i + 1).unwrap_or(b.tabs.len());
        let mut replaced = None;
        // An empty new-tab page is simply replaced by the warm page.
        if !new_tab {
            if let Some(i) = b.active_index() {
                let u = &b.tabs[i].url;
                let blank = u.is_empty() || (is_app_url(u) && !u.contains("rbdoc"));
                if blank {
                    replaced = Some(b.tabs.remove(i).label);
                    insert_at = i;
                }
            }
        }
        let at = insert_at.min(b.tabs.len());
        b.tabs.insert(
            at,
            Tab {
                id,
                label: entry.label.clone(),
                url: entry.url.clone(),
                title: if entry.title.is_empty() {
                    entry.url.clone()
                } else {
                    entry.title.clone()
                },
                favicon: entry.favicon.clone(),
                loading: entry.loaded_at.is_none(),
                snapshot_of: None,
                snapshot_saved: None,
                scroll_y: 0.0,
            },
        );
        b.active = Some(id);
        (entry, replaced)
    };
    warm_opened_toast(app, adopted.loaded_at);
    if let Some(old) = replaced {
        if let Some(wv) = app.get_webview(&old) {
            let _ = wv.close();
        }
    }
    layout(app);
    emit_tabs(app);
    focus_label(app, &adopted.label);
    app.state::<AppState>().history.record_visit(&adopted.url);
    // Pre-load a fresh copy for next time.
    schedule_rewarm(app);
    true
}

fn warm_opened_toast(app: &AppHandle, loaded_at: Option<std::time::Instant>) {
    let msg = match loaded_at {
        Some(t) => {
            let mins = t.elapsed().as_secs() / 60;
            if mins == 0 {
                "⚡ Opened instantly from the pre-loaded copy (under a minute old). F5 = reload."
                    .to_string()
            } else {
                format!(
                    "⚡ Opened instantly from the pre-loaded copy ({mins} min old). F5 = reload."
                )
            }
        }
        None => "⚡ This page was already loading in the background.".to_string(),
    };
    let _ = app.emit_to(
        UI_LABEL,
        "toast",
        serde_json::json!({ "message": msg, "path": null }),
    );
}

fn schedule_rewarm(app: &AppHandle) {
    let app2 = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(45)).await;
        ensure_warm(&app2).await;
    });
}

/// A link INSIDE a page points at a page we have pre-loaded: show the pre-loaded copy
/// in this tab instead of loading it again. Called (synchronously) from on_navigation.
fn should_swap_warm(app: &AppHandle, label: &str, url: &Url) -> bool {
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    let key = warm_key(url.as_str());
    let st = app.state::<AppState>();
    let b = st.browser.lock();
    let Some(tab) = b.tabs.iter().find(|t| t.label == label) else {
        return false; // warm webviews themselves, or a tab still being created
    };
    if tab.url.is_empty() || warm_key(&tab.url) == key {
        return false; // first load of a new tab, or a reload of the same page
    }
    b.warm
        .iter()
        .any(|w| w.key == key && w.loaded_at.is_some() && w.swap_into.is_none())
}

/// Put the pre-loaded webview for `url` into the tab that was showing `label`.
fn swap_warm_into(app: &AppHandle, label: &str, url: &str) {
    let key = warm_key(url);
    let swapped = {
        let st = app.state::<AppState>();
        let mut b = st.browser.lock();
        let Some(pos) = b
            .warm
            .iter()
            .position(|w| w.key == key && w.swap_into.is_none())
        else {
            return;
        };
        if !b.tabs.iter().any(|t| t.label == label) {
            return;
        }
        let entry = b.warm.remove(pos);
        if let Some(tab) = b.tabs.iter_mut().find(|t| t.label == label) {
            tab.label = entry.label.clone();
            tab.url = entry.url.clone();
            tab.title = if entry.title.is_empty() {
                entry.url.clone()
            } else {
                entry.title.clone()
            };
            tab.favicon = entry.favicon.clone();
            tab.loading = false;
            tab.snapshot_of = None;
            tab.snapshot_saved = None;
        }
        entry
    };
    if let Some(old) = app.get_webview(label) {
        let _ = old.close();
    }
    cancel_live_load(app, label);
    layout(app);
    emit_tabs(app);
    focus_label(app, &swapped.label);
    warm_opened_toast(app, swapped.loaded_at);
    app.state::<AppState>().history.record_visit(&swapped.url);
    schedule_rewarm(app);
}

/// Which pages to keep pre-loaded:
///   1. favourites marked ⚡ (always, even if also open in a tab)
///   2. intranet pages you open often — slow ones (≥ 3 s) first, also when open in a tab
/// Never pages whose address looks like an action (logout, delete, ...).
fn warm_targets(app: &AppHandle) -> Vec<String> {
    let st = app.state::<AppState>();
    let (count, trusted, skip) = {
        let s = st.settings.read();
        (
            s.warm_tab_count as usize,
            s.trusted_hosts.clone(),
            s.crawl_skip_patterns
                .iter()
                .map(|p| p.trim().to_ascii_lowercase())
                .filter(|p| !p.is_empty())
                .collect::<Vec<_>>(),
        )
    };
    if count == 0 {
        return vec![];
    }
    let open: Vec<String> = st
        .browser
        .lock()
        .tabs
        .iter()
        .map(|t| warm_key(&t.url))
        .collect();
    let mut out: Vec<String> = Vec::new();
    let push = |u: String, out: &mut Vec<String>, skip_if_open: bool| {
        let k = warm_key(&u);
        if is_http(&u)
            && !(skip_if_open && open.contains(&k))
            && !out.iter().any(|x| warm_key(x) == k)
        {
            out.push(u);
        }
    };
    for f in st.favorites.read().iter().filter(|f| f.warm) {
        push(f.target.clone(), &mut out, false);
    }
    let mut frequent: Vec<_> = st
        .history
        .top_sites(60)
        .into_iter()
        .filter(|h| h.visits >= 2 && is_intranet_host(&h.host, &trusted))
        // huge pages (e.g. a 200k-element report = ~650 MB RAM) get a saved copy instead
        .filter(|h| h.nodes <= 60_000)
        .filter(|h| {
            let lower = h.url.to_ascii_lowercase();
            !skip.iter().any(|p| lower.contains(p.as_str())) && !lower.contains("login")
        })
        .collect();
    frequent.sort_by_key(|h| if h.load_ms >= 3000 { 0 } else { 1 }); // stable: keeps frecency order
    for h in frequent {
        if out.len() >= count {
            break;
        }
        let slow = h.load_ms >= 3000;
        push(h.url, &mut out, !slow);
    }
    out.truncate(count);
    out
}

/// Make the set of hidden pre-loaded webviews match the wanted set.
pub async fn ensure_warm(app: &AppHandle) {
    let wanted = warm_targets(app);
    let wanted_keys: Vec<String> = wanted.iter().map(|u| warm_key(u)).collect();
    let (stale, missing) = {
        let st = app.state::<AppState>();
        let mut b = st.browser.lock();
        let mut stale = Vec::new();
        b.warm.retain(|w| {
            let keep = w.swap_into.is_some() || wanted_keys.contains(&w.key);
            if !keep {
                stale.push(w.label.clone());
            }
            keep
        });
        let have: Vec<String> = b.warm.iter().map(|w| w.key.clone()).collect();
        let missing: Vec<String> = wanted
            .into_iter()
            .filter(|u| !have.contains(&warm_key(u)))
            .collect();
        (stale, missing)
    };
    for label in stale {
        if let Some(wv) = app.get_webview(&label) {
            let _ = wv.close();
        }
    }
    for url in missing {
        let Ok(parsed) = Url::parse(&url) else {
            continue;
        };
        let label = format!("tab-w{}", short_id());
        match create_webview_ex(app, &label, WebviewUrl::External(parsed), true) {
            Ok(wv) => {
                let _ = wv.hide();
                let st = app.state::<AppState>();
                st.browser.lock().warm.push(WarmEntry {
                    key: warm_key(&url),
                    url: url.clone(),
                    label,
                    title: String::new(),
                    favicon: None,
                    loaded_at: None,
                    swap_into: None,
                });
            }
            Err(e) => eprintln!("warm page {url} failed: {e}"),
        }
        // don't fight the page you are looking at for CPU
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
}

/// Background loop: keep warm pages fresh (and re-indexed) every N minutes.
pub fn start_warm_loop(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(3)).await;
        ensure_warm(&app).await;
        loop {
            let minutes = app
                .state::<AppState>()
                .settings
                .read()
                .warm_refresh_minutes
                .max(1);
            tokio::time::sleep(Duration::from_secs(minutes as u64 * 60)).await;
            let labels: Vec<String> = app
                .state::<AppState>()
                .browser
                .lock()
                .warm
                .iter()
                .map(|w| w.label.clone())
                .collect();
            for l in labels {
                if let Some(wv) = app.get_webview(&l) {
                    let _ = wv.reload();
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            ensure_warm(&app).await;
        }
    });
}

// ------------------------------------------------------------------ hooks

fn allow_navigation(app: &AppHandle, label: &str, url: &Url) -> bool {
    // "Open live page now" in the saved-copy banner
    if rbdoc_path(url.as_str()).is_some_and(|p| p.starts_with("/live/")) {
        let (app, label) = (app.clone(), label.to_string());
        tauri::async_runtime::spawn(async move { load_live_now(&app, &label) });
        return false;
    }
    // you asked for the live page (F5 / "open live page now"): no shortcuts
    if app.state::<AppState>().live_bypass.lock().remove(label) {
        return true;
    }
    if should_swap_warm(app, label, url) {
        let (app, label, url) = (app.clone(), label.to_string(), url.to_string());
        tauri::async_runtime::spawn(async move { swap_warm_into(&app, &label, &url) });
        return false;
    }
    if let Some(meta) = snapshot_candidate(app, label, url) {
        let (app, label, url) = (app.clone(), label.to_string(), url.to_string());
        tauri::async_runtime::spawn(async move {
            if let Err(e) = open_with_snapshot(&app, Some(label), &url, &meta) {
                eprintln!("saved copy failed: {e}");
            }
        });
        return false;
    }
    if url.scheme() == "file" {
        // A page tried to navigate to a local / network path: route it through the
        // launcher (asks you unless the page's host is trusted).
        let app = app.clone();
        let raw = url.to_string();
        let label = label.to_string();
        tauri::async_runtime::spawn(async move {
            // look up the page's URL off the main thread
            let origin = app.get_webview(&label).and_then(|w| w.url().ok());
            crate::launcher::request_from_page(app, origin, raw).await;
        });
        return false;
    }
    true
}

fn on_page_load(app: &AppHandle, wv: Webview, payload: PageLoadPayload<'_>) {
    let url = payload.url().clone();
    let url_s = url.to_string();
    let finished = matches!(payload.event(), PageLoadEvent::Finished);
    let label = wv.label().to_string();
    if label.starts_with("tab-s") {
        // ScrapBook's invisible capture tabs
        if finished {
            crate::scrapbook::page_loaded(app, &label);
        }
        return;
    }
    let mut left_snapshot = false;
    // (tab label the live page should replace, did it end on the page we asked for?)
    let mut live_done: Option<(String, bool)> = None;
    let is_tab = {
        let st = app.state::<AppState>();
        let mut b = st.browser.lock();
        match b.tab_by_label_mut(&label) {
            Some(t) => {
                t.url = url_s.clone();
                t.loading = !finished;
                if t.snapshot_of.is_some() && !is_snapshot_url(&url_s) {
                    // you clicked away from the saved copy
                    t.snapshot_of = None;
                    t.snapshot_saved = None;
                    left_snapshot = true;
                }
                true
            }
            None => {
                if let Some(w) = b.warm.iter_mut().find(|w| w.label == label) {
                    if finished {
                        w.loaded_at = Some(std::time::Instant::now());
                        if let Some(target) = &w.swap_into {
                            // same page, or the same report path with other parameters
                            // (e.g. the server added ?vslid=...): good enough to swap in
                            let same = warm_key(&url_s) == w.key
                                || Url::parse(&w.url).is_ok_and(|want| {
                                    crate::util::same_origin(&want, &url)
                                        && want.path() == url.path()
                                });
                            live_done = Some((target.clone(), same));
                        }
                    }
                }
                false
            }
        }
    };
    if left_snapshot {
        let (app2, l) = (app.clone(), label.clone());
        tauri::async_runtime::spawn(async move { cancel_live_load(&app2, &l) });
    }
    if let Some((target, same_page)) = live_done {
        if same_page {
            let (app2, l) = (app.clone(), label.clone());
            tauri::async_runtime::spawn(async move { finish_live_swap(&app2, &l) });
        } else if !matches!(url.scheme(), "http" | "https") {
            snapshot_status(
                app,
                &target,
                "The server could not be reached, so you are seeing the saved copy.",
            );
        } else {
            snapshot_status(
                app,
                &target,
                "The live page is asking you to sign in. Click “Open live page now”.",
            );
        }
    }
    if is_tab {
        emit_tabs(app);
    }
    if finished {
        if is_tab && is_http(&url_s) {
            let (app2, u) = (app.clone(), url_s.clone());
            std::thread::spawn(move || app2.state::<AppState>().history.record_visit(&u));
        }
        crate::autologin::on_page_finished(app, &wv, &url);
    }
}

// ------------------------------------------------------------------ address bar

pub enum Input {
    Url(String),
    Path(String),
    Favorite(String),
    Search(String),
}

pub fn classify_input(app: &AppHandle, input: &str) -> Input {
    let s = input.trim();
    if let Some(rest) = s.strip_prefix("? ") {
        return Input::Search(rest.trim().to_string()); // "Search the web for ..." suggestion
    }
    let st = app.state::<AppState>();
    if let Some(f) = st
        .favorites
        .read()
        .iter()
        .find(|f| !f.keyword.trim().is_empty() && f.keyword.trim().eq_ignore_ascii_case(s))
    {
        return Input::Favorite(f.id.clone());
    }
    if crate::launcher::looks_like_path(s) {
        return Input::Path(s.to_string());
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Input::Url(s.to_string());
    }
    if s.contains(char::is_whitespace) || s.is_empty() {
        return Input::Search(s.to_string());
    }
    let host = s.split(['/', '?', '#']).next().unwrap_or(s);
    let host_only = host.split(':').next().unwrap_or(host);
    let trusted = host_matches(&st.settings.read().trusted_hosts, host_only);
    if trusted || st.history.known_host(host_only) {
        // intranet hosts are often plain http and single-label ("wiki", "hr")
        return Input::Url(format!("http://{s}"));
    }
    if let Some((_, port)) = host.split_once(':') {
        if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) {
            return Input::Url(format!("http://{s}")); // server:8080
        }
    }
    if looks_like_url_host(host) {
        return Input::Url(format!("https://{s}"));
    }
    Input::Search(s.to_string())
}

pub fn search_url(app: &AppHandle, q: &str) -> String {
    let engine = app
        .state::<AppState>()
        .settings
        .read()
        .search_engine
        .clone();
    if engine.contains("%s") {
        engine.replace("%s", &url_encode(q))
    } else {
        format!("https://duckduckgo.com/?q={}", url_encode(q))
    }
}

// ------------------------------------------------------------------ startup

pub fn init_window(app: &AppHandle) -> Result<(), String> {
    let window = tauri::window::WindowBuilder::new(app, MAIN_WINDOW)
        .title("Ferro Browser")
        .inner_size(1400.0, 900.0)
        .min_inner_size(640.0, 400.0)
        .build()
        .map_err(|e| e.to_string())?;
    let (w, _h) = window_logical_size(&window);

    #[allow(unused_mut)]
    let mut ui = WebviewBuilder::new(UI_LABEL, WebviewUrl::App("index.html".into()));
    #[cfg(windows)]
    {
        let args = app.state::<AppState>().session_args.clone();
        ui = ui.additional_browser_args(&args);
    }
    if let Some(dir) = app.state::<AppState>().dirs.webview.clone() {
        ui = ui.data_directory(dir);
    }
    window
        .add_child(
            ui,
            LogicalPosition::new(0.0, 0.0),
            LogicalSize::new(w, UI_HEIGHT),
        )
        .map_err(|e| e.to_string())?;

    let handle = app.clone();
    window.on_window_event(move |event| {
        if matches!(
            event,
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. }
        ) {
            layout(&handle);
        }
    });

    // Open tabs (restore last session or the home page), then start warming pages.
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let (restore, home, session) = {
            let st = handle.state::<AppState>();
            let s = st.settings.read();
            let session: crate::settings::Session =
                crate::settings::load_json(&st.dirs.config.join("session.json"));
            (s.restore_session, s.home_page.clone(), session)
        };
        let mut opened: Vec<u32> = Vec::new();
        if restore && !session.urls.is_empty() {
            // each new tab is inserted after the active one, so open them in order as active
            for u in session.urls.iter().take(15) {
                let url = if u.is_empty() { None } else { Some(u.clone()) };
                if let Ok(id) = create_tab(&handle, url, true) {
                    opened.push(id);
                }
            }
            if let Some(id) = opened.get(session.active.min(opened.len().saturating_sub(1))) {
                activate_tab(&handle, *id);
            }
        }
        if opened.is_empty() {
            let url = if home.trim().is_empty() {
                None
            } else {
                Some(home)
            };
            if let Err(e) = create_tab(&handle, url, true) {
                eprintln!("could not open first tab: {e}");
            }
        }
        start_warm_loop(handle.clone());
    });
    Ok(())
}
