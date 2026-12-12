//! Los mensajes en el cable: el historial, la reaccion guardada y el pin.

use super::*;

impl Server {
    /// Maps store rows to wire messages, with the poll definitions the page
    /// needs. One lookup per page, not one per row.
    pub(crate) fn wire_messages(
        &self,
        rows: &[crate::db::MessageRow],
    ) -> rusqlite::Result<Vec<whatfast_protocol::Message>> {
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let chat = rows[0].chat_jid.clone();
        let ids: Vec<String> = rows.iter().map(|row| row.id.clone()).collect();
        let polls = self.store.poll_snapshots(&chat, &ids)?;
        Ok(rows
            .iter()
            .map(|row| {
                let poll = polls.iter().find(|poll| poll.message_id == row.id);
                let mut wire = crate::wire::wire_message_polled(row, poll);
                if !row.from_me && !row.sender_jid.is_empty() {
                    let (name, phone) = super::statuses::status_identity(
                        &self.store,
                        self.session.as_deref(),
                        &row.sender_jid,
                    );
                    wire.sender_name = name;
                    wire.sender_phone_number = phone;
                }
                wire
            })
            .collect())
    }

    /// The reaction this account already stored on one message, if any: the
    /// row `send::send_reaction` wrote carries the real sender.
    pub(crate) fn stored_reaction(
        &self,
        chat_id: &str,
        message_id: &str,
    ) -> Option<crate::db::ReactionRow> {
        self.store
            .message(chat_id, message_id)
            .ok()
            .flatten()
            .and_then(|message| {
                message
                    .reactions
                    .into_iter()
                    .find(|reaction| reaction.from_me)
            })
    }

    /// Pins or unpins one stored message for everyone, the Go
    /// `SetMessagePin`: group admins only, then the add-on, then the local
    /// pin table and its change event.
    pub(crate) async fn set_message_pin(
        &self,
        session: &Session,
        chat_id: &str,
        message_id: &str,
        pinned: bool,
    ) -> Result<(), Failure> {
        let target = self
            .store
            .message(chat_id, message_id)?
            .ok_or_else(|| Failure::fatal("not_found", "message is not stored"))?;
        let chat = target
            .transport_jid
            .parse::<whatsapp_rust::Jid>()
            .map_err(|_| {
                Failure::fatal(
                    "invalid_argument",
                    "not a WhatsApp JID: the stored transport address",
                )
            })?;
        if chat.is_group() {
            let metadata = session
                .client
                .groups()
                .fetch_metadata(&chat)
                .await
                .map_err(|error| Failure {
                    code: "send_failed".into(),
                    message: format!("{error}"),
                    retryable: true,
                })?;
            let own = session
                .client
                .pn()
                .map(|pn| crate::ingest::jid_text(&pn.to_non_ad()));
            let allowed = metadata.participants.iter().any(|participant| {
                let is_me = Some(crate::ingest::jid_text(&participant.jid)) == own
                    || participant
                        .phone_number
                        .as_ref()
                        .map(|phone| Some(crate::ingest::jid_text(phone)) == own)
                        .unwrap_or(false);
                is_me
                    && matches!(
                        participant.participant_type,
                        whatsapp_rust::ParticipantType::Admin
                            | whatsapp_rust::ParticipantType::SuperAdmin
                    )
            });
            if !allowed {
                return Err(Failure::fatal(
                    "permission_denied",
                    "only group admins can pin messages",
                ));
            }
        }
        let mut key = whatsapp_rust::waproto::whatsapp::MessageKey::default();
        key.remote_jid = Some(chat.to_string());
        key.from_me = Some(target.from_me);
        key.id = Some(target.id.clone());
        if chat.is_group() && !target.from_me {
            key.participant = Some(target.sender_jid.clone());
        }
        if pinned {
            // The Go sent no duration; the library always carries one in the
            // add-on, so the WhatsApp default (24 hours) applies.
            session
                .client
                .pin_message_raw(chat, key, whatsapp_rust::PinDuration::Hours24)
                .await
                .map_err(|error| Failure::retryable("send_failed", format!("{error}")))?;
        } else {
            session
                .client
                .unpin_message_raw(chat, key)
                .await
                .map_err(|error| Failure::retryable("send_failed", format!("{error}")))?;
        }
        let pinned_by = session
            .client
            .pn()
            .map(|pn| crate::ingest::jid_text(&pn.to_non_ad()))
            .unwrap_or_default();
        self.store.set_message_pinned(
            chat_id,
            message_id,
            &pinned_by,
            crate::db::now_ms(),
            pinned,
        )?;
        self.push_event(whatfast_protocol::BackendEvent {
            sequence: 0,
            event: Some(
                whatfast_protocol::backend_event::Event::PinnedMessagesChanged(
                    whatfast_protocol::PinnedMessagesChanged {
                        chat_id: chat_id.to_owned(),
                    },
                ),
            ),
        });
        Ok(())
    }

