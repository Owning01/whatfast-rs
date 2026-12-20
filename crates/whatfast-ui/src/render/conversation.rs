//! La conversacion abierta: el hilo virtual, el compositor y lo que lo rodea.

use super::*;

impl Whatfast {
    pub(crate) fn render_conversation(
        &mut self,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let Some(chat) = self.store.selected_chat().cloned() else {
            return v_flex()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
                .gap_4()
                .p_6()
                .bg(cx.theme().background)
                .child(
                    div()
                        .size(px(64. * self.ui_scale))
                        .rounded_full()
                        .bg(cx.theme().accent.opacity(0.14))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(WhatfastIcon::Chat)
                                .with_size(px(30. * self.ui_scale))
                                .text_color(cx.theme().accent),
                        ),
                )
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(cx.theme().foreground)
                        .child("Whatfast"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(i18n::t("Choose a conversation to start messaging")),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .justify_center()
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .border_1()
                                .border_color(cx.theme().border)
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("Ctrl+K · {}", i18n::t("Command Palette"))),
                        )
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .border_1()
                                .border_color(cx.theme().border)
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("F6 · {}", i18n::t("Switch Pane"))),
                        )
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .border_1()
                                .border_color(cx.theme().border)
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("Ctrl+/ · {}", i18n::t("Shortcuts"))),
                        ),
                )
                // El pie discreto de WhatsApp: la ventana explica que la
                // conversacion no pasa por un servidor que la pueda leer.
                .child(
                    h_flex()
                        .mt_2()
                        .items_center()
                        .gap_1()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            Icon::new(WhatfastIcon::Shield)
                                .with_size(px(13. * self.ui_scale))
                                .text_color(cx.theme().muted_foreground),
                        )
                        .child(i18n::t("Your personal messages are end-to-end encrypted")),
                );
        };
        if chat.avatar_path.is_empty()
            && chat.kind() != proto::ChatKind::Other
            && self.store.connection == proto::ConnectionState::Connected
        {
            self.load_avatar(chat.id.clone());
        }
        let rail = crate::navrail::column_width(self.ui_scale);
        let sidebar = if self.sidebar_visible(compact) {
            px(self.sidebar_width_for(window.viewport_size().width) * self.ui_scale)
        } else {
            px(0.)
        };
        // El panel de los miembros ocupa su lugar al lado de la
        // conversacion: sin restarlo, las burbujas se metian debajo.
        let members = if self.member_panel.is_open() && chat.kind() == proto::ChatKind::Group {
            px(crate::members::PANEL_WIDTH * self.ui_scale)
        } else {
            px(0.)
        };
        let available = conversation_width(window.viewport_size().width, rail, sidebar, members);
        // El ancho de la burbuja y el del texto se calculan una sola vez:
        // medir con un ancho y pintar con otro movia el corte de las lineas.
        let bubble_width = conversation_bubble_width(available, self.ui_scale);
        let wrap_width = px((f32::from(bubble_width) - 24. * self.ui_scale).max(80.));
        // The wallpaper covers the whole area of the messages, not only the
        // width of the bubbles: the pattern of the reference reaches the
        // borders of the conversation.
        let wallpaper_width = if available < px(0.) {
            px(0.)
        } else {
            available
        };
        let wallpaper_height = window.viewport_size().height;
        // The wallpaper is a grid of glyphs: the battery saver does not paint
        // it, which is the biggest saving of the conversation.
        let wallpaper = self.conversation_wallpaper(wallpaper_width, wallpaper_height, cx);
        self.measure_message_heights(wrap_width, cx.theme().font_size, window);
        self.rebuild_display_rows(bubble_width, wrap_width, cx.theme().font_size, window);
        let sizes = self.display_sizes.clone();
        if let Some(generation) = self.scroll_to_bottom_generation.take() {
            self.stop_smooth_scroll(ScrollSurface::Messages);
            let item_count = sizes.len();
            if item_count > 0 {
                self.message_scroll
                    .scroll_to_item(item_count.saturating_sub(1), ScrollStrategy::Bottom);
            }
            cx.on_next_frame(window, move |this, _, cx| {
                if !this.display_rows.is_empty() && this.message_generation == generation {
                    this.message_scroll.scroll_to_item(
                        this.display_rows.len().saturating_sub(1),
                        ScrollStrategy::Bottom,
                    );
                    cx.notify();
                }
            });
        }
        if let Some((anchor_id, old_offset)) = self.pending_prepend_anchor.take()
            && let Some(anchor_index) = display_index_for_message(&self.store.messages, &anchor_id)
        {
            self.stop_smooth_scroll(ScrollSurface::Messages);
            let inserted_height = sizes[..anchor_index]
                .iter()
                .fold(px(0.), |height, size| height + size.height + px(8.));
            self.message_scroll
                .set_offset(point(old_offset.x, old_offset.y - inserted_height));
        }
        if let Some(target_id) = self.pending_search_scroll_id.take()
            && let Some(index) = display_index_for_message(&self.store.messages, &target_id)
        {
            self.stop_smooth_scroll(ScrollSurface::Messages);
            self.message_scroll
                .scroll_to_item(index, ScrollStrategy::Center);
        }
        if let Some(target_id) = self.pending_top_scroll_id.take()
            && let Some(index) = display_index_for_message(&self.store.messages, &target_id)
        {
            self.stop_smooth_scroll(ScrollSurface::Messages);
            self.message_scroll
                .scroll_to_item(index, ScrollStrategy::Top);
        }
        let connected = self.store.connection == proto::ConnectionState::Connected;
        // La barra amarilla avisa de una conexion perdida, no del arranque:
        // la ventana pinta la lista de la base local antes de que WhatsApp
        // termine el handshake, y el estado "connecting" no es "sin conexion".
        let connection_lost = matches!(
            self.store.connection,
            proto::ConnectionState::Offline
                | proto::ConnectionState::Reconnecting
                | proto::ConnectionState::Failed
        );
        let has_older = self.store.has_older_messages;
        let has_newer =
            self.messages_scrolled_up || self.store.has_newer_messages || self.store.newer_activity;
        let dark = cx.theme().is_dark();
        // El fondo de la conversacion es el del tema: en la referencia es el
        // mismo gris de la columna de chats.
        let conversation_background = cx.theme().background;
        let connection_detail = if self.store.connection_detail.is_empty() {
            connection_label(self.store.connection).to_string()
        } else {
            self.store.connection_detail.clone()
        };
        let typing_line = self.typing_label(&chat.id, chat.kind() == proto::ChatKind::Group);
        let header_typing = typing_line.is_some();
        let composer_typing_line = typing_line.clone();
        // La nota que el microfono esta guardando: el campo de escribir deja
        // su lugar a la pildora del grabador.
        let recording = self.recording.as_ref();
        let recording_active = recording.is_some();
        // El boton de mandar solo esta cuando hay algo que mandar: sin texto
        // ni fotos, la referencia pone el microfono en su lugar.
        let composer_has_content = !self.composer.read(cx).value().trim().is_empty()
            || !self.pending_images.is_empty()
            || !self.pending_files.is_empty();
        // port: the `conversationSubtitle` of the origin
        // (`tauri/src/components/Conversation.tsx`): the header says that the
        // tap opens the info of the contact or of the group. The reference
        // draws the same hint.
        let contact_subtitle = if chat.kind() == proto::ChatKind::Group {
            if let Some(participants) = self.mention_directories.get(&chat.id)
                && !participants.is_empty()
            {
                let names: Vec<String> = participants
                    .iter()
                    .filter_map(|p| {
                        let name = p.display_name.trim();
                        if !name.is_empty() {
                            Some(name.to_string())
                        } else if !p.phone_number.trim().is_empty() {
                            Some(whatfast_core::phone::format(p.phone_number.trim()))
                        } else {
                            let user = p.participant_id.split('@').next().unwrap_or("").trim();
                            if !user.is_empty() {
                                Some(user.to_string())
                            } else {
                                None
                            }
                        }
                    })
                    .collect();
                if !names.is_empty() {
                    names.join(", ")
                } else {
                    i18n::t("Tap for group info").to_string()
                }
            } else {
                i18n::t("Tap for group info").to_string()
            }
        } else {
            i18n::t("Tap for contact info").to_string()
        };
        // Without connection the state of the backend is what the user
        // needs to read under the name.
        let subtitle = if connected {
            contact_subtitle
        } else {
            connection_detail
        };
        let identity_line = typing_line.unwrap_or(subtitle);
        let reply_context = if let Some(private) = self.private_reply.as_ref() {
            // La respuesta privada cita un mensaje del grupo: no esta en el
            // hilo abierto, asi que la barra usa el texto que se guardo al
            // armar la respuesta.
            Some((private.author.clone(), private.preview.clone()))
        } else {
            self.replying_to_message_id.as_deref().map(|message_id| {
                // A status is not in the open thread: the bar says it is one and
                // shows its caption (or its kind) when the strip still has it.
                if let Some(message) = status_message(self.store.statuses(), message_id) {
                    return (i18n::t("Status").to_string(), status_preview(message));
                }
                self.store.message(message_id).map_or_else(
                    || {
                        (
                            i18n::t("Original message").to_string(),
                            i18n::t("Message unavailable").to_string(),
                        )
                    },
                    |message| (self.quoted_author_name(message), message_preview(message)),
                )
            })
        };
        let header_avatar =
            avatar_element(&chat.title, &chat.avatar_path, px(41. * self.ui_scale), cx);
        // La foto de la cabecera abre el estado de la persona, o su ficha
        // cuando no subio ninguno; mantenerla apretada la amplia.
        let header_avatar = {
            let chat_of_the_status = chat.clone();
            crate::helpers::avatar_gesture(
                header_avatar,
                format!("chat-header-avatar:{}", chat.id),
                chat.avatar_path.clone(),
                chat.title.clone(),
                move |this, _, cx| {
                    if !crate::statuses::open_status_of(this, &chat_of_the_status, cx) {
                        this.open_chat_info(chat_of_the_status.id.clone());
                    }
                },
                cx,
            )
        };
        // Las capas que flotan sobre la lista, pegadas al borde de arriba del
        // campo: el panel de los emojis y el de los stickers, el de las
        // menciones, la linea de quien escribe y la barra de la respuesta.
        // Cuelgan de un ancla que se apoya en el campo, asi crecen hacia
        // arriba y siguen al campo cuando se agranda con un mensaje largo.
        let mut composer_overlays: Vec<gpui::AnyElement> = Vec::new();
        if self.emoji_target.is_some() {
            // El panel se abre con un golpe desde el campo: se siente que sale
            // del boton y no que aparece encima de la conversacion.
            composer_overlays.push(
                crate::motion::enter(
                    "emoji-picker-in",
                    self.render_emoji_picker(window.viewport_size().height, cx),
                    -18.0,
                    crate::motion::QUICK_MS,
                )
                .into_any_element(),
            );
        }
        if self.sticker_tray_open {
            // The tray of the stickers opens over the composer, the same way
            // the panel of the emojis does.
            composer_overlays.push(
                crate::motion::enter(
                    "sticker-tray-in",
                    self.sticker_tray.render(self, cx),
                    -18.0,
                    crate::motion::QUICK_MS,
                )
                .into_any_element(),
            );
        }
        if self.gif_tray_open {
            composer_overlays.push(
                crate::motion::enter(
                    "gif-tray-in",
                    self.gif_tray.render(self, window, cx),
                    -18.0,
                    crate::motion::QUICK_MS,
                )
                .into_any_element(),
            );
        }
        if self.mention_popup_visible() {
            composer_overlays.push(self.render_mention_picker(cx));
        }
        let composer_val = self.composer.read(cx).value().to_string();
        if let Some(slash_q) = composer_val.strip_prefix('/') {
            let q = slash_q.trim().to_ascii_lowercase();
            let defaults = [
                ("ok", i18n::t("Perfect, thank you very much.")),
                (
                    "luego",
                    i18n::t("I am busy right now, I will answer you later."),
                ),
                (
                    "camino",
                    i18n::t("On my way, I will be there in a few minutes."),
                ),
            ];
            let mut items: Vec<(String, String)> = self
                .settings
                .quick_templates
                .iter()
                .map(|t| (t.name.clone(), t.body.clone()))
                .collect();
            if items.is_empty() {
                for (n, b) in defaults {
                    items.push((n.to_string(), b.to_string()));
                }
            }
            let matched: Vec<(String, String)> = items
                .into_iter()
                .filter(|(n, _)| {
                    q.is_empty()
                        || "templates".starts_with(&q)
                        || n.to_ascii_lowercase().contains(&q)
                })
                .take(6)
                .collect();
            if !matched.is_empty() {
                let mut bar = h_flex()
                    .id("quick-templates-bar")
                    .mx_3()
                    .mt_2()
                    .px_2()
                    .py_1()
                    .gap_2()
                    .overflow_x_scroll()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().secondary);
                for (idx, (name, body)) in matched.into_iter().enumerate() {
                    let body_click = body.clone();
                    bar = bar.child(
                        div()
                            .id(("quick-tpl", idx))
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .cursor_pointer()
                            .bg(cx.theme().background)
                            .hover(|s| s.bg(cx.theme().muted))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.composer.update(cx, |input, cx| {
                                    input.set_value(body_click.clone(), window, cx);
                                });
                                cx.notify();
                            }))
                            .child(format!("/{name}")),
                    );
                }
                composer_overlays.push(
                    crate::motion::enter(
                        format!("slash-bar-in-{q}"),
                        bar,
                        -12.0,
                        crate::motion::QUICK_MS,
                    )
                    .into_any_element(),
                );
            }
        }
        if let Some(typing) = composer_typing_line.clone() {
            composer_overlays.push(
                crate::motion::enter(
                    format!("typing-line-{typing}"),
                    div()
                        .h(px(24. * self.ui_scale))
                        .px_4()
                        .pt_1()
                        .text_xs()
                        .text_color(if dark {
                            gpui::Hsla::from(rgb(0x25d366))
                        } else {
                            gpui::Hsla::from(rgb(DARK_GREEN))
                        })
                        .child(typing),
                    -12.0,
                    crate::motion::QUICK_MS,
                )
                .into_any_element(),
            );
        }
        if let Some((sender, preview)) = reply_context.clone() {
            composer_overlays.push(
                h_flex()
                    .mx_3()
                    .mt_2()
                    .px_3()
                    .py_2()
                    .gap_3()
                    .rounded_lg()
                    .bg(cx.theme().secondary)
                    // La barra flota sobre la conversacion: el clic en su
                    // texto o en la cruz no debe llegar al mensaje de abajo.
                    .occlude()
                    .child(
                        v_flex()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0x25d366))
                                    .child(i18n::t_args(
                                        "Replying to {sender}",
                                        &[("sender", &sender)],
                                    )),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(preview),
                            ),
                    )
                    .child(
                        Button::new("cancel-reply")
                            .small()
                            .label("×")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cancel_reply();
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }
        // El nombre de la conversacion se mueve al pintarlo: estos dos datos
        // se sacan antes.
        let is_group = chat.kind() == proto::ChatKind::Group;
        let header_chat_id = chat.id.clone();
        // La barra de los mensajes fijados: la referencia la pinta arriba de
        // la lista y vuelve al mensaje con un clic. Los fijados ya estaban en
        // el modelo (el menu del mensaje los fija y el backend los manda),
        // pero faltaba la barra que los muestra.
        let pinned = self.store.pinned_messages(&chat.id);
        let pinned_count = pinned.len();
        let pinned_target = pinned.first().map(|pin| pin.message_id.clone());
        let pinned_preview = pinned
            .first()
            .and_then(|pin| pin.message.as_ref())
            .map(message_preview)
            .unwrap_or_default();
        let pinned_author = pinned
            .first()
            .and_then(|pin| pin.message.as_ref())
            .map_or_else(
                || i18n::t("Pinned message").to_string(),
                |message| {
                    if message.from_me {
                        i18n::t("You pinned a message").to_string()
                    } else if message.sender_name.trim().is_empty() {
                        i18n::t("Pinned message").to_string()
                    } else {
                        i18n::t_args(
                            "{name} pinned a message",
                            &[("name", message.sender_name.trim())],
                        )
                    }
                },
            );
        let pinned_bar = pinned_target.map(|target| {
            let scale = self.ui_scale;
            let label = if pinned_count == 1 {
                pinned_author.clone()
            } else {
                i18n::t_args(
                    "{count} pinned messages",
                    &[("count", &pinned_count.to_string())],
                )
            };
            let accent = cx.theme().accent;
            h_flex()
                .id("pinned-bar")
                .flex_none()
                .h(px(44. * scale))
                .px_4()
                .gap_3()
                .items_center()
                .border_b_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().secondary)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.scroll_to_message(&target);
                    cx.notify();
                }))
                .child(
                    Icon::new(WhatfastIcon::Pin)
                        .with_size(px(16. * scale))
                        .text_color(accent),
                )
                .child(
                    v_flex()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(accent)
                                .child(label),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(pinned_preview.clone()),
                        ),
                )
        });
        let list_sizes = Rc::new(
            sizes
                .iter()
                .map(|entry| size(entry.width, entry.height))
                .collect::<Vec<_>>(),
        );
        v_flex()
            .flex_1()
            .h_full()
            .min_w_0()
            .relative()
            // Ctrl+V con una imagen en el portapapeles la manda como foto de
            // la conversacion. La accion se toma antes que el campo de
            // escritura, que pega su texto cuando no hay imagen.
            .capture_action(
                cx.listener(|this, _: &gpui_component::input::Paste, window, cx| {
                    if this.paste_image_from_clipboard(window, cx) {
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            // The strip of the open chats sits above the header of the
            // conversation, the same way the web client draws it.
            .child(self.tab_strip.clone())
            .child(
                h_flex()
                    .h(px(64. * self.ui_scale))
                    .px_4()
                    .gap_3()
                    .items_center()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .when(compact, |header| {
                        header.child(Button::new("back").label("‹").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.store.selected_chat_id = None;
                                // The band of the drafts belongs to the chat
                                // that was open, so it goes away with it.
                                this.reload_agent_drafts();
                                this.reaction_details = None;
                                this.message_selection = None;
                                this.cancel_reply();
                                cx.notify();
                            },
                        )))
                    })
                    .child(
                        h_flex()
                            .id("chat-info-open")
                            .flex_1()
                            .min_w_0()
                            .gap_3()
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener({
                                let chat_id = chat.id.clone();
                                move |this, _, _, cx| {
                                    this.open_chat_info(chat_id.clone());
                                    cx.notify();
                                }
                            }))
                            .child(header_avatar)
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(chat.title),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(if header_typing {
                                                if dark {
                                                    gpui::Hsla::from(rgb(0x25d366))
                                                } else {
                                                    gpui::Hsla::from(rgb(DARK_GREEN))
                                                }
                                            } else {
                                                cx.theme().muted_foreground
                                            })
                                            .child(identity_line),
                                    ),
                            ),
                    )
                    // Los botones de la derecha de la cabecera: el de la
                    // columna de los chats cuando esta escondida, el del
                    // llamado, el buscador y el menu de la conversacion.
                    // Las llamadas son de voz: el icono de video queda para
                    // cuando el video llegue.
                    .child(
                        h_flex()
                            .flex_none()
                            .gap_1()
                            .when(!is_group, |row| {
                                row.child(
                                    Button::new("call-chat")
                                        .small()
                                        .icon(WhatfastIcon::Phone)
                                        .tooltip(i18n::t("Voice call"))
                                        .on_click(cx.listener({
                                            let chat_id = header_chat_id.clone();
                                            move |this, _, _, cx| {
                                                this.call_place(chat_id.clone(), false);
                                                cx.notify();
                                            }
                                        })),
                                )
                                .child(
                                    Button::new("call-video-chat")
                                        .small()
                                        .icon(WhatfastIcon::Video)
                                        .tooltip(i18n::t("Video call"))
                                        .on_click(cx.listener({
                                            let chat_id = header_chat_id.clone();
                                            move |this, _, _, cx| {
                                                this.call_place(chat_id.clone(), true);
                                                cx.notify();
                                            }
                                        })),
                                )
                            })
                            .when(self.sidebar_hidden, |row| {
                                row.child(
                                    Button::new("show-sidebar")
                                        .small()
                                        .icon(WhatfastIcon::Sidebar)
                                        .tooltip(i18n::t("Show chat list"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.sidebar_hidden = false;
                                            this.sync_shell(cx);
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                Button::new("search-in-chat")
                                    .small()
                                    .icon(IconName::Search)
                                    .tooltip(i18n::t("Search in chat"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.focus_search(window, cx);
                                    })),
                            )
                            // port: the origin shows the members of a group
                            // in a panel that this button opens.
                            .when(is_group, |row| {
                                row.child(
                                    Button::new("show-members")
                                        .small()
                                        .icon(IconName::User)
                                        .tooltip(i18n::t("Show members"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let open = !this.member_panel.is_open();
                                            this.member_panel.set_open(open);
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                Button::new("conversation-menu")
                                    .small()
                                    .icon(IconName::EllipsisVertical)
                                    .tooltip(i18n::t("Conversation menu"))
                                    .on_click(cx.listener({
                                        let chat_id = header_chat_id.clone();
                                        move |this, _, window, cx| {
                                            // El menu abre donde esta el
                                            // puntero, como el de la
                                            // referencia.
                                            let position = window.mouse_position();
                                            this.open_chat_menu(chat_id.clone(), position, cx);
                                            cx.notify();
                                        }
                                    })),
                            ),
                    ),
            )
            // La barra de la seleccion multiple, entre la cabecera y la
            // lista de los mensajes.
            .when(self.message_selection.is_some(), |column| {
                column.child(self.render_message_selection_bar(cx))
            })
            // La barra de los fijados, entre la cabecera y la lista.
            .when_some(pinned_bar, |column, bar| column.child(bar))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .bg(conversation_background)
                    .on_scroll_wheel(cx.listener(|this, event, window, cx| {
                        this.handle_smooth_scroll_input(ScrollSurface::Messages, event, window, cx);
                    }))
                    // port: the reference paints a wallpaper of line drawings
                    // behind the messages. The layer is the first child of the
                    // area, so it stays behind the bubbles, and it is
                    // absolute, so it does not move when the list scrolls.
                    .when_some(wallpaper, |area, layer| area.child(layer))
                    .when(self.chat_search_open, |area| {
                        let scale = self.ui_scale;
                        let muted = cx.theme().muted_foreground;
                        area.child(
                            h_flex()
                                .w_full()
                                .px_4()
                                .py_2()
                                .gap_3()
                                .items_center()
                                .bg(cx.theme().background)
                                .border_b_1()
                                .border_color(cx.theme().border)
                                .child(
                                    Icon::new(IconName::Search)
                                        .with_size(px(16. * scale))
                                        .text_color(muted),
                                )
                                // El input crece y las flechas y el cierre
                                // quedan anclados a la derecha de la barra,
                                // sin un hueco de cientos de pixeles al medio.
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .border_1()
                                        .border_color(cx.theme().border)
                                        .bg(cx.theme().background)
                                        .child(self.chat_search_input.clone()),
                                )
                                .child(div().text_xs().text_color(muted).child(
                                    if self.chat_search_matches.is_empty() {
                                        if self.chat_search_query.trim().is_empty() {
                                            String::new()
                                        } else {
                                            i18n::t("No matches").to_string()
                                        }
                                    } else {
                                        format!(
                                            "{} / {}",
                                            self.chat_search_current,
                                            self.chat_search_matches.len()
                                        )
                                    },
                                ))
                                .child(
                                    Button::new("chat-search-prev")
                                        .ghost()
                                        .small()
                                        .icon(IconName::ArrowUp)
                                        .tooltip(i18n::t("Previous match"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.chat_search_prev(cx);
                                        })),
                                )
                                .child(
                                    Button::new("chat-search-next")
                                        .ghost()
                                        .small()
                                        .icon(IconName::ArrowDown)
                                        .tooltip(i18n::t("Next match"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.chat_search_next(cx);
                                        })),
                                )
                                .child(
                                    Button::new("chat-search-close")
                                        .ghost()
                                        .small()
                                        .icon(IconName::Close)
                                        .tooltip(i18n::t("Close search"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.close_chat_search(window, cx);
                                        })),
                                ),
                        )
                    })
                    // port: the button that loads the older messages is a
                    // small pill above the list of the messages, the same way
                    // the reference draws it. It is not over the list: the
                    // pill of the day of the first message lives there.
                    .when(has_older, |area| {
                        area.child(
                            div().flex().justify_center().px_4().pt_2().pb_1().child(
                                div()
                                    .id("load-older")
                                    .px_3()
                                    .py_1()
                                    .rounded_full()
                                    .bg(cx.theme().secondary)
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .cursor_pointer()
                                    .child(i18n::t("Load older messages"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.load_older_messages();
                                        cx.notify();
                                    })),
                            ),
                        )
                    })
                    .child(
                        div().flex_1().min_h_0().child(
                            v_virtual_list(
                                cx.entity().clone(),
                                "messages",
                                list_sizes,
                                move |this, range: Range<usize>, _window, cx| {
                                    // La lista cuenta filas, no mensajes: un
                                    // album visible descarga las fotos de
                                    // todas sus celdas.
                                    let mut indices = Vec::new();
                                    for row in
                                        range.clone().filter_map(|di| this.display_rows.get(di))
                                    {
                                        match row {
                                            ChatDisplayRow::Single(index) => indices.push(*index),
                                            ChatDisplayRow::PhotoAlbum { indices: album }
                                            | ChatDisplayRow::ZapPile { indices: album } => {
                                                indices.extend_from_slice(album)
                                            }
                                        }
                                    }
                                    let visible_images = indices
                                        .iter()
                                        .filter_map(|&index| this.store.messages.get(index))
                                        .filter_map(|message| match message.content.as_ref() {
                                            Some(proto::message::Content::Image(image))
                                                if image_needs_download(image) =>
                                            {
                                                Some((message.chat_id.clone(), message.id.clone()))
                                            }
                                            _ => None,
                                        })
                                        .collect::<Vec<_>>();
                                    for (chat_id, message_id) in visible_images {
                                        this.load_message_image(chat_id, message_id);
                                    }
                                    // The audios of the window download on
                                    // their own: without the file the bubble
                                    // cannot draw the player and falls back to
                                    // the card with the text "Voice message".
                                    let visible_audios = indices
                                        .iter()
                                        .filter_map(|&index| this.store.messages.get(index))
                                        .filter_map(|message| match message.content.as_ref() {
                                            Some(proto::message::Content::Attachment(
                                                attachment,
                                            )) if attachments::audio_needs_download(
                                                &this.store,
                                                attachment,
                                            ) =>
                                            {
                                                Some((message.chat_id.clone(), message.id.clone()))
                                            }
                                            _ => None,
                                        })
                                        .collect::<Vec<_>>();
                                    for (chat_id, message_id) in visible_audios {
                                        this.load_message_attachment(chat_id, message_id);
                                    }
                                    if this
                                        .store
                                        .selected_chat()
                                        .is_some_and(|chat| chat.kind() == proto::ChatKind::Group)
                                    {
                                        let participants = indices
                                            .iter()
                                            .filter_map(|&index| this.store.messages.get(index))
                                            .filter(|message| {
                                                !message.from_me
                                                    && message.sender_avatar_path.is_empty()
                                                    && this
                                                        .store
                                                        .participant_avatar_path(&message.sender_id)
                                                        .is_none()
                                                    && !message.sender_id.is_empty()
                                            })
                                            .map(|message| message.sender_id.clone())
                                            .collect::<HashSet<_>>();
                                        for participant_id in participants {
                                            this.load_participant_avatar(participant_id);
                                        }
                                    }
                                    this.messages_scrolled_up = range.end < this.display_rows.len();
                                    let first_index = this
                                        .display_rows
                                        .get(range.start)
                                        .map(ChatDisplayRow::first_message_index)
                                        .unwrap_or(0);
                                    // El separador real del primer mensaje visible
                                    // ya muestra la fecha arriba de todo: pintar
                                    // otra etiqueta fija superpone dos fechas
                                    // distintas ("18 Nov 2026" sobre "Today").
                                    let separator_visible =
                                        this.day_separator_label(first_index).is_some();
                                    this.sticky_date_label =
                                        if this.messages_scrolled_up && !separator_visible {
                                            this.store.messages.get(first_index).map(|m| {
                                                message_day_label(m.timestamp_ms, now_ms())
                                            })
                                        } else {
                                            None
                                        };
                                    if range.end == this.display_rows.len()
                                        && (this.store.has_newer_messages
                                            || this.store.newer_activity)
                                    {
                                        this.load_newer_messages();
                                    } else if range.end == this.display_rows.len() {
                                        this.mark_read();
                                    }
                                    range
                                        .map(|di| match this.display_rows.get(di) {
                                            Some(ChatDisplayRow::Single(index)) => {
                                                this.render_message(*index, bubble_width, cx)
                                            }
                                            Some(ChatDisplayRow::PhotoAlbum { indices }) => {
                                                this.render_photo_album(indices, bubble_width, cx)
                                            }
                                            Some(ChatDisplayRow::ZapPile { indices }) => {
                                                this.render_zap_pile(indices, bubble_width, cx)
                                            }
                                            None => div(),
                                        })
                                        .collect()
                                },
                            )
                            .track_scroll(&self.message_scroll)
                            .p_4()
                            .gap(px(3. * self.ui_scale)),
                        ),
                    )
                    .when(
                        self.store.messages.is_empty() && self.store.sync_active,
                        |area| {
                            area.child(
                                v_flex()
                                    .absolute()
                                    .inset_0()
                                    .p_6()
                                    .gap_3()
                                    .justify_end()
                                    .children((0..4).map(|i| {
                                        let right = i % 2 == 1;
                                        h_flex().w_full().when(right, |r| r.justify_end()).child(
                                            div()
                                                .w(px(if i % 2 == 0 { 240. } else { 190. }))
                                                .h(px(44.))
                                                .rounded_lg()
                                                .bg(cx.theme().secondary.opacity(0.6)),
                                        )
                                    })),
                            )
                        },
                    )
                    // Con el boton de cargar los viejos visible, la pastilla de
                    // fecha fija pisaba el boton: ambos ocupan el borde de
                    // arriba del area. El separador real de la lista ya da la
                    // fecha.
                    .when_some(
                        if has_older {
                            None
                        } else {
                            self.sticky_date_label.clone()
                        },
                        |area, date_label| {
                            area.child(
                                div()
                                    .id("sticky-date-pill")
                                    .absolute()
                                    .top_2()
                                    .left_0()
                                    .right_0()
                                    .flex()
                                    .justify_center()
                                    .child(
                                        div()
                                            .px_3()
                                            .py_1()
                                            .rounded_full()
                                            .border_1()
                                            .border_color(cx.theme().border)
                                            .bg(cx.theme().background.opacity(0.92))
                                            .shadow_sm()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(date_label),
                                    ),
                            )
                        },
                    )
                    // The button that jumps to the latest messages floats over
                    // the list of the messages, the same way the web client
                    // draws it. It comes after the list, so the messages do
                    // not paint over it.
                    .when(has_newer, |area| {
                        let unread_badge = chat.unread_count;
                        area.child(
                            div().absolute().bottom_4().right_4().child(
                                // port: the reference draws a round button
                                // with an arrow at the bottom right of the
                                // list, not a wide bar in the middle.
                                crate::motion::pop(
                                    format!("jump-latest-pop-{unread_badge}"),
                                    div()
                                        .id("jump-latest")
                                        .relative()
                                        .size(px(40. * self.ui_scale))
                                        .rounded_full()
                                        .bg(cx.theme().accent)
                                        .shadow_md()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .child(
                                            Icon::new(IconName::ArrowDown)
                                                .with_size(px(20. * self.ui_scale))
                                                .text_color(cx.theme().accent_foreground),
                                        )
                                        .when(unread_badge > 0, |btn| {
                                            btn.child(
                                                div()
                                                    .absolute()
                                                    .top(px(-6.))
                                                    .right(px(-4.))
                                                    .px_1p5()
                                                    .rounded_full()
                                                    .bg(cx.theme().danger)
                                                    .text_xs()
                                                    .text_color(gpui::white())
                                                    .child(unread_badge.to_string()),
                                            )
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.jump_to_bottom(window, cx);
                                        })),
                                    -18.0,
                                    crate::motion::QUICK_MS,
                                ),
                            ),
                        )
                    })
                    // La barra de los mensajes, siempre a la vista: se
                    // arrastra o se hace clic en el carril.
                    .child(crate::scrollbar::overlay(
                        "messages-scrollbar",
                        &self.message_scroll,
                    )),
            )
            .when(!self.offline_outbox.is_empty(), |column| {
                column.child(
                    h_flex()
                        .px_4()
                        .py_1()
                        .gap_2()
                        .items_center()
                        .bg(cx.theme().accent.opacity(0.14))
                        .text_xs()
                        .text_color(cx.theme().foreground)
                        .child(
                            Icon::new(IconName::Info)
                                .with_size(px(13. * self.ui_scale))
                                .text_color(cx.theme().accent),
                        )
                        .child(format!(
                            "{}: {}",
                            i18n::t("Queued offline"),
                            self.offline_outbox.len()
                        )),
                )
            })
            .when(connection_lost, |column| {
                column.child(
                    div()
                        .px_4()
                        .py_2()
                        .bg(if dark { rgb(0x594918) } else { rgb(0xffe9b5) })
                        .child(i18n::t(
                            "Offline — messages will be available after reconnection",
                        )),
                )
            })
            // El pie del chat: la bandeja de las fotos, el ancla de las capas
            // que flotan y el campo. El campo crece con el texto, asi que el
            // pie no tiene altura fija: la lista de los mensajes es la que
            // cede el lugar.
            .child(
                v_flex()
                    .relative()
                    .flex_shrink_0()
                    // La bandeja de las fotos va entre la lista y el campo,
                    // como en la referencia: el campo nunca la tapa y la lista
                    // le hace lugar.
                    .children(self.render_floating_mini_player(cx))
                    .when(!self.pending_images.is_empty(), |block| {
                        block.child(self.render_pending_images(cx))
                    })
                    .when(!self.pending_files.is_empty(), |block| {
                        block.child(self.render_pending_files(cx))
                    })
                    // El ancla de lo que flota: se apoya en el borde de
                    // arriba del campo y crece hacia arriba, asi un campo de
                    // seis lineas no tapa los paneles.
                    .child(
                        div()
                            .absolute()
                            .bottom(relative(1.))
                            .left_0()
                            .right_0()
                            .children(composer_overlays)
                            // La tarjeta del archivo soltado flota sobre el
                            // campo y se va sola.
                            .when(self.drop_flash.is_some(), |anchor| {
                                anchor.child(self.render_drop_flash(cx))
                            }),
                    )
                    // La banda de los borradores de los agentes va pegada
                    // arriba del campo: no flota y no tapa la conversacion, y
                    // el usuario la responde sin salir del chat.
                    .when(!self.agent_drafts.is_empty(), |block| {
                        block.child(crate::chat_drafts::render(self, cx))
                    })
                    .child(
                        v_flex()
                            .min_h(px(56. * self.ui_scale))
                            .border_t_1()
                            .border_color(cx.theme().border)
                            // La tarjeta del link del borrador, pegada arriba
                            // del campo: el pegado se ve como va a salir, con
                            // su titulo y su X para sacarla, como la referencia.
                            .when(self.composer_link.visible(), |footer| {
                                footer.child(self.render_composer_link(cx))
                            })
                            // Mientras el microfono graba, el campo de
                            // escribir deja su lugar a la pildora flotante,
                            // centrada, con la onda y los botones.
                            .when(recording_active, |footer| {
                                footer.child(self.render_recording_pill(cx))
                            })
                            .when(!recording_active, |footer| {
                                // La misma capsula de la pildora del audio:
                                // fondo propio, radio grande, sombra y los
                                // botones adentro. Antes el campo era una caja
                                // `input` y el boton de mandar quedaba afuera,
                                // con otra forma.
                                let pill_background = if cx.theme().mode.is_dark() {
                                    gpui::Hsla::from(rgb(0x1f2c33))
                                } else {
                                    gpui::Hsla::from(rgb(0xffffff))
                                };
                                // El borde verde dura lo que la tarjeta del
                                // soltado: el campo se ilumina con el archivo.
                                let pill_border = if self.drop_flash.is_some() {
                                    gpui::Hsla::from(rgb(0x25d366))
                                } else {
                                    gpui::Hsla::from(rgba(0x00000000))
                                };
                                footer.child(
                                    h_flex().p_2().w_full().justify_center().child(
                                        h_flex()
                                            .id("composer-pill")
                                            .w_full()
                                            .min_h(px(48. * self.ui_scale))
                                            .px(px(8. * self.ui_scale))
                                            .py(px(3. * self.ui_scale))
                                            .gap(px(6. * self.ui_scale))
                                            .items_end()
                                            .rounded(px(24. * self.ui_scale))
                                            .border_1()
                                            .border_color(pill_border)
                                            .bg(pill_background)
                                            .shadow_lg()
                                            .child(self.attachment_bar.clone())
                                            // Acceso discreto al compositor de Zaps,
                                            // pegado al clip y al emoji.
                                            .child(
                                                Button::new("composer-zap")
                                                    .ghost()
                                                    .icon(WhatfastIcon::Zap)
                                                    .tooltip(i18n::t("Send a Zap"))
                                                    .disabled(!connected)
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.open_zap_composer(window, cx);
                                                            cx.notify();
                                                        },
                                                    )),
                                            )
                                            .child(
                                                Button::new("emoji-picker")
                                                    .ghost()
                                                    .icon(WhatfastIcon::Smile)
                                                    .tooltip(i18n::t("Emoji"))
                                                    .disabled(!connected)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.toggle_composer_emoji();
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                Input::new(&self.composer)
                                                    .appearance(false)
                                                    .disabled(!connected)
                                                    .flex_1(),
                                            )
                                            .child(self.render_composer_send(
                                                composer_has_content,
                                                connected,
                                                cx,
                                            )),
                                    ),
                                )
                            }),
                    ),
            )
    }

    /// The card of the first link of the draft, above the field.
    ///
    /// It draws what the send will carry: the title the page answered, the
    /// host, and the link itself in the accent color. The X dismisses the
    /// card while the link stays in the draft.
    pub(crate) fn render_composer_link(&self, cx: &mut Context<Self>) -> gpui::Div {
        let scale = self.ui_scale;
        let host = link_preview_host(&self.composer_link.url).to_string();
        let title = if self.composer_link.title.trim().is_empty() {
            host.clone()
        } else {
            self.composer_link.title.clone()
        };
        let url = self.composer_link.url.clone();
        let accent = cx.theme().accent;
        div().px_2().pb_2().child(crate::motion::enter(
            format!("composer-link-in-{}", self.composer_link.url),
            h_flex()
                .id("composer-link-preview")
                .w_full()
                .rounded_lg()
                .bg(cx.theme().input)
                .p(px(10. * scale))
                .gap_2()
                .items_start()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .truncate()
                                .line_clamp(2)
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().foreground)
                                .child(title),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(host),
                        )
                        .child(div().truncate().text_xs().text_color(accent).child(url)),
                )
                .child(
                    Button::new("composer-link-close")
                        .ghost()
                        .icon(WhatfastIcon::Close)
                        .tooltip(i18n::t("Remove the link preview"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dismiss_composer_link();
                            cx.notify();
                        })),
                ),
            -18.0,
            crate::motion::QUICK_MS,
        ))
    }

    /// The round button at the right of the field: the arrow of the send
    /// when there is something to send, the microphone otherwise.
    ///
    /// The reference draws it apart from the pill, not inside it.
    pub(crate) fn render_composer_send(
        &self,
        composer_has_content: bool,
        connected: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let scale = self.ui_scale;
        if !composer_has_content {
            // La opacidad del boton apagado va en un envoltorio: la animacion
            // escribe la opacidad del boton y taparia el 0.5 de desconectado.
            return div()
                .flex_none()
                .when(!connected, |slot| slot.opacity(0.5))
                .child(crate::motion::pop(
                    "composer-mic-in",
                    div()
                        .id("record-voice-note")
                        .size(px(42. * scale))
                        .flex_none()
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .child(
                            Icon::new(WhatfastIcon::Mic)
                                .with_size(px(20. * scale))
                                .text_color(cx.theme().muted_foreground),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if !connected {
                                return;
                            }
                            this.start_voice_recording(window, cx);
                            cx.notify();
                        })),
                    -12.0,
                    crate::motion::QUICK_MS,
                ))
                .into_any_element();
        }
        let send = crate::motion::pop(
            "composer-send-in",
            div()
                .id("composer-send")
                .size(px(42. * scale))
                .flex_none()
                .rounded_full()
                .bg(cx.theme().accent)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|style| style.opacity(0.9))
                .child(
                    Icon::new(WhatfastIcon::Send)
                        .with_size(px(18. * scale))
                        .text_color(cx.theme().accent_foreground),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    if !connected {
                        return;
                    }
                    this.submit_composer(window, cx);
                })),
            -12.0,
            crate::motion::QUICK_MS,
        );
        // El apagado de desconectado va en el envoltorio: la animacion escribe
        // la opacidad del boton en cada fotograma.
        div()
            .flex_none()
            .when(!connected, |slot| slot.opacity(0.5))
            .child(send)
            .into_any_element()
    }

    /// La pildora del grabador: el tacho a la izquierda, el punto y el reloj,
    /// la onda en el centro y los botones de pausa y de mandar a la derecha.
    /// Flota centrada en el pie, como la de WhatsApp, en vez de ocupar el
    /// ancho entero del campo.
    pub(crate) fn render_recording_pill(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let scale = self.ui_scale;
        let Some(state) = self.recording.as_ref() else {
            return h_flex().into_any_element();
        };
        let dark = cx.theme().mode.is_dark();
        let danger = cx.theme().danger;
        let muted = cx.theme().muted_foreground;
        let coral: gpui::Hsla = rgb(0xf15c6d).into();
        let timer = attachments::format_clock(state.elapsed_seconds());
        let finishing = state.finishing;
        let paused = state.paused;
        let levels = state.levels.clone();
        let bars = crate::audio::WAVE_BARS;
        let background = if dark {
            gpui::Hsla::from(rgb(0x1f2c33))
        } else {
            gpui::Hsla::from(rgb(0xffffff))
        };
        let foreground = if dark {
            gpui::Hsla::from(rgb(0xffffff))
        } else {
            gpui::Hsla::from(rgb(0x111b21))
        };
        let wave_color = if dark {
            rgba(0xffffff73)
        } else {
            rgba(0x00000059)
        };
        let hover = rgba(0xffffff1f);
        crate::motion::enter(
            "recording-pill-in",
            h_flex().p_2().w_full().justify_center().child(
                h_flex()
                    .id("recording-pill")
                    .w(px(420. * scale))
                    .max_w_full()
                    .h(px(48. * scale))
                    .px(px(8. * scale))
                    .gap(px(6. * scale))
                    .items_center()
                    .rounded_full()
                    .bg(background)
                    .shadow_lg()
                    .when(!finishing, |pill| {
                        pill.child(
                            div()
                                .id("recording-trash")
                                .size(px(34. * scale))
                                .flex_none()
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |style| style.bg(hover))
                                .child(
                                    Icon::new(WhatfastIcon::TrashOutline)
                                        .with_size(px(19. * scale))
                                        .text_color(muted),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_voice_recording(cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            h_flex()
                                .flex_none()
                                .items_center()
                                .gap(px(6. * scale))
                                .child({
                                    let dot = div()
                                        .size(px(8. * scale))
                                        .flex_none()
                                        .rounded_full()
                                        .bg(if paused { muted } else { danger });
                                    if paused {
                                        dot.into_any_element()
                                    } else {
                                        crate::motion::pulse("recording-dot", dot)
                                            .into_any_element()
                                    }
                                })
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(foreground)
                                        .child(timer.clone()),
                                ),
                        )
                        // La onda: la barra mas nueva entra por la derecha y la
                        // mas vieja sale por la izquierda. Pausada, la onda queda
                        // quieta y apagada.
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w(px(60. * scale))
                                .h(px(26. * scale))
                                .items_center()
                                .gap(px(2. * scale))
                                .overflow_hidden()
                                .children((0..bars).map(|index| {
                                    let level = levels
                                        .get(levels.len().saturating_sub(bars) + index)
                                        .copied()
                                        .unwrap_or(0.08);
                                    let height = (4. + level.clamp(0.08, 1.) * 20.) * scale;
                                    div()
                                        .w(px(3. * scale))
                                        .flex_none()
                                        .h(px(height))
                                        .rounded_full()
                                        .bg(if paused { rgba(0xffffff2e) } else { wave_color })
                                })),
                        )
                        .child(
                            div()
                                .id("recording-pause")
                                .size(px(34. * scale))
                                .flex_none()
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |style| style.bg(hover))
                                .child(
                                    Icon::new(if paused {
                                        WhatfastIcon::Play
                                    } else {
                                        WhatfastIcon::Pause
                                    })
                                    .with_size(px(18. * scale))
                                    .text_color(coral),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.recording.as_ref().is_some_and(|state| state.paused) {
                                        this.resume_voice_recording(cx);
                                    } else {
                                        this.pause_voice_recording(cx);
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("recording-send")
                                .size(px(38. * scale))
                                .flex_none()
                                .rounded_full()
                                .bg(cx.theme().accent)
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|style| style.opacity(0.9))
                                .child(
                                    Icon::new(WhatfastIcon::Send)
                                        .with_size(px(18. * scale))
                                        .text_color(cx.theme().accent_foreground),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.stop_voice_recording(cx);
                                    cx.notify();
                                })),
                        )
                    })
                    .when(finishing, |pill| {
                        pill.child(
                            h_flex()
                                .flex_1()
                                .justify_center()
                                .gap(px(6. * scale))
                                .items_center()
                                .child(div().size(px(8. * scale)).rounded_full().bg(danger))
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(foreground)
                                        .child(timer.clone()),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(muted)
                                        .child(i18n::t("Sending voice note…")),
                                ),
                        )
                    }),
            ),
            -18.0,
            crate::motion::QUICK_MS,
        )
        .into_any_element()
    }

    pub(crate) fn render_mention_picker(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let matches = self.mention_matches();
        let highlighted = self
            .mention_picker
            .as_ref()
            .map_or(0, |picker| picker.highlighted);
        let selected_background = cx.theme().secondary;
        let dark = cx.theme().mode.is_dark();
        let hover_background = if dark { rgb(0x2a3942) } else { rgb(0xf0f2f5) };
        crate::motion::enter(
            "mention-picker-in",
            v_flex()
                .mx_3()
                .mb_2()
                .mt_2()
                .max_w(px(380. * self.ui_scale))
                .rounded_xl()
                .border_1()
                .border_color(cx.theme().border)
                .shadow_lg()
                .bg(cx.theme().background)
                // La lista flota sobre la conversacion: el clic en una mencion no
                // debe llegar al mensaje que queda detras.
                .occlude()
                .when(matches.is_empty(), |column| {
                    column.child(
                        div()
                            .px_3()
                            .py_2()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(i18n::t("Loading group members…")),
                    )
                })
                .children(matches.into_iter().enumerate().map(|(index, participant)| {
                    let name = mention_display_name(&participant);
                    // Los sufijos tecnicos del jid no son un telefono: se quitan
                    // antes de formatear para no mostrar "@s.whatsapp.net"/"@lid".
                    let phone_raw = participant.phone_number.clone();
                    let phone_base = phone_raw.split('@').next().unwrap_or("").trim();
                    let phone = if phone_base.is_empty() {
                        String::new()
                    } else {
                        whatfast_core::phone::format(phone_base)
                    };
                    let avatar_path = self
                        .store
                        .participant_avatar_path(&participant.participant_id)
                        .filter(|path| !path.is_empty())
                        .unwrap_or_default();
                    h_flex()
                        .id(("mention-row", index))
                        .px_3()
                        .py_2()
                        .gap_3()
                        .items_center()
                        .cursor_pointer()
                        .when(index == highlighted, |row| row.bg(selected_background))
                        .hover(move |style| style.bg(hover_background))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.apply_mention(index, window, cx);
                            cx.notify();
                        }))
                        .child(avatar_element(
                            &name,
                            avatar_path,
                            px(24. * self.ui_scale),
                            cx,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(name),
                        )
                        .when(!phone.is_empty(), |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(phone),
                            )
                        })
                })),
            -18.0,
            crate::motion::QUICK_MS,
        )
        .into_any_element()
    }

    /// The panel of the emojis.
    ///
    /// The reference draws it as a floating box above the composer, with
    /// the rounded corners, the border and the shadow: the box is painted
    /// over the list of the messages and does not push it.
    pub(crate) fn render_emoji_picker(
        &self,
        viewport_height: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        // El orden de los recientes se congela al abrir el panel y dura hasta
        // que se cierra: apretar un emoji varias veces no lo mueve.
        emoji_recent::hold();
        // The measures of the box and of the grid.
        const EMOJI_CELL: f32 = 44.;
        const EMOJI_GLYPH: f32 = 24.;
        const EMOJI_GAP: f32 = 2.;
        const EMOJI_PADDING: f32 = 8.;
        const EMOJI_PANEL_HEIGHT: f32 = 380.;
        const EMOJI_PANEL_GAP: f32 = 8.;
        const EMOJI_PANEL_MARGIN: f32 = 12.;
        let selected = self.emoji_category;
        let reaction_mode = matches!(self.emoji_target, Some(EmojiTarget::Reaction { .. }));
        let has_own_reaction = match &self.emoji_target {
            Some(EmojiTarget::Reaction { message_id, .. }) => self
                .store
                .messages
                .iter()
                .find(|message| &message.id == message_id)
                .is_some_and(|message| message.reactions.iter().any(|reaction| reaction.from_me)),
            _ => false,
        };
        let scale = self.ui_scale;
        // El panel no puede ser mas alto que el hueco que hay sobre el
        // campo: en una ventana baja se recortaba por arriba.
        let panel_height = (EMOJI_PANEL_HEIGHT * scale)
            .min(f32::from(viewport_height) - 200. * scale)
            .max(200. * scale);
        // The grid of the reference is dense: the cell is bigger than the
        // one of the origin and the panel has one column more.
        let columns = EMOJI_COLUMNS + 1;
        let cell = px(EMOJI_CELL * scale);
        let gap = px(EMOJI_GAP * scale);
        let padding = px(EMOJI_PADDING * scale);
        // The section of the recent ones goes at the top of the panel, when
        // the category that is active is the one of all.
        let recent = emoji_recent::recent_emojis();
        let show_recent = selected == EmojiCategory::All && !recent.is_empty();
        let recent_rows = recent.len().div_ceil(columns);
        // The rows of the list: the title of the recent ones, the emojis
        // used lately, the title of the section and the grid of the emojis.
        let title_row = if show_recent { 1 + recent_rows } else { 0 };
        let empty = self.emoji_results.is_empty();
        let grid_rows = self.emoji_results.len().div_ceil(columns);
        let total_rows = title_row + 1 + grid_rows;
        // The title of the section: the one of the reference when the
        // category is the one of all, the name of the category otherwise.
        let label: &'static str = if selected == EmojiCategory::All {
            i18n::t("Smileys and people")
        } else {
            selected.label()
        };
        let hover = cx.theme().muted;
        let foreground = cx.theme().foreground;
        let muted_foreground = cx.theme().muted_foreground;
        // The width of the box: the grid of the emojis and the padding of
        // its rows.
        let width = px((columns as f32 * (EMOJI_CELL + EMOJI_GAP) - EMOJI_GAP
            + EMOJI_PADDING * 2.)
            * scale);
        // El panel cuelga del ancla que se apoya en el borde de arriba del
        // campo: solo deja el hueco de la referencia contra el campo. La
        // barra de la respuesta es hermana suya y va debajo, asi que no hay
        // que sumar su alto ni el de la bandeja de las fotos.
        v_flex()
            .ml(px(EMOJI_PANEL_MARGIN * scale))
            .mb(px(EMOJI_PANEL_GAP * scale))
            .w(width)
            .max_w_full()
            .h(px(panel_height))
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .shadow_lg()
            .overflow_hidden()
            // El panel flota sobre la conversacion: sin esto el clic del
            // emoji tambien llega a la lista de mensajes que queda detras y
            // abre el mensaje de abajo.
            .occlude()
            // La rueda dentro del panel mueve su rejilla, no la conversacion
            // que queda detras: la lista de abajo ya se movio cuando el evento
            // llega aca, asi que se corta la propagacion.
            .on_scroll_wheel(cx.listener(|_, _, _, cx| cx.stop_propagation()))
            // La fila de las categorias, con el dibujo de cada una, como la
            // referencia.
            .child(self.render_emoji_categories(cx))
            // El buscador, con la lupa dentro.
            .child(
                h_flex()
                    .px_3()
                    .pb_2()
                    .gap_2()
                    .child(
                        Input::new(&self.emoji_search)
                            .w_full()
                            .h(px(36. * scale))
                            .rounded_md()
                            .bg(cx.theme().input)
                            .border_1()
                            .border_color(cx.theme().accent)
                            .prefix(
                                Icon::new(IconName::Search)
                                    .with_size(px(16. * scale))
                                    .text_color(cx.theme().muted_foreground),
                            ),
                    )
                    .when(has_own_reaction, |row| {
                        row.child(
                            Button::new("remove-reaction")
                                .label(i18n::t("Remove mine"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.remove_reaction();
                                    cx.notify();
                                })),
                        )
                    }),
            )
            // La rejilla: la seccion de los recientes, el titulo de la
            // seccion y los emojis de la categoria.
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        uniform_list(
                            "emoji-results",
                            total_rows,
                            cx.processor(move |this, rows: Range<usize>, _, cx| {
                                rows.map(|row| {
                                    // El titulo de la seccion de los
                                    // recientes.
                                    if show_recent && row == 0 {
                                        return h_flex().h(cell).px(padding).items_center().child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(foreground)
                                                .child(i18n::t("Recent")),
                                        );
                                    }
                                    // Los emojis usados hace poco.
                                    if show_recent && row <= recent_rows {
                                        let first = (row - 1) * columns;
                                        return h_flex().h(cell).px(padding).gap(gap).children(
                                            (0..columns).filter_map(|column| {
                                                let index = first + column;
                                                let value = recent.get(index)?.clone();
                                                let picked = value.clone();
                                                Some(
                                                    div()
                                                        .id(("recent-emoji", index))
                                                        .size(cell)
                                                        .rounded_md()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(px(EMOJI_GLYPH * scale))
                                                        .cursor_pointer()
                                                        .hover(move |style| style.bg(hover))
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                emoji_recent::remember_emoji(
                                                                    &picked,
                                                                );
                                                                this.choose_emoji(
                                                                    &picked, window, cx,
                                                                );
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(value),
                                                )
                                            }),
                                        );
                                    }
                                    // El titulo de la seccion.
                                    if row == title_row {
                                        if empty {
                                            return h_flex()
                                                .h(cell)
                                                .px(padding)
                                                .items_center()
                                                .justify_center()
                                                .text_sm()
                                                .text_color(muted_foreground)
                                                .child(i18n::t("No emoji found"));
                                        }
                                        return h_flex().h(cell).px(padding).items_center().child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(foreground)
                                                .child(label),
                                        );
                                    }
                                    // La rejilla de los emojis de la
                                    // categoria.
                                    let grid_row = row - title_row - 1;
                                    h_flex().h(cell).px(padding).gap(gap).children(
                                        (0..columns).filter_map(|column| {
                                            let index = grid_row * columns + column;
                                            let emoji = this.emoji_results.get(index)?;
                                            let value = emoji.as_str().to_string();
                                            let picked = value.clone();
                                            Some(
                                                div()
                                                    .id(("emoji", index))
                                                    .size(cell)
                                                    .rounded_md()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(EMOJI_GLYPH * scale))
                                                    .cursor_pointer()
                                                    .hover(move |style| style.bg(hover))
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            emoji_recent::remember_emoji(&picked);
                                                            this.choose_emoji(&picked, window, cx);
                                                            cx.notify();
                                                        },
                                                    ))
                                                    .child(value),
                                            )
                                        }),
                                    )
                                })
                                .collect::<Vec<_>>()
                            }),
                        )
                        .h_full()
                        .track_scroll(&self.emoji_scroll),
                    )
                    .child(crate::scrollbar::overlay(
                        "emoji-scrollbar",
                        &self.emoji_scroll,
                    )),
            )
            .when(reaction_mode, |panel| {
                panel.child(
                    div()
                        .px_3()
                        .pb_1()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(i18n::t("Choose one emoji to react")),
                )
            })
            // Los tabs del pie: los emojis, las imagenes con movimiento y los
            // stickers.
            .when(!reaction_mode, |panel| {
                panel.child(self.render_panel_tabs(cx))
            })
    }

    /// The row of the categories of emojis, with the drawing of each one.
    ///
    /// The reference underlines the category that is active with a green
    /// line under its drawing.
    pub(crate) fn render_emoji_categories(&self, cx: &mut Context<Self>) -> gpui::Div {
        // The measures of the row and of the line of the active category.
        const CATEGORY_SIZE: f32 = 34.;
        const CATEGORY_GLYPH: f32 = 19.;
        const CATEGORY_LINE: f32 = 20.;
        let selected = self.emoji_category;
        let hover = cx.theme().muted;
        let accent = cx.theme().accent;
        let foreground = cx.theme().foreground;
        let scale = self.ui_scale;
        h_flex().flex_none().px_2().py_2().gap_1().children(
            EmojiCategory::ALL
                .into_iter()
                .enumerate()
                .map(|(index, category)| {
                    let active = category == selected;
                    v_flex()
                        .id(("emoji-category", index))
                        .w(px(CATEGORY_SIZE * scale))
                        .h(px(CATEGORY_SIZE * scale))
                        .rounded_md()
                        .items_center()
                        .justify_center()
                        .gap(px(2.))
                        .cursor_pointer()
                        // Pill activo sutil en vez del circulo blanco opaco:
                        // el emoji de categoria deja de competir con la rejilla.
                        .when(active, |tab| tab.bg(accent.opacity(0.15)))
                        .hover(move |style| style.bg(hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_emoji_category(category);
                            cx.notify();
                        }))
                        .child(
                            emoji_category_icon(category)
                                .with_size(px(CATEGORY_GLYPH * scale))
                                .text_color(if active { accent } else { foreground }),
                        )
                        // The green line under the drawing of the category
                        // that is active.
                        .child(
                            div()
                                .h(px(2.))
                                .w(px(CATEGORY_LINE * scale))
                                .rounded_full()
                                .when(active, |line| line.bg(accent)),
                        )
                }),
        )
    }

    /// The tabs of the panel of the composer.
    ///
    /// port: the reference has three tabs at the foot of the panel: the
    /// emojis, the pictures with movement and the stickers. The app has no
    /// pictures with movement, so that tab cannot be pressed.
    pub(crate) fn render_panel_tabs(&self, cx: &mut Context<Self>) -> gpui::Div {
        // The measures of the pill and of its tabs.
        const TAB_SIZE: f32 = 28.;
        const TAB_WIDTH: f32 = 44.;
        let active = self.panel_tab;
        let hover = cx.theme().muted;
        let accent = cx.theme().accent;
        let muted_foreground = cx.theme().muted_foreground;
        let scale = self.ui_scale;
        h_flex()
            .flex_none()
            .justify_center()
            .border_t_1()
            .border_color(cx.theme().border)
            .py(px(8. * scale))
            // The three tabs live in a pill, like in the reference.
            .child(
                h_flex()
                    .rounded_full()
                    .bg(cx.theme().secondary)
                    .gap(px(2.))
                    .p(px(3. * scale))
                    .child(
                        div()
                            .id("panel-tab-emoji")
                            .h(px(TAB_SIZE * scale))
                            .w(px(TAB_WIDTH * scale))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .when(active == PanelTab::Emoji, |tab| {
                                tab.bg(accent.opacity(0.18))
                            })
                            .hover(move |style| style.bg(hover))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_panel_tab(PanelTab::Emoji, cx);
                            }))
                            .child(
                                Icon::new(WhatfastIcon::Smile)
                                    .with_size(px(18. * scale))
                                    .text_color(if active == PanelTab::Emoji {
                                        accent
                                    } else {
                                        muted_foreground
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("panel-tab-gif")
                            .h(px(TAB_SIZE * scale))
                            .w(px(TAB_WIDTH * scale))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_xs()
                            .when(active == PanelTab::Gif, |tab| tab.bg(accent.opacity(0.18)))
                            .hover(move |style| style.bg(hover))
                            .text_color(if active == PanelTab::Gif {
                                accent
                            } else {
                                muted_foreground
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_panel_tab(PanelTab::Gif, cx);
                            }))
                            .child(i18n::t("GIF")),
                    )
                    .child(
                        div()
                            .id("panel-tab-sticker")
                            .h(px(TAB_SIZE * scale))
                            .w(px(TAB_WIDTH * scale))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .when(active == PanelTab::Sticker, |tab| {
                                tab.bg(accent.opacity(0.18))
                            })
                            .hover(move |style| style.bg(hover))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_panel_tab(PanelTab::Sticker, cx);
                            }))
                            .child(
                                Icon::new(WhatfastIcon::Sticker)
                                    .with_size(px(18. * scale))
                                    .text_color(if active == PanelTab::Sticker {
                                        accent
                                    } else {
                                        muted_foreground
                                    }),
                            ),
                    ),
            )
    }

    pub(crate) fn render_search_results(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pending = self.rpc.pending_requests().any(|pending| {
            matches!(pending, PendingRequest::Search { generation, .. } if *generation == self.search_generation)
        });
        let total = self.search_results.len();
        let query_len = self.search_query.trim().chars().count();
        let mut content = v_flex().absolute().inset_0().bg(cx.theme().background);
        if pending && total == 0 {
            return content.child(
                div()
                    .p_4()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(i18n::t("Searching local data…")),
            );
        }
        if let Some(error) = self.search_error.clone() {
            return content.child(div().p_4().text_sm().text_color(rgb(0xb91c1c)).child(error));
        }
        if total == 0 {
            return content.child(
                div()
                    .p_4()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(if query_len < 3 {
                        i18n::t("No contacts or chats found")
                    } else {
                        i18n::t("No local results")
                    }),
            );
        }

        let rows = Rc::new(self.search_results.rows());
        let row_sizes = Rc::new(
            rows.iter()
                .map(|row| {
                    let height = match row {
                        SearchResultRow::Header { .. } => SEARCH_HEADER_HEIGHT,
                        SearchResultRow::Contact { .. } => SEARCH_CONTACT_HEIGHT,
                        SearchResultRow::Group { .. } | SearchResultRow::Message { .. } => {
                            SEARCH_RESULT_HEIGHT
                        }
                    };
                    size(px(1.), px(height * self.ui_scale))
                })
                .collect::<Vec<_>>(),
        );
        let rows_for_list = rows.clone();
        content = content.child(
            v_flex()
                .relative()
                .flex_1()
                .min_h_0()
                .on_scroll_wheel(cx.listener(|this, event, window, cx| {
                    this.handle_smooth_scroll_input(ScrollSurface::Search, event, window, cx);
                }))
                .child(
                    v_virtual_list(
                        cx.entity().clone(),
                        "search-result-list",
                        row_sizes,
                        move |this, visible_range, _, cx| {
                            if this.store.connection == proto::ConnectionState::Connected
                                && this.rpc.pending_media_count() < 4
                            {
                                for row_index in visible_range.clone() {
                                    match rows_for_list.get(row_index) {
                                        Some(SearchResultRow::Contact { source_index, .. }) => {
                                            if let Some(contact) =
                                                this.search_results.contacts.get(*source_index)
                                            {
                                                if !contact.chat_id.is_empty() {
                                                    let has_avatar = this
                                                        .store
                                                        .chat(&contact.chat_id)
                                                        .is_some_and(|c| !c.avatar_path.is_empty());
                                                    if !has_avatar
                                                        && !this
                                                            .avatar_attempted
                                                            .contains(&contact.chat_id)
                                                    {
                                                        this.load_avatar(contact.chat_id.clone());
                                                    }
                                                } else if !contact.contact_jid.is_empty() {
                                                    let has_avatar = this
                                                        .store
                                                        .participant_avatar_path(
                                                            &contact.contact_jid,
                                                        )
                                                        .is_some();
                                                    if !has_avatar
                                                        && !this
                                                            .participant_avatar_attempted
                                                            .contains(&contact.contact_jid)
                                                    {
                                                        this.load_participant_avatar(
                                                            contact.contact_jid.clone(),
                                                        );
                                                    }
                                                }
                                            }
                                        }
                                        Some(SearchResultRow::Group { source_index, .. }) => {
                                            if let Some(chat) =
                                                this.search_results.groups.get(*source_index)
                                            {
                                                let has_avatar = this
                                                    .store
                                                    .chat(&chat.id)
                                                    .is_some_and(|c| !c.avatar_path.is_empty())
                                                    || !chat.avatar_path.is_empty();
                                                if !has_avatar
                                                    && !this.avatar_attempted.contains(&chat.id)
                                                {
                                                    this.load_avatar(chat.id.clone());
                                                }
                                            }
                                        }
                                        Some(SearchResultRow::Message { source_index, .. }) => {
                                            if let Some(chat) = this
                                                .search_results
                                                .messages
                                                .get(*source_index)
                                                .and_then(|message| message.chat.as_ref())
                                            {
                                                let has_avatar = this
                                                    .store
                                                    .chat(&chat.id)
                                                    .is_some_and(|c| !c.avatar_path.is_empty())
                                                    || !chat.avatar_path.is_empty();
                                                if !has_avatar
                                                    && !this.avatar_attempted.contains(&chat.id)
                                                {
                                                    this.load_avatar(chat.id.clone());
                                                }
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            visible_range
                                .filter_map(|row_index| rows_for_list.get(row_index).cloned())
                                .filter_map(|row| this.render_search_result_row(row, cx))
                                .collect::<Vec<_>>()
                        },
                    )
                    .track_scroll(&self.search_scroll),
                )
                .scrollbar(&self.search_scroll, ScrollbarAxis::Vertical),
        );
        if query_len < 3 {
            content = content.child(
                div()
                    .flex_none()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(i18n::t("Type 3 characters to include messages")),
            );
        }
        content
    }

    /// One row of the list of results. Every section paints the same shape of
    /// the reference: the avatar, the name, the time of the last message and
    /// one line of text, with the part the query matched in the color of the
    /// accent.
    pub(crate) fn render_search_result_row(
        &self,
        row: SearchResultRow,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let selected_background = cx.theme().secondary;
        let hover_background = cx.theme().muted;
        let muted = cx.theme().muted_foreground;
        let accent = cx.theme().accent;
        let query = self.search_query.trim().to_string();
        match row {
            SearchResultRow::Header { title } => Some(
                h_flex()
                    .w_full()
                    .h(px(SEARCH_HEADER_HEIGHT * self.ui_scale))
                    .px_3()
                    .items_end()
                    .pb_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted)
                    .child(title)
                    .into_any_element(),
            ),
            SearchResultRow::Contact {
                result_index,
                source_index,
            } => {
                let contact = self.search_results.contacts.get(source_index)?.clone();
                let cached_avatar = if !contact.chat_id.is_empty() {
                    self.store
                        .chat(&contact.chat_id)
                        .map(|c| c.avatar_path.as_str())
                } else {
                    None
                };
                let avatar_path = cached_avatar
                    .or_else(|| self.store.participant_avatar_path(&contact.contact_jid))
                    .unwrap_or("");
                Some(
                    h_flex()
                        .id(("search-contact", result_index))
                        .w_full()
                        .h(px(SEARCH_CONTACT_HEIGHT * self.ui_scale))
                        .overflow_hidden()
                        .px_3()
                        .gap_3()
                        .items_center()
                        .cursor_pointer()
                        .when(result_index == self.search_highlighted, |row| {
                            row.bg(selected_background)
                        })
                        .hover(move |style| style.bg(hover_background))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.search_highlighted = result_index;
                            this.activate_search_result(window, cx);
                        }))
                        .child(avatar_element(
                            &contact.display_name,
                            avatar_path,
                            px(49. * self.ui_scale),
                            cx,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(search_highlighted(&contact.display_name, &query, accent)),
                        )
                        .into_any_element(),
                )
            }
            SearchResultRow::Group {
                result_index,
                source_index,
            } => {
                let chat = self.search_results.groups.get(source_index)?.clone();
                let preview = if chat.last_message_preview.is_empty() {
                    i18n::t("No messages yet").to_string()
                } else if chat.last_message_from_me {
                    format!(
                        "{}: {}",
                        i18n::t("You"),
                        chat_preview(&chat.last_message_preview)
                    )
                } else {
                    chat_preview(&chat.last_message_preview)
                };
                let cached_avatar = self.store.chat(&chat.id).map(|c| c.avatar_path.as_str());
                let avatar_path = cached_avatar.unwrap_or(chat.avatar_path.as_str());
                let time = chat_time_label(chat.last_message_timestamp_ms, now_ms());
                let group = chat.kind() == proto::ChatKind::Group;
                Some(
                    h_flex()
                        .id(("search-chat", result_index))
                        .w_full()
                        .h(px(SEARCH_RESULT_HEIGHT * self.ui_scale))
                        .overflow_hidden()
                        .px_3()
                        .gap_3()
                        .items_center()
                        .cursor_pointer()
                        .when(result_index == self.search_highlighted, |row| {
                            row.bg(selected_background)
                        })
                        .hover(move |style| style.bg(hover_background))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.search_highlighted = result_index;
                            this.activate_search_result(window, cx);
                        }))
                        .child(avatar_element_of(
                            &chat.title,
                            avatar_path,
                            px(49. * self.ui_scale),
                            group,
                            cx,
                        ))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    h_flex()
                                        .w_full()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(search_highlighted(
                                                    &chat.title,
                                                    &query,
                                                    accent,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .text_xs()
                                                .text_color(muted)
                                                .child(time),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .text_color(muted)
                                        .child(search_highlighted(&preview, &query, accent)),
                                ),
                        )
                        .into_any_element(),
                )
            }
            SearchResultRow::Message {
                result_index,
                source_index,
            } => {
                let message = self.search_results.messages.get(source_index)?.clone();
                let group = message
                    .chat
                    .as_ref()
                    .is_some_and(|chat| chat.kind() == proto::ChatKind::Group);
                let avatar_path = message
                    .chat
                    .as_ref()
                    .and_then(|chat| {
                        self.store
                            .chat(&chat.id)
                            .map(|stored| stored.avatar_path.clone())
                            .filter(|path| !path.is_empty())
                            .or_else(|| {
                                (!chat.avatar_path.is_empty()).then(|| chat.avatar_path.clone())
                            })
                    })
                    .unwrap_or_default();
                let sender = if message.sender_name == "You" {
                    i18n::t("You").to_string()
                } else {
                    message.sender_name.clone()
                };
                let snippet = one_line(&message.snippet);
                let preview = if group && !sender.is_empty() {
                    format!("{sender}: {snippet}")
                } else {
                    snippet
                };
                let time = chat_time_label(message.timestamp_ms, now_ms());
                Some(
                    h_flex()
                        .id(("search-message", result_index))
                        .w_full()
                        .h(px(SEARCH_RESULT_HEIGHT * self.ui_scale))
                        .overflow_hidden()
                        .px_3()
                        .gap_3()
                        .items_center()
                        .cursor_pointer()
                        .when(result_index == self.search_highlighted, |row| {
                            row.bg(selected_background)
                        })
                        .hover(move |style| style.bg(hover_background))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.search_highlighted = result_index;
                            this.activate_search_result(window, cx);
                        }))
                        .child(avatar_element_of(
                            &message.chat_title,
                            &avatar_path,
                            px(49. * self.ui_scale),
                            group,
                            cx,
                        ))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    h_flex()
                                        .w_full()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(search_highlighted(
                                                    &message.chat_title,
                                                    &query,
                                                    accent,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .text_xs()
                                                .text_color(muted)
                                                .child(time),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .text_color(muted)
                                        .child(search_highlighted(&preview, &query, accent)),
                                ),
                        )
                        .into_any_element(),
                )
            }
        }
    }

    /// The wallpaper of the conversation.
    ///
    /// port: the reference (`docs/referencia/01-whatsapp-chats.png`) paints a
    /// pattern of line drawings behind the messages of the conversation.
    /// GPUI cannot repeat an image, so the pattern is a grid of small glyphs
    /// of the icon set, painted with a very low opacity. The layer is
    /// absolute, so it does not move when the list of the messages scrolls.
    ///
    /// The grid is painted by one `canvas` and not by one `div` per glyph: a
    /// 1600×1000 window has about 140 cells, and 140 elements per frame cost
    /// more than the pattern itself.
    pub(crate) fn conversation_wallpaper(
        &self,
        width: Pixels,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        if self.battery_saver {
            return None;
        }
        match self.settings.chat_background {
            ChatBackground::None => return None,
            ChatBackground::Image => {
                if self.settings.chat_wallpaper.is_empty() {
                    return None;
                }
                let path = whatfast_model::paths::config_dir().join(&self.settings.chat_wallpaper);
                if !path.is_file() {
                    return None;
                }
                return Some(
                    div().absolute().inset_0().overflow_hidden().child(
                        img(path)
                            .w_full()
                            .h_full()
                            .object_fit(ObjectFit::Cover)
                            .opacity(self.settings.chat_wallpaper_opacity),
                    ),
                );
            }
            ChatBackground::Color => {
                let fallback = cx.theme().background;
                let color = crate::tokens::parse_color(&self.settings.chat_background_color)
                    .map(gpui::Hsla::from)
                    .unwrap_or(fallback);
                return Some(div().absolute().inset_0().bg(color));
            }
            ChatBackground::Pattern => {}
        }
        let color = cx.theme().muted_foreground.opacity(WALLPAPER_OPACITY);
        let glyphs = wallpaper_glyphs();
        let columns = (f32::from(width) / f32::from(WALLPAPER_STEP_X)).ceil() as usize + 1;
        let rows = (f32::from(height) / f32::from(WALLPAPER_STEP_Y)).ceil() as usize + 1;
        let mut cells = Vec::with_capacity(columns * rows);
        for row in 0..rows {
            for column in 0..columns {
                let index = row * columns + column;
                // The pattern of the reference is not a perfect grid: a small
                // offset per cell keeps it from looking like a table.
                let offset_x = ((gpui::hash(&index) % 21) as f32 - 10.) * 2.5;
                let offset_y = ((gpui::hash(&(index + 1)) % 15) as f32 - 7.) * 2.5;
                let glyph_size =
                    f32::from(WALLPAPER_GLYPH_SIZE) * (0.85 + (index % 4) as f32 * 0.1);
                cells.push((
                    f32::from(WALLPAPER_STEP_X) * column as f32 + offset_x,
                    f32::from(WALLPAPER_STEP_Y) * row as f32 + offset_y,
                    glyph_size,
                    index % glyphs.len(),
                ));
            }
        }
        Some(
            div().absolute().inset_0().overflow_hidden().child(
                canvas(
                    move |_, _, _| (cells, glyphs),
                    move |bounds, (cells, glyphs), window, cx| {
                        for (left, top, glyph_size, glyph) in cells {
                            let glyph_bounds = gpui::Bounds {
                                origin: point(
                                    bounds.origin.x + px(left),
                                    bounds.origin.y + px(top),
                                ),
                                size: size(px(glyph_size), px(glyph_size)),
                            };
                            let _ = window.paint_svg(
                                glyph_bounds,
                                glyphs[glyph].clone(),
                                None,
                                gpui::TransformationMatrix::unit(),
                                color,
                                cx,
                            );
                        }
                    },
                )
                .absolute()
                .inset_0(),
            ),
        )
    }
}
