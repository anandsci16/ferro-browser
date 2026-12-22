//! Auto-login: saved usernames + passwords are filled (and optionally submitted)
//! when a matching page finishes loading.
//!
//! * Passwords live in the OS credential store (Windows Credential Manager), never in JSON.
//! * A login is only filled when the tab's *real* URL has exactly the saved origin and is
//!   https, or http on an intranet host (single-label names like `vma`, private IPs,
//!   trusted hosts). Any page of that site counts; the saved path only breaks ties.
//! * Auto-submit is rate-limited so a wrong password can't cause a login loop.
//! * For Windows single sign-on (NTLM/Kerberos) intranet sites, add the hosts to
//!   Settings -> "Windows single sign-on hosts" instead: WebView2 then logs in silently.

use crate::settings::SavedLogin;
use crate::state::AppState;
use crate::util::{host_matches, is_intranet_host, origin_string, same_origin, short_id};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, Url, Webview};

const SERVICE: &str = "FerroBrowser-AutoLogin";
const AUTOFILL_JS: &str = include_str!("../scripts/autofill.js");

/// Passwords live in Ferro's encrypted vault (vault.rs), which travels with portable
/// copies. Older versions used the Windows Credential Manager: those are moved over.
pub fn set_password(app: &AppHandle, id: &str, password: &str) -> Result<(), String> {
    app.state::<AppState>().vault.set(id, password)
}

fn legacy_password(id: &str) -> Option<String> {
    keyring::Entry::new(SERVICE, id)
        .and_then(|e| e.get_password())
        .ok()
}

pub fn get_password(app: &AppHandle, id: &str) -> Option<String> {
    let st = app.state::<AppState>();
    if let Some(p) = st.vault.get(id) {
        return Some(p);
    }
    let p = legacy_password(id)?;
    let _ = st.vault.set(id, &p);
    Some(p)
}

pub fn delete_password(app: &AppHandle, id: &str) {
    app.state::<AppState>().vault.remove(id);
    if let Ok(e) = keyring::Entry::new(SERVICE, id) {
        let _ = e.delete_credential();
    }
}

/// Move passwords saved by earlier versions into the vault (runs once at start-up).
pub fn migrate_legacy(app: &AppHandle) {
    let ids: Vec<String> = app
        .state::<AppState>()
        .logins
        .read()
        .iter()
        .map(|l| l.id.clone())
        .collect();
    for id in ids {
        let _ = get_password(app, &id);
    }
}

pub fn login_matches(login: &SavedLogin, url: &Url, trusted: &[String]) -> bool {
    let Ok(prefix) = Url::parse(login.url_prefix.trim()) else {
        return false;
    };
    if !same_origin(&prefix, url) {
        return false;
    }
    url.scheme() == "https"
        || url
            .host_str()
            .map(|h| is_intranet_host(h, trusted))
            .unwrap_or(false)
}

/// Prefer the saved login whose path matches this page best.
fn path_score(login: &SavedLogin, url: &Url) -> usize {
    match Url::parse(login.url_prefix.trim()) {
        Ok(p) if url.path().starts_with(p.path().trim_end_matches('/')) => 1000 + p.path().len(),
        _ => 0,
    }
}

fn allow_autosubmit(app: &AppHandle, id: &str) -> bool {
    let st = app.state::<AppState>();
    let mut map = st.autosubmits.lock();
    let times = map.entry(id.to_string()).or_default();
    times.retain(|t| t.elapsed() < Duration::from_secs(120));
    if times.len() >= 2 {
        return false;
    }
    times.push(Instant::now());
    true
}

/// Called from the page-load hook when a tab finishes loading.
pub fn on_page_finished(app: &AppHandle, wv: &Webview, url: &Url) {
    if !matches!(url.scheme(), "http" | "https") {
        return;
    }
    let st = app.state::<AppState>();
    let trusted = st.settings.read().trusted_hosts.clone();
    let login = st
        .logins
        .read()
        .iter()
        .filter(|l| login_matches(l, url, &trusted))
        .max_by_key(|l| path_score(l, url))
        .cloned();
    let Some(login) = login else {
        return;
    };
    let app = app.clone();
    let wv = wv.clone();
    tauri::async_runtime::spawn(async move {
        let (id, app3) = (login.id.clone(), app.clone());
        let password = tauri::async_runtime::spawn_blocking(move || get_password(&app3, &id))
            .await
            .ok()
            .flatten();
        let Some(password) = password else {
            return;
        };
        // Re-check the tab is still on the same site before handing over the password.
        match wv.url() {
            Ok(current) if login_matches(&login, &current, &trusted) => {}
            _ => return,
        }
        let auto_submit = login.auto_submit && allow_autosubmit(&app, &login.id);
        let cfg = serde_json::json!({
            "id": login.id,
            "username": login.username,
            "password": password,
            "usernameSelector": login.username_selector,
            "passwordSelector": login.password_selector,
            "submitSelector": login.submit_selector,
            "autoSubmit": auto_submit,
        });
        let _ = wv.eval(AUTOFILL_JS.replace("__FERRO_LOGIN__", &cfg.to_string()));
    });
}

