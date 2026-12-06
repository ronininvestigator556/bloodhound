//! Storage: one SQLite file holding every Article and Story.
//!
//! Stories are never deleted. Sources are not stored here; they live in the
//! Source list, and Articles refer to them by id.

use crate::feed::FetchedArticle;
use crate::wire::Marking;
use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;
use std::path::Path;

const SCHEMA_VERSION: i64 = 5;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS story (
    id                  INTEGER PRIMARY KEY,
    first_article_at    INTEGER NOT NULL DEFAULT 0,
    last_article_at     INTEGER NOT NULL DEFAULT 0,
    -- The Article whose headline names the Story in lists.
    headline_article_id INTEGER,
    -- Set when the Story turned out to be part of another and its Articles
    -- moved there. The row is kept so the old id still leads somewhere.
    merged_into         INTEGER REFERENCES story(id),
    -- When the user saved the Story; NULL if it is not on the saved list.
    saved_at            INTEGER,
    -- When the user last opened the Story; NULL if never. A Story with an
    -- Article fetched after this is unread again.
    read_at             INTEGER
);

-- The Beats each Story is filed under. A Story with none is hidden.
CREATE TABLE IF NOT EXISTS story_beat (
    story_id INTEGER NOT NULL REFERENCES story(id),
    beat_id  TEXT NOT NULL,
    PRIMARY KEY (story_id, beat_id)
) WITHOUT ROWID;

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

-- What a Briefing writer noted from an Article, kept so the Article is read
-- once. The Article's full text is never kept (docs/adr/0003).
CREATE TABLE IF NOT EXISTS article_notes (
    article_id INTEGER PRIMARY KEY REFERENCES article(id),
    writer     TEXT NOT NULL,
    -- 'full' or 'summary': how much of the Article the writer saw.
    seen       TEXT NOT NULL,
    notes      TEXT NOT NULL,
    read_at    INTEGER NOT NULL
);

-- The latest Briefing of each Story, as JSON (see briefing::Briefing).
CREATE TABLE IF NOT EXISTS briefing (
    story_id   INTEGER PRIMARY KEY REFERENCES story(id),
    written_at INTEGER NOT NULL,
    body       TEXT NOT NULL
);

-- What the owner has chosen in Settings. Never a secret: the paid writer's
-- API key is kept in the operating system's keychain (see secrets.rs).
-- Articles from local Sources. They are kept apart from `article`: a local
-- Source has no Perspective and its Articles join no Story.
CREATE TABLE IF NOT EXISTS local_article (
    id INTEGER PRIMARY KEY,
    source_id TEXT NOT NULL,
    url TEXT NOT NULL UNIQUE,
    headline TEXT NOT NULL,
    summary TEXT NOT NULL,
    published_at INTEGER NOT NULL,
    fetched_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS local_article_by_time ON local_article(published_at);
CREATE INDEX IF NOT EXISTS local_article_by_source_headline ON local_article(source_id, headline);

CREATE TABLE IF NOT EXISTS setting (
    name  TEXT PRIMARY KEY,
    value TEXT NOT NULL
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
    pub fetched_at: i64,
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

/// An Article from a local Source.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredLocalArticle {
    pub source_id: String,
    pub url: String,
    pub headline: String,
    pub summary: String,
    pub published_at: i64,
}

/// Notes a Briefing writer took from one Article, as it stored them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredNotes {
    pub article_id: i64,
    pub writer: String,
    pub seen: String,
    pub notes: String,
}

#[derive(Debug, Clone)]
pub struct StoredStory {
    pub id: i64,
    pub last_article_at: i64,
    pub headline_article_id: Option<i64>,
    pub saved_at: Option<i64>,
    pub read_at: Option<i64>,
}

/// The latest attempt at one feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedFetch {
    pub source_id: String,
    pub feed_url: String,
    pub fetched_at: i64,
    pub error: Option<String>,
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
    "id, source_id, url, headline, summary, byline, published_at, wire_id, copy_of, story_id, embedding, fetched_at";

