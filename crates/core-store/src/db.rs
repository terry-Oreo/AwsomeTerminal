use chrono::{DateTime, Utc};
use core_model::{
    CoreError, CoreResult, RemotePath, SftpProfile, TransferDirection, TransferId, TransferRecord,
    TransferState,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use uuid::Uuid;

/// Default database path in the platform's local application data directory.
pub fn default_db_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("MySftp")
        .join("mysftp.db")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub id: i64,
    pub bookmark_id: Option<Uuid>,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub remote_path: RemotePath,
    pub visited_at: DateTime<Utc>,
}

/// SQLite-backed persistence for bookmarks, transfer journal, and connection history.
pub struct AppStore {
    conn: Mutex<Connection>,
}

impl AppStore {
    /// Opens (or creates) a SQLite database at `path` with WAL mode and schema migrations.
    pub fn open(path: impl AsRef<Path>) -> CoreResult<Self> {
        if let Some(parent) = path.as_ref().parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(path).map_err(sql_err)?;
        Self::from_connection(conn)
    }

    /// Opens an in-memory SQLite database (primarily for tests).
    pub fn open_in_memory() -> CoreResult<Self> {
        let conn = Connection::open_in_memory().map_err(sql_err)?;
        Self::from_connection(conn)
    }

    fn from_connection(conn: Connection) -> CoreResult<Self> {
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;
            PRAGMA synchronous = NORMAL;

            CREATE TABLE IF NOT EXISTS bookmarks (
                id TEXT PRIMARY KEY,
                nickname TEXT NOT NULL,
                host TEXT NOT NULL,
                port INTEGER,
                username TEXT,
                payload_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_bookmarks_nickname ON bookmarks(nickname);
            CREATE INDEX IF NOT EXISTS idx_bookmarks_host ON bookmarks(host);

            CREATE TABLE IF NOT EXISTS transfer_journal (
                id TEXT PRIMARY KEY,
                bookmark_id TEXT,
                direction TEXT NOT NULL,
                state TEXT NOT NULL,
                local_path TEXT NOT NULL,
                remote_path TEXT NOT NULL,
                total_bytes INTEGER NOT NULL,
                transferred_bytes INTEGER NOT NULL,
                error TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_transfer_state ON transfer_journal(state);

            CREATE TABLE IF NOT EXISTS history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                bookmark_id TEXT,
                host TEXT NOT NULL,
                port INTEGER NOT NULL,
                username TEXT NOT NULL,
                remote_path TEXT NOT NULL,
                visited_at TEXT NOT NULL
            );
            ",
        )
        .map_err(sql_err)?;

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn upsert_bookmark(&self, profile: &SftpProfile) -> CoreResult<()> {
        let payload = serde_json::to_string(profile)
            .map_err(|e| CoreError::Store(format!("serialize bookmark: {e}")))?;
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().map_err(|e| CoreError::Store(e.to_string()))?;
        conn.execute(
            "INSERT INTO bookmarks (id, nickname, host, port, username, payload_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
                nickname = excluded.nickname,
                host = excluded.host,
                port = excluded.port,
                username = excluded.username,
                payload_json = excluded.payload_json,
                updated_at = excluded.updated_at",
            params![
                profile.id.to_string(),
                profile.nickname,
                profile.host,
                profile.port.map(i64::from),
                profile.username,
                payload,
                now
            ],
        )
        .map_err(sql_err)?;
        Ok(())
    }

    pub fn get_bookmark(&self, id: Uuid) -> CoreResult<Option<SftpProfile>> {
        let conn = self.conn.lock().map_err(|e| CoreError::Store(e.to_string()))?;
        let json: Option<String> = conn
            .query_row(
                "SELECT payload_json FROM bookmarks WHERE id = ?1",
                params![id.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql_err)?;
        match json {
            Some(s) => serde_json::from_str(&s)
                .map(Some)
                .map_err(|e| CoreError::Store(format!("deserialize bookmark: {e}"))),
            None => Ok(None),
        }
    }

    pub fn find_bookmark_by_name(&self, query: &str) -> CoreResult<Option<SftpProfile>> {
        let conn = self.conn.lock().map_err(|e| CoreError::Store(e.to_string()))?;
        let json: Option<String> = conn
            .query_row(
                "SELECT payload_json FROM bookmarks WHERE nickname = ?1 OR host = ?1 LIMIT 1",
                params![query],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql_err)?;
        match json {
            Some(s) => serde_json::from_str(&s)
                .map(Some)
                .map_err(|e| CoreError::Store(format!("deserialize bookmark: {e}"))),
            None => Ok(None),
        }
    }

    pub fn list_bookmarks(&self) -> CoreResult<Vec<SftpProfile>> {
        let conn = self.conn.lock().map_err(|e| CoreError::Store(e.to_string()))?;
        let mut stmt = conn
            .prepare("SELECT payload_json FROM bookmarks ORDER BY nickname COLLATE NOCASE ASC")
            .map_err(sql_err)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(sql_err)?;
        let mut out = Vec::new();
        for row in rows {
            let s = row.map_err(sql_err)?;
            let profile: SftpProfile = serde_json::from_str(&s)
                .map_err(|e| CoreError::Store(format!("deserialize bookmark: {e}")))?;
            out.push(profile);
        }
        Ok(out)
    }

    pub fn search_bookmarks(&self, term: &str) -> CoreResult<Vec<SftpProfile>> {
        let term_lower = term.to_lowercase();
        let all = self.list_bookmarks()?;
        Ok(all
            .into_iter()
            .filter(|b| {
                b.nickname.to_lowercase().contains(&term_lower)
                    || b.host.to_lowercase().contains(&term_lower)
                    || b.tags
                        .iter()
                        .any(|t| t.to_lowercase().contains(&term_lower))
            })
            .collect())
    }

    pub fn delete_bookmark(&self, id: Uuid) -> CoreResult<bool> {
        let conn = self.conn.lock().map_err(|e| CoreError::Store(e.to_string()))?;
        let changed = conn
            .execute("DELETE FROM bookmarks WHERE id = ?1", params![id.to_string()])
            .map_err(sql_err)?;
        Ok(changed > 0)
    }

    pub fn upsert_transfer(&self, record: &TransferRecord) -> CoreResult<()> {
        let dir_str = serde_json::to_string(&record.direction)
            .map_err(|e| CoreError::Store(e.to_string()))?;
        let state_str =
            serde_json::to_string(&record.state).map_err(|e| CoreError::Store(e.to_string()))?;
        let conn = self.conn.lock().map_err(|e| CoreError::Store(e.to_string()))?;
        conn.execute(
            "INSERT INTO transfer_journal
                (id, bookmark_id, direction, state, local_path, remote_path, total_bytes, transferred_bytes, error, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET
                state = excluded.state,
                total_bytes = excluded.total_bytes,
                transferred_bytes = excluded.transferred_bytes,
                error = excluded.error,
                updated_at = excluded.updated_at",
            params![
                record.id.to_string(),
                record.bookmark_id.map(|u| u.to_string()),
                dir_str,
                state_str,
                record.local_path.to_string_lossy().to_string(),
                record.remote_path.as_str(),
                record.total_bytes as i64,
                record.transferred_bytes as i64,
                record.error,
                record.created_at.to_rfc3339(),
                record.updated_at.to_rfc3339(),
            ],
        )
        .map_err(sql_err)?;
        Ok(())
    }

    pub fn list_transfers(&self, only_resumable: bool) -> CoreResult<Vec<TransferRecord>> {
        let conn = self.conn.lock().map_err(|e| CoreError::Store(e.to_string()))?;
        let sql = if only_resumable {
            "SELECT id, bookmark_id, direction, state, local_path, remote_path, total_bytes, transferred_bytes, error, created_at, updated_at
             FROM transfer_journal
             WHERE state IN ('\"queued\"', '\"running\"', '\"paused\"', '\"failed\"')
             ORDER BY updated_at DESC"
        } else {
            "SELECT id, bookmark_id, direction, state, local_path, remote_path, total_bytes, transferred_bytes, error, created_at, updated_at
             FROM transfer_journal
             ORDER BY updated_at DESC"
        };
        let mut stmt = conn.prepare(sql).map_err(sql_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, i64>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, String>(9)?,
                    row.get::<_, String>(10)?,
                ))
            })
            .map_err(sql_err)?;

        let mut out = Vec::new();
        for row in rows {
            let (
                id_s,
                bm_s,
                dir_s,
                state_s,
                local_s,
                remote_s,
                total,
                transferred,
                err,
                created_s,
                updated_s,
            ) = row.map_err(sql_err)?;
            let id = Uuid::parse_str(&id_s).map_err(|e| CoreError::Store(e.to_string()))?;
            let bookmark_id = bm_s
                .as_deref()
                .map(Uuid::parse_str)
                .transpose()
                .map_err(|e| CoreError::Store(e.to_string()))?;
            let direction: TransferDirection =
                serde_json::from_str(&dir_s).map_err(|e| CoreError::Store(e.to_string()))?;
            let state: TransferState =
                serde_json::from_str(&state_s).map_err(|e| CoreError::Store(e.to_string()))?;
            let created_at = DateTime::parse_from_rfc3339(&created_s)
                .map_err(|e| CoreError::Store(e.to_string()))?
                .with_timezone(&Utc);
            let updated_at = DateTime::parse_from_rfc3339(&updated_s)
                .map_err(|e| CoreError::Store(e.to_string()))?
                .with_timezone(&Utc);
            out.push(TransferRecord {
                id,
                bookmark_id,
                direction,
                state,
                local_path: local_s.into(),
                remote_path: RemotePath::new(remote_s),
                total_bytes: total.max(0) as u64,
                transferred_bytes: transferred.max(0) as u64,
                error: err,
                created_at,
                updated_at,
            });
        }
        Ok(out)
    }

