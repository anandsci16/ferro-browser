//! Commands for the browser UI (and a few for the built-in new-tab page).

use crate::browser::{self, Input, Tab};
use crate::history::HistoryItem;
use crate::indexer::Hit;
use crate::settings::{save_json, FavKind, Favorite, SavedLogin, Settings};
use crate::state::AppState;
use crate::util::{is_http, short_id};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiState {
    pub tabs: Vec<Tab>,
    pub active: Option<u32>,
    pub favorites: Vec<Favorite>,
    pub settings: Settings,
    pub indexed_pages: u64,
    pub split: Option<[u32; 2]>,
}

#[tauri::command]
pub fn get_state(state: State<'_, AppState>) -> UiState {
    let (tabs, active, split) = {
        let b = state.browser.lock();
        (b.tabs.clone(), b.active, b.split.map(|(l, r)| [l, r]))
    };
    UiState {
        tabs,
        active,
        split,
        favorites: state.favorites.read().clone(),
        settings: state.settings.read().clone(),
        indexed_pages: state.indexer.num_docs(),
    }
}

// ------------------------------------------------------------------ tabs & navigation

#[tauri::command]
pub async fn new_tab(app: AppHandle, url: Option<String>) -> Result<(), String> {
    match url {
        Some(u) if !u.trim().is_empty() => browser::open_url(&app, &u, true).await,
        _ => browser::create_tab(&app, None, true).map(|_| ()),
    }
}

#[tauri::command]
pub async fn close_tab(app: AppHandle, id: u32) -> Result<(), String> {
    browser::close_tab(&app, id)
}

#[tauri::command]
pub async fn activate_tab(app: AppHandle, id: u32) -> Result<(), String> {
    browser::activate_tab(&app, id);
    Ok(())
}

#[tauri::command]
pub async fn cycle_tab(app: AppHandle, delta: i32) -> Result<(), String> {
    browser::cycle_tab(&app, delta);
    Ok(())
}

/// What you typed in the address bar: URL, intranet host, folder / program path,
/// favourite keyword, or a search.
#[tauri::command]
pub async fn navigate_input(
    app: AppHandle,
    input: String,
    new_tab: Option<bool>,
) -> Result<(), String> {
    let new_tab = new_tab.unwrap_or(false);
    match browser::classify_input(&app, &input) {
        Input::Favorite(id) => open_favorite_by_id(&app, &id, new_tab).await,
        Input::Path(p) => {
            let path = crate::launcher::parse_target(&p).ok_or("empty path")?;
            crate::launcher::open_user_target(&app, path, "").await
        }
        Input::Url(u) => browser::open_url(&app, &u, new_tab).await,
        Input::Search(q) => {
            if q.is_empty() {
                return Ok(());
            }
            let url = browser::search_url(&app, &q);
            browser::open_url(&app, &url, new_tab).await
        }
    }
}

#[tauri::command]
pub async fn nav_action(app: AppHandle, action: String, tab_id: Option<u32>) -> Result<(), String> {
    // the small per-pane bar in split view names its tab: make it the active one first
    if let Some(id) = tab_id {
        let changed = {
            let st = app.state::<AppState>();
            let mut b = st.browser.lock();
            let ok = b.tabs.iter().any(|t| t.id == id) && b.active != Some(id);
            if ok {
                b.active = Some(id);
            }
            ok
        };
        if changed {
            browser::emit_tabs(&app);
        }
    }
    if action == "home" {
        let home = app.state::<AppState>().settings.read().home_page.clone();
        let target = if home.trim().is_empty() {
            browser::newtab_url()
        } else {
            home
        };
        return browser::open_url(&app, &target, false).await;
    }
    // F5 on a saved copy = show the live page
    let saved_copy = app
        .state::<AppState>()
        .browser
        .lock()
        .active_tab()
        .filter(|t| t.snapshot_of.is_some())
        .map(|t| t.label.clone());
    if let (Some(label), "reload" | "hard-reload") = (&saved_copy, action.as_str()) {
        browser::load_live_now(&app, label);
        return Ok(());
    }
    let Some(wv) = browser::active_webview(&app) else {
        return Ok(());
    };
    match action.as_str() {
        "back" => wv.eval("history.back()").map_err(err),
        "forward" => wv.eval("history.forward()").map_err(err),
        "reload" => wv.reload().map_err(err),
        "hard-reload" => wv.eval("location.reload()").map_err(err),
        "stop" => wv.eval("window.stop()").map_err(err),
        "print" => wv.eval("window.print()").map_err(err),
        "find" => {
            // WebView2 has a built-in find bar on Ctrl+F; focus the page so it gets the key.
            wv.set_focus().map_err(err)
        }
        _ => Ok(()),
    }
}

