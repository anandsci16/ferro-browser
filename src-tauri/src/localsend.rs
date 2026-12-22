//! LocalSend built into the browser (protocol v2, https://github.com/localsend/protocol).
//!
//! * Ferro announces itself on the LAN every few seconds (multicast 224.0.0.167:53317),
//!   so it is always listed in the LocalSend app on your phone.
//! * Text you send from the phone lands in Ferro's clipboard history, is put on the
//!   Windows clipboard, and pops up with a "Paste into page" button.
//! * Files you send are saved to Downloads\LocalSend.
//! * You can send text / the current page link to any phone listed under 📋 → LocalSend.
//!
//! Ferro serves plain HTTP on the LAN (LocalSend's "encryption off" mode); phones that use
//! HTTPS are still reachable for sending (their self-signed certificate is accepted).

use crate::state::AppState;
use crate::util::{now_secs, sanitize_filename, short_id};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const MULTICAST: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 167);
const PORT: u16 = 53317;
const MAX_TEXT_UPLOAD: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub alias: String,
    pub fingerprint: String,
    pub ip: String,
    pub port: u16,
    pub protocol: String,
    pub device_type: String,
    pub device_model: String,
    pub last_seen: i64,
}

struct Upload {
    file_name: String,
    size: u64,
    token: String,
    text: bool,
}

struct Session {
    from: String,
    ip: IpAddr,
    files: HashMap<String, Upload>,
    created: Instant,
}

pub struct LocalSend {
    pub alias: String,
    pub fingerprint: String,
    pub port: Mutex<u16>,
    pub running: Mutex<bool>,
    pub devices: Mutex<HashMap<String, Device>>,
    sessions: Mutex<HashMap<String, Session>>,
    client: reqwest::Client,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Identity {
    fingerprint: String,
}

impl LocalSend {
    pub fn new(config: &std::path::Path, alias: String) -> Self {
        // keep the same fingerprint across restarts so phones recognise "favourite" devices
        let id_path = config.join("localsend.json");
        let mut ident: Identity = crate::settings::load_json(&id_path);
        if ident.fingerprint.is_empty() {
            ident.fingerprint = uuid::Uuid::new_v4().simple().to_string();
            let _ = crate::settings::save_json(&id_path, &ident);
        }
        let client = reqwest::Client::builder()
            .danger_accept_invalid_certs(true) // LocalSend devices use self-signed certificates
            .timeout(Duration::from_secs(90))
            .connect_timeout(Duration::from_secs(4))
            .build()
            .unwrap_or_default();
        Self {
            alias,
            fingerprint: ident.fingerprint,
            port: Mutex::new(PORT),
            running: Mutex::new(false),
            devices: Mutex::new(HashMap::new()),
            sessions: Mutex::new(HashMap::new()),
            client,
        }
    }

    fn info(&self, announce: Option<bool>) -> Value {
        let mut v = json!({
            "alias": self.alias,
            "version": "2.0",
            "deviceModel": "Ferro Browser",
            "deviceType": "desktop",
            "fingerprint": self.fingerprint,
            "port": *self.port.lock(),
            "protocol": "http",
            "download": false,
        });
        if let Some(a) = announce {
            v["announce"] = json!(a);
        }
        v
    }