    /// The chat's live pins, newest first, each with its message when the row
    /// is still stored.
    pub(crate) fn pinned_messages(
        &self,
        chat_id: &str,
    ) -> Result<Vec<whatfast_protocol::PinnedMessage>, Failure> {
        let pins: Vec<crate::db::PinnedRow> = self.store.pinned_messages(chat_id)?;
        let mut wired = Vec::with_capacity(pins.len());
        for pin in pins {
            let row = self.store.message(chat_id, &pin.message_id)?;
            wired.push(whatfast_protocol::PinnedMessage {
                message_id: pin.message_id,
                pinned_at_ms: pin.pinned_at,
                pinned_by: pin.pinned_by,
                message: row.as_ref().map(crate::wire::wire_message),
                available: row.is_some(),
            });
        }
        Ok(wired)
    }

    /// Votes on a stored poll, the Go `VotePoll`: the target must be a poll
    /// with a stored definition, the options must exist and fit the
    /// selectable count, and the key the vote encrypts with must be stored
    /// (the creation stored it, the ingested definitions carry it).
    pub(crate) async fn vote_poll(
        &self,
        chat_id: &str,
        poll_message_id: &str,
        selected: &[String],
    ) -> Result<whatfast_protocol::Message, Failure> {
        if chat_id.is_empty() || poll_message_id.is_empty() {
            return Err(Failure::fatal(
                "invalid_argument",
                "chat_id and poll_message_id are required",
            ));
        }
        if !self.connected() {
            return Err(Failure::retryable(
                "not_connected",
                "WhatsApp is not connected",
            ));
        }
        let session = self
            .session
            .clone()
            .ok_or_else(|| Failure::retryable("not_connected", "WhatsApp is not connected"))?;
        let row = self
            .store
            .message(chat_id, poll_message_id)?
            .ok_or_else(|| Failure::fatal("not_found", "poll message is not stored"))?;
        if row.kind != "poll" {
            return Err(Failure::fatal("invalid_argument", "target is not a poll"));
        }
        let snapshots = self
            .store
            .poll_snapshots(&row.chat_jid, std::slice::from_ref(&row.id))?;
        let Some(definition) = snapshots.first() else {
            return Err(Failure::fatal(
                "invalid_argument",
                "poll has no stored definition",
            ));
        };
        if selected.len() > definition.selectable_count as usize && definition.selectable_count > 0
        {
            return Err(Failure::fatal(
                "invalid_argument",
                "too many poll options selected",
            ));
        }
        for name in selected {
            if !definition.options.iter().any(|option| &option.name == name) {
                return Err(Failure::fatal(
                    "invalid_argument",
                    format!("unknown poll option {name:?}"),
                ));
            }
        }
        let meta = self.store.poll_meta(&row.chat_jid, &row.id)?;
        let secret = meta
            .as_ref()
            .map(|meta| meta.message_secret.clone())
            .unwrap_or_default();
        if secret.is_empty() {
            return Err(Failure::fatal(
                "not_found",
                "the poll key is not stored for this vote",
            ));
        }
        let creator_name = if meta
            .as_ref()
            .is_some_and(|meta| !meta.creator_jid.is_empty())
        {
            meta.as_ref()
                .map(|meta| meta.creator_jid.clone())
                .unwrap_or_default()
        } else if row.from_me {
            session.state.own_user_id()
        } else {
            String::new()
        };
        if creator_name.is_empty() {
            return Err(Failure::fatal(
                "not_found",
                "the poll key is not stored for this vote",
            ));
        }
        let chat_jid = row
            .transport_jid
            .parse::<whatsapp_rust::Jid>()
            .map_err(|_| Failure::fatal("invalid_argument", "not a WhatsApp JID: the poll chat"))?;
        let creator_jid = creator_name.parse::<whatsapp_rust::Jid>().map_err(|_| {
            Failure::fatal("invalid_argument", "not a WhatsApp JID: the poll creator")
        })?;
        session
            .client
            .polls()
            .vote_raw(&chat_jid, &row.id, &creator_jid, &secret, selected)
            .await
            .map_err(|error| Failure::retryable("send_failed", format!("{error}")))?;
        let voter = session.state.own_user_id();
        self.store
            .apply_poll_vote(&row.chat_jid, &row.id, &voter, selected, now_ms(), true)?;
        self.push_event(crate::ingest::message_upserted(&row));
        let mut wired = self.wire_messages(std::slice::from_ref(&row))?;
        wired
            .pop()
            .ok_or_else(|| Failure::fatal("internal", "the voted poll left the store"))
    }

