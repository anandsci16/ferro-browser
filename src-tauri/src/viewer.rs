//! Built-in document viewer, served from the custom `rbdoc` protocol:
//!   PDF          -> WebView2's own PDF viewer (forced inline, even if the server says "download")
//!   Word (.docx) -> HTML (docx.rs)
//!   Excel / CSV  -> HTML grid with sheet tabs (sheets.rs)
//!   .doc .ppt .pptx .rtf .odt -> converted to PDF with LibreOffice if it is installed

use crate::state::AppState;
use crate::util::{esc, ext_of, short_id};
use std::path::{Path, PathBuf};
use tauri::http::{header::CONTENT_TYPE, Request, Response};
use tauri::{AppHandle, Manager};

pub const VIEWABLE: &[&str] = &[
    "pdf", "docx", "docm", "dotx", "xlsx", "xlsm", "xlsb", "xls", "ods", "csv", "tsv", "doc",
    "rtf", "odt", "ppt", "pptx", "odp",
];

static NEXT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// Keep at most this many converted documents in memory.
const MAX_OPEN_DOCS: usize = 40;

pub fn is_viewable(ext: &str) -> bool {
    VIEWABLE.contains(&ext)
}

#[derive(Clone)]
pub enum DocBody {
    Pdf(PathBuf),
    Html(String),
}

#[derive(Clone)]
pub struct DocEntry {
    pub seq: u64,
    pub name: String,
    pub source: PathBuf,
    pub origin_url: Option<String>,
    pub body: DocBody,
}

/// URL of a viewer page inside a tab.
pub fn doc_url(path: &str) -> String {
    if cfg!(windows) {
        format!("http://rbdoc.localhost/{path}")
    } else {
        format!("rbdoc://localhost/{path}")
    }
}

fn find_soffice() -> Option<PathBuf> {
    let candidates: &[&str] = if cfg!(windows) {
        &[
            r"C:\Program Files\LibreOffice\program\soffice.exe",
            r"C:\Program Files (x86)\LibreOffice\program\soffice.exe",
        ]
    } else {
        &[
            "/usr/bin/soffice",
            "/usr/local/bin/soffice",
            "/Applications/LibreOffice.app/Contents/MacOS/soffice",
        ]
    };
    if let Some(c) = candidates.iter().find(|c| Path::new(c).exists()) {
        return Some(PathBuf::from(c));
    }
    let exe = if cfg!(windows) {
        "soffice.exe"
    } else {
        "soffice"
    };
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|p| p.join(exe))
            .find(|p| p.exists())
    })
}

fn libreoffice_to_pdf(src: &Path, out_dir: &Path) -> Option<PathBuf> {
    let soffice = find_soffice()?;
    let mut cmd = std::process::Command::new(soffice);
    cmd.args([
        "--headless",
        "--norestore",
        "--convert-to",
        "pdf",
        "--outdir",
    ])
    .arg(out_dir)
    .arg(src);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let status = cmd.status().ok()?;
    if !status.success() {
        return None;
    }
    let stem = src.file_stem()?.to_string_lossy().to_string();
    let pdf = out_dir.join(format!("{stem}.pdf"));
    pdf.exists().then_some(pdf)
}

/// Convert a file on disk into a viewer entry. Returns the entry and plain text for the index.
fn build_entry(
    path: &Path,
    name: &str,
    origin_url: Option<String>,
    work_dir: &Path,
) -> Result<(DocEntry, String), String> {
    let ext = ext_of(name);
    let ext = if ext.is_empty() {
        ext_of(&path.to_string_lossy())
    } else {
        ext
    };
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let (body, text) = match ext.as_str() {
        "pdf" => (
            DocBody::Pdf(path.to_path_buf()),
            crate::extract::pdf_text(&bytes),
        ),
        "docx" | "docm" | "dotx" => (
            DocBody::Html(crate::docx::to_html(&bytes)?),
            crate::docx::to_text(&bytes).unwrap_or_default(),
        ),
        "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => (
            DocBody::Html(crate::sheets::to_html(&bytes)?),
            crate::sheets::to_text(&bytes).unwrap_or_default(),
        ),
        "csv" | "tsv" => (
            DocBody::Html(crate::sheets::csv_to_html(&bytes, ext == "tsv")),
            String::from_utf8_lossy(&bytes).into_owned(),
        ),
        _ => {
            let out = work_dir.join(short_id());
            let _ = std::fs::create_dir_all(&out);
            match libreoffice_to_pdf(path, &out) {
                Some(pdf) => {
                    let text = std::fs::read(&pdf)
                        .map(|b| crate::extract::pdf_text(&b))
                        .unwrap_or_default();
                    (DocBody::Pdf(pdf), text)
                }
                None => (
                    DocBody::Html(format!(
                        "<div class=\"empty-state\"><h2>Preview not available</h2>\
                         <p>.{} files need LibreOffice (free) for in-browser preview. \
                         Install it, or use <b>Open in desktop app</b> above.</p></div>",
                        esc(&ext)
                    )),
                    String::new(),
                ),
            }
        }
    };
    Ok((
        DocEntry {
            seq: NEXT_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            name: name.to_string(),
            source: path.to_path_buf(),
            origin_url,
            body,
        },
        text,
    ))
}

