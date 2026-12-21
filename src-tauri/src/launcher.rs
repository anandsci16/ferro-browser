//! Open folders in Windows Explorer and launch programs from the browser.
//!
//! * You (address bar, favourites, new-tab page): opens immediately.
//! * A web page (a `file://` or `\\server\share` link): folders and documents open
//!   immediately when the page is on a *trusted intranet host*; programs need your OK
//!   unless the policy / allow-list says otherwise. Anything from other sites always asks.

use crate::settings::LaunchPolicy;
use crate::state::AppState;
use crate::util::{ext_of, host_matches, is_intranet_host, percent_decode, short_id};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, Url};

pub const EXEC_EXTS: &[&str] = &[
    "exe",
    "bat",
    "cmd",
    "com",
    "msi",
    "lnk",
    "ps1",
    "vbs",
    "vbe",
    "js",
    "jse",
    "wsf",
    "wsh",
    "scr",
    "hta",
    "reg",
    "cpl",
    "msc",
    "pif",
    "appref-ms",
    "jar",
    "url",
    "application",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetKind {
    Folder,
    Program,
    Document,
    File,
    Missing,
}

pub struct PendingLaunch {
    pub path: PathBuf,
    pub kind: TargetKind,
    pub host: String,
    pub created: Instant,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LaunchRequest {
    id: String,
    host: String,
    path: String,
    kind: TargetKind,
}

fn is_drive_path(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// Accepts `file://server/share/x`, `file:///C:/x`, `\\server\share\x`, `C:\x`.
pub fn parse_target(raw: &str) -> Option<PathBuf> {
    let s = raw.trim().trim_matches('"');
    if s.is_empty() {
        return None;
    }
    let has_file_scheme = s.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("file:"));
    let p = if has_file_scheme {
        let decoded = percent_decode(&s[5..]);
        let rest = decoded.trim_start_matches(['/', '\\']);
        if rest.is_empty() {
            return None;
        }
        if is_drive_path(rest) {
            rest.replace('/', "\\")
        } else if cfg!(windows) {
            format!("\\\\{}", rest.replace('/', "\\"))
        } else {
            format!("/{rest}")
        }
    } else {
        s.to_string()
    };
    Some(PathBuf::from(p))
}

pub fn looks_like_path(s: &str) -> bool {
    let s = s.trim();
    (is_drive_path(s) && s.len() >= 3 && matches!(s.as_bytes()[2], b'\\' | b'/'))
        || s.starts_with("\\\\")
        || s.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("file:"))
}

/// May block for a while on an offline network share; call from a blocking thread.
pub fn classify(p: &Path) -> TargetKind {
    let name = p.to_string_lossy();
    let ext = ext_of(&name);
    match std::fs::metadata(p) {
        Ok(m) if m.is_dir() => TargetKind::Folder,
        Ok(_) if EXEC_EXTS.contains(&ext.as_str()) => TargetKind::Program,
        Ok(_) if crate::viewer::is_viewable(&ext) => TargetKind::Document,
        Ok(_) => TargetKind::File,
        Err(_) => TargetKind::Missing,
    }
}

pub async fn classify_async(p: PathBuf) -> TargetKind {
    tauri::async_runtime::spawn_blocking(move || classify(&p))
        .await
        .unwrap_or(TargetKind::Missing)
}

pub fn open_folder(p: &Path) {
    #[cfg(windows)]
    {
        let _ = Command::new("explorer.exe").arg(p).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = open::that_detached(p);
    }
}

/// Open Explorer with the file selected.
pub fn reveal(p: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{}\"", p.display()))
            .spawn();
    }
    #[cfg(not(windows))]
    {
        if let Some(parent) = p.parent() {
            let _ = open::that_detached(parent);
        }
    }
}

/// Start a program (or script / shortcut / installer) with optional arguments.
pub fn launch_program(p: &Path, args: &str) -> Result<(), String> {
    let ext = ext_of(&p.to_string_lossy());
    let args = args.trim();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if ext == "exe" || ext == "com" {
            let mut cmd = Command::new(p);
            if !args.is_empty() {
                cmd.raw_arg(args);
            }
            if let Some(dir) = p.parent() {
                cmd.current_dir(dir);
            }
            return cmd.spawn().map(|_| ()).map_err(|e| e.to_string());
        }
        if (ext == "bat" || ext == "cmd") && !args.is_empty() {
            let mut cmd = Command::new("cmd.exe");
            cmd.arg("/C").arg(p).raw_arg(args);
            if let Some(dir) = p.parent() {
                cmd.current_dir(dir);
            }
            return cmd.spawn().map(|_| ()).map_err(|e| e.to_string());
        }
    }
    let _ = (ext, args);
    // .lnk, .msi, scripts... -> let Windows decide how to open it.
    open::that_detached(p).map_err(|e| e.to_string())
}

fn toast(app: &AppHandle, message: String, path: Option<String>) {
    let _ = app.emit_to(
        crate::browser::UI_LABEL,
        "toast",
        serde_json::json!({ "message": message, "path": path }),
    );
}

