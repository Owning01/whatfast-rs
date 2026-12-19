//! The sidecar's own database: chats, messages, and every companion table
//! the bridge contract needs.
//!
//! The schema is the one the Go sidecar shipped (same tables, same indexes),
//! so the reconciliation and repair logic ported wave by wave reads the same
//! shapes the Go wrote. Two kinds of columns are additions of this port, not
//! of the oracle: the `media_*` attachment group (the Go reused the `image_*`
//! columns for every attachment) and `messages.payload` (the original wire
//! proto, so forwards and resends replay the exact bytes). Timestamps are
//! Unix milliseconds everywhere. One writer, a small pool of read-only
//! connections: the bridge serves one desktop, SQLite in WAL mode serializes
//! the writes, and every read runs beside them instead of behind them.

pub(crate) use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

pub(crate) use rusqlite::{Connection, OptionalExtension, Row, params};

// Las secciones de la base. Cada archivo abre su `impl Store`; los tipos y los
// helpers de fila siguen en este modulo.
mod chats;
mod hd_dedupe;
mod messages;
mod polls;
mod schema;
mod search;
mod stickers;

/// How many read-only connections the store keeps.
///
/// WAL lets any number of readers work beside the single writer; four cover
/// the pages of history, the search and the statuses that the blocking tasks
/// ask for at the same time, without opening a connection per query.
const READERS: usize = 4;

/// A row of `chats`, the conversation as the store knows it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChatRow {
    pub jid: String,
    pub preferred_jid: String,
    pub name: String,
    pub last_message_id: String,
    pub last_message_text: String,
    pub last_message_at: i64,
    pub last_message_from_me: bool,
    pub unread_count: i64,
    pub muted_until: i64,
    pub archived: bool,
    pub pinned: bool,
    pub blocked: bool,
    /// The `chat_addresses` alias the conversation arrived under, resolved
    /// at read time.
    pub address_jid: String,
    // Presentation, joined from the contacts table (direct chats).
    pub contact_name: String,
    pub push_name: String,
    pub business_name: String,
    pub phone_number: String,
}

/// El bot de Meta AI, el unico chat de bot que llega sin nombre.
const META_AI_BOT: &str = "867051314767696";

impl ChatRow {
    /// The name the interface shows for the conversation: the name the user
    /// gave the contact, the business name, the subject of the group, or the
    /// number.
    ///
    /// The order is the one of `wire_chat`: the title of a direct chat comes
    /// from the address book, not from the subject the server sent, because
    /// WhatsApp does not rename the conversation when the contact is saved.
    pub fn display_title(&self) -> String {
        if self.address_jid.ends_with("@g.us") {
            return self.name.clone();
        }
        [
            self.contact_name.as_str(),
            self.business_name.as_str(),
            self.name.as_str(),
        ]
        .into_iter()
        .find(|candidate| !candidate.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            // El bot de Meta AI no tiene entrada en la agenda y sus mensajes
            // no traen remitente con nombre: el servidor nunca manda el
            // titulo. El cliente oficial lo rotula siempre asi, y sin esto la
            // lista mostraba el numero.
            if self.address_jid.ends_with("@bot")
                && crate::wire::phone_digits(&self.address_jid) == META_AI_BOT
            {
                return "Meta AI".to_owned();
            }
            self.phone_label()
        })
    }

    /// The number of the conversation, with the plus and the groups of its
    /// country.
    fn phone_label(&self) -> String {
        if self.phone_number.is_empty() {
            whatfast_core::phone::format(&crate::wire::phone_digits(&self.address_jid))
        } else {
            whatfast_core::phone::format(&self.phone_number)
        }
    }
}

/// One contact of the local address book, with the conversation it already
/// has, if any. The search of the sidebar groups the results by kind and this
/// is the row of the "Contacts" section.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ContactRow {
    /// The WhatsApp address the row opens when the user chooses it.
    pub jid: String,
    /// The conversation of the contact, empty when there is none yet.
    pub chat_id: String,
    pub display_name: String,
    pub secondary_name: String,
    pub phone_number: String,
}

/// A row of `messages` plus the reactions attached to it.
#[derive(Debug, Clone, Default)]
pub struct MessageRow {
    pub id: String,
    pub chat_jid: String,
    pub transport_jid: String,
    pub sender_jid: String,
    pub text: String,
    pub timestamp: i64,
    pub from_me: bool,
    pub status: i64,
    pub kind: String,
    pub reply_to_id: String,
    pub reply_to_chat_id: String,
    pub edited_at: i64,
    pub revoked: bool,
    pub forwarding_score: i64,
    pub unread: bool,
    /// Un Zap de WhatsApp: una foto o un video corto efimero de 24 horas.
    pub is_zap: bool,
    /// Instante en milisegundos en que vence el Zap; cero si no es un Zap.
    pub expires_at_ms: i64,
    /// The reactions the read helpers join in; empty on a fresh write.
    pub reactions: Vec<ReactionRow>,
    /// The wire proto this row came from (or went out as), kept so forwards
    /// and media resends can replay the exact original.
    pub payload: Vec<u8>,
    // The image/sticker columns.
    pub image_mime: String,
    pub image_caption: String,
    pub image_thumbnail: Vec<u8>,
    pub image_local_path: String,
    pub image_direct_path: String,
    pub image_media_key: Vec<u8>,
    pub image_file_sha256: Vec<u8>,
    pub image_file_enc_sha256: Vec<u8>,
    pub image_width: i64,
    pub image_height: i64,
    pub image_size: i64,
    pub image_animated: bool,
    // The attachment columns (video, audio, document).
    pub media_mime: String,
    pub media_file_name: String,
    pub media_local_path: String,
    pub media_direct_path: String,
    pub media_media_key: Vec<u8>,
    pub media_file_sha256: Vec<u8>,
    pub media_file_enc_sha256: Vec<u8>,
    pub media_width: i64,
    pub media_height: i64,
    pub media_size: i64,
    pub media_duration: i64,
    pub media_voice: bool,
    pub media_animated: bool,
    pub media_caption: String,
    // Contacts, location, link preview.
    pub contacts_json: String,
    pub location_lat: f64,
    pub location_lng: f64,
    pub location_name: String,
    pub location_address: String,
    pub location_url: String,
    pub location_live: bool,
    pub link_preview_url: String,
    pub link_preview_title: String,
    pub link_preview_description: String,
    pub link_preview_thumbnail: Vec<u8>,
    pub link_preview_width: i64,
    pub link_preview_height: i64,
}

/// One reaction attached to a message.
#[derive(Debug, Clone, Default)]
pub struct ReactionRow {
    pub chat_jid: String,
    pub message_id: String,
    pub sender_jid: String,
    pub emoji: String,
    pub timestamp: i64,
    pub from_me: bool,
}

/// The store: schema owner and the only writer of the profile's chats.db.
#[derive(Clone)]
pub struct Store {
    /// The writer: one connection, one transaction at a time.
    conn: Arc<Mutex<Connection>>,
    /// The readers of the WAL: a read does not wait behind a write.
    readers: Arc<Readers>,
}

/// The pool of read-only connections.
struct Readers {
    connections: Vec<Mutex<Connection>>,
    /// Which reader takes the next query: the turns keep two long pages from
    /// queueing behind the same mutex.
    next: AtomicUsize,
}

