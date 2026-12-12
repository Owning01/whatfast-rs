//! `agents.db`: the shared database of the profile.
//!
//! The tables the profile carries: `agents` (one row per connected harness,
//! with its grant and the hash of its token), `drafts` (what the agent
//! proposes and the user approves), `schedules` (the automations),
//! `agent_calls` (one row per tool call, so the user can read what the agent
//! did) and the three of the automatic replies: `autoreply_config`,
//! `autoreply_rules` and `autoreply_log`.
//!
//! The token never reaches the table: `agents` keeps its SHA-256 and the
//! comparison is constant time. The file lives next to `chats.db` in the
//! profile, and the first release that opens it creates it.

use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, params};
use sha2::{Digest, Sha256};

use crate::{
    autoreply::{AutoReplyConfig, AutoReplyRule, AutoReplyScope, AwaySchedule, MatchMode},
    grant::{ChatFilter, Grant, Scope, Window},
};

/// The schema. Every statement is `IF NOT EXISTS`: the file is created the
/// first time the sidecar opens it and it is never migrated by hand.
const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS agents (
    id TEXT PRIMARY KEY,
    client TEXT NOT NULL,
    scope TEXT NOT NULL,
    chats TEXT NOT NULL,
    per_hour INTEGER NOT NULL,
    window TEXT,
    humanize INTEGER NOT NULL DEFAULT 1,
    token_hash TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    revoked_ms INTEGER
);
CREATE TABLE IF NOT EXISTS drafts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    agent_id TEXT NOT NULL,
    chat_id TEXT NOT NULL,
    reply_to TEXT,
    text TEXT NOT NULL,
    reason TEXT,
    confidence REAL,
    state TEXT NOT NULL,
    at_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS drafts_state ON drafts (state, at_ms DESC);
CREATE TABLE IF NOT EXISTS schedules (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    agent_id TEXT NOT NULL,
    chat_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('once','cron')),
    at_ms INTEGER,
    cron TEXT,
    prompt TEXT NOT NULL,
    output TEXT NOT NULL CHECK (output IN ('draft','send','read')),
    window TEXT,
    next_at_ms INTEGER,
    paused INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS agent_calls (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at_ms INTEGER NOT NULL,
    agent_id TEXT NOT NULL,
    tool TEXT NOT NULL,
    chat_id TEXT,
    ok INTEGER NOT NULL,
    ms INTEGER NOT NULL,
    bytes INTEGER NOT NULL,
    detail TEXT
);
CREATE INDEX IF NOT EXISTS agent_calls_at ON agent_calls (agent_id, at_ms DESC);
CREATE TABLE IF NOT EXISTS autoreply_config (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    enabled INTEGER NOT NULL DEFAULT 0,
    scope TEXT NOT NULL DEFAULT 'direct',
    chosen_chats TEXT NOT NULL DEFAULT '[]',
    skip_archived INTEGER NOT NULL DEFAULT 1,
    skip_muted INTEGER NOT NULL DEFAULT 1,
    away_enabled INTEGER NOT NULL DEFAULT 0,
    away_message TEXT NOT NULL DEFAULT '',
    away_schedule TEXT NOT NULL DEFAULT 'always',
    away_window TEXT NOT NULL DEFAULT '09:00-18:00',
    away_cooldown_secs INTEGER NOT NULL DEFAULT 21600,
    delay_secs INTEGER NOT NULL DEFAULT 2,
    quote_reply INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE IF NOT EXISTS autoreply_rules (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    enabled INTEGER NOT NULL DEFAULT 1,
    priority INTEGER NOT NULL DEFAULT 0,
    name TEXT NOT NULL DEFAULT '',
    triggers TEXT NOT NULL,
    match_mode TEXT NOT NULL DEFAULT 'contains',
    reply_text TEXT NOT NULL,
    cooldown_secs INTEGER NOT NULL DEFAULT 300,
    created_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS autoreply_log (
    chat_id TEXT NOT NULL,
    rule_key TEXT NOT NULL,
    last_sent_ms INTEGER NOT NULL,
    PRIMARY KEY (chat_id, rule_key)
);
"#;

/// The number of calls kept: the log is for the user to read, not an archive.
const CALLS_KEPT: i64 = 5_000;

/// One connected agent, as the table keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentRow {
    /// The id of the harness: `claude-code`, `codex`.
    pub id: String,
    /// The client it was connected with, when it differs from the id.
    pub client: String,
    /// What it may do, where and when.
    pub grant: Grant,
    /// When it was connected.
    pub created_ms: i64,
    /// When the user disconnected it; a revoked agent cannot come back.
    pub revoked_ms: Option<i64>,
}

impl AgentRow {
    /// Whether the agent still answers.
    pub fn live(&self) -> bool {
        self.revoked_ms.is_none()
    }
}

/// Where a draft is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftState {
    /// The agent wrote it and waits for the user.
    Proposed,
    /// The user said yes; the next turn sends it.
    Approved,
    /// The send is on its way.
    Sending,
    /// It left.
    Sent,
    /// The send failed; the text stays for a retry.
    Failed,
    /// The user threw it away.
    Discarded,
}

