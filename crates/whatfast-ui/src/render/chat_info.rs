//! El panel de informacion del chat y sus menus de participantes.

use super::*;

impl Whatfast {
    /// The panel with the information of the contact or of the group.
    ///
    /// The style is the one of WhatsApp Desktop: the photo big and centered
    /// at the top, the name under it and then the rows of the information,
    /// each one with the title in bold and the value in the muted color.
    pub(crate) fn render_chat_info(&mut self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let Some(state) = self.chat_info.as_ref() else {
            return div().id("chat-info-backdrop");
        };
        let chat_id = state.chat_id.clone();
        let loading = state.loading;
        let error = state.error.clone();
        let info = state.info.clone();
        let chat = self.store.chat(&chat_id).cloned();
        let is_group = chat
            .as_ref()
            .is_some_and(|chat| chat.kind() == proto::ChatKind::Group);
        let title = chat
            .as_ref()
            .map(|chat| chat.title.clone())
            .unwrap_or_else(|| i18n::t("Conversation").into());
        let avatar_path = chat
            .as_ref()
            .map(|chat| chat.avatar_path.clone())
            .unwrap_or_default();
        let scale = self.ui_scale;

        // Warm the avatars for the members that are about to be shown; the
        // media budget in the RPC layer keeps this from flooding the backend.
        if let Some(info) = info.as_ref() {
            let pending: Vec<String> = info
                .participants
                .iter()
                .take(24)
                .filter(|participant| {
                    self.store
                        .participant_avatar_path(&participant.participant_id)
                        .is_none()
                })
                .map(|participant| participant.participant_id.clone())
                .collect();
            for participant_id in pending {
                self.load_participant_avatar(participant_id);
            }
        }

        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let hover_background = cx.theme().muted;
        // A row of the panel: the title in bold and the value in the muted
        // color, the same way the reference draws the sections.
        let section = |label: &'static str, value: String| {
            v_flex()
                .gap_1()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(label))
                .child(div().text_sm().text_color(muted).child(value))
        };

        let subtitle = if let Some(info) = info.as_ref().filter(|_| is_group) {
            format!(
                "{} · {} {}",
                i18n::t("Group"),
                info.participant_count,
                i18n::t("members")
            )
        } else if is_group {
            i18n::t("Group").to_string()
        } else {
            chat.as_ref()
                .map(|chat| whatfast_core::phone::format(&chat.phone_number))
                .unwrap_or_default()
        };
        let identity_avatar = avatar_element(&title, &avatar_path, px(140. * scale), cx);
        // La foto grande de la ficha tambien abre el estado de la persona.
        let identity_avatar = {
            let chat_of_the_status = chat.clone();
            crate::helpers::avatar_gesture(
                identity_avatar,
                format!("chat-info-avatar:{chat_id}"),
                avatar_path.clone(),
                title.clone(),
                move |this, _, cx| {
                    if let Some(chat) = chat_of_the_status.as_ref() {
                        crate::statuses::open_status_of(this, chat, cx);
                    }
                },
                cx,
            )
        };

        let mut body = v_flex()
            .id("chat-info-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.chat_info_scroll)
            .on_scroll_wheel(cx.listener(|this, event, window, cx| {
                this.handle_smooth_scroll_input(ScrollSurface::ChatInfo, event, window, cx);
            }))
            .px_5()
            .pt_5()
            .pb_6()
            .gap_5()
            // The photo, the name and the subtitle, in the middle.
            .child(
                v_flex()
                    .items_center()
                    .gap_2()
                    .pb_2()
                    .child(identity_avatar)
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_center()
                            .child(title.clone()),
                    )
                    .when(!subtitle.is_empty(), |identity| {
                        identity.child(
                            div()
                                .text_sm()
                                .text_color(muted)
                                .text_center()
                                .child(subtitle),
                        )
                    }),
            );
        if loading {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .text_center()
                    .child(i18n::t("Loading chat details…")),
            );
        }
        if let Some(error) = error {
            body = body.child(
                v_flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_sm().text_color(rgb(0xef4444)).child(error))
                    .child(
                        Button::new("chat-info-retry")
                            .small()
                            .label(i18n::t("Retry"))
                            .on_click(cx.listener({
                                let chat_id = chat_id.clone();
                                move |this, _, _, cx| {
                                    this.open_chat_info(chat_id.clone());
                                    cx.notify();
                                }
                            })),
                    ),
            );
        }
        if let Some(info) = info {
            // Media, links and docs gallery (backed by SQLite ListChatMedia RPC).
            let state_ref = self.chat_info.as_ref();
            let active_tab = state_ref
                .map(|s| s.media_tab.as_str())
                .unwrap_or("media")
                .to_string();
            let media_loading = state_ref.is_some_and(|s| s.media_loading);
            let media_items = state_ref.map(|s| s.media_items.clone()).unwrap_or_default();
            let (media_count, doc_count, link_count) =
                state_ref.and_then(|s| s.media_counts).unwrap_or_else(|| {
                    let m = self
                        .store
                        .messages
                        .iter()
                        .filter(|m| {
                            matches!(m.content.as_ref(), Some(proto::message::Content::Image(_)))
                        })
                        .count() as u32;
                    let d = self
                        .store
                        .messages
                        .iter()
                        .filter(|m| {
                            matches!(
                                m.content.as_ref(),
                                Some(proto::message::Content::Attachment(a))
                                    if a.kind != "audio" && !a.voice_note
                            )
                        })
                        .count() as u32;
                    let l = self
                        .store
                        .messages
                        .iter()
                        .filter(|m| {
                            let t = crate::attachments::bubble_text(m);
                            t.contains("http://") || t.contains("https://")
                        })
                        .count() as u32;
                    (m, d, l)
                });

            let accent = cx.theme().accent;
            let tab_pill = |id: &'static str, key: &'static str, label: gpui::AnyElement| {
                let is_active = active_tab == key;
                div()
                    .id(id)
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .text_xs()
                    .when(is_active, |el| {
                        el.bg(accent.opacity(0.18)).text_color(accent)
                    })
                    .when(!is_active, |el| el.text_color(muted))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_chat_info_media_tab(key);
                        cx.notify();
                    }))
                    .child(label)
            };

            body =
                body.child(
                    v_flex()
                        .gap_2()
                        .p_3()
                        .rounded_md()
                        .border_1()
                        .border_color(border)
                        .bg(cx.theme().secondary)
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(muted)
                                .child(i18n::t("Media, links and docs")),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .child(tab_pill(
                                    "chat-info-tab-media",
                                    "media",
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .child(
                                            Icon::new(WhatfastIcon::Image)
                                                .with_size(px(12.))
                                                .text_color(muted),
                                        )
                                        .child(format!("{media_count} {}", i18n::t("Photos")))
                                        .into_any_element(),
                                ))
                                .child(tab_pill(
                                    "chat-info-tab-docs",
                                    "docs",
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .child(
                                            Icon::new(WhatfastIcon::Document)
                                                .with_size(px(12.))
                                                .text_color(muted),
                                        )
                                        .child(if doc_count == 1 {
                                            i18n::t("1 document").to_string()
                                        } else {
                                            i18n::t_args(
                                                "{count} documents",
                                                &[("count", &doc_count.to_string())],
                                            )
                                        })
                                        .into_any_element(),
                                ))
                                .child(tab_pill(
                                    "chat-info-tab-links",
                                    "links",
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .child(
                                            Icon::new(IconName::ExternalLink)
                                                .with_size(px(12.))
                                                .text_color(muted),
                                        )
                                        .child(format!("{link_count} {}", i18n::t("Links")))
                                        .into_any_element(),
                                )),
                        )
                        .child(
                            v_flex()
                                .relative()
                                .w_full()
                                .max_h(px(210.))
                                .child(
                                    v_flex()
                                        .id("chat-info-media-list")
                                        .max_h(px(210.))
                                        .track_scroll(&self.chat_info_media_scroll)
                                        .overflow_y_scroll()
                                        .gap_1()
                                        .when(media_loading && media_items.is_empty(), |el| {
                                            el.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(muted)
                                                    .child(i18n::t("Loading…")),
                                            )
                                        })
                                        .when(!media_loading && media_items.is_empty(), |el| {
                                            el.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(muted)
                                                    .child(i18n::t("Nothing shared yet")),
                                            )
                                        })
                                        .when(
                                            active_tab == "media" && !media_items.is_empty(),
                                            |el| {
                                                el.child(h_flex().flex_wrap().gap_1().children(
                                                    media_items.iter().take(24).enumerate().map(
                                                        |(i, msg)| {
                                                            let thumb = match msg.content.as_ref() {
                                            Some(proto::message::Content::Image(img_c)) => {
                                                if !img_c.local_path.is_empty() {
                                                    Some(PathBuf::from(&img_c.local_path))
                                                } else if !img_c.thumbnail_path.is_empty() {
                                                    Some(PathBuf::from(&img_c.thumbnail_path))
                                                } else {
                                                    None
                                                }
                                            }
                                            Some(proto::message::Content::Attachment(att)) => {
                                                if !att.local_path.is_empty() {
                                                    Some(PathBuf::from(&att.local_path))
                                                } else {
                                                    None
                                                }
                                            }
                                            _ => None,
                                        };
                                                            div()
                                                                .id(("chat-info-media-item", i))
                                                                .size(px(64.))
                                                                .rounded_sm()
                                                                .overflow_hidden()
                                                                .bg(cx.theme().background)
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .map(|cell| {
                                                                    if let Some(p) =
                                                                        thumb.filter(|p| p.exists())
                                                                    {
                                                                        cell.child(
                                                                            img(p)
                                                                                .size_full()
                                                                                .object_fit(
                                                                                ObjectFit::Cover,
                                                                            ),
                                                                        )
                                                                    } else {
                                                                        cell.child(
                                                                            Icon::new(
                                                                                WhatfastIcon::Image,
                                                                            )
                                                                            .with_size(px(22.))
                                                                            .text_color(muted),
                                                                        )
                                                                    }
                                                                })
                                                        },
                                                    ),
                                                ))
                                            },
                                        )
                                        .when(
                                            active_tab != "media" && !media_items.is_empty(),
                                            |el| {
                                                el.children(
                                                    media_items.iter().take(25).enumerate().map(
                                                        |(i, msg)| {
                                                            let label = match msg.content.as_ref() {
                                            Some(proto::message::Content::Attachment(att)) => {
                                                if att.file_name.is_empty() {
                                                    att.kind.clone()
                                                } else {
                                                    att.file_name.clone()
                                                }
                                            }
                                            _ => crate::attachments::bubble_text(msg)
                                                .lines()
                                                .next()
                                                .unwrap_or_default()
                                                .chars()
                                                .take(72)
                                                .collect(),
                                        };
                                                            div()
                                                                .id(("chat-info-doc-link-item", i))
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_sm()
                                                                .bg(cx.theme().background)
                                                                .text_xs()
                                                                .text_color(cx.theme().foreground)
                                                                .truncate()
                                                                .child(label)
                                                        },
                                                    ),
                                                )
                                            },
                                        ),
                                )
                                .child(crate::scrollbar::overlay(
                                    "chat-info-media-scrollbar",
                                    &self.chat_info_media_scroll,
                                )),
                        ),
                );

            let timer_label = match info.disappearing_timer_seconds {
                86400 => i18n::t("24 hours"),
                604800 => i18n::t("7 days"),
                7776000 => i18n::t("90 days"),
                _ => i18n::t("Off"),
            };
            body = body.child(
                v_flex()
                    .gap_1()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(border)
                    .bg(cx.theme().secondary)
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(i18n::t("Disappearing messages")),
                    )
                    .child(div().text_sm().text_color(muted).child(format!(
                        "{}: {}",
                        i18n::t("Timer"),
                        timer_label
                    ))),
            );

            if !is_group {
                if !info.about.is_empty() {
                    body = body.child(section(i18n::t("About"), info.about.clone()));
                }
                if let Some(chat) = chat.as_ref() {
                    if !chat.phone_number.is_empty() {
                        body = body.child(section(
                            i18n::t("Phone"),
                            whatfast_core::phone::format(&chat.phone_number),
                        ));
                    }
                    if !info.verified_name.is_empty() {
                        body = body.child(section(
                            i18n::t("Verified business"),
                            info.verified_name.clone(),
                        ));
                    }
                    if !chat.business_name.is_empty() && chat.business_name != chat.title {
                        body = body.child(section(
                            i18n::t("Business name"),
                            chat.business_name.clone(),
                        ));
                    }
                    if !chat.push_name.is_empty() && chat.push_name != chat.title {
                        body = body.child(section(
                            i18n::t("Profile name"),
                            format!("~{}", chat.push_name),
                        ));
                    }
                }
            } else {
                let description = if info.description.is_empty() {
                    i18n::t("No description").to_string()
                } else {
                    info.description.clone()
                };
                body = body.child(section(i18n::t("Description"), description));
                if info.created_at_ms > 0 {
                    let mut created = format!(
                        "{} {}",
                        i18n::t("Created"),
                        format_epoch_date(info.created_at_ms)
                    );
                    if !info.created_by.is_empty() {
                        // El creador llega como JID: se resuelve contra los
                        // participantes y los chats antes de caer al numero,
                        // y nunca se muestra el sufijo "@lid".
                        let creator_jid = info.created_by.clone();
                        let creator_base = creator_jid.split('@').next().unwrap_or("").trim();
                        let creator = info
                            .participants
                            .iter()
                            .find(|participant| {
                                participant.participant_id == creator_jid
                                    || participant.participant_id.split('@').next()
                                        == Some(creator_base)
                            })
                            .and_then(|participant| {
                                let name = if participant.display_name.is_empty() {
                                    whatfast_core::phone::format(&participant.phone_number)
                                } else {
                                    participant.display_name.clone()
                                };
                                (!name.is_empty()).then_some(name)
                            })
                            .or_else(|| {
                                self.store.chats.iter().find_map(|chat| {
                                    let chat_base = chat.id.split('@').next().unwrap_or("");
                                    (!chat_base.is_empty() && chat_base == creator_base)
                                        .then(|| chat.title.clone())
                                })
                            })
                            .unwrap_or_else(|| creator_base.to_string());
                        created.push_str(&format!(" {} {}", i18n::t("by"), creator));
                    }
                    body = body.child(div().text_xs().text_color(muted).child(created));
                }
                if info.disappearing_timer_seconds > 0 {
                    body = body.child(section(
                        i18n::t("Disappearing messages"),
                        format_disappearing_timer(info.disappearing_timer_seconds),
                    ));
                }
                let mut notes: Vec<&'static str> = Vec::new();
                if info.is_community {
                    notes.push(i18n::t("Community group"));
                }
                if info.announce_only {
                    notes.push(i18n::t("Only admins can send messages"));
                }
                if info.locked {
                    notes.push(i18n::t("Only admins can edit group info"));
                }
                if info.join_approval_required {
                    notes.push(i18n::t("Admins approve new members"));
                }
                if !notes.is_empty() {
                    body =
                        body.child(v_flex().gap_1().children(notes.into_iter().map(|note| {
                            div().text_xs().text_color(muted).child(format!("• {note}"))
                        })));
                }
                if !info.participants.is_empty() {
                    const MAX_MEMBER_ROWS: usize = 200;
                    let mut members = v_flex().gap_1().child(
                        div().font_weight(FontWeight::SEMIBOLD).child(format!(
                            "{} {}",
                            info.participant_count,
                            i18n::t("members")
                        )),
                    );
                    for (index, participant) in
                        info.participants.iter().take(MAX_MEMBER_ROWS).enumerate()
                    {
                        let display_name = if participant.is_me {
                            i18n::t("You").to_string()
                        } else if participant.display_name.is_empty() {
                            whatfast_core::phone::format(&participant.phone_number)
                        } else {
                            participant.display_name.clone()
                        };
                        let member_avatar_path = self
                            .store
                            .participant_avatar_path(&participant.participant_id)
                            .filter(|path| !path.is_empty())
                            .unwrap_or_default();
                        let member_avatar =
                            avatar_element(&display_name, member_avatar_path, px(32.), cx);
                        let badge = if participant.is_super_admin {
                            Some(i18n::t("Owner"))
                        } else if participant.is_admin {
                            Some(i18n::t("Admin"))
                        } else {
                            None
                        };
                        let clickable =
                            !participant.is_me && !participant.participant_id.is_empty();
                        let mut row = h_flex()
                            .id(index)
                            .px_2()
                            .py_1()
                            .gap_2()
                            .items_center()
                            .rounded_md()
                            .child(member_avatar)
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().text_sm().truncate().child(display_name))
                                    .when(
                                        !participant.phone_number.is_empty() && !participant.is_me,
                                        |details| {
                                            details.child(
                                                div().text_xs().text_color(muted).truncate().child(
                                                    whatfast_core::phone::format(
                                                        &participant.phone_number,
                                                    ),
                                                ),
                                            )
                                        },
                                    ),
                            )
                            .when_some(badge, |row, badge| {
                                row.child(
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_sm()
                                        .border_1()
                                        .border_color(border)
                                        .text_xs()
                                        .text_color(muted)
                                        .child(badge),
                                )
                            });
                        if clickable {
                            row = row
                                .cursor_pointer()
                                .hover(move |style| style.bg(hover_background))
                                .on_click(cx.listener({
                                    let contact_jid = participant.participant_id.clone();
                                    move |this, _, _, cx| {
                                        this.chat_info = None;
                                        this.request(
                                            proto::rpc_request::Request::OpenContact(
                                                proto::OpenContactRequest {
                                                    contact_jid: contact_jid.clone(),
                                                },
                                            ),
                                            PendingRequest::OpenContact,
                                        );
                                        cx.notify();
                                    }
                                }));
                        }
                        members = members.child(row);
                    }
                    if info.participants.len() > MAX_MEMBER_ROWS {
                        members = members.child(div().text_xs().text_color(muted).child(format!(
                            "…and {} more",
                            info.participants.len() - MAX_MEMBER_ROWS
                        )));
                    }
                    body = body.child(members);
                }
            }
            let mut flags = Vec::new();
            if let Some(chat) = chat.as_ref() {
                if chat.pinned {
                    flags.push("Pinned");
                }
                if chat.muted {
                    flags.push("Muted");
                }
                if chat.archived {
                    flags.push("Archived");
                }
            }
            if !flags.is_empty() {
                body = body.child(h_flex().gap_2().children(flags.into_iter().map(|flag| {
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded_sm()
                        .border_1()
                        .border_color(border)
                        .text_xs()
                        .text_color(muted)
                        .child(flag)
                })));
            }
            // The favorite is a mark of the profile: the button toggles it and
            // the column of the chats shows the conversations that carry it.
            if let Some(chat) = chat.as_ref() {
                let is_favorite = self.store.is_favorite(&chat.id);
                let chat_id = chat.id.clone();
                body = body.child(
                    Button::new("chat-favorite")
                        .small()
                        .icon(if is_favorite {
                            IconName::StarFill
                        } else {
                            IconName::Star
                        })
                        .label(if is_favorite {
                            i18n::t("Remove from favorites")
                        } else {
                            i18n::t("Add to favorites")
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_favorite(chat_id.clone(), cx);
                            cx.notify();
                        })),
                );
            }
            if !info.address.is_empty() {
                body = body.child(section(i18n::t("WhatsApp address"), info.address.clone()));
            }
            let clear_id = chat_id.clone();
            let delete_id = chat_id.clone();
            body = body.child(
                v_flex()
                    .pt_2()
                    .gap_2()
                    .border_t_1()
                    .border_color(border)
                    .child(
                        Button::new("chat-info-clear")
                            .outline()
                            .label(i18n::t("Clear chat"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.chat_info = None;
                                this.prompt_clear_chat(clear_id.clone(), cx);
                            })),
                    )
                    .child(
                        Button::new("chat-info-delete")
                            .danger()
                            .label(i18n::t("Delete chat"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.chat_info = None;
                                this.prompt_delete_chat(delete_id.clone(), cx);
                            })),
                    ),
            );
        }

        div()
            .id("chat-info-backdrop")
            .absolute()
            .inset_0()
            // Without occlusion, clicks fall through to the conversation
            // header below, whose click target immediately reopens the pane.
            .occlude()
            .bg(rgba(0x00000066))
            .flex()
            .justify_end()
            .on_click(cx.listener(|this, _, _, cx| {
                this.chat_info = None;
                cx.notify();
            }))
            .child(crate::motion::enter(
                "chat-info-panel-in",
                v_flex()
                    .w(px(400. * scale))
                    .max_w_full()
                    .h_full()
                    // Occlude the backdrop so clicks inside the pane don't hit
                    // its close-on-click handler.
                    .occlude()
                    .bg(cx.theme().background)
                    .border_l_1()
                    .border_color(border)
                    .child(
                        h_flex()
                            .h(px(48. * scale))
                            .px_5()
                            .items_center()
                            .justify_between()
                            .border_b_1()
                            .border_color(border)
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(if is_group {
                                i18n::t("Group info")
                            } else {
                                i18n::t("Contact info")
                            }))
                            .child(Button::new("close-chat-info").label("×").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.chat_info = None;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(v_flex().relative().flex_1().min_h_0().child(body).child(
                        crate::scrollbar::overlay("chat-info-scrollbar", &self.chat_info_scroll),
                    )),
                -18.0,
                crate::motion::DIALOG_MS,
            ))
    }

    /// The card of a member of a group: who wrote, and what can be done with
    /// them.
    ///
    /// port: the menu WhatsApp opens when the name over a message is touched.
    pub(crate) fn render_participant_menu(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let Some(menu) = self.participant_menu.as_ref() else {
            return div().id("participant-menu-empty");
        };
        let scale = self.ui_scale;
        let hover = cx.theme().muted;
        let foreground = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let panel_color = cx.theme().popover;
        let border = muted.opacity(0.22);
        let width = px(250. * scale);
        let viewport = window.viewport_size();
        let rows = if menu.shows_number { 3 } else { 2 };
        let height = px((44. + 34. * rows as f32 + 24.) * scale);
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
        let message_label = i18n::t_args("Message {name}", &[("name", &menu.name)]);

        // Cada fila del menu: el icono, el texto y el fondo del puntero. El
        // clic se ata afuera, porque cada fila cierra la tarjeta de una forma.
        let row = |index: &'static str, icon: Icon, label: gpui::SharedString| {
            div()
                .id(index)
                .w_full()
                .px_3()
                .py(px(6.))
                .flex()
                .gap_3()
                .items_center()
                .text_sm()
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .child(icon.with_size(px(16. * scale)).text_color(foreground))
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .text_color(foreground)
                        .child(label),
                )
        };

        let mut panel = v_flex()
            .w(width)
            .rounded_md()
            .border_1()
            .border_color(border)
            .bg(panel_color)
            .py(px(4.))
            .child(
                v_flex()
                    .px_3()
                    .py_2()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(foreground)
                            .truncate()
                            .child(menu.name.clone()),
                    )
                    .when(menu.shows_number, |header| {
                        header.child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(whatfast_core::phone::format(&menu.phone_number)),
                        )
                    }),
            )
            .child(div().h(px(1.)).my(px(4.)).mx_2().bg(border))
            .child(
                row(
                    "participant-message",
                    Icon::new(WhatfastIcon::Chat),
                    message_label.into(),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.message_participant(window, cx);
                    cx.notify();
                })),
            )
            .child(
                row(
                    "participant-reply-private",
                    Icon::new(WhatfastIcon::ReplyPrivate),
                    i18n::t("Reply privately").into(),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.reply_privately(window, cx);
                    cx.notify();
                })),
            );
        if menu.shows_number {
            panel = panel.child(
                row(
                    "participant-copy-number",
                    Icon::new(WhatfastIcon::Copy),
                    i18n::t("Copy number").into(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.copy_participant_number(cx);
                    cx.notify();
                })),
            );
        }
        // El fondo que cierra la tarjeta con cualquier clic fuera de ella.
        div()
            .id("participant-menu-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_participant_menu(cx);
                cx.stop_propagation();
            }))
            .on_aux_click(cx.listener(|this, _, _, cx| {
                this.close_participant_menu(cx);
                cx.stop_propagation();
            }))
            .child(crate::motion::enter(
                "chat-menu-panel-in",
                panel.absolute().left(left).top(top),
                9.0,
                crate::motion::QUICK_MS,
            ))
    }

    pub(crate) fn render_reaction_details(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(details) = self.reaction_details.as_ref() else {
            return div().into_any_element();
        };
        let emoji = details.emoji.clone();
        let count = details.reactions.len();
        let list_height = px((count.clamp(1, 7) as f32) * 58.);
        crate::motion::enter(
            "reaction-details-in",
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .bg(rgba(0x00000088))
                .child(
                    v_flex()
                        .w(px(420.))
                        .max_w_full()
                        .rounded_lg()
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().background)
                        .child(
                            h_flex()
                                .h(px(58.))
                                .px_4()
                                .items_center()
                                .justify_between()
                                .border_b_1()
                                .border_color(cx.theme().border)
                                .child(
                                    v_flex()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(format!("{emoji} Reactions")),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(format!(
                                                    "{count} {}",
                                                    if count == 1 { "person" } else { "people" }
                                                )),
                                        ),
                                )
                                .child(Button::new("close-reaction-details").label("×").on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.reaction_details = None;
                                        cx.notify();
                                    }),
                                )),
                        )
                        .child(
                            v_flex()
                                .relative()
                                .h(list_height)
                                .child(
                                    uniform_list(
                                        "reaction-details-reactors",
                                        count,
                                        cx.processor(|this, range: Range<usize>, _, cx| {
                                            let reactions = this
                                                .reaction_details
                                                .as_ref()
                                                .map(|details| details.reactions.clone())
                                                .unwrap_or_default();
                                            let visible = range
                                                .filter_map(|index| {
                                                    reactions
                                                        .get(index)
                                                        .cloned()
                                                        .map(|reaction| (index, reaction))
                                                })
                                                .collect::<Vec<_>>();
                                            for (_, reaction) in &visible {
                                                if reaction.sender_avatar_path.is_empty()
                                                    && this
                                                        .store
                                                        .participant_avatar_path(
                                                            &reaction.sender_id,
                                                        )
                                                        .is_none()
                                                {
                                                    this.load_participant_avatar(
                                                        reaction.sender_id.clone(),
                                                    );
                                                }
                                            }
                                            visible
                                                .into_iter()
                                                .map(|(index, reaction)| {
                                                    let name =
                                                        reaction_sender_name(&reaction).to_string();
                                                    let detail = reaction_sender_detail(&reaction)
                                                        .to_string();
                                                    let cached_avatar = this
                                                        .store
                                                        .participant_avatar_path(
                                                            &reaction.sender_id,
                                                        )
                                                        .unwrap_or_default();
                                                    let avatar_path =
                                                        if reaction.sender_avatar_path.is_empty() {
                                                            cached_avatar
                                                        } else {
                                                            reaction.sender_avatar_path.as_str()
                                                        };
                                                    let avatar = avatar_element(
                                                        &name,
                                                        avatar_path,
                                                        px(38.),
                                                        cx,
                                                    );
                                                    h_flex()
                                                        .id(("reaction-detail-row", index))
                                                        .h(px(58.))
                                                        .px_4()
                                                        .gap_3()
                                                        .items_center()
                                                        .child(avatar)
                                                        .child(
                                                            v_flex()
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .truncate()
                                                                        .font_weight(
                                                                            if reaction.from_me {
                                                                                FontWeight::SEMIBOLD
                                                                            } else {
                                                                                FontWeight::NORMAL
                                                                            },
                                                                        )
                                                                        .child(name),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .truncate()
                                                                        .text_xs()
                                                                        .text_color(
                                                                            cx.theme()
                                                                                .muted_foreground,
                                                                        )
                                                                        .child(detail),
                                                                ),
                                                        )
                                                })
                                                .collect::<Vec<_>>()
                                        }),
                                    )
                                    .h_full()
                                    .track_scroll(&self.reaction_details_scroll),
                                )
                                .child(crate::scrollbar::overlay(
                                    "reaction-details-scrollbar",
                                    &self.reaction_details_scroll,
                                )),
                        ),
                ),
            0.0,
            crate::motion::DIALOG_MS,
        )
        .into_any_element()
    }
}
