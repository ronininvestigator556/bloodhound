//! Storage: one SQLite file holding every Article and Story.
//!
//! Stories are never deleted. Sources are not stored here; they live in the
//! Source list, and Articles refer to them by id.

use crate::feed::FetchedArticle;
use crate::wire::Marking;
use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;

const SCHEMA_VERSION: i64 = 1;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS story (
    id                  INTEGER PRIMARY KEY,
    first_article_at    INTEGER NOT NULL DEFAULT 0,
    last_article_at     INTEGER NOT NULL DEFAULT 0,
    -- The Article whose headline names the Story in lists.
    headline_article_id INTEGER,
    -- Set when the Story turned out to be part of another and its Articles
    -- moved there. The row is kept so the old id still leads somewhere.
    merged_into         INTEGER REFERENCES story(id)
);

CREATE TABLE IF NOT EXISTS article (
    id           INTEGER PRIMARY KEY,
    source_id    TEXT NOT NULL,
    url          TEXT NOT NULL UNIQUE,
    headline     TEXT NOT NULL,
    summary      TEXT NOT NULL,
    byline       TEXT,
    published_at INTEGER NOT NULL,
    fetched_at   INTEGER NOT NULL,
    -- Set when the Article is Wire copy: the Wire it counts for.
    wire_id      TEXT,
    -- Set when another Article stands as the Wire's own for this piece.
    copy_of      INTEGER REFERENCES article(id),
    story_id     INTEGER REFERENCES story(id),
    -- The grouping model's vector for this Article, as little-endian f32s.
    embedding    BLOB
);
CREATE INDEX IF NOT EXISTS article_by_story ON article(story_id);
CREATE INDEX IF NOT EXISTS article_by_time ON article(published_at);
CREATE INDEX IF NOT EXISTS article_by_source_headline ON article(source_id, headline);

-- The latest attempt at each feed, so a failing Source can be reported.
CREATE TABLE IF NOT EXISTS feed_fetch (
    feed_url   TEXT PRIMARY KEY,
    source_id  TEXT NOT NULL,
    fetched_at INTEGER NOT NULL,
    error      TEXT
);
";

#[derive(Debug, Clone)]
pub struct StoredArticle {
    pub id: i64,
    pub source_id: String,
    pub url: String,
    pub headline: String,
    pub summary: String,
    pub byline: Option<String>,
    pub published_at: i64,
    pub wire_id: Option<String>,
    pub copy_of: Option<i64>,
    pub story_id: Option<i64>,
    pub embedding: Option<Vec<f32>>,
}

impl StoredArticle {
    /// The Source this Article counts for: the Wire, if it is Wire copy.
    pub fn counted_source(&self) -> &str {
        self.wire_id.as_deref().unwrap_or(&self.source_id)
    }
}

