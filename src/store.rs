//! One SQLite file: fetched pages with a full-text index, raw API answers, robots files and
//! per-host rate slots. The slots live here so several agents on one machine share one queue.
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64
}
fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64
}

pub const SHELL: &str = "This page builds its text with JavaScript, so little of it is visible here.";
impl Page {
    /// True when the page is empty until a browser runs its scripts.
    pub fn is_shell(&self) -> bool {
        self.note.as_deref() == Some(SHELL)
    }
}

/// A page as stored: already reduced to markdown.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    pub url: String,
    pub title: String,
    pub text: String,
    pub published: Option<String>,
    pub fetched: i64,
    pub etag: Option<String>,
    pub modified: Option<String>,
    /// Outgoing links as (absolute URL, anchor text).
    pub links: Vec<(String, String)>,
    pub note: Option<String>,
    /// How to ask this site itself: "sphinx BASE", "mkdocs BASE", "mdbook INDEX" or "form ADDRESS-WITH-{q}".
    pub finder: Option<String>,
}

pub struct Store {
    db: Mutex<Connection>,
    max_bytes: i64,
}

const SCHEMA: &str = "
PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA cache_size=-4000;
CREATE TABLE IF NOT EXISTS pages(id INTEGER PRIMARY KEY, url TEXT UNIQUE, title TEXT, text TEXT,
  published TEXT, fetched INT, used INT, etag TEXT, modified TEXT, links TEXT, note TEXT, finder TEXT);
CREATE INDEX IF NOT EXISTS pages_used ON pages(used);
CREATE VIRTUAL TABLE IF NOT EXISTS fts USING fts5(title, text, content=pages, content_rowid=id, tokenize='porter unicode61');
CREATE TRIGGER IF NOT EXISTS pi AFTER INSERT ON pages BEGIN INSERT INTO fts(rowid,title,text) VALUES(new.id,new.title,new.text); END;
CREATE TRIGGER IF NOT EXISTS pd AFTER DELETE ON pages BEGIN INSERT INTO fts(fts,rowid,title,text) VALUES('delete',old.id,old.title,old.text); END;
CREATE TRIGGER IF NOT EXISTS pu AFTER UPDATE OF title,text ON pages BEGIN
  INSERT INTO fts(fts,rowid,title,text) VALUES('delete',old.id,old.title,old.text);
  INSERT INTO fts(rowid,title,text) VALUES(new.id,new.title,new.text); END;
CREATE TABLE IF NOT EXISTS raw(key TEXT PRIMARY KEY, body BLOB, fetched INT, expires INT);
CREATE TABLE IF NOT EXISTS hosts(host TEXT PRIMARY KEY, next_ms INT, hold INT DEFAULT 0);
";
/// Raise this when page extraction changes: pages kept by an older version are read again.
const EXTRACTOR: i64 = 5;

