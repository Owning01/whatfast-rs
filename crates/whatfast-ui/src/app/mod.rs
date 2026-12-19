//! The state of the application and the actions that change it.
//!
//! port: taken from the origin's `desktop/src/main.rs`, the part that is not
//! drawing (lines 80-3116): the small types, the constants, the whole
//! `Whatfast` state and every action the user interface can trigger.
//!
//! The drawing lives in `crate::render`; the pure text helpers live in
//! `crate::text`; the lifecycle of the requests lives in `crate::rpc`. This
//! module owns the state and decides what to do with what the backend
//! answers.

// The drawing half of this batch (`crate::render`) is the consumer of many of
// the items below: the types it reads, the constants it paints with and the
// actions it binds. While the two halves live in different branches the lint
// cannot see the uses.
// TODO(port): drop this allow once `render.rs` is in the same crate.
#![allow(dead_code)]

pub(crate) use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

pub(crate) use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    PathPromptOptions, Pixels, Point, ScrollDelta, ScrollHandle, ScrollStrategy, ScrollWheelEvent,
    Subscription, UniformListScrollHandle, WeakEntity, Window, actions, point, px,
};
pub(crate) use gpui_component::{
    ActiveTheme as _, Theme, ThemeMode, VirtualListScrollHandle,
    input::{InputEvent, InputState},
    slider::{SliderEvent, SliderState},
};
pub(crate) use smol::Timer;
pub(crate) use std::sync::Arc;
pub(crate) use uuid::Uuid;
pub(crate) use whatfast_core::theme::{Theme as AppTheme, ThemeAppearance, ThemeToken};
pub(crate) use whatfast_i18n as i18n;
pub(crate) use whatfast_model::{
    emoji_picker::{EmojiCategory, filtered as filter_emojis},
    favorites,
    model::{
        CHAT_PAGE_SIZE, ChatFilter, MESSAGE_PAGE_SIZE, Screen, Store, image_row_path,
        image_viewer_path, message_text, reactions_for_emoji,
    },
    settings::{self as model_settings, ChatBackground, Density, Settings},
    starred, sticker,
};
pub(crate) use whatfast_protocol::{
    AttachmentKind, BackendEvent, Chat, ChatParticipant, ConnectionState, ContactSearchResult,
    Message, MessageSearchResult, RpcResponse, backend_event, rpc_request, rpc_response,
};

pub(crate) use crate::agents_panel::AgentsPanel;
pub(crate) use crate::audio::{VoiceAudio, VoiceState};
pub(crate) use crate::automations_panel::AutomationsPanel;
pub(crate) use crate::autoreply_panel::AutoreplyPanel;
pub(crate) use crate::composer_attachments::{
    DROP_FLASH_DURATION, DropFlash, PendingFiles, PendingImages,
};
pub(crate) use crate::media_editor::{MediaEditor, MediaEditorEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum MediaEditorTarget {
    #[default]
    Chat,
    Status,
}
pub(crate) use crate::members::MemberPanel;
pub(crate) use crate::message_actions::{
    AttachmentAction, AttachmentBar, ForwardAction, ForwardPicker, MessageAction, MessageMenu,
    PollAction, PollComposer,
};
pub(crate) use crate::navrail::{LinkState, NavAction, NavRail, SidebarView};
pub(crate) use crate::newsletters::NewsletterPanel;
pub(crate) use crate::notifications::{Note, Notifier};
pub(crate) use crate::quick_ask::QuickAsk;
pub(crate) use crate::recording::{
    MAX_DURATION_SECONDS, MIN_DURATION_SECONDS, RecorderEvent, VoiceRecorder,
};
pub(crate) use crate::rpc::{
    BridgeMessage, OutgoingAttachment, PROTOCOL_VERSION, PendingRequest, REACTION_REPAIR_RETRY,
    RpcClient, RpcIncoming, TIMEOUT_SWEEP_INTERVAL, avatar_retry, reaction_retry,
};
pub(crate) use crate::sounds::{
    Builtin as BuiltinSound, Choice as SoundChoice, Incoming as IncomingSound, SoundEvent, Sounds,
};
pub(crate) use crate::statuses::StatusStrip;
pub(crate) use crate::stickers::StickerTray;
pub(crate) use crate::tabs::{TabAction, TabEntry, TabStrip};
pub(crate) use crate::text::{
    encode_mentions, format_typing_label, mention_display_name, mention_token_start,
    normalized_ui_scale, validate_image_message, validate_text_message,
};
pub(crate) use crate::tokens;
pub(crate) use crate::video::{VideoEngine, VideoKey, VideoPlayback};

// Las secciones de la ventana. Cada archivo abre su `impl Whatfast` y los
// metodos se siguen llamando por `self`: el estado y los tipos viven aca.
mod calls;
mod composer;
mod media_downloads;
mod navigation;
mod rpc_events;
mod settings;
mod state;
mod zaps;

pub(crate) use zaps::{
    ZAP_PHOTO_MS, ZapComposerState, ZapMediaKind, ZapViewerState, zap_active_at, zap_expired_at,
    zap_expires_at_ms, zap_now_ms, zap_remaining_label, zap_viewer_expiry_label,
};

// The actions the application answers to.
//
// port: the origin declared them at the root of its `main.rs`. They live
// here because the global handler of the chat switcher is a method of
// `Whatfast`. **They must not be declared twice**: GPUI panics when two
// actions share a name. The user interface imports them from this module.
//
// The three destinations that are not conversations (the states, the
// channels and the archived ones) also answer to the keyboard: they are
// views of their own, and the column of icons is not the only way in.
actions!(
    whatfast,
    [
        CycleRecentChat,
        CycleRecentChatReverse,
        ToggleStates,
        ToggleChannels,
        ToggleArchived,
        ToggleAgents,
        FocusSearch,
        OpenQuickAsk,
        EscapeAction,
        ScrollToBottomAction,
        ScrollToTopAction,
        PageUpMessages,
        PageDownMessages,
        SelectPreviousChat,
        SelectNextChat,
        OpenSettingsAction,
        OpenDevStats,
        OpenCommandPalette,
        LockAppAction,
        FocusComposerAction,
        CyclePaneFocus,
        CyclePaneFocusReverse,
        ZoomInAction,
        ZoomOutAction,
        ZoomResetAction,
        ToggleShortcutsHelp
    ]
);

/// Logical focus landmark cycled by `F6` / `Shift+F6`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FocusZone {
    NavRail,
    ChatList,
    MessageList,
    #[default]
    Composer,
}

/// The colour of the accent of the light theme.
pub(crate) const DARK_GREEN: u32 = 0x075e54;
/// The colour of the background of the light theme.
pub(crate) const PANEL: u32 = 0xf7faf9;
/// How many emoji the picker shows per row.
pub(crate) const EMOJI_COLUMNS: usize = 9;
/// How often an avatar that the account does not have is asked again.
///
/// A chat or a participant without a photo answers with an empty path. Asking
/// again on the next frame turned that answer into a request loop, so the
/// marker that stops the asking is released by this timer instead.
pub(crate) const AVATAR_REFRESH: Duration = Duration::from_secs(15 * 60);

/// Cuanto tiene que durar la pulsacion sobre una foto de perfil para que se
/// amplie en vez de abrir el estado.
pub(crate) const AVATAR_HOLD: Duration = Duration::from_millis(450);

/// How long a read confirmation waits after a failure before trying again.
/// The receipt is what marks the chat read on the phone: losing it because
/// the link was still coming up left the messages unread there until the
/// next chat switch.
pub(crate) const MARK_READ_RETRY: Duration = Duration::from_secs(10);
/// The biggest text message the client sends.
pub(crate) const MAX_TEXT_BYTES: usize = 65_536;
/// The biggest caption the client sends with an image.
pub(crate) const MAX_CAPTION_BYTES: usize = 4_096;
/// The biggest image the client sends.
pub(crate) const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
// The scale of the interface belongs to the tokens of the theme: they are
// re-exported here so that the rest of the crate keeps reading them from
// the state module, and there is only one definition.
pub(crate) use crate::tokens::{MAX_UI_SCALE, MIN_UI_SCALE, UI_SCALE_STEP};
/// How many conversations the recency history keeps.
pub(crate) const MAX_RECENT_CHATS: usize = 10;
/// The width of the column of the chats, before the scale of the screen.
pub(crate) const DEFAULT_SIDEBAR_WIDTH: f32 = 384.0;
/// The narrowest the column of the chats may be dragged to.
pub(crate) const MIN_SIDEBAR_WIDTH: f32 = 260.0;
/// The widest the column of the chats may be dragged to.
pub(crate) const MAX_SIDEBAR_WIDTH: f32 = 560.0;
/// How long two wheel events may be apart to be part of the same gesture.
pub(crate) const SMOOTH_SCROLL_INPUT_RESET: Duration = Duration::from_millis(180);
/// How long one frame of the inertial scroll lasts.
pub(crate) const SMOOTH_SCROLL_FRAME: Duration = Duration::from_millis(16);
/// The speed one wheel event adds.
pub(crate) const SMOOTH_SCROLL_IMPULSE: f32 = 900.0;
/// The fastest the inertial scroll may go.
pub(crate) const SMOOTH_SCROLL_MAX_VELOCITY: f32 = 3_600.0;
/// How fast the inertial scroll loses speed.
pub(crate) const SMOOTH_SCROLL_FRICTION: f32 = 10.0;
/// The speed under which the inertial scroll stops.
pub(crate) const SMOOTH_SCROLL_STOP_VELOCITY: f32 = 18.0;
/// How many participants the mention picker shows at most.
pub(crate) const MAX_MENTION_ROWS: usize = 8;
/// How many posts of a newsletter the client asks for.
pub(crate) const NEWSLETTER_PAGE_SIZE: i32 = 25;
/// How often the statuses of the profile are read again.
///
/// port: the origin polls the store every forty five seconds, because the
/// statuses arrive without a push event.
pub(crate) const STATUS_REFRESH: Duration = Duration::from_secs(45);