impl DraftState {
    /// The name the table stores.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Proposed => "proposed",
            Self::Approved => "approved",
            Self::Sending => "sending",
            Self::Sent => "sent",
            Self::Failed => "failed",
            Self::Discarded => "discarded",
        }
    }

    /// The state of a stored name.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "proposed" => Some(Self::Proposed),
            "approved" => Some(Self::Approved),
            "sending" => Some(Self::Sending),
            "sent" => Some(Self::Sent),
            "failed" => Some(Self::Failed),
            "discarded" => Some(Self::Discarded),
            _ => None,
        }
    }
    /// Whether `next` is a step this row may take from here. `Sent` and
    /// `Discarded` end the life of a draft; a failed send can be retried.
    pub fn may_advance(self, next: Self) -> bool {
        use DraftState::*;
        matches!(
            (self, next),
            (Proposed, Approved | Discarded)
                | (Approved, Sending | Sent | Failed | Discarded)
                | (Sending, Sent | Failed)
                | (Failed, Approved | Discarded)
        )
    }
}

/// One message the agent proposed for a chat.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    /// The row, `0` before it is inserted.
    pub id: i64,
    /// The agent that wrote it.
    pub agent_id: String,
    /// The chat it goes to.
    pub chat_id: String,
    /// The message it answers, when it is a reply.
    pub reply_to: Option<String>,
    /// The text.
    pub text: String,
    /// Why the agent wrote it, in one line.
    pub reason: Option<String>,
    /// How sure it is, `0` to `1`.
    pub confidence: Option<f64>,
    /// Where it is in its life.
    pub state: DraftState,
    /// When it was written.
    pub at_ms: i64,
}

/// What a scheduled task does when it fires.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    /// It leaves a draft.
    Draft,
    /// It sends.
    Send,
    /// It only reads, for a summary.
    Read,
}

impl Output {
    /// The name the table stores.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Send => "send",
            Self::Read => "read",
        }
    }

    /// The output of a stored name.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "draft" => Some(Self::Draft),
            "send" => Some(Self::Send),
            "read" => Some(Self::Read),
            _ => None,
        }
    }
}

/// Whether a task runs every so often or once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// One instant.
    Once,
    /// A cron.
    Cron,
}

impl Kind {
    /// The name the table stores.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::Cron => "cron",
        }
    }

    /// The kind of a stored name.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "once" => Some(Self::Once),
            "cron" => Some(Self::Cron),
            _ => None,
        }
    }
}

/// One automation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schedule {
    /// The row, `0` before it is inserted.
    pub id: i64,
    /// The agent it runs.
    pub agent_id: String,
    /// The chat it works on.
    pub chat_id: String,
    /// Once or every so often.
    pub kind: Kind,
    /// The instant of a `once` task.
    pub at_ms: Option<i64>,
    /// The expression of a `cron` task.
    pub cron: Option<String>,
    /// What the agent is asked.
    pub prompt: String,
    /// What it does with the answer.
    pub output: Output,
    /// The hours it may fire in.
    pub window: Option<Window>,
    /// The next turn, `None` when it has none left.
    pub next_at_ms: Option<i64>,
    /// Whether the user paused it.
    pub paused: bool,
}

/// One tool call, for the log the user reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    /// The agent that called.
    pub agent_id: String,
    /// The tool: `messages_read`, `message_send`.
    pub tool: String,
    /// The chat it touched, when the tool names one.
    pub chat_id: Option<String>,
    /// Whether it answered.
    pub ok: bool,
    /// How long it took.
    pub ms: i64,
    /// How many bytes the answer had.
    pub bytes: i64,
    /// The error, in one line, when it failed.
    pub detail: Option<String>,
}

/// The readers of the WAL: a read does not wait behind a write.
const READERS: usize = 2;

/// The database of the profile.
#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
    /// The readers of the WAL: a read does not wait behind a write.
    readers: Arc<Readers>,
}

/// The pool of read-only connections.
struct Readers {
    connections: Vec<Mutex<Connection>>,
    /// Which reader takes the next query: the turns keep two reads from
    /// queueing behind the same mutex.
    next: AtomicUsize,
}