/// The trigram index of the searchable fields of the messages.
///
/// The client of the reference filtered the candidates with an FTS5 trigram
/// index. This port filtered them with OR'd LIKE probes, which read the whole
/// table on every keystroke: a second for a long word. The index holds the
/// trigrams of the six fields and follows the rows with triggers, so a search
/// is an index lookup and not a scan.
const SEARCH_INDEX: &str = r#"
CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
    text,
    image_caption,
    media_file_name,
    contacts_json,
    location_name,
    location_address,
    content='messages',
    content_rowid='rowid',
    tokenize='trigram'
);
CREATE TRIGGER IF NOT EXISTS messages_fts_ai AFTER INSERT ON messages BEGIN
    INSERT INTO messages_fts(rowid, text, image_caption, media_file_name,
                             contacts_json, location_name, location_address)
    VALUES (new.rowid, new.text, new.image_caption, new.media_file_name,
            new.contacts_json, new.location_name, new.location_address);
END;
CREATE TRIGGER IF NOT EXISTS messages_fts_ad AFTER DELETE ON messages BEGIN
    INSERT INTO messages_fts(messages_fts, rowid, text, image_caption, media_file_name,
                             contacts_json, location_name, location_address)
    VALUES ('delete', old.rowid, old.text, old.image_caption, old.media_file_name,
            old.contacts_json, old.location_name, old.location_address);
END;
CREATE TRIGGER IF NOT EXISTS messages_fts_au
AFTER UPDATE OF text, image_caption, media_file_name, contacts_json,
                location_name, location_address ON messages BEGIN
    INSERT INTO messages_fts(messages_fts, rowid, text, image_caption, media_file_name,
                             contacts_json, location_name, location_address)
    VALUES ('delete', old.rowid, old.text, old.image_caption, old.media_file_name,
            old.contacts_json, old.location_name, old.location_address);
    INSERT INTO messages_fts(rowid, text, image_caption, media_file_name,
                             contacts_json, location_name, location_address)
    VALUES (new.rowid, new.text, new.image_caption, new.media_file_name,
            new.contacts_json, new.location_name, new.location_address);
END;
"#;

