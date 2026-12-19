//! The drawing of the Whatfast client.
//!
//! port: taken from the origin's `desktop/src/main.rs`. Every `render_*`
//! method of the GPUI client lives here, with the same colours, sizes,
//! spacing, texts and behaviour: the origin is the visual and functional
//! reference, this file is its translation.
//!
//! The state lives in `app.rs` (the other half of the origin's `main.rs`),
//! the free helpers of the drawing in `helpers.rs`.

pub(crate) use std::collections::HashSet;
pub(crate) use std::ops::Range;
pub(crate) use std::path::PathBuf;
pub(crate) use std::rc::Rc;
pub(crate) use std::sync::Arc;

pub(crate) use gpui::prelude::FluentBuilder as _;
pub(crate) use gpui::{
    ClickEvent, Context, CursorStyle, ElementId, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ModifiersChangedEvent, MouseButton,
    MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement as _, Pixels, Render, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, canvas,
    div, img, point, px, relative, rgb, rgba, size, uniform_list,
};
pub(crate) use gpui_component::{
    ActiveTheme as _, Colorize as _, Disableable as _, Icon, IconName, IconNamed as _,
    Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    scroll::{ScrollableElement as _, ScrollbarAxis},
    slider::Slider,
    switch::Switch,
    text::{TextView, TextViewStyle},
    tooltip::Tooltip,
    v_flex, v_virtual_list,
};
pub(crate) use qrcode::QrCode;
pub(crate) use whatfast_core::theme::{Theme as AppTheme, ThemeAppearance, ThemeToken};
pub(crate) use whatfast_i18n as i18n;
pub(crate) use whatfast_model::settings::{ChatBackground, Density};
// The origin's `crate::proto` is now the protocol crate: the same types, with
// the same names, at the root of the crate.
pub(crate) use whatfast_protocol as proto;

pub(crate) use crate::attachments;
pub(crate) use crate::icons::WhatfastIcon;
pub(crate) use crate::local_time::local_offset_minutes;

pub(crate) use whatfast_model::emoji_picker::EmojiCategory;
pub(crate) use whatfast_model::geom;
pub(crate) use whatfast_model::model::{
    ChatFilter, Screen, image_row_path, image_viewer_path, reaction_counts, reaction_sender_detail,
    reaction_sender_name,
};

pub(crate) use crate::app::{
    ACCENT_SWATCHES, ChatContextAction, ChatMenuAction, ConfirmDeleteMessage, CyclePaneFocus,
    CyclePaneFocusReverse, CycleRecentChat, CycleRecentChatReverse, DARK_GREEN, EMOJI_COLUMNS,
    EmojiTarget, EscapeAction, FocusComposerAction, FocusSearch, FocusZone, LockAppAction,
    MAX_UI_SCALE, MIN_UI_SCALE, OpenCommandPalette, OpenDevStats, OpenQuickAsk, OpenSettingsAction,
    PANEL, PageDownMessages, PageUpMessages, PanelTab, ParticipantMenu, PinDialogMode,
    ScrollSurface, ScrollToBottomAction, ScrollToTopAction, SearchResultRow, SelectNextChat,
    SelectPreviousChat, ToggleAgents, ToggleArchived, ToggleChannels, ToggleShortcutsHelp,
    ToggleStates, UI_SCALE_STEP, UpdatePhase, Whatfast, ZAP_PHOTO_MS, ZapMediaKind, ZoomInAction,
    ZoomOutAction, ZoomResetAction, zap_active_at, zap_expired_at, zap_expires_at_ms, zap_now_ms,
    zap_remaining_label, zap_viewer_expiry_label,
};
pub(crate) use crate::emoji_recent;
pub(crate) use crate::helpers::{
    StatusGlyph, avatar_element, avatar_element_of, connection_label, format_disappearing_timer,
    format_epoch_date, format_epoch_date_numeric, identity_hue, image_needs_download,
    image_render_size, image_source_candidates, message_preview, message_status_glyph, one_line,
    qr_canvas,
};
pub(crate) use crate::message_actions::MessageAction;
pub(crate) use crate::navrail::SidebarView;
pub(crate) use crate::rpc::PendingRequest;
pub(crate) use crate::sounds::{Builtin as BuiltinSound, Choice as SoundChoice, SoundEvent};
pub(crate) use crate::text::{
    is_safe_web_url, link_preview_host, mention_display_name, split_url_token,
};
pub(crate) use crate::tokens;
pub(crate) use crate::ubicaciones;

// Las secciones del dibujo. Los metodos siguen siendo de `Whatfast`: cada
// archivo abre su propio `impl` y los llama por `self`.
mod album;
mod chat_info;
mod conversation;
mod measure;
mod message;
mod overlays;
mod settings;
mod sidebar;
mod viewers;
mod zaps;

pub(crate) use zaps::{zap_is_active_visual, zap_pile_height};

/// Ancho maximo de la burbuja de un album, antes de la escala.
const ALBUM_MAX_WIDTH: f32 = 336.;
/// Hueco entre celdas de la rejilla de un album, antes de la escala.
const ALBUM_GAP: f32 = 3.;
/// Alto de la celda ancha de un album de tres fotos.
const ALBUM_THREE_TOP: f32 = 172.;
/// Alto de cada celda de la fila de abajo de un album de tres fotos.
const ALBUM_THREE_BOTTOM: f32 = 136.;
/// Alto de cada celda de un album de cuatro o mas fotos.
const ALBUM_FOUR_CELL: f32 = 156.;

/// Una fila de la lista virtual de la conversacion.
///
/// Una foto suelta ocupa su fila, igual que antes. Tres o mas fotos
/// consecutivas del mismo remitente se juntan en una sola burbuja con
/// rejilla: cada foto conserva su id, sus reacciones y su descarga, solo
/// cambia el dibujo.
#[derive(Clone, Debug)]
pub(crate) enum ChatDisplayRow {
    Single(usize),
    PhotoAlbum {
        indices: Vec<usize>,
    },
    /// Dos o mas Zaps activos seguidos del mismo remitente, apilados.
    ZapPile {
        indices: Vec<usize>,
    },
}

impl ChatDisplayRow {
    /// El indice del primer mensaje de la fila: manda la fecha y el cluster.
    pub(crate) fn first_message_index(&self) -> usize {
        match self {
            Self::Single(index) => *index,
            Self::PhotoAlbum { indices } | Self::ZapPile { indices } => indices[0],
        }
    }

    /// Si la fila contiene el mensaje con ese id.
    pub(crate) fn matches_id(&self, messages: &[proto::Message], message_id: &str) -> bool {
        match self {
            Self::Single(index) => messages
                .get(*index)
                .is_some_and(|message| message.id == message_id),
            Self::PhotoAlbum { indices } | Self::ZapPile { indices } => {
                indices.iter().any(|&index| {
                    messages
                        .get(index)
                        .is_some_and(|message| message.id == message_id)
                })
            }
        }
    }

    /// El numero de mensajes de la fila: uno en una burbuja suelta.
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Single(_) => 1,
            Self::PhotoAlbum { indices } | Self::ZapPile { indices } => indices.len(),
        }
    }
}

/// El epigrafe que cuenta como unico titulo del album.
fn album_caption(message: &proto::Message) -> &str {
    attachments::bubble_text(message)
}

/// Si el mensaje puede entrar en un album de fotos.
fn is_album_photo(message: &proto::Message) -> bool {
    !message.revoked
        && !message.is_zap
        && !is_view_once_message(message)
        && matches!(
            &message.content,
            Some(proto::message::Content::Image(image)) if !image.sticker
        )
}

/// Si una foto puede seguir a la anterior en el mismo album.
fn album_continues(messages: &[proto::Message], previous: usize, current: usize) -> bool {
    current > 0 && previous + 1 == current && !starts_cluster(messages, current)
}

/// Si el mensaje es el contenedor de un album del historial.
///
/// WhatsApp manda un `albumMessage` ("Album (N items)") y las fotos como
/// mensajes aparte: el contenedor no se dibuja, igual que en el telefono. La
/// fila solo se oculta cuando sus fotos llegaron; si no, queda como aviso.
fn is_album_placeholder(message: &proto::Message) -> bool {
    matches!(
        message.content.as_ref(),
        Some(proto::message::Content::Unsupported(unsupported))
            if unsupported.type_name == "album"
    )
}

/// Si el contenedor tiene al menos una foto cerca en el tiempo.
fn album_placeholder_has_children(messages: &[proto::Message], index: usize) -> bool {
    let Some(album) = messages.get(index) else {
        return false;
    };
    let is_child = |candidate: &proto::Message| {
        candidate.from_me == album.from_me
            && (album.from_me || candidate.sender_id == album.sender_id)
            && match candidate.content.as_ref() {
                Some(proto::message::Content::Image(image)) => !image.sticker,
                Some(proto::message::Content::Attachment(attachment)) => attachment.kind == "video",
                _ => false,
            }
    };
    // Los mensajes estan ordenados por fecha: la busqueda se corta al salir
    // de la ventana en la que WhatsApp entrega las fotos del album.
    const WINDOW_MS: i64 = 15_000;
    let mut cursor = index + 1;
    while let Some(candidate) = messages.get(cursor) {
        if candidate.timestamp_ms - album.timestamp_ms > WINDOW_MS {
            break;
        }
        if is_child(candidate) {
            return true;
        }
        cursor += 1;
    }
    let mut cursor = index;
    while let Some(previous) = cursor.checked_sub(1).and_then(|at| messages.get(at)) {
        cursor -= 1;
        if album.timestamp_ms - previous.timestamp_ms > WINDOW_MS {
            break;
        }
        if is_child(previous) {
            return true;
        }
    }
    false
}

/// Whether the message answers one of the statuses of the profile.
///
/// A status reply lives in the direct chat, but its quote names the special
/// conversation: without this the bubble only said "Message unavailable".
fn answers_a_status(message: &proto::Message, statuses_chat_id: &str) -> bool {
    !message.reply_to_message_id.is_empty()
        && (message.reply_to_chat_id == "status@broadcast"
            || (!statuses_chat_id.is_empty() && message.reply_to_chat_id == statuses_chat_id))
}

/// The status a reply names, when the strip of the profile still has it.
fn status_message<'a>(
    groups: &'a [proto::StatusGroup],
    message_id: &str,
) -> Option<&'a proto::Message> {
    groups
        .iter()
        .flat_map(|group| group.messages.iter())
        .find(|message| message.id == message_id)
}

/// The line under the "Status" header of a quoted status.
///
/// The caption when the status has one; otherwise the kind, so a reply to a
/// photo does not say the generic "Media message".
fn status_preview(message: &proto::Message) -> String {
    let generic = message_preview(message);
    if generic != i18n::t("Media message") {
        return generic;
    }
    match message.content.as_ref() {
        Some(proto::message::Content::Image(_)) => i18n::t("Photo").to_string(),
        Some(proto::message::Content::Attachment(attachment)) if attachment.kind == "video" => {
            i18n::t("Video").to_string()
        }
        Some(proto::message::Content::Attachment(attachment)) if attachment.kind == "audio" => {
            if attachment.voice_note {
                i18n::t("Voice message").to_string()
            } else {
                i18n::t("Audio").to_string()
            }
        }
        Some(proto::message::Content::Attachment(_)) => i18n::t("Document").to_string(),
        _ => generic,
    }
}

