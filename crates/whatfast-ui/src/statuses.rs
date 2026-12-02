//! The strip of the statuses of the contacts, and the viewer of one status.
//!
//! port: taken from the origin's `tauri/src/components/StatusStrip.tsx`. The
//! lengths come from the stylesheet of the origin (`tauri/src/styles.css`,
//! the classes `status-strip`, `status-ring`, `status-avatar`,
//! `status-viewer` and `status-progress`).
//!
//! The data is not here: the groups of the statuses live in the store of the
//! application (`store.statuses()`), and the panel only draws them. The
//! action it needs already exists in `app.rs`: `load_statuses()`.
//!
//! Two things of the origin stay in the memory of the client, and they stay
//! here too: the text status and the photo status, because a linked device
//! has no RPC for a status of the user.

#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};
use whatfast_i18n as i18n;

use gpui::AnimationExt as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AppContext as _, Bounds, Context, ElementId, Entity, FontWeight, Hsla,
    InteractiveElement as _, KeyDownEvent, ObjectFit, ParentElement as _, PathBuilder,
    PathPromptOptions, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Subscription, Window, canvas, div, img, point, px, quad, rgba,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use smol::Timer;
use uuid::Uuid;

use whatfast_core::message_format::{DateLocale, LocalTimestamp, day_key, format_day, format_time};
use whatfast_model::model::message_text;
use whatfast_protocol::{
    Chat, ConnectionState, ImageContent, Message, MessageStatus, SendTextRequest, StatusGroup,
    TextContent, message::Content, rpc_request,
};

use crate::app::Whatfast;
use crate::helpers::{avatar_element, avatar_element_of};
use crate::icons::WhatfastIcon;
use crate::local_time::local_offset_minutes;
use crate::rpc::PendingRequest;
use crate::text::validate_text_message;
use crate::tokens::parse_color;

/// How long a status stays open before the viewer moves to the next one.
///
/// Extended to 7 seconds so text and photos can be read comfortably without
/// rushing, while the top progress bar animates smoothly to completion.
pub(crate) const STATUS_STEP_MS: u64 = 7_000;
/// How long the strip waits before asking for the statuses again.
///
/// The view asks again only while the list is empty: a request that failed
/// during the connection must not leave the view empty for the whole session.
pub(crate) const RETRY_AFTER: Duration = Duration::from_secs(10);
/// How long the first tries wait before asking again.
///
/// The sidecar takes a moment to connect when the window opens. Ten seconds
/// of empty view for a request that arrived early is what made the view feel
/// slow, so the first tries go fast.
pub(crate) const FIRST_RETRY_AFTER: Duration = Duration::from_millis(1_200);
/// How many fast tries before the wait grows to [`RETRY_AFTER`].
pub(crate) const FAST_TRIES: u32 = 10;
/// The side of the ring of a status, in pixels, before the scale.
pub(crate) const RING_SIZE: f32 = 46.0;
/// The side of the avatar of the viewer, in pixels, before the scale.
pub(crate) const VIEWER_AVATAR_SIZE: f32 = 44.0;
/// The width of the ring of a status, in pixels, before the scale.
pub(crate) const RING_BORDER: f32 = 3.0;
/// The extra room, in pixels, on each side of the clip box of a status ring.
///
/// The stroke of the ring reaches the edge of its box at the top and the
/// bottom pole, where it gets cut. A pixel of room on each side keeps the
/// whole stroke.
pub(crate) const RING_CLIP_PADDING: f32 = 1.0;
/// The opening between the ring and the photo, in pixels, before the scale.
pub(crate) const PHOTO_GAP: f32 = 2.5;
/// The length of every dash of the ring of a status that was not seen, in
/// pixels, before the scale.
///
/// The reference cuts the circle of a new status in short dashes: about
/// twenty four of them around the ring.
pub(crate) const RING_DASH: f32 = 3.4;
/// The opening between two dashes of the ring of a status that was not seen,
/// in pixels, before the scale.
pub(crate) const RING_DASH_GAP: f32 = 2.4;
/// The gap between two rings, in pixels, before the scale.
pub(crate) const RING_GAP: f32 = 10.0;
/// The height of a segment of the progress bar, in pixels, before the scale.
pub(crate) const PROGRESS_HEIGHT: f32 = 3.0;
/// The side of the buttons that move between the statuses, in pixels, before
/// the scale.
pub(crate) const NAV_SIZE: f32 = 48.0;
/// What the header, the bar of the answer and the padding of the content take
/// from the window before a status gets its room.
///
/// The sum keeps the photo, the video and the text inside the viewer: a photo
/// of 640 pixels used to hang below a short window.
pub(crate) const VIEWER_CHROME_HEIGHT: f32 = 180.0;
/// The padding of the content of the viewer, on each side.
pub(crate) const VIEWER_CONTENT_PADDING: f32 = 16.0;
/// The side of the big drawing of the panel of the states, in pixels, before
/// the scale.
///
/// The reference draws the circle of dashes of the states at the top of the
/// panel, above the title.
pub(crate) const PANEL_GLYPH_SIZE: f32 = 52.0;
/// The width of the line of the circle of the big drawing, in pixels, before
/// the scale.
pub(crate) const PANEL_GLYPH_STROKE: f32 = 5.0;
/// How many degrees covers one of the three arcs of the big drawing.
///
/// The reference does not draw a closed circle: it draws three arcs of about
/// a hundred degrees, with the opening of the first one at the top.
pub(crate) const PANEL_GLYPH_ARC_DEGREES: f32 = 87.0;
/// How many degrees covers one of the three openings between the arcs of the
/// big drawing.
pub(crate) const PANEL_GLYPH_GAP_DEGREES: f32 = 33.0;
/// Where the first arc of the big drawing starts, in degrees, measured from
/// the top and turning to the right.
pub(crate) const PANEL_GLYPH_FIRST_ARC_DEGREES: f32 = 16.5;
/// The side of the solid circle in the middle of the big drawing, in pixels,
/// before the scale.
pub(crate) const PANEL_GLYPH_DOT_SIZE: f32 = 32.0;
/// The side of the title of the panel, in pixels, before the scale.
///
/// The reference writes the title big: it is the biggest text of the panel.
pub(crate) const PANEL_TITLE_SIZE: f32 = 30.0;
/// The width of the round buttons of the panel, in pixels, before the scale.
pub(crate) const PANEL_BUTTON_WIDTH: f32 = 60.0;
/// The width of the column of a round button of the panel, in pixels, before
/// the scale. Both labels fit in it so the two columns have the same width.
pub(crate) const PANEL_BUTTON_COLUMN_WIDTH: f32 = 100.0;
/// The height of the round buttons of the panel, in pixels, before the scale.
pub(crate) const PANEL_BUTTON_HEIGHT: f32 = 48.0;
/// The radius of the corners of the round buttons of the panel, in pixels,
/// before the scale.
pub(crate) const PANEL_BUTTON_RADIUS: f32 = 21.0;
/// The space between the two round buttons of the panel, in pixels, before
/// the scale.
pub(crate) const PANEL_BUTTON_GAP: f32 = 48.0;
/// The side of the drawing inside the round buttons of the panel, in pixels,
/// before the scale.
pub(crate) const PANEL_BUTTON_ICON_SIZE: f32 = 20.0;
/// The space between a round button of the panel and its text, in pixels,
/// before the scale.
pub(crate) const PANEL_BUTTON_LABEL_GAP: f32 = 6.0;
/// The side of the green badge of the row of "My status", in pixels, before
/// the scale.
pub(crate) const OWN_BADGE_SIZE: f32 = 16.0;
/// The space between the two rows of a status, in pixels, before the scale.
///
/// The reference makes every row seventy two pixels tall: the ring of the
/// status and thirteen pixels above and below.
pub(crate) const STATUS_ROW_PADDING: f32 = 13.0;
/// The longest text of a status, in characters.
///
/// port: `MAX_STATUS_LENGTH` of the origin.
pub(crate) const MAX_STATUS_LENGTH: usize = 700;
/// The background of a text status when the user does not pick another one.
pub(crate) const DEFAULT_STATUS_COLOR: &str = "#0f766e";
/// The colors the user can pick for a text status.
pub(crate) const STATUS_COLORS: [&str; 6] = [
    "#0f766e", "#1d4ed8", "#7c3aed", "#b91c1c", "#a16207", "#334155",
];

/// The status that is open in the viewer.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct StatusViewer {
    /// The group of the status that is open.
    pub(crate) group_index: usize,
    /// The message of the group that is open.
    pub(crate) message_index: usize,
}

/// The state of the strip of the statuses.
#[derive(Default)]
pub(crate) struct StatusStripState {
    /// The status that is open in the viewer.
    pub(crate) viewer: Option<StatusViewer>,
    /// The background of every status that was published locally.
    pub(crate) colors: HashMap<String, String>,
    /// The time of the newest status that the user already opened, by sender.
    ///
    /// The reference draws the ring of a status in green when the user saw
    /// it, and dashed when the status is new. The sidecar has no mark for a
    /// status, so the client keeps it in `status_seen`: a status that is newer
    /// than the mark is new again, and the mark survives a restart.
    pub(crate) seen: crate::status_seen::Seen,
    /// The color the next text status will have.
    pub(crate) text_color: String,
    /// How many times the viewer was opened. The task that moves the viewer
    /// stops when the counter moves, so the task of one viewer does not move
    /// the next one.
    pub(crate) generation: u64,
    /// When the statuses were asked for the last time.
    ///
    /// The strip asks again while the list is empty: a request that failed
    /// because the sidecar was still connecting must not leave the view empty
    /// for the rest of the session. `None` means never asked.
    pub(crate) requested_at: Option<Instant>,
    /// How many times the strip asked for the statuses without an answer.
    ///
    /// The first tries are fast, because the sidecar is still connecting when
    /// the window opens; the later ones wait [`RETRY_AFTER`].
    pub(crate) attempts: u32,
    /// Whether the composer of a text status is open in the panel.
    ///
    /// The reference draws two buttons, one for the text and one for the
    /// photo: the composer of the text only shows when the first is pressed.
    pub(crate) text_composer_open: bool,
    /// Incremented when switching between different contacts for smooth slide transition.
    pub(crate) transition_id: usize,
    /// Direction of the transition: true = forward, false = backward.
    pub(crate) transition_forward: bool,
    /// Whether the user is actively focused or preparing to reply to the open status.
    pub(crate) reply_active: bool,
    /// Whether the user explicitly paused the open status viewer.
    pub(crate) paused: bool,
    /// Milliseconds elapsed on the current status before the active run segment.
    pub(crate) elapsed_ms: u64,
    /// Timestamp when the current unpaused run segment started.
    pub(crate) started_at: Option<Instant>,
    /// Incremented whenever the active progress bar starts or resumes, so GPUI
    /// begins a fresh smooth animation from the current fraction.
    pub(crate) progress_anim_epoch: usize,
}

impl StatusStripState {
    /// The state of a strip that was never used.
    pub(crate) fn new() -> Self {
        Self {
            text_color: DEFAULT_STATUS_COLOR.to_string(),
            transition_forward: true,
            reply_active: false,
            paused: false,
            elapsed_ms: 0,
            started_at: None,
            progress_anim_epoch: 0,
            ..Self::default()
        }
    }

    /// Resets the progress timer for a newly opened or navigated status.
    pub(crate) fn reset_progress(&mut self, now: Instant, paused: bool) {
        self.paused = paused;
        self.elapsed_ms = 0;
        self.started_at = (!paused).then_some(now);
        self.progress_anim_epoch = self.progress_anim_epoch.wrapping_add(1);
    }

    /// Freezes the elapsed progress at `now` when pausing.
    pub(crate) fn pause_at(&mut self, now: Instant) {
        if let Some(started) = self.started_at.take() {
            let delta = now.saturating_duration_since(started).as_millis() as u64;
            self.elapsed_ms = self.elapsed_ms.saturating_add(delta).min(STATUS_STEP_MS);
        }
        self.paused = true;
    }

    /// Resumes the progress timer from the saved `elapsed_ms` at `now`.
    pub(crate) fn resume_at(&mut self, now: Instant) {
        self.paused = false;
        if self.started_at.is_none() {
            self.started_at = Some(now);
            self.progress_anim_epoch = self.progress_anim_epoch.wrapping_add(1);
        }
    }

    /// Total milliseconds elapsed on the current status at `now`.
    pub(crate) fn total_elapsed_ms(&self, now: Instant) -> u64 {
        let running = self.started_at.map_or(0, |started| {
            now.saturating_duration_since(started).as_millis() as u64
        });
        self.elapsed_ms.saturating_add(running).min(STATUS_STEP_MS)
    }

    /// Normalized `[0.0, 1.0]` progress fraction of the current status at `now`.
    pub(crate) fn progress_fraction(&self, now: Instant) -> f32 {
        (self.total_elapsed_ms(now) as f32 / STATUS_STEP_MS as f32).clamp(0.0, 1.0)
    }

