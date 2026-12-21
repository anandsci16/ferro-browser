//! Full-text index of every page you visit plus the pages they link to (one level down).
//! Backed by tantivy (Rust's Lucene). Commits are batched every ~2 seconds.

use crate::util::{esc, now_secs, truncate_chars};
use parking_lot::Mutex;
use serde::Serialize;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use tantivy::collector::{Count, TopDocs};
use tantivy::directory::MmapDirectory;
use tantivy::query::{BooleanQuery, Occur, Query, QueryParser, TermQuery};
use tantivy::schema::{Field, IndexRecordOption, Schema, Value, STORED, STRING, TEXT};
use tantivy::snippet::{Snippet, SnippetGenerator};
use tantivy::{doc, Index, IndexReader, IndexWriter, ReloadPolicy, TantivyDocument, Term};

const MAX_BODY_CHARS: usize = 500_000;
const WRITER_HEAP: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy)]
struct Fields {
    url: Field,
    title: Field,
    body: Field,
    host: Field,
    depth: Field,
    parent: Field,
    indexed_at: Field,
}

pub struct PageDoc {
    pub url: String,
    pub title: String,
    pub body: String,
    pub host: String,
    /// 0 = a page you opened, 1 = a page linked from one you opened.
    pub depth: u64,
    pub parent: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub url: String,
    pub title: String,
    pub host: String,
    /// Safe HTML: text is escaped, matches wrapped in <mark>.
    pub snippet: String,
    pub depth: u64,
    pub parent: String,
    pub score: f32,
}

pub struct Indexer {
    index: Index,
    reader: IndexReader,
    /// None when another Ferro instance holds the index lock (index is then read-only).
    writer: Option<Mutex<IndexWriter>>,
    f: Fields,
    dirty: AtomicBool,
}

fn build_schema() -> (Schema, Fields) {
    let mut b = Schema::builder();
    let url = b.add_text_field("url", STRING | STORED);
    let title = b.add_text_field("title", TEXT | STORED);
    let body = b.add_text_field("body", TEXT | STORED);
    let host = b.add_text_field("host", STRING | STORED);
    let depth = b.add_u64_field("depth", STORED);
    // indexed so "search this tab" can filter on page + its linked pages
    let parent = b.add_text_field("parent", STRING | STORED);
    let indexed_at = b.add_i64_field("indexed_at", STORED);
    (
        b.build(),
        Fields {
            url,
            title,
            body,
            host,
            depth,
            parent,
            indexed_at,
        },
    )
}

fn open_index(dir: &Path, schema: &Schema) -> tantivy::Result<Index> {
    let mmap = MmapDirectory::open(dir)?;
    Index::open_or_create(mmap, schema.clone())
}