    /// Replays the pending placeholder resends of one chat, the Go
    /// `RepairRecentReactions`: without pending rows there is nothing to
    /// repair; every row goes out through its own resend request and only
    /// the answered ones complete.
    pub(crate) async fn repair_recent_reactions(
        &self,
        chat_id: &str,
    ) -> Result<(bool, u32), Failure> {
        if chat_id.is_empty() {
            return Err(Failure::fatal("invalid_argument", "chat_id is required"));
        }
        if !self.connected() {
            return Err(Failure::retryable(
                "not_connected",
                "WhatsApp is not connected",
            ));
        }
        let session = self
            .session
            .clone()
            .ok_or_else(|| Failure::retryable("not_connected", "WhatsApp is not connected"))?;
        let items = self.store.pending_legacy_replays(chat_id, 16)?;
        if items.is_empty() {
            return Err(Failure::fatal(
                "not_found",
                "chat is not marked for reaction repair",
            ));
        }
        let own = session
            .client
            .pn()
            .ok_or_else(|| Failure::retryable("not_connected", "WhatsApp is not connected"))?;
        let request_id = format!("repair-{}", now_ms());
        let mut attempts = 0_u32;
        let mut sent = 0_u32;
        let mut first_error = String::new();
        for item in &items {
            attempts = attempts.max(item.attempts + 1);
            self.store.mark_legacy_replay_requested(
                &item.chat_jid,
                &item.event_message_id,
                &request_id,
            )?;
            let chat_jid = item
                .transport_jid
                .parse::<whatsapp_rust::Jid>()
                .map_err(|_| {
                    Failure::fatal("invalid_argument", "not a WhatsApp JID: the repair chat")
                })?;
            let sender_jid = if item.from_me {
                own.clone()
            } else {
                item.sender_jid.parse::<whatsapp_rust::Jid>().map_err(|_| {
                    Failure::fatal("invalid_argument", "not a WhatsApp JID: the repair sender")
                })?
            };
            let timestamp = whatsapp_rust::chrono::DateTime::from_timestamp_millis(item.timestamp)
                .unwrap_or_else(whatsapp_rust::chrono::Utc::now);
            let info = std::sync::Arc::new(wacore::types::message::MessageInfo {
                source: wacore::types::message::MessageSource {
                    chat: chat_jid,
                    sender: sender_jid,
                    is_from_me: item.from_me,
                    is_group: item.transport_jid.ends_with("@g.us")
                        || item.transport_jid.ends_with("@broadcast"),
                    ..Default::default()
                },
                id: item.event_message_id.clone().into(),
                timestamp,
                ..Default::default()
            });
            match session
                .client
                .retry_pdo_placeholder_resend_request(&info)
                .await
            {
                Ok(_) => {
                    self.store
                        .complete_legacy_replay(&item.chat_jid, &item.event_message_id)?;
                    sent += 1;
                }
                Err(error) => {
                    if first_error.is_empty() {
                        first_error = format!("{error}");
                    }
                }
            }
        }
        if sent == 0 {
            return Err(Failure::retryable(
                "repair_request_failed",
                std::mem::take(&mut first_error),
            ));
        }
        Ok((true, attempts))
    }

