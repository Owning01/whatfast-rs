//! Turns the library's events into store rows and bridge events.
//!
//! The classification table mirrors the Go sidecar's `domainMessage` /
//! `extractMessageContent`: same kinds, same fallback texts, same handling of
//! edits and revokes inside `ProtocolMessage` wrappers, same labels for the
//! content the contract has no bespoke rendering for. The history walk mirrors
//! the Go's history-sync ingestion: every conversation becomes a chat, every
//! visible message a row, the aggregate reactions land on their parent, and the
//! desktop hears about both.

use std::sync::Arc;

use wacore::types::events::{
    ChatPresenceUpdate, DeleteMessageForMeUpdate, Event, InboundMessage, Receipt, ServerAck,
    UnavailableType, UndecryptableMessage,
};
use wacore::types::message::{MessageInfo, StanzaMessageType};
use wacore::types::presence::{ChatActivity, ReceiptType};
use whatfast_protocol::{
    BackendEvent, ChatUpserted, MessageStatus, MessageUpserted, TypingChanged,
};
use whatsapp_rust::waproto::whatsapp as wa;

use crate::db::{ChatFlag, ChatRow, HdChild, MessageRow, ReactionRow, Store};

/// The status a freshly stored inbound message carries until a receipt or
/// its own send record says otherwise. The Go stored `Delivered` for peers'
/// messages; the value is not shown for them, so this is only about parity.
const INBOUND_STATUS: i64 = MessageStatus::Delivered as i64;

/// Cuanto dura un Zap de WhatsApp: 24 horas desde que se envia.
pub(crate) const ZAP_TTL_MS: i64 = 86_400_000;

/// The JID shape every id in the store uses: non-AD, canonical text.
pub fn jid_text(jid: &whatsapp_rust::Jid) -> String {
    jid.to_non_ad_string()
}

/// One ingested inbound message: the rows to write and the wire events to
/// emit. The chat row is returned too because a live message can create its
/// conversation.
pub struct Ingested {
    pub chat: ChatRow,
    pub message: MessageRow,
}

/// The classification of one message's content: everything `classify` reads
/// off the proto, in the exact shape the store row takes.
#[derive(Default)]
struct Content {
    kind: String,
    text: String,
    /// Un Zap de WhatsApp (foto o video efimero de 24 h).
    zap: bool,
    image: Option<(ImageParts, bool)>, // parts + sticker flag
    attachment: Option<AttachmentParts>,
    contacts: Vec<(String, String)>,
    location: Option<LocationParts>,
    link_preview: Option<LinkPreviewParts>,
    poll: Option<PollParts>,
}

#[derive(Default)]
struct ImageParts {
    mime: String,
    caption: String,
    direct_path: String,
    media_key: Vec<u8>,
    file_sha256: Vec<u8>,
    file_enc_sha256: Vec<u8>,
    width: u32,
    height: u32,
    file_size: u64,
    animated: bool,
    thumbnail: Vec<u8>,
}

#[derive(Default)]
#[expect(dead_code, reason = "local_path is written by the media wave")]
struct AttachmentParts {
    mime: String,
    caption: String,
    file_name: String,
    direct_path: String,
    media_key: Vec<u8>,
    file_sha256: Vec<u8>,
    file_enc_sha256: Vec<u8>,
    width: u32,
    height: u32,
    file_size: u64,
    duration: u32,
    animated: bool,
    voice: bool,
    local_path: String,
}

#[derive(Default)]
struct LocationParts {
    lat: f64,
    lng: f64,
    name: String,
    address: String,
    url: String,
    live: bool,
}

#[derive(Default)]
struct LinkPreviewParts {
    url: String,
    title: String,
    description: String,
    thumbnail: Vec<u8>,
    width: u32,
    height: u32,
}

#[derive(Default)]
#[expect(dead_code, reason = "the polls table fills with the sends wave")]
struct PollParts {
    question: String,
    options: Vec<String>,
    selectable: u32,
}

fn s(field: &Option<String>) -> String {
    field.clone().unwrap_or_default()
}

fn join_non_empty(sep: &str, parts: &[&str]) -> String {
    parts
        .iter()
        .filter(|part| !part.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(sep)
}

/// The Go's `firstNonEmpty`: the first candidate, or the fallback.
fn first_non_empty<'a>(candidates: &[&'a str], fallback: &'a str) -> &'a str {
    candidates
        .iter()
        .copied()
        .find(|candidate| !candidate.is_empty())
        .unwrap_or(fallback)
}

/// The poll payload regardless of which versioned field WhatsApp used, the
/// way the Go's `messagePoll` walks them.
fn message_poll(message: &wa::Message) -> Option<&wa::message::PollCreationMessage> {
    let direct = message
        .poll_creation_message
        .as_option()
        .or_else(|| message.poll_creation_message_v2.as_option())
        .or_else(|| message.poll_creation_message_v3.as_option())
        .or_else(|| message.poll_creation_message_v5.as_option())
        .or_else(|| message.poll_creation_message_v6.as_option());
    if let Some(poll) = direct {
        return Some(poll);
    }
    let wrapped = message
        .poll_creation_message_v4
        .as_option()
        .and_then(|wrapper| wrapper.message.as_option())?;
    message_poll(wrapped)
}

/// The poll-result snapshot, whichever of the two fields carries it.
fn message_poll_snapshot(message: &wa::Message) -> Option<&wa::message::PollResultSnapshotMessage> {
    message
        .poll_result_snapshot_message
        .as_option()
        .or_else(|| message.poll_result_snapshot_message_v3.as_option())
}

/// A view-once message is an envelope: the phone keeps the media key, so a
/// linked device never gets the photo, the video or the voice note itself.
fn view_once_wrapper(message: &wa::Message) -> bool {
    message.view_once_message.is_set()
        || message.view_once_message_v2.is_set()
        || message.view_once_message_v2_extension.is_set()
}

/// A PTV (round video note) is a video attachment the UI plays round.
fn message_video(message: &wa::Message) -> Option<&wa::message::VideoMessage> {
    message
        .video_message
        .as_option()
        .or_else(|| message.ptv_message.as_option())
}

fn message_document(message: &wa::Message) -> Option<&wa::message::DocumentMessage> {
    message.document_message.as_option().or_else(|| {
        message
            .document_with_caption_message
            .as_option()
            .and_then(|wrapper| wrapper.message.as_option())
            .and_then(|inner| inner.document_message.as_option())
    })
}

/// The Go's `pollText`: the question and one bullet per named option.
fn poll_text(poll: &wa::message::PollCreationMessage) -> String {
    let mut text = join_non_empty(": ", &["📊 Poll", &s(&poll.name)]);
    for option in &poll.options {
        let name = s(&option.option_name);
        if !name.is_empty() {
            text.push_str("\n• ");
            text.push_str(&name);
        }
    }
    text
}

/// The Go's `callLogText`, duration suffix included.
fn call_log_text(call_log: &wa::message::CallLogMessage) -> String {
    let video = call_log.is_video.unwrap_or(false);
    let outcome = call_log.call_outcome;
    let mut text = match outcome {
        Some(wa::message::call_log_message::CallOutcome::Missed) => {
            if video {
                "Missed video call".to_owned()
            } else {
                "Missed call".to_owned()
            }
        }
        _ => {
            let mut text = if video {
                "📹 Video call".to_owned()
            } else {
                "📞 Call".to_owned()
            };
            if outcome == Some(wa::message::call_log_message::CallOutcome::Rejected) {
                text.push_str(" (declined)");
            }
            text
        }
    };
    let seconds = call_log.duration_secs.unwrap_or(0);
    if seconds > 0 {
        text.push_str(&format!(" ({})", go_duration_string(seconds as u64)));
    }
    text
}

/// The Go's `time.Duration.String()` for a whole number of seconds, so the
/// call labels match character for character.
fn go_duration_string(seconds: u64) -> String {
    if seconds < 60 {
        return format!("{seconds}s");
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{minutes}m{}s", seconds % 60);
    }
    format!("{}h{}m{}s", minutes / 60, minutes % 60, seconds % 60)
}

fn album_text(album: &wa::message::AlbumMessage) -> String {
    let total = album.expected_image_count.unwrap_or(0) + album.expected_video_count.unwrap_or(0);
    if total > 0 {
        format!("🖼️ Album ({total} items)")
    } else {
        "🖼️ Album".to_owned()
    }
}

/// The Go's `ephemeralSettingText`: off, or days/hours/minutes.
fn ephemeral_setting_text(seconds: u32) -> String {
    if seconds == 0 {
        return "⏳ Disappearing messages turned off".to_owned();
    }
    let duration = u64::from(seconds);
    if duration >= 24 * 60 * 60 {
        let days = duration / (24 * 60 * 60);
        if days == 1 {
            "⏳ Disappearing messages set to 1 day".to_owned()
        } else {
            format!("⏳ Disappearing messages set to {days} days")
        }
    } else if duration >= 60 * 60 {
        format!(
            "⏳ Disappearing messages set to {} hours",
            duration / (60 * 60)
        )
    } else {
        format!("⏳ Disappearing messages set to {} minutes", duration / 60)
    }
}

/// The Go's `messageInlineText`: the plain body without decoding anything
/// richer.
fn inline_text(message: &wa::Message) -> String {
    if let Some(conversation) = &message.conversation
        && !conversation.is_empty()
    {
        return conversation.clone();
    }
    message
        .extended_text_message
        .as_option()
        .map(|extended| s(&extended.text))
        .unwrap_or_default()
}

/// The `ContextInfo` of the first populated content field, in the Go's
/// `messageContextInfo` order.
fn message_context_info(message: &wa::Message) -> Option<&wa::ContextInfo> {
    if let Some(extended) = message.extended_text_message.as_option() {
        return extended.context_info.as_option();
    }
    if let Some(image) = message.image_message.as_option() {
        return image.context_info.as_option();
    }
    if let Some(image) = message.instant_image_message.as_option() {
        return image.context_info.as_option();
    }
    if let Some(video) = message.instant_video_message.as_option() {
        return video.context_info.as_option();
    }
    if let Some(sticker) = message.sticker_message.as_option() {
        return sticker.context_info.as_option();
    }
    if let Some(video) = message_video(message) {
        return video.context_info.as_option();
    }
    if let Some(audio) = message.audio_message.as_option() {
        return audio.context_info.as_option();
    }
    if let Some(document) = message_document(message) {
        return document.context_info.as_option();
    }
    [
        message
            .contact_message
            .as_option()
            .and_then(|contact| contact.context_info.as_option()),
        message
            .contacts_array_message
            .as_option()
            .and_then(|contacts| contacts.context_info.as_option()),
        message
            .location_message
            .as_option()
            .and_then(|location| location.context_info.as_option()),
        message
            .live_location_message
            .as_option()
            .and_then(|live| live.context_info.as_option()),
        message_poll(message).and_then(|poll| poll.context_info.as_option()),
        message_poll_snapshot(message).and_then(|snapshot| snapshot.context_info.as_option()),
        message
            .group_invite_message
            .as_option()
            .and_then(|invite| invite.context_info.as_option()),
        message
            .event_message
            .as_option()
            .and_then(|event| event.context_info.as_option()),
        message
            .event_invite_message
            .as_option()
            .and_then(|invite| invite.context_info.as_option()),
        message
            .buttons_message
            .as_option()
            .and_then(|buttons| buttons.context_info.as_option()),
        message
            .buttons_response_message
            .as_option()
            .and_then(|response| response.context_info.as_option()),
        message
            .list_message
            .as_option()
            .and_then(|list| list.context_info.as_option()),
        message
            .list_response_message
            .as_option()
            .and_then(|response| response.context_info.as_option()),
        message
            .template_message
            .as_option()
            .and_then(|template| template.context_info.as_option()),
        message
            .template_button_reply_message
            .as_option()
            .and_then(|reply| reply.context_info.as_option()),
        message
            .interactive_message
            .as_option()
            .and_then(|interactive| interactive.context_info.as_option()),
        message
            .interactive_response_message
            .as_option()
            .and_then(|response| response.context_info.as_option()),
        message
            .product_message
            .as_option()
            .and_then(|product| product.context_info.as_option()),
        message
            .order_message
            .as_option()
            .and_then(|order| order.context_info.as_option()),
        message
            .newsletter_admin_invite_message
            .as_option()
            .and_then(|invite| invite.context_info.as_option()),
        message
            .album_message
            .as_option()
            .and_then(|album| album.context_info.as_option()),
        message
            .sticker_pack_message
            .as_option()
            .and_then(|pack| pack.context_info.as_option()),
    ]
    .into_iter()
    .flatten()
    .next()
}