    /// The state of a strip that remembers the statuses of the last session.
    pub(crate) fn with_marks(seen: crate::status_seen::Seen) -> Self {
        Self {
            seen,
            ..Self::new()
        }
    }
}

/// Whether the strip has to ask the sidecar for the statuses again.
///
/// A request that ends with an empty list —the sidecar was still connecting,
/// or the account had no status in the window— leaves the view asking again
/// after [`RETRY_AFTER`], instead of staying empty for the whole session.
pub(crate) fn should_request(state: &StatusStripState, now: Instant) -> bool {
    let wait = if state.attempts < FAST_TRIES {
        FIRST_RETRY_AFTER
    } else {
        RETRY_AFTER
    };
    match state.requested_at {
        None => true,
        Some(at) => now.saturating_duration_since(at) >= wait,
    }
}

/// The time of the newest status of one group.
pub(crate) fn newest_status_ms(group: &StatusGroup) -> i64 {
    group
        .messages
        .iter()
        .map(|message| message.timestamp_ms)
        .max()
        .unwrap_or_default()
}

/// Marks the group the viewer moved to as seen and saves the mark.
///
/// Opening a status is not the only way to see it: the viewer also advances
/// on its own and on a tap. Without this, the ring of a contact stays dashed
/// after all of its statuses were shown.
fn mark_viewer_group_seen(
    state: &mut StatusStripState,
    groups: &[StatusGroup],
    group_index: usize,
) {
    let Some(group) = groups.get(group_index) else {
        return;
    };
    let sender_id = group.sender_id.clone();
    let newest = newest_status_ms(group);
    mark_seen(state, &sender_id, newest);
    crate::status_seen::save(&state.seen);
}

/// Marks the statuses of one sender as seen, up to `newest_ms`.
///
/// The ring of a sender that was seen is solid; the ring of a sender that was
/// never opened is dashed.
pub(crate) fn mark_seen(state: &mut StatusStripState, sender_id: &str, newest_ms: i64) {
    let mark = state.seen.entry(sender_id.to_string()).or_insert(newest_ms);
    if *mark < newest_ms {
        *mark = newest_ms;
    }
}

/// Whether the status of one sender was already seen.
pub(crate) fn has_seen(state: &StatusStripState, sender_id: &str) -> bool {
    state.seen.contains_key(sender_id)
}

/// Whether the group has a status that the user did not open yet.
///
/// A group without a mark is new, and so is a group with a status newer than
/// the mark: a contact that posts again after being seen is new again.
pub(crate) fn has_unseen(state: &StatusStripState, group: &StatusGroup) -> bool {
    let newest = newest_status_ms(group);
    state
        .seen
        .get(&group.sender_id)
        .map(|mark| *mark < newest)
        .unwrap_or(true)
}

/// The state of one segment of the circular status ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatusSegment {
    Seen,
    Unseen,
}

/// Computes the segments of the status ring for a group.
///
/// Each segment corresponds to one status message in chronological upload order.
/// If `last_seen_ms` is present, messages with `timestamp_ms <= last_seen_ms`
/// are marked `Seen`, and newer messages are marked `Unseen`.
pub(crate) fn status_segments(
    group: &StatusGroup,
    last_seen_ms: Option<i64>,
) -> Vec<StatusSegment> {
    if group.messages.is_empty() {
        return vec![StatusSegment::Unseen];
    }
    group
        .messages
        .iter()
        .map(|message| {
            if let Some(last_seen) = last_seen_ms {
                if message.timestamp_ms <= last_seen {
                    StatusSegment::Seen
                } else {
                    StatusSegment::Unseen
                }
            } else {
                StatusSegment::Unseen
            }
        })
        .collect()
}

/// The letter that stands for a contact in the ring of its status.
///
/// port: `avatarLabel` of the origin: the first letter of the name, in upper
/// case, or a question mark when the name has no letters at all.
pub(crate) fn avatar_label(value: &str) -> String {
    let trimmed = value.trim();
    match trimmed.chars().next() {
        Some(letter) => letter.to_uppercase().collect(),
        None => "?".to_string(),
    }
}

/// The name that stands for the sender of a group of statuses.
///
/// port: the origin writes `group.senderName || group.senderPhoneNumber`.
pub(crate) fn sender_label(group: &StatusGroup) -> String {
    if !group.sender_name.trim().is_empty() {
        group.sender_name.clone()
    } else {
        whatfast_core::phone::format(&group.sender_phone_number)
    }
}

/// Moves the viewer to the next status.
///
/// port: `advance` of the origin: first the next message of the group, then
/// the first message of the next group. When there is nothing left the
/// viewer closes.
///
/// Returns whether the viewer stays open.
pub(crate) fn advance_viewer(viewer: &mut StatusViewer, groups: &[StatusGroup]) -> bool {
    let Some(group) = groups.get(viewer.group_index) else {
        return false;
    };
    if viewer.message_index + 1 < group.messages.len() {
        viewer.message_index += 1;
        return true;
    }
    if viewer.group_index + 1 < groups.len() {
        viewer.group_index += 1;
        viewer.message_index = 0;
        return true;
    }
    false
}

/// Moves the viewer to the previous status.
///
/// port: the "previous" button of the origin: the previous message of the
/// group, or the last message of the previous group. The viewer does not
/// move when there is no previous status.
///
/// Returns whether the viewer moved.
pub(crate) fn previous_viewer(viewer: &mut StatusViewer, groups: &[StatusGroup]) -> bool {
    if viewer.message_index > 0 {
        viewer.message_index -= 1;
        return true;
    }
    if viewer.group_index > 0 {
        let count = groups
            .get(viewer.group_index - 1)
            .map(|group| group.messages.len())
            .unwrap_or(0);
        viewer.group_index -= 1;
        viewer.message_index = count.saturating_sub(1);
        return true;
    }
    false
}

/// The message of a text status published locally.
///
/// port: `publishTextStatus` of the origin: the text is capped at seven
/// hundred characters and the message stays in the memory of the client,
/// because a linked device has no RPC for a status of text.
pub(crate) fn text_status_message(chat_id: &str, text: &str, timestamp_ms: i64) -> Message {
    let capped: String = text.chars().take(MAX_STATUS_LENGTH).collect();
    Message {
        id: format!("local-status-{timestamp_ms}"),
        chat_id: chat_id.to_string(),
        sender_id: "me@s.whatsapp.net".to_string(),
        sender_name: "You".to_string(),
        from_me: true,
        timestamp_ms,
        status: MessageStatus::Sent as i32,
        content: Some(Content::Text(TextContent {
            text: capped,
            link_preview: None,
        })),
        ..Default::default()
    }
}

/// The message of a photo status published locally.
///
/// port: the origin sends the photo to the conversation of the statuses; a
/// linked device has no RPC for that either, so the photo stays in the
/// memory of the client.
pub(crate) fn photo_status_message(chat_id: &str, path: &str, timestamp_ms: i64) -> Message {
    Message {
        id: format!("local-status-{timestamp_ms}"),
        chat_id: chat_id.to_string(),
        sender_id: "me@s.whatsapp.net".to_string(),
        sender_name: "You".to_string(),
        from_me: true,
        timestamp_ms,
        status: MessageStatus::Sent as i32,
        content: Some(Content::Image(ImageContent {
            caption: String::new(),
            mime_type: "image/jpeg".to_string(),
            local_path: path.to_string(),
            thumbnail_path: path.to_string(),
            ..Default::default()
        })),
        ..Default::default()
    }
}

/// Adds one message to the groups of the statuses.
///
/// port: the origin appends the message to the group of the sender, and it
/// opens a new group at the front when the sender has none.
pub(crate) fn add_status_message(groups: &mut Vec<StatusGroup>, message: Message) {
    if let Some(group) = groups
        .iter_mut()
        .find(|group| group.sender_id == message.sender_id)
    {
        group.messages.push(message);
        group.messages.sort_by(|a, b| {
            a.timestamp_ms
                .cmp(&b.timestamp_ms)
                .then_with(|| a.id.cmp(&b.id))
        });
        return;
    }
    groups.insert(
        0,
        StatusGroup {
            sender_id: message.sender_id.clone(),
            sender_name: message.sender_name.clone(),
            sender_phone_number: message.sender_phone_number.clone(),
            messages: vec![message],
        },
    );
}

/// The path of the picture of a message, when it has one.
pub(crate) fn message_image_path(message: &Message) -> Option<String> {
    let Some(Content::Image(image)) = &message.content else {
        return None;
    };
    let path = if image.thumbnail_path.is_empty() {
        image.local_path.as_str()
    } else {
        image.thumbnail_path.as_str()
    };
    (!path.is_empty()).then(|| path.to_string())
}

/// The current instant, in milliseconds of the epoch.
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0)
}

fn date_locale() -> DateLocale {
    match i18n::current_language() {
        "es" => DateLocale::EsEs,
        "zh" => DateLocale::ZhCn,
        _ => DateLocale::EnUs,
    }
}

/// The time of a message.
///
/// port: `formatTime` of the origin. The hour is the one of the machine, and
/// the zone is asked to the system because a zone with daylight saving time
/// does not have the same offset in every month.
fn message_time(timestamp_ms: i64) -> String {
    format_time(
        LocalTimestamp::new(timestamp_ms, local_offset_minutes(timestamp_ms)),
        date_locale(),
    )
}

/// The time of a status, the way the reference writes it in the list.
///
/// port: the reference writes the day and the hour, the same way the origin
/// writes the day of a message (`formatDay` and `formatTime`). The hour
/// goes in the 24 hour clock, like in the reference: "Today at 12:45".
fn status_time(timestamp_ms: i64, now_ms: i64) -> String {
    let value = LocalTimestamp::new(timestamp_ms, local_offset_minutes(timestamp_ms));
    let now = LocalTimestamp::new(now_ms, local_offset_minutes(now_ms));
    let hour = status_hour(timestamp_ms);
    if day_key(value) == day_key(now) {
        return i18n::t_args("Today at {hour}", &[("hour", &hour)]);
    }
    let day = format_day(value, now, date_locale());
    i18n::t_args("{day} at {hour}", &[("day", &day), ("hour", &hour)])
}

/// The hour of a status in the 24 hour clock.
///
/// The hour is the one of the machine, so the offset of the zone of the
/// instant is added before the hour of the day is taken: a status of 22:10 in
/// Buenos Aires is not the 01:10 of the next day, which is its hour in UTC.
fn status_hour(timestamp_ms: i64) -> String {
    status_hour_at(timestamp_ms, local_offset_minutes(timestamp_ms))
}