/// Something YOU asked for (address bar, favourite, new-tab page): no prompt.
pub async fn open_user_target(app: &AppHandle, path: PathBuf, args: &str) -> Result<(), String> {
    let kind = classify_async(path.clone()).await;
    let viewer_on = app.state::<AppState>().settings.read().doc_viewer_enabled;
    match kind {
        TargetKind::Folder => open_folder(&path),
        TargetKind::Program => launch_program(&path, args)?,
        TargetKind::Document if viewer_on => {
            crate::viewer::open_file(app.clone(), path.clone(), None, None).await?
        }
        TargetKind::Document | TargetKind::File => {
            open::that_detached(&path).map_err(|e| e.to_string())?
        }
        TargetKind::Missing => {
            return Err(format!("Not found or not reachable: {}", path.display()))
        }
    }
    Ok(())
}

fn is_allowed_program(allowed: &[String], p: &Path) -> bool {
    let s = p.to_string_lossy().to_ascii_lowercase();
    allowed
        .iter()
        .map(|a| a.trim().to_ascii_lowercase())
        .any(|a| !a.is_empty() && (s == a || crate::util::glob_match(&a, &s)))
}

/// A web page asked to open `raw` (file:// link etc.). `origin` = the tab's real URL.
pub async fn request_from_page(app: AppHandle, origin: Option<Url>, raw: String) {
    let Some(path) = parse_target(&raw) else {
        return;
    };
    let host = origin
        .as_ref()
        .and_then(|u| u.host_str().map(|h| h.to_string()))
        .unwrap_or_default();
    let (trusted, policy, allowed, viewer_on) = {
        let st = app.state::<AppState>();
        let s = st.settings.read();
        (
            is_intranet_host(&host, &s.trusted_hosts),
            s.launch_policy.clone(),
            s.allowed_programs.clone(),
            s.doc_viewer_enabled,
        )
    };
    let kind = classify_async(path.clone()).await;
    match kind {
        TargetKind::Missing => toast(
            &app,
            format!("Not found or not reachable: {}", path.display()),
            None,
        ),
        TargetKind::Folder if trusted => open_folder(&path),
        TargetKind::Document if trusted && viewer_on => {
            if let Err(e) = crate::viewer::open_file(app.clone(), path, None, None).await {
                toast(&app, e, None);
            }
        }
        TargetKind::Program
            if trusted
                && (policy == LaunchPolicy::TrustedNoPrompt
                    || is_allowed_program(&allowed, &path)) =>
        {
            if let Err(e) = launch_program(&path, "") {
                toast(&app, e, None);
            }
        }
        _ => ask(&app, host, path, kind),
    }
}

fn ask(app: &AppHandle, host: String, path: PathBuf, kind: TargetKind) {
    let id = short_id();
    let st = app.state::<AppState>();
    {
        let mut pending = st.launches.lock();
        pending.retain(|_, p| p.created.elapsed() < Duration::from_secs(300));
        if pending.len() > 20 {
            return; // a page is spamming requests
        }
        pending.insert(
            id.clone(),
            PendingLaunch {
                path: path.clone(),
                kind,
                host: host.clone(),
                created: Instant::now(),
            },
        );
    }
    let _ = app.emit_to(
        crate::browser::UI_LABEL,
        "launch-request",
        LaunchRequest {
            id,
            host,
            path: path.to_string_lossy().to_string(),
            kind,
        },
    );
    if let Some(ui) = app.get_webview(crate::browser::UI_LABEL) {
        let _ = ui.set_focus();
    }
}

/// The user answered the prompt: "allow" | "always" | "deny".
pub async fn resolve(app: AppHandle, id: String, decision: String) -> Result<(), String> {
    let pending = app.state::<AppState>().launches.lock().remove(&id);
    let Some(p) = pending else {
        return Err("This request has expired.".into());
    };
    if decision == "deny" || p.created.elapsed() > Duration::from_secs(300) {
        return Ok(());
    }
    if decision == "always" {
        let st = app.state::<AppState>();
        let snapshot = {
            let mut s = st.settings.write();
            match p.kind {
                TargetKind::Program => {
                    let entry = p.path.to_string_lossy().to_string();
                    if !s
                        .allowed_programs
                        .iter()
                        .any(|a| a.eq_ignore_ascii_case(&entry))
                    {
                        s.allowed_programs.push(entry);
                    }
                    // the allow-list only applies to trusted hosts
                    if !p.host.is_empty() && !host_matches(&s.trusted_hosts, &p.host) {
                        s.trusted_hosts.push(p.host.clone());
                    }
                }
                _ => {
                    if !p.host.is_empty() && !host_matches(&s.trusted_hosts, &p.host) {
                        s.trusted_hosts.push(p.host.clone());
                    }
                }
            }
            s.clone()
        };
        let _ = crate::settings::save_json(&st.dirs.config.join("settings.json"), &snapshot);
    }
    match p.kind {
        TargetKind::Folder => open_folder(&p.path),
        TargetKind::Program => launch_program(&p.path, "")?,
        TargetKind::Document => crate::viewer::open_file(app.clone(), p.path, None, None).await?,
        TargetKind::File => open::that_detached(&p.path).map_err(|e| e.to_string())?,
        TargetKind::Missing => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets() {
        assert!(looks_like_path(r"C:\Users"));
        assert!(looks_like_path(r"\\server\share"));
        assert!(looks_like_path("file:///C:/x"));
        assert!(!looks_like_path("c:foo"));
        assert!(!looks_like_path("https://x"));
        let p = parse_target("file:///C:/Program%20Files/x.exe").unwrap();
        assert_eq!(p.to_string_lossy(), r"C:\Program Files\x.exe");
    }
}
