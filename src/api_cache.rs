use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};

const MAX_AGE_SECS: i64 = 90 * 24 * 60 * 60;
const MAX_ENTRIES: i64 = 2_000;

pub struct ApiCache {
    conn: Mutex<Connection>,
}

struct Cached<T> {
    value: T,
    fetched_at: i64,
}

impl ApiCache {
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with_pruning(path, true)
    }

    pub fn open_permanent(path: &Path) -> Result<Self> {
        Self::open_with_pruning(path, false)
    }

    fn open_with_pruning(path: &Path, prune: bool) -> Result<Self> {
        if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("创建缓存目录失败: {}", parent.display()))?;
        }
        let conn = Connection::open(path)
            .with_context(|| format!("打开在线缓存失败: {}", path.display()))?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS api_cache (
                key        TEXT PRIMARY KEY,
                payload    TEXT NOT NULL,
                fetched_at INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_api_cache_fetched_at
                ON api_cache(fetched_at);
            "#,
        )?;
        let cache = Self {
            conn: Mutex::new(conn),
        };
        if prune {
            cache.prune()?;
        }
        Ok(cache)
    }

    pub fn fetch_permanent<T, F>(&self, key: &str, fetch: F) -> Result<T>
    where
        T: DeserializeOwned + Serialize,
        F: FnOnce() -> Result<T>,
    {
        self.fetch_cached(key, false, fetch)
    }

    pub fn refresh_permanent<T, F>(&self, key: &str, fetch: F) -> Result<T>
    where
        T: DeserializeOwned + Serialize,
        F: FnOnce() -> Result<T>,
    {
        self.fetch_cached(key, true, fetch)
    }

    fn fetch_cached<T, F>(&self, key: &str, force: bool, fetch: F) -> Result<T>
    where
        T: DeserializeOwned + Serialize,
        F: FnOnce() -> Result<T>,
    {
        let cached = self.get::<T>(key).ok().flatten();
        if !force && cached.is_some() {
            return Ok(cached.expect("cached value").value);
        }
        match fetch() {
            Ok(value) => {
                let _ = self.put(key, &value);
                Ok(value)
            }
            Err(error) => match cached {
                Some(entry) => Ok(entry.value),
                None => Err(error),
            },
        }
    }

    pub fn fetch<T, F>(&self, key: &str, ttl: Duration, fetch: F) -> Result<T>
    where
        T: DeserializeOwned + Serialize,
        F: FnOnce() -> Result<T>,
    {
        let cached = self.get::<T>(key).ok().flatten();
        if cached
            .as_ref()
            .is_some_and(|entry| now_secs().saturating_sub(entry.fetched_at) < ttl.as_secs() as i64)
        {
            return Ok(cached.expect("fresh cache value").value);
        }

        match fetch() {
            Ok(value) => {
                // 缓存写入失败不应阻止本次在线结果显示。
                let _ = self.put(key, &value);
                Ok(value)
            }
            Err(error) => match cached {
                Some(entry) => Ok(entry.value),
                None => Err(error),
            },
        }
    }

    fn get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<Cached<T>>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("缓存锁不可用"))?;
        let row = conn
            .query_row(
                "SELECT payload, fetched_at FROM api_cache WHERE key = ?1",
                [key],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
            )
            .optional()?;
        row.map(|(payload, fetched_at)| {
            serde_json::from_str(&payload)
                .map(|value| Cached { value, fetched_at })
                .context("解析在线缓存失败")
        })
        .transpose()
    }

    pub(crate) fn put<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let payload = serde_json::to_string(value)?;
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("缓存锁不可用"))?;
        conn.execute(
            "INSERT INTO api_cache (key, payload, fetched_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET
                 payload = excluded.payload,
                 fetched_at = excluded.fetched_at",
            params![key, payload, now_secs()],
        )?;
        Ok(())
    }

    #[cfg(test)]
    fn put_at<T: Serialize>(&self, key: &str, value: &T, fetched_at: i64) -> Result<()> {
        let payload = serde_json::to_string(value)?;
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("缓存锁不可用"))?;
        conn.execute(
            "INSERT INTO api_cache (key, payload, fetched_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET
                 payload = excluded.payload,
                 fetched_at = excluded.fetched_at",
            params![key, payload, fetched_at],
        )?;
        Ok(())
    }

    fn prune(&self) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("缓存锁不可用"))?;
        conn.execute(
            "DELETE FROM api_cache WHERE fetched_at < ?1",
            [now_secs().saturating_sub(MAX_AGE_SECS)],
        )?;
        conn.execute(
            "DELETE FROM api_cache WHERE key IN (
                 SELECT key FROM api_cache
                 ORDER BY fetched_at DESC
                 LIMIT -1 OFFSET ?1
             )",
            [MAX_ENTRIES],
        )?;
        Ok(())
    }

    #[cfg(test)]
    fn in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            "CREATE TABLE api_cache (
                 key TEXT PRIMARY KEY,
                 payload TEXT NOT NULL,
                 fetched_at INTEGER NOT NULL
             )",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::thread;

    #[test]
    fn fresh_cache_skips_network() {
        let cache = ApiCache::in_memory().unwrap();
        cache.put("search", &vec!["cached".to_string()]).unwrap();
        let calls = Cell::new(0);

        let value: Vec<String> = cache
            .fetch("search", Duration::from_secs(60), || {
                calls.set(calls.get() + 1);
                Ok(vec!["network".to_string()])
            })
            .unwrap();

        assert_eq!(value, vec!["cached"]);
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn expired_cache_refreshes_from_network() {
        let cache = ApiCache::in_memory().unwrap();
        cache
            .put_at("search", &vec!["old".to_string()], now_secs() - 120)
            .unwrap();

        let value: Vec<String> = cache
            .fetch("search", Duration::from_secs(60), || {
                Ok(vec!["new".to_string()])
            })
            .unwrap();

        assert_eq!(value, vec!["new"]);
        let stored: Vec<String> = cache.get("search").unwrap().unwrap().value;
        assert_eq!(stored, vec!["new"]);
    }

    #[test]
    fn failed_refresh_falls_back_to_stale_cache() {
        let cache = ApiCache::in_memory().unwrap();
        cache
            .put_at("subject", &"offline".to_string(), now_secs() - 120)
            .unwrap();

        let value: String = cache
            .fetch("subject", Duration::from_secs(60), || {
                anyhow::bail!("network unavailable")
            })
            .unwrap();

        assert_eq!(value, "offline");
    }

    #[test]
    fn missing_cache_preserves_network_error() {
        let cache = ApiCache::in_memory().unwrap();
        let error = cache
            .fetch::<String, _>("missing", Duration::from_secs(60), || {
                anyhow::bail!("network unavailable")
            })
            .unwrap_err();

        assert!(error.to_string().contains("network unavailable"));
    }

    #[test]
    fn cache_survives_reopening_database() {
        let path = std::env::temp_dir().join(format!(
            "moe-koo-rs-cache-persist-{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        {
            let cache = ApiCache::open(&path).unwrap();
            cache.put("persisted", &"value".to_string()).unwrap();
        }
        {
            let cache = ApiCache::open(&path).unwrap();
            let value: String = cache.get("persisted").unwrap().unwrap().value;
            assert_eq!(value, "value");
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn opening_cache_prunes_expired_entries() {
        let path =
            std::env::temp_dir().join(format!("moe-koo-rs-cache-prune-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let cache = ApiCache::open(&path).unwrap();
            cache
                .put_at("expired", &1u32, now_secs() - MAX_AGE_SECS - 1)
                .unwrap();
        }
        {
            let cache = ApiCache::open(&path).unwrap();
            assert!(cache.get::<u32>("expired").unwrap().is_none());
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn permanent_cache_ignores_age_until_manual_refresh() {
        let cache = ApiCache::in_memory().unwrap();
        cache
            .put_at("asmr", &"cached".to_string(), now_secs() - MAX_AGE_SECS * 2)
            .unwrap();
        let calls = std::cell::Cell::new(0);

        let value: String = cache
            .fetch_permanent("asmr", || {
                calls.set(calls.get() + 1);
                Ok("network".to_string())
            })
            .unwrap();
        assert_eq!(value, "cached");
        assert_eq!(calls.get(), 0);

        let refreshed: String = cache
            .refresh_permanent("asmr", || {
                calls.set(calls.get() + 1);
                Ok("network".to_string())
            })
            .unwrap();
        assert_eq!(refreshed, "network");
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn opening_permanent_cache_does_not_prune_old_entries() {
        let path = std::env::temp_dir().join(format!(
            "moe-koo-rs-cache-permanent-{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        {
            let cache = ApiCache::open_permanent(&path).unwrap();
            cache
                .put_at("asmr", &1u32, now_secs() - MAX_AGE_SECS - 1)
                .unwrap();
        }
        {
            let cache = ApiCache::open_permanent(&path).unwrap();
            assert_eq!(cache.get::<u32>("asmr").unwrap().unwrap().value, 1);
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn cache_is_shared_across_threads() {
        let cache = std::sync::Arc::new(ApiCache::in_memory().unwrap());
        let writer = cache.clone();
        thread::spawn(move || writer.put("shared", &42u32).unwrap())
            .join()
            .unwrap();

        let value: u32 = cache
            .fetch("shared", Duration::from_secs(60), || {
                anyhow::bail!("should not fetch")
            })
            .unwrap();
        assert_eq!(value, 42);
    }
}
