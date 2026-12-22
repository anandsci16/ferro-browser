//! Instant saved copies ("snapshots") of slow intranet pages.
//!
//! After a slow page (e.g. the ISM PMS report) finishes loading, the content script sends
//! its HTML. We store an optimised, script-free copy on disk:
//!   * the hundreds of repeated <style> blocks are merged into one in <head>
//!   * <script> blocks are removed (and blocked by CSP when served)
//!   * images load lazily
//!   * <base href> points at the live server, so every link still goes to the live page
//! Next time you open that page, browser.rs shows this copy at once and swaps in the live
//! page when it has finished loading in the background.

use crate::state::AppState;
use crate::util::{esc, now_secs, warm_key};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapMeta {
    pub id: String,
    pub key: String,
    pub url: String,
    pub title: String,
    pub saved_at: i64,
    pub bytes: u64,
}

pub fn id_for(key: &str) -> String {
    // FNV-1a 64-bit: stable file name per page
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn dir(app: &AppHandle) -> PathBuf {
    app.state::<AppState>().dirs.cache.join("snapshots")
}

fn index_path(app: &AppHandle) -> PathBuf {
    app.state::<AppState>().dirs.data.join("snapshots.json")
}

pub fn load_index(data_dir: &std::path::Path) -> HashMap<String, SnapMeta> {
    let list: Vec<SnapMeta> = crate::settings::load_json(&data_dir.join("snapshots.json"));
    list.into_iter().map(|m| (m.key.clone(), m)).collect()
}

fn save_index(app: &AppHandle) {
    let list: Vec<SnapMeta> = app
        .state::<AppState>()
        .snapshots
        .lock()
        .values()
        .cloned()
        .collect();
    let _ = crate::settings::save_json(&index_path(app), &list);
}

/// A saved copy of `url`, if we have one and snapshots are enabled.
pub fn find(app: &AppHandle, url: &str) -> Option<SnapMeta> {
    let st = app.state::<AppState>();
    if !st.settings.read().snapshots_enabled {
        return None;
    }
    let meta = st.snapshots.lock().get(&warm_key(url)).cloned()?;
    dir(app)
        .join(format!("{}.html", meta.id))
        .exists()
        .then_some(meta)
}

pub fn find_by_id(app: &AppHandle, id: &str) -> Option<SnapMeta> {
    app.state::<AppState>()
        .snapshots
        .lock()
        .values()
        .find(|m| m.id == id)
        .cloned()
}

/// Should the page at `url` send us its HTML now? (rate-limited to once per 2 minutes)
pub fn wanted(app: &AppHandle, url: &str) -> bool {
    let st = app.state::<AppState>();
    if !st.settings.read().snapshots_enabled {
        return false;
    }
    let key = warm_key(url);
    let map = st.snapshots.lock();
    let wanted = match map.get(&key) {
        Some(m) => now_secs() - m.saved_at > 120,
        None => true,
    };
    wanted
}

// ------------------------------------------------------------------ HTML transform

fn tag_boundary(b: Option<&u8>) -> bool {
    matches!(b, Some(b' ' | b'>' | b'\t' | b'\n' | b'\r' | b'/'))
}

/// Remove every <tag ...>...</tag> block; returns the rest and the removed inner texts.
fn strip_blocks(html: &str, tag: &str) -> (String, Vec<String>) {
    let lower = html.to_ascii_lowercase(); // same byte offsets as `html`
    let open = format!("<{tag}");
    let close = format!("</{tag}");
    let mut out = String::with_capacity(html.len());
    let mut inners = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find(&open) {
        let start = pos + rel;
        if !tag_boundary(lower.as_bytes().get(start + open.len())) {
            out.push_str(&html[pos..start + open.len()]);
            pos = start + open.len();
            continue;
        }
        let Some(gt) = lower[start..].find('>') else {
            break;
        };
        let content_start = start + gt + 1;
        let Some(cl) = lower[content_start..].find(&close) else {
            break;
        };
        let content_end = content_start + cl;
        let end = lower[content_end..]
            .find('>')
            .map(|i| content_end + i + 1)
            .unwrap_or(lower.len());
        out.push_str(&html[pos..start]);
        inners.push(html[content_start..content_end].to_string());
        pos = end;
    }
    out.push_str(&html[pos..]);
    (out, inners)
}

/// Remove our own attachment buttons (they are added again on the live page).
fn strip_ferro_ui(html: &str) -> String {
    let marker = "<span class=\"ferro-att\">";
    let mut out = String::with_capacity(html.len());
    let mut pos = 0;
    while let Some(rel) = html[pos..].find(marker) {
        let start = pos + rel;
        out.push_str(&html[pos..start]);
        match html[start..].find("</span>") {
            Some(e) => pos = start + e + "</span>".len(),
            None => {
                pos = start;
                break;
            }
        }
    }
    out.push_str(&html[pos..]);
    out
}

/// Drop inline event-handler attributes (onclick="..." etc.). The saved copy runs no
/// scripts anyway; leaving 26 000 blocked handlers in makes Chromium report each one,
/// which tripled the render time of the ISM report.
fn strip_event_handlers(html: &str) -> String {
    let b = html.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0usize;
    while i < b.len() {
        if b[i] == b'<' && i + 1 < b.len() && b[i + 1].is_ascii_alphabetic() {
            // start tag: copy its name, then its attributes minus on*
            out.push(b'<');
            i += 1;
            while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' && b[i] != b'/' {
                out.push(b[i]);
                i += 1;
            }
            loop {
                let ws = i;
                while i < b.len() && b[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i >= b.len() {
                    out.extend_from_slice(&b[ws..]);
                    break;
                }
                if b[i] == b'>' {
                    out.extend_from_slice(&b[ws..=i]);
                    i += 1;
                    break;
                }
                if b[i] == b'/' {
                    out.extend_from_slice(&b[ws..=i]);
                    i += 1;
                    continue;
                }
                let name_start = i;
                while i < b.len()
                    && !b[i].is_ascii_whitespace()
                    && b[i] != b'='
                    && b[i] != b'>'
                    && b[i] != b'/'
                {
                    i += 1;
                }
                let name = &b[name_start..i];
                let mut end = i;
                if end < b.len() && b[end] == b'=' {
                    end += 1;
                    if end < b.len() && (b[end] == b'"' || b[end] == b'\'') {
                        let q = b[end];
                        end += 1;
                        while end < b.len() && b[end] != q {
                            end += 1;
                        }
                        end = (end + 1).min(b.len());
                    } else {
                        while end < b.len() && !b[end].is_ascii_whitespace() && b[end] != b'>' {
                            end += 1;
                        }
                    }
                }
                let handler = name.len() > 2 && name[..2].eq_ignore_ascii_case(b"on");
                if !handler {
                    out.extend_from_slice(&b[ws..end]);
                }
                i = end;
                if name_start == end {
                    // unexpected byte: copy it so we always make progress
                    out.push(b[i]);
                    i += 1;
                }
            }
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// Insert `insert` right after the opening <`tag` ...> (or at the start if absent).
pub fn insert_after_open(html: &str, tag: &str, insert: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let open = format!("<{tag}");
    let mut search = 0;
    while let Some(rel) = lower[search..].find(&open) {
        let start = search + rel;
        if tag_boundary(lower.as_bytes().get(start + open.len())) {
            if let Some(gt) = lower[start..].find('>') {
                let at = start + gt + 1;
                let mut s = String::with_capacity(html.len() + insert.len());
                s.push_str(&html[..at]);
                s.push_str(insert);
                s.push_str(&html[at..]);
                return s;
            }
        }
        search = start + open.len();
    }
    format!("{insert}{html}")
}

pub fn optimise(html: &str, page_url: &str) -> String {
    let html = strip_ferro_ui(html);
    let (html, _scripts) = strip_blocks(&html, "script");
    let (html, styles) = strip_blocks(&html, "style");
    let mut unique: Vec<String> = Vec::new();
    for s in styles {
        let t = s.trim().to_string();
        if !t.is_empty() && !unique.contains(&t) {
            unique.push(t);
        }
    }
    let html = strip_event_handlers(&html).replace(" data-vds-hidden=\"\"", "");
    let html = html.replace("<img ", "<img loading=\"lazy\" decoding=\"async\" ");
    let has_base = html.to_ascii_lowercase().contains("<base ");
    let mut head = String::new();
    if !has_base {
        head.push_str(&format!("<base href=\"{}\">", esc(page_url)));
    }
    if !unique.is_empty() {
        head.push_str("<style>");
        head.push_str(&unique.join("\n"));
        head.push_str("</style>");
    }
    insert_after_open(&html, "head", &head)
}

// ------------------------------------------------------------------ save / serve

/// Store a copy of the page at `url` (the tab's real URL).
pub fn save(app: &AppHandle, url: &str, title: &str, html: &str) -> Result<(), String> {
    let key = warm_key(url);
    let id = id_for(&key);
    let optimised = optimise(html, url);
    let d = dir(app);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let tmp = d.join(format!("{id}.tmp"));
    std::fs::write(&tmp, optimised.as_bytes()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, d.join(format!("{id}.html"))).map_err(|e| e.to_string())?;
    let meta = SnapMeta {
        id,
        key: key.clone(),
        url: url.to_string(),
        title: title.chars().take(300).collect(),
        saved_at: now_secs(),
        bytes: optimised.len() as u64,
    };
    let max_bytes = app
        .state::<AppState>()
        .settings
        .read()
        .snapshot_max_mb
        .max(50) as u64
        * 1024
        * 1024;
    let evicted: Vec<String> = {
        let st = app.state::<AppState>();
        let mut map = st.snapshots.lock();
        map.insert(key, meta);
        let mut total: u64 = map.values().map(|m| m.bytes).sum();
        let mut by_age: Vec<(i64, String)> =
            map.values().map(|m| (m.saved_at, m.key.clone())).collect();
        by_age.sort();
        let mut gone = Vec::new();
        for (_, k) in by_age {
            if total <= max_bytes || map.len() <= 1 {
                break;
            }
            if let Some(m) = map.remove(&k) {
                total = total.saturating_sub(m.bytes);
                gone.push(m.id);
            }
        }
        gone
    };
    for id in evicted {
        let _ = std::fs::remove_file(d.join(format!("{id}.html")));
    }
    save_index(app);
    Ok(())
}

pub fn clear_all(app: &AppHandle) {
    app.state::<AppState>().snapshots.lock().clear();
    let _ = std::fs::remove_dir_all(dir(app));
    save_index(app);
}

fn age_text(saved_at: i64) -> String {
    let mins = (now_secs() - saved_at).max(0) / 60;
    match mins {
        0 => "less than a minute ago".into(),
        1 => "1 minute ago".into(),
        m if m < 120 => format!("{m} minutes ago"),
        m if m < 48 * 60 => format!("{} hours ago", m / 60),
        m => format!("{} days ago", m / 1440),
    }
}

/// Body for rbdoc://localhost/snap/<id>: the stored copy plus a small banner.
pub fn serve(app: &AppHandle, id: &str) -> Option<Vec<u8>> {
    let meta = find_by_id(app, id)?;
    let html = std::fs::read_to_string(dir(app).join(format!("{id}.html"))).ok()?;
    let banner = format!(
        "<div id=\"ferro-snap\" style=\"position:sticky;top:0;z-index:2147483647;\
         font:13px/1.5 'Segoe UI',Arial,sans-serif;background:#fff6d6;color:#5a4300;\
         border-bottom:1px solid #e8cf80;padding:5px 12px\">⚡ Saved copy from {age} — shown instantly. \
         <span id=\"ferro-snap-status\">Loading the live page in the background…</span> \
         <a href=\"{live}\" style=\"color:#1d4ed8;margin-left:8px\">Open live page now</a></div>",
        age = esc(&age_text(meta.saved_at)),
        // absolute: the copy has <base href> pointing at the live server
        live = esc(&crate::viewer::doc_url(&format!("live/{id}"))),
    );
    Some(insert_after_open(&html, "body", &banner).into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optimise_page() {
        let src = "<!DOCTYPE html><html><head><title>R</title></head><body>\
                   <style>.a{color:red}</style><p>x</p><style>.a{color:red}</style>\
                   <script>alert(1)</script><img src=\"i.png\"><a href=\"r?id=1\">t</a>\
                   <span class=\"ferro-att\"><button>View</button></span><stylesheet></body></html>";
        let out = optimise(src, "http://vma/vma/ism_pms?vslid=1");
        assert!(out.contains(
            "<head><base href=\"http://vma/vma/ism_pms?vslid=1\"><style>.a{color:red}</style>"
        ));
        assert_eq!(out.matches(".a{color:red}").count(), 1);
        assert!(!out.contains("alert(1)"));
        assert!(!out.contains("ferro-att"));
        assert!(out.contains("<img loading=\"lazy\""));
        assert!(out.contains("<stylesheet>"));
    }

    #[test]
    fn handlers() {
        let src = "<td onclick=\"go('a>b')\" class=x ONMOUSEOVER='h()' title=\"on top\">one=\"1\" <b>é</b></td><!-- <a onclick=x> -->";
        let out = strip_event_handlers(src);
        assert_eq!(
            out,
            "<td class=x title=\"on top\">one=\"1\" <b>é</b></td><!-- <a> -->"
        );
    }
}