const STORY_COLUMNS: &str = "id, last_article_at, headline_article_id, saved_at, read_at";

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
        // `SCHEMA` is the current schema and makes a new database in one go.
        // A database from an older version gets the changes since, in order.
        if version == 1 {
            conn.execute_batch("ALTER TABLE story ADD COLUMN saved_at INTEGER; ALTER TABLE story ADD COLUMN read_at INTEGER;")
                .context("could not bring the database up to date")?;
        }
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

    /// Stories whose latest Article is at or after `since`.
    pub fn stories_since(&self, since: i64) -> Result<Vec<StoredStory>> {
        let sql = format!("SELECT {STORY_COLUMNS} FROM story WHERE last_article_at >= ?1 AND merged_into IS NULL");
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map([since], read_story)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The Stories on the saved list, whatever their age.
    pub fn saved_stories(&self) -> Result<Vec<StoredStory>> {
        let sql = format!("SELECT {STORY_COLUMNS} FROM story WHERE saved_at IS NOT NULL AND merged_into IS NULL");
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map([], read_story)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn story(&self, id: i64) -> Result<Option<StoredStory>> {
        let sql = format!("SELECT {STORY_COLUMNS} FROM story WHERE id = ?1 AND merged_into IS NULL");
        Ok(self.conn.query_row(&sql, [id], read_story).optional()?)
    }

    /// The Articles of one Story, oldest first.
    pub fn articles_of_story(&self, story_id: i64) -> Result<Vec<StoredArticle>> {
        let sql = format!("SELECT {ARTICLE_COLUMNS} FROM article WHERE story_id = ?1 ORDER BY published_at, id");
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map([story_id], read_article)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Stories with an Article whose headline contains every one of `words`,
    /// whatever their age and whether or not they are filed under a Beat;
    /// the Story with the latest matching Article first.
    pub fn search_headlines(&self, words: &[String], limit: usize) -> Result<Vec<i64>> {
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let every_word = vec!["headline LIKE ? ESCAPE '\\'"; words.len()].join(" AND ");
        let sql = format!(
            "SELECT story_id FROM article WHERE story_id IS NOT NULL AND {every_word}
             GROUP BY story_id ORDER BY MAX(published_at) DESC LIMIT {limit}"
        );
        let patterns: Vec<String> = words
            .iter()
            .map(|word| format!("%{}%", word.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")))
            .collect();
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map(rusqlite::params_from_iter(patterns), |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Files a Story under exactly these Beats.
    pub fn set_story_beats(&self, story_id: i64, beat_ids: &[&str]) -> Result<()> {
        self.conn.execute("DELETE FROM story_beat WHERE story_id = ?1", [story_id])?;
        for beat_id in beat_ids {
            self.conn.execute("INSERT INTO story_beat (story_id, beat_id) VALUES (?1, ?2)", params![story_id, beat_id])?;
        }
        Ok(())
    }

    /// The Beats of every Story that has any, by Story id.
    pub fn story_beats(&self) -> Result<HashMap<i64, Vec<String>>> {
        let mut statement = self.conn.prepare("SELECT story_id, beat_id FROM story_beat")?;
        let rows = statement.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))?;
        let mut beats: HashMap<i64, Vec<String>> = HashMap::new();
        for row in rows {
            let (story_id, beat_id) = row?;
            beats.entry(story_id).or_default().push(beat_id);
        }
        Ok(beats)
    }

    /// Puts a Story on the saved list, or takes it off.
    pub fn set_saved(&self, story_id: i64, saved_at: Option<i64>) -> Result<()> {
        self.conn.execute("UPDATE story SET saved_at = ?2 WHERE id = ?1", params![story_id, saved_at])?;
        Ok(())
    }

    /// Records when the user last opened a Story; `None` makes it unread.
    pub fn set_read(&self, story_id: i64, read_at: Option<i64>) -> Result<()> {
        self.conn.execute("UPDATE story SET read_at = ?2 WHERE id = ?1", params![story_id, read_at])?;
        Ok(())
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
        // A saved Story stays saved under the Story it became part of.
        self.conn.execute(
            "UPDATE story SET saved_at = COALESCE(saved_at, (SELECT saved_at FROM story WHERE id = ?1)) WHERE id = ?2",
            params![absorbed, into],
        )?;
        self.conn.execute("DELETE FROM story_beat WHERE story_id = ?1", [absorbed])?;
        // Its Briefing was written from part of what is now a larger Story.
        self.conn.execute("DELETE FROM briefing WHERE story_id = ?1", [absorbed])?;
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

    /// The latest attempt at every feed.
    pub fn feed_fetches(&self) -> Result<Vec<FeedFetch>> {
        let mut statement = self.conn.prepare("SELECT source_id, feed_url, fetched_at, error FROM feed_fetch")?;
        let rows = statement.query_map([], |row| {
            Ok(FeedFetch { source_id: row.get(0)?, feed_url: row.get(1)?, fetched_at: row.get(2)?, error: row.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// How many Articles each Source has had fetched at or after `since`.
    pub fn article_counts_since(&self, since: i64) -> Result<HashMap<String, usize>> {
        let mut statement =
            self.conn.prepare("SELECT source_id, COUNT(*) FROM article WHERE fetched_at >= ?1 GROUP BY source_id")?;
        let rows = statement.query_map([since], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as usize)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Forgets all grouping so it can be redone from the stored Articles.
    /// For tuning only; the app itself never regroups.
    pub fn clear_grouping(&self) -> Result<()> {
        self.conn.execute_batch(
            "UPDATE article SET story_id = NULL; DELETE FROM story_beat; DELETE FROM briefing; DELETE FROM story;",
        )?;
        Ok(())
    }

    /// The notes Briefing writers have taken from a Story's Articles.
    pub fn notes_of_story(&self, story_id: i64) -> Result<Vec<StoredNotes>> {
        let mut statement = self.conn.prepare(
            "SELECT n.article_id, n.writer, n.seen, n.notes FROM article_notes n
             JOIN article a ON a.id = n.article_id WHERE a.story_id = ?1",
        )?;
        let rows = statement.query_map([story_id], |row| {
            Ok(StoredNotes { article_id: row.get(0)?, writer: row.get(1)?, seen: row.get(2)?, notes: row.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Keeps a writer's notes on an Article, in place of any taken before.
    pub fn save_notes(&self, notes: &StoredNotes, read_at: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO article_notes (article_id, writer, seen, notes, read_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(article_id) DO UPDATE SET writer = ?2, seen = ?3, notes = ?4, read_at = ?5",
            params![notes.article_id, notes.writer, notes.seen, notes.notes, read_at],
        )?;
        Ok(())
    }

    /// Stores a local Source's Article unless it is already here: same link,
    /// or the same headline from the same Source. Says whether it was new.
    pub fn add_local_article(&self, article: &FetchedArticle, fetched_at: i64) -> Result<bool> {
        let added = self.conn.execute(
            "INSERT INTO local_article (source_id, url, headline, summary, published_at, fetched_at)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6
             WHERE NOT EXISTS (SELECT 1 FROM local_article WHERE url = ?2)
               AND NOT EXISTS (SELECT 1 FROM local_article WHERE source_id = ?1 AND headline = ?3)",
            params![article.source_id, article.url, article.headline, article.summary, article.published_at, fetched_at],
        )?;
        Ok(added > 0)
    }

    /// Local Sources' Articles published at or after `since`, newest first.
    pub fn local_articles_since(&self, since: i64) -> Result<Vec<StoredLocalArticle>> {
        let mut statement = self.conn.prepare(
            "SELECT source_id, url, headline, summary, published_at FROM local_article
             WHERE published_at >= ?1 ORDER BY published_at DESC, id DESC",
        )?;
        let rows = statement.query_map([since], |row| {
            Ok(StoredLocalArticle {
                source_id: row.get(0)?,
                url: row.get(1)?,
                headline: row.get(2)?,
                summary: row.get(3)?,
                published_at: row.get(4)?,
            })
        })?;
        rows.collect::<rusqlite::Result<_>>().map_err(Into::into)
    }

    /// Drops local Sources' Articles published before `before`.
    pub fn forget_local_articles(&self, before: i64) -> Result<()> {
        self.conn.execute("DELETE FROM local_article WHERE published_at < ?1", [before])?;
        Ok(())
    }

    /// What Settings holds under a name, if anything was ever chosen.
    pub fn setting(&self, name: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT value FROM setting WHERE name = ?1", [name], |row| row.get(0)).optional()?)
    }

    pub fn set_setting(&self, name: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO setting (name, value) VALUES (?1, ?2) ON CONFLICT(name) DO UPDATE SET value = ?2",
            params![name, value],
        )?;
        Ok(())
    }

    /// A Story's Briefing, as the JSON it was saved as.
    pub fn briefing(&self, story_id: i64) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT body FROM briefing WHERE story_id = ?1", [story_id], |row| row.get(0)).optional()?)
    }

    /// Keeps a Story's Briefing, in place of any written before.
    pub fn save_briefing(&self, story_id: i64, written_at: i64, body: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO briefing (story_id, written_at, body) VALUES (?1, ?2, ?3)
             ON CONFLICT(story_id) DO UPDATE SET written_at = ?2, body = ?3",
            params![story_id, written_at, body],
        )?;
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
        fetched_at: row.get(11)?,
    })
}

fn read_story(row: &rusqlite::Row) -> rusqlite::Result<StoredStory> {
    Ok(StoredStory {
        id: row.get(0)?,
        last_article_at: row.get(1)?,
        headline_article_id: row.get(2)?,
        saved_at: row.get(3)?,
        read_at: row.get(4)?,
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

    /// Stores an Article and puts it in a new Story.
    fn story_with(store: &Store, url: &str, headline: &str) -> i64 {
        let article = store.add_article(&fetched(url, headline), 2000).unwrap().unwrap();
        let story = store.create_story().unwrap();
        store.put_in_story(article, story).unwrap();
        store.refresh_story(story, Some(article)).unwrap();
        story
    }

    #[test]
    fn search_finds_stories_by_every_word_in_a_headline() {
        let store = Store::in_memory().unwrap();
        let talks = story_with(&store, "https://example.com/a", "Talks resume in Geneva");
        let _oil = story_with(&store, "https://example.com/b", "Oil talks stall");
        let words = |text: &str| text.split(' ').map(str::to_string).collect::<Vec<_>>();
        assert_eq!(store.search_headlines(&words("geneva talks"), 10).unwrap(), [talks]);
        assert_eq!(store.search_headlines(&words("talks"), 10).unwrap().len(), 2);
        assert!(store.search_headlines(&words("100%"), 10).unwrap().is_empty());
        assert!(store.search_headlines(&[], 10).unwrap().is_empty());
    }

    #[test]
    fn a_story_is_filed_saved_and_read() {
        let store = Store::in_memory().unwrap();
        let story = story_with(&store, "https://example.com/a", "Talks resume in Geneva");
        store.set_story_beats(story, &["geopolitics", "energy"]).unwrap();
        store.set_story_beats(story, &["geopolitics"]).unwrap();
        assert_eq!(store.story_beats().unwrap()[&story], ["geopolitics"]);

        assert!(store.saved_stories().unwrap().is_empty());
        store.set_saved(story, Some(5000)).unwrap();
        store.set_read(story, Some(6000)).unwrap();
        let saved = store.saved_stories().unwrap();
        assert_eq!((saved[0].id, saved[0].saved_at, saved[0].read_at), (story, Some(5000), Some(6000)));
        store.set_saved(story, None).unwrap();
        assert!(store.saved_stories().unwrap().is_empty());
    }

    #[test]
    fn a_saved_story_stays_saved_when_it_becomes_part_of_another() {
        let store = Store::in_memory().unwrap();
        let small = story_with(&store, "https://example.com/a", "Talks resume in Geneva");
        let large = story_with(&store, "https://example.com/b", "Geneva talks resume");
        store.set_saved(small, Some(5000)).unwrap();
        store.merge_stories(small, large).unwrap();
        assert_eq!(store.saved_stories().unwrap().iter().map(|story| story.id).collect::<Vec<_>>(), [large]);
        assert_eq!(store.articles_of_story(large).unwrap().len(), 2);
    }

    #[test]
    fn a_briefing_is_kept_and_replaced_by_a_rewrite() {
        let store = Store::in_memory().unwrap();
        let story = story_with(&store, "https://example.com/a", "Talks resume in Geneva");
        assert_eq!(store.briefing(story).unwrap(), None);
        store.save_briefing(story, 5000, "first").unwrap();
        store.save_briefing(story, 6000, "second").unwrap();
        assert_eq!(store.briefing(story).unwrap().as_deref(), Some("second"));
    }

    #[test]
    fn a_briefing_does_not_outlive_its_story_becoming_part_of_another() {
        let store = Store::in_memory().unwrap();
        let small = story_with(&store, "https://example.com/a", "Talks resume in Geneva");
        let large = story_with(&store, "https://example.com/b", "Geneva talks resume");
        store.save_briefing(small, 5000, "of the small Story").unwrap();
        store.save_briefing(large, 5000, "of the large Story").unwrap();
        store.merge_stories(small, large).unwrap();
        assert_eq!(store.briefing(small).unwrap(), None);
        assert_eq!(store.briefing(large).unwrap().as_deref(), Some("of the large Story"));
    }

    #[test]
    fn notes_on_an_article_are_kept_once_and_found_by_story() {
        let store = Store::in_memory().unwrap();
        let story = story_with(&store, "https://example.com/a", "Talks resume in Geneva");
        let article = store.articles_of_story(story).unwrap()[0].id;
        let notes = |seen: &str, notes: &str| StoredNotes {
            article_id: article,
            writer: "a writer".into(),
            seen: seen.into(),
            notes: notes.into(),
        };
        store.save_notes(&notes("summary", "thin"), 5000).unwrap();
        store.save_notes(&notes("full", "thorough"), 6000).unwrap();
        assert_eq!(store.notes_of_story(story).unwrap(), [notes("full", "thorough")]);
    }

    #[test]
    fn a_database_from_stage_one_is_brought_up_to_date() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE story (id INTEGER PRIMARY KEY, first_article_at INTEGER NOT NULL DEFAULT 0,
                last_article_at INTEGER NOT NULL DEFAULT 0, headline_article_id INTEGER, merged_into INTEGER);
             INSERT INTO story (id, last_article_at) VALUES (7, 1000);
             PRAGMA user_version = 1;",
        )
        .unwrap();
        let store = Store::prepare(conn).unwrap();
        store.set_saved(7, Some(5000)).unwrap();
        assert_eq!(store.saved_stories().unwrap()[0].id, 7);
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
