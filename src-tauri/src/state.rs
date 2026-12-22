//! Application state shared by every command and hook.

use crate::autologin::PendingOffer;
use crate::browser::Browser;
use crate::downloads::PendingDownload;
use crate::history::History;
use crate::indexer::Indexer;
use crate::launcher::PendingLaunch;
use crate::settings::{load_json, Favorite, SavedLogin, Settings};
use crate::viewer::DocEntry;
use parking_lot::{Mutex, RwLock};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

pub struct Dirs {
    pub config: PathBuf,
    pub data: PathBuf,
    pub cache: PathBuf,
    pub downloads: PathBuf,
    /// WebView2 profile (cookies, cache, VMA Search index). None = Tauri's default.
    pub webview: Option<PathBuf>,
    /// Some(folder) when running portable (data next to ferro-browser.exe).
    pub portable: Option<PathBuf>,
}

/// Portable mode: keep everything in a `FerroData` folder next to the exe, so copying the
/// exe + folder to a USB stick carries settings, favourites, logins, history, index and
/// saved copies to any PC. Installed copies (Program Files / AppData) keep using AppData,
/// unless a FerroData folder was created next to them by hand.
fn portable_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    let root = dir.join("FerroData");
    let lower = dir.to_string_lossy().to_ascii_lowercase();
    let installed = lower.contains("\\program files") || lower.contains("\\appdata\\");
    if installed && !root.exists() {
        return None;
    }
    std::fs::create_dir_all(&root).ok()?;
    let probe = root.join(".write-test");
    std::fs::write(&probe, b"ok").ok()?;
    let _ = std::fs::remove_file(&probe);
    Some(root)
}

/// First portable start: bring settings, favourites, logins, history from AppData along.
fn migrate_into_portable(
    old_config: &std::path::Path,
    old_data: &std::path::Path,
    new_config: &std::path::Path,
    new_data: &std::path::Path,
) {
    if new_config.join("settings.json").exists() || new_config.join("favorites.json").exists() {
        return;
    }
    for f in [
        "settings.json",
        "favorites.json",
        "logins.json",
        "session.json",
        "clipboard.json",
        "shortcuts.json",
    ] {
        let _ = std::fs::copy(old_config.join(f), new_config.join(f));
    }
    for f in ["history.sqlite3", "snapshots.json"] {
        let _ = std::fs::copy(old_data.join(f), new_data.join(f));
    }
}

pub struct AppState {
    pub dirs: Dirs,
    /// encrypted auto-login passwords (travels with portable copies)
    pub vault: crate::vault::Vault,
    pub clips: crate::clips::Clips,
    pub localsend: std::sync::Arc<crate::localsend::LocalSend>,
    /// Download all (DownThemAll-style) queue
    pub dta: crate::bulk::Dta,
    pub scrap: crate::scrapbook::ScrapBook,
    pub ai: crate::ai::Ai,
    pub settings: RwLock<Settings>,
    /// WebView2 command-line flags used for every webview this session
    /// (all webviews must share identical flags, so changes apply after restart).
    pub session_args: String,
    pub browser: Mutex<Browser>,
    pub favorites: RwLock<Vec<Favorite>>,
    pub logins: RwLock<Vec<SavedLogin>>,
    pub history: History,
    pub indexer: Indexer,
    pub http: reqwest::Client,
    pub launches: Mutex<HashMap<String, PendingLaunch>>,
    pub login_offers: Mutex<HashMap<String, PendingOffer>>,
    pub docs: Mutex<HashMap<String, DocEntry>>,
    pub downloads: Mutex<HashMap<String, PendingDownload>>,
    pub crawl_inflight: Mutex<HashMap<String, Instant>>,
    /// last automatic crawl per host (one at a time, so slow servers aren't flooded)
    pub crawl_hosts: Mutex<HashMap<String, Instant>>,
    /// what the View / Save / Open attachment buttons asked for
    pub download_intents: Mutex<Vec<crate::content::DownloadIntent>>,
    /// saved copies of slow pages, by page key
    pub snapshots: Mutex<HashMap<String, crate::snapshot::SnapMeta>>,
    /// tabs whose next navigation must go to the live page (not the saved copy)
    pub live_bypass: Mutex<HashSet<String>>,
    pub autosubmits: Mutex<HashMap<String, Vec<Instant>>>,
    pub content_tab_opens: Mutex<Vec<Instant>>,
    pub last_session: Mutex<String>,
}