/// The UI webview expands over the page while a panel / suggestion list is open.
#[tauri::command]
pub async fn set_overlay(app: AppHandle, open: bool) -> Result<(), String> {
    app.state::<AppState>().browser.lock().overlay = open;
    browser::layout(&app);
    if open {
        if let Some(ui) = app.get_webview(browser::UI_LABEL) {
            let _ = ui.set_focus();
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn focus_content(app: AppHandle) -> Result<(), String> {
    browser::focus_active(&app);
    Ok(())
}

// ------------------------------------------------------------------ search & suggestions

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestions {
    pub favorites: Vec<Favorite>,
    pub history: Vec<HistoryItem>,
    pub index: Vec<Hit>,
}

#[tauri::command]
pub async fn suggest(app: AppHandle, query: String) -> Result<Suggestions, String> {
    let q = query.trim().to_string();
    if q.is_empty() {
        return Ok(Suggestions {
            favorites: vec![],
            history: vec![],
            index: vec![],
        });
    }
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let st = app2.state::<AppState>();
        let ql = q.to_lowercase();
        let favorites: Vec<Favorite> = st
            .favorites
            .read()
            .iter()
            .filter(|f| {
                f.name.to_lowercase().contains(&ql)
                    || f.target.to_lowercase().contains(&ql)
                    || (!f.keyword.is_empty() && f.keyword.to_lowercase().starts_with(&ql))
            })
            .take(6)
            .cloned()
            .collect();
        let history = st.history.search(&q, 6);
        let index = st.indexer.search(&q, 10, None).unwrap_or_default();
        Ok(Suggestions {
            favorites,
            history,
            index,
        })
    })
    .await
    .map_err(err)?
}

/// The active tab's address without #fragment (what the index stores), if it's a web page.
fn active_page_url(app: &AppHandle) -> Option<(String, String)> {
    let tab = app
        .state::<AppState>()
        .browser
        .lock()
        .active_tab()
        .cloned()?;
    if !is_http(&tab.url) {
        return None;
    }
    Some((crate::util::normalize_url(&tab.url)?, tab.title))
}

/// scope: "tab" = only the current tab's page and the pages it links to; otherwise everything.
#[tauri::command]
pub async fn search_index(
    app: AppHandle,
    query: String,
    limit: Option<usize>,
    scope: Option<String>,
) -> Result<Vec<Hit>, String> {
    let scope_url = match scope.as_deref() {
        Some("tab") => Some(
            active_page_url(&app)
                .map(|(u, _)| u)
                .ok_or("The current tab is not a web page.")?,
        ),
        _ => None,
    };
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        app2.state::<AppState>().indexer.search(
            &query,
            limit.unwrap_or(50).min(500),
            scope_url.as_deref(),
        )
    })
    .await
    .map_err(err)?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TabIndexInfo {
    pub url: String,
    pub title: String,
    pub page_indexed: bool,
    pub linked_indexed: u64,
}

/// What the index holds for the current tab (shown in the Index panel).
#[tauri::command]
pub async fn tab_index_info(app: AppHandle) -> Result<Option<TabIndexInfo>, String> {
    let Some((url, title)) = active_page_url(&app) else {
        return Ok(None);
    };
    let (page_indexed, linked_indexed) = app.state::<AppState>().indexer.tab_stats(&url);
    Ok(Some(TabIndexInfo {
        url,
        title,
        page_indexed,
        linked_indexed,
    }))
}

/// "Index linked pages" button: the page in the current tab indexes itself and fetches
/// the next batch of its links (one level down), one at a time, with your login.
#[tauri::command]
pub async fn crawl_tab(app: AppHandle) -> Result<(), String> {
    if active_page_url(&app).is_none() {
        return Err("Open a web page in this tab first.".into());
    }
    let wv = browser::active_webview(&app).ok_or("no tab")?;
    wv.eval("window.__ferroCrawl ? window.__ferroCrawl() : 0")
        .map_err(err)
}

