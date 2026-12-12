//! Handshake, request dispatch, and event emission over the bridge.
//!
//! The protocol rules mirror the Go sidecar this replaces, so the desktop
//! observes the same behavior during and after the migration:
//!
//! - The first request must be `Hello`; anything earlier answers
//!   `handshake_required` and the process keeps serving.
//! - `Hello` negotiates the envelope version. Without overlap it answers
//!   `unsupported_protocol` and exits; with overlap every later envelope must
//!   carry the agreed version or the answer is `unsupported_protocol` and the
//!   process exits.
//! - Every RPC the Go served has a real arm below: the match is exhaustive,
//!   so a new contract variant fails to compile here until it gets one.
//!   Unknown requests (no body at all) answer `invalid_argument`.

pub(crate) use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    sync::{Arc, Mutex},
};

pub(crate) use whatfast_protocol::{
    AuthStateResponse, BackendEvent, ConnectionState, Envelope, GetChatHistoryCoverageResponse,
    GetHistoryOverviewResponse, GetIntegrityStatusResponse, HelloResponse, HistoryCoverage,
    HistoryCoverageChanged, HistoryCoverageState, HistoryOverview, IntegrityStatus, Newsletter,
    OpenContactResponse, ReconnectResponse, RepairRecentReactionsResponse, RpcError, RpcResponse,
    SetMessagePinResponse, ShutdownResponse, StartPairingResponse, StatusGroup, VotePollResponse,
    envelope, rpc_request, rpc_response, transport::PROTOCOL_VERSION,
};

pub(crate) use crate::db::{HistoryCoverageData, IntegrityStatusData, Store, now_ms};
pub(crate) use crate::session::Session;
pub(crate) use rusqlite::OptionalExtension as _;
pub(crate) use whatsapp_rust::wacore_binary::JidExt as _;

// Las secciones del servidor. Cada archivo abre su `impl Server`; los tipos,
// los errores y los helpers del cable siguen en este modulo.
mod calls;
mod chats;
mod dispatch;
mod groups;
mod media;
mod messages;
mod newsletters;
mod statuses;

/// How long a cached avatar answer (a picture or the not-set marker) stays
/// authoritative, the Go cache's TTL.
const AVATAR_TTL: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// Regular cached media (chat videos, photos, documents, audio) stays on disk
/// for 30 days before automatic age-based cleanup.
const MEDIA_RETENTION_AGE: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 60 * 60);

/// The sticker packs the library answers with, the Go `stickerPackLimit`.
const STICKER_PACK_LIMIT: usize = 300;

/// Where handling one envelope leaves the process.
pub enum Outcome {
    /// The response must be written and the loop continues.
    Respond(Envelope),
    /// The response must be written, then the process exits: the desktop
    /// asked for `Shutdown` or the protocol version is beyond repair.
    RespondThenExit(Envelope),
}

/// What a dispatched request produced: the successful payload, plus whether
/// the process exits after the response is written.
pub(crate) struct Handled {
    result: rpc_response::Result,
    exit_after: bool,
}

/// The conversation state of one served process.
pub struct Server {
    /// Whether the handshake completed: `Hello` records it, so the next
    /// request is served and its envelope version is enforced.
    handshaken: bool,
    /// Monotonic event sequence for the lifetime of the process; resets with
    /// the process, as the contract states.
    sequence: AtomicU64,
    /// The profile directory: the device store lives here, keyed by process.
    data_dir: PathBuf,
    /// The chats.db every data event writes into, shared with the pump.
    store: Arc<Store>,
    /// Where avatars and media caches live: `<data-dir>/media`.
    media_dir: std::path::PathBuf,
    /// Where the event pump leaves the backend events it normalizes.
    events: async_channel::Sender<BackendEvent>,
    session: Option<Arc<Session>>,
    /// The older-history request in flight, if any: the Go serialized them
    /// with a mutex around one in-flight request, and a second call while
    /// one runs answers `history_busy`. Shared with the expiry task, which
    /// releases the slot when the request ends.
    older_history: Arc<Mutex<Option<(String, i64)>>>,
    /// The jids whose profile picture is being fetched in the background: a
    /// second request for the same jid answers at once instead of starting
    /// another lookup and waiting again.
    avatar_fetches: Arc<Mutex<std::collections::HashSet<String>>>,
    /// Whether the background download of the sticker library is running.
    /// The desktop asks for the library again after every change it hears,
    /// and every answer used to start another prefetch: one guard keeps a
    /// single walk of the missing files.
    sticker_prefetch: Arc<AtomicBool>,
    /// Ensures the periodic SQLite maintenance task is spawned at most once.
    maintenance_started: bool,
    /// Whether the session of this process was closed by a logout: the auth
    /// state then answers `LoggedOut`, not the `Offline` of a fresh install.
    logged_out: bool,
}

