//! El bucle de la peticion: el saludo, el despacho y las respuestas del servidor.

use super::*;

impl Server {
    pub fn new(
        data_dir: PathBuf,
        store: Arc<Store>,
        events: async_channel::Sender<BackendEvent>,
    ) -> Self {
        Self {
            handshaken: false,
            sequence: AtomicU64::new(0),
            media_dir: data_dir.join("media"),
            data_dir,
            store,
            events,
            session: None,
            older_history: Arc::new(Mutex::new(None)),
            avatar_fetches: Arc::new(Mutex::new(std::collections::HashSet::new())),
            sticker_prefetch: Arc::new(AtomicBool::new(false)),
            maintenance_started: false,
            logged_out: false,
        }
    }

    /// Spawns slow media/link-preview fetches in background tasks so they
    /// never head-of-line block `OpenMessageWindow`, `SendText`, or live
    /// incoming `events_rx` delivery in the sidecar event loop.
    pub fn try_spawn_concurrent(
        &self,
        incoming: &Envelope,
        outgoing: &async_channel::Sender<Envelope>,
    ) -> bool {
        if !self.handshaken || incoming.protocol_version != PROTOCOL_VERSION {
            return false;
        }
        let Some(envelope::Body::Request(request)) = incoming.body.as_ref() else {
            return false;
        };
        let request_id = incoming.request_id;
        let respond = move |result: Result<rpc_response::Result, Failure>| {
            let rpc = match result {
                Ok(ok) => RpcResponse { result: Some(ok) },
                Err(failure) => error(&failure.code, &failure.message, failure.retryable),
            };
            Envelope {
                protocol_version: PROTOCOL_VERSION,
                request_id,
                body: Some(envelope::Body::Response(rpc)),
            }
        };
        match request.request.as_ref() {
            Some(rpc_request::Request::GetMessageImage(req))
                if !req.chat_id.is_empty() && !req.message_id.is_empty() =>
            {
                let Some(session) = self.session.clone() else {
                    return false;
                };
                let store = Arc::clone(&self.store);
                let media_dir = self.media_dir.clone();
                let outgoing = outgoing.clone();
                let chat_id = store
                    .resolve_chat_id(&req.chat_id)
                    .ok()
                    .unwrap_or_else(|| req.chat_id.clone());
                let message_id = req.message_id.clone();
                tokio::spawn(async move {
                    let res = crate::media::fetch_message_media(
                        &session,
                        &store,
                        &media_dir,
                        &chat_id,
                        &message_id,
                    )
                    .await
                    .map(|path| {
                        rpc_response::Result::GetMessageImage(
                            whatfast_protocol::GetMessageImageResponse {
                                chat_id,
                                message_id,
                                image_path: path,
                                thumbnail_path: String::new(),
                            },
                        )
                    })
                    .map_err(|(code, message, retryable)| Failure {
                        code,
                        message,
                        retryable,
                    });
                    let _ = outgoing.send(respond(res)).await;
                });
                true
            }
            Some(rpc_request::Request::GetMessageAttachment(req))
                if !req.chat_id.is_empty() && !req.message_id.is_empty() =>
            {
                let Some(session) = self.session.clone() else {
                    return false;
                };
                let store = Arc::clone(&self.store);
                let media_dir = self.media_dir.clone();
                let outgoing = outgoing.clone();
                let chat_id = store
                    .resolve_chat_id(&req.chat_id)
                    .ok()
                    .unwrap_or_else(|| req.chat_id.clone());
                let message_id = req.message_id.clone();
                tokio::spawn(async move {
                    let res = crate::media::fetch_message_media(
                        &session,
                        &store,
                        &media_dir,
                        &chat_id,
                        &message_id,
                    )
                    .await
                    .map(|path| {
                        rpc_response::Result::GetMessageAttachment(
                            whatfast_protocol::GetMessageAttachmentResponse {
                                chat_id,
                                message_id,
                                local_path: path,
                            },
                        )
                    })
                    .map_err(|(code, message, retryable)| Failure {
                        code,
                        message,
                        retryable,
                    });
                    let _ = outgoing.send(respond(res)).await;
                });
                true
            }
            Some(rpc_request::Request::GetMessageSound(req))
                if !req.chat_id.is_empty() && !req.message_id.is_empty() =>
            {
                let Some(session) = self.session.clone() else {
                    return false;
                };
                let store = Arc::clone(&self.store);
                let media_dir = self.media_dir.clone();
                let outgoing = outgoing.clone();
                let chat_id = store
                    .resolve_chat_id(&req.chat_id)
                    .ok()
                    .unwrap_or_else(|| req.chat_id.clone());
                let message_id = req.message_id.clone();
                tokio::spawn(async move {
                    let res = crate::media::fetch_message_sound(
                        &session,
                        &store,
                        &media_dir,
                        &chat_id,
                        &message_id,
                    )
                    .await
                    .map(|path| {
                        rpc_response::Result::GetMessageSound(
                            whatfast_protocol::GetMessageSoundResponse {
                                chat_id,
                                message_id,
                                local_path: path,
                            },
                        )
                    })
                    .map_err(|(code, message, retryable)| Failure {
                        code,
                        message,
                        retryable,
                    });
                    let _ = outgoing.send(respond(res)).await;
                });
                true
            }
            Some(rpc_request::Request::GetLinkPreview(req)) if !req.url.trim().is_empty() => {
                let outgoing = outgoing.clone();
                let url = req.url.trim().to_string();
                tokio::spawn(async move {
                    let preview = crate::link_preview::for_text(&url).await;
                    let res = Ok(rpc_response::Result::GetLinkPreview(
                        whatfast_protocol::GetLinkPreviewResponse {
                            preview: preview
                                .as_ref()
                                .map(|found| whatfast_protocol::LinkPreview {
                                    url: found.matched_text.clone(),
                                    title: found.title.clone(),
                                    description: found.description.clone(),
                                    jpeg_thumbnail: found.thumbnail.clone(),
                                    thumbnail_width: found.width,
                                    thumbnail_height: found.height,
                                }),
                        },
                    ));
                    let _ = outgoing.send(respond(res)).await;
                });
                true
            }
            _ => false,
        }
    }

    /// Handles one request envelope end to end and produces the exact
    /// envelope to write back.
    pub async fn handle(&mut self, incoming: Envelope) -> Outcome {
        let request_id = incoming.request_id;
        let Some(envelope::Body::Request(request)) = incoming.body else {
            // `bridge::read_frame` rejects non-request frames before they get
            // here; reaching this arm means an envelope with no body at all.
            return self.error_response(request_id, "invalid_argument", "empty request", false);
        };
        let is_hello = matches!(request.request, Some(rpc_request::Request::Hello(_)));
        if !self.handshaken && !is_hello {
            return self.respond(
                request_id,
                error(
                    "handshake_required",
                    "Hello must be the first request",
                    false,
                ),
            );
        }
        if self.handshaken && incoming.protocol_version != PROTOCOL_VERSION {
            return self.respond_then_exit(
                request_id,
                error(
                    "unsupported_protocol",
                    "envelope protocol version mismatch",
                    false,
                ),
            );
        }
        match self.dispatch(request.request).await {
            Ok(handled) => {
                let response = RpcResponse {
                    result: Some(handled.result),
                };
                if handled.exit_after {
                    self.respond_then_exit(request_id, response)
                } else {
                    self.respond(request_id, response)
                }
            }
            Err(failure) if is_hello && failure.code == "unsupported_protocol" => {
                self.respond_then_exit(request_id, error(&failure.code, &failure.message, false))
            }
            Err(failure) => self.respond(
                request_id,
                error(&failure.code, &failure.message, failure.retryable),
            ),
        }
    }