/// Jump to (and select) text inside the current tab, like Ctrl+F.
#[tauri::command]
pub async fn find_in_page(app: AppHandle, text: String) -> Result<(), String> {
    let text = text.trim();
    if text.is_empty() || text.len() > 300 {
        return Ok(());
    }
    let wv = browser::active_webview(&app).ok_or("no tab")?;
    let js = format!(
        "window.find({},false,false,true,false,false,false)",
        serde_json::to_string(text).map_err(err)?
    );
    wv.eval(js).map_err(err)?;
    let _ = wv.set_focus();
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexStats {
    pub pages: u64,
}

#[tauri::command]
pub fn index_stats(state: State<'_, AppState>) -> IndexStats {
    IndexStats {
        pages: state.indexer.num_docs(),
    }
}

#[tauri::command]
pub async fn clear_index(app: AppHandle) -> Result<(), String> {
    let st = app.state::<AppState>();
    st.indexer.clear()?;
    st.history.clear_crawled();
    Ok(())
}

#[tauri::command]
pub async fn clear_snapshots(app: AppHandle) -> Result<(), String> {
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || crate::snapshot::clear_all(&app2))
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn clear_history(app: AppHandle) -> Result<(), String> {
    app.state::<AppState>().history.clear_history();
    Ok(())
}

#[tauri::command]
pub fn get_top_sites(state: State<'_, AppState>, limit: Option<usize>) -> Vec<HistoryItem> {
    state.history.top_sites(limit.unwrap_or(12).min(100))
}

// ------------------------------------------------------------------ favourites

fn detect_kind(target: &str) -> FavKind {
    let t = target.trim();
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return FavKind::Url;
    }
    if crate::launcher::looks_like_path(t) {
        let ext = crate::util::ext_of(t);
        if crate::launcher::EXEC_EXTS.contains(&ext.as_str()) {
            return FavKind::Program;
        }
        if !ext.is_empty() && !t.ends_with(['\\', '/']) {
            return FavKind::File;
        }
        return FavKind::Folder;
    }
    FavKind::Url
}

fn normalize_favorite(mut f: Favorite) -> Option<Favorite> {
    f.target = f.target.trim().to_string();
    if f.target.is_empty() {
        return None;
    }
    if f.id.is_empty() {
        f.id = short_id();
    }
    if f.kind == FavKind::Auto {
        f.kind = detect_kind(&f.target);
    }
    let bookmarklet = f.target.to_ascii_lowercase().starts_with("javascript:");
    if bookmarklet {
        f.kind = FavKind::Url;
    }
    if f.kind == FavKind::Url && !is_http(&f.target) && !bookmarklet {
        f.target = format!("https://{}", f.target.trim_start_matches("//"));
    }
    if f.name.trim().is_empty() {
        f.name = f.target.clone();
    }
    f.warm = f.warm && f.kind == FavKind::Url && !bookmarklet;
    Some(f)
}

fn store_favorites(app: &AppHandle, list: Vec<Favorite>) -> Result<Vec<Favorite>, String> {
    let st = app.state::<AppState>();
    *st.favorites.write() = list.clone();
    save_json(&st.dirs.config.join("favorites.json"), &list).map_err(err)?;
    let _ = app.emit_to(browser::UI_LABEL, "favorites", list.clone());
    Ok(list)
}

#[tauri::command]
pub fn get_favorites(state: State<'_, AppState>) -> Vec<Favorite> {
    state.favorites.read().clone()
}

#[tauri::command]
pub async fn save_favorites(
    app: AppHandle,
    favorites: Vec<Favorite>,
) -> Result<Vec<Favorite>, String> {
    let list: Vec<Favorite> = favorites
        .into_iter()
        .filter_map(normalize_favorite)
        .collect();
    let saved = store_favorites(&app, list)?;
    let app2 = app.clone();
    tauri::async_runtime::spawn(async move { browser::ensure_warm(&app2).await });
    Ok(saved)
}

#[tauri::command]
pub async fn add_current_favorite(app: AppHandle) -> Result<Favorite, String> {
    let tab = app
        .state::<AppState>()
        .browser
        .lock()
        .active_tab()
        .cloned()
        .ok_or("no tab")?;
    let mut tab = tab;
    if let Some(live) = tab.snapshot_of.clone() {
        tab.url = live; // a saved copy: favourite the live page
    }
    if !is_http(&tab.url) {
        return Err(
            "Only web pages can be added from here; use Favourites → Add for folders and programs."
                .into(),
        );
    }
    let mut list = app.state::<AppState>().favorites.read().clone();
    if let Some(existing) = list.iter().find(|f| f.target == tab.url) {
        return Ok(existing.clone());
    }
    let fav = normalize_favorite(Favorite {
        name: if tab.title.is_empty() {
            tab.url.clone()
        } else {
            tab.title.clone()
        },
        target: tab.url.clone(),
        kind: FavKind::Url,
        ..Default::default()
    })
    .ok_or("invalid")?;
    list.push(fav.clone());
    store_favorites(&app, list)?;
    Ok(fav)
}