/// El barrido vuelve a pedir la conversacion de un enlace cuando la respuesta
/// no llego: el pedido se repite cada diez segundos y no en cada barrido.
pub(crate) const LINK_OPEN_RETRY: Duration = Duration::from_secs(10);

/// Cuando el barrido pregunta por el enlace de afuera: el archivo que deja una
/// segunda instancia se lee una vez por segundo, junto con lo que ya espera.
pub(crate) const LINK_CHECK: Duration = Duration::from_secs(1);
/// The moment a conversation muted without an end stops being muted.
///
/// port: the origin uses the last moment of the calendar of JavaScript,
/// `253_402_300_799_000`, for a mute that has no end.
pub(crate) const MUTE_UNTIL_INDEFINITE: i64 = 253_402_300_799_000;
/// How long a typing indicator lives without an update.
pub(crate) const TYPING_INDICATOR_TTL: Duration = Duration::from_secs(10);
/// How often the composer re-broadcasts "still typing" while text keeps
/// changing. WhatsApp peers expire remote composing state after ~10 seconds.
pub(crate) const TYPING_RESIGNAL: Duration = Duration::from_secs(8);
/// The rows the field of the message shows: one while it is short, up to six
/// so a long message stays readable while it is written.
pub(crate) const COMPOSER_MIN_ROWS: usize = 1;
pub(crate) const COMPOSER_MAX_ROWS: usize = 6;

/// Cuantas veces se vuelve a preguntar el estado de la cuenta antes de
/// mostrar la pantalla de vinculacion.
///
/// El sidecar abre la sesion despues del saludo y, mientras no la tiene,
/// contesta que no hay dispositivo vinculado. Con 8 preguntas cada 200 ms se
/// cubre ese arranque sin que el usuario vea el QR.
pub(crate) const AUTH_PROBE_ATTEMPTS: u8 = 8;
pub(crate) const AUTH_PROBE_DELAY: Duration = Duration::from_millis(200);

/// The surface a scroll gesture happened on.
#[derive(Clone, Copy)]
pub(crate) enum ScrollSurface {
    ChatList,
    Search,
    Messages,
    ChatInfo,
    Settings,
}

/// Adds a short inertial tail to discrete mouse-wheel input. Precise pixel
/// input is left alone because touchpads already provide their own gesture
/// phases and momentum through the window system.
#[derive(Default)]
pub(crate) struct SmoothScrollState {
    pub(crate) velocity_y: f32,
    pub(crate) last_input: Option<Instant>,
    pub(crate) running: bool,
    pub(crate) generation: u64,
}

impl SmoothScrollState {
    fn push_wheel(&mut self, delta_y: f32, now: Instant) -> Option<u64> {
        let direction = delta_y.signum();
        if direction == 0.0 {
            return None;
        }
        let continues_gesture = self.velocity_y.signum() == direction
            && self
                .last_input
                .is_some_and(|last| now.duration_since(last) <= SMOOTH_SCROLL_INPUT_RESET);
        if !continues_gesture {
            self.velocity_y = 0.0;
        }
        self.velocity_y = (self.velocity_y + direction * SMOOTH_SCROLL_IMPULSE)
            .clamp(-SMOOTH_SCROLL_MAX_VELOCITY, SMOOTH_SCROLL_MAX_VELOCITY);
        self.last_input = Some(now);
        if self.running {
            None
        } else {
            self.running = true;
            self.generation = self.generation.wrapping_add(1);
            Some(self.generation)
        }
    }

    fn advance(&mut self, generation: u64, elapsed_seconds: f32) -> Option<f32> {
        if !self.running || self.generation != generation {
            return None;
        }
        if self.velocity_y.abs() < SMOOTH_SCROLL_STOP_VELOCITY {
            self.finish();
            return None;
        }
        let distance = self.velocity_y * elapsed_seconds;
        self.velocity_y *= (-SMOOTH_SCROLL_FRICTION * elapsed_seconds).exp();
        Some(distance)
    }

    fn finish(&mut self) {
        self.velocity_y = 0.0;
        self.running = false;
        self.generation = self.generation.wrapping_add(1);
    }
}

/// Where an emoji goes when the user picks one.
#[derive(Clone, Debug)]
pub(crate) enum EmojiTarget {
    Composer,
    Reaction { chat_id: String, message_id: String },
}

/// The reactions of one emoji of one message.
#[derive(Clone)]
pub(crate) struct ReactionDetails {
    pub(crate) chat_id: String,
    pub(crate) message_id: String,
    pub(crate) emoji: String,
    pub(crate) reactions: Rc<Vec<whatfast_protocol::Reaction>>,
}

/// Una foto de la conversacion que el visor puede mostrar: la que esta
/// abierta y las vecinas que ofrece el carrusel de miniaturas.
#[derive(Clone, Debug)]
pub(crate) struct ViewerItem {
    pub(crate) message_id: String,
    pub(crate) path: String,
    pub(crate) caption: String,
    pub(crate) sticker: bool,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) from_me: bool,
    /// The name of the sender of the picture, already resolved: the viewer
    /// never guesses it from the jid.
    pub(crate) sender_name: String,
    pub(crate) sender_avatar: String,
    pub(crate) timestamp_ms: i64,
}

/// The image the user is looking at, full size.
#[derive(Clone, Debug)]
pub(crate) struct ImageViewer {
    pub(crate) chat_id: String,
    pub(crate) message_id: String,
    pub(crate) path: String,
    pub(crate) caption: String,
    pub(crate) sticker: bool,
    /// The picture's own pixel size when the message carried it; zero when
    /// it did not, and the viewer then reads the file header instead.
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// Every picture of the conversation, in the order of the messages: the
    /// arrows and the strip of thumbnails walk this list.
    pub(crate) gallery: Vec<ViewerItem>,
    /// The position of the picture on screen inside `gallery`.
    pub(crate) index: usize,
    /// The zoom of the picture over its natural fit.
    pub(crate) zoom: f32,
    /// Los ids de las fotos del album de la foto abierta. Si hay tres o mas,
    /// el menu del visor ofrece guardarlas todas de una vez.
    pub(crate) album_ids: Vec<String>,
}

impl ImageViewer {
    /// The picture on screen.
    pub(crate) fn current(&self) -> Option<&ViewerItem> {
        self.gallery.get(self.index)
    }

    /// Shows another picture of the gallery and copies its data to the flat
    /// fields, which are the ones that measure the picture.
    pub(crate) fn show(&mut self, index: usize) {
        let Some(item) = self.gallery.get(index) else {
            return;
        };
        self.index = index;
        self.message_id = item.message_id.clone();
        self.path = item.path.clone();
        self.caption = item.caption.clone();
        self.sticker = item.sticker;
        self.width = item.width;
        self.height = item.height;
        self.zoom = 1.;
    }

    /// Whether there is a picture before or after this one.
    pub(crate) fn has_previous(&self) -> bool {
        self.index > 0
    }

    pub(crate) fn has_next(&self) -> bool {
        self.index + 1 < self.gallery.len()
    }
}

/// La foto de perfil que el usuario amplio: el archivo y el nombre de quien
/// la subio.
#[derive(Clone, Debug)]
pub(crate) struct AvatarViewer {
    pub(crate) path: String,
    pub(crate) name: String,
}

/// Una foto que se pidio guardar antes de que su archivo estuviera en disco.
struct PendingImageSave {
    directory: PathBuf,
    suggested_name: String,
    batch_id: String,
}

/// El estado de una pulsacion de "guardar todo": cuantas fotos se copiaron y
/// en que carpeta, para escribir un solo aviso al final.
struct ImageSaveBatch {
    total: usize,
    done: usize,
    failed: usize,
    directory: PathBuf,
}

/// The multiple selection of the chat list: the menu of the column picks
/// several chats and then applies one action to all of them.
#[derive(Default)]
pub(crate) struct ChatSelection {
    pub(crate) ids: HashSet<String>,
}

/// The multiple selection of the messages of the open conversation: the menu
/// of a bubble starts it and then the user marks the messages to delete,
/// copy or forward in one step.
#[derive(Default)]
pub(crate) struct MessageSelection {
    /// The conversation the marked messages belong to.
    pub(crate) chat_id: String,
    /// The marked messages.
    pub(crate) ids: HashSet<String>,
}

impl MessageSelection {
    /// Marks or unmarks one message.
    pub(crate) fn toggle(&mut self, message_id: &str) {
        if !self.ids.remove(message_id) {
            self.ids.insert(message_id.to_string());
        }
    }
}

/// The confirmation dialog to clear or delete a conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConfirmChatAction {
    pub(crate) chat_id: String,
    pub(crate) title: String,
    pub(crate) delete: bool,
}

/// The confirmation dialog to delete one message or a selection of them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ConfirmDeleteMessage {
    pub(crate) message_ids: Vec<String>,
    pub(crate) delete_for_everyone: bool,
}

