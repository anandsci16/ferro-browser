//! LocalSend built into the browser (protocol v2, https://github.com/localsend/protocol).
//!
//! * Ferro announces itself on the LAN every few seconds (multicast 224.0.0.167:53317),
//!   so it is always listed in the LocalSend app on your phone.
//! * Text you send from the phone lands in Ferro's clipboard history, is put on the
//!   Windows clipboard, and pops up with a "Paste into page" button.
//! * Files you send are saved to Downloads\LocalSend.
//! * You can send text / the current page link to any phone listed under 📋 → LocalSend.
//!
//! * "Wi-Fi only" (default): Ferro announces, listens and answers only on the Wi-Fi adapter
//!   and the PC's own hotspot, never on the wired LAN. When Wi-Fi is not connected to any
//!   network, Ferro starts the Windows hotspot so the phone can join the PC directly.
//!
//! Ferro serves plain HTTP on the LAN (LocalSend's "encryption off" mode); phones that use
//! HTTPS are still reachable for sending (their self-signed certificate is accepted).

use crate::netinfo::NetIf;
use crate::state::AppState;
use crate::util::{now_secs, sanitize_filename, short_id};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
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
    /// files saved so far: (path, name)
    saved: Vec<(String, String)>,
}

pub struct LocalSend {
    pub alias: String,
    pub fingerprint: String,
    pub port: Mutex<u16>,
    pub running: Mutex<bool>,
    pub devices: Mutex<HashMap<String, Device>>,
    sessions: Mutex<HashMap<String, Session>>,
    client: reqwest::Client,
    /// network adapters LocalSend may use (refreshed every few seconds)
    ifaces: Mutex<Vec<NetIf>>,
    udp: Mutex<Option<Arc<UdpSocket>>>,
    joined: Mutex<HashSet<Ipv4Addr>>,
    /// you switched the hotspot off yourself: don't start it again automatically
    pub hotspot_manual_off: Mutex<bool>,
    hotspot_last_try: Mutex<Option<Instant>>,
    pub hotspot_busy: Mutex<bool>,
    scanning: AtomicBool,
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
            ifaces: Mutex::new(Vec::new()),
            udp: Mutex::new(None),
            joined: Mutex::new(HashSet::new()),
            hotspot_manual_off: Mutex::new(false),
            hotspot_last_try: Mutex::new(None),
            hotspot_busy: Mutex::new(false),
            scanning: AtomicBool::new(false),
        }
    }

    /// Is this address on a network LocalSend may use?
    pub fn ip_allowed(&self, ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(v4) => self.ifaces.lock().iter().any(|i| i.contains(v4)),
            IpAddr::V6(_) => false,
        }
    }

    pub fn interfaces(&self) -> Vec<NetIf> {
        self.ifaces.lock().clone()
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
            .filter(|d| {
                d.ip.parse::<IpAddr>()
                    .map(|ip| self.ip_allowed(ip))
                    .unwrap_or(false)
            })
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
    refresh_interfaces(&app);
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
                // one thread per request, so a big photo upload doesn't block the others
                let app = app_http.clone();
                let _ = std::thread::Builder::new()
                    .name("ferro-localsend-req".into())
                    .spawn(move || handle_http(&app, req));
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
            // Always discoverable: a multicast "here I am" every 2 s, plus a direct search of
            // the Wi-Fi / hotspot network every 20 s (finds phones even when multicast is
            // blocked), and the hotspot is checked every 10 s.
            let mut n = 0u32;
            loop {
                let changed = refresh_interfaces(&app_announce);
                if n >= 2 && n % 5 == 0 {
                    maybe_auto_hotspot(&app_announce);
                }
                announce(&app_announce, true);
                if changed || n == 1 || n % 10 == 0 {
                    let app2 = app_announce.clone();
                    tauri::async_runtime::spawn(async move { scan_network(&app2).await });
                }
                n = n.wrapping_add(1);
                std::thread::sleep(Duration::from_secs(2));
            }
        })
        .ok();
}

/// Re-read the adapters; "Wi-Fi only" keeps the Wi-Fi adapter and the hotspot.
/// Returns true when the list changed.
fn refresh_interfaces(app: &AppHandle) -> bool {
    let wifi_only = app.state::<AppState>().settings.read().localsend_network != "all";
    let list: Vec<NetIf> = crate::netinfo::interfaces()
        .into_iter()
        .filter(|i| !wifi_only || i.wifi)
        .collect();
    let me = ls(app);
    let changed = *me.ifaces.lock() != list;
    if changed {
        *me.ifaces.lock() = list.clone();
        // listen for phones on adapters that just appeared (e.g. the hotspot was started)
        if let Some(udp) = me.udp.lock().clone() {
            let mut joined = me.joined.lock();
            // adapters that went away (hotspot stopped) must be joined again when they return
            joined.retain(|ip| list.iter().any(|i| i.ip == *ip));
            for i in &list {
                if joined.insert(i.ip) {
                    let _ = udp.join_multicast_v4(&MULTICAST, &i.ip);
                }
            }
        }
        let _ = app.emit_to(crate::browser::UI_LABEL, "localsend-network", list);
    }
    changed
}

