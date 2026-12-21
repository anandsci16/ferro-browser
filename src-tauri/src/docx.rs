//! Word (.docx) -> HTML for the built-in viewer, and -> text for the indexer.
//! Handles paragraphs, headings, bold/italic/underline/strike, lists, tables,
//! hyperlinks and embedded images. Pure Rust, no Office needed.

use crate::util::esc;
use base64::Engine;
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use std::collections::HashMap;
use std::io::{Cursor, Read};
use zip::ZipArchive;

type Zip<'a> = ZipArchive<Cursor<&'a [u8]>>;

const MAX_IMAGE_BYTES_TOTAL: usize = 40 * 1024 * 1024;

fn read_entry(zip: &mut Zip<'_>, name: &str) -> Option<Vec<u8>> {
    let mut f = zip.by_name(name).ok()?;
    let mut v = Vec::new();
    f.read_to_end(&mut v).ok()?;
    Some(v)
}

fn attr(e: &BytesStart<'_>, key: &[u8]) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.as_ref() == key)
        .and_then(|a| a.unescape_value().ok().map(|v| v.into_owned()))
}

/// rId -> target
fn read_rels(zip: &mut Zip<'_>) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some(xml) = read_entry(zip, "word/_rels/document.xml.rels") else {
        return map;
    };
    let xml = String::from_utf8_lossy(&xml).into_owned();
    let mut r = Reader::from_str(&xml);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) => {
                if e.local_name().as_ref() == b"Relationship" {
                    if let (Some(id), Some(target)) = (attr(&e, b"Id"), attr(&e, b"Target")) {
                        map.insert(id, target);
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    map
}

fn safe_href(href: &str) -> Option<String> {
    let lower = href.trim().to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with('#')
    {
        Some(href.trim().to_string())
    } else {
        None
    }
}

fn val_on(e: &BytesStart<'_>) -> bool {
    !matches!(
        attr(e, b"w:val").as_deref(),
        Some("0") | Some("false") | Some("none") | Some("off")
    )
}

#[derive(Default)]
struct State {
    out: String,
    para: String,
    para_style: String,
    para_list: bool,
    in_ppr: bool,
    in_rpr: bool,
    run: String,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    in_t: bool,
    link_stack: Vec<(usize, Option<String>)>,
    image_bytes: usize,
}

impl State {
    fn start(&mut self, e: &BytesStart<'_>, zip: &mut Zip<'_>, rels: &HashMap<String, String>) {
        match e.name().as_ref() {
            b"w:p" => {
                self.para.clear();
                self.para_style.clear();
                self.para_list = false;
            }
            b"w:pPr" => self.in_ppr = true,
            b"w:pStyle" if self.in_ppr => {
                self.para_style = attr(e, b"w:val").unwrap_or_default().to_ascii_lowercase()
            }
            b"w:numPr" if self.in_ppr => self.para_list = true,
            b"w:r" => {
                self.run.clear();
                self.bold = false;
                self.italic = false;
                self.underline = false;
                self.strike = false;
            }
            b"w:rPr" => self.in_rpr = true,
            b"w:b" if self.in_rpr && !self.in_ppr => self.bold = val_on(e),
            b"w:i" if self.in_rpr && !self.in_ppr => self.italic = val_on(e),
            b"w:u" if self.in_rpr && !self.in_ppr => self.underline = val_on(e),
            b"w:strike" if self.in_rpr && !self.in_ppr => self.strike = val_on(e),
            b"w:t" => self.in_t = true,
            b"w:tab" if !self.in_ppr => self.run.push_str("&emsp;"),
            b"w:br" | b"w:cr" => self.run.push_str("<br>"),
            b"w:hyperlink" => {
                let href = attr(e, b"r:id")
                    .and_then(|id| rels.get(&id).cloned())
                    .or_else(|| attr(e, b"w:anchor").map(|a| format!("#{a}")))
                    .and_then(|h| safe_href(&h));
                self.link_stack.push((self.para.len(), href));
            }
            b"a:blip" => {
                if let Some(target) = attr(e, b"r:embed").and_then(|id| rels.get(&id).cloned()) {
                    self.push_image(zip, &target);
                }
            }
            b"w:tbl" => self.out.push_str("<table>"),
            b"w:tr" => self.out.push_str("<tr>"),
            b"w:tc" => self.out.push_str("<td>"),
            _ => {}
        }
    }

    fn push_image(&mut self, zip: &mut Zip<'_>, target: &str) {
        let path = if let Some(stripped) = target.strip_prefix('/') {
            stripped.to_string()
        } else {
            format!("word/{}", target.trim_start_matches("./"))
        };
        let Some(bytes) = read_entry(zip, &path) else {
            return;
        };
        if self.image_bytes + bytes.len() > MAX_IMAGE_BYTES_TOTAL {
            return;
        }
        self.image_bytes += bytes.len();
        let mime = match crate::util::ext_of(&path).as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "bmp" => "image/bmp",
            "svg" => "image/svg+xml",
            "webp" => "image/webp",
            _ => return, // emf/wmf cannot be shown by a browser
        };
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        self.run
            .push_str(&format!("<img src=\"data:{mime};base64,{b64}\" alt=\"\">"));
    }

    fn end(&mut self, name: &[u8]) {
        match name {
            b"w:p" => self.flush_para(),
            b"w:pPr" => self.in_ppr = false,
            b"w:rPr" => self.in_rpr = false,
            b"w:t" => self.in_t = false,
            b"w:r" => {
                let mut s = std::mem::take(&mut self.run);
                if s.is_empty() {
                    return;
                }
                if self.strike {
                    s = format!("<s>{s}</s>");
                }
                if self.underline {
                    s = format!("<u>{s}</u>");
                }
                if self.italic {
                    s = format!("<em>{s}</em>");
                }
                if self.bold {
                    s = format!("<strong>{s}</strong>");
                }
                self.para.push_str(&s);
            }
            b"w:hyperlink" => {
                if let Some((start, href)) = self.link_stack.pop() {
                    if let Some(href) = href {
                        if start <= self.para.len() {
                            let inner = self.para.split_off(start);
                            self.para.push_str(&format!(
                                "<a href=\"{}\" target=\"_blank\" rel=\"noopener\">{inner}</a>",
                                esc(&href)
                            ));
                        }
                    }
                }
            }
            b"w:tbl" => self.out.push_str("</table>"),
            b"w:tr" => self.out.push_str("</tr>"),
            b"w:tc" => self.out.push_str("</td>"),
            _ => {}
        }
    }

    fn flush_para(&mut self) {
        let content = std::mem::take(&mut self.para);
        let style = self.para_style.as_str();
        let tag = if style == "title" {
            "h1"
        } else if style == "subtitle" {
            "h2"
        } else if let Some(n) = style.strip_prefix("heading") {
            match n.trim() {
                "1" => "h1",
                "2" => "h2",
                "3" => "h3",
                "4" => "h4",
                "5" => "h5",
                _ => "h6",
            }
        } else {
            "p"
        };
        if content.is_empty() {
            self.out.push_str("<p class=\"empty\"></p>");
        } else if self.para_list && tag == "p" {
            self.out.push_str(&format!("<p class=\"li\">{content}</p>"));
        } else {
            self.out.push_str(&format!("<{tag}>{content}</{tag}>"));
        }
    }
}

pub fn to_html(bytes: &[u8]) -> Result<String, String> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let xml = read_entry(&mut zip, "word/document.xml")
        .ok_or_else(|| "not a Word document (word/document.xml missing)".to_string())?;
    let rels = read_rels(&mut zip);
    let xml = String::from_utf8_lossy(&xml).into_owned();
    let mut r = Reader::from_str(&xml);
    let mut st = State::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => st.start(&e, &mut zip, &rels),
            Ok(Event::Empty(e)) => {
                // <w:p/>, <w:b/>, <w:br/> ... behave like start + end
                st.start(&e, &mut zip, &rels);
                st.end(e.name().as_ref());
            }
            Ok(Event::End(e)) => st.end(e.name().as_ref()),
            Ok(Event::Text(t)) => {
                if st.in_t {
                    if let Ok(text) = t.unescape() {
                        st.run.push_str(&esc(&text));
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("Word XML error: {e}")),
            _ => {}
        }
    }
    Ok(format!("<article class=\"docx\">{}</article>", st.out))
}

pub fn to_text(bytes: &[u8]) -> Result<String, String> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let xml = read_entry(&mut zip, "word/document.xml")
        .ok_or_else(|| "not a Word document".to_string())?;
    let xml = String::from_utf8_lossy(&xml).into_owned();
    let mut r = Reader::from_str(&xml);
    let mut out = String::new();
    let mut in_t = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.name().as_ref() == b"w:t" => in_t = true,
            Ok(Event::End(e)) => match e.name().as_ref() {
                b"w:t" => in_t = false,
                b"w:p" => out.push('\n'),
                b"w:tc" => out.push('\t'),
                _ => {}
            },
            Ok(Event::Empty(e)) if e.name().as_ref() == b"w:tab" => out.push(' '),
            Ok(Event::Text(t)) if in_t => {
                if let Ok(text) = t.unescape() {
                    out.push_str(&text);
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    Ok(out)
}
