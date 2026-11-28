//! The tray of the pictures the user stages before sending them.
//!
//! port: the reference (WhatsApp Web) does not send a picture the moment it
//! arrives: the pasted or picked pictures wait over the field of the message
//! as thumbnails, with the button that adds more and the cross that drops
//! one, and they go out when the user presses send. The native client used to
//! send a pasted picture right away; this module is that missing step.
//!
//! The tray is state here and pixels in `crate::render` and `crate::app`: the
//! module owns both halves, the same way `crate::attachments` owns the card
//! of a file that comes with a message.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, Context, ElementId, FontWeight, Hsla, ImageSource,
    InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, div, img, px, rgb, rgba,
};
use gpui_component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};

use crate::app::Whatfast;
use crate::attachments::format_bytes;
use crate::icons::WhatfastIcon;
use crate::media_editor::to_render_image;
use crate::text::validate_image_message;
use whatfast_i18n as i18n;
use whatfast_protocol::AttachmentKind;

/// How many pictures the tray holds at most.
///
/// port: the compose box of the reference accepts up to thirty pictures; the
/// native client keeps a smaller number, because every picture holds a
/// thumbnail in memory.
pub(crate) const MAX_PENDING_IMAGES: usize = 32;

/// How many files the tray holds at most.
pub(crate) const MAX_PENDING_FILES: usize = 32;

/// How long the card of a dropped file stays on screen.
pub(crate) const DROP_FLASH_DURATION: Duration = Duration::from_millis(1700);

/// The radius of one file of the tray, before the scale.
const FILE_CHIP_RADIUS: f32 = 10.;

/// The side of one thumbnail, before the scale.
const THUMB: f32 = 62.;
/// The gap between two thumbnails, before the scale.
const THUMB_GAP: f32 = 8.;
/// The padding of the tray, before the scale.
const TRAY_PADDING: f32 = 8.;
/// The radius of a thumbnail, before the scale.
const THUMB_RADIUS: f32 = 8.;
/// The side of the badge of a thumbnail, before the scale.
const BADGE: f32 = 20.;
/// The edge of the buffer of a thumbnail: twice its box, so the picture stays
/// sharp on the screens of double density.
const THUMB_BUFFER: u32 = 124;

/// The green of the reference: the border of the picture that is selected and
/// the colour of the interface that the rest of the app already uses.
const GREEN: u32 = 0x25d366;

/// One picture that is waiting for the send button.
#[derive(Clone)]
pub(crate) struct PendingImage {
    /// The number that names the thumbnail in the tree of the interface.
    pub(crate) id: u64,
    /// The file that goes to the backend when the user sends it.
    pub(crate) path: PathBuf,
    /// The picture, already squared and reduced to the size of the box.
    ///
    /// It is `None` when the decoder could not read the file: the thumbnail
    /// then shows the icon of a file and the picture still may be sent.
    pub(crate) thumbnail: Option<Arc<gpui::RenderImage>>,
}

/// The pictures that wait for the send button, in the order the user picked
/// them.
#[derive(Default)]
pub(crate) struct PendingImages {
    images: Vec<PendingImage>,
    /// The picture whose options are shown: the one with the green border.
    selected: usize,
    next_id: u64,
}

impl PendingImages {
    /// The pictures of the tray, in the order the user picked them.
    pub(crate) fn images(&self) -> &[PendingImage] {
        &self.images
    }

    /// One picture of the tray.
    pub(crate) fn get(&self, index: usize) -> Option<&PendingImage> {
        self.images.get(index)
    }

    /// Whether the tray is empty, which is when the composer sends its text.
    pub(crate) fn is_empty(&self) -> bool {
        self.images.is_empty()
    }

    /// Whether one more picture fits.
    pub(crate) fn can_add_more(&self) -> bool {
        self.images.len() < MAX_PENDING_IMAGES
    }

    /// The picture whose options are shown.
    pub(crate) fn selected_index(&self) -> usize {
        self.selected
    }

    /// Puts the options of one picture in front.
    pub(crate) fn select(&mut self, index: usize) {
        if index < self.images.len() {
            self.selected = index;
        }
    }