    pub fn get_transfer(&self, id: TransferId) -> CoreResult<Option<TransferRecord>> {
        Ok(self
            .list_transfers(false)?
            .into_iter()
            .find(|t| t.id == id))
    }

    pub fn record_history(
        &self,
        bookmark_id: Option<Uuid>,
        host: &str,
        port: u16,
        username: &str,
        remote_path: &RemotePath,
    ) -> CoreResult<()> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().map_err(|e| CoreError::Store(e.to_string()))?;
        conn.execute(
            "INSERT INTO history (bookmark_id, host, port, username, remote_path, visited_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                bookmark_id.map(|u| u.to_string()),
                host,
                i64::from(port),
                username,
                remote_path.as_str(),
                now
            ],
        )
        .map_err(sql_err)?;
        Ok(())
    }

    pub fn recent_history(&self, limit: usize) -> CoreResult<Vec<HistoryEntry>> {
        let conn = self.conn.lock().map_err(|e| CoreError::Store(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT id, bookmark_id, host, port, username, remote_path, visited_at
                 FROM history ORDER BY id DESC LIMIT ?1",
            )
            .map_err(sql_err)?;
        let rows = stmt
            .query_map(params![limit as i64], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                ))
            })
            .map_err(sql_err)?;
        let mut out = Vec::new();
        for row in rows {
            let (id, bm_s, host, port, username, remote_s, visited_s) = row.map_err(sql_err)?;
            let bookmark_id = bm_s
                .as_deref()
                .map(Uuid::parse_str)
                .transpose()
                .map_err(|e| CoreError::Store(e.to_string()))?;
            let visited_at = DateTime::parse_from_rfc3339(&visited_s)
                .map_err(|e| CoreError::Store(e.to_string()))?
                .with_timezone(&Utc);
            out.push(HistoryEntry {
                id,
                bookmark_id,
                host,
                port: port as u16,
                username,
                remote_path: RemotePath::new(remote_s),
                visited_at,
            });
        }
        Ok(out)
    }
}

