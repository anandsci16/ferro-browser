//! Anand Browser — a simple, light web browser.
//!
//! * Tabs, address bar, back / forward / reload / home. No add-ons.
//! * ☆ bookmarks the page; the bookmarks bar opens them (right-click: rename / delete).
//! * Closing the window does not quit: the browser keeps running in the background (Task
//!   Manager → Background processes; end it there). No tray icon. Ctrl+Alt+A brings it back
//!   from any program (and hides it again), so does starting it again.
//! * "Start with Windows" (⏻ on the bookmarks bar) starts it hidden at sign-in, without
//!   loading any page until you open it (listed in Task Manager → Startup apps).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::webview::{PageLoadEvent, WebviewBuilder};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Url, Webview, WebviewUrl, Window,
    WindowEvent,
};

const MAIN: &str = "main";
const UI: &str = "ui";
/// tab strip (36) + address bar (42) + bookmarks bar (28)
const BAR: f64 = 106.0;
const SEARCH: &str = "https://www.google.com/search?q=";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Tab {
    id: u32,
    label: String,
    url: String,
    title: String,
    loading: bool,
}

#[derive(Default)]
struct Inner {
    tabs: Vec<Tab>,
    active: Option<u32>,
    next: u32,
    /// pages are loaded only once the window is first shown
    started: bool,
    closed: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Session {
    urls: Vec<String>,
    active: usize,
    home: String,
    /// intranet names you have visited (e.g. "vma"), so typing "vma" opens http://vma/
    hosts: Vec<String>,
    bookmarks: Vec<Bookmark>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct Bookmark {
    title: String,
    url: String,
}

struct Browser {
    inner: Mutex<Inner>,
    session: Mutex<Session>,
    path: PathBuf,
}

fn b(app: &AppHandle) -> tauri::State<'_, Browser> {
    app.state::<Browser>()
}

// ------------------------------------------------------------------ session

fn save_session(app: &AppHandle) {
    let st = b(app);
    let (urls, active) = {
        let i = st.inner.lock().unwrap();
        let urls: Vec<String> = i.tabs.iter().map(|t| t.url.clone()).collect();
        let active = i
            .active
            .and_then(|a| i.tabs.iter().position(|t| t.id == a))
            .unwrap_or(0);
        (urls, active)
    };
    let mut s = st.session.lock().unwrap();
    if !urls.is_empty() {
        s.urls = urls;
        s.active = active;
    }
    if let Some(dir) = st.path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_string_pretty(&*s) {
        let _ = std::fs::write(&st.path, json);
    }
}

fn home(app: &AppHandle) -> String {
    let h = b(app).session.lock().unwrap().home.clone();
    if h.trim().is_empty() {
        "about:blank".into()
    } else {
        h
    }
}

// ------------------------------------------------------------------ tabs

fn emit_tabs(app: &AppHandle) {
    let (tabs, active, title) = {
        let st = b(app);
        let i = st.inner.lock().unwrap();
        let title = i
            .active
            .and_then(|a| i.tabs.iter().find(|t| t.id == a))
            .map(|t| t.title.clone())
            .unwrap_or_default();
        (i.tabs.clone(), i.active, title)
    };
    let _ = app.emit_to(
        UI,
        "tabs",
        serde_json::json!({ "tabs": tabs, "active": active }),
    );
    if let Some(w) = app.get_window(MAIN) {
        let _ = w.set_title(&if title.is_empty() {
            "Anand Browser".to_string()
        } else {
            format!("{title} – Anand Browser")
        });
    }
}

fn logical_size(w: &Window) -> (f64, f64) {
    match (w.inner_size(), w.scale_factor()) {
        (Ok(s), Ok(f)) if f > 0.0 => (s.width as f64 / f, s.height as f64 / f),
        _ => (1280.0, 820.0),
    }
}

/// Bar on top, the active tab below it, all other tabs hidden.
fn layout(app: &AppHandle) {
    let Some(w) = app.get_window(MAIN) else {
        return;
    };
    let (width, height) = logical_size(&w);
    if let Some(ui) = app.get_webview(UI) {
        let _ = ui.set_position(LogicalPosition::new(0.0, 0.0));
        let _ = ui.set_size(LogicalSize::new(width, BAR));
    }
    let (labels, active) = {
        let st = b(app);
        let i = st.inner.lock().unwrap();
        let active = i
            .active
            .and_then(|a| i.tabs.iter().find(|t| t.id == a))
            .map(|t| t.label.clone());
        (
            i.tabs.iter().map(|t| t.label.clone()).collect::<Vec<_>>(),
            active,
        )
    };
    for l in labels {
        if let Some(wv) = app.get_webview(&l) {
            if Some(&l) == active.as_ref() {
                let _ = wv.set_position(LogicalPosition::new(0.0, BAR));
                let _ = wv.set_size(LogicalSize::new(width, (height - BAR).max(50.0)));
                let _ = wv.show();
            } else {
                let _ = wv.hide();
            }
        }
    }
}

fn to_url(s: &str) -> Url {
    Url::parse(s).unwrap_or_else(|_| Url::parse("about:blank").expect("about:blank"))
}

fn create_tab(app: &AppHandle, url: Option<String>, activate: bool) -> Result<u32, String> {
    let w = app.get_window(MAIN).ok_or("no window")?;
    let url = url.unwrap_or_else(|| home(app));
    let (id, label) = {
        let st = b(app);
        let mut i = st.inner.lock().unwrap();
        i.next += 1;
        let id = i.next;
        let tab = Tab {
            id,
            label: format!("tab-{id}"),
            url: url.clone(),
            title: String::new(),
            loading: url != "about:blank",
        };
        // new tabs open next to the current one
        let pos = i
            .active
            .and_then(|a| i.tabs.iter().position(|t| t.id == a))
            .map(|p| p + 1)
            .unwrap_or(i.tabs.len());
        i.tabs.insert(pos, tab);
        (id, format!("tab-{id}"))
    };
    let load_app = app.clone();
    let builder = WebviewBuilder::new(&label, WebviewUrl::External(to_url(&url)))
        .initialization_script(PAGE_JS)
        .zoom_hotkeys_enabled(true)
        .on_page_load(move |wv, payload| {
            let started = matches!(payload.event(), PageLoadEvent::Started);
            page_loaded(&load_app, &wv, payload.url().as_str(), started);
        });
    let (width, height) = logical_size(&w);
    let wv = w
        .add_child(
            builder,
            LogicalPosition::new(0.0, BAR),
            LogicalSize::new(width, (height - BAR).max(50.0)),
        )
        .map_err(|e| e.to_string())?;
    if activate {
        show_tab(app, id);
        if url == "about:blank" {
            focus_address(app);
        }
    } else {
        let _ = wv.hide();
        emit_tabs(app);
    }
    Ok(id)
}

fn show_tab(app: &AppHandle, id: u32) {
    let label = {
        let st = b(app);
        let mut i = st.inner.lock().unwrap();
        if !i.tabs.iter().any(|t| t.id == id) {
            return;
        }
        i.active = Some(id);
        format!("tab-{id}")
    };
    layout(app);
    emit_tabs(app);
    if let Some(wv) = app.get_webview(&label) {
        let _ = wv.set_focus();
    }
}

fn remove_tab(app: &AppHandle, id: u32) {
    let (next, empty) = {
        let st = b(app);
        let mut i = st.inner.lock().unwrap();
        let Some(pos) = i.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        let t = i.tabs.remove(pos);
        if t.url != "about:blank" {
            i.closed.push(t.url);
        }
        let next = if i.active == Some(id) {
            i.tabs
                .get(pos)
                .or_else(|| i.tabs.get(pos.saturating_sub(1)))
                .map(|t| t.id)
        } else {
            i.active
        };
        i.active = next;
        (next, i.tabs.is_empty())
    };
    if let Some(wv) = app.get_webview(&format!("tab-{id}")) {
        let _ = wv.close();
    }
    if empty {
        let _ = create_tab(app, None, true); // never without a tab
    } else if let Some(n) = next {
        show_tab(app, n);
    }
    save_session(app);
}

fn active_webview(app: &AppHandle) -> Option<Webview> {
    let id = b(app).inner.lock().unwrap().active?;
    app.get_webview(&format!("tab-{id}"))
}

fn page_loaded(app: &AppHandle, wv: &Webview, url: &str, started: bool) {
    let label = wv.label().to_string();
    let url = wv
        .url()
        .map(|u| u.to_string())
        .unwrap_or_else(|_| url.to_string());
    {
        let st = b(app);
        let mut i = st.inner.lock().unwrap();
        if let Some(t) = i.tabs.iter_mut().find(|t| t.label == label) {
            if t.url != url {
                t.title.clear();
            }
            t.url = url.clone();
            t.loading = started;
        }
    }
    if !started {
        // remember intranet names (no dot), so typing just the name works next time
        if let Ok(u) = Url::parse(&url) {
            if let Some(h) = u.host_str() {
                if !h.contains('.') && !h.contains(':') && h != "localhost" {
                    let st = b(app);
                    let mut s = st.session.lock().unwrap();
                    if !s.hosts.iter().any(|x| x.eq_ignore_ascii_case(h)) {
                        s.hosts.push(h.to_lowercase());
                    }
                }
            }
        }
        save_session(app);
    }
    emit_tabs(app);
}

// ------------------------------------------------------------------ address bar

fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// What you typed → a web address (or a search).
fn input_to_url(input: &str, known_hosts: &[String]) -> String {
    let t = input.trim();
    if let Some(q) = t.strip_prefix('?') {
        return format!("{SEARCH}{}", encode(q.trim()));
    }
    if t.contains("://") || t.starts_with("about:") {
        return t.to_string();
    }
    if t.contains(char::is_whitespace) {
        return format!("{SEARCH}{}", encode(t));
    }
    let host = t
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_lowercase();
    let is_ip = host.split('.').count() == 4 && host.split('.').all(|p| p.parse::<u8>().is_ok());
    let intranet = !host.contains('.')
        && (host == "localhost"
            || known_hosts.iter().any(|h| *h == host)
            || t.contains('/')
            || t.contains(':'));
    if is_ip || intranet {
        return format!("http://{t}");
    }
    if host.contains('.') && !host.starts_with('.') && !host.ends_with('.') {
        return format!("https://{t}");
    }
    format!("{SEARCH}{}", encode(t))
}

fn focus_address(app: &AppHandle) {
    if let Some(ui) = app.get_webview(UI) {
        let _ = ui.set_focus();
    }
    let _ = app.emit_to(UI, "focus-address", ());
}

// ------------------------------------------------------------------ window, hotkey, start with Windows

fn create_bar(app: &AppHandle) -> Result<(), String> {
    if app.get_webview(UI).is_some() {
        return Ok(());
    }
    let w = app.get_window(MAIN).ok_or("no window")?;
    let (width, _) = logical_size(&w);
    w.add_child(
        WebviewBuilder::new(UI, WebviewUrl::App("index.html".into())),
        LogicalPosition::new(0.0, 0.0),
        LogicalSize::new(width, BAR),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Load the bar and the tabs of last time (only when the window is first shown).
fn start_pages(app: &AppHandle) {
    let first = {
        let st = b(app);
        let mut i = st.inner.lock().unwrap();
        let first = !i.started;
        i.started = true;
        first
    };
    if !first {
        return;
    }
    let _ = create_bar(app);
    let session = b(app).session.lock().unwrap().clone();
    let mut ids = Vec::new();
    for u in session.urls.iter().take(20) {
        if let Ok(id) = create_tab(app, Some(u.clone()), true) {
            ids.push(id);
        }
    }
    match ids.get(session.active.min(ids.len().saturating_sub(1))) {
        Some(id) => show_tab(app, *id),
        None => {
            let _ = create_tab(app, None, true);
        }
    }
}

fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_window(MAIN) {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
    // creating webviews must not block the main thread
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        start_pages(&app);
        layout(&app);
        if let Some(wv) = active_webview(&app) {
            let _ = wv.set_focus();
        }
    });
}

#[cfg(windows)]
mod autostart {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "Anand Browser";

