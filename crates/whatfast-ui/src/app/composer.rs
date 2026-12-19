//! El compositor: el texto, los borradores, los emojis, los adjuntos y las notas de voz.

use super::*;

impl Whatfast {
    /// How long the typing pauses before the draft asks for the card of its
    /// link: one request for the pasted link, not one per keystroke.
    pub(crate) const COMPOSER_LINK_DEBOUNCE: Duration = Duration::from_millis(800);

    /// Opens the panel of the composer in one of its tabs.
    pub(crate) fn set_panel_tab(&mut self, tab: PanelTab, cx: &mut Context<Self>) {
        self.panel_tab = tab;
        match tab {
            PanelTab::Emoji => {
                self.sticker_tray_open = false;
                self.gif_tray_open = false;
                if self.emoji_target.is_none() {
                    self.emoji_target = Some(EmojiTarget::Composer);
                }
            }
            PanelTab::Sticker => {
                // The picker of the reactions is not the panel of the
                // composer: it stays open.
                if !matches!(self.emoji_target, Some(EmojiTarget::Reaction { .. })) {
                    self.emoji_target = None;
                }
                self.gif_tray_open = false;
                self.sticker_tray_open = true;
                self.load_stickers();
            }
            PanelTab::Gif => {
                if !matches!(self.emoji_target, Some(EmojiTarget::Reaction { .. })) {
                    self.emoji_target = None;
                }
                self.sticker_tray_open = false;
                self.gif_tray_open = true;
                self.gif_tray.ensure_loaded(cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn rebuild_emoji_results(&mut self) {
        self.emoji_results = Rc::new(filter_emojis(self.emoji_category, &self.emoji_query));
    }

    pub(crate) fn set_emoji_category(&mut self, category: EmojiCategory) {
        self.emoji_category = category;
        self.rebuild_emoji_results();
    }

    pub(crate) fn toggle_composer_emoji(&mut self) {
        // El panel del compositor: la pestana de los emojis.
        if matches!(self.emoji_target, Some(EmojiTarget::Composer))
            && self.panel_tab == PanelTab::Emoji
        {
            self.emoji_target = None;
        } else {
            self.panel_tab = PanelTab::Emoji;
            self.sticker_tray_open = false;
            self.emoji_target = Some(EmojiTarget::Composer);
        }
    }

    pub(crate) fn open_reaction_picker(&mut self, chat_id: String, message_id: String) {
        self.reaction_details = None;
        self.emoji_target = Some(EmojiTarget::Reaction {
            chat_id,
            message_id,
        });
    }

    pub(crate) fn update_active_draft_text(&mut self, text: String) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            return;
        };
        let draft = self.chat_drafts.entry(chat_id.clone()).or_default();
        draft.text = text;
        if draft.is_empty() {
            self.chat_drafts.remove(&chat_id);
        }
        self.drafts_dirty = true;
    }

    pub(crate) fn update_active_draft_reply(&mut self, reply_to_message_id: Option<String>) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            return;
        };
        let draft = self.chat_drafts.entry(chat_id.clone()).or_default();
        draft.reply_to_message_id = reply_to_message_id;
        if draft.is_empty() {
            self.chat_drafts.remove(&chat_id);
        }
        self.drafts_dirty = true;
    }

    pub(crate) fn clear_active_draft(&mut self) {
        if let Some(chat_id) = self.store.selected_chat_id.as_ref() {
            self.chat_drafts.remove(chat_id);
        }
        self.replying_to_message_id = None;
        self.private_reply = None;
        self.drafts_dirty = true;
    }

    /// Writes the drafts to the disk when the debounce expired.
    pub(crate) fn save_drafts_if_due(&mut self) {
        if !self.drafts_dirty || self.drafts_saved_at.elapsed() < Duration::from_millis(500) {
            return;
        }
        crate::composer_drafts::save(&self.chat_drafts);
        self.drafts_dirty = false;
        self.drafts_saved_at = Instant::now();
    }

    /// Writes the drafts now, before a close or an update.
    pub(crate) fn save_drafts_now(&mut self) {
        crate::composer_drafts::save(&self.chat_drafts);
        self.drafts_dirty = false;
        self.drafts_saved_at = Instant::now();
    }

