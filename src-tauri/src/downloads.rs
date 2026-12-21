//! Download hook.
//!
//! * Clicking a PDF / Word / Excel / CSV link that a site sends as a "download" shows it
//!   in the built-in viewer instead (unless the viewer is switched off).
//! * The small View / Save / Open buttons next to attachments (content.js) register an
//!   intent first; the download that follows is routed by it:
//!     view -> built-in viewer (or Downloads if it can't be shown), save -> Downloads folder,
//!     open -> Downloads + its Windows app.
//!
//! WebView2 does the download itself, so your cookies and Windows sign-in still apply.

use crate::state::AppState;
use crate::util::{ext_of, file_name_from_url, sanitize_filename, short_id};
use std::path::PathBuf;
use std::time::Duration;
use tauri::webview::DownloadEvent;
use tauri::{AppHandle, Emitter, Manager, Webview};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    View,
    Save,
    Open,
}

pub struct PendingDownload {
    pub mode: Mode,
    pub dest: PathBuf,
    pub name: String,
}

/// The intent registered by an attachment button for this URL (or, failing an exact
/// match after redirects, the latest one from the same tab in the last 15 s).
fn take_intent(st: &AppState, url: &str, label: &str) -> Option<String> {
    let mut intents = st.download_intents.lock();
    intents.retain(|i| i.at.elapsed() < Duration::from_secs(60));
    let pos = intents.iter().rposition(|i| i.url == url).or_else(|| {
        intents
            .iter()
            .rposition(|i| i.label == label && i.at.elapsed() < Duration::from_secs(15))
    });
    pos.map(|p| intents.remove(p).intent)
}

fn toast(app: &AppHandle, message: String, path: Option<String>) {
    let _ = app.emit_to(
        crate::browser::UI_LABEL,
        "toast",
        serde_json::json!({ "message": message, "path": path }),
    );
}

pub fn handle(app: &AppHandle, wv: Webview, ev: DownloadEvent<'_>) -> bool {
    let st = app.state::<AppState>();
    match ev {
        DownloadEvent::Requested { url, destination } => {
            let name = destination
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| file_name_from_url(&url));
            let viewable = crate::viewer::is_viewable(&ext_of(&name));
            let viewer_on = st.settings.read().doc_viewer_enabled;
            let mode = match take_intent(&st, url.as_str(), wv.label()).as_deref() {
                Some("save") => Mode::Save,
                Some("open") => Mode::Open,
                Some("view") if viewable => Mode::View,
                Some("view") => Mode::Save, // not a document we can show: keep it, offer Open

                _ if viewer_on && viewable => Mode::View,
                _ => Mode::Save,
            };
            let dest = if mode == Mode::View {
                st.dirs.cache.join("docs").join(format!(
                    "{}-{}",
                    short_id(),
                    sanitize_filename(&name)
                ))
            } else if destination.as_os_str().is_empty() || !destination.is_absolute() {
                st.dirs.downloads.join(sanitize_filename(&name))
            } else {
                destination.clone()
            };
            if let Some(parent) = dest.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            *destination = dest.clone();
            st.downloads
                .lock()
                .insert(url.to_string(), PendingDownload { mode, dest, name });
            true
        }
        DownloadEvent::Finished { url, path, success } => {
            let pending = st.downloads.lock().remove(url.as_str());
            let Some(p) = pending else {
                return true;
            };
            let file = path.unwrap_or_else(|| p.dest.clone());
            let file_s = file.to_string_lossy().to_string();
            if !success {
                toast(app, format!("Download failed: {}", p.name), None);
                return true;
            }
            match p.mode {
                Mode::View => {
                    let app2 = app.clone();
                    let origin = url.to_string();
                    let name = p.name.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) =
                            crate::viewer::open_file(app2.clone(), file, Some(name), Some(origin))
                                .await
                        {
                            toast(&app2, format!("Preview failed: {e}"), None);
                        }
                    });
                }
                Mode::Open => {
                    let ext = ext_of(&file_s);
                    if crate::launcher::EXEC_EXTS.contains(&ext.as_str()) {
                        // never auto-run programs/scripts that a web page handed us
                        toast(
                            app,
                            format!(
                                "Saved {} (program files are not opened automatically)",
                                p.name
                            ),
                            Some(file_s),
                        );
                    } else {
                        let _ = open::that_detached(&file);
                        toast(app, format!("Opened {}", p.name), Some(file_s));
                    }
                }
                Mode::Save => toast(app, format!("Saved {}", p.name), Some(file_s)),
            }
            true
        }
        _ => true,
    }
}