/// The hour of a status in the 24 hour clock, at a known offset.
///
/// The offset is a parameter so the test can fix it: the answer of
/// [`local_offset_minutes`] is the zone of the machine that runs it.
fn status_hour_at(timestamp_ms: i64, utc_offset_minutes: i32) -> String {
    let local = timestamp_ms + i64::from(utc_offset_minutes) * 60_000;
    let minutes = (local / 60_000).rem_euclid(24 * 60);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// The strip of the statuses of the contacts.
pub(crate) struct StatusStrip {
    /// The state of the strip.
    state: Rc<RefCell<StatusStripState>>,
    /// The text of the status that is being written.
    text_input: Entity<InputState>,
    /// The subscription of the input of the text.
    _subscription: Subscription,
    /// The embedded previews of the gallery, by message.
    ///
    /// The preview is a few kilobytes and decodes once; the full photo of
    /// hundreds of statuses would fill the cache of the app and the cards
    /// would blink when it evicts them.
    thumbnails: RefCell<HashMap<String, std::sync::Arc<gpui::Image>>>,
    /// The scroll of the list of contacts.
    list_scroll: ScrollHandle,
    /// The scroll of the gallery.
    gallery_scroll: ScrollHandle,
}

impl StatusStrip {
    /// The scroll that is in use: the gallery has its own.
    pub(crate) fn view_scroll(&self, gallery: bool) -> &ScrollHandle {
        if gallery {
            &self.gallery_scroll
        } else {
            &self.list_scroll
        }
    }
}

impl StatusStrip {
    /// Creates the strip with the input of the text status.
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Whatfast>) -> Self {
        let state = Rc::new(RefCell::new(StatusStripState::with_marks(
            crate::status_seen::load(),
        )));
        let text_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::t("Write a text status…"))
                .clean_on_escape()
        });
        let colors = state.clone();
        let subscription = cx.subscribe_in(&text_input, window, move |app, input, event, _, cx| {
            if matches!(event, InputEvent::PressEnter { shift: false, .. }) {
                let text = input.read(cx).value().to_string();
                publish_text_status(app, &colors, &text, cx);
            }
            cx.notify();
        });
        Self {
            state,
            text_input,
            _subscription: subscription,
            thumbnails: RefCell::new(HashMap::new()),
            list_scroll: ScrollHandle::new(),
            gallery_scroll: ScrollHandle::new(),
        }
    }

    /// The embedded preview of a status photo, decoded once and kept.
    ///
    /// The gallery shows every status at once. The full photo of each one
    /// does not fit in the cache of the app, so the card paints the preview
    /// that WhatsApp embeds in the message; the viewer, one status at a time,
    /// paints the full file.
    fn gallery_thumbnail(&self, message: &Message) -> Option<std::sync::Arc<gpui::Image>> {
        let Some(Content::Image(image)) = &message.content else {
            return None;
        };
        if image.jpeg_thumbnail.is_empty() {
            return None;
        }
        if let Some(cached) = self.thumbnails.borrow().get(&message.id) {
            return Some(cached.clone());
        }
        let decoded = std::sync::Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Jpeg,
            image.jpeg_thumbnail.clone(),
        ));
        let mut cache = self.thumbnails.borrow_mut();
        // El mapa no crece sin limite: al pasar de 500 miniaturas se vacia y
        // se vuelve a llenar con las que la vista pida.
        if cache.len() > 500 {
            cache.clear();
        }
        cache.insert(message.id.clone(), decoded.clone());
        Some(decoded)
    }

    /// Whether the viewer of a status is open.
    pub(crate) fn viewer_open(&self) -> bool {
        self.state.borrow().viewer.is_some()
    }

    /// The status that is open in the viewer.
    pub(crate) fn viewer(&self) -> Option<StatusViewer> {
        self.state.borrow().viewer
    }

    /// Asks the user for a photo and publishes it as a status.
    pub(crate) fn publish_photo_status(&self, window: &mut Window, cx: &mut Context<Whatfast>) {
        choose_photo_status(window, cx);
    }

    /// Opens or closes the composer of a text status.
    pub(crate) fn toggle_text_composer(&self) {
        let mut state = self.state.borrow_mut();
        state.text_composer_open = !state.text_composer_open;
    }

    /// Closes the viewer of the statuses.
    pub(crate) fn close_viewer(&self, cx: &mut Context<Whatfast>) {
        let mut state = self.state.borrow_mut();
        // The advance task checks this generation: without bumping it the
        // closed viewer can reopen on its own 80 ms later.
        state.generation = state.generation.wrapping_add(1);
        state.viewer = None;
        state.reply_active = false;
        state.paused = false;
        state.elapsed_ms = 0;
        state.started_at = None;
        cx.notify();
    }

    /// Pauses or resumes the active status viewer.
    pub(crate) fn toggle_pause(&self, app: &Whatfast, cx: &mut Context<Whatfast>) {
        toggle_viewer_pause(app, &self.state, cx);
    }

    /// The state of the status strip.
    pub(crate) fn state(&self) -> Rc<RefCell<StatusStripState>> {
        self.state.clone()
    }

    /// Draws the panel of the states that sits next to the list.
    ///
    /// The reference draws the circle of dashes of the states at the top,
    /// the title big below it, the explanation of what a status is and two
    /// round buttons: one for the text and one for the photo.
    pub(crate) fn render_panel(
        &self,
        app: &Whatfast,
        cx: &mut Context<Whatfast>,
    ) -> gpui::Stateful<gpui::Div> {
        let scale = app.ui_scale;
        let muted = cx.theme().muted_foreground;
        let text_open = self.state.borrow().text_composer_open;
        // El contenido se centra con `m_auto` en vez de `justify_center`: en
        // una ventana baja el panel se desplaza y no recorta el dibujo de
        // arriba, cosa que el centrado del flex hacia.
        let mut content = v_flex()
            .m_auto()
            .max_w_full()
            .items_center()
            .justify_center()
            .gap_4()
            .p_4()
            // El dibujo grande del panel: el circulo de los estados.
            .child(self.render_status_glyph(scale, cx))
            .child(
                // El titulo va grande y centrado: es el texto mas grande
                // del panel.
                div()
                    .mt_2()
                    .text_size(px(PANEL_TITLE_SIZE * scale))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(cx.theme().foreground)
                    .child(i18n::t("Share status")),
            )
            .child(
                div()
                    .text_size(px(15. * scale))
                    .text_color(muted)
                    .text_center()
                    .child(i18n::t(
                        "Share photos, videos and text that disappear after 24 hours.",
                    )),
            )
            .child(
                // Los dos botones son redondos y llevan el dibujo adentro;
                // el texto de cada uno va debajo, centrado.
                h_flex()
                    .mt_2()
                    .gap(px(PANEL_BUTTON_GAP * scale))
                    .items_start()
                    .child(self.render_panel_button(
                        "status-text",
                        i18n::t("Text status"),
                        PanelGlyph::Text,
                        scale,
                        |this, _, cx| {
                            this.status_strip.toggle_text_composer();
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(self.render_panel_button(
                        "status-photo",
                        i18n::t("Photo and video"),
                        PanelGlyph::Photo,
                        scale,
                        |this, window, cx| {
                            this.status_strip.publish_photo_status(window, cx);
                        },
                        cx,
                    )),
            );
        if text_open {
            content = content.child(self.render_form(app, cx));
        }
        div()
            .id("status-panel")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .items_center()
            .overflow_y_scroll()
            .child(content)
    }

    /// The big drawing of the panel: the circle of dashes of the states.
    ///
    /// The reference draws three arcs of about a hundred degrees, with the
    /// opening of the first one at the top, and the solid circle of the
    /// middle. A circle of the layout cannot draw the arcs, so the drawing
    /// goes to the canvas of the element.
    fn render_status_glyph(&self, scale: f32, cx: &mut Context<Whatfast>) -> gpui::Div {
        // El color del dibujo: el del tema, apagado, porque en la referencia
        // el circulo es gris y no blanco. Va mezclado con el fondo y opaco:
        // las puntas de los arcos se pintan encima de la linea, y una capa
        // semitransparente dejaria una costura en cada punta.
        let color = cx
            .theme()
            .background
            .blend(cx.theme().foreground.opacity(0.2));
        let size = PANEL_GLYPH_SIZE * scale;
        let stroke = PANEL_GLYPH_STROKE * scale;
        let dot = PANEL_GLYPH_DOT_SIZE * scale;
        div().flex_none().size(px(size)).child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    paint_status_glyph(bounds, size, stroke, dot, color, window);
                },
            )
            .size_full(),
        )
    }

    /// One of the round buttons of the panel: the drawing inside the button
    /// and the text below.
    fn render_panel_button(
        &self,
        id: &'static str,
        label: &'static str,
        glyph: PanelGlyph,
        scale: f32,
        on_click: impl Fn(&mut Whatfast, &mut Window, &mut Context<Whatfast>) + 'static,
        cx: &mut Context<Whatfast>,
    ) -> gpui::Stateful<gpui::Div> {
        let foreground = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let hover = cx.theme().muted;
        let background = cx.theme().secondary;
        v_flex()
            .id(ElementId::named_usize(id, 0))
            .flex_none()
            .w(px(PANEL_BUTTON_COLUMN_WIDTH * scale))
            .items_center()
            .gap(px(PANEL_BUTTON_LABEL_GAP * scale))
            .child(
                div()
                    .id(id)
                    .flex_none()
                    .w(px(PANEL_BUTTON_WIDTH * scale))
                    .h(px(PANEL_BUTTON_HEIGHT * scale))
                    .rounded(px(PANEL_BUTTON_RADIUS * scale))
                    .bg(background)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(foreground)
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        on_click(this, window, cx);
                    }))
                    .child(render_panel_glyph(glyph, foreground, background, scale)),
            )
            .child(
                div()
                    .w_full()
                    .text_size(px(13. * scale))
                    .text_color(muted)
                    .text_center()
                    .whitespace_nowrap()
                    .child(label),
            )
    }

    /// Draws the view of the states.
    ///
    /// The states are not conversations: they have their own view, the same
    /// way the reference draws them, with the state of the user on top and the
    /// list of the contacts below.
    pub(crate) fn render_view(
        &self,
        app: &Whatfast,
        cx: &mut Context<Whatfast>,
    ) -> gpui::Stateful<gpui::Div> {
        let scale = app.ui_scale;
        self.ensure_loaded(app, cx);
        // La galeria: todos los estados de todos los autores a la vez, uno
        // debajo del otro por autor. La lista de siempre queda a un
        // interruptor de distancia, en la configuracion.
        if app.settings.statuses_gallery {
            return self.render_gallery(app, cx);
        }
        let groups = app.store.statuses();
        let muted = cx.theme().muted_foreground;

        let hover = cx.theme().muted;
        let state = self.state.clone();
        let mut list = v_flex()
            .id("status-view")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.list_scroll)
            .child({
                let own_index = groups.iter().position(|g| {
                    g.sender_id == "me@s.whatsapp.net" || g.messages.iter().any(|m| m.from_me)
                });
                let own_status_id = own_index.and_then(|idx| {
                    groups
                        .get(idx)
                        .and_then(|g| g.messages.last().map(|m| m.id.clone()))
                });
                // Con un estado propio el subtitulo muestra su hora, como
                // en la lista: la invitacion a anadir uno solo va vacia.
                let own_status_time = own_index.and_then(|idx| {
                    groups
                        .get(idx)
                        .and_then(|g| g.messages.last())
                        .map(|m| status_time(m.timestamp_ms, now_ms()))
                });
                let state_for_view = state.clone();

                v_flex()
                    .id("status-my-status")
                    .w_full()
                    .gap(px(4.))
                    .px(px(16. * scale))
                    .py(px(12. * scale))
                    .hover(move |style| style.bg(hover))
                    .child(
                        h_flex()
                            .gap(px(12. * scale))
                            .items_center()
                            .child(self.render_own_ring(scale, cx))
                            .child(
                                v_flex()
                                    .id("status-own-text")
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |_app, _, window, cx| {
                                        choose_photo_status(window, cx);
                                    }))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::t("My status")),
                                    )
                                    .child(div().text_xs().text_color(muted).child(
                                        if let Some(time) = own_status_time {
                                            time
                                        } else {
                                            i18n::t("Click to add a status update").to_string()
                                        },
                                    )),
                            )
                            .when_some(own_index, |row, own_idx| {
                                let state_v = state_for_view.clone();
                                let msg_id_opt = own_status_id.clone();
                                row.child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .id("status-my-view-btn")
                                                .px_2()
                                                .py_1()
                                                .rounded_md()
                                                .bg(cx.theme().secondary)
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .cursor_pointer()
                                                .hover(|s| s.opacity(0.85))
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    open_viewer(
                                                        app,
                                                        &state_v,
                                                        own_idx,
                                                        "me@s.whatsapp.net",
                                                        None,
                                                        cx,
                                                    );
                                                }))
                                                .child(i18n::t("View status")),
                                        )
                                        .when_some(msg_id_opt, |row, msg_id| {
                                            row.child(
                                                div()
                                                    .id("status-my-delete-btn")
                                                    .p_1()
                                                    .rounded_md()
                                                    .cursor_pointer()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .hover(|s| s.text_color(cx.theme().danger))
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        app.confirm_delete_status =
                                                            Some(msg_id.clone());
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        Icon::new(WhatfastIcon::Trash)
                                                            .with_size(px(16.)),
                                                    ),
                                            )
                                        }),
                                )
                            }),
                    )
            });

        if !groups.is_empty() {
            list = list.child(
                div()
                    .px(px(19. * scale))
                    .pt(px(45. * scale))
                    .pb(px(22. * scale))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted)
                    .child(i18n::t("RECENT")),
            );
            for (index, group) in groups.iter().enumerate() {
                if app.settings.muted_status_senders.contains(&group.sender_id) {
                    continue;
                }
                // La foto de perfil del que subio el estado: la del chat, que
                // ya esta descargada, o la del participante.
                let avatar_path = sender_avatar(app, group);
                list = list.child(self.render_status_row(group, index, &avatar_path, scale, cx));
            }
        }

        list
    }

    /// The view of the statuses as a gallery.
    ///
    /// The list of the strip spends one row per contact; this view spends one
    /// row per author with every status of that author on it, side by side,
    /// so the whole strip reads at once like an album. The media is fetched
    /// when the view turns on (`Whatfast::download_status_media`), and each
    /// card paints the embedded preview until the file lands.
    fn render_gallery(
        &self,
        app: &Whatfast,
        cx: &mut Context<Whatfast>,
    ) -> gpui::Stateful<gpui::Div> {
        let scale = app.ui_scale;
        let muted = cx.theme().muted_foreground;
        let groups = app.store.statuses();
        let mut page = v_flex()
            .id("status-gallery")
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.gallery_scroll)
            .gap(px(14. * scale))
            .px(px(16. * scale))
            .py(px(14. * scale));
        let mut shown = 0usize;
        for (group_index, group) in groups.iter().enumerate() {
            if app.settings.muted_status_senders.contains(&group.sender_id) {
                continue;
            }
            if group.messages.is_empty() {
                continue;
            }
            shown += 1;
            page = page.child(self.render_gallery_row(app, group, group_index, scale, cx));
        }
        if shown == 0 {
            page = page.child(
                v_flex()
                    .items_center()
                    .justify_center()
                    .py(px(60. * scale))
                    .gap(px(10. * scale))
                    .child(
                        Icon::new(WhatfastIcon::Status)
                            .with_size(px(34. * scale))
                            .text_color(muted),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(i18n::t("No statuses yet")),
                    ),
            );
        }
        page
    }

    /// One author of the gallery: the header with the photo and the name,
    /// and every status of that author below, all visible at once.
    fn render_gallery_row(
        &self,
        app: &Whatfast,
        group: &StatusGroup,
        group_index: usize,
        scale: f32,
        cx: &mut Context<Whatfast>,
    ) -> gpui::Div {
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let accent = cx.theme().accent;
        let avatar_path = sender_avatar(app, group);
        let own = group.sender_id == "me@s.whatsapp.net"
            || group.messages.iter().any(|message| message.from_me);
        let label = if own {
            i18n::t("My status").to_string()
        } else {
            sender_label(group)
        };
        let newest = group
            .messages
            .last()
            .map(|message| status_time(message.timestamp_ms, now_ms()))
            .unwrap_or_default();
        let unseen = has_unseen(&self.state.borrow(), group);
        let sender = group.sender_id.clone();
        let state = self.state.clone();
        let mut cards = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(px(10. * scale))
            .items_start();
        for (message_index, message) in group.messages.iter().enumerate() {
            cards = cards.child(self.render_gallery_card(
                app,
                message,
                group,
                (group_index, message_index),
                unseen,
                cx,
            ));
        }
        v_flex()
            .w_full()
            .gap(px(8. * scale))
            .pb(px(12. * scale))
            .border_b_1()
            .border_color(border)
            .child(
                h_flex()
                    .id(ElementId::Name(
                        format!("status-gallery-author-{}", group_index).into(),
                    ))
                    .items_center()
                    .gap(px(10. * scale))
                    .cursor_pointer()
                    .on_click(cx.listener(move |app, _, _, cx| {
                        open_viewer(app, &state, group_index, &sender, None, cx);
                    }))
                    .child(avatar_element(&label, &avatar_path, px(34. * scale), cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(1.))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(6. * scale))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .truncate()
                                            .child(label),
                                    )
                                    .when(unseen, |row| {
                                        row.child(
                                            div()
                                                .flex_none()
                                                .size(px(7. * scale))
                                                .rounded_full()
                                                .bg(accent),
                                        )
                                    }),
                            )
                            .child(div().text_xs().text_color(muted).child(newest)),
                    ),
            )
            .child(cards)
    }

    /// One status of the gallery: the photo, the video or the text on a card
    /// the size of a phone, with the hour at the bottom.
    fn render_gallery_card(
        &self,
        app: &Whatfast,
        message: &Message,
        group: &StatusGroup,
        position: (usize, usize),
        unseen: bool,
        cx: &mut Context<Whatfast>,
    ) -> gpui::Stateful<gpui::Div> {
        let (group_index, message_index) = position;
        let scale = app.ui_scale;
        let border = cx.theme().border;
        let accent = cx.theme().accent;
        let secondary = cx.theme().secondary;
        let muted = cx.theme().muted_foreground;
        let hover = cx.theme().muted;
        let state = self.state.clone();
        let sender = group.sender_id.clone();
        let width = 146. * scale;
        let height = 228. * scale;
        let id = format!("status-card-{}", message.id);
        let mut card = div()
            .id(ElementId::Name(id.into()))
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .rounded_lg()
            .overflow_hidden()
            .border_1()
            .border_color(if unseen { accent } else { border })
            .bg(secondary)
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .on_click(cx.listener(move |app, _, _, cx| {
                open_viewer(app, &state, group_index, &sender, Some(message_index), cx);
            }));
        let mut painted = false;
        if let Some(Content::Image(image)) = &message.content {
            // La miniatura embebida primero: la galeria pinta todos los
            // estados a la vez y la foto completa de cada uno no entra en el
            // cache de la app, que la expulsa y hace parpadear la tarjeta.
            // El visor abre la foto grande al tocar la tarjeta.
            if let Some(thumbnail) = self.gallery_thumbnail(message) {
                card = card.child(
                    img(thumbnail)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                );
                painted = true;
            } else {
                // Sin miniatura embebida: el archivo chico antes que el
                // original, por la misma razon.
                let path = if !image.thumbnail_path.is_empty()
                    && app.store.media_exists(&image.thumbnail_path)
                {
                    Some(PathBuf::from(&image.thumbnail_path))
                } else if !image.local_path.is_empty() && app.store.media_exists(&image.local_path)
                {
                    Some(PathBuf::from(&image.local_path))
                } else {
                    None
                };
                if let Some(path) = path {
                    card = card.child(
                        img(path)
                            .absolute()
                            .inset_0()
                            .size_full()
                            .object_fit(ObjectFit::Cover),
                    );
                    painted = true;
                }
            }
            if painted && !image.caption.trim().is_empty() {
                card = card.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(px(24. * scale))
                        .px(px(8. * scale))
                        .py(px(4. * scale))
                        .bg(rgba(0x00000066))
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgba(0xffffffff))
                                .line_clamp(2)
                                .child(image.caption.clone()),
                        ),
                );
            }
        }
        let is_video = matches!(
            &message.content,
            Some(Content::Attachment(attachment)) if crate::video::is_video(attachment)
        );
        if !painted && is_video {
            card = card.child(
                v_flex()
                    .absolute()
                    .inset_0()
                    .items_center()
                    .justify_center()
                    .gap(px(8. * scale))
                    .child(
                        Icon::new(WhatfastIcon::Play)
                            .with_size(px(34. * scale))
                            .text_color(rgba(0xffffffff)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgba(0xffffffcc))
                            .child(i18n::t("Video")),
                    ),
            );
            painted = true;
        }
        if !painted {
            let label = match message.content.as_ref() {
                Some(Content::Text(text)) => text.text.clone(),
                Some(Content::Attachment(attachment)) if attachment.kind == "audio" => {
                    i18n::t("Audio").to_string()
                }
                Some(Content::Attachment(_)) => i18n::t("Document").to_string(),
                _ => i18n::t("Photo").to_string(),
            };
            let text_status = matches!(message.content, Some(Content::Text(_)));
            card = card.child(
                v_flex()
                    .absolute()
                    .inset_0()
                    .items_center()
                    .justify_center()
                    .p(px(10. * scale))
                    .when(!text_status, |body| body.gap(px(8. * scale)))
                    .when(!text_status, |body| {
                        body.child(
                            Icon::new(WhatfastIcon::Image)
                                .with_size(px(30. * scale))
                                .text_color(muted),
                        )
                    })
                    .child(
                        div()
                            .text_sm()
                            .text_color(if text_status {
                                cx.theme().foreground
                            } else {
                                muted
                            })
                            .text_center()
                            .line_clamp(8)
                            .child(label),
                    ),
            );
        }
        card.child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .px(px(8. * scale))
                .py(px(3. * scale))
                .bg(rgba(0x00000088))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgba(0xffffffff))
                        .child(status_hour(message.timestamp_ms)),
                ),
        )
    }

    /// The row of one contact in the view of the states.
    fn render_status_row(
        &self,
        group: &StatusGroup,
        index: usize,
        avatar_path: &str,
        scale: f32,
        cx: &mut Context<Whatfast>,
    ) -> gpui::Stateful<gpui::Div> {
        let muted = cx.theme().muted_foreground;
        let state = self.state.clone();
        let label = sender_label(group);
        let sender = group.sender_id.clone();
        let time = group
            .messages
            .last()
            .map(|message| status_time(message.timestamp_ms, now_ms()))
            .unwrap_or_default();
        let hover = cx.theme().muted;
        let sender_mute = sender.clone();
        div()
            .id(ElementId::named_usize("status-row", index))
            .w_full()
            .gap(px(12. * scale))
            .px(px(19. * scale))
            .py(px(STATUS_ROW_PADDING * scale))
            .flex()
            .items_center()
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |app, _, _, cx| {
                    if !app.settings.muted_status_senders.contains(&sender_mute) {
                        app.settings.muted_status_senders.push(sender_mute.clone());
                        app.save_settings();
                        app.store.toast_info =
                            Some(i18n::t("Status updates muted for contact").into());
                        cx.notify();
                    }
                    cx.stop_propagation();
                }),
            )
            .child(self.render_ring(group, index, avatar_path, scale, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(label),
                    )
                    .child(div().text_xs().text_color(muted).child(time)),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                open_viewer(app, &state, index, &sender, None, cx);
            }))
    }

    /// The circle of the row of "My status".
    ///
    /// The reference puts the photo of the user in a circle with the green
    /// badge of the "+" in its corner. The app has no photo of the user, so
    /// the circle carries the glyph of the person, the same way the panel of
    /// the settings does.
    fn render_own_ring(&self, scale: f32, cx: &mut Context<Whatfast>) -> gpui::Stateful<gpui::Div> {
        let accent = cx.theme().accent;
        let accent_foreground = cx.theme().accent_foreground;
        let secondary = cx.theme().secondary;
        let muted = cx.theme().muted_foreground;
        let state = self.state.clone();
        div()
            .id("status-own-ring")
            .flex_shrink_0()
            .relative()
            .size(px(RING_SIZE * scale))
            .rounded_full()
            .bg(secondary)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(cx.listener(move |app, _, window, cx| {
                let groups = app.store.statuses();
                if let Some(own_index) = groups.iter().position(|g| {
                    g.sender_id == "me@s.whatsapp.net" || g.messages.iter().any(|m| m.from_me)
                }) {
                    open_viewer(app, &state, own_index, "me@s.whatsapp.net", None, cx);
                } else {
                    choose_photo_status(window, cx);
                }
            }))
            .child(
                Icon::new(IconName::User)
                    .with_size(px(RING_SIZE * 0.48 * scale))
                    .text_color(muted),
            )
            .child(
                // El circulito verde del "+": abre para anadir nuevo estado
                div()
                    .id("status-own-add")
                    .absolute()
                    .right(px(-2. * scale))
                    .bottom(px(3.5 * scale))
                    .size(px(OWN_BADGE_SIZE * scale))
                    .rounded_full()
                    .bg(accent)
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(move |_app, _, window, cx| {
                        cx.stop_propagation();
                        choose_photo_status(window, cx);
                    }))
                    .child(
                        Icon::new(IconName::Plus)
                            .with_size(px(11. * scale))
                            .text_color(accent_foreground),
                    ),
            )
    }

    /// The ring of the status of one contact.
    ///
    /// The reference draws the circle of a status that was already seen in
    /// green and the circle of a new status in green dashes. The dashes are
    /// shorter than the ones of a border of the layout, so the circle goes to
    /// the canvas.
    fn render_ring(
        &self,
        group: &StatusGroup,
        index: usize,
        avatar_path: &str,
        scale: f32,
        cx: &mut Context<Whatfast>,
    ) -> gpui::Stateful<gpui::Div> {
        let accent = cx.theme().accent;
        let secondary = cx.theme().secondary;
        let label = sender_label(group);
        let state = self.state.clone();
        let sender = group.sender_id.clone();
        let muted = cx.theme().muted_foreground.opacity(0.4);
        let last_seen = self.state.borrow().seen.get(&group.sender_id).copied();
        let segments = status_segments(group, last_seen);
        let size = RING_SIZE * scale;
        let thickness = RING_BORDER * scale;
        // The photo sits inside the ring: the border and the gap take their
        // part of the circle, the way the reference draws it.
        let inner = (RING_SIZE - 2. * RING_BORDER - 2. * PHOTO_GAP) * scale;
        let ring = div()
            .id(ElementId::named_usize("status-ring", index))
            .flex_shrink_0()
            .relative()
            .size(px(size))
            .rounded_full()
            .bg(secondary)
            .flex()
            .items_center()
            .justify_center()
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        paint_status_ring(
                            bounds, size, thickness, &segments, accent, muted, scale, window,
                        );
                    },
                )
                .absolute()
                .inset(px(-RING_CLIP_PADDING)),
            )
            .child(avatar_element(&label, avatar_path, px(inner), cx));
        // El toque abre el estado del autor; mantenerlo apretado amplia su
        // foto, como en la lista de chats.
        let ring_key = format!("status-ring:{sender}");
        crate::helpers::avatar_gesture(
            ring,
            ring_key,
            avatar_path.to_string(),
            label,
            move |app, _, cx| {
                open_viewer(app, &state, index, &sender, None, cx);
            },
            cx,
        )
    }

    /// The form that publishes a text status.
    fn render_form(&self, app: &Whatfast, cx: &mut Context<Whatfast>) -> gpui::Div {
        let scale = app.ui_scale;
        let text = self.text_input.read(cx).value().to_string();
        let color = self.state.borrow().text_color.clone();
        let state = self.state.clone();
        let input = self.text_input.clone();
        // El campo va arriba y los colores con el boton abajo: en un panel
        // angosto la fila unica no entraba y el campo quedaba en cero.
        v_flex()
            .flex_none()
            .w_full()
            .gap_2()
            .px(px(12. * scale))
            .py(px(8. * scale))
            .border_b_1()
            .border_color(cx.theme().border)
            .child(Input::new(&self.text_input).w_full())
            // La tarjeta previa usa el color elegido y muestra el texto
            // centrado mientras se escribe, antes de publicar.
            .child(
                div()
                    .w_full()
                    .min_h(px(90. * scale))
                    .rounded_md()
                    .bg(parse_color(&color).unwrap_or_else(|| rgba(0x0f766e)))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .p(px(12. * scale))
                    .text_color(rgba(0xffffffff))
                    .text_size(px(18. * scale))
                    .text_center()
                    .child(text.clone()),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(self.render_colors(&color, cx))
                    .child(
                        Button::new("status-post")
                            .secondary()
                            .small()
                            .label(i18n::t("Post"))
                            .disabled(text.trim().is_empty())
                            .on_click(cx.listener(move |app, _, _, cx| {
                                let text = input.read(cx).value().to_string();
                                publish_text_status(app, &state, &text, cx);
                            })),
                    ),
            )
    }

    /// The row of the colors of a text status.
    fn render_colors(&self, color: &str, cx: &mut Context<Whatfast>) -> gpui::Div {
        let foreground = cx.theme().foreground;
        h_flex()
            .gap(px(4.))
            .children(STATUS_COLORS.iter().enumerate().map(|(index, candidate)| {
                let selected = *candidate == color;
                let value = (*candidate).to_string();
                let state = self.state.clone();
                div()
                    .id(ElementId::named_usize("status-color", index))
                    .size(px(18.))
                    .rounded_full()
                    .border_2()
                    .border_color(if selected {
                        foreground
                    } else {
                        gpui::transparent_black()
                    })
                    .bg(parse_color(candidate).unwrap_or_else(|| rgba(0x0f766e)))
                    .on_click(cx.listener(move |_app, _, _, cx| {
                        state.borrow_mut().text_color = value.clone();
                        cx.notify();
                    }))
            }))
    }

    /// Draws the viewer of one status.
    ///
    /// The viewer covers the whole window, so it is drawn apart from the
    /// strip: the layout puts it on top of everything.
    pub(crate) fn render_viewer(
        &self,
        app: &Whatfast,
        viewport: gpui::Size<gpui::Pixels>,
        cx: &mut Context<Whatfast>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let viewer = self.viewer()?;
        let scale = app.ui_scale;
        let content_box =
            status_content_box(f32::from(viewport.width), f32::from(viewport.height), scale);
        let groups = app.store.statuses();
        let Some(group) = groups.get(viewer.group_index) else {
            // El grupo no está en el modelo (se borró o el refresco lo quitó):
            // el visor se cierra solo, en vez de dejar la ventana sin pintar.
            self.state.borrow_mut().viewer = None;
            return None;
        };
        let message = group.messages.get(viewer.message_index);
        let is_own = group.sender_id == "me@s.whatsapp.net" || message.is_some_and(|m| m.from_me);

        let background = message
            .and_then(|message| self.state.borrow().colors.get(&message.id).cloned())
            .and_then(|color| parse_color(&color))
            .or_else(|| {
                if let Some(msg) = message
                    && matches!(msg.content, Some(Content::Text(_)))
                {
                    let hash = msg
                        .id
                        .bytes()
                        .fold(0usize, |acc, b| acc.wrapping_add(b as usize));
                    let color_str = STATUS_COLORS[hash % STATUS_COLORS.len()];
                    return parse_color(color_str);
                }
                None
            })
            .unwrap_or_else(|| rgba(0x0b141aff));

        let is_video = viewer_is_video(groups, viewer);
        let (effective_paused, start_fraction, remaining_ms, anim_epoch) = {
            let st = self.state.borrow();
            let composer_non_empty = !app.composer.read(cx).value().trim().is_empty();
            let effective_paused = st.paused
                || st.reply_active
                || composer_non_empty
                || app.confirm_delete_status.is_some();
            let frac = st.progress_fraction(Instant::now());
            let elapsed = (frac * STATUS_STEP_MS as f32) as u64;
            let remaining = STATUS_STEP_MS.saturating_sub(elapsed).max(1);
            (effective_paused, frac, remaining, st.progress_anim_epoch)
        };

        let progress = h_flex()
            .w_full()
            .max_w(px(520. * scale))
            .gap(px(4. * scale))
            .children(group.messages.iter().enumerate().map(|(index, _)| {
                let track = div()
                    .flex_1()
                    .h(px(PROGRESS_HEIGHT * scale))
                    .rounded_sm()
                    .overflow_hidden()
                    .bg(rgba(0xffffff44));
                if index < viewer.message_index {
                    track.child(div().size_full().rounded_sm().bg(rgba(0xffffffdd)))
                } else if index == viewer.message_index {
                    if is_video {
                        track.child(div().size_full().rounded_sm().bg(rgba(0xffffffff)))
                    } else if effective_paused {
                        track.child(
                            div()
                                .h_full()
                                .rounded_sm()
                                .bg(rgba(0xffffffff))
                                .w(gpui::relative(start_fraction)),
                        )
                    } else {
                        track.child(
                            div()
                                .id(ElementId::named_usize("status-progress-active", anim_epoch))
                                .h_full()
                                .rounded_sm()
                                .bg(rgba(0xffffffff))
                                .with_animation(
                                    ElementId::named_usize("status-progress-anim", anim_epoch),
                                    Animation::new(Duration::from_millis(remaining_ms)),
                                    move |bar, t| {
                                        let frac = (start_fraction + (1.0 - start_fraction) * t)
                                            .clamp(0.0, 1.0);
                                        bar.w(gpui::relative(frac))
                                    },
                                ),
                        )
                    }
                } else {
                    track
                }
            }));

        let sender = sender_label(group);
        let avatar_path = sender_avatar(app, group);
        let meta = h_flex()
            .gap(px(10. * scale))
            .items_center()
            .child(
                // La foto del que subio el estado, con el anillo verde: es la
                // misma pieza del visor de Instagram.
                div()
                    .flex_shrink_0()
                    .size(px(VIEWER_AVATAR_SIZE * scale))
                    .rounded_full()
                    .border(px(RING_BORDER * scale))
                    .border_color(rgba(0x25d366ff))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(avatar_element(
                        &sender,
                        &avatar_path,
                        px((VIEWER_AVATAR_SIZE - 2. * RING_BORDER) * scale),
                        cx,
                    )),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgba(0xffffffff))
                            .truncate()
                            .child(if sender.is_empty() {
                                "Status".to_string()
                            } else {
                                sender
                            }),
                    )
                    .child(
                        h_flex()
                            .gap(px(8. * scale))
                            .items_center()
                            .child(
                                div().text_xs().text_color(rgba(0xffffffaa)).child(
                                    message
                                        .map(|message| status_hour(message.timestamp_ms))
                                        .unwrap_or_default(),
                                ),
                            )
                            .when(effective_paused && !is_video, |row| {
                                row.child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(rgba(0xffffff26))
                                        .text_size(px(10. * scale))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgba(0xffffffff))
                                        .child(i18n::t("Paused")),
                                )
                            }),
                    ),
            )
            .child({
                let mut actions = h_flex().gap_2().items_center();
                let state_for_pause = self.state.clone();
                actions = actions.child(
                    div()
                        .id("status-viewer-pause")
                        .size(px(32.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(0xffffff22)))
                        .tooltip(move |window, cx| {
                            gpui_component::tooltip::Tooltip::new(if effective_paused {
                                i18n::t("Resume")
                            } else {
                                i18n::t("Pause")
                            })
                            .build(window, cx)
                        })
                        .on_click(cx.listener(move |app, _, _, cx| {
                            toggle_viewer_pause(app, &state_for_pause, cx);
                        }))
                        .child(
                            Icon::new(if effective_paused {
                                WhatfastIcon::Play
                            } else {
                                WhatfastIcon::Pause
                            })
                            .with_size(px(17.))
                            .text_color(rgba(0xffffffdd)),
                        ),
                );
                if is_own && let Some(msg) = message {
                    let msg_id = msg.id.clone();
                    actions = actions.child(
                        div()
                            .id("status-viewer-delete")
                            .size(px(32.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba(0xffffff22)))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.confirm_delete_status = Some(msg_id.clone());
                                cx.notify();
                            }))
                            .child(
                                Icon::new(WhatfastIcon::Trash)
                                    .with_size(px(18.))
                                    .text_color(rgba(0xffffffdd)),
                            ),
                    );
                }
                actions.child(crate::motion::enter(
                    "status-close-in",
                    self.render_close(cx),
                    -12.0,
                    crate::motion::QUICK_MS,
                ))
            });

        let transition_id = self.state.borrow().transition_id;
        let transition_forward = self.state.borrow().transition_forward;
        let anim_id = ElementId::named_usize("status-group-slide", transition_id);
        let anim = Animation::new(Duration::from_millis(320));

        let state_content = self.state.clone();
        let content = v_flex()
            .id("status-viewer-content")
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .p(px(16. * scale))
            .relative()
            .when(!is_video, |el| {
                el.cursor_pointer()
                    .on_click(cx.listener(move |app, _, _, cx| {
                        toggle_viewer_pause(app, &state_content, cx);
                    }))
            })
            .with_animation(anim_id, anim, move |div, progress| {
                let t = 1.0 - (1.0 - progress) * (1.0 - progress);
                let offset = if transition_forward {
                    (1.0 - t) * 75.0
                } else {
                    (1.0 - t) * -75.0
                };
                let opacity = 0.35 + 0.65 * t;
                div.left(px(offset)).opacity(opacity)
            })
            .child(match message {
                Some(message) => render_message(app, message, scale, content_box, cx),
                None => div(),
            });

        let mut viewer_root = v_flex()
            .id("status-viewer")
            .absolute()
            .inset_0()
            .occlude()
            .bg(background)
            .child(
                v_flex()
                    .flex_none()
                    .gap(px(10. * scale))
                    .px(px(16. * scale))
                    .py(px(12. * scale))
                    .child(div().w_full().flex().justify_center().child(progress))
                    .child({
                        let meta_anim_id =
                            ElementId::named_usize("status-meta-slide", transition_id);
                        let meta_anim = Animation::new(Duration::from_millis(280));
                        meta.relative().with_animation(
                            meta_anim_id,
                            meta_anim,
                            move |div, progress| {
                                let t = 1.0 - (1.0 - progress) * (1.0 - progress);
                                let offset = if transition_forward {
                                    (1.0 - t) * 35.0
                                } else {
                                    (1.0 - t) * -35.0
                                };
                                div.left(px(offset)).opacity(0.4 + 0.6 * t)
                            },
                        )
                    }),
            )
            .child(content);
        // Un estado propio no se contesta: se comparte o se borra, asi que
        // la barra de responder no se dibuja.
        if !is_own {
            viewer_root = viewer_root.child(self.render_reply(app, cx));
        }

        if groups.len() > 1 || group.messages.len() > 1 {
            viewer_root = viewer_root.child(crate::motion::enter(
                "status-navs-in",
                self.render_navs(cx),
                0.0,
                crate::motion::QUICK_MS,
            ));
        }
        Some(viewer_root)
    }

    /// The bar that answers the status with the composer of the chat.
    ///
    /// The field is the same one of the conversation: the text goes to the
    /// chat of the author with the status quoted, the way WhatsApp does it.
    fn render_reply(&self, app: &Whatfast, cx: &mut Context<Whatfast>) -> gpui::Div {
        let scale = app.ui_scale;
        let empty = app.composer.read(cx).value().trim().is_empty();
        let state = self.state.clone();
        h_flex()
            .flex_none()
            .gap(px(8. * scale))
            .px(px(16. * scale))
            .py(px(12. * scale))
            .items_center()
            .child(
                div()
                    .id("status-reply-container")
                    .flex_1()
                    .min_w_0()
                    .capture_key_down(cx.listener(|app, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" {
                            app.stop_video();
                            app.status_strip.close_viewer(cx);
                            app.composer
                                .update(cx, |input, cx| input.set_value("", window, cx));
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener({
                        let state = state.clone();
                        move |_app, _, _, cx| {
                            state.borrow_mut().reply_active = true;
                            cx.notify();
                        }
                    }))
                    .child(Input::new(&app.composer)),
            )
            .child(
                Button::new("status-reply-send")
                    .secondary()
                    .small()
                    .label(i18n::t("Send"))
                    .disabled(empty)
                    .on_click(cx.listener(|app, _, window, cx| {
                        reply_to_the_open_status(app, window, cx);
                    })),
            )
    }

    /// The button that closes the viewer.
    fn render_close(&self, cx: &mut Context<Whatfast>) -> gpui::Stateful<gpui::Div> {
        let state = self.state.clone();
        let hover = rgba(0xffffff22);
        div()
            .id("status-viewer-close")
            .size(px(32.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .child(
                Icon::new(IconName::Close)
                    .with_size(px(22.))
                    .text_color(rgba(0xffffffff)),
            )
            .on_click(cx.listener(move |app, _, window, cx| {
                app.stop_video();
                let mut state_mut = state.borrow_mut();
                state_mut.viewer = None;
                state_mut.reply_active = false;
                state_mut.paused = false;
                state_mut.elapsed_ms = 0;
                state_mut.started_at = None;
                drop(state_mut);
                app.composer
                    .update(cx, |input, cx| input.set_value("", window, cx));
                cx.notify();
            }))
    }

    /// The buttons that move between the statuses.
    ///
    /// port: the buttons of the origin are fixed on the sides of the viewer,
    /// in the middle of its height.
    fn render_navs(&self, cx: &mut Context<Whatfast>) -> gpui::Stateful<gpui::Div> {
        h_flex()
            .id("status-nav")
            .absolute()
            .top_1_2()
            .left_0()
            .right_0()
            .px(px(16.))
            .items_center()
            .justify_between()
            .child(self.render_nav(false, cx))
            .child(self.render_nav(true, cx))
    }

    /// One of the buttons that move between the statuses.
    fn render_nav(&self, forward: bool, cx: &mut Context<Whatfast>) -> gpui::Stateful<gpui::Div> {
        let state = self.state.clone();
        let hover = rgba(0xffffff33);
        div()
            .id(if forward {
                "status-nav-next"
            } else {
                "status-nav-prev"
            })
            .flex_none()
            .size(px(NAV_SIZE))
            .rounded_full()
            .bg(rgba(0x00000055))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .child(
                Icon::new(if forward {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronLeft
                })
                .with_size(px(28.))
                .text_color(rgba(0xffffffff)),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                let groups = app.store.statuses().to_vec();
                move_viewer(app, &state, forward, &groups, cx);
            }))
    }

    /// Asks for the statuses when they are not there yet.
    fn ensure_loaded(&self, app: &Whatfast, cx: &mut Context<Whatfast>) {
        if !app.store.statuses().is_empty() {
            return;
        }
        let now = Instant::now();
        {
            let mut state = self.state.borrow_mut();
            if !should_request(&state, now) {
                return;
            }
            state.requested_at = Some(now);
            state.attempts += 1;
        }
        cx.spawn(async move |weak, cx| {
            weak.update(cx, |app, cx| {
                app.load_statuses();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// The drawing inside one of the round buttons of the panel.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PanelGlyph {
    /// The pencil of the text status.
    Text,
    /// The camera of the photo status.
    Photo,
}

/// Draws the drawing of one of the round buttons of the panel.
///
/// The text status carries the pencil of the set of the icons. The photo
/// status carries a camera: the set of the icons has no camera (the `Video`
/// glyph is a camcorder), so the camera is drawn here.
fn render_panel_glyph(glyph: PanelGlyph, color: Hsla, background: Hsla, scale: f32) -> gpui::Div {
    let size = PANEL_BUTTON_ICON_SIZE * scale;
    match glyph {
        PanelGlyph::Text => div()
            .flex_none()
            .size(px(size))
            .flex()
            .items_center()
            .justify_center()
            .child(
                Icon::new(WhatfastIcon::Edit)
                    .with_size(px(size))
                    .text_color(color),
            ),
        PanelGlyph::Photo => render_camera(color, background, scale),
    }
}

/// Draws the camera of the button of the photo status.
///
/// The reference draws a camera of line: the body, the hump of the top and
/// the ring of the lens. The body is drawn after the hump, with the color of
/// the button, so it hides the bottom edge of the hump.
fn render_camera(color: Hsla, background: Hsla, scale: f32) -> gpui::Div {
    let width = 21. * scale;
    let height = 18. * scale;
    let body = 15. * scale;
    let top = height - body;
    let hump_width = 8. * scale;
    let hump_height = 4. * scale;
    let lens = 7.5 * scale;
    let stroke = px(1.4 * scale);
    div()
        .flex_none()
        .relative()
        .w(px(width))
        .h(px(height))
        .child(
            div()
                .absolute()
                .left(px((width - hump_width) * 0.5))
                .top(px(0.))
                .w(px(hump_width))
                .h(px(hump_height + top))
                .border(stroke)
                .border_color(color)
                .rounded_t(px(2. * scale)),
        )
        .child(
            div()
                .absolute()
                .left(px(0.))
                .top(px(top))
                .w(px(width))
                .h(px(body))
                .rounded(px(3. * scale))
                .border(stroke)
                .border_color(color)
                .bg(background)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .flex_none()
                        .size(px(lens))
                        .rounded_full()
                        .border(stroke)
                        .border_color(color),
                ),
        )
}

/// Paints the big drawing of the panel: the three arcs of the circle of the
/// states and the solid circle of the middle.
fn paint_status_glyph(
    bounds: Bounds<gpui::Pixels>,
    size: f32,
    stroke: f32,
    dot: f32,
    color: Hsla,
    window: &mut Window,
) {
    let center = bounds.center();
    let radius = (size - stroke) * 0.5;
    let mut start = PANEL_GLYPH_FIRST_ARC_DEGREES;
    for _ in 0..3 {
        let from = point_on_circle(&center, radius, start);
        let to = point_on_circle(&center, radius, start + PANEL_GLYPH_ARC_DEGREES);
        let mut builder = PathBuilder::stroke(px(stroke));
        builder.move_to(from);
        builder.arc_to(point(px(radius), px(radius)), px(0.), false, true, to);
        if let Ok(path) = builder.build() {
            window.paint_path(path, color);
        }
        // La punta redonda de cada arco: la referencia cierra los arcos con
        // una punta redonda, asi que cada extremo lleva el circulito de la
        // linea.
        paint_circle(window, from, stroke, color);
        paint_circle(window, to, stroke, color);
        start += PANEL_GLYPH_ARC_DEGREES + PANEL_GLYPH_GAP_DEGREES;
    }
    paint_circle(window, center, dot, color);
}

/// One point of a circle, in degrees from the top and turning to the right.
fn point_on_circle(
    center: &gpui::Point<gpui::Pixels>,
    radius: f32,
    degrees: f32,
) -> gpui::Point<gpui::Pixels> {
    let radians = degrees.to_radians();
    point(
        center.x + px(radius * radians.sin()),
        center.y - px(radius * radians.cos()),
    )
}

/// Paints a filled circle of the given side, centered on one point.
fn paint_circle(
    window: &mut Window,
    center: gpui::Point<gpui::Pixels>,
    diameter: f32,
    color: Hsla,
) {
    let half = diameter * 0.5;
    window.paint_quad(quad(
        Bounds::new(
            point(center.x - px(half), center.y - px(half)),
            gpui::size(px(diameter), px(diameter)),
        ),
        px(half),
        color,
        px(0.),
        color,
        gpui::BorderStyle::default(),
    ));
}

/// Paints the ring of the status of one contact.
///
/// A status that was seen carries a closed circle; a status that is new
/// carries the same circle cut in short dashes.
#[allow(clippy::too_many_arguments)]
fn paint_status_ring(
    bounds: Bounds<gpui::Pixels>,
    size: f32,
    thickness: f32,
    segments: &[StatusSegment],
    accent: Hsla,
    muted: Hsla,
    _scale: f32,
    window: &mut Window,
) {
    if segments.is_empty() {
        return;
    }
    let center = bounds.center();
    let radius = (size - thickness) * 0.5;

    // Cuando hay un solo estado, el anillo es continuo (sin cortes).
    if segments.len() == 1 {
        let color = if segments[0] == StatusSegment::Seen {
            muted
        } else {
            accent
        };
        let mut builder = PathBuilder::stroke(px(thickness));
        builder.move_to(point_on_circle(&center, radius, 0.));
        builder.arc_to(
            point(px(radius), px(radius)),
            px(0.),
            false,
            true,
            point_on_circle(&center, radius, 180.),
        );
        builder.arc_to(
            point(px(radius), px(radius)),
            px(0.),
            false,
            true,
            point_on_circle(&center, radius, 360.),
        );
        if let Ok(path) = builder.build() {
            window.paint_path(path, color);
        }
        return;
    }

    // Exactamente tantas rayitas como estados tenga el contacto.
    let count = segments.len();
    let gap_deg = if count <= 2 {
        8.0
    } else if count <= 4 {
        6.0
    } else if count <= 8 {
        5.0
    } else if count <= 15 {
        4.0
    } else if count <= 25 {
        3.0
    } else {
        (60.0 / count as f32).max(1.5)
    };
    let arc_deg = (360.0 - (count as f32) * gap_deg) / (count as f32);
    let mut current_angle = gap_deg * 0.5;

    for segment in segments {
        let color = if *segment == StatusSegment::Seen {
            muted
        } else {
            accent
        };
        let from = point_on_circle(&center, radius, current_angle);
        let to = point_on_circle(&center, radius, current_angle + arc_deg);
        let mut builder = PathBuilder::stroke(px(thickness));
        builder.move_to(from);
        let large_arc = arc_deg > 180.0;
        builder.arc_to(point(px(radius), px(radius)), px(0.), large_arc, true, to);
        if let Ok(path) = builder.build() {
            window.paint_path(path, color);
        }
        current_angle += arc_deg + gap_deg;
    }
}

/// Publishes a text status in the memory of the client.
///
/// port: `publishTextStatus` of the origin.
fn publish_text_status(
    app: &mut Whatfast,
    state: &Rc<RefCell<StatusStripState>>,
    text: &str,
    cx: &mut Context<Whatfast>,
) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }
    let chat_id = statuses_chat_id(app);
    let message = text_status_message(&chat_id, trimmed, now_ms());
    let color = state.borrow().text_color.clone();
    state.borrow_mut().colors.insert(message.id.clone(), color);
    let mut groups = app.store.statuses().to_vec();
    add_status_message(&mut groups, message);
    app.store.set_statuses(chat_id, groups);
    cx.notify();
}

/// Asks the user for a photo and publishes it as a status.
///
/// port: `publishPhotoStatus` of the origin. The photo stays in the memory
/// of the client: the linked device has no RPC for a status of the user.
pub(crate) fn choose_photo_status(window: &mut Window, cx: &mut Context<Whatfast>) {
    let selected = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(i18n::t("Choose a photo for your status").into()),
    });
    let view = cx.entity();
    cx.spawn_in(window, async move |_, window| {
        let Some(path) = selected
            .await
            .ok()
            .and_then(|result| result.ok())
            .flatten()
            .and_then(|paths| paths.into_iter().next())
        else {
            return;
        };
        window
            .update(|window, cx| {
                view.update(cx, |app, cx| {
                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.to_ascii_lowercase())
                        .unwrap_or_default();
                    if matches!(ext.as_str(), "mp4" | "mov" | "mkv" | "webm") {
                        let state = app.status_strip.state();
                        publish_video_status(app, &state, &path, cx);
                    } else {
                        app.open_media_editor(
                            path,
                            crate::app::MediaEditorTarget::Status,
                            window,
                            cx,
                        );
                    }
                });
            })
            .ok();
    })
    .detach();
}