/// Clears the prefetch flag when the task ends, including an early return.
struct PrefetchGuard(Arc<AtomicBool>);

impl Drop for PrefetchGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Releases the older-history slot when the request ends before the expiry
/// task takes it over.
///
/// A failed write of the coverage used to return with the slot still taken:
/// the chat then answered `history_busy` until the process restarted.
struct OlderHistoryGuard {
    slot: Arc<Mutex<Option<(String, i64)>>>,
    armed: bool,
}

impl OlderHistoryGuard {
    fn new(slot: Arc<Mutex<Option<(String, i64)>>>) -> Self {
        Self { slot, armed: true }
    }

    /// The expiry task releases the slot from here on.
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for OlderHistoryGuard {
    fn drop(&mut self) {
        if self.armed {
            *self.slot.lock().expect("older-history lock") = None;
        }
    }
}

/// Parses the opaque chat cursor "at:jid" the store hands out.
fn parse_chat_cursor(cursor: &str) -> (i64, String) {
    let Some((at, jid)) = cursor.rsplit_once(':') else {
        return (0, String::new());
    };
    match at.parse::<i64>() {
        Ok(at) => (at, jid.to_owned()),
        Err(_) => (0, String::new()),
    }
}

fn connection_changed(state: ConnectionState, detail: String) -> BackendEvent {
    BackendEvent {
        sequence: 0,
        event: Some(whatfast_protocol::backend_event::Event::ConnectionChanged(
            whatfast_protocol::ConnectionChanged {
                state: state as i32,
                detail,
            },
        )),
    }
}

/// A dispatch failure that maps onto an `RpcError` code.
#[derive(Debug)]
pub(crate) struct Failure {
    code: String,
    message: String,
    retryable: bool,
}

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        Self {
            code: "internal".to_owned(),
            message: format!("{error:#}"),
            retryable: false,
        }
    }
}

impl From<rusqlite::Error> for Failure {
    fn from(error: rusqlite::Error) -> Self {
        use rusqlite::Error as E;
        let (code, retryable) = match &error {
            E::QueryReturnedNoRows => ("not_found", false),
            E::SqliteFailure(_, Some(detail))
                if detail.contains("locked") || detail.contains("busy") =>
            {
                ("storage_busy", true)
            }
            _ => ("internal", false),
        };
        Self {
            code: code.to_owned(),
            message: format!("{error}"),
            retryable,
        }
    }
}

impl Failure {
    fn fatal(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_owned(),
            message: message.into(),
            retryable: false,
        }
    }

    /// A failure the desktop may retry: the Go marked connection, storage and
    /// network refusals that way.
    fn retryable(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_owned(),
            message: message.into(),
            retryable: true,
        }
    }
}

fn error(code: &str, message: &str, retryable: bool) -> RpcResponse {
    RpcResponse {
        result: Some(rpc_response::Result::Error(RpcError {
            code: code.to_owned(),
            message: message.to_owned(),
            retryable,
        })),
    }
}

/// Cuts a string to `limit` runes with an ellipsis, the Go's rule.
fn truncate_runes(value: &str, limit: usize) -> String {
    let trimmed = value.trim();
    if trimmed.chars().count() <= limit {
        return trimmed.to_owned();
    }
    let mut out: String = trimmed.chars().take(limit).collect();
    out.push('…');
    out
}

/// The call registry lives on the session; these thin helpers keep the
/// dispatch arms short and map the tuple errors once.
async fn calls_call_helper_place(
    session: &Session,
    events: &async_channel::Sender<whatfast_protocol::BackendEvent>,
    chat_id: &str,
    video: bool,
) -> Result<String, Failure> {
    session
        .calls
        .place(&session.client, events.clone(), chat_id, video)
        .await
        .map_err(|(code, message, retryable)| Failure {
            code,
            message,
            retryable,
        })
}

async fn calls_call_helper_accept(
    session: &Session,
    events: &async_channel::Sender<whatfast_protocol::BackendEvent>,
    call_id: &str,
    video: bool,
) -> Result<(), Failure> {
    session
        .calls
        .accept(&session.client, events.clone(), call_id, video)
        .await
        .map_err(|(code, message, retryable)| Failure {
            code,
            message,
            retryable,
        })
}

async fn calls_call_helper_reject(session: &Session, call_id: &str) -> Result<(), Failure> {
    session
        .calls
        .reject(&session.client, call_id)
        .await
        .map_err(|(code, message, retryable)| Failure {
            code,
            message,
            retryable,
        })
}