pub async fn open_favorite_by_id(app: &AppHandle, id: &str, new_tab: bool) -> Result<(), String> {
    let fav = app
        .state::<AppState>()
        .favorites
        .read()
        .iter()
        .find(|f| f.id == id)
        .cloned()
        .ok_or("favourite not found")?;
    if fav.target.to_ascii_lowercase().starts_with("javascript:") {
        // a bookmarklet: run it on the page you're looking at
        return browser::run_bookmarklet(app, &fav.target);
    }
    match fav.kind {
        FavKind::Url | FavKind::Auto => browser::open_url(app, &fav.target, new_tab).await,
        FavKind::Folder | FavKind::Program | FavKind::File => {
            let path = crate::launcher::parse_target(&fav.target).ok_or("empty path")?;
            crate::launcher::open_user_target(app, path, &fav.args).await
        }
    }
}

#[tauri::command]
pub async fn open_favorite(
    app: AppHandle,
    id: String,
    new_tab: Option<bool>,
) -> Result<(), String> {
    open_favorite_by_id(&app, &id, new_tab.unwrap_or(false)).await
}

// ------------------------------------------------------------------ settings

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings.read().clone()
}

/// Returns true when a restart is needed for some changes to apply.
#[tauri::command]
pub async fn save_settings(app: AppHandle, settings: Settings) -> Result<bool, String> {
    let st = app.state::<AppState>();
    let restart = {
        let mut s = st.settings.write();
        let restart = s.restart_needed(&settings);
        *s = settings.clone();
        restart
    };
    save_json(&st.dirs.config.join("settings.json"), &settings).map_err(err)?;
    let app2 = app.clone();
    tauri::async_runtime::spawn(async move { browser::ensure_warm(&app2).await });
    Ok(restart)
}

// ------------------------------------------------------------------ auto-login

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginInput {
    #[serde(default)]
    pub id: String,
    pub url_prefix: String,
    #[serde(default)]
    pub username: String,
    /// Empty = keep the stored password.
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub username_selector: String,
    #[serde(default)]
    pub password_selector: String,
    #[serde(default)]
    pub submit_selector: String,
    #[serde(default)]
    pub auto_submit: bool,
}

#[tauri::command]
pub fn list_logins(state: State<'_, AppState>) -> Vec<SavedLogin> {
    state.logins.read().clone()
}

#[tauri::command]
pub async fn save_login(app: AppHandle, login: LoginInput) -> Result<Vec<SavedLogin>, String> {
    let url = url::Url::parse(login.url_prefix.trim()).map_err(|_| {
        "Enter the full address of the login page, e.g. https://portal.corp.local/login"
    })?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Only http(s) pages can have auto-login.".into());
    }
    let id = if login.id.is_empty() {
        short_id()
    } else {
        login.id.clone()
    };
    if !login.password.is_empty() {
        let (pid, pw) = (id.clone(), login.password.clone());
        let app3 = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            crate::autologin::set_password(&app3, &pid, &pw)
        })
        .await
        .map_err(err)??;
    } else if login.id.is_empty() {
        return Err("Enter a password.".into());
    }
    let st = app.state::<AppState>();
    let saved = SavedLogin {
        id: id.clone(),
        url_prefix: url.to_string(),
        username: login.username,
        username_selector: login.username_selector.trim().to_string(),
        password_selector: login.password_selector.trim().to_string(),
        submit_selector: login.submit_selector.trim().to_string(),
        auto_submit: login.auto_submit,
    };
    let list = {
        let mut logins = st.logins.write();
        match logins.iter_mut().find(|l| l.id == id) {
            Some(l) => *l = saved,
            None => logins.push(saved),
        }
        logins.clone()
    };
    save_json(&st.dirs.config.join("logins.json"), &list).map_err(err)?;
    Ok(list)
}