    fn command() -> String {
        let exe = std::env::current_exe().unwrap_or_default();
        format!("\"{}\" --background", exe.display())
    }

    pub fn is_on() -> bool {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(RUN)
            .and_then(|k| k.get_value::<String, _>(NAME))
            .is_ok()
    }

    pub fn set(on: bool) -> Result<(), String> {
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey(RUN)
            .map_err(|e| e.to_string())?;
        if on {
            key.set_value(NAME, &command()).map_err(|e| e.to_string())
        } else {
            let _ = key.delete_value(NAME);
            Ok(())
        }
    }

    /// The exe was moved: keep the startup entry pointing at it.
    pub fn refresh() {
        if is_on() {
            let _ = set(true);
        }
    }
}

#[cfg(not(windows))]
mod autostart {
    pub fn is_on() -> bool {
        false
    }
    pub fn set(_on: bool) -> Result<(), String> {
        Err("Only on Windows".into())
    }
    pub fn refresh() {}
}

fn quit(app: &AppHandle) {
    save_session(app);
    app.exit(0);
}

/// Ctrl+Alt+A: show the browser (or hide it again when it is in front).
fn toggle_window(app: &AppHandle) {
    let Some(w) = app.get_window(MAIN) else {
        return;
    };
    let visible = w.is_visible().unwrap_or(false);
    let focused = w.is_focused().unwrap_or(false);
    let minimized = w.is_minimized().unwrap_or(false);
    if visible && focused && !minimized {
        save_session(app);
        let _ = w.hide();
    } else {
        show_window(app);
    }
}

fn setup_hotkey(app: &AppHandle) {
    use tauri_plugin_global_shortcut::{
        Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState,
    };
    let main = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyA);
    // if another program already owns Ctrl+Alt+A: Ctrl+Alt+Shift+A
    let spare = Shortcut::new(
        Some(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT),
        Code::KeyA,
    );
    let plugin = tauri_plugin_global_shortcut::Builder::new()
        .with_handler(move |app, shortcut, event| {
            if (shortcut == &main || shortcut == &spare) && event.state() == ShortcutState::Pressed
            {
                toggle_window(app);
            }
        })
        .build();
    if app.plugin(plugin).is_err() {
        return;
    }
    let gs = app.global_shortcut();
    if gs.register(main).is_err() {
        let _ = gs.register(spare);
    }
}