/// Publishes a photo status with an optional caption / emojis in the memory of the client.
pub(crate) fn publish_photo_status_with_caption(
    app: &mut Whatfast,
    state: &Rc<RefCell<StatusStripState>>,
    path: &str,
    caption: &str,
    cx: &mut Context<Whatfast>,
) {
    let chat_id = statuses_chat_id(app);
    let message = photo_status_message_with_caption(&chat_id, path, caption, now_ms());
    let color = state.borrow().text_color.clone();
    state.borrow_mut().colors.insert(message.id.clone(), color);
    let mut groups = app.store.statuses().to_vec();
    add_status_message(&mut groups, message);
    app.store.set_statuses(chat_id, groups);
    cx.notify();
}

pub(crate) fn photo_status_message_with_caption(
    chat_id: &str,
    path: &str,
    caption: &str,
    timestamp_ms: i64,
) -> Message {
    Message {
        id: format!("local-status-{timestamp_ms}"),
        chat_id: chat_id.to_string(),
        sender_id: "me@s.whatsapp.net".to_string(),
        sender_name: "You".to_string(),
        from_me: true,
        timestamp_ms,
        status: MessageStatus::Sent as i32,
        content: Some(Content::Image(ImageContent {
            caption: caption.to_string(),
            mime_type: "image/jpeg".to_string(),
            local_path: path.to_string(),
            thumbnail_path: path.to_string(),
            ..Default::default()
        })),
        ..Default::default()
    }
}

