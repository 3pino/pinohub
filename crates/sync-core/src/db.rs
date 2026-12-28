//! The device's state of one sync folder (SQLite, outside the folder). Losing it is safe: without
//! a record of what both sides had in common, the next cycle keeps everything of both.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::Path;

use pinohub_sync_protocol::{Cursor, Entry};
use rusqlite::{params, Connection, ErrorCode, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::fsutil::{self, Stat};

/// What a path was the last time this device and the server agreed on it. A record is only written
/// when both are known to be the same; removing one never leads to a deletion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct BaseEntry {
    pub dir: bool,
    #[serde(default)]
    pub hash: String,
    #[serde(default)]
    pub executable: bool,
    /// The server's version.
    pub version: String,
    /// When they agreed (this device's clock).
    pub synced_ms: i64,
}

/// The hash of a file as it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cached {
    pub stat: Stat,
    pub hash: String,
    /// Changed so shortly before it was read that a further change may leave the same stat.
    pub racy: bool,
}

/// A content sent to the server whose result is not recorded yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Intent {
    pub path: String,
    pub hash: String,
    /// The server's version of the path when it was sent, if it had one. Only what came after
    /// it can be what was sent.
    pub seen: Option<String>,
}

#[derive(Debug)]
pub(crate) struct DbError(pub String);

impl From<rusqlite::Error> for DbError {
    fn from(e: rusqlite::Error) -> Self {
        DbError(e.to_string())
    }
}

type Result<T> = std::result::Result<T, DbError>;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS base (path TEXT PRIMARY KEY, entry TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS remote (path TEXT PRIMARY KEY, entry TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS cache (path TEXT PRIMARY KEY, size INTEGER NOT NULL, mtime_ns INTEGER NOT NULL,
    ctime_ns INTEGER NOT NULL, file_id INTEGER NOT NULL, hash TEXT NOT NULL, racy INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS intent (path TEXT PRIMARY KEY, hash TEXT NOT NULL, seen TEXT);
CREATE TABLE IF NOT EXISTS kept (path TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS undo (path TEXT PRIMARY KEY, entry TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS excluded (path TEXT PRIMARY KEY, entry TEXT NOT NULL);
";

/// Everything which says what was in common with the server, and what was decided on that ground.
const FORGET: &str = "
    DELETE FROM base; DELETE FROM remote; DELETE FROM intent; DELETE FROM kept; DELETE FROM undo;
    DELETE FROM excluded;
    DELETE FROM meta WHERE key IN
        ('cursor', 'head', 'pending', 'approved', 'joined', 'rolled_back', 'applied');
";

pub(crate) struct Db {
    conn: Connection,
}

fn broken(e: &rusqlite::Error) -> bool {
    matches!(
        e,
        rusqlite::Error::SqliteFailure(f, _)
            if matches!(f.code, ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
    )
}

fn connect(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(std::time::Duration::from_secs(10))?;
    conn.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))?;
    conn.execute_batch("PRAGMA synchronous=FULL;")?;
    let check: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
    if check != "ok" {
        return Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
            Some(check),
        ));
    }
    conn.execute_batch(SCHEMA)?;
    Ok(conn)
}

fn from_json<T: serde::de::DeserializeOwned>(text: &str) -> Result<T> {
    serde_json::from_str(text).map_err(|e| DbError(e.to_string()))
}

fn to_json<T: Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|e| DbError(e.to_string()))
}