    pub fn device_list(&self) -> Vec<Device> {
        let mut v: Vec<Device> = self
            .devices
            .lock()
            .values()
            .filter(|d| now_secs() - d.last_seen < 15 * 60)
            .cloned()
            .collect();
        v.sort_by(|a, b| b.last_seen.cmp(&a.last_seen));
        v
    }
}

fn ls(app: &AppHandle) -> std::sync::Arc<LocalSend> {
    app.state::<AppState>().localsend.clone()
}

fn toast(app: &AppHandle, message: String, path: Option<String>) {
    let _ = app.emit_to(
        crate::browser::UI_LABEL,
        "toast",
        json!({ "message": message, "path": path }),
    );
}

fn remember_device(app: &AppHandle, v: &Value, ip: IpAddr) {
    let me = ls(app);
    let fp = v["fingerprint"].as_str().unwrap_or("").to_string();
    if fp.is_empty() || fp == me.fingerprint {
        return;
    }
    let dev = Device {
        alias: v["alias"]
            .as_str()
            .unwrap_or("LocalSend device")
            .to_string(),
        fingerprint: fp.clone(),
        ip: ip.to_string(),
        port: v["port"].as_u64().unwrap_or(PORT as u64) as u16,
        protocol: v["protocol"].as_str().unwrap_or("https").to_string(),
        device_type: v["deviceType"].as_str().unwrap_or("mobile").to_string(),
        device_model: v["deviceModel"].as_str().unwrap_or("").to_string(),
        last_seen: now_secs(),
    };
    let is_new = me.devices.lock().insert(fp, dev).is_none();
    if is_new {
        let _ = app.emit_to(
            crate::browser::UI_LABEL,
            "localsend-devices",
            me.device_list(),
        );
    }
}

// ------------------------------------------------------------------ start-up

pub fn start(app: AppHandle) {
    if !app.state::<AppState>().settings.read().localsend_enabled {
        return;
    }
    let me = ls(&app);
    // HTTP server: 53317, or the next free port if the LocalSend app itself runs here
    let mut server = None;
    for port in PORT..PORT + 4 {
        if let Ok(s) = tiny_http::Server::http(SocketAddr::from(([0, 0, 0, 0], port))) {
            *me.port.lock() = port;
            server = Some(s);
            break;
        }
    }
    let Some(server) = server else {
        eprintln!("LocalSend: no free port");
        return;
    };
    *me.running.lock() = true;
    let app_http = app.clone();
    std::thread::Builder::new()
        .name("ferro-localsend-http".into())
        .spawn(move || {
            for req in server.incoming_requests() {
                handle_http(&app_http, req);
            }
        })
        .ok();

    let app_udp = app.clone();
    std::thread::Builder::new()
        .name("ferro-localsend-udp".into())
        .spawn(move || udp_loop(app_udp))
        .ok();

    let app_announce = app.clone();
    std::thread::Builder::new()
        .name("ferro-localsend-announce".into())
        .spawn(move || {
            let mut n = 0u32;
            loop {
                announce(&app_announce, true);
                n += 1;
                // often right after start, then a steady signal every 10 s
                std::thread::sleep(Duration::from_secs(if n < 12 { 3 } else { 10 }));
            }
        })
        .ok();
}

fn ipv4_interfaces() -> Vec<Ipv4Addr> {
    if_addrs::get_if_addrs()
        .map(|list| {
            list.into_iter()
                .filter(|i| !i.is_loopback())
                .filter_map(|i| match i.ip() {
                    IpAddr::V4(v4) if !v4.is_link_local() => Some(v4),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn announce(app: &AppHandle, announce: bool) {
    let msg = ls(app).info(Some(announce)).to_string();
    let target = SocketAddr::from((MULTICAST, PORT));
    let ifaces = ipv4_interfaces();
    if ifaces.is_empty() {
        if let Ok(s) = UdpSocket::bind("0.0.0.0:0") {
            let _ = s.send_to(msg.as_bytes(), target);
        }
        return;
    }
    for ip in ifaces {
        if let Ok(s) = UdpSocket::bind(SocketAddr::from((ip, 0))) {
            let _ = s.set_multicast_ttl_v4(1);
            let _ = s.send_to(msg.as_bytes(), target);
        }
    }
}

fn udp_loop(app: AppHandle) {
    use socket2::{Domain, Protocol, Socket, Type};
    let sock = match Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("LocalSend UDP: {e}");
            return;
        }
    };
    let _ = sock.set_reuse_address(true);
    if let Err(e) = sock.bind(&SocketAddr::from(([0, 0, 0, 0], PORT)).into()) {
        eprintln!("LocalSend UDP bind: {e}");
        return;
    }
    let ifaces = ipv4_interfaces();
    if ifaces.is_empty() {
        let _ = sock.join_multicast_v4(&MULTICAST, &Ipv4Addr::UNSPECIFIED);
    }
    for ip in &ifaces {
        let _ = sock.join_multicast_v4(&MULTICAST, ip);
    }
    let udp: UdpSocket = sock.into();
    let mut buf = vec![0u8; 8192];
    loop {
        let Ok((n, from)) = udp.recv_from(&mut buf) else {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        let Ok(v) = serde_json::from_slice::<Value>(&buf[..n]) else {
            continue;
        };
        if v["fingerprint"].as_str() == Some(ls(&app).fingerprint.as_str()) {
            continue;
        }
        remember_device(&app, &v, from.ip());
        if v["announce"].as_bool().unwrap_or(false) {
            // answer so the phone lists us: HTTP register first, multicast as fallback
            let app2 = app.clone();
            let ip = from.ip();
            let port = v["port"].as_u64().unwrap_or(PORT as u64) as u16;
            let proto = v["protocol"].as_str().unwrap_or("https").to_string();
            tauri::async_runtime::spawn(async move {
                let me = ls(&app2);
                let url = format!("{proto}://{ip}:{port}/api/localsend/v2/register");
                let ok = me
                    .client
                    .post(url)
                    .timeout(Duration::from_secs(4))
                    .json(&me.info(None))
                    .send()
                    .await
                    .is_ok();
                if !ok {
                    announce(&app2, false);
                }
            });
        }
    }
}

// ------------------------------------------------------------------ HTTP server

fn reply_json(req: tiny_http::Request, status: u16, v: &Value) {
    let header = tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]);
    let mut resp = tiny_http::Response::from_string(v.to_string()).with_status_code(status);
    if let Ok(h) = header {
        resp = resp.with_header(h);
    }
    let _ = req.respond(resp);
}

fn reply_empty(req: tiny_http::Request, status: u16) {
    let _ = req.respond(tiny_http::Response::empty(status));
}

fn query_param(url: &str, key: &str) -> Option<String> {
    let q = url.split_once('?')?.1;
    url::form_urlencoded::parse(q.as_bytes())
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

fn read_json(req: &mut tiny_http::Request) -> Option<Value> {
    let mut body = Vec::new();
    req.as_reader()
        .take(2 * 1024 * 1024)
        .read_to_end(&mut body)
        .ok()?;
    serde_json::from_slice(&body).ok()
}

fn handle_http(app: &AppHandle, mut req: tiny_http::Request) {
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("").to_string();
    let ip = req
        .remote_addr()
        .map(|a| a.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
    let me = ls(app);
    let method = req.method().clone();
    match (&method, path.as_str()) {
        (tiny_http::Method::Post, "/api/localsend/v2/register")
        | (tiny_http::Method::Post, "/api/localsend/v1/register") => {
            if let Some(v) = read_json(&mut req) {
                remember_device(app, &v, ip);
            }
            reply_json(req, 200, &me.info(None));
        }
        (tiny_http::Method::Get, "/api/localsend/v2/info")
        | (tiny_http::Method::Get, "/api/localsend/v1/info") => {
            reply_json(req, 200, &me.info(None))
        }
        (tiny_http::Method::Post, "/api/localsend/v2/prepare-upload") => {
            prepare_upload(app, req, ip)
        }
        (tiny_http::Method::Post, "/api/localsend/v2/upload") => upload(app, req, &url, ip),
        (tiny_http::Method::Post, "/api/localsend/v2/cancel") => {
            if let Some(id) = query_param(&url, "sessionId") {
                me.sessions.lock().remove(&id);
            }
            reply_empty(req, 200);
        }
        _ => reply_empty(req, 404),
    }
}

/// Text sent from a phone: history + Windows clipboard + a pop-up with "Paste into page".
fn received_text(app: &AppHandle, from: &str, text: &str) {
    let source = format!("LocalSend: {from}");
    let auto_copy = app.state::<AppState>().settings.read().localsend_auto_copy;
    crate::clips::add_and_notify(app, text, &source);
    if auto_copy {
        let _ = crate::clips::set_system_clipboard(text);
        app.state::<AppState>().clips.is_new_clipboard_text(text);
    }
    let _ = app.emit_to(
        crate::browser::UI_LABEL,
        "localsend-text",
        json!({ "from": from, "text": text, "copied": auto_copy }),
    );
}

fn is_text_type(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    t == "text" || t.starts_with("text/plain")
}

fn prepare_upload(app: &AppHandle, mut req: tiny_http::Request, ip: IpAddr) {
    let me = ls(app);
    let Some(body) = read_json(&mut req) else {
        return reply_empty(req, 400);
    };
    let from = body["info"]["alias"]
        .as_str()
        .unwrap_or("phone")
        .to_string();
    remember_device(app, &body["info"], ip);
    let Some(files) = body["files"].as_object() else {
        return reply_empty(req, 400);
    };
    // A text message: the whole text is in `preview`, no upload needed.
    let all_text_with_preview = !files.is_empty()
        && files.values().all(|f| {
            is_text_type(f["fileType"].as_str().unwrap_or(""))
                && f["preview"].as_str().is_some_and(|p| !p.is_empty())
        });
    if all_text_with_preview {
        for f in files.values() {
            if let Some(t) = f["preview"].as_str() {
                received_text(app, &from, t);
            }
        }
        return reply_empty(req, 204);
    }
    if !app
        .state::<AppState>()
        .settings
        .read()
        .localsend_accept_files
    {
        toast(
            app,
            format!("📱 {from} tried to send files (turned off in Settings)"),
            None,
        );
        return reply_empty(req, 403);
    }
    let session_id = short_id();
    let mut uploads = HashMap::new();
    let mut tokens = serde_json::Map::new();
    for (id, f) in files {
        let token = short_id();
        tokens.insert(id.clone(), json!(token));
        uploads.insert(
            id.clone(),
            Upload {
                file_name: f["fileName"].as_str().unwrap_or("file").to_string(),
                size: f["size"].as_u64().unwrap_or(0),
                token,
                text: is_text_type(f["fileType"].as_str().unwrap_or("")),
            },
        );
    }
    {
        let mut sessions = me.sessions.lock();
        sessions.retain(|_, s| s.created.elapsed() < Duration::from_secs(3600));
        sessions.insert(
            session_id.clone(),
            Session {
                from: from.clone(),
                ip,
                files: uploads,
                created: Instant::now(),
            },
        );
    }
    toast(
        app,
        format!("📱 Receiving {} file(s) from {from}…", files.len()),
        None,
    );
    reply_json(
        req,
        200,
        &json!({ "sessionId": session_id, "files": tokens }),
    );
}

fn unique_path(dir: &std::path::Path, name: &str) -> PathBuf {
    let clean = sanitize_filename(name);
    let mut p = dir.join(&clean);
    let (stem, ext) = match clean.rsplit_once('.') {
        Some((s, e)) => (s.to_string(), format!(".{e}")),
        None => (clean.clone(), String::new()),
    };
    let mut i = 1;
    while p.exists() {
        p = dir.join(format!("{stem} ({i}){ext}"));
        i += 1;
    }
    p
}

fn upload(app: &AppHandle, mut req: tiny_http::Request, url: &str, ip: IpAddr) {
    let me = ls(app);
    let (Some(sid), Some(fid), Some(token)) = (
        query_param(url, "sessionId"),
        query_param(url, "fileId"),
        query_param(url, "token"),
    ) else {
        return reply_empty(req, 400);
    };
    let found = {
        let mut sessions = me.sessions.lock();
        match sessions.get_mut(&sid) {
            Some(s) if s.ip == ip => match s.files.remove(&fid) {
                Some(f) if f.token == token => Some((s.from.clone(), f)),
                _ => None,
            },
            _ => None,
        }
    };
    let Some((from, file)) = found else {
        return reply_empty(req, 403);
    };
    if file.text && file.size <= MAX_TEXT_UPLOAD {
        let mut body = String::new();
        let _ = req
            .as_reader()
            .take(MAX_TEXT_UPLOAD)
            .read_to_string(&mut body);
        received_text(app, &from, &body);
        return reply_empty(req, 200);
    }
    let dir = app.state::<AppState>().dirs.downloads.join("LocalSend");
    let _ = std::fs::create_dir_all(&dir);
    let path = unique_path(&dir, &file.file_name);
    let result = std::fs::File::create(&path)
        .and_then(|mut f| std::io::copy(&mut req.as_reader(), &mut f).map(|_| ()));
    match result {
        Ok(()) => {
            toast(
                app,
                format!("📱 Received {} from {from}", file.file_name),
                Some(path.to_string_lossy().to_string()),
            );
            reply_empty(req, 200);
        }
        Err(e) => {
            toast(
                app,
                format!("📱 Could not save {}: {e}", file.file_name),
                None,
            );
            reply_empty(req, 500);
        }
    }
}

// ------------------------------------------------------------------ sending

/// Send text to a phone. Returns a short status for the UI.
pub async fn send_text(app: &AppHandle, fingerprint: &str, text: &str) -> Result<String, String> {
    let me = ls(app);
    let dev = me
        .devices
        .lock()
        .get(fingerprint)
        .cloned()
        .ok_or("That device is no longer visible. Open LocalSend on the phone.")?;
    let base = format!("{}://{}:{}", dev.protocol, dev.ip, dev.port);
    let file_id = short_id();
    let mut files = serde_json::Map::new();
    files.insert(
        file_id.clone(),
        json!({
            "id": file_id,
            "fileName": "message.txt",
            "size": text.len(),
            "fileType": "text/plain",
            "sha256": null,
            "preview": text,
            "metadata": null,
        }),
    );
    let body = json!({ "info": me.info(None), "files": files });
    let resp = me
        .client
        .post(format!("{base}/api/localsend/v2/prepare-upload"))
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("Could not reach {}: {e}", dev.alias))?;
    match resp.status().as_u16() {
        204 => Ok(format!("Sent to {}", dev.alias)),
        200 => {
            let v: Value = resp.json().await.map_err(|e| e.to_string())?;
            let sid = v["sessionId"].as_str().unwrap_or("").to_string();
            let token = v["files"][file_id.as_str()]
                .as_str()
                .unwrap_or("")
                .to_string();
            me.client
                .post(format!(
                    "{base}/api/localsend/v2/upload?sessionId={sid}&fileId={file_id}&token={token}"
                ))
                .body(text.to_string())
                .send()
                .await
                .map_err(|e| e.to_string())?;
            Ok(format!("Sent to {}", dev.alias))
        }
        403 => Err(format!("{} declined it", dev.alias)),
        401 => Err(format!("{} asks for a PIN (not supported yet)", dev.alias)),
        409 => Err(format!("{} is busy with another transfer", dev.alias)),
        s => Err(format!("{} answered {s}", dev.alias)),
    }
}
