//! Text extraction for the indexer: HTML pages and linked documents (PDF, Word, Excel, CSV).

use crate::util::{collapse_ws, ext_of, truncate_chars};
use scraper::{Html, Node, Selector};

const MAX_TEXT: usize = 500_000;
const SKIP_TAGS: &[&str] = &["script", "style", "noscript", "template", "svg", "head"];

pub struct Extracted {
    pub title: String,
    pub text: String,
}

pub fn html(src: &str) -> Extracted {
    let doc = Html::parse_document(src);
    let title = Selector::parse("title")
        .ok()
        .and_then(|sel| {
            doc.select(&sel)
                .next()
                .map(|t| t.text().collect::<String>())
        })
        .map(|t| collapse_ws(&t))
        .unwrap_or_default();

    let mut out = String::with_capacity(src.len() / 3);
    for node in doc.tree.root().descendants() {
        if let Node::Text(t) = node.value() {
            let hidden = node
                .ancestors()
                .any(|a| matches!(a.value(), Node::Element(e) if SKIP_TAGS.contains(&e.name())));
            if !hidden {
                out.push_str(t);
                out.push(' ');
            }
            if out.len() > MAX_TEXT * 2 {
                break;
            }
        }
    }
    Extracted {
        title,
        text: truncate_chars(&collapse_ws(&out), MAX_TEXT),
    }
}

pub fn pdf_text(bytes: &[u8]) -> String {
    let owned = bytes.to_vec();
    // pdf-extract can panic on unusual PDFs; never let that take the browser down.
    std::panic::catch_unwind(move || pdf_extract::extract_text_from_mem(&owned))
        .ok()
        .and_then(|r| r.ok())
        .map(|s| truncate_chars(&collapse_ws(&s), MAX_TEXT))
        .unwrap_or_default()
}

pub enum DocType {
    Pdf,
    Word,
    Sheet,
    Csv,
}

pub fn doc_type(content_type: &str, name: &str) -> Option<DocType> {
    let ct = content_type.to_ascii_lowercase();
    let ext = ext_of(name);
    if ct.contains("application/pdf") || ext == "pdf" {
        Some(DocType::Pdf)
    } else if ct.contains("wordprocessingml") || matches!(ext.as_str(), "docx" | "docm" | "dotx") {
        Some(DocType::Word)
    } else if ct.contains("spreadsheetml")
        || ct.contains("ms-excel")
        || ct.contains("opendocument.spreadsheet")
        || matches!(ext.as_str(), "xlsx" | "xlsm" | "xlsb" | "xls" | "ods")
    {
        Some(DocType::Sheet)
    } else if ct.contains("text/csv") || matches!(ext.as_str(), "csv" | "tsv") {
        Some(DocType::Csv)
    } else {
        None
    }
}

/// Plain text of a document for indexing.
pub fn document_text(bytes: &[u8], content_type: &str, name: &str) -> Result<String, String> {
    let text = match doc_type(content_type, name) {
        Some(DocType::Pdf) => pdf_text(bytes),
        Some(DocType::Word) => crate::docx::to_text(bytes)?,
        Some(DocType::Sheet) => crate::sheets::to_text(bytes)?,
        Some(DocType::Csv) => String::from_utf8_lossy(bytes).into_owned(),
        None => return Err("unsupported document type".into()),
    };
    Ok(truncate_chars(&collapse_ws(&text), MAX_TEXT))
}