#[derive(Debug, Clone)]
pub struct StoredStory {
    pub id: i64,
    pub last_article_at: i64,
    pub headline_article_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedFailure {
    pub source_id: String,
    pub feed_url: String,
    pub error: String,
}

pub struct Store {
    conn: Connection,
}

const ARTICLE_COLUMNS: &str =
    "id, source_id, url, headline, summary, byline, published_at, wire_id, copy_of, story_id, embedding";

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path).with_context(|| format!("could not open {}", path.display()))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::prepare(conn)
    }

    pub fn in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(conn: Connection) -> Result<Self> {
        let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version > SCHEMA_VERSION {
            anyhow::bail!("the database was written by a newer Bloodhound (schema {version})");
        }
        // Version 1 is the first schema. A later change adds its statements
        // here, run only when `version` is older than the change.
        conn.execute_batch(SCHEMA).context("could not set up the database")?;
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        Ok(Self { conn })
    }

    /// Runs `work` so that either all of its changes are kept or none are.
    pub fn atomically<T>(&mut self, work: impl FnOnce(&Store) -> Result<T>) -> Result<T> {
        self.conn.execute_batch("BEGIN")?;
        match work(self) {
            Ok(value) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(value)
            }
            Err(error) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(error)
            }
        }
    }

    /// Stores an Article unless it is already here: same link, or the same
    /// headline from the same Source in the last few days (some feeds change
    /// an item's link between fetches). Returns the new Article's id.
    pub fn add_article(&self, article: &FetchedArticle, fetched_at: i64) -> Result<Option<i64>> {
        let seen: bool = self.conn.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM article WHERE url = ?1
                UNION ALL
                SELECT 1 FROM article WHERE source_id = ?2 AND headline = ?3 AND published_at > ?4)",
            params![article.url, article.source_id, article.headline, article.published_at - 3 * 24 * 3600],
            |row| row.get(0),
        )?;
        if seen {
            return Ok(None);
        }
        self.conn.execute(
            "INSERT INTO article (source_id, url, headline, summary, byline, published_at, fetched_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                article.source_id,
                article.url,
                article.headline,
                article.summary,
                article.byline,
                article.published_at,
                fetched_at
            ],
        )?;
        Ok(Some(self.conn.last_insert_rowid()))
    }

    pub fn article(&self, id: i64) -> Result<Option<StoredArticle>> {
        let sql = format!("SELECT {ARTICLE_COLUMNS} FROM article WHERE id = ?1");
        Ok(self.conn.query_row(&sql, [id], read_article).optional()?)
    }

    /// Articles published at or after `since`, oldest first.
    pub fn articles_since(&self, since: i64) -> Result<Vec<StoredArticle>> {
        let sql = format!("SELECT {ARTICLE_COLUMNS} FROM article WHERE published_at >= ?1 ORDER BY published_at, id");
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map([since], read_article)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Articles not yet placed in a Story, oldest first.
    pub fn ungrouped_articles(&self) -> Result<Vec<StoredArticle>> {
        let sql = format!("SELECT {ARTICLE_COLUMNS} FROM article WHERE story_id IS NULL ORDER BY published_at, id");
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map([], read_article)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every Article of every Story whose latest Article is at or after
    /// `since`, oldest first.
    pub fn articles_of_stories_since(&self, since: i64) -> Result<Vec<StoredArticle>> {
        let sql = format!(
            "SELECT {ARTICLE_COLUMNS} FROM article
             WHERE story_id IN (SELECT id FROM story WHERE last_article_at >= ?1)
             ORDER BY published_at, id"
        );
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map([since], read_article)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn stories_since(&self, since: i64) -> Result<Vec<StoredStory>> {
        let mut statement = self
            .conn
            .prepare(
            "SELECT id, last_article_at, headline_article_id FROM story
             WHERE last_article_at >= ?1 AND merged_into IS NULL",
        )?;
        let rows = statement.query_map([since], |row| {
            Ok(StoredStory { id: row.get(0)?, last_article_at: row.get(1)?, headline_article_id: row.get(2)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn record_marking(&self, marking: &Marking) -> Result<()> {
        self.conn.execute(
            "UPDATE article SET wire_id = ?2, copy_of = ?3 WHERE id = ?1",
            params![marking.article_id, marking.wire_id, marking.copy_of],
        )?;
        Ok(())
    }

    pub fn set_embedding(&self, article_id: i64, vector: &[f32]) -> Result<()> {
        let bytes: Vec<u8> = vector.iter().flat_map(|value| value.to_le_bytes()).collect();
        self.conn.execute("UPDATE article SET embedding = ?2 WHERE id = ?1", params![article_id, bytes])?;
        Ok(())
    }

    pub fn create_story(&self) -> Result<i64> {
        self.conn.execute("INSERT INTO story DEFAULT VALUES", [])?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn put_in_story(&self, article_id: i64, story_id: i64) -> Result<()> {
        self.conn.execute("UPDATE article SET story_id = ?2 WHERE id = ?1", params![article_id, story_id])?;
        Ok(())
    }

    /// Moves every Article of `absorbed` into `into` and leaves `absorbed`
    /// pointing there.
    pub fn merge_stories(&self, absorbed: i64, into: i64) -> Result<()> {
        self.conn.execute("UPDATE article SET story_id = ?2 WHERE story_id = ?1", params![absorbed, into])?;
        self.conn.execute("UPDATE story SET merged_into = ?2 WHERE id = ?1", params![absorbed, into])?;
        // Stories merged into `absorbed` earlier now lead to `into` as well.
        self.conn.execute("UPDATE story SET merged_into = ?2 WHERE merged_into = ?1", params![absorbed, into])?;
        Ok(())
    }

    /// Brings a Story's dates up to date with its Articles and sets the
    /// Article whose headline names it.
    pub fn refresh_story(&self, story_id: i64, headline_article_id: Option<i64>) -> Result<()> {
        self.conn.execute(
            "UPDATE story SET
                first_article_at = (SELECT MIN(published_at) FROM article WHERE story_id = ?1),
                last_article_at  = (SELECT MAX(published_at) FROM article WHERE story_id = ?1),
                headline_article_id = ?2
             WHERE id = ?1",
            params![story_id, headline_article_id],
        )?;
        Ok(())
    }

    pub fn record_fetch(&self, source_id: &str, feed_url: &str, fetched_at: i64, error: Option<&str>) -> Result<()> {
        self.conn.execute(
            "INSERT INTO feed_fetch (feed_url, source_id, fetched_at, error) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(feed_url) DO UPDATE SET source_id = ?2, fetched_at = ?3, error = ?4",
            params![feed_url, source_id, fetched_at, error],
        )?;
        Ok(())
    }

    /// When feeds were last fetched, if ever.
    pub fn last_fetched_at(&self) -> Result<Option<i64>> {
        Ok(self.conn.query_row("SELECT MAX(fetched_at) FROM feed_fetch", [], |row| row.get(0))?)
    }

    /// Feeds whose latest fetch failed.
    pub fn failing_feeds(&self) -> Result<Vec<FeedFailure>> {
        let mut statement = self
            .conn
            .prepare("SELECT source_id, feed_url, error FROM feed_fetch WHERE error IS NOT NULL ORDER BY source_id")?;
        let rows = statement.query_map([], |row| {
            Ok(FeedFailure { source_id: row.get(0)?, feed_url: row.get(1)?, error: row.get(2)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Forgets all grouping so it can be redone from the stored Articles.
    /// For tuning only; the app itself never regroups.
    pub fn clear_grouping(&self) -> Result<()> {
        self.conn.execute_batch("UPDATE article SET story_id = NULL; DELETE FROM story;")?;
        Ok(())
    }
}

fn read_article(row: &rusqlite::Row) -> rusqlite::Result<StoredArticle> {
    let embedding: Option<Vec<u8>> = row.get(10)?;
    Ok(StoredArticle {
        id: row.get(0)?,
        source_id: row.get(1)?,
        url: row.get(2)?,
        headline: row.get(3)?,
        summary: row.get(4)?,
        byline: row.get(5)?,
        published_at: row.get(6)?,
        wire_id: row.get(7)?,
        copy_of: row.get(8)?,
        story_id: row.get(9)?,
        embedding: embedding.map(|bytes| {
            bytes.as_chunks::<4>().0.iter().map(|chunk| f32::from_le_bytes(*chunk)).collect()
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fetched(url: &str, headline: &str) -> FetchedArticle {
        FetchedArticle {
            source_id: "bbc".into(),
            url: url.into(),
            headline: headline.into(),
            summary: "A summary.".into(),
            byline: None,
            published_at: 1000,
        }
    }

    #[test]
    fn an_article_is_stored_once_however_often_it_is_fetched() {
        let store = Store::in_memory().unwrap();
        let article = fetched("https://example.com/a", "Talks resume in Geneva");
        assert!(store.add_article(&article, 2000).unwrap().is_some());
        assert!(store.add_article(&article, 3000).unwrap().is_none());
        assert_eq!(store.articles_since(0).unwrap().len(), 1);
    }

    #[test]
    fn the_same_headline_from_the_same_source_under_a_new_link_is_not_stored_twice() {
        let store = Store::in_memory().unwrap();
        assert!(store.add_article(&fetched("https://example.com/a", "Talks resume"), 2000).unwrap().is_some());
        assert!(store.add_article(&fetched("https://example.com/b", "Talks resume"), 2000).unwrap().is_none());
    }

    #[test]
    fn an_embedding_survives_being_stored() {
        let store = Store::in_memory().unwrap();
        let id = store.add_article(&fetched("https://example.com/a", "Talks resume"), 2000).unwrap().unwrap();
        store.set_embedding(id, &[0.25, -1.5, 3.0]).unwrap();
        assert_eq!(store.article(id).unwrap().unwrap().embedding, Some(vec![0.25, -1.5, 3.0]));
    }

    #[test]
    fn wire_copy_counts_for_the_wire() {
        let store = Store::in_memory().unwrap();
        let id = store.add_article(&fetched("https://example.com/a", "Talks resume"), 2000).unwrap().unwrap();
        assert_eq!(store.article(id).unwrap().unwrap().counted_source(), "bbc");
        store.record_marking(&Marking { article_id: id, wire_id: "reuters".into(), copy_of: None }).unwrap();
        assert_eq!(store.article(id).unwrap().unwrap().counted_source(), "reuters");
    }

    #[test]
    fn a_feed_that_recovers_is_no_longer_reported_as_failing() {
        let store = Store::in_memory().unwrap();
        store.record_fetch("bbc", "https://example.com/feed", 1000, Some("the site answered 503")).unwrap();
        assert_eq!(store.failing_feeds().unwrap().len(), 1);
        store.record_fetch("bbc", "https://example.com/feed", 2000, None).unwrap();
        assert!(store.failing_feeds().unwrap().is_empty());
        assert_eq!(store.last_fetched_at().unwrap(), Some(2000));
    }

    #[test]
    fn a_failed_piece_of_work_leaves_nothing_behind() {
        let mut store = Store::in_memory().unwrap();
        let outcome: Result<()> = store.atomically(|store| {
            store.add_article(&fetched("https://example.com/a", "Talks resume"), 2000)?;
            anyhow::bail!("something went wrong")
        });
        assert!(outcome.is_err());
        assert!(store.articles_since(0).unwrap().is_empty());
    }
}