    pub(crate) async fn dispatch(
        &mut self,
        mut request: Option<rpc_request::Request>,
    ) -> Result<Handled, Failure> {
        // The desktop may still hold a jid a merge retired: every request
        // that names a chat speaks the canonical jid from here on.
        if let Some(request) = request.as_mut() {
            normalize_chat_id(request, &self.store);
        }
        match request {
            Some(rpc_request::Request::Hello(hello)) => {
                if hello.minimum_protocol_version > PROTOCOL_VERSION
                    || hello.maximum_protocol_version < PROTOCOL_VERSION
                {
                    return Err(Failure::fatal(
                        "unsupported_protocol",
                        format!("protocol v{PROTOCOL_VERSION} is not supported by desktop"),
                    ));
                }
                self.handshaken = true;
                let store = self.store.clone();
                let media_dir = self.media_dir.clone();
                tokio::task::spawn_blocking(move || {
                    let cutoff = crate::db::now_ms() - statuses::STATUS_RETENTION_MS;
                    let purged = match store.purge_expired_statuses(cutoff) {
                        Ok((count, paths)) => {
                            crate::storage::purge_paths(&media_dir, &paths);
                            count
                        }
                        Err(_) => 0,
                    };
                    crate::storage::prune_expired_media(&media_dir, MEDIA_RETENTION_AGE);
                    let _ = store.maintain(purged > 0);
                });
                if !self.maintenance_started {
                    self.maintenance_started = true;
                    let bg_store = self.store.clone();
                    tokio::spawn(async move {
                        let mut interval =
                            tokio::time::interval(std::time::Duration::from_secs(30 * 60));
                        interval.tick().await;
                        loop {
                            interval.tick().await;
                            let s = bg_store.clone();
                            let _ = tokio::task::spawn_blocking(move || s.maintain(false)).await;
                        }
                    });
                }
                Ok(Handled {
                    result: rpc_response::Result::Hello(HelloResponse {
                        backend_version: env!("CARGO_PKG_VERSION").to_owned(),
                        protocol_version: PROTOCOL_VERSION,
                    }),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::GetAuthState(_)) => {
                let auth = match &self.session {
                    Some(session) => session.auth_state(),
                    None => AuthStateResponse {
                        paired: false,
                        logged_in: false,
                        own_user_id: String::new(),
                        // A profile that never paired is offline; one whose
                        // session a logout closed is logged out, and the
                        // window shows the way in instead of "reconnecting".
                        connection_state: if self.logged_out {
                            ConnectionState::LoggedOut as i32
                        } else {
                            ConnectionState::Offline as i32
                        },
                    },
                };
                Ok(Handled {
                    result: rpc_response::Result::AuthState(auth),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::StartPairing(_)) => {
                // A paired session has nothing to pair; a running unpaired
                // session is already streaming QR codes; an absent session
                // starts here. The QR codes themselves leave as events.
                if let Some(session) = &self.session {
                    let started = !session.state.is_paired();
                    return Ok(Handled {
                        result: rpc_response::Result::StartPairing(StartPairingResponse {
                            started,
                        }),
                        exit_after: false,
                    });
                }
                let session =
                    Session::start(&self.data_dir, Arc::clone(&self.store), self.events.clone())
                        .await?;
                session.state.set_connection(ConnectionState::Connecting);
                self.push_event(connection_changed(
                    ConnectionState::Connecting,
                    String::new(),
                ));
                self.session = Some(session);
                // A new pairing is the way back in after a logout.
                self.logged_out = false;
                Ok(Handled {
                    result: rpc_response::Result::StartPairing(StartPairingResponse {
                        started: true,
                    }),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::Reconnect(_)) => {
                let started = match &self.session {
                    Some(session) => session.reconnect().await,
                    None => {
                        // A linked device connects here; an unpaired session
                        // has nothing to reconnect to.
                        if Session::has_linked_device(&self.data_dir).await? {
                            let session = Session::start(
                                &self.data_dir,
                                Arc::clone(&self.store),
                                self.events.clone(),
                            )
                            .await?;
                            // The device still has its link: this is a
                            // reconnect, not the login of a logged-out one.
                            self.session = Some(session);
                            self.logged_out = false;
                            true
                        } else {
                            false
                        }
                    }
                };
                Ok(Handled {
                    result: rpc_response::Result::Reconnect(ReconnectResponse { started }),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::Logout(_)) => {
                if let Some(session) = self.session.take() {
                    session.logout().await;
                    session.shutdown().await;
                }
                // The auth state of this process answers `LoggedOut` now,
                // even though no session is left to ask.
                self.logged_out = true;
                Ok(Handled {
                    result: rpc_response::Result::Logout(whatfast_protocol::LogoutResponse {}),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::ListChats(request)) => {
                let (before_at, before_jid) = parse_chat_cursor(&request.cursor);
                // The store applies the Go `clampLimit` (50 by default, 200 at
                // most), so a zero limit keeps the oracle's page size.
                let (chats, total, next_cursor) =
                    self.store
                        .chats_page(before_at, &before_jid, request.limit)?;
                let page = chats.iter().map(crate::wire::wire_chat).collect::<Vec<_>>();
                Ok(Handled {
                    result: rpc_response::Result::ListChats(whatfast_protocol::ListChatsResponse {
                        chats: page,
                        total_count: total,
                        next_cursor,
                    }),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::ListMessages(request)) => {
                // The Go refused a half cursor: both halves or neither.
                if (request.before_timestamp_ms == 0) != request.before_message_id.is_empty() {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "before_timestamp_ms and before_message_id must both be set or both be empty",
                    ));
                }
                let limit = request.limit;
                let (rows, has_more) = self.store.messages_before_page(
                    &request.chat_id,
                    request.before_timestamp_ms,
                    &request.before_message_id,
                    limit,
                )?;
                let messages = self.wire_messages(&rows)?;
                Ok(Handled {
                    result: rpc_response::Result::ListMessages(
                        whatfast_protocol::ListMessagesResponse { messages, has_more },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::ListMessagesAfter(request)) => {
                if request.chat_id.is_empty()
                    || request.after_timestamp_ms <= 0
                    || request.after_message_id.is_empty()
                {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "chat_id, after_timestamp_ms and after_message_id are required",
                    ));
                }
                let (rows, has_more) = self.store.messages_after(
                    &request.chat_id,
                    request.after_timestamp_ms,
                    &request.after_message_id,
                    request.limit,
                )?;
                let messages = self.wire_messages(&rows)?;
                Ok(Handled {
                    result: rpc_response::Result::ListMessagesAfter(
                        whatfast_protocol::ListMessagesAfterResponse { messages, has_more },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::ListMessagesAround(request)) => {
                if request.chat_id.is_empty() || request.message_id.is_empty() {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "chat_id and message_id are required",
                    ));
                }
                let Some((rows, has_older, has_newer)) =
                    self.store
                        .messages_around(&request.chat_id, &request.message_id, 25)?
                else {
                    return Err(Failure::fatal(
                        "not_found",
                        "the anchor message is not stored",
                    ));
                };
                let messages = self.wire_messages(&rows)?;
                Ok(Handled {
                    result: rpc_response::Result::ListMessagesAround(
                        whatfast_protocol::ListMessagesAroundResponse {
                            messages,
                            has_older,
                            has_newer,
                            anchor_message_id: request.message_id,
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::OpenMessageWindow(request)) => {
                if request.chat_id.is_empty() {
                    return Err(Failure::fatal("invalid_argument", "chat_id is required"));
                }
                let (rows, has_older, has_newer, first_unread) =
                    open_window(&self.store, &request.chat_id)?;
                let messages = self.wire_messages(&rows)?;
                Ok(Handled {
                    result: rpc_response::Result::OpenMessageWindow(
                        whatfast_protocol::OpenMessageWindowResponse {
                            messages,
                            has_older,
                            has_newer,
                            first_unread_message_id: first_unread,
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::SearchLocal(request)) => {
                let query = request.query.trim().to_owned();
                // The Go accepted a query of 2 to 256 bytes with valid UTF-8;
                // a Rust `String` is already valid UTF-8.
                if query.chars().count() < 2 || query.len() > 256 {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "query must be valid UTF-8 containing 2 to 256 bytes",
                    ));
                }
                let groups = self
                    .store
                    .search_chats(&query, 6)?
                    .iter()
                    .map(crate::wire::wire_chat)
                    .collect::<Vec<_>>();
                let contacts = self
                    .store
                    .search_contacts(&query, 8)?
                    .into_iter()
                    .map(|contact| whatfast_protocol::ContactSearchResult {
                        contact_jid: contact.jid,
                        chat_id: contact.chat_id,
                        display_name: contact.display_name,
                        secondary_name: contact.secondary_name,
                        phone_number: contact.phone_number,
                    })
                    .collect::<Vec<_>>();
                let messages = self
                    .store
                    .search_messages(&query, 20)?
                    .into_iter()
                    .map(|(chat, message)| {
                        let title = crate::wire::wire_chat(&chat);
                        whatfast_protocol::MessageSearchResult {
                            chat_id: message.chat_jid.clone(),
                            message_id: message.id.clone(),
                            chat_title: if title.title.is_empty() {
                                chat.jid.clone()
                            } else {
                                title.title
                            },
                            sender_name: if message.from_me {
                                "You".into()
                            } else {
                                String::new()
                            },
                            timestamp_ms: message.timestamp,
                            snippet: truncate_runes(&message.text, 180),
                            kind: message.kind.clone(),
                            archived: chat.archived,
                            chat: Some(crate::wire::wire_chat(&chat)),
                        }
                    })
                    .collect::<Vec<_>>();
                Ok(Handled {
                    result: rpc_response::Result::SearchLocal(
                        whatfast_protocol::SearchLocalResponse {
                            contacts,
                            groups,
                            messages,
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::GetSyncStatus(_)) => {
                let status = match &self.session {
                    Some(session) => session.state.sync_status(),
                    None => whatfast_protocol::SyncStatus {
                        phase: whatfast_protocol::SyncPhase::NotStarted as i32,
                        ..Default::default()
                    },
                };
                Ok(Handled {
                    result: rpc_response::Result::SyncStatus(
                        whatfast_protocol::SyncStatusResponse {
                            status: Some(status),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::SendText(request)) => {
                if request.client_message_id.is_empty()
                    || request.chat_id.is_empty()
                    || request.text.is_empty()
                {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "client_message_id, chat_id and text are required",
                    ));
                }
                if request.text.len() > MAX_TEXT_BYTES {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "text must be valid UTF-8 up to 65536 bytes",
                    ));
                }
                if !is_uuid(&request.client_message_id) {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "client_message_id must be a UUID",
                    ));
                }
                self.validate_reply_target(
                    &request.chat_id,
                    &request.reply_to_chat_id,
                    &request.reply_to_message_id,
                )?;
                if !self.connected() {
                    return Err(Failure::retryable(
                        "not_connected",
                        "WhatsApp is not connected",
                    ));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;

                let row = crate::send::send_text(&session, &self.store, &request)
                    .await
                    .map_err(|(code, message, retryable)| Failure {
                        code,
                        message,
                        retryable,
                    })?;
                let chat = crate::send::refresh_chat_pointer(&self.store, &row.chat_jid)
                    .map_err(Failure::from)?;
                self.push_event(crate::ingest::message_upserted(&row));
                self.push_event(crate::ingest::chat_upserted(chat));
                Ok(Handled {
                    result: rpc_response::Result::SendText(whatfast_protocol::SendTextResponse {
                        message: Some(crate::wire::wire_message(&row)),
                    }),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::SendContact(request)) => {
                if request.client_message_id.is_empty()
                    || request.chat_id.is_empty()
                    || request.display_name.trim().is_empty()
                    || request.vcard.is_empty()
                {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "client_message_id, chat_id, display_name and vcard are required",
                    ));
                }
                if !is_uuid(&request.client_message_id) {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "client_message_id must be a UUID",
                    ));
                }
                if request.vcard.len() > MAX_TEXT_BYTES {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "the vcard must be up to 65536 bytes",
                    ));
                }
                self.validate_reply_target(
                    &request.chat_id,
                    &request.reply_to_chat_id,
                    &request.reply_to_message_id,
                )?;
                if !self.connected() {
                    return Err(Failure::retryable(
                        "not_connected",
                        "WhatsApp is not connected",
                    ));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                let row = crate::send::send_contact(&session, &self.store, &request)
                    .await
                    .map_err(|(code, message, retryable)| Failure {
                        code,
                        message,
                        retryable,
                    })?;
                let chat = crate::send::refresh_chat_pointer(&self.store, &row.chat_jid)
                    .map_err(Failure::from)?;
                self.push_event(crate::ingest::message_upserted(&row));
                self.push_event(crate::ingest::chat_upserted(chat));
                Ok(Handled {
                    result: rpc_response::Result::SendContact(
                        whatfast_protocol::SendContactResponse {
                            message: Some(crate::wire::wire_message(&row)),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::JoinGroup(request)) => {
                let code = request.invite_code.trim();
                if code.is_empty() {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "invite_code is required",
                    ));
                }
                if !self.connected() {
                    return Err(Failure::retryable(
                        "not_connected",
                        "WhatsApp is not connected",
                    ));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                let joined = session
                    .client
                    .groups()
                    .join_with_invite_code(code)
                    .await
                    .map_err(|error| Failure::fatal("join_failed", format!("{error}")))?;
                let pending = matches!(joined, whatsapp_rust::JoinGroupResult::PendingApproval(_));
                let jid = crate::ingest::jid_text(joined.group_jid());
                self.store.ensure_chat(&jid, &jid)?;
                // El nombre del grupo llega con la metadata; si el servidor
                // todavia no la da, la conversacion queda con su jid y el
                // barrido de nombres la completa.
                if let Ok(metadata) = session
                    .client
                    .groups()
                    .fetch_metadata(joined.group_jid())
                    .await
                    && let Some(subject) = metadata.subject.as_deref()
                {
                    self.store.set_chat_name(&jid, subject)?;
                }
                let chat = self
                    .store
                    .chat(&jid)?
                    .ok_or_else(|| Failure::retryable("internal", "the group was not stored"))?;
                self.push_event(crate::ingest::chat_upserted(chat.clone()));
                Ok(Handled {
                    result: rpc_response::Result::JoinGroup(whatfast_protocol::JoinGroupResponse {
                        chat: Some(crate::wire::wire_chat(&chat)),
                        pending_approval: pending,
                    }),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::SendReaction(request)) => {
                if request.client_reaction_id.is_empty()
                    || request.chat_id.is_empty()
                    || request.message_id.is_empty()
                {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "client_reaction_id, chat_id and message_id are required",
                    ));
                }
                if !is_uuid(&request.client_reaction_id) {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "client_reaction_id must be a UUID",
                    ));
                }
                if !valid_reaction_emoji(&request.emoji) {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "emoji must be empty or one emoji grapheme up to 64 bytes",
                    ));
                }
                if !self.connected() {
                    return Err(Failure::retryable(
                        "not_connected",
                        "WhatsApp is not connected",
                    ));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                let removed = request.emoji.is_empty();
                // One user action, one id: a retry replays the stored outcome
                // instead of sending the reaction again, and the same id with
                // another payload is refused, like `ReserveOutgoingReaction`.
                match self.store.reserve_outgoing_reaction(
                    &request.client_reaction_id,
                    &request.chat_id,
                    &request.message_id,
                    &request.emoji,
                )? {
                    crate::db::ReactionReservation::Completed(timestamp) => {
                        let reaction = self
                            .stored_reaction(&request.chat_id, &request.message_id)
                            .unwrap_or_else(|| crate::db::ReactionRow {
                                chat_jid: request.chat_id.clone(),
                                message_id: request.message_id.clone(),
                                sender_jid: crate::send::own_sender_jid(&session),
                                emoji: request.emoji.clone(),
                                timestamp,
                                from_me: true,
                            });
                        return Ok(Handled {
                            result: rpc_response::Result::SendReaction(
                                whatfast_protocol::SendReactionResponse {
                                    reaction: Some(crate::wire::wire_reaction(&reaction)),
                                    removed,
                                },
                            ),
                            exit_after: false,
                        });
                    }
                    crate::db::ReactionReservation::Send => {}
                }
                crate::send::send_reaction(
                    &session,
                    &self.store,
                    &request.chat_id,
                    &request.message_id,
                    &request.emoji,
                )
                .await
                .map_err(|(code, message, retryable)| Failure {
                    code,
                    message,
                    retryable,
                })?;
                let reaction = self
                    .stored_reaction(&request.chat_id, &request.message_id)
                    .unwrap_or_else(|| crate::db::ReactionRow {
                        chat_jid: request.chat_id.clone(),
                        message_id: request.message_id.clone(),
                        sender_jid: crate::send::own_sender_jid(&session),
                        emoji: request.emoji.clone(),
                        timestamp: crate::db::now_ms(),
                        from_me: true,
                    });
                self.store.complete_outgoing_reaction(
                    &request.client_reaction_id,
                    &request.chat_id,
                    &request.message_id,
                    &request.emoji,
                    reaction.timestamp,
                )?;
                self.push_event(crate::ingest::reaction_updated(&reaction, removed));
                Ok(Handled {
                    result: rpc_response::Result::SendReaction(
                        whatfast_protocol::SendReactionResponse {
                            reaction: Some(crate::wire::wire_reaction(&reaction)),
                            removed,
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::EditMessage(request)) => {
                if request.chat_id.is_empty()
                    || request.message_id.is_empty()
                    || request.text.is_empty()
                {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "chat_id, message_id and text are required",
                    ));
                }
                if request.text.len() > MAX_TEXT_BYTES {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "text must be valid UTF-8 up to 65536 bytes",
                    ));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                crate::send::edit_message(
                    &session,
                    &self.store,
                    &request.chat_id,
                    &request.message_id,
                    &request.text,
                )
                .await
                .map_err(|(code, message, retryable)| Failure {
                    code,
                    message,
                    retryable,
                })?;
                let row = self
                    .store
                    .message(&request.chat_id, &request.message_id)?
                    .ok_or_else(|| Failure::fatal("not_found", "message is not stored"))?;
                self.push_event(crate::ingest::message_upserted(&row));
                Ok(Handled {
                    result: rpc_response::Result::EditMessage(
                        whatfast_protocol::EditMessageResponse {
                            message: Some(crate::wire::wire_message(&row)),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::DeleteMessage(request)) => {
                if request.chat_id.is_empty() || request.message_id.is_empty() {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "chat_id and message_id are required",
                    ));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                if !request.delete_for_everyone {
                    // Local-only delete: the row flips to revoked, like the Go.
                    self.store
                        .mark_message_revoked(&request.chat_id, &request.message_id)?;
                } else {
                    crate::send::revoke_message(
                        &session,
                        &self.store,
                        &request.chat_id,
                        &request.message_id,
                    )
                    .await
                    .map_err(|(code, message, retryable)| Failure {
                        code,
                        message,
                        retryable,
                    })?;
                }
                let row = self
                    .store
                    .message(&request.chat_id, &request.message_id)?
                    .ok_or_else(|| Failure::fatal("not_found", "message is not stored"))?;
                self.push_event(crate::ingest::message_upserted(&row));
                // The preview of the chat follows the last visible message:
                // without this event the sidebar would keep the deleted text.
                if let Ok(Some(chat)) = self.store.chat(&row.chat_jid) {
                    self.push_event(crate::ingest::chat_upserted(chat));
                }
                Ok(Handled {
                    result: rpc_response::Result::DeleteMessage(
                        whatfast_protocol::DeleteMessageResponse {
                            message: Some(crate::wire::wire_message(&row)),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::MarkRead(request)) => {
                if request.chat_id.is_empty() {
                    return Err(Failure::fatal("invalid_argument", "chat_id is required"));
                }
                // The Go resolved the named message first and marked exactly
                // the unread rows at or before it, refusing an outgoing
                // anchor by name. When through_message_id is empty, all unread
                // rows are marked read.
                let mut rows = if request.through_message_id.is_empty() {
                    let unread = self.store.all_unread_rows(&request.chat_id)?;
                    if unread.is_empty() {
                        // La ventana abrio la conversacion y su base ya la
                        // tenia leida: el telefono puede seguir con el badge,
                        // porque la marca local solo dice lo que vio esta
                        // ventana. El ancla es el ultimo mensaje entrante y el
                        // recibo lo alcanza.
                        self.store
                            .newest_incoming(&request.chat_id)?
                            .into_iter()
                            .collect()
                    } else {
                        unread
                    }
                } else {
                    let unread = self
                        .store
                        .unread_through(&request.chat_id, &request.through_message_id)?;
                    match unread {
                        crate::db::UnreadThrough::Missing => {
                            return Err(Failure::fatal("not_found", "message is not stored"));
                        }
                        crate::db::UnreadThrough::Outgoing => {
                            return Err(Failure::fatal("internal", "message is outgoing"));
                        }
                        crate::db::UnreadThrough::Rows(rows) => rows,
                    }
                };
                // A row can already be marked read here and still be unread
                // on the phone: the local flag only records what this device
                // saw. The anchor goes as a receipt anyway, so the read state
                // reaches the other devices and the sender.
                if rows.is_empty()
                    && !request.through_message_id.is_empty()
                    && let Some(anchor) = self
                        .store
                        .read_anchor(&request.chat_id, &request.through_message_id)?
                {
                    rows.push(anchor);
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                // La direccion de la conversacion en el cable: la de la
                // ultima fila que se confirma. Un chat directo puede estar
                // guardado por numero de telefono y hablar por LID, y la
                // mutacion tiene que ir a la direccion que conoce el telefono.
                let app_chat = rows
                    .last()
                    .map(|row| row.transport_jid.clone())
                    .unwrap_or_else(|| request.chat_id.clone());
                let receipt = self.mark_read_rows(&session, &request.chat_id, rows).await;
                self.sync_chat_read(&session, &app_chat);
                if request.through_message_id.is_empty() {
                    let _ = self.store.mark_all_read(&request.chat_id);
                }
                // The Go published the counter after every attempt, including
                // a partially persisted multi-sender read, so the chat state
                // stays authoritative even when a later receipt fails.
                if let Some(chat) = self.store.chat(&request.chat_id)? {
                    self.push_event(crate::ingest::chat_upserted(chat));
                }
                receipt?;
                Ok(Handled {
                    result: rpc_response::Result::MarkRead(whatfast_protocol::MarkReadResponse {}),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::SetTyping(request)) => {
                if request.chat_id.is_empty() {
                    return Err(Failure::fatal("invalid_argument", "chat_id is required"));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                crate::send::set_typing(&session, &request.chat_id, request.typing)
                    .await
                    .map_err(|(_, message, _)| Failure::retryable("typing_unavailable", message))?;
                Ok(Handled {
                    result: rpc_response::Result::SetTyping(
                        whatfast_protocol::SetTypingResponse {},
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::SendImage(request)) => {
                if request.client_message_id.is_empty()
                    || request.chat_id.is_empty()
                    || request.image_path.is_empty()
                {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "client_message_id, chat_id and image_path are required",
                    ));
                }
                if !is_uuid(&request.client_message_id) {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "client_message_id must be a UUID",
                    ));
                }
                if request.caption.len() > MAX_CAPTION_BYTES {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "caption must be valid UTF-8 up to 4096 bytes",
                    ));
                }
                self.validate_reply_target(
                    &request.chat_id,
                    &request.reply_to_chat_id,
                    &request.reply_to_message_id,
                )?;
                if !self.connected() {
                    return Err(Failure::retryable(
                        "not_connected",
                        "WhatsApp is not connected",
                    ));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                let row = crate::media::send_image(
                    &session,
                    &self.store,
                    &request.client_message_id,
                    &request.chat_id,
                    &request.image_path,
                    &request.caption,
                    &request.reply_to_message_id,
                    &request.reply_to_chat_id,
                    request.is_zap,
                )
                .await
                .map_err(|(code, message, retryable)| Failure {
                    code,
                    message,
                    retryable,
                })?;
                let chat = crate::send::refresh_chat_pointer(&self.store, &row.chat_jid)
                    .map_err(Failure::from)?;
                self.push_event(crate::ingest::message_upserted(&row));
                self.push_event(crate::ingest::chat_upserted(chat));
                Ok(Handled {
                    result: rpc_response::Result::SendImage(whatfast_protocol::SendImageResponse {
                        message: Some(crate::wire::wire_message(&row)),
                    }),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::CallPlace(request)) => self.call_place(request).await,
            Some(rpc_request::Request::CallAccept(request)) => self.call_accept(request).await,
            Some(rpc_request::Request::CallReject(request)) => self.call_reject(request).await,
            Some(rpc_request::Request::CallHangup(request)) => self.call_hangup(request).await,
            Some(rpc_request::Request::CallMute(request)) => self.call_mute(request).await,
            Some(rpc_request::Request::CallAudio(request)) => self.call_audio(request).await,
            Some(rpc_request::Request::CallVideo(request)) => self.call_video(request).await,
            Some(rpc_request::Request::SetChatPin(request)) => {
                if request.chat_id.is_empty() {
                    return Err(Failure::fatal("invalid_argument", "chat_id is required"));
                }
                self.store.set_chat_flag(
                    &request.chat_id,
                    crate::db::ChatFlag::Pinned,
                    request.pinned,
                )?;
                let chat = self.store.chat(&request.chat_id)?.unwrap_or_default();
                self.push_event(crate::ingest::chat_upserted(chat.clone()));
                Ok(Handled {
                    result: rpc_response::Result::SetChatPin(
                        whatfast_protocol::SetChatPinResponse {
                            chat: Some(crate::wire::wire_chat(&chat)),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::SetChatArchive(request)) => {
                if request.chat_id.is_empty() {
                    return Err(Failure::fatal("invalid_argument", "chat_id is required"));
                }
                self.store.set_chat_flag(
                    &request.chat_id,
                    crate::db::ChatFlag::Archived,
                    request.archived,
                )?;
                let chat = self.store.chat(&request.chat_id)?.unwrap_or_default();
                self.push_event(crate::ingest::chat_upserted(chat.clone()));
                Ok(Handled {
                    result: rpc_response::Result::SetChatArchive(
                        whatfast_protocol::SetChatArchiveResponse {
                            chat: Some(crate::wire::wire_chat(&chat)),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::SetChatMute(request)) => {
                if request.chat_id.is_empty() {
                    return Err(Failure::fatal("invalid_argument", "chat_id is required"));
                }
                if request.mute_until_ms < 0 {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "mute_until_ms must not be negative",
                    ));
                }
                self.store
                    .set_chat_mute(&request.chat_id, request.mute_until_ms)?;
                let chat = self.store.chat(&request.chat_id)?.unwrap_or_default();
                self.push_event(crate::ingest::chat_upserted(chat.clone()));
                Ok(Handled {
                    result: rpc_response::Result::SetChatMute(
                        whatfast_protocol::SetChatMuteResponse {
                            chat: Some(crate::wire::wire_chat(&chat)),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::SetChatBlock(request)) => {
                if request.chat_id.is_empty() {
                    return Err(Failure::fatal("invalid_argument", "chat_id is required"));
                }
                self.store.set_chat_flag(
                    &request.chat_id,
                    crate::db::ChatFlag::Blocked,
                    request.blocked,
                )?;
                let chat = self.store.chat(&request.chat_id)?.unwrap_or_default();
                Ok(Handled {
                    result: rpc_response::Result::SetChatBlock(
                        whatfast_protocol::SetChatBlockResponse {
                            chat: Some(crate::wire::wire_chat(&chat)),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::ClearChat(request)) => {
                if request.chat_id.is_empty() {
                    return Err(Failure::fatal("invalid_argument", "chat_id is required"));
                }
                let transport = self
                    .store
                    .chat(&request.chat_id)?
                    .map(|row| row.preferred_jid)
                    .filter(|jid| !jid.is_empty())
                    .unwrap_or_else(|| request.chat_id.clone());
                let chat = self.store.clear_chat(&request.chat_id)?.unwrap_or_else(|| {
                    crate::db::ChatRow {
                        jid: request.chat_id.clone(),
                        preferred_jid: transport.clone(),
                        ..Default::default()
                    }
                });
                if let Some(session) = self.session.as_ref() {
                    self.sync_chat_clear(
                        session,
                        &transport,
                        request.delete_starred,
                        request.delete_media,
                    );
                }
                self.push_event(crate::ingest::chat_upserted(chat.clone()));
                Ok(Handled {
                    result: rpc_response::Result::ClearChat(whatfast_protocol::ClearChatResponse {
                        chat: Some(crate::wire::wire_chat(&chat)),
                    }),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::DeleteChat(request)) => {
                if request.chat_id.is_empty() {
                    return Err(Failure::fatal("invalid_argument", "chat_id is required"));
                }
                let transport = self
                    .store
                    .chat(&request.chat_id)?
                    .map(|row| row.preferred_jid)
                    .filter(|jid| !jid.is_empty())
                    .unwrap_or_else(|| request.chat_id.clone());
                self.store.delete_chat(&request.chat_id)?;
                if let Some(session) = self.session.as_ref() {
                    self.sync_chat_delete(session, &transport, request.delete_media);
                }
                self.push_event(BackendEvent {
                    sequence: 0,
                    event: Some(whatfast_protocol::backend_event::Event::ChatDeleted(
                        whatfast_protocol::ChatDeleted {
                            chat_id: request.chat_id.clone(),
                        },
                    )),
                });
                Ok(Handled {
                    result: rpc_response::Result::DeleteChat(
                        whatfast_protocol::DeleteChatResponse {
                            chat_id: request.chat_id,
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::CreateGroup(request)) => {
                let subject = request.subject.trim();
                if subject.is_empty() || subject.len() > 100 {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "the subject of the group is required, up to 100 bytes",
                    ));
                }
                if request.participant_jids.is_empty() {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "a group needs at least one participant",
                    ));
                }
                if !self.connected() {
                    return Err(Failure::retryable(
                        "not_connected",
                        "WhatsApp is not connected",
                    ));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                let mut options = whatsapp_rust::GroupCreateOptions::new(subject);
                let mut participants = Vec::with_capacity(request.participant_jids.len());
                for raw in &request.participant_jids {
                    let raw = raw.trim();
                    if raw.is_empty() {
                        continue;
                    }
                    let jid = raw.parse::<whatsapp_rust::Jid>().map_err(|error| {
                        Failure::fatal(
                            "invalid_argument",
                            format!("not a WhatsApp JID ({raw}): {error}"),
                        )
                    })?;
                    participants.push(whatsapp_rust::GroupParticipantOptions::new(jid));
                }
                if participants.is_empty() {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "a group needs at least one participant",
                    ));
                }
                options.participants = participants;
                let created = session
                    .client
                    .groups()
                    .create_group(options)
                    .await
                    .map_err(|error| Failure::retryable("internal", format!("{error}")))?;
                let jid = crate::ingest::jid_text(&created.metadata.id);
                self.store.ensure_chat(&jid, &jid)?;
                if let Some(subject) = created.metadata.subject.as_deref() {
                    self.store.set_chat_name(&jid, subject)?;
                }
                let chat = self
                    .store
                    .chat(&jid)?
                    .ok_or_else(|| Failure::retryable("internal", "the group was not stored"))?;
                self.push_event(crate::ingest::chat_upserted(chat.clone()));
                Ok(Handled {
                    result: rpc_response::Result::CreateGroup(
                        whatfast_protocol::CreateGroupResponse {
                            chat: Some(crate::wire::wire_chat(&chat)),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::GetChatInfo(request)) => {
                if request.chat_id.is_empty() {
                    return Err(Failure::fatal("invalid_argument", "chat_id is required"));
                }
                let info = self.chat_info(&request.chat_id).await?;
                Ok(Handled {
                    result: rpc_response::Result::GetChatInfo(info),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::ListChatMedia(request)) => {
                if request.chat_id.is_empty() {
                    return Err(Failure::fatal("invalid_argument", "chat_id is required"));
                }
                let (rows, media_count, doc_count, link_count) = self.store.list_chat_media(
                    &request.chat_id,
                    &request.category,
                    request.limit as usize,
                )?;
                let messages = rows
                    .iter()
                    .map(crate::wire::wire_message)
                    .collect::<Vec<_>>();
                Ok(Handled {
                    result: rpc_response::Result::ListChatMedia(
                        whatfast_protocol::ListChatMediaResponse {
                            messages,
                            media_count,
                            doc_count,
                            link_count,
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::GetChatAvatar(request)) => {
                if request.chat_id.is_empty() {
                    return Err(Failure::fatal("invalid_argument", "chat_id is required"));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                let path = self
                    .resolve_avatar(
                        &session,
                        &request.chat_id,
                        request.chat_id.ends_with("@g.us"),
                    )
                    .await?;
                Ok(Handled {
                    result: rpc_response::Result::GetChatAvatar(
                        whatfast_protocol::GetChatAvatarResponse {
                            chat_id: request.chat_id,
                            avatar_path: path,
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::GetParticipantAvatar(request)) => {
                if request.participant_id.is_empty() {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "participant_id is required",
                    ));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                let path = self
                    .resolve_avatar(&session, &request.participant_id, false)
                    .await?;
                Ok(Handled {
                    result: rpc_response::Result::GetParticipantAvatar(
                        whatfast_protocol::GetParticipantAvatarResponse {
                            participant_id: request.participant_id,
                            avatar_path: path,
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::GetMessageAttachment(request)) => {
                if request.chat_id.is_empty() || request.message_id.is_empty() {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "chat_id and message_id are required",
                    ));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                let path = crate::media::fetch_message_media(
                    &session,
                    &self.store,
                    &self.media_dir,
                    &request.chat_id,
                    &request.message_id,
                )
                .await
                .map_err(|(code, message, retryable)| Failure {
                    code,
                    message,
                    retryable,
                })?;
                Ok(Handled {
                    result: rpc_response::Result::GetMessageAttachment(
                        whatfast_protocol::GetMessageAttachmentResponse {
                            chat_id: request.chat_id,
                            message_id: request.message_id,
                            local_path: path,
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::GetMessageImage(request)) => {
                if request.chat_id.is_empty() || request.message_id.is_empty() {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "chat_id and message_id are required",
                    ));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                let path = crate::media::fetch_message_media(
                    &session,
                    &self.store,
                    &self.media_dir,
                    &request.chat_id,
                    &request.message_id,
                )
                .await
                .map_err(|(code, message, retryable)| Failure {
                    code,
                    message,
                    retryable,
                })?;
                Ok(Handled {
                    result: rpc_response::Result::GetMessageImage(
                        whatfast_protocol::GetMessageImageResponse {
                            chat_id: request.chat_id,
                            message_id: request.message_id,
                            image_path: path,
                            thumbnail_path: String::new(),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::GetBotPicture(request)) => {
                if request.message_id.is_empty() || request.url.is_empty() {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "message_id and url are required",
                    ));
                }
                let path = crate::media::fetch_bot_picture(
                    &self.store,
                    &self.media_dir,
                    &request.message_id,
                    &request.url,
                )
                .await
                .map_err(|(code, message, retryable)| Failure {
                    code,
                    message,
                    retryable,
                })?;
                Ok(Handled {
                    result: rpc_response::Result::GetBotPicture(
                        whatfast_protocol::GetBotPictureResponse {
                            url: request.url,
                            local_path: path,
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::GetMessageSound(request)) => {
                if request.chat_id.is_empty() || request.message_id.is_empty() {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "chat_id and message_id are required",
                    ));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                let path = match crate::media::fetch_message_sound(
                    &session,
                    &self.store,
                    &self.media_dir,
                    &request.chat_id,
                    &request.message_id,
                )
                .await
                {
                    Ok(path) => path,
                    Err((code, message, retryable)) => {
                        // El clip de un sticker es chico: un fallo aca es del
                        // descriptor o del disco, y el log es lo unico que lo
                        // explica despues.
                        tracing::warn!(
                            chat = %request.chat_id,
                            message_id = %request.message_id,
                            %code,
                            %message,
                            retryable,
                            "the sound of the sticker could not be fetched"
                        );
                        return Err(Failure {
                            code,
                            message,
                            retryable,
                        });
                    }
                };
                Ok(Handled {
                    result: rpc_response::Result::GetMessageSound(
                        whatfast_protocol::GetMessageSoundResponse {
                            chat_id: request.chat_id,
                            message_id: request.message_id,
                            local_path: path,
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::ListNewsletters(_)) => {
                let newsletters = self.store.list_newsletters()?;
                Ok(Handled {
                    result: rpc_response::Result::ListNewsletters(
                        whatfast_protocol::ListNewslettersResponse { newsletters },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::SendAttachment(request)) => {
                if request.client_message_id.is_empty()
                    || request.chat_id.is_empty()
                    || request.file_path.is_empty()
                {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "client_message_id, chat_id and file_path are required",
                    ));
                }
                if !is_uuid(&request.client_message_id) {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "client_message_id must be a UUID",
                    ));
                }
                if request.caption.len() > MAX_CAPTION_BYTES {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "caption must be valid UTF-8 up to 4096 bytes",
                    ));
                }
                let kind = match request.kind() {
                    whatfast_protocol::AttachmentKind::Document => "document",
                    whatfast_protocol::AttachmentKind::Video => "video",
                    whatfast_protocol::AttachmentKind::Audio => "audio",
                    whatfast_protocol::AttachmentKind::Unspecified => {
                        return Err(Failure::fatal(
                            "invalid_argument",
                            "kind must be document, video or audio",
                        ));
                    }
                };
                if kind == "audio" && !request.caption.is_empty() {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "audio messages do not support captions",
                    ));
                }
                if kind != "audio" && request.voice_note {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "voice_note is only valid for audio attachments",
                    ));
                }
                self.validate_reply_target(
                    &request.chat_id,
                    &request.reply_to_chat_id,
                    &request.reply_to_message_id,
                )?;
                if !self.connected() {
                    return Err(Failure::retryable(
                        "not_connected",
                        "WhatsApp is not connected",
                    ));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                let row = crate::media::send_attachment(
                    &session,
                    &self.store,
                    &request.client_message_id,
                    &request.chat_id,
                    &request.file_path,
                    request.kind(),
                    &request.caption,
                    &request.reply_to_message_id,
                    &request.reply_to_chat_id,
                    request.voice_note,
                    request.is_zap,
                )
                .await
                .map_err(|(code, message, retryable)| Failure {
                    code,
                    message,
                    retryable,
                })?;
                let chat = crate::send::refresh_chat_pointer(&self.store, &row.chat_jid)
                    .map_err(Failure::from)?;
                self.push_event(crate::ingest::message_upserted(&row));
                self.push_event(crate::ingest::chat_upserted(chat));
                Ok(Handled {
                    result: rpc_response::Result::SendAttachment(
                        whatfast_protocol::SendAttachmentResponse {
                            message: Some(crate::wire::wire_message(&row)),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::SendSticker(request)) => {
                if request.client_message_id.is_empty()
                    || request.chat_id.is_empty()
                    || request.webp_data.is_empty()
                {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "client_message_id, chat_id and webp_data are required",
                    ));
                }
                if !is_uuid(&request.client_message_id) {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "client_message_id must be a UUID",
                    ));
                }
                self.validate_reply_target(
                    &request.chat_id,
                    &request.reply_to_chat_id,
                    &request.reply_to_message_id,
                )?;
                if !self.connected() {
                    return Err(Failure::retryable(
                        "not_connected",
                        "WhatsApp is not connected",
                    ));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                let row = crate::media::send_sticker(
                    &session,
                    &self.store,
                    &request.client_message_id,
                    &request.chat_id,
                    &request.webp_data,
                    &request.reply_to_message_id,
                    &request.reply_to_chat_id,
                    "",
                    None,
                )
                .await
                .map_err(|(code, message, retryable)| Failure {
                    code,
                    message,
                    retryable,
                })?;
                let chat = crate::send::refresh_chat_pointer(&self.store, &row.chat_jid)
                    .map_err(Failure::from)?;
                self.push_event(crate::ingest::message_upserted(&row));
                self.push_event(crate::ingest::chat_upserted(chat));
                Ok(Handled {
                    result: rpc_response::Result::SendSticker(
                        whatfast_protocol::SendStickerResponse {
                            message: Some(crate::wire::wire_message(&row)),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::SendStickerFromLibrary(request)) => {
                // A library sticker is a stored sticker message: the resend
                // replays its wire bytes at the target.
                if request.client_message_id.is_empty()
                    || request.chat_id.is_empty()
                    || request.sticker_id.is_empty()
                {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "client_message_id, chat_id and sticker_id are required",
                    ));
                }
                if !is_uuid(&request.client_message_id) {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "client_message_id must be a UUID",
                    ));
                }
                self.validate_reply_target(
                    &request.chat_id,
                    &request.reply_to_chat_id,
                    &request.reply_to_message_id,
                )?;
                if !self.connected() {
                    return Err(Failure::retryable(
                        "not_connected",
                        "WhatsApp is not connected",
                    ));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                // Un sticker de la biblioteca es un mensaje nuevo, no un
                // reenvio: su archivo sube otra vez, asi WhatsApp no lo marca
                // como reenviado y el sonido de un sticker con audio viaja
                // con el. El replay de los bytes guardados queda para la fila
                // cuyo archivo no esta en este disco.
                let row = self.send_library_sticker(&session, &request).await?;
                Ok(Handled {
                    result: rpc_response::Result::SendStickerFromLibrary(
                        whatfast_protocol::SendStickerFromLibraryResponse {
                            message: Some(crate::wire::wire_message(&row)),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::CreatePoll(request)) => {
                let question = request.question.trim();
                if request.chat_id.is_empty()
                    || request.client_message_id.is_empty()
                    || question.is_empty()
                    || !(2..=12).contains(&request.options.len())
                {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "poll requires a chat, UUID, question, and 2-12 options",
                    ));
                }
                if !is_uuid(&request.client_message_id) {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "client_message_id must be a UUID",
                    ));
                }
                if request.selectable_options_count < 1
                    || request.selectable_options_count as usize > request.options.len()
                {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "selectable_options_count must be between 1 and the option count",
                    ));
                }
                let mut normalized: Vec<String> = Vec::with_capacity(request.options.len());
                for option in &request.options {
                    let option = option.trim();
                    if option.is_empty()
                        || option.len() > 100
                        || normalized.iter().any(|seen| seen == option)
                    {
                        return Err(Failure::fatal(
                            "invalid_argument",
                            "poll options must be unique non-empty strings up to 100 bytes",
                        ));
                    }
                    normalized.push(option.to_owned());
                }
                if !self.connected() {
                    return Err(Failure::retryable(
                        "not_connected",
                        "WhatsApp is not connected",
                    ));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                let row = crate::send::create_poll(
                    &session,
                    &self.store,
                    &request.client_message_id,
                    &request.chat_id,
                    question,
                    &normalized,
                    request.selectable_options_count,
                )
                .await
                .map_err(|(code, message, retryable)| Failure {
                    code,
                    message,
                    retryable,
                })?;
                let chat = crate::send::refresh_chat_pointer(&self.store, &row.chat_jid)
                    .map_err(Failure::from)?;
                self.push_event(crate::ingest::message_upserted(&row));
                self.push_event(crate::ingest::chat_upserted(chat));
                Ok(Handled {
                    result: rpc_response::Result::CreatePoll(
                        whatfast_protocol::CreatePollResponse {
                            message: Some(crate::wire::wire_message(&row)),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::SendInteractiveReply(request)) => {
                if request.client_message_id.is_empty()
                    || request.chat_id.is_empty()
                    || request.message_id.is_empty()
                    || request.label.trim().is_empty()
                {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "client_message_id, chat_id, message_id and label are required",
                    ));
                }
                if !is_uuid(&request.client_message_id) {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "client_message_id must be a UUID",
                    ));
                }
                if !self.connected() {
                    return Err(Failure::retryable(
                        "not_connected",
                        "WhatsApp is not connected",
                    ));
                }
                if self
                    .store
                    .message(&request.chat_id, &request.message_id)?
                    .is_none()
                {
                    return Err(Failure::fatal(
                        "not_found",
                        "the interactive message is not stored",
                    ));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                let row = crate::send::send_interactive_reply(&session, &self.store, &request)
                    .await
                    .map_err(|(code, message, retryable)| Failure {
                        code,
                        message,
                        retryable,
                    })?;
                let chat = crate::send::refresh_chat_pointer(&self.store, &row.chat_jid)
                    .map_err(Failure::from)?;
                self.push_event(crate::ingest::message_upserted(&row));
                self.push_event(crate::ingest::chat_upserted(chat));
                Ok(Handled {
                    result: rpc_response::Result::SendInteractiveReply(
                        whatfast_protocol::SendInteractiveReplyResponse {
                            message: Some(crate::wire::wire_message(&row)),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::ForwardMessage(request)) => {
                if request.client_message_id.is_empty()
                    || request.source_chat_id.is_empty()
                    || request.message_id.is_empty()
                    || request.target_chat_id.is_empty()
                {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "client_message_id, source_chat_id, message_id and target_chat_id are required",
                    ));
                }
                if !is_uuid(&request.client_message_id) {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "client_message_id must be a UUID",
                    ));
                }
                if !self.connected() {
                    return Err(Failure::retryable(
                        "not_connected",
                        "WhatsApp is not connected",
                    ));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                // The forward carries its own client id: a retry with the same
                // id and the same source/target replays the stored copy, and
                // the id with another payload is refused. `send::forward_message`
                // predates the id, so the reservation is kept here.
                let fingerprint = format!(
                    "forward\u{0}{}\u{0}{}\u{0}{}",
                    request.source_chat_id, request.message_id, request.target_chat_id
                );
                if let Some((chat, stored, message_id)) =
                    self.store.outgoing_request(&request.client_message_id)?
                {
                    if stored != fingerprint {
                        return Err(Failure::fatal(
                            "internal",
                            "client_message_id already used with different payload",
                        ));
                    }
                    let row = self.store.message(&chat, &message_id)?.ok_or_else(|| {
                        Failure::fatal("not_found", "the forwarded copy is not stored")
                    })?;
                    return Ok(Handled {
                        result: rpc_response::Result::ForwardMessage(
                            whatfast_protocol::ForwardMessageResponse {
                                message: Some(crate::wire::wire_message(&row)),
                            },
                        ),
                        exit_after: false,
                    });
                }
                let row = crate::send::forward_message(
                    &session,
                    &self.store,
                    &request.source_chat_id,
                    &request.message_id,
                    &request.target_chat_id,
                )
                .await
                .map_err(|(code, message, retryable)| Failure {
                    // The Go answered its forward refusal as invalid_argument.
                    code: if code == "not_forwardable" {
                        "invalid_argument".into()
                    } else {
                        code
                    },
                    message,
                    retryable,
                })?;
                self.store.remember_outgoing_request(
                    &request.client_message_id,
                    &request.target_chat_id,
                    &fingerprint,
                    &row.id,
                )?;
                Ok(Handled {
                    result: rpc_response::Result::ForwardMessage(
                        whatfast_protocol::ForwardMessageResponse {
                            message: Some(crate::wire::wire_message(&row)),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::OpenContact(request)) => {
                if request.contact_jid.is_empty() {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "contact_jid is required",
                    ));
                }
                let chat = self.open_contact(&request.contact_jid)?;
                Ok(Handled {
                    result: rpc_response::Result::OpenContact(OpenContactResponse {
                        chat: Some(chat),
                    }),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::ListStatuses(_)) => {
                // Purge statuses older than 2 days (rows + cached media on disk).
                let retention_cutoff = crate::db::now_ms() - statuses::STATUS_RETENTION_MS;
                if let Ok((_, expired_paths)) = self.store.purge_expired_statuses(retention_cutoff)
                {
                    crate::storage::purge_paths(&self.media_dir, &expired_paths);
                }
                // The Go resolved the special conversation first: without a
                // stored status chat there is nothing to list.
                let chat_id = self.store.resolve_chat_id("status@broadcast")?;
                if self.store.chat(&chat_id)?.is_none() {
                    return Err(Failure::fatal(
                        "not_found",
                        "the status conversation is not stored",
                    ));
                }
                let items = self
                    .store
                    .status_messages_since(crate::db::now_ms() - statuses::STATUS_WINDOW_MS)?;
                // One group per author, in the order the first status of the
                // author appears: newest author first. The origin keyed the
                // groups by sender and never split one author in two, so a
                // contact that posts twice with someone else in between still
                // gets a single ring.
                let mut groups: Vec<StatusGroup> = Vec::new();
                let mut position_of: std::collections::HashMap<&str, usize> =
                    std::collections::HashMap::new();
                for item in &items {
                    let author = item.sender_jid.as_str();
                    let mut wire = crate::wire::wire_message(item);
                    if let Some(&position) = position_of.get(author) {
                        groups[position].messages.push(wire);
                        continue;
                    }
                    let (sender_name, sender_phone_number) =
                        statuses::status_identity(&self.store, self.session.as_deref(), author);
                    wire.sender_name.clone_from(&sender_name);
                    wire.sender_phone_number.clone_from(&sender_phone_number);
                    position_of.insert(author, groups.len());
                    groups.push(StatusGroup {
                        sender_id: item.sender_jid.clone(),
                        sender_name,
                        sender_phone_number,
                        messages: vec![wire],
                    });
                }
                Ok(Handled {
                    result: rpc_response::Result::ListStatuses(
                        whatfast_protocol::ListStatusesResponse { chat_id, groups },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::SubscribeNewsletter(request)) => {
                let Some(key) = newsletters::newsletter_invite_key(&request.invite_key) else {
                    return Err(Failure::fatal("invalid_argument", "invite_key is required"));
                };
                let session = self.session.clone().ok_or_else(|| {
                    Failure::fatal("newsletter_unavailable", "WhatsApp is not connected")
                })?;
                let connected = self.connected();
                let metadata = session
                    .client
                    .newsletter()
                    .get_metadata_by_invite(&key)
                    .await
                    .map_err(|error| Failure {
                        code: "newsletter_unavailable".into(),
                        message: format!("{error}"),
                        retryable: connected,
                    })?;
                let jid = crate::ingest::jid_text(&metadata.jid);
                self.store.upsert_newsletter(&jid, &metadata.name, false)?;
                // Live counter updates are best effort: the Go only logged a
                // failure here.
                if let Err(error) = session
                    .client
                    .newsletter()
                    .subscribe_live_updates(&metadata.jid)
                    .await
                {
                    tracing::warn!("subscribe channel live updates: {error}");
                }
                let newsletter = Newsletter {
                    jid,
                    name: metadata.name,
                    subscribed_at_ms: crate::db::now_ms(),
                    muted: false,
                };
                Ok(Handled {
                    result: rpc_response::Result::SubscribeNewsletter(
                        whatfast_protocol::SubscribeNewsletterResponse {
                            newsletter: Some(newsletter),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::ListNewsletterMessages(request)) => {
                if request.jid.is_empty() {
                    return Err(Failure::fatal("invalid_argument", "jid is required"));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::fatal("newsletter_unavailable", "WhatsApp is not connected")
                })?;
                let connected = self.connected();
                let messages = self
                    .newsletter_messages(&session, &request.jid, request.limit)
                    .await
                    .map_err(|failure| Failure {
                        code: "newsletter_unavailable".into(),
                        message: failure.message,
                        retryable: connected,
                    })?;
                Ok(Handled {
                    result: rpc_response::Result::ListNewsletterMessages(
                        whatfast_protocol::ListNewsletterMessagesResponse { messages },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::UnsubscribeNewsletter(request)) => {
                if request.jid.is_empty() {
                    return Err(Failure::fatal("invalid_argument", "jid is required"));
                }
                // The Go dropped the subscription from its own store; the
                // WhatsApp server learns it from the channel itself.
                self.store.remove_newsletter(&request.jid)?;
                Ok(Handled {
                    result: rpc_response::Result::UnsubscribeNewsletter(
                        whatfast_protocol::UnsubscribeNewsletterResponse {},
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::ListStickers(_)) => {
                let packs = self.sticker_library()?;
                self.spawn_sticker_prefetch();
                Ok(Handled {
                    result: rpc_response::Result::ListStickers(
                        whatfast_protocol::ListStickersResponse { packs },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::SetMessagePin(request)) => {
                if request.chat_id.is_empty() || request.message_id.is_empty() {
                    return Err(Failure::fatal(
                        "invalid_argument",
                        "chat_id and message_id are required",
                    ));
                }
                if !self.connected() {
                    return Err(Failure::retryable(
                        "not_connected",
                        "WhatsApp is not connected",
                    ));
                }
                let session = self.session.clone().ok_or_else(|| {
                    Failure::retryable("not_connected", "WhatsApp is not connected")
                })?;
                self.set_message_pin(
                    &session,
                    &request.chat_id,
                    &request.message_id,
                    request.pinned,
                )
                .await?;
                Ok(Handled {
                    result: rpc_response::Result::SetMessagePin(SetMessagePinResponse {}),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::ListPinnedMessages(request)) => {
                if request.chat_id.is_empty() {
                    return Err(Failure::fatal("invalid_argument", "chat_id is required"));
                }
                let pins = self.pinned_messages(&request.chat_id)?;
                Ok(Handled {
                    result: rpc_response::Result::ListPinnedMessages(
                        whatfast_protocol::ListPinnedMessagesResponse { pins },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::GetChatHistoryCoverage(request)) => {
                if request.chat_id.is_empty() {
                    return Err(Failure::fatal("invalid_argument", "chat_id is required"));
                }
                let coverage = self.store.history_coverage(&request.chat_id)?;
                Ok(Handled {
                    result: rpc_response::Result::GetChatHistoryCoverage(
                        GetChatHistoryCoverageResponse {
                            coverage: Some(Self::wire_history_coverage(&coverage)),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::GetHistoryOverview(_)) => {
                let overview = self.store.history_overview()?;
                Ok(Handled {
                    result: rpc_response::Result::GetHistoryOverview(GetHistoryOverviewResponse {
                        overview: Some(HistoryOverview {
                            local_message_count: overview.local_message_count,
                            chats_with_messages: overview.chats_with_messages,
                            chats_checked: overview.chats_checked,
                            chats_unknown: overview.chats_unknown,
                            chats_without_anchor: overview.chats_without_anchor,
                        }),
                    }),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::GetIntegrityStatus(_)) => {
                let status = self.store.integrity_status()?;
                Ok(Handled {
                    result: rpc_response::Result::GetIntegrityStatus(GetIntegrityStatusResponse {
                        status: Some(Self::wire_integrity_status(&status)),
                    }),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::RepairLocalCache(_)) => {
                let status = self.store.repair_local_cache()?;
                Ok(Handled {
                    result: rpc_response::Result::RepairLocalCache(
                        whatfast_protocol::RepairLocalCacheResponse {
                            status: Some(Self::wire_integrity_status(&status)),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::StorageUsage(_)) => {
                let usage = crate::storage::scan(&self.media_dir);
                Ok(Handled {
                    result: rpc_response::Result::StorageUsage(usage.to_response(&self.media_dir)),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::ClearMediaCache(_)) => {
                // Only the copies on this computer: the account and the phone
                // are not part of this. The rows that pointed at the deleted
                // files go back to "not downloaded" so the app fetches them
                // again.
                let (freed_bytes, deleted_files) = crate::storage::clear(&self.media_dir);
                self.store.clear_media_paths()?;
                let usage = crate::storage::scan(&self.media_dir);
                Ok(Handled {
                    result: rpc_response::Result::ClearMediaCache(
                        whatfast_protocol::ClearMediaCacheResponse {
                            freed_bytes,
                            deleted_files,
                            usage: Some(usage.to_response(&self.media_dir)),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::GetLinkPreview(request)) => {
                // The card the composer draws while the user types. It needs
                // no WhatsApp connection: the page is public, and a page that
                // does not answer in time leaves the text without a card.
                let url = request.url.trim().to_string();
                if url.is_empty() {
                    return Err(Failure::fatal("invalid_argument", "url is required"));
                }
                let preview = crate::link_preview::for_text(&url).await;
                Ok(Handled {
                    result: rpc_response::Result::GetLinkPreview(
                        whatfast_protocol::GetLinkPreviewResponse {
                            preview: preview
                                .as_ref()
                                .map(|found| whatfast_protocol::LinkPreview {
                                    url: found.matched_text.clone(),
                                    title: found.title.clone(),
                                    description: found.description.clone(),
                                    jpeg_thumbnail: found.thumbnail.clone(),
                                    thumbnail_width: found.width,
                                    thumbnail_height: found.height,
                                }),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::RequestOlderHistory(request)) => {
                let coverage = self.request_older_history(&request.chat_id).await?;
                Ok(Handled {
                    result: rpc_response::Result::RequestOlderHistory(
                        whatfast_protocol::RequestOlderHistoryResponse {
                            coverage: Some(Self::wire_history_coverage(&coverage)),
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::VotePoll(request)) => {
                let message = self
                    .vote_poll(
                        &request.chat_id,
                        &request.poll_message_id,
                        &request.selected_options,
                    )
                    .await?;
                Ok(Handled {
                    result: rpc_response::Result::VotePoll(VotePollResponse {
                        message: Some(message),
                    }),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::RepairRecentReactions(request)) => {
                let (requested, attempts) = self.repair_recent_reactions(&request.chat_id).await?;
                Ok(Handled {
                    result: rpc_response::Result::RepairRecentReactions(
                        RepairRecentReactionsResponse {
                            chat_id: request.chat_id.clone(),
                            requested,
                            attempts,
                        },
                    ),
                    exit_after: false,
                })
            }
            Some(rpc_request::Request::Shutdown(_)) => Ok(Handled {
                result: rpc_response::Result::Shutdown(ShutdownResponse {}),
                exit_after: true,
            }),
            // The drafts live in `agents.db`, which the serve loop owns: the
            // three are answered there, before a request reaches this match.
            Some(rpc_request::Request::DraftPropose(_))
            | Some(rpc_request::Request::DraftList(_))
            | Some(rpc_request::Request::DraftDecide(_))
            | Some(rpc_request::Request::DraftFinish(_)) => Err(Failure::fatal(
                "internal",
                "the drafts of the agents are answered by the serve loop",
            )),
            // The fast mode runs another program and waits for it: it is
            // answered by the serve loop, off the request path.
            Some(rpc_request::Request::AgentAsk(_)) => Err(Failure::fatal(
                "internal",
                "the questions to an agent are answered by the serve loop",
            )),
            // The guide writes a file on the machine: the serve loop owns that
            // path too.
            Some(rpc_request::Request::GuideInstall(_))
            | Some(rpc_request::Request::GuideRemove(_))
            | Some(rpc_request::Request::GuideStatus(_)) => Err(Failure::fatal(
                "internal",
                "the guide of the agents is answered by the serve loop",
            )),
            // The automations live in `agents.db` too, next to the drafts.
            Some(rpc_request::Request::ScheduleList(_))
            | Some(rpc_request::Request::SchedulePut(_))
            | Some(rpc_request::Request::SchedulePause(_))
            | Some(rpc_request::Request::ScheduleRemove(_)) => Err(Failure::fatal(
                "internal",
                "the automations are answered by the serve loop",
            )),
            // No catch-all: the match covers every variant of the contract,
            // so a new RPC fails to compile here until it gets a real arm.
            None => Err(Failure::fatal("invalid_argument", "empty request")),
        }
    }

    /// Emits one backend event through the same pipe the serve loop drains.
    /// The sequence number is assigned by the serve loop, the single writer.
    pub(crate) fn push_event(&self, event: BackendEvent) {
        let _ = self.events.send_blocking(event);
    }

    /// The live session, when the profile is paired and the client is up. The
    /// scheduler delivers the answer of a task through it.
    pub fn session(&self) -> Option<Arc<Session>> {
        self.session.clone()
    }

    /// A handle to the pipe of the events the desktop listens to, for a worker
    /// that answers without a request in front of it: a scheduled send.
    pub fn events(&self) -> async_channel::Sender<BackendEvent> {
        self.events.clone()
    }

    /// The next event sequence number, starting at one.
    pub fn next_sequence(&self) -> u64 {
        self.sequence.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Wraps one event in its envelope; the serve loop assigned its
    /// sequence already.
    pub fn event_envelope(&self, event: BackendEvent) -> Envelope {
        Envelope {
            protocol_version: PROTOCOL_VERSION,
            request_id: 0,
            body: Some(envelope::Body::Event(event)),
        }
    }

    /// Ends the session, if one is up. The serve loop calls this before the
    /// runtime tears down, so the store flushes under a graceful stop.
    pub async fn shutdown(&mut self) {
        if let Some(session) = self.session.take() {
            session.shutdown().await;
        }
    }

    pub(crate) fn respond(&self, request_id: u64, response: RpcResponse) -> Outcome {
        Outcome::Respond(self.envelope_for(request_id, response))
    }

    pub(crate) fn respond_then_exit(&self, request_id: u64, response: RpcResponse) -> Outcome {
        Outcome::RespondThenExit(self.envelope_for(request_id, response))
    }

    pub(crate) fn error_response(
        &self,
        request_id: u64,
        code: &str,
        message: &str,
        retryable: bool,
    ) -> Outcome {
        self.respond(request_id, error(code, message, retryable))
    }

    pub(crate) fn envelope_for(&self, request_id: u64, response: RpcResponse) -> Envelope {
        Envelope {
            protocol_version: PROTOCOL_VERSION,
            request_id,
            body: Some(envelope::Body::Response(response)),
        }
    }

    /// Whether the live session reports a connected WhatsApp link, the
    /// `IsConnected` the Go used for `retryable`.
    pub(crate) fn connected(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| session.state.connection() == ConnectionState::Connected)
    }
}
