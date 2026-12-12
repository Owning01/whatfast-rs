//! Las pantallas y dialogos que tapan la ventana: emparejamiento, bloqueo y confirmaciones.

use super::*;

impl Whatfast {
    pub(crate) fn render_pairing(&self, cx: &mut Context<Self>) -> gpui::Div {
        let qr = self
            .store
            .qr_code
            .as_deref()
            .and_then(|code| QrCode::new(code.as_bytes()).ok());
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_4()
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::BOLD)
                    .child(i18n::t("Link Whatfast")),
            )
            .child(i18n::t("WhatsApp → Linked devices → Link a device"))
            .child(match qr {
                Some(qr) => qr_canvas(qr),
                None => div()
                    .size(px(240.))
                    .rounded_lg()
                    .bg(if cx.theme().is_dark() {
                        cx.theme().secondary
                    } else {
                        rgb(PANEL).into()
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(i18n::t("Waiting for QR…")),
            })
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(i18n::t("The code refreshes automatically.")),
            )
            .child(
                Button::new("retry-pairing")
                    .label(i18n::t("Refresh pairing code"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.begin_pairing();
                        cx.notify();
                    })),
            )
    }

    pub(crate) fn render_center(
        &self,
        title: impl Into<SharedString>,
        detail: impl Into<SharedString>,
    ) -> gpui::Div {
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .child(title.into()),
            )
            .child(div().text_sm().child(detail.into()))
    }

    pub(crate) fn render_center_with_recovery(
        &self,
        title: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        fatal: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let icon = if fatal {
            WhatfastIcon::Warning
        } else {
            WhatfastIcon::Chat
        };
        let label = if self.backend_restarting {
            i18n::t("Restarting backend\u{2026}")
        } else {
            i18n::t("Kill all & restart")
        };
        let button = Button::new("hard-restart-backend")
            .label(label)
            .disabled(self.backend_restarting)
            .on_click(cx.listener(|this, _, window, cx| {
                this.hard_restart_backend(window, cx);
            }));
        let button = if fatal {
            button.primary()
        } else {
            button.outline()
        };
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .px_6()
            .child(
                div()
                    .size(px(56. * self.ui_scale))
                    .rounded_full()
                    .bg(if fatal {
                        cx.theme().danger.opacity(0.14)
                    } else {
                        cx.theme().accent.opacity(0.14)
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(icon)
                            .with_size(px(26. * self.ui_scale))
                            .text_color(if fatal {
                                cx.theme().danger
                            } else {
                                cx.theme().accent
                            }),
                    ),
            )
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .text_center()
                    .child(title.into()),
            )
            .child(
                div()
                    .max_w(px(420. * self.ui_scale))
                    .text_sm()
                    .text_center()
                    .text_color(cx.theme().muted_foreground)
                    .child(detail.into()),
            )
            .when(!fatal, |box_div| {
                box_div.child(
                    div()
                        .pt_2()
                        .text_xs()
                        .text_center()
                        .text_color(cx.theme().muted_foreground)
                        .child(i18n::t(
                            "Taking too long? Reset the local backend to reconnect.",
                        )),
                )
            })
            .child(div().pt_1().child(button))
    }

    /// La confirmacion de "Cerrar sesion", cuando sale del menu de la columna
    /// de los chats: la sesion del dispositivo se desvincula y los mensajes
    /// que ya estan en disco no se tocan.
    /// El cuadro que pide confirmacion antes de eliminar un mensaje.
    pub(crate) fn render_confirm_delete_message(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(target) = self.confirm_delete_message.clone() else {
            return div().into_any_element();
        };
        let scale = self.ui_scale;
        let panel = cx.theme().popover;
        let muted = cx.theme().muted_foreground;
        let count = target.message_ids.len();
        let multiple = count > 1;
        let delete_for_everyone = target.delete_for_everyone;
        // El borrado para todos solo se ofrece cuando todos los mensajes
        // marcados son del usuario y siguen en la conversacion.
        let offer_for_everyone = !delete_for_everyone
            && multiple
            && target.message_ids.iter().all(|message_id| {
                self.store
                    .message(message_id)
                    .is_some_and(|message| message.from_me && !message.revoked)
            });

        let title: String = if delete_for_everyone {
            i18n::t("Delete message for everyone?").to_string()
        } else if multiple {
            i18n::t_args("Delete {count} messages?", &[("count", &count.to_string())])
        } else {
            i18n::t("Delete message?").to_string()
        };

        let description: String = if delete_for_everyone {
            i18n::t("Are you sure you want to delete this message for everyone in this chat?")
                .to_string()
        } else if offer_for_everyone {
            i18n::t(
                "You can delete these messages from this device only, or for everyone in this chat.",
            )
            .to_string()
        } else if multiple {
            i18n::t(
                "Are you sure you want to delete these messages? They will only be removed from this device.",
            )
            .to_string()
        } else {
            i18n::t("Are you sure you want to delete this message? It will only be removed from this device.")
                .to_string()
        };

        let confirm_label: String = if delete_for_everyone || offer_for_everyone {
            i18n::t("Delete for everyone").to_string()
        } else {
            i18n::t("Delete for me").to_string()
        };

        crate::motion::enter(
            "delete-message-confirm-in",
            div()
                .id("delete-message-confirm-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x000000a6))
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm_delete_message = None;
                    cx.stop_propagation();
                    cx.notify();
                }))
                .child(
                    v_flex()
                        .id("delete-message-confirm-card")
                        .w(px(380. * scale))
                        .max_w(relative(0.92))
                        .rounded_lg()
                        .bg(panel)
                        .p(px(22. * scale))
                        .gap_3()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .child(div().text_sm().text_color(muted).child(description))
                        .child(
                            h_flex()
                                .justify_end()
                                .flex_wrap()
                                .gap_2()
                                .child(
                                    Button::new("delete-message-cancel")
                                        .label(i18n::t("Cancel"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.confirm_delete_message = None;
                                            cx.notify();
                                        })),
                                )
                                // Una seleccion multiple ofrece las dos formas de
                                // borrar: solo en este dispositivo o para todos,
                                // cuando los mensajes son del usuario.
                                .when(offer_for_everyone, |row| {
                                    let message_ids = target.message_ids.clone();
                                    row.child(
                                        Button::new("delete-message-confirm-me")
                                            .label(i18n::t("Delete for me"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.confirm_delete_message = None;
                                                this.delete_messages(message_ids.clone(), false);
                                                this.image_viewer = None;
                                                cx.notify();
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("delete-message-confirm-button")
                                        .danger()
                                        .label(confirm_label)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let message_ids = target.message_ids.clone();
                                            let for_everyone =
                                                target.delete_for_everyone || offer_for_everyone;
                                            this.confirm_delete_message = None;
                                            this.delete_messages(message_ids, for_everyone);
                                            this.image_viewer = None;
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

    pub(crate) fn render_confirm_chat_action(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(target) = self.confirm_chat_action.clone() else {
            return div().into_any_element();
        };
        let scale = self.ui_scale;
        let panel = cx.theme().popover;
        let muted = cx.theme().muted_foreground;
        let (title, description, confirm_label) = if target.delete {
            (
                i18n::t("Delete this chat?"),
                i18n::t_args(
                    "This will permanently remove {chat} and its messages from your chat list.",
                    &[("chat", &target.title)],
                ),
                i18n::t("Delete chat"),
            )
        } else {
            (
                i18n::t("Clear this chat?"),
                i18n::t_args(
                    "All messages in {chat} will be removed. The chat will stay in your list.",
                    &[("chat", &target.title)],
                ),
                i18n::t("Clear chat"),
            )
        };
        crate::motion::enter(
            "chat-action-confirm-in",
            div()
                .id("chat-action-confirm-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x000000a6))
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm_chat_action = None;
                    cx.stop_propagation();
                    cx.notify();
                }))
                .child(
                    v_flex()
                        .id("chat-action-confirm-card")
                        .w(px(380. * scale))
                        .max_w(relative(0.92))
                        .rounded_lg()
                        .bg(panel)
                        .p(px(22. * scale))
                        .gap_3()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .child(div().text_sm().text_color(muted).child(description))
                        .child(
                            h_flex()
                                .justify_end()
                                .flex_wrap()
                                .gap_2()
                                .child(
                                    Button::new("chat-action-cancel")
                                        .label(i18n::t("Cancel"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.confirm_chat_action = None;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("chat-action-confirm-button")
                                        .danger()
                                        .label(confirm_label)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.confirm_chat_action_execute(cx);
                                        })),
                                ),
                        ),
                ),
            0.0,
            crate::motion::DIALOG_MS,
        )
        .into_any_element()
    }

    pub(crate) fn render_logout_confirm(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let scale = self.ui_scale;
        let muted = cx.theme().muted_foreground;
        let panel = cx.theme().popover;
        crate::motion::enter(
            "logout-confirm-in",
            div()
            .id("logout-confirm-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x000000a6))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| {
                this.confirm_logout_open = false;
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                v_flex()
                    .id("logout-confirm")
                    .w(px(380. * scale))
                    .max_w(relative(0.92))
                    .rounded_lg()
                    .bg(panel)
                    .p(px(22. * scale))
                    .gap_3()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(i18n::t("Log out of WhatsApp?")),
                    )
                    .child(div().text_sm().text_color(muted).child(i18n::t(
                        "The messages of this device stay here. To use Whatfast again you have to link the device with the QR code.",
                    )))
                    .child(
                        h_flex().justify_end().gap_2().child(
                            Button::new("logout-cancel")
                                .label(i18n::t("Cancel"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_logout_open = false;
                                    cx.notify();
                                })),
                        ).child(
                            Button::new("logout-confirm-button")
                                .primary()
                                .label(i18n::t("Log out"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_logout_open = false;
                                    this.request_logout();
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

    /// La pantalla que cubre la ventana mientras el PIN no se escribe: el
    /// fondo opaco no deja ver ni un mensaje detras.
    pub(crate) fn render_app_lock(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let scale = self.ui_scale;
        let muted = cx.theme().muted_foreground;
        let error = self.lock_error.clone();
        div()
            .id("app-lock")
            .absolute()
            .inset_0()
            .bg(cx.theme().background)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_4()
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_aux_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .size(px(64. * scale))
                    .rounded_full()
                    .bg(cx.theme().muted)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(WhatfastIcon::Shield)
                            .with_size(px(30. * scale))
                            .text_color(cx.theme().foreground),
                    ),
            )
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(i18n::t("App lock")),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(i18n::t("Enter your PIN to open WhatsApp")),
            )
            .child(h_flex().h(px(40. * scale)).gap_3().items_center().children(
                (0..crate::app_lock::MIN_PIN_LENGTH.max(self.pin_buffer.len())).map(|index| {
                    let filled = index < self.pin_buffer.len();
                    crate::motion::pop(
                        format!("pin-dot-{index}-{filled}"),
                        div()
                            .size(px(12. * scale))
                            .rounded_full()
                            .border_1()
                            .border_color(muted)
                            .when(filled, |dot| dot.bg(cx.theme().foreground)),
                        -9.0,
                        crate::motion::QUICK_MS,
                    )
                }),
            ))
            .when_some(error, |column, error| {
                column.child(div().text_sm().text_color(cx.theme().danger).child(error))
            })
            .child(
                Button::new("app-lock-unlock")
                    .primary()
                    .label(i18n::t("Unlock"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.try_unlock(cx);
                    })),
            )
            .child(div().text_xs().text_color(muted).child(i18n::t(
                "The PIN is local to this device. It is not the PIN of your WhatsApp account.",
            )))
            .into_any_element()
    }

    /// El dialogo que activa el PIN o lo quita, segun el perfil tenga uno.
    pub(crate) fn render_pin_dialog(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(dialog) = self.pin_dialog.as_ref() else {
            return div().into_any_element();
        };
        let scale = self.ui_scale;
        let muted = cx.theme().muted_foreground;
        let panel = cx.theme().popover;
        let enabling = dialog.mode == PinDialogMode::Enable;
        let error = dialog.error.clone();
        crate::motion::enter(
            "pin-dialog-in",
            div()
                .id("pin-dialog-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x000000a6))
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_pin_dialog(cx);
                }))
                .child(
                    v_flex()
                        .id("pin-dialog")
                        .w(px(380. * scale))
                        .max_w(relative(0.92))
                        .rounded_lg()
                        .bg(panel)
                        .p(px(22. * scale))
                        .gap_3()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(
                            if enabling {
                                i18n::t("Turn on the app lock")
                            } else {
                                i18n::t("Turn off the app lock")
                            },
                        ))
                        .child(div().text_sm().text_color(muted).child(if enabling {
                            i18n::t("Ask for a PIN of 4 to 8 digits when the app starts.")
                        } else {
                            i18n::t("Write the PIN you already have to remove the lock.")
                        }))
                        .child(Input::new(&dialog.pin).w_full())
                        .when(enabling, |column| {
                            column.child(Input::new(&dialog.repeat).w_full())
                        })
                        .when_some(error, |column, error| {
                            column.child(div().text_sm().text_color(cx.theme().danger).child(error))
                        })
                        .child(
                            h_flex()
                                .justify_end()
                                .gap_2()
                                .child(
                                    Button::new("pin-dialog-cancel")
                                        .label(i18n::t("Cancel"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.close_pin_dialog(cx);
                                        })),
                                )
                                .child(
                                    Button::new("pin-dialog-submit")
                                        .primary()
                                        .label(if enabling {
                                            i18n::t("Turn on")
                                        } else {
                                            i18n::t("Turn off")
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.submit_pin_dialog(cx);
                                        })),
                                ),
                        ),
                ),
            0.0,
            crate::motion::DIALOG_MS,
        )
        .into_any_element()
    }

    /// El dialogo que crea un grupo: el nombre y la lista de contactos con
    /// los que se marca quien entra.
    pub(crate) fn render_create_group(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(state) = self.create_group.as_ref() else {
            return div().into_any_element();
        };
        let scale = self.ui_scale;
        let muted = cx.theme().muted_foreground;
        let panel = cx.theme().popover;
        let accent = cx.theme().accent;
        let background = cx.theme().background;
        let hover = cx.theme().muted;
        let name = state.name.read(cx).value().trim().to_string();
        let filter_query = state.filter.read(cx).value().trim().to_lowercase();
        let pending = state.pending;
        let selected_count = state.selected.len();
        let can_create = !pending
            && !name.is_empty()
            && selected_count > 0
            && self.store.connection == proto::ConnectionState::Connected;
        // Los contactos de la lista: los chats directos con su jid de
        // transporte, que es el que entiende el backend.
        let mut candidates: Vec<(String, String, String, bool)> = Vec::new();
        for chat in &self.store.chats {
            if chat.kind() != proto::ChatKind::Direct || chat.transport_jid.is_empty() {
                continue;
            }
            let jid = chat.transport_jid.clone();
            // Solo contactos con nombre o telefono legible: los jids de
            // grupo/canal sin titulo no sirven para crear un grupo.
            if chat.title.trim().is_empty() {
                continue;
            }
            if !filter_query.is_empty()
                && !chat.title.to_lowercase().contains(&filter_query)
                && !jid.contains(&filter_query)
            {
                continue;
            }
            candidates.push((
                jid.clone(),
                chat.title.clone(),
                chat.avatar_path.clone(),
                state.selected.contains(&jid),
            ));
            if candidates.len() >= 200 {
                break;
            }
        }
        let has_candidates = !candidates.is_empty();
        crate::motion::enter(
            "create-group-in",
            div()
                .id("create-group-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x000000a6))
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_create_group(cx);
                    cx.stop_propagation();
                }))
                .child(
                    v_flex()
                        .id("create-group-dialog")
                        .w(px(440. * scale))
                        .max_w(relative(0.92))
                        .max_h(px(560. * scale))
                        .rounded_lg()
                        .bg(panel)
                        .p(px(20. * scale))
                        .gap_3()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(i18n::t("New group")),
                        )
                        .child(
                            Input::new(&state.name)
                                .w_full()
                                .h(px(40. * scale))
                                .disabled(pending),
                        )
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(i18n::t("Participants")),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(format!("{selected_count}")),
                                ),
                        )
                        .child(
                            Input::new(&state.filter)
                                .w_full()
                                .h(px(36. * scale))
                                .disabled(pending),
                        )
                        .child(
                            v_flex()
                                .relative()
                                .w_full()
                                .max_h(px(300. * scale))
                                .child(
                                    v_flex()
                                        .id("create-group-contacts")
                                        .flex_1()
                                        .min_h_0()
                                        .max_h(px(300. * scale))
                                        .track_scroll(&self.create_group_scroll)
                                        .overflow_y_scroll()
                                        .pb(px(8. * scale))
                                        .gap(px(2. * scale))
                                        .when(!has_candidates, |list| {
                                            list.child(
                                                div().py_4().text_sm().text_color(muted).child(
                                                    i18n::t("There is no direct chat to add yet"),
                                                ),
                                            )
                                        })
                                        .children(candidates.into_iter().map(
                                            |(jid, title, avatar, selected)| {
                                                let click_jid = jid.clone();
                                                h_flex()
                                                    .id(format!("group-contact-{jid}"))
                                                    .w_full()
                                                    .h(px(44. * scale))
                                                    .px(px(6. * scale))
                                                    .gap_3()
                                                    .items_center()
                                                    .rounded_md()
                                                    .cursor_pointer()
                                                    .hover(move |style| style.bg(hover))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.toggle_group_participant(
                                                            click_jid.clone(),
                                                            cx,
                                                        );
                                                    }))
                                                    .child(avatar_element(
                                                        &title,
                                                        &avatar,
                                                        px(30. * scale),
                                                        cx,
                                                    ))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .truncate()
                                                            .text_sm()
                                                            .child(title),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .size(px(20. * scale))
                                                            .rounded_full()
                                                            .border_1()
                                                            .border_color(if selected {
                                                                accent
                                                            } else {
                                                                muted
                                                            })
                                                            .bg(if selected {
                                                                accent
                                                            } else {
                                                                background
                                                            })
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .when(selected, |dot| {
                                                                dot.child(
                                                                    Icon::new(IconName::Check)
                                                                        .with_size(px(12. * scale))
                                                                        .text_color(gpui::white()),
                                                                )
                                                            }),
                                                    )
                                            },
                                        )),
                                )
                                .child(crate::scrollbar::overlay(
                                    "create-group-scrollbar",
                                    &self.create_group_scroll,
                                )),
                        )
                        .child(
                            h_flex()
                                .flex_none()
                                .justify_end()
                                .gap_2()
                                .child(
                                    Button::new("create-group-cancel")
                                        .label(i18n::t("Cancel"))
                                        .disabled(pending)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.close_create_group(cx);
                                        })),
                                )
                                .child(
                                    Button::new("create-group-submit")
                                        .primary()
                                        .label(if pending {
                                            i18n::t("Creating the group…")
                                        } else {
                                            i18n::t("Create group")
                                        })
                                        .disabled(!can_create)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.submit_create_group(cx);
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
