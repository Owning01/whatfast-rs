//! Las burbujas, el visor a pantalla completa y el modal de los Zaps.

use super::*;

use gpui::AnimationExt as _;
use std::time::{Duration, Instant};

/// El verde electrico del acento de un Zap.
const ZAP_GREEN: u32 = 0x10b981;
/// El verde claro del rayo encendido.
const ZAP_BRIGHT: u32 = 0x34d399;
/// El verde casi blanco de la barra de progreso.
const ZAP_GLOW: u32 = 0x6ee7b7;
/// El verde oscuro del fondo del visor.
const ZAP_BACKDROP: u32 = 0x050a08;

/// Alto de la fila de la cabecera de la burbuja de un Zap.
const ZAP_HEADER_H: f32 = 22.0;
/// Alto de la fila de la hora y la tilde.
const ZAP_FOOTER_H: f32 = 18.0;
/// Alto de una linea de pie de foto.
const ZAP_CAPTION_H: f32 = 18.0;

/// Ancho maximo de la pila de Zaps.
const ZAP_PILE_WIDTH: f32 = 236.0;
/// Lo que sobresale cada tarjeta de atras por arriba.
const ZAP_PILE_PEEK: f32 = 8.0;
/// El relleno interior de la tarjeta de adelante.
const ZAP_PILE_PADDING: f32 = 8.0;
/// Alto de la cabecera de la pila.
const ZAP_PILE_HEADER: f32 = 22.0;
/// Alto de la vista previa de la pila.
const ZAP_PILE_IMAGE: f32 = 152.0;
/// Alto del pie de la pila.
const ZAP_PILE_FOOTER: f32 = 18.0;
/// El hueco entre los hijos de la pila.
const ZAP_PILE_GAP: f32 = 4.0;
/// El alto total de la burbuja de la pila, antes de la escala.
const ZAP_PILE_HEIGHT: f32 = ZAP_PILE_PEEK
    + ZAP_PILE_PADDING * 2.0
    + ZAP_PILE_HEADER
    + ZAP_PILE_GAP
    + ZAP_PILE_IMAGE
    + ZAP_PILE_GAP
    + ZAP_PILE_FOOTER;

/// El alto de la pila de Zaps, para la medida de la lista virtual.
pub(crate) fn zap_pile_height(scale: f32) -> Pixels {
    px(ZAP_PILE_HEIGHT * scale)
}

/// Si el mensaje es un Zap activo con una foto o un video que se puede abrir.
pub(crate) fn zap_is_active_visual(message: &proto::Message, now: i64) -> bool {
    zap_active_at(message, now)
        && match message.content.as_ref() {
            Some(proto::message::Content::Image(image)) => !image.sticker,
            Some(proto::message::Content::Attachment(attachment)) => {
                crate::video::is_video(attachment)
            }
            _ => false,
        }
}

/// El texto del pie de un Zap, si trae uno distinto del relleno "Zap".
fn zap_caption_from(message: &proto::Message) -> String {
    let caption = match message.content.as_ref() {
        Some(proto::message::Content::Image(image)) => image.caption.trim(),
        Some(proto::message::Content::Attachment(attachment)) => attachment.caption.trim(),
        _ => "",
    };
    if caption == "Zap" {
        String::new()
    } else {
        caption.to_string()
    }
}

/// El rayo del Zap: un icono SVG filoso, con pulso cuando esta activo y un
/// golpe corto cuando aparece.
fn zap_lightning_badge(id: &str, active: bool, size: f32) -> gpui::AnyElement {
    let inner = div()
        .size(px(size))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(if active {
            rgba(0x10b98144)
        } else {
            rgba(0x80808022)
        })
        .border_1()
        .border_color(if active {
            rgb(ZAP_BRIGHT)
        } else {
            rgba(0x80808066)
        })
        .child(
            Icon::new(WhatfastIcon::Zap)
                .with_size(px(size * 0.62))
                .text_color(if active {
                    rgb(ZAP_BRIGHT)
                } else {
                    rgb(0x8a8a8a)
                }),
        );
    if active {
        let pulsing = crate::motion::zap_pulse(format!("zap-pulse-{id}"), inner);
        crate::motion::zap_burst(
            format!("zap-burst-{id}"),
            div().flex_none().child(pulsing),
            -7.0,
        )
        .into_any_element()
    } else {
        inner.into_any_element()
    }
}

impl Whatfast {
    /// El relleno vertical de la burbuja de un Zap, igual en la medida y en
    /// el dibujo.
    fn zap_vertical_padding(&self, index: usize) -> Pixels {
        let starts_cluster = self.starts_cluster(index);
        let base = if self.density == Density::Compact {
            if starts_cluster { 4.0 } else { 3.0 }
        } else if starts_cluster {
            7.0
        } else {
            5.0
        };
        px(base * self.ui_scale)
    }

    /// El tamano de la foto o de la caja del video de un Zap, con el ancho
    /// del texto de la burbuja ya descontado.
    fn zap_image_area_for_text_width(
        &self,
        message: &proto::Message,
        text_width: Pixels,
    ) -> (Pixels, Pixels) {
        let scale = self.ui_scale;
        match message.content.as_ref() {
            Some(proto::message::Content::Image(image)) => {
                image_render_size(image, scale, text_width)
            }
            Some(proto::message::Content::Attachment(attachment))
                if crate::video::is_video(attachment) =>
            {
                let (width, height) =
                    crate::video::video_box_size(attachment.width, attachment.height, scale);
                let max_width = f32::from(text_width);
                let source = width;
                if source <= 0.0 {
                    return (px(0.), px(0.));
                }
                let fitted = source.min(max_width);
                let fitted_height = height * (fitted / source);
                (px(fitted), px(fitted_height))
            }
            _ => (px(0.), px(0.)),
        }
    }

