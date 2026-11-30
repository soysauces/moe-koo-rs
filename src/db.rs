use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::bangumi::Meta;
use crate::model::{Item, Kind, WatchStatus};

pub const DB_FILE: &str = "moe-koo-rs.db";
const LEGACY_DB_FILE: &str = "bangumi-rs.db";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchLink {
    pub id: i64,
    pub subject_id: u64,
    pub episode_id: u64,
    pub episode_sort: f32,
    pub label: String,
    pub url: String,
    pub kind: String,
    pub created_at: i64,
}

pub fn default_db_path() -> PathBuf {
    if let Some(custom) = std::env::var_os("MOE_KOO_RS_DB") {
        return PathBuf::from(custom);
    }
    let current = directories::ProjectDirs::from("dev", "moe-koo-rs", "moe-koo-rs")
        .map(|dirs| dirs.data_local_dir().join(DB_FILE))
        .unwrap_or_else(|| PathBuf::from(DB_FILE));
    if current.exists() {
        return current;
    }
    directories::ProjectDirs::from("dev", "bangumi-rs", "bangumi-rs")
        .map(|dirs| dirs.data_local_dir().join(LEGACY_DB_FILE))
        .filter(|path| path.exists())
        .unwrap_or(current)
}

pub struct Db {
    conn: Connection,
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)
                .with_context(|| format!("创建数据目录失败: {}", dir.display()))?;
        }
        let conn = Connection::open(path)
            .with_context(|| format!("打开数据库失败: {}", path.display()))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self> {
        let db = Self {
            conn: Connection::open_in_memory()?,
        };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<()> {
        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS items (
                path       TEXT PRIMARY KEY,
                title      TEXT    NOT NULL,
                kind       TEXT    NOT NULL,
                tags       TEXT    NOT NULL DEFAULT '',
                size_mb    INTEGER NOT NULL DEFAULT 0,
                files      INTEGER NOT NULL DEFAULT 0,
                rating     REAL    NOT NULL DEFAULT 0,
                status     TEXT    NOT NULL DEFAULT 'none',
                progress   INTEGER NOT NULL DEFAULT 0,
                watched_json TEXT NOT NULL DEFAULT '[]',
                added      TEXT    NOT NULL DEFAULT '',
                scanned_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_items_kind ON items(kind);

            CREATE TABLE IF NOT EXISTS roots (
                path TEXT PRIMARY KEY
            );

            CREATE TABLE IF NOT EXISTS meta (
                key   TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS metadata (
                path            TEXT PRIMARY KEY,
                bgm_id          INTEGER NOT NULL DEFAULT 0,
                subject_type    INTEGER NOT NULL DEFAULT 0,
                name            TEXT    NOT NULL DEFAULT '',
                name_cn         TEXT    NOT NULL DEFAULT '',
                summary         TEXT    NOT NULL DEFAULT '',
                score           REAL    NOT NULL DEFAULT 0,
                rank            INTEGER NOT NULL DEFAULT 0,
                date            TEXT    NOT NULL DEFAULT '',
                image           TEXT    NOT NULL DEFAULT '',
                tags_json       TEXT    NOT NULL DEFAULT '[]',
                eps             INTEGER NOT NULL DEFAULT 0,
                volumes         INTEGER NOT NULL DEFAULT 0,
                total_episodes  INTEGER NOT NULL DEFAULT 0,
                nsfw            INTEGER NOT NULL DEFAULT 0,
                fetched_at      INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS watch_links (
                id           INTEGER PRIMARY KEY AUTOINCREMENT,
                subject_id   INTEGER NOT NULL,
                episode_id   INTEGER NOT NULL DEFAULT 0 CHECK (episode_id >= 0),
                episode_sort REAL    NOT NULL DEFAULT 0 CHECK (episode_sort >= 0),
                label        TEXT    NOT NULL,
                url          TEXT    NOT NULL,
                kind         TEXT    NOT NULL CHECK (kind IN ('video', 'hls', 'page')),
                created_at   INTEGER NOT NULL DEFAULT 0,
                UNIQUE (subject_id, episode_id, url)
            );
            CREATE INDEX IF NOT EXISTS idx_watch_links_subject ON watch_links(subject_id, episode_id);
            "#,
        )?;

        self.ensure_column("items", "status", "TEXT NOT NULL DEFAULT 'none'")?;
        self.ensure_column("items", "progress", "INTEGER NOT NULL DEFAULT 0")?;
        self.ensure_column("items", "watched_json", "TEXT NOT NULL DEFAULT '[]'")?;
        self.ensure_column("metadata", "subject_type", "INTEGER NOT NULL DEFAULT 0")?;
        self.ensure_column("metadata", "rank", "INTEGER NOT NULL DEFAULT 0")?;
        self.ensure_column("metadata", "tags_json", "TEXT NOT NULL DEFAULT '[]'")?;
        self.ensure_column("metadata", "eps", "INTEGER NOT NULL DEFAULT 0")?;
        self.ensure_column("metadata", "volumes", "INTEGER NOT NULL DEFAULT 0")?;
        self.ensure_column("metadata", "total_episodes", "INTEGER NOT NULL DEFAULT 0")?;
        self.ensure_column("metadata", "nsfw", "INTEGER NOT NULL DEFAULT 0")?;
        self.ensure_watch_link_schema()?;
        Ok(())
    }

    fn ensure_watch_link_schema(&self) -> Result<()> {
        let schema: String = self.conn.query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'watch_links'",
            [],
            |row| row.get(0),
        )?;
        if schema.contains("'hls'")
            && schema.contains("episode_id")
            && schema.contains("episode_sort")
        {
            return Ok(());
        }
        let episode_id_value = if schema.contains("episode_id") {
            "episode_id"
        } else {
            "0"
        };
        let episode_sort_value = if schema.contains("episode_sort") {
            "episode_sort"
        } else {
            "0"
        };
        let tx = self.conn.unchecked_transaction()?;
        tx.execute_batch(
            &format!(
                r#"
                DROP INDEX IF EXISTS idx_watch_links_subject;
                ALTER TABLE watch_links RENAME TO watch_links_legacy;
                CREATE TABLE watch_links (
                    id           INTEGER PRIMARY KEY AUTOINCREMENT,
                    subject_id   INTEGER NOT NULL,
                    episode_id   INTEGER NOT NULL DEFAULT 0 CHECK (episode_id >= 0),
                    episode_sort REAL    NOT NULL DEFAULT 0 CHECK (episode_sort >= 0),
                    label        TEXT    NOT NULL,
                    url          TEXT    NOT NULL,
                    kind         TEXT    NOT NULL CHECK (kind IN ('video', 'hls', 'page')),
                    created_at   INTEGER NOT NULL DEFAULT 0,
                    UNIQUE (subject_id, episode_id, url)
                );
                INSERT INTO watch_links (id, subject_id, episode_id, episode_sort, label, url, kind, created_at)
                    SELECT id, subject_id, {episode_id_value}, {episode_sort_value}, label, url, kind, created_at FROM watch_links_legacy;
                DROP TABLE watch_links_legacy;
                CREATE INDEX idx_watch_links_subject ON watch_links(subject_id, episode_id);
                "#,
            ),
        )?;
        tx.commit()?;
        Ok(())
    }

    fn ensure_column(&self, table: &str, column: &str, definition: &str) -> Result<()> {
        let exists = {
            let mut stmt = self.conn.prepare(&format!("PRAGMA table_info({table})"))?;
            let mut rows = stmt.query([])?;
            let mut found = false;
            while let Some(row) = rows.next()? {
                if row.get::<_, String>(1)? == column {
                    found = true;
                    break;
                }
            }
            found
        };
        if !exists {
            self.conn.execute_batch(&format!(
                "ALTER TABLE {table} ADD COLUMN {column} {definition}"
            ))?;
        }
        Ok(())
    }

    pub fn items(&self) -> Result<Vec<Item>> {
        let mut stmt = self.conn.prepare(
            "SELECT path, title, kind, tags, size_mb, files, rating, status, progress, watched_json, added
             FROM items",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, f64>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, i64>(8)?,
                row.get::<_, String>(9)?,
                row.get::<_, String>(10)?,
            ))
        })?;

        let mut items = Vec::new();
        for row in rows {
            let (
                path,
                title,
                kind,
                tags,
                size_mb,
                files,
                rating,
                status,
                progress,
                watched_json,
                added,
            ) = row?;
            let Some(kind) = Kind::from_db(&kind) else {
                continue;
            };
            items.push(Item {
                path: PathBuf::from(path),
                title,
                kind,
                tags: split_tags(&tags),
                size_mb: size_mb.max(0) as u64,
                files: files.max(0) as u32,
                rating: rating as f32,
                status: WatchStatus::from_db(&status),
                progress: progress.max(0) as u32,
                watched_episodes: serde_json::from_str(&watched_json).unwrap_or_default(),
                added,
            });
        }

        items.sort_by_key(|item| (item.kind.index(), item.title.to_lowercase()));
        Ok(items)
    }

    pub fn save_scan(&mut self, roots: &[PathBuf], items: &[Item]) -> Result<usize> {
        let last_id = self.last_scan()?.unwrap_or(0) as i64;
        let scan_id = now_secs().max(last_id + 1);
        let tx = self.conn.transaction()?;

        {
            let mut stmt = tx.prepare(
                "INSERT INTO items
                     (path, title, kind, tags, size_mb, files, rating, status, progress, added, scanned_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(path) DO UPDATE SET
                     title      = excluded.title,
                     kind       = excluded.kind,
                     tags       = excluded.tags,
                     size_mb    = excluded.size_mb,
                     files      = excluded.files,
                     added      = excluded.added,
                     scanned_at = excluded.scanned_at",
            )?;
            for item in items {
                stmt.execute(params![
                    item.path.to_string_lossy(),
                    item.title,
                    item.kind.as_db(),
                    item.tags.join(","),
                    item.size_mb as i64,
                    item.files as i64,
                    item.rating as f64,
                    item.status.as_db(),
                    item.progress as i64,
                    item.added,
                    scan_id,
                ])?;
            }
        }

        let mut stale: Vec<i64> = Vec::new();
        {
            let mut stmt = tx.prepare("SELECT rowid, path FROM items WHERE scanned_at != ?1")?;
            let rows = stmt.query_map([scan_id], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (rowid, path) = row?;
                if roots
                    .iter()
                    .any(|root| Path::new(&path) == root || Path::new(&path).starts_with(root))
                {
                    stale.push(rowid);
                }
            }
        }
        for rowid in &stale {
            tx.execute(
                "DELETE FROM metadata WHERE path = (SELECT path FROM items WHERE rowid = ?1)",
                [rowid],
            )?;
            tx.execute("DELETE FROM items WHERE rowid = ?1", [rowid])?;
        }

        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('last_scan', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [scan_id.to_string()],
        )?;
        tx.commit()?;
        Ok(stale.len())
    }

    pub fn roots(&self) -> Result<Vec<PathBuf>> {
        let mut stmt = self.conn.prepare("SELECT path FROM roots ORDER BY path")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        Ok(rows
            .map(|row| row.map(PathBuf::from))
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_root(&self, path: &Path) -> Result<()> {
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()?.join(path)
        };
        self.conn.execute(
            "INSERT OR IGNORE INTO roots (path) VALUES (?1)",
            [absolute.to_string_lossy()],
        )?;
        Ok(())
    }

    pub fn remove_root(&self, path: &Path) -> Result<()> {
        self.conn.execute(
            "DELETE FROM roots WHERE path = ?1",
            [path.to_string_lossy()],
        )?;
        Ok(())
    }

    pub fn set_rating(&self, path: &Path, rating: f32) -> Result<usize> {
        let updated = self.conn.execute(
            "UPDATE items SET rating = ?1 WHERE path = ?2",
            params![rating.clamp(0.0, 10.0) as f64, path.to_string_lossy()],
        )?;
        Ok(updated)
    }

    pub fn set_tracking(
        &self,
        path: &Path,
        status: WatchStatus,
        progress: u32,
        watched_episodes: &[u32],
    ) -> Result<usize> {
        let mut watched: Vec<u32> = watched_episodes
            .iter()
            .copied()
            .filter(|&episode| episode > 0 && episode <= 100_000)
            .collect();
        watched.sort_unstable();
        watched.dedup();
        let updated = self.conn.execute(
            "UPDATE items SET status = ?1, progress = ?2, watched_json = ?3 WHERE path = ?4",
            params![
                status.as_db(),
                progress.min(100_000) as i64,
                serde_json::to_string(&watched)?,
                path.to_string_lossy()
            ],
        )?;
        Ok(updated)
    }

    pub fn watch_links(&self, subject_id: u64) -> Result<Vec<WatchLink>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, subject_id, episode_id, episode_sort, label, url, kind, created_at
             FROM watch_links WHERE subject_id = ?1 ORDER BY episode_sort, id",
        )?;
        let rows = stmt.query_map([subject_id as i64], |row| {
            Ok(WatchLink {
                id: row.get(0)?,
                subject_id: row.get::<_, i64>(1)?.max(0) as u64,
                episode_id: row.get::<_, i64>(2)?.max(0) as u64,
                episode_sort: row.get::<_, f64>(3)? as f32,
                label: row.get(4)?,
                url: row.get(5)?,
                kind: row.get(6)?,
                created_at: row.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_watch_link(
        &self,
        subject_id: u64,
        episode_id: u64,
        episode_sort: f32,
        label: &str,
        url: &str,
        kind: &str,
    ) -> Result<WatchLink> {
        self.conn.execute(
            "INSERT INTO watch_links (subject_id, episode_id, episode_sort, label, url, kind, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(subject_id, episode_id, url) DO UPDATE SET
                 label = excluded.label,
                 kind = excluded.kind,
                 episode_sort = excluded.episode_sort",
            params![
                subject_id as i64,
                episode_id as i64,
                episode_sort,
                label,
                url,
                kind,
                now_secs()
            ],
        )?;
        self.conn
            .query_row(
                "SELECT id, subject_id, episode_id, episode_sort, label, url, kind, created_at
                 FROM watch_links WHERE subject_id = ?1 AND episode_id = ?2 AND url = ?3",
                params![subject_id as i64, episode_id as i64, url],
                |row| {
                    Ok(WatchLink {
                        id: row.get(0)?,
                        subject_id: row.get::<_, i64>(1)?.max(0) as u64,
                        episode_id: row.get::<_, i64>(2)?.max(0) as u64,
                        episode_sort: row.get::<_, f64>(3)? as f32,
                        label: row.get(4)?,
                        url: row.get(5)?,
                        kind: row.get(6)?,
                        created_at: row.get(7)?,
                    })
                },
            )
            .map_err(Into::into)
    }

    pub fn delete_watch_link(&self, subject_id: u64, id: i64) -> Result<bool> {
        Ok(self.conn.execute(
            "DELETE FROM watch_links WHERE subject_id = ?1 AND id = ?2",
            params![subject_id as i64, id],
        )? > 0)
    }

    pub fn last_scan(&self) -> Result<Option<u64>> {
        let value: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'last_scan'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(value.and_then(|v| v.parse().ok()))
    }

    pub fn metadata_all(&self) -> Result<HashMap<PathBuf, Meta>> {
        let mut stmt = self.conn.prepare(
            "SELECT path, bgm_id, subject_type, name, name_cn, summary, score, rank,
                    date, image, tags_json, eps, volumes, total_episodes, nsfw
             FROM metadata",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, f64>(6)?,
                row.get::<_, i64>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, String>(9)?,
                row.get::<_, String>(10)?,
                row.get::<_, i64>(11)?,
                row.get::<_, i64>(12)?,
                row.get::<_, i64>(13)?,
                row.get::<_, i64>(14)?,
            ))
        })?;

        let mut metas = HashMap::new();
        for row in rows {
            let (
                path,
                bgm_id,
                subject_type,
                name,
                name_cn,
                summary,
                score,
                rank,
                date,
                image,
                tags_json,
                eps,
                volumes,
                total_episodes,
                nsfw,
            ) = row?;
            metas.insert(
                PathBuf::from(path),
                Meta {
                    bgm_id: bgm_id.max(0) as u64,
                    subject_type: subject_type.max(0) as u8,
                    name,
                    name_cn,
                    summary,
                    score: score as f32,
                    rank: rank.max(0) as u32,
                    date,
                    image,
                    tags: serde_json::from_str(&tags_json).unwrap_or_default(),
                    eps: eps.max(0) as u32,
                    volumes: volumes.max(0) as u32,
                    total_episodes: total_episodes.max(0) as u32,
                    nsfw: nsfw != 0,
                },
            );
        }
        Ok(metas)
    }

    pub fn delete_metadata(&self, path: &Path) -> Result<()> {
        self.conn.execute(
            "DELETE FROM metadata WHERE path = ?1",
            [path.to_string_lossy()],
        )?;
        Ok(())
    }

    pub fn set_metadata(&self, path: &Path, meta: &Meta) -> Result<()> {
        self.conn.execute(
            "INSERT INTO metadata
                 (path, bgm_id, subject_type, name, name_cn, summary, score, rank,
                  date, image, tags_json, eps, volumes, total_episodes, nsfw, fetched_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
             ON CONFLICT(path) DO UPDATE SET
                 bgm_id         = excluded.bgm_id,
                 subject_type   = excluded.subject_type,
                 name           = excluded.name,
                 name_cn        = excluded.name_cn,
                 summary        = excluded.summary,
                 score          = excluded.score,
                 rank           = excluded.rank,
                 date           = excluded.date,
                 image          = excluded.image,
                 tags_json      = excluded.tags_json,
                 eps            = excluded.eps,
                 volumes        = excluded.volumes,
                 total_episodes = excluded.total_episodes,
                 nsfw           = excluded.nsfw,
                 fetched_at     = excluded.fetched_at",
            params![
                path.to_string_lossy(),
                meta.bgm_id as i64,
                meta.subject_type as i64,
                meta.name,
                meta.name_cn,
                meta.summary,
                meta.score as f64,
                meta.rank as i64,
                meta.date,
                meta.image,
                serde_json::to_string(&meta.tags)?,
                meta.eps as i64,
                meta.volumes as i64,
                meta.total_episodes as i64,
                i64::from(meta.nsfw),
                now_secs(),
            ],
        )?;
        Ok(())
    }
}

fn split_tags(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    const TEST_ROOT: &str = r"D:\ACG";
    #[cfg(not(windows))]
    const TEST_ROOT: &str = "/tmp/ACG";

    /// 用平台原生分隔符拼路径：测试数据不能只在 Windows 上成立，
    /// 否则 `Path::starts_with` 在 Linux 上判断不出父子关系。
    fn test_path(parts: &[&str]) -> String {
        let mut path = PathBuf::from(TEST_ROOT);
        for part in parts {
            path.push(part);
        }
        path.to_string_lossy().into_owned()
    }

    fn item(path: &str, kind: Kind, rating: f32) -> Item {
        Item {
            path: PathBuf::from(path),
            title: path.rsplit(['/', '\\']).next().unwrap_or(path).to_string(),
            kind,
            tags: vec!["测试".into()],
            size_mb: 10,
            files: 3,
            rating,
            status: WatchStatus::None,
            progress: 0,
            watched_episodes: Vec::new(),
            added: "2026-01-01".into(),
        }
    }

    #[test]
    fn roundtrip_items() {
        let mut db = Db::open_in_memory().unwrap();
        db.add_root(Path::new(r"D:\ACG")).unwrap();
        let roots = db.roots().unwrap();
        assert_eq!(roots.len(), 1);

        db.save_scan(&roots, &[item(r"D:\ACG\Anime\Frieren", Kind::Anime, 9.0)])
            .unwrap();
        let items = db.items().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Frieren");
        assert_eq!(items[0].kind, Kind::Anime);
        assert_eq!(items[0].tags, vec!["测试".to_string()]);
        assert!(db.last_scan().unwrap().is_some());
    }

    #[test]
    fn set_rating_and_tracking() {
        let mut db = Db::open_in_memory().unwrap();
        db.add_root(Path::new(r"D:\ACG")).unwrap();
        let roots = db.roots().unwrap();
        let path = Path::new(r"D:\ACG\Anime\Frieren");
        db.save_scan(&roots, &[item(path.to_str().unwrap(), Kind::Anime, 0.0)])
            .unwrap();

        assert_eq!(db.set_rating(path, 8.0).unwrap(), 1);
        assert_eq!(db.items().unwrap()[0].rating, 8.0);
        assert_eq!(
            db.set_tracking(path, WatchStatus::Doing, 3, &[7, 1, 3, 3])
                .unwrap(),
            1
        );
        let item = &db.items().unwrap()[0];
        assert_eq!(item.status, WatchStatus::Doing);
        assert_eq!(item.progress, 3);
        assert_eq!(item.watched_episodes, vec![1, 3, 7]);
        assert_eq!(item.watched(12), vec![1, 3, 7]);

        db.set_tracking(path, WatchStatus::Done, 28, &[]).unwrap();
        assert_eq!(db.items().unwrap()[0].status, WatchStatus::Done);
        db.set_rating(path, 0.0).unwrap();
        db.set_tracking(path, WatchStatus::None, 0, &[]).unwrap();
        assert_eq!(db.items().unwrap()[0].rating, 0.0);
        assert_eq!(db.items().unwrap()[0].status, WatchStatus::None);
        assert_eq!(db.set_rating(Path::new(r"D:\ACG\Nope"), 5.0).unwrap(), 0);
    }

    #[test]
    fn rescan_preserves_rating_status_and_progress() {
        let mut db = Db::open_in_memory().unwrap();
        db.add_root(Path::new(TEST_ROOT)).unwrap();
        let roots = db.roots().unwrap();
        let frieren = test_path(&["Anime", "Frieren"]);
        let path = Path::new(&frieren);

        db.save_scan(
            &roots,
            &[
                item(&frieren, Kind::Anime, 0.0),
                item(&test_path(&["Anime", "Bocchi"]), Kind::Anime, 0.0),
            ],
        )
        .unwrap();
        db.set_rating(path, 9.5).unwrap();
        db.set_tracking(path, WatchStatus::Doing, 3, &[1, 3, 12])
            .unwrap();
        let removed = db
            .save_scan(&roots, &[item(&frieren, Kind::Anime, 0.0)])
            .unwrap();

        assert_eq!(removed, 1);
        let items = db.items().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].rating, 9.5);
        assert_eq!(items[0].status, WatchStatus::Doing);
        assert_eq!(items[0].progress, 3);
        assert_eq!(items[0].watched_episodes, vec![1, 3, 12]);
    }

    #[test]
    fn items_outside_roots_are_not_deleted() {
        let mut db = Db::open_in_memory().unwrap();
        db.add_root(Path::new(r"D:\ACG")).unwrap();
        let roots = db.roots().unwrap();
        db.save_scan(&roots, &[item(r"E:\Other\Manual", Kind::Manga, 0.0)])
            .unwrap();
        assert_eq!(db.save_scan(&roots, &[]).unwrap(), 0);
        assert_eq!(db.items().unwrap().len(), 1);
    }

    #[test]
    fn metadata_roundtrip_and_cleanup() {
        let mut db = Db::open_in_memory().unwrap();
        db.add_root(Path::new(TEST_ROOT)).unwrap();
        let roots = db.roots().unwrap();
        let frieren = item(&test_path(&["Anime", "Frieren"]), Kind::Anime, 0.0);
        db.save_scan(&roots, std::slice::from_ref(&frieren))
            .unwrap();
        db.set_metadata(
            &frieren.path,
            &Meta {
                bgm_id: 400_602,
                subject_type: 2,
                name: "葬送のフリーレン".into(),
                name_cn: "葬送的芙莉莲".into(),
                summary: "勇者一行打倒魔王之后…".into(),
                score: 8.5,
                rank: 10,
                date: "2023-09-29".into(),
                image: "https://lain.bgm.tv/pic/cover/l/13/c5/400602_ZI8Y9.jpg".into(),
                tags: vec!["奇幻".into(), "治愈".into()],
                eps: 28,
                volumes: 0,
                total_episodes: 28,
                nsfw: false,
            },
        )
        .unwrap();

        let metas = db.metadata_all().unwrap();
        let meta = &metas[&frieren.path];
        assert_eq!(meta.bgm_id, 400_602);
        assert_eq!(meta.name_cn, "葬送的芙莉莲");
        assert_eq!(meta.rank, 10);
        assert_eq!(meta.tags, vec!["奇幻", "治愈"]);
        assert_eq!(meta.total_units(), 28);

        db.save_scan(&roots, &[]).unwrap();
        assert!(db.metadata_all().unwrap().is_empty());
    }

    #[test]
    fn legacy_watch_links_migrate_without_losing_entries() {
        let db = Db::open_in_memory().unwrap();
        db.conn
            .execute_batch(
                r#"
                DROP INDEX idx_watch_links_subject;
                DROP TABLE watch_links;
                CREATE TABLE watch_links (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    subject_id INTEGER NOT NULL,
                    label TEXT NOT NULL,
                    url TEXT NOT NULL,
                    kind TEXT NOT NULL CHECK (kind IN ('video', 'page')),
                    created_at INTEGER NOT NULL DEFAULT 0,
                    UNIQUE (subject_id, url)
                );
                INSERT INTO watch_links (subject_id, label, url, kind, created_at)
                VALUES (400_602, '旧入口', 'https://media.example.com/ep01.mp4', 'video', 1);
                "#,
            )
            .unwrap();

        db.ensure_watch_link_schema().unwrap();

        let links = db.watch_links(400_602).unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].id, 1);
        assert_eq!(links[0].label, "旧入口");
        assert_eq!(links[0].episode_sort, 0.0);
        assert_eq!(links[0].episode_id, 0);
        let saved = db
            .save_watch_link(
                400_602,
                91_001,
                1.0,
                "HLS 测试流",
                "https://media.example.com/master.m3u8",
                "hls",
            )
            .unwrap();
        assert_eq!(saved.kind, "hls");
        assert_eq!(saved.episode_sort, 1.0);
    }

    #[test]
    fn watch_links_roundtrip_update_and_delete() {
        let db = Db::open_in_memory().unwrap();
        let saved = db
            .save_watch_link(
                400_602,
                92_001,
                1.0,
                "第 1 集",
                "https://media.example.com/frieren-01.mp4",
                "video",
            )
            .unwrap();
        assert_eq!(saved.subject_id, 400_602);
        assert_eq!(saved.episode_id, 92_001);
        assert_eq!(saved.episode_sort, 1.0);
        assert_eq!(db.watch_links(400_602).unwrap().len(), 1);

        let updated = db
            .save_watch_link(
                400_602,
                92_001,
                1.0,
                "第一话",
                "https://media.example.com/frieren-01.mp4",
                "page",
            )
            .unwrap();
        assert_eq!(updated.id, saved.id);
        assert_eq!(updated.label, "第一话");
        assert_eq!(updated.kind, "page");
        assert_eq!(db.watch_links(400_602).unwrap().len(), 1);

        db.save_watch_link(
            400_602,
            92_002,
            2.0,
            "第 2 集",
            "https://media.example.com/frieren-01.mp4",
            "video",
        )
        .unwrap();
        db.save_watch_link(
            400_602,
            92_003,
            13.5,
            "特别篇",
            "https://media.example.com/frieren-special.mp4",
            "video",
        )
        .unwrap();
        db.save_watch_link(
            400_602,
            92_004,
            1.0,
            "同号特别篇",
            "https://media.example.com/frieren-special-01.mp4",
            "video",
        )
        .unwrap();
        assert_eq!(db.watch_links(400_602).unwrap().len(), 4);
        assert!(db.watch_links(1).unwrap().is_empty());
        assert!(db.delete_watch_link(400_602, saved.id).unwrap());
        assert!(!db.delete_watch_link(400_602, saved.id).unwrap());
        let links = db.watch_links(400_602).unwrap();
        assert_eq!(links.len(), 3);
        assert_eq!(links[2].episode_sort, 13.5);
    }

    #[test]
    fn legacy_numeric_progress_becomes_a_watched_prefix() {
        let mut db = Db::open_in_memory().unwrap();
        let mut legacy = item(r"D:\ACG\Anime\Frieren", Kind::Anime, 0.0);
        legacy.progress = 5;
        db.save_scan(&[PathBuf::from(r"D:\ACG")], &[legacy])
            .unwrap();
        let item = &db.items().unwrap()[0];
        assert!(item.watched_episodes.is_empty());
        assert_eq!(item.watched(12), vec![1, 2, 3, 4, 5]);
        assert_eq!(item.watched(3), vec![1, 2, 3]);
    }

    #[test]
    fn upgrades_previous_schema() {
        let path =
            std::env::temp_dir().join(format!("moe-koo-rs-migrate-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE items (
                    path TEXT PRIMARY KEY, title TEXT NOT NULL, kind TEXT NOT NULL,
                    tags TEXT NOT NULL DEFAULT '', size_mb INTEGER NOT NULL DEFAULT 0,
                    files INTEGER NOT NULL DEFAULT 0, rating REAL NOT NULL DEFAULT 0,
                    added TEXT NOT NULL DEFAULT '', scanned_at INTEGER NOT NULL DEFAULT 0
                );
                CREATE TABLE metadata (
                    path TEXT PRIMARY KEY, bgm_id INTEGER NOT NULL DEFAULT 0,
                    name TEXT NOT NULL DEFAULT '', name_cn TEXT NOT NULL DEFAULT '',
                    summary TEXT NOT NULL DEFAULT '', score REAL NOT NULL DEFAULT 0,
                    date TEXT NOT NULL DEFAULT '', image TEXT NOT NULL DEFAULT '',
                    fetched_at INTEGER NOT NULL DEFAULT 0
                );",
            )
            .unwrap();
        }
        {
            let mut db = Db::open(&path).unwrap();
            db.add_root(Path::new(r"D:\ACG")).unwrap();
            let roots = db.roots().unwrap();
            db.save_scan(&roots, &[item(r"D:\ACG\Anime\Frieren", Kind::Anime, 0.0)])
                .unwrap();
            assert_eq!(db.items().unwrap()[0].status, WatchStatus::None);
            assert!(db.items().unwrap()[0].watched_episodes.is_empty());
            assert!(db.metadata_all().unwrap().is_empty());
        }
        std::fs::remove_file(path).unwrap();
    }
}