pub(crate) fn publish_video_status(
    app: &mut Whatfast,
    state: &Rc<RefCell<StatusStripState>>,
    path: &std::path::Path,
    cx: &mut Context<Whatfast>,
) {
    let trimmed_path = trim_video_status_30s(path).unwrap_or_else(|| path.to_path_buf());
    let chat_id = statuses_chat_id(app);
    let ts = now_ms();
    let message = Message {
        id: format!("local-status-{ts}"),
        chat_id: chat_id.clone(),
        sender_id: "me@s.whatsapp.net".to_string(),
        sender_name: "You".to_string(),
        from_me: true,
        timestamp_ms: ts,
        status: MessageStatus::Sent as i32,
        content: Some(Content::Attachment(whatfast_protocol::AttachmentContent {
            kind: "video".to_string(),
            mime_type: "video/mp4".to_string(),
            file_name: trimmed_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("status.mp4")
                .to_string(),
            local_path: trimmed_path.to_string_lossy().into_owned(),
            ..Default::default()
        })),
        ..Default::default()
    };
    let color = state.borrow().text_color.clone();
    state.borrow_mut().colors.insert(message.id.clone(), color);
    let mut groups = app.store.statuses().to_vec();
    add_status_message(&mut groups, message);
    app.store.set_statuses(chat_id, groups);
    cx.notify();
}