#[tauri::command]
pub async fn delete_login(app: AppHandle, id: String) -> Result<Vec<SavedLogin>, String> {
    let pid = id.clone();
    let _ = {
        let app3 = app.clone();
        tauri::async_runtime::spawn_blocking(move || crate::autologin::delete_password(&app3, &pid))
            .await
    };
    let st = app.state::<AppState>();
    let list = {
        let mut logins = st.logins.write();
        logins.retain(|l| l.id != id);
        logins.clone()
    };
    save_json(&st.dirs.config.join("logins.json"), &list).map_err(err)?;
    Ok(list)
}

#[tauri::command]
pub async fn resolve_save_login(
    app: AppHandle,
    id: String,
    decision: String,
) -> Result<(), String> {
    crate::autologin::resolve_offer(app, id, decision).await
}

// ------------------------------------------------------------------ folders & programs

#[tauri::command]
pub async fn resolve_launch(app: AppHandle, id: String, decision: String) -> Result<(), String> {
    crate::launcher::resolve(app, id, decision).await
}

/// Paths typed / clicked by YOU in the browser UI.
#[tauri::command]
pub async fn open_path(app: AppHandle, path: String) -> Result<(), String> {
    let p = crate::launcher::parse_target(&path).ok_or("empty path")?;
    crate::launcher::open_user_target(&app, p, "").await
}

#[tauri::command]
pub async fn reveal_path(path: String) -> Result<(), String> {
    let p = crate::launcher::parse_target(&path).ok_or("empty path")?;
    crate::launcher::reveal(&p);
    Ok(())
}

// ------------------------------------------------------------------ split view

#[tauri::command]
pub async fn split_toggle(app: AppHandle) -> Result<(), String> {
    browser::split_toggle(&app)
}

#[tauri::command]
pub async fn split_swap(app: AppHandle) -> Result<(), String> {
    browser::split_swap(&app);
    Ok(())
}

// ------------------------------------------------------------------ search key (🔍 / Ctrl+K)

/// On a VMA list page this opens the built-in VMA Search bar; elsewhere Ferro's own
/// index & search panel.
#[tauri::command]
pub async fn page_search(app: AppHandle) -> Result<(), String> {
    let tab = app.state::<AppState>().browser.lock().active_tab().cloned();
    match tab {
        Some(t) if is_http(&t.url) && !crate::util::is_app_url(&t.url) => {
            let wv = app.get_webview(&t.label).ok_or("no tab")?;
            let _ = wv.set_focus();
            wv.eval(
                "window.__ferroSearchKey ? window.__ferroSearchKey() : \
                 (window.__TAURI_INTERNALS__ && \
                 window.__TAURI_INTERNALS__.invoke('content_shortcut',{action:'ferro-search',url:null}))",
            )
            .map_err(err)
        }
        _ => {
            browser::focus_ui(&app, "ferro-search");
            Ok(())
        }
    }
}

// ------------------------------------------------------------------ clipboard history & shortcuts

use crate::clips::{Clip, Shortcut};

fn clips_changed(app: &AppHandle) -> Vec<Clip> {
    let list = app.state::<AppState>().clips.list();
    let _ = app.emit_to(browser::UI_LABEL, "clips", list.clone());
    list
}

#[tauri::command]
pub fn list_clips(state: State<'_, AppState>) -> Vec<Clip> {
    state.clips.list()
}

#[tauri::command]
pub async fn pin_clip(app: AppHandle, id: String, pinned: bool) -> Result<Vec<Clip>, String> {
    app.state::<AppState>().clips.set_pinned(&id, pinned);
    Ok(clips_changed(&app))
}

#[tauri::command]
pub async fn delete_clip(app: AppHandle, id: String) -> Result<Vec<Clip>, String> {
    app.state::<AppState>().clips.remove(&id);
    Ok(clips_changed(&app))
}

#[tauri::command]
pub async fn clear_clips(app: AppHandle) -> Result<Vec<Clip>, String> {
    app.state::<AppState>().clips.clear_unpinned();
    Ok(clips_changed(&app))
}

/// Add text to the history (None = whatever is on the Windows clipboard now).
#[tauri::command]
pub async fn add_clip(app: AppHandle, text: Option<String>) -> Result<Vec<Clip>, String> {
    let (text, source) = match text {
        Some(t) => (t, "manual"),
        None => (
            crate::clips::get_system_clipboard().ok_or("The clipboard has no text.")?,
            "clipboard",
        ),
    };
    app.state::<AppState>().clips.add(&text, source);
    Ok(clips_changed(&app))
}