// ------------------------------------------------------------------ commands (browser bar)

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TabsPayload {
    tabs: Vec<Tab>,
    active: Option<u32>,
    home: String,
    bookmarks: Vec<Bookmark>,
    autostart: bool,
}

#[tauri::command]
fn get_tabs(app: AppHandle) -> TabsPayload {
    let st = b(&app);
    let (home, bookmarks) = {
        let s = st.session.lock().unwrap();
        (s.home.clone(), s.bookmarks.clone())
    };
    let i = st.inner.lock().unwrap();
    let payload = TabsPayload {
        tabs: i.tabs.clone(),
        active: i.active,
        home,
        bookmarks,
        autostart: autostart::is_on(),
    };
    payload
}

#[tauri::command]
async fn new_tab(app: AppHandle, url: Option<String>) -> Result<u32, String> {
    let hosts = b(&app).session.lock().unwrap().hosts.clone();
    create_tab(&app, url.map(|u| input_to_url(&u, &hosts)), true)
}

#[tauri::command]
async fn close_tab(app: AppHandle, id: Option<u32>) -> Result<(), String> {
    let id = id.or_else(|| b(&app).inner.lock().unwrap().active);
    if let Some(id) = id {
        remove_tab(&app, id);
    }
    Ok(())
}

#[tauri::command]
async fn activate_tab(app: AppHandle, id: u32) -> Result<(), String> {
    show_tab(&app, id);
    Ok(())
}