impl Indexer {
    pub fn open(dir: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let (schema, f) = build_schema();
        let index = match open_index(dir, &schema) {
            Ok(i) => i,
            Err(e) => {
                // Schema changed between versions or the index is corrupt: start fresh.
                eprintln!("index unusable ({e}); recreating");
                let _ = std::fs::remove_dir_all(dir);
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                open_index(dir, &schema).map_err(|e| e.to_string())?
            }
        };
        let reader: IndexReader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::OnCommitWithDelay)
            .try_into()
            .map_err(|e: tantivy::TantivyError| e.to_string())?;
        let writer = match index.writer(WRITER_HEAP) {
            Ok(w) => Some(Mutex::new(w)),
            Err(e) => {
                eprintln!("index writer unavailable ({e}); indexing disabled for this window");
                None
            }
        };
        Ok(Self {
            index,
            reader,
            writer,
            f,
            dirty: AtomicBool::new(false),
        })
    }

    /// Insert or replace the document for `d.url`.
    pub fn upsert(&self, d: PageDoc) -> Result<(), String> {
        let Some(writer) = &self.writer else {
            return Ok(());
        };
        let body = truncate_chars(&d.body, MAX_BODY_CHARS);
        let w = writer.lock();
        w.delete_term(Term::from_field_text(self.f.url, &d.url));
        w.add_document(doc!(
            self.f.url => d.url,
            self.f.title => d.title,
            self.f.body => body,
            self.f.host => d.host,
            self.f.depth => d.depth,
            self.f.parent => d.parent,
            self.f.indexed_at => now_secs(),
        ))
        .map_err(|e| e.to_string())?;
        self.dirty.store(true, Ordering::Relaxed);
        Ok(())
    }

    pub fn commit_if_dirty(&self) {
        if !self.dirty.swap(false, Ordering::Relaxed) {
            return;
        }
        if let Some(writer) = &self.writer {
            if let Err(e) = writer.lock().commit() {
                eprintln!("index commit failed: {e}");
            }
        }
    }

    pub fn clear(&self) -> Result<(), String> {
        if let Some(writer) = &self.writer {
            let mut w = writer.lock();
            w.delete_all_documents().map_err(|e| e.to_string())?;
            w.commit().map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn num_docs(&self) -> u64 {
        self.reader.searcher().num_docs()
    }

    fn term(&self, field: Field, value: &str) -> Box<dyn Query> {
        Box::new(TermQuery::new(
            Term::from_field_text(field, value),
            IndexRecordOption::Basic,
        ))
    }

    /// The page itself plus every page indexed as linked from it.
    fn tab_scope(&self, url: &str) -> Box<dyn Query> {
        Box::new(BooleanQuery::new(vec![
            (Occur::Should, self.term(self.f.url, url)),
            (Occur::Should, self.term(self.f.parent, url)),
        ]))
    }

    /// (is the page itself indexed?, how many of its linked pages are indexed)
    pub fn tab_stats(&self, url: &str) -> (bool, u64) {
        let searcher = self.reader.searcher();
        let page = searcher
            .search(&*self.term(self.f.url, url), &Count)
            .unwrap_or(0);
        let children = searcher
            .search(&*self.term(self.f.parent, url), &Count)
            .unwrap_or(0);
        (page > 0, children as u64)
    }

    /// Exact matches rank first; prefix matches ("rep" -> "report") fill in as you type.
    /// `scope` = a page URL: only that page and the pages linked from it.
    pub fn search(
        &self,
        query: &str,
        limit: usize,
        scope: Option<&str>,
    ) -> Result<Vec<Hit>, String> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(vec![]);
        }
        let searcher = self.reader.searcher();

        let mut exact_qp = QueryParser::for_index(&self.index, vec![self.f.title, self.f.body]);
        exact_qp.set_field_boost(self.f.title, 3.0);
        exact_qp.set_conjunction_by_default();
        let (exact, _) = exact_qp.parse_query_lenient(query);

        let mut prefix_qp = QueryParser::for_index(&self.index, vec![self.f.title, self.f.body]);
        prefix_qp.set_field_boost(self.f.title, 2.0);
        prefix_qp.set_conjunction_by_default();
        prefix_qp.set_field_fuzzy(self.f.title, true, 0, true);
        prefix_qp.set_field_fuzzy(self.f.body, true, 0, true);
        let (prefix, _) = prefix_qp.parse_query_lenient(query);

        let combined: Box<dyn Query> = Box::new(BooleanQuery::new(vec![
            (Occur::Should, exact.box_clone()),
            (Occur::Should, prefix),
        ]));
        let query: Box<dyn Query> = match scope {
            Some(url) => Box::new(BooleanQuery::new(vec![
                (Occur::Must, combined),
                (Occur::Must, self.tab_scope(url)),
            ])),
            None => combined,
        };
        let top = searcher
            .search(&*query, &TopDocs::with_limit(limit))
            .map_err(|e| e.to_string())?;

        let mut gen =
            SnippetGenerator::create(&searcher, &*exact, self.f.body).map_err(|e| e.to_string())?;
        gen.set_max_num_chars(240);

        let mut hits = Vec::with_capacity(top.len());
        for (score, addr) in top {
            let d: TantivyDocument = searcher.doc(addr).map_err(|e| e.to_string())?;
            let get = |field: Field| -> String {
                d.get_first(field)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            };
            let snippet = gen.snippet_from_doc(&d);
            let mut html = snippet_html(&snippet);
            if html.trim().is_empty() {
                html = esc(&truncate_chars(&get(self.f.body), 220));
            }
            hits.push(Hit {
                url: get(self.f.url),
                title: get(self.f.title),
                host: get(self.f.host),
                snippet: html,
                depth: d
                    .get_first(self.f.depth)
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                parent: get(self.f.parent),
                score,
            });
        }
        Ok(hits)
    }
}

/// Build snippet HTML ourselves so escaping is guaranteed.
fn snippet_html(s: &Snippet) -> String {
    let frag = s.fragment();
    let mut out = String::with_capacity(frag.len() + 32);
    let mut pos = 0usize;
    for r in s.highlighted() {
        if r.start < pos
            || r.end > frag.len()
            || !frag.is_char_boundary(r.start)
            || !frag.is_char_boundary(r.end)
        {
            continue;
        }
        out.push_str(&esc(&frag[pos..r.start]));
        out.push_str("<mark>");
        out.push_str(&esc(&frag[r.start..r.end]));
        out.push_str("</mark>");
        pos = r.end;
    }
    out.push_str(&esc(&frag[pos..]));
    out
}