fn sql_err(err: rusqlite::Error) -> CoreError {
    CoreError::Store(err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bookmark_crud_and_search() {
        let store = AppStore::open_in_memory().unwrap();
        let mut p1 = SftpProfile::new("prod.example.com");
        p1.nickname = "Production Web".into();
        p1.port = Some(2222);
        p1.username = Some("deploy".into());
        p1.tags = vec!["prod".into(), "web".into()];

        store.upsert_bookmark(&p1).unwrap();
        let loaded = store.get_bookmark(p1.id).unwrap().unwrap();
        assert_eq!(loaded.host, "prod.example.com");
        assert_eq!(loaded.port, Some(2222));

        assert_eq!(store.search_bookmarks("web").unwrap().len(), 1);
        assert!(store.find_bookmark_by_name("Production Web").unwrap().is_some());
        assert!(store.delete_bookmark(p1.id).unwrap());
        assert!(store.get_bookmark(p1.id).unwrap().is_none());
    }

    #[test]
    fn transfer_journal_persists_resumable() {
        let store = AppStore::open_in_memory().unwrap();
        let now = Utc::now();
        let rec = TransferRecord {
            id: Uuid::new_v4(),
            bookmark_id: None,
            direction: TransferDirection::Download,
            state: TransferState::Paused,
            local_path: "/tmp/file.bin".into(),
            remote_path: RemotePath::new("/data/file.bin"),
            total_bytes: 1024,
            transferred_bytes: 512,
            error: None,
            created_at: now,
            updated_at: now,
        };
        store.upsert_transfer(&rec).unwrap();
        let resumable = store.list_transfers(true).unwrap();
        assert_eq!(resumable.len(), 1);
        assert_eq!(resumable[0].transferred_bytes, 512);
    }
}