fn cycle(app: &AppHandle, step: i32) {
    let next = {
        let st = b(app);
        let i = st.inner.lock().unwrap();
        let n = i.tabs.len() as i32;
        if n == 0 {
            return;
        }
        let pos = i
            .active
            .and_then(|a| i.tabs.iter().position(|t| t.id == a))
            .unwrap_or(0) as i32;
        i.tabs[((pos + step).rem_euclid(n)) as usize].id
    };
    show_tab(app, next);
}

#[tauri::command]
async fn cycle_tab(app: AppHandle, step: i32) -> Result<(), String> {
    cycle(&app, step);
    Ok(())
}

fn tab_number(app: &AppHandle, n: usize) {
    let id = {
        let st = b(app);
        let i = st.inner.lock().unwrap();
        // 9 = the last tab, like other browsers
        if n >= 9 {
            i.tabs.last().map(|t| t.id)
        } else {
            i.tabs.get(n.saturating_sub(1)).map(|t| t.id)
        }
    };
    if let Some(id) = id {
        show_tab(app, id);
    }
}

#[tauri::command]
async fn navigate(app: AppHandle, input: String) -> Result<(), String> {
    if input.trim().is_empty() {
        return Ok(());
    }
    let hosts = b(&app).session.lock().unwrap().hosts.clone();
    let url = input_to_url(&input, &hosts);
    match active_webview(&app) {
        Some(wv) => {
            let u = Url::parse(&url).map_err(|e| e.to_string())?;
            wv.navigate(u).map_err(|e| e.to_string())?;
            let _ = wv.set_focus();
            Ok(())
        }
        None => create_tab(&app, Some(url), true).map(|_| ()),
    }
}