/// The proto field name of the first populated content payload, skipping the
/// fields that only carry signal/keying data. Mirrors the Go's
/// `messageContentFieldName` walk, in field-number order.
fn message_content_field_name(message: &wa::Message) -> &'static str {
    macro_rules! pick {
        ($($field:ident => $name:literal),* $(,)?) => {
            $(
                if message.$field.is_set() {
                    return $name;
                }
            )*
        };
    }
    pick!(
        image_message => "imageMessage",
        instant_image_message => "instantImageMessage",
        contact_message => "contactMessage",
        location_message => "locationMessage",
        extended_text_message => "extendedTextMessage",
        document_message => "documentMessage",
        audio_message => "audioMessage",
        video_message => "videoMessage",
        instant_video_message => "instantVideoMessage",
        call => "call",
        chat => "chat",
        protocol_message => "protocolMessage",
        contacts_array_message => "contactsArrayMessage",
        highly_structured_message => "highlyStructuredMessage",
        send_payment_message => "sendPaymentMessage",
        live_location_message => "liveLocationMessage",
        request_payment_message => "requestPaymentMessage",
        decline_payment_request_message => "declinePaymentRequestMessage",
        cancel_payment_request_message => "cancelPaymentRequestMessage",
        template_message => "templateMessage",
        sticker_message => "stickerMessage",
        group_invite_message => "groupInviteMessage",
        template_button_reply_message => "templateButtonReplyMessage",
        product_message => "productMessage",
        list_message => "listMessage",
        view_once_message => "viewOnceMessage",
        order_message => "orderMessage",
        list_response_message => "listResponseMessage",
        ephemeral_message => "ephemeralMessage",
        invoice_message => "invoiceMessage",
        buttons_message => "buttonsMessage",
        buttons_response_message => "buttonsResponseMessage",
        payment_invite_message => "paymentInviteMessage",
        interactive_message => "interactiveMessage",
        reaction_message => "reactionMessage",
        sticker_sync_rmr_message => "stickerSyncRmrMessage",
        interactive_response_message => "interactiveResponseMessage",
        poll_creation_message => "pollCreationMessage",
        poll_update_message => "pollUpdateMessage",
        keep_in_chat_message => "keepInChatMessage",
        document_with_caption_message => "documentWithCaptionMessage",
        request_phone_number_message => "requestPhoneNumberMessage",
        view_once_message_v2 => "viewOnceMessageV2",
        enc_reaction_message => "encReactionMessage",
        edited_message => "editedMessage",
        view_once_message_v2_extension => "viewOnceMessageV2Extension",
        poll_creation_message_v2 => "pollCreationMessageV2",
        scheduled_call_creation_message => "scheduledCallCreationMessage",
        group_mentioned_message => "groupMentionedMessage",
        pin_in_chat_message => "pinInChatMessage",
        poll_creation_message_v3 => "pollCreationMessageV3",
        scheduled_call_edit_message => "scheduledCallEditMessage",
        ptv_message => "ptvMessage",
        bot_invoke_message => "botInvokeMessage",
        call_log_messsage => "callLogMesssage",
        message_history_bundle => "messageHistoryBundle",
        enc_comment_message => "encCommentMessage",
        bcall_message => "bcallMessage",
        lottie_sticker_message => "lottieStickerMessage",
        event_message => "eventMessage",
        enc_event_response_message => "encEventResponseMessage",
        comment_message => "commentMessage",
        newsletter_admin_invite_message => "newsletterAdminInviteMessage",
        placeholder_message => "placeholderMessage",
        secret_encrypted_message => "secretEncryptedMessage",
        album_message => "albumMessage",
        event_cover_image => "eventCoverImage",
        sticker_pack_message => "stickerPackMessage",
        status_mention_message => "statusMentionMessage",
        poll_result_snapshot_message => "pollResultSnapshotMessage",
        poll_creation_option_image_message => "pollCreationOptionImageMessage",
        associated_child_message => "associatedChildMessage",
        group_status_mention_message => "groupStatusMentionMessage",
        poll_creation_message_v4 => "pollCreationMessageV4",
        status_add_yours => "statusAddYours",
        group_status_message => "groupStatusMessage",
        rich_response_message => "richResponseMessage",
        status_notification_message => "statusNotificationMessage",
        limit_sharing_message => "limitSharingMessage",
        bot_task_message => "botTaskMessage",
        question_message => "questionMessage",
        message_history_notice => "messageHistoryNotice",
        group_status_message_v2 => "groupStatusMessageV2",
        bot_forwarded_message => "botForwardedMessage",
        status_question_answer_message => "statusQuestionAnswerMessage",
        question_reply_message => "questionReplyMessage",
        question_response_message => "questionResponseMessage",
        status_quoted_message => "statusQuotedMessage",
        status_sticker_interaction_message => "statusStickerInteractionMessage",
        poll_creation_message_v5 => "pollCreationMessageV5",
        newsletter_follower_invite_message_v2 => "newsletterFollowerInviteMessageV2",
        poll_result_snapshot_message_v3 => "pollResultSnapshotMessageV3",
        newsletter_admin_profile_message => "newsletterAdminProfileMessage",
        spoiler_message => "spoilerMessage",
        poll_creation_message_v6 => "pollCreationMessageV6",
        conditional_reveal_message => "conditionalRevealMessage",
        poll_add_option_message => "pollAddOptionMessage",
        event_invite_message => "eventInviteMessage",
        group_root_key_share => "groupRootKeyShare",
        payment_reminder_message => "paymentReminderMessage",
        split_payment_message => "splitPaymentMessage",
        newsletter_admin_profile_status_message => "newsletterAdminProfileStatusMessage",
        root_secret_distribute_message => "rootSecretDistributeMessage",
        split_payment_update_message => "splitPaymentUpdateMessage",
        music_message => "musicMessage",
        status_link_preview_metadata => "statusLinkPreviewMetadata",
        bot_platform_registration_success_message => "botPlatformRegistrationSuccessMessage",
        newsletter_scheduled_message => "newsletterScheduledMessage",
        acp2_setting_message => "acp2SettingMessage",
        audio_sticker_message => "audioStickerMessage",
    );
    ""
}

/// The Go's `humanizeMessageField`: `pollResultSnapshotMessageV3` becomes
/// `Poll result snapshot`.
fn humanize_message_field(name: &str) -> String {
    let trimmed = name.trim_end_matches(|character: char| character.is_ascii_digit());
    let trimmed = trimmed.strip_suffix('V').unwrap_or(trimmed);
    let trimmed = trimmed.strip_suffix("Message").unwrap_or(trimmed);
    let trimmed = if trimmed.is_empty() { name } else { trimmed };
    let mut out = String::with_capacity(trimmed.len() + 4);
    for (index, character) in trimmed.chars().enumerate() {
        if index == 0 {
            out.push(character.to_ascii_uppercase());
        } else if character.is_ascii_uppercase() {
            out.push(' ');
            out.push(character.to_ascii_lowercase());
        } else {
            out.push(character);
        }
    }
    out
}

/// The Go's `fallbackMessageContent`: a label derived from whichever payload
/// field is populated, so message types with no bespoke rendering still show
/// what they are.
fn fallback_message_content(message: &wa::Message, stanza_type: &str) -> (String, String) {
    let name = message_content_field_name(message);
    if name.is_empty() {
        let kind = if stanza_type.is_empty() {
            "unknown"
        } else {
            stanza_type
        };
        return (kind.to_owned(), "Message".to_owned());
    }
    let label = humanize_message_field(name);
    (label.to_lowercase().replace(' ', "_"), label)
}

/// The inner message of an envelope that only carries routing data.
///
/// The history sync delivers the photos and videos of an album inside
/// `associatedChildMessage`; a status shared in a chat arrives inside
/// `groupStatusMessage` or `groupStatusMessageV2`; an animated sticker inside
/// `lottieStickerMessage`; a disappearing message inside `ephemeralMessage`;
/// and a message sent from another device of the account inside
/// `deviceSentMessage`. The bubble is always the inner message: the wrapper
/// has no content of its own. The `viewOnce` envelopes stay out: their media
/// key never leaves the phone, so they keep their own notice.
fn envelope_message(message: &wa::Message) -> Option<&wa::Message> {
    let future_proof = [
        message.associated_child_message.as_option(),
        message.group_status_message.as_option(),
        message.group_status_message_v2.as_option(),
        message.lottie_sticker_message.as_option(),
        message.ephemeral_message.as_option(),
    ]
    .into_iter()
    .flatten()
    .find_map(|wrapper| wrapper.message.as_option());
    future_proof.or_else(|| {
        message
            .device_sent_message
            .as_option()
            .and_then(|sent| sent.message.as_option())
    })
}

/// Peels the envelopes of one payload, bounded so a payload that wraps
/// itself cannot recurse forever.
fn unwrap_envelope(mut message: &wa::Message) -> &wa::Message {
    for _ in 0..4 {
        let Some(inner) = envelope_message(message) else {
            break;
        };
        message = inner;
    }
    message
}

/// The Go's `passiveMessage`: payloads that only carry protocol or state
/// signals WhatsApp itself never renders as a chat bubble.
///
/// The poll option update is listed here because this port does not apply it
/// to the polls table yet: dropping it leaves no bubble, like the oracle, and
/// the option returns with the next full sync.
fn passive_message(message: &wa::Message) -> bool {
    let message = unwrap_envelope(message);
    if let Some(protocol) = message.protocol_message.as_option() {
        let kind = protocol.r#type;
        return !(kind == Some(wa::message::protocol_message::Type::Revoke)
            || kind == Some(wa::message::protocol_message::Type::MessageEdit)
            || kind == Some(wa::message::protocol_message::Type::EphemeralSetting));
    }
    if message.poll_update_message.is_set()
        || message.poll_add_option_message.is_set()
        || message.enc_reaction_message.is_set()
        || message.enc_comment_message.is_set()
        || message.enc_event_response_message.is_set()
        || message.sticker_sync_rmr_message.is_set()
        || message.secret_encrypted_message.is_set()
    {
        return true;
    }
    inline_text(message).is_empty() && message_content_field_name(message).is_empty()
}

/// What the second half of a dual upload does with the message it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DualUpload {
    /// The child holds a better copy of the file (an HD photo or video): its
    /// descriptor replaces the one of the parent.
    Better(String),
    /// The child holds another encoding of the same file (the HEVC video):
    /// the parent keeps its file, because the compatible copy is the one the
    /// reader plays.
    Same(String),
}

