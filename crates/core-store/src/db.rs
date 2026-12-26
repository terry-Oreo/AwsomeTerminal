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
    pub protocol: Option<core_model::ProtocolKind>,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub remote_path: RemotePath,
    pub visited_at: DateTime<Utc>,
}

#[derive(Default)]
pub struct BookmarkGroups {
    pub names: Vec<(i64, String)>,
    pub members: std::collections::HashMap<Uuid, i64>,
}

/// SQLite-backed persistence for bookmarks, transfer journal, and connection history.
pub struct AppStore {
    conn: Mutex<Connection>,
}

fn checked_group_name(name: &str) -> CoreResult<&str> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 32 || name.chars().any(char::is_control) {
        return Err(CoreError::Config("Invalid group name".into()));
    }
    Ok(name)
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

            CREATE TABLE IF NOT EXISTS bookmark_groups (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL UNIQUE COLLATE NOCASE
            );
            CREATE TABLE IF NOT EXISTS bookmark_members (
                bookmark_id TEXT PRIMARY KEY REFERENCES bookmarks(id) ON DELETE CASCADE,
                group_id INTEGER NOT NULL REFERENCES bookmark_groups(id) ON DELETE CASCADE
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
                protocol TEXT,
                host TEXT NOT NULL,
                port INTEGER NOT NULL,
                username TEXT NOT NULL,
                remote_path TEXT NOT NULL,
                visited_at TEXT NOT NULL
            );
            ",
        )
        .map_err(sql_err)?;
        // Existing entries have no reliable protocol, even on port 22.
        if !conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM pragma_table_info('history') WHERE name='protocol')",
                [],
                |row| row.get::<_, bool>(0),
            )
            .map_err(sql_err)?
        {
            conn.execute_batch("ALTER TABLE history ADD COLUMN protocol TEXT")
                .map_err(sql_err)?;
        }

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn upsert_bookmark(&self, profile: &SftpProfile) -> CoreResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
        Self::write_bookmark(&conn, profile)
    }

    pub fn save_grouped_bookmark(
        &self,
        profile: &SftpProfile,
        group: Option<i64>,
    ) -> CoreResult<()> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
        let tx = conn.transaction().map_err(sql_err)?;
        Self::write_bookmark(&tx, profile)?;
        let id = profile.id.to_string();
        tx.execute("DELETE FROM bookmark_members WHERE bookmark_id=?1", [&id])
            .map_err(sql_err)?;
        if let Some(group) = group {
            tx.execute(
                "INSERT INTO bookmark_members (bookmark_id,group_id) VALUES (?1,?2)",
                params![id, group],
            )
            .map_err(sql_err)?;
        }
        tx.commit().map_err(sql_err)
    }

    /// Import new profiles and group membership together. Never overwrite an existing ID.
    pub fn import_bookmarks(&self, rows: &[(SftpProfile, Option<String>)]) -> CoreResult<()> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
        let tx = conn.transaction().map_err(sql_err)?;
        for (profile, group) in rows {
            let id = profile.id.to_string();
            if tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM bookmarks WHERE id=?1)",
                    [&id],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(sql_err)?
            {
                return Err(CoreError::Store("Bookmark already exists".into()));
            }
            Self::write_bookmark(&tx, profile)?;
            if let Some(name) = group {
                let name = checked_group_name(name)?;
                tx.execute(
                    "INSERT INTO bookmark_groups(name) VALUES (?1) ON CONFLICT(name) DO NOTHING",
                    [name],
                )
                .map_err(sql_err)?;
                tx.execute(
                    "INSERT INTO bookmark_members (bookmark_id, group_id)
                            SELECT ?1, id FROM bookmark_groups WHERE name=?2",
                    params![id, name],
                )
                .map_err(sql_err)?;
            }
        }
        tx.commit().map_err(sql_err)
    }

    pub fn bookmark_groups(&self) -> CoreResult<BookmarkGroups> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
        let mut groups = BookmarkGroups::default();
        let mut stmt = conn
            .prepare(
                "SELECT g.id,g.name,m.bookmark_id FROM bookmark_groups g
            LEFT JOIN bookmark_members m ON m.group_id=g.id ORDER BY g.name COLLATE NOCASE",
            )
            .map_err(sql_err)?;
        let mut rows = stmt.query([]).map_err(sql_err)?;
        while let Some(row) = rows.next().map_err(sql_err)? {
            let id = row.get(0).map_err(sql_err)?;
            if groups.names.last().is_none_or(|(last, _)| *last != id) {
                groups.names.push((id, row.get(1).map_err(sql_err)?));
            }
            if let Some(key) = row.get::<_, Option<String>>(2).map_err(sql_err)? {
                groups.members.insert(
                    Uuid::parse_str(&key).map_err(|e| CoreError::Store(e.to_string()))?,
                    id,
                );
            }
        }
        Ok(groups)
    }

    pub fn save_group(&self, id: Option<i64>, name: &str) -> CoreResult<i64> {
        let name = checked_group_name(name)?;
        let conn = self
            .conn
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
        if let Some(id) = id {
            if conn
                .execute(
                    "UPDATE bookmark_groups SET name=?1 WHERE id=?2",
                    params![name, id],
                )
                .map_err(sql_err)?
                == 0
            {
                return Err(CoreError::Store("Group no longer exists".into()));
            }
            Ok(id)
        } else {
            conn.execute("INSERT INTO bookmark_groups(name) VALUES (?1)", [name])
                .map_err(sql_err)?;
            Ok(conn.last_insert_rowid())
        }
    }

    pub fn delete_group(&self, id: i64) -> CoreResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
        conn.execute("DELETE FROM bookmark_groups WHERE id=?1", [id])
            .map_err(sql_err)?;
        Ok(())
    }

    fn write_bookmark(conn: &Connection, profile: &SftpProfile) -> CoreResult<()> {
        let payload = serde_json::to_string(profile)
            .map_err(|e| CoreError::Store(format!("serialize bookmark: {e}")))?;
        let now = Utc::now().to_rfc3339();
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
        let conn = self
            .conn
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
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
        let conn = self
            .conn
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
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
        let conn = self
            .conn
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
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
        let conn = self
            .conn
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
        let changed = conn
            .execute(
                "DELETE FROM bookmarks WHERE id = ?1",
                params![id.to_string()],
            )
            .map_err(sql_err)?;
        Ok(changed > 0)
    }

    pub fn upsert_transfer(&self, record: &TransferRecord) -> CoreResult<()> {
        let dir_str = serde_json::to_string(&record.direction)
            .map_err(|e| CoreError::Store(e.to_string()))?;
        let state_str =
            serde_json::to_string(&record.state).map_err(|e| CoreError::Store(e.to_string()))?;
        let conn = self
            .conn
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
        conn.execute(
            "INSERT INTO transfer_journal
                (id, bookmark_id, direction, state, local_path, remote_path, total_bytes, transferred_bytes, error, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET
                bookmark_id = excluded.bookmark_id,
                state = excluded.state,
                local_path = excluded.local_path,
                remote_path = excluded.remote_path,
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

    pub fn retire_interrupted(&self, id: TransferId) -> CoreResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
        conn.execute(
            r#"DELETE FROM transfer_journal WHERE id = ?1 AND state != '"completed"'"#,
            params![id.to_string()],
        )
        .map_err(sql_err)?;
        Ok(())
    }

    pub fn list_transfers(&self, only_resumable: bool) -> CoreResult<Vec<TransferRecord>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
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
        Ok(self.list_transfers(false)?.into_iter().find(|t| t.id == id))
    }

    pub fn record_history(
        &self,
        bookmark_id: Option<Uuid>,
        host: &str,
        port: u16,
        username: &str,
        remote_path: &RemotePath,
    ) -> CoreResult<()> {
        self.record_visit(bookmark_id, None, host, port, username, remote_path)
    }

    pub fn record_profile_history(
        &self,
        profile: &SftpProfile,
        remote_path: &RemotePath,
    ) -> CoreResult<()> {
        // An S3 username may be an access key ID. History needs only the endpoint.
        let username = if profile.is_s3() {
            ""
        } else {
            profile.username.as_deref().unwrap_or_default()
        };
        self.record_visit(
            Some(profile.id),
            Some(profile.protocol),
            &profile.host,
            profile.effective_port(),
            username,
            remote_path,
        )
    }

    fn record_visit(
        &self,
        bookmark_id: Option<Uuid>,
        protocol: Option<core_model::ProtocolKind>,
        host: &str,
        port: u16,
        username: &str,
        remote_path: &RemotePath,
    ) -> CoreResult<()> {
        let protocol = protocol
            .map(|p| serde_json::to_string(&p))
            .transpose()
            .map_err(|e| CoreError::Store(e.to_string()))?;
        let now = Utc::now().to_rfc3339();
        let conn = self
            .conn
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
        conn.execute(
            "INSERT INTO history (bookmark_id, host, port, username, remote_path, visited_at, protocol)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                bookmark_id.map(|u| u.to_string()),
                host,
                i64::from(port),
                username,
                remote_path.as_str(),
                now,
                protocol
            ],
        )
        .map_err(sql_err)?;
        Ok(())
    }

    /// Forget every occurrence of one displayed endpoint, preserving other accounts.
    pub fn forget_history(&self, id: i64) -> CoreResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
        conn.execute(
            "DELETE FROM history WHERE (host, port, username, IFNULL(protocol,'')) IN
                     (SELECT host, port, username, IFNULL(protocol,'') FROM history WHERE id=?1)",
            [id],
        )
        .map_err(sql_err)?;
        Ok(())
    }

    pub fn clear_history(&self) -> CoreResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
        conn.execute("DELETE FROM history", []).map_err(sql_err)?;
        Ok(())
    }

    pub fn recent_history(&self, limit: usize) -> CoreResult<Vec<HistoryEntry>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| CoreError::Store(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT id, bookmark_id, host, port, username, remote_path, visited_at, protocol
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
                    row.get::<_, Option<String>>(7)?,
                ))
            })
            .map_err(sql_err)?;
        let mut out = Vec::new();
        for row in rows {
            let (id, bm_s, host, port, username, remote_s, visited_s, protocol) =
                row.map_err(sql_err)?;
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
                protocol: protocol.and_then(|s| serde_json::from_str(&s).ok()),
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
    fn history_migrates_without_guessing_protocol_or_exposing_access_keys() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE history(id INTEGER PRIMARY KEY, bookmark_id TEXT, host TEXT, port INTEGER, username TEXT, remote_path TEXT, visited_at TEXT);").unwrap();
        let store = AppStore::from_connection(db).unwrap();
        let root = RemotePath::root();
        store
            .record_history(None, "host", 22, "user", &root)
            .unwrap();
        let mut profile = SftpProfile::new("host");
        for user in ["alice", "bob", "alice"] {
            profile.username = Some(user.into());
            store.record_profile_history(&profile, &root).unwrap();
        }
        let visits = store.recent_history(10).unwrap();
        assert_eq!(visits[0].protocol, Some(core_model::ProtocolKind::Sftp));
        assert_eq!(visits[3].protocol, None);
        store.forget_history(visits[0].id).unwrap();
        let remaining = store.recent_history(10).unwrap();
        assert_eq!(remaining.len(), 2);
        assert_eq!(remaining[0].username, "bob");
        let mut s3 = SftpProfile::new_s3("objects");
        s3.username = Some("private-key".into());
        store.record_profile_history(&s3, &root).unwrap();
        assert!(store.recent_history(1).unwrap()[0].username.is_empty());
        store.clear_history().unwrap();
        assert!(store.recent_history(10).unwrap().is_empty());
    }

    #[test]
    fn group_lifecycle_preserves_bookmarks_and_existing_tags() {
        let store = AppStore::open_in_memory().unwrap();
        let mut p = SftpProfile::new("lab");
        p.tags.push("existing".into());
        store.upsert_bookmark(&p).unwrap();
        assert!(store.bookmark_groups().unwrap().members.is_empty());
        let id = store.save_group(None, "  Lab ").unwrap();
        assert!(store.save_group(None, "lab").is_err());
        assert!(store.save_group(None, " ").is_err());
        let bucket = SftpProfile::new_s3("test.invalid");
        store.save_grouped_bookmark(&p, Some(id)).unwrap();
        store.save_grouped_bookmark(&bucket, Some(id)).unwrap();
        store.save_group(Some(id), "测试").unwrap();
        let groups = store.bookmark_groups().unwrap();
        assert_eq!(groups.names, vec![(id, "测试".to_owned())]);
        assert_eq!(groups.members.len(), 2);
        store.save_grouped_bookmark(&bucket, None).unwrap();
        assert_eq!(store.bookmark_groups().unwrap().members.len(), 1);
        store.delete_group(id).unwrap();
        let mut stale = p.clone();
        stale.host = "changed".into();
        assert!(store.save_grouped_bookmark(&stale, Some(id)).is_err());
        assert!(store.bookmark_groups().unwrap().members.is_empty());
        assert_eq!(store.get_bookmark(p.id).unwrap(), Some(p));
        assert_eq!(store.get_bookmark(bucket.id).unwrap(), Some(bucket));
    }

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
        assert!(
            store
                .find_bookmark_by_name("Production Web")
                .unwrap()
                .is_some()
        );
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

    #[test]
    fn s3_bookmark_and_legacy_sftp_row_round_trip() {
        let store = AppStore::open_in_memory().unwrap();
        let mut s3_bm = SftpProfile::new_s3("obs.example.com");
        s3_bm.nickname = "Legacy OBS".into();
        s3_bm.port = Some(8443);
        s3_bm.username = Some("AKIAOLD".into());
        let mut s3_opts = core_model::S3Options::default();
        s3_opts.signature_version = core_model::S3SignatureVersion::V2;
        s3_opts.list_api_version = core_model::S3ListApiVersion::V1;
        s3_bm.s3 = Some(s3_opts);
        store.upsert_bookmark(&s3_bm).unwrap();

        let loaded = store.get_bookmark(s3_bm.id).unwrap().unwrap();
        assert!(loaded.is_s3());
        assert_eq!(
            loaded.s3_options().signature_version,
            core_model::S3SignatureVersion::V2
        );
        assert_eq!(
            loaded.s3_options().list_api_version,
            core_model::S3ListApiVersion::V1
        );
        assert_eq!(loaded.effective_port(), 8443);

        // Simulate legacy SFTP JSON stored before protocol/s3 fields existed
        let legacy_id = Uuid::new_v4();
        let legacy_json = serde_json::json!({
            "id": legacy_id,
            "nickname": "OldSftp",
            "host": "old.example.com",
            "port": 22,
            "username": "ops",
            "default_path": null,
            "identity_file": null,
            "use_ssh_config": true,
            "use_ssh_agent": true,
            "identities_only": false,
            "proxy_jump": null,
            "proxy_command": null,
            "preferred_auths": [],
            "known_hosts_path": null,
            "ssh_config_path": null,
            "connect_timeout_secs": 20,
            "keepalive_interval_secs": 15,
            "max_connections": 4,
            "pipeline_depth": 32,
            "chunk_size": 65536,
            "bandwidth_limit_up_bps": null,
            "bandwidth_limit_down_bps": null,
            "follow_symlinks": true,
            "preserve_permissions": true,
            "preserve_timestamps": true,
            "notes": null,
            "tags": []
        })
        .to_string();
        store
            .conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO bookmarks (id, nickname, host, port, username, payload_json, updated_at)
                 VALUES (?1, 'OldSftp', 'old.example.com', 22, 'ops', ?2, '2026-01-01T00:00:00Z')",
                params![legacy_id.to_string(), legacy_json],
            )
            .unwrap();

        let old_loaded = store.get_bookmark(legacy_id).unwrap().unwrap();
        assert_eq!(old_loaded.protocol, core_model::ProtocolKind::Sftp);
        assert!(!old_loaded.is_s3());
    }
}