/// Open a local / downloaded file in a viewer tab and add its text to the index.
pub async fn open_file(
    app: AppHandle,
    path: PathBuf,
    display_name: Option<String>,
    origin_url: Option<String>,
) -> Result<(), String> {
    let name = display_name.unwrap_or_else(|| {
        path.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "document".into())
    });
    let work_dir = app.state::<AppState>().dirs.cache.join("converted");
    let (p2, n2, o2) = (path.clone(), name.clone(), origin_url.clone());
    let (entry, text) =
        tauri::async_runtime::spawn_blocking(move || build_entry(&p2, &n2, o2, &work_dir))
            .await
            .map_err(|e| e.to_string())??;

    let id = short_id();
    {
        let st = app.state::<AppState>();
        if st.settings.read().index_documents && !text.trim().is_empty() {
            let index_url = origin_url.clone().unwrap_or_else(|| {
                format!("file:///{}", path.to_string_lossy().replace('\\', "/"))
            });
            let host = url::Url::parse(&index_url)
                .ok()
                .and_then(|u| u.host_str().map(|h| h.to_string()))
                .unwrap_or_default();
            let _ = st.indexer.upsert(crate::indexer::PageDoc {
                url: index_url,
                title: name.clone(),
                body: text,
                host,
                depth: 0,
                parent: String::new(),
            });
        }
        let mut docs = st.docs.lock();
        docs.insert(id.clone(), entry);
        while docs.len() > MAX_OPEN_DOCS {
            let oldest = docs
                .iter()
                .min_by_key(|(_, d)| d.seq)
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => {
                    docs.remove(&k);
                }
                None => break,
            }
        }
    }
    crate::browser::open_url(&app, &doc_url(&format!("view/{id}")), true).await
}

fn respond(status: u16, ctype: &str, body: Vec<u8>) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, ctype)
        .header("Cache-Control", "no-store")
        .body(body)
        .unwrap_or_else(|_| Response::new(Vec::new()))
}

/// Handler for rbdoc://localhost/<action>/<id>
pub fn handle_protocol(app: &AppHandle, req: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let path = req.uri().path().trim_start_matches('/').to_string();
    let (action, id) = path.split_once('/').unwrap_or((path.as_str(), ""));
    let Some(st) = app.try_state::<AppState>() else {
        return respond(503, "text/plain", b"starting".to_vec());
    };
    // saved copies of slow pages: scripts and inline handlers are blocked
    if action == "snap" {
        return match crate::snapshot::serve(app, id) {
            Some(body) => Response::builder()
                .status(200)
                .header(CONTENT_TYPE, "text/html; charset=utf-8")
                .header("Cache-Control", "no-store")
                .header(
                    "Content-Security-Policy",
                    "script-src 'none'; object-src 'none'; frame-src 'none'",
                )
                .body(body)
                .unwrap_or_else(|_| Response::new(Vec::new())),
            None => respond(
                404,
                "text/html; charset=utf-8",
                b"<h3 style='font-family:sans-serif'>This saved copy is gone. Press F5 for the live page.</h3>".to_vec(),
            ),
        };
    }
    if action == "live" {
        return respond(204, "text/plain", Vec::new()); // handled in browser.rs on_navigation
    }
    // ScrapBook pages (+ their edit toolbar)
    if action == "_ferro" && id == "scrap-tool.js" {
        return respond(
            200,
            "text/javascript; charset=utf-8",
            crate::scrapbook::tool_js().as_bytes().to_vec(),
        );
    }
    if action == "scrap" {
        let (code, ctype, body, is_html) =
            crate::scrapbook::serve(app, req.method().as_str(), id, req.headers(), req.body());
        let mut b = Response::builder()
            .status(code)
            .header(CONTENT_TYPE, ctype)
            .header("Cache-Control", "no-store");
        if is_html {
            // only Ferro's toolbar may run here: captured pages never get their scripts back
            b = b.header(
                "Content-Security-Policy",
                format!(
                    "script-src {}; object-src 'none'; frame-src 'self'",
                    doc_url("_ferro/")
                ),
            );
        }
        return b.body(body).unwrap_or_else(|_| Response::new(Vec::new()));
    }
    let entry = st.docs.lock().get(id).cloned();
    let Some(entry) = entry else {
        return respond(
            404,
            "text/html; charset=utf-8",
            b"<h3 style='font-family:sans-serif'>This preview has expired. Re-open the document.</h3>".to_vec(),
        );
    };
    match action {
        "view" => respond(
            200,
            "text/html; charset=utf-8",
            viewer_page(id, &entry).into_bytes(),
        ),
        "raw" => match &entry.body {
            DocBody::Pdf(p) => match std::fs::read(p) {
                Ok(b) => respond(200, "application/pdf", b),
                Err(e) => respond(500, "text/plain", e.to_string().into_bytes()),
            },
            DocBody::Html(h) => respond(200, "text/html; charset=utf-8", h.clone().into_bytes()),
        },
        "open" => {
            let _ = open::that_detached(&entry.source);
            respond(204, "text/plain", Vec::new())
        }
        "reveal" => {
            crate::launcher::reveal(&entry.source);
            respond(204, "text/plain", Vec::new())
        }
        _ => respond(404, "text/plain", b"not found".to_vec()),
    }
}