fn trim_video_status_30s(path: &std::path::Path) -> Option<std::path::PathBuf> {
    let ffmpeg = crate::call_video::ffmpeg()?;
    let out = whatfast_model::paths::data_dir()
        .join("cache")
        .join(format!(
            "status-{}.mp4",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
        ));
    if let Some(parent) = out.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let ok = std::process::Command::new(ffmpeg)
        .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args(["-t", "30", "-c", "copy"])
        .arg(&out)
        .status()
        .is_ok_and(|s| s.success());
    if ok && out.is_file() { Some(out) } else { None }
}

/// Publishes a photo status in the memory of the client.
fn publish_photo_status(
    app: &mut Whatfast,
    state: &Rc<RefCell<StatusStripState>>,
    path: &str,
    cx: &mut Context<Whatfast>,
) {
    publish_photo_status_with_caption(app, state, path, "", cx);
}

/// The conversation that carries the statuses.
/// The group of the statuses of one chat, when the chat has one.
///
/// The sender of a status is a person, and the chat of that person carries the
/// same jid. A jid that the sidecar stored as a LID does not match the phone
/// one, so the number is the second chance.
pub(crate) fn group_of_chat<'a>(groups: &'a [StatusGroup], chat: &Chat) -> Option<&'a StatusGroup> {
    let phone = chat.phone_number.trim_start_matches('+');
    groups.iter().find(|group| {
        group.sender_id == chat.transport_jid
            || (!phone.is_empty() && group.sender_phone_number.trim_start_matches('+') == phone)
    })
}