fn ipv4_interfaces(app: &AppHandle) -> Vec<Ipv4Addr> {
    ls(app).ifaces.lock().iter().map(|i| i.ip).collect()
}

/// Start the Windows hotspot when Wi-Fi is not connected (setting "auto hotspot").
fn maybe_auto_hotspot(app: &AppHandle) {
    let (auto, wifi_only) = {
        let st = app.state::<AppState>();
        let s = st.settings.read();
        (s.localsend_auto_hotspot, s.localsend_network != "all")
    };
    let me = ls(app);
    if !auto || !wifi_only || *me.hotspot_manual_off.lock() || *me.hotspot_busy.lock() {
        return;
    }
    if !me.ifaces.lock().is_empty() {
        return; // Wi-Fi connected, or the hotspot already runs
    }
    {
        let mut last = me.hotspot_last_try.lock();
        if (*last).is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
            return;
        }
        *last = Some(Instant::now());
    }
    *me.hotspot_busy.lock() = true;
    let info = crate::hotspot::run("start");
    *me.hotspot_busy.lock() = false;
    refresh_interfaces(app);
    let _ = app.emit_to(crate::browser::UI_LABEL, "hotspot", info.clone());
    if info.state == "on" {
        toast(
            app,
            format!(
                "📶 Wi-Fi not connected, so Ferro started the PC hotspot “{}”. Join it on the iPhone (📋 → Phone shows the password).",
                info.ssid
            ),
            None,
        );
    } else if !info.error.is_empty() {
        // try again much later only
        *me.hotspot_last_try.lock() = Some(Instant::now() + Duration::from_secs(270));
        toast(
            app,
            format!("📶 Could not start the PC hotspot: {}", info.error),
            None,
        );
    }
}

/// Knock on every address of the Wi-Fi / hotspot network (like LocalSend's own fallback):
/// a phone with LocalSend open answers, and it adds Ferro to its list at the same time.
pub async fn scan_network(app: &AppHandle) {
    let me = ls(app);
    if me.scanning.swap(true, Ordering::SeqCst) {
        return;
    }
    let mut targets: Vec<Ipv4Addr> = Vec::new();
    for i in me.interfaces() {
        // the /24 around our own address (hotspot: 192.168.137.x)
        let base = u32::from(i.ip) & 0xFFFF_FF00;
        for host in 1..255u32 {
            let ip = Ipv4Addr::from(base | host);
            if ip != i.ip && i.contains(ip) && !targets.contains(&ip) {
                targets.push(ip);
            }
        }
    }
    let body = me.info(None);
    let sem = Arc::new(tokio::sync::Semaphore::new(64));
    let mut tasks = Vec::new();
    for ip in targets {
        for proto in ["http", "https"] {
            let me = me.clone();
            let app = app.clone();
            let body = body.clone();
            let sem = sem.clone();
            tasks.push(tauri::async_runtime::spawn(async move {
                let Ok(_permit) = sem.acquire().await else {
                    return;
                };
                let url = format!("{proto}://{ip}:{PORT}/api/localsend/v2/register");
                let Ok(resp) = me
                    .client
                    .post(url)
                    .timeout(Duration::from_millis(1500))
                    .json(&body)
                    .send()
                    .await
                else {
                    return;
                };
                if !resp.status().is_success() {
                    return;
                }
                if let Ok(mut v) = resp.json::<Value>().await {
                    if v["port"].is_null() {
                        v["port"] = json!(PORT);
                    }
                    v["protocol"] = json!(proto);
                    remember_device(&app, &v, IpAddr::V4(ip));
                }
            }));
        }
    }
    for t in tasks {
        let _ = t.await;
    }
    me.scanning.store(false, Ordering::SeqCst);
}

/// Switch the hotspot on/off from the 📋 → Phone panel.
pub fn hotspot_action(app: &AppHandle, action: &str) -> crate::hotspot::HotspotInfo {
    let me = ls(app);
    match action {
        "stop" => *me.hotspot_manual_off.lock() = true,
        "start" => *me.hotspot_manual_off.lock() = false,
        _ => {}
    }
    *me.hotspot_busy.lock() = true;
    let info = crate::hotspot::run(action);
    *me.hotspot_busy.lock() = false;
    refresh_interfaces(app);
    // a fresh hotspot takes a moment to get its address
    if action == "start" {
        let app2 = app.clone();
        std::thread::spawn(move || {
            for _ in 0..10 {
                std::thread::sleep(Duration::from_secs(2));
                if refresh_interfaces(&app2) {
                    announce(&app2, true);
                }
            }
        });
    }
    info
}