/// The schema, ported verbatim from the Go sidecar's migration. A fresh
/// database is created at the final shape; the Go's incremental ALTERs only
/// exist for databases it already created.
const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS schema_version(version INTEGER NOT NULL);
INSERT INTO schema_version(version) SELECT 2 WHERE NOT EXISTS(SELECT 1 FROM schema_version);
CREATE TABLE IF NOT EXISTS chats(
  jid TEXT PRIMARY KEY,
  preferred_jid TEXT NOT NULL,
  name TEXT NOT NULL DEFAULT '',
  last_message_id TEXT NOT NULL DEFAULT '',
  last_message_text TEXT NOT NULL DEFAULT '',
  last_message_at INTEGER NOT NULL DEFAULT 0,
  unread_count INTEGER NOT NULL DEFAULT 0,
  muted_until INTEGER NOT NULL DEFAULT 0,
  archived INTEGER NOT NULL DEFAULT 0,
  pinned INTEGER NOT NULL DEFAULT 0,
  blocked INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS chats_last_message_idx ON chats(last_message_at DESC, jid DESC);
CREATE TABLE IF NOT EXISTS chat_addresses(
  jid TEXT PRIMARY KEY,
  chat_jid TEXT NOT NULL,
  last_seen_at INTEGER NOT NULL DEFAULT 0,
  FOREIGN KEY(chat_jid) REFERENCES chats(jid) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS chat_addresses_chat_idx ON chat_addresses(chat_jid);
CREATE TABLE IF NOT EXISTS chat_redirects(
  old_chat_jid TEXT PRIMARY KEY,
  new_chat_jid TEXT NOT NULL,
  FOREIGN KEY(new_chat_jid) REFERENCES chats(jid) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS messages(
  id TEXT NOT NULL,
  chat_jid TEXT NOT NULL,
  transport_jid TEXT NOT NULL,
  sender_jid TEXT NOT NULL DEFAULT '',
  text TEXT NOT NULL DEFAULT '',
  timestamp INTEGER NOT NULL,
  from_me INTEGER NOT NULL DEFAULT 0,
  status INTEGER NOT NULL DEFAULT 0,
  kind TEXT NOT NULL DEFAULT 'text',
  reply_to_id TEXT NOT NULL DEFAULT '',
  reply_to_chat_id TEXT NOT NULL DEFAULT '',
  edited_at INTEGER NOT NULL DEFAULT 0,
  revoked INTEGER NOT NULL DEFAULT 0,
  forwarding_score INTEGER NOT NULL DEFAULT 0,
  unread INTEGER NOT NULL DEFAULT 0,
  is_zap INTEGER NOT NULL DEFAULT 0,
  expires_at_ms INTEGER NOT NULL DEFAULT 0,
  image_mime TEXT NOT NULL DEFAULT '',
  image_caption TEXT NOT NULL DEFAULT '',
  image_thumbnail BLOB NOT NULL DEFAULT X'',
  image_local_path TEXT NOT NULL DEFAULT '',
  image_direct_path TEXT NOT NULL DEFAULT '',
  image_media_key BLOB NOT NULL DEFAULT X'',
  image_file_sha256 BLOB NOT NULL DEFAULT X'',
  image_file_enc_sha256 BLOB NOT NULL DEFAULT X'',
  image_width INTEGER NOT NULL DEFAULT 0,
  image_height INTEGER NOT NULL DEFAULT 0,
  image_size INTEGER NOT NULL DEFAULT 0,
  image_animated INTEGER NOT NULL DEFAULT 0,
  media_mime TEXT NOT NULL DEFAULT '',
  media_file_name TEXT NOT NULL DEFAULT '',
  media_local_path TEXT NOT NULL DEFAULT '',
  media_direct_path TEXT NOT NULL DEFAULT '',
  media_media_key BLOB NOT NULL DEFAULT X'',
  media_file_sha256 BLOB NOT NULL DEFAULT X'',
  media_file_enc_sha256 BLOB NOT NULL DEFAULT X'',
  media_width INTEGER NOT NULL DEFAULT 0,
  media_height INTEGER NOT NULL DEFAULT 0,
  media_size INTEGER NOT NULL DEFAULT 0,
  media_duration INTEGER NOT NULL DEFAULT 0,
  media_voice INTEGER NOT NULL DEFAULT 0,
  media_animated INTEGER NOT NULL DEFAULT 0,
  media_caption TEXT NOT NULL DEFAULT '',
  contacts_json TEXT NOT NULL DEFAULT '',
  location_lat REAL NOT NULL DEFAULT 0,
  location_lng REAL NOT NULL DEFAULT 0,
  location_name TEXT NOT NULL DEFAULT '',
  location_address TEXT NOT NULL DEFAULT '',
  location_url TEXT NOT NULL DEFAULT '',
  location_live INTEGER NOT NULL DEFAULT 0,
  link_preview_url TEXT NOT NULL DEFAULT '',
  link_preview_title TEXT NOT NULL DEFAULT '',
  link_preview_description TEXT NOT NULL DEFAULT '',
  link_preview_thumbnail BLOB NOT NULL DEFAULT X'',
  link_preview_width INTEGER NOT NULL DEFAULT 0,
  link_preview_height INTEGER NOT NULL DEFAULT 0,
  payload BLOB NOT NULL DEFAULT X'',
  PRIMARY KEY(chat_jid, id),
  FOREIGN KEY(chat_jid) REFERENCES chats(jid) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS messages_page_idx ON messages(chat_jid, timestamp DESC, id DESC);
CREATE INDEX IF NOT EXISTS messages_unread_cursor_idx ON messages(chat_jid,unread,timestamp,id);
CREATE TABLE IF NOT EXISTS newsletters(
  jid TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  subscribed_at INTEGER NOT NULL,
  muted INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS messages_sticker_idx ON messages(timestamp DESC, id DESC) WHERE kind='sticker';
CREATE TABLE IF NOT EXISTS reactions(
  chat_jid TEXT NOT NULL,
  message_id TEXT NOT NULL,
  sender_jid TEXT NOT NULL,
  emoji TEXT NOT NULL,
  timestamp INTEGER NOT NULL,
  from_me INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(chat_jid,message_id,sender_jid)
);
CREATE INDEX IF NOT EXISTS reactions_message_idx ON reactions(chat_jid,message_id,timestamp,sender_jid);
CREATE TABLE IF NOT EXISTS polls(
  chat_jid TEXT NOT NULL, message_id TEXT NOT NULL, question TEXT NOT NULL,
  selectable_count INTEGER NOT NULL DEFAULT 1, total_voters INTEGER NOT NULL DEFAULT 0, options_json TEXT NOT NULL,
  snapshot_at INTEGER NOT NULL DEFAULT 0,
  creator_jid TEXT NOT NULL DEFAULT '',
  message_secret BLOB NOT NULL DEFAULT x'',
  PRIMARY KEY(chat_jid,message_id),
  FOREIGN KEY(chat_jid,message_id) REFERENCES messages(chat_jid,id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS poll_votes(
  chat_jid TEXT NOT NULL, poll_message_id TEXT NOT NULL, voter_jid TEXT NOT NULL,
  selected_json TEXT NOT NULL, timestamp INTEGER NOT NULL, from_me INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(chat_jid,poll_message_id,voter_jid),
  FOREIGN KEY(chat_jid,poll_message_id) REFERENCES polls(chat_jid,message_id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS pinned_messages(
  chat_jid TEXT NOT NULL, message_id TEXT NOT NULL, pinned_at INTEGER NOT NULL, pinned_by TEXT NOT NULL DEFAULT '', pinned INTEGER NOT NULL DEFAULT 1,
  PRIMARY KEY(chat_jid,message_id), FOREIGN KEY(chat_jid) REFERENCES chats(jid) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS contacts(
  jid TEXT PRIMARY KEY,
  contact_name TEXT NOT NULL DEFAULT '',
  push_name TEXT NOT NULL DEFAULT '',
  business_name TEXT NOT NULL DEFAULT '',
  phone_number TEXT NOT NULL DEFAULT '',
  updated_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS sync_state(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS storage_health(
  singleton INTEGER PRIMARY KEY CHECK(singleton=1),
  last_message_persisted_at INTEGER NOT NULL DEFAULT 0,
  last_reconciliation_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS inbound_messages(
  journal_id INTEGER PRIMARY KEY AUTOINCREMENT,
  chat_jid TEXT NOT NULL,
  message_id TEXT NOT NULL,
  payload BLOB NOT NULL,
  increment_unread INTEGER NOT NULL DEFAULT 0,
  attempts INTEGER NOT NULL DEFAULT 0,
  next_attempt_at INTEGER NOT NULL DEFAULT 0,
  last_error TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS inbound_messages_retry_idx ON inbound_messages(next_attempt_at,journal_id);
CREATE TABLE IF NOT EXISTS inbound_events(
  journal_id INTEGER PRIMARY KEY AUTOINCREMENT,
  event_kind TEXT NOT NULL,
  chat_jid TEXT NOT NULL,
  entity_id TEXT NOT NULL DEFAULT '',
  payload BLOB NOT NULL,
  attempts INTEGER NOT NULL DEFAULT 0,
  next_attempt_at INTEGER NOT NULL DEFAULT 0,
  last_error TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS inbound_events_retry_idx ON inbound_events(next_attempt_at,journal_id);
CREATE TABLE IF NOT EXISTS history_coverage(
  chat_jid TEXT PRIMARY KEY,
  state TEXT NOT NULL DEFAULT 'unknown',
  revision INTEGER NOT NULL DEFAULT 0,
  on_demand_added INTEGER NOT NULL DEFAULT 0,
  last_requested_count INTEGER NOT NULL DEFAULT 0,
  last_received_count INTEGER NOT NULL DEFAULT 0,
  last_added_count INTEGER NOT NULL DEFAULT 0,
  last_requested_at INTEGER NOT NULL DEFAULT 0,
  retry_after INTEGER NOT NULL DEFAULT 0,
  detail TEXT NOT NULL DEFAULT '',
  FOREIGN KEY(chat_jid) REFERENCES chats(jid) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS outgoing_requests(
  client_request_id TEXT PRIMARY KEY,
  chat_jid TEXT NOT NULL,
  text TEXT NOT NULL,
  message_id TEXT NOT NULL UNIQUE,
  created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS outgoing_reactions(
  client_reaction_id TEXT PRIMARY KEY,
  chat_jid TEXT NOT NULL,
  message_id TEXT NOT NULL,
  emoji TEXT NOT NULL,
  completed_at INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS reaction_repair_jobs(
  chat_jid TEXT PRIMARY KEY,
  transport_jid TEXT NOT NULL,
  anchor_message_id TEXT NOT NULL,
  anchor_timestamp INTEGER NOT NULL,
  anchor_from_me INTEGER NOT NULL DEFAULT 0,
  requested_at INTEGER NOT NULL DEFAULT 0,
  attempts INTEGER NOT NULL DEFAULT 0,
  completed_at INTEGER NOT NULL DEFAULT 0,
  legacy_reaction_at INTEGER NOT NULL DEFAULT 0,
  legacy_reaction_id TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS legacy_reaction_replays(
  chat_jid TEXT NOT NULL,
  transport_jid TEXT NOT NULL,
  event_message_id TEXT NOT NULL,
  sender_jid TEXT NOT NULL,
  timestamp INTEGER NOT NULL,
  from_me INTEGER NOT NULL DEFAULT 0,
  status INTEGER NOT NULL DEFAULT 0,
  request_id TEXT NOT NULL DEFAULT '',
  requested_at INTEGER NOT NULL DEFAULT 0,
  attempts INTEGER NOT NULL DEFAULT 0,
  completed_at INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(chat_jid,event_message_id)
);
CREATE INDEX IF NOT EXISTS legacy_reaction_replays_request_idx ON legacy_reaction_replays(request_id);
CREATE TABLE IF NOT EXISTS sticker_favorites(
  id TEXT PRIMARY KEY,
  mime_type TEXT NOT NULL DEFAULT '',
  direct_path TEXT NOT NULL DEFAULT '',
  media_key BLOB NOT NULL DEFAULT X'',
  file_enc_sha256 BLOB NOT NULL DEFAULT X'',
  width INTEGER NOT NULL DEFAULT 0,
  height INTEGER NOT NULL DEFAULT 0,
  animated INTEGER NOT NULL DEFAULT 0,
  file_size INTEGER NOT NULL DEFAULT 0,
  local_path TEXT NOT NULL DEFAULT '',
  updated_at INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS sticker_favorites_updated_idx ON sticker_favorites(updated_at DESC, id DESC);
CREATE TABLE IF NOT EXISTS outbox(
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  chat_jid TEXT NOT NULL,
  text TEXT NOT NULL,
  reply_to_id TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL DEFAULT 0
);
"#;

/// Opens the read-only connections of the pool.
///
/// The flag also means a bug cannot write through them: the pool is for
/// pages, searches and counts, and the writer owns every change.
fn open_readers(path: &Path, count: usize) -> rusqlite::Result<Vec<Mutex<Connection>>> {
    let mut connections = Vec::with_capacity(count);
    for _ in 0..count {
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        // The same wait the writer has: a checkpoint of the WAL can hold a
        // read for a moment.
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // The cache and the mapping are per connection: 16 MiB of cache
        // covers the pages that one page of history or one search touches.
        conn.execute_batch(
            "PRAGMA temp_store=MEMORY;
             PRAGMA cache_size=-16384;
             PRAGMA mmap_size=134217728;",
        )?;
        connections.push(Mutex::new(conn));
    }
    Ok(connections)
}

/// One pinned message row, without the message it points at.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PinnedRow {
    pub message_id: String,
    pub pinned_at: i64,
    pub pinned_by: String,
}

/// One sticker message that can supply its bytes on demand.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StickerCandidateRow {
    /// Hex of the plaintext file hash: the Go id space for history stickers.
    pub id: String,
    pub chat_jid: String,
    pub message_id: String,
    pub mime: String,
    pub width: i64,
    pub height: i64,
    pub animated: bool,
    pub from_me: bool,
    pub timestamp: i64,
    pub local_path: String,
}

/// One sticker WhatsApp synced as favourited on another device.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FavoriteStickerRow {
    /// Hex of the encrypted file hash: the id space WhatsApp syncs.
    pub id: String,
    pub mime: String,
    pub direct_path: String,
    pub media_key: Vec<u8>,
    pub file_enc_sha256: Vec<u8>,
    pub width: i64,
    pub height: i64,
    pub animated: bool,
    pub file_size: i64,
    pub local_path: String,
    pub updated_at: i64,
}

/// One stored poll, with every option's tally, the Go `Poll` shape.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PollSnapshot {
    pub message_id: String,
    pub question: String,
    pub selectable_count: u32,
    pub total_voters: u32,
    pub options: Vec<PollOptionRow>,
}

/// One option of a stored poll.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PollOptionRow {
    pub name: String,
    pub votes: u32,
    pub selected_by_me: bool,
    pub voters: Vec<PollVoterRow>,
}

/// One stored vote on one option.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PollVoterRow {
    pub jid: String,
    pub from_me: bool,
}

/// One unread row a read receipt still owes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UnreadRow {
    pub id: String,
    pub transport_jid: String,
    pub sender_jid: String,
    pub timestamp: i64,
}

/// What a through-message read found.
#[derive(Debug, Clone, PartialEq)]
pub enum UnreadThrough {
    /// The named message is not stored.
    Missing,
    /// The named message is outgoing; the Go refused it by name.
    Outgoing,
    /// The unread rows at or before it, oldest first.
    Rows(Vec<UnreadRow>),
}

/// What one outgoing reaction reservation means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReactionReservation {
    /// Never sent, or reserved and interrupted: send it.
    Send,
    /// Already sent at this instant: replay, do not send again.
    Completed(i64),
}

fn favorite_sticker_from_row(row: &Row) -> rusqlite::Result<FavoriteStickerRow> {
    Ok(FavoriteStickerRow {
        id: row.get(0)?,
        mime: row.get(1)?,
        direct_path: row.get(2)?,
        media_key: row.get(3)?,
        file_enc_sha256: row.get(4)?,
        width: row.get(5)?,
        height: row.get(6)?,
        animated: row.get::<_, i64>(7)? != 0,
        file_size: row.get(8)?,
        local_path: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

/// The lowercase hex of a byte string, the id format the sticker tables use.
pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from_digit(u32::from(byte >> 4), 16).unwrap_or('0'));
        out.push(char::from_digit(u32::from(byte & 0x0f), 16).unwrap_or('0'));
    }
    out
}

/// The option names of a stored poll definition. This port writes a JSON
/// array of strings; the Go schema stored `domain.PollOption` objects, whose
/// `name` field is what a migrated row carries.
fn decode_poll_option_names(raw: &str) -> Vec<String> {
    if raw.contains("\"name\"") {
        let mut names = Vec::new();
        let mut rest = raw;
        while let Some(index) = rest.find("\"name\"") {
            rest = &rest[index + 6..];
            let Some(colon) = rest.find(':') else { break };
            rest = &rest[colon + 1..];
            let Some(quote) = rest.find('"') else { break };
            let (value, next) = read_json_string(&rest[quote + 1..]);
            names.push(value);
            rest = next;
        }
        return names;
    }
    decode_json_strings(raw)
}

/// Every string element of one JSON array of strings.
fn decode_json_strings(raw: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut rest = raw;
    while let Some(index) = rest.find('"') {
        let (value, next) = read_json_string(&rest[index + 1..]);
        values.push(value);
        rest = next;
    }
    values
}

/// One JSON string body and whatever follows its closing quote. Only the two
/// escapes the writers emit are decoded; anything else is kept verbatim.
fn read_json_string(raw: &str) -> (String, &str) {
    let mut value = String::new();
    let mut escaped = false;
    for (index, character) in raw.char_indices() {
        if escaped {
            if character != '"' && character != '\\' {
                value.push('\\');
            }
            value.push(character);
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => return (value, &raw[index + 1..]),
            other => value.push(other),
        }
    }
    (value, "")
}

// ----------------------------------------------------------------------
// Row plumbing
// ----------------------------------------------------------------------

const CHAT_SELECT: &str = "
SELECT c.jid, c.preferred_jid, c.name, c.last_message_id, c.last_message_text,
       c.last_message_at,
       COALESCE((SELECT m.from_me FROM messages m WHERE m.chat_jid=c.jid
                 ORDER BY m.timestamp DESC, m.id DESC LIMIT 1), 0) AS last_from_me,
       c.unread_count, c.muted_until, c.archived, c.pinned, c.blocked,
       COALESCE((SELECT a.jid FROM chat_addresses a WHERE a.chat_jid=c.jid
                 ORDER BY a.last_seen_at DESC LIMIT 1), c.preferred_jid) AS address_jid,
       COALESCE(k.contact_name,''), COALESCE(k.push_name,''),
       COALESCE(k.business_name,''), COALESCE(k.phone_number,'')
FROM chats c
LEFT JOIN contacts k ON k.jid = c.preferred_jid";

fn chat_from_row(row: &Row) -> rusqlite::Result<ChatRow> {
    Ok(ChatRow {
        jid: row.get(0)?,
        preferred_jid: row.get(1)?,
        name: row.get(2)?,
        last_message_id: row.get(3)?,
        last_message_text: row.get(4)?,
        last_message_at: row.get(5)?,
        last_message_from_me: row.get::<_, i64>(6)? != 0,
        unread_count: row.get(7)?,
        muted_until: row.get(8)?,
        archived: row.get::<_, i64>(9)? != 0,
        pinned: row.get::<_, i64>(10)? != 0,
        blocked: row.get::<_, i64>(11)? != 0,
        address_jid: row.get(12)?,
        contact_name: row.get(13)?,
        push_name: row.get(14)?,
        business_name: row.get(15)?,
        phone_number: row.get(16)?,
    })
}

const MESSAGE_SELECT: &str = "SELECT m.* FROM messages m";

/// Inserts the conversation when missing, shared by `Store::ensure_chat`
/// and the message insert: one conversation per address, the display state
/// of an existing row untouched.
fn ensure_chat_in(conn: &Connection, jid: &str, preferred_jid: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO chats(jid,preferred_jid) VALUES(?1,?2)
         ON CONFLICT(jid) DO NOTHING",
        params![jid, preferred_jid],
    )?;
    conn.execute(
        "INSERT INTO chat_addresses(jid,chat_jid,last_seen_at) VALUES(?1,?2,?3)
         ON CONFLICT(jid) DO UPDATE SET chat_jid=excluded.chat_jid,last_seen_at=excluded.last_seen_at",
        params![preferred_jid, jid, now_ms()],
    )?;
    Ok(())
}

/// Whether a store error is a foreign-key miss on the chat of a message:
/// `INSERT OR IGNORE` ignores id conflicts but fails hard without the chat.
fn is_missing_chat(error: &rusqlite::Error) -> bool {
    error.to_string().contains("FOREIGN KEY")
}

fn message_from_row(row: &Row) -> rusqlite::Result<MessageRow> {
    Ok(MessageRow {
        id: row.get("id")?,
        chat_jid: row.get("chat_jid")?,
        transport_jid: row.get("transport_jid")?,
        sender_jid: row.get("sender_jid")?,
        text: row.get("text")?,
        timestamp: row.get("timestamp")?,
        from_me: row.get::<_, i64>("from_me")? != 0,
        status: row.get("status")?,
        kind: row.get("kind")?,
        reply_to_id: row.get("reply_to_id")?,
        reply_to_chat_id: row.get("reply_to_chat_id")?,
        edited_at: row.get("edited_at")?,
        revoked: row.get::<_, i64>("revoked")? != 0,
        forwarding_score: row.get("forwarding_score")?,
        unread: row.get::<_, i64>("unread")? != 0,
        is_zap: row.get::<_, i64>("is_zap")? != 0,
        expires_at_ms: row.get("expires_at_ms")?,
        reactions: Vec::new(),
        payload: row.get("payload").unwrap_or_default(),
        image_mime: row.get("image_mime")?,
        image_caption: row.get("image_caption")?,
        image_thumbnail: row.get("image_thumbnail")?,
        image_local_path: row.get("image_local_path")?,
        image_direct_path: row.get("image_direct_path")?,
        image_media_key: row.get("image_media_key")?,
        image_file_sha256: row.get("image_file_sha256")?,
        image_file_enc_sha256: row.get("image_file_enc_sha256")?,
        image_width: row.get("image_width")?,
        image_height: row.get("image_height")?,
        image_size: row.get("image_size")?,
        image_animated: row.get::<_, i64>("image_animated")? != 0,
        media_mime: row.get("media_mime")?,
        media_file_name: row.get("media_file_name")?,
        media_local_path: row.get("media_local_path")?,
        media_direct_path: row.get("media_direct_path")?,
        media_media_key: row.get("media_media_key")?,
        media_file_sha256: row.get("media_file_sha256")?,
        media_file_enc_sha256: row.get("media_file_enc_sha256")?,
        media_width: row.get("media_width")?,
        media_height: row.get("media_height")?,
        media_size: row.get("media_size")?,
        media_duration: row.get("media_duration")?,
        media_voice: row.get::<_, i64>("media_voice")? != 0,
        media_animated: row.get::<_, i64>("media_animated")? != 0,
        media_caption: row.get("media_caption")?,
        contacts_json: row.get("contacts_json")?,
        location_lat: row.get("location_lat")?,
        location_lng: row.get("location_lng")?,
        location_name: row.get("location_name")?,
        location_address: row.get("location_address")?,
        location_url: row.get("location_url")?,
        location_live: row.get::<_, i64>("location_live")? != 0,
        link_preview_url: row.get("link_preview_url")?,
        link_preview_title: row.get("link_preview_title")?,
        link_preview_description: row.get("link_preview_description")?,
        link_preview_thumbnail: row.get("link_preview_thumbnail")?,
        link_preview_width: row.get("link_preview_width")?,
        link_preview_height: row.get("link_preview_height")?,
    })
}

/// The preview text the chat list shows for one row: the body when it has
/// one, otherwise the image or attachment caption. The Go stored the plain
/// body; the caption fallback is this port's rendering rule.
fn preview_text(message: &MessageRow) -> String {
    if !message.text.is_empty() {
        message.text.clone()
    } else if !message.image_caption.is_empty() {
        message.image_caption.clone()
    } else {
        message.media_caption.clone()
    }
}

/// Advances the owning chat after a message write: the pointer and its
/// preview only move forward, a new incoming unread row grows the counter
/// once, and the storage timestamp records the write. This is the Go
/// reducer's chat update, statement for statement.
fn finish_message_write(
    conn: &Connection,
    stored: &MessageRow,
    timestamp: i64,
    inserted: bool,
) -> rusqlite::Result<bool> {
    let unread = i64::from(inserted && stored.unread && !stored.from_me);
    let preview = preview_text(stored);
    conn.execute(
        "UPDATE chats SET
           last_message_id=CASE WHEN last_message_at<?2
                                  OR (last_message_at=?2 AND last_message_id<?3)
                                THEN ?3 ELSE last_message_id END,
           last_message_text=CASE WHEN last_message_id=?3
                                    OR last_message_at<?2
                                    OR (last_message_at=?2 AND last_message_id<?3)
                                  THEN ?4 ELSE last_message_text END,
           last_message_at=max(last_message_at,?2),
           unread_count=unread_count+?5
         WHERE jid=?1",
        params![stored.chat_jid, timestamp, stored.id, preview, unread],
    )?;
    conn.execute(
        "INSERT INTO storage_health(singleton,last_message_persisted_at) VALUES(1,?1)
         ON CONFLICT(singleton) DO UPDATE SET
           last_message_persisted_at=max(storage_health.last_message_persisted_at,excluded.last_message_persisted_at)",
        params![now_ms()],
    )?;
    Ok(inserted)
}

/// Overwrites one stored row with its merged state.
fn update_message_row(conn: &Connection, message: &MessageRow) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE messages SET
           transport_jid=?3, sender_jid=?4, text=?5, timestamp=?6, from_me=?7, status=?8,
           kind=?9, reply_to_id=?10, reply_to_chat_id=?11, edited_at=?12, revoked=?13,
           forwarding_score=?14, unread=?15,
           image_mime=?16, image_caption=?17, image_thumbnail=?18, image_local_path=?19,
           image_direct_path=?20, image_media_key=?21, image_file_sha256=?22,
           image_file_enc_sha256=?23, image_width=?24, image_height=?25, image_size=?26,
           image_animated=?27, media_mime=?28, media_file_name=?29, media_local_path=?30,
           media_direct_path=?31, media_media_key=?32, media_file_sha256=?33,
           media_file_enc_sha256=?34, media_width=?35, media_height=?36, media_size=?37,
           media_duration=?38, media_voice=?39, media_animated=?40, media_caption=?41,
           contacts_json=?42, location_lat=?43, location_lng=?44, location_name=?45,
           location_address=?46, location_url=?47, location_live=?48,
           link_preview_url=?49, link_preview_title=?50, link_preview_description=?51,
           link_preview_thumbnail=?52, link_preview_width=?53, link_preview_height=?54,
           payload=?55, is_zap=?56, expires_at_ms=?57
         WHERE chat_jid=?1 AND id=?2",
        params![
            message.chat_jid,
            message.id,
            message.transport_jid,
            message.sender_jid,
            message.text,
            message.timestamp,
            message.from_me as i64,
            message.status,
            message.kind,
            message.reply_to_id,
            message.reply_to_chat_id,
            message.edited_at,
            message.revoked as i64,
            message.forwarding_score,
            message.unread as i64,
            message.image_mime,
            message.image_caption,
            message.image_thumbnail,
            message.image_local_path,
            message.image_direct_path,
            message.image_media_key,
            message.image_file_sha256,
            message.image_file_enc_sha256,
            message.image_width,
            message.image_height,
            message.image_size,
            message.image_animated as i64,
            message.media_mime,
            message.media_file_name,
            message.media_local_path,
            message.media_direct_path,
            message.media_media_key,
            message.media_file_sha256,
            message.media_file_enc_sha256,
            message.media_width,
            message.media_height,
            message.media_size,
            message.media_duration,
            message.media_voice as i64,
            message.media_animated as i64,
            message.media_caption,
            message.contacts_json,
            message.location_lat,
            message.location_lng,
            message.location_name,
            message.location_address,
            message.location_url,
            message.location_live as i64,
            message.link_preview_url,
            message.link_preview_title,
            message.link_preview_description,
            message.link_preview_thumbnail,
            message.link_preview_width,
            message.link_preview_height,
            message.payload,
            message.is_zap as i64,
            message.expires_at_ms
        ],
    )?;
    Ok(())
}

/// What happened to the child half of an HD upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HdChild {
    /// The parent is not stored: the child stays as a message of its own.
    Orphan,
    /// The HD file replaced the media of the parent with this id.
    Adopted(String),
    /// The parent already had a file on disk: the child is thrown away.
    Dropped,
}

impl HdChild {
    /// Whether the child must become a message of its own.
    fn is_orphan(&self) -> bool {
        matches!(self, Self::Orphan)
    }
}

/// The parent named by the association of a dual upload's second half, read
/// from the stored payload, and whether its file is the better copy.
fn stored_dual_upload(child: &MessageRow) -> Option<crate::ingest::DualUpload> {
    if child.payload.is_empty() {
        return None;
    }
    let message = whatsapp_rust::waproto::codec::message_decode(&child.payload).ok()?;
    crate::ingest::dual_upload(&message)
}

/// Folds one dual upload's second half into its parent, inside the write of
/// the caller.
fn adopt_hd_child_in(
    conn: &Connection,
    chat_jid: &str,
    dual: &crate::ingest::DualUpload,
    child: &MessageRow,
) -> rusqlite::Result<HdChild> {
    let parent_id = match dual {
        crate::ingest::DualUpload::Better(parent) | crate::ingest::DualUpload::Same(parent) => {
            parent.as_str()
        }
    };
    let parent = conn
        .query_row(
            &format!("{MESSAGE_SELECT} WHERE m.chat_jid=?1 AND m.id=?2"),
            params![chat_jid, parent_id],
            message_from_row,
        )
        .optional()?;
    let Some(mut parent) = parent else {
        return Ok(HdChild::Orphan);
    };
    // The parent's file stays when it is the compatible copy of the same
    // video, and when it is already on the disk: that is the one the reader
    // has seen and the descriptor would no longer match it.
    if matches!(dual, crate::ingest::DualUpload::Same(_))
        || !parent.media_local_path.is_empty()
        || !parent.image_local_path.is_empty()
    {
        return Ok(HdChild::Dropped);
    }
    match child.kind.as_str() {
        "video" => {
            parent.media_mime.clone_from(&child.media_mime);
            parent.media_file_name.clone_from(&child.media_file_name);
            parent
                .media_direct_path
                .clone_from(&child.media_direct_path);
            parent.media_media_key.clone_from(&child.media_media_key);
            parent
                .media_file_sha256
                .clone_from(&child.media_file_sha256);
            parent
                .media_file_enc_sha256
                .clone_from(&child.media_file_enc_sha256);
            parent.media_width = child.media_width;
            parent.media_height = child.media_height;
            parent.media_size = child.media_size;
            parent.media_duration = child.media_duration;
            parent.media_voice = child.media_voice;
            parent.media_animated = child.media_animated;
        }
        "image" => {
            parent.image_mime.clone_from(&child.image_mime);
            parent.image_thumbnail.clone_from(&child.image_thumbnail);
            parent
                .image_direct_path
                .clone_from(&child.image_direct_path);
            parent.image_media_key.clone_from(&child.image_media_key);
            parent
                .image_file_sha256
                .clone_from(&child.image_file_sha256);
            parent
                .image_file_enc_sha256
                .clone_from(&child.image_file_enc_sha256);
            parent.image_width = child.image_width;
            parent.image_height = child.image_height;
            parent.image_size = child.image_size;
            parent.image_animated = child.image_animated;
        }
        _ => return Ok(HdChild::Dropped),
    }
    update_message_row(conn, &parent)?;
    Ok(HdChild::Adopted(parent_id.to_string()))
}

/// Folds the HD children already in the profile into their parents.
///
/// The rows were stored by builds that painted each half of an HD upload as
/// its own bubble. The children go away; the ones whose parent never arrived
/// stay, because they are the only copy of the file.
fn dedupe_hd_uploads(conn: &Connection) -> rusqlite::Result<usize> {
    let rows = {
        let mut statement = conn.prepare(
            "SELECT chat_jid, id, payload FROM messages
             WHERE length(payload)>0 AND kind IN ('image','video')",
        )?;
        statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut folded = 0;
    let mut chats: Vec<String> = Vec::new();
    for (chat_jid, id, payload) in rows {
        let Ok(message) = whatsapp_rust::waproto::codec::message_decode(&payload) else {
            continue;
        };
        let Some(dual) = crate::ingest::dual_upload(&message) else {
            continue;
        };
        let child = conn
            .query_row(
                &format!("{MESSAGE_SELECT} WHERE m.chat_jid=?1 AND m.id=?2"),
                params![chat_jid, id],
                message_from_row,
            )
            .optional()?;
        let Some(child) = child else {
            continue;
        };
        if adopt_hd_child_in(conn, &chat_jid, &dual, &child)?.is_orphan() {
            continue;
        }
        conn.execute(
            "DELETE FROM messages WHERE chat_jid=?1 AND id=?2",
            params![chat_jid, id],
        )?;
        if !chats.contains(&chat_jid) {
            chats.push(chat_jid);
        }
        folded += 1;
    }
    // The child could be the newest row of its chat: the pointer and the
    // unread counter are recomputed from what is left.
    for chat in &chats {
        conn.execute(
            "UPDATE chats SET
               last_message_id=COALESCE((SELECT id FROM messages WHERE chat_jid=?1 AND kind<>'reaction' AND revoked=0 ORDER BY timestamp DESC,id DESC LIMIT 1),''),
               last_message_text=COALESCE((SELECT CASE
                    WHEN text<>'' THEN text
                    WHEN image_caption<>'' THEN image_caption
                    WHEN media_caption<>'' THEN media_caption
                    ELSE '' END
                  FROM messages WHERE chat_jid=?1 AND kind<>'reaction' AND revoked=0 ORDER BY timestamp DESC,id DESC LIMIT 1),''),
               last_message_at=COALESCE((SELECT timestamp FROM messages WHERE chat_jid=?1 AND kind<>'reaction' AND revoked=0 ORDER BY timestamp DESC,id DESC LIMIT 1),0),
               unread_count=(SELECT count(*) FROM messages WHERE chat_jid=?1 AND kind<>'reaction' AND revoked=0 AND unread=1)
             WHERE jid=?1",
            params![chat],
        )?;
    }
    Ok(folded)
}

/// Folds a re-delivered row into the stored one with the Go reducer's rules:
/// a mutation wins, stale history only fills blanks, and nothing already
/// known (a timestamp, a download path, a sender) is erased.
fn merge_message(old: &MessageRow, new: &MessageRow, timestamp: i64) -> MessageRow {
    let newer_edit = new.edited_at > old.edited_at;
    let same_edit = new.edited_at == old.edited_at;
    let text = if old.revoked && !new.revoked {
        old.text.clone()
    } else if newer_edit || (same_edit && !new.text.is_empty()) {
        new.text.clone()
    } else {
        old.text.clone()
    };
    let kind = if old.revoked {
        old.kind.clone()
    } else if new.revoked || newer_edit || (same_edit && !new.kind.is_empty()) {
        new.kind.clone()
    } else {
        old.kind.clone()
    };
    let status = if new.status == 5 && old.status <= 1 {
        5
    } else if new.status == 5 {
        old.status
    } else if old.status == 5 {
        new.status
    } else {
        old.status.max(new.status)
    };
    let image_caption = if newer_edit {
        new.image_caption.clone()
    } else {
        fill_text(&new.image_caption, &old.image_caption)
    };
    let reply_to_id = if newer_edit || old.reply_to_id.is_empty() {
        new.reply_to_id.clone()
    } else {
        old.reply_to_id.clone()
    };
    let reply_to_chat_id = if newer_edit || old.reply_to_chat_id.is_empty() {
        new.reply_to_chat_id.clone()
    } else {
        old.reply_to_chat_id.clone()
    };
    let (location_lat, location_lng) = if new.location_lat != 0.0 || new.location_lng != 0.0 {
        (new.location_lat, new.location_lng)
    } else {
        (old.location_lat, old.location_lng)
    };
    MessageRow {
        id: old.id.clone(),
        chat_jid: old.chat_jid.clone(),
        transport_jid: if new.transport_jid.ends_with("@lid") || old.transport_jid.is_empty() {
            new.transport_jid.clone()
        } else {
            old.transport_jid.clone()
        },
        sender_jid: if old.sender_jid.is_empty() {
            new.sender_jid.clone()
        } else {
            old.sender_jid.clone()
        },
        text,
        timestamp: if old.timestamp == 0 {
            timestamp
        } else {
            old.timestamp
        },
        from_me: old.from_me,
        status,
        kind,
        reply_to_id,
        reply_to_chat_id,
        edited_at: old.edited_at.max(new.edited_at),
        revoked: old.revoked || new.revoked,
        forwarding_score: old.forwarding_score.max(new.forwarding_score),
        unread: old.unread,
        is_zap: old.is_zap || new.is_zap,
        expires_at_ms: fill_number(new.expires_at_ms, old.expires_at_ms),
        reactions: Vec::new(),
        payload: fill_blob(&new.payload, &old.payload),
        image_mime: fill_text(&new.image_mime, &old.image_mime),
        image_caption,
        image_thumbnail: fill_blob(&new.image_thumbnail, &old.image_thumbnail),
        image_local_path: fill_text(&new.image_local_path, &old.image_local_path),
        image_direct_path: fill_text(&new.image_direct_path, &old.image_direct_path),
        image_media_key: fill_blob(&new.image_media_key, &old.image_media_key),
        image_file_sha256: fill_blob(&new.image_file_sha256, &old.image_file_sha256),
        image_file_enc_sha256: fill_blob(&new.image_file_enc_sha256, &old.image_file_enc_sha256),
        image_width: fill_number(new.image_width, old.image_width),
        image_height: fill_number(new.image_height, old.image_height),
        image_size: fill_number(new.image_size, old.image_size),
        image_animated: old.image_animated || new.image_animated,
        media_mime: fill_text(&new.media_mime, &old.media_mime),
        media_file_name: fill_text(&new.media_file_name, &old.media_file_name),
        media_local_path: fill_text(&new.media_local_path, &old.media_local_path),
        media_direct_path: fill_text(&new.media_direct_path, &old.media_direct_path),
        media_media_key: fill_blob(&new.media_media_key, &old.media_media_key),
        media_file_sha256: fill_blob(&new.media_file_sha256, &old.media_file_sha256),
        media_file_enc_sha256: fill_blob(&new.media_file_enc_sha256, &old.media_file_enc_sha256),
        media_width: fill_number(new.media_width, old.media_width),
        media_height: fill_number(new.media_height, old.media_height),
        media_size: fill_number(new.media_size, old.media_size),
        media_duration: fill_number(new.media_duration, old.media_duration),
        media_voice: old.media_voice || new.media_voice,
        media_animated: old.media_animated || new.media_animated,
        media_caption: fill_text(&new.media_caption, &old.media_caption),
        contacts_json: fill_text(&new.contacts_json, &old.contacts_json),
        location_lat,
        location_lng,
        location_name: fill_text(&new.location_name, &old.location_name),
        location_address: fill_text(&new.location_address, &old.location_address),
        location_url: fill_text(&new.location_url, &old.location_url),
        location_live: old.location_live || new.location_live,
        link_preview_url: fill_text(&new.link_preview_url, &old.link_preview_url),
        link_preview_title: fill_text(&new.link_preview_title, &old.link_preview_title),
        link_preview_description: fill_text(
            &new.link_preview_description,
            &old.link_preview_description,
        ),
        link_preview_thumbnail: fill_blob(&new.link_preview_thumbnail, &old.link_preview_thumbnail),
        link_preview_width: fill_number(new.link_preview_width, old.link_preview_width),
        link_preview_height: fill_number(new.link_preview_height, old.link_preview_height),
    }
}

fn fill_text(new: &str, old: &str) -> String {
    if new.is_empty() {
        old.to_owned()
    } else {
        new.to_owned()
    }
}

fn fill_blob(new: &[u8], old: &[u8]) -> Vec<u8> {
    if new.is_empty() {
        old.to_vec()
    } else {
        new.to_vec()
    }
}

fn fill_number(new: i64, old: i64) -> i64 {
    if new > 0 { new } else { old }
}

/// The Go `clampLimit`: zero means the default page, and no page exceeds 200.
fn clamp_limit(limit: u32) -> u32 {
    if limit == 0 { 50 } else { limit.min(200) }
}

/// A validation failure with the message the caller sees on the wire.
fn invalid_parameter(message: &str) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT),
        Some(message.to_owned()),
    )
}
/// A candidate row of the message pre-filter, with the fields the fuzzy
/// scorer reads.
struct SearchCandidate {
    chat_jid: String,
    message_id: String,
    timestamp: i64,
    text: String,
    image_caption: String,
    media_file_name: String,
    contacts_json: String,
    location_name: String,
    location_address: String,
    score: i64,
}

/// The Go sidecar's fuzzy matcher (`internal/search`): normalization, the
/// prefix/word/contains ladder, a bounded Damerau-Levenshtein distance for
/// typos, and a subsequence fallback. Search pre-filters with trigrams and
/// ranks with this, exactly like the oracle.
struct SearchMatcher {
    query: String,
    runes: Vec<char>,
}

impl SearchMatcher {
    fn new(query: &str) -> Self {
        let query = normalize_search_text(query);
        let runes = query.chars().collect();
        Self { query, runes }
    }

    /// The Go `Matcher.Score`; `None` is its `NoMatch` (-1).
    fn score(&self, candidate: &str) -> Option<i64> {
        if self.query.is_empty() {
            return None;
        }
        let candidate = normalize_search_text(candidate);
        if candidate.is_empty() {
            return None;
        }
        if candidate == self.query {
            return Some(1000);
        }
        if candidate.starts_with(&self.query) {
            return Some(930);
        }
        for word in candidate.split_whitespace() {
            if word == self.query {
                return Some(910);
            }
            if word.starts_with(&self.query) {
                return Some(880);
            }
        }
        if candidate.contains(&self.query) {
            return Some(820);
        }
        let threshold = (self.runes.len() / 4).max(1);
        let mut parts: Vec<&str> = candidate.split_whitespace().collect();
        parts.push(&candidate);
        let mut best: Option<i64> = None;
        for part in parts {
            let part_runes: Vec<char> = part.chars().collect();
            let delta = part_runes.len().abs_diff(self.runes.len());
            if delta > threshold {
                continue;
            }
            let distance = damerau_levenshtein(&self.runes, &part_runes, threshold);
            if distance <= threshold {
                let score = 760 - (distance as i64) * 80 - (delta as i64) * 10;
                best = Some(best.map_or(score, |best| best.max(score)));
            }
        }
        if best.is_some() {
            return best;
        }
        let candidate_runes: Vec<char> = candidate.chars().collect();
        subsequence_score(&self.runes, &candidate_runes)
    }
}

/// The best field score plus the field's bonus, the Go `SearchMessages`
/// ranking rule.
fn score_search_candidate(matcher: &SearchMatcher, candidate: &SearchCandidate) -> Option<i64> {
    let fields = [
        (candidate.text.as_str(), 200),
        (candidate.image_caption.as_str(), 180),
        (candidate.media_file_name.as_str(), 160),
        (candidate.contacts_json.as_str(), 150),
        (candidate.location_name.as_str(), 150),
        (candidate.location_address.as_str(), 150),
    ];
    fields
        .iter()
        .filter(|(value, _)| !value.is_empty())
        .filter_map(|(value, bonus)| matcher.score(value).map(|score| score + bonus))
        .max()
}

/// The unique trigrams of a normalized query. The cap keeps the OR bounded;
/// a hit only needs one shared trigram, which is also true of the FTS5 OR
/// query the Go built.
fn search_trigrams(query: &str) -> Vec<String> {
    let runes: Vec<char> = query.chars().collect();
    if runes.len() < 3 {
        return Vec::new();
    }
    let mut seen = std::collections::HashSet::with_capacity(12);
    let mut terms = Vec::with_capacity(12);
    for window in runes.windows(3) {
        let key = [window[0], window[1], window[2]];
        if seen.insert(key) {
            terms.push(key.iter().collect());
            if terms.len() == 12 {
                break;
            }
        }
    }
    terms
}

/// Lowercase, trim, collapse internal whitespace, and fold the Latin accents
/// the Go's NFD normalization stripped.
fn normalize_search_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut space = false;
    for character in value.trim().chars().flat_map(char::to_lowercase) {
        if character.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(fold_accent(character));
    }
    out
}

fn fold_accent(character: char) -> char {
    match character {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' => 'i',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'ś' | 'š' | 'ş' => 's',
        'ź' | 'ż' | 'ž' => 'z',
        'ł' => 'l',
        'đ' | 'ď' => 'd',
        'ť' | 'ţ' => 't',
        'ř' => 'r',
        'ğ' => 'g',
        _ => character,
    }
}

/// Damerau-Levenshtein with the Go matcher's early exit: a row whose minimum
/// already exceeds the cutoff stops the scan.
fn damerau_levenshtein(left: &[char], right: &[char], cutoff: usize) -> usize {
    if left.is_empty() {
        return right.len();
    }
    let mut previous_previous = vec![0usize; right.len() + 1];
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    let mut current = vec![0usize; right.len() + 1];
    for i in 1..=left.len() {
        current[0] = i;
        let mut row_min = current[0];
        for j in 1..=right.len() {
            let cost = usize::from(left[i - 1] != right[j - 1]);
            current[j] = (previous[j] + 1)
                .min(current[j - 1] + 1)
                .min(previous[j - 1] + cost);
            if i > 1 && j > 1 && left[i - 1] == right[j - 2] && left[i - 2] == right[j - 1] {
                current[j] = current[j].min(previous_previous[j - 2] + 1);
            }
            row_min = row_min.min(current[j]);
        }
        if row_min > cutoff {
            return cutoff + 1;
        }
        std::mem::swap(&mut previous_previous, &mut previous);
        std::mem::swap(&mut previous, &mut current);
    }
    previous[right.len()]
}

/// The Go `subsequenceScore`: matched in order with a gap penalty.
fn subsequence_score(query: &[char], candidate: &[char]) -> Option<i64> {
    if query.is_empty() || query.len() > candidate.len() {
        return None;
    }
    let mut matched = 0;
    let mut first = -1i64;
    let mut previous = -1i64;
    let mut gaps = 0i64;
    for (index, character) in candidate.iter().enumerate() {
        if *character != query[matched] {
            continue;
        }
        let index = index as i64;
        if first == -1 {
            first = index;
        }
        if previous >= 0 {
            gaps += index - previous - 1;
        }
        previous = index;
        matched += 1;
        if matched == query.len() {
            return Some(650 - first * 4 - gaps * 8);
        }
    }
    None
}

/// Joins the reactions of every row in place, one query for the batch.
fn attach_reactions(conn: &Connection, rows: &mut [MessageRow]) -> rusqlite::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    // The page is one chat by construction in every caller.
    let chat_jid = rows[0].chat_jid.clone();
    let mut statement = conn.prepare(
        "SELECT message_id,sender_jid,emoji,timestamp,from_me
         FROM reactions WHERE chat_jid=?1 AND emoji<>''
         ORDER BY timestamp ASC, sender_jid ASC",
    )?;
    let mut all: Vec<ReactionRow> = statement
        .query_map(params![chat_jid], |row| {
            Ok(ReactionRow {
                chat_jid: chat_jid.clone(),
                message_id: row.get(0)?,
                sender_jid: row.get(1)?,
                emoji: row.get(2)?,
                timestamp: row.get(3)?,
                from_me: row.get::<_, i64>(4)? != 0,
            })
        })?
        .collect::<Result<_, _>>()?;
    all.sort_by(|a, b| a.message_id.cmp(&b.message_id));
    for row in rows.iter_mut() {
        let start = all.partition_point(|reaction| reaction.message_id.as_str() < row.id.as_str());
        let end = all.partition_point(|reaction| reaction.message_id.as_str() <= row.id.as_str());
        row.reactions = all[start..end].to_vec();
    }
    Ok(())
}

/// A queued outgoing message waiting for WhatsApp reconnection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxEntry {
    pub id: i64,
    pub chat_jid: String,
    pub text: String,
    pub reply_to_id: String,
    pub created_at: i64,
}

/// The chat flag columns the desktop owns, named so `set_chat_flag` cannot
/// be handed an arbitrary column.
#[derive(Debug, Clone, Copy)]
pub enum ChatFlag {
    Archived,
    Pinned,
    Blocked,
}

impl ChatFlag {
    fn as_str(self) -> &'static str {
        match self {
            ChatFlag::Archived => "archived",
            ChatFlag::Pinned => "pinned",
            ChatFlag::Blocked => "blocked",
        }
    }
}

/// One row of `history_coverage` plus the live counts the Go derived on
/// every read: the local message total and the oldest timestamp.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HistoryCoverageData {
    pub chat_id: String,
    pub state: String,
    pub revision: u64,
    pub local_message_count: u64,
    pub oldest_message_timestamp: i64,
    pub on_demand_added: u64,
    pub last_requested_count: u32,
    pub last_received_count: u32,
    pub last_added_count: u32,
    pub last_requested_at: i64,
    pub retry_after: i64,
    pub detail: String,
}

/// The five counters of `HistoryOverview`, in the Go's order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HistoryOverviewData {
    pub local_message_count: u64,
    pub chats_with_messages: u64,
    pub chats_checked: u64,
    pub chats_unknown: u64,
    pub chats_without_anchor: u64,
}

/// The local health the Go `IntegrityStatus` reported.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IntegrityStatusData {
    pub database_ok: bool,
    pub detail: String,
    pub pending_inbound: u64,
    pub failed_inbound: u64,
    pub oldest_pending_at: i64,
    pub last_message_persisted_at: i64,
    pub last_reconciliation_at: i64,
    pub inconsistent_chats: u64,
}

/// The key material a poll vote needs: who created the poll and the secret
/// its options were encrypted with. Rows written before this port stored
/// votes carry neither; voting on those answers that the key is missing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PollMeta {
    pub creator_jid: String,
    pub message_secret: Vec<u8>,
}

/// One pending placeholder resend the reaction repair replays.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LegacyReplayRow {
    pub chat_jid: String,
    pub transport_jid: String,
    pub event_message_id: String,
    pub sender_jid: String,
    pub timestamp: i64,
    pub from_me: bool,
    pub status: i64,
    pub request_id: String,
    pub requested_at: i64,
    pub attempts: u32,
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