/// El lado de una foto de la respuesta de un bot.
///
/// Las fotos entran en el ancho del texto y dejan un hueco chico entre una y
/// la siguiente: la medida y la vista usan el mismo numero.
pub(crate) fn bot_pictures_side(count: usize, width: Pixels, scale: f32) -> Pixels {
    let count = count.clamp(1, 3) as f32;
    let gap = 4. * scale;
    ((width - px(gap * (count - 1.))) / count).max(px(40. * scale))
}

/// The small picture of a quoted message: the downloaded file when it is on
/// the disk, the JPEG that came with the message otherwise. A status that was
/// never opened still carries that thumbnail.
fn reply_thumbnail(
    store: &whatfast_model::model::Store,
    target: &proto::Message,
    edge: f32,
) -> Option<gpui::AnyElement> {
    let (path, jpeg) = match target.content.as_ref() {
        Some(proto::message::Content::Image(image)) => {
            let row = image_row_path(image);
            let viewer = image_viewer_path(image);
            let path = image_source_candidates(image, row, viewer)
                .into_iter()
                .find(|path| !path.is_empty() && store.media_exists(path))
                .map(PathBuf::from);
            (path, image.jpeg_thumbnail.as_slice())
        }
        Some(proto::message::Content::Attachment(attachment)) => {
            let path = (attachment.kind == "image"
                && !attachment.local_path.is_empty()
                && store.media_exists(&attachment.local_path))
            .then(|| PathBuf::from(&attachment.local_path));
            (path, &[][..])
        }
        _ => return None,
    };
    if let Some(path) = path {
        return Some(
            img(path)
                .size(px(edge))
                .flex_none()
                .rounded_sm()
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
        );
    }
    if jpeg.is_empty() {
        return None;
    }
    Some(
        img(Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Jpeg,
            jpeg.to_vec(),
        )))
        .size(px(edge))
        .flex_none()
        .rounded_sm()
        .object_fit(ObjectFit::Cover)
        .into_any_element(),
    )
}

/// Proyecta los mensajes en filas de la lista virtual.
///
/// Solo agrupa cuando hay tres fotos o mas: una o dos fotos consecutivas se
/// dibujan como burbujas sueltas, igual que en WhatsApp. La cadena se corta
/// con un cambio de remitente, de dia, con una cita propia o con un segundo
/// epigrafe distinto.
pub(crate) fn photo_albums(messages: &[proto::Message]) -> Vec<ChatDisplayRow> {
    let mut rows = Vec::with_capacity(messages.len());
    let mut index = 0;
    let now = zap_now_ms();
    while index < messages.len() {
        // Los Zaps activos del mismo remitente se apilan en una sola burbuja:
        // el visor los recorre como una historia. Los vencidos se quedan
        // sueltos para que digan "Zap vencido" en su propia burbuja.
        if zap_is_active_visual(&messages[index], now) {
            let first = &messages[index];
            let from_me = first.from_me;
            let sender_id = first.sender_id.clone();
            let mut run = vec![index];
            let mut cursor = index + 1;
            while cursor < messages.len() {
                let candidate = &messages[cursor];
                if !zap_is_active_visual(candidate, now)
                    || candidate.from_me != from_me
                    || (!from_me && candidate.sender_id != sender_id)
                    || starts_a_day(messages, cursor)
                {
                    break;
                }
                run.push(cursor);
                cursor += 1;
            }
            let run_len = run.len();
            if run_len >= 2 {
                rows.push(ChatDisplayRow::ZapPile { indices: run });
            } else {
                rows.push(ChatDisplayRow::Single(index));
            }
            index += run_len;
            continue;
        }
        if !is_album_photo(&messages[index]) {
            // The container of an album is not a bubble: its photos are the
            // message. Hiding it also keeps its row under the photos instead
            // of above them.
            if is_album_placeholder(&messages[index])
                && album_placeholder_has_children(messages, index)
            {
                index += 1;
                continue;
            }
            rows.push(ChatDisplayRow::Single(index));
            index += 1;
            continue;
        }
        let mut run = vec![index];
        let mut caption = album_caption(&messages[index]);
        let mut cursor = index + 1;
        while cursor < messages.len()
            && is_album_photo(&messages[cursor])
            && album_continues(messages, run[run.len() - 1], cursor)
            && messages[cursor].reply_to_message_id.is_empty()
        {
            let candidate = album_caption(&messages[cursor]);
            if !candidate.is_empty() && !caption.is_empty() && candidate != caption {
                break;
            }
            if !candidate.is_empty() && caption.is_empty() {
                caption = candidate;
            }
            run.push(cursor);
            cursor += 1;
        }
        let run_len = run.len();
        if run_len >= 3 {
            rows.push(ChatDisplayRow::PhotoAlbum { indices: run });
        } else {
            for message_index in run {
                rows.push(ChatDisplayRow::Single(message_index));
            }
        }
        index += run_len;
    }
    rows
}

/// La fila de la lista virtual donde esta un mensaje.
pub(crate) fn display_index_for_message(
    messages: &[proto::Message],
    message_id: &str,
) -> Option<usize> {
    photo_albums(messages)
        .iter()
        .position(|row| row.matches_id(messages, message_id))
}

/// Los ids de las fotos del album al que pertenece un mensaje.
pub(crate) fn album_ids_for_message(messages: &[proto::Message], message_id: &str) -> Vec<String> {
    photo_albums(messages)
        .iter()
        .find(|row| row.matches_id(messages, message_id))
        .map(|row| match row {
            ChatDisplayRow::Single(index) => messages
                .get(*index)
                .map(|message| vec![message.id.clone()])
                .unwrap_or_default(),
            ChatDisplayRow::PhotoAlbum { indices } | ChatDisplayRow::ZapPile { indices } => indices
                .iter()
                .filter_map(|&index| messages.get(index).map(|message| message.id.clone()))
                .collect(),
        })
        .unwrap_or_default()
}

/// El alto de la fila del pie del album. Un `Button::small()` mide 24 px y la
/// fila le deja un poco de aire: con 18 px el boton se recortaba.
const ALBUM_FOOTER_HEIGHT: f32 = 28.;
/// El alto de la rejilla de un album, antes de la escala.
fn album_grid_height(count: usize, scale: f32) -> Pixels {
    if count == 3 {
        px((ALBUM_THREE_TOP + ALBUM_GAP + ALBUM_THREE_BOTTOM) * scale)
    } else {
        px((ALBUM_FOUR_CELL * 2. + ALBUM_GAP) * scale)
    }
}

/// Una reaccion agregada de todas las fotos del album.
#[derive(Clone)]
struct AlbumReaction {
    emoji: String,
    count: usize,
    from_me: bool,
    message_id: String,
}

/// Suma las reacciones de todas las fotos del album por emoji.
fn album_reactions(messages: &[proto::Message], indices: &[usize]) -> Vec<AlbumReaction> {
    let mut reactions: Vec<AlbumReaction> = Vec::new();
    for &index in indices {
        let Some(message) = messages.get(index) else {
            continue;
        };
        for count in reaction_counts(message) {
            if let Some(existing) = reactions.iter_mut().find(|item| item.emoji == count.emoji) {
                existing.count += count.count;
                existing.from_me |= count.from_me;
            } else {
                reactions.push(AlbumReaction {
                    emoji: count.emoji.to_string(),
                    count: count.count,
                    from_me: count.from_me,
                    message_id: message.id.clone(),
                });
            }
        }
    }
    reactions
}

/// One entry of the menu of a row of the list of conversations.
enum ChatContextEntry {
    /// An action of the menu, with its text and its icon.
    Item(Box<(ChatContextAction, SharedString, Icon)>),
    /// The line that separates two groups of actions.
    Separator,
}

/// One entry of the menu of the options of a conversation.
enum ChatMenuEntry {
    /// A row of the menu: the action is `None` when the app can not do it.
    Item(Box<(Option<ChatMenuAction>, SharedString, Icon)>),
}

/// The state of the menu of the filters of the column of chats.
///
/// The state of the application lives in `app.rs`; this one belongs to the
/// menu of the filters, which is drawn here, so it is a global of GPUPI: the
/// menu is a thing of the interface, not of the application.
#[derive(Default)]
struct ChatFilterMenu {
    /// Whether the menu is open.
    open: bool,
    /// Where the pointer was when the menu opened.
    position: gpui::Point<Pixels>,
}

impl gpui::Global for ChatFilterMenu {}

/// The height of a line of text, as a multiple of the size of its font.
///
/// The font of the system, que es el que usa la aplicacion, pide esta
/// altura para su linea: la columna de la derecha de una fila de
/// conversaciones (la hora y los dibujitos) tiene que alinearse con las dos
/// lineas del texto, asi que sus dos lineas usan esta altura.
const LINE_HEIGHT: f32 = 1.53;

/// The size of the preview of a conversation, as a multiple of the size of
/// the font of the interface (the same that `text_sm` puts).
const PREVIEW_FONT_RATIO: f32 = 0.875;

/// Un mensaje de visualizacion unica: el backend manda el tipo de contenido
/// con `view_once` y sin la foto ni el texto.
/// La foto de un mensaje, con lo que el visor necesita para el encabezado y
/// el carrusel. Responde `None` cuando el mensaje no es una foto o cuando el
/// archivo no esta en el disco: el visor no puede mostrar lo que no tiene.
pub(crate) fn viewer_item(
    store: &whatfast_model::model::Store,
    message: &proto::Message,
) -> Option<crate::app::ViewerItem> {
    // Los Zaps tienen su propio visor: el carrusel de fotos no los mezcla.
    if message.is_zap {
        return None;
    }
    let Some(proto::message::Content::Image(image)) = message.content.as_ref() else {
        return None;
    };
    let row_path = image_row_path(image);
    let viewer_path = image_viewer_path(image);
    // El visor abre el archivo entero cuando esta en el disco: el thumbnail
    // se ve borroso a pantalla completa. Si no esta, muestra el mismo archivo
    // que la burbuja pinta. La presencia la resolvio el modelo, no este frame.
    let path = if store.media_exists(viewer_path) {
        viewer_path.to_string()
    } else {
        image_source_candidates(image, row_path, viewer_path)
            .into_iter()
            .find(|path| !path.is_empty() && store.media_exists(path))?
            .to_string()
    };
    Some(crate::app::ViewerItem {
        message_id: message.id.clone(),
        path,
        caption: image.caption.clone(),
        sticker: image.sticker,
        width: image.width,
        height: image.height,
        from_me: message.from_me,
        sender_name: message.sender_name.trim().to_string(),
        sender_avatar: message.sender_avatar_path.clone(),
        timestamp_ms: message.timestamp_ms,
    })
}