/// mode "copy": put on the Windows clipboard. mode "insert": also type it into the text
/// box that has the cursor in the current tab.
#[tauri::command]
pub async fn use_text(app: AppHandle, text: String, mode: String) -> Result<(), String> {
    crate::clips::set_system_clipboard(&text)?;
    app.state::<AppState>().clips.is_new_clipboard_text(&text);
    if mode == "insert" {
        if let Some(wv) = browser::active_webview(&app) {
            let _ = wv.set_focus();
            let js = format!(
                "window.__ferroInsert && window.__ferroInsert({})",
                serde_json::to_string(&text).map_err(err)?
            );
            wv.eval(js).map_err(err)?;
        }
    }
    Ok(())
}

#[tauri::command]
pub fn get_shortcut_list(state: State<'_, AppState>) -> Vec<Shortcut> {
    state.clips.shortcuts()
}

#[tauri::command]
pub async fn save_shortcuts(
    app: AppHandle,
    shortcuts: Vec<Shortcut>,
) -> Result<Vec<Shortcut>, String> {
    Ok(app.state::<AppState>().clips.set_shortcuts(shortcuts))
}

// ------------------------------------------------------------------ LocalSend

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalSendInfo {
    pub name: String,
    pub port: u16,
    pub running: bool,
    pub devices: Vec<crate::localsend::Device>,
    /// adapters LocalSend uses right now (Wi-Fi / hotspot)
    pub networks: Vec<crate::netinfo::NetIf>,
    pub wifi_only: bool,
}

#[tauri::command]
pub fn localsend_info(state: State<'_, AppState>) -> LocalSendInfo {
    let ls = &state.localsend;
    LocalSendInfo {
        name: ls.alias.clone(),
        port: *ls.port.lock(),
        running: *ls.running.lock(),
        devices: ls.device_list(),
        networks: ls.interfaces(),
        wifi_only: state.settings.read().localsend_network != "all",
    }
}

/// "Search for phones now": announce + search the Wi-Fi / hotspot network.
#[tauri::command]
pub async fn localsend_scan(app: AppHandle) -> Result<LocalSendInfo, String> {
    crate::localsend::scan_network(&app).await;
    let st = app.state::<AppState>();
    Ok(localsend_info(st))
}

/// action: "status", "start" or "stop" (the Windows Mobile hotspot on this PC)
#[tauri::command]
pub async fn hotspot(
    app: AppHandle,
    action: String,
) -> Result<crate::hotspot::HotspotInfo, String> {
    tauri::async_runtime::spawn_blocking(move || crate::localsend::hotspot_action(&app, &action))
        .await
        .map_err(err)
}

/// Put files received from the phone into the page's upload box (or picture into the editor).
#[tauri::command]
pub async fn attach_to_page(app: AppHandle, paths: Vec<String>) -> Result<(), String> {
    use base64::Engine;
    const MAX: u64 = 25 * 1024 * 1024;
    let allowed = app.state::<AppState>().dirs.downloads.join("LocalSend");
    let allowed = std::fs::canonicalize(&allowed).unwrap_or(allowed);
    let mut files = Vec::new();
    for p in paths.iter().take(20) {
        let path = std::fs::canonicalize(p).map_err(err)?;
        // only files that came in through LocalSend
        if !path.starts_with(&allowed) {
            return Err("Only files received from the phone can be attached this way.".into());
        }
        let len = std::fs::metadata(&path).map_err(err)?.len();
        if len > MAX {
            return Err(format!(
                "{} is too big to attach this way (over 25 MB). Use the page's own Browse… button: the file is in Downloads\\LocalSend.",
                path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
            ));
        }
        let bytes = std::fs::read(&path).map_err(err)?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".into());
        let mime = match crate::util::ext_of(&name).as_str() {
            "jpg" | "jpeg" => "image/jpeg",
            "png" => "image/png",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "heic" => "image/heic",
            "heif" => "image/heif",
            "bmp" => "image/bmp",
            "pdf" => "application/pdf",
            "txt" => "text/plain",
            "mp4" => "video/mp4",
            "mov" => "video/quicktime",
            "doc" => "application/msword",
            "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "xls" => "application/vnd.ms-excel",
            "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            _ => "application/octet-stream",
        }
        .to_string();
        files.push(serde_json::json!({
            "name": name,
            "type": mime,
            "b64": base64::engine::general_purpose::STANDARD.encode(bytes),
        }));
    }
    let wv = browser::active_webview(&app).ok_or("no tab")?;
    let _ = wv.set_focus();
    let js = format!(
        "window.__ferroAttach ? window.__ferroAttach({}) : alert('Open the page with the upload box first.')",
        serde_json::to_string(&files).map_err(err)?
    );
    wv.eval(js).map_err(err)
}

