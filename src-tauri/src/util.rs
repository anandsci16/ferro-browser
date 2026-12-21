//! Small helpers shared by every module.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use url::Url;

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Case-insensitive glob match where `*` matches any run of characters.
/// Used for host lists such as `*.corp.local`, `intranet`, `10.20.*`.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p = pattern.trim().to_ascii_lowercase();
    let t = text.trim().to_ascii_lowercase();
    if p.is_empty() {
        return false;
    }
    let (pb, tb) = (p.as_bytes(), t.as_bytes());
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut mark = 0usize;
    while ti < tb.len() {
        if pi < pb.len() && pb[pi] == b'*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if pi < pb.len() && pb[pi] == tb[ti] {
            pi += 1;
            ti += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < pb.len() && pb[pi] == b'*' {
        pi += 1;
    }
    pi == pb.len()
}

pub fn host_matches(patterns: &[String], host: &str) -> bool {
    !host.is_empty() && patterns.iter().any(|p| glob_match(p, host))
}

/// Intranet = listed in trusted hosts, a single-label name (`vma`, `intranet`),
/// a private / loopback IP, or a typical internal suffix (.local, .corp, ...).
pub fn is_intranet_host(host: &str, trusted: &[String]) -> bool {
    let h = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if h.is_empty() {
        return false;
    }
    if host_matches(trusted, &h) {
        return true;
    }
    if let Ok(ip) = h.parse::<std::net::Ipv4Addr>() {
        return ip.is_private() || ip.is_loopback() || ip.is_link_local();
    }
    if h.starts_with('[') || h.contains(':') {
        return h == "[::1]" || h == "::1";
    }
    if !h.contains('.') {
        return true;
    }
    [
        ".local",
        ".lan",
        ".corp",
        ".internal",
        ".intranet",
        ".home.arpa",
        ".localdomain",
    ]
    .iter()
    .any(|suffix| h.ends_with(suffix))
}

pub fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

pub fn origin_string(u: &Url) -> String {
    u.origin().ascii_serialization()
}

/// Strip the #fragment so the same page is not indexed twice.
pub fn normalize_url(u: &str) -> Option<String> {
    let mut url = Url::parse(u).ok()?;
    url.set_fragment(None);
    Some(url.to_string())
}

/// Key used to match a URL against pre-loaded ("warm") pages.
pub fn warm_key(u: &str) -> String {
    normalize_url(u)
        .unwrap_or_else(|| u.to_string())
        .trim_end_matches('/')
        .to_string()
}

/// True for our own built-in pages (new-tab page, document viewer, IPC).
pub fn is_app_url(u: &str) -> bool {
    match Url::parse(u) {
        Ok(url) => {
            matches!(url.scheme(), "tauri" | "rbdoc" | "ipc")
                || matches!(
                    url.host_str(),
                    Some("tauri.localhost") | Some("rbdoc.localhost") | Some("ipc.localhost")
                )
        }
        Err(_) => true,
    }
}

/// "example.com", "wiki.corp.local", "10.1.2.3", "localhost" (port allowed).
pub fn looks_like_url_host(host: &str) -> bool {
    let h = host.split(':').next().unwrap_or(host);
    if h.eq_ignore_ascii_case("localhost") || h.parse::<std::net::Ipv4Addr>().is_ok() {
        return true;
    }
    let parts: Vec<&str> = h.split('.').collect();
    parts.len() >= 2
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_alphanumeric() || c == '-'))
        && parts
            .last()
            .map(|t| t.len() >= 2 && t.chars().all(|c| c.is_alphabetic()))
            .unwrap_or(false)
}

pub fn is_http(u: &str) -> bool {
    (u.starts_with("http://") || u.starts_with("https://")) && !is_app_url(u)
}

/// Minimal HTML escaping for text and attribute values.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Lower-case file extension without the dot ("" if none).
pub fn ext_of(name: &str) -> String {
    Path::new(name.split(['?', '#']).next().unwrap_or(name))
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

pub fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').to_string();
    if trimmed.is_empty() {
        "download".into()
    } else {
        trimmed.chars().take(150).collect()
    }
}

pub fn file_name_from_url(u: &Url) -> String {
    u.path_segments()
        .and_then(|mut s| s.next_back().map(|x| x.to_string()))
        .filter(|s| !s.is_empty())
        .map(|s| percent_decode(&s))
        .unwrap_or_else(|| u.host_str().unwrap_or("download").to_string())
}

/// Collapse all whitespace runs into single spaces.
pub fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_space = true;
    for c in s.chars() {
        if c.is_whitespace() {
            if !last_space {
                out.push(' ');
                last_space = true;
            }
        } else {
            out.push(c);
            last_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

pub fn truncate_chars(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    s.chars().take(max).collect()
}

pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn url_encode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

pub fn short_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        assert!(glob_match("*.corp.local", "wiki.corp.local"));
        assert!(!glob_match("*.corp.local", "corp.local.evil.com"));
        assert!(glob_match("intranet", "INTRANET"));
        assert!(glob_match("10.20.*", "10.20.1.5"));
        assert!(!glob_match("", "x"));
    }

    #[test]
    fn intranet() {
        let t: Vec<String> = vec!["portal.example.com".into()];
        assert!(is_intranet_host("vma", &t));
        assert!(is_intranet_host("10.1.2.3", &t));
        assert!(is_intranet_host("192.168.0.9", &t));
        assert!(is_intranet_host("wiki.corp", &t));
        assert!(is_intranet_host("portal.example.com", &t));
        assert!(!is_intranet_host("google.com", &t));
        assert!(!is_intranet_host("8.8.8.8", &t));
    }

    #[test]
    fn decode() {
        assert_eq!(percent_decode("a%20b"), "a b");
        assert_eq!(percent_decode("100%"), "100%");
    }
}