/// Whether the chat has a status that the user did not open yet.
///
/// The list of chats draws the green circle of the photo with this.
pub(crate) fn has_unseen_status(app: &Whatfast, chat: &Chat) -> bool {
    let groups = app.store.statuses();
    let Some(group) = group_of_chat(groups, chat) else {
        return false;
    };
    has_unseen(&app.status_strip.state.borrow(), group)
}

/// Opens the viewer of the statuses of one chat, when the chat has one.
///
/// Returns whether a viewer was opened: a chat without a status keeps its own
/// click, which opens the conversation.
pub(crate) fn open_status_of(app: &mut Whatfast, chat: &Chat, cx: &mut Context<Whatfast>) -> bool {
    let (index, sender) = {
        let groups = app.store.statuses();
        let Some(group) = group_of_chat(groups, chat) else {
            return false;
        };
        let sender = group.sender_id.clone();
        let Some(index) = groups.iter().position(|other| other.sender_id == sender) else {
            return false;
        };
        (index, sender)
    };
    let state = app.status_strip.state.clone();
    open_viewer(app, &state, index, &sender, None, cx);
    true
}

/// The profile photo of the sender of a group of statuses.
///
/// The chat of that person already carries the photo that the list of chats
/// downloaded, so the strip shows it without asking the sidecar again.
pub(crate) fn sender_avatar(app: &Whatfast, group: &StatusGroup) -> String {
    if let Some(path) = app.store.participant_avatar_path(&group.sender_id) {
        return path.to_string();
    }
    let phone = group.sender_phone_number.trim_start_matches('+');
    app.store
        .chats
        .iter()
        .find(|chat| {
            chat.transport_jid == group.sender_id
                || (!phone.is_empty() && chat.phone_number.trim_start_matches('+') == phone)
        })
        .map(|chat| chat.avatar_path.clone())
        .unwrap_or_default()
}

/// The photo of a chat with the green circle of a status that was not seen.
///
/// The circle is dashed, like the one of the strip: the reference draws a new
/// status with dashes, and a chat without a status has no circle at all.
pub(crate) fn status_avatar(
    title: &str,
    avatar_path: &str,
    size: f32,
    is_group: bool,
    segments: Vec<StatusSegment>,
    cx: &mut Context<Whatfast>,
) -> gpui::Div {
    let accent = cx.theme().accent;
    let secondary = cx.theme().secondary;
    let muted = cx.theme().muted_foreground.opacity(0.4);
    // Las medidas del anillo del strip, llevadas al tamano de esta foto.
    let ratio = size / RING_SIZE;
    let thickness = RING_BORDER * ratio;
    let inner = size - 2. * thickness - 2. * PHOTO_GAP * ratio;
    div()
        .flex_shrink_0()
        .relative()
        .size(px(size))
        .rounded_full()
        .bg(secondary)
        .flex()
        .items_center()
        .justify_center()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    paint_status_ring(
                        bounds, size, thickness, &segments, accent, muted, ratio, window,
                    );
                },
            )
            .absolute()
            .inset(px(-RING_CLIP_PADDING)),
        )
        .child(avatar_element_of(
            title,
            avatar_path,
            px(inner),
            is_group,
            cx,
        ))
}

/// Sends the text of the composer as a reply to the status of the viewer.
///
/// WhatsApp sends the answer to the chat of the author, quoting the status:
/// the sidecar accepts a quote from another chat (`reply_to_chat_id`), so the
/// message arrives as a private message with the status above it.
///
/// Returns whether the text went out.
pub(crate) fn reply_to_the_open_status(
    app: &mut Whatfast,
    window: &mut Window,
    cx: &mut Context<Whatfast>,
) -> bool {
    let Some(viewer) = app.status_strip.viewer() else {
        return false;
    };
    let text = app.composer.read(cx).value().trim().to_string();
    if text.is_empty() {
        return false;
    }
    let (author, status_id, status_chat) = {
        let groups = app.store.statuses();
        let Some(group) = groups.get(viewer.group_index) else {
            // El grupo se fue mientras el visor estaba abierto (el autor lo
            // borró o el refresco lo quitó): el visor no se queda en negro.
            app.status_strip.state.borrow_mut().viewer = None;
            cx.notify();
            return false;
        };
        let Some(message) = group.messages.get(viewer.message_index) else {
            app.status_strip.state.borrow_mut().viewer = None;
            cx.notify();
            return false;
        };
        (
            group.sender_id.clone(),
            message.id.clone(),
            statuses_chat_id(app),
        )
    };
    // Un estado local no existe en el servidor: citarlo haría fallar el
    // envío. Se manda como texto normal a la conversación elegida.
    if author.is_empty() || author == "me@s.whatsapp.net" || status_id.starts_with("local-status-")
    {
        app.send_text(window, cx);
        return true;
    }
    if app.store.connection != ConnectionState::Connected {
        app.store.toast_error = Some(i18n::t("Reconnect to WhatsApp before sending").into());
        return false;
    }
    if let Err(error) = validate_text_message(&text) {
        app.store.toast_error = Some(error);
        return false;
    }
    app.store.toast_error = None;
    app.status_strip.state().borrow_mut().reply_active = false;
    app.composer
        .update(cx, |input, cx| input.set_value("", window, cx));
    app.request(
        rpc_request::Request::SendText(SendTextRequest {
            client_message_id: Uuid::new_v4().to_string(),
            chat_id: author.clone(),
            text,
            reply_to_message_id: status_id.clone(),
            mentioned_jids: Vec::new(),
            reply_to_chat_id: status_chat,
        }),
        PendingRequest::SendText {
            chat_id: author,
            draft_text: String::new(),
            reply_to_message_id: Some(status_id),
            mentions: Vec::new(),
            draft_id: None,
        },
    );
    true
}

pub(crate) fn statuses_chat_id(app: &Whatfast) -> String {
    let chat_id = app.store.statuses_chat_id();
    if chat_id.is_empty() {
        "status@broadcast".to_string()
    } else {
        chat_id.to_string()
    }
}

/// Whether the status shown in the viewer is a video.
///
/// A video keeps the viewer until the user moves: the step of three seconds
/// would cut it before it ends.
fn viewer_is_video(groups: &[StatusGroup], viewer: StatusViewer) -> bool {
    groups
        .get(viewer.group_index)
        .and_then(|group| group.messages.get(viewer.message_index))
        .is_some_and(|message| match &message.content {
            Some(Content::Attachment(attachment)) => crate::video::is_video(attachment),
            _ => false,
        })
}

/// Preloads the media (image or video) of the status that is currently shown in the viewer.
fn preload_viewer_media(app: &mut Whatfast, state: &Rc<RefCell<StatusStripState>>) {
    let viewer = state.borrow().viewer;
    let Some(viewer) = viewer else { return };
    let groups = app.store.statuses();
    let Some(group) = groups.get(viewer.group_index) else {
        return;
    };
    let Some(message) = group.messages.get(viewer.message_index) else {
        return;
    };
    match &message.content {
        Some(Content::Image(image)) => {
            if image.local_path.is_empty() || !app.store.media_exists(&image.local_path) {
                app.load_message_image(message.chat_id.clone(), message.id.clone());
            }
        }
        Some(Content::Attachment(attachment))
            if crate::video::is_video(attachment)
                && (attachment.local_path.is_empty()
                    || !app.store.media_exists(&attachment.local_path)) =>
        {
            app.load_message_attachment(message.chat_id.clone(), message.id.clone());
        }
        _ => {}
    }
}

/// Opens the viewer of the status of one group.
///
/// The group passes to be a seen status: its ring becomes solid.
fn open_viewer(
    app: &mut Whatfast,
    state: &Rc<RefCell<StatusStripState>>,
    group_index: usize,
    sender_id: &str,
    initial_message: Option<usize>,
    cx: &mut Context<Whatfast>,
) {
    let group = app.store.statuses().get(group_index);
    let newest = group.map(newest_status_ms).unwrap_or_default();
    let initial_message_index = initial_message.unwrap_or_else(|| {
        let inner = state.borrow();
        if let Some(group) = group {
            if let Some(last_seen) = inner.seen.get(sender_id) {
                // Abre en el primer estado no visto, o en 0 si ya vio todos
                group
                    .messages
                    .iter()
                    .position(|m| m.timestamp_ms > *last_seen)
                    .unwrap_or(0)
            } else {
                0
            }
        } else {
            0
        }
    });
    // The group may have changed between the quote and the click (a status
    // expired): the index has to point inside the list the viewer draws.
    let initial_message_index = group
        .map(|group| initial_message_index.min(group.messages.len().saturating_sub(1)))
        .unwrap_or(0);
    let generation = {
        let mut inner = state.borrow_mut();
        inner.generation += 1;
        inner.transition_id += 1;
        inner.transition_forward = true;
        inner.viewer = Some(StatusViewer {
            group_index,
            message_index: initial_message_index,
        });
        inner.reset_progress(Instant::now(), false);
        mark_seen(&mut inner, sender_id, newest);
        crate::status_seen::save(&inner.seen);
        inner.generation
    };
    // A video of another viewer must not keep playing under this one.
    app.stop_video();
    preload_viewer_media(app, state);
    cx.notify();
    spawn_advance(state, generation, cx);
}

/// Opens the viewer of the status that a quoted message answers.
///
/// A reply to a status lives in the direct chat, but the status itself lives
/// in the strip of the profile: this finds its group and its place there.
/// When the status expired, the row already says "Status unavailable".
pub(crate) fn open_status_message(
    app: &mut Whatfast,
    message_id: &str,
    cx: &mut Context<Whatfast>,
) {
    let found = {
        let groups = app.store.statuses();
        groups.iter().enumerate().find_map(|(group_index, group)| {
            group
                .messages
                .iter()
                .position(|message| message.id == message_id)
                .map(|message_index| (group_index, group.sender_id.clone(), message_index))
        })
    };
    let Some((group_index, sender_id, message_index)) = found else {
        app.store.toast_info = Some(i18n::t("Status unavailable").into());
        cx.notify();
        return;
    };
    let state = app.status_strip.state.clone();
    open_viewer(
        app,
        &state,
        group_index,
        &sender_id,
        Some(message_index),
        cx,
    );
}