#[tauri::command]
pub async fn run_bookmarklet(app: AppHandle, code: String) -> Result<(), String> {
    browser::run_bookmarklet(&app, &code)
}

#[tauri::command]
pub async fn localsend_send(
    app: AppHandle,
    fingerprint: String,
    text: String,
) -> Result<String, String> {
    if text.trim().is_empty() {
        return Err("Nothing to send.".into());
    }
    crate::localsend::send_text(&app, &fingerprint, &text).await
}

/// Where Ferro keeps its data (shown in Settings so you know what to copy).
#[tauri::command]
pub fn data_location(state: State<'_, AppState>) -> serde_json::Value {
    serde_json::json!({
        "portable": state.dirs.portable.is_some(),
        "folder": state.dirs.portable.clone().unwrap_or_else(|| state.dirs.config.clone()).to_string_lossy(),
    })
}

// ------------------------------------------------------------------ Download all

fn active_web_tab(app: &AppHandle) -> Result<(String, String), String> {
    let t = app
        .state::<AppState>()
        .browser
        .lock()
        .active_tab()
        .cloned()
        .ok_or("no tab")?;
    let url = t.snapshot_of.clone().unwrap_or(t.url.clone());
    if !is_http(&t.url) || crate::util::is_app_url(&t.url) {
        return Err("Open a web page first.".into());
    }
    Ok((t.label, url))
}

/// Collect the links of the current page; they arrive as a "dta-links" event.
#[tauri::command]
pub async fn dta_collect(app: AppHandle) -> Result<(), String> {
    let (label, _) = active_web_tab(&app)?;
    crate::bulk::request_links(&app, &label)
}

#[tauri::command]
pub async fn dta_scan(app: AppHandle, pages: Vec<String>, referer: String) -> Result<(), String> {
    tauri::async_runtime::spawn(crate::bulk::scan_pages(app, pages, referer));
    Ok(())
}

#[tauri::command]
pub async fn dta_scan_cancel(app: AppHandle) -> Result<(), String> {
    crate::bulk::cancel_scan(&app);
    Ok(())
}

#[tauri::command]
pub async fn dta_start(
    app: AppHandle,
    items: Vec<crate::bulk::DtaRequest>,
    opts: crate::bulk::DtaOptions,
) -> Result<usize, String> {
    {
        // remember the choices for next time
        let st = app.state::<AppState>();
        let mut s = st.settings.write();
        s.dta_mask = opts.mask.clone();
        s.dta_conflict = opts.conflict.clone();
        s.dta_concurrency = opts.concurrency;
        let snapshot = s.clone();
        drop(s);
        let _ = save_json(&st.dirs.config.join("settings.json"), &snapshot);
    }
    Ok(crate::bulk::add_jobs(&app, items, opts))
}

#[tauri::command]
pub fn dta_list(state: State<'_, AppState>) -> Vec<crate::bulk::JobView> {
    state.dta.list()
}

#[tauri::command]
pub async fn dta_control(app: AppHandle, action: String, ids: Vec<u64>) -> Result<(), String> {
    crate::bulk::control(&app, &action, &ids);
    Ok(())
}

#[tauri::command]
pub async fn pick_folder(app: AppHandle, start: Option<String>) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || crate::bulk::pick_folder(&app, start))
        .await
        .map_err(err)
}

// ------------------------------------------------------------------ ScrapBook

use crate::scrapbook::{CaptureOptions, ScrapItem};

#[tauri::command]
pub fn scrap_list(state: State<'_, AppState>) -> Vec<ScrapItem> {
    state.scrap.list()
}

#[tauri::command]
pub async fn scrap_capture(app: AppHandle, opts: CaptureOptions) -> Result<ScrapItem, String> {
    let (label, url) = active_web_tab(&app)?;
    crate::scrapbook::capture(&app, &label, &url, opts).await
}

#[tauri::command]
pub async fn scrap_new_folder(
    app: AppHandle,
    title: String,
    parent: String,
) -> Result<Vec<ScrapItem>, String> {
    let st = app.state::<AppState>();
    st.scrap.new_folder(&title, &parent);
    Ok(st.scrap.list())
}

