//! Lo que llega del sidecar: las respuestas, los eventos y los avisos del sistema.

use super::*;

impl Whatfast {
    pub(crate) fn handle_bridge(
        &mut self,
        message: BridgeMessage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.rpc.handle_incoming(message) {
            RpcIncoming::Response { pending, response } => {
                self.handle_response(pending, response, window, cx)
            }
            RpcIncoming::Event(event) => self.handle_event(event, window, cx),
            RpcIncoming::Exited(_) => {
                if self.backend_restarting {
                    return;
                }
                self.store.connection = ConnectionState::Failed;
                let message = i18n::t("Backend stopped. Restart Whatfast to reconnect.");
                self.store.connection_detail = message.into();
                self.store.toast_error = Some(message.into());
                if self.store.screen == Screen::Starting {
                    self.store.screen = Screen::Fatal;
                    self.store.fatal_error = Some(message.into());
                }
            }
            RpcIncoming::Invalid => {
                self.store.toast_error = Some(i18n::t("Ignored an invalid backend envelope").into())
            }
            RpcIncoming::Ignore => {}
        }
        // La columna de iconos se habilita cuando el dispositivo queda
        // emparejado: sin esto se queda en `Pairing` para siempre y los
        // botones de los estados, los canales y los archivados no responden.
        self.sync_shell(cx);
    }