impl Readers {
    fn empty() -> Self {
        Self {
            connections: Vec::new(),
            next: AtomicUsize::new(0),
        }
    }
}

/// Opens the read-only connections of the pool.
///
/// The flag also means a bug cannot write through them: the pool is for
/// reads, and the writer owns every change.
fn open_readers(path: &Path, count: usize) -> rusqlite::Result<Vec<Mutex<Connection>>> {
    let mut connections = Vec::with_capacity(count);
    for _ in 0..count {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        // The same wait the writer has: a checkpoint of the WAL can hold a
        // read for a moment.
        conn.busy_timeout(Duration::from_secs(5))?;
        connections.push(Mutex::new(conn));
    }
    Ok(connections)
}

impl Db {
    /// Opens the file, creating it when it does not exist.
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        // The sidecar and the window share the file: WAL keeps a read from
        // waiting on a write.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.execute_batch(SCHEMA)?;
        // A profile created by an earlier build has the table without the
        // later columns; `ALTER TABLE` has no `IF NOT EXISTS`, and the error of
        // a column that is already there is the expected one.
        let _ = conn.execute(
            "ALTER TABLE agents ADD COLUMN humanize INTEGER NOT NULL DEFAULT 1",
            [],
        );
        let readers = open_readers(path, READERS)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            readers: Arc::new(Readers {
                connections: readers,
                next: AtomicUsize::new(0),
            }),
        })
    }

    /// The grant of one agent, read without opening the database for writing.
    ///
    /// The agent server only needs to know how to speak; it does not create the
    /// file, does not migrate it and does not write to it. A missing file, a
    /// missing row or a column of another version answer `None`, and the
    /// caller keeps the prudent defaults.
    pub fn grant_of(path: &Path, agent: &str) -> Option<Grant> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_URI
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .ok()?;
        conn.busy_timeout(Duration::from_millis(500)).ok()?;
        conn.query_row(
            "SELECT scope,chats,per_hour,window,humanize
             FROM agents WHERE id=?1 AND revoked_ms IS NULL",
            params![agent],
            |row| {
                let scope: String = row.get(0)?;
                let chats: String = row.get(1)?;
                let window: Option<String> = row.get(3)?;
                Ok(Grant {
                    scope: Scope::parse(&scope).unwrap_or(Scope::Read),
                    chats: ChatFilter::from_json(&chats),
                    per_hour: row.get(2)?,
                    window: window.as_deref().and_then(Window::parse),
                    humanize: row.get(4).unwrap_or(true),
                })
            },
        )
        .optional()
        .ok()
        .flatten()
    }

    /// The same schema over a database in memory, for the tests.
    pub fn in_memory() -> rusqlite::Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            // One in-memory database cannot be opened twice: the tests read
            // through the writer instead of a pool.
            readers: Arc::new(Readers::empty()),
        })
    }

    /// One write, on its own transaction.
    fn write<T>(
        &self,
        work: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> rusqlite::Result<T> {
        let conn = self.conn.lock().expect("agents lock");
        let tx = conn.unchecked_transaction()?;
        let value = work(&tx)?;
        tx.commit()?;
        Ok(value)
    }

    /// One read: the pool of the WAL takes it, so a write does not hold it.
    fn read<T>(
        &self,
        work: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> rusqlite::Result<T> {
        let readers = &self.readers.connections;
        if readers.is_empty() {
            let conn = self.conn.lock().expect("agents lock");
            return work(&conn);
        }
        let index = self.readers.next.fetch_add(1, Ordering::Relaxed) % readers.len();
        let conn = readers[index].lock().expect("agents reader lock");
        work(&conn)
    }

    /// Connects an agent: the grant, the client and the hash of its token.
    pub fn connect_agent(
        &self,
        id: &str,
        client: &str,
        grant: &Grant,
        token: &str,
        now_ms: i64,
    ) -> rusqlite::Result<()> {
        let chats = grant.chats.to_json();
        let window = grant.window.map(|window| window.to_string());
        let hash = token_hash(token);
        self.write(|conn| {
            conn.execute(
                "INSERT INTO agents(id,client,scope,chats,per_hour,window,humanize,token_hash,created_ms,revoked_ms)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,NULL)
                 ON CONFLICT(id) DO UPDATE SET
                    client=excluded.client,
                    scope=excluded.scope,
                    chats=excluded.chats,
                    per_hour=excluded.per_hour,
                    window=excluded.window,
                    humanize=excluded.humanize,
                    token_hash=excluded.token_hash,
                    revoked_ms=NULL",
                params![
                    id,
                    client,
                    grant.scope.as_str(),
                    chats,
                    grant.per_hour,
                    window,
                    grant.humanize,
                    hash,
                    now_ms
                ],
            )?;
            Ok(())
        })
    }

    /// Changes what an agent may do without touching its token.
    pub fn set_grant(&self, id: &str, grant: &Grant) -> rusqlite::Result<()> {
        let chats = grant.chats.to_json();
        let window = grant.window.map(|window| window.to_string());
        self.write(|conn| {
            conn.execute(
                "UPDATE agents SET scope=?2, chats=?3, per_hour=?4, window=?5, humanize=?6 WHERE id=?1",
                params![
                    id,
                    grant.scope.as_str(),
                    chats,
                    grant.per_hour,
                    window,
                    grant.humanize
                ],
            )?;
            Ok(())
        })
    }

    /// One agent, when it exists.
    pub fn agent(&self, id: &str) -> rusqlite::Result<Option<AgentRow>> {
        self.read(|conn| {
            conn.query_row(
                "SELECT id,client,scope,chats,per_hour,window,humanize,created_ms,revoked_ms
                 FROM agents WHERE id=?1",
                params![id],
                agent_row,
            )
            .optional()
        })
    }

    /// Every agent the profile knows, revoked ones included.
    pub fn agents(&self) -> rusqlite::Result<Vec<AgentRow>> {
        self.read(|conn| {
            let mut statement = conn.prepare(
                "SELECT id,client,scope,chats,per_hour,window,humanize,created_ms,revoked_ms
                 FROM agents ORDER BY created_ms",
            )?;
            let rows = statement.query_map([], agent_row)?;
            rows.collect()
        })
    }

    /// Disconnects an agent: its token stops working.
    pub fn revoke(&self, id: &str, at_ms: i64) -> rusqlite::Result<()> {
        self.write(|conn| {
            conn.execute(
                "UPDATE agents SET revoked_ms=?2 WHERE id=?1 AND revoked_ms IS NULL",
                params![id, at_ms],
            )?;
            Ok(())
        })
    }

    /// Whether the token is the one this agent was given.
    ///
    /// The comparison is over the two digests, byte by byte, so a wrong token
    /// cannot be guessed by timing.
    pub fn authorize(&self, id: &str, token: &str) -> rusqlite::Result<bool> {
        let stored: Option<String> = self.read(|conn| {
            conn.query_row(
                "SELECT token_hash FROM agents WHERE id=?1 AND revoked_ms IS NULL",
                params![id],
                |row| row.get(0),
            )
            .optional()
        })?;
        let Some(stored) = stored else {
            return Ok(false);
        };
        Ok(constant_time_eq(
            stored.as_bytes(),
            token_hash(token).as_bytes(),
        ))
    }

    /// Appends one tool call to the log and keeps the log short.
    pub fn record_call(&self, call: &Call, at_ms: i64) -> rusqlite::Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO agent_calls(at_ms,agent_id,tool,chat_id,ok,ms,bytes,detail)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                params![
                    at_ms,
                    call.agent_id,
                    call.tool,
                    call.chat_id,
                    call.ok,
                    call.ms,
                    call.bytes,
                    call.detail
                ],
            )?;
            conn.execute(
                "DELETE FROM agent_calls WHERE id <= (SELECT MAX(id) FROM agent_calls) - ?1",
                params![CALLS_KEPT],
            )?;
            Ok(())
        })
    }

    /// The calls of one agent, the newest first.
    pub fn calls(&self, agent_id: &str, limit: u32) -> rusqlite::Result<Vec<Call>> {
        self.read(|conn| {
            let mut statement = conn.prepare(
                "SELECT agent_id,tool,chat_id,ok,ms,bytes,detail
                 FROM agent_calls WHERE agent_id=?1 ORDER BY id DESC LIMIT ?2",
            )?;
            let rows = statement.query_map(params![agent_id, limit], |row| {
                Ok(Call {
                    agent_id: row.get(0)?,
                    tool: row.get(1)?,
                    chat_id: row.get(2)?,
                    ok: row.get(3)?,
                    ms: row.get(4)?,
                    bytes: row.get(5)?,
                    detail: row.get(6)?,
                })
            })?;
            rows.collect()
        })
    }

    /// How many messages the agent sent since the instant, which is what the
    /// ceiling of messages per hour counts.
    ///
    /// The names are the ones the serve loop logs for an agent: a text, a
    /// picture and a file are all one message of the ceiling.
    pub fn sends_since(&self, agent_id: &str, since_ms: i64) -> rusqlite::Result<u32> {
        self.read(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM agent_calls
                 WHERE agent_id=?1
                   AND tool IN ('send_text','send_image','send_attachment')
                   AND ok=1 AND at_ms>=?2",
                params![agent_id, since_ms],
                |row| row.get(0),
            )
        })
    }

    /// Saves a draft and returns its row.
    pub fn add_draft(&self, draft: &Draft) -> rusqlite::Result<i64> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO drafts(agent_id,chat_id,reply_to,text,reason,confidence,state,at_ms)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                params![
                    draft.agent_id,
                    draft.chat_id,
                    draft.reply_to,
                    draft.text,
                    draft.reason,
                    draft.confidence,
                    draft.state.as_str(),
                    draft.at_ms
                ],
            )?;
            Ok(conn.last_insert_rowid())
        })
    }

    /// One draft by its row.
    pub fn draft(&self, id: i64) -> rusqlite::Result<Option<Draft>> {
        self.read(|conn| {
            conn.query_row(
                "SELECT id,agent_id,chat_id,reply_to,text,reason,confidence,state,at_ms
                 FROM drafts WHERE id=?1",
                params![id],
                draft_row,
            )
            .optional()
        })
    }

    /// The drafts in one state, the newest first.
    pub fn drafts(&self, state: DraftState, limit: u32) -> rusqlite::Result<Vec<Draft>> {
        self.read(|conn| {
            let mut statement = conn.prepare(
                "SELECT id,agent_id,chat_id,reply_to,text,reason,confidence,state,at_ms
                 FROM drafts WHERE state=?1 ORDER BY id DESC LIMIT ?2",
            )?;
            let rows = statement.query_map(params![state.as_str(), limit], draft_row)?;
            rows.collect()
        })
    }

    /// Moves a draft to its next state, only when the transition is one the
    /// life of a draft allows. `false` means the row is gone or the step is
    /// not legal from its current state.
    pub fn set_draft_state(&self, id: i64, state: DraftState) -> rusqlite::Result<bool> {
        self.write(|conn| {
            let current: Option<String> = conn
                .query_row("SELECT state FROM drafts WHERE id=?1", params![id], |row| {
                    row.get(0)
                })
                .optional()?;
            let Some(current) = current.and_then(|text| DraftState::parse(&text)) else {
                return Ok(false);
            };
            if !current.may_advance(state) {
                tracing::warn!(
                    "the draft {id} cannot move from {} to {}",
                    current.as_str(),
                    state.as_str()
                );
                return Ok(false);
            }
            let changed = conn.execute(
                "UPDATE drafts SET state=?2 WHERE id=?1",
                params![id, state.as_str()],
            )?;
            Ok(changed > 0)
        })
    }

    /// Saves an automation and returns its row.
    pub fn add_schedule(&self, schedule: &Schedule) -> rusqlite::Result<i64> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO schedules(agent_id,chat_id,kind,at_ms,cron,prompt,output,window,next_at_ms,paused)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                params![
                    schedule.agent_id,
                    schedule.chat_id,
                    schedule.kind.as_str(),
                    schedule.at_ms,
                    schedule.cron,
                    schedule.prompt,
                    schedule.output.as_str(),
                    schedule.window.map(|window| window.to_string()),
                    schedule.next_at_ms,
                    schedule.paused
                ],
            )?;
            Ok(conn.last_insert_rowid())
        })
    }

    /// Every automation, the next one to fire first.
    pub fn schedules(&self) -> rusqlite::Result<Vec<Schedule>> {
        self.read(|conn| {
            let mut statement = conn.prepare(
                "SELECT id,agent_id,chat_id,kind,at_ms,cron,prompt,output,window,next_at_ms,paused
                 FROM schedules ORDER BY COALESCE(next_at_ms, at_ms), id",
            )?;
            let rows = statement.query_map([], schedule_row)?;
            rows.collect()
        })
    }

    /// One automation, when it exists.
    pub fn schedule(&self, id: i64) -> rusqlite::Result<Option<Schedule>> {
        self.read(|conn| {
            let mut statement = conn.prepare(
                "SELECT id,agent_id,chat_id,kind,at_ms,cron,prompt,output,window,next_at_ms,paused
                 FROM schedules WHERE id=?1",
            )?;
            let mut rows = statement.query_map(params![id], schedule_row)?;
            rows.next().transpose()
        })
    }

    /// Rewrites an automation in place, keeping its row.
    pub fn update_schedule(&self, schedule: &Schedule) -> rusqlite::Result<bool> {
        self.write(|conn| {
            let changed = conn.execute(
                "UPDATE schedules
                 SET agent_id=?2,chat_id=?3,kind=?4,at_ms=?5,cron=?6,prompt=?7,output=?8,
                     window=?9,next_at_ms=?10,paused=?11
                 WHERE id=?1",
                params![
                    schedule.id,
                    schedule.agent_id,
                    schedule.chat_id,
                    schedule.kind.as_str(),
                    schedule.at_ms,
                    schedule.cron,
                    schedule.prompt,
                    schedule.output.as_str(),
                    schedule.window.map(|window| window.to_string()),
                    schedule.next_at_ms,
                    schedule.paused
                ],
            )?;
            Ok(changed > 0)
        })
    }

    /// The automations that came due, paused ones excluded.
    pub fn due(&self, now_ms: i64) -> rusqlite::Result<Vec<Schedule>> {
        self.read(|conn| {
            let mut statement = conn.prepare(
                "SELECT id,agent_id,chat_id,kind,at_ms,cron,prompt,output,window,next_at_ms,paused
                 FROM schedules
                 WHERE paused=0 AND next_at_ms IS NOT NULL AND next_at_ms<=?1
                 ORDER BY next_at_ms, id",
            )?;
            let rows = statement.query_map(params![now_ms], schedule_row)?;
            rows.collect()
        })
    }

    /// Writes the next turn of an automation.
    pub fn set_schedule_next(&self, id: i64, next_at_ms: Option<i64>) -> rusqlite::Result<()> {
        self.write(|conn| {
            conn.execute(
                "UPDATE schedules SET next_at_ms=?2 WHERE id=?1",
                params![id, next_at_ms],
            )?;
            Ok(())
        })
    }

    /// Takes one due task, writing its next turn only if the row still has the
    /// turn that was read and has not been paused since. Two backends looking
    /// at the same table cannot both run the same turn.
    pub fn claim_schedule(
        &self,
        id: i64,
        previous_next: i64,
        next_at_ms: Option<i64>,
    ) -> rusqlite::Result<bool> {
        self.write(|conn| {
            let changed = conn.execute(
                "UPDATE schedules SET next_at_ms=?3
                 WHERE id=?1 AND next_at_ms=?2 AND paused=0",
                params![id, previous_next, next_at_ms],
            )?;
            Ok(changed > 0)
        })
    }

    /// Pauses or resumes an automation.
    pub fn pause_schedule(&self, id: i64, paused: bool) -> rusqlite::Result<()> {
        self.write(|conn| {
            conn.execute(
                "UPDATE schedules SET paused=?2 WHERE id=?1",
                params![id, paused],
            )?;
            Ok(())
        })
    }

    /// Deletes an automation.
    pub fn remove_schedule(&self, id: i64) -> rusqlite::Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM schedules WHERE id=?1", params![id])?;
            Ok(())
        })
    }
}