#[tauri::command]
pub async fn scrap_new_note(
    app: AppHandle,
    title: String,
    parent: String,
    notes: String,
) -> Result<Vec<ScrapItem>, String> {
    let st = app.state::<AppState>();
    st.scrap.new_note(&title, &parent, &notes);
    Ok(st.scrap.list())
}

#[tauri::command]
pub async fn scrap_update(
    app: AppHandle,
    id: String,
    title: Option<String>,
    notes: Option<String>,
    parent: Option<String>,
) -> Result<Vec<ScrapItem>, String> {
    let st = app.state::<AppState>();
    st.scrap.update(&id, title, notes, parent)?;
    Ok(st.scrap.list())
}

#[tauri::command]
pub async fn scrap_delete(app: AppHandle, id: String) -> Result<Vec<ScrapItem>, String> {
    let st = app.state::<AppState>();
    st.scrap.delete(&id);
    Ok(st.scrap.list())
}

#[tauri::command]
pub async fn scrap_open(app: AppHandle, id: String) -> Result<(), String> {
    if !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("bad id".into());
    }
    let url = crate::viewer::doc_url(&format!("scrap/{id}/index.html"));
    browser::open_url(&app, &url, true).await
}

#[tauri::command]
pub fn scrap_search(state: State<'_, AppState>, query: String) -> Vec<serde_json::Value> {
    state.scrap.search(&query)
}

#[tauri::command]
pub async fn scrap_reveal(app: AppHandle, id: String) -> Result<(), String> {
    let dir = app
        .state::<AppState>()
        .scrap
        .item_dir(&id)
        .ok_or("bad id")?;
    let target = if dir.join("index.html").exists() {
        dir.join("index.html")
    } else {
        dir
    };
    crate::launcher::reveal(&target);
    Ok(())
}

// ------------------------------------------------------------------ offline AI

#[tauri::command]
pub async fn ai_status(app: AppHandle) -> Result<crate::ai::AiStatus, String> {
    Ok(crate::ai::status(&app).await)
}

/// path None = ask with a folder dialog
#[tauri::command]
pub async fn ai_link_folder(app: AppHandle, path: Option<String>) -> Result<String, String> {
    let path = match path {
        Some(p) => Some(p),
        None => {
            let a = app.clone();
            let start = app.state::<AppState>().settings.read().ai_folder.clone();
            tauri::async_runtime::spawn_blocking(move || {
                crate::bulk::pick_folder(&a, Some(start).filter(|s| !s.is_empty()))
            })
            .await
            .map_err(err)?
        }
    };
    let Some(path) = path else {
        return Ok(String::new());
    };
    let msg = crate::ai::link_folder(&app, &path)?;
    if !crate::ai::status(&app).await.running {
        let _ = crate::ai::start_server(&app);
    }
    Ok(msg)
}

#[tauri::command]
pub async fn ai_start(app: AppHandle) -> Result<(), String> {
    crate::ai::start_server(&app)
}

#[tauri::command]
pub async fn ai_import(app: AppHandle) -> Result<(), String> {
    crate::ai::run_import(&app)
}

#[tauri::command]
pub async fn ai_set_model(app: AppHandle, model: String) -> Result<(), String> {
    let st = app.state::<AppState>();
    let snapshot = {
        let mut s = st.settings.write();
        s.ai_model = model;
        s.clone()
    };
    save_json(&st.dirs.config.join("settings.json"), &snapshot).map_err(err)
}

#[tauri::command]
pub async fn ai_preload(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn(async move { crate::ai::preload(&app).await });
    Ok(())
}

/// Read the text box you're in (or the selection) from the current tab: "ai-source" event.
#[tauri::command]
pub async fn ai_grab(app: AppHandle) -> Result<(), String> {
    crate::ai::grab(&app)
}

#[tauri::command]
pub async fn ai_run(app: AppHandle, req: crate::ai::AiRequest) -> Result<(), String> {
    tauri::async_runtime::spawn(crate::ai::run(app, req));
    Ok(())
}

#[tauri::command]
pub async fn ai_stop(app: AppHandle) -> Result<(), String> {
    crate::ai::stop(&app);
    Ok(())
}

#[tauri::command]
pub async fn ai_apply(app: AppHandle, text: String) -> Result<(), String> {
    crate::ai::apply(&app, &text)
}
