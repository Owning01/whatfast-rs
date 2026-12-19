//! La burbuja de un mensaje: texto, enlaces, encuestas y estados.

use super::*;

impl Whatfast {
    pub(crate) fn render_message(
        &self,
        index: usize,
        bubble_width: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        // Los Zaps tienen su propia burbuja electrica con su contador de 24 h.
        if self
            .store
            .messages
            .get(index)
            .is_some_and(|message| message.is_zap)
        {
            return self.render_zap_message(index, bubble_width, cx);
        }
        let message = &self.store.messages[index];
        // The bubbles of the messages: the gray of the received ones and the
        // green of the sent ones, the same colors of the reference.
        let (bubble_in, bubble_out) = tokens::bubble_colors(&self.active_theme());
        let bubble_in = gpui::Hsla::from(bubble_in);
        let bubble_out = gpui::Hsla::from(bubble_out);
        let text_content = match message.content.as_ref() {
            Some(proto::message::Content::Text(text)) => Some(text.clone()),
            _ => None,
        };
        let image_content = match message.content.as_ref() {
            Some(proto::message::Content::Image(image)) => Some(image.clone()),
            _ => None,
        };
        // El adjunto (un documento, un video o un audio) y las tarjetas de
        // la ubicacion y de los contactos.
        let attachment_content = match message.content.as_ref() {
            Some(proto::message::Content::Attachment(attachment)) => Some(attachment.clone()),
            _ => None,
        };
        let card_content = message
            .content
            .as_ref()
            .filter(|content| ubicaciones::is_card_content(content))
            .cloned();
        let poll_content = match message.content.as_ref() {
            Some(proto::message::Content::Poll(poll)) => Some(poll.clone()),
            _ => None,
        };
        // Las opciones de un mensaje de un bot de negocios: los botones o las
        // filas de la lista que el usuario puede tocar.
        let interactive_content = match message.content.as_ref() {
            Some(proto::message::Content::Interactive(interactive))
                if !interactive.options.is_empty() =>
            {
                Some(interactive.clone())
            }
            _ => None,
        };
        // La respuesta de un bot de IA: las fotos de la tarjeta.
        let bot_content = match message.content.as_ref() {
            Some(proto::message::Content::Bot(bot)) if !bot.pictures.is_empty() => {
                Some(bot.clone())
            }
            _ => None,
        };
        // El mensaje de visualizacion unica no trae el contenido: la burbuja
        // es el aviso de WhatsApp.
        let view_once = is_view_once_message(message);
        let sticker = image_content.as_ref().is_some_and(|image| image.sticker);
        // Un mensaje eliminado deja su lugar en el hilo con el aviso, como en
        // WhatsApp: el contenido ya no existe y la burbuja lo dice.
        let revoked = message.revoked;
        // El aviso de una llamada no es un texto cualquiera: la fila lleva
        // el auricular y la perdida va en rojo, como en WhatsApp Web.
        let call_log = crate::calllog::CallLog::of(message);
        let text = if revoked {
            i18n::t("This message was deleted").to_string()
        } else if sticker || view_once || poll_content.is_some() {
            String::new()
        } else if let Some(log) = call_log.as_ref() {
            log.label()
        } else if card_content.is_some() {
            // La tarjeta de la ubicacion o del contacto ya dice el nombre: el
            // texto del mensaje es ese mismo nombre y repetirlo lo dibujaba
            // dos veces, debajo de la tarjeta.
            String::new()
        } else {
            // port: el texto de la burbuja no repite el nombre del archivo ni
            // el del lugar: las tarjetas ya los dicen.
            attachments::bubble_text(message).to_string()
        };
        // El texto se corta con el mismo ancho con el que se midio la altura.
        let text_width = px((f32::from(bubble_width) - 24. * self.ui_scale).max(80.));
        let reaction_chips = reaction_counts(message);
        let reply_target_id = message.reply_to_message_id.clone();
        // A status is not in the open thread: the reply still names it, and
        // the strip of the profile is where its preview lives.
        let status_reply = answers_a_status(message, self.store.statuses_chat_id());
        let reply_target = self.store.message(&reply_target_id).cloned().or_else(|| {
            if status_reply {
                status_message(self.store.statuses(), &reply_target_id).cloned()
            } else {
                None
            }
        });
        let reply_count = self.store.reply_count(&message.id);
        let first_reply_id = self.store.first_reply_id(&message.id).map(str::to_owned);
        let chat_id = message.chat_id.clone();
        let message_id = message.id.clone();
        let starred = self.store.message_is_starred(&chat_id, &message_id);
        // El nombre del grupo que muestra los botones del mensaje con solo
        // pasarle el cursor por encima: la fila entera es el grupo, asi los
        // botones siguen visibles cuando el puntero baja hasta ellos.
        let actions_group = format!("message-actions-{}", message.id);
        let body_message_id = message.id.clone();
        let search_target = self.search_target_message_id.as_deref() == Some(message.id.as_str());
        let reply_action_message_id = message_id.clone();
        let more_action_message_id = message_id.clone();
        let bubble_menu_message_id = message_id.clone();
        let selection_message_id = message_id.clone();
        // La seleccion multiple se dibuja sobre la conversacion: la fila
        // muestra su casilla y el clic marca el mensaje en vez de abrirlo.
        let selecting = self.message_selection.is_some();
        let checked = self
            .message_selection
            .as_ref()
            .is_some_and(|selection| selection.ids.contains(&message.id));
        let message_image_chat_id = chat_id.clone();
        let message_image_id = message_id.clone();
        let image_failure = self
            .image_failures
            .get(&(chat_id.clone(), message_id.clone()))
            .cloned();
        let reaction_chat_id = chat_id.clone();
        let reaction_message_id = message_id.clone();
        let own_reaction_background: gpui::Hsla = if cx.theme().is_dark() {
            rgb(0x164e3d).into()
        } else {
            rgb(0xd9fdd3).into()
        };
        let reaction_hover = if cx.theme().is_dark() {
            rgb(0x245c4e)
        } else {
            rgb(0xc8f4c1)
        };
        let group_incoming = !message.from_me
            && self
                .store
                .selected_chat()
                .is_some_and(|chat| chat.kind() == proto::ChatKind::Group);
        let meta_text = if message.edited {
            i18n::t("edited").to_string()
        } else {
            String::new()
        };
        // La tilde de la referencia: el reloj mientras sale, una para el
        // enviado, dos para el entregado y dos azules para el leido. Antes
        // esto se escribia con palabras debajo de la burbuja.
        let status_glyph = if message.from_me {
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
        // port: the reference writes the hour of the message at the end of
        // the text, inside the bubble, and it is the first thing that
        // changes when the day of the message is not the day of the one
        // before it.
        let time_label = bubble_time_label(
            message.timestamp_ms,
            local_offset_minutes(message.timestamp_ms),
        );
        // The tail of the bubble has the colour of the bubble: a sticker has
        // no bubble, so it has no tail either.
        let bubble_color = if sticker {
            gpui::transparent_black()
        } else if message.from_me {
            bubble_out
        } else {
            bubble_in
        };
        let starts_cluster = self.starts_cluster(index);
        let vertical_padding = px(if self.density == Density::Compact {
            if starts_cluster { 3. } else { 2. }
        } else if starts_cluster {
            5.
        } else {
            3.5
        } * self.ui_scale);
        let bubble_element = v_flex()
            .id(("message-bubble", index))
            .max_w(bubble_width)
            .when(!sticker, |bubble| {
                bubble.px(px(12. * self.ui_scale)).py(vertical_padding)
            })
            // La primera burbuja de un bloque agudiza solo la esquina de
            // afuera: el resto sigue redondeado, como el WhatsApp clasico.
            .when(starts_cluster, |bubble| {
                let corner = px(2. * self.ui_scale);
                if message.from_me {
                    bubble.rounded_lg().rounded_tr(corner)
                } else {
                    bubble.rounded_lg().rounded_tl(corner)
                }
            })
            .when(!starts_cluster, |bubble| bubble.rounded_lg())
            // The tail of the bubble is painted in the
            // corner of the bubble, so the bubble has
            // to be the place where it is measured.
            .relative()
            // The bubble hugs its content, the way the
            // reference draws it: the hour goes right
            // after the text and not at the end of a
            // bubble as wide as the row of the actions.
            .when(message.from_me, |bubble| bubble.self_end())
            .when(!message.from_me, |bubble| bubble.self_start())
            .when(search_target, |bubble| {
                bubble.border_2().border_color(cx.theme().accent)
            })
            .when(
                self.active_focus_zone == FocusZone::MessageList
                    && self.focused_message_id.as_deref() == Some(message.id.as_str()),
                |bubble| bubble.border_2().border_color(cx.theme().ring),
            )
            .gap_1()
            .bg(if sticker {
                gpui::transparent_black()
            } else if message.from_me {
                // port: the bubble of the sent messages of the
                // reference is the green of the theme.
                bubble_out
            } else {
                // The received messages have their own bubble:
                // the gray of the reference.
                bubble_in
            })
            .on_aux_click(cx.listener({
                let message_id = bubble_menu_message_id.clone();
                move |this, event: &ClickEvent, window, cx| {
                    if !event.is_secondary() {
                        return;
                    }
                    let position = event
                        .mouse_position()
                        .unwrap_or_else(|| window.mouse_position());
                    this.open_message_menu(message_id.clone(), position, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            // The point of the corner: at the left of the
            // received bubbles and at the right of the
            // sent ones. The tail sticks out of the
            // corner, the way the reference draws it.
            .when(!sticker && starts_cluster, |bubble| {
                bubble.child(
                    div()
                        .absolute()
                        .top(px(BUBBLE_TAIL_OFFSET * self.ui_scale))
                        .when(message.from_me, |tail| {
                            tail.right(px(BUBBLE_TAIL_OFFSET * self.ui_scale))
                        })
                        .when(!message.from_me, |tail| {
                            tail.left(px(BUBBLE_TAIL_OFFSET * self.ui_scale))
                        })
                        .child(bubble_tail(bubble_color, message.from_me, self.ui_scale)),
                )
            })
            .when(group_incoming, |bubble| {
                let directory_member =
                    self.mention_directories
                        .get(&message.chat_id)
                        .and_then(|members| {
                            members.iter().find(|m| {
                                m.participant_id == message.sender_id
                                    || (!m.phone_number.is_empty()
                                        && message.sender_id.starts_with(&m.phone_number))
                                    || (!m.participant_id.is_empty()
                                        && message.sender_id.split('@').next()
                                            == m.participant_id.split('@').next())
                            })
                        });
                let sender_name = if !message.sender_name.trim().is_empty() {
                    message.sender_name.trim().to_string()
                } else if !message.sender_phone_number.trim().is_empty() {
                    whatfast_core::phone::format(message.sender_phone_number.trim())
                } else if let Some(participant) = directory_member {
                    crate::text::mention_display_name(participant)
                } else if let Some(chat) = self.store.chats.iter().find(|c| {
                    let c_id = c.id.split('@').next().unwrap_or("");
                    let s_id = message.sender_id.split('@').next().unwrap_or("");
                    !c_id.is_empty() && c_id == s_id
                }) {
                    chat.title.clone()
                } else if !message.sender_id.trim().is_empty() {
                    message
                        .sender_id
                        .split('@')
                        .next()
                        .unwrap_or("")
                        .to_string()
                } else {
                    i18n::t("Unknown contact").to_string()
                };
                let participant_phone = directory_member
                    .map(|member| member.phone_number.clone())
                    .filter(|phone| !phone.trim().is_empty())
                    .unwrap_or_else(|| message.sender_phone_number.trim().to_string());
                // El telefono del directorio puede ser el LID del miembro: la
                // ficha solo muestra y copia lo que el formateador reconoce
                // como numero.
                let has_phone = !participant_phone.trim().is_empty()
                    && whatfast_core::phone::format(&participant_phone) != participant_phone.trim();
                let identity_key = if !message.sender_id.is_empty() {
                    &message.sender_id
                } else {
                    &sender_name
                };
                let name_color = cx.theme().blue.hue(identity_hue(identity_key));
                // Con nombre resuelto no se anexa el numero: en los grupos el
                // campo del telefono suele ser el LID de 15 digitos.
                let show_number = !message.sender_phone_number.is_empty()
                    && message.sender_name.trim().is_empty()
                    && whatfast_core::phone::format(&message.sender_phone_number) != sender_name;
                let header_hover = cx.theme().muted;
                // port: WhatsApp abre la ficha del que escribio al tocar su
                // nombre: escribirle, responderle en privado o copiar el
                // numero. El numero tambien es parte del blanco del clic.
                let menu = ParticipantMenu {
                    chat_id: message.chat_id.clone(),
                    participant_id: message.sender_id.clone(),
                    name: sender_name.clone(),
                    phone_number: participant_phone,
                    shows_number: has_phone,
                    message_id: message.id.clone(),
                    preview: message_preview(message),
                    position: point(px(0.), px(0.)),
                };
                bubble.child(
                    h_flex()
                        .id(("group-sender", index))
                        .items_baseline()
                        .gap_2()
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
                                .text_color(name_color)
                                .child(sender_name),
                        )
                        .when(show_number, |header| {
                            header.child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(whatfast_core::phone::format(
                                        &message.sender_phone_number,
                                    )),
                            )
                        }),
                )
            })
            .when(!reply_target_id.is_empty(), |bubble| {
                let target_id = reply_target_id.clone();
                let (sender, preview) = if status_reply {
                    if message.status_mention {
                        // El aviso de una mencion muestra solo de quien es el
                        // estado: el texto del estado ya es el cuerpo de la
                        // burbuja, como en WhatsApp.
                        let author = if message.from_me {
                            i18n::t("Your status").to_string()
                        } else {
                            reply_target
                                .as_ref()
                                .map(|target| self.quoted_author_name(target))
                                .filter(|name| !name.trim().is_empty())
                                .or_else(|| {
                                    self.store.selected_chat().map(|chat| chat.title.clone())
                                })
                                .unwrap_or_else(|| i18n::t("Status").to_string())
                        };
                        (author, String::new())
                    } else {
                        // The header says the answer was to a status; the line
                        // under it is the status itself, or that it is gone.
                        (
                            i18n::t("Status").to_string(),
                            reply_target
                                .as_ref()
                                .map(status_preview)
                                .unwrap_or_else(|| i18n::t("Status unavailable").to_string()),
                        )
                    }
                } else {
                    reply_target.as_ref().map_or_else(
                        || {
                            (
                                i18n::t("Original message").to_string(),
                                i18n::t("Message unavailable").to_string(),
                            )
                        },
                        |target| (self.quoted_author_name(target), message_preview(target)),
                    )
                };
                // La cita del estado lleva su miniatura: el texto del estado
                // ya es el cuerpo de la burbuja, asi que la linea de adelanto
                // no va y la foto queda como lo unico que lo identifica.
                let reply_thumb = reply_target
                    .as_ref()
                    .and_then(|target| reply_thumbnail(&self.store, target, 38. * self.ui_scale));
                bubble.child(
                    h_flex()
                        .id(("quoted-message", index))
                        .w_full()
                        .min_w(px(180.))
                        .px_3()
                        .py_2()
                        .gap_2()
                        .items_center()
                        .justify_between()
                        .rounded_md()
                        .border_l_4()
                        .border_color(cx.theme().accent)
                        // El tinte translucido de la cita deja ver el color de
                        // la burbuja: no es una tarjeta aparte, es la misma
                        // conversacion.
                        .bg(if cx.theme().is_dark() {
                            rgba(0x00000038)
                        } else {
                            rgba(0x0000000c)
                        })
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
                                .when(!preview.is_empty(), |column| {
                                    column.child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(preview),
                                    )
                                }),
                        )
                        .when_some(reply_thumb, |quote, thumb| quote.child(thumb))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if status_reply {
                                // Tapping the quote opens the status it
                                // answers, when it is still in the strip.
                                crate::statuses::open_status_message(this, &target_id, cx);
                            } else {
                                this.scroll_to_message(&target_id);
                            }
                            cx.notify();
                        })),
                )
            })
            // El aviso va antes de cualquier otro contenido: un mensaje de
            // visualizacion unica no tiene foto ni texto que mostrar.
            .when(view_once, |bubble| {
                bubble.child(self.render_view_once(index, cx))
            })
            .when_some(image_content, |bubble, image| {
                let (image_width, image_height) =
                    image_render_size(&image, self.ui_scale, text_width);
                let row_path = image_row_path(&image).to_string();
                let viewer_path = image_viewer_path(&image).to_string();
                // El sticker con sonido lleva el clip en las columnas del
                // adjunto: el altavoz de la esquina lo reproduce cuando se
                // toca, como WhatsApp.
                let sound_path = image.audio_local_path.clone();
                let sound_cached = !sound_path.is_empty() && self.store.media_exists(&sound_path);
                let has_sound = image.sticker
                    && (image.audio_downloadable || !image.audio_local_path.is_empty());
                let sound_chat_id = message.chat_id.clone();
                let sound_message_id = message.id.clone();
                let sound_active = self
                    .voice
                    .is_on(&(sound_chat_id.clone(), sound_message_id.clone()))
                    && !self.voice.paused;
                // El clip se esta bajando: el altavoz lo dice en vez de
                // quedarse mudo ante el toque.
                let sound_wanted = self
                    .sticker_sound_wanted
                    .contains(&(sound_chat_id.clone(), sound_message_id.clone()));
                // El sticker animado se pinta desde el archivo
                // entero: el thumbnail es un solo cuadro y con
                // el no se mueve nada.
                let image_path = image_source_candidates(&image, &row_path, &viewer_path)
                    .into_iter()
                    .find(|path| !path.is_empty() && self.store.media_exists(path))
                    .unwrap_or_default()
                    .to_string();
                let image_is_cached = !image_path.is_empty();
                let cached_path_missing =
                    (!row_path.is_empty() || !viewer_path.is_empty()) && !image_is_cached;
                let retryable =
                    image.downloadable && (image_failure.is_some() || cached_path_missing);
                let placeholder = if cached_path_missing {
                    if image.sticker {
                        i18n::t("The cached sticker is missing. Click to reload.").to_string()
                    } else {
                        i18n::t("The cached photo is missing. Click to reload.").to_string()
                    }
                } else if let Some(failure) = image_failure.clone() {
                    failure
                } else if image.downloadable {
                    if image.sticker {
                        i18n::t("Loading the sticker…").to_string()
                    } else {
                        i18n::t("Loading the photo…").to_string()
                    }
                } else if image.sticker {
                    i18n::t("That sticker is no longer available").to_string()
                } else {
                    i18n::t("Photo is no longer available").to_string()
                };
                let viewer_chat_id = message_image_chat_id.clone();
                let viewer_message_id = message_image_id.clone();
                let retry_chat_id = message_image_chat_id.clone();
                let retry_message_id = message_image_id.clone();
                let loading_color = cx.theme().muted_foreground;
                let fallback_color = cx.theme().muted_foreground;
                let decoding_label = if image.sticker {
                    i18n::t("Decoding the sticker…").to_string()
                } else {
                    i18n::t("Decoding the photo…").to_string()
                };
                let decode_failure_label = if image.sticker {
                    i18n::t("Couldn't display the sticker · Open to retry").to_string()
                } else {
                    i18n::t("Couldn't display the photo · Open to retry").to_string()
                };
                bubble.child(
                    div()
                        .id(("message-image", index))
                        .w(image_width)
                        .h(image_height)
                        .max_w_full()
                        .overflow_hidden()
                        .rounded_md()
                        .when(!image.sticker, |container| {
                            container.bg(cx.theme().secondary)
                        })
                        .when(image_is_cached, |container| {
                            let fit = if image.sticker {
                                ObjectFit::Contain
                            } else {
                                ObjectFit::Cover
                            };
                            container.child(
                                img(PathBuf::from(image_path.clone()))
                                    .id(("message-image-element", index))
                                    .size_full()
                                    .object_fit(fit)
                                    .with_loading(move || {
                                        div()
                                            .size_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_sm()
                                            .text_color(loading_color)
                                            .child(decoding_label.clone())
                                            .into_any_element()
                                    })
                                    .with_fallback(move || {
                                        div()
                                            .size_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .px_3()
                                            .text_sm()
                                            .text_color(fallback_color)
                                            .child(decode_failure_label.clone())
                                            .into_any_element()
                                    }),
                            )
                        })
                        // Un sticker con sonido suena al tocarlo: el toque
                        // entero del sticker es el boton. El resto de las
                        // fotos y stickers abre el visor.
                        .when(image_is_cached && has_sound, |container| {
                            let chat = sound_chat_id.clone();
                            let message_id = sound_message_id.clone();
                            let path = sound_path.clone();
                            container.cursor_pointer().on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.tap_sticker_sound(
                                        &chat,
                                        &message_id,
                                        &path,
                                        sound_cached,
                                        window,
                                        cx,
                                    );
                                    cx.notify();
                                },
                            ))
                        })
                        .when(image_is_cached && !has_sound, |container| {
                            container.cursor_pointer().on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.open_chat_image(
                                        viewer_chat_id.clone(),
                                        viewer_message_id.clone(),
                                    );
                                    cx.notify();
                                },
                            ))
                        })
                        .when(!image_is_cached, |container| {
                            container.child(
                                div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .px_3()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(placeholder),
                            )
                        })
                        .when(retryable, |container| {
                            container.cursor_pointer().on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.retry_message_image(
                                        retry_chat_id.clone(),
                                        retry_message_id.clone(),
                                    );
                                    cx.notify();
                                },
                            ))
                        })
                        .when(has_sound, |container| {
                            let play_label: SharedString = if sound_active {
                                i18n::t("Stop the sound")
                            } else {
                                i18n::t("Play the sound")
                            }
                            .into();
                            let sound_chat = sound_chat_id.clone();
                            let sound_message = sound_message_id.clone();
                            let path = sound_path.clone();
                            let sound_scale = self.ui_scale;
                            container.child(
                                div()
                                    .id(("sticker-sound", index))
                                    .absolute()
                                    .right(px(5. * sound_scale))
                                    .bottom(px(5. * sound_scale))
                                    .size(px(26. * sound_scale))
                                    .rounded_full()
                                    .bg(rgba(0x000000a6))
                                    .hover(|style| style.bg(rgba(0x000000e6)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(play_label.clone()).build(window, cx)
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.tap_sticker_sound(
                                            &sound_chat,
                                            &sound_message,
                                            &path,
                                            sound_cached,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(
                                        Icon::new(if sound_active {
                                            WhatfastIcon::Pause
                                        } else if sound_wanted {
                                            WhatfastIcon::Download
                                        } else {
                                            WhatfastIcon::Volume
                                        })
                                        .with_size(px(15. * sound_scale))
                                        .text_color(rgb(0xffffff)),
                                    ),
                            )
                        }),
                )
            })
            .when_some(
                text_content.and_then(|text| text.link_preview),
                |bubble, preview| bubble.child(self.render_link_preview(index, preview, cx)),
            )
            // La tarjeta del adjunto y las de la
            // ubicacion y de los contactos van antes
            // del texto, como en el origen.
            .when_some(attachment_content.clone(), |bubble, attachment| {
                bubble.child(self.render_attachment_card(index, message, &attachment, cx))
            })
            .when_some(
                card_content.as_ref().and_then(|content| {
                    let view = cx.entity();
                    ubicaciones::render_content_card(content, index, self.ui_scale, &view, cx)
                }),
                |bubble, card| bubble.child(card),
            )
            .when_some(poll_content.clone(), |bubble, poll| {
                bubble.child(self.render_poll_card(index, message, &poll, cx))
            })
            .when_some(interactive_content.clone(), |bubble, interactive| {
                bubble.child(self.render_interactive_options(index, message, &interactive, cx))
            })
            // Las fotos de la respuesta de un bot van arriba del texto, como
            // la tarjeta del cliente oficial.
            .when_some(bot_content, |bubble, bot| {
                bubble.child(self.render_bot_pictures(index, &bot, text_width, cx))
            })
            .when(!text.is_empty(), |bubble| {
                let scale = self.ui_scale;
                let is_multiline = text.contains('\n') || text.chars().count() > 38;
                let time_and_status = h_flex()
                    .flex_none()
                    .items_center()
                    .gap(px(3. * scale))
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
                    });

                if is_multiline {
                    let rich_parts = if self.settings.rich_documents {
                        crate::document::parts(&text, None)
                    } else {
                        None
                    };
                    let body = if revoked {
                        div()
                            .italic()
                            .text_color(cx.theme().muted_foreground)
                            .child(text.clone())
                            .into_any_element()
                    } else if let Some(parts) = rich_parts {
                        let active_theme = self.active_theme();
                        let (in_fg, out_fg) = tokens::bubble_text_colors(&active_theme);
                        let text_hsla: gpui::Hsla = if message.from_me {
                            out_fg.into()
                        } else {
                            in_fg.into()
                        };
                        let doc_style = crate::document::DocumentStyle {
                            scale,
                            font_size: cx.theme().font_size * self.settings.message_font_scale,
                            text: text_hsla,
                            muted: cx.theme().muted_foreground,
                            border: cx.theme().border,
                            surface: cx.theme().secondary,
                            accent: cx.theme().accent,
                            dark: cx.theme().is_dark(),
                        };
                        crate::document::render_document(&body_message_id, &parts, &doc_style)
                            .into_any_element()
                    } else {
                        self.render_linkified_text(&body_message_id, &text, text_width)
                            .into_any_element()
                    };
                    bubble.child(
                        v_flex().gap_0p5().child(body).child(
                            h_flex()
                                .w_full()
                                .justify_end()
                                .items_center()
                                .gap_1()
                                .when(starred, |row| {
                                    row.child(
                                        Icon::new(IconName::StarFill)
                                            .with_size(px(11. * scale))
                                            .text_color(cx.theme().accent),
                                    )
                                })
                                .child(time_and_status),
                        ),
                    )
                } else {
                    bubble.child(
                        h_flex()
                            .items_end()
                            .gap_2()
                            .child(if revoked {
                                div()
                                    .italic()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(text.clone())
                                    .into_any_element()
                            } else if let Some(log) = call_log.as_ref() {
                                h_flex()
                                    .items_center()
                                    .gap(px(6. * self.ui_scale))
                                    .child(
                                        Icon::new(if log.video {
                                            WhatfastIcon::Video
                                        } else {
                                            WhatfastIcon::Phone
                                        })
                                        .with_size(px(15. * self.ui_scale))
                                        .text_color(
                                            if log.missed {
                                                cx.theme().danger
                                            } else {
                                                cx.theme().accent
                                            },
                                        ),
                                    )
                                    .child(
                                        div()
                                            .when(log.missed, |label| {
                                                label.text_color(cx.theme().danger)
                                            })
                                            .child(text.clone()),
                                    )
                                    .into_any_element()
                            } else {
                                self.render_linkified_text(&body_message_id, &text, text_width)
                                    .into_any_element()
                            })
                            .when(starred, |row| {
                                row.child(
                                    Icon::new(IconName::StarFill)
                                        .with_size(px(11. * scale))
                                        .text_color(cx.theme().accent),
                                )
                            })
                            .child(time_and_status),
                    )
                }
            })
            // Una foto o un sticker sin epigrafe no
            // tienen la linea del texto: la hora y la
            // tilde van solas, abajo a la derecha.
            .when(text.is_empty(), |bubble| {
                let scale = self.ui_scale;
                bubble.child(
                    h_flex()
                        .w_full()
                        .justify_end()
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
                )
            })
            .when(!reaction_chips.is_empty(), |bubble| {
                bubble.child(
                    h_flex()
                        .gap_1()
                        .children(reaction_chips.into_iter().enumerate().map(
                            |(chip_index, reaction)| {
                                let emoji = reaction.emoji.to_string();
                                // El clic saca la reaccion propia o suma
                                // la del que toca; la lista de quienes
                                // reaccionaron queda en el boton derecho.
                                let click_chat = reaction_chat_id.clone();
                                let click_message = reaction_message_id.clone();
                                let click_emoji = emoji.clone();
                                let aux_chat = reaction_chat_id.clone();
                                let aux_message = reaction_message_id.clone();
                                let aux_emoji = emoji.clone();
                                let mine = reaction.from_me;
                                let label = if reaction.count <= 1 {
                                    emoji.clone()
                                } else {
                                    format!("{emoji} {}", reaction.count)
                                };
                                crate::motion::pop(
                                    format!("reaction-pop-{index}-{chip_index}-{}", reaction.count),
                                    div()
                                        .id(format!("reaction-chip-{index}-{chip_index}"))
                                        .px_2()
                                        .py_0p5()
                                        .rounded_full()
                                        .border_1()
                                        .border_color(if reaction.from_me {
                                            cx.theme().accent
                                        } else {
                                            cx.theme().border
                                        })
                                        .bg(if reaction.from_me {
                                            own_reaction_background
                                        } else {
                                            cx.theme().secondary
                                        })
                                        .hover(move |style| style.bg(reaction_hover))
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
                                        }))
                                        .on_aux_click(cx.listener(move |this, _, _, cx| {
                                            this.open_reaction_details(
                                                aux_chat.clone(),
                                                aux_message.clone(),
                                                aux_emoji.clone(),
                                            );
                                            cx.notify();
                                        })),
                                    -18.0,
                                    crate::motion::QUICK_MS,
                                )
                            },
                        )),
                )
            });

        let hover_actions = h_flex()
            .flex_none()
            .items_center()
            .gap_1()
            // Una pildora flotante agrupa los tres botones: antes quedaban
            // sueltos sobre el mensaje y el "…" no alineaba con los iconos.
            .rounded_full()
            .bg(cx.theme().popover.opacity(0.95))
            .border_1()
            .border_color(cx.theme().border)
            .px_1()
            // Los tres botones de la referencia (responder,
            // reaccionar y el menu) solo aparecen cuando
            // el puntero esta sobre el mensaje.
            .opacity(0.)
            .group_hover(actions_group.clone(), |style| style.opacity(1.))
            .when(reply_count > 0, |footer| {
                let reply_id = first_reply_id.clone().unwrap_or_default();
                footer.child(
                    Button::new(("view-replies", index))
                        .ghost()
                        .small()
                        .label(if reply_count == 1 {
                            i18n::t("1 reply").to_string()
                        } else {
                            i18n::t_args("{count} replies", &[("count", &reply_count.to_string())])
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.scroll_to_message(&reply_id);
                            cx.notify();
                        })),
                )
            })
            .child(
                Button::new(("reply-message", index))
                    .ghost()
                    .small()
                    .icon(IconName::Undo)
                    .tooltip(i18n::t("Reply"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.start_reply(reply_action_message_id.clone());
                        cx.notify();
                    })),
            )
            .child(
                Button::new(("react-message", index))
                    .ghost()
                    .small()
                    .icon(IconName::Heart)
                    .tooltip(i18n::t("React"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_reaction_picker(chat_id.clone(), message_id.clone());
                        cx.notify();
                    })),
            )
            .child(
                // The menu of the message: reply, forward,
                // edit, delete and pin.
                Button::new(("more-message", index))
                    .ghost()
                    .small()
                    .icon(IconName::EllipsisVertical)
                    .tooltip(i18n::t("More"))
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        let position = event
                            .mouse_position()
                            .unwrap_or_else(|| window.mouse_position());
                        this.open_message_menu(more_action_message_id.clone(), position, cx);
                        cx.notify();
                    })),
            );

        v_flex()
            .w_full()
            .when(
                index > 0 && self.starts_cluster(index) && !self.starts_a_day(index),
                |col| col.pt(px(CLUSTER_SEPARATOR_GAP * self.ui_scale)),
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
                let bubble_wrapper = h_flex()
                    .relative()
                    .items_center()
                    .child(bubble_element)
                    .when(!selecting, |wrapper| {
                        wrapper.child(
                            div()
                                .absolute()
                                .top_1()
                                .when(message.from_me, |a| a.right_full().mr_2())
                                .when(!message.from_me, |a| a.left_full().ml_2())
                                .child(hover_actions),
                        )
                    });
                let row = h_flex()
                    .w_full()
                    .items_center()
                    .group(actions_group)
                    .when(message.from_me, |r| r.justify_end())
                    .when(!message.from_me, |r| r.justify_start())
                    .when(checked, |r| {
                        r.rounded_md().bg(cx.theme().accent.opacity(0.12))
                    });
                // La casilla de la seleccion va antes de la burbuja: el
                // mensaje se marca y se desmarca con el mismo clic.
                let row = row.when(selecting, |r| {
                    r.child(
                        div()
                            .flex_none()
                            .mr_2()
                            .size(px(22. * self.ui_scale))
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
                                        .with_size(px(13. * self.ui_scale))
                                        .text_color(cx.theme().accent_foreground),
                                )
                            }),
                    )
                });
                row.child(bubble_wrapper)
                    // La capa de la seleccion va arriba de todo: el clic
                    // marca el mensaje en vez de abrir una foto o un enlace.
                    .when(selecting, |r| {
                        r.child(
                            div()
                                .id(("message-selection", index))
                                .absolute()
                                .inset_0()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_message_selection(selection_message_id.clone(), cx);
                                    cx.notify();
                                })),
                        )
                    })
            })
    }

    /// La fila de fotos de la respuesta de un bot: la vista previa que bajo
    /// el sidecar, o el hueco mientras llega.
    fn render_bot_pictures(
        &self,
        index: usize,
        bot: &proto::BotContent,
        width: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let side = crate::render::bot_pictures_side(bot.pictures.len(), width, self.ui_scale);
        let gap = px(4. * self.ui_scale);
        let mut row = h_flex().flex_none().items_start().gap(gap);
        for (position, picture) in bot.pictures.iter().take(3).enumerate() {
            let cached = self
                .bot_pictures
                .get(&picture.url)
                .filter(|path| !path.is_empty())
                .cloned();
            let tile = div()
                .id(("bot-picture", index * 8 + position))
                .w(side)
                .h(side)
                .flex_none()
                .overflow_hidden()
                .rounded_md()
                .bg(cx.theme().secondary);
            row = row.child(match cached {
                Some(path) => tile
                    .child(
                        img(PathBuf::from(path))
                            .id(("bot-picture-element", index * 8 + position))
                            .size_full()
                            .object_fit(ObjectFit::Cover),
                    )
                    .into_any_element(),
                None => {
                    // El enlace firmado que el servidor ya no entrega deja de
                    // parecer una descarga en curso: la foto no vuelve.
                    let gone = self.bot_picture_failures.contains(&picture.url);
                    tile.flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(if gone {
                                WhatfastIcon::Image
                            } else {
                                WhatfastIcon::Download
                            })
                            .with_size(px(18. * self.ui_scale))
                            .text_color(cx.theme().muted_foreground),
                        )
                        .when(gone, |tile| {
                            tile.tooltip({
                                let label: gpui::SharedString =
                                    i18n::t("That photo is no longer available").into();
                                move |window, cx| Tooltip::new(label.clone()).build(window, cx)
                            })
                        })
                        .into_any_element()
                }
            });
        }
        row
    }

    pub(crate) fn render_linkified_text(
        &self,
        message_id: &str,
        text: &str,
        text_width: gpui::Pixels,
    ) -> TextView {
        // La vista de texto de gpui-component (HTML simple) es la que sabe
        // seleccionar y copiar: el texto de la burbuja deja de ser una fila de
        // divs por palabra y pasa a ser un solo bloque seleccionable. Los
        // enlaces se siguen abriendo con el clic y el resto se escapa.
        //
        // El ancho se topa aca y no solo en la burbuja: la vista se mide con
        // el ancho que le ofrece la burbuja, y una burbuja que se encoge al
        // contenido le ofrece el ancho infinito. Sin el tope, un mensaje
        // largo se pintaba en una sola linea y se salia de la ventana.
        let participants = self
            .store
            .selected_chat_id
            .as_ref()
            .and_then(|id| self.mention_directories.get(id))
            .map(|v| v.as_slice());
        let mut text_style = TextViewStyle::default().paragraph_gap(gpui::rems(0.));
        text_style.code_block = gpui::StyleRefinement::default()
            .p_0()
            .bg(gpui::transparent_black())
            .rounded_none();
        TextView::html(
            ElementId::Name(format!("message-text-{message_id}").into()),
            message_html_with_mentions(text, participants, &self.store.chats),
        )
        .selectable(true)
        .max_w(text_width)
        .style(text_style)
    }

    pub(crate) fn render_link_preview(
        &self,
        index: usize,
        preview: proto::LinkPreview,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let target = is_safe_web_url(&preview.url).then(|| preview.url.clone());
        let host = link_preview_host(&preview.url).to_string();
        let title = if preview.title.trim().is_empty() {
            host.clone()
        } else {
            preview.title.clone()
        };
        let thumbnail = (!preview.jpeg_thumbnail.is_empty()).then(|| {
            Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Jpeg,
                preview.jpeg_thumbnail,
            ))
        });
        // La tarjeta vive dentro de la burbuja: toma el color de su burbuja y
        // el color de su texto, no los del tema de la ventana. El tema de
        // `gpui_component` puede estar en claro mientras la burbuja es oscura,
        // y la tarjeta quedaba blanca con el titulo blanco encima.
        let from_me = self
            .store
            .messages
            .get(index)
            .is_some_and(|message| message.from_me);
        let theme = self.active_theme();
        let (incoming, outgoing) = tokens::bubble_colors(&theme);
        let (incoming_text, outgoing_text) = tokens::bubble_text_colors(&theme);
        let bubble: gpui::Hsla = if from_me {
            outgoing.into()
        } else {
            incoming.into()
        };
        let text: gpui::Hsla = if from_me {
            outgoing_text.into()
        } else {
            incoming_text.into()
        };
        // El fondo de la tarjeta es la burbuja un poco mas oscura: el borde
        // de la imagen no se pierde y el titulo sigue teniendo contraste.
        let card_bg = bubble.blend(gpui::black().opacity(0.18));
        let soft = text.opacity(0.78);
        let faint = text.opacity(0.58);
        v_flex()
            .id(("link-preview", index))
            .w(px(320.))
            .max_w_full()
            .overflow_hidden()
            .rounded_md()
            .border_l_2()
            .border_color(cx.theme().accent)
            .bg(card_bg)
            .when_some(thumbnail, |card, thumbnail| {
                card.child(
                    div()
                        .w_full()
                        .h(px(150.))
                        .max_h(px(150.))
                        .rounded_md()
                        .overflow_hidden()
                        .border_1()
                        .border_color(text.opacity(0.12))
                        .child(img(thumbnail).size_full().object_fit(ObjectFit::Cover)),
                )
            })
            .child(
                v_flex()
                    .px_3()
                    .py_2()
                    .gap_1()
                    .child(
                        div()
                            .line_clamp(2)
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text)
                            .child(title),
                    )
                    .when(!preview.description.trim().is_empty(), |details| {
                        details.child(
                            div()
                                .line_clamp(2)
                                .text_xs()
                                .text_color(soft)
                                .child(preview.description),
                        )
                    })
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                Icon::new(IconName::ExternalLink)
                                    .with_size(px(11. * self.ui_scale))
                                    .text_color(faint),
                            )
                            .child(div().truncate().text_xs().text_color(faint).child(host)),
                    ),
            )
            .when_some(target, |card, target| {
                card.cursor_pointer()
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&target)))
            })
    }

    /// The name of the author of a quoted message.
    ///
    /// The backend does not send the name of the sender in every row, so the
    /// quote used to fall to "Unknown contact" even in a direct chat. The
    /// name walks the same fallbacks as the header of a group: the sender
    /// name, the phone, the participant of the group, the chat of the sender
    /// and, for a direct chat, the title of the conversation itself. The
    /// identifier only appears when there is nothing else.
    pub(crate) fn quoted_author_name(&self, target: &proto::Message) -> String {
        if target.from_me {
            return i18n::t("You").to_string();
        }
        if !target.sender_name.trim().is_empty() {
            return target.sender_name.trim().to_string();
        }
        if !target.sender_phone_number.trim().is_empty() {
            return whatfast_core::phone::format(target.sender_phone_number.trim());
        }
        if let Some(participant) =
            self.mention_directories
                .get(&target.chat_id)
                .and_then(|members| {
                    members.iter().find(|member| {
                        member.participant_id == target.sender_id
                            || (!member.phone_number.is_empty()
                                && target.sender_id.starts_with(&member.phone_number))
                            || (!member.participant_id.is_empty()
                                && target.sender_id.split('@').next()
                                    == member.participant_id.split('@').next())
                    })
                })
        {
            return crate::text::mention_display_name(participant);
        }
        if let Some(chat) = self.store.chats.iter().find(|chat| {
            let chat_id = chat.id.split('@').next().unwrap_or("");
            let sender_id = target.sender_id.split('@').next().unwrap_or("");
            !chat_id.is_empty() && chat_id == sender_id
        }) {
            return chat.title.clone();
        }
        // A direct chat names its author with its own title: the row of the
        // message does not need to repeat the name of the contact.
        if let Some(chat) = self.store.chat(&target.chat_id)
            && chat.kind() == proto::ChatKind::Direct
            && !chat.title.trim().is_empty()
        {
            return chat.title.trim().to_string();
        }
        if !target.sender_id.trim().is_empty() {
            return target.sender_id.split('@').next().unwrap_or("").to_string();
        }
        i18n::t("Unknown contact").to_string()
    }

    /// El aviso de WhatsApp para un mensaje de visualizacion unica: el
    /// telefono retiene el contenido y el dispositivo vinculado solo puede
    /// avisar que llego.
    pub(crate) fn render_poll_card(
        &self,
        index: usize,
        message: &proto::Message,
        poll: &proto::PollContent,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let scale = self.ui_scale;
        let single_choice = poll.selectable_options_count <= 1;
        let poll_message_id = message.id.clone();
        let total_voters = poll.total_voters.max(1);
        let accent = cx.theme().accent;
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;

        v_flex()
            .id(("poll-card", index))
            .w(px(320. * scale))
            .max_w_full()
            .gap_2()
            .px_1()
            .py_1()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .child(poll.question.clone()),
                    )
                    .child(div().text_xs().text_color(muted).child(if single_choice {
                        i18n::t("Select one option").to_string()
                    } else {
                        i18n::t("Select one or more options").to_string()
                    })),
            )
            .child(
                v_flex()
                    .gap_1()
                    .children(poll.options.iter().enumerate().map(|(opt_idx, opt)| {
                        let is_selected = opt.selected_by_me;
                        let opt_name = opt.name.clone();
                        let vote_count = opt.vote_count;
                        let ratio = (vote_count as f32 / total_voters as f32).clamp(0.0, 1.0);
                        let poll_id = poll_message_id.clone();
                        let all_options = poll.options.clone();

                        h_flex()
                            .id(format!("poll-option-{index}-{opt_idx}"))
                            .w_full()
                            .items_center()
                            .gap_2()
                            .p_2()
                            .rounded_md()
                            .border_1()
                            .border_color(if is_selected { accent } else { border })
                            .bg(if is_selected {
                                cx.theme().selection
                            } else {
                                cx.theme().secondary
                            })
                            .relative()
                            .overflow_hidden()
                            .cursor_pointer()
                            .child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .top_0()
                                    .bottom_0()
                                    .w(gpui::relative(ratio))
                                    .bg(accent.opacity(0.18)),
                            )
                            .child(
                                div()
                                    .size(px(18. * scale))
                                    .rounded(if single_choice {
                                        px(9. * scale)
                                    } else {
                                        px(4. * scale)
                                    })
                                    .border_1()
                                    .border_color(if is_selected { accent } else { muted })
                                    .bg(if is_selected {
                                        accent
                                    } else {
                                        gpui::transparent_black()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(is_selected, |box_| {
                                        box_.child(
                                            Icon::new(IconName::Check)
                                                .with_size(px(12. * scale))
                                                .text_color(cx.theme().accent_foreground),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .font_weight(if is_selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .child(opt_name.clone()),
                            )
                            .when(vote_count > 0, |row| {
                                row.child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(vote_count.to_string()),
                                )
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let mut desired: Vec<String> = all_options
                                    .iter()
                                    .filter(|o| {
                                        o.selected_by_me && (!single_choice || o.name != opt_name)
                                    })
                                    .map(|o| o.name.clone())
                                    .collect();
                                if !is_selected {
                                    desired.push(opt_name.clone());
                                }
                                this.vote_poll(poll_id.clone(), desired);
                                cx.notify();
                            }))
                    })),
            )
    }

    /// Draws the buttons or the rows of a message of a business bot.
    ///
    /// port: WhatsApp draws them under the text, one per line, with the title
    /// of the group above the rows of a list. Pressing one answers the message
    /// with the option it carries.
    pub(crate) fn render_interactive_options(
        &self,
        index: usize,
        message: &proto::Message,
        interactive: &proto::InteractiveContent,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let accent = cx.theme().accent;
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let card_bg = cx.theme().secondary;
        let hover = cx.theme().selection;
        let message_id = message.id.clone();
        let button_text = interactive.button_text.clone();
        // La misma forma de las opciones de una encuesta: una fila por opcion,
        // con el borde suave y el fondo de tarjeta. La etiqueta va en el color
        // del acento, que es el que WhatsApp usa para lo que se puede tocar.
        let mut card = v_flex().w_full().gap_1();
        let mut last_section = String::new();
        for (option_index, option) in interactive.options.iter().enumerate() {
            if !option.section.is_empty() && option.section != last_section {
                last_section = option.section.clone();
                card = card.child(
                    div()
                        .px_1()
                        .pt_1()
                        .text_xs()
                        .text_color(muted)
                        .child(option.section.clone()),
                );
            }
            let chosen = option.clone();
            let message_for_click = message_id.clone();
            let button_for_click = button_text.clone();
            card = card.child(
                v_flex()
                    .id(format!("interactive-option-{index}-{option_index}"))
                    .w_full()
                    .gap_1()
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(border)
                    .bg(card_bg)
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(accent)
                            .child(option.label.clone()),
                    )
                    .when(!option.description.is_empty(), |row| {
                        row.child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(option.description.clone()),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.answer_interactive_option(
                            &message_for_click,
                            &chosen,
                            &button_for_click,
                        );
                        cx.notify();
                    })),
            );
        }
        card
    }

    pub(crate) fn render_view_once(&self, index: usize, cx: &mut Context<Self>) -> gpui::Div {
        let scale = self.ui_scale;
        let muted = cx.theme().muted_foreground;
        let accent = cx.theme().accent;
        let accent_hover = cx.theme().accent.opacity(0.75);
        let notice = if self.store.messages[index].from_me {
            i18n::t(
                "You sent a view once message. For added privacy, it can only be opened on your phone.",
            )
        } else {
            i18n::t(
                "You received a view once message. For added privacy, you can only open it on your phone.",
            )
        };
        h_flex()
            .w(px(VIEW_ONCE_WIDTH * scale))
            .max_w_full()
            .items_start()
            .gap_2()
            .child(
                div()
                    .flex_none()
                    .size(px(VIEW_ONCE_BADGE * scale))
                    .rounded_full()
                    .border_1()
                    .border_dashed()
                    .border_color(muted)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(muted)
                    .child("1"),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .italic()
                            .text_color(cx.theme().foreground)
                            .child(notice.to_string()),
                    )
                    .child(
                        div()
                            .id(("view-once-link", index))
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(accent)
                            .cursor_pointer()
                            .hover(move |style| style.text_color(accent_hover))
                            .child(i18n::t("More information").to_string())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.view_once_info_open = true;
                                cx.notify();
                            })),
                    ),
            )
    }

    /// Whether the message is the first one of its day.
    pub(crate) fn starts_a_day(&self, index: usize) -> bool {
        starts_a_day(&self.store.messages, index)
    }

    /// The label of the pill that separates two days of the conversation.
    pub(crate) fn day_separator_label(&self, index: usize) -> Option<String> {
        if !self.starts_a_day(index) {
            return None;
        }
        let timestamp = self.store.messages.get(index)?.timestamp_ms;
        Some(message_day_label(timestamp, now_ms()))
    }

    /// Whether the message begins a new cluster from a sender.
    /// In WhatsApp Desktop, consecutive messages from the same sender within 1 minute
    /// have tight 2px spacing and no repeated bubble tail.
    pub(crate) fn starts_cluster(&self, index: usize) -> bool {
        starts_cluster(&self.store.messages, index)
    }
}