fn viewer_page(id: &str, e: &DocEntry) -> String {
    let content = match &e.body {
        DocBody::Pdf(_) => {
            format!("<iframe class=\"pdf\" src=\"/raw/{id}\" title=\"PDF\"></iframe>")
        }
        DocBody::Html(h) => format!("<main class=\"doc\">{h}</main>"),
    };
    let origin = e
        .origin_url
        .as_deref()
        .map(|u| format!("<span class=\"src\" title=\"{0}\">{0}</span>", esc(u)))
        .unwrap_or_else(|| {
            format!(
                "<span class=\"src\">{}</span>",
                esc(&e.source.to_string_lossy())
            )
        });
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><title>{name}</title>
<style>{css}</style></head><body class="{kind}">
<header class="bar"><span class="name">{icon} {name}</span>{origin}
<a class="btn" href="/open/{id}">Open in desktop app</a><a class="btn" href="/reveal/{id}">Show in folder</a></header>
{content}</body></html>"#,
        name = esc(&e.name),
        kind = if matches!(e.body, DocBody::Pdf(_)) {
            "is-pdf"
        } else {
            "is-html"
        },
        icon = match ext_of(&e.name).as_str() {
            "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" | "csv" | "tsv" => "📊",
            "pdf" => "📕",
            _ => "📄",
        },
        css = VIEWER_CSS,
    )
}

const VIEWER_CSS: &str = r#"
*{box-sizing:border-box}
html,body{margin:0;height:100%;font-family:"Segoe UI",system-ui,sans-serif;color:#1d2330;background:#eef1f5}
.bar{position:sticky;top:0;z-index:5;display:flex;align-items:center;gap:10px;padding:8px 14px;background:#fff;border-bottom:1px solid #d9dee7}
.bar .name{font-weight:600;white-space:nowrap}
.bar .src{flex:1;color:#6b7383;font-size:12px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.btn{font-size:13px;text-decoration:none;color:#1450b8;border:1px solid #c9d3e6;border-radius:6px;padding:4px 10px;background:#f6f8fc}
.btn:hover{background:#e8eefb}
body.is-pdf{overflow:hidden}
iframe.pdf{border:0;width:100%;height:calc(100% - 46px);display:block}
main.doc{padding:24px}
article.docx{max-width:860px;margin:0 auto;background:#fff;padding:56px 64px;box-shadow:0 1px 4px rgba(0,0,0,.12);line-height:1.5;font-size:15px}
article.docx p{margin:0 0 .6em}
article.docx p.empty{min-height:1em}
article.docx p.li{padding-left:1.4em;text-indent:-1em}
article.docx p.li::before{content:"• "}
article.docx table{border-collapse:collapse;margin:.8em 0;width:100%}
article.docx td{border:1px solid #c8ced8;padding:4px 8px;vertical-align:top}
article.docx img{max-width:100%;height:auto}
.sheets{background:#fff;box-shadow:0 1px 4px rgba(0,0,0,.12)}
.sheet-tabs{display:flex;gap:2px;padding:6px 6px 0;background:#f3f5f8;border-bottom:1px solid #d9dee7;overflow-x:auto}
.sheet-tab{border:1px solid #d9dee7;border-bottom:0;background:#e9edf3;padding:5px 12px;border-radius:6px 6px 0 0;cursor:pointer;font:inherit;font-size:13px}
.sheet-tab.active{background:#fff;font-weight:600;color:#107c41}
.grid{border-collapse:collapse;font-size:13px;font-variant-numeric:tabular-nums}
.grid th{position:sticky;top:46px;background:#f3f5f8;color:#5b6474;font-weight:500;border:1px solid #dde2ea;padding:3px 8px;z-index:1}
.grid tbody th{position:sticky;left:0;text-align:right;top:auto}
.grid td{border:1px solid #e3e7ee;padding:3px 8px;white-space:pre;max-width:420px;overflow:hidden;text-overflow:ellipsis}
.grid td.n{text-align:right}
.note{padding:8px 14px;color:#6b7383;font-size:13px}
.empty-state{max-width:560px;margin:60px auto;background:#fff;padding:32px;border-radius:10px;text-align:center}
"#;
