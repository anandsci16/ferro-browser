//! Excel (.xlsx .xlsm .xlsb .xls .ods) and CSV -> HTML tables for the viewer, and -> text for the index.

use crate::util::esc;
use calamine::{open_workbook_auto_from_rs, Data, Reader};
use std::io::Cursor;

const MAX_ROWS: usize = 20_000;
const MAX_COLS: usize = 200;

fn col_name(mut idx: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push((b'A' + (idx % 26) as u8) as char);
        if idx < 26 {
            break;
        }
        idx = idx / 26 - 1;
    }
    s.iter().rev().collect()
}

/// Excel serial date (days since 1899-12-30) -> "YYYY-MM-DD[ HH:MM]".
fn excel_date(serial: f64) -> String {
    let days = serial.floor() as i64;
    let secs = ((serial - serial.floor()) * 86400.0).round() as i64;
    // days since 1970-01-01
    let z = days - 25569 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    if secs == 0 {
        format!("{y:04}-{m:02}-{d:02}")
    } else {
        format!(
            "{y:04}-{m:02}-{d:02} {:02}:{:02}",
            secs / 3600,
            (secs % 3600) / 60
        )
    }
}

fn fmt_float(f: f64) -> String {
    if f.fract() == 0.0 && f.abs() < 1e15 {
        format!("{}", f as i64)
    } else {
        let s = format!("{f:.10}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn cell_text(d: &Data) -> (String, bool) {
    match d {
        Data::Empty => (String::new(), false),
        Data::String(s) => (s.clone(), false),
        Data::Float(f) => (fmt_float(*f), true),
        Data::Int(i) => (i.to_string(), true),
        Data::Bool(b) => ((if *b { "TRUE" } else { "FALSE" }).to_string(), false),
        Data::DateTime(dt) => (excel_date(dt.as_f64()), true),
        other => (other.to_string(), false),
    }
}

fn open(bytes: &[u8]) -> Result<calamine::Sheets<Cursor<Vec<u8>>>, String> {
    open_workbook_auto_from_rs(Cursor::new(bytes.to_vec())).map_err(|e| e.to_string())
}

pub fn to_html(bytes: &[u8]) -> Result<String, String> {
    let mut wb = open(bytes)?;
    let names: Vec<String> = wb.sheet_names().iter().cloned().collect();
    let mut tabs = String::new();
    let mut bodies = String::new();
    for (i, name) in names.iter().enumerate() {
        tabs.push_str(&format!(
            "<button class=\"sheet-tab{}\" data-sheet=\"{i}\">{}</button>",
            if i == 0 { " active" } else { "" },
            esc(name)
        ));
        bodies.push_str(&format!(
            "<section class=\"sheet\" data-sheet=\"{i}\"{}>",
            if i == 0 { "" } else { " hidden" }
        ));
        match wb.worksheet_range(name) {
            Ok(range) => {
                let (rows, cols) = range.get_size();
                let (r0, c0) = range.start().unwrap_or((0, 0));
                let shown_cols = cols.min(MAX_COLS);
                bodies.push_str("<table class=\"grid\"><thead><tr><th class=\"corner\"></th>");
                for c in 0..shown_cols {
                    bodies.push_str(&format!("<th>{}</th>", col_name(c0 as usize + c)));
                }
                bodies.push_str("</tr></thead><tbody>");
                for (ri, row) in range.rows().take(MAX_ROWS).enumerate() {
                    bodies.push_str(&format!("<tr><th>{}</th>", r0 as usize + ri + 1));
                    for cell in row.iter().take(shown_cols) {
                        let (text, numeric) = cell_text(cell);
                        if numeric {
                            bodies.push_str(&format!("<td class=\"n\">{}</td>", esc(&text)));
                        } else {
                            bodies.push_str(&format!("<td>{}</td>", esc(&text)));
                        }
                    }
                    bodies.push_str("</tr>");
                }
                bodies.push_str("</tbody></table>");
                if rows > MAX_ROWS || cols > MAX_COLS {
                    bodies.push_str(&format!(
                        "<p class=\"note\">Showing the first {} rows and {} columns of {rows} x {cols}. Use “Open in desktop app” for the rest.</p>",
                        rows.min(MAX_ROWS),
                        shown_cols
                    ));
                }
            }
            Err(e) => bodies.push_str(&format!(
                "<p class=\"note\">Could not read sheet: {}</p>",
                esc(&e.to_string())
            )),
        }
        bodies.push_str("</section>");
    }
    Ok(format!(
        "<div class=\"sheets\"><nav class=\"sheet-tabs\">{tabs}</nav>{bodies}</div>{SHEET_SCRIPT}"
    ))
}

const SHEET_SCRIPT: &str = r#"<script>
document.querySelectorAll('.sheet-tab').forEach(function (b) {
  b.addEventListener('click', function () {
    var id = b.getAttribute('data-sheet');
    document.querySelectorAll('.sheet-tab').forEach(function (x) { x.classList.toggle('active', x === b); });
    document.querySelectorAll('section.sheet').forEach(function (s) { s.hidden = s.getAttribute('data-sheet') !== id; });
  });
});
</script>"#;

pub fn to_text(bytes: &[u8]) -> Result<String, String> {
    let mut wb = open(bytes)?;
    let names: Vec<String> = wb.sheet_names().iter().cloned().collect();
    let mut out = String::new();
    for name in names {
        out.push_str(&name);
        out.push('\n');
        if let Ok(range) = wb.worksheet_range(&name) {
            for row in range.rows().take(MAX_ROWS) {
                for cell in row {
                    let (t, _) = cell_text(cell);
                    if !t.is_empty() {
                        out.push_str(&t);
                        out.push('\t');
                    }
                }
                out.push('\n');
                if out.len() > 2_000_000 {
                    return Ok(out);
                }
            }
        }
    }
    Ok(out)
}

/// RFC 4180-ish CSV parser (quotes, doubled quotes, embedded newlines).
fn parse_csv(text: &str, delim: char) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    field.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
        } else if c == '"' && field.is_empty() {
            quoted = true;
        } else if c == delim {
            row.push(std::mem::take(&mut field));
        } else if c == '\n' {
            row.push(std::mem::take(&mut field));
            rows.push(std::mem::take(&mut row));
            if rows.len() >= MAX_ROWS {
                break;
            }
        } else if c != '\r' {
            field.push(c);
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

pub fn csv_to_html(bytes: &[u8], tab_separated: bool) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    let delim = if tab_separated {
        '\t'
    } else {
        let first = text.lines().next().unwrap_or("");
        if first.matches(';').count() > first.matches(',').count() {
            ';'
        } else {
            ','
        }
    };
    let rows = parse_csv(text, delim);
    let cols = rows
        .iter()
        .map(|r| r.len())
        .max()
        .unwrap_or(0)
        .min(MAX_COLS);
    let mut html = String::from(
        "<div class=\"sheets\"><table class=\"grid\"><thead><tr><th class=\"corner\"></th>",
    );
    for c in 0..cols {
        html.push_str(&format!("<th>{}</th>", col_name(c)));
    }
    html.push_str("</tr></thead><tbody>");
    for (i, r) in rows.iter().enumerate() {
        html.push_str(&format!("<tr><th>{}</th>", i + 1));
        for c in 0..cols {
            let v = r.get(c).map(|s| s.as_str()).unwrap_or("");
            let numeric = !v.is_empty() && v.trim().parse::<f64>().is_ok();
            html.push_str(&format!(
                "<td{}>{}</td>",
                if numeric { " class=\"n\"" } else { "" },
                esc(v)
            ));
        }
        html.push_str("</tr>");
    }
    html.push_str("</tbody></table></div>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns() {
        assert_eq!(col_name(0), "A");
        assert_eq!(col_name(25), "Z");
        assert_eq!(col_name(26), "AA");
        assert_eq!(col_name(701), "ZZ");
        assert_eq!(col_name(702), "AAA");
    }

    #[test]
    fn dates() {
        assert_eq!(excel_date(45292.0), "2024-01-01");
        assert_eq!(excel_date(1.0), "1899-12-31");
        assert_eq!(excel_date(45292.5), "2024-01-01 12:00");
    }

    #[test]
    fn csv() {
        let rows = parse_csv("a,\"b,c\",\"d\"\"e\"\n1,2,3\n", ',');
        assert_eq!(rows, vec![vec!["a", "b,c", "d\"e"], vec!["1", "2", "3"]]);
    }
}