impl Store {
    pub fn open(path: &Path, max_mb: u64) -> rusqlite::Result<Store> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        Self::init(Connection::open(path)?, max_mb)
    }
    pub fn memory() -> Store {
        Self::init(Connection::open_in_memory().unwrap(), 64).unwrap()
    }
    fn init(db: Connection, max_mb: u64) -> rusqlite::Result<Store> {
        db.busy_timeout(std::time::Duration::from_secs(10))?;
        // Pages kept by an older extractor are read again, so their table simply starts over.
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version != 0 && version != EXTRACTOR {
            db.execute_batch("DROP TABLE IF EXISTS fts; DROP TABLE IF EXISTS pages;")?;
        }
        db.execute_batch(SCHEMA)?;
        for c in ["strikes INT DEFAULT 0", "shut INT DEFAULT 0", "busy INT DEFAULT 0"] {
            // Fails when the column is there already, which is fine.
            let _ = db.execute_batch(&format!("ALTER TABLE hosts ADD COLUMN {c};"));
        }
        db.execute_batch(&format!("PRAGMA user_version={EXTRACTOR};"))?;
        Ok(Store { db: Mutex::new(db), max_bytes: max_mb as i64 * 1_000_000 })
    }
    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn page(&self, url: &str) -> Option<Page> {
        let db = self.db();
        let page = db
            .query_row("SELECT url,title,text,published,fetched,etag,modified,links,note,finder FROM pages WHERE url=?", [url], |r| {
                Ok(Page {
                    url: r.get(0)?,
                    title: r.get(1)?,
                    text: r.get(2)?,
                    published: r.get(3)?,
                    fetched: r.get(4)?,
                    etag: r.get(5)?,
                    modified: r.get(6)?,
                    links: serde_json::from_str(&r.get::<_, String>(7)?).unwrap_or_default(),
                    note: r.get(8)?,
                    finder: r.get(9)?,
                })
            })
            .optional()
            .ok()??;
        let _ = db.execute("UPDATE pages SET used=? WHERE url=?", params![now(), url]);
        Some(page)
    }

    pub fn put_page(&self, p: &Page) {
        let links = serde_json::to_string(&p.links).unwrap_or_default();
        let done = self.db().execute(
            "INSERT INTO pages(url,title,text,published,fetched,used,etag,modified,links,note,finder) VALUES(?1,?2,?3,?4,?5,?5,?6,?7,?8,?9,?10)
             ON CONFLICT(url) DO UPDATE SET title=?2,text=?3,published=?4,fetched=?5,used=?5,etag=?6,modified=?7,links=?8,note=?9,finder=?10",
            params![p.url, p.title, p.text, p.published, p.fetched, p.etag, p.modified, links, p.note, p.finder],
        );
        if done.is_ok() && p.fetched % 16 == 0 {
            self.trim();
        }
    }

    pub fn touch_page(&self, url: &str) {
        let _ = self.db().execute("UPDATE pages SET fetched=?1, used=?1 WHERE url=?2", params![now(), url]);
    }

    pub fn raw(&self, key: &str) -> Option<(Vec<u8>, i64)> {
        self.db().query_row("SELECT body,fetched FROM raw WHERE key=? AND expires>?", params![key, now()], |r| Ok((r.get(0)?, r.get(1)?))).optional().ok()?
    }
    pub fn put_raw(&self, key: &str, body: &[u8], ttl_secs: i64) {
        let t = now();
        let _ = self.db().execute("INSERT OR REPLACE INTO raw(key,body,fetched,expires) VALUES(?,?,?,?)", params![key, body, t, t + ttl_secs]);
    }

    /// Reserve the next request slot for `host`. Returns how long to wait, in milliseconds.
    /// `burst` requests may go at once after a quiet spell; the average stays at one per gap.
    pub fn slot(&self, host: &str, gap_ms: i64, burst: i64) -> i64 {
        let t = now_ms();
        let next: i64 = self
            .db()
            .query_row(
                "INSERT INTO hosts(host,next_ms) VALUES(?1,?2+?3)
                 ON CONFLICT(host) DO UPDATE SET next_ms=MAX(next_ms,?2)+?3 RETURNING next_ms",
                params![host, t, gap_ms],
                |r| r.get(0),
            )
            .unwrap_or(t + gap_ms);
        (next - gap_ms * burst - t).max(0)
    }
    /// Give back a slot that will not be used.
    pub fn unslot(&self, host: &str, gap_ms: i64) {
        let _ = self.db().execute("UPDATE hosts SET next_ms=next_ms-?2 WHERE host=?1", params![host, gap_ms]);
    }
    /// The host refused. Each refusal in a row doubles the time it is left alone: `first` seconds,
    /// then twice that, up to six hours, and never less than the host asked for (`least`). A
    /// `first` of 0 lets one refusal pass, and starts at a minute with the second. Returns the time.
    pub fn refused(&self, host: &str, first: i64, least: i64, shut: bool) -> i64 {
        let t = now();
        let db = self.db();
        // Answers to requests that were already on their way count as one refusal, and a day of
        // quiet wipes the slate.
        let n: i64 = db
            .query_row(
                "INSERT INTO hosts(host,next_ms,strikes) VALUES(?1,0,1) ON CONFLICT(host) DO UPDATE SET
                 strikes=CASE WHEN hold>?2 THEN MAX(strikes,1) WHEN hold>0 AND hold<?2-86400 THEN 1 ELSE strikes+1 END RETURNING strikes",
                params![host, t],
                |r| r.get(0),
            )
            .unwrap_or(1);
        let (base, n) = if first > 0 { (first, n) } else { (60, n - 1) };
        let secs = if n < 1 { 0 } else { (base << (n - 1).min(12)).min(21600) }.max(least);
        if secs > 0 {
            let _ = db.execute("UPDATE hosts SET hold=MAX(hold,?2), shut=?3 WHERE host=?1", params![host, t + secs, shut]);
        }
        secs
    }
    /// The host answered, so its refusals no longer count.
    pub fn answered(&self, host: &str) {
        let _ = self.db().execute("UPDATE hosts SET strikes=0 WHERE host=? AND strikes>0", [host]);
    }
    /// How long the host is still to be left alone, and whether it shut this address out.
    pub fn held(&self, host: &str) -> Option<(i64, bool)> {
        let (until, shut): (i64, bool) = self.db().query_row("SELECT hold,shut FROM hosts WHERE host=?", [host], |r| Ok((r.get(0)?, r.get(1)?))).optional().ok()??;
        (until > now()).then(|| (until - now(), shut))
    }

    /// Take the only place at a host, for at most `ms`. False when another request, of this or any
    /// other Colchis on this machine, is still waiting for its answer there.
    pub fn enter(&self, host: &str, ms: i64) -> bool {
        let t = now_ms();
        let took = self.db().execute("INSERT INTO hosts(host,next_ms,busy) VALUES(?1,0,?2) ON CONFLICT(host) DO UPDATE SET busy=?2 WHERE busy<=?3", params![host, t + ms, t]);
        took.unwrap_or(1) > 0
    }
    /// Leave it, with a pause before the next one.
    pub fn leave(&self, host: &str, gap_ms: i64) {
        let _ = self.db().execute("UPDATE hosts SET busy=0, next_ms=MAX(next_ms,?2) WHERE host=?1", params![host, now_ms() + gap_ms]);
    }

    /// Full-text search over everything read before. `query` must already be FTS5 syntax.
    pub fn search(&self, query: &str, limit: usize) -> Vec<(String, String, String, Option<String>, i64)> {
        let db = self.db();
        let Ok(mut st) = db.prepare_cached(
            "SELECT p.url,p.title,snippet(fts,1,'','',' … ',48),p.published,p.fetched
             FROM fts JOIN pages p ON p.id=fts.rowid WHERE fts MATCH ? ORDER BY bm25(fts,6.0,1.0) LIMIT ?",
        ) else {
            return vec![];
        };
        st.query_map(params![query, limit as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// Drop expired answers, then the least recently used pages, until the file fits its budget.
    pub fn trim(&self) {
        let db = self.db();
        let _ = db.execute("DELETE FROM raw WHERE expires<?", [now()]);
        let size = |db: &Connection| -> i64 {
            db.query_row(
                "SELECT (SELECT page_count FROM pragma_page_count)*(SELECT page_size FROM pragma_page_size)
                  -(SELECT freelist_count FROM pragma_freelist_count)*(SELECT page_size FROM pragma_page_size)",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0)
        };
        for _ in 0..40 {
            if size(&db) <= self.max_bytes {
                break;
            }
            let _ = db.execute("DELETE FROM raw WHERE key IN (SELECT key FROM raw ORDER BY fetched LIMIT 200)", []);
            let _ = db.execute("DELETE FROM pages WHERE id IN (SELECT id FROM pages ORDER BY used LIMIT 100)", []);
        }
    }
    pub fn clear(&self) {
        let _ = self.db().execute_batch("DELETE FROM pages; DELETE FROM raw; VACUUM;");
    }
    pub fn stats(&self) -> (i64, i64, i64) {
        let db = self.db();
        let one = |q: &str| db.query_row(q, [], |r| r.get::<_, i64>(0)).unwrap_or(0);
        (one("SELECT count(*) FROM pages"), one("SELECT count(*) FROM raw"), one("SELECT (SELECT page_count FROM pragma_page_count)*(SELECT page_size FROM pragma_page_size)"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pages_index_and_replace() {
        let s = Store::memory();
        let mut p = Page { url: "u".into(), title: "Dragons".into(), text: "guard the fleece".into(), ..Default::default() };
        s.put_page(&p);
        assert_eq!(s.search("fleece", 5).len(), 1);
        p.text = "sleep".into();
        s.put_page(&p);
        assert!(s.search("fleece", 5).is_empty());
        assert_eq!(s.page("u").unwrap().text, "sleep");
    }
    #[test]
    fn slots_queue_up() {
        let s = Store::memory();
        assert_eq!(s.slot("h", 1000, 1), 0);
        assert!(s.slot("h", 1000, 1) > 900);
        // Four at once, then one per gap.
        assert_eq!([0; 4], [(); 4].map(|_| s.slot("w", 1000, 4)));
        assert!(s.slot("w", 1000, 4) > 900);
        assert_eq!(s.refused("h", 30, 50, false), 50);
        assert!(s.held("h").unwrap().0 > 40 && s.held("x").is_none());
    }
    #[test]
    fn a_host_that_refuses_is_left_alone_for_longer_each_time() {
        let s = Store::memory();
        let past = |s: &Store| s.db().execute("UPDATE hosts SET hold=?", [now() - 1]).unwrap();
        for want in [30, 60, 120] {
            assert_eq!(s.refused("h", 30, 0, false), want);
            // Late answers to the same burst change nothing.
            assert_eq!(s.refused("h", 30, 0, false), want);
            past(&s);
        }
        s.answered("h");
        assert_eq!(s.refused("h", 30, 0, false), 30);
        // One forbidden page says little; a second in a row does.
        assert_eq!([s.refused("p", 0, 0, true), s.refused("p", 0, 0, true)], [0, 60]);
        assert_eq!(s.held("p").map(|h| h.1), Some(true));
        assert!(s.enter("e", 5000) && !s.enter("e", 5000) && s.enter("f", 5000));
        s.leave("e", 0);
        assert!(s.enter("e", -1) && s.enter("e", 5000));
    }
    #[test]
    fn trim_respects_budget() {
        let s = Store::init(Connection::open_in_memory().unwrap(), 1).unwrap();
        for i in 0..60 {
            let text = format!("{i} ").repeat(20_000);
            s.put_page(&Page { url: i.to_string(), text, fetched: 1, ..Default::default() });
        }
        s.trim();
        assert!(s.stats().0 < 60);
    }
}