fn announce(app: &AppHandle, announce: bool) {
    let msg = ls(app).info(Some(announce)).to_string();
    let target = SocketAddr::from((MULTICAST, PORT));
    // only on the allowed adapters (Wi-Fi / hotspot), never "any"
    for ip in ipv4_interfaces(app) {
        use socket2::{Domain, Protocol, Socket, Type};
        let Ok(sock) = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)) else {
            continue;
        };
        // send on exactly this adapter (Wi-Fi / hotspot), not wherever Windows routes it
        let _ = sock.set_multicast_if_v4(&ip);
        let _ = sock.set_multicast_ttl_v4(1);
        if sock.bind(&SocketAddr::from((ip, 0)).into()).is_ok() {
            let _ = sock.send_to(msg.as_bytes(), &target.into());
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
    let me = ls(&app);
    {
        let mut joined = me.joined.lock();
        for ip in ipv4_interfaces(&app) {
            if sock.join_multicast_v4(&MULTICAST, &ip).is_ok() {
                joined.insert(ip);
            }
        }
    }
    let udp: Arc<UdpSocket> = Arc::new(sock.into());
    *me.udp.lock() = Some(udp.clone());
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
        if !ls(&app).ip_allowed(from.ip()) {
            continue; // e.g. the wired LAN in "Wi-Fi only" mode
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
    if !me.ip_allowed(ip) {
        return reply_empty(req, 403); // not from the Wi-Fi / hotspot network
    }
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
    let bookmarklet = text
        .trim_start()
        .to_ascii_lowercase()
        .starts_with("javascript:");
    let mut pasted = false;
    if !bookmarklet && app.state::<AppState>().settings.read().localsend_auto_paste {
        if let Some(wv) = crate::browser::active_webview(app) {
            if let Ok(js) = serde_json::to_string(text) {
                pasted = wv
                    .eval(format!(
                        "window.__ferroInsert && window.__ferroInsert({js})"
                    ))
                    .is_ok();
            }
        }
    }
    let _ = app.emit_to(
        crate::browser::UI_LABEL,
        "localsend-text",
        json!({ "from": from, "text": text, "copied": auto_copy, "pasted": pasted, "bookmarklet": bookmarklet }),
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
                saved: Vec::new(),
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
            Some(s) if s.ip == ip => match s.files.get(&fid) {
                Some(f) if f.token == token => {
                    let f = s.files.remove(&fid);
                    f.map(|f| (s.from.clone(), f))
                }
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
        reply_empty(req, 200);
        file_done(app, &sid, None);
        return;
    }
    let dir = app.state::<AppState>().dirs.downloads.join("LocalSend");
    let _ = std::fs::create_dir_all(&dir);
    let path = unique_path(&dir, &file.file_name);
    let result = std::fs::File::create(&path)
        .and_then(|mut f| std::io::copy(&mut req.as_reader(), &mut f).map(|_| ()));
    match result {
        Ok(()) => {
            reply_empty(req, 200);
            file_done(
                app,
                &sid,
                Some((path.to_string_lossy().to_string(), file.file_name.clone())),
            );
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

/// One file of a transfer is done; when all are, tell the UI (Attach to page / Open).
fn file_done(app: &AppHandle, sid: &str, saved: Option<(String, String)>) {
    let me = ls(app);
    let finished = {
        let mut sessions = me.sessions.lock();
        let Some(s) = sessions.get_mut(sid) else {
            return;
        };
        if let Some(f) = saved {
            s.saved.push(f);
        }
        if s.files.is_empty() {
            sessions.remove(sid).map(|s| (s.from, s.saved))
        } else {
            None
        }
    };
    let Some((from, saved)) = finished else {
        return;
    };
    if saved.is_empty() {
        return;
    }
    let files: Vec<Value> = saved
        .iter()
        .map(|(path, name)| {
            let ext = crate::util::ext_of(name);
            json!({
                "path": path,
                "name": name,
                "image": matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "heic" | "heif" | "gif" | "webp" | "bmp"),
            })
        })
        .collect();
    let _ = app.emit_to(
        crate::browser::UI_LABEL,
        "localsend-files",
        json!({ "from": from, "files": files }),
    );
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
    if !dev
        .ip
        .parse::<IpAddr>()
        .map(|ip| me.ip_allowed(ip))
        .unwrap_or(false)
    {
        return Err(format!(
            "{} is not on the Wi-Fi / hotspot network (Settings → LocalSend network).",
            dev.alias
        ));
    }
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