impl ConfirmDeleteMessage {
    /// The dialog of one message, the one the menu and the viewer open.
    pub(crate) fn single(message_id: String, delete_for_everyone: bool) -> Self {
        Self {
            message_ids: vec![message_id],
            delete_for_everyone,
        }
    }
}

/// What the PIN dialog does: turn the lock on for the first time, or off.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum PinDialogMode {
    Enable,
    Disable,
}

/// The dialog of the PIN lock.
pub(crate) struct PinDialog {
    pub(crate) mode: PinDialogMode,
    pub(crate) pin: Entity<InputState>,
    pub(crate) repeat: Entity<InputState>,
    pub(crate) error: Option<String>,
}

/// The creation of a group: the name and the contacts the user marks in the
/// list.
pub(crate) struct CreateGroupState {
    pub(crate) name: Entity<InputState>,
    /// El filtro de participantes: con cientos de chats hace falta buscar.
    pub(crate) filter: Entity<InputState>,
    /// The transport jids of the participants that are marked.
    pub(crate) selected: HashSet<String>,
    /// The request is on its way: the button of the dialog waits.
    pub(crate) pending: bool,
}

/// The voice note that the microphone is keeping.
pub(crate) struct RecordingState {
    /// When the capture started: the clock of the composer counts from here.
    pub(crate) started: Instant,
    /// Whether the user already pressed send and the encoder is working.
    pub(crate) finishing: bool,
    /// The conversation where the note started: the note goes there even if
    /// the user moves to another chat while the encoder finishes.
    pub(crate) chat_id: String,
    /// The user threw the note away: the file is deleted when it comes out
    /// of the encoder, even if a `Stop` was already queued before the
    /// `Cancel`.
    pub(crate) discarded: bool,
    /// Whether the capture is paused: the clock and the wave stay still.
    pub(crate) paused: bool,
    /// When the current pause started, to take it out of the clock.
    pub(crate) paused_at: Option<Instant>,
    /// The time that the note spent paused, before the current pause.
    pub(crate) paused_total: Duration,
    /// The loudness of the latest ticks, from zero to one: the wave of the
    /// pill paints them from left to right.
    pub(crate) levels: Vec<f32>,
}

impl RecordingState {
    /// The length of the note so far, in seconds.
    pub(crate) fn elapsed_seconds(&self) -> f32 {
        let mut elapsed = self.started.elapsed().saturating_sub(self.paused_total);
        if let Some(paused_at) = self.paused_at {
            elapsed = elapsed.saturating_sub(paused_at.elapsed());
        }
        elapsed.as_secs_f32()
    }
}

/// The conversation that gets the note, or `None` when the note was thrown
/// away before the encoder finished.
fn note_target(state: Option<&RecordingState>) -> Option<&str> {
    state
        .filter(|state| !state.discarded)
        .map(|state| state.chat_id.as_str())
}

/// What the user wrote in one conversation, and what it replies to.
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ChatDraft {
    pub(crate) text: String,
    pub(crate) reply_to_message_id: Option<String>,
    /// Participants tagged via the @ picker. Each entry backs an `@Name`
    /// token in `text`; tokens the user has since deleted are dropped at send.
    pub(crate) mentions: Vec<MentionEntry>,
    /// The message the user is editing, when the composer holds an edit and
    /// not a new message.
    ///
    /// port: the origin keeps the same field in its draft
    /// (`editingMessageId`) and sends an edit instead of a text when it is
    /// there.
    pub(crate) editing_message_id: Option<String>,
    /// Staged attachment paths persisted across restarts.
    #[serde(default)]
    pub(crate) pending_attachment_paths: Vec<PathBuf>,
}

/// Chat, text, reply target and @ mentions of a text written while offline.
/// The reply carries the chat of the quoted message: a private answer quotes
/// a message that is not in the conversation that receives the text.
pub(crate) type QueuedText = (
    String,
    String,
    Option<String>,
    String,
    Vec<(String, String)>,
);

/// One participant the user tagged with the @ picker.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct MentionEntry {
    pub(crate) display_name: String,
    pub(crate) jid: String,
}

/// The mention picker that is open over the composer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct MentionPicker {
    pub(crate) chat_id: String,
    /// Byte offset of the `@` that opened the picker in the composer text.
    pub(crate) token_start: usize,
    pub(crate) query: String,
    pub(crate) highlighted: usize,
}

impl ChatDraft {
    /// Whether the draft holds nothing.
    ///
    /// port: the origin checks the same fields of its draft
    /// (`draftIsEmpty`): a draft that edits a message is not empty, because
    /// the message it edits is still the one the user is working on.
    pub(crate) fn is_empty(&self) -> bool {
        self.text.is_empty()
            && self.reply_to_message_id.is_none()
            && self.editing_message_id.is_none()
            && self.mentions.is_empty()
    }
}

/// The switcher that cycles through the conversations.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ChatSwitcher {
    pub(crate) chat_ids: Vec<String>,
    pub(crate) highlighted: usize,
}

/// The panel with the details of one conversation.
pub(crate) struct ChatInfoState {
    pub(crate) chat_id: String,
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
    pub(crate) info: Option<whatfast_protocol::GetChatInfoResponse>,
    pub(crate) media_tab: String,
    pub(crate) media_loading: bool,
    pub(crate) media_items: Vec<whatfast_protocol::Message>,
    pub(crate) media_counts: Option<(u32, u32, u32)>,
}

/// The menu that the right click opens on a row of the list of conversations.
///
/// port: the `chat-context-menu` of the origin
/// (`tauri/src/components/Sidebar.tsx`): it opens where the pointer is and
/// it works on the conversation under the pointer.
pub(crate) struct ChatContextMenu {
    /// The conversation the menu works on.
    pub(crate) chat_id: String,
    /// Where the pointer was when the menu opened, in pixels of the window.
    pub(crate) position: Point<Pixels>,
}

/// The menu of a member of a group, opened from the name over a message.
///
/// port: WhatsApp opens the card of the sender with the options of a
/// participant: write to them, answer in private and copy the number.
#[derive(Clone)]
pub(crate) struct ParticipantMenu {
    /// The group where the member wrote.
    pub(crate) chat_id: String,
    /// The jid of the member that wrote the message.
    pub(crate) participant_id: String,
    /// The name the header of the message shows.
    pub(crate) name: String,
    /// The number the message carries, when it carries one.
    pub(crate) phone_number: String,
    /// Whether the header shows the number beside the name.
    pub(crate) shows_number: bool,
    /// The message the menu was opened from.
    pub(crate) message_id: String,
    /// The preview of that message, for the private answer.
    pub(crate) preview: String,
    /// Where the pointer was, in pixels of the window.
    pub(crate) position: Point<Pixels>,
}

/// The private answer to a message of a group: the text goes to the direct
/// conversation of the member, quoting the group message.
#[derive(Clone)]
pub(crate) struct PrivateReply {
    pub(crate) group_chat_id: String,
    pub(crate) message_id: String,
    pub(crate) author: String,
    pub(crate) preview: String,
}

/// The menu that the right click opens over the picture of the viewer.
///
/// WhatsApp offers the copy of the picture where the pointer is: the viewer
/// works on the picture on screen, so the menu only remembers the place.
pub(crate) struct ImageContextMenu {
    pub(crate) position: Point<Pixels>,
}

/// The actions of the menu of a row of the list of conversations.
///
/// port: the items of the `chat-context-menu` of the origin
/// (`tauri/src/components/Sidebar.tsx`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ChatContextAction {
    /// Pins or unpins the conversation.
    Pin,
    /// Mutes or unmutes the conversation.
    Mute,
    /// Archives or unarchives the conversation.
    Archive,
    /// Marks the conversation as a favorite, or takes the mark away.
    Favorite,
    /// Marks the conversation as read.
    MarkRead,
    /// Marks the conversation as unread.
    MarkUnread,
    /// Blocks or unblocks the contact.
    Block,
    /// Clears all messages in the conversation while keeping it in the list.
    Clear,
    /// Deletes the conversation and its messages.
    Delete,
}

/// The menu of the options of a conversation.
///
/// The reference of WhatsApp Desktop has many more rows (the calls, the
/// temporary messages, the export, the report): the menu only draws the
/// ones the app can do.
pub(crate) struct ChatMenu {
    /// The conversation the menu is of.
    pub(crate) chat_id: String,
    /// Where the menu opens, in pixels of the window.
    pub(crate) position: Point<Pixels>,
}

/// The picker of the sound of one conversation.
///
/// The rows are the built-ins, the file of the user and silence, plus the
/// one that clears the choice and follows the profile again. It opens from
/// the menu of the options of the chat, where the mute lives.
pub(crate) struct ChatSoundMenu {
    /// The conversation the sound is of.
    pub(crate) chat_id: String,
    /// Where the picker opens, in pixels of the window.
    pub(crate) position: Point<Pixels>,
}

/// The actions of the menu of the options of a conversation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ChatMenuAction {
    /// Opens the info of the contact.
    Info,
    /// Searches in the conversation.
    Search,
    /// Mutes or unmutes the conversation.
    Mute,
    /// Picks the sound of the messages that arrive in the conversation.
    Sound,
    /// Marks the conversation as a favorite, or takes the mark away.
    Favorite,
    /// Blocks or unblocks the contact.
    Block,
    /// Clears all messages in the conversation while keeping it in the list.
    Clear,
    /// Deletes the conversation and its messages.
    Delete,
}