    /// Re-evaluates the composer text around the cursor and opens or closes
    /// the @ mention picker accordingly. Only group chats can tag members.
    pub(crate) fn refresh_mention_picker(&mut self, cx: &mut Context<Self>) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            self.mention_picker = None;
            return;
        };
        let is_group = self
            .store
            .chat(&chat_id)
            .is_some_and(|chat| chat.kind() == whatfast_protocol::ChatKind::Group);
        if !is_group {
            self.mention_picker = None;
            return;
        }
        let state = self.composer.read(cx);
        let text = state.value().to_string();
        let cursor = state.cursor().min(text.len());
        let Some(token_start) = mention_token_start(&text, cursor) else {
            self.mention_picker = None;
            return;
        };
        let query = text[token_start + 1..cursor].to_string();
        let highlighted = match &self.mention_picker {
            Some(picker) if picker.chat_id == chat_id && picker.token_start == token_start => {
                picker.highlighted
            }
            _ => 0,
        };
        let picker_was_open = self.mention_picker.is_some();
        self.mention_picker = Some(MentionPicker {
            chat_id: chat_id.clone(),
            token_start,
            query,
            highlighted,
        });
        // El picker agranda el compositor: sin este scroll la ultima burbuja
        // y su hora quedan cortadas en el borde inferior.
        if !picker_was_open {
            self.scroll_to_bottom_generation = Some(self.message_generation);
        }
        self.ensure_mention_directory(chat_id);
    }

    pub(crate) fn ensure_mention_directory(&mut self, chat_id: String) {
        if self.mention_directories.contains_key(&chat_id)
            || self.mention_directory_pending.contains(&chat_id)
            || self.store.connection != ConnectionState::Connected
        {
            return;
        }
        self.mention_directory_pending.insert(chat_id.clone());
        self.request(
            rpc_request::Request::GetChatInfo(whatfast_protocol::GetChatInfoRequest {
                chat_id: chat_id.clone(),
            }),
            PendingRequest::MentionDirectory { chat_id },
        );
    }

    pub(crate) fn mention_matches(&self) -> Vec<ChatParticipant> {
        let Some(picker) = &self.mention_picker else {
            return Vec::new();
        };
        let Some(participants) = self.mention_directories.get(&picker.chat_id) else {
            return Vec::new();
        };
        let query = picker.query.to_lowercase();
        let digits = query.trim_start_matches('+');
        participants
            .iter()
            .filter(|participant| !participant.is_me)
            .filter(|participant| {
                query.is_empty()
                    || participant.display_name.to_lowercase().contains(&query)
                    || (!digits.is_empty()
                        && participant
                            .phone_number
                            .trim_start_matches('+')
                            .contains(digits))
            })
            .take(MAX_MENTION_ROWS)
            .cloned()
            .collect()
    }

    pub(crate) fn mention_popup_visible(&self) -> bool {
        let Some(picker) = &self.mention_picker else {
            return false;
        };
        if self.store.selected_chat_id.as_deref() != Some(picker.chat_id.as_str()) {
            return false;
        }
        self.mention_directory_pending.contains(&picker.chat_id)
            || !self.mention_matches().is_empty()
    }

    /// Replaces the in-progress `@query` token with `@Name ` and records the
    /// participant so send_text can attach the real WhatsApp mention.
    pub(crate) fn apply_mention(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self.mention_picker.clone() else {
            return;
        };
        let Some(participant) = self.mention_matches().get(index).cloned() else {
            return;
        };
        let name = mention_display_name(&participant);
        let state = self.composer.read(cx);
        let text = state.value().to_string();
        let cursor = state.cursor().min(text.len());
        self.mention_picker = None;
        // The cursor may have moved since the picker opened (e.g. arrow keys
        // don't emit Change). Only rewrite when the same token is still there.
        if mention_token_start(&text, cursor) != Some(picker.token_start) {
            return;
        }
        let new_text = format!(
            "{}@{} {}",
            &text[..picker.token_start],
            name,
            text[cursor..].trim_start()
        );
        let draft = self.chat_drafts.entry(picker.chat_id.clone()).or_default();
        if !draft
            .mentions
            .iter()
            .any(|entry| entry.jid == participant.participant_id)
        {
            draft.mentions.push(MentionEntry {
                display_name: name,
                jid: participant.participant_id.clone(),
            });
            self.drafts_dirty = true;
        }
        self.composer.update(cx, |input, cx| {
            input.set_value(new_text, window, cx);
            input.focus(window, cx);
        });
    }

    pub(crate) fn restore_failed_draft(
        &mut self,
        chat_id: &str,
        draft_text: &str,
        reply_to_message_id: Option<String>,
        mentions: &[(String, String)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let failed_draft = ChatDraft {
            text: draft_text.to_owned(),
            reply_to_message_id,
            mentions: mentions
                .iter()
                .map(|(display_name, jid)| MentionEntry {
                    display_name: display_name.clone(),
                    jid: jid.clone(),
                })
                .collect(),
            editing_message_id: None,
            ..ChatDraft::default()
        };
        self.restore_draft(chat_id, failed_draft, window, cx)
    }

    /// Puts a draft back into the composer, when the message it carries
    /// could not be sent. Answers false when a newer draft already holds the
    /// field: the failed text is not thrown away silently, but it is not put
    /// over what the user has written since.
    pub(crate) fn restore_draft(
        &mut self,
        chat_id: &str,
        failed_draft: ChatDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let should_restore = self
            .chat_drafts
            .get(chat_id)
            .is_none_or(ChatDraft::is_empty);
        if !should_restore {
            return false;
        }
        self.chat_drafts
            .insert(chat_id.to_owned(), failed_draft.clone());
        self.drafts_dirty = true;
        if self.store.selected_chat_id.as_deref() == Some(chat_id)
            && self.composer.read(cx).value().is_empty()
        {
            self.replying_to_message_id = failed_draft.reply_to_message_id;
            self.composer.update(cx, |input, cx| {
                input.set_value(failed_draft.text, window, cx)
            });
        }
        true
    }

    pub(crate) fn start_reply(&mut self, message_id: String) {
        if self.store.message(&message_id).is_none() {
            return;
        }
        self.replying_to_message_id = Some(message_id.clone());
        self.update_active_draft_reply(Some(message_id));
        self.emoji_target = None;
        self.reaction_details = None;
        // La barra "Respondiendo a ..." ocupa espacio sobre el compositor:
        // llevar el scroll al final deja ver la ultima burbuja completa.
        self.scroll_to_bottom_generation = Some(self.message_generation);
    }

    pub(crate) fn cancel_reply(&mut self) {
        self.replying_to_message_id = None;
        self.private_reply = None;
        self.update_active_draft_reply(None);
    }

    pub(crate) fn open_reaction_details(
        &mut self,
        chat_id: String,
        message_id: String,
        emoji: String,
    ) {
        if self.store.selected_chat_id.as_deref() != Some(chat_id.as_str()) {
            return;
        }
        let Some(message) = self.store.message(&message_id) else {
            return;
        };
        let Some(details) = ReactionDetails::new(chat_id, message, emoji) else {
            return;
        };
        self.emoji_target = None;
        self.reaction_details = Some(details);
    }

    pub(crate) fn refresh_reaction_details(&mut self) {
        let Some(details) = self.reaction_details.as_ref() else {
            return;
        };
        if self.store.selected_chat_id.as_deref() != Some(details.chat_id.as_str()) {
            self.reaction_details = None;
            return;
        }
        let Some(message) = self.store.message(&details.message_id) else {
            self.reaction_details = None;
            return;
        };
        let reactions = reactions_for_emoji(message, &details.emoji);
        if reactions.is_empty() {
            self.reaction_details = None;
        } else if let Some(details) = self.reaction_details.as_mut() {
            details.reactions = Rc::new(reactions);
        }
    }

    pub(crate) fn choose_emoji(
        &mut self,
        emoji: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.emoji_target.clone() {
            Some(EmojiTarget::Composer) => {
                self.composer
                    .update(cx, |input, cx| input.insert(emoji, window, cx));
            }
            Some(EmojiTarget::Reaction {
                chat_id,
                message_id,
            }) => {
                self.send_reaction_request(
                    chat_id,
                    message_id,
                    emoji.to_string(),
                    Uuid::new_v4().to_string(),
                    0,
                );
                self.emoji_target = None;
            }
            None => {}
        }
    }

    /// El chip de una reacción: saca la mía o suma la del emoji del chip.
    ///
    /// port: el cliente de WhatsApp quita la reacción propia al tocar el
    /// chip y suma la propia al tocar el chip de otro. La lista de quienes
    /// reaccionaron se abre con el botón derecho del mouse.
    pub(crate) fn click_reaction_chip(
        &mut self,
        chat_id: String,
        message_id: String,
        emoji: String,
        from_me: bool,
        cx: &mut Context<Self>,
    ) {
        let emoji = if from_me { String::new() } else { emoji };
        self.send_reaction_request(chat_id, message_id, emoji, Uuid::new_v4().to_string(), 0);
        self.reaction_details = None;
        cx.notify();
    }

    pub(crate) fn remove_reaction(&mut self) {
        let Some(EmojiTarget::Reaction {
            chat_id,
            message_id,
        }) = self.emoji_target.clone()
        else {
            return;
        };
        self.send_reaction_request(
            chat_id,
            message_id,
            String::new(),
            Uuid::new_v4().to_string(),
            0,
        );
        self.emoji_target = None;
    }

    pub(crate) fn send_reaction_request(
        &mut self,
        chat_id: String,
        message_id: String,
        emoji: String,
        client_reaction_id: String,
        attempt: u8,
    ) {
        let intent_key = (chat_id.clone(), message_id.clone());
        if attempt == 0 {
            self.latest_reaction_intents
                .insert(intent_key, client_reaction_id.clone());
        } else if !self.reaction_intent_is_current(&chat_id, &message_id, &client_reaction_id) {
            return;
        }
        self.request(
            rpc_request::Request::SendReaction(whatfast_protocol::SendReactionRequest {
                chat_id: chat_id.clone(),
                message_id: message_id.clone(),
                emoji: emoji.clone(),
                client_reaction_id: client_reaction_id.clone(),
            }),
            PendingRequest::SendReaction {
                chat_id,
                message_id,
                emoji,
                client_reaction_id,
                attempt,
            },
        );
    }

    pub(crate) fn reaction_intent_is_current(
        &self,
        chat_id: &str,
        message_id: &str,
        client_reaction_id: &str,
    ) -> bool {
        self.latest_reaction_intents
            .get(&(chat_id.to_owned(), message_id.to_owned()))
            .is_some_and(|latest| latest == client_reaction_id)
    }

    pub(crate) fn clear_reaction_intent_if_current(
        &mut self,
        chat_id: &str,
        message_id: &str,
        client_reaction_id: &str,
    ) {
        let key = (chat_id.to_owned(), message_id.to_owned());
        if self
            .latest_reaction_intents
            .get(&key)
            .is_some_and(|latest| latest == client_reaction_id)
        {
            self.latest_reaction_intents.remove(&key);
        }
    }

    pub(crate) fn send_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft_text = self.composer.read(cx).value().to_string();
        let text = draft_text.trim().to_string();
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            self.store.toast_error = Some(i18n::t("Choose a conversation before sending").into());
            return;
        };
        if let Err(error) = validate_text_message(&text) {
            self.store.toast_error = Some(error);
            return;
        }
        if self.store.connection != ConnectionState::Connected {
            // La respuesta privada cita un mensaje del grupo: el id sale de
            // ella, porque el hilo abierto es el de la conversacion directa.
            let reply_to_message_id = self
                .private_reply
                .as_ref()
                .map(|reply| reply.message_id.clone())
                .or_else(|| self.replying_to_message_id.clone());
            let reply_to_chat_id = self
                .private_reply
                .as_ref()
                .map(|reply| reply.group_chat_id.clone())
                .unwrap_or_default();
            let mentions = self
                .chat_drafts
                .get(&chat_id)
                .map(|draft| {
                    draft
                        .mentions
                        .iter()
                        .map(|entry| (entry.display_name.clone(), entry.jid.clone()))
                        .collect()
                })
                .unwrap_or_default();
            self.offline_outbox.push((
                chat_id,
                text,
                reply_to_message_id,
                reply_to_chat_id,
                mentions,
            ));
            self.mention_picker = None;
            self.typing_signal = None;
            self.clear_active_draft();
            self.composer
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.store.toast_info =
                Some(i18n::t("Offline: message queued and will send on reconnect").into());
            cx.notify();
            return;
        }
        self.store.toast_error = None;
        let reply_to_message_id = self.replying_to_message_id.clone();
        let private_reply = self.private_reply.clone();
        let editing_message_id = self
            .chat_drafts
            .get(&chat_id)
            .and_then(|draft| draft.editing_message_id.clone());
        if let Some(message_id) = editing_message_id {
            // port: the origin sends an edit instead of a text when the draft
            // carries the id of the message being edited.
            self.mention_picker = None;
            self.typing_signal = None;
            self.clear_active_draft();
            self.composer
                .update(cx, |input, cx| input.set_value("", window, cx));
            report_failed_request(
                &mut self.store,
                self.rpc.request_edit_message(chat_id, message_id, text),
            );
            return;
        }
        let draft_mentions = self
            .chat_drafts
            .get(&chat_id)
            .map(|draft| draft.mentions.clone())
            .unwrap_or_default();
        let (wire_text, mentioned_jids) = encode_mentions(&text, &draft_mentions);
        self.mention_picker = None;
        // Delivering the message clears the composing indicator for peers.
        self.typing_signal = None;
        self.clear_active_draft();
        self.composer
            .update(cx, |input, cx| input.set_value("", window, cx));
        let client_message_id = Uuid::new_v4().to_string();
        self.request(
            rpc_request::Request::SendText(whatfast_protocol::SendTextRequest {
                client_message_id: client_message_id.clone(),
                chat_id,
                text: wire_text,
                reply_to_message_id: private_reply
                    .as_ref()
                    .map(|reply| reply.message_id.clone())
                    .or_else(|| reply_to_message_id.clone())
                    .unwrap_or_default(),
                mentioned_jids,
                reply_to_chat_id: private_reply
                    .as_ref()
                    .map(|reply| reply.group_chat_id.clone())
                    .unwrap_or_default(),
            }),
            PendingRequest::SendText {
                // port: the origin re-read the selected conversation here
                // instead of reusing the one it had just moved into the
                // request. The two are the same, but the quirk is kept.
                chat_id: self.store.selected_chat_id.clone().unwrap_or_default(),
                draft_text,
                reply_to_message_id,
                mentions: draft_mentions
                    .iter()
                    .map(|entry| (entry.display_name.clone(), entry.jid.clone()))
                    .collect(),
                draft_id: None,
            },
        );
    }

    /// Reads the drafts that wait for the chat in front.
    ///
    /// The band over the composer draws the drafts of one conversation, so the
    /// list keeps only the rows of the chat that is open. A database that does
    /// not open leaves an empty list: the conversation never depends on it.
    pub(crate) fn reload_agent_drafts(&mut self) {
        self.agent_drafts = crate::chat_drafts::drafts_of(self.store.selected_chat_id.as_deref());
        self.agent_drafts_read = Instant::now();
    }

    /// Sends the text of one draft of the tray to its chat.
    ///
    /// The request is the one of the composer, because it is the only RPC that
    /// writes a text. The tray keeps the row it closes and takes the answer in
    /// [`Whatfast::handle_response`], so a failure marks the draft and leaves
    /// the field of the message alone.
    pub(crate) fn send_agent_draft(
        &mut self,
        draft_id: i64,
        chat_id: String,
        text: String,
    ) -> bool {
        if self.store.connection != ConnectionState::Connected {
            self.agents_panel
                .fail(i18n::t("Reconnect to WhatsApp before sending").into());
            return false;
        }
        if let Err(error) = validate_text_message(&text) {
            self.agents_panel.fail(error);
            return false;
        }
        if !self.agents_panel.mark_sending(&chat_id, &text, draft_id) {
            return false;
        }
        self.request(
            rpc_request::Request::SendText(whatfast_protocol::SendTextRequest {
                client_message_id: Uuid::new_v4().to_string(),
                chat_id: chat_id.clone(),
                text: text.clone(),
                reply_to_message_id: String::new(),
                mentioned_jids: Vec::new(),
                reply_to_chat_id: String::new(),
            }),
            PendingRequest::SendText {
                chat_id,
                draft_text: text,
                reply_to_message_id: None,
                mentions: Vec::new(),
                draft_id: Some(draft_id),
            },
        );
        true
    }

    /// Opens the fast mode of the chat: a question about the conversation.
    ///
    /// The card needs a conversation in front, because the context it sends to
    /// the agent is the one of the messages on the screen.
    pub(crate) fn open_quick_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.screen != Screen::Chats {
            return;
        }
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            return;
        };
        // The card belongs to the conversation: the other views of the window
        // are not a chat and have nothing to ask about.
        self.sidebar_view = SidebarView::Chats;
        self.quick_ask.open(chat_id, window, cx);
        cx.notify();
    }

    /// Closes the card of the fast mode and puts the cursor back in the
    /// composer.
    pub(crate) fn close_quick_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.quick_ask.close();
        self.composer
            .update(cx, |input, cx| input.focus(window, cx));
    }

    /// Sends the question of the fast mode to the agent in front.
    ///
    /// The answer does not leave the window: when it comes back it is written
    /// into the composer of the chat it was asked about.
    pub(crate) fn submit_quick_ask(&mut self, cx: &mut Context<Self>) {
        let Some((agent_id, chat_id, question)) = self.quick_ask.take_question(cx) else {
            return;
        };
        // The context is the one of the conversation on the screen. A question
        // about another chat has no messages to read, and the agent answers
        // with the question alone.
        let context = if self.store.selected_chat_id.as_deref() == Some(chat_id.as_str()) {
            crate::quick_ask::question_context(&self.store.messages)
        } else {
            Vec::new()
        };
        self.quick_ask.mark_pending(&chat_id);
        self.request(
            rpc_request::Request::AgentAsk(whatfast_protocol::AgentAskRequest {
                agent_id,
                chat_id: chat_id.clone(),
                question,
                context,
            }),
            PendingRequest::AgentAsk { chat_id },
        );
        cx.notify();
    }

    /// Writes the answer of an agent into the composer, without sending it.
    ///
    /// Si el usuario ya escribió algo, la respuesta se agrega debajo en vez de
    /// reemplazarlo: el borrador del usuario no se pierde por una respuesta
    /// que llegó tarde.
    pub(crate) fn apply_agent_answer(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = self.composer.read(cx).value().to_string();
        let merged = if existing.trim().is_empty() {
            text
        } else {
            format!("{}\n{}", existing.trim_end(), text)
        };
        self.composer.update(cx, |input, cx| {
            input.set_value(merged.clone(), window, cx);
            input.focus(window, cx);
        });
        self.update_active_draft_text(merged);
    }

    ///
    /// The pictures do not go out here: they wait for the button of the send,
    /// the same way the reference shows them over the field of the message.
    pub(crate) fn choose_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.connection != ConnectionState::Connected
            || self.store.selected_chat_id.is_none()
        {
            return;
        }
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(i18n::t("Choose photos to send").into()),
        });
        let view = cx.entity();
        cx.spawn_in(window, async move |_, window| {
            let paths = selected.await.ok()?.ok()??;
            window
                .update(|window, cx| {
                    view.update(cx, |this, cx| {
                        this.stage_images(paths, window, cx);
                        cx.notify();
                    })
                })
                .ok()
        })
        .detach();
    }

    /// Puts one or more pictures in the tray of the composer, in order.
    ///
    /// The first picture that the tray refuses stops the batch: the user sees
    /// why and the pictures that fit stay staged.
    pub(crate) fn stage_images(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.store.selected_chat_id.is_none() {
            self.store.toast_error = Some(i18n::t("Choose a conversation before sending").into());
            return;
        }
        if self.store.connection != ConnectionState::Connected {
            self.store.toast_error = Some(i18n::t("Reconnect to WhatsApp before sending").into());
            return;
        }
        // The toast of the batch is the first picture that the tray refused:
        // the ones that fit stay staged.
        let mut failure = None;
        for path in paths {
            if let Err(error) = self.pending_images.stage(path) {
                failure = Some(error);
                break;
            }
        }
        self.store.toast_error = failure;
        self.refresh_composer_placeholder(window, cx);
    }

    /// Puts the message of the composer out: the pictures of the tray when
    /// there are any, the text otherwise.
    pub(crate) fn submit_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // El campo es el mismo del chat: con el visor de estados abierto, el
        // texto es la respuesta a ese estado y no un mensaje de la
        // conversacion que esta detras.
        if self.status_strip.viewer_open() {
            crate::statuses::reply_to_the_open_status(self, window, cx);
            return;
        }
        if self.pending_images.is_empty() && self.pending_files.is_empty() {
            self.send_text(window, cx);
        } else {
            self.send_pending_attachments(window, cx);
        }
    }

    /// Sends the tray: the pictures first, then the files, with the text of
    /// the composer as the caption of the first one.
    ///
    /// port: the reference sends a batch with one caption. The protocol of the
    /// sidecar sends one media per call and carries the caption inside each
    /// one, so the caption travels with the first item and the rest go
    /// without it.
    pub(crate) fn send_pending_attachments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            self.store.toast_error = Some(i18n::t("Choose a conversation before sending").into());
            return;
        };
        if self.store.connection != ConnectionState::Connected {
            self.store.toast_error = Some(i18n::t("Reconnect to WhatsApp before sending").into());
            return;
        }
        let draft_text = self.composer.read(cx).value().to_string();
        let caption = draft_text.trim().to_string();
        // Every picture is checked before the first one goes out: a refused
        // picture leaves the whole tray in place.
        for image in self.pending_images.images() {
            if let Err(error) = validate_image_message(&image.path, &caption) {
                self.store.toast_error = Some(error);
                return;
            }
        }
        if !caption.is_empty() && caption.len() > MAX_CAPTION_BYTES {
            self.store.toast_error = Some(format!(
                "Caption is too long ({} of {MAX_CAPTION_BYTES} bytes)",
                caption.len()
            ));
            return;
        }
        let images = self.pending_images.take_all();
        let files = self.pending_files.take_all();
        self.store.toast_error = None;
        let reply_to_message_id = self.replying_to_message_id.clone();
        self.mention_picker = None;
        // Delivering the message clears the composing indicator for peers.
        self.typing_signal = None;
        self.clear_active_draft();
        self.composer
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.refresh_composer_placeholder(window, cx);
        let had_images = !images.is_empty();
        for (index, image) in images.into_iter().enumerate() {
            let caption = if index == 0 {
                caption.clone()
            } else {
                String::new()
            };
            let reply_to_message_id = if index == 0 {
                reply_to_message_id.clone()
            } else {
                None
            };
            self.request(
                rpc_request::Request::SendImage(whatfast_protocol::SendImageRequest {
                    client_message_id: Uuid::new_v4().to_string(),
                    chat_id: chat_id.clone(),
                    image_path: image.path.to_string_lossy().into_owned(),
                    caption,
                    reply_to_message_id: reply_to_message_id.clone().unwrap_or_default(),
                    reply_to_chat_id: String::new(),
                    is_zap: false,
                }),
                PendingRequest::SendImage {
                    // port: the same quirk as in `send_text`.
                    chat_id: self.store.selected_chat_id.clone().unwrap_or_default(),
                    draft_text: draft_text.clone(),
                    reply_to_message_id,
                    image_path: image.path.to_string_lossy().into_owned(),
                },
            );
        }
        for (index, file) in files.into_iter().enumerate() {
            let first = !had_images && index == 0;
            let file_path = file.path.to_string_lossy().into_owned();
            report_failed_request(
                &mut self.store,
                self.rpc.request_send_attachment(
                    OutgoingAttachment {
                        client_message_id: Uuid::new_v4().to_string(),
                        chat_id: chat_id.clone(),
                        file_path: file_path.clone(),
                        kind: file.kind,
                        caption: if first {
                            caption.clone()
                        } else {
                            String::new()
                        },
                        reply_to_message_id: if first {
                            reply_to_message_id.clone().unwrap_or_default()
                        } else {
                            String::new()
                        },
                        voice_note: false,
                        reply_to_chat_id: String::new(),
                        is_zap: false,
                    },
                    // A failed send gives the caption and the file back.
                    if first {
                        draft_text.clone()
                    } else {
                        String::new()
                    },
                    if first {
                        reply_to_message_id.clone()
                    } else {
                        None
                    },
                    Some((file_path, file.kind)),
                ),
            );
        }
    }

    /// Devuelve a la bandeja la foto de un envío que falló.
    ///
    /// La foto ya había salido de la bandeja cuando se encoló el pedido. Si el
    /// backend la rechaza o no contesta, el usuario no tiene que buscarla de
    /// nuevo en el disco.
    pub(crate) fn return_failed_image(&mut self, path: &str) {
        if path.is_empty() || !self.pending_images.can_add_more() {
            return;
        }
        if self.pending_images.stage(PathBuf::from(path)).is_ok() {
            self.store.toast_error =
                Some(i18n::t("The photo could not be sent; it is back in the tray").into());
        }
    }

    /// Devuelve a la bandeja el archivo de un envío que falló.
    pub(crate) fn return_failed_file(&mut self, path: &str, kind: AttachmentKind) {
        if path.is_empty() {
            return;
        }
        let _ = self.pending_files.stage(PathBuf::from(path), kind);
    }

    /// Puts the options of one picture of the tray in front.
    pub(crate) fn select_pending_image(&mut self, index: usize, cx: &mut Context<Self>) {
        self.pending_images.select(index);
        cx.notify();
    }

    /// Drops one file of the tray.
    pub(crate) fn remove_pending_file(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_files.remove(index);
        self.refresh_composer_placeholder(window, cx);
    }

    /// Drops one picture of the tray.
    pub(crate) fn remove_pending_image(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_images.remove(index);
        self.refresh_composer_placeholder(window, cx);
    }

    /// Opens the editor over one picture of the tray: the crop and the
    /// rotation, the same options of the reference.
    pub(crate) fn edit_pending_image(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self
            .pending_images
            .get(index)
            .map(|image| image.path.clone())
        else {
            return;
        };
        self.open_media_editor(path, MediaEditorTarget::Chat, window, cx);
    }

    /// The field of the message says what the next message is: the text or
    /// the caption of the pictures of the tray.
    pub(crate) fn refresh_composer_placeholder(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placeholder = if self.pending_images.is_empty() && self.pending_files.is_empty() {
            i18n::t("Type a message")
        } else {
            i18n::t("Add a caption…")
        };
        self.composer.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx)
        });
    }

    /// Re-evaluates the first link of the draft after the user typed.
    ///
    /// A new link arms the debounce; the second sweep asks for the link
    /// that stayed. The same link asks nothing twice, and the link the user
    /// dismissed with the X stays dismissed while it remains in the draft.
    pub(crate) fn refresh_composer_link(&mut self, text: &str) {
        let link = crate::text::first_web_url(text).unwrap_or_default();
        if link == self.composer_link.url {
            self.composer_link.pending_url.clear();
            self.composer_link.pending_since = None;
            return;
        }
        if link.is_empty() || link == self.composer_link.dismissed_url {
            self.composer_link.url.clear();
            self.composer_link.title.clear();
            self.composer_link.description.clear();
            self.composer_link.loading = false;
            self.composer_link.pending_url.clear();
            self.composer_link.pending_since = None;
            return;
        }
        if link != self.composer_link.pending_url {
            self.composer_link.pending_url = link;
        }
        self.composer_link.pending_since = Some(Instant::now());
    }

    /// Asks for the card of the link the typing settled on, if any.
    ///
    /// It rides the sweep of the second: the typing pauses, the second
    /// passes, and the sidecar fetches the page once.
    pub(crate) fn poll_composer_link(&mut self) {
        if self.composer_link.pending_url.is_empty()
            || self.composer_link.pending_url == self.composer_link.url
        {
            return;
        }
        let settled = self
            .composer_link
            .pending_since
            .is_some_and(|since| since.elapsed() >= Self::COMPOSER_LINK_DEBOUNCE);
        if !settled {
            return;
        }
        let link = std::mem::take(&mut self.composer_link.pending_url);
        self.composer_link.pending_since = None;
        self.composer_link.url = link.clone();
        self.composer_link.title.clear();
        self.composer_link.description.clear();
        self.composer_link.loading = true;
        report_failed_request(&mut self.store, self.rpc.request_link_preview(link));
    }

    /// Forgets the card of the draft: the X of the composer hides it, and a
    /// draft without a link has nothing to show.
    pub(crate) fn dismiss_composer_link(&mut self) {
        self.composer_link.dismissed_url = self.composer_link.url.clone();
        if self.composer_link.dismissed_url.is_empty() {
            self.composer_link.dismissed_url = self.composer_link.pending_url.clone();
        }
        self.composer_link.url.clear();
        self.composer_link.title.clear();
        self.composer_link.description.clear();
        self.composer_link.loading = false;
        self.composer_link.pending_url.clear();
        self.composer_link.pending_since = None;
    }

    pub(crate) fn choose_sticker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            return;
        };
        if self.store.connection != ConnectionState::Connected || self.sticker_preparing {
            return;
        }
        let reply_to_message_id = self.replying_to_message_id.clone();
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(i18n::t("Choose an image to turn into a sticker").into()),
        });
        let view = cx.entity();
        cx.spawn_in(window, async move |_, window| {
            let path = selected.await.ok()?.ok()??.into_iter().next()?;
            window
                .update(|_, cx| {
                    view.update(cx, |this, cx| {
                        this.sticker_preparing = true;
                        this.store.toast_error = None;
                        cx.notify();
                    })
                })
                .ok()?;
            let prepared = smol::unblock(move || sticker::prepare(&path)).await;
            window
                .update(|_, cx| {
                    view.update(cx, |this, cx| {
                        this.sticker_preparing = false;
                        match prepared {
                            Ok(prepared) => this.send_sticker(
                                prepared,
                                chat_id.clone(),
                                reply_to_message_id.clone(),
                            ),
                            Err(error) => this.store.toast_error = Some(error),
                        }
                        cx.notify();
                    })
                })
                .ok()
        })
        .detach();
    }

    pub(crate) fn send_sticker(
        &mut self,
        prepared: sticker::PreparedSticker,
        chat_id: String,
        reply_to_message_id: Option<String>,
    ) {
        if self.store.connection != ConnectionState::Connected {
            self.store.toast_error = Some(i18n::t("Reconnect to WhatsApp before sending").into());
            return;
        }
        self.store.toast_error = None;
        self.request(
            rpc_request::Request::SendSticker(whatfast_protocol::SendStickerRequest {
                client_message_id: Uuid::new_v4().to_string(),
                chat_id: chat_id.clone(),
                webp_data: prepared.webp_data,
                reply_to_message_id: reply_to_message_id.clone().unwrap_or_default(),
                reply_to_chat_id: String::new(),
            }),
            PendingRequest::SendSticker,
        );
        if let Some(draft) = self.chat_drafts.get_mut(&chat_id) {
            draft.reply_to_message_id = None;
            if draft.is_empty() {
                self.chat_drafts.remove(&chat_id);
            }
            self.drafts_dirty = true;
        }
        if self.store.selected_chat_id.as_deref() == Some(chat_id.as_str())
            && self.replying_to_message_id == reply_to_message_id
        {
            self.replying_to_message_id = None;
        }
    }

    pub(crate) fn send_trimmed_video(
        &mut self,
        path: PathBuf,
        start_seconds: f64,
        duration_seconds: Option<f64>,
        caption: String,
    ) {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("mp4");
        let destination = whatfast_model::paths::data_dir()
            .join("trimmed")
            .join(format!("{}.{ext}", uuid::Uuid::new_v4()));
        if let Some(parent) = destination.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match crate::video::trim_video(&path, &destination, start_seconds, duration_seconds) {
            Ok(()) => {
                self.send_attachment(
                    destination,
                    whatfast_protocol::AttachmentKind::Video,
                    caption,
                    false,
                );
            }
            Err(err) => {
                self.store.toast_error = Some(err);
            }
        }
    }

    /// Sends a file that is not an image.
    pub(crate) fn send_attachment(
        &mut self,
        path: PathBuf,
        kind: AttachmentKind,
        caption: String,
        voice_note: bool,
    ) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            self.store.toast_error = Some(i18n::t("Choose a conversation before sending").into());
            return;
        };
        self.send_attachment_to(chat_id, path, kind, caption, voice_note);
    }

    /// Sends the note that the microphone finished coding to the conversation
    /// where it started, not to the one that happens to be open now.
    pub(crate) fn send_voice_note(&mut self, chat_id: String, path: PathBuf) {
        self.send_attachment_to(chat_id, path, AttachmentKind::Audio, String::new(), true);
    }

    /// Puts the files the user dropped into the tray of the composer.
    ///
    /// Nothing goes out here: every file waits for the send button with its
    /// name and size in front, the field takes the caption, and a card says
    /// that the drop landed. The reference does the same with a dropped file.
    pub(crate) fn handle_dropped_paths(
        &mut self,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            self.store.toast_error = Some(i18n::t("Choose a conversation before sending").into());
            return;
        };
        if self.store.connection != ConnectionState::Connected {
            self.store.toast_error = Some(i18n::t("Reconnect to WhatsApp before sending").into());
            return;
        }
        let mut landed: Vec<(String, u64)> = Vec::new();
        for raw in paths {
            let s = raw.to_string_lossy();
            let resolved = if let Some(stripped) = s.strip_prefix("file:///") {
                #[cfg(windows)]
                {
                    PathBuf::from(stripped.replace('/', "\\"))
                }
                #[cfg(not(windows))]
                {
                    PathBuf::from(format!("/{stripped}"))
                }
            } else if let Some(stripped) = s.strip_prefix("file://") {
                PathBuf::from(stripped)
            } else {
                raw.clone()
            };
            if !resolved.is_file() {
                continue;
            }
            let ext = resolved
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();
            if matches!(
                ext.as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
            ) {
                if let Err(err) = self.pending_images.stage(resolved.clone()) {
                    self.store.toast_error = Some(err);
                } else {
                    let draft = self.chat_drafts.entry(chat_id.clone()).or_default();
                    draft.pending_attachment_paths.push(resolved.clone());
                    self.drafts_dirty = true;
                    landed.push(crate::composer_attachments::file_label(&resolved));
                }
            } else {
                let kind = if matches!(ext.as_str(), "mp4" | "mkv" | "mov" | "webm" | "avi") {
                    AttachmentKind::Video
                } else if matches!(ext.as_str(), "mp3" | "ogg" | "opus" | "wav" | "m4a") {
                    AttachmentKind::Audio
                } else {
                    AttachmentKind::Document
                };
                match self.pending_files.stage(resolved.clone(), kind) {
                    Ok(()) => {
                        let draft = self.chat_drafts.entry(chat_id.clone()).or_default();
                        draft.pending_attachment_paths.push(resolved.clone());
                        self.drafts_dirty = true;
                        landed.push(crate::composer_attachments::file_label(&resolved));
                    }
                    Err(err) => self.store.toast_error = Some(err),
                }
            }
        }
        if !landed.is_empty() {
            self.show_drop_flash(landed, window, cx);
        }
        self.refresh_composer_placeholder(window, cx);
        cx.notify();
    }

    /// Shows the card of the drop for a moment, then takes it away.
    pub(crate) fn show_drop_flash(
        &mut self,
        files: Vec<(String, u64)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drop_flash_serial = self.drop_flash_serial.wrapping_add(1);
        let serial = self.drop_flash_serial;
        self.drop_flash = Some(DropFlash { files, serial });
        let view = cx.entity();
        cx.spawn_in(window, async move |_, window| {
            Timer::after(DROP_FLASH_DURATION + Duration::from_millis(120)).await;
            window
                .update(|_, cx| {
                    view.update(cx, |this, cx| {
                        if this
                            .drop_flash
                            .as_ref()
                            .is_some_and(|flash| flash.serial == serial)
                        {
                            this.drop_flash = None;
                            cx.notify();
                        }
                    })
                })
                .ok()
        })
        .detach();
    }

    pub(crate) fn send_attachment_to(
        &mut self,
        chat_id: String,
        path: PathBuf,
        kind: AttachmentKind,
        caption: String,
        voice_note: bool,
    ) {
        if self.store.connection != ConnectionState::Connected {
            self.store.toast_error = Some(i18n::t("Reconnect to WhatsApp before sending").into());
            return;
        }
        // A file answers the message the composer was quoting, like a text
        // does. Without this the reply bar stayed on and the quote was lost.
        let reply_to_message_id =
            if self.store.selected_chat_id.as_deref() == Some(chat_id.as_str()) {
                self.replying_to_message_id.clone()
            } else {
                None
            };
        self.store.toast_error = None;
        report_failed_request(
            &mut self.store,
            self.rpc.request_send_attachment(
                OutgoingAttachment {
                    client_message_id: Uuid::new_v4().to_string(),
                    chat_id: chat_id.clone(),
                    file_path: path.to_string_lossy().into_owned(),
                    kind,
                    caption,
                    reply_to_message_id: reply_to_message_id.clone().unwrap_or_default(),
                    voice_note,
                    reply_to_chat_id: String::new(),
                    is_zap: false,
                },
                // The file did not wait in the tray: there is no text nor
                // tray entry to give back when the send fails.
                String::new(),
                None,
                None,
            ),
        );
        if let Some(draft) = self.chat_drafts.get_mut(&chat_id) {
            draft.reply_to_message_id = None;
            if draft.is_empty() {
                self.chat_drafts.remove(&chat_id);
            }
            self.drafts_dirty = true;
        }
        if self.store.selected_chat_id.as_deref() == Some(chat_id.as_str())
            && self.replying_to_message_id == reply_to_message_id
        {
            self.replying_to_message_id = None;
        }
    }

    /// Opens the microphone and starts keeping the note.
    pub(crate) fn start_voice_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.recording.is_some() {
            return;
        }
        if self.store.connection != ConnectionState::Connected {
            self.store.toast_error = Some(i18n::t("Reconnect to WhatsApp before sending").into());
            cx.notify();
            return;
        }
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            self.store.toast_error = Some(i18n::t("Choose a conversation before sending").into());
            cx.notify();
            return;
        };
        self.store.toast_error = None;
        self.recorder.start();
        self.recording = Some(RecordingState {
            started: Instant::now(),
            finishing: false,
            chat_id,
            discarded: false,
            paused: false,
            paused_at: None,
            paused_total: Duration::ZERO,
            levels: Vec::new(),
        });
        self.start_recording_tick(window, cx);
        cx.notify();
    }

    /// Pauses the capture: the clock stops and the wave stays still.
    pub(crate) fn pause_voice_recording(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.recording.as_mut() else {
            return;
        };
        if state.paused || state.finishing {
            return;
        }
        state.paused = true;
        state.paused_at = Some(Instant::now());
        self.recorder.pause();
        cx.notify();
    }

    /// Goes on with the capture after a pause.
    pub(crate) fn resume_voice_recording(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.recording.as_mut() else {
            return;
        };
        if !state.paused || state.finishing {
            return;
        }
        if let Some(paused_at) = state.paused_at.take() {
            state.paused_total += paused_at.elapsed();
        }
        state.paused = false;
        self.recorder.resume();
        cx.notify();
    }

    /// Closes the microphone and codes the note.
    pub(crate) fn stop_voice_recording(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.recording.as_mut() else {
            return;
        };
        if state.finishing {
            return;
        }
        state.finishing = true;
        self.recorder.stop();
        cx.notify();
    }

    /// Throws the note away without sending it.
    pub(crate) fn cancel_voice_recording(&mut self, cx: &mut Context<Self>) {
        self.discard_voice_recording();
        cx.notify();
    }

    /// Marks the note as thrown away and closes the microphone. The state
    /// stays until the thread answers, so a `Finished` that was already on
    /// its way still finds the file and deletes it instead of sending it.
    pub(crate) fn discard_voice_recording(&mut self) {
        let Some(state) = self.recording.as_mut() else {
            return;
        };
        if state.discarded {
            return;
        }
        state.discarded = true;
        self.recorder.cancel();
    }

    /// Reads what the thread of the microphone says and counts the clock.
    pub(crate) fn tick_recording(&mut self, cx: &mut Context<Self>) {
        let generation = self.recorder.generation();
        while let Some(event) = self.recorder.try_recv() {
            // A cancelled or failed note can land after the next one started;
            // its events must not clear the state of the new note.
            if event.generation() != generation {
                continue;
            }
            match event {
                RecorderEvent::Started { .. } => {}
                RecorderEvent::Finished { path, duration, .. } => {
                    let state = self.recording.take();
                    let target = note_target(state.as_ref()).map(str::to_owned);
                    match target {
                        Some(chat_id) if duration >= MIN_DURATION_SECONDS => {
                            self.send_voice_note(chat_id, path);
                        }
                        Some(_) => {
                            let _ = std::fs::remove_file(&path);
                            self.store.toast_error =
                                Some(i18n::t("The voice note is too short").into());
                        }
                        // The note was thrown away while it was being coded:
                        // the file is removed and nothing is sent.
                        None => {
                            let _ = std::fs::remove_file(&path);
                        }
                    }
                }
                RecorderEvent::Failed(message, _) => {
                    let discarded = self.recording.as_ref().is_some_and(|state| state.discarded);
                    self.recording = None;
                    if !discarded {
                        self.store.toast_error = Some(message);
                    }
                }
                RecorderEvent::Cancelled { .. } => {
                    self.recording = None;
                }
            }
        }
        // La onda de la pildora: cada tick suma una barra con el pico de las
        // muestras que llegaron desde el tick anterior. La escala de la voz
        // normal queda baja, asi que el pico se estira para que la barra se
        // vea.
        let new_levels = self.recorder.take_levels();
        let peak = new_levels.iter().fold(0f32, |peak, level| peak.max(*level));
        let bar = (peak * 4.0).clamp(0.08, 1.0);
        if let Some(state) = self.recording.as_mut()
            && !state.paused
            && !state.finishing
        {
            if state.levels.len() >= crate::audio::WAVE_BARS {
                state.levels.remove(0);
            }
            state.levels.push(bar);
        }
        // The note of the reference stops on its own at fifteen minutes: the
        // client keeps five, because the samples wait in memory.
        let too_long = self.recording.as_ref().is_some_and(|state| {
            !state.finishing && !state.discarded && state.elapsed_seconds() >= MAX_DURATION_SECONDS
        });
        if too_long {
            self.stop_voice_recording(cx);
        }
        cx.notify();
    }

    /// Starts the tick that counts the recording, once per window.
    pub(crate) fn start_recording_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.recording_tick {
            return;
        }
        self.recording_tick = true;
        let view = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, window| {
            loop {
                Timer::after(Duration::from_millis(100)).await;
                let recording = window.update(|_, cx| {
                    view.update(cx, |this, cx| {
                        this.tick_recording(cx);
                        let recording = this.recording.is_some();
                        if !recording {
                            this.recording_tick = false;
                        }
                        recording
                    })
                });
                match recording {
                    Ok(Ok(true)) => {}
                    _ => break,
                }
            }
        })
        .detach();
    }

    /// Pega la imagen del portapapeles en la bandeja del compositor.
    ///
    /// La foto no sale sola: queda esperando el boton de mandar, con la cruz
    /// para sacarla y el lapiz para recortarla, como en la referencia.
    ///
    /// Devuelve `true` cuando el portapapeles tenia una imagen: el texto
    /// sigue el camino normal del campo de escritura.
    pub(crate) fn paste_image_from_clipboard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        let Some(image) = item.entries.iter().find_map(|entry| match entry {
            gpui::ClipboardEntry::Image(image) => Some(image.clone()),
            _ => None,
        }) else {
            return false;
        };
        if image.bytes.len() as u64 > MAX_IMAGE_BYTES {
            self.store.toast_error = Some(i18n::t("The pasted image is too big").into());
            return true;
        }
        // El portapapeles de Windows entrega el mapa de bits como BMP, que
        // WhatsApp no manda como foto: las demas formas se pasan a PNG.
        let (bytes, extension) = match image.format {
            gpui::ImageFormat::Png => (image.bytes.clone(), "png"),
            gpui::ImageFormat::Jpeg => (image.bytes.clone(), "jpg"),
            gpui::ImageFormat::Gif => (image.bytes.clone(), "gif"),
            gpui::ImageFormat::Webp => (image.bytes.clone(), "webp"),
            _ => {
                let Ok(decoded) = image::load_from_memory(&image.bytes) else {
                    self.store.toast_error =
                        Some(i18n::t("The pasted image could not be read").into());
                    return true;
                };
                let mut png = Vec::new();
                if decoded
                    .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                    .is_err()
                {
                    self.store.toast_error =
                        Some(i18n::t("The pasted image could not be read").into());
                    return true;
                }
                (png, "png")
            }
        };
        // El archivo que pide el backend tiene que existir en el disco: la
        // imagen del portapapeles se guarda en la carpeta temporal.
        let directory = std::env::temp_dir().join("whatfast-pegado");
        if std::fs::create_dir_all(&directory).is_err() {
            self.store.toast_error = Some(i18n::t("The pasted image could not be saved").into());
            return true;
        }
        let path = directory.join(format!("pegado-{}.{}", Uuid::new_v4(), extension));
        if std::fs::write(&path, &bytes).is_err() {
            self.store.toast_error = Some(i18n::t("The pasted image could not be saved").into());
            return true;
        }
        self.stage_images(vec![path], window, cx);
        true
    }

    /// Asks the user for a file and sends it to the open conversation.
    pub(crate) fn choose_attachment(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        kind: AttachmentKind,
    ) {
        if self.store.connection != ConnectionState::Connected
            || self.store.selected_chat_id.is_none()
        {
            return;
        }
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(i18n::t("Choose a file to send").into()),
        });
        let view = cx.entity();
        cx.spawn_in(window, async move |_, window| {
            let path = selected.await.ok()?.ok()??.into_iter().next()?;
            window
                .update(|_, cx| {
                    view.update(cx, |this, cx| {
                        this.send_attachment(path, kind, String::new(), false);
                        cx.notify();
                    })
                })
                .ok()
        })
        .detach();
    }

    /// One tap on a sound sticker: the clip plays from the local cache, or it
    /// is downloaded and plays as soon as it lands.
    ///
    /// The whole sticker answers the tap, like WhatsApp, and the speaker in
    /// the corner is only the visible hint.
    pub(crate) fn tap_sticker_sound(
        &mut self,
        chat_id: &str,
        message_id: &str,
        path: &str,
        cached: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if cached {
            self.toggle_sticker_sound(chat_id, message_id, path, window, cx);
        } else {
            self.request_sticker_sound(chat_id.to_owned(), message_id.to_owned());
            cx.notify();
        }
    }

    /// The user tapped the speaker of a sound sticker: the clip is downloaded
    /// and plays as soon as it lands. A second tap while it downloads does
    /// nothing.
    pub(crate) fn request_sticker_sound(&mut self, chat_id: String, message_id: String) {
        let key = (chat_id.clone(), message_id.clone());
        if !self.sticker_sound_wanted.insert(key.clone()) {
            return;
        }
        let result = self.rpc.request_message_sound(chat_id, message_id);
        if result.is_err() {
            self.sticker_sound_wanted.remove(&key);
            report_failed_request(&mut self.store, result);
        }
    }

    /// Asks the sidecar for the library of stickers.
    pub(crate) fn load_stickers(&mut self) {
        // Una descarga de stickers avisa varias veces mientras avanza. Con un
        // pedido en vuelo, el aviso solo deja la marca: el barrido de un
        // segundo pide la lista nueva una vez por tanda, no una por sticker.
        if self.sticker_library_loading {
            self.sticker_refresh_pending = true;
            return;
        }
        self.sticker_refresh_pending = false;
        self.sticker_library_loading = true;
        report_failed_request(&mut self.store, self.rpc.request_stickers());
    }

    /// Sends one sticker of the library to the open conversation.
    pub(crate) fn send_sticker_from_library(&mut self, sticker_id: String) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            self.store.toast_error = Some(i18n::t("Choose a conversation before sending").into());
            return;
        };
        if self.store.connection != ConnectionState::Connected {
            self.store.toast_error = Some(i18n::t("Reconnect to WhatsApp before sending").into());
            return;
        }
        if sticker_id.trim().is_empty() {
            self.store.toast_error = Some(i18n::t("That sticker is no longer available").into());
            return;
        }
        self.store.toast_error = None;
        report_failed_request(
            &mut self.store,
            self.rpc.request_send_sticker_from_library(
                Uuid::new_v4().to_string(),
                chat_id,
                sticker_id,
            ),
        );
    }

    /// Puts the text of one message in the composer to edit it.
    ///
    /// port: the origin does the same: the draft carries the id of the
    /// message being edited and the composer sends an edit instead of a text.
    pub(crate) fn start_edit(
        &mut self,
        message_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            return;
        };
        let Some(message) = self.store.message(&message_id) else {
            return;
        };
        if !message.from_me || message.revoked {
            return;
        }
        let Some(whatfast_protocol::message::Content::Text(text)) = message.content.as_ref() else {
            return;
        };
        let text = text.text.clone();
        let draft = self.chat_drafts.entry(chat_id.clone()).or_default();
        draft.text = text.clone();
        draft.reply_to_message_id = None;
        draft.mentions.clear();
        draft.editing_message_id = Some(message_id);
        self.drafts_dirty = true;
        self.replying_to_message_id = None;
        self.composer
            .update(cx, |input, cx| input.set_value(text, window, cx));
    }

    /// Drops the edit of a message and empties the composer.
    ///
    /// port: the origin empties the whole draft when the edit is cancelled.
    pub(crate) fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            return;
        };
        self.chat_drafts.remove(&chat_id);
        self.replying_to_message_id = None;
        self.drafts_dirty = true;
        self.composer
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    /// Puts the draft of an edit back where it was, after a failed edit.
    pub(crate) fn restore_failed_edit(
        &mut self,
        chat_id: &str,
        message_id: &str,
        draft_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.restore_draft(
            chat_id,
            ChatDraft {
                text: draft_text.to_owned(),
                reply_to_message_id: None,
                mentions: Vec::new(),
                editing_message_id: Some(message_id.to_owned()),
                ..ChatDraft::default()
            },
            window,
            cx,
        );
    }

    /// Creates one poll in the open conversation.
    pub(crate) fn create_poll(
        &mut self,
        question: String,
        options: Vec<String>,
        selectable_options_count: u32,
    ) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            self.store.toast_error = Some(i18n::t("Choose a conversation before sending").into());
            return;
        };
        if self.store.connection != ConnectionState::Connected {
            self.store.toast_error = Some(i18n::t("Reconnect to WhatsApp before sending").into());
            return;
        }
        self.store.toast_error = None;
        report_failed_request(
            &mut self.store,
            self.rpc.request_create_poll(
                Uuid::new_v4().to_string(),
                chat_id,
                question,
                options,
                selectable_options_count,
            ),
        );
    }

    /// Answers one option of an interactive message of a business bot.
    ///
    /// The button or the row stays where it is: the answer is a message of its
    /// own, quoted onto the one that asked, the way the phone does it.
    pub(crate) fn answer_interactive_option(
        &mut self,
        message_id: &str,
        option: &whatfast_protocol::InteractiveOption,
        button_text: &str,
    ) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            return;
        };
        report_failed_request(
            &mut self.store,
            self.rpc.request_interactive_reply(
                Uuid::new_v4().to_string(),
                chat_id,
                message_id.to_owned(),
                option,
                button_text.to_owned(),
            ),
        );
    }

    /// Votes one poll of the open conversation.
    ///
    /// port: the origin reduces the vote on the message right away and keeps
    /// the generation of the vote, so an old answer does not overwrite a
    /// newer intent of the user.
    pub(crate) fn vote_poll(&mut self, poll_message_id: String, selected_options: Vec<String>) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            return;
        };
        let key = (chat_id.clone(), poll_message_id.clone());
        let generation = {
            let entry = self.poll_vote_generations.entry(key.clone()).or_insert(0);
            *entry = entry.wrapping_add(1);
            *entry
        };
        let Some(previous) =
            self.store
                .apply_poll_vote(&chat_id, &poll_message_id, &selected_options)
        else {
            return;
        };
        self.pending_poll_votes.insert(key, (generation, previous));
        report_failed_request(
            &mut self.store,
            self.rpc
                .request_vote_poll(chat_id, poll_message_id, selected_options, generation),
        );
    }

    /// Puts the poll of one message back where it was, after a failed vote.
    pub(crate) fn rollback_poll_vote(
        &mut self,
        chat_id: &str,
        poll_message_id: &str,
        generation: u64,
    ) {
        let key = (chat_id.to_owned(), poll_message_id.to_owned());
        if self.poll_vote_generations.get(&key).copied() != Some(generation) {
            // A newer vote is in flight: its intent is the one that counts.
            return;
        }
        let Some((_, previous)) = self.pending_poll_votes.remove(&key) else {
            return;
        };
        self.store
            .restore_poll_content(chat_id, poll_message_id, previous);
    }

    /// Puts the pending vote of one message back into a snapshot of the
    /// poll, so an unsolicited snapshot does not overwrite the intent of the
    /// user.
    ///
    /// port: `preservePendingPollIntent` in `tauri/src/lib/polls.ts`.
    pub(crate) fn preserve_pending_poll_intent(&self, message: &mut whatfast_protocol::Message) {
        let key = (message.chat_id.clone(), message.id.clone());
        let Some((_, pending)) = self.pending_poll_votes.get(&key) else {
            return;
        };
        if !matches!(
            message.content,
            Some(whatfast_protocol::message::Content::Poll(_))
        ) {
            return;
        }
        message.content = Some(whatfast_protocol::message::Content::Poll(pending.clone()));
    }

    /// Opens the form of a poll.
    pub(crate) fn open_poll_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.selected_chat_id.is_none() {
            self.store.toast_error = Some(i18n::t("Choose a conversation before sending").into());
            return;
        }
        let view = cx.entity();
        let composer = cx.new(|cx| {
            PollComposer::new(window, cx).on_action(move |action, window, cx| {
                view.update(cx, |this, cx| {
                    this.on_poll_action(action, window, cx);
                    cx.notify();
                });
            })
        });
        self.poll_composer = Some(composer);
    }

    /// Answers the form of the poll.
    pub(crate) fn on_poll_action(
        &mut self,
        action: PollAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.poll_composer = None;
        match action {
            PollAction::Create {
                question,
                options,
                selectable_options_count,
            } => {
                self.create_poll(question, options, selectable_options_count);
            }
            PollAction::Cancel => {}
        }
        let _ = (window, cx);
    }

    /// Answers the button of the clip.
    pub(crate) fn on_attachment_action(
        &mut self,
        action: AttachmentAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            AttachmentAction::Send { path, kind } => {
                self.send_attachment(path, kind, String::new(), false);
            }
            AttachmentAction::Open { path } => {
                let url = format!("file:///{}", path.to_string_lossy().replace('\\', "/"));
                cx.open_url(&url);
            }
            AttachmentAction::Saved { path } => {
                self.store.toast_error = None;
                let _ = path;
            }
            AttachmentAction::SaveFailed { message } => {
                self.store.toast_error = Some(message);
            }
            AttachmentAction::Failed { message } => {
                self.store.toast_error = Some(message);
            }
            AttachmentAction::Photo => {
                self.choose_image(window, cx);
            }
            AttachmentAction::Poll => {
                self.open_poll_composer(window, cx);
            }
            AttachmentAction::Sticker => {
                self.toggle_sticker_tray(cx);
            }
            AttachmentAction::MakeSticker => {
                self.choose_sticker(window, cx);
            }
            AttachmentAction::Contact => {
                self.open_share_contact_picker(window, cx);
            }
            AttachmentAction::Zap => {
                self.open_zap_composer(window, cx);
            }
        }
        let _ = window;
    }

    /// Opens or closes the tray of the stickers.
    pub(crate) fn toggle_sticker_tray(&mut self, cx: &mut Context<Self>) {
        // El panel del compositor: la pestana de los stickers.
        if self.sticker_tray_open && self.panel_tab == PanelTab::Sticker {
            self.sticker_tray_open = false;
        } else {
            self.panel_tab = PanelTab::Sticker;
            if !matches!(self.emoji_target, Some(EmojiTarget::Reaction { .. })) {
                self.emoji_target = None;
            }
            self.sticker_tray_open = true;
            self.load_stickers();
        }
        cx.notify();
    }

    /// Opens the editor of a picture over the conversation.
    pub(crate) fn open_media_editor(
        &mut self,
        path: PathBuf,
        target: MediaEditorTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.media_editor = None;
        self.media_editor_target = target;
        let editor = cx.new(|cx| MediaEditor::new(&path, window, cx));
        let subscription = cx.subscribe_in(&editor, window, move |this, _, event, window, cx| {
            match event {
                MediaEditorEvent::Applied(edits) => {
                    this.media_editor = None;
                    match this.media_editor_target {
                        MediaEditorTarget::Chat => {
                            for edit in edits {
                                this.stage_edited_picture(edit.clone(), window, cx);
                            }
                        }
                        MediaEditorTarget::Status => {
                            for edit in edits {
                                this.publish_edited_status(edit.clone(), window, cx);
                            }
                        }
                    }
                }
                MediaEditorEvent::SendSticker(webp_data) => {
                    this.media_editor = None;
                    if let Some(chat_id) = this.store.selected_chat_id.clone() {
                        this.send_sticker(
                            sticker::PreparedSticker {
                                webp_data: webp_data.clone(),
                            },
                            chat_id,
                            None,
                        );
                    } else {
                        this.store.toast_error =
                            Some(i18n::t("Choose a conversation before sending").into());
                    }
                }
                MediaEditorEvent::Cancelled => {
                    this.media_editor = None;
                }
            }
            cx.notify();
        });
        self.media_editor_subscription = Some(subscription);
        self.media_editor = Some(editor);
        self.sync_shell(cx);
    }

    /// Writes the picture the user edited and puts it back in the tray, in
    /// the place of the picture it came from.
    ///
    /// The edited picture does not go out on its own: the tray keeps it until
    /// the user presses send.
    pub(crate) fn stage_edited_picture(
        &mut self,
        edit: crate::media_editor::MediaEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.store.selected_chat_id.is_none() {
            return;
        }
        let source = edit.path.clone();
        let extension = source
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("png")
            .to_owned();
        let destination = whatfast_model::paths::data_dir()
            .join("edited")
            .join(format!("{}.{extension}", uuid::Uuid::new_v4()));
        let parent = destination
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .to_path_buf();
        // Decoding, rotating, cropping and encoding a twelve-megapixel photo
        // takes hundreds of milliseconds: the pixels travel in the background
        // so the window keeps painting while the edit is written.
        let task_edit = edit.clone();
        let edited = cx.background_spawn(async move {
            std::fs::create_dir_all(parent)
                .map_err(|error| error.to_string())
                .and_then(|()| crate::media_editor::apply_media_edit(&task_edit, &destination))?;
            Ok::<std::path::PathBuf, String>(destination)
        });
        let view = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, window| {
            let prepared = edited.await;
            window
                .update(|window, cx| {
                    view.update(cx, |this, cx| {
                        match prepared {
                            Ok(destination) => {
                                // The editor was opened over a picture of the
                                // tray: the edited one takes its place, with
                                // the options and the caption already chosen.
                                if !this.pending_images.replace(&source, destination.clone()) {
                                    this.stage_images(vec![destination], window, cx);
                                } else {
                                    this.refresh_composer_placeholder(window, cx);
                                }
                            }
                            Err(error) => this.store.toast_error = Some(error),
                        }
                        cx.notify();
                    })
                    .ok()
                })
                .ok()
        })
        .detach();
    }
}