pub(crate) fn is_view_once_message(message: &proto::Message) -> bool {
    matches!(
        message.content.as_ref(),
        Some(proto::message::Content::Unsupported(unsupported))
            if unsupported.type_name == "view_once"
    )
}

/// Whether the message begins a new cluster from a sender.
fn starts_cluster(messages: &[proto::Message], index: usize) -> bool {
    if index == 0 {
        return true;
    }
    if starts_a_day(messages, index) {
        return true;
    }
    let Some(message) = messages.get(index) else {
        return true;
    };
    let Some(previous) = messages.get(index - 1) else {
        return true;
    };
    if message.from_me != previous.from_me {
        return true;
    }
    if !message.from_me && message.sender_id != previous.sender_id {
        return true;
    }
    (message.timestamp_ms - previous.timestamp_ms).abs() > 60_000
}

/// Whether the message is the first one of its day.
fn starts_a_day(messages: &[proto::Message], index: usize) -> bool {
    let Some(message) = messages.get(index) else {
        return false;
    };
    if message.timestamp_ms == 0 {
        return false;
    }
    let key = message_day_key(message.timestamp_ms);
    match index
        .checked_sub(1)
        .and_then(|previous| messages.get(previous))
    {
        Some(previous) if previous.timestamp_ms != 0 => {
            message_day_key(previous.timestamp_ms) != key
        }
        _ => true,
    }
}