/// The bounded newest window with the first unread message, when any.
/// (0, "") means the ordinary newest page.
///
/// The Go `InitialMessageWindow` asked `MessagesAround` for `sideLimit=25`
/// (25 older, the anchor, 25 newer) and `MessagesBefore` for 50 when nothing
/// is unread.
fn open_window(
    store: &std::sync::Arc<Store>,
    chat_id: &str,
) -> rusqlite::Result<(Vec<crate::db::MessageRow>, bool, bool, String)> {
    let first_unread: Option<String> = store.read(|conn| {
        conn.query_row(
            "SELECT id FROM messages WHERE chat_jid=?1 AND unread=1 AND kind<>'reaction'
             ORDER BY timestamp ASC, id ASC LIMIT 1",
            rusqlite::params![chat_id],
            |row| row.get::<_, String>(0),
        )
        .optional()
    })?;
    match first_unread {
        Some(anchor) => {
            let Some((rows, has_older, has_newer)) = store.messages_around(chat_id, &anchor, 25)?
            else {
                // The anchor vanished between the two reads: answer the
                // newest page, like the Go could not either.
                let (rows, has_older) = store.messages_before_page(chat_id, 0, "", 50)?;
                return Ok((rows, has_older, false, String::new()));
            };
            Ok((rows, has_older, has_newer, anchor))
        }
        None => {
            let (rows, has_older) = store.messages_before_page(chat_id, 0, "", 50)?;
            Ok((rows, has_older, false, String::new()))
        }
    }
}

/// Points one request's chat id at the canonical chat: the address and
/// redirect tables decide, and an unknown jid passes through untouched.
///
/// Requests whose chat is not their subject (the participant avatar keys on
/// the participant, the newsletter list has none) keep their own fields.
fn normalize_chat_id(request: &mut rpc_request::Request, store: &Store) {
    let field = match request {
        rpc_request::Request::ListMessages(r) => &mut r.chat_id,
        rpc_request::Request::ListMessagesAround(r) => &mut r.chat_id,
        rpc_request::Request::ListMessagesAfter(r) => &mut r.chat_id,
        rpc_request::Request::OpenMessageWindow(r) => &mut r.chat_id,
        rpc_request::Request::SendText(r) => &mut r.chat_id,
        rpc_request::Request::SendReaction(r) => &mut r.chat_id,
        rpc_request::Request::EditMessage(r) => &mut r.chat_id,
        rpc_request::Request::DeleteMessage(r) => &mut r.chat_id,
        rpc_request::Request::MarkRead(r) => &mut r.chat_id,
        rpc_request::Request::SetTyping(r) => &mut r.chat_id,
        rpc_request::Request::SendImage(r) => &mut r.chat_id,
        rpc_request::Request::SendAttachment(r) => &mut r.chat_id,
        rpc_request::Request::SendSticker(r) => &mut r.chat_id,
        rpc_request::Request::SendStickerFromLibrary(r) => &mut r.chat_id,
        rpc_request::Request::CreatePoll(r) => &mut r.chat_id,
        rpc_request::Request::SendInteractiveReply(r) => &mut r.chat_id,
        rpc_request::Request::ForwardMessage(r) => {
            if let Ok(canonical) = store.resolve_chat_id(&r.target_chat_id) {
                r.target_chat_id = canonical;
            }
            if let Ok(canonical) = store.resolve_chat_id(&r.source_chat_id) {
                r.source_chat_id = canonical;
            }
            return;
        }
        rpc_request::Request::GetMessageImage(r) => &mut r.chat_id,
        rpc_request::Request::GetMessageAttachment(r) => &mut r.chat_id,
        rpc_request::Request::GetMessageSound(r) => &mut r.chat_id,
        rpc_request::Request::GetChatInfo(r) => &mut r.chat_id,
        rpc_request::Request::ListChatMedia(r) => &mut r.chat_id,
        rpc_request::Request::GetChatAvatar(r) => &mut r.chat_id,
        rpc_request::Request::SetChatPin(r) => &mut r.chat_id,
        rpc_request::Request::SetChatArchive(r) => &mut r.chat_id,
        rpc_request::Request::SetChatMute(r) => &mut r.chat_id,
        rpc_request::Request::SetChatBlock(r) => &mut r.chat_id,
        rpc_request::Request::ClearChat(r) => &mut r.chat_id,
        rpc_request::Request::DeleteChat(r) => &mut r.chat_id,
        rpc_request::Request::SetMessagePin(r) => &mut r.chat_id,
        rpc_request::Request::ListPinnedMessages(r) => &mut r.chat_id,
        rpc_request::Request::VotePoll(r) => &mut r.chat_id,
        rpc_request::Request::RequestOlderHistory(r) => &mut r.chat_id,
        rpc_request::Request::GetChatHistoryCoverage(r) => &mut r.chat_id,
        rpc_request::Request::RepairRecentReactions(r) => &mut r.chat_id,
        rpc_request::Request::CallPlace(r) => &mut r.chat_id,
        _ => return,
    };
    if field.is_empty() {
        return;
    }
    if let Ok(canonical) = store.resolve_chat_id(field) {
        *field = canonical;
    }
}

