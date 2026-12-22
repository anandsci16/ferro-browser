//! Offline AI for mails, using your portable Ollama (e.g. Qwen3 4B) — nothing leaves the PC.
//!
//! * "Link Ollama folder": point Ferro at the folder with ollama.exe / RUN-PORTABLE.bat;
//!   Ferro finds the program and the model store and starts the server when needed.
//! * Improve / fix / formal / shorter / reply / summarise / translate the text box you are
//!   typing in (or the selected text); the answer streams in and "Replace in page" puts it
//!   back where it came from. A free chat is there too.

use crate::state::AppState;
use crate::util::short_id;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

pub struct Ai {
    client: reqwest::Client,
    /// running answer id -> stop flag generation
    current: AtomicU64,
    started_at: Mutex<Option<Instant>>,
    /// grab requests Ferro sent to a tab: nonce -> tab label
    pending: Mutex<HashMap<String, String>>,
    /// the tab the text came from (where "Replace in page" goes)
    pub source_label: Mutex<Option<String>>,
}

impl Default for Ai {
    fn default() -> Self {
        Self {
            client: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(3))
                .build()
                .unwrap_or_default(),
            current: AtomicU64::new(0),
            started_at: Mutex::new(None),
            pending: Mutex::new(HashMap::new()),
            source_label: Mutex::new(None),
        }
    }
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AiStatus {
    pub running: bool,
    pub version: String,
    pub models: Vec<String>,
    pub model: String,
    pub url: String,
    pub folder: String,
    pub start_cmd: String,
    pub starting: bool,
    pub import_bat: String,
    pub gguf: Vec<String>,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AiRequest {
    pub id: u64,
    /// improve | fix | formal | shorter | friendly | reply | summary | translate | custom | chat
    pub mode: String,
    pub text: String,
    pub instruction: String,
    /// earlier chat turns: [{role, content}]
    pub history: Vec<Value>,
}

fn base_url(app: &AppHandle) -> String {
    let u = app.state::<AppState>().settings.read().ai_url.clone();
    let u = u.trim().trim_end_matches('/').to_string();
    if u.is_empty() {
        "http://127.0.0.1:11434".into()
    } else {
        u
    }
}

pub async fn status(app: &AppHandle) -> AiStatus {
    let st = app.state::<AppState>();
    let (model, folder, start_cmd) = {
        let s = st.settings.read();
        (
            s.ai_model.clone(),
            s.ai_folder.clone(),
            s.ai_start_cmd.clone(),
        )
    };
    let url = base_url(app);
    let mut out = AiStatus {
        url: url.clone(),
        folder: folder.clone(),
        start_cmd,
        starting: (*st.ai.started_at.lock()).is_some_and(|t| t.elapsed() < Duration::from_secs(45)),
        ..Default::default()
    };
    if !folder.is_empty() {
        let found = scan_folder(Path::new(&folder));
        out.import_bat = found.import_bat.unwrap_or_default();
        out.gguf = found.gguf;
    }
    if let Ok(r) = st
        .ai
        .client
        .get(format!("{url}/api/tags"))
        .timeout(Duration::from_secs(4))
        .send()
        .await
    {
        if let Ok(v) = r.json::<Value>().await {
            out.running = true;
            out.models = v["models"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|m| m["name"].as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
        }
    }
    if out.running {
        if let Ok(r) = st
            .ai
            .client
            .get(format!("{url}/api/version"))
            .timeout(Duration::from_secs(3))
            .send()
            .await
        {
            if let Ok(v) = r.json::<Value>().await {
                out.version = v["version"].as_str().unwrap_or("").to_string();
            }
        }
        out.starting = false;
    }
    out.model = pick_model(&model, &out.models);
    out.message = if !out.running {
        if out.start_cmd.is_empty() {
            "Ollama is not running. Link your Ollama folder so Ferro can start it.".into()
        } else if out.starting {
            "Starting Ollama…".into()
        } else {
            "Ollama is not running.".into()
        }
    } else if out.models.is_empty() {
        "Ollama runs but has no model yet. Run IMPORT-MODEL.bat from your AI folder once.".into()
    } else {
        String::new()
    };
    out
}

fn pick_model(wanted: &str, models: &[String]) -> String {
    if !wanted.is_empty() && models.iter().any(|m| m == wanted) {
        return wanted.to_string();
    }
    models
        .iter()
        .find(|m| m.to_lowercase().contains("qwen"))
        .or_else(|| models.first())
        .cloned()
        .unwrap_or_default()
}

// ------------------------------------------------------------------ linking the folder

#[derive(Default)]
struct Found {
    ollama_exe: Option<PathBuf>,
    models_dir: Option<PathBuf>,
    run_bat: Option<PathBuf>,
    import_bat: Option<String>,
    gguf: Vec<String>,
}

fn scan_folder(root: &Path) -> Found {
    let mut f = Found::default();
    let mut stack = vec![(root.to_path_buf(), 0u32)];
    let mut visited = 0;
    while let Some((dir, depth)) = stack.pop() {
        visited += 1;
        if visited > 3000 {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut has_blobs = false;
        let mut has_manifests = false;
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            let lower = name.to_lowercase();
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if is_dir {
                if lower == "blobs" {
                    has_blobs = true;
                }
                if lower == "manifests" {
                    has_manifests = true;
                }
                // old copies are not what you want to start
                if depth < 5 && lower != "old" && !lower.starts_with('.') && lower != "blobs" {
                    stack.push((p, depth + 1));
                }
                continue;
            }
            if lower == "ollama.exe" && f.ollama_exe.is_none() {
                f.ollama_exe = Some(p);
            } else if lower.ends_with(".bat") || lower.ends_with(".cmd") {
                if lower.contains("run") && lower.contains("portable") && f.run_bat.is_none() {
                    f.run_bat = Some(p);
                } else if lower.contains("import") && f.import_bat.is_none() {
                    f.import_bat = Some(p.to_string_lossy().to_string());
                }
            } else if lower.ends_with(".gguf") {
                f.gguf.push(name);
            }
        }
        if has_blobs && has_manifests && f.models_dir.is_none() {
            f.models_dir = Some(dir.clone());
        }
    }
    f
}

/// Remember the folder; returns what was found.
pub fn link_folder(app: &AppHandle, folder: &str) -> Result<String, String> {
    let root = PathBuf::from(folder);
    if !root.is_dir() {
        return Err("That folder doesn't exist.".into());
    }
    let f = scan_folder(&root);
    let start = f
        .ollama_exe
        .as_ref()
        .or(f.run_bat.as_ref())
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    {
        let st = app.state::<AppState>();
        let mut s = st.settings.write();
        s.ai_folder = folder.to_string();
        s.ai_start_cmd = start.clone();
        s.ai_models_dir = f
            .models_dir
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let _ = crate::settings::save_json(&st.dirs.config.join("settings.json"), &*s);
    }
    let mut msg = Vec::new();
    match (&f.ollama_exe, &f.run_bat) {
        (Some(p), _) => msg.push(format!("Found Ollama: {}", p.display())),
        (None, Some(b)) => msg.push(format!("Will start Ollama with {}", b.display())),
        _ => msg.push("No ollama.exe or RUN-PORTABLE.bat found in this folder.".to_string()),
    }
    if let Some(m) = &f.models_dir {
        msg.push(format!("Models: {}", m.display()));
    }
    if !f.gguf.is_empty() {
        msg.push(format!("Model files: {}", f.gguf.join(", ")));
    }
    Ok(msg.join("\n"))
}

/// Start the Ollama server (hidden) if it isn't running.
pub fn start_server(app: &AppHandle) -> Result<(), String> {
    let st = app.state::<AppState>();
    let (cmd, models, url) = {
        let s = st.settings.read();
        (
            s.ai_start_cmd.clone(),
            s.ai_models_dir.clone(),
            s.ai_url.clone(),
        )
    };
    if cmd.is_empty() {
        return Err("Link your Ollama folder first (✨ AI → Link folder).".into());
    }
    let path = PathBuf::from(&cmd);
    if !path.exists() {
        return Err(format!(
            "{cmd} is not there any more. Link the folder again."
        ));
    }
    *st.ai.started_at.lock() = Some(Instant::now());
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let lower = cmd.to_lowercase();
    let mut c;
    if lower.ends_with(".bat") || lower.ends_with(".cmd") {
        c = std::process::Command::new("cmd");
        cmd_start(&mut c, "Ollama", true, &cmd);
    } else {
        c = std::process::Command::new(&path);
        c.arg("serve");
        if !models.is_empty() {
            c.env("OLLAMA_MODELS", &models);
        }
        if let Ok(u) = tauri::Url::parse(&url) {
            if let (Some(h), Some(p)) = (u.host_str(), u.port_or_known_default()) {
                c.env("OLLAMA_HOST", format!("{h}:{p}"));
            }
        }
        // keep the model in memory between requests (power is not a concern)
        c.env("OLLAMA_KEEP_ALIVE", "60m");
    }
    c.current_dir(&dir);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // no console window
    }
    c.spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not start Ollama: {e}"))
}

/// Run the import script (visible window, it shows its own progress).
pub fn run_import(app: &AppHandle) -> Result<(), String> {
    let folder = app.state::<AppState>().settings.read().ai_folder.clone();
    let f = scan_folder(Path::new(&folder));
    let bat = f
        .import_bat
        .ok_or("No IMPORT-MODEL.bat found in the linked folder.")?;
    let dir = Path::new(&bat)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let mut c = std::process::Command::new("cmd");
    cmd_start(&mut c, "Import model", false, &bat);
    c.current_dir(dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// cmd /C start "title" [/MIN] "path with spaces.bat" — passed exactly as written, because
/// cmd.exe does not understand the usual argument quoting.
fn cmd_start(c: &mut std::process::Command, title: &str, minimized: bool, path: &str) {
    let line = format!(
        "/C start \"{title}\" {}\"{path}\"",
        if minimized { "/MIN " } else { "" }
    );
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.raw_arg(line);
    }
    #[cfg(not(windows))]
    {
        c.arg(line);
    }
}

async fn ensure_running(app: &AppHandle) -> Result<String, String> {
    let s = status(app).await;
    if s.running {
        if s.model.is_empty() {
            return Err(s.message);
        }
        return Ok(s.model);
    }
    if !s.starting {
        start_server(app)?;
    }
    let _ = app.emit_to(
        crate::browser::UI_LABEL,
        "ai-status",
        json!({ "message": "Starting Ollama…" }),
    );
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let s = status(app).await;
        if s.running {
            if s.model.is_empty() {
                return Err(s.message);
            }
            return Ok(s.model);
        }
    }
    Err(
        "Ollama did not start within 40 s. Try ✨ AI → Start, or run RUN-PORTABLE.bat yourself."
            .into(),
    )
}

/// Load the model in the background so the first answer comes quickly.
pub async fn preload(app: &AppHandle) {
    let s = status(app).await;
    if !s.running || s.model.is_empty() {
        return;
    }
    let url = base_url(app);
    let client = app.state::<AppState>().ai.client.clone();
    let _ = client
        .post(format!("{url}/api/generate"))
        .json(&json!({ "model": s.model, "prompt": "", "keep_alive": "60m" }))
        .timeout(Duration::from_secs(120))
        .send()
        .await;
}

// ------------------------------------------------------------------ prompts

fn task_prompt(mode: &str, instruction: &str) -> String {
    let keep = "Keep every fact, number, date, time, name, vessel name, position and technical term exactly as given. Keep the same language. Do not invent anything.";
    let only = "Reply with the finished text only — no introduction, no explanation, no quotes.";
    let base = match mode {
        "improve" => format!("Improve this email so it is clear, correct, polite and professional, well structured with short paragraphs and a proper greeting and closing if it has them. Fix spelling and grammar. {keep} {only}"),
        "fix" => format!("Correct only the spelling, grammar and punctuation. Do not change the wording or style otherwise. {keep} {only}"),
        "formal" => format!("Rewrite this in a more formal, professional tone suitable for official correspondence with the office, charterers, agents, class or authorities. {keep} {only}"),
        "shorter" => format!("Make this shorter and more direct, about half the length, without losing any fact, number, request or deadline. {keep} {only}"),
        "friendly" => format!("Rewrite this in a warm, friendly but still professional tone. {keep} {only}"),
        "reply" => format!("Write a professional reply to this email from the ship. Acknowledge it, answer each point raised and say what will be done. Where a detail is unknown, put a placeholder in [square brackets]. Keep it concise. {only}"),
        "summary" => "Summarise this as short bullet points: key facts, actions needed (who / what) and deadlines. Keep numbers exact.".to_string(),
        "translate" => format!("Translate this into clear, natural English. {only}"),
        _ => format!("{instruction} {only}"),
    };
    if !instruction.trim().is_empty() && mode != "custom" {
        format!("{base}\nAlso: {}", instruction.trim())
    } else {
        base
    }
}

fn system_prompt(extra: &str) -> String {
    let mut s = String::from(
        "You are a careful writing assistant on board a merchant ship. You help the ship's officers write clear, correct and professional emails and reports in good maritime English. You never add facts that were not given.",
    );
    if !extra.trim().is_empty() {
        s.push_str("\nNotes from the user: ");
        s.push_str(extra.trim());
    }
    s
}

/// Qwen3 and similar models may "think" first: drop <think>…</think>.
fn strip_think(s: &str) -> String {
    let mut out = s.to_string();
    while let Some(a) = out.find("<think>") {
        match out[a..].find("</think>") {
            Some(b) => out.replace_range(a..a + b + "</think>".len(), ""),
            None => {
                out.truncate(a);
                break;
            }
        }
    }
    out.trim_start().to_string()
}

// ------------------------------------------------------------------ running

/// Stream an answer; "ai-chunk" events carry {id, text (all so far), done, error}.
pub async fn run(app: AppHandle, req: AiRequest) {
    let st = app.state::<AppState>();
    st.ai.current.store(req.id, Ordering::SeqCst);
    let emit = |text: &str, done: bool, error: &str| {
        let _ = app.emit_to(
            crate::browser::UI_LABEL,
            "ai-chunk",
            json!({ "id": req.id, "text": text, "done": done, "error": error }),
        );
    };
    let model = match ensure_running(&app).await {
        Ok(m) => m,
        Err(e) => {
            emit("", true, &e);
            return;
        }
    };
    let (extra, ctx) = {
        let s = st.settings.read();
        (s.ai_extra.clone(), s.ai_ctx)
    };
    let mut messages = vec![json!({ "role": "system", "content": system_prompt(&extra) })];
    if req.mode == "chat" {
        for h in req.history.iter().rev().take(16).rev() {
            messages.push(h.clone());
        }
        messages.push(json!({ "role": "user", "content": req.text }));
    } else {
        messages.push(json!({
            "role": "user",
            "content": format!("{}\n\n---\n{}\n---", task_prompt(&req.mode, &req.instruction), req.text)
        }));
    }
    let temperature = match req.mode.as_str() {
        "fix" | "translate" | "summary" => 0.1,
        "chat" => 0.6,
        _ => 0.35,
    };
    let body = json!({
        "model": model,
        "messages": messages,
        "stream": true,
        "keep_alive": "60m",
        "options": { "num_ctx": ctx.clamp(2048, 32768), "temperature": temperature }
    });
    let url = format!("{}/api/chat", base_url(&app));
    let resp = st
        .ai
        .client
        .post(url)
        .json(&body)
        .timeout(Duration::from_secs(900))
        .send()
        .await;
    let mut resp = match resp {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => {
            let code = r.status().as_u16();
            let t = r.text().await.unwrap_or_default();
            emit(
                "",
                true,
                &format!(
                    "Ollama answered {code}: {}",
                    crate::util::truncate_chars(&t, 300)
                ),
            );
            return;
        }
        Err(e) => {
            emit("", true, &format!("Can't reach Ollama: {e}"));
            return;
        }
    };
    let mut all = String::new();
    let mut buf: Vec<u8> = Vec::new();
    let mut last_emit = Instant::now();
    loop {
        if st.ai.current.load(Ordering::SeqCst) != req.id {
            emit(&strip_think(&all), true, "");
            return; // stopped, or a newer request
        }
        let chunk = match tokio::time::timeout(Duration::from_secs(300), resp.chunk()).await {
            Ok(Ok(Some(c))) => c,
            Ok(Ok(None)) => break,
            Ok(Err(e)) => {
                emit(&strip_think(&all), true, &format!("Connection lost: {e}"));
                return;
            }
            Err(_) => {
                emit(
                    &strip_think(&all),
                    true,
                    "Ollama stopped answering (timeout).",
                );
                return;
            }
        };
        buf.extend_from_slice(&chunk);
        while let Some(nl) = buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buf.drain(..=nl).collect();
            if let Ok(v) = serde_json::from_slice::<Value>(&line) {
                if let Some(t) = v["message"]["content"].as_str() {
                    all.push_str(t);
                }
                if let Some(e) = v["error"].as_str() {
                    emit(&strip_think(&all), true, e);
                    return;
                }
            }
        }
        if last_emit.elapsed() > Duration::from_millis(80) {
            emit(&strip_think(&all), false, "");
            last_emit = Instant::now();
        }
    }
    emit(&strip_think(&all), true, "");
}