/// One row of `agents` as a grant.
fn agent_row(row: &Row<'_>) -> rusqlite::Result<AgentRow> {
    let scope: String = row.get(2)?;
    let chats: String = row.get(3)?;
    let window: Option<String> = row.get(5)?;
    let grant = Grant {
        scope: Scope::parse(&scope).unwrap_or(Scope::Read),
        chats: ChatFilter::from_json(&chats),
        per_hour: row.get(4)?,
        window: window.as_deref().and_then(Window::parse),
        humanize: row.get(6)?,
    };
    Ok(AgentRow {
        id: row.get(0)?,
        client: row.get(1)?,
        grant,
        created_ms: row.get(7)?,
        revoked_ms: row.get(8)?,
    })
}

/// One row of `drafts`.
fn draft_row(row: &Row<'_>) -> rusqlite::Result<Draft> {
    let state: String = row.get(7)?;
    Ok(Draft {
        id: row.get(0)?,
        agent_id: row.get(1)?,
        chat_id: row.get(2)?,
        reply_to: row.get(3)?,
        text: row.get(4)?,
        reason: row.get(5)?,
        confidence: row.get(6)?,
        state: DraftState::parse(&state).unwrap_or(DraftState::Proposed),
        at_ms: row.get(8)?,
    })
}