impl Render for Whatfast {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // El panel de los emojis se cerro: la proxima apertura ya puede
        // mostrar el orden nuevo de los recientes.
        if self.emoji_target.is_none() {
            crate::emoji_recent::release();
        }
        let content = match self.store.screen {
            Screen::Starting => self.render_center_with_recovery(
                i18n::t("Starting Whatfast"),
                i18n::t("Connecting to the local WhatsApp backend"),
                false,
                cx,
            ),
            Screen::Pairing => self.render_pairing(cx),
            Screen::Syncing => self.render_center(
                i18n::t("Syncing your chats"),
                i18n::t_args(
                    "{chats} chats · {messages} messages",
                    &[
                        ("chats", &self.store.sync_chats.to_string()),
                        ("messages", &self.store.sync_messages.to_string()),
                    ],
                ),
            ),
            Screen::Chats => self.render_chats(window, cx),
            Screen::Fatal => self.render_center_with_recovery(
                i18n::t("Whatfast needs attention"),
                self.store
                    .fatal_error
                    .clone()
                    .unwrap_or_else(|| i18n::t("Unknown backend error").into()),
                true,
                cx,
            ),
        };
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            // El cache de las imagenes vive en la raiz: todo lo que se pinta
            // debajo comparte el presupuesto y los stickers animados se
            // descartan cuando dejan de verse.
            .image_cache(self.images.clone())
            // El emoji que la fuente de la interfaz no tiene se pinta con la
            // del telefono: el corazon, la carita y la bandera son los de
            // WhatsApp, no los de Windows.
            .font(gpui::Font {
                fallbacks: Some(gpui::FontFallbacks::from_fonts(vec![
                    crate::emoji_font::family().to_string(),
                ])),
                ..Default::default()
            })
            .track_focus(&self.focus_handle)
            // Any pointer movement counts as activity for the auto lock.
            .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, _| {
                this.last_activity = std::time::Instant::now();
            }))
            .on_action(cx.listener(|this, _: &CycleRecentChat, window, cx| {
                this.cycle_recent_chat(false, window, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CycleRecentChatReverse, window, cx| {
                this.cycle_recent_chat(true, window, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleStates, window, cx| {
                this.open_states(window, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleChannels, window, cx| {
                this.open_channels(window, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleArchived, window, cx| {
                this.open_archived(window, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleAgents, window, cx| {
                this.open_agents(window, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                this.focus_search(window, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OpenQuickAsk, window, cx| {
                this.open_quick_ask(window, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &EscapeAction, window, cx| {
                this.handle_escape(window, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ScrollToBottomAction, window, cx| {
                this.jump_to_bottom(window, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ScrollToTopAction, _window, cx| {
                this.load_older_messages();
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &PageUpMessages, _window, cx| {
                this.page_messages(false);
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &PageDownMessages, _window, cx| {
                this.page_messages(true);
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SelectPreviousChat, window, cx| {
                this.select_adjacent_chat(false, window, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SelectNextChat, window, cx| {
                this.select_adjacent_chat(true, window, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OpenSettingsAction, window, cx| {
                this.toggle_settings(window, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OpenDevStats, _, cx| {
                this.toggle_dev_stats(cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &OpenCommandPalette, window, cx| {
                this.toggle_command_palette(window, cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &LockAppAction, _, cx| {
                this.lock_now(cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &CyclePaneFocus, window, cx| {
                this.cycle_pane_focus(false, window, cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &CyclePaneFocusReverse, window, cx| {
                this.cycle_pane_focus(true, window, cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &ZoomInAction, window, cx| {
                this.adjust_ui_scale(UI_SCALE_STEP, window, cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &ZoomOutAction, window, cx| {
                this.adjust_ui_scale(-UI_SCALE_STEP, window, cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &ZoomResetAction, window, cx| {
                this.set_ui_scale(1.0, window, cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &ToggleShortcutsHelp, _, cx| {
                this.show_shortcuts_help = !this.show_shortcuts_help;
                cx.stop_propagation();
                cx.notify();
            }))
            .on_drop::<gpui::ExternalPaths>(cx.listener(
                |this, paths: &gpui::ExternalPaths, window, cx| {
                    this.handle_dropped_paths(paths.paths(), window, cx);
                    cx.stop_propagation();
                },
            ))
            .on_action(cx.listener(|this, _: &FocusComposerAction, window, cx| {
                if this.store.selected_chat_id.is_some() {
                    this.composer
                        .update(cx, |input, cx| input.focus(window, cx));
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .on_modifiers_changed(
                cx.listener(|this, event: &ModifiersChangedEvent, window, cx| {
                    if this.chat_switcher.is_some() && !event.modifiers.control {
                        this.commit_chat_switcher(window, cx);
                        cx.notify();
                    }
                }),
            )
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                // La pantalla de bloqueo se queda con las teclas: los digitos
                // no llegan a la conversacion que hay detras.
                if this.locked {
                    this.lock_key(&event.keystroke.key, cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                this.last_activity = std::time::Instant::now();
                if this.show_shortcuts_help && event.keystroke.key == "escape" {
                    this.show_shortcuts_help = false;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.command_palette.open {
                    match event.keystroke.key.as_str() {
                        "down" | "arrowdown" => {
                            this.move_palette_selection(true);
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        "up" | "arrowup" => {
                            this.move_palette_selection(false);
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        "enter" => {
                            this.execute_selected_palette_match(cx);
                            cx.stop_propagation();
                            return;
                        }
                        "escape" => {
                            this.command_palette.open = false;
                            this.focus_handle.focus(window, cx);
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        _ => {}
                    }
                }
                // El menu de la fila se cierra con la tecla de escape.
                if this.chat_context_menu.is_some() && event.keystroke.key == "escape" {
                    this.chat_context_menu = None;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                // La ficha del miembro de un grupo tambien.
                if this.participant_menu.is_some() && event.keystroke.key == "escape" {
                    this.participant_menu = None;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                // El menu "⋮" de la conversacion tambien.
                if this.chat_menu.is_some() && event.keystroke.key == "escape" {
                    this.chat_menu = None;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                // El composer de encuestas se cierra con escape, igual que el
                // resto de las capas que flotan sobre la conversacion.
                if this.poll_composer.is_some() && event.keystroke.key == "escape" {
                    this.poll_composer = None;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                // El menu del mensaje tambien (y soporta navegacion por teclado).
                if let Some(menu) = this.message_menu.clone() {
                    match event.keystroke.key.as_str() {
                        "escape" => {
                            this.message_menu = None;
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        "down" | "arrowdown" => {
                            menu.update(cx, |m, _| m.move_highlight(true));
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        "up" | "arrowup" => {
                            menu.update(cx, |m, _| m.move_highlight(false));
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        "enter" | "space" => {
                            let activated =
                                menu.update(cx, |m, cx| m.activate_highlighted(window, cx));
                            if activated {
                                cx.stop_propagation();
                                cx.notify();
                                return;
                            }
                        }
                        _ => {}
                    }
                }
                // El modal del Zap se cierra con escape.
                if this.zap_composer.is_some() && event.keystroke.key == "escape" {
                    this.close_zap_composer(cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                // El visor de Zaps: escape lo cierra, las flechas recorren la
                // pila y el espacio pausa o reanuda, como una historia.
                if this.zap_viewer.is_some() {
                    match event.keystroke.key.as_str() {
                        "escape" => {
                            this.close_zap_viewer(cx);
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        "arrowleft" | "left" => {
                            this.step_zap_viewer(false, window, cx);
                            cx.stop_propagation();
                            return;
                        }
                        "arrowright" | "right" => {
                            this.step_zap_viewer(true, window, cx);
                            cx.stop_propagation();
                            return;
                        }
                        "space" if !event.keystroke.modifiers.modified() => {
                            this.toggle_zap_viewer_pause(cx);
                            cx.stop_propagation();
                            return;
                        }
                        _ => {}
                    }
                }
                // La foto que se esta mirando se cierra con escape, como el
                // resto de las capas que flotan sobre la conversacion.
                if this.image_viewer.is_some() && event.keystroke.key == "escape" {
                    this.image_viewer = None;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                // Las flechas del teclado recorren el carrusel del visor,
                // como en WhatsApp.
                if this.image_viewer.is_some()
                    && matches!(
                        event.keystroke.key.as_str(),
                        "arrowleft" | "left" | "arrowright" | "right"
                    )
                {
                    let forward = matches!(event.keystroke.key.as_str(), "arrowright" | "right");
                    this.step_image_viewer(forward);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                // Ctrl+C copia la foto que se está mirando.
                if this.image_viewer.is_some()
                    && event.keystroke.modifiers.secondary()
                    && event.keystroke.key.eq_ignore_ascii_case("c")
                {
                    this.copy_viewed_image(cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.status_strip.viewer().is_some() {
                    if event.keystroke.key == "escape" {
                        this.stop_video();
                        this.status_strip.close_viewer(cx);
                        this.composer
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    let composer_focused =
                        this.composer.read(cx).focus_handle(cx).is_focused(window);
                    if !composer_focused {
                        if event.keystroke.key == "arrowleft" || event.keystroke.key == "left" {
                            this.previous_status_viewer(cx);
                            cx.stop_propagation();
                            return;
                        }
                        if event.keystroke.key == "arrowright" || event.keystroke.key == "right" {
                            this.advance_status_viewer(cx);
                            cx.stop_propagation();
                            return;
                        }
                        if event.keystroke.key == "space"
                            && !event.keystroke.modifiers.control
                            && !event.keystroke.modifiers.alt
                            && !event.keystroke.modifiers.platform
                        {
                            this.toggle_status_viewer_pause(cx);
                            cx.stop_propagation();
                            return;
                        }
                    }
                }
                let composer_focused = this.composer.read(cx).focus_handle(cx).is_focused(window);
                let emoji_focused = this
                    .emoji_search
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window);
                let search_focused = this
                    .search_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window);
                // Las flechas recorren el audio que se esta escuchando:
                // cinco segundos atras o adelante. Manda el audio mientras
                // suena; en pausa las flechas vuelven al campo de escribir.
                if this.video_fullscreen {
                    match event.keystroke.key.as_str() {
                        "arrowleft" | "left" => {
                            this.step_active_video(-5.0, window, cx);
                            cx.stop_propagation();
                            return;
                        }
                        "arrowright" | "right" => {
                            this.step_active_video(5.0, window, cx);
                            cx.stop_propagation();
                            return;
                        }
                        "j" | "J" if !event.keystroke.modifiers.modified() => {
                            this.step_active_video(-10.0, window, cx);
                            cx.stop_propagation();
                            return;
                        }
                        "l" | "L" if !event.keystroke.modifiers.modified() => {
                            this.step_active_video(10.0, window, cx);
                            cx.stop_propagation();
                            return;
                        }
                        "space" if !event.keystroke.modifiers.modified() => {
                            if let Some((chat_id, msg_id)) = this.video.key.clone() {
                                this.toggle_video_playback(chat_id, msg_id, window, cx);
                            }
                            cx.stop_propagation();
                            return;
                        }
                        _ => {}
                    }
                }
                if this.voice.key.is_some()
                    && !this.voice.paused
                    && !emoji_focused
                    && !search_focused
                    && matches!(
                        event.keystroke.key.as_str(),
                        "arrowleft" | "left" | "arrowright" | "right"
                    )
                {
                    let forward = matches!(event.keystroke.key.as_str(), "arrowright" | "right");
                    this.seek_active_voice_note(if forward { 5.0 } else { -5.0 }, cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.video.is_running()
                    && !composer_focused
                    && !emoji_focused
                    && !search_focused
                    && matches!(
                        event.keystroke.key.as_str(),
                        "arrowleft" | "left" | "arrowright" | "right"
                    )
                {
                    let forward = matches!(event.keystroke.key.as_str(), "arrowright" | "right");
                    this.step_active_video(if forward { 5.0 } else { -5.0 }, window, cx);
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key == "/"
                    && !event.keystroke.modifiers.modified()
                    && !composer_focused
                    && !emoji_focused
                    && !search_focused
                {
                    this.focus_search(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if composer_focused
                    && (event.keystroke.modifiers.control || event.keystroke.modifiers.platform)
                {
                    let wrap = match (
                        event.keystroke.key.as_str(),
                        event.keystroke.modifiers.shift,
                    ) {
                        ("b" | "B", false) => Some("*"),
                        ("i" | "I", false) => Some("_"),
                        ("x" | "X", true) => Some("~"),
                        _ => None,
                    };
                    if let Some(marker) = wrap {
                        let current = this.composer.read(cx).value().to_string();
                        if !current.trim().is_empty() {
                            let wrapped = format!("{marker}{}{marker}", current.trim());
                            this.composer
                                .update(cx, |input, cx| input.set_value(wrapped, window, cx));
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                    }
                }
                if composer_focused && this.mention_popup_visible() {
                    let matches_len = this.mention_matches().len();
                    let key = event.keystroke.key.as_str();
                    let handled = match key {
                        "down" | "up" if matches_len > 0 => {
                            if let Some(picker) = this.mention_picker.as_mut() {
                                picker.highlighted = if key == "down" {
                                    (picker.highlighted + 1) % matches_len
                                } else {
                                    (picker.highlighted + matches_len - 1) % matches_len
                                };
                            }
                            true
                        }
                        "enter" | "tab" if matches_len > 0 => {
                            let index = this
                                .mention_picker
                                .as_ref()
                                .map_or(0, |picker| picker.highlighted.min(matches_len - 1));
                            this.apply_mention(index, window, cx);
                            true
                        }
                        "escape" => {
                            this.mention_picker = None;
                            true
                        }
                        _ => false,
                    };
                    if handled {
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                }
                // El Tab no escribe una tabulacion: dentro de los campos de
                // texto gpui_component lo ata a `IndentInline`, y en el cuadro
                // de escribir eso deja espacios en el mensaje. En la pantalla
                // de los chats recorre los mismos paneles que F6, para que el
                // borde del panel diga donde esta el foco; en las vistas de
                // formulario pasa al control siguiente.
                if event.keystroke.key == "tab" {
                    let shift = event.keystroke.modifiers.shift;
                    let chat_panes = this.store.screen == Screen::Chats
                        && this.sidebar_view == SidebarView::Chats
                        && this.status_strip.viewer().is_none()
                        && this.image_viewer.is_none()
                        && !this.command_palette.open
                        && !this.show_shortcuts_help;
                    if chat_panes {
                        // La zona que dibuja el foco sigue al campo que lo
                        // tiene: el clic no la actualiza.
                        if this.composer.read(cx).focus_handle(cx).is_focused(window) {
                            this.active_focus_zone = FocusZone::Composer;
                        } else if this
                            .search_input
                            .read(cx)
                            .focus_handle(cx)
                            .is_focused(window)
                        {
                            this.active_focus_zone = FocusZone::ChatList;
                        }
                        this.cycle_pane_focus(shift, window, cx);
                    } else if shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if search_focused && this.search_query.trim().chars().count() >= 2 {
                    match event.keystroke.key.as_str() {
                        "down" => this.move_search_selection(false),
                        "up" => this.move_search_selection(true),
                        "enter" => this.activate_search_result(window, cx),
                        "escape" => this.clear_search(window, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.chat_info.is_some() && event.keystroke.key == "escape" {
                    this.chat_info = None;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.chat_switcher.is_some() && event.keystroke.key == "escape" {
                    this.cancel_chat_switcher(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if !composer_focused
                    && !search_focused
                    && !emoji_focused
                    && !this.command_palette.open
                    && this.sidebar_view != SidebarView::Settings
                    && !this.show_shortcuts_help
                {
                    let key = event.keystroke.key.as_str();
                    if this.active_focus_zone == FocusZone::ChatList {
                        match key {
                            "up" | "arrowup" => {
                                this.select_adjacent_chat(false, window, cx);
                                cx.stop_propagation();
                                cx.notify();
                            }
                            "down" | "arrowdown" => {
                                this.select_adjacent_chat(true, window, cx);
                                cx.stop_propagation();
                                cx.notify();
                            }
                            "enter" | "right" | "arrowright" => {
                                this.active_focus_zone = FocusZone::MessageList;
                                if this.focused_message_id.is_none()
                                    && let Some(last) = this.store.messages.last()
                                {
                                    this.focused_message_id = Some(last.id.clone());
                                }
                                cx.stop_propagation();
                                cx.notify();
                            }
                            _ => {}
                        }
                    } else if this.active_focus_zone == FocusZone::MessageList {
                        if event.keystroke.modifiers.secondary()
                            && key.eq_ignore_ascii_case("c")
                            && this.trigger_focused_message_action(MessageAction::Copy, window, cx)
                        {
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        if event.keystroke.modifiers.shift && key.eq_ignore_ascii_case("f10") {
                            this.open_menu_for_focused_message(window, cx);
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        match key {
                            "up" | "arrowup" | "k" => {
                                this.step_focused_message(false);
                                cx.stop_propagation();
                                cx.notify();
                            }
                            "down" | "arrowdown" | "j" => {
                                this.step_focused_message(true);
                                cx.stop_propagation();
                                cx.notify();
                            }
                            "enter" | "space" => {
                                this.open_menu_for_focused_message(window, cx);
                                cx.stop_propagation();
                                cx.notify();
                            }
                            "r" => {
                                if this.trigger_focused_message_action(
                                    MessageAction::Reply,
                                    window,
                                    cx,
                                ) {
                                    this.active_focus_zone = FocusZone::Composer;
                                    this.composer
                                        .update(cx, |input, cx| input.focus(window, cx));
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                            }
                            "e" => {
                                if this.trigger_focused_message_action(
                                    MessageAction::Edit,
                                    window,
                                    cx,
                                ) {
                                    this.active_focus_zone = FocusZone::Composer;
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                            }
                            "s" => {
                                if this.trigger_focused_message_action(
                                    MessageAction::Star,
                                    window,
                                    cx,
                                ) {
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                            }
                            "delete" => {
                                if this.trigger_focused_message_action(
                                    MessageAction::Delete,
                                    window,
                                    cx,
                                ) {
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                            }
                            "i" => {
                                this.active_focus_zone = FocusZone::Composer;
                                if this.store.selected_chat_id.is_some() {
                                    this.composer
                                        .update(cx, |input, cx| input.focus(window, cx));
                                }
                                cx.stop_propagation();
                                cx.notify();
                            }
                            _ => {}
                        }
                    }
                }
            }))
            .child(content)
            .when_some(self.store.toast_info.clone(), |root, info| {
                root.child(crate::motion::enter(
                    format!("toast-info-in-{info}"),
                    div()
                        .id("toast-info")
                        .absolute()
                        .bottom_4()
                        .right_4()
                        .max_w(px(420.))
                        .p_3()
                        .rounded_lg()
                        .bg(rgb(0x14532d))
                        .text_color(rgb(0xffffff))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.store.toast_info = None;
                            cx.notify();
                        }))
                        .child(info),
                    -18.0,
                    crate::motion::DIALOG_MS,
                ))
            })
            .when_some(self.store.toast_error.clone(), |root, error| {
                // El aviso sube desde el borde: aparece cada tanto, asi que se
                // toma los 180 ms y se siente que llego, no que salto.
                root.child(crate::motion::enter(
                    "toast-error-in",
                    div()
                        .id("toast-error")
                        .absolute()
                        .bottom_4()
                        .right_4()
                        .max_w(px(420.))
                        .p_3()
                        .rounded_lg()
                        .bg(rgb(0x7f1d1d))
                        .text_color(rgb(0xffffff))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.store.toast_error = None;
                            this.toast_error_seen = None;
                            cx.notify();
                        }))
                        .child(error),
                    -18.0,
                    crate::motion::DIALOG_MS,
                ))
            })
            .when(self.reaction_details.is_some(), |root| {
                root.child(self.render_reaction_details(cx))
            })
            .when(self.video_fullscreen, |root| {
                root.child(self.render_video_viewer(window, cx))
            })
            .when(self.image_viewer.is_some(), |root| {
                root.child(self.render_image_viewer(window, cx))
            })
            .when(self.zap_viewer.is_some(), |root| {
                root.child(self.render_zap_viewer(window, cx))
            })
            .when(self.image_context_menu.is_some(), |root| {
                root.child(self.render_image_menu(window, cx))
            })
            .when(self.confirm_logout_open, |root| {
                root.child(self.render_logout_confirm(window, cx))
            })
            .when(self.confirm_delete_message.is_some(), |root| {
                root.child(self.render_confirm_delete_message(window, cx))
            })
            .when(self.confirm_chat_action.is_some(), |root| {
                root.child(self.render_confirm_chat_action(window, cx))
            })
            .when(self.view_once_info_open, |root| {
                root.child(self.render_view_once_info(cx))
            })
            .when(self.create_group.is_some(), |root| {
                root.child(self.render_create_group(window, cx))
            })
            .when(self.avatar_viewer.is_some(), |root| {
                root.child(crate::motion::enter(
                    "avatar-viewer-in",
                    self.render_avatar_viewer(window, cx),
                    0.0,
                    crate::motion::DIALOG_MS,
                ))
            })
            .when(self.status_strip.viewer().is_some(), |root| {
                if let Some(viewer) =
                    self.status_strip
                        .render_viewer(self, window.viewport_size(), cx)
                {
                    root.child(viewer)
                } else {
                    root
                }
            })
            .when(self.confirm_delete_status.is_some(), |root| {
                root.child(self.render_confirm_delete_status(cx))
            })
            .when(self.sidebar_view == SidebarView::Settings, |root| {
                root.child(crate::motion::enter(
                    "settings-panel-in",
                    self.render_settings(cx),
                    0.0,
                    crate::motion::QUICK_MS,
                ))
            })
            .when(self.dev_stats_open, |root| {
                root.child(crate::motion::enter(
                    "dev-stats-panel-in",
                    self.render_dev_stats_modal(cx),
                    0.0,
                    crate::motion::DIALOG_MS,
                ))
            })
            .when(self.command_palette.open, |root| {
                root.child(self.render_command_palette(cx))
            })
            .when(self.show_shortcuts_help, |root| {
                root.child(crate::motion::enter(
                    "shortcuts-help-panel-in",
                    self.render_shortcuts_help_modal(cx),
                    0.0,
                    crate::motion::DIALOG_MS,
                ))
            })
            .when(
                self.chat_info.is_some() && window.viewport_size().width < px(1080.),
                |root| root.child(self.render_chat_info(cx)),
            )
            .when(self.chat_context_menu.is_some(), |root| {
                root.child(self.render_chat_context_menu(window, cx))
            })
            .when(self.participant_menu.is_some(), |root| {
                root.child(self.render_participant_menu(window, cx))
            })
            .when(self.chat_menu.is_some(), |root| {
                root.child(self.render_chat_menu(window, cx))
            })
            .when(self.chat_sound_menu.is_some(), |root| {
                root.child(self.render_chat_sound_menu(window, cx))
            })
            .when(self.chat_switcher.is_some(), |root| {
                root.child(self.render_chat_switcher(cx))
            })
            // La tarjeta del modo rapido flota sobre la conversacion: la
            // respuesta va al cuadro de escribir, asi que el chat se sigue
            // leyendo detras.
            .when(self.quick_ask.is_open(), |root| {
                root.child(self.quick_ask.render(self, cx))
            })
            .when_some(self.media_editor.clone(), |root, editor| root.child(editor))
            .when_some(self.message_menu.clone(), |root, menu| {
                // El fondo que cierra el menu con un clic fuera de el. Va antes
                // que el panel para que el panel quede arriba y reciba el clic.
                root.child(
                    div()
                        .id("message-menu-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.message_menu = None;
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .on_aux_click(cx.listener(|this, _, _, cx| {
                            this.message_menu = None;
                            cx.stop_propagation();
                            cx.notify();
                        })),
                )
                .child(menu)
            })
            .when_some(self.forward_picker.clone(), |root, picker| {
                root.child(picker)
            })
            // El composer de encuestas flota en el centro, como el picker de
            // reenviar: en el flujo flex vertical aplastaba la ventana y se
            // quedaba pegado abajo a la izquierda, tapando el riel.
            .when_some(self.poll_composer.clone(), |root, composer| {
                root.child(
                    div()
                        .id("poll-composer-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p_4()
                        .bg(cx.theme().overlay)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.poll_composer = None;
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .on_aux_click(cx.listener(|this, _, _, cx| {
                            this.poll_composer = None;
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        // Los clics dentro del formulario no cierran el modal.
                        .child(
                            div()
                                .id("poll-composer-modal")
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .child(composer),
                        ),
                )
            })
            .when(self.zap_composer.is_some(), |root| {
                root.child(self.render_zap_composer(window, cx))
            })
            // El aviso de la llamada va arriba de todo lo que dibuja la
            // ventana: una llamada entra sola y tiene que verse aunque el
            // encabezado del chat, la lista o un panel queden debajo. Va
            // antes del bloqueo para que la pantalla del PIN siga siendo la
            // ultima capa.
            .when_some(self.store.call.clone(), |root, call| {
                // Una llamada entrante se queda con el centro de la ventana,
                // como la ventana de WhatsApp; una llamada ya contestada usa
                // la barra chica de arriba para no tapar el chat.
                let ringing = call.incoming && call.phase == "incoming";
                let width = px((400. * self.ui_scale)
                    .min((f32::from(window.viewport_size().width) - 24.).max(240.)));
                root.child(
                    div()
                        .absolute()
                        .when(ringing, |layer| {
                            layer.inset_0().flex().items_center().justify_center()
                        })
                        .when(!ringing, |layer| {
                            // Debajo de la tira de pestañas: con top_2 la
                            // barra tapaba las pestañas abiertas del chat.
                            layer
                                .top(px(40. * self.ui_scale))
                                .left_0()
                                .right_0()
                                .flex()
                                .justify_center()
                        })
                        .child(
                            v_flex()
                                .gap_2()
                                .occlude()
                                .child(if ringing {
                                    render_call_card(self, &call, width, cx)
                                } else {
                                    render_call_bar(self, &call, cx)
                                })
                                // The video rides under the bar, in the same
                                // floating column, once the media is up: a
                                // ringing call does not open the camera yet.
                                .when(
                                    call.video
                                        && matches!(call.phase.as_str(), "connecting" | "active"),
                                    |column| column.child(render_call_video(self, cx)),
                                ),
                        ),
                )
            })
            // Las dos capas del bloqueo van al final: nada se dibuja sobre la
            // pantalla del PIN.
            .when(self.pin_dialog.is_some(), |root| {
                root.child(self.render_pin_dialog(cx))
            })
            .when(self.locked, |root| {
                root.child(self.render_app_lock(window, cx))
            })
    }
}

/// The message the column shows when the filter keeps no conversation.
///
/// port: `emptyLabel` of the origin (`tauri/src/components/Sidebar.tsx`).
/// The vector icon of a category of emojis.
///
/// The colored emoji of the reference became a monochrome icon: the category
/// row no longer paints ten tiny colored pictures over the panel.
fn emoji_category_icon(category: EmojiCategory) -> Icon {
    match category {
        EmojiCategory::All => Icon::new(WhatfastIcon::Clock),
        EmojiCategory::Smileys => Icon::new(WhatfastIcon::Smile),
        EmojiCategory::People => Icon::new(IconName::User),
        EmojiCategory::Nature => Icon::new(IconName::Moon),
        EmojiCategory::Food => Icon::new(IconName::Star),
        EmojiCategory::Travel => Icon::new(WhatfastIcon::Globe),
        EmojiCategory::Activities => Icon::new(WhatfastIcon::Play),
        EmojiCategory::Objects => Icon::new(WhatfastIcon::Image),
        EmojiCategory::Symbols => Icon::new(IconName::Heart),
        EmojiCategory::Flags => Icon::new(IconName::Check),
    }
}

fn empty_label(filter: ChatFilter) -> &'static str {
    i18n::t(match filter {
        ChatFilter::All => "No conversations yet",
        ChatFilter::Unread => "No unread conversations",
        ChatFilter::Favorites => "No favorite chats yet",
        ChatFilter::Groups => "No groups",
        ChatFilter::Mentions => "No mentions",
        ChatFilter::Archived => "No archived conversations",
    })
}

/// The current instant, in milliseconds of the epoch.
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0)
}

/// La altura de la etiqueta que separa las secciones del buscador.
const SEARCH_HEADER_HEIGHT: f32 = 42.;

/// La altura de un resultado de conversacion o de mensaje.
const SEARCH_RESULT_HEIGHT: f32 = 76.;

/// La altura de un contacto del buscador: el nombre es la unica linea.
const SEARCH_CONTACT_HEIGHT: f32 = 68.;

/// Las partes de un texto que el buscador marco, como rangos de bytes.
///
/// La consulta entera gana cuando esta en el texto. Cuando no esta —el store
/// encontro una errata o un fragmento— se marca el trozo mas largo que los dos
/// comparten, que es lo que resalta la referencia en sus coincidencias difusas.
fn search_match_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    let query: Vec<char> = query.trim().chars().collect();
    if query.is_empty() || text.is_empty() {
        return Vec::new();
    }
    let characters: Vec<char> = text.chars().collect();
    let mut found = occurrences(&characters, &query);
    if found.is_empty() {
        let Some(fragment) = longest_common_fragment(&characters, &query) else {
            return Vec::new();
        };
        found = occurrences(&characters, &fragment);
    }
    let offsets: Vec<usize> = text
        .char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(text.len()))
        .collect();
    found
        .into_iter()
        .map(|(start, end)| offsets[start]..offsets[end])
        .collect()
}

/// La minuscula de un caracter, como la compara el buscador.
fn search_lower(character: char) -> char {
    character.to_lowercase().next().unwrap_or(character)
}

/// Las posiciones de `needle` dentro de `haystack`, de izquierda a derecha y
/// sin solaparse.
fn occurrences(haystack: &[char], needle: &[char]) -> Vec<(usize, usize)> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut index = 0;
    while index + needle.len() <= haystack.len() {
        if needle.iter().enumerate().all(|(offset, character)| {
            search_lower(haystack[index + offset]) == search_lower(*character)
        }) {
            found.push((index, index + needle.len()));
            index += needle.len();
        } else {
            index += 1;
        }
    }
    found
}

/// El trozo mas largo de caracteres que el texto y la consulta comparten,
/// cuando es lo bastante largo como para merecer un resaltado.
fn longest_common_fragment(text: &[char], query: &[char]) -> Option<Vec<char>> {
    let mut best = (0usize, 0usize);
    let mut previous = vec![0usize; text.len() + 1];
    let mut current = vec![0usize; text.len() + 1];
    for character in query {
        for (index, candidate) in text.iter().enumerate() {
            current[index + 1] = if search_lower(*character) == search_lower(*candidate) {
                previous[index] + 1
            } else {
                0
            };
            if current[index + 1] > best.0 {
                best = (current[index + 1], index + 1);
            }
        }
        std::mem::swap(&mut previous, &mut current);
        current.fill(0);
    }
    let minimum = query.len().clamp(2, 3);
    (best.0 >= minimum).then(|| text[best.1 - best.0..best.1].to_vec())
}

/// El texto de una fila con las partes que coinciden con la consulta en el
/// color del acento, como la referencia pinta su propio buscador.
fn search_highlighted(text: &str, query: &str, accent: gpui::Hsla) -> gpui::StyledText {
    let ranges = search_match_ranges(text, query);
    gpui::StyledText::new(text.to_string()).with_highlights(ranges.into_iter().map(|range| {
        (
            range,
            gpui::HighlightStyle {
                color: Some(accent),
                ..Default::default()
            },
        )
    }))
}

/// The time of the last message of a conversation, the way the reference
/// writes it at the right of the title.
///
/// port: `formatChatTime` of the origin (`tauri/src/lib/format.ts`): the
/// hour of the day, "Yesterday", the day of the week, or the short date.
/// The hour is the one of the machine: the offset of the zone is asked for
/// both instants, because a zone with daylight saving time does not have the
/// same offset in the day of the message and in the day of "now".
fn chat_time_label(timestamp_ms: i64, now_ms: i64) -> String {
    use whatfast_core::message_format::{LocalTimestamp, day_key, format_chat_time};
    let offset = local_offset_minutes(timestamp_ms);
    let now_offset = local_offset_minutes(now_ms);
    let value = LocalTimestamp::new(timestamp_ms, offset);
    let now = LocalTimestamp::new(now_ms, now_offset);
    // El mensaje de hoy lleva la hora de la conversacion, en el mismo reloj de
    // veinticuatro horas que la burbuja: "12:53" y no "12:53 AM", que es como
    // lo escribe la referencia. Los dias anteriores siguen con la palabra del
    // dia o la fecha.
    if day_key(value) == day_key(now) {
        return bubble_time_label(timestamp_ms, offset);
    }
    format_chat_time(value, now, date_locale())
}

/// El formato de fecha sigue al idioma de la interfaz, no al del sistema:
/// "Yesterday", "Fri" y "Friday, November 13" deben traducirse con el resto
/// de la aplicacion.
fn date_locale() -> whatfast_core::message_format::DateLocale {
    use whatfast_core::message_format::DateLocale;
    match i18n::current_language() {
        "es" => DateLocale::EsEs,
        "zh" => DateLocale::ZhCn,
        _ => DateLocale::EnUs,
    }
}

/// El texto guardado de un aviso de visualizacion unica viaja en ingles
/// porque es la clave del i18n: la lista de chats lo muestra traducido.
fn chat_preview(preview: &str) -> String {
    if preview == "Message deleted" || preview == "This message was deleted" {
        i18n::t("This message was deleted").to_string()
    } else if preview == "One-time message" {
        i18n::t("One-time message").to_string()
    } else if preview == "Voice message" {
        i18n::t("Voice message").to_string()
    } else if preview == "🎤 Voice message" {
        format!("🎤 {}", i18n::t("Voice message"))
    } else {
        preview.to_string()
    }
}

/// The line under the title of a conversation.
///
/// port: `chatSubtitle` of the origin (`tauri/src/lib/format.ts`): the
/// preview of the last message, the phone number when there is no preview,
/// and the mark of the messages the user sent.
fn chat_subtitle(chat: &proto::Chat) -> String {
    let number = whatfast_core::phone::format(&chat.phone_number);
    let preview = if !chat.last_message_preview.is_empty() {
        chat_preview(&chat.last_message_preview)
    } else if !number.is_empty() && number != chat.title {
        number
    } else {
        // The title is already the number of a contact that is not in the
        // address book: the same number twice says nothing.
        i18n::t("No messages yet").to_string()
    };
    if !chat.last_message_from_me || chat.last_message_preview.is_empty() {
        return preview;
    }
    i18n::t_args("You: {preview}", &[("preview", &preview)])
}

/// The height of the pill that separates two days of the conversation.
const DAY_SEPARATOR_HEIGHT: f32 = 22.;

/// The gap between the pill of the day and the message below it.
/// The extra gap above a message that starts a new cluster from a sender.
const CLUSTER_SEPARATOR_GAP: f32 = 10.;

/// The opacity of the pattern of the background of the conversation.
const WALLPAPER_OPACITY: f32 = 0.055;

/// The distance between two glyphs of the pattern, from left to right.
const WALLPAPER_STEP_X: Pixels = px(120.);

/// The distance between two glyphs of the pattern, from top to bottom.
const WALLPAPER_STEP_Y: Pixels = px(104.);

/// The size of a glyph of the pattern.
const WALLPAPER_GLYPH_SIZE: Pixels = px(54.);

/// The size of the tail of a bubble, in unscaled pixels.
const BUBBLE_TAIL_SIZE: f32 = 14.;

/// The width of the notice of a view-once message, in unscaled pixels.
const VIEW_ONCE_WIDTH: f32 = 330.;

/// The circle of the "1" of the notice, in unscaled pixels.
const VIEW_ONCE_BADGE: f32 = 22.;

/// Los colores del visor de fotos: negro neutro, para no alterar el color de
/// la foto, con las barras apenas mas claras.
const VIEWER_BACKGROUND: u32 = 0x0c0c0c;
const VIEWER_BAR: u32 = 0x1c1c1c;

/// El gris claro de la fecha y de la posicion en el visor.
const VIEWER_MUTED: u32 = 0xa8a8a8;

/// El verde de WhatsApp con el que el carrusel marca la foto activa.
const VIEWER_ACCENT: u32 = 0x00a884;

/// Las reacciones rapidas que ofrece el visor, en el orden de WhatsApp.
const VIEWER_QUICK_REACTIONS: [&str; 6] = ["👍", "❤️", "😂", "😮", "😢", "🙏"];

/// El boton de icono de la barra del visor: sin fondo, con el icono claro que
/// se enciende al pasarle el cursor.
fn viewer_icon_button(
    id: (&'static str, usize),
    icon: Icon,
    scale: f32,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(34. * scale))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|style| style.bg(rgba(0xffffff1f)))
        .child(icon.with_size(px(19. * scale)).text_color(rgb(0xe9edef)))
}

/// La flecha circular que pasa a la foto anterior o siguiente.
fn viewer_arrow_button(
    id: (&'static str, usize),
    back: bool,
    scale: f32,
) -> gpui::Stateful<gpui::Div> {
    let icon = if back {
        IconName::ChevronLeft
    } else {
        IconName::ChevronRight
    };
    div()
        .id(id)
        .size(px(40. * scale))
        .rounded_full()
        .bg(rgba(0xffffff14))
        .hover(|style| style.bg(rgba(0xffffff2b)))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .child(
            Icon::new(icon)
                .with_size(px(22. * scale))
                .text_color(rgb(0xffffff)),
        )
}

/// Una fila del menu del visor: el icono, la accion y el fondo que se enciende
/// al pasarle el cursor.
fn image_menu_row(
    id: (&'static str, usize),
    icon: Icon,
    label: impl Into<SharedString>,
    hover: gpui::Rgba,
    scale: f32,
) -> gpui::Stateful<gpui::Div> {
    let label: SharedString = label.into();
    h_flex()
        .id(id)
        .h(px(36. * scale))
        .px(px(14. * scale))
        .gap_3()
        .items_center()
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .child(icon.with_size(px(18. * scale)).text_color(rgb(0xe9edef)))
        .child(div().text_sm().child(label))
}

/// Un dato de la tarjeta de la info del mensaje: el rotulo arriba, en gris, y
/// el valor abajo, en blanco.
fn viewer_info_row(label: &'static str, value: String) -> gpui::Div {
    v_flex()
        .gap_1()
        .child(div().text_xs().text_color(rgb(VIEWER_MUTED)).child(label))
        .child(div().text_sm().text_color(rgb(0xffffff)).child(value))
}

/// El estado del mensaje de la foto, escrito como lo escribe WhatsApp.
fn viewer_status_label(status: i32) -> &'static str {
    match proto::MessageStatus::try_from(status).unwrap_or_default() {
        proto::MessageStatus::Pending => i18n::t("Pending"),
        proto::MessageStatus::Sent => i18n::t("Sent"),
        proto::MessageStatus::Delivered => i18n::t("Delivered"),
        proto::MessageStatus::Read => i18n::t("Read"),
        proto::MessageStatus::Failed => i18n::t("Failed"),
        _ => i18n::t("Unknown"),
    }
}

/// How far the tail of a bubble sticks out of its corner, in unscaled pixels.
const BUBBLE_TAIL_OFFSET: f32 = -6.;

/// El ancho maximo del texto de un mensaje, sin escalar.
///
/// Es la burbuja de la referencia (560) menos el relleno de los dos lados y
/// el hueco de la hora, para que la hora entre al final de la ultima linea y
/// el texto envuelva antes de salirse de la burbuja.
const TEXT_MAX_WIDTH: f32 = 512.;

/// The hour of a message, the way the reference writes it inside the bubble.
///
/// The reference writes the hour of the twenty-four hours ("10:45"), in the
/// zone of the machine. The offset is a parameter so the test can fix it: the
/// answer of `local_offset_minutes` is the zone of the machine that runs it.
fn bubble_time_label(timestamp_ms: i64, utc_offset_minutes: i32) -> String {
    let local = timestamp_ms + i64::from(utc_offset_minutes) * 60_000;
    let millis = local.rem_euclid(86_400_000);
    format!("{:02}:{:02}", millis / 3_600_000, (millis / 60_000) % 60)
}

/// The tick of the delivery state of an outgoing message: the clock while
/// it goes out, one tick for the send, two for the delivery and two blue for
/// the read, the same way WhatsApp draws them.
fn status_tick(glyph: StatusGlyph, color: gpui::Hsla, scale: f32) -> gpui::AnyElement {
    let icon = match glyph {
        StatusGlyph::Clock => WhatfastIcon::Clock,
        StatusGlyph::Single => WhatfastIcon::Check,
        StatusGlyph::Double | StatusGlyph::Read => WhatfastIcon::CheckDouble,
        StatusGlyph::Failed => WhatfastIcon::Warning,
    };
    Icon::new(icon)
        .with_size(px(15. * scale))
        .text_color(color)
        .into_any_element()
}

/// The width the hour of a message takes inside its bubble.
///
/// The measure is done with the text system of the window, at the size of
/// the small text of the interface. The gap between the text and the hour
/// comes with it, and a couple of pixels of margin: the text of the bubble
/// has to wrap before the hour, and a measure that is too small would put
/// the text under the hour.
fn bubble_time_width(window: &mut Window, label: &str, font_size: Pixels) -> Pixels {
    let line_height = window.line_height();
    let size = font_size * 0.75;
    let text: SharedString = label.into();
    let run = window.text_style().to_run(text.len());
    window
        .text_system()
        .shape_text(text, size, &[run], None, None)
        .map(|lines| {
            lines
                .iter()
                .fold(px(0.), |width, line| width + line.size(line_height).width)
        })
        .unwrap_or(px(0.))
        // The gap of the row that holds the text and the hour.
        + font_size * 0.25
        // The margin of the measure.
        + px(2.)
}

/// The tail of a bubble: the point of its corner.
///
/// The reference paints a small triangle at the top corner of every bubble:
/// at the left of the received ones and at the right of the sent ones. The
/// tail has the same colour as the bubble.
fn bubble_tail(color: gpui::Hsla, from_me: bool, scale: f32) -> impl IntoElement {
    canvas(
        move |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let size = bounds.size.width;
            let mut path = gpui::PathBuilder::fill();
            if from_me {
                path.move_to(point(bounds.origin.x + size, bounds.origin.y));
                path.line_to(point(bounds.origin.x + size, bounds.origin.y + size));
                path.line_to(point(bounds.origin.x, bounds.origin.y + size));
            } else {
                path.move_to(point(bounds.origin.x, bounds.origin.y));
                path.line_to(point(bounds.origin.x, bounds.origin.y + size));
                path.line_to(point(bounds.origin.x + size, bounds.origin.y + size));
            }
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(BUBBLE_TAIL_SIZE * scale))
}

/// The glyphs of the pattern of the background of the conversation.
///
/// The paths of the assets, not the icons: the wallpaper paints them itself
/// with one `canvas`, so it does not build an element per glyph.
fn wallpaper_glyphs() -> Vec<SharedString> {
    vec![
        WhatfastIcon::Smile.path(),
        IconName::Heart.path(),
        IconName::Star.path(),
        WhatfastIcon::Bell.path(),
        WhatfastIcon::Clock.path(),
        WhatfastIcon::Globe.path(),
        WhatfastIcon::Chat.path(),
        IconName::Moon.path(),
    ]
}

/// The key of the day of a message.
///
/// The row of one event and its sounds: the built-ins, the file of the user
/// and silence.
///
/// Every chip sets the setting and plays the sound once. The file chip opens
/// the selector and the chosen file plays when it comes back, so the choice is
/// heard without waiting for a message.
fn sound_row(
    event: SoundEvent,
    current: &str,
    enabled: bool,
    cx: &mut gpui::Context<Whatfast>,
) -> gpui::Div {
    let fallback = match event {
        SoundEvent::Received => BuiltinSound::Pop,
        SoundEvent::Sent => BuiltinSound::Ping,
        SoundEvent::Notification => BuiltinSound::Bell,
    };
    let choice = SoundChoice::from_setting(current, fallback);
    let mut row = h_flex().gap_2().flex_wrap().items_center().pt_1();
    for builtin in BuiltinSound::ALL {
        let value = SoundChoice::Builtin(builtin).encode();
        let active = choice == SoundChoice::Builtin(builtin);
        row = row.child(
            Button::new(SharedString::from(format!(
                "sound-{}-{}",
                event.id(),
                builtin.id()
            )))
            .small()
            .when(active, |button| button.primary())
            .when(!active, |button| button.outline())
            .disabled(!enabled)
            .label(i18n::t(builtin_label(builtin)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_sound(event, value.clone(), cx);
            })),
        );
    }
    // The file of the user: the name it has, or the invitation to pick one.
    let file_name = choice.file_name();
    let file_active = file_name.is_some();
    row = row.child(
        Button::new(SharedString::from(format!("sound-{}-file", event.id())))
            .small()
            .when(file_active, |button| button.primary())
            .when(!file_active, |button| button.outline())
            .disabled(!enabled)
            .label(
                file_name
                    .map(SharedString::from)
                    .unwrap_or_else(|| i18n::t("Choose a file…").into()),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.choose_sound_file(event, window, cx);
            })),
    );
    // Silence is a choice of the profile, not a broken value.
    let silent = choice == SoundChoice::None;
    row.child(
        Button::new(SharedString::from(format!("sound-{}-none", event.id())))
            .small()
            .when(silent, |button| button.primary())
            .when(!silent, |button| button.outline())
            .disabled(!enabled)
            .label(i18n::t("No sound"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_sound(event, "none".to_string(), cx);
            })),
    )
}

/// The title of a built-in sound in the settings.
fn builtin_label(builtin: BuiltinSound) -> &'static str {
    match builtin {
        BuiltinSound::Pop => "Pop",
        BuiltinSound::Ding => "Ding",
        BuiltinSound::Ping => "Ping",
        BuiltinSound::Chime => "Chime",
        BuiltinSound::Marimba => "Marimba",
        BuiltinSound::Bubble => "Bubble",
        BuiltinSound::Bell => "Bell",
        BuiltinSound::Wood => "Wood",
        BuiltinSound::Pulse => "Pulse",
        BuiltinSound::Sparkle => "Sparkle",
        BuiltinSound::Trash => "Trash",
    }
}

/// port: `dayKey` of the origin (`tauri/src/lib/format.ts`). The day is the
/// one of the machine: a message of 23:30 in Buenos Aires is of that day and
/// not of the next one, which is the day it has in UTC.
fn message_day_key(timestamp_ms: i64) -> String {
    whatfast_core::message_format::day_key(whatfast_core::message_format::LocalTimestamp::new(
        timestamp_ms,
        local_offset_minutes(timestamp_ms),
    ))
}

/// The day of a message, the way the reference writes it in the pill that
/// separates two days.
///
/// port: `formatDay` of the origin (`tauri/src/lib/format.ts`).
fn message_day_label(timestamp_ms: i64, now_ms: i64) -> String {
    whatfast_core::message_format::format_day(
        whatfast_core::message_format::LocalTimestamp::new(
            timestamp_ms,
            local_offset_minutes(timestamp_ms),
        ),
        whatfast_core::message_format::LocalTimestamp::new(now_ms, local_offset_minutes(now_ms)),
        date_locale(),
    )
}

/// Escapa el texto de un mensaje para el HTML de la vista de texto.
fn escape_html(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            other => escaped.push(other),
        }
    }
    escaped
}

fn resolve_mention<'a>(
    token: &'a str,
    participants: Option<&[proto::ChatParticipant]>,
    chats: &[proto::Chat],
) -> Option<(&'a str, String, &'a str)> {
    let at_offset = token.find('@')?;
    let prefix = &token[..at_offset];
    let rest = &token[at_offset + 1..];
    if rest.is_empty() {
        return None;
    }
    let id_len = rest
        .find(|c: char| !c.is_alphanumeric() && c != '-' && c != '_')
        .unwrap_or(rest.len());
    if id_len == 0 {
        return None;
    }
    let candidate_id = &rest[..id_len];
    let suffix = &rest[id_len..];

    let matched_name = participants.and_then(|members| {
        members.iter().find_map(|p| {
            let p_id = p
                .participant_id
                .split('@')
                .next()
                .unwrap_or("")
                .split(':')
                .next()
                .unwrap_or("");
            let phone = p.phone_number.replace(['+', ' ', '-'], "");
            if (!p_id.is_empty() && p_id == candidate_id)
                || (!phone.is_empty() && (phone == candidate_id || candidate_id.ends_with(&phone)))
            {
                let name = p.display_name.trim();
                if !name.is_empty() {
                    Some(name.to_string())
                } else if !p.phone_number.trim().is_empty() {
                    Some(p.phone_number.trim().to_string())
                } else {
                    Some(p_id.to_string())
                }
            } else {
                None
            }
        })
    });

    let matched_name = matched_name.or_else(|| {
        chats.iter().find_map(|c| {
            let c_id =
                c.id.split('@')
                    .next()
                    .unwrap_or("")
                    .split(':')
                    .next()
                    .unwrap_or("");
            if !c_id.is_empty() && c_id == candidate_id && !c.title.trim().is_empty() {
                Some(c.title.trim().to_string())
            } else {
                None
            }
        })
    });

    matched_name.map(|name| (prefix, name, suffix))
}

/// El HTML del texto de un mensaje: los saltos de linea, los espacios, cada
/// enlace en su ancla y menciones a participantes o contactos.
fn message_html_with_mentions(
    text: &str,
    participants: Option<&[proto::ChatParticipant]>,
    chats: &[proto::Chat],
) -> String {
    let mut html = String::new();
    // WhatsApp mixes CRLF, LF and a lone CR. The text view reads the CR as a
    // line break, but the measure of the bubble only knows `\n`: a message
    // with a lone CR measured one line and the rows after it overlapped.
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    for raw_line in text.split('\n') {
        // El tabulador no ocupa ancho en la vista de texto: se expande a
        // cuatro espacios para que la sangria se vea como se pego.
        let line = raw_line.replace('\t', "    ");
        // El cuerpo va dentro de `<pre>`: la vista de texto minifica el HTML
        // antes de leerlo y, fuera de `<pre>`, colapsa los espacios y la
        // sangria. El `<div>` es el que separa los renglones.
        html.push_str("<div><pre>");
        if line.trim().is_empty() {
            // Un renglon en blanco se mide con alto cero: el espacio de ancho
            // cero le da la altura de una linea sin sumar algo que se vea.
            html.push_str("&#8203;");
            // La sangria de un renglon en blanco se respeta igual.
            html.push_str(&escape_html(&line));
        } else {
            // `split(' ')` conserva los espacios vacios, asi que los espacios
            // repetidos y la sangria vuelven a salir tal como estaban.
            for (token_index, token) in line.split(' ').enumerate() {
                if token_index > 0 {
                    html.push(' ');
                }
                if let Some((prefix, url, suffix)) = split_url_token(token) {
                    html.push_str(&escape_html(prefix));
                    html.push_str("<a href=\"");
                    html.push_str(&escape_html(url));
                    html.push_str("\">");
                    html.push_str(&escape_html(url));
                    html.push_str("</a>");
                    html.push_str(&escape_html(suffix));
                } else if let Some((prefix, mention_name, suffix)) =
                    resolve_mention(token, participants, chats)
                {
                    html.push_str(&escape_html(prefix));
                    html.push_str("<a href=\"#\">@");
                    html.push_str(&escape_html(&mention_name));
                    html.push_str("</a>");
                    html.push_str(&escape_html(suffix));
                } else {
                    html.push_str(&escape_html(token));
                }
            }
        }
        html.push_str("</pre></div>");
    }
    html
}

/// El nombre, la foto y si la conversacion es un grupo, para el aviso de una
/// llamada. Si la foto todavia no esta en el disco, la pide al backend.
fn call_contact(
    this: &mut Whatfast,
    call: &whatfast_model::model::CallState,
) -> (Option<SharedString>, String, bool) {
    let (name, avatar, group) = {
        let chat = this.store.chat(&call.chat_id);
        (
            chat.map(|chat| chat.title.trim())
                .filter(|title| !title.is_empty())
                .map(SharedString::from),
            chat.map(|chat| chat.avatar_path.clone())
                .unwrap_or_default(),
            chat.is_some_and(|chat| chat.kind() == proto::ChatKind::Group),
        )
    };
    if avatar.is_empty()
        && this.store.connection == proto::ConnectionState::Connected
        && !this.avatar_attempted.contains(&call.chat_id)
    {
        this.load_avatar(call.chat_id.clone());
    }
    (name, avatar, group)
}

/// La tarjeta de una llamada entrante, como la ventana de WhatsApp: la foto
/// del contacto, su nombre, el tipo de llamada y los botones de contestar y
/// rechazar. La foto es lo que dice quien llama antes de leer el nombre.
fn render_call_card(
    this: &mut Whatfast,
    call: &whatfast_model::model::CallState,
    width: Pixels,
    cx: &mut gpui::Context<Whatfast>,
) -> gpui::AnyElement {
    use gpui::white;
    let scale = this.ui_scale;
    let (name, avatar, group) = call_contact(this, call);
    let name = name.unwrap_or_else(|| SharedString::from(i18n::t("Incoming call")));
    let kind = if call.video {
        i18n::t("Video call")
    } else {
        i18n::t("Voice call")
    };
    let muted = call.muted;
    let call_type = Icon::new(if call.video {
        WhatfastIcon::Video
    } else {
        WhatfastIcon::Phone
    })
    .with_size(px(15. * scale))
    .text_color(white());
    crate::motion::enter(
        "call-card-in",
        v_flex()
            .w(width)
            .p(px(20. * scale))
            .gap(px(16. * scale))
            .rounded_xl()
            .border_1()
            .border_color(white().opacity(0.09))
            .bg(rgb(0x111b21))
            .shadow_xl()
            .text_color(white())
            // El encabezado de la ventana de WhatsApp: el icono de la aplicacion
            // y la cruz para cerrar, que rechaza la llamada.
            .child(
                h_flex()
                    .items_center()
                    .gap(px(9. * scale))
                    .child(
                        div()
                            .size(px(26. * scale))
                            .rounded_full()
                            .bg(rgb(0x25d366))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(call_type),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(14. * scale))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SharedString::from(i18n::t("WhatsApp"))),
                    )
                    .child(
                        div()
                            .id("call-close")
                            .size(px(26. * scale))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|style| style.bg(white().opacity(0.08)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.call_reject();
                                cx.notify();
                            }))
                            .child(
                                Icon::new(WhatfastIcon::Close)
                                    .with_size(px(16. * scale))
                                    .text_color(white().opacity(0.6)),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .items_center()
                    .gap(px(3. * scale))
                    .child(avatar_element_of(
                        &name,
                        &avatar,
                        px(96. * scale),
                        group,
                        cx,
                    ))
                    .child(
                        div()
                            .mt(px(7. * scale))
                            .text_size(px(22. * scale))
                            .font_weight(FontWeight::MEDIUM)
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(14. * scale))
                            .text_color(white().opacity(0.65))
                            .child(kind),
                    ),
            )
            .child(
                v_flex()
                    .items_center()
                    .gap(px(14. * scale))
                    // El microfono se apaga en este equipo: la llamada todavia no
                    // existe en el backend y el silencio arranca con el audio
                    // cuando se contesta.
                    .child(
                        div()
                            .id("call-mute-incoming")
                            .size(px(44. * scale))
                            .rounded_full()
                            .bg(rgb(0x2a3942))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(0x3b4a54)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(call) = this.store.call.as_mut() {
                                    call.muted = !call.muted;
                                }
                                cx.notify();
                            }))
                            .child(
                                Icon::new(WhatfastIcon::Mic)
                                    .with_size(px(19. * scale))
                                    .text_color(if muted { rgb(0xf15c6d) } else { rgb(0xffffff) }),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(12. * scale))
                            .items_center()
                            .child(
                                div()
                                    .id("call-answer")
                                    .flex_1()
                                    .h(px(50. * scale))
                                    .rounded_full()
                                    .bg(rgb(0x25d366))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(8. * scale))
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgb(0x2ee06f)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.call_accept();
                                        cx.notify();
                                    }))
                                    .child(
                                        Icon::new(WhatfastIcon::Phone)
                                            .with_size(px(19. * scale))
                                            .text_color(white()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(16. * scale))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::t("Answer")),
                                    ),
                            )
                            .child(
                                div()
                                    .id("call-decline")
                                    .size(px(50. * scale))
                                    .rounded_full()
                                    .bg(rgb(0xe74c3c))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgb(0xf15c6d)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.call_reject();
                                        cx.notify();
                                    }))
                                    .child(
                                        Icon::new(WhatfastIcon::Phone)
                                            .with_size(px(21. * scale))
                                            .text_color(white()),
                                    ),
                            ),
                    ),
            ),
        -8.0,
        crate::motion::QUICK_MS,
    )
    .into_any_element()
}

/// La barra de una llamada viva: quien llama, la fase, silencio y cortar; o
/// contestar y rechazar cuando suena una entrante.
fn render_call_bar(
    this: &mut Whatfast,
    call: &whatfast_model::model::CallState,
    cx: &mut gpui::Context<Whatfast>,
) -> gpui::AnyElement {
    use gpui::{black, white};
    let scale = this.ui_scale;
    let phase_label: SharedString = match call.phase.as_str() {
        "placing" | "dialing" => i18n::t("Calling…").into(),
        "ringing" => i18n::t("Ringing…").into(),
        "incoming" => i18n::t("Incoming call").into(),
        "connecting" => i18n::t("Connecting…").into(),
        "active" => i18n::t("In call").into(),
        other => other.to_owned().into(),
    };
    // El nombre del contacto: la barra flota sobre cualquier pantalla y sin
    // el no se sabe a quien se esta llamando. La llamada trae el id del chat
    // y el chat trae el titulo que muestra la columna.
    let (name, avatar, group) = call_contact(this, call);
    let name = name.unwrap_or_else(|| phase_label.clone());
    let pill = h_flex()
        .gap_2()
        .px_3()
        .py_2()
        .rounded_lg()
        .shadow_lg()
        .bg(black().opacity(0.85))
        .text_color(white())
        // La foto dice quien llama; el icono del video solo aparece cuando
        // la llamada lo lleva.
        .child(avatar_element_of(
            &name,
            &avatar,
            px(24. * scale),
            group,
            cx,
        ))
        .child(name.clone())
        // La fase solo se agrega cuando hay un nombre: sin nombre ya es la
        // linea principal.
        .when(name != phase_label, |row| {
            row.child(
                div()
                    .text_xs()
                    .text_color(white().opacity(0.7))
                    .child(phase_label.clone()),
            )
        })
        .when(call.video, |row| {
            row.child(
                Icon::new(WhatfastIcon::Video)
                    .with_size(px(16. * scale))
                    .text_color(white().opacity(0.7)),
            )
        });
    let pill = if call.incoming && call.phase == "incoming" {
        pill.child(
            Button::new("call-answer")
                .small()
                .label(i18n::t("Answer"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.call_accept();
                    cx.notify();
                })),
        )
        .child(
            Button::new("call-decline")
                .small()
                .label(i18n::t("Decline"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.call_reject();
                    cx.notify();
                })),
        )
    } else {
        pill.child(
            Button::new("call-mute")
                .small()
                .label(if call.muted {
                    SharedString::from(i18n::t("Unmute"))
                } else {
                    SharedString::from(i18n::t("Mute"))
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.call_toggle_mute();
                    cx.notify();
                })),
        )
        // La camara solo existe cuando la llamada lleva video y la media ya
        // esta arriba: apagarla corta el envio, no la llamada.
        .when(
            call.video && matches!(call.phase.as_str(), "connecting" | "active"),
            |row| {
                let camera_on = this.call_video.camera_on;
                row.child(
                    Button::new("call-camera")
                        .small()
                        .label(if camera_on {
                            SharedString::from(i18n::t("Camera off"))
                        } else {
                            SharedString::from(i18n::t("Camera on"))
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.call_toggle_camera();
                            cx.notify();
                        })),
                )
            },
        )
        .child(
            Button::new("call-hangup")
                .small()
                .danger()
                .label(i18n::t("Hang up"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.call_hangup();
                    cx.notify();
                })),
        )
    };
    crate::motion::enter("call-bar-in", pill, -18.0, crate::motion::QUICK_MS).into_any_element()
}

/// El panel del video de una llamada: la imagen del otro lado, la vista chica
/// de la camara propia y, cuando algo falla, el motivo.
fn render_call_video(this: &mut Whatfast, _cx: &mut gpui::Context<Whatfast>) -> gpui::AnyElement {
    let scale = this.ui_scale;
    let remote = this.call_video.remote.clone();
    let local = this.call_video.local.clone();
    let error = this.call_video.error.clone();
    let has_remote = remote.is_some();
    let width = 480. * scale;
    let height = 270. * scale;
    crate::motion::enter(
        "call-video-in",
        div()
            .relative()
            .w(px(width))
            .h(px(height))
            .rounded_lg()
            .overflow_hidden()
            .shadow_lg()
            .bg(rgb(0x111111))
            .when_some(remote, |panel, frame| {
                panel.child(img(frame).w_full().h_full().object_fit(ObjectFit::Cover))
            })
            .when(!has_remote, |panel| {
                panel.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .child(
                            Icon::new(WhatfastIcon::Video)
                                .with_size(px(34. * scale))
                                .text_color(rgb(0xffffff66)),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(0xffffff99))
                                .child(i18n::t("Waiting for video")),
                        ),
                )
            })
            // La camara propia, chica, sobre la esquina de la imagen del otro.
            .when_some(local, |panel, frame| {
                panel.child(
                    div()
                        .absolute()
                        .bottom(px(8. * scale))
                        .right(px(8. * scale))
                        .w(px(144. * scale))
                        .h(px(81. * scale))
                        .rounded_md()
                        .overflow_hidden()
                        .border_1()
                        .border_color(rgba(0xffffff44))
                        .bg(rgb(0x000000))
                        .child(img(frame).w_full().h_full().object_fit(ObjectFit::Cover)),
                )
            })
            .when_some(error, |panel, message| {
                panel.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .px_2()
                        .py_1()
                        .bg(rgba(0x000000b3))
                        .text_xs()
                        .text_color(rgb(0xffffffcc))
                        .child(message),
                )
            }),
        0.0,
        crate::motion::QUICK_MS,
    )
    .into_any_element()
}

/// The width the conversation keeps: the window minus the rail, the column
/// of the chats when it is visible and the panel of the members when it is
/// open. It is never negative: a tiny window leaves the other columns their
/// room instead of pushing them out.
fn conversation_width(
    viewport: gpui::Pixels,
    rail: gpui::Pixels,
    sidebar: gpui::Pixels,
    members: gpui::Pixels,
) -> gpui::Pixels {
    (viewport - rail - sidebar - members).max(px(0.))
}

/// The widest a bubble can be in the space the conversation has.
///
/// The limit lives in unscaled pixels and is multiplied by the scale of the
/// interface: a profile that reads at 150 % gets wider bubbles, not the same
/// 536 physical pixels with bigger letters inside. A narrow window still
/// wins: no bubble is wider than the column that holds it.
fn conversation_bubble_width(available: gpui::Pixels, scale: f32) -> gpui::Pixels {
    let scale = scale.max(1.);
    // El tope es el ancho del texto mas el relleno de los lados: a 150 % el
    // globo mide 804 px fisicos, pero sigue cabiendo el mismo numero de
    // caracteres por renglon que a 100 %.
    let max_unscaled = TEXT_MAX_WIDTH + 24.;
    // El relleno de la lista a los dos lados: sin restarlo, una burbuja del
    // ancho maximo (una foto, la rejilla de un bot) se salia de la columna y
    // el ultimo renglon se cortaba contra el borde.
    let column = (available - px(32. * scale)).max(px(160. * scale));
    let unscaled = (f32::from(column) / scale).clamp(160., max_unscaled);
    px(unscaled * scale).min(column)
}