#[tauri::command]
async fn nav(app: AppHandle, action: String) -> Result<(), String> {
    let wv = active_webview(&app).ok_or("no tab")?;
    match action.as_str() {
        "back" => wv.eval("history.back()").map_err(|e| e.to_string())?,
        "forward" => wv.eval("history.forward()").map_err(|e| e.to_string())?,
        "reload" => wv.reload().map_err(|e| e.to_string())?,
        "stop" => wv.eval("window.stop()").map_err(|e| e.to_string())?,
        "home" => wv
            .navigate(to_url(&home(&app)))
            .map_err(|e| e.to_string())?,
        _ => {}
    }
    let _ = wv.set_focus();
    Ok(())
}

/// The page you are on becomes the home page (empty = blank page).
#[tauri::command]
async fn set_home(app: AppHandle, url: String) -> Result<(), String> {
    b(&app).session.lock().unwrap().home = url;
    save_session(&app);
    Ok(())
}

// ------------------------------------------------------------------ bookmarks

fn emit_bookmarks(app: &AppHandle) {
    let list = b(app).session.lock().unwrap().bookmarks.clone();
    let _ = app.emit_to(UI, "bookmarks", list);
}

/// ☆ / Ctrl+D: bookmark the page you are on, or remove it if it is bookmarked.
fn toggle_bookmark_now(app: &AppHandle) {
    let tab = {
        let st = b(app);
        let i = st.inner.lock().unwrap();
        i.active
            .and_then(|a| i.tabs.iter().find(|t| t.id == a).cloned())
    };
    let Some(t) = tab else {
        return;
    };
    if t.url.is_empty() || t.url == "about:blank" {
        return;
    }
    {
        let st = b(app);
        let mut s = st.session.lock().unwrap();
        if let Some(pos) = s.bookmarks.iter().position(|bm| bm.url == t.url) {
            s.bookmarks.remove(pos);
        } else {
            let title = if t.title.trim().is_empty() {
                Url::parse(&t.url)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_string))
                    .unwrap_or_else(|| t.url.clone())
            } else {
                t.title.trim().chars().take(80).collect()
            };
            s.bookmarks.push(Bookmark { title, url: t.url });
        }
    }
    save_session(app);
    emit_bookmarks(app);
}

#[tauri::command]
async fn toggle_bookmark(app: AppHandle) -> Result<(), String> {
    toggle_bookmark_now(&app);
    Ok(())
}

/// Rename / delete / reorder (the whole list comes back from the bar).
#[tauri::command]
async fn save_bookmarks(app: AppHandle, bookmarks: Vec<Bookmark>) -> Result<(), String> {
    let clean: Vec<Bookmark> = bookmarks
        .into_iter()
        .filter(|bm| bm.url.starts_with("http://") || bm.url.starts_with("https://"))
        .take(500)
        .collect();
    b(&app).session.lock().unwrap().bookmarks = clean;
    save_session(&app);
    emit_bookmarks(&app);
    Ok(())
}

