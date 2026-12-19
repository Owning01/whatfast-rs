//! Abrir la base, leer y escribir con una conexion y el estado clave-valor.

use super::*;

impl Store {
    /// Opens (creating if needed) the profile's chats.db.
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        // The Go sidecar waited five seconds on a busy database instead of
        // failing a write; the repair passes can overlap a long history batch.
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        // The page cache serves the history and the search from memory, and
        // the mmap lets SQLite read the pages without a syscall per page. The
        // limits are per connection; 32 MiB of cache is enough for the pages
        // that a chat or a search touches, and 128 MiB of mapping does not
        // reserve physical memory until a page is read.
        conn.execute_batch(
            "PRAGMA temp_store=MEMORY;
             PRAGMA cache_size=-32768;
             PRAGMA mmap_size=134217728;",
        )?;
        conn.execute_batch(SCHEMA)?;
        // The search index follows the table with triggers; it is created
        // before the migrations so a delete of an old row keeps it in sync.
        conn.execute_batch(SEARCH_INDEX)?;
        // The poll key material arrived after the table: profiles created by
        // older builds lack the columns, and SQLite has no ADD COLUMN IF NOT
        // EXISTS, so a duplicate-column error just means the column is there.
        for ddl in [
            "ALTER TABLE polls ADD COLUMN creator_jid TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE polls ADD COLUMN message_secret BLOB NOT NULL DEFAULT x''",
            "ALTER TABLE messages ADD COLUMN is_zap INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE messages ADD COLUMN expires_at_ms INTEGER NOT NULL DEFAULT 0",
        ] {
            if let Err(error) = conn.execute_batch(ddl)
                && !error.to_string().contains("duplicate column name")
            {
                return Err(error);
            }
        }
        // Version 3 folds the two halves of an HD upload into one message.
        // The rows of older builds painted the same photo or video twice.
        let version: i64 =
            conn.query_row("SELECT version FROM schema_version LIMIT 1", [], |row| {
                row.get(0)
            })?;
        if version < 3 {
            let tx = conn.unchecked_transaction()?;
            dedupe_hd_uploads(&tx)?;
            tx.execute("UPDATE schema_version SET version=3", [])?;
            tx.commit()?;
        }
        // Version 4 adds the trigram index of the search. The rows that are
        // already there are indexed once; from then on the triggers keep it.
        if version < 4 {
            let tx = conn.unchecked_transaction()?;
            tx.execute(
                "INSERT INTO messages_fts(messages_fts) VALUES('rebuild')",
                [],
            )?;
            tx.execute("UPDATE schema_version SET version=4", [])?;
            tx.commit()?;
        }
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            readers: Arc::new(Readers {
                connections: open_readers(path, READERS)?,
                next: AtomicUsize::new(0),
            }),
        })
    }

    /// Runs periodic SQLite maintenance: updates planner statistics (`PRAGMA optimize`),
    /// truncates the WAL file, and compacts free pages (`VACUUM`) when `compact` is
    /// requested or the freelist grows beyond 1,024 pages.
    pub fn maintain(&self, compact: bool) -> rusqlite::Result<()> {
        let conn = self.conn.lock().expect("store lock");
        conn.execute_batch("PRAGMA optimize;")?;
        let freelist: i64 = conn
            .query_row("PRAGMA freelist_count;", [], |row| row.get(0))
            .unwrap_or(0);
        if compact || freelist > 1024 {
            conn.execute_batch("VACUUM;")?;
        }
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    /// Runs one write closure atomically; the connection is locked for its
    /// duration, so a write never interleaves with a read.
    pub fn write<T>(
        &self,
        work: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> rusqlite::Result<T> {
        let conn = self.conn.lock().expect("store lock");
        let tx = conn.unchecked_transaction()?;
        let value = work(&tx)?;
        tx.commit()?;
        Ok(value)
    }

    /// Runs one read closure on one of the read-only connections.
    ///
    /// The readers take turns: two pages of history do not queue behind the
    /// same mutex, and a read never waits for the writer's lock. A read that
    /// arrives while a write holds the writer still sees the last committed
    /// state, which is what SQLite promises in WAL mode.
    pub fn read<T>(
        &self,
        work: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> rusqlite::Result<T> {
        let readers = &self.readers.connections;
        let index = self.readers.next.fetch_add(1, Ordering::Relaxed) % readers.len();
        let conn = readers[index].lock().expect("reader lock");
        work(&conn)
    }

    pub fn meta_get(&self, key: &str) -> rusqlite::Result<Option<String>> {
        self.read(|conn| {
            conn.query_row(
                "SELECT value FROM sync_state WHERE key=?1",
                params![key],
                |row| row.get(0),
            )
            .optional()
        })
    }

    pub fn meta_set(&self, key: &str, value: &str) -> rusqlite::Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO sync_state(key,value) VALUES(?1,?2)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![key, value],
            )?;
            Ok(())
        })
    }

    /// Forgets where the downloaded files were: the cache was cleaned, and a
    /// row that still points at a file that is gone would never fetch it
    /// again. The keys and the direct paths stay, because they are what the
    /// next download needs.
    pub fn clear_media_paths(&self) -> rusqlite::Result<usize> {
        self.write(|conn| {
            conn.execute(
                "UPDATE messages SET image_local_path='', media_local_path=''
                 WHERE image_local_path<>'' OR media_local_path<>''",
                [],
            )
        })
    }

    /// The local health, the Go `IntegrityStatus`: the SQLite check, the
    /// inbound journal and the derived chat summaries.
    pub fn integrity_status(&self) -> rusqlite::Result<IntegrityStatusData> {
        self.read(|conn| {
            let quick: String = conn.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
            let mut status = IntegrityStatusData {
                database_ok: quick == "ok",
                detail: quick,
                ..Default::default()
            };
            let (pending, failed, oldest): (i64, i64, Option<i64>) = conn.query_row(
                "SELECT count(*),coalesce(sum(failed),0),min(created_at) FROM (
                   SELECT attempts>0 AS failed,created_at FROM inbound_messages
                   UNION ALL
                   SELECT attempts>0,created_at FROM inbound_events)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            status.pending_inbound = pending.max(0) as u64;
            status.failed_inbound = failed.max(0) as u64;
            status.oldest_pending_at = oldest.unwrap_or(0);
            let stored: Option<(i64, i64)> = conn
                .query_row(
                    "SELECT last_message_persisted_at,last_reconciliation_at
                     FROM storage_health WHERE singleton=1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            if let Some((persisted, reconciled)) = stored {
                status.last_message_persisted_at = persisted;
                status.last_reconciliation_at = reconciled;
            }
            status.inconsistent_chats = conn
                .query_row(
                    "SELECT count(*) FROM chats c WHERE
                       c.last_message_id<>COALESCE((SELECT id FROM messages WHERE chat_jid=c.jid AND kind<>'reaction' ORDER BY timestamp DESC,id DESC LIMIT 1),'')
                       OR c.last_message_text<>COALESCE((SELECT text FROM messages WHERE chat_jid=c.jid AND kind<>'reaction' ORDER BY timestamp DESC,id DESC LIMIT 1),'')
                       OR c.last_message_at<>COALESCE((SELECT timestamp FROM messages WHERE chat_jid=c.jid AND kind<>'reaction' ORDER BY timestamp DESC,id DESC LIMIT 1),0)
                       OR c.unread_count<>(SELECT count(*) FROM messages WHERE chat_jid=c.jid AND kind<>'reaction' AND unread=1)",
                    [],
                    |row| row.get::<_, i64>(0),
                )?
                .max(0) as u64;
            if status.database_ok && status.inconsistent_chats == 0 {
                status.detail = "Local database and derived chat state are consistent".into();
            } else if status.database_ok {
                status.detail =
                    format!("{} chat summaries need repair", status.inconsistent_chats);
            }
            Ok(status)
        })
    }

    /// Rebuilds the derived chat summaries from the message rows and stamps
    /// the repair, the Go `RepairDerivedState` minus the FTS rebuild: this
    /// port searches with trigram LIKE, it keeps no `message_search` table.
    pub fn repair_local_cache(&self) -> rusqlite::Result<IntegrityStatusData> {
        self.write(|conn| {
            conn.execute(
                "UPDATE chats SET
                   last_message_id=COALESCE((SELECT id FROM messages WHERE chat_jid=chats.jid AND kind<>'reaction' ORDER BY timestamp DESC,id DESC LIMIT 1),''),
                   last_message_text=COALESCE((SELECT text FROM messages WHERE chat_jid=chats.jid AND kind<>'reaction' ORDER BY timestamp DESC,id DESC LIMIT 1),''),
                   last_message_at=COALESCE((SELECT timestamp FROM messages WHERE chat_jid=chats.jid AND kind<>'reaction' ORDER BY timestamp DESC,id DESC LIMIT 1),0),
                   unread_count=(SELECT count(*) FROM messages WHERE chat_jid=chats.jid AND kind<>'reaction' AND unread=1)",
                [],
            )?;
            // A resync or a later event often stores the row whose write
            // failed. The journal records failures, not a second copy: clear
            // the rows that are now in the real tables so the integrity panel
            // goes back to zero instead of showing a permanent backlog.
            conn.execute(
                "DELETE FROM inbound_messages WHERE EXISTS (
                   SELECT 1 FROM messages
                   WHERE messages.id=inbound_messages.message_id
                     AND messages.chat_jid=inbound_messages.chat_jid)",
                [],
            )?;
            conn.execute(
                "DELETE FROM inbound_events WHERE event_kind='reaction' AND EXISTS (
                   SELECT 1 FROM reactions
                   WHERE reactions.chat_jid=inbound_events.chat_jid
                     AND reactions.message_id=inbound_events.entity_id)",
                [],
            )?;
            conn.execute(
                "INSERT INTO storage_health(singleton,last_reconciliation_at) VALUES(1,?1)
                 ON CONFLICT(singleton) DO UPDATE SET last_reconciliation_at=excluded.last_reconciliation_at",
                params![now_ms()],
            )?;
            Ok(())
        })?;
        self.integrity_status()
    }
}
