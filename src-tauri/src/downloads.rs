//! Download hook. PDF / Word / Excel / CSV files that a site sends as "download" are
//! caught here, saved to the cache, and shown in the built-in viewer instead.
//! WebView2 does the download itself, so your cookies and Windows sign-in still apply.

use crate::state::AppState;
use crate::util::{ext_of, file_name_from_url, sanitize_filename, short_id};
use std::path::PathBuf;
use tauri::webview::DownloadEvent;
use tauri::{AppHandle, Emitter, Manager, Webview};

pub struct PendingDownload {
    pub view: bool,
    pub dest: PathBuf,
    pub name: String,
}

pub fn handle(app: &AppHandle, _wv: Webview, ev: DownloadEvent<'_>) -> bool {
    let st = app.state::<AppState>();
    match ev {
        DownloadEvent::Requested { url, destination } => {
            let name = destination
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| file_name_from_url(&url));
            let view =
                st.settings.read().doc_viewer_enabled && crate::viewer::is_viewable(&ext_of(&name));
            let dest = if view {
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
                .insert(url.to_string(), PendingDownload { view, dest, name });
            true
        }
        DownloadEvent::Finished { url, path, success } => {
            let pending = st.downloads.lock().remove(url.as_str());
            let Some(p) = pending else {
                return true;
            };
            let file = path.unwrap_or_else(|| p.dest.clone());
            if !success {
                let _ = app.emit_to(
                    crate::browser::UI_LABEL,
                    "toast",
                    serde_json::json!({ "message": format!("Download failed: {}", p.name), "path": null }),
                );
            } else if p.view {
                let app2 = app.clone();
                let origin = url.to_string();
                let name = p.name.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) =
                        crate::viewer::open_file(app2.clone(), file, Some(name), Some(origin)).await
                    {
                        let _ = app2.emit_to(
                            crate::browser::UI_LABEL,
                            "toast",
                            serde_json::json!({ "message": format!("Preview failed: {e}"), "path": null }),
                        );
                    }
                });
            } else {
                let _ = app.emit_to(
                    crate::browser::UI_LABEL,
                    "toast",
                    serde_json::json!({
                        "message": format!("Downloaded {}", p.name),
                        "path": file.to_string_lossy(),
                    }),
                );
            }
            true
        }
        _ => true,
    }
}