/// The tab of the panel of the composer.
///
/// The panel of the reference has three tabs: the emojis, the pictures with
/// movement and the stickers. The app has no pictures with movement, so
/// that tab is drawn but it cannot be pressed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PanelTab {
    /// The emojis.
    Emoji,
    /// The pictures with movement.
    Gif,
    /// The stickers.
    Sticker,
}

/// Transient state for one peer. Each chat keeps a sender-keyed collection so
/// concurrent group participants do not overwrite one another.
pub(crate) struct TypingIndicator {
    pub(crate) sender_name: String,
    pub(crate) recording: bool,
    pub(crate) expires_at: Instant,
}

/// The card the composer draws above the field when the draft carries a link.
///
/// `url` is the first link of the draft the card belongs to. `title` and
/// `description` are what the sidecar answered; both empty means no card is
/// drawn (the page had none, or its answer is still on the way when
/// `loading` is set). `dismissed_url` is the link the user closed with the
/// X: it does not come back while the same link stays in the draft.
///
/// The request waits for a pause in the typing: every keystroke moves
/// `pending_url`, and only the second sweep asks for the link that stayed.
#[derive(Default)]
pub(crate) struct ComposerLinkPreview {
    pub(crate) url: String,
    pub(crate) title: String,
    pub(crate) description: String,
    pub(crate) loading: bool,
    pub(crate) dismissed_url: String,
    pub(crate) pending_url: String,
    pub(crate) pending_since: Option<Instant>,
}

impl ComposerLinkPreview {
    /// Whether the card is worth drawing: a link with something to show.
    pub(crate) fn visible(&self) -> bool {
        !self.url.is_empty() && (!self.title.is_empty() || !self.description.is_empty())
    }
}

/// What the local search found.
#[derive(Clone, Debug, Default)]
pub(crate) struct SearchResults {
    pub(crate) contacts: Vec<ContactSearchResult>,
    pub(crate) groups: Vec<Chat>,
    pub(crate) messages: Vec<MessageSearchResult>,
}

/// One row of the list of results of the local search.
#[derive(Clone, Debug)]
pub(crate) enum SearchResultRow {
    Header {
        title: &'static str,
    },
    Contact {
        result_index: usize,
        source_index: usize,
    },
    Group {
        result_index: usize,
        source_index: usize,
    },
    Message {
        result_index: usize,
        source_index: usize,
    },
}

/// What a result of the local search points at.
#[derive(Clone, Debug)]
pub(crate) enum SearchTarget {
    Contact(String),
    Group(Chat),
    Message {
        chat: Option<Chat>,
        chat_id: String,
        message_id: String,
    },
}

impl SearchResults {
    pub(crate) fn len(&self) -> usize {
        self.contacts.len() + self.groups.len() + self.messages.len()
    }

    pub(crate) fn target(&self, mut index: usize) -> Option<SearchTarget> {
        if let Some(contact) = self.contacts.get(index) {
            return Some(SearchTarget::Contact(contact.contact_jid.clone()));
        }
        index = index.checked_sub(self.contacts.len())?;
        if let Some(group) = self.groups.get(index) {
            return Some(SearchTarget::Group(group.clone()));
        }
        index = index.checked_sub(self.groups.len())?;
        self.messages
            .get(index)
            .map(|message| SearchTarget::Message {
                chat: message.chat.clone(),
                chat_id: message.chat_id.clone(),
                message_id: message.message_id.clone(),
            })
    }

    pub(crate) fn rows(&self) -> Vec<SearchResultRow> {
        let mut rows = Vec::with_capacity(self.len() + 3);
        if !self.contacts.is_empty() {
            rows.push(SearchResultRow::Header {
                title: i18n::t("Contacts"),
            });
            rows.extend(self.contacts.iter().enumerate().map(|(result_index, _)| {
                SearchResultRow::Contact {
                    result_index,
                    source_index: result_index,
                }
            }));
        }
        if !self.groups.is_empty() {
            rows.push(SearchResultRow::Header {
                title: i18n::t("Chats"),
            });
            rows.extend(
                self.groups
                    .iter()
                    .enumerate()
                    .map(|(offset, _)| SearchResultRow::Group {
                        result_index: self.contacts.len() + offset,
                        source_index: offset,
                    }),
            );
        }
        if !self.messages.is_empty() {
            rows.push(SearchResultRow::Header {
                title: i18n::t("Messages"),
            });
            rows.extend(self.messages.iter().enumerate().map(|(offset, _)| {
                SearchResultRow::Message {
                    result_index: self.contacts.len() + self.groups.len() + offset,
                    source_index: offset,
                }
            }));
        }
        rows
    }

    pub(crate) fn row_index_for_result(&self, result_index: usize) -> Option<usize> {
        let mut row_start = 0;
        let mut result_start = 0;
        for count in [self.contacts.len(), self.groups.len(), self.messages.len()] {
            if count == 0 {
                continue;
            }
            row_start += 1; // section header
            if result_index < result_start + count {
                return Some(row_start + result_index - result_start);
            }
            row_start += count;
            result_start += count;
        }
        None
    }
}

impl ChatSwitcher {
    pub(crate) fn new(
        chat_ids: Vec<String>,
        reverse: bool,
        selected_is_first: bool,
    ) -> Option<Self> {
        // With the active chat at the front there must be something else to
        // switch to; without one, any single candidate is a valid target.
        let min_len = if selected_is_first { 2 } else { 1 };
        if chat_ids.len() < min_len {
            return None;
        }
        let highlighted = match (reverse, selected_is_first) {
            (true, _) => chat_ids.len() - 1,
            (false, true) => 1,
            (false, false) => 0,
        };
        Some(Self {
            chat_ids,
            highlighted,
        })
    }

    pub(crate) fn cycle(&mut self, reverse: bool) {
        if reverse {
            self.highlighted = self
                .highlighted
                .checked_sub(1)
                .unwrap_or(self.chat_ids.len() - 1);
        } else {
            self.highlighted = (self.highlighted + 1) % self.chat_ids.len();
        }
    }

    pub(crate) fn selected_chat_id(&self) -> Option<&str> {
        self.chat_ids.get(self.highlighted).map(String::as_str)
    }
}

/// Puts a conversation at the front of the recency history.
fn record_recent_chat(history: &mut Vec<String>, chat_id: &str) {
    history.retain(|existing| existing != chat_id);
    history.insert(0, chat_id.to_owned());
    history.truncate(MAX_RECENT_CHATS);
}

/// Follows a conversation that was merged into another one.
fn remap_recent_chat_ids(history: &mut Vec<String>, old_id: &str, new_id: &str) {
    for chat_id in history.iter_mut() {
        if chat_id == old_id {
            *chat_id = new_id.to_owned();
        }
    }
    let mut seen = HashSet::new();
    history.retain(|chat_id| seen.insert(chat_id.clone()));
    history.truncate(MAX_RECENT_CHATS);
}

/// Los digitos del numero de una conversacion directa, cuando los tiene.
///
/// El id de un chat es el jid: `5491122334455@s.whatsapp.net`. Un grupo no
/// tiene numero y devuelve `None`.
fn phone_of_chat(chat_id: &str) -> Option<&str> {
    let (user, server) = chat_id.split_once('@')?;
    if server != "s.whatsapp.net" && server != "c.us" {
        return None;
    }
    let phone = user.split(':').next().unwrap_or(user);
    if phone.is_empty() {
        return None;
    }
    Some(phone)
}

/// The jid that opens the direct conversation of a member of a group.
///
/// The member may be written with a lid; the phone number of the directory of
/// the group names the conversation that WhatsApp knows.
fn participant_contact_jid(participant_id: &str, phone_number: &str) -> String {
    let digits = |value: &str| {
        value
            .chars()
            .filter(char::is_ascii_digit)
            .collect::<String>()
    };
    let member = digits(participant_id);
    let phone = digits(phone_number);
    // El campo del telefono de un mensaje de grupo suele llevar el mismo lid
    // del remitente: en ese caso el jid del miembro es el que vale.
    if participant_id.ends_with("@lid") && !phone.is_empty() && phone != member {
        format!("{phone}@s.whatsapp.net")
    } else {
        participant_id.to_string()
    }
}

/// Follows the draft of a conversation that was merged into another one.
fn remap_chat_draft(
    drafts: &mut HashMap<String, ChatDraft>,
    old_id: &str,
    new_id: &str,
    old_was_selected: bool,
) {
    let Some(old_draft) = drafts.remove(old_id) else {
        return;
    };
    if old_was_selected {
        drafts.insert(new_id.to_owned(), old_draft);
    } else {
        drafts.entry(new_id.to_owned()).or_insert(old_draft);
    }
}

impl ReactionDetails {
    fn new(chat_id: String, message: &whatfast_protocol::Message, emoji: String) -> Option<Self> {
        let reactions = reactions_for_emoji(message, &emoji);
        (!reactions.is_empty()).then(|| Self {
            chat_id,
            message_id: message.id.clone(),
            emoji,
            reactions: Rc::new(reactions),
        })
    }
}

/// The picture of a call converted to what the atlas of the interface paints:
/// both ends use the fixed geometry of the call.
fn call_image(decoded: crate::call_video::Decoded) -> Option<Arc<gpui::RenderImage>> {
    crate::video::render_image(crate::video::VideoFrame {
        width: crate::call_video::WIDTH,
        height: crate::call_video::HEIGHT,
        bgra: decoded.bgra,
    })
}

