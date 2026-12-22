//! Persistent configuration: settings, favourites, saved-login metadata, session.
//! Small JSON files in the app config folder. Passwords are NOT stored here:
//! they live in the OS credential store (see autologin.rs).

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum LaunchPolicy {
    /// Always ask before a web page opens a program or an untrusted folder.
    AlwaysAsk,
    /// Pages on trusted intranet hosts may open folders and programs without a prompt.
    TrustedNoPrompt,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub home_page: String,
    pub search_engine: String,
    pub restore_session: bool,

    // Intranet & speed
    pub trusted_hosts: Vec<String>,
    pub integrated_auth_hosts: Vec<String>,
    pub warm_tab_count: u32,
    pub warm_refresh_minutes: u32,
    pub prefetch_links: bool,
    pub prerender_trusted: bool,
    pub disk_cache_mb: u32,
    pub gpu_flags: bool,
    /// Keep an optimised saved copy of slow intranet pages and show it instantly on reopen.
    pub snapshots_enabled: bool,
    /// A page counts as "slow" (gets a saved copy) when it takes at least this long.
    pub snapshot_min_load_ms: u32,
    pub snapshot_max_mb: u32,

    // Indexing
    pub indexing_enabled: bool,
    /// Index the linked pages (one level down) of EVERY page automatically.
    /// Off by default: the Index button does it on demand for the current tab,
    /// which keeps load off slow intranet servers.
    pub auto_crawl: bool,
    pub crawl_cross_origin: bool,
    pub crawl_max_links: u32,
    pub crawl_refresh_hours: u32,
    pub crawl_skip_patterns: Vec<String>,
    pub index_exclude_hosts: Vec<String>,
    pub index_documents: bool,

    // Documents & programs
    pub doc_viewer_enabled: bool,
    pub launch_policy: LaunchPolicy,
    pub allowed_programs: Vec<String>,

    // Logins
    pub offer_save_logins: bool,
    pub never_save_hosts: Vec<String>,

    // VMA Search bar (built-in bookmarklet)
    pub vma_search_auto: bool,
    pub vma_search_hosts: Vec<String>,

    // Clipboard & shortcut words
    pub clipboard_watch_all: bool,
    pub shortcuts_all_sites: bool,

    // LocalSend
    pub localsend_enabled: bool,
    pub localsend_name: String,
    pub localsend_auto_copy: bool,
    pub localsend_accept_files: bool,
    /// "wifi" = only the Wi-Fi adapter and the PC hotspot (never the wired LAN), "all"
    pub localsend_network: String,
    /// start the Windows hotspot when Wi-Fi is not connected to any network
    pub localsend_auto_hotspot: bool,
    /// type text from the phone straight into the text box that has the cursor
    pub localsend_auto_paste: bool,
    // ---- Download all
    /// "" = the Downloads folder
    pub dta_folder: String,
    pub dta_mask: String,
    pub dta_conflict: String,
    pub dta_concurrency: u32,
    // ---- offline AI (Ollama)
    pub ai_url: String,
    /// "" = the first Qwen model Ollama has
    pub ai_model: String,
    pub ai_folder: String,
    pub ai_start_cmd: String,
    pub ai_models_dir: String,
    pub ai_ctx: u32,
    /// extra instructions for every AI request (signature, style …)
    pub ai_extra: String,
    /// start Ollama together with Ferro
    pub ai_autostart: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            home_page: String::new(),
            search_engine: "https://duckduckgo.com/?q=%s".into(),
            restore_session: true,
            trusted_hosts: vec![
                "localhost".into(),
                "*.local".into(),
                "*.corp".into(),
                "*.intranet".into(),
                "*.lan".into(),
            ],
            integrated_auth_hosts: vec![],
            warm_tab_count: 3,
            warm_refresh_minutes: 10,
            prefetch_links: true,
            prerender_trusted: true,
            disk_cache_mb: 1024,
            gpu_flags: true,
            snapshots_enabled: true,
            snapshot_min_load_ms: 1500,
            snapshot_max_mb: 1024,
            indexing_enabled: true,
            auto_crawl: false,
            crawl_cross_origin: false,
            crawl_max_links: 100,
            crawl_refresh_hours: 12,
            crawl_skip_patterns: vec![
                "logout".into(),
                "logoff".into(),
                "log-off".into(),
                "signout".into(),
                "sign-out".into(),
                "delete".into(),
                "remove".into(),
                "unsubscribe".into(),
                "action=".into(),
                "/api/".into(),
            ],
            index_exclude_hosts: vec![],
            index_documents: true,
            doc_viewer_enabled: true,
            launch_policy: LaunchPolicy::AlwaysAsk,
            allowed_programs: vec![],
            offer_save_logins: true,
            never_save_hosts: vec![],
            vma_search_auto: true,
            vma_search_hosts: vec!["vma".into()],
            clipboard_watch_all: false,
            shortcuts_all_sites: false,
            localsend_enabled: true,
            localsend_name: String::new(),
            localsend_auto_copy: true,
            localsend_accept_files: true,
            localsend_network: "wifi".into(),
            localsend_auto_hotspot: true,
            localsend_auto_paste: false,
            dta_folder: String::new(),
            dta_mask: "*name*.*ext*".into(),
            dta_conflict: "rename".into(),
            dta_concurrency: 4,
            ai_url: "http://127.0.0.1:11434".into(),
            ai_model: String::new(),
            ai_folder: String::new(),
            ai_start_cmd: String::new(),
            ai_models_dir: String::new(),
            ai_ctx: 8192,
            ai_extra: String::new(),
            ai_autostart: true,
        }
    }
}

impl Settings {
    /// Settings that only take effect after a restart (they change the WebView2 environment).
    pub fn restart_needed(&self, other: &Settings) -> bool {
        self.disk_cache_mb != other.disk_cache_mb
            || self.gpu_flags != other.gpu_flags
            || self.integrated_auth_hosts != other.integrated_auth_hosts
            || self.localsend_enabled != other.localsend_enabled
            || self.localsend_name != other.localsend_name
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FavKind {
    Auto,
    Url,
    Folder,
    Program,
    File,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Favorite {
    pub id: String,
    pub name: String,
    /// URL, folder path (C:\x or \\server\share) or program path.
    pub target: String,
    pub kind: FavKind,
    /// Type this in the address bar to open the favourite.
    pub keyword: String,
    /// Command-line arguments (programs only).
    pub args: String,
    /// Keep this page pre-loaded in the background for instant opening.
    pub warm: bool,
}

impl Default for Favorite {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            target: String::new(),
            kind: FavKind::Auto,
            keyword: String::new(),
            args: String::new(),
            warm: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct SavedLogin {
    pub id: String,
    /// e.g. https://portal.corp.local/login  (origin must match exactly)
    pub url_prefix: String,
    pub username: String,
    pub username_selector: String,
    pub password_selector: String,
    pub submit_selector: String,
    pub auto_submit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Session {
    pub urls: Vec<String>,
    pub active: usize,
}

pub fn load_json<T: DeserializeOwned + Default>(path: &Path) -> T {
    fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)
}

/// Name shown in the LocalSend app on your phone.
pub fn localsend_alias(s: &Settings) -> String {
    if !s.localsend_name.trim().is_empty() {
        return s.localsend_name.trim().to_string();
    }
    let pc = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "PC".into());
    format!("Ferro ({pc})")
}