#[tauri::command]
async fn open_bookmark(app: AppHandle, url: String, new_tab: bool) -> Result<(), String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Ok(());
    }
    match active_webview(&app) {
        Some(wv) if !new_tab => {
            wv.navigate(Url::parse(&url).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            let _ = wv.set_focus();
            Ok(())
        }
        _ => create_tab(&app, Some(url), !new_tab || active_webview(&app).is_none()).map(|_| ()),
    }
}

/// ⏻ on the bookmarks bar: start hidden with Windows.
#[tauri::command]
async fn set_autostart(on: bool) -> Result<bool, String> {
    autostart::set(on)?;
    Ok(autostart::is_on())
}

#[tauri::command]
async fn reopen_tab(app: AppHandle) -> Result<(), String> {
    let url = b(&app).inner.lock().unwrap().closed.pop();
    if let Some(u) = url {
        create_tab(&app, Some(u), true)?;
    }
    Ok(())
}

// ------------------------------------------------------------------ commands (web pages)

fn tab_of(app: &AppHandle, wv: &Webview) -> bool {
    let label = wv.label();
    b(app)
        .inner
        .lock()
        .unwrap()
        .tabs
        .iter()
        .any(|t| t.label == label)
}

#[tauri::command]
async fn page_title(app: AppHandle, webview: Webview, title: String) -> Result<(), String> {
    let label = webview.label().to_string();
    let mut changed = false;
    {
        let st = b(&app);
        let mut i = st.inner.lock().unwrap();
        if let Some(t) = i.tabs.iter_mut().find(|t| t.label == label) {
            if t.title != title {
                t.title = title.chars().take(300).collect();
                changed = true;
            }
        }
    }
    if changed {
        emit_tabs(&app);
    }
    Ok(())
}

#[tauri::command]
async fn page_key(app: AppHandle, webview: Webview, action: String) -> Result<(), String> {
    if !tab_of(&app, &webview) {
        return Ok(());
    }
    match action.as_str() {
        "new-tab" => {
            create_tab(&app, None, true)?;
        }
        "close-tab" => {
            let id = webview
                .label()
                .trim_start_matches("tab-")
                .parse::<u32>()
                .ok();
            if let Some(id) = id {
                remove_tab(&app, id);
            }
        }
        "reopen" => reopen_tab(app.clone()).await?,
        "address" => focus_address(&app),
        "bookmark" => toggle_bookmark_now(&app),
        "next-tab" => cycle(&app, 1),
        "prev-tab" => cycle(&app, -1),
        a if a.starts_with("tab-") => {
            if let Ok(n) = a[4..].parse::<usize>() {
                tab_number(&app, n);
            }
        }
        _ => {}
    }
    Ok(())
}

#[tauri::command]
async fn page_open(
    app: AppHandle,
    webview: Webview,
    url: String,
    background: bool,
) -> Result<(), String> {
    if !tab_of(&app, &webview) || !(url.starts_with("http://") || url.starts_with("https://")) {
        return Ok(());
    }
    create_tab(&app, Some(url), !background).map(|_| ())
}

// ------------------------------------------------------------------ the page script