/// Where the self-update of the app stands.
///
/// The phase drives both the lines of the settings panel and which button it
/// offers: the check, the download and the install are three steps that the
/// user can leave between.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum UpdatePhase {
    /// Nothing asked yet.
    #[default]
    Idle,
    /// The manifest is on its way.
    Checking,
    /// The published version is this one.
    UpToDate,
    /// A newer version is published.
    Available,
    /// The two files are on their way.
    Downloading,
    /// The files are on disk and the restart installs them.
    Ready,
    /// The files are moving into place.
    Installing,
    /// This platform has no package that the app can install itself.
    Unsupported,
    /// The last step failed; `update_error` says why.
    Failed,
}

/// The state of the application.
pub(crate) struct Whatfast {
    pub(crate) rpc: RpcClient,
    pub(crate) store: Store,
    /// The live call's audio pipes: the microphone stream and the playout
    /// sink. Both exist only while a call is connected.
    call_capture: Option<crate::call_audio::Capture>,
    call_playback: Option<Arc<crate::call_audio::Playback>>,
    /// The id whose audio the pump task is carrying.
    call_audio_id: Option<String>,
    /// The live call's video: the camera, the decoder of the peer and the
    /// decoder of the local preview. All three exist only with video on.
    call_camera: Option<crate::call_video::Camera>,
    call_decoder: Option<crate::call_video::Decoder>,
    local_decoder: Option<crate::call_video::Decoder>,
    /// The id whose video the pump task is carrying.
    call_video_id: Option<String>,
    /// Bumped whenever the video stops: a pump of an older generation exits
    /// at its next step, so two calls never paint each other.
    call_video_generation: u64,
    /// What the overlay paints: the pictures of both ends and the reason the
    /// video is not there, when it is not.
    pub(crate) call_video: crate::call_view::CallVideo,
    pub(crate) composer: Entity<InputState>,
    /// El cache de las imagenes decodificadas. GPUI guarda todas para
    /// siempre: un sticker animado son cientos de cuadros de 512×512.
    pub(crate) images: Entity<crate::image_cache::BoundedImageCache>,
    /// The pictures that the user pasted or picked and that wait for the
    /// button of the send, the same way the reference shows them over the
    /// field of the message.
    pub(crate) pending_images: PendingImages,
    /// Los archivos que no son fotos y esperan el boton de mandar.
    pub(crate) pending_files: PendingFiles,
    /// La tarjeta que confirma que un archivo soltado entro al mensaje.
    pub(crate) drop_flash: Option<DropFlash>,
    /// Numero del ultimo soltado: un temporizador viejo no apaga la tarjeta
    /// de uno nuevo.
    pub(crate) drop_flash_serial: u64,
    pub(crate) chat_search_open: bool,
    pub(crate) chat_search_input: Entity<InputState>,
    pub(crate) chat_search_query: String,
    pub(crate) chat_search_matches: Vec<String>,
    pub(crate) chat_search_current: usize,
    pub(crate) search_input: Entity<InputState>,
    pub(crate) search_query: String,
    pub(crate) search_results: SearchResults,
    pub(crate) search_generation: u64,
    pub(crate) search_highlighted: usize,
    pub(crate) search_error: Option<String>,
    pub(crate) search_scroll: VirtualListScrollHandle,
    pub(crate) search_smooth_scroll: SmoothScrollState,
    pub(crate) search_target_message_id: Option<String>,
    pub(crate) pending_search_scroll_id: Option<String>,
    pub(crate) pending_top_scroll_id: Option<String>,
    pub(crate) emoji_search: Entity<InputState>,
    pub(crate) emoji_query: String,
    pub(crate) emoji_category: EmojiCategory,
    pub(crate) emoji_results: Rc<Vec<&'static emojis::Emoji>>,
    pub(crate) emoji_target: Option<EmojiTarget>,
    /// La posicion de la rejilla de emojis del panel del compositor.
    pub(crate) emoji_scroll: UniformListScrollHandle,
    pub(crate) reaction_details: Option<ReactionDetails>,
    /// La posicion de la lista de quienes reaccionaron.
    pub(crate) reaction_details_scroll: UniformListScrollHandle,
    /// La posicion de los resultados de la paleta de comandos.
    pub(crate) command_palette_scroll: ScrollHandle,
    /// La posicion de la lista de los atajos.
    pub(crate) shortcuts_help_scroll: ScrollHandle,
    /// La posicion del registro de las estadisticas de desarrollo.
    pub(crate) dev_stats_scroll: ScrollHandle,
    /// La posicion de la lista de contactos del dialogo de crear grupo.
    pub(crate) create_group_scroll: ScrollHandle,
    /// La posicion de la lista de archivos compartidos de la info del chat.
    pub(crate) chat_info_media_scroll: ScrollHandle,
    /// La posicion de la lista de canales de las newsletters.
    pub(crate) newsletter_list_scroll: ScrollHandle,
    /// La posicion de la lista de publicaciones del canal abierto.
    pub(crate) newsletter_posts_scroll: ScrollHandle,
    pub(crate) image_viewer: Option<ImageViewer>,
    /// El visor a pantalla completa de los Zaps.
    pub(crate) zap_viewer: Option<ZapViewerState>,
    /// El compositor de un Zap que se esta por enviar.
    pub(crate) zap_composer: Option<ZapComposerState>,
    /// El pie de foto opcional del modal de Zap.
    pub(crate) zap_caption_input: Entity<InputState>,
    /// Cuenta los Zaps enviados para el destello del boton.
    pub(crate) zap_flash_serial: u64,
    /// Generacion unica del visor de Zaps: los relojes viejos se apagan solos.
    pub(crate) zap_viewer_generation: u64,
    /// La foto de perfil ampliada, cuando el usuario la mantuvo apretada.
    pub(crate) avatar_viewer: Option<AvatarViewer>,
    /// La foto que se esta apretando y desde cuando: el toque abre el estado
    /// y mantenerla apretada la amplia.
    pub(crate) avatar_press: Option<(String, Instant)>,
    pub(crate) image_context_menu: Option<ImageContextMenu>,
    /// Whether the row of quick reactions of the viewer is open.
    pub(crate) viewer_reactions_open: bool,
    /// Whether the card with the information of the message is open.
    pub(crate) viewer_info_open: bool,
    pub(crate) replying_to_message_id: Option<String>,
    pub(crate) chat_drafts: HashMap<String, ChatDraft>,
    /// Whether `chat_drafts` changed since the last write to the disk.
    pub(crate) drafts_dirty: bool,
    /// When the drafts were written the last time.
    pub(crate) drafts_saved_at: Instant,
    /// The error the toast shows and when it appeared: the sweep closes it
    /// after a few seconds so a stale red box does not stay over the window.
    pub(crate) toast_error_seen: Option<String>,
    pub(crate) toast_error_at: Instant,
    pub(crate) recent_chat_ids: Vec<String>,
    pub(crate) chat_switcher: Option<ChatSwitcher>,
    pub(crate) chat_info: Option<ChatInfoState>,
    pub(crate) chat_context_menu: Option<ChatContextMenu>,
    /// The card of a member of a group, opened from the name over a message.
    pub(crate) participant_menu: Option<ParticipantMenu>,
    /// The private answer armed from a group message: the text goes to the
    /// direct conversation, quoting the message of the group.
    pub(crate) private_reply: Option<PrivateReply>,
    /// The private answer that waits for the direct conversation to open.
    pub(crate) pending_private_reply: Option<PrivateReply>,
    pub(crate) chat_menu: Option<ChatMenu>,
    /// The picker of the sound of one conversation, opened from its menu.
    pub(crate) chat_sound_menu: Option<ChatSoundMenu>,
    pub(crate) mention_picker: Option<MentionPicker>,
    pub(crate) mention_directories: HashMap<String, Vec<ChatParticipant>>,
    pub(crate) mention_directory_pending: HashSet<String>,
    pub(crate) typing_indicators: HashMap<String, HashMap<String, TypingIndicator>>,
    pub(crate) typing_signal: Option<(String, Instant)>,
    pub(crate) focus_handle: FocusHandle,
    /// The one view that occupies the column next to the rail.
    pub(crate) sidebar_view: SidebarView,
    pub(crate) dev_stats_open: bool,
    pub(crate) dev_stats_snapshot: Option<crate::dev_stats::DevStatsSnapshot>,
    pub(crate) command_palette: crate::command_palette::CommandPaletteState,
    pub(crate) active_focus_zone: FocusZone,
    pub(crate) focused_message_id: Option<String>,
    pub(crate) show_shortcuts_help: bool,
    pub(crate) high_contrast: bool,
    pub(crate) reduced_motion: bool,
    pub(crate) do_not_disturb: bool,
    pub(crate) active_chat_folder: Option<String>,
    pub(crate) last_activity: Instant,
    /// The mentions travel with the text: without them a queued `@Name` is
    /// sent as plain text when the connection comes back.
    pub(crate) offline_outbox: Vec<QueuedText>,
    pub(crate) ui_scale: f32,
    /// The settings of the profile, as the file keeps them.
    pub(crate) settings: Settings,
    /// Whether the app asks the releases for a newer version when it starts.
    pub(crate) check_updates: bool,
    /// Where the self-update stands: the settings panel paints it.
    pub(crate) update_phase: UpdatePhase,
    /// The version of the release that is available, when there is one.
    pub(crate) update_version: String,
    /// The reason of the last failure, as the panel shows it.
    pub(crate) update_error: String,
    /// The release that is downloaded or ready to install.
    pub(crate) update_manifest: Option<crate::update::Manifest>,
    /// The folder with the two files of the release.
    pub(crate) update_staging: Option<PathBuf>,
    /// The bytes of the download that arrived, and the size of the file.
    pub(crate) update_received: u64,
    pub(crate) update_total: u64,
    /// When the files became ready. A click that started on the Download
    /// button must not install them by landing on the button that replaced
    /// it: the install waits a moment.
    pub(crate) update_ready_at: Option<Instant>,
    /// The air between rows and messages, mirrored for the hot path of the
    /// drawing.
    pub(crate) density: Density,
    /// The width of the thread of the messages, as the last frame measured
    /// it: the bubble asks for its widest part of it.
    pub(crate) message_wrap_width: gpui::Pixels,
    /// Whether a plain Enter sends the message.
    pub(crate) enter_to_send: bool,
    /// Whether the chat list stays beside the conversation.
    pub(crate) split_view: bool,
    /// Whether the wallpaper and the smooth scrolling are off.
    pub(crate) battery_saver: bool,
    /// The theme in use: a builtin id or the id of a custom one.
    pub(crate) theme_id: String,
    /// The themes the user made.
    pub(crate) custom_themes: Vec<AppTheme>,
    /// The custom theme whose colors are being edited.
    pub(crate) editing_theme: Option<String>,
    /// The token of the theme whose value the field of the editor holds.
    pub(crate) editing_token: Option<ThemeToken>,
    /// The hex value the user is typing for [`Self::editing_token`].
    pub(crate) theme_token_draft: String,
    /// The field of the value of a token.
    pub(crate) theme_token_input: Entity<InputState>,
    /// The queue of the toasts of the system.
    pub(crate) notifier: Notifier,
    /// The queue of the sounds of the messages.
    pub(crate) sounds: Sounds,
    pub(crate) chat_scroll: UniformListScrollHandle,
    pub(crate) chat_smooth_scroll: SmoothScrollState,
    pub(crate) message_scroll: VirtualListScrollHandle,
    pub(crate) message_smooth_scroll: SmoothScrollState,
    pub(crate) chat_info_scroll: ScrollHandle,
    pub(crate) chat_info_smooth_scroll: SmoothScrollState,
    pub(crate) settings_scroll: ScrollHandle,
    pub(crate) settings_smooth_scroll: SmoothScrollState,
    /// El campo de busqueda de la pantalla de ajustes: filtra las secciones por
    /// su titulo y su descripcion.
    pub(crate) settings_search: Entity<InputState>,
    pub(crate) scroll_to_bottom_generation: Option<u64>,
    pub(crate) messages_scrolled_up: bool,
    pub(crate) sticky_date_label: Option<String>,
    pub(crate) last_event_sequence: u64,
    /// Cuantas veces se volvio a preguntar el estado de la cuenta antes de
    /// mandar al usuario a la pantalla del QR.
    pub(crate) auth_probe: u8,
    /// La cuenta ya dijo que hay un dispositivo vinculado.
    pub(crate) account_ready: bool,
    pub(crate) pending_prepend_anchor: Option<(String, Point<Pixels>)>,
    pub(crate) newer_load_failed: bool,
    /// Cuando puede salir el proximo intento de confirmar un leido. Un
    /// intento fallido espera unos segundos en vez de uno por cuadro.
    pub(crate) mark_read_retry_at: Option<Instant>,
    pub(crate) message_generation: u64,
    pub(crate) sync_complete_reloaded: bool,
    pub(crate) confirming_logout: bool,
    pub(crate) avatar_attempted: HashSet<String>,
    pub(crate) avatar_retries: HashMap<String, u8>,
    pub(crate) participant_avatar_attempted: HashSet<String>,
    pub(crate) image_download_attempted: HashSet<(String, String)>,
    pub(crate) image_download_queue: VecDeque<(String, String)>,
    pub(crate) image_failures: HashMap<(String, String), String>,
    /// Las fotos de las respuestas de los bots ya bajadas, por direccion.
    pub(crate) bot_pictures: HashMap<String, String>,
    /// Las direcciones de las fotos de los bots que ya se pidieron.
    pub(crate) bot_picture_requested: HashSet<String>,
    /// Las direcciones de las fotos de los bots que el servidor ya no
    /// entrega: el enlace firmado vencio y reabrirlas no sirve.
    pub(crate) bot_picture_failures: HashSet<String>,
    /// Las fotos de los bots que esperan su turno de descarga.
    pub(crate) bot_picture_queue: VecDeque<(String, String)>,
    pub(crate) sticker_preparing: bool,
    pub(crate) reaction_repair_attempted: HashSet<String>,
    pub(crate) latest_reaction_intents: HashMap<(String, String), String>,
    /// The generation of every vote of a poll that is in flight, so an old
    /// answer cannot overwrite a newer intent of the user.
    pub(crate) poll_vote_generations: HashMap<(String, String), u64>,
    /// The poll of every message with a vote in flight, kept to roll the
    /// optimistic change back and to protect it from stale snapshots.
    pub(crate) pending_poll_votes: HashMap<(String, String), (u64, whatfast_protocol::PollContent)>,
    /// The message of every deletion in flight, kept to roll the optimistic
    /// change back.
    pub(crate) pending_message_deletes: HashMap<(String, String), whatfast_protocol::Message>,
    /// The generation of every pin of a message that is in flight.
    pub(crate) pin_generations: HashMap<(String, String), u64>,
    /// The attachments whose download was already asked for.
    pub(crate) attachment_download_attempted: HashSet<(String, String)>,
    /// Attachments that arrived while the four download slots were busy.
    pub(crate) attachment_download_queue: VecDeque<(String, String)>,
    /// Audios que llegaron y esperan su turno. Tienen cola propia porque son
    /// chicos y son lo primero que el usuario toca.
    pub(crate) audio_download_queue: VecDeque<(String, String)>,
    /// The attachments whose download failed.
    pub(crate) attachment_failures: HashMap<(String, String), String>,
    /// The attachment that the user asked to open and that is not in the
    /// disk yet: it goes to the program of the system when it arrives.
    pub(crate) attachment_open_requested: Option<(String, String)>,
    /// The attachment that the user asked to download: it is copied to the
    /// folder of the downloads when the file arrives, without opening it.
    pub(crate) attachment_save_requested: Option<(String, String)>,
    /// El video que el usuario pidio reproducir y que todavia no esta en el
    /// disco: arranca solo cuando el archivo llega.
    pub(crate) attachment_play_requested: Option<VideoKey>,
    /// Los stickers con sonido que el usuario toco y cuyo audio todavia se
    /// esta bajando: suenan cuando el archivo llega.
    pub(crate) sticker_sound_wanted: HashSet<(String, String)>,
    /// El video que la ventana esta reproduciendo, cuando hay uno.
    pub(crate) video: VideoPlayback,
    /// Whether the video is being watched in the viewer that fills the window.
    pub(crate) video_fullscreen: bool,
    /// El hilo que decodifica el video.
    pub(crate) video_engine: VideoEngine,
    /// El volumen de los videos, de 0 a 1, y si estan en silencio: el video
    /// que se abre despues arranca con el mismo sonido.
    pub(crate) video_volume: f32,
    pub(crate) video_muted: bool,
    /// La barra del volumen del reproductor de video.
    pub(crate) volume_slider: Entity<SliderState>,
    /// Whether the tick that moves the frames of the video is running.
    pub(crate) video_tick: bool,
    /// Whether the user is scrubbing a video progress bar right now.
    pub(crate) video_seek_dragging: Option<VideoKey>,
    /// Bounds of the video scrub bar being dragged.
    pub(crate) video_seek_drag_bounds: Option<gpui::Bounds<Pixels>>,
    /// Duration (seconds) of the video being scrubbed.
    pub(crate) video_seek_drag_duration: f32,
    /// Suppresses the synthetic click emitted after releasing a scrub drag.
    pub(crate) video_seek_suppress_click: bool,
    /// Last time a drag-seek command was dispatched to the video thread.
    pub(crate) video_seek_last_sent_at: Option<std::time::Instant>,
    /// Seek target waiting for a video download to finish before playback starts.
    pub(crate) video_seek_pending: Option<(VideoKey, f32)>,
    /// The icon of the application in the tray, when the shell took it.
    pub(crate) tray: Option<crate::tray::Tray>,
    /// The width of the column of the chats, before the scale of the screen.
    pub(crate) sidebar_width: f32,
    /// Whether the column of the chats is hidden, so the conversation takes
    /// the whole window.
    pub(crate) sidebar_hidden: bool,
    /// Whether the menu of the three dots of the column of the chats is open.
    pub(crate) chat_list_menu: bool,
    /// Whether the dialog that confirms the logout is open.
    pub(crate) confirm_logout_open: bool,
    /// Confirmation dialog before deleting a message.
    pub(crate) confirm_delete_message: Option<ConfirmDeleteMessage>,
    /// Confirmation dialog before clearing or deleting a conversation.
    pub(crate) confirm_chat_action: Option<ConfirmChatAction>,
    /// Whether the card that explains the view-once messages is open.
    pub(crate) view_once_info_open: bool,
    /// The dialog that creates a group, when it is open.
    pub(crate) create_group: Option<CreateGroupState>,
    /// The multiple selection of the chat list, while the mode is on.
    pub(crate) selection: Option<ChatSelection>,
    /// The multiple selection of the messages of the open conversation,
    /// while the mode is on.
    pub(crate) message_selection: Option<MessageSelection>,
    /// La lista virtual ya no va mensaje a mensaje: tres o mas fotos
    /// consecutivas ocupan una sola fila. Esta proyeccion se reconstruye en
    /// cada dibujo y la usan tambien los desplazamientos.
    pub(crate) display_rows: Vec<crate::render::ChatDisplayRow>,
    /// Los tamaños de esas filas, en el mismo orden que `display_rows`.
    pub(crate) display_sizes: Rc<Vec<gpui::Size<Pixels>>>,
    /// Fotos cuyo archivo aun no estaba en disco cuando se pidio guardar.
    pending_image_saves: HashMap<(String, String), PendingImageSave>,
    /// Grupos de descarga en curso: uno por pulsacion de "guardar todo".
    image_save_batches: HashMap<String, ImageSaveBatch>,
    /// Whether the window is covered by the PIN of the app lock.
    pub(crate) locked: bool,
    /// The digits of the PIN written in the lock screen.
    pub(crate) pin_buffer: String,
    /// The error of the last unlock attempt.
    pub(crate) lock_error: Option<String>,
    /// The dialog that turns the PIN on or off, when it is open.
    pub(crate) pin_dialog: Option<PinDialog>,
    /// Whether the border of the column of the chats is being dragged.
    pub(crate) sidebar_dragging: bool,
    /// The voice note that the window is playing, when there is one.
    pub(crate) voice: VoiceState,
    /// The thread of the sound of the voice notes.
    pub(crate) voice_audio: VoiceAudio,
    /// Whether the tick that moves the wave of the voice note is running.
    pub(crate) voice_tick: bool,
    /// The thread of the microphone that records the notes.
    pub(crate) recorder: VoiceRecorder,
    /// The note that is being recorded, when there is one.
    pub(crate) recording: Option<RecordingState>,
    /// Whether the tick that counts the recording is running.
    pub(crate) recording_tick: bool,
    /// Whether the health of the local database is being checked.
    pub(crate) integrity_checking: bool,
    /// The space the media cache takes on this device, when it was read.
    pub(crate) storage_usage: Option<whatfast_protocol::StorageUsageResponse>,
    /// Whether the media cache is being cleared.
    pub(crate) storage_clearing: bool,
    /// Whether the library of stickers is being loaded.
    pub(crate) sticker_library_loading: bool,
    /// Whether a change of the library arrived while the tray was showing it.
    /// The one-second sweep asks for the library once per burst instead of
    /// once per event: a download of hundreds of stickers reports every six
    /// files, and every report redrew the whole grid.
    pub(crate) sticker_refresh_pending: bool,
    /// Whether the newsletters are being loaded.
    pub(crate) newsletters_loading: bool,
    /// The newsletter whose posts are open.
    pub(crate) selected_newsletter: Option<String>,
    /// When the statuses of the profile were read the last time.
    pub(crate) last_status_refresh: Instant,
    /// El enlace de WhatsApp que llego de afuera y todavia no abrio su
    /// conversacion.
    pub(crate) pending_link: Option<crate::deeplink::Link>,
    /// Cuando salio el ultimo pedido de abrir la conversacion del enlace, para
    /// no repetirlo en cada barrido mientras la respuesta viaja.
    pub(crate) pending_link_at: Option<Instant>,
    /// Cuando se miro el perfil por ultimo en busca de un enlace que dejo otra
    /// instancia.
    pub(crate) pending_link_check_at: Instant,
    /// The column of icons at the left of the window.
    pub(crate) nav_rail: Entity<NavRail>,
    /// The strip of the open chats.
    pub(crate) tab_strip: Entity<TabStrip>,
    /// The editor of a picture, when it is open.
    pub(crate) media_editor: Option<Entity<MediaEditor>>,
    /// Target of media editor (Chat or Status).
    pub(crate) media_editor_target: MediaEditorTarget,
    /// Confirm delete status message id modal.
    pub(crate) confirm_delete_status: Option<String>,
    /// The panel of the newsletters.
    pub(crate) newsletter_panel: NewsletterPanel,
    /// The strip of the states of the contacts.
    pub(crate) status_strip: StatusStrip,
    /// The screen of the agents and the tray of their drafts.
    pub(crate) agents_panel: AgentsPanel,
    /// The fast mode of the chat: the question to an agent about the open
    /// conversation, and the answer it writes into the composer.
    pub(crate) quick_ask: QuickAsk,
    /// The drafts of the agents that wait for the open chat, newest first.
    ///
    /// They are read from `agents.db`, which belongs to the profile and not to
    /// the window: another process writes it while the conversation is open.
    pub(crate) agent_drafts: Vec<whatfast_auto::Draft>,
    /// When [`Whatfast::agent_drafts`] was read last, so the sweep of the
    /// second does not open the database on every step.
    pub(crate) agent_drafts_read: Instant,
    /// The automations of the profile: the tasks of the timer.
    pub(crate) automations_panel: AutomationsPanel,
    /// Las respuestas automaticas del perfil: la configuracion y las reglas
    /// de preguntas frecuentes que el sidecar mira antes de contestar.
    pub(crate) autoreply_panel: AutoreplyPanel,
    /// The panel of the members of a group.
    pub(crate) member_panel: MemberPanel,
    /// The tray of the stickers.
    pub(crate) sticker_tray: StickerTray,
    /// Whether the tray of the stickers is open.
    pub(crate) sticker_tray_open: bool,
    /// The tray of GIFs.
    pub(crate) gif_tray: crate::gif_tray::GifTray,
    /// Whether the GIF tray is open.
    pub(crate) gif_tray_open: bool,
    /// The card the composer draws above the field when the draft carries a
    /// link: what the sidecar answered for its first url.
    pub(crate) composer_link: ComposerLinkPreview,
    /// The tab of the panel of the composer.
    pub(crate) panel_tab: PanelTab,
    /// The menu of a message, when it is open.
    pub(crate) message_menu: Option<Entity<MessageMenu>>,
    /// The dialog to forward a message.
    pub(crate) forward_picker: Option<Entity<ForwardPicker>>,
    /// The form of a poll.
    pub(crate) poll_composer: Option<Entity<PollComposer>>,
    /// The button of the clip of the composer.
    pub(crate) attachment_bar: Entity<AttachmentBar>,
    pub(crate) _subscriptions: Vec<Subscription>,
    /// La suscripción del editor abierto. Se reemplaza al abrir otro editor y
    /// no se acumula en `_subscriptions`, que vive lo que vive la ventana.
    pub(crate) media_editor_subscription: Option<Subscription>,
    /// La configuracion abierta del panel: una sola, como un acordeon.
    pub(crate) settings_open: Option<&'static str>,
    /// Las cuentas del disco, como estaban cuando se abrio el panel.
    pub(crate) profiles: Vec<crate::profiles::Profile>,
    /// El error de la ultima vez que se abrio o creo una cuenta.
    pub(crate) profile_error: Option<String>,
    /// True while a user-initiated hard restart is killing stray backends.
    pub(crate) backend_restarting: bool,
    /// Pending open-chat message catch-up timestamp when `ChatUpserted`
    /// advances past the messages currently loaded in `Store`.
    pub(crate) pending_chat_sync_ts: Option<(String, i64)>,
}