// ---------- "Save this login?" ----------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginOffer {
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
}

pub struct PendingOffer {
    pub url: Url,
    pub username: String,
    pub password: String,
    pub created: Instant,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OfferEvent {
    id: String,
    origin: String,
    username: String,
    update: bool,
}

/// The content script saw a login form being submitted on `url` (the tab's real URL).
pub async fn offer(app: AppHandle, url: Url, offer: LoginOffer) {
    if offer.password.is_empty() || offer.password.len() > 512 || offer.username.len() > 512 {
        return;
    }
    let host = url.host_str().unwrap_or("").to_string();
    let (enabled, never, trusted) = {
        let st = app.state::<AppState>();
        let s = st.settings.read();
        (
            s.offer_save_logins,
            s.never_save_hosts.clone(),
            s.trusted_hosts.clone(),
        )
    };
    if !enabled || host_matches(&never, &host) {
        return;
    }
    if url.scheme() != "https" && !is_intranet_host(&host, &trusted) {
        return; // don't offer to store passwords typed into plain-http internet sites
    }
    // Already saved with the same password?
    let existing = {
        let st = app.state::<AppState>();
        let logins = st.logins.read();
        logins
            .iter()
            .find(|l| {
                l.username == offer.username
                    && Url::parse(&l.url_prefix)
                        .map(|p| same_origin(&p, &url))
                        .unwrap_or(false)
            })
            .map(|l| l.id.clone())
    };
    if let Some(id) = &existing {
        let id = id.clone();
        let app3 = app.clone();
        let current = tauri::async_runtime::spawn_blocking(move || get_password(&app3, &id))
            .await
            .ok()
            .flatten();
        if current.as_deref() == Some(offer.password.as_str()) {
            return;
        }
    }
    let id = short_id();
    {
        let st = app.state::<AppState>();
        let mut pending = st.login_offers.lock();
        pending.retain(|_, p| {
            p.created.elapsed() < Duration::from_secs(180) && !same_origin(&p.url, &url)
        });
        pending.insert(
            id.clone(),
            PendingOffer {
                url: url.clone(),
                username: offer.username.clone(),
                password: offer.password,
                created: Instant::now(),
            },
        );
    }
    let _ = app.emit_to(
        crate::browser::UI_LABEL,
        "save-login-offer",
        OfferEvent {
            id,
            origin: origin_string(&url),
            username: offer.username,
            update: existing.is_some(),
        },
    );
}

/// decision: "save" | "save-auto" | "never" | "dismiss"
pub async fn resolve_offer(app: AppHandle, id: String, decision: String) -> Result<(), String> {
    let pending = app.state::<AppState>().login_offers.lock().remove(&id);
    let Some(p) = pending else {
        return Ok(());
    };
    let st = app.state::<AppState>();
    match decision.as_str() {
        "never" => {
            let snapshot = {
                let mut s = st.settings.write();
                if let Some(h) = p.url.host_str() {
                    s.never_save_hosts.push(h.to_string());
                }
                s.clone()
            };
            crate::settings::save_json(&st.dirs.config.join("settings.json"), &snapshot)
                .map_err(|e| e.to_string())?;
        }
        "save" | "save-auto" => {
            let auto = decision == "save-auto";
            let mut prefix = p.url.clone();
            prefix.set_query(None);
            prefix.set_fragment(None);
            let login_id = {
                let logins = st.logins.read();
                logins
                    .iter()
                    .find(|l| {
                        l.username == p.username
                            && Url::parse(&l.url_prefix)
                                .map(|u| same_origin(&u, &p.url))
                                .unwrap_or(false)
                    })
                    .map(|l| l.id.clone())
            };
            let id = login_id.clone().unwrap_or_else(short_id);
            let (pw_id, pw) = (id.clone(), p.password.clone());
            let app3 = app.clone();
            tauri::async_runtime::spawn_blocking(move || set_password(&app3, &pw_id, &pw))
                .await
                .map_err(|e| e.to_string())??;
            let snapshot = {
                let mut logins = st.logins.write();
                if let Some(l) = logins.iter_mut().find(|l| l.id == id) {
                    l.auto_submit = auto || l.auto_submit;
                } else {
                    logins.push(SavedLogin {
                        id,
                        url_prefix: format!("{}/", origin_string(&prefix)),
                        username: p.username,
                        auto_submit: auto,
                        ..Default::default()
                    });
                }
                logins.clone()
            };
            crate::settings::save_json(&st.dirs.config.join("logins.json"), &snapshot)
                .map_err(|e| e.to_string())?;
        }
        _ => {}
    }
    Ok(())
}