/// The largest text body the Go accepted: 65536 bytes, the proto's bound.
const MAX_TEXT_BYTES: usize = 65536;

/// The largest caption the Go accepted: 4096 bytes.
const MAX_CAPTION_BYTES: usize = 4096;

/// Whether the value has the canonical 8-4-4-4-12 UUID shape. The Go parsed
/// the id with `uuid.Parse`; the desktop only ever sends that form.
fn is_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        let separator = matches!(index, 8 | 13 | 18 | 23);
        if separator {
            if *byte != b'-' {
                return false;
            }
        } else if !byte.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

/// The Go `validReactionEmoji`: empty, or exactly one emoji grapheme up to 64
/// bytes. A cluster is counted without a segmentation crate by walking the
/// joiners the protocol uses (ZWJ, variation selectors, skin tones, keycaps
/// and regional-indicator pairs).
fn valid_reaction_emoji(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    if value.len() > 64 {
        return false;
    }
    let mut clusters = 0usize;
    let mut open = false;
    let mut after_joiner = false;
    let mut regional_open = false;
    let mut chars = value.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '\u{200d}' => {
                if !open {
                    return false;
                }
                after_joiner = true;
                regional_open = false;
            }
            '\u{fe0e}' | '\u{fe0f}' | '\u{20e3}' => {
                if !open {
                    return false;
                }
                after_joiner = false;
            }
            '0'..='9' | '#' | '*' => {
                // A keycap base only counts when its variation selector
                // follows.
                if chars.peek() != Some(&'\u{fe0f}') {
                    return false;
                }
                if !open || after_joiner {
                    clusters += 1;
                    open = true;
                }
                after_joiner = false;
                regional_open = false;
            }
            character if is_skin_tone(character) => {
                if !open {
                    return false;
                }
                after_joiner = false;
            }
            character if is_regional_indicator(character) => {
                if regional_open {
                    regional_open = false;
                } else {
                    clusters += 1;
                    open = true;
                    regional_open = true;
                }
                after_joiner = false;
            }
            character if is_emoji_base(character) => {
                if !after_joiner {
                    clusters += 1;
                    open = true;
                }
                after_joiner = false;
                regional_open = false;
            }
            _ => return false,
        }
    }
    clusters == 1 && !after_joiner
}

/// The emoji bases the Go accepted: the pictographic blocks plus the three
/// pictograms that live outside them.
fn is_emoji_base(character: char) -> bool {
    let code = character as u32;
    (0x1f000..=0x1faff).contains(&code)
        || (0x2600..=0x27bf).contains(&code)
        || matches!(character, '\u{a9}' | '\u{ae}' | '\u{2122}')
}

fn is_skin_tone(character: char) -> bool {
    (0x1f3fb..=0x1f3ff).contains(&(character as u32))
}

fn is_regional_indicator(character: char) -> bool {
    (0x1f1e6..=0x1f1ff).contains(&(character as u32))
}

fn chat_merged(old_chat_id: &str, new_chat_id: &str) -> BackendEvent {
    BackendEvent {
        sequence: 0,
        event: Some(whatfast_protocol::backend_event::Event::ChatMerged(
            whatfast_protocol::ChatMerged {
                old_chat_id: old_chat_id.to_owned(),
                new_chat_id: new_chat_id.to_owned(),
            },
        )),
    }
}

/// The poll payload of a channel post, whichever versioned field carried it.
fn poll_creation(
    content: &whatsapp_rust::waproto::whatsapp::Message,
) -> Option<&whatsapp_rust::waproto::whatsapp::message::PollCreationMessage> {
    content
        .poll_creation_message
        .as_option()
        .or_else(|| content.poll_creation_message_v2.as_option())
        .or_else(|| content.poll_creation_message_v3.as_option())
        .or_else(|| content.poll_creation_message_v5.as_option())
        .or_else(|| content.poll_creation_message_v6.as_option())
}
