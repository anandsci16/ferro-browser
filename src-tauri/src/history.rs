//! Visit history (for suggestions, "top sites" and choosing which pages to keep warm)
//! and crawl bookkeeping (when each URL was last indexed). SQLite, WAL mode.

use crate::util::now_secs;
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryItem {
    pub url: String,
    pub title: String,
    pub host: String,
    pub visits: i64,
    pub last_visit: i64,
    /// Smoothed page load time in ms (0 = unknown). Slow pages get pre-loaded first.
    pub load_ms: i64,
    /// Number of elements on the page (0 = unknown). Huge pages get a saved copy instead
    /// of a pre-loaded one (a 200k-element report needs ~650 MB of RAM to keep open).
    pub nodes: i64,
}

pub struct History {
    conn: Mutex<Connection>,
}

impl History {
    pub fn open(path: &Path) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(|e| e.to_string())?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             CREATE TABLE IF NOT EXISTS history(
                url TEXT PRIMARY KEY,
                title TEXT NOT NULL DEFAULT '',
                host TEXT NOT NULL DEFAULT '',
                visits INTEGER NOT NULL DEFAULT 0,
                last_visit INTEGER NOT NULL DEFAULT 0);
             CREATE INDEX IF NOT EXISTS idx_history_last ON history(last_visit);
             CREATE INDEX IF NOT EXISTS idx_history_host ON history(host);
             CREATE TABLE IF NOT EXISTS crawled(
                url TEXT PRIMARY KEY,
                parent TEXT NOT NULL DEFAULT '',
                depth INTEGER NOT NULL DEFAULT 0,
                indexed_at INTEGER NOT NULL DEFAULT 0);",
        )
        .map_err(|e| e.to_string())?;
        // added in v0.2; fails harmlessly when the column already exists
        let _ = conn.execute(
            "ALTER TABLE history ADD COLUMN load_ms INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE history ADD COLUMN nodes INTEGER NOT NULL DEFAULT 0",
            [],
        );
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn record_visit(&self, url: &str) {
        let host = url::Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(|h| h.to_string()))
            .unwrap_or_default();
        let _ = self.conn.lock().execute(
            "INSERT INTO history(url, host, visits, last_visit) VALUES(?1, ?2, 1, ?3)
             ON CONFLICT(url) DO UPDATE SET visits = visits + 1, last_visit = ?3",
            params![url, host, now_secs()],
        );
    }

    pub fn set_title(&self, url: &str, title: &str) {
        if title.is_empty() {
            return;
        }
        let _ = self.conn.lock().execute(
            "UPDATE history SET title = ?2 WHERE url = ?1",
            params![url, title],
        );
    }

    fn rows(&self, sql: &str, args: &[&dyn rusqlite::ToSql]) -> Vec<HistoryItem> {
        let conn = self.conn.lock();
        let Ok(mut stmt) = conn.prepare(sql) else {
            return vec![];
        };
        let mapped = stmt.query_map(args, |r| {
            Ok(HistoryItem {
                url: r.get(0)?,
                title: r.get(1)?,
                host: r.get(2)?,
                visits: r.get(3)?,
                last_visit: r.get(4)?,
                load_ms: r.get(5)?,
                nodes: r.get(6)?,
            })
        });
        match mapped {
            Ok(it) => it.filter_map(Result::ok).collect(),
            Err(_) => vec![],
        }
    }

    /// "Frecency": visit count decayed by age in days.
    pub fn top_sites(&self, limit: usize) -> Vec<HistoryItem> {
        let now = now_secs();
        self.rows(
            "SELECT url, title, host, visits, last_visit, load_ms, nodes FROM history
             ORDER BY (visits * 1.0) / (1.0 + ((?1 - last_visit) / 86400.0)) DESC
             LIMIT ?2",
            &[&now as &dyn rusqlite::ToSql, &(limit as i64)],
        )
    }

    pub fn search(&self, query: &str, limit: usize) -> Vec<HistoryItem> {
        let escaped = query
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let like = format!("%{escaped}%");
        self.rows(
            "SELECT url, title, host, visits, last_visit, load_ms, nodes FROM history
             WHERE url LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\'
             ORDER BY visits DESC, last_visit DESC LIMIT ?2",
            &[&like as &dyn rusqlite::ToSql, &(limit as i64)],
        )
    }

    /// Remember how long a page takes to load (moving average) and how big it is.
    pub fn set_page_stats(&self, url: &str, ms: i64, nodes: i64) {
        if ms <= 0 {
            return;
        }
        let _ = self.conn.lock().execute(
            "UPDATE history SET load_ms = CASE WHEN load_ms = 0 THEN ?2 ELSE (load_ms * 2 + ?2) / 3 END,
                                nodes = CASE WHEN ?3 > 0 THEN ?3 ELSE nodes END
             WHERE url = ?1",
            params![url, ms, nodes],
        );
    }

    pub fn known_host(&self, host: &str) -> bool {
        self.conn
            .lock()
            .query_row(
                "SELECT 1 FROM history WHERE host = ?1 LIMIT 1",
                params![host],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some()
    }

    pub fn indexed_within(&self, url: &str, max_age_secs: i64) -> bool {
        let ts: Option<i64> = self
            .conn
            .lock()
            .query_row(
                "SELECT indexed_at FROM crawled WHERE url = ?1",
                params![url],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        matches!(ts, Some(t) if now_secs() - t < max_age_secs)
    }

    pub fn mark_indexed(&self, url: &str, parent: &str, depth: i64) {
        let _ = self.conn.lock().execute(
            "INSERT INTO crawled(url, parent, depth, indexed_at) VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(url) DO UPDATE SET parent = ?2, depth = MIN(depth, ?3), indexed_at = ?4",
            params![url, parent, depth, now_secs()],
        );
    }

    pub fn clear_crawled(&self) {
        let _ = self.conn.lock().execute("DELETE FROM crawled", []);
    }

    pub fn clear_history(&self) {
        let _ = self.conn.lock().execute("DELETE FROM history", []);
    }
}