/// What the client observed about the sequence number of an event.
#[derive(Debug, PartialEq, Eq)]
enum SequenceObservation {
    /// The event arrives in order.
    Accept,
    /// The backend skipped numbers: the local state is stale and the toast
    /// says which numbers were lost.
    Gap { last: u64, received: u64 },
    /// The event has no sequence number.
    Invalid,
    /// The event repeats a sequence the client already saw.
    Stale,
}

/// Observe the sequence number of an event against the last one the client saw.
///
/// The first event after the start establishes the baseline: it is not a gap,
/// because there is nothing to compare it with yet.
fn observe_event_sequence(last: u64, received: u64) -> SequenceObservation {
    if received == 0 {
        return SequenceObservation::Invalid;
    }
    if received <= last {
        return SequenceObservation::Stale;
    }
    if last != 0 && received > last.saturating_add(1) {
        return SequenceObservation::Gap { last, received };
    }
    SequenceObservation::Accept
}

/// Cuantos audios de un chat se piden apenas se abre la conversacion.
///
/// Una nota de voz pesa decenas de kilobytes y el usuario toca la primera que
/// ve: se adelantan las mas nuevas y el resto espera a que se dibuje el hilo.
const AUDIO_PREFETCH_PER_CHAT: usize = 25;

/// The media a message that just arrived asks to download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AutoDownload {
    None,
    Image,
    Attachment,
}