impl Db {
    /// Opens the state of a sync folder. A damaged database, or one of another folder, is started
    /// again from nothing.
    pub fn open(path: &Path, folder_id: &str) -> Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| DbError(e.to_string()))?;
        }
        let conn = match connect(path) {
            Ok(conn) => conn,
            Err(e) if broken(&e) => {
                let aside = |suffix: &str| {
                    let mut name = path.as_os_str().to_owned();
                    name.push(suffix);
                    std::path::PathBuf::from(name)
                };
                fs::rename(path, aside(&format!(".broken-{}", fsutil::now_ms())))
                    .map_err(|e| DbError(e.to_string()))?;
                let _ = fs::remove_file(aside("-wal"));
                let _ = fs::remove_file(aside("-shm"));
                connect(path)?
            }
            Err(e) => return Err(e.into()),
        };
        let db = Self { conn };
        if db.meta("folder_id")?.is_some_and(|id| id != folder_id) {
            db.reset_sync_state()?;
        }
        db.set_meta("folder_id", folder_id)?;
        // What an earlier version read may be of a file which it has replaced since (see
        // `Engine::receive`): every file is read again, once.
        if db.meta("cache")?.as_deref() != Some("2") {
            db.batch(|db| {
                db.conn.execute("DELETE FROM cache", [])?;
                db.set_meta("cache", "2")
            })?;
        }
        Ok(db)
    }

    /// Runs `work` as one transaction.
    pub fn batch<T>(&self, work: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        let tx = self.conn.unchecked_transaction()?;
        let value = work(self)?;
        tx.commit()?;
        Ok(value)
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
            [key, value],
        )?;
        Ok(())
    }

    pub fn remove_meta(&self, key: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM meta WHERE key = ?1", [key])?;
        Ok(())
    }

    pub fn meta_json<T: serde::de::DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        self.meta(key)?.map(|text| from_json(&text)).transpose()
    }

    pub fn set_meta_json<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        self.set_meta(key, &to_json(value)?)
    }

    fn entries<T: serde::de::DeserializeOwned>(&self, table: &str) -> Result<BTreeMap<String, T>> {
        let mut statement = self
            .conn
            .prepare(&format!("SELECT path, entry FROM {table}"))?;
        let rows =
            statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut all = BTreeMap::new();
        for row in rows {
            let (path, entry) = row?;
            all.insert(path, from_json(&entry)?);
        }
        Ok(all)
    }

    pub fn base_all(&self) -> Result<BTreeMap<String, BaseEntry>> {
        self.entries("base")
    }

    pub fn set_base(&self, path: &str, entry: &BaseEntry) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO base (path, entry) VALUES (?1, ?2)",
            [path, &to_json(entry)?],
        )?;
        Ok(())
    }

    pub fn remove_base(&self, path: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM base WHERE path = ?1", [path])?;
        Ok(())
    }

    /// The records of a path and of everything below it.
    pub fn remove_base_tree(&self, path: &str) -> Result<()> {
        // '0' is the character after '/'
        self.conn.execute(
            "DELETE FROM base WHERE path = ?1 OR (path >= ?1 || '/' AND path < ?1 || '0')",
            [path],
        )?;
        Ok(())
    }

    /// The server's entries as far as they have been received.
    pub fn remote_all(&self) -> Result<BTreeMap<String, Entry>> {
        self.entries("remote")
    }

    pub fn cursor(&self) -> Result<u64> {
        Ok(self
            .meta("cursor")?
            .and_then(|c| c.parse().ok())
            .unwrap_or(0))
    }

    pub fn head(&self) -> Result<Option<Cursor>> {
        self.meta_json("head")
    }

    pub fn set_head(&self, head: &Cursor) -> Result<()> {
        if self.head()?.is_none_or(|known| head.seq >= known.seq) {
            self.set_meta_json("head", head)?;
        }
        Ok(())
    }

    /// Records a page of the change list.
    pub fn apply_changes(&self, changes: &[Entry], cursor: u64) -> Result<()> {
        self.batch(|db| {
            for entry in changes {
                db.conn.execute(
                    "INSERT OR REPLACE INTO remote (path, entry) VALUES (?1, ?2)",
                    [&entry.path, &to_json(entry)?],
                )?;
            }
            db.set_meta("cursor", &cursor.to_string())
        })
    }

    pub fn cache_all(&self) -> Result<HashMap<String, Cached>> {
        let mut statement = self
            .conn
            .prepare("SELECT path, size, mtime_ns, ctime_ns, file_id, hash, racy FROM cache")?;
        let rows = statement.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                Cached {
                    stat: Stat {
                        size: r.get::<_, i64>(1)? as u64,
                        mtime_ns: r.get(2)?,
                        ctime_ns: r.get(3)?,
                        file_id: r.get::<_, i64>(4)? as u64,
                    },
                    hash: r.get(5)?,
                    racy: r.get(6)?,
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_cache(
        &self,
        old: &HashMap<String, Cached>,
        new: &HashMap<String, Cached>,
    ) -> Result<()> {
        self.batch(|db| {
            for path in old.keys().filter(|path| !new.contains_key(*path)) {
                db.conn
                    .execute("DELETE FROM cache WHERE path = ?1", [path])?;
            }
            for (path, c) in new {
                if old.get(path) == Some(c) {
                    continue;
                }
                db.conn.execute(
                    "INSERT OR REPLACE INTO cache (path, size, mtime_ns, ctime_ns, file_id, hash, racy)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        path,
                        c.stat.size as i64,
                        c.stat.mtime_ns,
                        c.stat.ctime_ns,
                        c.stat.file_id as i64,
                        c.hash,
                        c.racy
                    ],
                )?;
            }
            Ok(())
        })
    }

    /// Forgets the cached hash of a path, so that it is read again.
    pub fn forget_cached(&self, path: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM cache WHERE path = ?1", [path])?;
        Ok(())
    }

    pub fn intents(&self) -> Result<Vec<Intent>> {
        let mut statement = self.conn.prepare("SELECT path, hash, seen FROM intent")?;
        let rows = statement.query_map([], |r| {
            Ok(Intent {
                path: r.get(0)?,
                hash: r.get(1)?,
                seen: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_intents(&self, sent: &[Intent]) -> Result<()> {
        self.batch(|db| {
            for intent in sent {
                db.conn.execute(
                    "INSERT OR REPLACE INTO intent (path, hash, seen) VALUES (?1, ?2, ?3)",
                    params![intent.path, intent.hash, intent.seen],
                )?;
            }
            Ok(())
        })
    }

    pub fn clear_intents(&self) -> Result<()> {
        self.conn.execute("DELETE FROM intent", [])?;
        Ok(())
    }

    /// Folders deleted on the server which stay here as they hold excluded files.
    pub fn kept(&self) -> Result<BTreeSet<String>> {
        let mut statement = self.conn.prepare("SELECT path FROM kept")?;
        let rows = statement.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_kept(&self, path: &str) -> Result<()> {
        self.conn
            .execute("INSERT OR IGNORE INTO kept (path) VALUES (?1)", [path])?;
        Ok(())
    }

    pub fn remove_kept(&self, path: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM kept WHERE path = ?1", [path])?;
        Ok(())
    }

    /// The files which were left out and are not compared since, by path: what both sides had when
    /// each was left out, or None where they never had agreed.
    pub fn excluded(&self) -> Result<BTreeMap<String, Option<BaseEntry>>> {
        self.entries("excluded")
    }

    pub fn set_excluded(&self, path: &str, had: &BaseEntry) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO excluded (path, entry) VALUES (?1, ?2)",
            [path, &to_json(&Some(had))?],
        )?;
        Ok(())
    }

    /// For a path without a record: what was had of it stays.
    pub fn add_excluded(&self, path: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO excluded (path, entry) VALUES (?1, 'null')",
            [path],
        )?;
        Ok(())
    }

    pub fn remove_excluded(&self, path: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM excluded WHERE path = ?1", [path])?;
        Ok(())
    }

    /// Forgets what both sides had of everything below a folder, its journals included, so that it is compared as on a
    /// device which joins. What the server has is still known.
    pub fn forget_below(&self, folder: &str) -> Result<()> {
        // '0' is the character after '/'
        const BELOW: &str = "(path = ?1 OR (path >= ?1 || '/' AND path < ?1 || '0'))";
        self.batch(|db| {
            for table in ["base", "intent", "kept", "undo"] {
                db.conn
                    .execute(&format!("DELETE FROM {table} WHERE {BELOW}"), [folder])?;
            }
            // one without a record says nothing of what was had
            db.conn.execute(
                &format!("DELETE FROM excluded WHERE {BELOW} AND entry != 'null'"),
                [folder],
            )?;
            db.conn.execute(
                "DELETE FROM meta WHERE key >= 'journal:' || ?1 || '/' AND key < 'journal:' || ?1 || '0'",
                [folder],
            )?;
            Ok(())
        })
    }

    /// What "undo" still has to do, by path.
    pub fn undo<T: serde::de::DeserializeOwned>(&self) -> Result<BTreeMap<String, T>> {
        self.entries("undo")
    }

    /// Writes down an "undo" in the place of the confirmation which it answers.
    pub fn start_undo<'a, T: Serialize + 'a>(
        &self,
        items: impl Iterator<Item = (&'a str, &'a T)>,
    ) -> Result<()> {
        self.batch(|db| {
            for (path, item) in items {
                db.conn.execute(
                    "INSERT OR REPLACE INTO undo (path, entry) VALUES (?1, ?2)",
                    [path, &to_json(item)?],
                )?;
            }
            db.conn
                .execute("DELETE FROM meta WHERE key IN ('pending', 'approved')", [])?;
            Ok(())
        })
    }

    pub fn remove_undo(&self, path: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM undo WHERE path = ?1", [path])?;
        Ok(())
    }

    /// Forgets everything which was in common with the server.
    pub fn reset_sync_state(&self) -> Result<()> {
        self.batch(|db| {
            db.conn.execute_batch(FORGET)?;
            Ok(())
        })
    }

    /// [`Db::reset_sync_state`] because the server's history is not the one seen before. That is
    /// remembered in the same transaction.
    pub fn forget_server(&self) -> Result<()> {
        self.batch(|db| {
            db.conn.execute_batch(FORGET)?;
            db.set_meta("rolled_back", "1")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_an_earlier_version_read_is_read_again_once() {
        let dir = tempfile::tempdir().expect("directory");
        let path = dir.path().join("state.db");
        let read = HashMap::from([(
            "n.md".to_owned(),
            Cached {
                stat: Stat {
                    size: 3,
                    mtime_ns: 1,
                    ctime_ns: 2,
                    file_id: 3,
                },
                hash: "old".into(),
                racy: false,
            },
        )]);
        let open = || Db::open(&path, "f").expect("open");
        let db = open();
        db.save_cache(&HashMap::new(), &read).expect("save");
        // as a version which did not have this left it
        db.remove_meta("cache").expect("meta");
        drop(db);
        let db = open();
        assert!(db.cache_all().expect("cache").is_empty());
        db.save_cache(&HashMap::new(), &read).expect("save");
        drop(db);
        assert_eq!(open().cache_all().expect("cache"), read);
    }
}