    /// El tamano de la foto o de la caja del video de un Zap a partir del
    /// ancho de la burbuja.
    fn zap_image_area(&self, message: &proto::Message, bubble_width: Pixels) -> (Pixels, Pixels) {
        let scale = self.ui_scale;
        let text_width = px((f32::from(bubble_width) - 24.0 * scale).max(80.0));
        self.zap_image_area_for_text_width(message, text_width)
    }

    /// Mide la burbuja de un Zap suelto con las mismas sumas que la dibuja.
    pub(crate) fn measure_zap_message_height(
        &self,
        index: usize,
        bubble_width: Pixels,
        _font_size: Pixels,
        _window: &mut Window,
    ) -> Pixels {
        let scale = self.ui_scale;
        let message = &self.store.messages[index];
        let padding = self.zap_vertical_padding(index) * 2.0;
        // En la medida de la lista, `bubble_width` ya es el ancho del texto.
        let (_, image_height) = self.zap_image_area_for_text_width(message, bubble_width);
        let caption_height = if zap_caption_from(message).is_empty() {
            px(0.)
        } else {
            px(ZAP_CAPTION_H * scale)
        };
        let mut blocks = 2; // cabecera y pie
        if image_height > px(0.) {
            blocks += 1;
        }
        if caption_height > px(0.) {
            blocks += 1;
        }
        let gap = px(4.0 * scale * (blocks - 1) as f32);
        padding
            + px(ZAP_HEADER_H * scale)
            + image_height
            + caption_height
            + px(ZAP_FOOTER_H * scale)
            + gap
    }

    /// Dibuja la burbuja de un Zap suelto: activo con su rayo y su cuenta
    /// regresiva, o vencido con la foto apagada y "Zap vencido".
    pub(crate) fn render_zap_message(
        &self,
        index: usize,
        bubble_width: Pixels,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let scale = self.ui_scale;
        let message = &self.store.messages[index];
        let now = zap_now_ms();
        let expired = zap_expired_at(message, now);
        let active = zap_active_at(message, now);
        let chat_id = message.chat_id.clone();
        let message_id = message.id.clone();
        let from_me = message.from_me;
        let starts_cluster = self.starts_cluster(index);
        let caption = zap_caption_from(message);
        let expires_at = zap_expires_at_ms(message);
        let image = match message.content.as_ref() {
            Some(proto::message::Content::Image(image)) => Some(image.clone()),
            _ => None,
        };
        let video = match message.content.as_ref() {
            Some(proto::message::Content::Attachment(attachment))
                if crate::video::is_video(attachment) =>
            {
                Some(attachment.clone())
            }
            _ => None,
        };
        let (image_width, image_height) = self.zap_image_area(message, bubble_width);
        let image_path = if let Some(image) = image.as_ref() {
            let row_path = image_row_path(image).to_string();
            let viewer_path = image_viewer_path(image).to_string();
            image_source_candidates(image, &row_path, &viewer_path)
                .into_iter()
                .find(|path| !path.is_empty() && self.store.media_exists(path))
                .unwrap_or_default()
                .to_string()
        } else {
            String::new()
        };
        let is_video = video.is_some();
        let cached = if is_video {
            video.as_ref().is_some_and(|video| {
                !video.local_path.is_empty() && self.store.media_exists(&video.local_path)
            })
        } else {
            !image_path.is_empty()
        };
        let (bubble_in, bubble_out) = tokens::bubble_colors(&self.active_theme());
        let bubble_color: gpui::Hsla = if from_me {
            gpui::Hsla::from(bubble_out)
        } else {
            gpui::Hsla::from(bubble_in)
        };
        let remaining_label = if active {
            zap_remaining_label(expires_at, now)
        } else {
            i18n::t("Zap expired").to_string()
        };
        let time_label = bubble_time_label(
            message.timestamp_ms,
            local_offset_minutes(message.timestamp_ms),
        );
        let status_glyph = if from_me {
            message_status_glyph(message.status())
        } else {
            None
        };
        let status_color = match status_glyph {
            Some(StatusGlyph::Read) => {
                if cx.theme().is_dark() {
                    rgb(0x53bdeb).into()
                } else {
                    rgb(0x34b7f1).into()
                }
            }
            Some(StatusGlyph::Failed) => cx.theme().danger,
            _ => cx.theme().muted_foreground,
        };
        let starred = self.store.message_is_starred(&chat_id, &message_id);
        let meta_text = if message.edited {
            i18n::t("edited").to_string()
        } else {
            String::new()
        };
        let selecting = self.message_selection.is_some();
        let checked = self
            .message_selection
            .as_ref()
            .is_some_and(|selection| selection.ids.contains(&message_id));
        let view_chat_id = chat_id.clone();
        let view_message_id = message_id.clone();
        let menu_message_id = message_id.clone();
        let selection_message_id = message_id.clone();
        let bubble_scale = scale;

        let header = h_flex()
            .w_full()
            .h(px(ZAP_HEADER_H * scale))
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .gap(px(6. * scale))
                    .child(zap_lightning_badge(
                        &format!("msg-{message_id}"),
                        active,
                        18. * scale,
                    ))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if active {
                                gpui::Hsla::from(rgb(ZAP_BRIGHT))
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(i18n::t("Zap")),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if active {
                        gpui::Hsla::from(tokens::bubble_text_colors(&self.active_theme()).1)
                    } else {
                        cx.theme().muted_foreground
                    })
                    .child(remaining_label),
            );