/// One row of `schedules`.
fn schedule_row(row: &Row<'_>) -> rusqlite::Result<Schedule> {
    let kind: String = row.get(3)?;
    let output: String = row.get(7)?;
    let window: Option<String> = row.get(8)?;
    Ok(Schedule {
        id: row.get(0)?,
        agent_id: row.get(1)?,
        chat_id: row.get(2)?,
        kind: Kind::parse(&kind).unwrap_or(Kind::Once),
        at_ms: row.get(4)?,
        cron: row.get(5)?,
        prompt: row.get(6)?,
        output: Output::parse(&output).unwrap_or(Output::Draft),
        window: window.as_deref().and_then(Window::parse),
        next_at_ms: row.get(9)?,
        paused: row.get(10)?,
    })
}

/// The SHA-256 of a token, as lowercase hex.
fn token_hash(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

/// Compares two byte strings without stopping at the first difference.
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    difference == 0
}

impl Db {
    /// La configuracion del servicio de respuestas automaticas.
    ///
    /// La fila es una sola, la de `id = 1`; un perfil que todavia no la tiene
    /// responde los valores de fabrica, que dejan el servicio apagado.
    pub fn autoreply_config(&self) -> rusqlite::Result<AutoReplyConfig> {
        let config = self.read(|conn| {
            conn.query_row(
                "SELECT enabled,scope,chosen_chats,skip_archived,skip_muted,away_enabled,
                        away_message,away_schedule,away_window,away_cooldown_secs,delay_secs,
                        quote_reply
                 FROM autoreply_config WHERE id=1",
                [],
                |row| {
                    let scope: String = row.get(1)?;
                    let chosen: String = row.get(2)?;
                    let schedule: String = row.get(7)?;
                    let delay: i64 = row.get(10)?;
                    Ok(AutoReplyConfig {
                        enabled: row.get(0)?,
                        scope: AutoReplyScope::parse(&scope).unwrap_or(AutoReplyScope::Direct),
                        chosen_chats: serde_json::from_str(&chosen).unwrap_or_default(),
                        skip_archived: row.get(3)?,
                        skip_muted: row.get(4)?,
                        away_enabled: row.get(5)?,
                        away_message: row.get(6)?,
                        away_schedule: AwaySchedule::parse(&schedule)
                            .unwrap_or(AwaySchedule::Always),
                        away_window: row.get(8)?,
                        away_cooldown_secs: row.get(9)?,
                        delay_secs: u8::try_from(delay.clamp(1, 10)).unwrap_or(2),
                        quote_reply: row.get(11)?,
                    })
                },
            )
            .optional()
        })?;
        Ok(config.unwrap_or_default())
    }

