//! Los contactos y los grupos: abrir un jid y adoptar una conversacion.

use super::*;

/// The `participant` of a read receipt: the author of a group message and
/// nothing for a direct chat, where the chat itself is the author on the
/// wire. A group row whose author is unknown falls back to no participant
/// instead of naming the group.
///
/// The rule is the chat, not the stored sender: a direct chat addressed by
/// phone number can store its contact under the LID, and naming that LID was
/// what made the receipt of a direct chat look like a group one. WhatsApp
/// then had no author to credit and the phone kept the message unread.
pub(crate) fn receipt_participant(transport: &str, sender: &str) -> Option<whatsapp_rust::Jid> {
    let chat = transport.parse::<whatsapp_rust::Jid>().ok()?;
    if !(chat.is_group() || chat.is_broadcast_list() || chat.is_status_broadcast()) {
        return None;
    }
    if sender == transport {
        return None;
    }
    sender.parse::<whatsapp_rust::Jid>().ok()
}

impl Server {
    /// One conversation's info card: the fresh chat row, the participants
    /// of a group (names resolved through the contacts store), or the peer's
    /// presentation for a direct chat.
    pub(crate) async fn chat_info(
        &self,
        chat_id: &str,
    ) -> Result<whatfast_protocol::GetChatInfoResponse, Failure> {
        let chat = self.store.chat(chat_id)?.ok_or_else(|| {
            // The Go answered "unknown chat" as invalid_argument, not as a
            // missing resource.
            Failure::fatal("invalid_argument", "unknown chat")
        })?;
        let mut response = whatfast_protocol::GetChatInfoResponse {
            chat: Some(crate::wire::wire_chat(&chat)),
            address: chat.address_jid.clone(),
            ..Default::default()
        };
        if chat.address_jid.ends_with("@g.us") {
            // The Go asked the server for group facts and refused the call
            // when the client was not ready or the lookup failed.
            let Some(session) = &self.session else {
                return Err(Failure::retryable(
                    "chat_info_unavailable",
                    "whatsapp client is not ready",
                ));
            };
            let parsed = chat_id.parse::<whatsapp_rust::Jid>().map_err(|error| {
                Failure::fatal("invalid_argument", format!("not a WhatsApp JID: {error}"))
            })?;
            let metadata = session
                .client
                .groups()
                .fetch_metadata(&parsed)
                .await
                .map_err(|error| Failure::retryable("chat_info_unavailable", error.to_string()))?;
            {
                response.description = metadata.description.clone().unwrap_or_default();
                response.created_at_ms = metadata
                    .creation_time
                    .map(|seconds| seconds as i64 * 1000)
                    .unwrap_or(0);
                response.created_by = metadata
                    .creator
                    .as_ref()
                    .map(crate::ingest::jid_text)
                    .unwrap_or_default();
                response.participant_count = metadata.participants.len() as u32;
                response.participants = metadata
                    .participants
                    .iter()
                    .map(|participant| {
                        let jid = crate::ingest::jid_text(&participant.jid);
                        let (contact_name, push_name, business_name, phone) =
                            self.store.contact(&jid).ok().flatten().unwrap_or_default();
                        let display_name = [
                            contact_name,
                            push_name,
                            business_name,
                            participant
                                .phone_number
                                .as_ref()
                                .map(crate::ingest::jid_text)
                                .unwrap_or_default(),
                            phone,
                        ]
                        .into_iter()
                        .find(|candidate| !candidate.is_empty())
                        .unwrap_or_else(|| jid.clone());
                        // The Go matched the member against both own
                        // identities: the phone number and the hidden one.
                        let own = [
                            session
                                .client
                                .pn()
                                .map(|pn| crate::ingest::jid_text(&pn.to_non_ad())),
                            session
                                .client
                                .lid()
                                .map(|lid| crate::ingest::jid_text(&lid.to_non_ad())),
                        ];
                        let phone_number = participant
                            .phone_number
                            .as_ref()
                            .map(crate::ingest::jid_text)
                            .unwrap_or_default();
                        let is_me = own.iter().flatten().any(|own| {
                            *own == jid || (!phone_number.is_empty() && *own == phone_number)
                        });
                        whatfast_protocol::ChatParticipant {
                            participant_id: jid,
                            display_name,
                            phone_number,
                            // The Go folded the super admin into `IsAdmin`.
                            is_admin: matches!(
                                participant.participant_type,
                                whatsapp_rust::ParticipantType::Admin
                                    | whatsapp_rust::ParticipantType::SuperAdmin
                            ),
                            is_super_admin: matches!(
                                participant.participant_type,
                                whatsapp_rust::ParticipantType::SuperAdmin
                            ),
                            is_me,
                        }
                    })
                    .collect();
                // A fresh subject also names the chat list row.
                if let Some(subject) = metadata.subject
                    && !subject.is_empty()
                    && subject != chat.name
                {
                    self.store.set_chat_name(chat_id, &subject)?;
                    if let Some(fresh) = self.store.chat(chat_id)? {
                        response.chat = Some(crate::wire::wire_chat(&fresh));
                    }
                }
            }
        }
        Ok(response)
    }

    /// Opens (or adopts) the conversation of one direct contact and answers
    /// its chat row, the Go `OpenContact`: parse a direct jid, resolve both
    /// identity forms, fold the twins, and read the row.
    pub(crate) fn open_contact(&self, raw_jid: &str) -> Result<whatfast_protocol::Chat, Failure> {
        let parsed = raw_jid
            .parse::<whatsapp_rust::Jid>()
            .map_err(|_| Failure::fatal("invalid_argument", "invalid direct-contact JID"))?
            .to_non_ad();
        if !parsed.is_pn() && !parsed.is_lid() {
            return Err(Failure::fatal(
                "invalid_argument",
                "invalid direct-contact JID",
            ));
        }
        let transport = parsed.to_string();
        let mut addresses = vec![transport.clone()];
        if let Some(session) = &self.session {
            for alias in session.identity.aliases(&transport) {
                if alias != transport && !addresses.contains(&alias) {
                    addresses.push(alias);
                }
            }
        }
        let chat_id = self.adopt_conversation(&addresses)?;
        let chat = self
            .store
            .chat(&chat_id)?
            .ok_or_else(|| Failure::fatal("not_found", "no such conversation"))?;
        Ok(crate::wire::wire_chat(&chat))
    }

    /// Registers every address form under one conversation, folding whatever
    /// twins the store already had. The Go `EnsureConversation` did the same
    /// inside the store; this port owns the fold in the reconciliation pass,
    /// so the dispatch asks for it explicitly here.
    pub(crate) fn adopt_conversation(&self, addresses: &[String]) -> Result<String, Failure> {
        let existing = self.store.chats_of_addresses(addresses)?;
        // A chat keyed by the hidden identity wins, the Go rule: its
        // `preferred_jid` is the LID the phone keeps using.
        let winner = existing
            .iter()
            .find(|jid| jid.ends_with("@lid"))
            .or_else(|| existing.first())
            .cloned()
            .unwrap_or_else(|| addresses[0].clone());
        self.store.ensure_chat(&winner, &winner)?;
        for other in &existing {
            if other != &winner {
                self.store.merge_chats(&winner, other)?;
                self.push_event(chat_merged(other, &winner));
            }
        }
        for address in addresses {
            if let Some((old, _)) = self.store.adopt_address(address, &winner)?
                && old != winner
            {
                self.store.merge_chats(&winner, &old)?;
                self.push_event(chat_merged(&old, &winner));
            }
        }
        Ok(winner)
    }
}