    pub(crate) fn handle_response(
        &mut self,
        pending: PendingRequest,
        response: RpcResponse,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = match response.result {
            Some(result) => result,
            None => {
                // Un sobre sin `result` es un backend roto. Se convierte en
                // error para que corra el rollback del pendiente: antes solo
                // aparecía un toast y el mensaje optimista quedaba pegado en
                // la pantalla.
                self.store.toast_error = Some(i18n::t("Backend returned an empty response").into());
                rpc_response::Result::Error(whatfast_protocol::RpcError {
                    code: "empty_response".into(),
                    message: "the backend answered without a result".into(),
                    retryable: true,
                })
            }
        };
        // The tray of the drafts sends its text with the same RPC as the
        // composer. A row that is waiting closes here: a failed send is taken
        // and a good one falls through, so the message of the chat still lands
        // in the store.
        if let Some(sent) = self.agents_panel.take_send_response(&pending, &result)
            && !sent
        {
            return;
        }
        if let rpc_response::Result::Error(error) = result {
            if matches!(&pending, PendingRequest::OpenContact) {
                // La conversacion no se abrio: la respuesta privada que
                // esperaba por ella no se arma en otra.
                self.pending_private_reply = None;
            }
            if let PendingRequest::Search { generation, .. } = &pending {
                if *generation == self.search_generation {
                    self.search_error = Some(i18n::t("The search failed. Try again.").into());
                }
                return;
            }
            if let PendingRequest::MessagesAround {
                chat_id,
                generation,
                ..
            } = &pending
                && *generation == self.message_generation
            {
                self.search_target_message_id = None;
                self.pending_search_scroll_id = None;
                self.load_selected_chat(chat_id.clone());
                self.store.toast_error = Some(i18n::t("The message could not be found.").into());
                return;
            }
            if matches!(&pending, PendingRequest::MessagesAfter { .. }) {
                self.newer_load_failed = true;
            }
            // The fast mode and the automations keep their own line of error:
            // a toast at the corner does not say which card it belongs to.
            if let PendingRequest::AgentAsk { .. } = &pending {
                self.quick_ask
                    .fail(i18n::t("The agent did not answer. Try again.").to_string());
                cx.notify();
                return;
            }
            if self.automations_panel.take_error(&pending, &error.message) {
                cx.notify();
                return;
            }
            if matches!(&pending, PendingRequest::SendZap { .. }) {
                if let Some(state) = self.zap_composer.as_mut() {
                    state.pending = false;
                    state.error = Some(i18n::t("The Zap could not be sent. Try again.").into());
                }
                cx.notify();
                return;
            }
            match &pending {
                PendingRequest::SendText {
                    chat_id,
                    draft_text,
                    reply_to_message_id,
                    mentions,
                    draft_id: _,
                } => {
                    self.restore_failed_draft(
                        chat_id,
                        draft_text,
                        reply_to_message_id.clone(),
                        mentions,
                        window,
                        cx,
                    );
                }
                PendingRequest::SendImage {
                    chat_id,
                    draft_text,
                    reply_to_message_id,
                    image_path,
                } => {
                    self.restore_failed_draft(
                        chat_id,
                        draft_text,
                        reply_to_message_id.clone(),
                        &[],
                        window,
                        cx,
                    );
                    self.return_failed_image(image_path);
                }
                PendingRequest::SendAttachment {
                    chat_id,
                    draft_text,
                    reply_to_message_id,
                    tray_file,
                } => {
                    if !draft_text.is_empty() || reply_to_message_id.is_some() {
                        self.restore_failed_draft(
                            chat_id,
                            draft_text,
                            reply_to_message_id.clone(),
                            &[],
                            window,
                            cx,
                        );
                    }
                    if let Some((path, kind)) = tray_file {
                        self.return_failed_file(path, *kind);
                    }
                }
                _ => {}
            }
            if matches!(
                &pending,
                PendingRequest::SendSticker | PendingRequest::SendStickerFromLibrary { .. }
            ) {
                self.store.toast_error = Some(
                    if error.code == "not_found" {
                        i18n::t("That sticker is no longer available")
                    } else {
                        i18n::t("The sticker could not be sent. Try again.")
                    }
                    .into(),
                );
                return;
            }
            if matches!(&pending, PendingRequest::RepairRecentReactions { .. })
                && error.code == "not_found"
            {
                return;
            }
            if let PendingRequest::RepairRecentReactions { chat_id } = &pending
                && error.retryable
            {
                self.schedule_reaction_repair_retry(chat_id.clone(), cx);
                return;
            }
            if let PendingRequest::SendReaction {
                chat_id,
                message_id,
                emoji,
                client_reaction_id,
                attempt,
            } = &pending
                && let Some(retry) = reaction_retry(error.retryable, *attempt)
            {
                let chat_id = chat_id.clone();
                let message_id = message_id.clone();
                let emoji = emoji.clone();
                let client_reaction_id = client_reaction_id.clone();
                cx.spawn(async move |this, cx| {
                    Timer::after(retry.delay).await;
                    let _ = this.update(cx, |this, _| {
                        if !this.reaction_intent_is_current(
                            &chat_id,
                            &message_id,
                            &client_reaction_id,
                        ) {
                            return;
                        }
                        this.send_reaction_request(
                            chat_id,
                            message_id,
                            emoji,
                            client_reaction_id,
                            retry.attempt,
                        );
                    });
                })
                .detach();
                return;
            }
            if let PendingRequest::SendReaction {
                chat_id,
                message_id,
                client_reaction_id,
                ..
            } = &pending
            {
                self.clear_reaction_intent_if_current(chat_id, message_id, client_reaction_id);
            }
            if matches!(&pending, PendingRequest::SetTyping) {
                return;
            }
            // The card of the composer is best effort: a page that fails
            // leaves the text without a card, never a toast in the face.
            if let PendingRequest::LinkPreview { url } = &pending {
                if self.composer_link.url == *url {
                    self.composer_link.loading = false;
                }
                return;
            }
            if let PendingRequest::ChatInfo { chat_id } = &pending {
                if let Some(state) = self.chat_info.as_mut()
                    && state.chat_id == *chat_id
                {
                    state.loading = false;
                    state.error = Some(
                        i18n::t("The chat information could not be loaded. Try again.").into(),
                    );
                }
                return;
            }
            if let PendingRequest::MentionDirectory { chat_id } = &pending {
                self.mention_directory_pending.remove(chat_id);
                return;
            }
            if let PendingRequest::Avatar { chat_id } = &pending {
                let retries = self
                    .avatar_retries
                    .get(chat_id)
                    .copied()
                    .unwrap_or_default();
                if let Some(retry) = avatar_retry(error.retryable, retries) {
                    self.avatar_retries.insert(chat_id.clone(), retry.attempt);
                    let retry_chat_id = chat_id.clone();
                    cx.spawn(async move |this, cx| {
                        Timer::after(retry.delay).await;
                        let _ = this.update(cx, |this, cx| {
                            this.avatar_attempted.remove(&retry_chat_id);
                            cx.notify();
                        });
                    })
                    .detach();
                }
                return;
            }
            if let PendingRequest::ParticipantAvatar { participant_id } = &pending {
                let retry_key = format!("participant:{participant_id}");
                let retries = self
                    .avatar_retries
                    .get(&retry_key)
                    .copied()
                    .unwrap_or_default();
                if let Some(retry) = avatar_retry(error.retryable, retries) {
                    self.avatar_retries.insert(retry_key, retry.attempt);
                    let retry_participant_id = participant_id.clone();
                    cx.spawn(async move |this, cx| {
                        Timer::after(retry.delay).await;
                        let _ = this.update(cx, |this, cx| {
                            this.participant_avatar_attempted
                                .remove(&retry_participant_id);
                            cx.notify();
                        });
                    })
                    .detach();
                }
                return;
            }
            if let PendingRequest::BotPicture { url, .. } = &pending {
                // La direccion se suelta para que abrir el chat otra vez la
                // vuelva a pedir: mientras tanto la tarjeta muestra el hueco.
                self.bot_picture_requested.remove(url);
                if !error.retryable {
                    // El enlace firmado ya no sirve y pedirlo otra vez no lo
                    // arregla: la tarjeta lo dice en vez de quedar cargando.
                    self.bot_picture_failures.insert(url.clone());
                    cx.notify();
                }
                return;
            }
            if let PendingRequest::MessageImage {
                chat_id,
                message_id,
            } = &pending
            {
                // Keep the attempt latched so virtualization does not create a
                // retry storm. The row now exposes an explicit retry action.
                let sticker = self
                    .store
                    .message(message_id)
                    .and_then(|message| message.content.as_ref())
                    .is_some_and(|content| {
                        matches!(content, whatfast_protocol::message::Content::Image(image) if image.sticker)
                    });
                let image_key = (chat_id.clone(), message_id.clone());
                self.image_failures.insert(
                    image_key.clone(),
                    if sticker && error.retryable {
                        i18n::t("Couldn't load sticker · Click to retry").into()
                    } else if sticker {
                        i18n::t("That sticker is no longer available").into()
                    } else if error.retryable {
                        i18n::t("Couldn't load photo · Click to retry").into()
                    } else {
                        i18n::t("Photo is no longer available").into()
                    },
                );
                if let Some(pending) = self.pending_image_saves.remove(&image_key) {
                    self.finish_image_save(&pending.batch_id, false, cx);
                }
                self.pump_image_download_queue();
                return;
            }
            if let PendingRequest::MessageSound {
                chat_id,
                message_id,
            } = &pending
            {
                self.sticker_sound_wanted
                    .remove(&(chat_id.clone(), message_id.clone()));
                self.store.toast_error = Some(
                    if error.retryable {
                        i18n::t("The sound could not be downloaded. Try again.")
                    } else {
                        i18n::t("That sticker has no sound")
                    }
                    .into(),
                );
                return;
            }
            if let PendingRequest::MarkRead {
                chat_id,
                previous_unread,
            } = &pending
            {
                if self.store.selected_chat_id.as_deref() != Some(chat_id.as_str()) {
                    self.store.restore_unread(chat_id, *previous_unread);
                    self.store.last_mark_read_id = None;
                } else if error.retryable {
                    // La confirmacion no salio y la conexion puede volver: se
                    // reintenta en unos segundos. Un rechazo de fondo (el
                    // mensaje no esta) no se repite.
                    self.store.last_mark_read_id = None;
                    self.mark_read_retry_at = Some(Instant::now() + MARK_READ_RETRY);
                }
            }
            // The changes below are optimistic: the client shows them before
            // the backend answers, so a failure has to put them back.
            if matches!(pending, PendingRequest::CreateGroup) {
                if let Some(state) = self.create_group.as_mut() {
                    state.pending = false;
                }
                self.store.toast_error = Some(i18n::t("The group could not be created").into());
                return;
            }
            if let PendingRequest::SetChatPin {
                chat_id,
                previous_pinned,
            } = &pending
            {
                self.store.set_chat_pinned(chat_id, *previous_pinned);
                self.store.toast_error =
                    Some(i18n::t("The chat could not be pinned. Try again.").into());
                return;
            }
            if let PendingRequest::SetChatArchive {
                chat_id,
                previous_archived,
            } = &pending
            {
                self.store.set_chat_archived(chat_id, *previous_archived);
                self.store.toast_error =
                    Some(i18n::t("The chat could not be archived. Try again.").into());
                return;
            }
            if let PendingRequest::SetChatMute {
                chat_id,
                previous_muted,
                previous_mute_until_ms,
            } = &pending
            {
                self.store
                    .set_chat_muted(chat_id, *previous_muted, *previous_mute_until_ms);
                self.store.toast_error =
                    Some(i18n::t("The chat could not be muted. Try again.").into());
                return;
            }
            if let PendingRequest::SetChatBlock {
                chat_id,
                previous_blocked,
            } = &pending
            {
                self.store.set_chat_blocked(chat_id, *previous_blocked);
                self.store.toast_error =
                    Some(i18n::t("The chat could not be blocked. Try again.").into());
                return;
            }
            if matches!(&pending, PendingRequest::ClearChat { .. }) {
                self.store.toast_error =
                    Some(i18n::t("The chat could not be cleared. Try again.").into());
                return;
            }
            if matches!(&pending, PendingRequest::DeleteChat { .. }) {
                self.store.toast_error =
                    Some(i18n::t("The chat could not be deleted. Try again.").into());
                return;
            }
            if let PendingRequest::DeleteMessage {
                chat_id,
                message_id,
            } = &pending
            {
                if let Some(previous) = self
                    .pending_message_deletes
                    .remove(&(chat_id.clone(), message_id.clone()))
                {
                    self.store.restore_message(previous);
                }
                self.store.toast_error =
                    Some(i18n::t("The message could not be deleted. Try again.").into());
                return;
            }
            if let PendingRequest::VotePoll {
                chat_id,
                poll_message_id,
                generation,
            } = &pending
            {
                self.rollback_poll_vote(chat_id, poll_message_id, *generation);
                self.store.toast_error =
                    Some(i18n::t("The vote could not be sent. Try again.").into());
                return;
            }
            if let PendingRequest::EditMessage {
                chat_id,
                message_id,
                draft_text,
            } = &pending
            {
                self.restore_failed_edit(chat_id, message_id, draft_text, window, cx);
                self.store.toast_error =
                    Some(i18n::t("The message could not be edited. Try again.").into());
                return;
            }
            if let PendingRequest::OlderHistory { chat_id } = &pending {
                // port: the origin reads the coverage again when the request
                // of more history fails, because the failure moves it.
                report_failed_request(
                    &mut self.store,
                    self.rpc.request_history_coverage(chat_id.clone()),
                );
                self.store.toast_error =
                    Some(i18n::t("The old messages could not be loaded. Try again.").into());
                return;
            }
            if let PendingRequest::Reconnect = &pending {
                self.store.connection = ConnectionState::Offline;
                self.store.connection_detail = i18n::t("Reconnect failed").into();
                self.store.toast_error =
                    Some(i18n::t("WhatsApp could not connect. Try again.").into());
                return;
            }
            if let PendingRequest::IntegrityStatus | PendingRequest::RepairLocalCache = &pending {
                self.integrity_checking = false;
            }
            if let PendingRequest::StorageUsage | PendingRequest::ClearMediaCache = &pending {
                self.storage_clearing = false;
            }
            if let PendingRequest::Stickers = &pending {
                self.sticker_library_loading = false;
            }
            if let PendingRequest::LinkPreview { url } = &pending
                && self.composer_link.url == *url
            {
                // The request never left: the card stays hidden without noise.
                self.composer_link.loading = false;
            }
            if let PendingRequest::Newsletters = &pending {
                self.newsletters_loading = false;
            }
            if let PendingRequest::ChatMedia { chat_id, category } = &pending
                && let Some(state) = self.chat_info.as_mut()
                && state.chat_id == *chat_id
                && state.media_tab == *category
            {
                // A list that failed stops the spinner: the tab shows what it
                // already had instead of waiting forever.
                state.media_loading = false;
            }
            if let PendingRequest::MessageAttachment {
                chat_id,
                message_id,
            } = &pending
            {
                let key = (chat_id.clone(), message_id.clone());
                self.attachment_open_requested = None;
                // Same as the timeout: the save that was waiting for this
                // file is forgotten, so a later download does not save it.
                forget_attachment_request(&mut self.attachment_save_requested, &key);
                self.attachment_failures.insert(
                    key.clone(),
                    if error.retryable {
                        i18n::t("Couldn't download the file · Click to retry").into()
                    } else {
                        i18n::t("That file is no longer available").into()
                    },
                );
                self.store.invalidate_height(message_id);
                self.fail_waiting_video(
                    &key,
                    if error.retryable {
                        i18n::t("Couldn't download the file · Click to retry")
                    } else {
                        i18n::t("That file is no longer available")
                    },
                );
                self.pump_image_download_queue();
                return;
            }
            if matches!(
                &pending,
                PendingRequest::CallPlace | PendingRequest::CallAccept
            ) {
                // A call that the backend refused leaves no bar behind.
                self.store.call = None;
                self.stop_call_audio();
                self.stop_call_video();
            }
            if matches!(
                &pending,
                PendingRequest::CallAudio | PendingRequest::CallVideo
            ) {
                // Fire-and-forget frames: a lost one is not an error to show.
                return;
            }
            if matches!(&pending, PendingRequest::Logout) {
                self.confirming_logout = false;
                self.store.screen = Screen::Fatal;
                self.store.fatal_error = Some(
                    i18n::t("Logout stopped because the local account data could not be cleared. Restart Whatfast.")
                        .into(),
                );
                return;
            }
            if matches!(&pending, PendingRequest::Messages { prepend: true, .. }) {
                self.pending_prepend_anchor = None;
            }
            if matches!(pending, PendingRequest::Hello) {
                self.store.fatal_error =
                    Some(i18n::t("Whatfast could not start. Restart Whatfast.").into());
                self.store.screen = Screen::Fatal;
            } else {
                self.store.toast_error = Some(i18n::t("Something went wrong. Try again.").into());
            }
            return;
        }
        match (pending, result) {
            (PendingRequest::Hello, rpc_response::Result::Hello(hello)) => {
                if hello.protocol_version != PROTOCOL_VERSION {
                    self.store.screen = Screen::Fatal;
                    self.store.fatal_error = Some(
                        i18n::t(
                            "Whatfast and its backend are different versions. Restart Whatfast.",
                        )
                        .into(),
                    );
                } else {
                    self.request(
                        rpc_request::Request::GetAuthState(
                            whatfast_protocol::GetAuthStateRequest {},
                        ),
                        PendingRequest::Auth,
                    );
                    // La lista de conversaciones sale de la base local, no de
                    // la sesion de WhatsApp: se pide ya mismo, en paralelo,
                    // para que la ventana muestre el chat sin esperar al
                    // handshake.
                    self.load_chats(String::new());
                    // El sidecar abre la sesion recien cuando alguien se lo
                    // pide. Sin esto la cuenta vinculada tarda en conectar y
                    // la ventana cree que no hay dispositivo. Un dispositivo
                    // sin vincular responde que no arranco nada, sin efectos.
                    self.request_reconnect();
                }
            }
            (PendingRequest::Auth, rpc_response::Result::AuthState(auth)) => {
                if auth.paired {
                    // Solo una cuenta vinculada informa el estado de la
                    // conexion. Un "sin vincular" es la sesion todavia sin
                    // abrir: su `Offline` no es una conexion perdida y no
                    // tiene que pisar el "conectando" del arranque.
                    self.store.connection = auth.connection_state();
                    self.auth_probe = 0;
                    self.account_ready = true;
                    // Si la lista de la base local ya llego, no se vuelve a
                    // la pantalla de sincronizacion: el usuario ya esta en
                    // sus conversaciones.
                    if self.store.screen != Screen::Chats {
                        self.store.screen = Screen::Syncing;
                        self.load_chats(String::new());
                    }
                    // port: the origin reads the status of the sync with the
                    // state of the account, in the same round trip.
                    self.load_sync_status();
                } else if self.auth_probe < AUTH_PROBE_ATTEMPTS && !self.account_ready {
                    // El sidecar abre la sesion despues del saludo, y
                    // mientras no la tiene contesta "sin vincular": si se le
                    // cree a la primera, la ventana muestra el QR por un
                    // segundo y despues entra sola. Se vuelve a preguntar
                    // antes de mandar al usuario a vincular.
                    self.auth_probe += 1;
                    self.schedule_auth_probe(window, cx);
                } else {
                    self.store.connection = auth.connection_state();
                    self.request_pairing();
                }
            }
            (PendingRequest::Chats { cursor }, rpc_response::Result::ListChats(page)) => {
                let newest_chat_id = if cursor.is_empty() {
                    page.chats.first().map(|chat| chat.id.clone())
                } else {
                    None
                };
                // Una cuenta sin conversaciones guardadas no pasa a la lista:
                // la pantalla sigue en arranque hasta que la cuenta diga si
                // hay un dispositivo vinculado o no.
                let has_chats = !page.chats.is_empty();
                // Una cuenta que ya tiene conversaciones guardadas no esta en
                // su primera importacion: los sonidos y los avisos de los
                // mensajes quedan listos aunque WhatsApp no mande historia en
                // este arranque.
                if has_chats && !self.store.sync_active {
                    self.store.mark_sync_ready();
                }
                self.store.replace_chat_page(
                    &cursor,
                    page.chats,
                    page.total_count,
                    page.next_cursor,
                );
                if has_chats
                    || !cursor.is_empty()
                    || self.account_ready
                    || self.store.screen != Screen::Starting
                {
                    self.store.screen = Screen::Chats;
                }
                // Repair the newest chat proactively so legacy reactions are
                // restored even before the user clicks back into it after an
                // upgrade. Other affected chats remain lazy-on-open.
                if let Some(chat_id) = newest_chat_id {
                    self.repair_recent_reactions(chat_id);
                }
            }
            (
                PendingRequest::Search { query, generation },
                rpc_response::Result::SearchLocal(results),
            ) if generation == self.search_generation && self.search_query.trim() == query => {
                self.search_results = SearchResults {
                    contacts: results.contacts,
                    groups: results.groups,
                    messages: results.messages,
                };
                self.search_highlighted = 0;
                self.search_error = None;
                self.search_scroll.scroll_to_item(0, ScrollStrategy::Top);
            }
            (PendingRequest::OpenContact, rpc_response::Result::OpenContact(opened)) => {
                if let Some(chat) = opened.chat {
                    let chat_id = chat.id.clone();
                    self.store.upsert_chat(chat);
                    // La conversacion que pidio el enlace de afuera abre con el
                    // texto que trajo la web en el compositor.
                    if self.pending_link.as_ref().is_some_and(|link| {
                        link.kind == crate::deeplink::LinkKind::Chat
                            && phone_of_chat(&chat_id) == Some(link.phone.as_str())
                    }) && let Some(link) = self.pending_link.take()
                    {
                        self.pending_link_at = None;
                        self.apply_link_draft(&chat_id, &link.text);
                    }
                    self.clear_search(window, cx);
                    self.open_chat(chat_id, window, cx);
                    if let Some(private) = self.pending_private_reply.take() {
                        self.private_reply = Some(private);
                        cx.notify();
                    }
                }
            }
            (
                PendingRequest::MessagesAround {
                    chat_id,
                    message_id,
                    generation,
                },
                rpc_response::Result::ListMessagesAround(page),
            ) if self.store.selected_chat_id.as_deref() == Some(chat_id.as_str())
                && generation == self.message_generation
                && page.anchor_message_id == message_id =>
            {
                self.store
                    .replace_message_window(page.messages, page.has_older, page.has_newer);
                self.pending_search_scroll_id = Some(message_id.clone());
                self.search_target_message_id = Some(message_id.clone());
                cx.spawn(async move |this, cx| {
                    Timer::after(Duration::from_secs(3)).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.search_target_message_id.as_deref() == Some(message_id.as_str()) {
                            this.search_target_message_id = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            (
                PendingRequest::OpenMessageWindow {
                    chat_id,
                    generation,
                },
                rpc_response::Result::OpenMessageWindow(page),
            ) if self.store.selected_chat_id.as_deref() == Some(chat_id.as_str())
                && generation == self.message_generation =>
            {
                self.store
                    .replace_message_window(page.messages, page.has_older, page.has_newer);
                let nothing_unread = page.first_unread_message_id.is_empty();
                if nothing_unread {
                    self.scroll_to_bottom_generation = Some(generation);
                } else {
                    self.pending_top_scroll_id = Some(page.first_unread_message_id);
                }
                // Mark read on open unconditionally so the badge clears
                // even if list render gate has not fired.
                self.mark_read();
                // Las fotos de las respuestas de bots que trae la ventana.
                self.queue_bot_pictures(&chat_id);
                self.pump_image_download_queue();
            }
            (
                PendingRequest::MessagesAfter {
                    chat_id,
                    generation,
                },
                rpc_response::Result::ListMessagesAfter(page),
            ) if self.store.selected_chat_id.as_deref() == Some(chat_id.as_str())
                && generation == self.message_generation =>
            {
                let added = !page.messages.is_empty();
                self.store
                    .append_newer_messages(page.messages, page.has_more);
                if added && !self.messages_scrolled_up {
                    self.scroll_to_bottom_generation = Some(generation);
                }
            }
            (PendingRequest::Avatar { chat_id }, rpc_response::Result::GetChatAvatar(avatar))
                if avatar.chat_id == chat_id =>
            {
                let missing = avatar.avatar_path.is_empty();
                self.store.set_chat_avatar(&chat_id, avatar.avatar_path);
                self.avatar_retries.remove(&chat_id);
                if missing {
                    // Una cuenta sin foto contesta vacio, y el cuadro que
                    // pinta el placeholder vuelve a pedir la foto. Soltar el
                    // marcador en el acto dejaba la ventana pidiendo el
                    // avatar a cada cuadro: 90 peticiones por segundo y el
                    // nucleo a tope mientras el chat sin foto estaba
                    // abierto. Se vuelve a pedir sola dentro de un rato, como
                    // la de un participante.
                    cx.spawn(async move |this, cx| {
                        Timer::after(AVATAR_REFRESH).await;
                        let _ = this.update(cx, |this, cx| {
                            this.avatar_attempted.remove(&chat_id);
                            cx.notify();
                        });
                    })
                    .detach();
                } else {
                    // El avatar es una foto local: si el backend vuelve a
                    // mandar el chat sin ella, la app la pide de nuevo (el
                    // origen hace lo mismo cuando el camino del avatar viene
                    // vacio).
                    self.avatar_attempted.remove(&chat_id);
                }
            }
            (
                PendingRequest::ParticipantAvatar { participant_id },
                rpc_response::Result::GetParticipantAvatar(avatar),
            ) if avatar.participant_id == participant_id => {
                self.store
                    .set_participant_avatar(participant_id.clone(), avatar.avatar_path);
                self.avatar_retries
                    .remove(&format!("participant:{participant_id}"));
                cx.spawn(async move |this, cx| {
                    Timer::after(AVATAR_REFRESH).await;
                    let _ = this.update(cx, |this, cx| {
                        this.participant_avatar_attempted.remove(&participant_id);
                        cx.notify();
                    });
                })
                .detach();
            }
            (
                PendingRequest::Messages {
                    chat_id,
                    prepend,
                    generation,
                },
                rpc_response::Result::ListMessages(page),
            ) if self.store.selected_chat_id.as_deref() == Some(chat_id.as_str())
                && generation == self.message_generation =>
            {
                self.store.has_older_messages = page.has_more;
                if prepend {
                    self.store.prepend_messages(page.messages);
                } else {
                    for message in page.messages {
                        self.store.upsert_message(message);
                    }
                    self.scroll_to_bottom_generation = Some(generation);
                    // La conversacion que se acaba de abrir deja sus audios
                    // pedidos: el primero que el usuario toque ya esta.
                    self.queue_chat_audios(&chat_id, AUDIO_PREFETCH_PER_CHAT);
                    // Las fotos de las respuestas de bots del chat abierto.
                    self.queue_bot_pictures(&chat_id);
                    self.pump_image_download_queue();
                }
            }
            (PendingRequest::SendText { .. }, rpc_response::Result::SendText(sent)) => {
                if let Some(message) = sent.message {
                    self.store.upsert_message(message);
                    self.scroll_to_bottom_generation = Some(self.message_generation);
                    self.play_sent_sound();
                }
            }
            (
                PendingRequest::InteractiveReply { .. },
                rpc_response::Result::SendInteractiveReply(sent),
            ) => {
                if let Some(message) = sent.message {
                    self.store.upsert_message(message);
                    self.scroll_to_bottom_generation = Some(self.message_generation);
                    self.play_sent_sound();
                }
            }
            (PendingRequest::SendImage { .. }, rpc_response::Result::SendImage(sent)) => {
                if let Some(message) = sent.message {
                    self.store.upsert_message(message);
                    self.scroll_to_bottom_generation = Some(self.message_generation);
                    self.play_sent_sound();
                }
            }
            (PendingRequest::SendZap { .. }, rpc_response::Result::SendImage(sent)) => {
                if let Some(message) = sent.message {
                    self.finish_zap_sent(message, window, cx);
                }
            }
            (PendingRequest::SetTyping, rpc_response::Result::SetTyping(_)) => {}
            (PendingRequest::ChatInfo { chat_id }, rpc_response::Result::GetChatInfo(info)) => {
                if let Some(chat) = info.chat.clone() {
                    self.store.upsert_chat(chat);
                }
                self.mention_directories
                    .insert(chat_id.clone(), info.participants.clone());
                if let Some(state) = self.chat_info.as_mut()
                    && state.chat_id == chat_id
                {
                    state.loading = false;
                    state.error = None;
                    state.info = Some(info);
                }
            }
            (
                PendingRequest::ChatMedia { chat_id, category },
                rpc_response::Result::ListChatMedia(resp),
            ) => {
                if let Some(state) = self.chat_info.as_mut()
                    && state.chat_id == chat_id
                {
                    state.media_counts = Some((resp.media_count, resp.doc_count, resp.link_count));
                    if state.media_tab == category {
                        state.media_loading = false;
                        state.media_items = resp.messages;
                    }
                }
            }
            (
                PendingRequest::MentionDirectory { chat_id },
                rpc_response::Result::GetChatInfo(info),
            ) => {
                self.mention_directory_pending.remove(&chat_id);
                if let Some(chat) = info.chat.clone() {
                    self.store.upsert_chat(chat);
                }
                self.mention_directories.insert(chat_id, info.participants);
            }
            (PendingRequest::SendSticker, rpc_response::Result::SendSticker(sent)) => {
                if let Some(message) = sent.message {
                    let sent_to_selected_chat =
                        self.store.selected_chat_id.as_deref() == Some(message.chat_id.as_str());
                    self.store.upsert_message(message);
                    if sent_to_selected_chat {
                        self.scroll_to_bottom_generation = Some(self.message_generation);
                    }
                    self.play_sent_sound();
                }
            }
            (
                PendingRequest::BotPicture { url, .. },
                rpc_response::Result::GetBotPicture(picture),
            ) if picture.url == *url => {
                if !picture.local_path.is_empty() {
                    self.bot_pictures
                        .insert(picture.url.clone(), picture.local_path.clone());
                }
                self.pump_image_download_queue();
                cx.notify();
            }
            (
                PendingRequest::MessageImage {
                    chat_id,
                    message_id,
                },
                rpc_response::Result::GetMessageImage(image),
            ) if image.chat_id == chat_id && image.message_id == message_id => {
                let key = (chat_id.clone(), message_id.clone());
                if image.image_path.is_empty() {
                    let sticker = self
                        .store
                        .message(&message_id)
                        .and_then(|message| message.content.as_ref())
                        .is_some_and(|content| {
                            matches!(content, whatfast_protocol::message::Content::Image(image) if image.sticker)
                        });
                    let label = if sticker {
                        i18n::t("That sticker is no longer available")
                    } else {
                        i18n::t("Photo is no longer available")
                    };
                    self.image_failures.insert(key.clone(), label.into());
                    // The save that was waiting for this photo cannot copy
                    // it: closing the batch here keeps the toast from saying
                    // "Downloading N/M" forever.
                    if let Some(pending) = self.pending_image_saves.remove(&key) {
                        self.finish_image_save(&pending.batch_id, false, cx);
                    }
                } else {
                    self.image_failures.remove(&key);
                    let image_path = image.image_path.clone();
                    let thumbnail_path = image.thumbnail_path.clone();
                    self.store.set_message_image_paths(
                        &chat_id,
                        &message_id,
                        image_path.clone(),
                        thumbnail_path.clone(),
                    );
                    self.pump_image_download_queue();
                    // La llegada del archivo tambien resuelve una peticion de
                    // guardado que estaba esperando la descarga.
                    if let Some(pending) = self.pending_image_saves.remove(&key) {
                        let source = if !image_path.is_empty() {
                            image_path
                        } else {
                            thumbnail_path
                        };
                        if !source.is_empty() && Path::new(&source).is_file() {
                            let suggested_name =
                                with_source_extension(&pending.suggested_name, Path::new(&source));
                            self.copy_image_for_batch(
                                PathBuf::from(source),
                                pending.directory,
                                suggested_name,
                                pending.batch_id,
                                window,
                                cx,
                            );
                        } else {
                            self.finish_image_save(&pending.batch_id, false, cx);
                        }
                    }
                }
            }
            (
                PendingRequest::SendReaction {
                    chat_id,
                    message_id,
                    client_reaction_id,
                    ..
                },
                rpc_response::Result::SendReaction(sent),
            ) => {
                if let Some(reaction) = sent.reaction
                    && reaction.chat_id == chat_id
                    && reaction.message_id == message_id
                {
                    self.store.apply_reaction(reaction, sent.removed);
                    self.refresh_reaction_details();
                }
                self.clear_reaction_intent_if_current(&chat_id, &message_id, &client_reaction_id);
            }
            (
                PendingRequest::RepairRecentReactions { chat_id },
                rpc_response::Result::RepairRecentReactions(repair),
            ) if repair.chat_id == chat_id => {
                // A peer history request can be accepted without a response
                // ever arriving (for example if the primary goes offline).
                // Keep a bounded fallback retry armed in both the requested
                // and rate-limited cases; completed jobs become a silent
                // not_found on the harmless later probe.
                self.schedule_reaction_repair_retry(chat_id, cx);
            }
            (PendingRequest::Logout, rpc_response::Result::Logout(_)) => {
                self.begin_pairing();
            }
            (PendingRequest::SyncStatus, rpc_response::Result::SyncStatus(status)) => {
                if let Some(status) = status.status {
                    self.store.apply_sync_status(status);
                }
            }
            (
                PendingRequest::OlderHistory { .. },
                rpc_response::Result::RequestOlderHistory(response),
            ) => {
                if let Some(coverage) = response.coverage {
                    self.store.set_history_coverage(coverage);
                }
            }
            (
                PendingRequest::HistoryCoverage { .. },
                rpc_response::Result::GetChatHistoryCoverage(response),
            ) => {
                if let Some(coverage) = response.coverage {
                    self.store.set_history_coverage(coverage);
                }
            }
            (
                PendingRequest::HistoryOverview,
                rpc_response::Result::GetHistoryOverview(response),
            ) => {
                if let Some(overview) = response.overview {
                    self.store.set_history_overview(overview);
                }
            }
            (
                PendingRequest::IntegrityStatus,
                rpc_response::Result::GetIntegrityStatus(response),
            ) => {
                self.integrity_checking = false;
                if let Some(status) = response.status {
                    self.store.set_integrity_status(status);
                }
            }
            (
                PendingRequest::RepairLocalCache,
                rpc_response::Result::RepairLocalCache(response),
            ) => {
                self.integrity_checking = false;
                if let Some(status) = response.status {
                    self.store.set_integrity_status(status);
                }
                // port: the origin reloads the chats and the open
                // conversations after the repair, because the cache changed.
                self.load_chats(String::new());
                if self.store.selected_chat_id.is_some() {
                    self.refresh_latest();
                }
            }
            (PendingRequest::StorageUsage, rpc_response::Result::StorageUsage(response)) => {
                self.storage_usage = Some(response);
            }
            (PendingRequest::ClearMediaCache, rpc_response::Result::ClearMediaCache(response)) => {
                let freed = response.freed_bytes;
                let files = response.deleted_files;
                self.storage_usage = response.usage;
                self.storage_clearing = false;
                // The files of the avatars went with the rest of the cache:
                // the paths of this session would paint a hole, so they go
                // back to empty and the next paint asks for the picture.
                self.store.forget_avatars();
                self.store.forget_media_presence();
                self.avatar_attempted.clear();
                self.participant_avatar_attempted.clear();
                // The rows that pointed at the deleted files were reset by
                // the sidecar: the next paint of a bubble asks for the file
                // again, so the open conversation reloads its messages.
                if self.store.selected_chat_id.is_some() {
                    self.refresh_latest();
                }
                let freed = crate::attachments::format_bytes(freed);
                if files == 0 {
                    self.store.toast_info = Some(i18n::t("There was nothing to clear.").into());
                } else if freed.is_empty() {
                    let files = files.to_string();
                    self.store.toast_info = Some(i18n::t_args(
                        "The media cache was cleared. {files} files deleted.",
                        &[("files", files.as_str())],
                    ));
                } else {
                    self.store.toast_info = Some(i18n::t_args(
                        "The media cache was cleared. {size} freed.",
                        &[("size", freed.as_str())],
                    ));
                }
            }
            (PendingRequest::Reconnect, rpc_response::Result::Reconnect(reconnect)) => {
                // El arranque tambien pide reconectar: solo un rechazo real
                // deja su motivo a la vista, y nunca pisa una conexion viva.
                if !reconnect.started && self.store.connection != ConnectionState::Connected {
                    self.store.connection_detail =
                        i18n::t("WhatsApp is not linked on this device").into();
                }
            }
            (PendingRequest::SendAttachment { .. }, rpc_response::Result::SendAttachment(sent)) => {
                if let Some(message) = sent.message {
                    let sent_to_selected_chat =
                        self.store.selected_chat_id.as_deref() == Some(message.chat_id.as_str());
                    self.store.upsert_message(message);
                    if sent_to_selected_chat {
                        self.scroll_to_bottom_generation = Some(self.message_generation);
                    }
                    self.play_sent_sound();
                }
            }
            (PendingRequest::SendZap { .. }, rpc_response::Result::SendAttachment(sent)) => {
                if let Some(message) = sent.message {
                    self.finish_zap_sent(message, window, cx);
                }
            }
            (
                PendingRequest::MessageAttachment {
                    chat_id,
                    message_id,
                },
                rpc_response::Result::GetMessageAttachment(response),
            ) if response.chat_id == chat_id && response.message_id == message_id => {
                let key = (chat_id.clone(), message_id.clone());
                if response.local_path.is_empty() {
                    self.attachment_open_requested = None;
                    self.attachment_save_requested = None;
                    // El video que esperaba este archivo no queda colgado en
                    // "descargando": se avisa en su propia burbuja.
                    if self.attachment_play_requested.as_ref() == Some(&key) {
                        self.attachment_play_requested = None;
                        self.video.waiting = false;
                        self.video.error = Some(i18n::t("That file is no longer available").into());
                    }
                    self.attachment_failures
                        .insert(key, i18n::t("That file is no longer available").into());
                    self.store.invalidate_height(&message_id);
                } else {
                    self.attachment_failures.remove(&key);
                    self.store.set_message_attachment_path(
                        &chat_id,
                        &message_id,
                        response.local_path.clone(),
                    );
                    // El video que el usuario mando a reproducir antes de que
                    // el archivo estuviera: arranca ahora, en la burbuja.
                    if self.attachment_play_requested.as_ref() == Some(&key) {
                        self.attachment_play_requested = None;
                        self.video.waiting = false;
                        self.video.error = None;
                        self.video.path = response.local_path.clone();
                        self.video.active = true;
                        self.video.playing = true;
                        self.video_engine
                            .play(key.clone(), Path::new(&response.local_path));
                        if let Some((pending_key, target)) = self.video_seek_pending.take()
                            && pending_key == key
                            && target > 0.0
                        {
                            self.video.seek_generation += 1;
                            self.video.position = target;
                            self.video_engine.seek(target, self.video.seek_generation);
                        }
                        self.start_video_tick(window, cx);
                    }
                    // The user asked to open the file before it was in the
                    // disk: a voice note plays here, and any other file goes
                    // to the program of the system now.
                    if self.attachment_open_requested.as_ref() == Some(&key) {
                        self.attachment_open_requested = None;
                        let voice = self
                            .store
                            .message(&message_id)
                            .and_then(|message| match message.content.as_ref() {
                                Some(whatfast_protocol::message::Content::Attachment(
                                    attachment,
                                )) => Some(attachment.voice_note),
                                _ => None,
                            })
                            .unwrap_or(false);
                        if voice {
                            self.toggle_voice_note(
                                &chat_id,
                                &message_id,
                                &response.local_path,
                                window,
                                cx,
                            );
                        } else {
                            self.open_file_with_the_system(&response.local_path, cx);
                        }
                    }
                    // The user pressed the arrow of the download before the
                    // file was here: it goes to the folder now, without
                    // opening it.
                    if self.attachment_save_requested.as_ref() == Some(&key) {
                        self.attachment_save_requested = None;
                        let name = self.message_attachment(&message_id).and_then(|attachment| {
                            self.attachment_download_name(&message_id, &attachment)
                        });
                        self.save_file_to_downloads(
                            PathBuf::from(&response.local_path),
                            name,
                            window,
                            cx,
                        );
                    }
                    self.pump_image_download_queue();
                }
            }
            (
                PendingRequest::MessageSound {
                    chat_id,
                    message_id,
                },
                rpc_response::Result::GetMessageSound(response),
            ) if response.chat_id == chat_id && response.message_id == message_id => {
                let key = (chat_id.clone(), message_id.clone());
                if response.local_path.is_empty() {
                    self.sticker_sound_wanted.remove(&key);
                    self.store.toast_error = Some(i18n::t("That sticker has no sound").into());
                } else {
                    self.store.set_message_audio_sticker_path(
                        &chat_id,
                        &message_id,
                        response.local_path.clone(),
                    );
                    // El sonido arranca solo si el usuario lo habia pedido:
                    // una descarga que nadie espera no hace ruido.
                    if self.sticker_sound_wanted.remove(&key) {
                        self.play_sticker_sound(
                            &chat_id,
                            &message_id,
                            &response.local_path,
                            window,
                            cx,
                        );
                    }
                }
            }
            (PendingRequest::Stickers, rpc_response::Result::ListStickers(response)) => {
                self.sticker_library_loading = false;
                self.store.set_sticker_packs(response.packs);
                // Un aviso que llego durante el pedido deja la marca puesta:
                // el barrido de un segundo pide la lista una vez mas, ya con
                // los archivos que terminaron de bajar.
            }
            (
                PendingRequest::LinkPreview { url },
                rpc_response::Result::GetLinkPreview(response),
            ) => {
                // A late answer for a link that is already gone is thrown
                // away: the draft moved on.
                if self.composer_link.url == url {
                    self.composer_link.loading = false;
                    match response.preview {
                        Some(card)
                            if !card.title.trim().is_empty()
                                || !card.description.trim().is_empty() =>
                        {
                            self.composer_link.title = card.title;
                            self.composer_link.description = card.description;
                        }
                        _ => {
                            // The page had no card. The url stays so the same
                            // draft does not ask again, but nothing is drawn.
                            self.composer_link.title.clear();
                            self.composer_link.description.clear();
                        }
                    }
                }
            }
            (
                PendingRequest::SendStickerFromLibrary { .. },
                rpc_response::Result::SendStickerFromLibrary(sent),
            ) => {
                if let Some(message) = sent.message {
                    let sent_to_selected_chat =
                        self.store.selected_chat_id.as_deref() == Some(message.chat_id.as_str());
                    self.store.upsert_message(message);
                    if sent_to_selected_chat {
                        self.scroll_to_bottom_generation = Some(self.message_generation);
                    }
                    self.play_sent_sound();
                }
            }
            (
                PendingRequest::SendContact { chat_id, .. },
                rpc_response::Result::SendContact(sent),
            ) => {
                if let Some(message) = sent.message {
                    let sent_to_selected =
                        self.store.selected_chat_id.as_deref() == Some(chat_id.as_str());
                    self.store.upsert_message(message);
                    if sent_to_selected {
                        self.scroll_to_bottom_generation = Some(self.message_generation);
                    }
                    self.play_sent_sound();
                }
            }
            (PendingRequest::JoinGroup { .. }, rpc_response::Result::JoinGroup(joined)) => {
                if let Some(chat) = joined.chat {
                    let chat_id = chat.id.clone();
                    self.store.upsert_chat(chat);
                    if joined.pending_approval {
                        self.store.toast_error = Some(
                            i18n::t("The group is waiting for an admin to approve the entry")
                                .into(),
                        );
                    }
                    self.open_chat(chat_id, window, cx);
                }
            }
            (
                PendingRequest::ForwardMessage { target_chat_id, .. },
                rpc_response::Result::ForwardMessage(sent),
            ) => {
                if let Some(message) = sent.message {
                    let sent_to_selected_chat =
                        self.store.selected_chat_id.as_deref() == Some(target_chat_id.as_str());
                    self.store.upsert_message(message);
                    if sent_to_selected_chat {
                        self.scroll_to_bottom_generation = Some(self.message_generation);
                    }
                    self.play_sent_sound();
                }
            }
            (PendingRequest::EditMessage { .. }, rpc_response::Result::EditMessage(edited)) => {
                if let Some(message) = edited.message {
                    self.store.upsert_message(message);
                    self.scroll_to_bottom_generation = Some(self.message_generation);
                }
            }
            (
                PendingRequest::DeleteMessage {
                    chat_id,
                    message_id,
                },
                rpc_response::Result::DeleteMessage(deleted),
            ) => {
                self.pending_message_deletes
                    .remove(&(chat_id.clone(), message_id.clone()));
                if let Some(message) = deleted.message {
                    self.store.upsert_message(message);
                }
            }
            (
                PendingRequest::SetMessagePin {
                    chat_id,
                    message_id,
                    generation,
                },
                rpc_response::Result::SetMessagePin(_),
            ) => {
                // port: the origin reloads the pinned messages when the pin
                // that is still the current one settles.
                let key = (chat_id.clone(), message_id.clone());
                if self.pin_generations.get(&key).copied() == Some(generation) {
                    self.load_pinned_messages(chat_id);
                }
            }
            (
                PendingRequest::PinnedMessages { chat_id },
                rpc_response::Result::ListPinnedMessages(response),
            ) => {
                self.store.set_pinned_messages(chat_id, response.pins);
            }
            (PendingRequest::CreatePoll { .. }, rpc_response::Result::CreatePoll(created)) => {
                if let Some(message) = created.message {
                    self.store.upsert_message(message);
                    self.scroll_to_bottom_generation = Some(self.message_generation);
                    self.play_sent_sound();
                }
            }
            (
                PendingRequest::VotePoll {
                    chat_id,
                    poll_message_id,
                    generation,
                },
                rpc_response::Result::VotePoll(voted),
            ) => {
                let key = (chat_id.clone(), poll_message_id.clone());
                let current = self.poll_vote_generations.get(&key).copied() == Some(generation);
                if current {
                    self.pending_poll_votes.remove(&key);
                    if let Some(message) = voted.message {
                        self.store.upsert_message(message);
                    }
                }
            }
            (PendingRequest::Statuses, rpc_response::Result::ListStatuses(response)) => {
                // La foto de los que subieron un estado se pide apenas llega
                // la lista: el tope de descargas del cliente deja salir unas
                // pocas y el resto se queda con la foto del chat.
                let senders: Vec<String> = response
                    .groups
                    .iter()
                    .map(|group| group.sender_id.clone())
                    .collect();
                self.store.set_statuses(response.chat_id, response.groups);
                for sender in senders {
                    self.load_participant_avatar(sender);
                }
                // With the gallery on, the statuses that just arrived are
                // fetched now: the cards show them all together.
                if self.settings.statuses_gallery {
                    self.download_status_media();
                }
                cx.notify();
            }
            (
                PendingRequest::SubscribeNewsletter,
                rpc_response::Result::SubscribeNewsletter(response),
            ) => {
                if let Some(newsletter) = response.newsletter {
                    let jid = newsletter.jid.clone();
                    self.store.add_newsletter(newsletter);
                    self.select_newsletter(jid);
                }
            }
            (PendingRequest::Newsletters, rpc_response::Result::ListNewsletters(response)) => {
                self.newsletters_loading = false;
                self.store.set_newsletters(response.newsletters);
            }
            (
                PendingRequest::NewsletterMessages { jid },
                rpc_response::Result::ListNewsletterMessages(response),
            ) => {
                self.store.set_newsletter_messages(jid, response.messages);
            }
            (
                PendingRequest::UnsubscribeNewsletter { jid },
                rpc_response::Result::UnsubscribeNewsletter(_),
            ) => {
                if self.store.remove_newsletter(&jid)
                    && self.selected_newsletter.as_deref() == Some(&jid)
                {
                    self.selected_newsletter = None;
                    self.store.set_newsletter_messages(jid, Vec::new());
                }
            }
            (PendingRequest::SetChatPin { .. }, rpc_response::Result::SetChatPin(response)) => {
                if let Some(chat) = response.chat {
                    self.store.upsert_chat(chat);
                }
            }
            (
                PendingRequest::SetChatArchive { .. },
                rpc_response::Result::SetChatArchive(response),
            ) => {
                if let Some(chat) = response.chat {
                    self.store.upsert_chat(chat);
                }
            }
            (PendingRequest::SetChatMute { .. }, rpc_response::Result::SetChatMute(response)) => {
                if let Some(chat) = response.chat {
                    self.store.upsert_chat(chat);
                }
            }
            (PendingRequest::SetChatBlock { .. }, rpc_response::Result::SetChatBlock(response)) => {
                if let Some(chat) = response.chat {
                    self.store.upsert_chat(chat);
                }
            }
            (PendingRequest::ClearChat { chat_id }, rpc_response::Result::ClearChat(response)) => {
                self.apply_chat_cleared(&chat_id, response.chat);
            }
            (
                PendingRequest::DeleteChat { chat_id },
                rpc_response::Result::DeleteChat(response),
            ) => {
                let target = if response.chat_id.is_empty() {
                    chat_id
                } else {
                    response.chat_id
                };
                self.apply_chat_deleted(&target, window, cx);
            }
            (PendingRequest::Shutdown, rpc_response::Result::Shutdown(_)) => {
                self.store.toast_error =
                    Some(i18n::t("The local backend was asked to stop").into());
            }
            (PendingRequest::AgentAsk { .. }, rpc_response::Result::AgentAsk(answer)) => {
                // The answer goes to the composer of the chat it was asked
                // about: the user reads it and decides, so nothing is sent.
                if let Some((chat_id, text)) = self.quick_ask.take_answer(answer.text) {
                    if self.store.selected_chat_id.as_deref() == Some(chat_id.as_str()) {
                        self.apply_agent_answer(text, window, cx);
                    } else if let Some(draft) = self.chat_drafts.get_mut(&chat_id) {
                        // The chat changed while the agent was writing: the
                        // answer waits in the draft of its own conversation.
                        // If the user already wrote there, the answer is added
                        // below; it never replaces what the user typed.
                        if draft.text.trim().is_empty() {
                            draft.text = text;
                        } else {
                            draft.text = format!("{}\n{}", draft.text.trim_end(), text);
                        }
                    } else {
                        self.chat_drafts.insert(
                            chat_id,
                            ChatDraft {
                                text,
                                ..ChatDraft::default()
                            },
                        );
                    }
                    self.drafts_dirty = true;
                }
            }
            (PendingRequest::Schedules, rpc_response::Result::ScheduleList(list)) => {
                self.automations_panel.set_schedules(list.schedules);
            }
            (PendingRequest::SchedulePut, rpc_response::Result::SchedulePut(response)) => {
                if self.automations_panel.take_put(&response) {
                    self.automations_panel.close_form(window, cx);
                    crate::automations_panel::load(self);
                }
            }
            (
                PendingRequest::SchedulePause { .. },
                rpc_response::Result::SchedulePause(response),
            ) => {
                if self.automations_panel.take_pause(&response) {
                    crate::automations_panel::load(self);
                }
            }
            (
                PendingRequest::ScheduleRemove { .. },
                rpc_response::Result::ScheduleRemove(response),
            ) => {
                self.automations_panel.take_remove(&response);
                crate::automations_panel::load(self);
            }
            (PendingRequest::CallPlace, rpc_response::Result::CallPlace(response)) => {
                // A placed call has no id until this answer: the updates and
                // the hang up of the backend carry the one it gives here.
                match self.store.call.as_mut() {
                    Some(call) => call.placed(response.call_id),
                    // The user hung up before the id arrived: the call would
                    // keep ringing on the other phone with nobody to end it.
                    None => {
                        self.request(
                            rpc_request::Request::CallHangup(
                                whatfast_protocol::CallHangupRequest {
                                    call_id: response.call_id,
                                },
                            ),
                            PendingRequest::CallHangup,
                        );
                    }
                }
            }
            (PendingRequest::CallAccept, rpc_response::Result::CallAccept(_)) => {
                if let Some(call) = self.store.call.as_mut() {
                    call.phase = "connecting".into();
                }
            }
            (PendingRequest::CreateGroup, rpc_response::Result::CreateGroup(response)) => {
                if let Some(state) = self.create_group.as_mut() {
                    state.pending = false;
                }
                let Some(chat) = response.chat else {
                    self.store.toast_error = Some(i18n::t("The group could not be created").into());
                    return;
                };
                let chat_id = chat.id.clone();
                self.store.upsert_chat(chat);
                self.create_group = None;
                self.open_chat(chat_id, window, cx);
            }
            _ => {}
        }
    }

    pub(crate) fn handle_event(
        &mut self,
        event: BackendEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match observe_event_sequence(self.last_event_sequence, event.sequence) {
            SequenceObservation::Invalid | SequenceObservation::Stale => return,
            SequenceObservation::Gap { last, received } => {
                self.store.toast_error = Some(i18n::t_args(
                    "Backend event gap ({last} → {received}); refreshing local state",
                    &[
                        ("last", &last.to_string()),
                        ("received", &received.to_string()),
                    ],
                ));
                self.load_chats(String::new());
                if self.store.selected_chat_id.is_some() {
                    self.refresh_latest();
                }
            }
            SequenceObservation::Accept => {}
        }
        self.last_event_sequence = event.sequence;
        match event.event {
            Some(backend_event::Event::ConnectionChanged(connection)) => {
                let state = connection.state();
                self.store.connection = state;
                // The detail of the backend is a technical line in English
                // (`Disconnected(ConnectionClosed)`, for example). The header
                // says the state of the connection with its own label.
                self.store.connection_detail.clear();
                if state == ConnectionState::LoggedOut {
                    if self.rpc.logout_pending() {
                        self.store.connection_detail =
                            i18n::t("Logged out; securely clearing the local account data…").into();
                    } else {
                        self.begin_pairing();
                    }
                } else if state == ConnectionState::Connected {
                    if !self.offline_outbox.is_empty() {
                        let queued = self.offline_outbox.clone();
                        let mut sent = 0;
                        for (chat_id, text, reply_to, reply_to_chat, mentions) in queued {
                            let entries = mentions
                                .iter()
                                .map(|(display_name, jid)| MentionEntry {
                                    display_name: display_name.clone(),
                                    jid: jid.clone(),
                                })
                                .collect::<Vec<_>>();
                            let (wire_text, mentioned_jids) = encode_mentions(&text, &entries);
                            let accepted = self.request(
                                rpc_request::Request::SendText(
                                    whatfast_protocol::SendTextRequest {
                                        client_message_id: Uuid::new_v4().to_string(),
                                        chat_id: chat_id.clone(),
                                        text: wire_text,
                                        reply_to_message_id: reply_to.clone().unwrap_or_default(),
                                        mentioned_jids,
                                        reply_to_chat_id: reply_to_chat,
                                    },
                                ),
                                PendingRequest::SendText {
                                    chat_id,
                                    draft_text: text,
                                    reply_to_message_id: reply_to,
                                    mentions,
                                    draft_id: None,
                                },
                            );
                            if !accepted {
                                // The connection can drop again midway. Keep
                                // this text and the ones behind it for the
                                // next `Connected` event.
                                break;
                            }
                            sent += 1;
                        }
                        self.offline_outbox.drain(..sent);
                    }
                    // La cuenta quedo conectada: si la ventana todavia no
                    // sabe que hay sesion, se le pregunta ahora. Es el caso
                    // en que el QR aparece un segundo y se va solo.
                    if (matches!(self.store.screen, Screen::Pairing | Screen::Starting)
                        || !self.account_ready)
                        && !self
                            .rpc
                            .pending_requests()
                            .any(|pending| matches!(pending, PendingRequest::Auth))
                    {
                        self.request(
                            rpc_request::Request::GetAuthState(
                                whatfast_protocol::GetAuthStateRequest {},
                            ),
                            PendingRequest::Auth,
                        );
                    }
                    if let Some(chat_id) = self.store.selected_chat_id.clone() {
                        self.repair_recent_reactions(chat_id);
                    }
                    // La conexion volvio: la confirmacion de leido que quedo
                    // esperando sale ahora, sin aguardar el plazo del reintento.
                    self.mark_read_retry_at = None;
                    self.mark_read();
                }
            }
            Some(backend_event::Event::PairingQr(qr)) => {
                self.store.qr_code = Some(qr.code);
                self.store.qr_expires_at_ms = qr.expires_at_ms;
                self.store.screen = Screen::Pairing;
            }
            Some(backend_event::Event::SyncProgress(sync)) => {
                self.store.apply_sync_progress(
                    sync.chats_processed,
                    sync.messages_processed,
                    sync.complete,
                );

                // WhatsApp may deliver a large initial history in many chunks.
                // Do not lock the user behind a modal syncing screen while
                // already-persisted chats are usable. Refresh the newest chat
                // page after each chunk and let the remaining import continue
                // in the local backend. A late chunk does not take the user
                // out of a fatal screen, nor out of the QR before the account
                // says it is paired.
                if self.store.screen != Screen::Fatal
                    && (self.store.screen != Screen::Pairing || self.account_ready)
                {
                    self.store.screen = Screen::Chats;
                }
                if sync.complete {
                    self.store.connection_detail.clear();
                    if !self.sync_complete_reloaded {
                        self.sync_complete_reloaded = true;
                        self.load_chats(String::new());
                    }
                } else {
                    self.store.connection_detail = i18n::t_args(
                        "Importing older history… {chats} chats · {messages} messages",
                        &[
                            ("chats", &self.store.sync_chats.to_string()),
                            ("messages", &self.store.sync_messages.to_string()),
                        ],
                    );
                    self.load_chats(String::new());
                }
            }
            // The status of the sync and the coverage of the history are
            // domain state: the client keeps them even when no panel shows
            // them yet.
            Some(backend_event::Event::SyncStatusChanged(changed)) => {
                if let Some(status) = changed.status {
                    self.store.apply_sync_status(status);
                }
            }
            Some(backend_event::Event::HistoryCoverageChanged(changed)) => {
                if let Some(coverage) = changed.coverage {
                    self.store.set_history_coverage(coverage);
                }
            }
            Some(backend_event::Event::ChatUpserted(upsert)) => {
                if let Some(chat) = upsert.chat {
                    // El chat del broadcast de los estados no es una
                    // conversacion: su vista es la tira. Si entra al store,
                    // aparece en la lista con el titulo "status" y suma un
                    // no leido que nadie lee.
                    if !self.is_status_chat(&chat) {
                        if self.store.selected_chat_id.as_deref() == Some(chat.id.as_str())
                            && chat.last_message_timestamp_ms > 0
                        {
                            let latest_loaded = self
                                .store
                                .messages
                                .last()
                                .map(|message| message.timestamp_ms)
                                .unwrap_or(0);
                            if self.store.messages.is_empty()
                                || chat.last_message_timestamp_ms > latest_loaded
                            {
                                self.pending_chat_sync_ts =
                                    Some((chat.id.clone(), chat.last_message_timestamp_ms));
                            }
                        }
                        self.store.upsert_chat(chat);
                    }
                }
            }
            Some(backend_event::Event::ChatDeleted(deleted)) => {
                self.apply_chat_deleted(&deleted.chat_id, window, cx);
            }
            Some(backend_event::Event::ChatMerged(merge)) => {
                let old_was_selected =
                    self.store.selected_chat_id.as_deref() == Some(merge.old_chat_id.as_str());
                let selected = self
                    .store
                    .merge_chat_id(&merge.old_chat_id, &merge.new_chat_id);
                remap_recent_chat_ids(
                    &mut self.recent_chat_ids,
                    &merge.old_chat_id,
                    &merge.new_chat_id,
                );
                if let Some(switcher) = self.chat_switcher.as_mut() {
                    remap_recent_chat_ids(
                        &mut switcher.chat_ids,
                        &merge.old_chat_id,
                        &merge.new_chat_id,
                    );
                    switcher.highlighted = switcher
                        .highlighted
                        .min(switcher.chat_ids.len().saturating_sub(1));
                }
                remap_chat_draft(
                    &mut self.chat_drafts,
                    &merge.old_chat_id,
                    &merge.new_chat_id,
                    old_was_selected,
                );
                self.avatar_attempted.remove(&merge.old_chat_id);
                self.reaction_repair_attempted.remove(&merge.old_chat_id);
                self.latest_reaction_intents
                    .retain(|(chat_id, _), _| chat_id != &merge.old_chat_id);
                self.load_chats(String::new());
                if selected {
                    self.load_selected_chat(merge.new_chat_id);
                }
            }
            Some(backend_event::Event::MessageUpserted(upsert)) => {
                if let Some(message) = upsert.message {
                    // A message that arrives while the window is in the
                    // background leaves a toast, if the profile asks for it.
                    // The sound follows the same silences, and a message the
                    // store already had does not sound again.
                    let is_new = self.store.message(&message.id).is_none();
                    let notified = self.notify_message(&message, is_new, window);
                    if !notified {
                        self.play_received_sound(&message, is_new);
                    }
                    if is_new {
                        self.auto_download_message_media(&message);
                    }
                    // The typed-out message arrived; drop the indicator now
                    // rather than waiting for the paused update or the TTL.
                    if !message.from_me
                        && let Some(indicators) = self.typing_indicators.get_mut(&message.chat_id)
                    {
                        indicators.remove(&message.sender_id);
                        if indicators.is_empty() {
                            self.typing_indicators.remove(&message.chat_id);
                        }
                    }
                    let is_open_chat =
                        self.store.selected_chat_id.as_deref() == Some(message.chat_id.as_str());
                    let from_me = message.from_me;
                    if self.pending_chat_sync_ts.as_ref().is_some_and(|(cid, ts)| {
                        cid == &message.chat_id && message.timestamp_ms >= *ts
                    }) {
                        self.pending_chat_sync_ts = None;
                    }
                    if self.store.has_newer_messages && !message.revoked && is_open_chat {
                        self.store.newer_activity = true;
                    } else {
                        let mut message = message;
                        // A vote that is in flight owns the poll of the
                        // message until its own answer arrives.
                        self.preserve_pending_poll_intent(&mut message);
                        self.store.upsert_message(message);
                        self.refresh_reaction_details();
                        if is_open_chat && is_new && !self.messages_scrolled_up {
                            self.scroll_to_bottom_generation = Some(self.message_generation);
                            if !from_me && window.is_window_active() {
                                self.mark_read();
                            }
                        }
                    }
                }
            }
            Some(backend_event::Event::TypingChanged(update)) => {
                let sender_key = if update.sender_id.is_empty() {
                    update.sender_name.clone()
                } else {
                    update.sender_id.clone()
                };
                if update.typing {
                    self.typing_indicators
                        .entry(update.chat_id)
                        .or_default()
                        .insert(
                            sender_key,
                            TypingIndicator {
                                sender_name: update.sender_name,
                                recording: update.recording,
                                expires_at: Instant::now() + TYPING_INDICATOR_TTL,
                            },
                        );
                } else if let Some(indicators) = self.typing_indicators.get_mut(&update.chat_id) {
                    indicators.remove(&sender_key);
                    if indicators.is_empty() {
                        self.typing_indicators.remove(&update.chat_id);
                    }
                }
            }
            Some(backend_event::Event::ReceiptUpdated(receipt)) => {
                self.store.update_receipt(receipt)
            }
            Some(backend_event::Event::ReactionUpdated(update)) => {
                if let Some(reaction) = update.reaction {
                    self.store.apply_reaction(reaction, update.removed);
                    self.refresh_reaction_details();
                }
            }
            Some(backend_event::Event::RecentReactionsRepaired(repair))
                if self.store.selected_chat_id.as_deref() == Some(repair.chat_id.as_str()) =>
            {
                self.refresh_latest();
            }
            Some(backend_event::Event::RecentReactionsRepaired(_)) => {}
            // The sticker tray lives only in the Tauri desktop shell; this
            // legacy GPUI reference only keeps the library.
            Some(backend_event::Event::StickersChanged(_)) => {
                // La bandeja es la unica que dibuja la biblioteca. Si esta
                // cerrada, el proximo `load_stickers` de la apertura trae lo
                // descargado: pedirla ahora solo gasta un viaje al sidecar
                // por cada sticker que termina de bajar.
                //
                // Con la bandeja abierta el aviso solo deja la marca: el
                // barrido de un segundo pide la lista una vez por tanda. Una
                // biblioteca de cientos de stickers termina de bajar en
                // decenas de avisos, y una lista por aviso era el relampago
                // que se veia en la rejilla.
                if self.sticker_tray_open {
                    self.sticker_refresh_pending = true;
                }
            }
            // Pinned-message browsing lives in the Tauri desktop shell; this
            // client keeps the list of the pinned messages.
            Some(backend_event::Event::PinnedMessagesChanged(changed)) => {
                if self.store.selected_chat_id.as_deref() == Some(changed.chat_id.as_str()) {
                    self.load_pinned_messages(changed.chat_id.clone());
                }
            }
            Some(backend_event::Event::Problem(problem)) => {
                if problem.fatal {
                    self.store.screen = Screen::Fatal;
                    self.store.fatal_error = Some(problem.message);
                } else {
                    self.store.toast_error = Some(problem.message);
                }
            }
            // v22 calls: the offer rings the overlay, the updates move the
            // phase, and the audio frames ride to the speaker.
            Some(backend_event::Event::CallOffer(offer)) => {
                // One call at a time, also on the desktop: a second offer
                // while one is up rings busy on the phone anyway.
                if self.store.call.is_none() {
                    self.store.call = Some(whatfast_model::model::CallState {
                        call_id: offer.call_id,
                        chat_id: offer.chat_id,
                        phase: "incoming".into(),
                        muted: false,
                        video: offer.video,
                        incoming: true,
                    });
                    if !self.do_not_disturb {
                        self.notifier.show(Note {
                            title: i18n::t("Incoming WhatsApp call").into(),
                            body: i18n::t("Open Whatfast to answer.").into(),
                        });
                    }
                }
            }
            Some(backend_event::Event::CallUpdate(update)) => {
                let ours = self
                    .store
                    .call
                    .as_ref()
                    .is_some_and(|call| call.call_id == update.call_id);
                if ours {
                    if update.phase == "failed" || update.phase == "ended" {
                        // The media never came up: the bar goes away and the
                        // user reads why, instead of a call stuck in a phase.
                        self.store.call = None;
                        self.stop_call_audio();
                        self.stop_call_video();
                        self.store.toast_error =
                            Some(i18n::t("The call could not connect.").into());
                    } else {
                        if let Some(call) = self.store.call.as_mut() {
                            call.phase = update.phase.clone();
                        }
                        if update.phase == "active" {
                            self.start_call_audio(&update.call_id, window, cx);
                            self.start_call_video(&update.call_id, window, cx);
                        }
                    }
                    cx.notify();
                }
            }
            Some(backend_event::Event::CallEnded(ended)) => {
                let ended_call = self
                    .store
                    .call
                    .as_ref()
                    .is_some_and(|call| call.call_id == ended.call_id);
                // Only the call that owns the media stops it: a stale end of
                // another call does not cut the one that is up.
                let ended_audio = self.call_audio_id.as_deref() == Some(ended.call_id.as_str());
                let ended_video = self.call_video_id.as_deref() == Some(ended.call_id.as_str());
                if ended_call {
                    self.store.call = None;
                }
                if ended_call || ended_audio {
                    self.stop_call_audio();
                }
                if ended_call || ended_video {
                    self.stop_call_video();
                }
                cx.notify();
            }
            Some(backend_event::Event::CallAudioOut(audio)) => {
                if let Some(playback) = &self.call_playback
                    && audio.call_id
                        == self
                            .store
                            .call
                            .as_ref()
                            .map(|call| call.call_id.clone())
                            .unwrap_or_default()
                {
                    let frame: Vec<i16> = audio
                        .pcm
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|pair| i16::from_le_bytes(*pair))
                        .collect();
                    playback.play(frame);
                }
            }
            Some(backend_event::Event::CallVideoOut(video)) => {
                // The frames of a call that is up arrive before the camera
                // warms up, so the id of the pump is not the gate: the call
                // itself is, and it must carry video.
                let belongs = self
                    .store
                    .call
                    .as_ref()
                    .is_some_and(|call| call.call_id == video.call_id && call.video);
                if !belongs {
                    return;
                }
                // A decoder starts on a keyframe with its parameter sets, and
                // restarts the same way when the process died.
                let dead = self
                    .call_decoder
                    .as_mut()
                    .is_some_and(|decoder| !decoder.alive());
                if dead {
                    self.call_decoder = None;
                }
                if self.call_decoder.is_none() && video.keyframe {
                    match crate::call_video::Decoder::open() {
                        Ok(decoder) => self.call_decoder = Some(decoder),
                        Err(error) => {
                            eprintln!("call video: {error}");
                            self.call_video.error =
                                Some(i18n::t("The video could not start.").into());
                        }
                    }
                }
                if let Some(decoder) = &self.call_decoder {
                    decoder.push(video.au);
                }
            }
            None => {}
        }
    }

    /// Leaves a toast of the system when a message arrives in the background.
    ///
    /// The decision mirrors `tauri/src/lib/notification-policy.ts`: the
    /// profile enables the toasts, the chat is not muted, the message is not
    /// one of the user and neither the window nor the conversation is in
    /// Announces a new incoming message with a desktop toast and returns `true`
    /// when a toast was raised.
    ///
    /// Silences muted chats, "Do Not Disturb", and the active conversation in
    /// front. The history that the first sync brings is not news: only
    /// recent messages are announced. `is_new` keeps an edit or a repeat from
    /// raising the toast of a message that the store already had.
    pub(crate) fn notify_message(&self, message: &Message, is_new: bool, window: &Window) -> bool {
        if !is_new
            || !self.settings.notifications_enabled
            || !self.store.sync_complete
            || message.from_me
            || message.revoked
        {
            return false;
        }
        if now_ms().saturating_sub(message.timestamp_ms) > NOTIFICATION_MAX_AGE_MS {
            return false;
        }
        let Some(chat) = self.store.chat(&message.chat_id) else {
            return false;
        };
        // The states are not a conversation: they live in their own strip and
        // do not ring the desktop.
        if self.is_status_chat(chat) {
            return false;
        }
        let chat_in_front =
            self.store.selected_chat_id.as_deref() == Some(message.chat_id.as_str());
        // port: `shouldNotify` is falsy based: a muted chat, or a chat that
        // the user is looking at, gets no toast.
        if self.do_not_disturb || chat.muted || (window.is_window_active() && chat_in_front) {
            return false;
        }
        self.notifier.show(Note {
            title: notification_title(chat, message),
            body: notification_body(message, self.settings.notification_previews),
        });
        if self.settings.sounds_enabled {
            // A conversation with its own sound plays that one here too: the
            // toast is silent and this is the only noise the user hears.
            let choice = self
                .settings
                .chat_sound(&chat.id)
                .and_then(SoundChoice::parse)
                .unwrap_or_else(|| {
                    SoundChoice::from_setting(&self.settings.sound_notification, BuiltinSound::Bell)
                });
            self.sounds.play(&choice);
        }
        true
    }

    /// Shows a test toast with the sound the profile chose for notices.
    pub(crate) fn test_notification(&self) {
        self.notifier.show(Note {
            title: i18n::t("Whatfast").to_string(),
            body: i18n::t("This is a test notification").to_string(),
        });
        if self.settings.sounds_enabled {
            let choice =
                SoundChoice::from_setting(&self.settings.sound_notification, BuiltinSound::Bell);
            self.sounds.play(&choice);
        }
    }

    /// Plays the sound of a message that arrives, if the profile asks for it.
    ///
    /// The silences are the ones of the toast (a muted chat, "Do Not
    /// Disturb", the history of the first sync), but the sound plays even
    /// when the conversation is in front: the user asked for the sound of the
    /// message, not for the popup. `is_new` keeps a message that the store
    /// already had — an edit, a repeat — from sounding again.
    pub(crate) fn play_received_sound(&self, message: &Message, is_new: bool) {
        let Some(chat) = self.store.chat(&message.chat_id) else {
            return;
        };
        // A status does not sound either: the strip shows it when the user
        // opens it, the same way the phone stays quiet.
        if self.is_status_chat(chat) {
            return;
        }
        let incoming = IncomingSound {
            enabled: self.settings.sounds_enabled,
            ready: self.store.sync_complete,
            from_me: message.from_me,
            revoked: message.revoked,
            is_new,
            age_ms: now_ms().saturating_sub(message.timestamp_ms),
            muted: chat.muted,
            do_not_disturb: self.do_not_disturb,
        };
        if !incoming.plays(NOTIFICATION_MAX_AGE_MS) {
            return;
        }
        // The conversation may have a sound of its own; without one it keeps
        // the sound of the profile.
        let choice = self
            .settings
            .chat_sound(&chat.id)
            .and_then(SoundChoice::parse)
            .unwrap_or_else(|| {
                SoundChoice::from_setting(&self.settings.sound_received, BuiltinSound::Pop)
            });
        self.sounds.play(&choice);
    }

    /// Plays the sound of a message that this window just sent.
    ///
    /// It is the feedback of the user's own action: neither the muted chat nor
    /// "Do Not Disturb" applies here. The switch of the sounds is the only
    /// door.
    pub(crate) fn play_sent_sound(&self) {
        if !self.settings.sounds_enabled {
            return;
        }
        let choice = SoundChoice::from_setting(&self.settings.sound_sent, BuiltinSound::Ping);
        self.sounds.play(&choice);
    }

    /// El golpe del tacho cuando un mensaje se elimina: el oido confirma lo
    /// que la lista acaba de hacer. Respeta el interruptor general.
    pub(crate) fn play_deleted_sound(&self) {
        if !self.settings.sounds_enabled {
            return;
        }
        self.sounds.play(&SoundChoice::Builtin(BuiltinSound::Trash));
    }

    /// Whether the app plays sounds.
    pub(crate) fn set_sounds_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.settings.sounds_enabled == enabled {
            return;
        }
        self.settings.sounds_enabled = enabled;
        // Turning them on plays the sound of a new message once: the user
        // hears what the switch gives before the next message arrives.
        if enabled {
            let choice =
                SoundChoice::from_setting(&self.settings.sound_received, BuiltinSound::Pop);
            self.sounds.play(&choice);
        }
        self.save_settings();
        cx.notify();
    }

    /// Picks the sound of one event and plays it once, so the choice is heard.
    pub(crate) fn set_sound(&mut self, event: SoundEvent, value: String, cx: &mut Context<Self>) {
        match event {
            SoundEvent::Received => self.settings.sound_received = value,
            SoundEvent::Sent => self.settings.sound_sent = value,
            SoundEvent::Notification => self.settings.sound_notification = value,
        }
        let (stored, fallback) = match event {
            SoundEvent::Received => (&self.settings.sound_received, BuiltinSound::Pop),
            SoundEvent::Sent => (&self.settings.sound_sent, BuiltinSound::Ping),
            SoundEvent::Notification => (&self.settings.sound_notification, BuiltinSound::Bell),
        };
        if self.settings.sounds_enabled {
            self.sounds
                .play(&SoundChoice::from_setting(stored, fallback));
        }
        self.save_settings();
        cx.notify();
    }

    /// Asks for a sound file of the system and uses it for one event.
    pub(crate) fn choose_sound_file(
        &mut self,
        event: SoundEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(i18n::t("Choose a sound").into()),
        });
        let view = cx.entity();
        cx.spawn_in(window, async move |_, window| {
            let chosen = match selected.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) => None,
                Ok(Err(error)) => {
                    let reason = error.to_string();
                    window
                        .update(|_, cx| {
                            view.update(cx, |this, cx| {
                                this.store.toast_error = Some(i18n::t_args(
                                    "The file selector could not be opened: {error}",
                                    &[("error", reason.as_str())],
                                ));
                                cx.notify();
                            });
                        })
                        .ok();
                    None
                }
                Err(_) => None,
            };
            let Some(path) = chosen else {
                return;
            };
            window
                .update(|_, cx| {
                    view.update(cx, |this, cx| {
                        let value = SoundChoice::File(path).encode();
                        this.set_sound(event, value, cx);
                    });
                })
                .ok();
        })
        .detach();
    }

    /// Picks the sound of the messages that arrive in one conversation.
    ///
    /// `None` clears the choice, so the chat follows the sound of the
    /// profile again. The value uses the encoding of the profile, and the
    /// choice is heard once before the next message arrives.
    pub(crate) fn set_chat_sound(
        &mut self,
        chat_id: String,
        value: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.settings.set_chat_sound(&chat_id, value);
        self.chat_sound_menu = None;
        if self.settings.sounds_enabled {
            let choice = self
                .settings
                .chat_sound(&chat_id)
                .and_then(SoundChoice::parse)
                .unwrap_or_else(|| {
                    SoundChoice::from_setting(&self.settings.sound_received, BuiltinSound::Pop)
                });
            self.sounds.play(&choice);
        }
        self.save_settings();
        cx.notify();
    }

    /// Asks for a sound file of the system and uses it for one conversation.
    pub(crate) fn choose_chat_sound_file(
        &mut self,
        chat_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(i18n::t("Choose a sound").into()),
        });
        let view = cx.entity();
        cx.spawn_in(window, async move |_, window| {
            let chosen = match selected.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) => None,
                Ok(Err(error)) => {
                    let reason = error.to_string();
                    window
                        .update(|_, cx| {
                            view.update(cx, |this, cx| {
                                this.store.toast_error = Some(i18n::t_args(
                                    "The file selector could not be opened: {error}",
                                    &[("error", reason.as_str())],
                                ));
                                cx.notify();
                            });
                        })
                        .ok();
                    None
                }
                Err(_) => None,
            };
            let Some(path) = chosen else {
                return;
            };
            window
                .update(|_, cx| {
                    view.update(cx, |this, cx| {
                        let value = SoundChoice::File(path).encode();
                        this.set_chat_sound(chat_id, Some(value), cx);
                    });
                })
                .ok();
        })
        .detach();
    }

    pub(crate) fn repair_recent_reactions(&mut self, chat_id: String) {
        if self.store.connection != ConnectionState::Connected
            || !self.reaction_repair_attempted.insert(chat_id.clone())
        {
            return;
        }
        self.request(
            rpc_request::Request::RepairRecentReactions(
                whatfast_protocol::RepairRecentReactionsRequest {
                    chat_id: chat_id.clone(),
                },
            ),
            PendingRequest::RepairRecentReactions { chat_id },
        );
    }

    pub(crate) fn schedule_reaction_repair_retry(
        &mut self,
        chat_id: String,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            Timer::after(REACTION_REPAIR_RETRY).await;
            let _ = this.update(cx, |this, _| {
                this.reaction_repair_attempted.remove(&chat_id);
                if this.store.selected_chat_id.as_deref() == Some(chat_id.as_str()) {
                    this.repair_recent_reactions(chat_id);
                }
            });
        })
        .detach();
    }

    /// Reacts to the picture on screen with one of the quick reactions of the
    /// viewer, the way the smile of WhatsApp does.
    pub(crate) fn react_to_viewed_image(&mut self, emoji: &str) {
        let Some(viewer) = self.image_viewer.as_ref() else {
            return;
        };
        let chat_id = viewer.chat_id.clone();
        let message_id = viewer.message_id.clone();
        self.send_reaction_request(
            chat_id,
            message_id,
            emoji.to_string(),
            Uuid::new_v4().to_string(),
            0,
        );
        self.viewer_reactions_open = false;
    }

    fn apply_chat_cleared(&mut self, chat_id: &str, chat: Option<whatfast_protocol::Chat>) {
        self.store.clear_chat_messages(chat_id);
        self.store.pinned_messages.remove(chat_id);
        if self.store.selected_chat_id.as_deref() == Some(chat_id) {
            self.display_rows.clear();
            self.display_sizes = Rc::new(Vec::new());
            self.message_selection = None;
            self.replying_to_message_id = None;
            self.image_viewer = None;
        }
        if let Some(chat) = chat {
            self.store.upsert_chat(chat);
        }
    }

    fn apply_chat_deleted(&mut self, chat_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let was_selected = self.store.remove_chat(chat_id);
        if was_selected {
            self.display_rows.clear();
            self.display_sizes = Rc::new(Vec::new());
            self.message_selection = None;
            self.replying_to_message_id = None;
            self.image_viewer = None;
        }
        if self
            .chat_info
            .as_ref()
            .is_some_and(|info| info.chat_id == chat_id)
        {
            self.chat_info = None;
        }
        self.recent_chat_ids.retain(|id| id != chat_id);
        self.chat_drafts.remove(chat_id);
        self.drafts_dirty = true;
        let _ = favorites::save_favorites(self.store.favorite_chat_ids());
        let _ = starred::save_starred(self.store.starred_messages());
        let target = chat_id.to_owned();
        let next_tab = self.tab_strip.update(cx, |strip, _| {
            strip.close(&target).and_then(|c| c.next_chat_id)
        });
        if was_selected {
            if let Some(next_id) = next_tab {
                self.open_chat(next_id, window, cx);
            } else {
                self.composer.update(cx, |input, cx| {
                    input.set_value("", window, cx);
                });
            }
        }
        self.sync_shell(cx);
    }

    /// Kills any hung/stray `whatfast-backend` processes, clears stale profile
    /// locks, and spawns a fresh sidecar + `Hello` handshake.
    pub(crate) fn hard_restart_backend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.backend_restarting {
            return;
        }
        self.backend_restarting = true;
        self.store.fatal_error = None;
        self.store.screen = Screen::Starting;
        self.store.connection = ConnectionState::Connecting;
        self.store.connection_detail.clear();
        self.last_event_sequence = 0;
        self.pending_chat_sync_ts = None;
        self.rpc.force_stop_backend();
        self.avatar_attempted.clear();
        self.participant_avatar_attempted.clear();
        self.image_failures.clear();
        cx.notify();

        let data_dir = whatfast_model::paths::data_dir();
        let view = cx.entity();
        cx.spawn_in(window, async move |_, window| {
            window
                .background_executor()
                .spawn(async move {
                    whatfast_platform::backend_kill::kill_stray_backends(&data_dir);
                })
                .await;
            let _ = window.update(|_window, cx| {
                view.update(cx, |this, cx| {
                    let rx = this.rpc.incoming();
                    while rx.try_recv().is_ok() {}
                    this.backend_restarting = false;
                    this.store
                        .set_favorite_chat_ids(favorites::load_favorites());
                    this.store.set_starred_messages(starred::load_starred());
                    match this.rpc.restart_backend() {
                        Ok(()) => {
                            this.request(
                                rpc_request::Request::Hello(whatfast_protocol::HelloRequest {
                                    desktop_version: env!("CARGO_PKG_VERSION").into(),
                                    minimum_protocol_version: PROTOCOL_VERSION,
                                    maximum_protocol_version: PROTOCOL_VERSION,
                                    ..Default::default()
                                }),
                                PendingRequest::Hello,
                            );
                        }
                        Err(error) => {
                            this.store.screen = Screen::Fatal;
                            this.store.fatal_error = Some(i18n::t_args(
                                "Could not restart the local backend: {error}",
                                &[("error", &error.to_string())],
                            ));
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// Catches up the open chat if a `ChatUpserted` event advanced past the
    /// messages currently loaded in memory without a matching `MessageUpserted`.
    pub(crate) fn flush_pending_chat_sync(&mut self) {
        let Some((chat_id, _)) = self.pending_chat_sync_ts.take() else {
            return;
        };
        if self.store.selected_chat_id.as_deref() != Some(chat_id.as_str()) {
            return;
        }
        let already_loading = self.rpc.pending_requests().any(|pending| {
            matches!(
                pending,
                PendingRequest::OpenMessageWindow { chat_id: pending_chat, .. }
                    | PendingRequest::Messages { chat_id: pending_chat, .. }
                    | PendingRequest::MessagesAfter { chat_id: pending_chat, .. }
                if pending_chat == &chat_id
            )
        });
        if already_loading {
            return;
        }
        if self.store.messages.is_empty() {
            self.load_selected_chat(chat_id);
        } else if self.store.has_newer_messages {
            self.store.newer_activity = true;
            if !self.messages_scrolled_up {
                self.load_newer_messages();
            }
        } else {
            self.store.newer_activity = true;
            self.load_newer_messages();
        }
    }
}