    /// The wire coverage of one stored row, the Go `wireHistoryCoverage`
    /// with the same state names.
    pub(crate) fn wire_history_coverage(data: &HistoryCoverageData) -> HistoryCoverage {
        let state = match data.state.as_str() {
            "requesting" => HistoryCoverageState::Requesting,
            "more_available" => HistoryCoverageState::MoreAvailable,
            "exhausted" => HistoryCoverageState::Exhausted,
            "no_anchor" => HistoryCoverageState::NoAnchor,
            "offline" => HistoryCoverageState::Offline,
            "failed" => HistoryCoverageState::Failed,
            "stalled" => HistoryCoverageState::Stalled,
            _ => HistoryCoverageState::Unknown,
        };
        HistoryCoverage {
            chat_id: data.chat_id.clone(),
            state: state as i32,
            revision: data.revision,
            local_message_count: data.local_message_count,
            oldest_message_timestamp_ms: data.oldest_message_timestamp,
            on_demand_messages_added: data.on_demand_added,
            last_requested_count: data.last_requested_count,
            last_received_count: data.last_received_count,
            last_added_count: data.last_added_count,
            last_requested_at_ms: data.last_requested_at,
            retry_after_ms: data.retry_after,
            detail: data.detail.clone(),
        }
    }

    /// The wire health of one stored status, the Go `wireIntegrityStatus`.
    pub(crate) fn wire_integrity_status(status: &IntegrityStatusData) -> IntegrityStatus {
        IntegrityStatus {
            database_ok: status.database_ok,
            detail: status.detail.clone(),
            pending_inbound: status.pending_inbound,
            failed_inbound: status.failed_inbound,
            oldest_pending_at_ms: status.oldest_pending_at,
            last_message_persisted_at_ms: status.last_message_persisted_at,
            last_reconciliation_at_ms: status.last_reconciliation_at,
            inconsistent_chats: status.inconsistent_chats,
        }
    }

    /// One coverage change as the desktop event, the Go `emitHistoryCoverage`.
    pub(crate) fn history_coverage_changed(data: &HistoryCoverageData) -> BackendEvent {
        BackendEvent {
            sequence: 0,
            event: Some(
                whatfast_protocol::backend_event::Event::HistoryCoverageChanged(
                    HistoryCoverageChanged {
                        coverage: Some(Self::wire_history_coverage(data)),
                    },
                ),
            ),
        }
    }