/// Runs in every page: reports the title, forwards Ctrl+T / Ctrl+W / Ctrl+L / Ctrl+Tab,
/// and opens "new window" links in a new tab.
const PAGE_JS: &str = r#"
(function () {
  if (window.top !== window.self || window.__anand) return;
  window.__anand = true;
  function call(c, a) {
    try { var I = window.__TAURI_INTERNALS__; if (I) I.invoke(c, a || {}).catch(function () {}); } catch (e) {}
  }
  var last = null;
  function title() { var t = document.title || ''; if (t !== last) { last = t; call('page_title', { title: t }); } }
  document.addEventListener('DOMContentLoaded', title);
  window.addEventListener('load', title);
  setInterval(title, 1500);
  window.addEventListener('keydown', function (e) {
    var k = (e.key || '').toLowerCase(), a = null;
    if ((e.ctrlKey || e.metaKey) && !e.altKey) {
      if (k === 't') a = e.shiftKey ? 'reopen' : 'new-tab';
      else if (k === 'w') a = 'close-tab';
      else if (k === 'l') a = 'address';
      else if (k === 'd' && !e.shiftKey) a = 'bookmark';
      else if (k === 'tab') a = e.shiftKey ? 'prev-tab' : 'next-tab';
      else if (!e.shiftKey && k >= '1' && k <= '9') a = 'tab-' + k;
    } else if (e.altKey && !e.ctrlKey && k === 'd') a = 'address';
    else if (k === 'f6') a = 'address';
    if (a) { e.preventDefault(); e.stopPropagation(); call('page_key', { action: a }); }
  }, true);
  function linkOf(e) { var t = e.target; return t && t.closest ? t.closest('a[href]') : null; }
  document.addEventListener('click', function (e) {
    if (e.defaultPrevented || e.button !== 0) return;
    var a = linkOf(e);
    if (!a || !/^https?:/i.test(a.href)) return;
    var bg = e.ctrlKey || e.metaKey;
    if (bg || (a.target || '').toLowerCase() === '_blank') {
      e.preventDefault();
      call('page_open', { url: a.href, background: bg });
    }
  });
  document.addEventListener('auxclick', function (e) {
    if (e.button !== 1) return;
    var a = linkOf(e);
    if (a && /^https?:/i.test(a.href)) { e.preventDefault(); call('page_open', { url: a.href, background: true }); }
  });
  var realOpen = window.open;
  window.open = function (u) {
    try {
      if (u && String(u) !== 'about:blank') {
        var abs = new URL(String(u), location.href).href;
        if (/^https?:/i.test(abs)) { call('page_open', { url: abs, background: false }); return null; }
      }
    } catch (e) {}
    return realOpen.apply(window, arguments);
  };
})();
"#;

// ------------------------------------------------------------------ start

fn main() {
    let background = std::env::args().any(|a| a == "--background");
    tauri::Builder::default()
        // starting it again (or from the Start menu) brings the running browser back
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            show_window(app);
            if let Some(url) = args.iter().skip(1).find(|a| a.starts_with("http")) {
                let app = app.clone();
                let url = url.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = create_tab(&app, Some(url), true);
                });
            }
        }))
        .invoke_handler(tauri::generate_handler![
            get_tabs,
            new_tab,
            close_tab,
            activate_tab,
            cycle_tab,
            navigate,
            nav,
            set_home,
            reopen_tab,
            toggle_bookmark,
            save_bookmarks,
            open_bookmark,
            set_autostart,
            page_title,
            page_key,
            page_open
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            let path = handle
                .path()
                .app_config_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("AnandBrowser"))
                .join("session.json");
            let session: Session = std::fs::read_to_string(&path)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            app.manage(Browser {
                inner: Mutex::new(Inner::default()),
                session: Mutex::new(session),
                path,
            });
            autostart::refresh();

            let window = tauri::window::WindowBuilder::new(app, MAIN)
                .title("Anand Browser")
                .inner_size(1280.0, 820.0)
                .min_inner_size(500.0, 300.0)
                .visible(!background)
                .build()?;
            let h = handle.clone();
            let w2 = window.clone();
            window.on_window_event(move |event| match event {
                // closing only hides it: it keeps running in the background
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    save_session(&h);
                    let _ = w2.hide();
                }
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => layout(&h),
                _ => {}
            });
            setup_hotkey(&handle);
            if !background {
                show_window(&handle);
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Anand Browser");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inputs() {
        let hosts = vec!["vma".to_string()];
        assert_eq!(input_to_url("vma", &hosts), "http://vma");
        assert_eq!(input_to_url("vma/mail.jsp", &[]), "http://vma/mail.jsp");
        assert_eq!(input_to_url("google.com", &[]), "https://google.com");
        assert_eq!(
            input_to_url("192.168.1.10:8080", &[]),
            "http://192.168.1.10:8080"
        );
        assert_eq!(
            input_to_url("boiler pump", &[]),
            format!("{SEARCH}boiler+pump")
        );
        assert_eq!(input_to_url("boiler", &[]), format!("{SEARCH}boiler"));
        assert_eq!(input_to_url("https://x.y/z", &[]), "https://x.y/z");
    }
}