pub fn init(app: &AppHandle) -> Result<(), String> {
    let paths = app.path();
    let app_config = paths.app_config_dir().map_err(|e| e.to_string())?;
    let app_data = paths.app_data_dir().map_err(|e| e.to_string())?;
    let app_cache = paths.app_cache_dir().map_err(|e| e.to_string())?;
    let portable = portable_root();
    let (config, data, cache, webview) = match &portable {
        Some(root) => (
            root.join("config"),
            root.join("data"),
            root.join("cache"),
            Some(root.join("WebView2")),
        ),
        None => (app_config.clone(), app_data.clone(), app_cache, None),
    };
    let downloads = paths
        .download_dir()
        .unwrap_or_else(|_| data.join("downloads"));
    for d in [&config, &data, &cache, &downloads] {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    if portable.is_some() {
        migrate_into_portable(&app_config, &app_data, &config, &data);
    }
    let vault = crate::vault::Vault::open(&config);
    let clips = crate::clips::Clips::open(&config);

    let settings: Settings = load_json(&config.join("settings.json"));
    let favorites: Vec<Favorite> = load_json(&config.join("favorites.json"));
    let logins: Vec<SavedLogin> = load_json(&config.join("logins.json"));
    let history = History::open(&data.join("history.sqlite3"))?;
    let indexer = Indexer::open(&data.join("index"))?;

    let http = reqwest::Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) FerroIndexer/0.1")
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(8))
        .pool_max_idle_per_host(8)
        .build()
        .map_err(|e| e.to_string())?;

    let session_args = crate::browser::browser_args(&settings);
    let localsend = std::sync::Arc::new(crate::localsend::LocalSend::new(
        &config,
        crate::settings::localsend_alias(&settings),
    ));
    let snapshots = crate::snapshot::load_index(&data);

    let scrap = crate::scrapbook::ScrapBook::open(&data);
    app.manage(AppState {
        dirs: Dirs {
            config,
            data,
            cache,
            downloads,
            webview,
            portable,
        },
        vault,
        clips,
        localsend,
        dta: crate::bulk::Dta::new(),
        scrap,
        ai: crate::ai::Ai::default(),
        settings: RwLock::new(settings),
        session_args,
        browser: Mutex::new(Browser::default()),
        favorites: RwLock::new(favorites),
        logins: RwLock::new(logins),
        history,
        indexer,
        http,
        launches: Mutex::new(HashMap::new()),
        login_offers: Mutex::new(HashMap::new()),
        docs: Mutex::new(HashMap::new()),
        downloads: Mutex::new(HashMap::new()),
        crawl_inflight: Mutex::new(HashMap::new()),
        crawl_hosts: Mutex::new(HashMap::new()),
        download_intents: Mutex::new(Vec::new()),
        snapshots: Mutex::new(snapshots),
        live_bypass: Mutex::new(HashSet::new()),
        autosubmits: Mutex::new(HashMap::new()),
        content_tab_opens: Mutex::new(Vec::new()),
        last_session: Mutex::new(String::new()),
    });

    // Batch index commits every 2 s (cheap no-op when nothing changed).
    let handle = app.clone();
    std::thread::Builder::new()
        .name("ferro-index-commit".into())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_secs(2));
            handle.state::<AppState>().indexer.commit_if_dirty();
        })
        .map_err(|e| e.to_string())?;

    Ok(())
}