    /// Asks WhatsApp for the 50 messages older than the anchor, the Go
    /// `RequestOlderHistory`: the coverage state machine, the busy window
    /// and the offline path included. A successful send leaves the row in
    /// `requesting` and arms a 30 s expiry: history that lands grows the
    /// local count, and the expiry then reports `more_available` instead of
    /// `failed`, so a fulfilled request never ends as a failure.
    pub(crate) async fn request_older_history(
        &self,
        chat_id: &str,
    ) -> Result<HistoryCoverageData, Failure> {
        if chat_id.is_empty() {
            return Err(Failure::fatal("invalid_argument", "chat_id is required"));
        }
        let coverage = self.store.history_coverage(chat_id)?;
        let now = now_ms();
        if coverage.local_message_count == 0 {
            return Err(Failure::fatal(
                "history_unavailable",
                "no local message is available to anchor an older-history request",
            ));
        }
        if coverage.state == "exhausted" {
            return Err(Failure::fatal(
                "history_unavailable",
                "WhatsApp returned no older messages for this chat",
            ));
        }
        if coverage.retry_after > now {
            return Err(Failure::retryable(
                "history_busy",
                "older-history request is cooling down",
            ));
        }
        {
            let mut in_flight = self.older_history.lock().expect("older-history lock");
            if in_flight.is_some() {
                return Err(Failure::retryable(
                    "history_busy",
                    "another older-history request is already in progress",
                ));
            }
            *in_flight = Some((coverage.chat_id.clone(), now));
        }
        // Every early return below releases the slot; the expiry task takes
        // it over once the request reached the wire.
        let mut slot_guard = OlderHistoryGuard::new(Arc::clone(&self.older_history));
        if !self.connected() {
            let saved = self.store.save_history_coverage(HistoryCoverageData {
                state: "offline".into(),
                detail: "WhatsApp is offline; reconnect before requesting older messages".into(),
                ..coverage
            })?;
            self.push_event(Self::history_coverage_changed(&saved));
            return Err(Failure::retryable(
                "not_connected",
                "WhatsApp is not connected",
            ));
        }
        let Some(session) = self.session.clone() else {
            return Err(Failure::retryable(
                "not_connected",
                "WhatsApp is not connected",
            ));
        };
        let Some(anchor) = self.store.oldest_message_row(&coverage.chat_id)? else {
            return Err(Failure::fatal(
                "history_unavailable",
                "no local message is available to anchor an older-history request",
            ));
        };
        let transport = anchor
            .transport_jid
            .parse::<whatsapp_rust::Jid>()
            .map_err(|_| {
                Failure::fatal("invalid_argument", "not a WhatsApp JID: the stored anchor")
            })?;
        let before = coverage.local_message_count;
        let mut requesting = coverage;
        requesting.state = "requesting".into();
        requesting.last_requested_count = 50;
        requesting.last_received_count = 0;
        requesting.last_added_count = 0;
        requesting.last_requested_at = now;
        requesting.retry_after = 0;
        requesting.detail = "Requesting 50 older messages from WhatsApp".into();
        let requesting = self.store.save_history_coverage(requesting)?;
        self.push_event(Self::history_coverage_changed(&requesting));
        let send = session
            .client
            .fetch_message_history(&transport, &anchor.id, anchor.from_me, anchor.timestamp, 50)
            .await;
        if let Err(error) = send {
            let saved = self.store.save_history_coverage(HistoryCoverageData {
                state: "failed".into(),
                detail: format!("Failed to send older-history request: {error}"),
                retry_after: now_ms() + 15_000,
                ..requesting
            })?;
            self.push_event(Self::history_coverage_changed(&saved));
            return Err(Failure::retryable(
                "history_request_failed",
                format!("{error}"),
            ));
        }
        // The phone answers through the history-sync events, which land as
        // messages; when nothing lands in 30 s the request failed, the Go's
        // `expireOlderHistoryRequest`. The slot releases when the expiry
        // runs, so a second call while one runs still answers `history_busy`.
        slot_guard.disarm();
        let store = Arc::clone(&self.store);
        let events = self.events.clone();
        let in_flight = Arc::clone(&self.older_history);
        let chat_id = requesting.chat_id.clone();
        let requested_at = requesting.last_requested_at;
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            let current = match store.history_coverage(&chat_id) {
                Ok(current) => current,
                Err(_) => {
                    *in_flight.lock().expect("older-history lock") = None;
                    return;
                }
            };
            if current.state == "requesting" && current.last_requested_at == requested_at {
                let now = now_ms();
                let saved = if current.local_message_count > before {
                    HistoryCoverageData {
                        state: "more_available".into(),
                        detail: "More older messages can be requested".into(),
                        ..current
                    }
                } else {
                    HistoryCoverageData {
                        state: "failed".into(),
                        detail:
                            "WhatsApp did not return older messages before the request timed out"
                                .into(),
                        retry_after: now + 15_000,
                        ..current
                    }
                };
                if let Ok(saved) = store.save_history_coverage(saved) {
                    let _ = events
                        .send(BackendEvent {
                            sequence: 0,
                            event: Some(
                                whatfast_protocol::backend_event::Event::HistoryCoverageChanged(
                                    HistoryCoverageChanged {
                                        coverage: Some(Self::wire_history_coverage(&saved)),
                                    },
                                ),
                            ),
                        })
                        .await;
                }
            }
            let mut slot = in_flight.lock().expect("older-history lock");
            if *slot == Some((chat_id, requested_at)) {
                *slot = None;
            }
        });
        Ok(requesting)
    }
}