/// Decides whether the media of a fresh message is small enough and
/// downloadable. Whether the file is already on the disk is checked by the
/// caller, which owns the store.
/// Enqueues a pending media download. Foreground requests (`front = true`,
/// visible messages, manual clicks, and retries) move ahead of background
/// auto-downloads so the conversation the user is looking at never waits
/// behind other chats.
fn enqueue_download(queue: &mut VecDeque<(String, String)>, key: (String, String), front: bool) {
    if front {
        if let Some(pos) = queue.iter().position(|existing| existing == &key) {
            queue.remove(pos);
        }
        queue.push_front(key);
    } else if !queue.iter().any(|existing| existing == &key) {
        queue.push_back(key);
    }
}

fn auto_download_target(message: &Message, max_bytes: u64) -> AutoDownload {
    if message.from_me || message.revoked {
        return AutoDownload::None;
    }
    let fits = |size: u64| max_bytes == 0 || size <= max_bytes;
    match message.content.as_ref() {
        Some(whatfast_protocol::message::Content::Image(image))
            if image.downloadable && fits(image.file_size) =>
        {
            AutoDownload::Image
        }
        Some(whatfast_protocol::message::Content::Attachment(attachment))
            if attachment.downloadable
                && attachment.file_size > 0
                && fits(attachment.file_size) =>
        {
            AutoDownload::Attachment
        }
        _ => AutoDownload::None,
    }
}