    /// Guarda la configuracion del servicio.
    pub fn save_autoreply_config(&self, cfg: &AutoReplyConfig) -> rusqlite::Result<()> {
        let chosen = serde_json::to_string(&cfg.chosen_chats).unwrap_or_else(|_| "[]".to_owned());
        self.write(|conn| {
            conn.execute(
                "INSERT INTO autoreply_config(
                    id,enabled,scope,chosen_chats,skip_archived,skip_muted,away_enabled,
                    away_message,away_schedule,away_window,away_cooldown_secs,delay_secs,
                    quote_reply)
                 VALUES(1,?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)
                 ON CONFLICT(id) DO UPDATE SET
                    enabled=excluded.enabled,
                    scope=excluded.scope,
                    chosen_chats=excluded.chosen_chats,
                    skip_archived=excluded.skip_archived,
                    skip_muted=excluded.skip_muted,
                    away_enabled=excluded.away_enabled,
                    away_message=excluded.away_message,
                    away_schedule=excluded.away_schedule,
                    away_window=excluded.away_window,
                    away_cooldown_secs=excluded.away_cooldown_secs,
                    delay_secs=excluded.delay_secs,
                    quote_reply=excluded.quote_reply",
                params![
                    cfg.enabled,
                    cfg.scope.as_str(),
                    chosen,
                    cfg.skip_archived,
                    cfg.skip_muted,
                    cfg.away_enabled,
                    cfg.away_message,
                    cfg.away_schedule.as_str(),
                    cfg.away_window,
                    cfg.away_cooldown_secs,
                    i64::from(cfg.delay_secs),
                    cfg.quote_reply
                ],
            )?;
            Ok(())
        })
    }

    /// Las reglas de preguntas frecuentes, en el orden en que se evaluan.
    pub fn list_autoreply_rules(&self) -> rusqlite::Result<Vec<AutoReplyRule>> {
        self.read(|conn| {
            let mut statement = conn.prepare(
                "SELECT id,enabled,priority,name,triggers,match_mode,reply_text,cooldown_secs,
                        created_ms
                 FROM autoreply_rules ORDER BY priority ASC, id ASC",
            )?;
            let rows = statement.query_map([], autoreply_rule_row)?;
            rows.collect()
        })
    }

    /// Inserta una regla nueva o reescribe la que ya tiene fila, y devuelve su
    /// `id`.
    pub fn upsert_autoreply_rule(
        &self,
        rule: &AutoReplyRule,
        now_ms: i64,
    ) -> rusqlite::Result<i64> {
        self.write(|conn| {
            if rule.id > 0 {
                conn.execute(
                    "UPDATE autoreply_rules
                     SET enabled=?2,priority=?3,name=?4,triggers=?5,match_mode=?6,reply_text=?7,
                         cooldown_secs=?8
                     WHERE id=?1",
                    params![
                        rule.id,
                        rule.enabled,
                        rule.priority,
                        rule.name,
                        rule.triggers,
                        rule.match_mode.as_str(),
                        rule.reply_text,
                        rule.cooldown_secs
                    ],
                )?;
                return Ok(rule.id);
            }
            conn.execute(
                "INSERT INTO autoreply_rules(
                    enabled,priority,name,triggers,match_mode,reply_text,cooldown_secs,created_ms)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                params![
                    rule.enabled,
                    rule.priority,
                    rule.name,
                    rule.triggers,
                    rule.match_mode.as_str(),
                    rule.reply_text,
                    rule.cooldown_secs,
                    now_ms
                ],
            )?;
            Ok(conn.last_insert_rowid())
        })
    }

    /// Enciende o apaga una regla sin tocar su texto.
    pub fn set_autoreply_rule_enabled(&self, id: i64, enabled: bool) -> rusqlite::Result<()> {
        self.write(|conn| {
            conn.execute(
                "UPDATE autoreply_rules SET enabled=?2 WHERE id=?1",
                params![id, enabled],
            )?;
            Ok(())
        })
    }

    /// Borra una regla y su enfriamiento.
    pub fn delete_autoreply_rule(&self, id: i64) -> rusqlite::Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM autoreply_rules WHERE id=?1", params![id])?;
            conn.execute(
                "DELETE FROM autoreply_log WHERE rule_key=?1",
                params![format!("rule:{id}")],
            )?;
            Ok(())
        })
    }

    /// Intercambia la prioridad de dos reglas.
    ///
    /// Dos reglas que comparten prioridad no se pueden intercambiar sin mover
    /// una: la primera baja un lugar para que el orden visible cambie.
    pub fn swap_autoreply_rule_priority(&self, id_a: i64, id_b: i64) -> rusqlite::Result<()> {
        if id_a == id_b {
            return Ok(());
        }
        self.write(|conn| {
            let read = |id: i64| -> rusqlite::Result<Option<i64>> {
                conn.query_row(
                    "SELECT priority FROM autoreply_rules WHERE id=?1",
                    params![id],
                    |row| row.get(0),
                )
                .optional()
            };
            let (Some(a), Some(b)) = (read(id_a)?, read(id_b)?) else {
                return Ok(());
            };
            let (next_a, next_b) = if a == b { (b + 1, a) } else { (b, a) };
            conn.execute(
                "UPDATE autoreply_rules SET priority=?2 WHERE id=?1",
                params![id_a, next_a],
            )?;
            conn.execute(
                "UPDATE autoreply_rules SET priority=?2 WHERE id=?1",
                params![id_b, next_b],
            )?;
            Ok(())
        })
    }

    /// Reclama el turno de una respuesta: `false` cuando la ultima todavia
    /// esta en su enfriamiento.
    ///
    /// La verificacion y la escritura van en la misma transaccion: dos
    /// backends que miran el mismo mensaje no pueden contestarlo los dos.
    pub fn try_claim_autoreply(
        &self,
        chat_id: &str,
        rule_key: &str,
        cooldown_secs: i64,
        now_ms: i64,
    ) -> rusqlite::Result<bool> {
        self.write(|conn| {
            let last: Option<i64> = conn
                .query_row(
                    "SELECT last_sent_ms FROM autoreply_log WHERE chat_id=?1 AND rule_key=?2",
                    params![chat_id, rule_key],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(last) = last {
                let cooldown_ms = cooldown_secs.max(0).saturating_mul(1_000);
                if last.saturating_add(cooldown_ms) > now_ms {
                    return Ok(false);
                }
            }
            conn.execute(
                "INSERT INTO autoreply_log(chat_id,rule_key,last_sent_ms) VALUES(?1,?2,?3)
                 ON CONFLICT(chat_id,rule_key) DO UPDATE SET last_sent_ms=excluded.last_sent_ms",
                params![chat_id, rule_key, now_ms],
            )?;
            Ok(true)
        })
    }
}

/// Una fila de `autoreply_rules`.
fn autoreply_rule_row(row: &Row<'_>) -> rusqlite::Result<AutoReplyRule> {
    let mode: String = row.get(5)?;
    Ok(AutoReplyRule {
        id: row.get(0)?,
        enabled: row.get(1)?,
        priority: row.get(2)?,
        name: row.get(3)?,
        triggers: row.get(4)?,
        match_mode: MatchMode::parse(&mode).unwrap_or(MatchMode::Contains),
        reply_text: row.get(6)?,
        cooldown_secs: row.get(7)?,
        created_ms: row.get(8)?,
    })
}