/// The parent of a message that WhatsApp sent as the second half of a dual
/// upload, when it is one.
///
/// A photo or a video sent in HD arrives twice: the parent carries the
/// standard file and the child carries the HD one with a `messageAssociation`
/// that names the parent. A video sent in HEVC arrives the same way, with the
/// H.265 copy as the child. The clients paint one bubble, so the child must
/// never become a message of its own.
pub(crate) fn dual_upload(message: &wa::Message) -> Option<DualUpload> {
    // The association travels on the envelope (the wrapper that says how the
    // message got here); the content is inside. Both levels are read.
    if let Some(dual) = dual_upload_in(message) {
        return Some(dual);
    }
    let content = unwrap_envelope(message);
    if std::ptr::eq(content, message) {
        return None;
    }
    dual_upload_in(content)
}

fn dual_upload_in(message: &wa::Message) -> Option<DualUpload> {
    let association = message
        .message_context_info
        .as_option()?
        .message_association
        .as_option()?;
    let better = match association.association_type? {
        wa::message_association::AssociationType::HD_VIDEO_DUAL_UPLOAD
        | wa::message_association::AssociationType::HD_IMAGE_DUAL_UPLOAD => true,
        wa::message_association::AssociationType::HEVC_VIDEO_DUAL_UPLOAD => false,
        _ => return None,
    };
    let parent = association
        .parent_message_key
        .as_option()?
        .id
        .as_deref()
        .filter(|id| !id.is_empty())?;
    Some(if better {
        DualUpload::Better(parent.to_string())
    } else {
        DualUpload::Same(parent.to_string())
    })
}

/// The short sound that rides inside a sound sticker, in the shape of one
/// attachment row.
fn sticker_sound_parts(audio: &wa::message::AudioMessage) -> AttachmentParts {
    AttachmentParts {
        mime: s(&audio.mimetype),
        direct_path: s(&audio.direct_path),
        media_key: audio.media_key.clone().unwrap_or_default(),
        file_sha256: audio.file_sha256.clone().unwrap_or_default(),
        file_enc_sha256: audio.file_enc_sha256.clone().unwrap_or_default(),
        file_size: audio.file_length.unwrap_or(0),
        duration: audio.seconds.unwrap_or(0),
        voice: audio.ptt.unwrap_or(false),
        ..Default::default()
    }
}