/// Reports a request that could not even be queued: the sidecar is gone.
///
/// port: the origin showed the fatal screen when the bridge could not send a
/// request. The helper is a free function because the call borrows two
/// fields of the application at the same time: the store it writes and the
/// client it asks.
fn report_failed_request(store: &mut Store, request: anyhow::Result<u64>) {
    if request.is_err() {
        store.screen = Screen::Fatal;
        store.fatal_error = Some(
            i18n::t("Whatfast lost the connection with its backend. Restart Whatfast.").into(),
        );
    }
}

/// The colors of the accent that the custom themes offer.
pub(crate) const ACCENT_SWATCHES: [u32; 10] = [
    0x25d366, 0x00a884, 0x0a84ff, 0x7c4dff, 0xe91e63, 0xff5722, 0xf59e0b, 0x10b981, 0x06b6d4,
    0x64748b,
];

/// One color of the palette, darkened by a factor: the hover of the accent.
fn shade_color(color: u32, factor: f32) -> String {
    let red = (((color >> 16) & 0xff) as f32 * factor).round() as u32;
    let green = (((color >> 8) & 0xff) as f32 * factor).round() as u32;
    let blue = ((color & 0xff) as f32 * factor).round() as u32;
    format!("#{red:02x}{green:02x}{blue:02x}")
}

/// One color of the palette, with an alpha: the soft fill of the accent.
fn rgba_color(color: u32, alpha: f32) -> String {
    format!(
        "rgba({}, {}, {}, {alpha})",
        (color >> 16) & 0xff,
        (color >> 8) & 0xff,
        color & 0xff
    )
}

/// The color of the text that sits on top of the accent.
fn accent_foreground(color: u32) -> &'static str {
    let red = ((color >> 16) & 0xff) as f32 / 255.0;
    let green = ((color >> 8) & 0xff) as f32 / 255.0;
    let blue = (color & 0xff) as f32 / 255.0;
    let luminance = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
    if luminance > 0.55 {
        "#000000"
    } else {
        "#ffffff"
    }
}

/// The current instant, in milliseconds of the epoch.
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0)
}

/// How old a message can be and still be announced: the history of the sync
/// is older than this, and a notification for it would be noise.
const NOTIFICATION_MAX_AGE_MS: i64 = 60_000;

/// The title of the toast: the chat, the sender or the phone number.
///
/// port: `notificationTitle` of `tauri/src/lib/notification-policy.ts`.
fn notification_title(chat: &Chat, message: &Message) -> String {
    for candidate in [chat.title.as_str(), message.sender_name.as_str()] {
        if !candidate.is_empty() {
            return candidate.to_string();
        }
    }
    if !chat.phone_number.is_empty() {
        return whatfast_core::phone::format(&chat.phone_number);
    }
    i18n::t("New WhatsApp message").to_string()
}

/// The body of the toast: the text of the message or the kind of content.
///
/// port: `notificationBody` of `tauri/src/lib/notification-policy.ts`, with
/// the labels translated and the same cut at 180 characters.
fn notification_body(message: &Message, show_preview: bool) -> String {
    if !show_preview {
        return i18n::t("New message").to_string();
    }
    let mut body = i18n::t("Message").to_string();
    if message.revoked {
        body = i18n::t("This message was deleted").to_string();
    } else if let Some(content) = message.content.as_ref() {
        use whatfast_protocol::message::Content;
        body = match content {
            Content::Text(text) => text.text.clone(),
            Content::Image(image) => {
                if !image.caption.is_empty() {
                    image.caption.clone()
                } else if image.sticker {
                    i18n::t("Sticker").to_string()
                } else {
                    i18n::t("Photo").to_string()
                }
            }
            Content::Attachment(attachment) => {
                for candidate in [
                    attachment.caption.as_str(),
                    attachment.file_name.as_str(),
                    attachment.kind.as_str(),
                ] {
                    if !candidate.is_empty() {
                        return candidate.to_string();
                    }
                }
                i18n::t("Attachment").to_string()
            }
            Content::Contacts(contacts) => {
                if contacts.contacts.len() == 1 {
                    contacts
                        .contacts
                        .first()
                        .map(|contact| contact.display_name.clone())
                        .filter(|name| !name.is_empty())
                        .unwrap_or_else(|| i18n::t("Contact").to_string())
                } else {
                    i18n::t_args(
                        "{count} contacts",
                        &[("count", &contacts.contacts.len().to_string())],
                    )
                }
            }
            Content::Bot(bot) => {
                if bot.text.trim().is_empty() {
                    i18n::t("Bot answer").to_string()
                } else {
                    bot.text.clone()
                }
            }
            Content::Location(location) => {
                if !location.name.is_empty() {
                    location.name.clone()
                } else if !location.address.is_empty() {
                    location.address.clone()
                } else {
                    i18n::t("Location").to_string()
                }
            }
            Content::Unsupported(unsupported) if unsupported.type_name == "view_once" => {
                i18n::t("One-time message").to_string()
            }
            Content::Unsupported(unsupported) => {
                if !unsupported.fallback_text.is_empty() {
                    unsupported.fallback_text.clone()
                } else if !unsupported.type_name.is_empty() {
                    unsupported.type_name.clone()
                } else {
                    i18n::t("Message").to_string()
                }
            }
            Content::Interactive(interactive) => {
                if !interactive.text.is_empty() {
                    interactive.text.clone()
                } else {
                    i18n::t("Message").to_string()
                }
            }
            Content::Poll(_) => i18n::t("Message").to_string(),
        };
    }
    if body.chars().count() > 180 {
        body = body.chars().take(179).collect::<String>() + "\u{2026}";
    }
    body
}

/// The scale the profile stored, or the default one.
fn load_ui_scale() -> f32 {
    model_settings::load_ui_scale()
        .filter(|value| value.is_finite())
        .map(normalized_ui_scale)
        .unwrap_or(1.0)
}

/// Stores the scale of the interface in the profile.
fn save_ui_scale(scale: f32) -> std::io::Result<()> {
    model_settings::save_ui_scale(scale)
}

/// Applies the scale of the interface to the theme of the window.
fn apply_theme_scale(scale: f32, window: &mut Window, cx: &mut App) {
    crate::tokens::apply_theme_scale(scale, window, cx);
}

/// Forgets the save that was waiting for one attachment, when its download
/// failed: the next download of the same file must open it, not save it.
fn forget_attachment_request(request: &mut Option<(String, String)>, key: &(String, String)) {
    if request.as_ref() == Some(key) {
        *request = None;
    }
}

/// The name of a file that a download writes: the characters that the file
/// systems of the three platforms refuse are replaced, and the spaces around
/// the name go away.
fn sanitize_file_name(name: &str) -> String {
    let cleaned = name
        .trim()
        .chars()
        .map(|character| match character {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            character if character.is_control() => '_',
            character => character,
        })
        .collect::<String>();
    // Windows no crea un archivo con un punto o un espacio al final: el
    // nombre se guarda sin ellos.
    let cleaned = cleaned.trim_end_matches([' ', '.']);
    if cleaned.is_empty() {
        return String::new();
    }
    // `CON`, `NUL` o `COM1` nombran un dispositivo en Windows, con cualquier
    // extension: el nombre reservado no se puede usar como archivo.
    let stem = cleaned
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0');
    if reserved {
        format!("_{cleaned}")
    } else {
        cleaned.to_string()
    }
}

/// Reserva un nombre libre en la carpeta sin carrera entre hilos.
///
/// `create_new` crea el archivo o falla con `AlreadyExists`, y esa decision es
/// atomica en los tres sistemas: dos copias del mismo album nunca eligen el
/// mismo destino. El archivo vacio queda como reserva hasta que el `rename` de
/// la copia lo reemplaza; si la copia falla, el llamador lo borra.
fn reserve_destination(directory: &Path, stem: &str, extension: &str) -> std::io::Result<PathBuf> {
    let mut counter = 1;
    loop {
        let candidate = if counter == 1 {
            directory.join(format!("{stem}{extension}"))
        } else {
            directory.join(format!("{stem} ({counter}){extension}"))
        };
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                drop(file);
                return Ok(candidate);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                counter += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

/// Cambia la extension provisoria de un nombre por la del archivo que llego.
///
/// Una foto que se guarda antes de estar descargada no tiene formato todavia:
/// el nombre se prepara con el de la ruta final, que puede ser un `.webp` o un
/// `.png` aunque la miniatura sea JPEG.
fn with_source_extension(name: &str, source: &Path) -> String {
    let Some(extension) = source.extension().filter(|extension| !extension.is_empty()) else {
        return name.to_string();
    };
    let stem = Path::new(name)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "photo".to_string());
    format!("{stem}.{}", extension.to_string_lossy())
}