    /// Adds one picture, after checking that it may be sent.
    ///
    /// port: the checks are the ones of the send button of the reference: a
    /// picture that is too big or has a format that WhatsApp does not take
    /// never reaches the tray.
    pub(crate) fn stage(&mut self, path: PathBuf) -> Result<(), String> {
        if !self.can_add_more() {
            return Err(format!(
                "You can send up to {MAX_PENDING_IMAGES} photos at once"
            ));
        }
        // The caption is checked again when the pictures go out: here the
        // picture is the only thing that matters.
        validate_image_message(&path, "")?;
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.images.push(pending_image(path, id));
        self.selected = self.images.len() - 1;
        Ok(())
    }

    /// Replaces the picture of one file with the one the editor wrote.
    ///
    /// Returns `false` when the file was not in the tray, so the caller can
    /// stage the edited picture as a new one.
    pub(crate) fn replace(&mut self, source: &Path, path: PathBuf) -> bool {
        let Some(index) = self
            .images
            .iter()
            .position(|image| image.path.as_path() == source)
        else {
            return false;
        };
        let id = self.images[index].id;
        self.images[index] = pending_image(path, id);
        self.selected = index;
        true
    }

    /// Drops one picture of the tray.
    pub(crate) fn remove(&mut self, index: usize) {
        if index >= self.images.len() {
            return;
        }
        self.images.remove(index);
        if self.selected > index {
            self.selected -= 1;
        }
        if self.selected >= self.images.len() {
            self.selected = self.images.len().saturating_sub(1);
        }
    }

    /// Empties the tray and returns what it held, for the send.
    pub(crate) fn take_all(&mut self) -> Vec<PendingImage> {
        self.selected = 0;
        std::mem::take(&mut self.images)
    }

    /// Empties the tray.
    pub(crate) fn clear(&mut self) {
        self.selected = 0;
        self.images.clear();
    }
}

/// One file that is not a picture, waiting for the send button.
#[derive(Clone)]
pub(crate) struct PendingFile {
    /// The number that names the file in the tree of the interface.
    pub(crate) id: u64,
    /// The file that goes to the backend when the user sends it.
    pub(crate) path: PathBuf,
    /// The name of the file, as the user knows it.
    pub(crate) name: String,
    pub(crate) size: u64,
    pub(crate) kind: AttachmentKind,
}

/// The files that wait for the send button.
///
/// A dropped file lands here instead of going out at once: the tray shows
/// its name and size, the field takes the caption, and the send button is the
/// one that puts it in the conversation.
#[derive(Default)]
pub(crate) struct PendingFiles {
    files: Vec<PendingFile>,
    next_id: u64,
}