fn classify(content: &wa::Message, stanza_type: &str) -> Content {
    // What travels inside an envelope is the message: the wrapper only says
    // how it got here, and the bubble is the inner content.
    let content = unwrap_envelope(content);
    let mut out = Content::default();

    // The bubble says what the message is, not what it carried: the media
    // never left the phone.
    if view_once_wrapper(content) {
        out.kind = "view_once".into();
        out.text = "One-time message".into();
        return out;
    }

    // Un sticker con sonido: el mensaje interior es el sticker y el audio
    // viaja en su oneof `audio`. La burbuja es la del sticker; el sonido se
    // guarda en las columnas del adjunto.
    if let Some(proof) = content.audio_sticker_message.as_option() {
        let Some(inner) = proof.message.as_option() else {
            out.kind = "unsupported".into();
            out.text = "Audio sticker".into();
            return out;
        };
        let mut inner_out = classify(inner, stanza_type);
        if let Some(sticker) = inner.sticker_message.as_option()
            && let Some(wa::message::sticker_message::Audio::AudioMessage(audio)) =
                sticker.audio.as_ref()
        {
            inner_out.attachment = Some(sticker_sound_parts(audio));
        }
        return inner_out;
    }

    // Un Zap de WhatsApp (Instants): una foto efimera de 24 h. Viaja en su
    // propio campo del protocolo y se renderiza como una foto normal; la
    // interfaz la reconoce por `is_zap`.
    if let Some(image) = content.instant_image_message.as_option() {
        out.kind = "image".into();
        out.text = first_non_empty(&[&s(&image.caption)], "Zap").to_owned();
        out.zap = true;
        out.image = Some((
            ImageParts {
                mime: s(&image.mimetype),
                caption: s(&image.caption),
                direct_path: s(&image.direct_path),
                media_key: image.media_key.clone().unwrap_or_default(),
                file_sha256: image.file_sha256.clone().unwrap_or_default(),
                file_enc_sha256: image.file_enc_sha256.clone().unwrap_or_default(),
                width: image.width.unwrap_or(0),
                height: image.height.unwrap_or(0),
                file_size: image.file_length.unwrap_or(0),
                thumbnail: image.jpeg_thumbnail.clone().unwrap_or_default(),
                animated: false,
            },
            false,
        ));
        return out;
    }
    // Un Zap de video corto (hasta 12 s), efimero de 24 h.
    if let Some(video) = content.instant_video_message.as_option() {
        out.kind = "video".into();
        out.text = first_non_empty(&[&s(&video.caption)], "Zap").to_owned();
        out.zap = true;
        out.attachment = Some(AttachmentParts {
            mime: s(&video.mimetype),
            caption: s(&video.caption),
            direct_path: s(&video.direct_path),
            media_key: video.media_key.clone().unwrap_or_default(),
            file_sha256: video.file_sha256.clone().unwrap_or_default(),
            file_enc_sha256: video.file_enc_sha256.clone().unwrap_or_default(),
            width: video.width.unwrap_or(0),
            height: video.height.unwrap_or(0),
            file_size: video.file_length.unwrap_or(0),
            duration: video.seconds.unwrap_or(0),
            animated: video.gif_playback.unwrap_or(false),
            ..Default::default()
        });
        return out;
    }
    if let Some(image) = content.image_message.as_option() {
        out.kind = "image".into();
        out.text = first_non_empty(&[&s(&image.caption)], "📷 Photo").to_owned();
        out.image = Some((
            ImageParts {
                mime: s(&image.mimetype),
                caption: s(&image.caption),
                direct_path: s(&image.direct_path),
                media_key: image.media_key.clone().unwrap_or_default(),
                file_sha256: image.file_sha256.clone().unwrap_or_default(),
                file_enc_sha256: image.file_enc_sha256.clone().unwrap_or_default(),
                width: image.width.unwrap_or(0),
                height: image.height.unwrap_or(0),
                file_size: image.file_length.unwrap_or(0),
                thumbnail: image.jpeg_thumbnail.clone().unwrap_or_default(),
                animated: false,
            },
            false,
        ));
        return out;
    }
    if let Some(sticker) = content.sticker_message.as_option() {
        out.kind = "sticker".into();
        out.text = "Sticker".into();
        out.image = Some((
            ImageParts {
                mime: s(&sticker.mimetype),
                direct_path: s(&sticker.direct_path),
                media_key: sticker.media_key.clone().unwrap_or_default(),
                file_sha256: sticker.file_sha256.clone().unwrap_or_default(),
                file_enc_sha256: sticker.file_enc_sha256.clone().unwrap_or_default(),
                width: sticker.width.unwrap_or(0),
                height: sticker.height.unwrap_or(0),
                file_size: sticker.file_length.unwrap_or(0),
                animated: sticker.is_animated.unwrap_or(false)
                    || sticker.is_lottie.unwrap_or(false),
                ..Default::default()
            },
            true,
        ));
        return out;
    }
    if let Some(video) = message_video(content) {
        out.kind = "video".into();
        out.text = first_non_empty(&[&s(&video.caption)], "🎬 Video").to_owned();
        out.attachment = Some(AttachmentParts {
            mime: s(&video.mimetype),
            caption: s(&video.caption),
            direct_path: s(&video.direct_path),
            media_key: video.media_key.clone().unwrap_or_default(),
            file_sha256: video.file_sha256.clone().unwrap_or_default(),
            file_enc_sha256: video.file_enc_sha256.clone().unwrap_or_default(),
            width: video.width.unwrap_or(0),
            height: video.height.unwrap_or(0),
            file_size: video.file_length.unwrap_or(0),
            duration: video.seconds.unwrap_or(0),
            animated: video.gif_playback.unwrap_or(false),
            ..Default::default()
        });
        return out;
    }
    if let Some(audio) = content.audio_message.as_option() {
        out.kind = "audio".into();
        out.text = if audio.ptt.unwrap_or(false) {
            "🎤 Voice message".into()
        } else {
            "🎵 Audio".into()
        };
        out.attachment = Some(AttachmentParts {
            mime: s(&audio.mimetype),
            direct_path: s(&audio.direct_path),
            media_key: audio.media_key.clone().unwrap_or_default(),
            file_sha256: audio.file_sha256.clone().unwrap_or_default(),
            file_enc_sha256: audio.file_enc_sha256.clone().unwrap_or_default(),
            file_size: audio.file_length.unwrap_or(0),
            duration: audio.seconds.unwrap_or(0),
            voice: audio.ptt.unwrap_or(false),
            ..Default::default()
        });
        return out;
    }
    if let Some(document) = message_document(content) {
        out.kind = "document".into();
        let file_name = s(&document.file_name);
        let title = s(&document.title);
        out.text = [
            s(&document.caption),
            if file_name.is_empty() {
                title
            } else {
                file_name
            },
        ]
        .into_iter()
        .find(|candidate| !candidate.is_empty())
        .unwrap_or_else(|| "📄 Document".into());
        out.attachment = Some(AttachmentParts {
            mime: s(&document.mimetype),
            caption: s(&document.caption),
            file_name: s(&document.file_name),
            direct_path: s(&document.direct_path),
            media_key: document.media_key.clone().unwrap_or_default(),
            file_sha256: document.file_sha256.clone().unwrap_or_default(),
            file_enc_sha256: document.file_enc_sha256.clone().unwrap_or_default(),
            file_size: document.file_length.unwrap_or(0),
            ..Default::default()
        });
        return out;
    }
    if let Some(contact) = content.contact_message.as_option() {
        out.kind = "contact".into();
        out.text = first_non_empty(&[&s(&contact.display_name)], "Contact").to_owned();
        out.contacts
            .push((s(&contact.display_name), s(&contact.vcard)));
        return out;
    }
    if let Some(array) = content.contacts_array_message.as_option() {
        out.kind = "contacts".into();
        out.text = match s(&array.display_name) {
            empty if empty.is_empty() => format!("{} contacts", array.contacts.len()),
            name => name,
        };
        for contact in &array.contacts {
            out.contacts
                .push((s(&contact.display_name), s(&contact.vcard)));
        }
        return out;
    }
    if let Some(location) = content.location_message.as_option() {
        out.kind = "location".into();
        out.text = {
            let name = s(&location.name);
            let address = s(&location.address);
            [
                name.clone(),
                if name.is_empty() {
                    address
                } else {
                    String::new()
                },
            ]
            .into_iter()
            .find(|candidate| !candidate.is_empty())
            .unwrap_or_else(|| "📍 Location".into())
        };
        out.location = Some(LocationParts {
            lat: location.degrees_latitude.unwrap_or(0.0),
            lng: location.degrees_longitude.unwrap_or(0.0),
            name: s(&location.name),
            address: s(&location.address),
            url: s(&location.url),
            live: location.is_live.unwrap_or(false),
        });
        return out;
    }
    if let Some(live) = content.live_location_message.as_option() {
        out.kind = "location".into();
        out.text = first_non_empty(&[&s(&live.caption)], "📍 Live location").to_owned();
        out.location = Some(LocationParts {
            lat: live.degrees_latitude.unwrap_or(0.0),
            lng: live.degrees_longitude.unwrap_or(0.0),
            name: s(&live.caption),
            live: true,
            ..Default::default()
        });
        return out;
    }
    if let Some(poll) = message_poll(content) {
        out.kind = "poll".into();
        out.text = poll_text(poll);
        let question = s(&poll.name);
        let options = poll
            .options
            .iter()
            .map(|option| s(&option.option_name))
            .collect::<Vec<_>>();
        out.poll = Some(PollParts {
            question,
            selectable: poll.selectable_options_count.unwrap_or(1),
            options,
        });
        return out;
    }
    if let Some(snapshot) = message_poll_snapshot(content) {
        out.kind = "poll".into();
        out.text = join_non_empty(": ", &["📊 Poll results", &s(&snapshot.name)]);
        return out;
    }
    if let Some(invite) = content.group_invite_message.as_option() {
        out.kind = "group_invite".into();
        let first = join_non_empty(": ", &["👥 Group invite", &s(&invite.group_name)]);
        out.text = join_non_empty("\n", &[first.as_str(), s(&invite.caption).as_str()]);
        return out;
    }
    if let Some(event) = content.event_message.as_option() {
        out.kind = "event".into();
        let mut text = join_non_empty(": ", &["📅 Event", &s(&event.name)]);
        if event.is_canceled.unwrap_or(false) {
            text.push_str(" (canceled)");
        }
        out.text = join_non_empty("\n", &[text.as_str(), s(&event.description).as_str()]);
        return out;
    }
    if let Some(invite) = content.event_invite_message.as_option() {
        out.kind = "event".into();
        let first = join_non_empty(": ", &["📅 Event invite", &s(&invite.event_title)]);
        out.text = join_non_empty("\n", &[first.as_str(), s(&invite.caption).as_str()]);
        return out;
    }
    if let Some(buttons) = content.buttons_message.as_option() {
        out.kind = "interactive".into();
        out.text = first_non_empty(
            &[&s(&buttons.content_text), &s(&buttons.footer_text)],
            "Interactive message",
        )
        .to_owned();
        return out;
    }
    if let Some(response) = content.buttons_response_message.as_option() {
        out.kind = "interactive".into();
        let selected = match response.response.as_ref() {
            Some(wa::message::buttons_response_message::Response::SelectedDisplayText(text)) => {
                text.clone()
            }
            _ => String::new(),
        };
        out.text = first_non_empty(&[&selected], "Button reply").to_owned();
        return out;
    }
    if let Some(list) = content.list_message.as_option() {
        out.kind = "interactive".into();
        let joined = join_non_empty("\n", &[&s(&list.title), &s(&list.description)]);
        out.text = first_non_empty(&[&joined], "List message").to_owned();
        return out;
    }
    if let Some(response) = content.list_response_message.as_option() {
        out.kind = "interactive".into();
        out.text = first_non_empty(&[&s(&response.title)], "List reply").to_owned();
        return out;
    }
    if let Some(template) = content.template_message.as_option() {
        out.kind = "interactive".into();
        let hydrated = template.hydrated_template.as_option();
        let content_text = hydrated.map(|inner| s(&inner.hydrated_content_text));
        let footer_text = hydrated.map(|inner| s(&inner.hydrated_footer_text));
        let content_text = content_text.unwrap_or_default();
        let footer_text = footer_text.unwrap_or_default();
        out.text = first_non_empty(&[&content_text, &footer_text], "Template message").to_owned();
        return out;
    }
    if let Some(reply) = content.template_button_reply_message.as_option() {
        out.kind = "interactive".into();
        out.text = first_non_empty(&[&s(&reply.selected_display_text)], "Button reply").to_owned();
        return out;
    }
    if let Some(interactive) = content.interactive_message.as_option() {
        out.kind = "interactive".into();
        let header_title = interactive
            .header
            .as_option()
            .and_then(|header| header.title.clone())
            .unwrap_or_default();
        let body = interactive
            .body
            .as_option()
            .and_then(|body| body.text.clone())
            .unwrap_or_default();
        let joined = join_non_empty("\n", &[&header_title, &body]);
        out.text = first_non_empty(&[&joined], "Interactive message").to_owned();
        return out;
    }
    if let Some(response) = content.interactive_response_message.as_option() {
        out.kind = "interactive".into();
        let body = response
            .body
            .as_option()
            .and_then(|body| body.text.clone())
            .unwrap_or_default();
        out.text = first_non_empty(&[&body], "Interactive reply").to_owned();
        return out;
    }
    if let Some(product) = content.product_message.as_option() {
        out.kind = "product".into();
        let title = product
            .product
            .as_option()
            .map(|snapshot| s(&snapshot.title))
            .unwrap_or_default();
        let first = join_non_empty(": ", &["🛍️ Product", &title]);
        out.text = join_non_empty("\n", &[first.as_str(), s(&product.body).as_str()]);
        return out;
    }
    if let Some(order) = content.order_message.as_option() {
        out.kind = "order".into();
        let mut text = join_non_empty(": ", &["🛒 Order", &s(&order.order_title)]);
        let count = order.item_count.unwrap_or(0);
        if count > 0 {
            text.push_str(&format!(" ({count} items)"));
        }
        out.text = join_non_empty("\n", &[text.as_str(), s(&order.message).as_str()]);
        return out;
    }
    if let Some(invoice) = content.invoice_message.as_option() {
        out.kind = "payment".into();
        out.text = join_non_empty(": ", &["🧾 Invoice", &s(&invoice.note)]);
        return out;
    }
    if let Some(payment) = content.send_payment_message.as_option() {
        out.kind = "payment".into();
        let note = payment
            .note_message
            .as_option()
            .map(inline_text)
            .unwrap_or_default();
        out.text = join_non_empty("\n", &["💸 Payment", note.as_str()]);
        return out;
    }
    if let Some(request) = content.request_payment_message.as_option() {
        out.kind = "payment".into();
        let mut text = "💸 Payment request".to_owned();
        let amount = request.amount1000.unwrap_or(0);
        if amount > 0 {
            text = format!(
                "{text}: {} {:.2}",
                s(&request.currency_code_iso4217),
                amount as f64 / 1000.0
            );
        }
        let note = request
            .note_message
            .as_option()
            .map(inline_text)
            .unwrap_or_default();
        out.text = join_non_empty("\n", &[text.as_str(), note.as_str()]);
        return out;
    }
    if content.decline_payment_request_message.is_set() {
        out.kind = "payment".into();
        out.text = "💸 Payment request declined".into();
        return out;
    }
    if content.cancel_payment_request_message.is_set() {
        out.kind = "payment".into();
        out.text = "💸 Payment request cancelled".into();
        return out;
    }
    if content.payment_invite_message.is_set() {
        out.kind = "payment".into();
        out.text = "💸 Payment invite".into();
        return out;
    }
    if content.payment_reminder_message.is_set() {
        out.kind = "payment".into();
        out.text = "💸 Payment reminder".into();
        return out;
    }
    if content.split_payment_message.is_set() {
        out.kind = "payment".into();
        out.text = "💸 Split payment".into();
        return out;
    }
    if content.split_payment_update_message.is_set() {
        out.kind = "payment".into();
        out.text = "💸 Split payment update".into();
        return out;
    }
    if let Some(call_log) = content.call_log_messsage.as_option() {
        out.kind = "call".into();
        out.text = call_log_text(call_log);
        return out;
    }
    if let Some(scheduled) = content.scheduled_call_creation_message.as_option() {
        out.kind = "call".into();
        out.text = join_non_empty(": ", &["📞 Call scheduled", &s(&scheduled.title)]);
        return out;
    }
    if content.scheduled_call_edit_message.is_set() {
        out.kind = "call".into();
        out.text = "📞 Scheduled call updated".into();
        return out;
    }
    if content.bcall_message.is_set() {
        out.kind = "call".into();
        out.text = "📞 Call".into();
        return out;
    }
    if let Some(pin) = content.pin_in_chat_message.as_option() {
        out.kind = "pin".into();
        out.text = if pin.r#type == Some(wa::message::pin_in_chat_message::Type::UnpinForAll) {
            "📌 Unpinned a message".into()
        } else {
            "📌 Pinned a message".into()
        };
        return out;
    }
    if let Some(keep) = content.keep_in_chat_message.as_option() {
        out.kind = "pin".into();
        out.text = if keep.keep_type == Some(wa::KeepType::UndoKeepForAll) {
            "Removed a message from kept messages".into()
        } else {
            "Kept a message in chat".into()
        };
        return out;
    }
    if let Some(comment) = content.comment_message.as_option() {
        let mut inner = comment
            .message
            .as_option()
            .map(|message| classify(message, stanza_type))
            .unwrap_or_else(|| Content {
                text: "Message".into(),
                ..Default::default()
            });
        inner.kind = "comment".into();
        return inner;
    }
    if let Some(invite) = content.newsletter_admin_invite_message.as_option() {
        out.kind = "newsletter".into();
        let first = join_non_empty(
            ": ",
            &["📰 Newsletter admin invite", &s(&invite.newsletter_name)],
        );
        out.text = join_non_empty("\n", &[first.as_str(), s(&invite.caption).as_str()]);
        return out;
    }
    if content.newsletter_follower_invite_message_v2.is_set() {
        out.kind = "newsletter".into();
        out.text = "📰 Newsletter invite".into();
        return out;
    }
    if let Some(album) = content.album_message.as_option() {
        out.kind = "album".into();
        out.text = album_text(album);
        return out;
    }
    if let Some(pack) = content.sticker_pack_message.as_option() {
        out.kind = "sticker_pack".into();
        out.text = join_non_empty(": ", &["🎨 Sticker pack", &s(&pack.name)]);
        return out;
    }
    if content.request_phone_number_message.is_set() {
        out.kind = "text".into();
        out.text = "📱 Requested a phone number".into();
        return out;
    }
    if let Some(protocol) = content.protocol_message.as_option()
        && protocol.r#type == Some(wa::message::protocol_message::Type::EphemeralSetting)
    {
        out.kind = "ephemeral_setting".into();
        out.text = ephemeral_setting_text(protocol.ephemeral_expiration.unwrap_or(0));
        return out;
    }
    // La respuesta de un bot de IA (Meta AI): el cuerpo es el texto de sus
    // tramos, que es lo que la lista de chats y la busqueda muestran.
    if let Some(rich) = crate::bot::rich_response(content) {
        out.kind = "rich_response".into();
        out.text = crate::bot::text(rich);
        if out.text.is_empty() {
            out.text = "Rich response".into();
        }
        return out;
    }
    // Everything else: the plain body, then the derived label. The link
    // preview rides on the extended text's matched URL, like the Go.
    out.text = inline_text(content);
    if let Some(extended) = content.extended_text_message.as_option()
        && !s(&extended.matched_text).is_empty()
    {
        out.link_preview = Some(LinkPreviewParts {
            url: s(&extended.matched_text),
            title: s(&extended.title),
            description: s(&extended.description),
            thumbnail: extended.jpeg_thumbnail.clone().unwrap_or_default(),
            width: extended.thumbnail_width.unwrap_or(0),
            height: extended.thumbnail_height.unwrap_or(0),
        });
    }
    if out.text.is_empty() {
        let (kind, text) = fallback_message_content(content, stanza_type);
        out.kind = kind;
        out.text = text;
    } else {
        out.kind = "text".into();
    }
    out
}

/// Whether the payload is the echo of a message sent from another device of
/// this account.
///
/// WhatsApp folds those echoes into `deviceSentMessage`, sometimes under a
/// `lottieStickerMessage` or a `futureProof` wrapper — the shape an animated
/// sticker takes on its way back from the server. The source of the stanza can
/// still name another sender, so the wrapper is the one that tells the truth.
fn is_own_device_echo(message: &wa::Message) -> bool {
    let mut current = message;
    for _ in 0..4 {
        if current.device_sent_message.as_option().is_some() {
            return true;
        }
        let Some(inner) = envelope_message(current) else {
            break;
        };
        current = inner;
    }
    false
}

fn is_edit(info: &MessageInfo) -> bool {
    matches!(
        info.edit,
        wacore::types::message::EditAttribute::MessageEdit
            | wacore::types::message::EditAttribute::AdminEdit
    )
}