/// Moves the viewer to the next or to the previous status.
pub(crate) fn move_viewer(
    app: &mut Whatfast,
    state: &Rc<RefCell<StatusStripState>>,
    forward: bool,
    groups: &[StatusGroup],
    cx: &mut Context<Whatfast>,
) {
    let mut inner = state.borrow_mut();
    let Some(mut viewer) = inner.viewer else {
        return;
    };
    let old_group = viewer.group_index;
    let moved = if forward {
        if advance_viewer(&mut viewer, groups) {
            inner.viewer = Some(viewer);
            true
        } else {
            inner.viewer = None;
            false
        }
    } else if previous_viewer(&mut viewer, groups) {
        inner.viewer = Some(viewer);
        true
    } else {
        false
    };
    if moved {
        inner.reply_active = false;
        if let Some(v) = inner.viewer
            && v.group_index != old_group
        {
            mark_viewer_group_seen(&mut inner, groups, v.group_index);
            inner.transition_id += 1;
            inner.transition_forward = forward;
        }
        app.stop_video();
    }
    if moved && inner.viewer.is_some() {
        inner.generation += 1;
        inner.reset_progress(Instant::now(), false);
        let generation = inner.generation;
        drop(inner);
        spawn_advance(state, generation, cx);
        preload_viewer_media(app, state);
    } else if inner.viewer.is_none() {
        inner.paused = false;
        inner.elapsed_ms = 0;
        inner.started_at = None;
    }
    cx.notify();
}

/// Toggles pause/resume on the open status viewer.
fn toggle_viewer_pause(
    _app: &Whatfast,
    state: &Rc<RefCell<StatusStripState>>,
    cx: &mut Context<Whatfast>,
) {
    let mut inner = state.borrow_mut();
    if inner.viewer.is_none() {
        return;
    }
    let now = Instant::now();
    if inner.paused {
        inner.resume_at(now);
    } else {
        inner.pause_at(now);
    }
    drop(inner);
    cx.notify();
}

/// The task that tracks elapsed time on the open status and advances when [`STATUS_STEP_MS`] elapses.
fn spawn_advance(
    state: &Rc<RefCell<StatusStripState>>,
    generation: u64,
    cx: &mut Context<Whatfast>,
) {
    let state = state.clone();
    cx.spawn(async move |weak, cx| {
        loop {
            Timer::after(Duration::from_millis(80)).await;
            let keep = weak.update(cx, |app, cx| {
                let mut inner = state.borrow_mut();
                if inner.generation != generation {
                    return false;
                }
                let Some(mut viewer) = inner.viewer else {
                    return false;
                };
                let groups = app.store.statuses();
                if viewer_is_video(groups, viewer) {
                    inner.started_at = None;
                    return true;
                }
                let effective_paused = inner.paused
                    || inner.reply_active
                    || !app.composer.read(cx).value().trim().is_empty()
                    || app.confirm_delete_status.is_some();
                let now = Instant::now();
                if effective_paused {
                    if let Some(started) = inner.started_at.take() {
                        let delta = now.saturating_duration_since(started).as_millis() as u64;
                        inner.elapsed_ms =
                            inner.elapsed_ms.saturating_add(delta).min(STATUS_STEP_MS);
                        cx.notify();
                    }
                    return true;
                }
                if inner.started_at.is_none() {
                    inner.started_at = Some(now);
                    inner.progress_anim_epoch = inner.progress_anim_epoch.wrapping_add(1);
                    cx.notify();
                    return true;
                }
                if inner.total_elapsed_ms(now) < STATUS_STEP_MS {
                    return true;
                }
                let old_group = viewer.group_index;
                if !advance_viewer(&mut viewer, groups) {
                    app.stop_video();
                    inner.viewer = None;
                    inner.paused = false;
                    inner.elapsed_ms = 0;
                    inner.started_at = None;
                    cx.notify();
                    return false;
                }
                if viewer.group_index != old_group {
                    mark_viewer_group_seen(&mut inner, groups, viewer.group_index);
                    inner.transition_id += 1;
                    inner.transition_forward = true;
                }
                app.stop_video();
                inner.viewer = Some(viewer);
                inner.reset_progress(now, false);
                drop(inner);
                preload_viewer_media(app, &state);
                cx.notify();
                true
            });
            match keep {
                Ok(true) => {}
                _ => break,
            }
        }
    })
    .detach();
}

/// What a status picture paints.
///
/// The tiny JPEG that comes inside the message is not only the preview of a
/// picture that has not been downloaded: it also stays under the downloaded
/// photo while the photo decodes. Without it the picture disappears for the
/// frames the decoder takes, which is the blink the statuses had.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StatusPicture {
    /// Nothing to paint: no file and no embedded preview.
    None,
    /// Only the JPEG that came inside the message.
    Thumbnail,
    /// Only the downloaded file, or a file with no embedded preview.
    Photo,
    /// The downloaded photo over its preview.
    ThumbnailUnderPhoto,
}

fn status_picture(path: Option<&str>, has_thumbnail: bool) -> StatusPicture {
    match (path.is_some(), has_thumbnail) {
        (true, true) => StatusPicture::ThumbnailUnderPhoto,
        (true, false) => StatusPicture::Photo,
        (false, true) => StatusPicture::Thumbnail,
        (false, false) => StatusPicture::None,
    }
}

/// The room one status has inside the viewer: the window minus the header,
/// the bar of the answer and the padding of the content.
///
/// It never goes below one pixel: a window smaller than the chrome still
/// gets a positive box the viewer can draw.
fn status_content_box(viewport_width: f32, viewport_height: f32, scale: f32) -> (f32, f32) {
    let width = viewport_width - 2.0 * VIEWER_CONTENT_PADDING * scale;
    let height = viewport_height - VIEWER_CHROME_HEIGHT * scale;
    (width.max(1.0), height.max(1.0))
}

/// The box one status photo takes on screen: its own size, capped to the
/// room of the viewer and never grown. `None` when the message did not carry
/// the size.
fn status_photo_box(
    width: u32,
    height: u32,
    scale: f32,
    content_width: f32,
    content_height: f32,
) -> Option<(f32, f32)> {
    if width == 0 || height == 0 {
        return None;
    }
    let max_width = (800.0 * scale).min(content_width).max(1.0);
    let max_height = (640.0 * scale).min(content_height).max(1.0);
    let width = width as f32;
    let height = height as f32;
    let factor = (max_width / width).min(max_height / height).min(1.0);
    Some((width * factor, height * factor))
}

/// One layer of a status picture: the file or its embedded preview.
fn status_picture_element(
    source: impl Into<gpui::ImageSource>,
    sized: bool,
    max_width: f32,
    max_height: f32,
) -> gpui::Img {
    let element = img(source).rounded_md().object_fit(ObjectFit::Contain);
    if sized {
        element.size_full()
    } else {
        element.max_h(px(max_height)).max_w(px(max_width))
    }
}

/// Draws the content of one message of a status.
fn render_message(
    app: &Whatfast,
    message: &Message,
    scale: f32,
    content_box: (f32, f32),
    cx: &mut Context<Whatfast>,
) -> gpui::Div {
    let (content_width, content_height) = content_box;
    // Un estado eliminado no se pinta, y menos con el aviso de que se borro:
    // el modelo ya lo saca de la lista, y esto cubre una lista vieja que lo
    // tenga. La pantalla queda vacia hasta que el visor avanza o se cierra.
    if message.revoked {
        return div();
    }
    // A status video is watched in the viewer with the player of the bubbles:
    // the file is downloaded on play and Media Foundation decodes the frames.
    if let Some(Content::Attachment(attachment)) = &message.content
        && crate::video::is_video(attachment)
    {
        let mut container =
            v_flex()
                .items_center()
                .justify_center()
                .child(app.render_status_video(
                    usize::MAX,
                    message,
                    attachment,
                    content_width,
                    content_height,
                    cx,
                ));
        if !attachment.caption.trim().is_empty() {
            container = container.child(
                div()
                    .mt_3()
                    .px_4()
                    .py_2()
                    .rounded_lg()
                    .bg(rgba(0x00000099))
                    .text_color(rgba(0xffffffff))
                    .text_size(px(15. * scale))
                    .text_center()
                    .max_w(px((600. * scale).min(content_width)))
                    .child(attachment.caption.clone()),
            );
        }
        return container;
    }
    if let Some(Content::Image(image)) = &message.content {
        let path = if !image.local_path.is_empty() && app.store.media_exists(&image.local_path) {
            Some(image.local_path.clone())
        } else if !image.thumbnail_path.is_empty() && app.store.media_exists(&image.thumbnail_path)
        {
            Some(image.thumbnail_path.clone())
        } else {
            None
        };
        // La miniatura embebida se queda debajo de la foto grande. Mientras
        // la foto se descarga y se decodifica, la vista pinta la miniatura y
        // no un hueco negro: ese hueco era el parpadeo de los estados.
        let thumbnail = (!image.jpeg_thumbnail.is_empty()).then(|| {
            std::sync::Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Jpeg,
                image.jpeg_thumbnail.clone(),
            ))
        });

        let picture = status_picture(path.as_deref(), thumbnail.is_some());
        let photo_box = status_photo_box(
            image.width,
            image.height,
            scale,
            content_width,
            content_height,
        );
        let rendered_img = match (picture, photo_box) {
            (StatusPicture::None, _) => div(),
            (StatusPicture::Thumbnail, Some((width, height))) => {
                let thumbnail = thumbnail.expect("the layer says there is a preview");
                div()
                    .w(px(width))
                    .h(px(height))
                    .child(status_picture_element(
                        thumbnail,
                        true,
                        content_width,
                        content_height,
                    ))
            }
            (StatusPicture::Thumbnail, None) => {
                let thumbnail = thumbnail.expect("the layer says there is a preview");
                div().child(status_picture_element(
                    thumbnail,
                    false,
                    content_width,
                    content_height,
                ))
            }
            (StatusPicture::Photo, Some((width, height))) => {
                let path = path.expect("the layer says there is a file");
                div()
                    .w(px(width))
                    .h(px(height))
                    .child(status_picture_element(
                        PathBuf::from(path),
                        true,
                        content_width,
                        content_height,
                    ))
            }
            (StatusPicture::Photo, None) => {
                let path = path.expect("the layer says there is a file");
                div().child(status_picture_element(
                    PathBuf::from(path),
                    false,
                    content_width,
                    content_height,
                ))
            }
            (StatusPicture::ThumbnailUnderPhoto, Some((width, height))) => {
                let path = path.expect("the layer says there is a file");
                let thumbnail = thumbnail.expect("the layer says there is a preview");
                div()
                    .relative()
                    .w(px(width))
                    .h(px(height))
                    .child(
                        status_picture_element(thumbnail, true, content_width, content_height)
                            .absolute()
                            .inset_0(),
                    )
                    .child(
                        status_picture_element(
                            PathBuf::from(path),
                            true,
                            content_width,
                            content_height,
                        )
                        .absolute()
                        .inset_0(),
                    )
            }
            (StatusPicture::ThumbnailUnderPhoto, None) => {
                // Sin las medidas no hay una caja comun para las dos capas:
                // se pinta la foto sola, como antes.
                let path = path.expect("the layer says there is a file");
                div().child(status_picture_element(
                    PathBuf::from(path),
                    false,
                    content_width,
                    content_height,
                ))
            }
        };

        let mut container = v_flex().items_center().justify_center().child(rendered_img);
        if !image.caption.trim().is_empty() {
            container = container.child(
                div()
                    .mt_3()
                    .px_4()
                    .py_2()
                    .rounded_lg()
                    .bg(rgba(0x00000099))
                    .text_color(rgba(0xffffffff))
                    .text_size(px(15. * scale))
                    .text_center()
                    .max_w(px((600. * scale).min(content_width)))
                    .child(image.caption.clone()),
            );
        }
        return container;
    }

    if let Some(Content::Attachment(attachment)) = &message.content
        && !attachment.local_path.is_empty()
        && app.store.media_exists(&attachment.local_path)
    {
        let mut container = v_flex().items_center().justify_center().child(
            img(PathBuf::from(&attachment.local_path))
                .max_h(px(content_height))
                .max_w(px(content_width))
                .rounded_md()
                .object_fit(ObjectFit::Contain),
        );
        if !attachment.caption.trim().is_empty() {
            container = container.child(
                div()
                    .mt_3()
                    .px_4()
                    .py_2()
                    .rounded_lg()
                    .bg(rgba(0x00000099))
                    .text_color(rgba(0xffffffff))
                    .text_size(px(15. * scale))
                    .text_center()
                    .max_w(px((600. * scale).min(content_width)))
                    .child(attachment.caption.clone()),
            );
        }
        return container;
    }

    if let Some(path) = message_image_path(message)
        && app.store.media_exists(&path)
    {
        return v_flex().items_center().justify_center().child(
            img(PathBuf::from(path))
                .max_h(px(content_height))
                .max_w(px(content_width))
                .rounded_md()
                .object_fit(ObjectFit::Contain),
        );
    }

    let text = message_text(message);
    // El texto lleva un ancho definido y el bloque de adentro lo llena: con
    // solo un tope, el texto centrado se quedaba con su ancho maximo y se
    // salia del visor en una ventana angosta.
    let text_width = (680. * scale).min(content_width);
    v_flex()
        .w(px(text_width))
        .items_center()
        .justify_center()
        .px_6()
        .py_4()
        .child(
            div()
                .w_full()
                .text_size(px(26. * scale))
                .line_height(px(36. * scale))
                .font_weight(FontWeight::BOLD)
                .text_color(rgba(0xffffffff))
                .text_center()
                .child(text.to_string()),
        )
}