pub fn stop(app: &AppHandle) {
    app.state::<AppState>()
        .ai
        .current
        .fetch_add(1_000_000, Ordering::SeqCst);
}

// ------------------------------------------------------------------ the text in the page

/// Ask the active tab for the text box / selection; it answers through `source`.
pub fn grab(app: &AppHandle) -> Result<(), String> {
    let wv = crate::browser::active_webview(app).ok_or("no tab")?;
    let label = wv.label().to_string();
    let nonce = short_id();
    let st = app.state::<AppState>();
    st.ai.pending.lock().insert(nonce.clone(), label.clone());
    *st.ai.source_label.lock() = Some(label);
    wv.eval(format!(
        "window.__ferroAiGrab ? window.__ferroAiGrab({}) : 0",
        serde_json::to_string(&nonce).unwrap_or_default()
    ))
    .map_err(|e| e.to_string())
}

pub fn source(
    app: &AppHandle,
    label: &str,
    nonce: &str,
    text: String,
    kind: String,
    editable: bool,
) {
    let ok = app
        .state::<AppState>()
        .ai
        .pending
        .lock()
        .remove(nonce)
        .as_deref()
        == Some(label);
    if ok {
        let _ = app.emit_to(
            crate::browser::UI_LABEL,
            "ai-source",
            json!({ "text": text, "kind": kind, "editable": editable }),
        );
    }
}

/// Put the answer back where the text came from.
pub fn apply(app: &AppHandle, text: &str) -> Result<(), String> {
    let label = app
        .state::<AppState>()
        .ai
        .source_label
        .lock()
        .clone()
        .ok_or("Take the text from a page first.")?;
    let wv = app.get_webview(&label).ok_or("That tab is closed.")?;
    let _ = wv.set_focus();
    wv.eval(format!(
        "window.__ferroAiApply && window.__ferroAiApply({})",
        serde_json::to_string(text).map_err(|e| e.to_string())?
    ))
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn think() {
        assert_eq!(strip_think("<think>hmm</think>\n\nDear Sir"), "Dear Sir");
        assert_eq!(strip_think("Dear <think>x"), "Dear ");
        assert_eq!(
            pick_model("", &["llama3:8b".into(), "qwen3-4b:latest".into()]),
            "qwen3-4b:latest"
        );
    }
}
