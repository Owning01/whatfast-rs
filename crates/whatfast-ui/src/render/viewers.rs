//! Los visores de imagen, avatar, video y estado, y sus menus.

use super::*;

impl Whatfast {
    /// La foto de perfil de una persona, abierta en grande sobre la ventana.
    ///
    /// Se cierra con un clic en cualquier parte o con escape: es una mirada
    /// rapida a la foto, no un visor con acciones.
    pub(crate) fn render_avatar_viewer(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let Some(viewer) = self.avatar_viewer.as_ref() else {
            return div().id("avatar-viewer-empty");
        };
        let viewport = window.viewport_size();
        let side = f32::from(viewport.width).min(f32::from(viewport.height)) * 0.72;
        let name = viewer.name.trim().to_string();
        div()
            .id("avatar-viewer")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x000000f2))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_4()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.avatar_viewer = None;
                cx.notify();
            }))
            .child(
                img(PathBuf::from(viewer.path.clone()))
                    .max_w(px(side))
                    .max_h(px(side))
                    .rounded_lg()
                    .object_fit(ObjectFit::Contain)
                    .shadow_lg(),
            )
            .when(!name.is_empty(), |column| {
                column.child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgba(0xffffffff))
                        .child(name),
                )
            })
    }

    /// La foto a pantalla completa, como la abre WhatsApp: el encabezado con
    /// quien la mando y la fecha, la tira de iconos, las flechas y el
    /// carrusel de miniaturas al pie. El fondo tapa la ventana entera y es
    /// negro neutro para no alterar el color de la foto.
    pub(crate) fn render_image_viewer(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(viewer) = self.image_viewer.as_ref() else {
            return div().into_any_element();
        };
        let scale = self.ui_scale;
        let chat_id = viewer.chat_id.clone();
        let message_id = viewer.message_id.clone();
        let path = viewer.path.clone();
        let caption = viewer.caption.trim().to_string();
        let sticker = viewer.sticker;
        let index = viewer.index;
        let total = viewer.gallery.len();
        let (sender_name, sender_avatar, timestamp_ms) = viewer
            .current()
            .map(|item| {
                (
                    item.sender_name.clone(),
                    item.sender_avatar.clone(),
                    item.timestamp_ms,
                )
            })
            .unwrap_or_default();
        let sender_name = if sender_name.trim().is_empty() {
            i18n::t("Unknown contact").to_string()
        } else {
            sender_name
        };
        let offset = local_offset_minutes(timestamp_ms);
        let day = format_epoch_date_numeric(timestamp_ms);
        let time = bubble_time_label(timestamp_ms, offset);
        let date_label = i18n::t_args("{day} at {time}", &[("day", &day), ("time", &time)]);
        let starred = self.store.message_is_starred(&chat_id, &message_id);
        let pinned = self.store.message_is_pinned(&chat_id, &message_id);
        let opening_label = if sticker {
            i18n::t("Opening the sticker…")
        } else {
            i18n::t("Opening the photo…")
        };
        let fallback_label = if sticker {
            i18n::t("This sticker couldn't be decoded. Try Reload.")
        } else {
            i18n::t("This photo couldn't be decoded. Try Reload.")
        };
        let viewport = window.viewport_size();
        let header_height = px(64. * scale);
        let footer_height = if total > 1 { px(112. * scale) } else { px(0.) };
        let reactions_height = if self.viewer_reactions_open {
            px(48. * scale)
        } else {
            px(0.)
        };
        let caption_height = if caption.is_empty() {
            px(0.)
        } else {
            px(56. * scale)
        };
        // La caja de la foto descuenta las barras y los botones laterales: la
        // foto se mide en pixeles, no en porcentajes anidados, que es lo que
        // pintaba la imagen mas grande que su caja.
        let available_width = (viewport.width - px(160. * scale)).max(px(120.));
        let available_height = (viewport.height
            - header_height
            - footer_height
            - reactions_height
            - caption_height
            - px(48. * scale))
        .max(px(120.));
        let (fit_width, fit_height) =
            crate::helpers::viewer_picture_size(viewer, available_width, available_height);
        let picture_width = fit_width * viewer.zoom;
        let picture_height = fit_height * viewer.zoom;

        // El encabezado: la foto es de alguien y de una fecha, no de un
        // "Foto" generico.
        let header = h_flex()
            .flex_none()
            .h(header_height)
            .w_full()
            .px(px(16. * scale))
            .items_center()
            .justify_between()
            .gap_4()
            .bg(rgb(VIEWER_BAR))
            .child(
                h_flex()
                    .min_w_0()
                    .items_center()
                    .gap_3()
                    .child(avatar_element(
                        &sender_name,
                        &sender_avatar,
                        px(40. * scale),
                        cx,
                    ))
                    .child(
                        v_flex()
                            .min_w_0()
                            .gap_1()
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
                                    .text_color(rgb(VIEWER_MUTED))
                                    .child(date_label.clone()),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .child(
                        viewer_icon_button(
                            ("viewer-zoom-out", index),
                            Icon::new(IconName::Minus),
                            scale,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.zoom_image_viewer(0.8);
                            cx.notify();
                        })),
                    )
                    .child(
                        viewer_icon_button(
                            ("viewer-zoom-in", index),
                            Icon::new(IconName::Plus),
                            scale,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.zoom_image_viewer(1.25);
                            cx.notify();
                        })),
                    )
                    .child(
                        viewer_icon_button(
                            ("viewer-download", index),
                            Icon::new(WhatfastIcon::Download),
                            scale,
                        )
                        .on_click(cx.listener({
                            let chat_id = chat_id.clone();
                            let message_id = message_id.clone();
                            move |this, _, window, cx| {
                                this.save_message_image(
                                    chat_id.clone(),
                                    message_id.clone(),
                                    false,
                                    window,
                                    cx,
                                );
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        viewer_icon_button(
                            ("viewer-reply", index),
                            Icon::new(WhatfastIcon::Reply),
                            scale,
                        )
                        .on_click(cx.listener({
                            let message_id = message_id.clone();
                            move |this, _, _, cx| {
                                this.start_reply(message_id.clone());
                                this.image_viewer = None;
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        viewer_icon_button(
                            ("viewer-star", index),
                            Icon::new(if starred {
                                IconName::StarFill
                            } else {
                                IconName::Star
                            }),
                            scale,
                        )
                        .on_click(cx.listener({
                            let chat_id = chat_id.clone();
                            let message_id = message_id.clone();
                            move |this, _, _, cx| {
                                this.set_message_star(
                                    chat_id.clone(),
                                    message_id.clone(),
                                    !starred,
                                    cx,
                                );
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        viewer_icon_button(
                            ("viewer-pin", index),
                            Icon::new(WhatfastIcon::Pin),
                            scale,
                        )
                        .on_click(cx.listener({
                            let message_id = message_id.clone();
                            move |this, _, _, cx| {
                                this.set_message_pin(message_id.clone(), !pinned);
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        viewer_icon_button(
                            ("viewer-react", index),
                            Icon::new(WhatfastIcon::Smile),
                            scale,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.viewer_reactions_open = !this.viewer_reactions_open;
                            cx.notify();
                        })),
                    )
                    .child(
                        viewer_icon_button(
                            ("viewer-delete", index),
                            Icon::new(WhatfastIcon::Trash),
                            scale,
                        )
                        .on_click(cx.listener({
                            let message_id = message_id.clone();
                            move |this, _, _, cx| {
                                this.confirm_delete_message =
                                    Some(ConfirmDeleteMessage::single(message_id.clone(), false));
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        viewer_icon_button(
                            ("viewer-forward", index),
                            Icon::new(WhatfastIcon::Forward),
                            scale,
                        )
                        .on_click(cx.listener({
                            let chat_id = chat_id.clone();
                            let message_id = message_id.clone();
                            move |this, _, window, cx| {
                                this.open_forward_picker(
                                    chat_id.clone(),
                                    message_id.clone(),
                                    window,
                                    cx,
                                );
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        viewer_icon_button(
                            ("viewer-more", index),
                            Icon::new(IconName::EllipsisVertical),
                            scale,
                        )
                        .on_click(cx.listener(
                            move |this, event: &ClickEvent, window, cx| {
                                let position = event
                                    .mouse_position()
                                    .unwrap_or_else(|| window.mouse_position());
                                this.image_context_menu =
                                    Some(crate::app::ImageContextMenu { position });
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        viewer_icon_button(
                            ("viewer-close", index),
                            Icon::new(WhatfastIcon::Close),
                            scale,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.image_viewer = None;
                            cx.notify();
                        })),
                    ),
            );

        // La fila de reacciones rapidas, que abre el boton de la cara.
        let reactions = h_flex()
            .flex_none()
            .h(reactions_height)
            .w_full()
            .items_center()
            .justify_center()
            .gap_1()
            .bg(rgb(VIEWER_BAR))
            .children(
                VIEWER_QUICK_REACTIONS
                    .iter()
                    .enumerate()
                    .map(|(position, emoji)| {
                        let emoji = *emoji;
                        div()
                            .id(("viewer-reaction", position))
                            .size(px(34. * scale))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_lg()
                            .cursor_pointer()
                            .hover(|style| style.bg(rgba(0xffffff1f)))
                            .child(emoji)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.react_to_viewed_image(emoji);
                                cx.notify();
                            }))
                    }),
            );

        let picture = img(PathBuf::from(path.clone()))
            .id("image-viewer-picture")
            .w(picture_width)
            .h(picture_height)
            .object_fit(ObjectFit::Contain)
            .with_loading(move || {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(rgb(VIEWER_MUTED))
                    .child(opening_label)
                    .into_any_element()
            })
            .with_fallback(move || {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px_4()
                    .text_sm()
                    .text_color(rgb(VIEWER_MUTED))
                    .child(fallback_label)
                    .into_any_element()
            });

        let picture_column = v_flex()
            .id(("viewer-picture-column", index))
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                div()
                    .id(("viewer-image", index))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(picture)
                    .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if !event.is_secondary() {
                            return;
                        }
                        let position = event
                            .mouse_position()
                            .unwrap_or_else(|| window.mouse_position());
                        this.image_context_menu = Some(crate::app::ImageContextMenu { position });
                        cx.stop_propagation();
                        cx.notify();
                    })),
            )
            .when(!caption.is_empty(), |column| {
                column.child(
                    div()
                        .max_w(px(640. * scale))
                        .px_6()
                        .text_sm()
                        .text_color(rgb(0xe9edef))
                        .child(caption.clone()),
                )
            })
            .on_click(|_, _, cx| cx.stop_propagation());

        let body = h_flex()
            .id("viewer-body")
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .justify_center()
            // El fondo que rodea a la foto la cierra con un clic, como la
            // referencia; los botones y la foto cortan la propagacion.
            .on_click(cx.listener(|this, _, _, cx| {
                this.image_viewer = None;
                cx.notify();
            }))
            .child(
                div()
                    .w(px(72. * scale))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(viewer.has_previous(), |slot| {
                        slot.child(
                            viewer_arrow_button(("viewer-previous", index), true, scale).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.step_image_viewer(false);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ),
                        )
                    }),
            )
            .child(picture_column)
            .child(
                div()
                    .w(px(72. * scale))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(viewer.has_next(), |slot| {
                        slot.child(
                            viewer_arrow_button(("viewer-next", index), false, scale).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.step_image_viewer(true);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ),
                        )
                    }),
            );

        // El pie: la posicion de la foto y la tira de miniaturas, con la
        // activa marcada en verde.
        let current_label = (index + 1).to_string();
        let total_label = total.to_string();
        let footer = v_flex()
            .flex_none()
            .w_full()
            .items_center()
            .gap_2()
            .pt(px(8. * scale))
            .pb(px(12. * scale))
            .bg(rgb(VIEWER_BAR))
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(VIEWER_MUTED))
                    .child(i18n::t_args(
                        "{current} of {total}",
                        &[("current", &current_label), ("total", &total_label)],
                    )),
            )
            .child(
                // La tira se centra cuando entra en la ventana y se desplaza
                // de lado cuando la conversacion tiene muchas fotos.
                div()
                    .id("viewer-thumbs")
                    .w_full()
                    .overflow_x_scroll()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .px(px(16. * scale))
                            .when(total <= 10, |strip| strip.w_full().justify_center())
                            .children(viewer.gallery.iter().enumerate().map(|(position, item)| {
                                let thumb_path = item.path.clone();
                                div()
                                    .id(("viewer-thumb", position))
                                    .size(px(56. * scale))
                                    .flex_none()
                                    .rounded_md()
                                    .overflow_hidden()
                                    .border_2()
                                    .border_color(if position == index {
                                        rgb(VIEWER_ACCENT)
                                    } else {
                                        rgba(0xffffff14)
                                    })
                                    .cursor_pointer()
                                    .hover(|style| style.border_color(rgb(0x8696a0)))
                                    .child(
                                        img(PathBuf::from(thumb_path))
                                            .size_full()
                                            .object_fit(ObjectFit::Cover),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(viewer) = this.image_viewer.as_mut() {
                                            viewer.show(position);
                                            // El album es el de la foto que
                                            // quedo en pantalla, no el de la
                                            // que se abrio primero.
                                            viewer.album_ids = crate::render::album_ids_for_message(
                                                &this.store.messages,
                                                &viewer.message_id,
                                            );
                                        }
                                        cx.stop_propagation();
                                        cx.notify();
                                    }))
                            })),
                    ),
            );

        // La tarjeta de la info del mensaje: quien mando la foto, cuando y
        // en que estado esta.
        let status = self
            .store
            .message(&message_id)
            .map(|message| message.status)
            .unwrap_or_default();
        let info_card = div()
            .id("viewer-info-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x000000b8))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| {
                this.viewer_info_open = false;
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                v_flex()
                    .id("viewer-info-card")
                    .w(px(340. * scale))
                    .rounded_lg()
                    .bg(rgb(0x1f2c33))
                    .p(px(20. * scale))
                    .gap_3()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(i18n::t("Message info")),
                            )
                            .child(
                                div()
                                    .id("viewer-info-close")
                                    .cursor_pointer()
                                    .child(
                                        Icon::new(WhatfastIcon::Close)
                                            .with_size(px(18. * scale))
                                            .text_color(rgb(0xd1d7db)),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.viewer_info_open = false;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(viewer_info_row(i18n::t("Sender"), sender_name.clone()))
                    .child(viewer_info_row(i18n::t("Date"), date_label.to_string()))
                    .child(viewer_info_row(
                        i18n::t("Status"),
                        viewer_status_label(status).to_string(),
                    )),
            );

        crate::motion::enter(
            "image-viewer-in",
            div()
                .id("image-viewer-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .flex_col()
                .bg(rgb(VIEWER_BACKGROUND))
                .text_color(rgb(0xffffff))
                .child(header)
                .when(self.viewer_reactions_open, |overlay| {
                    overlay.child(reactions)
                })
                .child(body)
                .when(total > 1, |overlay| overlay.child(footer))
                .when(self.viewer_info_open, |overlay| overlay.child(info_card)),
            0.0,
            crate::motion::DIALOG_MS,
        )
        .into_any_element()
    }

    /// El visor del video: el cuadro ocupa la ventana y los controles van
    /// abajo, sobre el mismo fondo oscuro de WhatsApp.
    ///
    /// El reproductor es el de la burbuja: el mismo hilo decodifica, el mismo
    /// estado dice si corre y el mismo boton del centro pausa. El visor solo
    /// le da mas lugar al cuadro.
    pub(crate) fn render_video_viewer(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(key) = self.video.key.clone().filter(|_| self.video_fullscreen) else {
            return div().into_any_element();
        };
        let Some(attachment) = self.video_attachment(&key.1) else {
            return div().into_any_element();
        };
        let scale = self.ui_scale;
        let viewport = window.viewport_size();
        let (width, height) = crate::video::viewer_box_size(
            attachment.width,
            attachment.height,
            (viewport.width - px(120. * scale)).max(px(320.)).into(),
            (viewport.height - px(140. * scale)).max(px(180.)).into(),
        );
        let frame = self.video.frame.clone();
        let has_frame = frame.is_some();
        let playing = self.video.is_running();
        let waiting = self.video.waiting;
        let silent = self.video.muted || self.video.volume <= 0.0;
        let position = self.video.position;
        let duration = self
            .video
            .duration
            .max(0.0)
            .max(attachment.duration_seconds as f32);
        let progress = if duration > 0.0 {
            (position / duration).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let title = if attachment.file_name.trim().is_empty() {
            i18n::t("Video").to_string()
        } else {
            attachment.file_name.clone()
        };
        let error = self.video.error.clone();
        let play_chat_id = key.0.clone();
        let play_message_id = key.1.clone();

        crate::motion::enter(
            "video-viewer-in",
            div()
                .id("video-viewer-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .flex_col()
                .bg(rgb(0x0b0f10))
                .text_color(rgb(0xffffff))
                .child(
                    h_flex()
                        .flex_none()
                        .h(px(64. * scale))
                        .px(px(20. * scale))
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .child(
                            div()
                                .id("video-viewer-close")
                                .p(px(6. * scale))
                                .rounded_md()
                                .cursor_pointer()
                                .hover(|style| style.bg(rgba(0xffffff1a)))
                                .child(
                                    Icon::new(WhatfastIcon::Close)
                                        .with_size(px(20. * scale))
                                        .text_color(rgb(0xffffff)),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.close_video_fullscreen(cx);
                                })),
                        ),
                )
                .child(
                    div()
                        .id("video-viewer-body")
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .px(px(24. * scale))
                        // El fondo que rodea al cuadro lo cierra con un clic.
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.video_seek_suppress_click {
                                this.video_seek_suppress_click = false;
                                return;
                            }
                            this.close_video_fullscreen(cx);
                        }))
                        .child(
                            div()
                                .id("video-viewer-frame")
                                .relative()
                                .w(px(width))
                                .max_w_full()
                                .h(px(height))
                                .max_h_full()
                                .rounded_lg()
                                .overflow_hidden()
                                .bg(rgb(0x000000))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    if this.video_seek_suppress_click {
                                        this.video_seek_suppress_click = false;
                                        return;
                                    }
                                    this.toggle_video_playback(
                                        play_chat_id.clone(),
                                        play_message_id.clone(),
                                        window,
                                        cx,
                                    );
                                }))
                                .when_some(frame, |player, frame| {
                                    player.child(
                                        img(frame).w_full().h_full().object_fit(ObjectFit::Contain),
                                    )
                                })
                                .when(!has_frame, |player| {
                                    player.child(
                                        div()
                                            .absolute()
                                            .inset_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                Icon::new(WhatfastIcon::Video)
                                                    .with_size(px(56. * scale))
                                                    .text_color(rgba(0xffffff59)),
                                            ),
                                    )
                                })
                                // El boton del centro: reproducir o pausar.
                                .child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            div()
                                                .size(px(68. * scale))
                                                .rounded_full()
                                                .bg(rgba(0x00000099))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(
                                                    Icon::new(if playing {
                                                        WhatfastIcon::Pause
                                                    } else {
                                                        WhatfastIcon::Play
                                                    })
                                                    .with_size(px(32. * scale))
                                                    .text_color(rgb(0xffffff)),
                                                ),
                                        ),
                                )
                                // El reloj y la barra, pegados al borde de abajo.
                                .child({
                                    let toggle_chat = key.0.clone();
                                    let toggle_message = key.1.clone();
                                    v_flex()
                                        .id("video-viewer-controls")
                                        .absolute()
                                        .bottom_0()
                                        .left_0()
                                        .right_0()
                                        .bg(rgba(0x000000aa))
                                        .px(px(14. * scale))
                                        .pt(px(8. * scale))
                                        .pb(px(10. * scale))
                                        .gap(px(6. * scale))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|_, _, _, cx| {
                                                cx.stop_propagation();
                                            }),
                                        )
                                        .on_click(cx.listener(|_, _, _, cx| {
                                            cx.stop_propagation();
                                        }))
                                        .child(Self::render_video_seek_bar(
                                            "video-viewer-seekbar",
                                            key.clone(),
                                            duration,
                                            progress,
                                            self.video_seek_dragging.as_ref() == Some(&key),
                                            scale,
                                            rgba(0xffffff38).into(),
                                            rgb(0x25d366).into(),
                                            true,
                                            cx,
                                        ))
                                        .child(
                                            h_flex()
                                                .id("video-viewer-volume")
                                                .gap(px(6. * scale))
                                                .items_center()
                                                .text_xs()
                                                .text_color(rgba(0xffffffcc))
                                                .child(
                                                    div()
                                                        .id("video-viewer-toggle")
                                                        .p(px(4. * scale))
                                                        .rounded_md()
                                                        .cursor_pointer()
                                                        .hover(|style| style.bg(rgba(0xffffff1a)))
                                                        .child(
                                                            Icon::new(if playing {
                                                                WhatfastIcon::Pause
                                                            } else {
                                                                WhatfastIcon::Play
                                                            })
                                                            .with_size(px(16. * scale))
                                                            .text_color(rgb(0xffffff)),
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                cx.stop_propagation();
                                                                this.toggle_video_playback(
                                                                    toggle_chat.clone(),
                                                                    toggle_message.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .id("video-viewer-back-5")
                                                        .px(px(6. * scale))
                                                        .py(px(3. * scale))
                                                        .rounded_md()
                                                        .cursor_pointer()
                                                        .hover(|style| style.bg(rgba(0xffffff1a)))
                                                        .text_color(rgb(0xffffff))
                                                        .child("-5s")
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                cx.stop_propagation();
                                                                this.step_active_video(
                                                                    -5.0, window, cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .id("video-viewer-fwd-5")
                                                        .px(px(6. * scale))
                                                        .py(px(3. * scale))
                                                        .rounded_md()
                                                        .cursor_pointer()
                                                        .hover(|style| style.bg(rgba(0xffffff1a)))
                                                        .text_color(rgb(0xffffff))
                                                        .child("+5s")
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                cx.stop_propagation();
                                                                this.step_active_video(
                                                                    5.0, window, cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .id("video-viewer-mute")
                                                        .p(px(4. * scale))
                                                        .rounded_md()
                                                        .cursor_pointer()
                                                        .hover(|style| style.bg(rgba(0xffffff1a)))
                                                        .tooltip({
                                                            let label: gpui::SharedString =
                                                                if silent {
                                                                    i18n::t("Unmute")
                                                                } else {
                                                                    i18n::t("Mute")
                                                                }
                                                                .into();
                                                            move |window, cx| {
                                                                Tooltip::new(label.clone())
                                                                    .build(window, cx)
                                                            }
                                                        })
                                                        .child(
                                                            Icon::new(if silent {
                                                                WhatfastIcon::VolumeMute
                                                            } else {
                                                                WhatfastIcon::Volume
                                                            })
                                                            .with_size(px(18. * scale))
                                                            .text_color(rgb(0xffffff)),
                                                        )
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                cx.stop_propagation();
                                                                this.toggle_video_mute(window, cx);
                                                            },
                                                        )),
                                                )
                                                .child(div().w(px(108. * scale)).child(
                                                    Slider::new(&self.volume_slider).horizontal(),
                                                ))
                                                .child(div().flex_1())
                                                .child(format!(
                                                    "{} / {}",
                                                    attachments::format_clock(position),
                                                    attachments::format_clock(duration)
                                                ))
                                                .when(waiting, |row| {
                                                    row.child(i18n::t("Downloading the video"))
                                                }),
                                        )
                                }),
                        ),
                )
                .when_some(error, |viewer, error| {
                    viewer.child(
                        div()
                            .flex_none()
                            .px(px(20. * scale))
                            .pb(px(12. * scale))
                            .text_sm()
                            .text_color(rgba(0xff8a8aff))
                            .child(error),
                    )
                }),
            0.0,
            crate::motion::DIALOG_MS,
        )
        .into_any_element()
    }

    /// El menu de tres puntos del visor, con las mismas acciones que ofrece
    /// WhatsApp sobre la foto: compartir, abrir con, info del mensaje, ir al
    /// mensaje, guardar como, buscar en la web y copiar.
    pub(crate) fn render_image_menu(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(menu) = self.image_context_menu.as_ref() else {
            return div().into_any_element();
        };
        let Some(viewer) = self.image_viewer.as_ref() else {
            return div().into_any_element();
        };
        let scale = self.ui_scale;
        let chat_id = viewer.chat_id.clone();
        let message_id = viewer.message_id.clone();
        let path = viewer.path.clone();
        let width = px(248. * scale);
        let rows = if viewer.album_ids.len() >= 3 { 8 } else { 7 };
        let height = px((rows as f32 * 36. + 16.) * scale);
        let viewport = window.viewport_size();
        let left = menu
            .position
            .x
            .min(viewport.width - width - px(8.))
            .max(px(8.));
        let top = menu
            .position
            .y
            .min(viewport.height - height - px(8.))
            .max(px(8.));
        let hover = rgba(0xffffff1f);
        div()
            .id("image-menu-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_click(cx.listener(|this, _, _, cx| {
                this.image_context_menu = None;
                cx.stop_propagation();
                cx.notify();
            }))
            .child(crate::motion::enter(
                "image-menu-in",
                v_flex()
                    .id("image-context-menu")
                    .absolute()
                    .left(left)
                    .top(top)
                    .w(width)
                    .py(px(8. * scale))
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(0x2f2f2f))
                    .bg(rgb(0x1c1c1c))
                    .text_color(rgb(0xffffff))
                    .shadow_lg()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        image_menu_row(
                            ("image-menu-copy", 0),
                            Icon::new(WhatfastIcon::Copy),
                            i18n::t("Copy"),
                            hover,
                            scale,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.copy_viewed_image(cx);
                            cx.notify();
                        })),
                    )
                    .child(
                        image_menu_row(
                            ("image-menu-share", 0),
                            Icon::new(WhatfastIcon::Forward),
                            i18n::t("Share"),
                            hover,
                            scale,
                        )
                        .on_click(cx.listener({
                            let chat_id = chat_id.clone();
                            let message_id = message_id.clone();
                            move |this, _, window, cx| {
                                this.open_forward_picker(
                                    chat_id.clone(),
                                    message_id.clone(),
                                    window,
                                    cx,
                                );
                                this.image_context_menu = None;
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        image_menu_row(
                            ("image-menu-open-with", 0),
                            Icon::new(IconName::ExternalLink),
                            i18n::t("Open with"),
                            hover,
                            scale,
                        )
                        .on_click(cx.listener({
                            let path = path.clone();
                            move |this, _, _, cx| {
                                this.open_file_externally(&path, cx);
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        image_menu_row(
                            ("image-menu-info", 0),
                            Icon::new(IconName::Info),
                            i18n::t("Message info"),
                            hover,
                            scale,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.viewer_info_open = true;
                            this.image_context_menu = None;
                            cx.notify();
                        })),
                    )
                    .child(
                        image_menu_row(
                            ("image-menu-go", 0),
                            Icon::new(WhatfastIcon::Chat),
                            i18n::t("Go to message"),
                            hover,
                            scale,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.go_to_viewed_message();
                            cx.notify();
                        })),
                    )
                    .child(
                        image_menu_row(
                            ("image-menu-save", 0),
                            Icon::new(WhatfastIcon::Download),
                            i18n::t("Save as…"),
                            hover,
                            scale,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.save_viewed_image_as(window, cx);
                            cx.notify();
                        })),
                    )
                    .when(viewer.album_ids.len() >= 3, |menu| {
                        let group_ids = viewer.album_ids.clone();
                        let group_chat = chat_id.clone();
                        menu.child(
                            image_menu_row(
                                ("image-menu-download-group", 0),
                                Icon::new(WhatfastIcon::Download),
                                i18n::t_args(
                                    "Download all ({n})",
                                    &[("n", &viewer.album_ids.len().to_string())],
                                ),
                                hover,
                                scale,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    let keys = group_ids
                                        .clone()
                                        .into_iter()
                                        .map(|id| (group_chat.clone(), id))
                                        .collect::<Vec<_>>();
                                    this.save_image_album(keys, false, window, cx);
                                    this.image_context_menu = None;
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .child(
                        image_menu_row(
                            ("image-menu-search", 0),
                            Icon::new(IconName::Search),
                            i18n::t("Search the web"),
                            hover,
                            scale,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.search_viewed_image(cx);
                            cx.notify();
                        })),
                    ),
                9.0,
                crate::motion::QUICK_MS,
            ))
            .into_any_element()
    }

    /// La tarjeta que explica los mensajes de visualizacion unica: el aviso
    /// de WhatsApp en el telefono, traido al dispositivo vinculado.
    pub(crate) fn render_view_once_info(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let scale = self.ui_scale;
        let muted = cx.theme().muted_foreground;
        let panel = cx.theme().popover;
        crate::motion::enter(
            "view-once-info-in",
            div()
            .id("view-once-info-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x000000a6))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| {
                this.view_once_info_open = false;
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                v_flex()
                    .id("view-once-info")
                    .w(px(400. * scale))
                    .rounded_lg()
                    .bg(panel)
                    .p(px(22. * scale))
                    .gap_3()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(34. * scale))
                                    .rounded_full()
                                    .border_1()
                                    .border_dashed()
                                    .border_color(muted)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_sm()
                                    .text_color(muted)
                                    .child("1"),
                            )
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(i18n::t("View once messages")),
                            ),
                    )
                    .child(div().text_sm().text_color(muted).child(i18n::t(
                        "For added privacy, view once photos and videos can only be opened on your phone. As a linked device, Whatfast receives only this notice.",
                    )))
                    .child(
                        h_flex().justify_end().child(
                            Button::new("view-once-info-close")
                                .primary()
                                .label(i18n::t("Got it"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.view_once_info_open = false;
                                    cx.notify();
                                })),
                        ),
                    ),
            ),
            0.0,
            crate::motion::DIALOG_MS,
        )
        .into_any_element()
    }

    pub(crate) fn render_confirm_delete_status(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(message_id) = self.confirm_delete_status.clone() else {
            return div().into_any_element();
        };
        let scale = self.ui_scale;
        let panel = cx.theme().background;
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        crate::motion::enter(
            "confirm-delete-status-in",
            div()
                .id("confirm-delete-status-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x00000088))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm_delete_status = None;
                    cx.notify();
                }))
                .child(
                    v_flex()
                        .id("confirm-delete-status-card")
                        .w(px(380. * scale))
                        .max_w(relative(0.92))
                        .gap_3()
                        .p_4()
                        .rounded_lg()
                        .bg(panel)
                        .border_1()
                        .border_color(border)
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::BOLD)
                                .child(i18n::t("Delete status?")),
                        )
                        .child(div().text_sm().text_color(muted).child(i18n::t(
                            "This status update will be deleted for you and your contacts.",
                        )))
                        .child(
                            h_flex()
                                .justify_end()
                                .gap_2()
                                .child(
                                    Button::new("delete-status-cancel")
                                        .label(i18n::t("Cancel"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.confirm_delete_status = None;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("delete-status-confirm")
                                        .danger()
                                        .label(i18n::t("Delete"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let id = message_id.clone();
                                            this.confirm_delete_status = None;
                                            this.delete_status(&id, cx);
                                        })),
                                ),
                        ),
                ),
            0.0,
            crate::motion::DIALOG_MS,
        )
        .into_any_element()
    }
}