/// The stanza `type` attribute the Go passed to `extractMessageContent`; it
/// only reaches the row when no content field is populated.
fn stanza_type(info: &MessageInfo) -> String {
    info.r#type
        .as_ref()
        .map(StanzaMessageType::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Turns one inbound message into the rows the store takes, applying the
/// edit/revoke unwrapping of the Go's `domainMessage`.
pub fn inbound_to_row(inbound: &InboundMessage, mine: &str) -> Option<Ingested> {
    let info = &inbound.info;
    let raw_content: &wa::Message = &inbound.message;
    // The source of an echo that went through `deviceSentMessage` can still
    // say "from somebody else". An animated sticker reaches us inside that
    // wrapper, and without this it was painted as a received bubble.
    let from_me = info.source.is_from_me || is_own_device_echo(raw_content);
    let protocol = raw_content.protocol_message.as_option();
    // Un bot reescribe su respuesta mientras la escribe: manda
    // `protocolMessage` de tipo MESSAGE_EDIT sin el atributo `edit` del sobre,
    // porque el edit no es de un humano. El reemplazo es el mismo.
    let edits_message = protocol.is_some_and(|protocol| {
        protocol.r#type == Some(wa::message::protocol_message::Type::MessageEdit)
    });
    let is_message_edit = is_edit(info) || edits_message;
    let mut content: &wa::Message = raw_content;
    if is_message_edit
        && let Some(protocol_message) = protocol
        && let Some(edited) = protocol_message.edited_message.as_option()
    {
        content = edited;
    }
    let payload = whatsapp_rust::waproto::codec::message_to_vec(content);
    let classified = classify(content, &stanza_type(info));
    let timestamp = info.timestamp.timestamp_millis();
    let mut message = MessageRow {
        id: info.id.to_string(),
        chat_jid: jid_text(&info.source.chat),
        transport_jid: jid_text(&info.source.chat),
        sender_jid: jid_text(&info.source.sender.to_non_ad()),
        timestamp,
        from_me,
        status: INBOUND_STATUS,
        // The live path is the Go's `incrementUnread=true`: a new incoming
        // row grows the chat counter once, and the store owns the `!existed`
        // half of the rule.
        unread: !from_me,
        ..MessageRow::default()
    };
    // The quoted message the author answered: the Go copied it off the first
    // populated content field's ContextInfo. An envelope keeps that context
    // on the inner message, so the lookup peels the wrapper first.
    if let Some(context) = message_context_info(unwrap_envelope(content)) {
        message.reply_to_id = s(&context.stanza_id);
        message.reply_to_chat_id = s(&context.remote_jid);
        let score = i64::from(context.forwarding_score.unwrap_or(0));
        message.forwarding_score = if context.is_forwarded.unwrap_or(false) && score == 0 {
            1
        } else {
            score
        };
    }
    // La mencion de un estado no trae contenido: el sobre envuelve un
    // `protocolMessage` cuyo key es el estado citado (`status@broadcast` y el
    // id del estado). La burbuja lo muestra como una respuesta a ese estado.
    if let Some(mention) = content
        .status_mention_message
        .as_option()
        .or_else(|| content.group_status_mention_message.as_option())
        && let Some(key) = mention
            .message
            .as_option()
            .and_then(|inner| inner.protocol_message.as_option())
            .and_then(|protocol| protocol.key.as_option())
        && let Some(target) = key.id.clone()
    {
        message.reply_to_id = target;
        message.reply_to_chat_id = "status@broadcast".to_owned();
    }
    // Pin events point at the pinned message through their own key.
    if let Some(pin) = content.pin_in_chat_message.as_option() {
        let target = pin.key.as_option().and_then(|key| key.id.clone());
        if let Some(target) = target {
            message.reply_to_id = target;
            message.reply_to_chat_id = message.chat_jid.clone();
        }
    }
    // An edit carries its replacement under the original message's id.
    if is_message_edit && let Some(protocol_message) = protocol {
        let target = protocol_message
            .key
            .as_option()
            .and_then(|key| key.id.clone());
        if let Some(target) = target {
            message.id = target;
            // La respuesta de un bot no se senala como editada: el cliente
            // oficial la muestra como una sola burbuja que se completa.
            message.edited_at = if is_edit(info) {
                protocol_message.timestamp_ms.unwrap_or(0)
            } else {
                0
            };
        }
    }
    // A revoke marks the original message gone and stamps the event time, the
    // way the Go's reducer recorded the mutation.
    if let Some(protocol_message) = protocol
        && protocol_message.r#type == Some(wa::message::protocol_message::Type::Revoke)
    {
        let target = protocol_message
            .key
            .as_option()
            .and_then(|key| key.id.clone());
        if let Some(target) = target {
            message.id = target;
            message.kind = "revoked".into();
            message.text = "Message deleted".into();
            message.revoked = true;
            message.edited_at = timestamp;
        }
    }
    // Un protocolo que no cambia el hilo (el latido de un bot, un aviso de
    // feedback) no es una burbuja: WhatsApp no lo dibuja, y hasta aca se
    // guardaba como un mensaje con el texto "Protocol".
    if protocol.is_some() && !message.revoked && !is_message_edit {
        return None;
    }
    if message.kind.is_empty() {
        message.kind = classified.kind.clone();
        message.text = classified.text.clone();
    }
    message.payload = payload;
    apply_content(&mut message, &classified);
    if classified.zap {
        message.is_zap = true;
        if message.expires_at_ms == 0 {
            message.expires_at_ms = timestamp + ZAP_TTL_MS;
        }
    }

    let chat = ChatRow {
        jid: message.chat_jid.clone(),
        preferred_jid: message.transport_jid.clone(),
        ..ChatRow::default()
    };
    let _ = mine;
    Some(Ingested { chat, message })
}

/// The kinds a stored payload turns into when it carries a real bubble.
///
/// A signal (a revoke, a vote, a placeholder, a mention notice) only mutates
/// state: it has no bubble in WhatsApp either, so the recovery leaves it
/// hidden. A label with no content behind it (the name of an envelope nobody
/// opened) is not a bubble either.
fn recovered_bubble(content: &Content) -> bool {
    content.image.is_some()
        || content.attachment.is_some()
        || content.location.is_some()
        || content.poll.is_some()
        || !content.contacts.is_empty()
        || (matches!(content.kind.as_str(), "text" | "album") && !content.text.trim().is_empty())
}

/// Fills the media columns of one row from the envelope kept in `payload`.
///
/// Before the envelopes were peeled, a photo, a video or an audio landed as a
/// row with the right kind and an empty descriptor: the download could never
/// start because nothing knew the URL or the key. The payload still carries
/// them, so one message can repair itself when it is asked for.
///
/// It answers whether the row changed. A row whose payload is not a message,
/// or that carries no media descriptor, is left untouched.
pub(crate) fn hydrate_from_payload(row: &mut MessageRow) -> bool {
    if row.payload.is_empty() {
        return false;
    }
    let Ok(message) = whatsapp_rust::waproto::codec::message_decode(&row.payload) else {
        return false;
    };
    let classified = classify(&message, "");
    if !recovered_bubble(&classified) {
        return false;
    }
    let before = (
        row.image_direct_path.clone(),
        row.image_media_key.clone(),
        row.media_direct_path.clone(),
        row.media_media_key.clone(),
        row.media_file_name.clone(),
    );
    if row.kind != classified.kind {
        row.kind = classified.kind.clone();
    }
    apply_content(row, &classified);
    if classified.zap {
        row.is_zap = true;
        if row.expires_at_ms == 0 {
            row.expires_at_ms = row.timestamp + ZAP_TTL_MS;
        }
    }
    before
        != (
            row.image_direct_path.clone(),
            row.image_media_key.clone(),
            row.media_direct_path.clone(),
            row.media_media_key.clone(),
            row.media_file_name.clone(),
        )
}

/// Rewrites the rows an older build stored as an opaque envelope.
///
/// Before the envelopes were peeled, a photo of an album, a status shared in
/// a chat or an animated sticker landed as a row with an empty bubble: the
/// media descriptor stayed inside `payload`, so the message never showed and
/// nothing could be downloaded. This pass reads the stored payload once more
/// and writes the bubble it should have been. A payload that only carries a
/// signal becomes `signal`: hidden like before, and skipped by the next
/// start.
pub fn recover_legacy_messages(store: &Store) -> rusqlite::Result<usize> {
    let rows = store.opaque_messages()?;
    let mut rewritten = Vec::with_capacity(rows.len());
    let mut recovered = 0;
    for mut row in rows {
        let classified = whatsapp_rust::waproto::codec::message_decode(&row.payload)
            .ok()
            .map(|message| classify(&message, ""));
        let Some(classified) = classified.filter(recovered_bubble) else {
            // The row stays hidden, but under a name the next pass skips.
            row.kind = "signal".into();
            row.text.clear();
            rewritten.push(row);
            continue;
        };
        row.kind = classified.kind.clone();
        row.text = classified.text.clone();
        apply_content(&mut row, &classified);
        rewritten.push(row);
        recovered += 1;
    }
    // One transaction for the whole pass: it used to commit once per row.
    store.insert_messages(&rewritten)?;
    Ok(recovered)
}

/// Persists the definition of one stored poll message — question, options,
/// creator and key — so a later vote finds what the Go rebuilt off its
/// stored creation. Snapshots carry no definition and are skipped; a row
/// without key material keeps whatever the sends wave stored, so an echo
/// never clobbers the real secret with an empty one.
pub(crate) fn persist_poll_definition(store: &Store, row: &MessageRow) {
    if row.kind != "poll" || row.payload.is_empty() {
        return;
    }
    let Ok(message) = whatsapp_rust::waproto::codec::message_decode(&row.payload) else {
        return;
    };
    let Some(poll) = message_poll(&message) else {
        return;
    };
    let question = s(&poll.name);
    if question.is_empty() {
        return;
    }
    let options = poll
        .options
        .iter()
        .map(|option| s(&option.option_name))
        .collect::<Vec<_>>();
    if options.len() < 2 {
        return;
    }
    let selectable = poll.selectable_options_count.unwrap_or(1).max(1);
    store
        .upsert_poll(&row.chat_jid, &row.id, &question, &options, selectable)
        .ok();
    // The key lives on the message envelope, not on the poll content: the
    // phone's `MessageContextInfo` carries the secret the votes encrypt with.
    let secret = message
        .message_context_info
        .as_option()
        .and_then(|context| context.message_secret.clone())
        .unwrap_or_default();
    if !secret.is_empty() || !row.sender_jid.is_empty() {
        store
            .set_poll_meta(&row.chat_jid, &row.id, &row.sender_jid, &secret)
            .ok();
    }
}

/// Writes the classified content fields into the row.
fn apply_content(message: &mut MessageRow, classified: &Content) {
    if let Some((image, sticker)) = &classified.image {
        message.image_mime = image.mime.clone();
        message.image_caption = image.caption.clone();
        message.image_thumbnail = image.thumbnail.clone();
        message.image_direct_path = image.direct_path.clone();
        message.image_media_key = image.media_key.clone();
        message.image_file_sha256 = image.file_sha256.clone();
        message.image_file_enc_sha256 = image.file_enc_sha256.clone();
        message.image_width = image.width as i64;
        message.image_height = image.height as i64;
        message.image_size = image.file_size as i64;
        message.image_animated = image.animated;
        if *sticker {
            message.kind = "sticker".into();
        }
    }
    if let Some(attachment) = &classified.attachment {
        message.media_mime = attachment.mime.clone();
        message.media_caption = attachment.caption.clone();
        message.media_file_name = attachment.file_name.clone();
        message.media_direct_path = attachment.direct_path.clone();
        message.media_media_key = attachment.media_key.clone();
        message.media_file_sha256 = attachment.file_sha256.clone();
        message.media_file_enc_sha256 = attachment.file_enc_sha256.clone();
        message.media_width = attachment.width as i64;
        message.media_height = attachment.height as i64;
        message.media_size = attachment.file_size as i64;
        message.media_duration = attachment.duration as i64;
        message.media_voice = attachment.voice;
        message.media_animated = attachment.animated;
    }
    if !classified.contacts.is_empty() {
        let contacts = classified
            .contacts
            .iter()
            .map(|(display_name, vcard)| {
                format!(
                    "{{\"display_name\":{},\"vcard\":{}}}",
                    json_string(display_name),
                    json_string(vcard)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        message.contacts_json = format!("[{contacts}]");
    }
    if let Some(location) = &classified.location {
        message.location_lat = location.lat;
        message.location_lng = location.lng;
        message.location_name = location.name.clone();
        message.location_address = location.address.clone();
        message.location_url = location.url.clone();
        message.location_live = location.live;
    }
    if let Some(preview) = &classified.link_preview {
        message.link_preview_url = preview.url.clone();
        message.link_preview_title = preview.title.clone();
        message.link_preview_description = preview.description.clone();
        message.link_preview_thumbnail = preview.thumbnail.clone();
        message.link_preview_width = preview.width as i64;
        message.link_preview_height = preview.height as i64;
    }
}

/// Minimal JSON string escaping for the contacts array; vCards carry quotes
/// and backslashes routinely.
/// El JSON de la lista de contactos que la fila guarda, con el mismo formato
/// que lee `wire.rs`.
pub fn contacts_json(contacts: &[(String, String)]) -> String {
    let items = contacts
        .iter()
        .map(|(display_name, vcard)| {
            format!(
                "{{\"display_name\":{},\"vcard\":{}}}",
                json_string(display_name),
                json_string(vcard)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!("[{items}]")
}

fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// One history-sync conversation, pre-digested for the store.
///
/// The field list is pinned by `tests/identity_reconcile.rs` (another
/// partition's file), so the conversation-level metadata and the aggregate
/// reactions travel through [`learn_history_contacts`], which already receives
/// the whole chunk.
pub struct HistoryConversation {
    pub jid: String,
    pub unread: u32,
    pub end_of_history_transfer: bool,
    pub messages: Vec<MessageRow>,
}

/// Learns the push names the history sync carries in bulk, plus the metadata
/// only the whole chunk knows: the group title, the archive flag and the
/// aggregate reactions.
///
/// The Go applied those per conversation (`UpsertChatMetadata`,
/// `ApplyReactions`). This pass covers the conversations whose id is already
/// canonical — groups and newsletters. A direct chat keyed by the hidden
/// identity needs the identity map to fold into its phone-number twin, and
/// that map only reaches [`store_conversation`]: those fields stay pending
/// there.
pub fn learn_history_contacts(store: &Store, parsed: &wa::HistorySync) {
    let mut names = Vec::with_capacity(parsed.pushnames.len());
    for pushname in &parsed.pushnames {
        let jid = pushname.id.clone().unwrap_or_default();
        let name = pushname.pushname.clone().unwrap_or_default();
        if jid.is_empty() || name.is_empty() || name == "-" || name == "username" {
            continue;
        }
        names.push((jid, name));
    }
    // The names of a whole chunk land together: one commit, not one per
    // contact.
    store.learn_contacts(&names).ok();
    let mut reactions: Vec<ReactionRow> = Vec::new();
    for conversation in &parsed.conversations {
        let chat_jid = conversation.id.clone();
        if !chat_jid.ends_with("@g.us") && !chat_jid.ends_with("@newsletter") {
            continue;
        }
        let name = conversation.name.clone().unwrap_or_default();
        if !name.is_empty() {
            store.set_chat_name(&chat_jid, &name).ok();
        }
        if let Some(archived) = conversation.archived {
            store
                .set_chat_flag(&chat_jid, ChatFlag::Archived, archived)
                .ok();
        }
        for entry in &conversation.messages {
            let Some(web_message) = entry.message.as_option() else {
                continue;
            };
            let key = web_message.key.as_option();
            let Some(message_id) = key.and_then(|key| key.id.clone()) else {
                continue;
            };
            let message_participant = key.and_then(|key| key.participant.clone());
            for raw in &web_message.reactions {
                let reaction_key = raw.key.as_option();
                let reacted_by_me = reaction_key.and_then(|key| key.from_me).unwrap_or(false);
                let reactor = if reacted_by_me {
                    reaction_key
                        .and_then(|key| key.participant.clone())
                        .or_else(|| message_participant.clone())
                        .unwrap_or_else(|| chat_jid.clone())
                } else {
                    reaction_key
                        .and_then(|key| key.participant.clone())
                        .unwrap_or_default()
                };
                if reactor.is_empty() {
                    continue;
                }
                let reaction_at = match raw.sender_timestamp_ms.unwrap_or(0) {
                    at if at > 0 => at,
                    _ => web_message.message_timestamp.unwrap_or(0) as i64 * 1000,
                };
                reactions.push(ReactionRow {
                    chat_jid: chat_jid.clone(),
                    message_id: message_id.clone(),
                    sender_jid: reactor,
                    emoji: s(&raw.text),
                    timestamp: reaction_at,
                    from_me: reacted_by_me,
                });
            }
        }
    }
    // The reactions of the chunk land together, as the names do.
    store.set_reactions(&reactions).ok();
}

/// Walks a parsed history sync and returns every conversation with rows.
/// Signal-only payloads are skipped, like the Go skipped them.
pub fn history_conversations(parsed: &wa::HistorySync) -> Vec<HistoryConversation> {
    let mut out = Vec::new();
    for conversation in &parsed.conversations {
        let chat_jid = conversation.id.clone();
        if chat_jid.is_empty() {
            continue;
        }
        let mut messages = Vec::new();
        for entry in &conversation.messages {
            let Some(web_message) = entry.message.as_option() else {
                continue;
            };
            let Some(message_proto) = web_message.message.as_option() else {
                continue;
            };
            let key = web_message.key.as_option();
            let Some(message_id) = key.and_then(|key| key.id.clone()) else {
                continue;
            };
            // Un sticker animado viaja dentro de `deviceSentMessage`, y la
            // clave del historial puede decir que no es mio: el envoltorio
            // manda, igual que en el mensaje en vivo.
            let from_me = key.and_then(|key| key.from_me).unwrap_or(false)
                || is_own_device_echo(message_proto);
            let sender = if from_me {
                String::new()
            } else {
                key.and_then(|key| key.participant.clone())
                    .unwrap_or_else(|| chat_jid.clone())
            };
            if passive_message(message_proto) {
                continue;
            }
            let classified = classify(message_proto, "");
            let mut row = MessageRow {
                id: message_id,
                chat_jid: chat_jid.clone(),
                transport_jid: chat_jid.clone(),
                sender_jid: sender,
                timestamp: web_message.message_timestamp.unwrap_or(0) as i64 * 1000,
                from_me,
                status: INBOUND_STATUS,
                kind: classified.kind.clone(),
                text: classified.text.clone(),
                // History never grows the unread counter: the Go applied the
                // whole batch with `incrementUnread=false`.
                unread: false,
                ..MessageRow::default()
            };
            row.payload = whatsapp_rust::waproto::codec::message_to_vec(message_proto);
            apply_content(&mut row, &classified);
            messages.push(row);
        }
        out.push(HistoryConversation {
            jid: chat_jid,
            unread: conversation.unread_count.unwrap_or(0),
            end_of_history_transfer: conversation.end_of_history_transfer.unwrap_or(false),
            messages,
        });
    }
    out
}

/// Persists one conversation and answers with the wire events for it.
pub fn store_conversation(
    store: &Store,
    identity: &crate::identity::Identity,
    conversation: &HistoryConversation,
) -> rusqlite::Result<(BackendEvent, u64)> {
    // The history may key one person by the hidden identity while the live
    // messages arrive by phone number: both fold into the one chat.
    let (canonical, _folds) = crate::reconcile::canonical_chat(store, identity, &conversation.jid);
    store.ensure_chat(&canonical, &conversation.jid)?;
    let rows: Vec<MessageRow> = conversation
        .messages
        .iter()
        .map(|message| {
            let mut row = message.clone();
            row.chat_jid = canonical.clone();
            row.reply_to_chat_id = reply_chat_id(store, identity, &canonical, &row);
            row
        })
        .collect();
    // The whole conversation lands in one transaction; the sync used to
    // commit once per message. The HD child still folds into the parent
    // before the parent's row is announced, and the poll definition is
    // written after the row it belongs to, as it was.
    let inserted = store.insert_history_messages(&rows)?;
    for index in inserted {
        persist_poll_definition(store, &rows[index]);
    }
    let chat = store.chat(&canonical)?.unwrap_or_default();
    // The oracle ignores the conversation's `unreadCount`: the history rows
    // land with `incrementUnread=false`, so the counter only grows with live
    // traffic. The count stays on the struct for the sync report.
    Ok((chat_upserted(chat), conversation.messages.len() as u64))
}

/// The Go's `resolveMessageReplyChat`: no target clears the pair, a target
/// with no source chat points at the message's own chat, and a source chat is
/// resolved to the conversation the store keys.
fn reply_chat_id(
    store: &Store,
    identity: &crate::identity::Identity,
    chat_jid: &str,
    message: &MessageRow,
) -> String {
    if message.reply_to_id.is_empty() {
        return String::new();
    }
    if message.reply_to_chat_id.is_empty() {
        return chat_jid.to_owned();
    }
    let (canonical, _folds) =
        crate::reconcile::canonical_chat(store, identity, &message.reply_to_chat_id);
    canonical
}

/// The wire event for one chat row.
pub fn chat_upserted(chat: ChatRow) -> BackendEvent {
    BackendEvent {
        sequence: 0,
        event: Some(whatfast_protocol::backend_event::Event::ChatUpserted(
            ChatUpserted {
                chat: Some(crate::wire::wire_chat(&chat)),
            },
        )),
    }
}

/// The wire event for one stored message (with its reactions).
pub fn message_upserted(message: &MessageRow) -> BackendEvent {
    BackendEvent {
        sequence: 0,
        event: Some(whatfast_protocol::backend_event::Event::MessageUpserted(
            MessageUpserted {
                message: Some(crate::wire::wire_message(message)),
            },
        )),
    }
}

/// The wire event for a reaction change.
pub fn reaction_updated(reaction: &ReactionRow, removed: bool) -> BackendEvent {
    BackendEvent {
        sequence: 0,
        event: Some(whatfast_protocol::backend_event::Event::ReactionUpdated(
            whatfast_protocol::ReactionUpdated {
                reaction: Some(crate::wire::wire_reaction(reaction)),
                removed,
            },
        )),
    }
}

/// Maps a receipt to the wire status it advances, `None` for kinds the
/// bridge does not carry.
///
/// The mapping follows the Go's `reduceReceipt`: only `read` (and the
/// self-read a peer would never send) is a read; every other receipt,
/// `played` included, reports a delivery. `Sent` is the LID-incapable
/// downgrade, which the oracle also promoted to `Delivered`.
pub fn receipt_status(kind: &ReceiptType) -> Option<MessageStatus> {
    match kind {
        ReceiptType::Read | ReceiptType::ReadSelf => Some(MessageStatus::Read),
        ReceiptType::Delivered
        | ReceiptType::Sent
        | ReceiptType::Sender
        | ReceiptType::Played
        | ReceiptType::PlayedSelf => Some(MessageStatus::Delivered),
        _ => None,
    }
}

/// Applies the server's answer to one sent stanza.
///
/// The library reports a plain ack and a nack through the same event; only
/// the nack changes anything here. The message was already marked `Sent` when
/// the stanza left, so a rejection has to be written back or the bubble lies
/// forever.
pub fn store_server_ack(store: &Store, ack: &ServerAck) -> rusqlite::Result<Vec<BackendEvent>> {
    // Every stanza class is acked: a receipt or a presence nack says nothing
    // about a message.
    if ack.class.as_deref().is_some_and(|class| class != "message") {
        return Ok(Vec::new());
    }
    let Some(error) = ack.error.as_deref() else {
        return Ok(Vec::new());
    };
    let Some(row) = store.message_by_id(&ack.id)? else {
        return Ok(Vec::new());
    };
    if !row.from_me || row.revoked {
        return Ok(Vec::new());
    }
    tracing::warn!(
        id = %ack.id,
        chat = %row.chat_jid,
        kind = %row.kind,
        %error,
        "WhatsApp rejected the message"
    );
    store.set_message_status(&row.chat_jid, &row.id, MessageStatus::Failed as i64)?;
    // The desktop paints the red badge from the event: re-read the row so the
    // bubble carries the stored status and not the one of the copy in hand.
    let fresh = store.message(&row.chat_jid, &row.id)?;
    Ok(fresh.as_ref().map(message_upserted).into_iter().collect())
}

/// Applies a receipt to the store and answers with the wire event.
///
/// The Go emitted one `receipt` event per referenced id after a successful
/// update, whether or not the status moved, so the desktop re-reads the row.
pub fn store_receipt(store: &Store, receipt: &Receipt) -> rusqlite::Result<Vec<BackendEvent>> {
    let Some(status) = receipt_status(&receipt.r#type) else {
        return Ok(Vec::new());
    };
    // A read this account produced on another device is a local read marker,
    // not a peer status: the Go cleared the row's unread flag and announced
    // the chat instead of touching the status. That writer lives in the
    // mark-read wave; until it lands these receipts move nothing.
    if receipt.source.is_from_me
        && matches!(receipt.r#type, ReceiptType::Read | ReceiptType::ReadSelf)
    {
        return Ok(Vec::new());
    }
    let chat_jid = store
        .resolve_chat_id(&jid_text(&receipt.source.chat))
        .unwrap_or_else(|_| jid_text(&receipt.source.chat));
    let mut events = Vec::new();
    for message_id in &receipt.message_ids {
        let id = message_id.to_string();
        store.set_message_status(&chat_jid, &id, status as i64)?;
        events.push(BackendEvent {
            sequence: 0,
            event: Some(whatfast_protocol::backend_event::Event::ReceiptUpdated(
                whatfast_protocol::ReceiptUpdated {
                    chat_id: chat_jid.clone(),
                    message_id: id,
                    status: status as i32,
                    timestamp_ms: receipt.timestamp.timestamp_millis(),
                },
            )),
        });
    }
    Ok(events)
}

/// Applies a typing state and answers with the wire event.
///
/// Nothing is persisted: the indicators are transient and expire on the
/// desktop side, like the Go's `reduceChatPresence`.
pub fn store_chat_presence(
    store: &Store,
    identity: &crate::identity::Identity,
    presence: &ChatPresenceUpdate,
) -> Option<BackendEvent> {
    // The Go dropped our own presence: another device of this account typing
    // is not a peer state the desktop shows.
    if presence.source.is_from_me {
        return None;
    }
    let chat_jid = store
        .resolve_chat_id(&jid_text(&presence.source.chat))
        .unwrap_or_else(|_| jid_text(&presence.source.chat));
    // In a group the presence arrives under the member's lid, not the phone
    // number. The map of the session gives the phone jid, which is the id the
    // chat rows and the desktop use, and the agenda gives the name the
    // headers already show.
    let raw_sender = jid_text(&presence.source.sender.to_non_ad());
    let sender_id = identity
        .pn_of(&raw_sender)
        .unwrap_or_else(|| raw_sender.clone());
    let sender_name = identity
        .lookup_name(&raw_sender)
        .map(|(name, _phone)| name)
        .filter(|name| !name.trim().is_empty())
        .or_else(|| {
            store
                .chat(&sender_id)
                .ok()
                .flatten()
                .map(|chat| chat.display_title())
                .filter(|title| !title.trim().is_empty())
        })
        .unwrap_or_default();
    let (typing, recording) = match presence.state {
        ChatActivity::Typing => (true, false),
        ChatActivity::RecordingAudio => (true, true),
        ChatActivity::Idle => (false, false),
        _ => (false, false),
    };
    Some(BackendEvent {
        sequence: 0,
        event: Some(whatfast_protocol::backend_event::Event::TypingChanged(
            TypingChanged {
                chat_id: chat_jid,
                sender_id,
                sender_name,
                typing,
                recording,
            },
        )),
    })
}

/// One event off the library, as the pump sees it: the store writes and the
/// bridge events that follow it. Connection-level events stay in
/// `session.rs`; everything that touches the database lives here.
///
/// Reactions arrive inside message envelopes: `reaction_message` in plain
/// form, `enc_reaction_message` encrypted with the parent message's secret.
/// An encrypted reaction whose parent is unknown is logged and dropped; the
/// repair wave will replay those from the journal.
pub fn apply_event(
    store: &Store,
    identity: &crate::identity::Identity,
    event: &Event,
) -> (Vec<BackendEvent>, Vec<Ingested>) {
    match event {
        Event::Messages(batch) => {
            let mut events = Vec::new();
            for inbound in batch.iter() {
                // Reactions first: they are envelopes, not content, and must
                // not land in the messages table as empty rows.
                if reaction_from_inbound(store, identity, inbound, &mut events) {
                    continue;
                }
                // A poll vote, a pin notification or a key-distribution
                // envelope never becomes a bubble.
                if passive_message(&inbound.message) {
                    continue;
                }
                // Learn the sender's push name from the envelope: this is
                // where contact names come from between syncs.
                if !inbound.info.push_name.is_empty() && !inbound.info.source.is_from_me {
                    let sender = jid_text(&inbound.info.source.sender.to_non_ad());
                    let notify = inbound.info.push_name.to_string();
                    if !sender.is_empty() {
                        store.learn_contact(&sender, "", &notify, "").ok();
                    }
                }
                let Some(item) = inbound_to_row(inbound, "") else {
                    continue;
                };
                let chat = item.chat;
                let mut message = item.message;
                // El aviso de una mencion no trae texto: el cuerpo de la
                // burbuja es el estado citado, que ya esta guardado en el
                // chat de los estados.
                if (message.kind == "status_mention" || message.kind == "group_status_mention")
                    && let Ok(Some(status)) =
                        store.message("status@broadcast", &message.reply_to_id)
                    && !status.text.is_empty()
                {
                    message.text = status.text.clone();
                }
                // One person, one chat: the hidden-identity jid of the
                // envelope folds into the phone-number chat when the
                // identity map knows the pair.
                let (canonical, _folds) =
                    crate::reconcile::canonical_chat(store, identity, &chat.jid);
                message.chat_jid = canonical.clone();
                message.reply_to_chat_id = reply_chat_id(store, identity, &canonical, &message);
                store.ensure_chat(&canonical, &chat.preferred_jid).ok();
                // The child half of an HD upload is not a message: it folds
                // into the parent it names, and the parent is announced again
                // because its file may have changed.
                match store.adopt_hd_child(&message) {
                    Ok(HdChild::Adopted(parent_id)) => {
                        if let Ok(Some(parent)) = store.message(&canonical, &parent_id) {
                            events.push(message_upserted(&parent));
                        }
                        continue;
                    }
                    Ok(HdChild::Dropped) => continue,
                    _ => {}
                }
                // The store advances the chat pointer forward-only and grows
                // the unread counter from the row's own flag; the reducer must
                // not write the pointer itself or an out-of-order message
                // drags the preview backwards.
                if let Err(error) = store.insert_message(&message) {
                    // WhatsApp already acknowledged this message. Dropping it
                    // with a bare `continue` lost it forever; the journal keeps
                    // the row and the error visible.
                    tracing::error!(
                        chat = %message.chat_jid,
                        id = %message.id,
                        %error,
                        "the message could not be stored"
                    );
                    if let Err(journal) = store.journal_inbound(&message, &error.to_string()) {
                        tracing::error!(
                            chat = %message.chat_jid,
                            id = %message.id,
                            %journal,
                            "the message could not be journaled"
                        );
                    }
                    continue;
                }
                persist_poll_definition(store, &message);
                if let Ok(Some(fresh)) = store.chat(&message.chat_jid) {
                    events.push(chat_upserted(fresh));
                }
                // An edit or a revoke merges into an existing row and the
                // desktop still has to hear about it, like the Go's reducer
                // announced every applied message. The row read back carries
                // the stored timestamp, the reactions and the status: the
                // incoming copy has the event time and would move the bubble
                // to the end of the thread and drop its reactions.
                match store.message(&message.chat_jid, &message.id) {
                    Ok(Some(fresh)) => events.push(message_upserted(&fresh)),
                    _ => events.push(message_upserted(&message)),
                }
            }
            (events, Vec::new())
        }
        // A view-once message never reaches this device as content: the
        // phone keeps it and the library reports only the envelope.
        Event::UndecryptableMessage(undecryptable)
            if undecryptable.unavailable_type == UnavailableType::ViewOnce =>
        {
            store_view_once(store, identity, undecryptable)
        }
        Event::Receipt(receipt) => match store_receipt(store, receipt) {
            Ok(events) => (events, Vec::new()),
            Err(error) => {
                tracing::error!(%error, "the receipt could not be stored");
                if let Err(journal) =
                    store.journal_inbound_event("receipt", "", "", &error.to_string())
                {
                    tracing::error!(%journal, "the receipt could not be journaled");
                }
                (Vec::new(), Vec::new())
            }
        },
        // The server acknowledges every stanza it receives, and a nack is the
        // only signal that a message it accepted was then rejected (479, 429,
        // an invalid stanza). Without this arm the bubble kept the check of a
        // message that never left, which is how a file the phone never
        // received could look sent for weeks.
        Event::ServerAck(ack) => match store_server_ack(store, ack) {
            Ok(events) => (events, Vec::new()),
            Err(error) => {
                tracing::error!(%error, id = %ack.id, "the server ack could not be stored");
                (Vec::new(), Vec::new())
            }
        },
        Event::ChatPresence(presence) => (
            store_chat_presence(store, identity, presence)
                .into_iter()
                .collect(),
            Vec::new(),
        ),
        Event::DeleteMessageForMeUpdate(update) => store_delete_for_me(store, identity, update),
        _ => (Vec::new(), Vec::new()),
    }
}

/// Applies a "delete for me" that another device of this account made.
///
/// WhatsApp syncs that deletion as an app-state mutation, not as a revoke
/// message: the phone deletes the row and every linked device must do the
/// same. The row may not be in the cache yet, because a full sync can carry
/// the mutation before the history that holds the message. The tombstone is
/// written either way: `merge_message` ORs `revoked`, so a later history page
/// cannot make the message visible again.
fn store_delete_for_me(
    store: &Store,
    identity: &crate::identity::Identity,
    update: &DeleteMessageForMeUpdate,
) -> (Vec<BackendEvent>, Vec<Ingested>) {
    let raw_chat = jid_text(&update.chat_jid);
    let (canonical, _folds) = crate::reconcile::canonical_chat(store, identity, &raw_chat);
    if let Err(error) = store.ensure_chat(&canonical, &raw_chat) {
        tracing::error!(chat = %canonical, %error, "the chat of a delete-for-me could not be stored");
        return (Vec::new(), Vec::new());
    }
    let tombstone = MessageRow {
        id: update.message_id.clone(),
        chat_jid: canonical.clone(),
        transport_jid: raw_chat,
        timestamp: update.timestamp.timestamp_millis(),
        from_me: update.from_me,
        kind: "revoked".into(),
        text: "Message deleted".into(),
        revoked: true,
        ..MessageRow::default()
    };
    if let Err(error) = store.insert_message(&tombstone) {
        tracing::error!(
            chat = %canonical,
            id = %update.message_id,
            %error,
            "the delete-for-me could not be stored"
        );
        if let Err(journal) = store.journal_inbound_event(
            "delete_for_me",
            &canonical,
            &update.message_id,
            &error.to_string(),
        ) {
            tracing::error!(%journal, "the delete-for-me could not be journaled");
        }
        return (Vec::new(), Vec::new());
    }
    // The action can ask to delete the cached media too, so the file does not
    // stay in the profile after the message is gone.
    if update.action.delete_media.unwrap_or(false)
        && let Ok(Some(row)) = store.message(&canonical, &update.message_id)
    {
        let path = if row.image_local_path.is_empty() {
            row.media_local_path
        } else {
            row.image_local_path
        };
        if !path.is_empty() {
            let _ = std::fs::remove_file(path);
        }
    }
    // The pointer of the chat goes back to the last message that can be
    // seen: `finish_message_write` may have pointed it at the tombstone.
    if let Err(error) = store.refresh_chat_pointer(&canonical) {
        tracing::error!(chat = %canonical, %error, "the pointer of a delete-for-me could not be refreshed");
    }
    let mut events = Vec::new();
    if let Ok(Some(row)) = store.message(&canonical, &update.message_id) {
        events.push(message_upserted(&row));
    }
    // The sidebar preview follows the pointer, which `insert_message` moved
    // to the last visible message.
    if let Ok(Some(chat)) = store.chat(&canonical) {
        events.push(chat_upserted(chat));
    }
    (events, Vec::new())
}

/// Stores the envelope of a view-once message. The phone keeps the content,
/// so the row carries the time, the author and the chat pointer; the notice
/// itself is the interface's job.
fn store_view_once(
    store: &Store,
    identity: &crate::identity::Identity,
    undecryptable: &UndecryptableMessage,
) -> (Vec<BackendEvent>, Vec<Ingested>) {
    let info = &undecryptable.info;
    // A status is not a chat row: the strip has its own table, and a
    // placeholder would paint a bubble in the conversation list.
    if jid_text(&info.source.chat) == "status@broadcast" {
        return (Vec::new(), Vec::new());
    }
    let chat_jid = jid_text(&info.source.chat);
    let sender_jid = jid_text(&info.source.sender.to_non_ad());
    if !info.push_name.is_empty() && !info.source.is_from_me {
        store
            .learn_contact(&sender_jid, "", info.push_name.as_ref(), "")
            .ok();
    }
    let mut message = MessageRow {
        id: info.id.to_string(),
        chat_jid: chat_jid.clone(),
        transport_jid: chat_jid.clone(),
        sender_jid,
        timestamp: info.timestamp.timestamp_millis(),
        from_me: info.source.is_from_me,
        status: INBOUND_STATUS,
        unread: !info.source.is_from_me,
        kind: "view_once".into(),
        text: "One-time message".into(),
        ..MessageRow::default()
    };
    let (canonical, _folds) = crate::reconcile::canonical_chat(store, identity, &chat_jid);
    message.chat_jid = canonical.clone();
    store.ensure_chat(&canonical, &chat_jid).ok();
    if let Err(error) = store.insert_message(&message) {
        tracing::error!(
            chat = %message.chat_jid,
            id = %message.id,
            %error,
            "the view-once message could not be stored"
        );
        if let Err(journal) = store.journal_inbound(&message, &error.to_string()) {
            tracing::error!(%journal, "the view-once message could not be journaled");
        }
        return (Vec::new(), Vec::new());
    }
    let mut events = Vec::new();
    if let Ok(Some(fresh)) = store.chat(&canonical) {
        events.push(chat_upserted(fresh));
    }
    events.push(message_upserted(&message));
    (events, Vec::new())
}

/// Extracts a reaction from one inbound envelope into the store. Answers
/// true when the envelope was a reaction (so the caller skips storing it).
/// Encrypted reactions are handled asynchronously by the caller: they need
/// the parent message's secret, which the store answers asynchronously.
fn reaction_from_inbound(
    store: &Store,
    identity: &crate::identity::Identity,
    inbound: &InboundMessage,
    events: &mut Vec<BackendEvent>,
) -> bool {
    let content = &inbound.message;
    let info = &inbound.info;
    let (canonical, _folds) =
        crate::reconcile::canonical_chat(store, identity, &jid_text(&info.source.chat));
    let sender_jid = jid_text(&info.source.sender.to_non_ad());
    let from_me = info.source.is_from_me;
    // The reaction carries its own event time; the envelope's is the fallback
    // the Go used when the sender stamped none.
    let envelope_at = info.timestamp.timestamp_millis();

    if let Some(reaction) = content.reaction_message.as_option() {
        let target = reaction
            .key
            .as_option()
            .and_then(|key| key.id.clone())
            .unwrap_or_default();
        let emoji = reaction.text.clone().unwrap_or_default();
        let at = match reaction.sender_timestamp_ms.unwrap_or(0) {
            stamp if stamp > 0 => stamp,
            _ => envelope_at,
        };
        // The Go's `ApplyReactionIfNewer` resolved-or-created the conversation:
        // a reaction can arrive before any message of that chat.
        if !target.is_empty() {
            store.ensure_chat(&canonical, &canonical).ok();
        }
        apply_reaction(
            store, events, canonical, target, sender_jid, emoji, from_me, at,
        );
        return true;
    }
    // Encrypted reactions are resolved by the caller with the client's
    // store: this sync pass only recognizes them.
    content.enc_reaction_message.is_set()
}

/// The shared write+emit of one reaction change.
#[expect(clippy::too_many_arguments, reason = "one argument per reaction field")]
pub(crate) fn apply_reaction(
    store: &Store,
    events: &mut Vec<BackendEvent>,
    chat_jid: String,
    target: String,
    sender_jid: String,
    emoji: String,
    from_me: bool,
    timestamp: i64,
) {
    if target.is_empty() {
        return;
    }
    let reaction = ReactionRow {
        chat_jid: chat_jid.clone(),
        message_id: target,
        sender_jid,
        emoji: emoji.clone(),
        timestamp,
        from_me,
    };
    if let Err(error) = store.set_reaction(&reaction) {
        tracing::error!(
            chat = %reaction.chat_jid,
            message = %reaction.message_id,
            %error,
            "the reaction could not be stored"
        );
        if let Err(journal) = store.journal_inbound_event(
            "reaction",
            &reaction.chat_jid,
            &reaction.message_id,
            &error.to_string(),
        ) {
            tracing::error!(%journal, "the reaction could not be journaled");
        }
        return;
    }
    events.push(reaction_updated(&reaction, emoji.is_empty()));
}

/// Resolves the encrypted reactions of one batch against the client's
/// message-secret store, in a spawned task (the lookup is async and the
/// event handler is sync). The results land in the same event queue and the
/// same store the live path uses.
pub fn spawn_enc_reactions(
    store: Arc<Store>,
    client_slot: Arc<std::sync::OnceLock<Arc<whatsapp_rust::client::Client>>>,
    identity: Arc<crate::identity::Identity>,
    events: async_channel::Sender<BackendEvent>,
    batch: &wacore::types::events::MessageBatch,
) {
    let pending: Vec<wacore::types::events::InboundMessage> = batch
        .messages
        .iter()
        .filter(|inbound| inbound.message.enc_reaction_message.is_set())
        .cloned()
        .collect();
    if pending.is_empty() {
        return;
    }
    let Some(client) = client_slot.get().cloned() else {
        tracing::debug!(
            "{} encrypted reaction(s) dropped: no client yet",
            pending.len()
        );
        return;
    };
    tokio::spawn(async move {
        for inbound in pending {
            if let Err(error) =
                apply_enc_reaction(&store, &client, &identity, &events, &inbound).await
            {
                tracing::warn!("an encrypted reaction failed to decrypt: {error}");
            }
        }
    });
}

async fn apply_enc_reaction(
    store: &Store,
    client: &whatsapp_rust::client::Client,
    identity: &crate::identity::Identity,
    events: &async_channel::Sender<BackendEvent>,
    inbound: &InboundMessage,
) -> anyhow::Result<()> {
    let content = &inbound.message;
    let Some(enc) = content.enc_reaction_message.as_option() else {
        return Ok(());
    };
    let info = &inbound.info;
    // The secrets live under the jid the envelope carried; the reaction
    // itself belongs to the canonical chat the conversation lives in.
    let chat_jid = jid_text(&info.source.chat);
    let (canonical, _folds) = crate::reconcile::canonical_chat(store, identity, &chat_jid);
    let reactor = jid_text(&info.source.sender.to_non_ad());
    let key = enc.target_message_key.as_option();
    let target = key
        .and_then(|target_key| target_key.id.clone())
        .unwrap_or_default();
    if target.is_empty() {
        return Ok(());
    }
    let participant = key
        .and_then(|target_key| target_key.participant.clone())
        .unwrap_or_default();
    let payload = enc.enc_payload.clone().unwrap_or_default();
    let iv = enc.enc_iv.clone().unwrap_or_default();
    let backend = client.persistence_manager().backend();
    // The secret lives under the parent message's sender key; the store
    // convention for 1:1 parents is the chat jid itself.
    let secret = match backend.get_msg_secret(&chat_jid, &chat_jid, &target).await {
        Ok(Some(secret)) => Some(secret),
        _ => match backend
            .get_msg_secret(&chat_jid, &participant, &target)
            .await
        {
            Ok(Some(secret)) => Some(secret),
            _ => backend
                .get_msg_secret(&chat_jid, &reactor, &target)
                .await
                .ok()
                .flatten(),
        },
    };
    let Some(secret) = secret else {
        // The ciphertext stays in the journal with the keys its lookup tried:
        // a repair that arrives after the parent message can decrypt it later
        // instead of the reaction vanishing here.
        let reason = format!(
            "no secret for {target}: iv={} participant={participant} reactor={reactor}",
            crate::db::hex_lower(&iv)
        );
        if let Err(journal) = store.journal_inbound_event_with_payload(
            "encrypted_reaction",
            &canonical,
            &target,
            &payload,
            &reason,
        ) {
            tracing::error!(%journal, "the encrypted reaction could not be journaled");
        }
        anyhow::bail!("no secret for {target}");
    };
    let parent_sender = if participant.is_empty() {
        chat_jid.clone()
    } else {
        participant
    };
    let reaction = wacore::reaction::decrypt_reaction_with_secret(
        &payload,
        &iv,
        &secret,
        &target,
        &parent_sender,
        &reactor,
    )?;
    let emoji = reaction.text.clone().unwrap_or_default();
    let from_me = info.source.is_from_me;
    let at = match reaction.sender_timestamp_ms.unwrap_or(0) {
        stamp if stamp > 0 => stamp,
        _ => info.timestamp.timestamp_millis(),
    };
    // Same resolve-or-create the plain reaction path performs.
    store.ensure_chat(&canonical, &canonical).ok();
    let mut out = Vec::new();
    apply_reaction(
        store, &mut out, canonical, target, reactor, emoji, from_me, at,
    );
    for event in out {
        let _ = events.send_blocking(event);
    }
    Ok(())
}
