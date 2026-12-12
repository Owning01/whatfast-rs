//! Mover la ventana: chats, busqueda, pestanas, seleccion y menu de un mensaje.

use super::*;

impl Whatfast {
    /// Sends a request to the backend, or shows the fatal screen when the
    /// request could not even be queued.
    pub(crate) fn request(
        &mut self,
        request: rpc_request::Request,
        pending: PendingRequest,
    ) -> bool {
        let sent = self.rpc.send(request, pending);
        let queued = sent.is_ok();
        report_failed_request(&mut self.store, sent);
        queued
    }

    /// Abre la conversacion de un enlace de WhatsApp que llego de afuera.
    ///
    /// El barrido de un segundo lo busca: el enlace del arranque ya espera en
    /// memoria, y el que deja una segunda instancia se lee del perfil. La
    /// conversacion espera a que la cuenta este conectada, y cuando la lista
    /// todavia no la conoce, se le pide al sidecar que la abra.
    pub(crate) fn poll_pending_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_link_check_at.elapsed() >= LINK_CHECK {
            self.pending_link_check_at = Instant::now();
            if self.pending_link.is_none()
                && let Some(raw) = crate::deeplink::take_pending()
                && let Some(link) = crate::deeplink::parse(&raw)
            {
                self.pending_link = Some(link);
                self.pending_link_at = None;
            }
        }
        let Some(link) = self.pending_link.clone() else {
            return;
        };
        // La pantalla del PIN tapa la aplicacion: el enlace espera detras.
        if self.locked || self.store.connection != ConnectionState::Connected {
            return;
        }
        match link.kind {
            // Abrir la conversacion del numero, con su texto en el borrador.
            crate::deeplink::LinkKind::Chat => {
                if let Some(chat_id) = self.chat_of_phone(&link.phone) {
                    self.pending_link = None;
                    self.pending_link_at = None;
                    self.apply_link_draft(&chat_id, &link.text);
                    self.open_chat(chat_id, window, cx);
                    return;
                }
                if self
                    .pending_link_at
                    .is_none_or(|at| at.elapsed() >= LINK_OPEN_RETRY)
                {
                    self.pending_link_at = Some(Instant::now());
                    self.request(
                        rpc_request::Request::OpenContact(whatfast_protocol::OpenContactRequest {
                            contact_jid: format!("{}@s.whatsapp.net", link.phone),
                        }),
                        PendingRequest::OpenContact,
                    );
                }
            }
            // Repartir el texto: el usuario elige el chat en el selector.
            crate::deeplink::LinkKind::Share => {
                if self.forward_picker.is_some() {
                    return;
                }
                self.pending_link = None;
                self.pending_link_at = None;
                self.open_share_picker(link.text, window, cx);
            }
            // El backend todavia no se une a grupos ni resuelve canales:
            // se avisa en vez de abrir cualquier otra cosa.
            crate::deeplink::LinkKind::GroupInvite => {
                self.pending_link = None;
                self.pending_link_at = None;
                report_failed_request(
                    &mut self.store,
                    self.rpc.request_join_group(link.code.clone()),
                );
            }
            // El enlace de un canal suscribe la cuenta y abre el canal en
            // el panel de novedades, como el boton de seguir de WhatsApp.
            crate::deeplink::LinkKind::Channel => {
                self.pending_link = None;
                self.pending_link_at = None;
                self.subscribe_newsletter(link.code.clone());
            }
            crate::deeplink::LinkKind::Resolve => {
                self.pending_link = None;
                self.pending_link_at = None;
                self.store.toast_error =
                    Some(i18n::t("This WhatsApp link cannot be opened yet").into());
            }
        }
    }

    /// Abre la conversacion directa de un numero: la tarjeta de un
    /// contacto que llega en un mensaje lleva a su chat, como en WhatsApp
    /// Web.
    pub(crate) fn open_phone_chat(
        &mut self,
        phone: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_link = Some(crate::deeplink::Link {
            kind: crate::deeplink::LinkKind::Chat,
            phone,
            text: String::new(),
            code: String::new(),
        });
        self.pending_link_at = None;
        self.poll_pending_link(window, cx);
    }

    /// La conversacion directa de un numero, cuando la lista ya la conoce.
    pub(crate) fn chat_of_phone(&self, phone: &str) -> Option<String> {
        self.store
            .chats
            .iter()
            .find(|chat| phone_of_chat(&chat.id) == Some(phone))
            .map(|chat| chat.id.clone())
    }

    /// Deja el texto del enlace en el compositor de la conversacion.
    ///
    /// Un borrador que ya estaba no se pisa: lo que el usuario escribio vale
    /// mas que lo que trajo la web.
    pub(crate) fn apply_link_draft(&mut self, chat_id: &str, text: &str) {
        if text.is_empty() {
            return;
        }
        let draft = self.chat_drafts.entry(chat_id.to_owned()).or_default();
        if draft.text.is_empty() {
            draft.text = text.to_owned();
            self.drafts_dirty = true;
        }
    }

    pub(crate) fn set_chat_search_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.chat_search_query = query.clone();
        let query_lower = query.trim().to_lowercase();
        if query_lower.is_empty() {
            self.chat_search_matches.clear();
            self.chat_search_current = 0;
            self.search_target_message_id = None;
            cx.notify();
            return;
        }
        let matches: Vec<String> = self
            .store
            .messages
            .iter()
            .filter(|m| {
                crate::attachments::bubble_text(m)
                    .to_lowercase()
                    .contains(&query_lower)
            })
            .map(|m| m.id.clone())
            .collect();
        self.chat_search_matches = matches;
        if !self.chat_search_matches.is_empty() {
            self.chat_search_current = 1;
            let target_id = self.chat_search_matches[0].clone();
            self.scroll_to_message(&target_id);
            self.search_target_message_id = Some(target_id);
        } else {
            self.chat_search_current = 0;
            self.search_target_message_id = None;
        }
        cx.notify();
    }

    pub(crate) fn chat_search_next(&mut self, cx: &mut Context<Self>) {
        if self.chat_search_matches.is_empty() {
            return;
        }
        if self.chat_search_current >= self.chat_search_matches.len() {
            self.chat_search_current = 1;
        } else {
            self.chat_search_current += 1;
        }
        let target_id = self.chat_search_matches[self.chat_search_current - 1].clone();
        self.scroll_to_message(&target_id);
        self.search_target_message_id = Some(target_id);
        cx.notify();
    }

    pub(crate) fn chat_search_prev(&mut self, cx: &mut Context<Self>) {
        if self.chat_search_matches.is_empty() {
            return;
        }
        if self.chat_search_current <= 1 {
            self.chat_search_current = self.chat_search_matches.len();
        } else {
            self.chat_search_current -= 1;
        }
        let target_id = self.chat_search_matches[self.chat_search_current - 1].clone();
        self.scroll_to_message(&target_id);
        self.search_target_message_id = Some(target_id);
        cx.notify();
    }

    pub(crate) fn close_chat_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chat_search_open = false;
        self.chat_search_query.clear();
        self.chat_search_matches.clear();
        self.chat_search_current = 0;
        self.search_target_message_id = None;
        self.chat_search_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    pub(crate) fn set_search_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.search_query = query;
        self.search_generation = self.search_generation.wrapping_add(1);
        self.search_results = SearchResults::default();
        self.search_highlighted = 0;
        self.search_error = None;
        self.stop_smooth_scroll(ScrollSurface::Search);
        self.search_scroll.scroll_to_item(0, ScrollStrategy::Top);
        let trimmed = self.search_query.trim().to_owned();
        let generation = self.search_generation;
        if trimmed.chars().count() < 2 {
            cx.notify();
            return;
        }
        cx.spawn(async move |this, cx| {
            Timer::after(Duration::from_millis(150)).await;
            let _ = this.update(cx, |this, cx| {
                if this.search_generation != generation || this.search_query.trim() != trimmed {
                    return;
                }
                this.request(
                    rpc_request::Request::SearchLocal(whatfast_protocol::SearchLocalRequest {
                        query: trimmed.clone(),
                    }),
                    PendingRequest::Search {
                        query: trimmed,
                        generation,
                    },
                );
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.screen != Screen::Chats {
            return;
        }
        if self.store.selected_chat_id.is_some() {
            self.chat_search_open = true;
            self.chat_search_input
                .update(cx, |input, cx| input.focus(window, cx));
            cx.notify();
            return;
        }
        self.sidebar_view = SidebarView::Chats;
        self.chat_switcher = None;
        self.reaction_details = None;
        self.image_viewer = None;
        self.chat_info = None;
        self.search_input
            .update(cx, |input, cx| input.focus(window, cx));
    }

    pub(crate) fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_generation = self.search_generation.wrapping_add(1);
        self.search_query.clear();
        self.search_results = SearchResults::default();
        self.search_highlighted = 0;
        self.search_error = None;
        self.stop_smooth_scroll(ScrollSurface::Search);
        self.search_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.search_input
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    pub(crate) fn move_search_selection(&mut self, reverse: bool) {
        let count = self.search_results.len();
        if count == 0 {
            self.search_highlighted = 0;
        } else if reverse {
            self.search_highlighted = self.search_highlighted.checked_sub(1).unwrap_or(count - 1);
        } else {
            self.search_highlighted = (self.search_highlighted + 1) % count;
        }
        if let Some(row_index) = self
            .search_results
            .row_index_for_result(self.search_highlighted)
        {
            self.stop_smooth_scroll(ScrollSurface::Search);
            self.search_scroll
                .scroll_to_item(row_index, ScrollStrategy::Center);
        }
    }

    pub(crate) fn activate_search_result(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.search_results.target(self.search_highlighted) else {
            return;
        };
        match target {
            SearchTarget::Contact(contact_jid) => {
                self.request(
                    rpc_request::Request::OpenContact(whatfast_protocol::OpenContactRequest {
                        contact_jid: contact_jid.clone(),
                    }),
                    PendingRequest::OpenContact,
                );
            }
            SearchTarget::Group(chat) => {
                let chat_id = chat.id.clone();
                self.store.upsert_chat(chat);
                self.clear_search(window, cx);
                self.open_chat(chat_id, window, cx);
            }
            SearchTarget::Message {
                chat,
                chat_id,
                message_id,
            } => {
                if let Some(chat) = chat {
                    self.store.upsert_chat(chat);
                }
                self.clear_search(window, cx);
                self.message_generation = self.message_generation.wrapping_add(1);
                self.store.select_chat(chat_id.clone());
                self.show_chat_in_the_column(&chat_id);
                record_recent_chat(&mut self.recent_chat_ids, &chat_id);
                let draft = self.chat_drafts.get(&chat_id).cloned().unwrap_or_default();
                self.replying_to_message_id = draft.reply_to_message_id;
                self.composer.update(cx, |input, cx| {
                    input.set_value(draft.text, window, cx);
                    input.focus(window, cx);
                });
                self.emoji_target = None;
                self.reaction_details = None;
                self.image_viewer = None;
                self.scroll_to_bottom_generation = None;
                self.pending_top_scroll_id = None;
                self.newer_load_failed = false;
                self.image_download_attempted.clear();
                self.image_failures.clear();
                self.search_target_message_id = Some(message_id.clone());
                self.request(
                    rpc_request::Request::ListMessagesAround(
                        whatfast_protocol::ListMessagesAroundRequest {
                            chat_id: chat_id.clone(),
                            message_id: message_id.clone(),
                        },
                    ),
                    PendingRequest::MessagesAround {
                        chat_id,
                        message_id,
                        generation: self.message_generation,
                    },
                );
            }
        }
        cx.notify();
    }

    pub(crate) fn load_chats(&mut self, cursor: String) {
        if self.rpc.pending_requests().any(|pending| {
            matches!(pending, PendingRequest::Chats { cursor: pending_cursor } if pending_cursor == &cursor)
        }) {
            return;
        }
        self.request(
            rpc_request::Request::ListChats(whatfast_protocol::ListChatsRequest {
                cursor: cursor.clone(),
                limit: CHAT_PAGE_SIZE,
            }),
            PendingRequest::Chats { cursor },
        );
    }

    pub(crate) fn scroll_to_message(&mut self, message_id: &str) {
        // `scroll_to_item` cuenta filas de la lista virtual, no mensajes: una
        // foto dentro de un album de tres o mas esta en la fila del album.
        if let Some(index) =
            crate::render::display_index_for_message(&self.store.messages, message_id)
        {
            self.stop_smooth_scroll(ScrollSurface::Messages);
            self.message_scroll
                .scroll_to_item(index, ScrollStrategy::Center);
        }
    }

    /// Changes the filter of the column of chats.
    ///
    /// port: `setFilter` of the origin (`tauri/src/state/app.ts`): the filter
    /// is part of the state of the sidebar, and the channels are asked for
    /// when the filter of the channels is picked.
    pub(crate) fn set_chat_filter(
        &mut self,
        filter: ChatFilter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.store.chat_filter() == filter {
            return;
        }
        self.store.set_chat_filter(filter);
        self.message_generation = self.message_generation.wrapping_add(1);
        self.store.selected_chat_id = None;
        self.emoji_target = None;
        self.reaction_details = None;
        self.image_viewer = None;
        self.replying_to_message_id = None;
        self.chat_switcher = None;
        self.chat_info = None;
        // This unmounts the composer (and emoji popup); if either held focus
        // the root would fall off the key dispatch path, deadening shortcuts.
        // The sidebar search input is the only input that survives the toggle.
        if !self
            .search_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            self.focus_handle.focus(window, cx);
        }
    }

    /// Marks a conversation as a favorite, or takes the mark away.
    ///
    /// port: `toggleFavorite` of the origin (`tauri/src/state/app.ts`): the
    /// mark belongs to the profile, so it is written to the file of the
    /// profile and not to the sidecar.
    pub(crate) fn toggle_favorite(&mut self, chat_id: String, cx: &mut Context<Self>) {
        self.store.toggle_favorite(&chat_id);
        if let Err(error) = favorites::save_favorites(self.store.favorite_chat_ids()) {
            self.store.toast_error = Some(i18n::t_args(
                "Could not save the favorites: {error}",
                &[("error", &error.to_string())],
            ));
        }
        cx.notify();
    }

    /// Opens the menu of a row of the list of conversations.
    ///
    /// port: the `contextmenu` of the origin opens the menu of the
    /// conversation under the pointer, where the pointer is.
    pub(crate) fn open_chat_context_menu(
        &mut self,
        chat_id: String,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.chat_context_menu = Some(ChatContextMenu { chat_id, position });
        cx.notify();
    }

    /// Closes the menu of a row of the list of conversations.
    pub(crate) fn close_chat_context_menu(&mut self, cx: &mut Context<Self>) {
        self.chat_context_menu = None;
        cx.notify();
    }

    /// Opens the card of a member of a group, where the header of a message is.
    pub(crate) fn open_participant_menu(&mut self, menu: ParticipantMenu, cx: &mut Context<Self>) {
        self.participant_menu = Some(menu);
        cx.notify();
    }

    /// Closes the card of a member of a group.
    pub(crate) fn close_participant_menu(&mut self, cx: &mut Context<Self>) {
        self.participant_menu = None;
        cx.notify();
    }

    /// The direct conversation of a member of a group, if the profile has one.
    ///
    /// The member may be written with a lid while the conversation is keyed by
    /// the phone number: the number the message carries closes the gap.
    pub(crate) fn direct_chat_for_participant(
        &self,
        participant_id: &str,
        phone_number: &str,
    ) -> Option<String> {
        let digits = |value: &str| {
            value
                .split('@')
                .next()
                .unwrap_or("")
                .chars()
                .filter(char::is_ascii_digit)
                .collect::<String>()
        };
        let member = digits(participant_id);
        let phone = digits(phone_number);
        self.store
            .chats
            .iter()
            .find(|chat| {
                if chat.kind() == whatfast_protocol::ChatKind::Group {
                    return false;
                }
                let jid = digits(&chat.transport_jid);
                let id = digits(&chat.id);
                chat.transport_jid == participant_id
                    || (!member.is_empty() && (jid == member || id == member))
                    || (!phone.is_empty() && (jid == phone || id == phone))
            })
            .map(|chat| chat.id.clone())
    }

    /// Writes to the member of the card in the direct conversation.
    pub(crate) fn message_participant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.participant_menu.take() else {
            return;
        };
        let contact_jid = participant_contact_jid(&menu.participant_id, &menu.phone_number);
        if contact_jid.is_empty() {
            self.store.toast_error =
                Some(i18n::t("This member is not in your conversations yet").into());
            cx.notify();
            return;
        }
        match self.direct_chat_for_participant(&menu.participant_id, &menu.phone_number) {
            Some(chat_id) => self.open_chat(chat_id, window, cx),
            None => {
                // Sin conversacion guardada, el sidecar abre la del jid y
                // crea la que falte.
                self.request(
                    rpc_request::Request::OpenContact(whatfast_protocol::OpenContactRequest {
                        contact_jid,
                    }),
                    PendingRequest::OpenContact,
                );
            }
        }
        cx.notify();
    }

    /// Opens the direct conversation with the message of the group quoted.
    pub(crate) fn reply_privately(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.participant_menu.take() else {
            return;
        };
        let contact_jid = participant_contact_jid(&menu.participant_id, &menu.phone_number);
        if contact_jid.is_empty() {
            self.store.toast_error =
                Some(i18n::t("This member is not in your conversations yet").into());
            cx.notify();
            return;
        }
        let private = PrivateReply {
            group_chat_id: menu.chat_id.clone(),
            message_id: menu.message_id.clone(),
            author: menu.name.clone(),
            preview: menu.preview.clone(),
        };
        match self.direct_chat_for_participant(&menu.participant_id, &menu.phone_number) {
            Some(chat_id) => {
                self.open_chat(chat_id, window, cx);
                self.private_reply = Some(private);
            }
            None => {
                // La conversacion todavia no existe: el pedido la abre y la
                // respuesta privada se arma cuando llega.
                self.pending_private_reply = Some(private);
                self.request(
                    rpc_request::Request::OpenContact(whatfast_protocol::OpenContactRequest {
                        contact_jid,
                    }),
                    PendingRequest::OpenContact,
                );
            }
        }
        cx.notify();
    }

    /// Copies the number of the member of the card.
    pub(crate) fn copy_participant_number(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.participant_menu.take() else {
            return;
        };
        let number = whatfast_core::phone::format(&menu.phone_number);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(number));
        self.store.toast_info = Some(i18n::t("Number copied").into());
        self.clear_toast_info_later(cx);
        cx.notify();
    }

    /// Opens the menu of the options of a conversation.
    pub(crate) fn open_chat_menu(
        &mut self,
        chat_id: String,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.chat_menu = Some(ChatMenu { chat_id, position });
        cx.notify();
    }

    /// Closes the menu of the options of a conversation.
    pub(crate) fn close_chat_menu(&mut self, cx: &mut Context<Self>) {
        self.chat_menu = None;
        cx.notify();
    }

    /// Closes the picker of the sound of a conversation.
    pub(crate) fn close_chat_sound_menu(&mut self, cx: &mut Context<Self>) {
        self.chat_sound_menu = None;
        cx.notify();
    }

    /// Runs one action of the menu of the options of a conversation.
    pub(crate) fn run_chat_menu_action(
        &mut self,
        action: ChatMenuAction,
        chat_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let menu_position = self.chat_menu.as_ref().map(|menu| menu.position);
        self.chat_menu = None;
        match action {
            ChatMenuAction::Info => {
                self.open_chat_info(chat_id);
            }
            ChatMenuAction::Search => {
                self.focus_search(window, cx);
            }
            ChatMenuAction::Mute => {
                let muted = self.store.chat(&chat_id).is_some_and(|chat| !chat.muted);
                self.set_chat_muted(chat_id, muted, None);
            }
            ChatMenuAction::Sound => {
                // The picker opens where the menu was: the row that the user
                // pressed is gone with the menu.
                self.chat_sound_menu = Some(ChatSoundMenu {
                    chat_id,
                    position: menu_position.unwrap_or_default(),
                });
            }
            ChatMenuAction::Favorite => self.toggle_favorite(chat_id, cx),
            ChatMenuAction::Block => {
                let blocked = self.store.chat(&chat_id).is_some_and(|chat| !chat.blocked);
                self.set_chat_blocked(chat_id, blocked);
            }
            ChatMenuAction::Clear => self.prompt_clear_chat(chat_id, cx),
            ChatMenuAction::Delete => self.prompt_delete_chat(chat_id, cx),
        }
        cx.notify();
    }

    /// Marks a conversation as unread.
    ///
    /// port: `markChatUnread` of the origin (`tauri/src/state/app.ts`): the
    /// count of unread messages goes up by one.
    pub(crate) fn mark_chat_unread(&mut self, chat_id: String, cx: &mut Context<Self>) {
        self.store.mark_chat_unread(&chat_id);
        cx.notify();
    }

    /// Marks a conversation as read.
    ///
    /// port: `markChatRead` of the origin: the conversation that is open is
    /// marked read through its last incoming message, and any other one
    /// loses its count of unread messages.
    pub(crate) fn mark_chat_read(&mut self, chat_id: String, cx: &mut Context<Self>) {
        let previous_unread = self.store.mark_chat_read_locally(&chat_id).unwrap_or(0);
        cx.notify();
        self.request(
            rpc_request::Request::MarkRead(whatfast_protocol::MarkReadRequest {
                chat_id: chat_id.clone(),
                through_message_id: String::new(),
            }),
            PendingRequest::MarkRead {
                chat_id,
                previous_unread,
            },
        );
    }

    /// Marks every conversation with unread messages as read: the action of
    /// the menu of the list of chats.
    pub(crate) fn mark_all_chats_read(&mut self, cx: &mut Context<Self>) {
        self.chat_list_menu = false;
        let unread: Vec<String> = self
            .store
            .chats
            .iter()
            .filter(|chat| chat.unread_count > 0 && !self.is_status_chat(chat))
            .map(|chat| chat.id.clone())
            .collect();
        if unread.is_empty() {
            self.store.toast_info = Some(i18n::t("All chats are read").into());
            self.clear_toast_info_later(cx);
            cx.notify();
            return;
        }
        // Each read already notified: the last one is the paint of the
        // whole batch.
        for chat_id in unread {
            self.mark_chat_read(chat_id, cx);
        }
    }

    /// Turns the multiple selection of the chat list on.
    pub(crate) fn start_chat_selection(&mut self, cx: &mut Context<Self>) {
        self.chat_list_menu = false;
        self.selection = Some(ChatSelection::default());
        cx.notify();
    }

    /// Turns the multiple selection off and drops what was marked.
    pub(crate) fn cancel_chat_selection(&mut self, cx: &mut Context<Self>) {
        self.selection = None;
        cx.notify();
    }

    /// Marks or unmarks one conversation of the selection.
    pub(crate) fn toggle_chat_selection(&mut self, chat_id: String, cx: &mut Context<Self>) {
        let Some(selection) = self.selection.as_mut() else {
            return;
        };
        if !selection.ids.remove(&chat_id) {
            selection.ids.insert(chat_id);
        }
        cx.notify();
    }

    /// Applies one action to every marked conversation and turns the
    /// selection off.
    pub(crate) fn selection_mark_read(&mut self, cx: &mut Context<Self>) {
        for chat_id in self.take_selected_chats() {
            self.mark_chat_read(chat_id, cx);
        }
        cx.notify();
    }

    pub(crate) fn selection_mute(&mut self, cx: &mut Context<Self>) {
        for chat_id in self.take_selected_chats() {
            self.set_chat_muted(chat_id, true, None);
        }
        cx.notify();
    }

    pub(crate) fn selection_archive(&mut self, cx: &mut Context<Self>) {
        for chat_id in self.take_selected_chats() {
            self.set_chat_archived(chat_id, true);
        }
        cx.notify();
    }

    pub(crate) fn selection_pin(&mut self, cx: &mut Context<Self>) {
        for chat_id in self.take_selected_chats() {
            self.set_chat_pinned(chat_id, true);
        }
        cx.notify();
    }

    /// Takes the marked chats and turns the selection off.
    pub(crate) fn take_selected_chats(&mut self) -> Vec<String> {
        self.selection
            .take()
            .map(|selection| selection.ids.into_iter().collect())
            .unwrap_or_default()
    }

    /// Runs one action of the menu of a row of the list of conversations.
    pub(crate) fn run_chat_context_action(
        &mut self,
        action: ChatContextAction,
        chat_id: String,
        cx: &mut Context<Self>,
    ) {
        self.chat_context_menu = None;
        match action {
            ChatContextAction::Pin => {
                let pinned = self.store.chat(&chat_id).is_some_and(|chat| !chat.pinned);
                self.set_chat_pinned(chat_id, pinned);
            }
            ChatContextAction::Mute => {
                let muted = self.store.chat(&chat_id).is_some_and(|chat| !chat.muted);
                self.set_chat_muted(chat_id, muted, None);
            }
            ChatContextAction::Archive => {
                let archived = self.store.chat(&chat_id).is_some_and(|chat| !chat.archived);
                self.set_chat_archived(chat_id, archived);
            }
            ChatContextAction::Favorite => self.toggle_favorite(chat_id, cx),
            ChatContextAction::MarkRead => self.mark_chat_read(chat_id, cx),
            ChatContextAction::MarkUnread => self.mark_chat_unread(chat_id, cx),
            ChatContextAction::Block => {
                let blocked = self.store.chat(&chat_id).is_some_and(|chat| !chat.blocked);
                self.set_chat_blocked(chat_id, blocked);
            }
            ChatContextAction::Clear => self.prompt_clear_chat(chat_id, cx),
            ChatContextAction::Delete => self.prompt_delete_chat(chat_id, cx),
        }
        cx.notify();
    }

    pub(crate) fn prompt_clear_chat(&mut self, chat_id: String, cx: &mut Context<Self>) {
        let title = self
            .store
            .chat(&chat_id)
            .map(|chat| chat.title.clone())
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| i18n::t("Conversation").to_string());
        self.confirm_chat_action = Some(ConfirmChatAction {
            chat_id,
            title,
            delete: false,
        });
        cx.notify();
    }

    pub(crate) fn prompt_delete_chat(&mut self, chat_id: String, cx: &mut Context<Self>) {
        let title = self
            .store
            .chat(&chat_id)
            .map(|chat| chat.title.clone())
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| i18n::t("Conversation").to_string());
        self.confirm_chat_action = Some(ConfirmChatAction {
            chat_id,
            title,
            delete: true,
        });
        cx.notify();
    }

    pub(crate) fn confirm_chat_action_execute(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.confirm_chat_action.take() else {
            return;
        };
        if target.delete {
            let sent = self.rpc.request_delete_chat(target.chat_id, false);
            report_failed_request(&mut self.store, sent);
        } else {
            let sent = self.rpc.request_clear_chat(target.chat_id, false, false);
            report_failed_request(&mut self.store, sent);
        }
        cx.notify();
    }

    /// Leaves the column in the filter that shows the conversation.
    ///
    /// An archived conversation only shows up under the filter of the
    /// archived, so the column moves there when the user opens one.
    pub(crate) fn show_chat_in_the_column(&mut self, chat_id: &str) {
        let filter = if self.store.chat(chat_id).is_some_and(|chat| chat.archived) {
            ChatFilter::Archived
        } else {
            ChatFilter::All
        };
        if self.store.chat_filter() != filter {
            self.store.set_chat_filter(filter);
        }
        // An archived conversation only shows in the view of the archived: the
        // column moves there so the user sees where the chat is.
        if matches!(
            self.sidebar_view,
            SidebarView::States | SidebarView::Channels | SidebarView::Archived
        ) {
            self.sidebar_view = if filter == ChatFilter::Archived {
                SidebarView::Archived
            } else {
                SidebarView::Chats
            };
        }
    }

    pub(crate) fn recent_chat_candidates(&self) -> Vec<String> {
        let mut candidates = self
            .recent_chat_ids
            .iter()
            .filter(|chat_id| self.store.chat(chat_id).is_some())
            .cloned()
            .collect::<Vec<_>>();
        // The recency history only exists within a session, so seed from the
        // visible chat list (already recency-ordered) until enough history has
        // accumulated to cycle.
        if candidates.len() < 2 {
            for chat_id in self.store.chat_ids(self.store.chat_filter()).iter() {
                if !candidates.contains(chat_id) {
                    candidates.push(chat_id.clone());
                }
                if candidates.len() >= MAX_RECENT_CHATS {
                    break;
                }
            }
        }
        if let Some(selected_chat_id) = self.store.selected_chat_id.as_deref() {
            if let Some(selected_index) = candidates
                .iter()
                .position(|chat_id| chat_id == selected_chat_id)
            {
                candidates.swap(0, selected_index);
            } else if self.store.chat(selected_chat_id).is_some() {
                candidates.insert(0, selected_chat_id.to_owned());
            }
        }
        candidates.truncate(MAX_RECENT_CHATS);
        candidates
    }

    pub(crate) fn open_chat_info(&mut self, chat_id: String) {
        self.sidebar_view = SidebarView::Chats;
        self.emoji_target = None;
        self.reaction_details = None;
        self.image_viewer = None;
        self.chat_switcher = None;
        self.stop_smooth_scroll(ScrollSurface::ChatInfo);
        self.chat_info_scroll.set_offset(point(px(0.), px(0.)));
        self.chat_info = Some(ChatInfoState {
            chat_id: chat_id.clone(),
            loading: true,
            error: None,
            info: None,
            media_tab: "media".to_string(),
            media_loading: true,
            media_items: Vec::new(),
            media_counts: None,
        });
        self.request(
            rpc_request::Request::GetChatInfo(whatfast_protocol::GetChatInfoRequest {
                chat_id: chat_id.clone(),
            }),
            PendingRequest::ChatInfo {
                chat_id: chat_id.clone(),
            },
        );
        self.request(
            rpc_request::Request::ListChatMedia(whatfast_protocol::ListChatMediaRequest {
                chat_id: chat_id.clone(),
                category: "media".to_string(),
                limit: 60,
            }),
            PendingRequest::ChatMedia {
                chat_id,
                category: "media".to_string(),
            },
        );
    }

    pub(crate) fn select_chat_info_media_tab(&mut self, category: &str) {
        let Some(state) = self.chat_info.as_mut() else {
            return;
        };
        let chat_id = state.chat_id.clone();
        state.media_tab = category.to_string();
        state.media_loading = true;
        state.media_items.clear();
        self.request(
            rpc_request::Request::ListChatMedia(whatfast_protocol::ListChatMediaRequest {
                chat_id: chat_id.clone(),
                category: category.to_string(),
                limit: 60,
            }),
            PendingRequest::ChatMedia {
                chat_id,
                category: category.to_string(),
            },
        );
    }

    pub(crate) fn cycle_recent_chat(
        &mut self,
        reverse: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.store.screen != Screen::Chats {
            return;
        }
        if let Some(switcher) = self.chat_switcher.as_mut() {
            switcher.cycle(reverse);
            return;
        }
        let candidates = self.recent_chat_candidates();
        let selected_is_first = self
            .store
            .selected_chat_id
            .as_deref()
            .is_some_and(|selected| candidates.first().is_some_and(|first| first == selected));
        let Some(switcher) = ChatSwitcher::new(candidates, reverse, selected_is_first) else {
            return;
        };
        self.emoji_target = None;
        self.reaction_details = None;
        self.image_viewer = None;
        self.chat_info = None;
        self.sidebar_view = SidebarView::Chats;
        self.chat_switcher = Some(switcher);
        // The commit-on-ctrl-release and escape handlers live on the root div,
        // which only sees events while focus is somewhere inside it. Opening
        // the switcher may unmount the focused input (emoji search), so anchor
        // focus to the root for the switcher's lifetime.
        self.focus_handle.focus(window, cx);
    }

    /// The handler of the switcher actions that the window may not deliver.
    ///
    /// port: the origin registered the same handler globally, because the
    /// root of the window never sees the key events when the focus is
    /// elsewhere.
    pub(crate) fn cycle_recent_chat_from_global(
        this: &WeakEntity<Self>,
        window: AnyWindowHandle,
        reverse: bool,
        cx: &mut App,
    ) {
        let Some(this) = this.upgrade() else {
            return;
        };
        // Global action handlers fire while the window is mid-dispatch, so
        // defer until its lease is released before updating it again.
        cx.defer(move |cx| {
            window
                .update(cx, |_, window, cx| {
                    this.update(cx, |app, cx| {
                        app.cycle_recent_chat(reverse, window, cx);
                        cx.notify();
                    });
                })
                .ok();
        });
    }

    pub(crate) fn cancel_chat_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chat_switcher = None;
        if self.store.selected_chat_id.is_some() {
            self.composer
                .update(cx, |input, cx| input.focus(window, cx));
        }
    }

    pub(crate) fn commit_chat_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected_chat_id = self
            .chat_switcher
            .take()
            .and_then(|switcher| switcher.selected_chat_id().map(str::to_owned));
        if let Some(chat_id) = selected_chat_id {
            self.open_chat(chat_id, window, cx);
        }
    }

    pub(crate) fn commit_chat_switcher_to(
        &mut self,
        chat_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.chat_switcher = None;
        self.open_chat(chat_id, window, cx);
    }

    pub(crate) fn open_chat(
        &mut self,
        chat_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_chat_with(chat_id, true, window, cx);
    }

    /// Selects a chat that is already open in a tab.
    ///
    /// The strip keeps the order the user gave it: the recency history is not
    /// rewritten, so a click on a tab does not move it to the front.
    pub(crate) fn select_open_tab(
        &mut self,
        chat_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_chat_with(chat_id, false, window, cx);
    }

    /// Si la columna de la izquierda se esta viendo.
    ///
    /// La esconde su boton, y en una ventana angosta se esconde sola cuando hay
    /// una conversacion abierta: no hay lugar para las dos columnas. La regla
    /// vive aca y no en el dibujo, porque los botones del riel la necesitan
    /// para saber si el panel esta abierto.
    pub(crate) fn sidebar_visible(&self, compact: bool) -> bool {
        Self::sidebar_shows(
            self.sidebar_hidden,
            compact,
            self.store.selected_chat_id.is_some(),
        )
    }

    /// La regla de la columna, con los tres datos que la deciden.
    ///
    /// `hidden` es el boton que la esconde, `compact` una ventana angosta donde
    /// la conversacion se queda con el ancho, y `selected` que hay una
    /// conversacion abierta. Sin conversacion la columna siempre se ve: es la
    /// unica cosa que queda en la ventana.
    pub(crate) fn sidebar_shows(hidden: bool, compact: bool, selected: bool) -> bool {
        (!hidden && !compact) || !selected
    }

    /// El ancho de la columna de los chats que entra en esta ventana.
    ///
    /// Manda el ancho que guardo el usuario, pero la columna nunca deja a la
    /// conversacion con menos de la mitad del espacio: al achicar la ventana
    /// se achica con ella, y al agrandarla vuelve al ancho guardado.
    pub(crate) fn sidebar_width_for(&self, viewport_width: Pixels) -> f32 {
        Self::clamp_sidebar_width(self.sidebar_width, viewport_width, self.ui_scale)
    }

    /// La regla del ancho de la columna, con los tres datos que la deciden.
    pub(crate) fn clamp_sidebar_width(saved: f32, viewport_width: Pixels, scale: f32) -> f32 {
        let rail = crate::navrail::column_width(scale);
        let max_ratio = ((f32::from(viewport_width) - f32::from(rail)) * 0.45) / scale;
        let max_allowed = MAX_SIDEBAR_WIDTH.min(max_ratio.max(MIN_SIDEBAR_WIDTH));
        saved.clamp(MIN_SIDEBAR_WIDTH, max_allowed)
    }

    /// Vuelve a la lista de chats: no queda ninguna conversacion a la vista.
    ///
    /// Se usa cuando se cierra la ultima pestaña. Todo lo que pertenecia al
    /// chat abierto se va con el: la vista previa, la respuesta armada y los
    /// borradores del agente.
    pub(crate) fn leave_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.selected_chat_id.take().is_none() {
            return;
        }
        self.emoji_target = None;
        self.reaction_details = None;
        self.image_viewer = None;
        self.chat_switcher = None;
        self.chat_info = None;
        self.message_selection = None;
        self.cancel_reply();
        self.reload_agent_drafts();
        // El campo de escritura se desmonta con la conversacion: si tenia el
        // foco, la raiz dejaria de recibir las teclas y los atajos moririan.
        if !self
            .search_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn open_chat_with(
        &mut self,
        chat_id: String,
        record_recent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.store.chat(&chat_id).is_none() {
            return;
        }
        // Volver a tocar la conversacion que ya esta abierta no vacia la
        // bandeja: solo se vacia cuando el usuario se va a otra.
        let switching_chat = self.store.selected_chat_id.as_deref() != Some(chat_id.as_str());
        // Otra conversacion estrena su propio intento de confirmar el leido.
        self.mark_read_retry_at = None;
        self.show_chat_in_the_column(&chat_id);
        if record_recent {
            record_recent_chat(&mut self.recent_chat_ids, &chat_id);
        }
        let previous_unread = self
            .store
            .chat(&chat_id)
            .map(|c| c.unread_count)
            .unwrap_or(0);
        self.load_selected_chat(chat_id.clone());
        self.store.mark_selected_chat_read_locally();
        self.request(
            rpc_request::Request::MarkRead(whatfast_protocol::MarkReadRequest {
                chat_id: chat_id.clone(),
                through_message_id: String::new(),
            }),
            PendingRequest::MarkRead {
                chat_id: chat_id.clone(),
                previous_unread,
            },
        );
        // The pictures of the tray belong to the conversation that was open:
        // the reference drops them when the user moves to another chat.
        if switching_chat {
            self.pending_images.clear();
            self.pending_files.clear();
            self.drop_flash = None;
            // La respuesta privada que se armo en un grupo es de la
            // conversacion que se acaba de dejar.
            self.private_reply = None;
            // El video que se estaba mirando es de la conversacion que se
            // deja: se corta junto con la descarga que estaba esperando.
            self.stop_video();
            // The note belongs to the conversation where it started: leaving
            // the chat drops it, the same way the reference does. One that is
            // already being coded is kept and sent to its own conversation.
            if self
                .recording
                .as_ref()
                .is_some_and(|state| !state.finishing)
            {
                self.discard_voice_recording();
            }
        }
        let draft = self.chat_drafts.get(&chat_id).cloned().unwrap_or_default();
        self.replying_to_message_id = draft.reply_to_message_id;
        self.composer.update(cx, |input, cx| {
            input.set_value(draft.text, window, cx);
            input.focus(window, cx);
        });
        self.refresh_composer_placeholder(window, cx);
        // The strip of the open chats follows the recency history.
        self.sync_shell(cx);
    }

    pub(crate) fn load_selected_chat(&mut self, chat_id: String) {
        if let Some((signaled_chat_id, _)) = self.typing_signal.take()
            && signaled_chat_id != chat_id
        {
            self.request(
                rpc_request::Request::SetTyping(whatfast_protocol::SetTypingRequest {
                    chat_id: signaled_chat_id,
                    typing: false,
                }),
                PendingRequest::SetTyping,
            );
        }
        self.message_generation = self.message_generation.wrapping_add(1);
        self.stop_smooth_scroll(ScrollSurface::Messages);
        self.store.select_chat(chat_id.clone());
        // The drafts of the agents belong to the chat, so the band reads the
        // ones of the conversation that just opened.
        self.reload_agent_drafts();
        self.emoji_target = None;
        self.reaction_details = None;
        self.image_viewer = None;
        self.chat_info = None;
        self.mention_picker = None;
        self.message_selection = None;
        self.scroll_to_bottom_generation = None;
        self.messages_scrolled_up = false;
        self.pending_chat_sync_ts = None;
        self.search_target_message_id = None;
        self.pending_search_scroll_id = None;
        self.pending_top_scroll_id = None;
        // An older page still on its way must not move the scroll of the new
        // chat: the anchor belongs to the conversation we just left.
        self.pending_prepend_anchor = None;
        self.newer_load_failed = false;
        self.image_download_attempted.clear();
        self.image_failures.clear();
        self.request(
            rpc_request::Request::OpenMessageWindow(whatfast_protocol::OpenMessageWindowRequest {
                chat_id: chat_id.clone(),
            }),
            PendingRequest::OpenMessageWindow {
                chat_id: chat_id.clone(),
                generation: self.message_generation,
            },
        );
        // port: the origin reads the coverage and the pinned messages of
        // every conversation it opens.
        self.load_history_coverage(chat_id.clone());
        self.load_pinned_messages(chat_id.clone());
        self.store.invalidate_all_message_heights();
        self.ensure_mention_directory(chat_id.clone());
        self.repair_recent_reactions(chat_id);
    }

    pub(crate) fn load_older_messages(&mut self) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            return;
        };
        if self.rpc.pending_requests().any(|pending| {
            matches!(pending, PendingRequest::Messages {
                chat_id: pending_chat,
                prepend: true,
                generation,
            } if pending_chat == &chat_id && *generation == self.message_generation)
        }) {
            return;
        }
        let Some(first) = self.store.messages.first() else {
            return;
        };
        self.pending_prepend_anchor = Some((first.id.clone(), self.message_scroll.offset()));
        self.request(
            rpc_request::Request::ListMessages(whatfast_protocol::ListMessagesRequest {
                chat_id: chat_id.clone(),
                before_timestamp_ms: first.timestamp_ms,
                before_message_id: first.id.clone(),
                limit: MESSAGE_PAGE_SIZE,
            }),
            PendingRequest::Messages {
                chat_id,
                prepend: true,
                generation: self.message_generation,
            },
        );
    }

    pub(crate) fn load_newer_messages(&mut self) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            return;
        };
        if self.newer_load_failed
            || (!self.store.has_newer_messages && !self.store.newer_activity)
            || self.rpc.pending_requests().any(|pending| {
                matches!(pending, PendingRequest::MessagesAfter {
                    chat_id: pending_chat,
                    generation,
                } if pending_chat == &chat_id && *generation == self.message_generation)
            })
        {
            return;
        }
        let Some(last) = self.store.messages.last() else {
            return;
        };
        let after_timestamp_ms = last.timestamp_ms;
        let after_message_id = last.id.clone();
        // Any event arriving after this point sets newer_activity again, so a
        // response can distinguish activity included in its query from a race.
        self.store.newer_activity = false;
        self.request(
            rpc_request::Request::ListMessagesAfter(whatfast_protocol::ListMessagesAfterRequest {
                chat_id: chat_id.clone(),
                after_timestamp_ms,
                after_message_id,
                limit: MESSAGE_PAGE_SIZE,
            }),
            PendingRequest::MessagesAfter {
                chat_id,
                generation: self.message_generation,
            },
        );
    }

    pub(crate) fn refresh_latest(&mut self) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            return;
        };
        self.load_selected_chat(chat_id);
    }

    pub(crate) fn jump_to_bottom(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.stop_smooth_scroll(ScrollSurface::Messages);
        self.messages_scrolled_up = false;
        self.pending_top_scroll_id = None;
        self.pending_search_scroll_id = None;

        if self.store.has_newer_messages || self.store.newer_activity {
            self.refresh_latest();
        } else {
            let count = if !self.display_rows.is_empty() {
                self.display_rows.len()
            } else {
                self.store.messages.len()
            };
            if count > 0 {
                self.message_scroll
                    .scroll_to_item(count - 1, ScrollStrategy::Bottom);
            }
            self.mark_read();
        }
        cx.notify();
    }

    pub(crate) fn select_adjacent_chat(
        &mut self,
        next: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chat_filter = self.store.chat_filter();
        let visible = self.store.chat_ids(chat_filter);
        if visible.is_empty() {
            return;
        }
        let current_index = self
            .store
            .selected_chat_id
            .as_ref()
            .and_then(|id| visible.iter().position(|c| c == id));
        let target_index = match current_index {
            Some(idx) => {
                if next {
                    (idx + 1).min(visible.len() - 1)
                } else {
                    idx.saturating_sub(1)
                }
            }
            None => 0,
        };
        let target_id = visible[target_index].clone();
        self.open_chat(target_id, window, cx);
    }

    pub(crate) fn page_messages(&mut self, down: bool) {
        let current = self.message_scroll.offset();
        let delta = if down { -350. } else { 350. };
        let new_offset = point(current.x, current.y + px(delta));
        self.message_scroll.set_offset(new_offset);
    }

    pub(crate) fn handle_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.avatar_viewer.is_some() {
            self.avatar_viewer = None;
            cx.notify();
            return;
        }
        if self.show_shortcuts_help {
            self.show_shortcuts_help = false;
            cx.notify();
            return;
        }
        if self.command_palette.open {
            self.command_palette.open = false;
            self.focus_handle.focus(window, cx);
            cx.notify();
            return;
        }
        if self.confirm_delete_status.is_some() {
            self.confirm_delete_status = None;
            cx.notify();
            return;
        }
        if self.confirm_delete_message.is_some() {
            self.confirm_delete_message = None;
            cx.notify();
            return;
        }
        if self.confirm_chat_action.is_some() {
            self.confirm_chat_action = None;
            cx.notify();
            return;
        }
        // La seleccion multiple de los mensajes se cierra con escape, como
        // la de la columna de los chats.
        if self.message_selection.is_some() {
            self.message_selection = None;
            cx.notify();
            return;
        }
        if self.video_fullscreen {
            self.video_fullscreen = false;
            cx.notify();
            return;
        }
        if self.media_editor.is_some() {
            self.media_editor = None;
            self.sync_shell(cx);
            cx.notify();
            return;
        }
        // Dentro del visor, escape cierra primero lo que flota encima de la
        // foto (el menu, la info, las reacciones) y no la foto entera.
        if self.image_viewer.is_some() {
            if self.image_context_menu.is_some() {
                self.image_context_menu = None;
            } else if self.viewer_info_open {
                self.viewer_info_open = false;
            } else if self.viewer_reactions_open {
                self.viewer_reactions_open = false;
            } else {
                self.image_viewer = None;
            }
            cx.notify();
            return;
        }
        if self.emoji_target.is_some() {
            self.emoji_target = None;
            cx.notify();
            return;
        }
        if self.sticker_tray_open {
            self.sticker_tray_open = false;
            cx.notify();
            return;
        }
        if self.mention_picker.is_some() {
            self.mention_picker = None;
            cx.notify();
            return;
        }
        if self.reaction_details.is_some() {
            self.reaction_details = None;
            cx.notify();
            return;
        }
        if self.chat_info.is_some() {
            self.chat_info = None;
            cx.notify();
            return;
        }
        if self.member_panel.is_open() {
            self.member_panel.set_open(false);
            cx.notify();
            return;
        }
        // La tarjeta del modo rapido es una capa que flota sobre la
        // conversacion: escape la cierra antes que nada de lo que hay abajo.
        if self.quick_ask.is_open() {
            self.close_quick_ask(window, cx);
            cx.notify();
            return;
        }
        if self.chat_search_open {
            self.close_chat_search(window, cx);
            return;
        }
        if self.replying_to_message_id.is_some() {
            self.cancel_reply();
            cx.notify();
            return;
        }
        if !self.search_query.is_empty() {
            self.clear_search(window, cx);
            cx.notify();
            return;
        }
        if self.sidebar_view == SidebarView::Settings {
            self.sidebar_view = SidebarView::Chats;
            self.sync_shell(cx);
            cx.notify();
            return;
        }
        if self.store.selected_chat_id.is_some() {
            self.composer
                .update(cx, |input, cx| input.focus(window, cx));
        }
    }

    /// Sends one message to another conversation.
    pub(crate) fn forward_message(
        &mut self,
        source_chat_id: String,
        message_id: String,
        target_chat_id: String,
    ) {
        if self.store.connection != ConnectionState::Connected {
            self.store.toast_error = Some(i18n::t("Reconnect to WhatsApp before sending").into());
            return;
        }
        self.store.toast_error = None;
        report_failed_request(
            &mut self.store,
            self.rpc.request_forward_message(
                Uuid::new_v4().to_string(),
                source_chat_id,
                message_id,
                target_chat_id,
            ),
        );
    }

    /// Starts the multiple selection of the messages of the open conversation
    /// with one message marked.
    pub(crate) fn start_message_selection(&mut self, message_id: String, cx: &mut Context<Self>) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            return;
        };
        let Some(message) = self.store.message(&message_id) else {
            return;
        };
        if message.chat_id != chat_id {
            return;
        }
        let same_chat = self
            .message_selection
            .as_ref()
            .is_some_and(|selection| selection.chat_id == chat_id);
        if same_chat {
            if let Some(selection) = self.message_selection.as_mut() {
                selection.ids.insert(message_id);
            }
        } else {
            self.message_selection = Some(MessageSelection {
                chat_id,
                ids: HashSet::from([message_id]),
            });
        }
        cx.notify();
    }

    /// Marks or unmarks one message of the multiple selection.
    pub(crate) fn toggle_message_selection(&mut self, message_id: String, cx: &mut Context<Self>) {
        let Some(selection) = self.message_selection.as_mut() else {
            return;
        };
        selection.toggle(&message_id);
        cx.notify();
    }

    /// Turns the multiple selection of the messages off.
    pub(crate) fn cancel_message_selection(&mut self, cx: &mut Context<Self>) {
        self.message_selection = None;
        cx.notify();
    }

    /// The marked messages, in the order they appear in the conversation.
    pub(crate) fn selected_message_ids(&self) -> Vec<String> {
        let Some(selection) = self.message_selection.as_ref() else {
            return Vec::new();
        };
        self.store
            .messages
            .iter()
            .filter(|message| selection.ids.contains(&message.id))
            .map(|message| message.id.clone())
            .collect()
    }

    /// Whether at least one marked message can be copied: a text, or a
    /// picture that the device already has.
    pub(crate) fn selection_has_copyable(&self) -> bool {
        let Some(selection) = self.message_selection.as_ref() else {
            return false;
        };
        self.store
            .messages
            .iter()
            .filter(|message| selection.ids.contains(&message.id))
            .any(|message| {
                !message.revoked
                    && (!message_text(message).is_empty()
                        || matches!(
                            &message.content,
                            Some(whatfast_protocol::message::Content::Image(image))
                                if !image.local_path.is_empty()
                                    || !image.thumbnail_path.is_empty()
                                    || !image.jpeg_thumbnail.is_empty()
                        ))
            })
    }

    /// Whether at least one marked message can be forwarded: the deleted ones
    /// carry no content.
    pub(crate) fn selection_has_forwardable(&self) -> bool {
        let Some(selection) = self.message_selection.as_ref() else {
            return false;
        };
        self.store
            .messages
            .iter()
            .filter(|message| selection.ids.contains(&message.id))
            .any(|message| message.content.is_some() && !message.revoked)
    }

    /// Copies the marked messages: the picture when only one photo is
    /// marked, and the text of all of them, one per line, otherwise.
    pub(crate) fn copy_selected_messages(&mut self, cx: &mut Context<Self>) {
        let message_ids = self.selected_message_ids();
        if message_ids.is_empty() {
            return;
        }
        if message_ids.len() == 1
            && let Some(message) = self.store.message(&message_ids[0])
            && !message.revoked
            && let Some(whatfast_protocol::message::Content::Image(image)) = &message.content
        {
            match crate::clipboard_image::copy_image_content(image) {
                Ok(()) => {
                    self.store.toast_info = Some(i18n::t("Photo copied").into());
                    self.clear_toast_info_later(cx);
                    self.message_selection = None;
                }
                Err(error) => {
                    self.store.toast_error = Some(format!(
                        "{}: {error}",
                        i18n::t("The photo could not be copied")
                    ));
                }
            }
            cx.notify();
            return;
        }
        let texts: Vec<&str> = message_ids
            .iter()
            .filter_map(|message_id| self.store.message(message_id))
            .filter(|message| !message.revoked)
            .map(message_text)
            .filter(|text| !text.is_empty())
            .collect();
        if texts.is_empty() {
            self.store.toast_error =
                Some(i18n::t("The selected messages have no text to copy").into());
            return;
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(texts.join("\n")));
        self.store.toast_info = Some(i18n::t("The selected messages were copied").into());
        self.clear_toast_info_later(cx);
        self.message_selection = None;
        cx.notify();
    }

    /// Opens the picker to send every marked message to other conversations.
    pub(crate) fn forward_selected_messages(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(selection) = self.message_selection.as_ref() else {
            return;
        };
        let chat_id = selection.chat_id.clone();
        let message_ids: Vec<String> = self
            .selected_message_ids()
            .into_iter()
            .filter(|message_id| {
                self.store
                    .message(message_id)
                    .is_some_and(|message| message.content.is_some() && !message.revoked)
            })
            .collect();
        if message_ids.is_empty() {
            self.store.toast_error =
                Some(i18n::t("The selected messages cannot be forwarded").into());
            return;
        }
        self.open_forward_many(chat_id, message_ids, window, cx);
    }

    /// Deletes several messages of the open conversation, one request each.
    ///
    /// The selection goes away with the deletion: the user already chose the
    /// messages and the dialog confirmed them.
    pub(crate) fn delete_messages(&mut self, message_ids: Vec<String>, delete_for_everyone: bool) {
        for message_id in message_ids {
            self.delete_message(message_id, delete_for_everyone);
        }
        self.message_selection = None;
    }

    /// Deletes one message of the open conversation.
    ///
    /// port: the origin marks the message as revoked before the answer
    /// arrives, and puts it back when the backend refuses.
    pub(crate) fn delete_message(&mut self, message_id: String, delete_for_everyone: bool) {
        // The chat of the message, not the one selected now: a delete that
        // finishes after the user switched conversations used to revoke the
        // row in the wrong chat and leave the real one untouched.
        let Some(message) = self.store.message(&message_id).cloned() else {
            return;
        };
        let chat_id = message.chat_id.clone();
        if chat_id.is_empty() {
            return;
        }
        if delete_for_everyone && !message.from_me {
            self.store.toast_error =
                Some(i18n::t("Only your own messages can be deleted for everyone").into());
            return;
        }
        let Some(previous) = self.store.revoke_message(&chat_id, &message_id) else {
            return;
        };
        self.play_deleted_sound();
        self.pending_message_deletes
            .insert((chat_id.clone(), message_id.clone()), previous);
        report_failed_request(
            &mut self.store,
            self.rpc
                .request_delete_message(chat_id, message_id, delete_for_everyone),
        );
    }

    /// Pins or unpins one message of the open conversation.
    pub(crate) fn set_message_pin(&mut self, message_id: String, pinned: bool) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            return;
        };
        let key = (chat_id.clone(), message_id.clone());
        let generation = {
            let entry = self.pin_generations.entry(key).or_insert(0);
            *entry = entry.wrapping_add(1);
            *entry
        };
        report_failed_request(
            &mut self.store,
            self.rpc
                .request_set_message_pin(chat_id, message_id, pinned, generation),
        );
    }

    /// Asks the sidecar for the pinned messages of one conversation.
    pub(crate) fn load_pinned_messages(&mut self, chat_id: String) {
        report_failed_request(&mut self.store, self.rpc.request_pinned_messages(chat_id));
    }

    /// Stars a message of this profile, or takes the star off it.
    ///
    /// WhatsApp stars through the app-state of the account and the linked
    /// device does not expose that action: the star is kept in the file of
    /// the profile, like the favorites of the conversations.
    pub(crate) fn set_message_star(
        &mut self,
        chat_id: String,
        message_id: String,
        wanted: bool,
        cx: &mut Context<Self>,
    ) {
        if self.store.message_is_starred(&chat_id, &message_id) != wanted {
            self.store.toggle_starred_message(&chat_id, &message_id);
        }
        if let Err(error) = starred::save_starred(self.store.starred_messages()) {
            self.store.toast_error = Some(format!(
                "{}: {error}",
                i18n::t("The starred messages could not be saved")
            ));
        }
        cx.notify();
    }

    pub(crate) fn translate_message(
        &mut self,
        message_id: String,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let target_lang = self.settings.language.clone();
        if let Some(hit) = crate::translate::cached(&message_id, &target_lang) {
            self.store.toast_info = Some(hit);
            cx.notify();
            return;
        }
        self.store.toast_info = Some(i18n::t("Translating…").into());
        cx.spawn(async move |this, cx| {
            let res =
                cx.background_executor()
                    .spawn(async move {
                        crate::translate::translate_sync(&message_id, &text, &target_lang)
                    })
                    .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(translated) => this.store.toast_info = Some(translated),
                    Err(err) => this.store.toast_error = Some(err),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens the menu of a message.
    ///
    /// `position` is where the pointer of the right click was, in pixels of the
    /// window: the menu opens there and not in the corner of the layout.
    pub(crate) fn open_message_menu(
        &mut self,
        message_id: String,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            return;
        };
        let Some(message) = self.store.message(&message_id).cloned() else {
            return;
        };
        let pinned = self.store.message_is_pinned(&chat_id, &message_id);
        let starred = self.store.message_is_starred(&chat_id, &message_id);
        let album_size = {
            let messages = &self.store.messages;
            crate::render::photo_albums(messages)
                .iter()
                .find(|row| row.matches_id(messages, &message_id))
                .map(|row| row.len())
                .unwrap_or(1)
        };
        let scale = self.ui_scale;
        let view = cx.entity();
        let menu = cx.new(|_| {
            MessageMenu::new(
                chat_id,
                &message,
                pinned,
                starred,
                now_ms(),
                scale,
                album_size,
            )
            .at(position)
            .on_action(move |action, window, cx| {
                view.update(cx, |this, cx| {
                    this.on_message_action(action, window, cx);
                    cx.notify();
                });
            })
        });
        self.message_menu = Some(menu);
    }

    /// Answers an action of the menu of a message.
    pub(crate) fn on_message_action(
        &mut self,
        action: MessageAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.message_menu.clone() else {
            return;
        };
        let chat_id = menu.read(cx).chat_id().to_owned();
        let message_id = menu.read(cx).message_id().to_owned();
        let text = menu.read(cx).text().to_owned();
        self.message_menu = None;
        self.dispatch_message_action(chat_id, message_id, text, action, window, cx);
    }

    pub(crate) fn dispatch_message_action(
        &mut self,
        chat_id: String,
        message_id: String,
        text: String,
        action: MessageAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            MessageAction::Reply => self.start_reply(message_id),
            MessageAction::Forward => self.open_forward_picker(chat_id, message_id, window, cx),
            MessageAction::Edit => self.start_edit(message_id, window, cx),
            MessageAction::SelectMessages => self.start_message_selection(message_id, cx),
            MessageAction::Delete => {
                self.confirm_delete_message = Some(ConfirmDeleteMessage::single(message_id, false));
            }
            MessageAction::DeleteForEveryone => {
                self.confirm_delete_message = Some(ConfirmDeleteMessage::single(message_id, true));
            }
            MessageAction::Copy => self.copy_message(message_id, text, cx),
            MessageAction::Download => {
                self.save_message_image(chat_id, message_id, false, window, cx)
            }
            MessageAction::SaveAs => self.save_message_image(chat_id, message_id, true, window, cx),
            MessageAction::DownloadGroup => {
                let ids = crate::render::album_ids_for_message(&self.store.messages, &message_id);
                let keys = ids
                    .into_iter()
                    .map(|id| (chat_id.clone(), id))
                    .collect::<Vec<_>>();
                self.save_image_album(keys, false, window, cx);
            }
            MessageAction::Translate => self.translate_message(message_id, text, cx),
            MessageAction::Pin => self.set_message_pin(message_id, true),
            MessageAction::Unpin => self.set_message_pin(message_id, false),
            MessageAction::Star => self.set_message_star(chat_id, message_id, true, cx),
            MessageAction::Unstar => self.set_message_star(chat_id, message_id, false, cx),
        }
    }

    pub(crate) fn cycle_pane_focus(
        &mut self,
        reverse: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let has_chat = self.store.selected_chat_id.is_some();
        let next = match (self.active_focus_zone, reverse) {
            (FocusZone::NavRail, false) => FocusZone::ChatList,
            (FocusZone::NavRail, true) => {
                if has_chat {
                    FocusZone::Composer
                } else {
                    FocusZone::ChatList
                }
            }
            (FocusZone::ChatList, false) => {
                if has_chat {
                    FocusZone::MessageList
                } else {
                    FocusZone::NavRail
                }
            }
            (FocusZone::ChatList, true) => FocusZone::NavRail,
            (FocusZone::MessageList, false) => {
                if has_chat {
                    FocusZone::Composer
                } else {
                    FocusZone::NavRail
                }
            }
            (FocusZone::MessageList, true) => FocusZone::ChatList,
            (FocusZone::Composer, false) => FocusZone::NavRail,
            (FocusZone::Composer, true) => {
                if has_chat {
                    FocusZone::MessageList
                } else {
                    FocusZone::ChatList
                }
            }
        };
        self.active_focus_zone = next;
        match next {
            FocusZone::Composer if has_chat => {
                self.composer
                    .update(cx, |input, cx| input.focus(window, cx));
            }
            FocusZone::MessageList => {
                self.focus_handle.focus(window, cx);
                if self.focused_message_id.is_none()
                    && let Some(last) = self.store.messages.last()
                {
                    self.focused_message_id = Some(last.id.clone());
                }
            }
            FocusZone::ChatList | FocusZone::NavRail => {
                self.focus_handle.focus(window, cx);
            }
            FocusZone::Composer => {
                self.focus_handle.focus(window, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn step_focused_message(&mut self, forward: bool) {
        let messages = &self.store.messages;
        if messages.is_empty() {
            self.focused_message_id = None;
            return;
        }
        let current = self
            .focused_message_id
            .as_ref()
            .and_then(|id| messages.iter().position(|m| &m.id == id));
        let next_idx = match current {
            Some(idx) => {
                if forward {
                    (idx + 1).min(messages.len() - 1)
                } else {
                    idx.saturating_sub(1)
                }
            }
            None => messages.len() - 1,
        };
        self.focused_message_id = Some(messages[next_idx].id.clone());
        self.stop_smooth_scroll(ScrollSurface::Messages);
        self.message_scroll
            .scroll_to_item(next_idx, ScrollStrategy::Center);
    }

    pub(crate) fn open_menu_for_focused_message(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(msg_id) = self.focused_message_id.clone() else {
            return;
        };
        let bounds = window.viewport_size();
        let pos = point(bounds.width * 0.5, bounds.height * 0.5);
        self.open_message_menu(msg_id, pos, cx);
        if let Some(menu) = &self.message_menu {
            menu.update(cx, |m, _| m.move_highlight(true));
        }
    }

    pub(crate) fn trigger_focused_message_action(
        &mut self,
        action: MessageAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            return false;
        };
        let Some(msg_id) = self.focused_message_id.clone() else {
            return false;
        };
        let Some(message) = self.store.message(&msg_id).cloned() else {
            return false;
        };
        let action =
            if action == MessageAction::Star && self.store.message_is_starred(&chat_id, &msg_id) {
                MessageAction::Unstar
            } else {
                action
            };
        let text = whatfast_model::model::message_text(&message).to_string();
        self.dispatch_message_action(chat_id, msg_id, text, action, window, cx);
        true
    }

    /// Opens the dialog to send a message to another conversation.
    pub(crate) fn open_forward_picker(
        &mut self,
        chat_id: String,
        message_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_forward_many(chat_id, vec![message_id], window, cx);
    }

    /// Opens the dialog to send one or several messages to other
    /// conversations.
    pub(crate) fn open_forward_many(
        &mut self,
        chat_id: String,
        message_ids: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity();
        let picker = cx.new(|cx| {
            ForwardPicker::new_many(chat_id, message_ids, window, cx).on_action(
                move |action, window, cx| {
                    view.update(cx, |this, cx| {
                        this.on_forward_action(action, window, cx);
                        cx.notify();
                    });
                },
            )
        });
        let chats: Vec<Chat> = self
            .store
            .chat_ids(ChatFilter::All)
            .iter()
            .filter_map(|chat_id| self.store.chat(chat_id).cloned())
            .collect();
        picker.update(cx, |picker, _| {
            picker.set_chats(chats);
        });
        self.forward_picker = Some(picker);
    }

    /// Abre el selector del contacto que se va a compartir en la
    /// conversacion abierta.
    pub(crate) fn open_share_contact_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity();
        let picker = cx.new(|cx| {
            ForwardPicker::new_share_contact(window, cx).on_action(move |action, window, cx| {
                view.update(cx, |this, cx| {
                    this.on_forward_action(action, window, cx);
                    cx.notify();
                });
            })
        });
        // Solo las conversaciones directas: un grupo no es un contacto.
        let chats: Vec<Chat> = self
            .store
            .chat_ids(ChatFilter::All)
            .iter()
            .filter_map(|chat_id| self.store.chat(chat_id).cloned())
            .filter(|chat| chat.kind() == whatfast_protocol::ChatKind::Direct)
            .collect();
        picker.update(cx, |picker, _| {
            picker.set_chats(chats);
        });
        self.forward_picker = Some(picker);
    }

    /// Manda la tarjeta de un contacto a la conversacion abierta.
    ///
    /// La vCard lleva el `waid` del numero, que es lo que el receptor usa
    /// para abrir el chat y para agregar el contacto a su agenda.
    pub(crate) fn share_contact_to_chat(&mut self, contact_chat_id: &str) {
        let Some(target) = self.store.selected_chat_id.clone() else {
            return;
        };
        if self.store.connection != ConnectionState::Connected {
            self.store.toast_error = Some(i18n::t("Reconnect to WhatsApp before sending").into());
            return;
        }
        let Some(contact) = self.store.chat(contact_chat_id).cloned() else {
            return;
        };
        let digits: String = contact
            .phone_number
            .chars()
            .filter(|character| character.is_ascii_digit())
            .collect();
        if digits.is_empty() {
            self.store.toast_error = Some(i18n::t("That chat has no phone number to share").into());
            return;
        }
        let name = if contact.title.trim().is_empty() {
            whatfast_core::phone::format(&digits)
        } else {
            contact.title.clone()
        };
        let vcard = crate::contacts::vcard(&name, &digits);
        self.store.toast_error = None;
        report_failed_request(
            &mut self.store,
            self.rpc
                .request_send_contact(Uuid::new_v4().to_string(), target, name, vcard),
        );
    }

    /// Opens the dialog that shares a text from outside in the chats the
    /// user chooses.
    pub(crate) fn open_share_picker(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity();
        let picker = cx.new(|cx| {
            ForwardPicker::new_share(text, window, cx).on_action(move |action, window, cx| {
                view.update(cx, |this, cx| {
                    this.on_forward_action(action, window, cx);
                    cx.notify();
                });
            })
        });
        let chats: Vec<Chat> = self
            .store
            .chat_ids(ChatFilter::All)
            .iter()
            .filter_map(|chat_id| self.store.chat(chat_id).cloned())
            .collect();
        picker.update(cx, |picker, _| {
            picker.set_chats(chats);
        });
        self.forward_picker = Some(picker);
    }

    /// Answers the dialog of the forward.
    pub(crate) fn on_forward_action(
        &mut self,
        action: ForwardAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self.forward_picker.clone() else {
            return;
        };
        let source_chat_id = picker.read(cx).source_chat_id().to_owned();
        let message_ids = picker.read(cx).message_ids().to_vec();
        self.forward_picker = None;
        match action {
            ForwardAction::Forward(targets) => {
                if picker.read(cx).share_contact() {
                    for contact_chat_id in targets {
                        self.share_contact_to_chat(&contact_chat_id);
                    }
                } else if let Some(text) = picker.read(cx).share_text().map(str::to_owned) {
                    self.share_text_to_chats(&text, targets);
                } else {
                    for target in targets {
                        for message_id in &message_ids {
                            self.forward_message(
                                source_chat_id.clone(),
                                message_id.clone(),
                                target.clone(),
                            );
                        }
                    }
                }
                self.message_selection = None;
            }
            ForwardAction::Cancel => {}
        }
        let _ = window;
    }

    /// Sends a text that arrived from outside to the chosen conversations.
    pub(crate) fn share_text_to_chats(&mut self, text: &str, targets: Vec<String>) {
        if self.store.connection != ConnectionState::Connected {
            self.store.toast_error = Some(i18n::t("Reconnect to WhatsApp before sending").into());
            return;
        }
        self.store.toast_error = None;
        for target in targets {
            self.request(
                rpc_request::Request::SendText(whatfast_protocol::SendTextRequest {
                    client_message_id: Uuid::new_v4().to_string(),
                    chat_id: target.clone(),
                    text: text.to_owned(),
                    reply_to_message_id: String::new(),
                    mentioned_jids: Vec::new(),
                    reply_to_chat_id: String::new(),
                }),
                PendingRequest::SendText {
                    chat_id: target,
                    draft_text: text.to_owned(),
                    reply_to_message_id: None,
                    mentions: Vec::new(),
                    draft_id: None,
                },
            );
        }
    }

    /// Answers a button of the column of icons.
    pub(crate) fn on_nav_action(
        &mut self,
        action: NavAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let compact = !self.split_view && window.viewport_size().width < px(800. * self.ui_scale);
        // Si la columna se veia antes del clic decide si el boton la abre o la
        // cierra. Sin esto, el panel cerrado no tenia vuelta: la unica salida
        // era el boton del encabezado de la conversacion.
        let visible = self.sidebar_visible(compact);
        // En una ventana angosta la conversacion tapa la columna: pedir
        // cualquier vista del riel devuelve la columna. Los ajustes son un
        // panel aparte y no tocan la conversacion abierta.
        let sidebar_action = !matches!(action, NavAction::Privacy | NavAction::Settings);
        if sidebar_action && compact && self.store.selected_chat_id.is_some() {
            self.leave_conversation(window, cx);
        }
        match action {
            NavAction::Chats => {
                // El boton de los chats enciende y apaga la columna cuando la
                // lista ya esta en frente; si otra vista ocupa el lugar, la
                // cambia por los chats sin cerrar el panel.
                let in_front = visible && self.sidebar_view == SidebarView::Chats;
                self.sidebar_hidden = in_front;
                self.store.set_chat_filter(ChatFilter::All);
                self.sidebar_view = SidebarView::Chats;
            }
            NavAction::Search => {
                // La busqueda vive en la columna: el boton la trae de vuelta
                // antes de pedir el foco.
                self.sidebar_hidden = false;
                self.sidebar_view = SidebarView::Chats;
                self.focus_search(window, cx);
            }
            NavAction::States => {
                // The states are their own view: they are not conversations.
                // El boton de la vista que ya esta en frente esconde la
                // columna, y el mismo boton la vuelve a mostrar.
                self.sidebar_hidden = visible && self.sidebar_view == SidebarView::States;
                self.sidebar_view = SidebarView::States;
                self.load_statuses();
            }
            NavAction::Channels => {
                // The channels are their own view too.
                self.sidebar_hidden = visible && self.sidebar_view == SidebarView::Channels;
                self.sidebar_view = SidebarView::Channels;
                self.load_newsletters();
            }
            NavAction::Agents => {
                // The screen of the harnesses is its own view: the catalog of
                // the machine and the drafts of the profile, with its own
                // reader of `agents.db`.
                self.sidebar_hidden = visible && self.sidebar_view == SidebarView::Agents;
                self.sidebar_view = SidebarView::Agents;
                self.agents_panel.reload(window, cx);
                // The screen of the agents carries the automations: the list of
                // the tasks and the agents that can run one are read with the
                // rest of the screen.
                crate::automations_panel::open(self);
            }
            NavAction::Archived => {
                // The archived conversations are their own view.
                self.sidebar_hidden = visible && self.sidebar_view == SidebarView::Archived;
                self.sidebar_view = SidebarView::Archived;
                self.store.set_chat_filter(ChatFilter::Archived);
            }
            NavAction::Privacy | NavAction::Settings => {
                self.sidebar_view = SidebarView::Settings;
                // The panel shows the space of the media cache: it reads the
                // folder of this computer when it opens, not on the boot,
                // because a profile may never open it.
                self.load_storage_usage();
                // Las cuentas se leen del disco al abrir el panel: un perfil
                // creado en otra ventana aparece sin reiniciar la app.
                if self.settings_open.is_none() {
                    self.settings_open = Some("Accounts");
                }
                self.profiles = crate::profiles::list();
                self.profile_error = None;
            }
        }
        self.sync_shell(cx);
    }

    /// Opens the view of the states.
    ///
    /// The states are their own view: the keyboard reaches them the same way
    /// the column of icons does.
    pub(crate) fn open_states(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.on_nav_action(NavAction::States, window, cx);
    }

    /// Opens the view of the channels.
    pub(crate) fn open_channels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.on_nav_action(NavAction::Channels, window, cx);
    }

    /// Opens the view of the archived conversations.
    pub(crate) fn open_archived(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.on_nav_action(NavAction::Archived, window, cx);
    }

    /// Opens the screen of the agents.
    ///
    /// The harnesses are their own view: the keyboard reaches them the same
    /// way the column of icons does.
    pub(crate) fn open_agents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.on_nav_action(NavAction::Agents, window, cx);
    }

    /// Toggles the settings panel.
    pub(crate) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar_view == SidebarView::Settings {
            self.sidebar_view = SidebarView::Chats;
            self.sync_shell(cx);
            cx.notify();
        } else {
            self.on_nav_action(NavAction::Settings, window, cx);
        }
    }

    /// Answers a gesture of the strip of the open chats.
    pub(crate) fn on_tab_action(
        &mut self,
        action: TabAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            TabAction::Select { chat_id } => {
                self.select_open_tab(chat_id, window, cx);
            }
            TabAction::Close {
                chat_id,
                next_chat_id,
                ..
            } => {
                self.recent_chat_ids.retain(|id| id != &chat_id);
                // The closed tab gives the conversation to its neighbour: the
                // same rule the strip already used to pick the next one.
                if self.store.selected_chat_id.as_deref() == Some(chat_id.as_str()) {
                    match next_chat_id {
                        Some(next_chat_id) => self.select_open_tab(next_chat_id, window, cx),
                        // Sin pestañas no queda conversacion: la ventana vuelve
                        // a la lista, como cuando se cierra la ultima solapa.
                        None => self.leave_conversation(window, cx),
                    }
                }
            }
            TabAction::Reorder { chat_id, index, .. } => {
                self.move_recent_chat(&chat_id, index);
            }
            // The native client has one pane: there is nowhere to move a tab to.
            TabAction::MoveToPane { .. } => {}
            TabAction::Add => {
                self.focus_search(window, cx);
            }
            TabAction::Unhandled | TabAction::Boundary { .. } => {}
        }
        self.sync_shell(cx);
    }

    /// Moves a chat of the recency history to another place.
    pub(crate) fn move_recent_chat(&mut self, chat_id: &str, index: usize) {
        let Some(from) = self.recent_chat_ids.iter().position(|id| id == chat_id) else {
            return;
        };
        let chat_id = self.recent_chat_ids.remove(from);
        let index = index.min(self.recent_chat_ids.len());
        self.recent_chat_ids.insert(index, chat_id);
    }

    /// Pins or unpins one conversation.
    pub(crate) fn set_chat_pinned(&mut self, chat_id: String, pinned: bool) {
        let Some(chat) = self.store.chat(&chat_id) else {
            return;
        };
        let previous_pinned = chat.pinned;
        self.store.set_chat_pinned(&chat_id, pinned);
        report_failed_request(
            &mut self.store,
            self.rpc
                .request_set_chat_pin(chat_id, pinned, previous_pinned),
        );
    }

    /// Archives or unarchives one conversation.
    pub(crate) fn set_chat_archived(&mut self, chat_id: String, archived: bool) {
        let Some(chat) = self.store.chat(&chat_id) else {
            return;
        };
        let previous_archived = chat.archived;
        self.store.set_chat_archived(&chat_id, archived);
        report_failed_request(
            &mut self.store,
            self.rpc
                .request_set_chat_archive(chat_id, archived, previous_archived),
        );
    }

    /// Mutes or unmutes one conversation.
    ///
    /// port: the origin mutes a conversation for a while, and the moment the
    /// mute ends is computed with the clock of the machine.
    pub(crate) fn set_chat_muted(
        &mut self,
        chat_id: String,
        muted: bool,
        duration_ms: Option<i64>,
    ) {
        let Some(chat) = self.store.chat(&chat_id) else {
            return;
        };
        let previous_muted = chat.muted;
        let previous_mute_until_ms = chat.mute_until_ms;
        let mute_until_ms = if muted {
            match duration_ms {
                Some(duration) if duration > 0 => now_ms().saturating_add(duration),
                _ => MUTE_UNTIL_INDEFINITE,
            }
        } else {
            0
        };
        self.store.set_chat_muted(&chat_id, muted, mute_until_ms);
        report_failed_request(
            &mut self.store,
            self.rpc.request_set_chat_mute(
                chat_id,
                mute_until_ms,
                previous_muted,
                previous_mute_until_ms,
            ),
        );
    }

    /// Blocks or unblocks one conversation.
    pub(crate) fn set_chat_blocked(&mut self, chat_id: String, blocked: bool) {
        let Some(chat) = self.store.chat(&chat_id) else {
            return;
        };
        let previous_blocked = chat.blocked;
        self.store.set_chat_blocked(&chat_id, blocked);
        report_failed_request(
            &mut self.store,
            self.rpc
                .request_set_chat_block(chat_id, blocked, previous_blocked),
        );
    }

    /// Asks the sidecar for the statuses of the profile.
    pub(crate) fn load_statuses(&mut self) {
        report_failed_request(&mut self.store, self.rpc.request_statuses());
    }

    /// Asks the sidecar for the newsletters of the account.
    pub(crate) fn load_newsletters(&mut self) {
        self.newsletters_loading = true;
        report_failed_request(&mut self.store, self.rpc.request_newsletters());
    }

    /// Subscribes to one newsletter with its invite key.
    pub(crate) fn subscribe_newsletter(&mut self, invite_key: String) {
        let key = invite_key.trim().to_owned();
        if key.is_empty() {
            return;
        }
        report_failed_request(&mut self.store, self.rpc.request_subscribe_newsletter(key));
    }

    /// Opens one newsletter and asks for its posts.
    pub(crate) fn select_newsletter(&mut self, jid: String) {
        self.selected_newsletter = Some(jid.clone());
        self.store.set_newsletter_messages(jid.clone(), Vec::new());
        report_failed_request(
            &mut self.store,
            self.rpc
                .request_newsletter_messages(jid, NEWSLETTER_PAGE_SIZE),
        );
    }

    /// Drops one newsletter.
    pub(crate) fn unsubscribe_newsletter(&mut self, jid: String) {
        report_failed_request(
            &mut self.store,
            self.rpc.request_unsubscribe_newsletter(jid),
        );
    }
}