        let media_label = if is_video {
            i18n::t("Loading the video…").to_string()
        } else {
            i18n::t("Loading the photo…").to_string()
        };
        let media = div()
            .id(("zap-media", index))
            .w(image_width)
            .h(image_height)
            .max_w_full()
            .relative()
            .overflow_hidden()
            .rounded_md()
            .bg(if is_video {
                rgb(0x0b1412).into()
            } else {
                cx.theme().secondary
            })
            .when(!is_video && cached, |container| {
                container.child(
                    img(PathBuf::from(image_path.clone()))
                        .id(("zap-media-image", index))
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
            })
            .when(is_video, |container| {
                container.child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .size(px(46. * scale))
                                .rounded_full()
                                .bg(rgba(0x00000099))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    Icon::new(WhatfastIcon::Play)
                                        .with_size(px(22. * scale))
                                        .text_color(rgb(0xffffff)),
                                ),
                        ),
                )
            })
            .when(!cached && !is_video, |container| {
                container.child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .px_3()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(media_label),
                )
            })
            .when(active, |container| {
                container
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_zap_viewer(
                            view_chat_id.clone(),
                            std::slice::from_ref(&view_message_id),
                            0,
                            window,
                            cx,
                        );
                        cx.notify();
                    }))
            })
            .when(expired, |container| {
                container.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(rgba(0x000000b8))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .child(
                            Icon::new(WhatfastIcon::Zap)
                                .with_size(px(24. * scale))
                                .text_color(rgba(0xffffff99)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(0xffffff))
                                .child(i18n::t("Zap expired")),
                        ),
                )
            });

        let footer = h_flex()
            .w_full()
            .h(px(ZAP_FOOTER_H * scale))
            .items_center()
            .justify_end()
            .gap(px(3. * scale))
            .when(starred, |row| {
                row.child(
                    Icon::new(IconName::StarFill)
                        .with_size(px(11. * scale))
                        .text_color(cx.theme().accent),
                )
            })
            .when(!meta_text.is_empty(), |row| {
                row.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(meta_text.clone()),
                )
            })
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(time_label),
            )
            .when_some(status_glyph, |row, glyph| {
                row.child(status_tick(glyph, status_color, scale))
            });

        let bubble = v_flex()
            .id(("zap-bubble", index))
            .max_w(bubble_width)
            .px(px(12. * bubble_scale))
            .py(self.zap_vertical_padding(index))
            .gap(px(4. * bubble_scale))
            .relative()
            .rounded_lg()
            .bg(bubble_color)
            .border_1()
            .border_color(if active {
                rgb(ZAP_BRIGHT)
            } else {
                rgba(0x80808055)
            })
            .when(from_me, |bubble| bubble.self_end())
            .when(!from_me, |bubble| bubble.self_start())
            .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if !event.is_secondary() {
                    return;
                }
                let position = event
                    .mouse_position()
                    .unwrap_or_else(|| window.mouse_position());
                this.open_message_menu(menu_message_id.clone(), position, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(header)
            .when(image_height > px(0.), |bubble| bubble.child(media))
            .when(!caption.is_empty(), |bubble| {
                bubble.child(
                    div()
                        .w_full()
                        .h(px(ZAP_CAPTION_H * scale))
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .truncate()
                                .text_sm()
                                .text_color(gpui::Hsla::from(
                                    tokens::bubble_text_colors(&self.active_theme()).1,
                                ))
                                .child(caption),
                        ),
                )
            })
            .child(footer);

        v_flex()
            .w_full()
            .when(
                index > 0 && starts_cluster && !self.starts_a_day(index),
                |col| col.pt(px(CLUSTER_SEPARATOR_GAP * scale)),
            )
            .when_some(self.day_separator_label(index), |column, label| {
                column.child(
                    div().flex().justify_center().py_2().child(
                        div()
                            .h(px(DAY_SEPARATOR_HEIGHT))
                            .px_3()
                            .items_center()
                            .rounded_full()
                            .bg(cx.theme().secondary)
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(label),
                    ),
                )
            })
            .child({
                let row = h_flex()
                    .w_full()
                    .items_center()
                    .when(from_me, |row| row.justify_end())
                    .when(!from_me, |row| row.justify_start())
                    .when(checked, |row| {
                        row.rounded_md().bg(cx.theme().accent.opacity(0.12))
                    })
                    .when(selecting, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .mr_2()
                                .size(px(22. * scale))
                                .rounded_full()
                                .border_1()
                                .border_color(if checked {
                                    cx.theme().accent
                                } else {
                                    cx.theme().muted_foreground
                                })
                                .bg(if checked {
                                    cx.theme().accent
                                } else {
                                    gpui::transparent_black()
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(checked, |box_| {
                                    box_.child(
                                        Icon::new(IconName::Check)
                                            .with_size(px(13. * scale))
                                            .text_color(cx.theme().accent_foreground),
                                    )
                                }),
                        )
                    });
                row.child(div().relative().child(bubble).when(selecting, |wrapper| {
                    wrapper.child(
                        div()
                            .id(("zap-selection", index))
                            .absolute()
                            .inset_0()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_message_selection(selection_message_id.clone(), cx);
                                cx.notify();
                            })),
                    )
                }))
            })
    }

    /// Dibuja la pila de Zaps activos del mismo remitente.
    pub(crate) fn render_zap_pile(
        &self,
        indices: &[usize],
        bubble_width: Pixels,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let scale = self.ui_scale;
        let first_index = indices[0];
        let first = &self.store.messages[first_index];
        let last = &self.store.messages[indices[indices.len() - 1]];
        let now = zap_now_ms();
        let from_me = first.from_me;
        let chat_id = first.chat_id.clone();
        let starts_cluster = self.starts_cluster(first_index);
        let (bubble_in, bubble_out) = tokens::bubble_colors(&self.active_theme());
        let bubble_color: gpui::Hsla = if from_me {
            gpui::Hsla::from(bubble_out)
        } else {
            gpui::Hsla::from(bubble_in)
        };
        let pile_width = bubble_width.min(px(ZAP_PILE_WIDTH * scale));
        let expires_at = indices
            .iter()
            .filter_map(|&index| self.store.messages.get(index))
            .map(zap_expires_at_ms)
            .filter(|expires| *expires > 0)
            .min()
            .unwrap_or(0);
        let remaining_label = zap_remaining_label(expires_at, now);
        let ids = indices
            .iter()
            .filter_map(|&index| {
                self.store
                    .messages
                    .get(index)
                    .map(|message| message.id.clone())
            })
            .collect::<Vec<_>>();
        let count = ids.len();
        let selection_ids = ids.clone();
        let view_ids = ids.clone();
        let view_chat_id = chat_id.clone();
        let menu_message_id = last.id.clone();
        let selecting = self.message_selection.is_some();
        let checked = indices.iter().all(|&index| {
            self.message_selection
                .as_ref()
                .is_some_and(|selection| selection.ids.contains(&self.store.messages[index].id))
        });
        // La vista previa de la pila es la ultima foto del grupo (o su video).
        let preview_path = match last.content.as_ref() {
            Some(proto::message::Content::Image(image)) => {
                let row_path = image_row_path(image).to_string();
                let viewer_path = image_viewer_path(image).to_string();
                image_source_candidates(image, &row_path, &viewer_path)
                    .into_iter()
                    .find(|path| !path.is_empty() && self.store.media_exists(path))
                    .unwrap_or_default()
                    .to_string()
            }
            _ => String::new(),
        };
        let preview_video = matches!(
            last.content.as_ref(),
            Some(proto::message::Content::Attachment(attachment)) if crate::video::is_video(attachment)
        );
        let time_label =
            bubble_time_label(last.timestamp_ms, local_offset_minutes(last.timestamp_ms));
        let status_glyph = if from_me {
            message_status_glyph(last.status())
        } else {
            None
        };
        let status_color = match status_glyph {
            Some(StatusGlyph::Read) => {
                if cx.theme().is_dark() {
                    rgb(0x53bdeb).into()
                } else {
                    rgb(0x34b7f1).into()
                }
            }
            Some(StatusGlyph::Failed) => cx.theme().danger,
            _ => cx.theme().muted_foreground,
        };

        let header = h_flex()
            .w_full()
            .h(px(ZAP_PILE_HEADER * scale))
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .gap(px(6. * scale))
                    .child(zap_lightning_badge(
                        &format!("pile-{}-{}", first.id, count),
                        true,
                        18. * scale,
                    ))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(ZAP_BRIGHT))
                            .child(i18n::t("Zap")),
                    )
                    .child(
                        div()
                            .px(px(6. * scale))
                            .rounded_full()
                            .bg(rgb(ZAP_GREEN))
                            .text_color(rgb(0xffffff))
                            .text_size(px(11. * scale))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(count.to_string()),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(gpui::Hsla::from(
                        tokens::bubble_text_colors(&self.active_theme()).1,
                    ))
                    .child(remaining_label),
            );

        let preview = div()
            .w_full()
            .h(px(ZAP_PILE_IMAGE * scale))
            .rounded_md()
            .overflow_hidden()
            .bg(cx.theme().secondary)
            .when(!preview_video && !preview_path.is_empty(), |box_| {
                box_.child(
                    img(PathBuf::from(preview_path.clone()))
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
            })
            .when(preview_video, |box_| {
                box_.bg(rgb(0x0b1412)).child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(WhatfastIcon::Video)
                                .with_size(px(34. * scale))
                                .text_color(rgba(0xffffffcc)),
                        ),
                )
            })
            .when(!preview_video && preview_path.is_empty(), |box_| {
                box_.child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(WhatfastIcon::Zap)
                                .with_size(px(34. * scale))
                                .text_color(rgba(0xffffff99)),
                        ),
                )
            });

        let footer = h_flex()
            .w_full()
            .h(px(ZAP_PILE_FOOTER * scale))
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .truncate()
                    .text_size(px(11. * scale))
                    .text_color(cx.theme().muted_foreground)
                    .child(i18n::t_args(
                        "{count} Zaps",
                        &[("count", &count.to_string())],
                    )),
            )
            .child(
                h_flex()
                    .flex_none()
                    .items_center()
                    .gap(px(3. * scale))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(time_label),
                    )
                    .when_some(status_glyph, |row, glyph| {
                        row.child(status_tick(glyph, status_color, scale))
                    }),
            );

        let stack = div()
            .id(("zap-pile", first_index))
            .relative()
            .w(pile_width)
            .h(zap_pile_height(scale))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_zap_viewer(view_chat_id.clone(), &view_ids, 0, window, cx);
                cx.notify();
            }))
            .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if !event.is_secondary() {
                    return;
                }
                let position = event
                    .mouse_position()
                    .unwrap_or_else(|| window.mouse_position());
                this.open_message_menu(menu_message_id.clone(), position, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(12. * scale))
                    .right(px(12. * scale))
                    .rounded_lg()
                    .bg(bubble_color.opacity(0.55))
                    .border_1()
                    .border_color(rgba(0x34d39933)),
            )
            .child(
                div()
                    .absolute()
                    .top(px(4. * scale))
                    .bottom_0()
                    .left(px(6. * scale))
                    .right(px(6. * scale))
                    .rounded_lg()
                    .bg(bubble_color.opacity(0.8))
                    .border_1()
                    .border_color(rgba(0x34d39955)),
            )
            .child(
                div()
                    .absolute()
                    .top(px(ZAP_PILE_PEEK * scale))
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .overflow_hidden()
                    .rounded_lg()
                    .bg(bubble_color)
                    .border_1()
                    .border_color(rgb(ZAP_BRIGHT))
                    .child(
                        v_flex()
                            .size_full()
                            .p(px(ZAP_PILE_PADDING * scale))
                            .gap(px(ZAP_PILE_GAP * scale))
                            .child(header)
                            .child(preview)
                            .child(footer),
                    ),
            );

        let stack = crate::motion::zap_burst(
            format!("zap-pile-burst-{}-{}", first.id, count),
            stack,
            -10.0,
        )
        .into_any_element();

        v_flex()
            .w_full()
            .when(
                first_index > 0 && starts_cluster && !self.starts_a_day(first_index),
                |col| col.pt(px(CLUSTER_SEPARATOR_GAP * scale)),
            )
            .when_some(self.day_separator_label(first_index), |column, label| {
                column.child(
                    div().flex().justify_center().py_2().child(
                        div()
                            .h(px(DAY_SEPARATOR_HEIGHT))
                            .px_3()
                            .items_center()
                            .rounded_full()
                            .bg(cx.theme().secondary)
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(label),
                    ),
                )
            })
            .child({
                let row = h_flex()
                    .w_full()
                    .items_center()
                    .when(from_me, |row| row.justify_end())
                    .when(!from_me, |row| row.justify_start())
                    .when(checked, |row| {
                        row.rounded_md().bg(cx.theme().accent.opacity(0.12))
                    })
                    .when(selecting, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .mr_2()
                                .size(px(22. * scale))
                                .rounded_full()
                                .border_1()
                                .border_color(if checked {
                                    cx.theme().accent
                                } else {
                                    cx.theme().muted_foreground
                                })
                                .bg(if checked {
                                    cx.theme().accent
                                } else {
                                    gpui::transparent_black()
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(checked, |box_| {
                                    box_.child(
                                        Icon::new(IconName::Check)
                                            .with_size(px(13. * scale))
                                            .text_color(cx.theme().accent_foreground),
                                    )
                                }),
                        )
                    });
                row.child(div().relative().child(stack).when(selecting, |wrapper| {
                    wrapper.child(
                        div()
                            .id(("zap-pile-selection", first_index))
                            .absolute()
                            .inset_0()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                for id in selection_ids.clone() {
                                    this.toggle_message_selection(id, cx);
                                }
                                cx.notify();
                            })),
                    )
                }))
            })
    }

    /// Dibuja el visor a pantalla completa de los Zaps.
    pub(crate) fn render_zap_viewer(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(viewer) = self.zap_viewer.as_ref() else {
            return div().into_any_element();
        };
        let scale = self.ui_scale;
        let now = zap_now_ms();
        let now_inst = Instant::now();
        let Some(item) = viewer.current().cloned() else {
            return div().into_any_element();
        };
        let chat_id = viewer.chat_id.clone();
        let index = viewer.index;
        let serial = viewer.transition_serial;
        let forward = viewer.transition_forward;
        let paused = viewer.paused;
        let photo_fraction = viewer.progress_fraction(now_inst);
        let elapsed_ms = viewer.total_elapsed_ms(now_inst);
        let remaining_ms = ZAP_PHOTO_MS.saturating_sub(elapsed_ms).max(1);
        let anim_epoch = viewer.progress_anim_epoch;
        let item_count = viewer.items.len();
        let viewers_items = viewer.items.clone();
        let viewport = window.viewport_size();
        let expiry_label = zap_viewer_expiry_label(item.expires_at_ms, now);
        let sender_name = item.sender_name.clone();
        let sender_avatar = item.sender_avatar.clone();
        let caption = item.caption.clone();

        let path = item.path.clone();
        let video = item.video.clone();
        let message_id = item.message_id.clone();
        let natural_width = item.width.max(1) as f32;
        let natural_height = item.height.max(1) as f32;
        let media_max_width = (f32::from(viewport.width) - 120.0 * scale).max(220.0);
        let media_max_height = (f32::from(viewport.height) - 230.0 * scale).max(220.0);
        let fit = (media_max_width / natural_width)
            .min(media_max_height / natural_height)
            .max(0.01);
        let fitted_width = natural_width * fit;
        let fitted_height = natural_height * fit;

        // La barra segmentada de arriba: un tramo por Zap de la pila.
        let progress =
            h_flex()
                .w_full()
                .gap(px(4. * scale))
                .children(viewers_items.iter().enumerate().map(|(item_index, entry)| {
                    let track = div()
                        .flex_1()
                        .h(px(3.5 * scale))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(rgba(0xffffff33));
                    if item_index < index {
                        track.child(div().size_full().rounded_full().bg(rgb(0xffffffdd)))
                    } else if item_index == index {
                        if entry.video.is_some() {
                            let duration = self
                                .video
                                .duration
                                .max(
                                    entry
                                        .video
                                        .as_ref()
                                        .map(|video| video.duration_seconds as f32)
                                        .unwrap_or(0.0),
                                )
                                .max(0.1);
                            let key = (chat_id.clone(), entry.message_id.clone());
                            let fraction = if self.video.is_for(&key) {
                                (self.video.position / duration).clamp(0.0, 1.0)
                            } else {
                                0.0
                            };
                            track.child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(rgb(ZAP_GLOW))
                                    .w(relative(fraction)),
                            )
                        } else if paused {
                            track.child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(rgb(ZAP_GLOW))
                                    .w(relative(photo_fraction)),
                            )
                        } else {
                            track.child(
                                div()
                                    .id(ElementId::named_usize(
                                        "zap-progress-active",
                                        anim_epoch as usize,
                                    ))
                                    .h_full()
                                    .rounded_full()
                                    .bg(rgb(ZAP_GLOW))
                                    .with_animation(
                                        ElementId::named_usize(
                                            "zap-progress-anim",
                                            anim_epoch as usize,
                                        ),
                                        gpui::Animation::new(Duration::from_millis(remaining_ms)),
                                        move |bar, progress| {
                                            let fraction = (photo_fraction
                                                + (1.0 - photo_fraction) * progress)
                                                .clamp(0.0, 1.0);
                                            bar.w(relative(fraction))
                                        },
                                    ),
                            )
                        }
                    } else {
                        track
                    }
                }));

        let header_pause_button = div()
            .id("zap-viewer-pause")
            .size(px(32. * scale))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|style| style.bg(rgba(0xffffff22)))
            .child(
                Icon::new(if paused {
                    WhatfastIcon::Play
                } else {
                    WhatfastIcon::Pause
                })
                .with_size(px(17. * scale))
                .text_color(rgba(0xffffffdd)),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_zap_viewer_pause(cx);
            }));

        let close_button = div()
            .id("zap-viewer-close")
            .size(px(32. * scale))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|style| style.bg(rgba(0xffffff22)))
            .child(
                Icon::new(WhatfastIcon::Close)
                    .with_size(px(18. * scale))
                    .text_color(rgba(0xffffffdd)),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_zap_viewer(cx);
            }));

        let header = v_flex()
            .w_full()
            .flex_none()
            .gap_2()
            .px(px(16. * scale))
            .pt(px(12. * scale))
            .pb(px(6. * scale))
            .child(progress)
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(10. * scale))
                    .child(
                        div()
                            .flex_none()
                            .size(px(36. * scale))
                            .child(avatar_element(
                                &sender_name,
                                &sender_avatar,
                                px(36. * scale),
                                cx,
                            )),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xffffff))
                                    .child(sender_name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(rgba(0xffffffaa))
                                    .child(expiry_label),
                            ),
                    )
                    .child(zap_lightning_badge(
                        &format!("viewer-{}-{serial}", message_id),
                        true,
                        26. * scale,
                    ))
                    .child(header_pause_button)
                    .child(close_button),
            );

        let media: gpui::AnyElement = if video.is_some() {
            if let Some(frame) = self.video.frame.clone() {
                img(frame)
                    .id("zap-viewer-video-frame")
                    .w(px(fitted_width))
                    .h(px(fitted_height))
                    .object_fit(ObjectFit::Contain)
                    .into_any_element()
            } else if let Some(error) = self.video.error.clone() {
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_6()
                    .text_sm()
                    .text_color(rgba(0xff8a8aff))
                    .child(error)
                    .into_any_element()
            } else {
                let label = if self.video.waiting {
                    i18n::t("Downloading the video").to_string()
                } else {
                    i18n::t("Loading the video…").to_string()
                };
                v_flex()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(
                        Icon::new(WhatfastIcon::Video)
                            .with_size(px(54. * scale))
                            .text_color(rgba(0xffffff55)),
                    )
                    .child(div().text_sm().text_color(rgba(0xffffffbb)).child(label))
                    .into_any_element()
            }
        } else if !path.is_empty() {
            img(PathBuf::from(path.clone()))
                .id("zap-viewer-image")
                .w(px(fitted_width))
                .h(px(fitted_height))
                .object_fit(ObjectFit::Contain)
                .into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .justify_center()
                .p_6()
                .text_sm()
                .text_color(rgba(0xffffffbb))
                .child(i18n::t("Loading the photo…"))
                .into_any_element()
        };
        let media = crate::motion::zap_slide(
            format!("zap-viewer-slide-{serial}"),
            div().flex().items_center().justify_center().child(media),
            if forward { 70.0 } else { -70.0 },
        )
        .into_any_element();

        let body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12. * scale))
            .px(px(24. * scale))
            .child(media)
            .when(!caption.is_empty(), |column| {
                column.child(
                    div()
                        .max_w(px(520. * scale))
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .bg(rgba(0x00000088))
                        .text_sm()
                        .text_color(rgb(0xffffff))
                        .child(caption.clone()),
                )
            })
            // Las zonas laterales pasan al Zap anterior o al siguiente.
            .child(
                div()
                    .id("zap-viewer-prev-zone")
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(relative(0.28))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.step_zap_viewer(false, window, cx);
                    })),
            )
            .child(
                div()
                    .id("zap-viewer-next-zone")
                    .absolute()
                    .right_0()
                    .top_0()
                    .bottom_0()
                    .w(relative(0.28))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.step_zap_viewer(true, window, cx);
                    })),
            )
            // El centro pausa o reanuda, como en una historia.
            .child(
                div()
                    .id("zap-viewer-toggle-zone")
                    .absolute()
                    .left(relative(0.28))
                    .right(relative(0.28))
                    .top_0()
                    .bottom_0()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_zap_viewer_pause(cx);
                    }))
                    .when(paused, |zone| {
                        zone.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .size(px(64. * scale))
                                        .rounded_full()
                                        .bg(rgba(0x00000099))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            Icon::new(WhatfastIcon::Play)
                                                .with_size(px(30. * scale))
                                                .text_color(rgb(0xffffff)),
                                        ),
                                ),
                        )
                    }),
            );

        let repeat_button = div()
            .id("zap-viewer-repeat")
            .flex()
            .items_center()
            .gap(px(6. * scale))
            .px(px(14. * scale))
            .py(px(7. * scale))
            .rounded_full()
            .bg(rgba(0xffffff1a))
            .hover(|style| style.bg(rgba(0xffffff2e)))
            .cursor_pointer()
            .child(
                Icon::new(WhatfastIcon::Play)
                    .with_size(px(14. * scale))
                    .text_color(rgb(0xffffff)),
            )
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(0xffffff))
                    .child(i18n::t("Repeat")),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.repeat_zap_viewer(window, cx);
            }));

        let footer = h_flex()
            .flex_none()
            .w_full()
            .justify_center()
            .items_center()
            .gap_3()
            .pb(px(18. * scale))
            .pt(px(8. * scale))
            .when(index > 0, |row| {
                row.child(
                    div()
                        .text_xs()
                        .text_color(rgba(0xffffff88))
                        .child(format!("{} / {item_count}", index + 1)),
                )
            })
            .child(repeat_button);

        let root = div()
            .id("zap-viewer-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .flex_col()
            .bg(rgb(ZAP_BACKDROP))
            .text_color(rgb(0xffffff))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(header)
                    .child(body)
                    .child(footer),
            );

        crate::motion::enter("zap-viewer-in", root, 0.0, crate::motion::DIALOG_MS)
            .into_any_element()
    }

    /// Dibuja el modal para enviar un Zap con su vista previa y su aviso.
    pub(crate) fn render_zap_composer(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(state) = self.zap_composer.as_ref() else {
            return div().into_any_element();
        };
        let scale = self.ui_scale;
        let path = state.path.clone();
        let kind = state.kind;
        let duration_seconds = state.duration_seconds;
        let poster_path = state.poster_path.clone();
        let error = state.error.clone();
        let pending = state.pending;
        let capturing = state.capturing;
        let probing = state.probing;
        let ready = state.ready();
        let has_media = path.is_some();
        let is_video = kind == Some(ZapMediaKind::Video);
        let theme_border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        let dark = cx.theme().is_dark();

        let title_badge = zap_lightning_badge(
            &format!("composer-{has_media}-{is_video}"),
            true,
            28. * scale,
        );

        let preview: gpui::AnyElement = if let Some(path) = path.as_ref() {
            if is_video {
                if let Some(poster) = poster_path.as_ref() {
                    div()
                        .relative()
                        .size_full()
                        .child(
                            img(poster.clone())
                                .size_full()
                                .object_fit(ObjectFit::Contain),
                        )
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .size(px(54. * scale))
                                        .rounded_full()
                                        .bg(rgba(0x00000099))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            Icon::new(WhatfastIcon::Play)
                                                .with_size(px(26. * scale))
                                                .text_color(rgb(0xffffff)),
                                        ),
                                ),
                        )
                        .when_some(duration_seconds, |view, seconds| {
                            view.child(
                                div()
                                    .absolute()
                                    .bottom(px(8. * scale))
                                    .right(px(8. * scale))
                                    .px_2()
                                    .py_0p5()
                                    .rounded_md()
                                    .bg(rgba(0x000000b3))
                                    .text_xs()
                                    .text_color(rgb(0xffffff))
                                    .child(format!("{seconds}s")),
                            )
                        })
                        .into_any_element()
                } else {
                    v_flex()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .child(
                            Icon::new(WhatfastIcon::Video)
                                .with_size(px(42. * scale))
                                .text_color(rgba(0xffffffbb)),
                        )
                        .child(
                            div().text_sm().text_color(rgba(0xffffffdd)).child(
                                path.file_name()
                                    .map(|name| name.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| i18n::t("Video").to_string()),
                            ),
                        )
                        .when_some(duration_seconds, |column, seconds| {
                            column.child(
                                div()
                                    .text_xs()
                                    .text_color(rgba(0xffffff99))
                                    .child(format!("{seconds}s")),
                            )
                        })
                        .into_any_element()
                }
            } else {
                img(path.clone())
                    .id("zap-composer-preview")
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .into_any_element()
            }
        } else {
            v_flex()
                .items_center()
                .justify_center()
                .gap_2()
                .child(
                    Icon::new(WhatfastIcon::Zap)
                        .with_size(px(36. * scale))
                        .text_color(rgb(ZAP_BRIGHT)),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child(i18n::t("Choose a photo or video to send as a Zap")),
                )
                .into_any_element()
        };

        let choose_button = Button::new("zap-choose")
            .label(i18n::t("Choose photo or video"))
            .icon(WhatfastIcon::Image)
            .disabled(pending || capturing)
            .on_click(cx.listener(|this, _, window, cx| {
                this.choose_zap_media(window, cx);
            }));

        let camera_button = Button::new("zap-camera")
            .label(if capturing {
                i18n::t("Capturing…")
            } else {
                i18n::t("Take photo")
            })
            .icon(WhatfastIcon::Video)
            .disabled(pending || capturing || probing)
            .on_click(cx.listener(|this, _, window, cx| {
                this.capture_zap_camera(window, cx);
            }));

        let send_label = if pending {
            i18n::t("Sending…")
        } else {
            i18n::t("Send Zap")
        };
        let send_button = Button::new("zap-send")
            .label(send_label)
            .disabled(!ready)
            .on_click(cx.listener(|this, _, _, cx| {
                this.send_zap_composer(cx);
            }));
        let send_button = crate::motion::zap_flash(
            format!("zap-send-flash-{}", pending as u8),
            div().flex_none().child(send_button),
        )
        .into_any_element();

        let preview_box = div()
            .relative()
            .w_full()
            .h(px(240. * scale))
            .rounded_md()
            .overflow_hidden()
            .border_1()
            .border_color(theme_border)
            .bg(if dark {
                rgb(0x0b1412).into()
            } else {
                cx.theme().secondary
            })
            .child(preview)
            .when(probing, |box_| {
                box_.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgba(0x00000088))
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(0xffffff))
                                .child(i18n::t("Checking the video…")),
                        ),
                )
            })
            .when(has_media && !pending, |box_| {
                box_.child(
                    div()
                        .id("zap-composer-remove")
                        .absolute()
                        .top(px(8. * scale))
                        .right(px(8. * scale))
                        .size(px(26. * scale))
                        .rounded_full()
                        .bg(rgba(0x00000099))
                        .hover(|style| style.bg(rgba(0x000000cc)))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(WhatfastIcon::Close)
                                .with_size(px(14. * scale))
                                .text_color(rgb(0xffffff)),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(state) = this.zap_composer.as_mut() {
                                state.path = None;
                                state.kind = None;
                                state.duration_seconds = None;
                                state.poster_path = None;
                                state.error = None;
                                state.probing = false;
                                state.probe_serial = state.probe_serial.wrapping_add(1);
                            }
                            cx.notify();
                        })),
                )
            });

        let card = v_flex()
            .id("zap-composer-modal")
            .w(px(470. * scale))
            .max_w_full()
            .rounded_lg()
            .border_1()
            .border_color(theme_border)
            .bg(cx.theme().popover)
            .shadow_lg()
            .p(px(18. * scale))
            .gap(px(12. * scale))
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex().items_center().gap_2().child(title_badge).child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(i18n::t("Send a Zap")),
                        ),
                    )
                    .child(
                        Button::new("zap-composer-close")
                            .ghost()
                            .icon(WhatfastIcon::Close)
                            .disabled(pending)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_zap_composer(cx);
                            })),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(
                        Icon::new(WhatfastIcon::Clock)
                            .with_size(px(15. * scale))
                            .text_color(rgb(ZAP_GREEN)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(i18n::t("Zaps disappear after 24 hours.")),
                    ),
            )
            .child(preview_box)
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(choose_button)
                    .child(camera_button)
                    .child(div().flex_1())
                    .when(is_video, |row| {
                        row.child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(i18n::t("Zap videos can be up to 12 seconds long.")),
                        )
                    }),
            )
            .child(
                div()
                    .w_full()
                    .rounded_md()
                    .border_1()
                    .border_color(theme_border)
                    .px(px(10. * scale))
                    .py(px(2. * scale))
                    .child(
                        Input::new(&self.zap_caption_input)
                            .appearance(false)
                            .disabled(pending),
                    ),
            )
            .when_some(error, |column, error| {
                column.child(div().w_full().text_xs().text_color(danger).child(error))
            })
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("zap-cancel")
                            .ghost()
                            .label(i18n::t("Cancel"))
                            .disabled(pending)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_zap_composer(cx);
                            })),
                    )
                    .child(send_button),
            );

        div()
            .id("zap-composer-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .bg(cx.theme().overlay)
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_zap_composer(cx);
                cx.stop_propagation();
            }))
            .on_aux_click(cx.listener(|this, _, _, cx| {
                this.close_zap_composer(cx);
                cx.stop_propagation();
            }))
            .child(card)
            .into_any_element()
    }
}