impl PendingFiles {
    pub(crate) fn files(&self) -> &[PendingFile] {
        &self.files
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Adds one file, after checking that the backend can read it.
    pub(crate) fn stage(
        &mut self,
        path: PathBuf,
        kind: AttachmentKind,
    ) -> Result<(), String> {
        if self.files.len() >= MAX_PENDING_FILES {
            return Err(i18n::t_args(
                "You can send up to {n} files at once",
                &[("n", &MAX_PENDING_FILES.to_string())],
            ));
        }
        let metadata = std::fs::metadata(&path)
            .map_err(|_| i18n::t("The selected file cannot be read").to_string())?;
        if !metadata.is_file() || metadata.len() == 0 {
            return Err(i18n::t("The selected file is empty").into());
        }
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.files.push(PendingFile {
            id,
            path,
            name,
            size: metadata.len(),
            kind,
        });
        Ok(())
    }

    /// Drops one file of the tray.
    pub(crate) fn remove(&mut self, index: usize) {
        if index < self.files.len() {
            self.files.remove(index);
        }
    }

    /// Empties the tray and returns what it held, for the send.
    pub(crate) fn take_all(&mut self) -> Vec<PendingFile> {
        std::mem::take(&mut self.files)
    }

    pub(crate) fn clear(&mut self) {
        self.files.clear();
    }
}

/// The card that says a dropped file landed over the field of the message.
///
/// It names the files and goes away on its own; the tray is what stays.
pub(crate) struct DropFlash {
    pub(crate) files: Vec<(String, u64)>,
    /// Tells one drop from the next, so a late timer does not clear a newer
    /// card.
    pub(crate) serial: u64,
}

/// The name and the size of one file, for the card of the drop.
pub(crate) fn file_label(path: &Path) -> (String, u64) {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let size = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    (name, size)
}

/// One picture, ready for the tray, with its thumbnail.
fn pending_image(path: PathBuf, id: u64) -> PendingImage {
    let thumbnail = load_thumbnail(&path);
    PendingImage {
        id,
        path,
        thumbnail,
    }
}

/// The picture of one file, squared and reduced to the size of the box.
///
/// A picture that cannot be decoded leaves the thumbnail empty, and the tray
/// paints the icon of a file instead: the file may still be a picture that
/// WhatsApp takes.
fn load_thumbnail(path: &Path) -> Option<Arc<gpui::RenderImage>> {
    let decoded = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?
        .into_rgba8();
    let (width, height) = decoded.dimensions();
    let side = width.min(height);
    if side == 0 {
        return None;
    }
    // The square of the middle: the box of the thumbnail paints the whole
    // picture, so the sides are cut instead of leaving an empty band.
    let square = image::imageops::crop_imm(
        &decoded,
        (width - side) / 2,
        (height - side) / 2,
        side,
        side,
    )
    .to_image();
    let reduced = image::imageops::resize(
        &square,
        THUMB_BUFFER,
        THUMB_BUFFER,
        image::imageops::FilterType::Triangle,
    );
    Some(Arc::new(to_render_image(&reduced)))
}

impl Whatfast {
    /// The tray of the pictures that wait for the send button.
    ///
    /// It sits between the list of the messages and the field of the message,
    /// so the field never covers it, and it grows the footer instead of
    /// floating over the conversation.
    pub(crate) fn render_pending_images(&self, cx: &mut Context<Self>) -> gpui::Div {
        let scale = self.ui_scale;
        // The colours of the theme are copied before the listeners borrow the
        // window: the theme lives in the context the listeners take.
        let theme = cx.theme();
        let accent = Hsla::from(rgb(GREEN));
        let border = theme.border;
        let muted = theme.muted;
        let muted_foreground = theme.muted_foreground;
        let surface = theme.secondary;
        let foreground = theme.foreground;
        let background = theme.background;
        let selected_index = self.pending_images.selected_index();

        h_flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(THUMB_GAP * scale))
            .px(px(TRAY_PADDING * scale))
            .py(px(TRAY_PADDING * scale))
            .border_t_1()
            .border_color(border)
            .bg(background)
            .overflow_hidden()
            .children(
                self.pending_images
                    .images()
                    .iter()
                    .enumerate()
                    .map(|(index, image)| {
                        let selected = index == selected_index;
                        let id = image.id;
                        let picture = image.thumbnail.clone();
                        let body = match picture {
                            Some(picture) => img(ImageSource::Render(picture))
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                                .into_any_element(),
                            None => div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    Icon::new(WhatfastIcon::Attach)
                                        .with_size(px(24. * scale))
                                        .text_color(muted_foreground),
                                )
                                .into_any_element(),
                        };
                        div()
                            .id(("pending-image", id))
                            .relative()
                            .flex_none()
                            .size(px(THUMB * scale))
                            .rounded(px(THUMB_RADIUS * scale))
                            .overflow_hidden()
                            .border_2()
                            .border_color(if selected { accent } else { border })
                            .bg(muted)
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_pending_image(index, cx);
                            }))
                            .child(body)
                            // The cross that drops the picture, at the top
                            // right corner, like the reference.
                            .child(
                                div()
                                    .id(("remove-pending-image", id))
                                    .absolute()
                                    .top(px(2. * scale))
                                    .right(px(2. * scale))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(BADGE * scale))
                                    .rounded_full()
                                    .bg(rgba(0x000000b8))
                                    .hover(|style| style.bg(rgba(0x000000e6)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.remove_pending_image(index, window, cx);
                                        cx.notify();
                                    }))
                                    .child(
                                        Icon::new(WhatfastIcon::Close)
                                            .with_size(px(12. * scale))
                                            .text_color(rgb(0xffffff)),
                                    ),
                            )
                            // The pencil of the editor, on the picture whose
                            // options are in front.
                            .when(selected, |thumb| {
                                thumb.child(
                                    div()
                                        .id(("edit-pending-image", id))
                                        .absolute()
                                        .bottom(px(2. * scale))
                                        .right(px(2. * scale))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .size(px(BADGE * scale))
                                        .rounded_full()
                                        .bg(rgba(0x000000b8))
                                        .hover(|style| style.bg(rgba(0x000000e6)))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.edit_pending_image(index, window, cx);
                                            cx.notify();
                                        }))
                                        .child(
                                            Icon::new(WhatfastIcon::Edit)
                                                .with_size(px(12. * scale))
                                                .text_color(rgb(0xffffff)),
                                        ),
                                )
                            })
                            // La foto entra con el mismo golpe que el archivo
                            // que se acaba de soltar: crece y se asienta.
                            .with_animation(
                                ElementId::named_usize("pending-image-in", id as usize),
                                Animation::new(Duration::from_millis(240))
                                    .with_easing(|t: f32| 1.0 - (1.0 - t).powi(3)),
                                move |thumb, progress| {
                                    thumb
                                        .opacity(progress)
                                        .mt(px((1.0 - progress) * 6.0 * scale))
                                },
                            )
                    }),
            )
            // The square that adds more pictures, while there is room.
            .when(self.pending_images.can_add_more(), |row| {
                row.child(
                    div()
                        .id("add-pending-image")
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(THUMB * scale))
                        .rounded(px(THUMB_RADIUS * scale))
                        .border_1()
                        .border_color(border)
                        .bg(surface)
                        .cursor_pointer()
                        .hover(move |style| style.bg(muted))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.choose_image(window, cx);
                        }))
                        .child(
                            Icon::new(IconName::Plus)
                                .with_size(px(24. * scale))
                                .text_color(foreground),
                        ),
                )
            })
    }

    /// The tray of the files that wait for the send button.
    ///
    /// Every dropped file lands here with its name, its icon and its size:
    /// nothing goes out until the user presses send, and the text of the
    /// field becomes its caption.
    pub(crate) fn render_pending_files(&self, cx: &mut Context<Self>) -> gpui::Div {
        let scale = self.ui_scale;
        let theme = cx.theme();
        let border = theme.border;
        let surface = theme.secondary;
        let muted = theme.muted;
        let muted_foreground = theme.muted_foreground;
        let foreground = theme.foreground;
        let background = theme.background;
        h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .gap(px(THUMB_GAP * scale))
            .px(px(TRAY_PADDING * scale))
            .py(px(TRAY_PADDING * scale))
            .when(self.pending_images.is_empty(), |row| {
                row.border_t_1().border_color(border)
            })
            .bg(background)
            .overflow_hidden()
            .children(
                self.pending_files
                    .files()
                    .iter()
                    .enumerate()
                    .map(|(index, file)| {
                        let id = file.id;
                        let name = file.name.clone();
                        let size = format_bytes(file.size);
                        let icon = match file.kind {
                            AttachmentKind::Video => WhatfastIcon::Video,
                            AttachmentKind::Audio => WhatfastIcon::Mic,
                            _ => WhatfastIcon::Document,
                        };
                        h_flex()
                            .id(("pending-file", id))
                            .relative()
                            .flex_none()
                            .max_w(px(300. * scale))
                            .items_center()
                            .gap(px(8. * scale))
                            .pl(px(8. * scale))
                            .pr(px(30. * scale))
                            .py(px(6. * scale))
                            .rounded(px(FILE_CHIP_RADIUS * scale))
                            .border_1()
                            .border_color(border)
                            .bg(surface)
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(30. * scale))
                                    .rounded(px(8. * scale))
                                    .bg(muted)
                                    .child(
                                        Icon::new(icon)
                                            .with_size(px(16. * scale))
                                            .text_color(muted_foreground),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(foreground)
                                            .child(name),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_foreground)
                                            .child(size),
                                    ),
                            )
                            // La cruz que saca el archivo del mensaje.
                            .child(
                                div()
                                    .id(("remove-pending-file", id))
                                    .absolute()
                                    .top(px(3. * scale))
                                    .right(px(3. * scale))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(20. * scale))
                                    .rounded_full()
                                    .hover(move |style| style.bg(muted))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.remove_pending_file(index, window, cx);
                                        cx.notify();
                                    }))
                                    .child(
                                        Icon::new(WhatfastIcon::Close)
                                            .with_size(px(12. * scale))
                                            .text_color(muted_foreground),
                                    ),
                            )
                            // El archivo cae en la bandeja: entra un poco mas
                            // abajo y se asienta con la opacidad.
                            .with_animation(
                                ElementId::named_usize("pending-file-in", id as usize),
                                Animation::new(Duration::from_millis(260))
                                    .with_easing(|t: f32| 1.0 - (1.0 - t).powi(3)),
                                move |chip, progress| {
                                    chip.opacity(progress)
                                        .mt(px((1.0 - progress) * 8.0 * scale))
                                },
                            )
                    }),
            )
    }

    /// The card that says a dropped file landed over the field of the message.
    ///
    /// It names the files and fades away on its own; the tray below is what
    /// stays and waits for the send button.
    pub(crate) fn render_drop_flash(&self, cx: &mut Context<Self>) -> gpui::Div {
        let scale = self.ui_scale;
        let Some(flash) = self.drop_flash.as_ref() else {
            return div();
        };
        let theme = cx.theme();
        let dark = theme.mode.is_dark();
        let foreground = theme.foreground;
        let muted_foreground = theme.muted_foreground;
        let count = flash.files.len();
        let title = if count == 1 {
            i18n::t("Ready to send").to_string()
        } else {
            i18n::t_args(
                "{n} attachments ready to send",
                &[("n", &count.to_string())],
            )
        };
        let detail = if count == 1 {
            let (name, size) = &flash.files[0];
            format!("{name}  ·  {}", format_bytes(*size))
        } else {
            let names: Vec<&str> = flash
                .files
                .iter()
                .take(2)
                .map(|(name, _)| name.as_str())
                .collect();
            let rest = count - names.len();
            if rest == 0 {
                names.join(", ")
            } else {
                i18n::t_args(
                    "{names} and {n} more",
                    &[("names", &names.join(", ")), ("n", &rest.to_string())],
                )
            }
        };
        let serial = flash.serial;
        div()
            .flex()
            .justify_center()
            .px(px(12. * scale))
            .mb(px(8. * scale))
            .child(
                h_flex()
                    .id("drop-flash")
                    .max_w(px(460. * scale))
                    .items_center()
                    .gap(px(10. * scale))
                    .pl(px(10. * scale))
                    .pr(px(14. * scale))
                    .py(px(8. * scale))
                    .rounded(px(14. * scale))
                    .border_1()
                    .border_color(rgba(0x25d36659))
                    .bg(if dark {
                        rgba(0x10231bf2)
                    } else {
                        rgba(0xf4fff7f7)
                    })
                    .shadow_lg()
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(28. * scale))
                            .rounded_full()
                            .bg(rgb(0x25d366))
                            .child(
                                Icon::new(WhatfastIcon::Check)
                                    .with_size(px(17. * scale))
                                    .text_color(rgb(0x0b141a)),
                            ),
                    )
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(foreground)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(muted_foreground)
                                    .child(detail),
                            ),
                    )
                    .with_animation(
                        ElementId::named_usize("drop-flash", serial as usize),
                        Animation::new(DROP_FLASH_DURATION),
                        move |card, progress| {
                            let appear = (progress / 0.12).clamp(0.0, 1.0);
                            let leave = if progress > 0.80 {
                                ((1.0 - progress) / 0.20).clamp(0.0, 1.0)
                            } else {
                                1.0
                            };
                            card.opacity((appear * leave).clamp(0.0, 1.0))
                        },
                    ),
            )
    }
}

