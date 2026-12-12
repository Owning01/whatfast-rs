//! El album de fotos: la rejilla de una burbuja y su medida.

use super::*;

impl Whatfast {
    /// Una celda de la rejilla del album. Mantiene el id del mensaje para
    /// abrir esa foto en el visor, guardarla sola y abrir su menu.
    pub(crate) fn render_album_cell(
        &self,
        index: usize,
        height: Pixels,
        overlay: Option<String>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let scale = self.ui_scale;
        let message = &self.store.messages[index];
        let image = match message.content.as_ref() {
            Some(proto::message::Content::Image(image)) => image.clone(),
            _ => return div().id(("album-cell-empty", index)).h(height),
        };
        let row_path = image_row_path(&image).to_string();
        let viewer_path = image_viewer_path(&image).to_string();
        let image_path = image_source_candidates(&image, &row_path, &viewer_path)
            .into_iter()
            .find(|path| !path.is_empty() && self.store.media_exists(path))
            .unwrap_or_default()
            .to_string();
        let has_image = !image_path.is_empty();
        let chat_id = message.chat_id.clone();
        let message_id = message.id.clone();
        let view_chat_id = chat_id.clone();
        let view_message_id = message_id.clone();
        let menu_message_id = message_id.clone();
        let save_chat_id = chat_id.clone();
        let save_message_id = message_id.clone();
        let cell_group = format!("album-cell-{}", message.id);
        let fit = if image.sticker {
            ObjectFit::Contain
        } else {
            ObjectFit::Cover
        };
        div()
            .id(("album-cell", index))
            .h(height)
            .relative()
            .overflow_hidden()
            .rounded_sm()
            .group(cell_group.clone())
            .when(has_image, |cell| {
                cell.child(
                    img(PathBuf::from(image_path))
                        .id(("album-cell-image", index))
                        .size_full()
                        .object_fit(fit),
                )
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_chat_image(view_chat_id.clone(), view_message_id.clone());
                    cx.notify();
                }))
            })
            .when(!has_image, |cell| {
                cell.bg(cx.theme().secondary).child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .px_2()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(i18n::t("Loading the photo…")),
                )
            })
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
                    .id(("album-cell-download", index))
                    .absolute()
                    .top(px(6. * scale))
                    .right(px(6. * scale))
                    .size(px(28. * scale))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(0x1c1c1ce6))
                    .text_color(rgb(0xffffff))
                    .opacity(0.)
                    .group_hover(cell_group, |style| style.opacity(1.))
                    .cursor_pointer()
                    .child(Icon::new(WhatfastIcon::Download).with_size(px(15. * scale)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.save_message_image(
                            save_chat_id.clone(),
                            save_message_id.clone(),
                            false,
                            window,
                            cx,
                        );
                        cx.notify();
                    })),
            )
            .when_some(overlay, |cell, label| {
                cell.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgba(0x00000088))
                        .child(
                            div()
                                .text_xl()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(0xffffff))
                                .child(label),
                        ),
                )
            })
    }

    /// Tres o mas fotos consecutivas en una sola burbuja con rejilla.
    pub(crate) fn render_photo_album(
        &self,
        indices: &[usize],
        bubble_width: Pixels,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let scale = self.ui_scale;
        let album_width = bubble_width.min(px(ALBUM_MAX_WIDTH * scale));
        let caption_width = (album_width - px(16. * scale)).max(px(60.));
        let first_index = indices[0];
        let first = &self.store.messages[first_index];
        let last = &self.store.messages[indices[indices.len() - 1]];
        let chat_id = first.chat_id.clone();
        let from_me = first.from_me;
        let group_incoming = !from_me
            && self
                .store
                .selected_chat()
                .is_some_and(|chat| chat.kind() == proto::ChatKind::Group);
        let reply_target_id = first.reply_to_message_id.clone();
        let reply_target = self.store.message(&reply_target_id).cloned();
        let caption = indices
            .iter()
            .find_map(|&index| {
                let text = album_caption(&self.store.messages[index]);
                (!text.is_empty()).then(|| text.to_string())
            })
            .unwrap_or_default();
        let reactions = album_reactions(&self.store.messages, indices);
        let selecting = self.message_selection.is_some();
        let checked = indices.iter().all(|&index| {
            self.message_selection
                .as_ref()
                .is_some_and(|selection| selection.ids.contains(&self.store.messages[index].id))
        });
        let (bubble_in, bubble_out) = tokens::bubble_colors(&self.active_theme());
        let bubble_color: gpui::Hsla = if from_me {
            gpui::Hsla::from(bubble_out)
        } else {
            gpui::Hsla::from(bubble_in)
        };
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
        let starred = indices.iter().any(|&index| {
            let message = &self.store.messages[index];
            self.store.message_is_starred(&message.chat_id, &message.id)
        });
        let meta_text = if last.edited {
            i18n::t("edited").to_string()
        } else {
            String::new()
        };
        let all_ids = indices
            .iter()
            .filter_map(|&index| self.store.messages.get(index).map(|m| m.id.clone()))
            .collect::<Vec<_>>();
        let menu_message_id = last.id.clone();
        let pill_chat_id = chat_id.clone();
        let pill_ids = all_ids.clone();
        let selection_ids = all_ids.clone();
        let reaction_chat_id = chat_id.clone();
        let own_reaction_background: gpui::Hsla = if cx.theme().is_dark() {
            rgb(0x164e3d).into()
        } else {
            rgb(0xd9fdd3).into()
        };

        let grid = if indices.len() == 3 {
            let bottom_h = px(ALBUM_THREE_BOTTOM * scale);
            v_flex()
                .w_full()
                .gap(px(ALBUM_GAP * scale))
                .child(
                    self.render_album_cell(indices[0], px(ALBUM_THREE_TOP * scale), None, cx)
                        .w_full(),
                )
                .child(
                    h_flex()
                        .w_full()
                        .gap(px(ALBUM_GAP * scale))
                        .child(
                            self.render_album_cell(indices[1], bottom_h, None, cx)
                                .flex_1(),
                        )
                        .child(
                            self.render_album_cell(indices[2], bottom_h, None, cx)
                                .flex_1(),
                        ),
                )
                .into_any_element()
        } else {
            let cell_h = px(ALBUM_FOUR_CELL * scale);
            v_flex()
                .w_full()
                .gap(px(ALBUM_GAP * scale))
                .child(
                    h_flex()
                        .w_full()
                        .gap(px(ALBUM_GAP * scale))
                        .child(
                            self.render_album_cell(indices[0], cell_h, None, cx)
                                .flex_1(),
                        )
                        .child(
                            self.render_album_cell(indices[1], cell_h, None, cx)
                                .flex_1(),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .gap(px(ALBUM_GAP * scale))
                        .child(
                            self.render_album_cell(indices[2], cell_h, None, cx)
                                .flex_1(),
                        )
                        .child(
                            self.render_album_cell(
                                indices[3],
                                cell_h,
                                // Solo hay etiqueta cuando sobran fotos: con
                                // cuatro exactas se dibujaba un "+0" encima de
                                // la ultima celda.
                                (indices.len() > 4).then(|| format!("+{}", indices.len() - 4)),
                                cx,
                            )
                            .flex_1(),
                        ),
                )
                .into_any_element()
        };

        let bubble = v_flex()
            .id(("message-bubble", first_index))
            .w(album_width)
            .max_w_full()
            .relative()
            .when(from_me, |bubble| bubble.self_end())
            .when(!from_me, |bubble| bubble.self_start())
            .rounded_lg()
            .gap(px(4. * scale))
            .py(self.album_vertical_padding(first_index))
            .bg(bubble_color)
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
            .when(group_incoming, |bubble| {
                let name = self.quoted_author_name(first);
                let identity_key = if first.sender_id.is_empty() {
                    name.as_str()
                } else {
                    first.sender_id.as_str()
                };
                // La cabecera del album abre la misma ficha del miembro que
                // la de un mensaje suelto.
                let directory_phone = self
                    .mention_directories
                    .get(&first.chat_id)
                    .and_then(|members| {
                        members.iter().find(|member| {
                            member.participant_id == first.sender_id
                                || (!member.phone_number.is_empty()
                                    && first.sender_id.starts_with(&member.phone_number))
                                || (!member.participant_id.is_empty()
                                    && first.sender_id.split('@').next()
                                        == member.participant_id.split('@').next())
                        })
                    })
                    .map(|member| member.phone_number.clone())
                    .filter(|phone| !phone.trim().is_empty())
                    .unwrap_or_else(|| first.sender_phone_number.trim().to_string());
                let album_has_phone = !directory_phone.trim().is_empty()
                    && whatfast_core::phone::format(&directory_phone) != directory_phone.trim();
                let header_hover = cx.theme().muted;
                let menu = ParticipantMenu {
                    chat_id: first.chat_id.clone(),
                    participant_id: first.sender_id.clone(),
                    name: name.clone(),
                    phone_number: directory_phone,
                    shows_number: album_has_phone,
                    message_id: first.id.clone(),
                    preview: message_preview(first),
                    position: point(px(0.), px(0.)),
                };
                bubble.child(
                    h_flex()
                        .id(("album-sender", first_index))
                        .h(px(22. * scale))
                        .px(px(8. * scale))
                        .items_baseline()
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(move |style| style.bg(header_hover))
                        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            let mut menu = menu.clone();
                            menu.position = event
                                .mouse_position()
                                .unwrap_or_else(|| point(px(0.), px(0.)));
                            this.open_participant_menu(menu, cx);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().blue.hue(identity_hue(identity_key)))
                                .child(name),
                        ),
                )
            })
            .when(!reply_target_id.is_empty(), |bubble| {
                // La cita de la primera foto tambien se dibuja: el album no
                // reemplaza el contexto de la respuesta.
                let target_id = reply_target_id.clone();
                let (sender, preview) = reply_target.as_ref().map_or_else(
                    || {
                        (
                            i18n::t("Original message").to_string(),
                            i18n::t("Message unavailable").to_string(),
                        )
                    },
                    |target| (self.quoted_author_name(target), message_preview(target)),
                );
                bubble.child(
                    div().w_full().px(px(8. * scale)).child(
                        h_flex()
                            .id(("album-quoted-message", first_index))
                            .w_full()
                            .min_w(px(180.))
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .border_l_2()
                            .border_color(cx.theme().accent)
                            .bg(cx.theme().secondary)
                            .cursor_pointer()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().accent)
                                            .child(sender),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(preview),
                                    ),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.scroll_to_message(&target_id);
                                cx.notify();
                            })),
                    ),
                )
            })
            .child(grid)
            .when(!caption.is_empty(), |bubble| {
                bubble.child(
                    div()
                        .w_full()
                        .px(px(8. * scale))
                        .child(self.render_linkified_text(
                            &format!("album-caption-{}", first.id),
                            &caption,
                            caption_width,
                        )),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .h(px(ALBUM_FOOTER_HEIGHT * scale))
                    .px(px(8. * scale))
                    .items_center()
                    .justify_between()
                    .child(
                        Button::new(("album-download", first_index))
                            .ghost()
                            .small()
                            .icon(Icon::new(WhatfastIcon::Download))
                            .label(i18n::t_args(
                                "Download all ({n})",
                                &[("n", &indices.len().to_string())],
                            ))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let keys = pill_ids
                                    .clone()
                                    .into_iter()
                                    .map(|id| (pill_chat_id.clone(), id))
                                    .collect::<Vec<_>>();
                                this.save_image_album(keys, false, window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .items_center()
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
                                    .child(time_label.clone()),
                            )
                            .when_some(status_glyph, |row, glyph| {
                                row.child(status_tick(glyph, status_color, scale))
                            }),
                    ),
            )
            .when(!reactions.is_empty(), |bubble| {
                bubble.child(
                    h_flex()
                        .h(px(30. * scale))
                        .px(px(8. * scale))
                        .gap_1()
                        .children(reactions.iter().enumerate().map(|(chip_index, reaction)| {
                            let emoji = reaction.emoji.clone();
                            let label = if reaction.count <= 1 {
                                emoji.clone()
                            } else {
                                format!("{emoji} {}", reaction.count)
                            };
                            let mine = reaction.from_me;
                            let click_chat = reaction_chat_id.clone();
                            let click_message = reaction.message_id.clone();
                            let click_emoji = emoji.clone();
                            crate::motion::pop(
                                format!(
                                    "album-reaction-pop-{first_index}-{chip_index}-{}",
                                    reaction.count
                                ),
                                div()
                                    .id(format!("album-reaction-{first_index}-{chip_index}"))
                                    .px_2()
                                    .py_0p5()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(if mine {
                                        cx.theme().accent
                                    } else {
                                        cx.theme().border
                                    })
                                    .bg(if mine {
                                        own_reaction_background
                                    } else {
                                        cx.theme().secondary
                                    })
                                    .cursor_pointer()
                                    .text_xs()
                                    .child(label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.click_reaction_chip(
                                            click_chat.clone(),
                                            click_message.clone(),
                                            click_emoji.clone(),
                                            mine,
                                            cx,
                                        );
                                        cx.notify();
                                    })),
                                -18.0,
                                crate::motion::QUICK_MS,
                            )
                        })),
                )
            });

        v_flex()
            .w_full()
            .when(
                first_index > 0
                    && self.starts_cluster(first_index)
                    && !self.starts_a_day(first_index),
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
                row.child(div().relative().child(bubble).when(selecting, |wrapper| {
                    wrapper.child(
                        div()
                            .id(("message-selection", first_index))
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

    /// Mide la burbuja que dibuja `render_photo_album` con las mismas sumas.
    pub(crate) fn measure_album_height(
        &self,
        indices: &[usize],
        bubble_width: Pixels,
        font_size: Pixels,
        window: &mut Window,
    ) -> Pixels {
        let scale = self.ui_scale;
        let album_width = bubble_width.min(px(ALBUM_MAX_WIDTH * scale));
        let caption_width = (album_width - px(16. * scale)).max(px(60.));
        let first = &self.store.messages[indices[0]];
        let group_incoming = !first.from_me
            && self
                .store
                .selected_chat()
                .is_some_and(|chat| chat.kind() == proto::ChatKind::Group);
        let caption = indices.iter().find_map(|&index| {
            let text = album_caption(&self.store.messages[index]);
            (!text.is_empty()).then(|| text.to_string())
        });
        let caption_height = caption
            .as_deref()
            .map(|text| {
                let shared: SharedString = text.into();
                let run = window.text_style().to_run(text.len());
                window
                    .text_system()
                    .shape_text(shared, font_size, &[run], Some(caption_width), None)
                    .map(|lines| {
                        lines.iter().fold(px(0.), |height, line| {
                            height + line.size(window.line_height()).height
                        })
                    })
                    .unwrap_or_else(|_| window.line_height())
            })
            .unwrap_or(px(0.));
        let reactions = album_reactions(&self.store.messages, indices);
        let has_reply = !first.reply_to_message_id.is_empty();
        let mut blocks = 2; // la rejilla y la fila del pie
        if group_incoming {
            blocks += 1;
        }
        if has_reply {
            blocks += 1;
        }
        if caption_height > px(0.) {
            blocks += 1;
        }
        if !reactions.is_empty() {
            blocks += 1;
        }
        let gaps = px(4. * scale * (blocks - 1) as f32);
        let padding = self.album_vertical_padding(indices[0]) * 2.;
        let header_height = if group_incoming {
            px(22. * scale)
        } else {
            px(0.)
        };
        let reply_height = if has_reply {
            // La misma altura que la cita de una burbuja suelta.
            px(54. * scale)
        } else {
            px(0.)
        };
        let reactions_height = if reactions.is_empty() {
            px(0.)
        } else {
            px(30. * scale)
        };
        header_height
            + reply_height
            + album_grid_height(indices.len(), scale)
            + caption_height
            + px(ALBUM_FOOTER_HEIGHT * scale)
            + reactions_height
            + gaps
            + padding
    }

    /// The height of every message, measured with the text system of the
    /// window and cached by the width bucket of the bubble.
    /// El relleno vertical de la burbuja del album. Igual en la medida y en
    /// el dibujo: si difieren, la fila siguiente se pinta encima.
    pub(crate) fn album_vertical_padding(&self, first_index: usize) -> Pixels {
        let scale = self.ui_scale;
        let starts_cluster = self.starts_cluster(first_index);
        if self.density == Density::Compact {
            px((if starts_cluster { 6. } else { 4. }) * scale)
        } else {
            px((if starts_cluster { 10. } else { 7. }) * scale)
        }
    }
}
