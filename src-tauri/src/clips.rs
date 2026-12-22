//! Clipboard history (with pins) and shortcut words.
//!
//! * Text you copy inside Ferro pages, text that arrives from LocalSend, and (optionally)
//!   text copied in any other program is kept in a history. Pinned items stay forever.
//! * Shortcut words: type e.g. `ackm` + Space in any text box and it becomes the full text
//!   you saved for it (a standard mail reply, your signature, a part number ...).

use crate::util::{now_secs, short_id};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter};

const MAX_UNPINNED: usize = 200;
const MAX_TEXT: usize = 200_000;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Clip {
    pub id: String,
    pub text: String,
    pub pinned: bool,
    pub at: i64,
    /// "page", "localsend: <phone>", "clipboard", "manual"
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Shortcut {
    /// the word you type, e.g. "ackm"
    pub key: String,
    /// what it becomes
    pub text: String,
}

pub struct Clips {
    path: PathBuf,
    shortcuts_path: PathBuf,
    items: Mutex<Vec<Clip>>,
    shortcuts: Mutex<Vec<Shortcut>>,
    last_seen: Mutex<String>,
}

impl Clips {
    pub fn open(config: &Path) -> Self {
        let path = config.join("clipboard.json");
        let shortcuts_path = config.join("shortcuts.json");
        Self {
            items: Mutex::new(crate::settings::load_json(&path)),
            shortcuts: Mutex::new(crate::settings::load_json(&shortcuts_path)),
            path,
            shortcuts_path,
            last_seen: Mutex::new(String::new()),
        }
    }

    fn save(&self, items: &[Clip]) {
        let _ = crate::settings::save_json(&self.path, &items);
    }

    pub fn list(&self) -> Vec<Clip> {
        self.items.lock().clone()
    }

    /// Add text (newest first). The same text again just moves to the top.
    pub fn add(&self, text: &str, source: &str) -> Option<Clip> {
        let text = text.trim_end_matches(['\r', '\n']).to_string();
        if text.trim().is_empty() || text.len() > MAX_TEXT {
            return None;
        }
        let mut items = self.items.lock();
        let pinned = match items.iter().position(|c| c.text == text) {
            Some(i) => items.remove(i).pinned,
            None => false,
        };
        let clip = Clip {
            id: short_id(),
            text,
            pinned,
            at: now_secs(),
            source: source.to_string(),
        };
        items.insert(0, clip.clone());
        let mut unpinned = 0;
        items.retain(|c| {
            if c.pinned {
                return true;
            }
            unpinned += 1;
            unpinned <= MAX_UNPINNED
        });
        self.save(&items);
        *self.last_seen.lock() = clip.text.clone();
        Some(clip)
    }

    pub fn get(&self, id: &str) -> Option<Clip> {
        self.items.lock().iter().find(|c| c.id == id).cloned()
    }

    pub fn set_pinned(&self, id: &str, pinned: bool) {
        let mut items = self.items.lock();
        if let Some(c) = items.iter_mut().find(|c| c.id == id) {
            c.pinned = pinned;
        }
        self.save(&items);
    }

    pub fn remove(&self, id: &str) {
        let mut items = self.items.lock();
        items.retain(|c| c.id != id);
        self.save(&items);
    }

    pub fn clear_unpinned(&self) {
        let mut items = self.items.lock();
        items.retain(|c| c.pinned);
        self.save(&items);
    }

    pub fn shortcuts(&self) -> Vec<Shortcut> {
        self.shortcuts.lock().clone()
    }

    pub fn set_shortcuts(&self, list: Vec<Shortcut>) -> Vec<Shortcut> {
        let clean: Vec<Shortcut> = list
            .into_iter()
            .map(|s| Shortcut {
                key: s.key.trim().to_string(),
                text: s.text,
            })
            .filter(|s| {
                !s.key.is_empty() && !s.key.contains(char::is_whitespace) && !s.text.is_empty()
            })
            .collect();
        *self.shortcuts.lock() = clean.clone();
        let _ = crate::settings::save_json(&self.shortcuts_path, &clean);
        clean
    }

    /// For the optional "watch the Windows clipboard" mode: was this text already seen?
    pub fn is_new_clipboard_text(&self, text: &str) -> bool {
        let mut last = self.last_seen.lock();
        if *last == text {
            return false;
        }
        *last = text.to_string();
        true
    }
}

/// Add + tell the UI.
pub fn add_and_notify(app: &AppHandle, text: &str, source: &str) -> Option<Clip> {
    use tauri::Manager;
    let st = app.state::<crate::state::AppState>();
    let clip = st.clips.add(text, source)?;
    let _ = app.emit_to(crate::browser::UI_LABEL, "clips", st.clips.list());
    Some(clip)
}

pub fn set_system_clipboard(text: &str) -> Result<(), String> {
    arboard::Clipboard::new()
        .and_then(|mut c| c.set_text(text.to_string()))
        .map_err(|e| format!("clipboard: {e}"))
}

pub fn get_system_clipboard() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

/// Optional: also record text copied in other programs (polls once a second).
pub fn start_clipboard_watch(app: AppHandle) {
    use tauri::Manager;
    std::thread::Builder::new()
        .name("ferro-clipboard".into())
        .spawn(move || {
            let mut board = arboard::Clipboard::new().ok();
            loop {
                std::thread::sleep(std::time::Duration::from_millis(1200));
                let on = app
                    .state::<crate::state::AppState>()
                    .settings
                    .read()
                    .clipboard_watch_all;
                if !on {
                    continue;
                }
                if board.is_none() {
                    board = arboard::Clipboard::new().ok();
                }
                let Some(b) = board.as_mut() else { continue };
                if let Ok(text) = b.get_text() {
                    let st = app.state::<crate::state::AppState>();
                    if st.clips.is_new_clipboard_text(&text) {
                        drop(st);
                        add_and_notify(&app, &text, "clipboard");
                    }
                }
            }
        })
        .ok();
}
