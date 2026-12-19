//! Los mensajes: insercion, paginas, reacciones, historial y la cola de salida.

use super::*;

impl Store {
    /// Applies one message through the reducer the Go sidecar used for live
    /// and history rows: a re-delivery fills blanks and wins mutations
    /// without erasing newer state, the chat pointer only moves forward, and
    /// the unread counter grows once per new incoming row.
    ///
    /// Returns true when the row is new (a replay is not).
    pub fn insert_message(&self, message: &MessageRow) -> rusqlite::Result<bool> {
        if message.kind == "reaction" {
            // Legacy reaction pseudo-messages are events, not content; the Go
            // reducer never stored them as message rows.
            self.ensure_chat(&message.chat_jid, &message.chat_jid)?;
            return Ok(false);
        }
        // The Go reducer stamped an event that carried no time when it
        // reduced it; a zero timestamp must not land in the timeline.
        self.write(|conn| Self::insert_message_in(conn, message, row_timestamp(message)))
    }

    /// Persists the rows of one conversation in a single transaction.
    ///
    /// The caller already ensured the chat: the history sync of a
    /// conversation does it once and every row of the batch points at it.
    /// The order is the order the rows came in, so the two halves of an HD
    /// upload stay adjacent and the child still finds the parent that the
    /// same batch stored before it. Returns the indexes of the rows that
    /// became messages: an HD child that folded into its parent is not one.
    pub fn insert_history_messages(&self, messages: &[MessageRow]) -> rusqlite::Result<Vec<usize>> {
        self.write(|conn| {
            let mut inserted = Vec::with_capacity(messages.len());
            for (index, message) in messages.iter().enumerate() {
                // The reaction pseudo-messages are events, not content: the
                // per-row reducer skipped them and the batch does too.
                if message.kind == "reaction" {
                    continue;
                }
                // A fold that fails leaves the row as a message of its own,
                // which is what the per-row loop did with the error.
                if let Some(dual) = stored_dual_upload(message)
                    && matches!(
                        adopt_hd_child_in(conn, &message.chat_jid, &dual, message),
                        Ok(child) if !child.is_orphan()
                    )
                {
                    continue;
                }
                Self::insert_message_in(conn, message, row_timestamp(message))?;
                inserted.push(index);
            }
            Ok(inserted)
        })
    }

    /// Persists the rows in one transaction, without the fold of the HD child.
    ///
    /// The legacy repair rewrites rows that are already chosen: the plain
    /// reducer is what it wants, only without a commit per row.
    pub fn insert_messages(&self, messages: &[MessageRow]) -> rusqlite::Result<()> {
        self.write(|conn| {
            for message in messages {
                if message.kind == "reaction" {
                    continue;
                }
                Self::insert_message_in(conn, message, row_timestamp(message))?;
            }
            Ok(())
        })
    }

    /// El cuerpo de `insert_message`, sobre una conexión que el llamador ya
    /// tiene abierta. La reserva de un envío escribe la fila del mensaje y la
    /// de `outgoing_requests` en una sola transacción.
    fn insert_message_in(
        conn: &Connection,
        message: &MessageRow,
        timestamp: i64,
    ) -> rusqlite::Result<bool> {
        if let Some(old) = conn
            .query_row(
                &format!("{MESSAGE_SELECT} WHERE m.chat_jid=?1 AND m.id=?2"),
                params![message.chat_jid, message.id],
                message_from_row,
            )
            .optional()?
        {
            let merged = merge_message(&old, message, timestamp);
            update_message_row(conn, &merged)?;
            return finish_message_write(conn, &merged, merged.timestamp, false);
        }
        // The insert runs through a closure so a foreign-key miss can
        // adopt the chat and retry once instead of losing the write.
        let insert = |conn: &Connection| {
            conn.execute(
                "INSERT OR IGNORE INTO messages(
                   id,chat_jid,transport_jid,sender_jid,text,timestamp,from_me,status,kind,
                   reply_to_id,reply_to_chat_id,edited_at,revoked,forwarding_score,unread,
                   image_mime,image_caption,image_thumbnail,image_local_path,image_direct_path,
                   image_media_key,image_file_sha256,image_file_enc_sha256,image_width,image_height,image_size,image_animated,
                   media_mime,media_file_name,media_local_path,media_direct_path,media_media_key,
                   media_file_sha256,media_file_enc_sha256,media_width,media_height,media_size,
                   media_duration,media_voice,media_animated,media_caption,
                   contacts_json,location_lat,location_lng,location_name,location_address,location_url,location_live,
                   link_preview_url,link_preview_title,link_preview_description,link_preview_thumbnail,link_preview_width,link_preview_height,payload,
                   is_zap,expires_at_ms
                 ) VALUES(
                   ?1,?2,?3,?4,?5,?6,?7,?8,?9,
                   ?10,?11,?12,?13,?14,?15,
                   ?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,
                   ?28,?29,?30,?31,?32,?33,?34,?35,?36,?37,?38,?39,?40,?41,
                   ?42,?43,?44,?45,?46,?47,?48,
                   ?49,?50,?51,?52,?53,?54,?55,
                   ?56,?57
                 )",
                params![
                    message.id, message.chat_jid, message.transport_jid, message.sender_jid,
                    message.text, timestamp, message.from_me as i64, message.status,
                    message.kind, message.reply_to_id, message.reply_to_chat_id, message.edited_at,
                    message.revoked as i64, message.forwarding_score, message.unread as i64,
                    message.image_mime, message.image_caption, message.image_thumbnail,
                    message.image_local_path, message.image_direct_path, message.image_media_key,
                    message.image_file_sha256, message.image_file_enc_sha256, message.image_width,
                    message.image_height, message.image_size, message.image_animated as i64,
                    message.media_mime, message.media_file_name, message.media_local_path,
                    message.media_direct_path, message.media_media_key, message.media_file_sha256,
                    message.media_file_enc_sha256, message.media_width, message.media_height,
                    message.media_size, message.media_duration, message.media_voice as i64,
                    message.media_animated as i64, message.media_caption, message.contacts_json,
                    message.location_lat, message.location_lng, message.location_name,
                    message.location_address, message.location_url, message.location_live as i64,
                    message.link_preview_url, message.link_preview_title,
                    message.link_preview_description, message.link_preview_thumbnail,
                    message.link_preview_width, message.link_preview_height,
                    message.payload, message.is_zap as i64, message.expires_at_ms
                ],
            )
        };
        let changed = match insert(conn) {
            Ok(changed) => changed,
            // `INSERT OR IGNORE` does not ignore a foreign-key miss: the
            // error is hard. Adopt the chat and retry once instead of
            // losing the write; anything else propagates.
            Err(error) if is_missing_chat(&error) => {
                ensure_chat_in(conn, &message.chat_jid, &message.chat_jid)?;
                insert(conn)?
            }
            Err(error) => return Err(error),
        };
        if changed == 0 {
            return Ok(false);
        }
        finish_message_write(conn, message, timestamp, true)
    }

    /// Reserva un mensaje saliente y su fila de `outgoing_requests` en una sola
    /// transacción. Si la segunda escritura falla, la primera también se
    /// revierte: no queda una fila PENDING huérfana.
    pub fn reserve_outgoing(
        &self,
        message: &MessageRow,
        client_request_id: &str,
        chat_id: &str,
        fingerprint: &str,
    ) -> rusqlite::Result<bool> {
        let timestamp = if message.timestamp == 0 {
            now_ms()
        } else {
            message.timestamp
        };
        self.write(|conn| {
            let created = Self::insert_message_in(conn, message, timestamp)?;
            conn.execute(
                "INSERT INTO outgoing_requests(client_request_id,chat_jid,text,message_id,created_at)
                 VALUES(?1,?2,?3,?4,?5)
                 ON CONFLICT(client_request_id) DO UPDATE SET
                   chat_jid=excluded.chat_jid,
                   text=excluded.text,
                   message_id=excluded.message_id",
                params![
                    client_request_id,
                    chat_id,
                    fingerprint,
                    message.id,
                    now_ms()
                ],
            )?;
            Ok(created)
        })
    }

    /// Guards a message that could not be stored: the row stays in the
    /// journal with the error, so the integrity panel and the operator can
    /// see it instead of the message disappearing. The payload is the raw
    /// envelope when the library gave one.
    pub fn journal_inbound(&self, message: &MessageRow, error: &str) -> rusqlite::Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO inbound_messages(
                   chat_jid,message_id,payload,increment_unread,attempts,
                   next_attempt_at,last_error,created_at)
                 VALUES(?1,?2,?3,?4,1,?5,?6,?5)",
                params![
                    message.chat_jid,
                    message.id,
                    message.payload,
                    message.unread as i64,
                    now_ms(),
                    error
                ],
            )?;
            Ok(())
        })
    }

    /// Guards one event that is not a message (a receipt, a reaction) after
    /// its write failed.
    pub fn journal_inbound_event(
        &self,
        kind: &str,
        chat_jid: &str,
        entity_id: &str,
        error: &str,
    ) -> rusqlite::Result<()> {
        self.journal_inbound_event_with_payload(kind, chat_jid, entity_id, &[], error)
    }

    /// Guards one event together with the bytes it could not decrypt, so a
    /// later repair can try again once the parent secret arrives.
    pub fn journal_inbound_event_with_payload(
        &self,
        kind: &str,
        chat_jid: &str,
        entity_id: &str,
        payload: &[u8],
        error: &str,
    ) -> rusqlite::Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO inbound_events(
                   event_kind,chat_jid,entity_id,payload,attempts,
                   next_attempt_at,last_error,created_at)
                  VALUES(?1,?2,?3,?4,1,?5,?6,?5)",
                params![kind, chat_jid, entity_id, payload, now_ms(), error],
            )?;
            Ok(())
        })
    }

    /// Ascending page strictly after the cursor. Both cursor halves are
    /// required, like the Go `MessagesAfter`: without them the call is a bug,
    /// not the newest page.
    pub fn messages_after(
        &self,
        chat_jid: &str,
        after_ts: i64,
        after_id: &str,
        limit: u32,
    ) -> rusqlite::Result<(Vec<MessageRow>, bool)> {
        if after_ts <= 0 || after_id.is_empty() {
            return Err(invalid_parameter(
                "after timestamp and message ID are required",
            ));
        }
        let limit = clamp_limit(limit);
        self.read(|conn| {
            let mut statement = conn.prepare(&format!(
                "{MESSAGE_SELECT}
                 WHERE m.chat_jid=?1
                   AND m.kind<>'reaction'
                   AND (m.timestamp > ?2 OR (m.timestamp = ?2 AND m.id > ?3))
                 ORDER BY m.timestamp ASC, m.id ASC LIMIT ?4"
            ))?;
            let mut rows = statement
                .query_map(
                    params![chat_jid, after_ts, after_id, limit + 1],
                    message_from_row,
                )?
                .collect::<Result<Vec<_>, _>>()?;
            attach_reactions(conn, &mut rows)?;
            let has_more = rows.len() as u32 > limit;
            if has_more {
                rows.truncate(limit as usize);
            }
            Ok((rows, has_more))
        })
    }

    /// The window the Go `MessagesAround` built: `side_limit` messages
    /// strictly older, the anchor, and `side_limit` strictly newer, in
    /// oldest-to-newest order. The side limit defaults to 25 and never
    /// exceeds 50, like the oracle.
    pub fn messages_around(
        &self,
        chat_jid: &str,
        message_id: &str,
        side_limit: u32,
    ) -> rusqlite::Result<Option<(Vec<MessageRow>, bool, bool)>> {
        let side_limit = if side_limit == 0 || side_limit > 50 {
            25
        } else {
            side_limit
        };
        let Some(anchor) = self.message(chat_jid, message_id)? else {
            return Ok(None);
        };
        let chat_jid = anchor.chat_jid.clone();
        let anchor_ts = anchor.timestamp;
        self.read(|conn| {
            let mut older = conn.prepare(&format!(
                "{MESSAGE_SELECT}
                 WHERE m.chat_jid=?1 AND m.kind<>'reaction'
                   AND (m.timestamp < ?2 OR (m.timestamp = ?2 AND m.id < ?3))
                 ORDER BY m.timestamp DESC, m.id DESC LIMIT ?4"
            ))?;
            let mut older_rows = older
                .query_map(
                    params![&chat_jid, anchor_ts, &anchor.id, side_limit + 1],
                    message_from_row,
                )?
                .collect::<Result<Vec<_>, _>>()?;
            let has_older = older_rows.len() as u32 > side_limit;
            older_rows.truncate(side_limit as usize);
            let mut newer = conn.prepare(&format!(
                "{MESSAGE_SELECT}
                 WHERE m.chat_jid=?1 AND m.kind<>'reaction'
                   AND (m.timestamp > ?2 OR (m.timestamp = ?2 AND m.id > ?3))
                 ORDER BY m.timestamp ASC, m.id ASC LIMIT ?4"
            ))?;
            let mut newer_rows = newer
                .query_map(
                    params![&chat_jid, anchor_ts, &anchor.id, side_limit + 1],
                    message_from_row,
                )?
                .collect::<Result<Vec<_>, _>>()?;
            let has_newer = newer_rows.len() as u32 > side_limit;
            newer_rows.truncate(side_limit as usize);
            let mut all = Vec::with_capacity(older_rows.len() + 1 + newer_rows.len());
            older_rows.reverse();
            all.extend(older_rows);
            all.push(anchor);
            all.extend(newer_rows);
            attach_reactions(conn, &mut all)?;
            Ok(Some((all, has_older, has_newer)))
        })
    }

    /// One stored message with its reactions, or none. The chat lookup is
    /// exact, like `chat`: callers normalize aliases first.
    pub fn message(
        &self,
        chat_jid: &str,
        message_id: &str,
    ) -> rusqlite::Result<Option<MessageRow>> {
        let message = self.read(|conn| {
            conn.query_row(
                &format!("{MESSAGE_SELECT} WHERE m.chat_jid=?1 AND m.id=?2 AND m.kind<>'reaction'"),
                params![chat_jid, message_id],
                message_from_row,
            )
            .optional()
        })?;
        let Some(mut message) = message else {
            return Ok(None);
        };
        self.read(|conn| attach_reactions(conn, std::slice::from_mut(&mut message)))?;
        Ok(Some(message))
    }

    /// One stored message by its id alone, with its reactions. A stanza ack
    /// names the message and not the chat, so this is the lookup the server
    /// answer needs.
    pub fn message_by_id(&self, message_id: &str) -> rusqlite::Result<Option<MessageRow>> {
        let message = self.read(|conn| {
            conn.query_row(
                &format!("{MESSAGE_SELECT} WHERE m.id=?1 AND m.kind<>'reaction' LIMIT 1"),
                params![message_id],
                message_from_row,
            )
            .optional()
        })?;
        let Some(mut message) = message else {
            return Ok(None);
        };
        self.read(|conn| attach_reactions(conn, std::slice::from_mut(&mut message)))?;
        Ok(Some(message))
    }

    /// Records an edit the way the Go reducer did: the stored timestamp stays
    /// put, a revoked row never accepts new text, and the chat preview follows
    /// when the edited row is the one the pointer names.
    pub fn mark_message_edited(
        &self,
        chat_jid: &str,
        message_id: &str,
        text: &str,
    ) -> rusqlite::Result<()> {
        let chat_jid = self.resolve_chat_id(chat_jid)?;
        self.write(|conn| {
            let changed = conn.execute(
                "UPDATE messages SET text=?1, edited_at=?2
                 WHERE chat_jid=?3 AND id=?4 AND revoked=0",
                params![text, now_ms(), chat_jid, message_id],
            )?;
            if changed > 0 {
                conn.execute(
                    "UPDATE chats SET last_message_text=COALESCE((SELECT CASE
                        WHEN text<>'' THEN text
                        WHEN image_caption<>'' THEN image_caption
                        WHEN media_caption<>'' THEN media_caption
                        ELSE '' END
                      FROM messages WHERE chat_jid=?1 AND id=?2),'')
                     WHERE jid=?1 AND last_message_id=?2",
                    params![chat_jid, message_id],
                )?;
            }
            Ok(())
        })
    }

    pub fn mark_message_revoked(&self, chat_jid: &str, message_id: &str) -> rusqlite::Result<()> {
        let chat_jid = self.resolve_chat_id(chat_jid)?;
        self.write(|conn| {
            // The row keeps its text: a revoked row never accepts a new one.
            // What changes is that it is no longer visible: the pointer and the
            // window skip the revoked messages.
            conn.execute(
                "UPDATE messages SET revoked=1, kind='revoked' WHERE chat_jid=?1 AND id=?2",
                params![chat_jid, message_id],
            )?;
            Ok(())
        })?;
        // The pointer of the chat goes back to the last message that can be
        // seen.
        self.refresh_chat_pointer(&chat_jid)
    }

    pub fn set_media_local_path(
        &self,
        chat_jid: &str,
        message_id: &str,
        path: &str,
    ) -> rusqlite::Result<()> {
        self.set_kind_local_path(
            chat_jid,
            message_id,
            path,
            "media_local_path",
            "('video','audio','document')",
        )
    }

    /// Points one sound sticker at the clip the download wrote.
    ///
    /// The clip lives in `media_local_path`: the sticker image has its own
    /// column (`image_local_path`) and the row keeps `kind='sticker'`, so the
    /// filter of the other kinds never matches it.
    pub fn set_sticker_sound_local_path(
        &self,
        chat_jid: &str,
        message_id: &str,
        path: &str,
    ) -> rusqlite::Result<()> {
        self.set_kind_local_path(
            chat_jid,
            message_id,
            path,
            "media_local_path",
            "('sticker')",
        )
    }

    /// Points one message's image or sticker at the cache file the download
    /// wrote: the full-resolution entry the image viewer opens.
    pub fn set_image_local_path(
        &self,
        chat_jid: &str,
        message_id: &str,
        path: &str,
    ) -> rusqlite::Result<()> {
        self.set_kind_local_path(
            chat_jid,
            message_id,
            path,
            "image_local_path",
            "('image','sticker')",
        )
    }

    pub(crate) fn set_kind_local_path(
        &self,
        chat_jid: &str,
        message_id: &str,
        path: &str,
        column: &str,
        kinds: &str,
    ) -> rusqlite::Result<()> {
        let chat_jid = self.resolve_chat_id(chat_jid)?;
        self.write(|conn| {
            let changed = conn.execute(
                &format!(
                    "UPDATE messages SET {column}=?1
                     WHERE chat_jid=?2 AND id=?3 AND kind IN {kinds}"
                ),
                params![path, chat_jid, message_id],
            )?;
            if changed == 0 {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
            Ok(())
        })
    }

    /// Advances one message's delivery status with the Go transition table:
    /// FAILED overrides only a pending or unknown row, a failed row is
    /// recovered by the next real receipt, and nothing else ever goes
    /// backwards. Answers whether the stored status actually changed.
    pub fn set_message_status(
        &self,
        chat_jid: &str,
        message_id: &str,
        status: i64,
    ) -> rusqlite::Result<bool> {
        let chat_jid = self.resolve_chat_id(chat_jid)?;
        self.write(|conn| {
            let current: Option<i64> = conn
                .query_row(
                    "SELECT status FROM messages WHERE chat_jid=?1 AND id=?2",
                    params![chat_jid, message_id],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(current) = current else {
                return Ok(false);
            };
            let next = if status == 5 {
                if current <= 1 { 5 } else { current }
            } else if current == 5 {
                status
            } else {
                current.max(status)
            };
            if next == current {
                return Ok(false);
            }
            conn.execute(
                "UPDATE messages SET status=?1 WHERE chat_jid=?2 AND id=?3",
                params![next, chat_jid, message_id],
            )?;
            Ok(true)
        })
    }

    /// Applies one reaction the way the Go reducer did. A sender keeps one
    /// row per message, an empty emoji leaves a tombstone that a stale replay
    /// cannot overwrite, and the self aliases (PN and LID) collapse into the
    /// newest one.
    pub fn set_reaction(&self, reaction: &ReactionRow) -> rusqlite::Result<()> {
        let chat_jid = self.resolve_chat_id(&reaction.chat_jid)?;
        self.write(|conn| Self::set_reaction_in(conn, &chat_jid, reaction))
    }

    /// Applies the reactions of one chunk of the history in a single
    /// transaction, with the same reducer as `set_reaction`.
    pub fn set_reactions(&self, reactions: &[ReactionRow]) -> rusqlite::Result<()> {
        self.write(|conn| {
            for reaction in reactions {
                let chat_jid = Self::resolve_chat_id_in(conn, &reaction.chat_jid)?;
                Self::set_reaction_in(conn, &chat_jid, reaction)?;
            }
            Ok(())
        })
    }

    /// El cuerpo de `set_reaction`, sobre una conexión que el llamador ya
    /// tiene abierta, con el chat ya resuelto.
    fn set_reaction_in(
        conn: &Connection,
        chat_jid: &str,
        reaction: &ReactionRow,
    ) -> rusqlite::Result<()> {
        let timestamp = if reaction.timestamp == 0 {
            now_ms()
        } else {
            reaction.timestamp
        };
        if reaction.from_me {
            let newest: Option<i64> = conn.query_row(
                "SELECT max(timestamp) FROM reactions
                 WHERE chat_jid=?1 AND message_id=?2 AND from_me=1",
                params![chat_jid, reaction.message_id],
                |row| row.get(0),
            )?;
            if newest.is_some_and(|newest| timestamp < newest) {
                return Ok(());
            }
            // PN and LID are aliases of the same current user: replace
            // every self row atomically so only one survives.
            conn.execute(
                "DELETE FROM reactions WHERE chat_jid=?1 AND message_id=?2 AND from_me=1",
                params![chat_jid, reaction.message_id],
            )?;
            conn.execute(
                "INSERT INTO reactions(chat_jid,message_id,sender_jid,emoji,timestamp,from_me)
                 VALUES(?1,?2,?3,?4,?5,1)",
                params![
                    chat_jid,
                    reaction.message_id,
                    reaction.sender_jid,
                    reaction.emoji,
                    timestamp
                ],
            )?;
            return Ok(());
        }
        conn.execute(
            "INSERT INTO reactions(chat_jid,message_id,sender_jid,emoji,timestamp,from_me)
             VALUES(?1,?2,?3,?4,?5,0)
             ON CONFLICT(chat_jid,message_id,sender_jid)
             DO UPDATE SET emoji=excluded.emoji,timestamp=excluded.timestamp,from_me=excluded.from_me
             WHERE excluded.timestamp>=reactions.timestamp",
            params![
                chat_jid,
                reaction.message_id,
                reaction.sender_jid,
                reaction.emoji,
                timestamp
            ],
        )?;
        Ok(())
    }

    /// One bounded page, oldest-to-newest, ending strictly before the
    /// (timestamp,id) cursor, plus whether an older page exists.
    ///
    /// The Go `Messages` asked for `limit+1` rows and set `NextCursor` only
    /// when the extra row arrived; `has_more` is that same fact, so an
    /// exactly-full page is not announced as a page that does not exist.
    pub fn messages_before_page(
        &self,
        chat_jid: &str,
        before_ts: i64,
        before_id: &str,
        limit: u32,
    ) -> rusqlite::Result<(Vec<MessageRow>, bool)> {
        let limit = clamp_limit(limit);
        self.read(|conn| {
            let mut statement = conn.prepare(&format!(
                "{MESSAGE_SELECT}
                 WHERE m.chat_jid=?1
                   AND m.kind<>'reaction'
                   AND (?2 = 0 OR m.timestamp < ?2 OR (m.timestamp = ?2 AND m.id < ?3))
                 ORDER BY m.timestamp DESC, m.id DESC LIMIT ?4"
            ))?;
            let mut rows = statement
                .query_map(
                    params![chat_jid, before_ts, before_id, limit + 1],
                    message_from_row,
                )?
                .collect::<Result<Vec<_>, _>>()?;
            attach_reactions(conn, &mut rows)?;
            let has_more = rows.len() as u32 > limit;
            if has_more {
                rows.truncate(limit as usize);
            }
            rows.reverse();
            Ok((rows, has_more))
        })
    }

    /// The rows an older build stored as an opaque payload: the label of an
    /// envelope with the bytes of the message it wrapped. The startup
    /// recovery reads them once to rebuild the bubble and the media
    /// descriptor the row never had.
    pub fn opaque_messages(&self) -> rusqlite::Result<Vec<MessageRow>> {
        self.read(|conn| {
            let mut statement = conn.prepare(&format!(
                "{MESSAGE_SELECT}
                 WHERE m.kind IN (
                     'unsupported','group_status','associated_child',
                     'lottie_sticker','ephemeral','device_sent','audio_sticker'
                 )
                   AND length(m.payload)>0
                 ORDER BY m.timestamp"
            ))?;
            let rows = statement
                .query_map([], message_from_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// The `status@broadcast` rows newer than `since`, newest first, capped at
    /// 500 and without reaction pseudo-rows, exactly like the Go
    /// `StatusMessagesSince`. WhatsApp expires a status after 24 hours; the
    /// caller passes the cutoff.
    pub fn status_messages_since(&self, since: i64) -> rusqlite::Result<Vec<MessageRow>> {
        self.read(|conn| {
            let mut statement = conn.prepare(&format!(
                "{MESSAGE_SELECT}
                 WHERE m.transport_jid='status@broadcast'
                   AND m.timestamp>=?1
                   AND m.kind<>'reaction'
                   AND m.revoked=0
                 ORDER BY m.timestamp DESC, m.id DESC LIMIT 500"
            ))?;
            let rows = statement
                .query_map(params![since], message_from_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Deletes `status@broadcast` rows older than `cutoff_ms` and returns any
    /// local media paths they referenced so the caller can remove them from disk.
    pub fn purge_expired_statuses(&self, cutoff_ms: i64) -> rusqlite::Result<(usize, Vec<String>)> {
        self.write(|conn| {
            let mut paths = Vec::new();
            {
                let mut stmt = conn.prepare(
                    "SELECT image_local_path, media_local_path, thumbnail_path
                     FROM messages
                     WHERE transport_jid='status@broadcast' AND timestamp < ?1",
                )?;
                let mut rows = stmt.query(params![cutoff_ms])?;
                while let Some(row) = rows.next()? {
                    for col in 0..3 {
                        let path: String = row.get(col)?;
                        if !path.is_empty() {
                            paths.push(path);
                        }
                    }
                }
            }
            let deleted = conn.execute(
                "DELETE FROM messages WHERE transport_jid='status@broadcast' AND timestamp < ?1",
                params![cutoff_ms],
            )?;
            Ok((deleted, paths))
        })
    }

    /// Records one pin or unpin, the Go `SetMessagePinned` upsert: a stale
    /// write never replaces a newer one.
    pub fn set_message_pinned(
        &self,
        chat_jid: &str,
        message_id: &str,
        pinned_by: &str,
        at: i64,
        pinned: bool,
    ) -> rusqlite::Result<()> {
        let chat_jid = self.resolve_chat_id(chat_jid)?;
        let at = if at == 0 { now_ms() } else { at };
        self.write(|conn| {
            conn.execute(
                "INSERT INTO pinned_messages(chat_jid,message_id,pinned_at,pinned_by,pinned)
                 VALUES(?1,?2,?3,?4,?5)
                 ON CONFLICT(chat_jid,message_id) DO UPDATE SET
                   pinned_at=excluded.pinned_at,pinned_by=excluded.pinned_by,pinned=excluded.pinned
                 WHERE excluded.pinned_at>=pinned_messages.pinned_at",
                params![chat_jid, message_id, at, pinned_by, pinned as i64],
            )?;
            Ok(())
        })
    }

    /// The live pins of one chat, newest first, the order the Go
    /// `PinnedMessages` answered.
    pub fn pinned_messages(&self, chat_jid: &str) -> rusqlite::Result<Vec<PinnedRow>> {
        let chat_jid = self.resolve_chat_id(chat_jid)?;
        self.read(|conn| {
            let mut statement = conn.prepare(
                "SELECT message_id,pinned_at,pinned_by FROM pinned_messages
                 WHERE chat_jid=?1 AND pinned=1 ORDER BY pinned_at DESC, message_id",
            )?;
            let rows = statement
                .query_map(params![chat_jid], |row| {
                    Ok(PinnedRow {
                        message_id: row.get(0)?,
                        pinned_at: row.get(1)?,
                        pinned_by: row.get(2)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// The oldest stored message of one chat, the anchor an older-history
    /// request resumes from.
    pub fn oldest_message_row(&self, chat_id: &str) -> rusqlite::Result<Option<MessageRow>> {
        let chat_id = self.resolve_chat_id(chat_id)?;
        let id: Option<String> = self.read(|conn| {
            conn.query_row(
                "SELECT id FROM messages WHERE chat_jid=?1 AND kind<>'reaction'
                 ORDER BY timestamp,id LIMIT 1",
                params![chat_id],
                |row| row.get(0),
            )
            .optional()
        })?;
        match id {
            Some(id) => self.message(&chat_id, &id),
            None => Ok(None),
        }
    }

    /// The stored answer of one outgoing request id: the chat its fingerprint
    /// names and the message it produced, so a retry replays the row instead
    /// of sending again.
    pub fn outgoing_request(
        &self,
        client_request_id: &str,
    ) -> rusqlite::Result<Option<(String, String, String)>> {
        self.read(|conn| {
            conn.query_row(
                "SELECT chat_jid,text,message_id FROM outgoing_requests
                 WHERE client_request_id=?1",
                params![client_request_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
        })
    }

    /// Remembers the message one outgoing request produced. A replayed id
    /// keeps its first answer.
    pub fn remember_outgoing_request(
        &self,
        client_request_id: &str,
        chat_jid: &str,
        fingerprint: &str,
        message_id: &str,
    ) -> rusqlite::Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO outgoing_requests(client_request_id,chat_jid,text,message_id,created_at)
                 VALUES(?1,?2,?3,?4,?5) ON CONFLICT(client_request_id) DO NOTHING",
                params![client_request_id, chat_jid, fingerprint, message_id, now_ms()],
            )?;
            Ok(())
        })
    }

    /// Reserves one outgoing reaction by its client id, the Go
    /// `ReserveOutgoingReaction` contract: a completed reservation answers the
    /// instant it was sent, so a retry never reaches the network again. The
    /// same id with a different payload is a refusal.
    pub fn reserve_outgoing_reaction(
        &self,
        client_reaction_id: &str,
        chat_jid: &str,
        message_id: &str,
        emoji: &str,
    ) -> rusqlite::Result<ReactionReservation> {
        let chat_jid = self.resolve_chat_id(chat_jid)?;
        // The read and the insert share one write transaction: two callers
        // with the same id used to both see "send" and reach the network.
        self.write(|conn| {
            let existing = conn
                .query_row(
                    "SELECT chat_jid,message_id,emoji,completed_at FROM outgoing_reactions
                     WHERE client_reaction_id=?1",
                    params![client_reaction_id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, i64>(3)?,
                        ))
                    },
                )
                .optional()?;
            let reservation = match existing {
                Some((chat, message, previous, _))
                    if chat != chat_jid || message != message_id || previous != emoji =>
                {
                    return Err(invalid_parameter(
                        "client_reaction_id already used with different payload",
                    ));
                }
                Some((_, _, _, completed_at)) if completed_at > 0 => {
                    ReactionReservation::Completed(completed_at)
                }
                _ => ReactionReservation::Send,
            };
            if matches!(reservation, ReactionReservation::Send) {
                conn.execute(
                    "INSERT INTO outgoing_reactions(client_reaction_id,chat_jid,message_id,emoji,created_at)
                     VALUES(?1,?2,?3,?4,?5) ON CONFLICT(client_reaction_id) DO NOTHING",
                    params![client_reaction_id, chat_jid, message_id, emoji, now_ms()],
                )?;
            }
            Ok(reservation)
        })
    }

    /// Stamps one reaction reservation as completed at `timestamp`.
    pub fn complete_outgoing_reaction(
        &self,
        client_reaction_id: &str,
        chat_jid: &str,
        message_id: &str,
        emoji: &str,
        timestamp: i64,
    ) -> rusqlite::Result<()> {
        let chat_jid = self.resolve_chat_id(chat_jid)?;
        self.write(|conn| {
            conn.execute(
                "UPDATE outgoing_reactions SET completed_at=?1
                 WHERE client_reaction_id=?2 AND chat_jid=?3 AND message_id=?4 AND emoji=?5",
                params![timestamp, client_reaction_id, chat_jid, message_id, emoji],
            )?;
            Ok(())
        })
    }

    /// Queues a message in the offline outbox for automatic retry upon reconnect.
    pub fn enqueue_outbox(
        &self,
        chat_jid: &str,
        text: &str,
        reply_to_id: &str,
        created_at: i64,
    ) -> rusqlite::Result<i64> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO outbox(chat_jid, text, reply_to_id, created_at) VALUES(?1, ?2, ?3, ?4)",
                rusqlite::params![chat_jid, text, reply_to_id, created_at],
            )?;
            Ok(conn.last_insert_rowid())
        })
    }

    /// Returns all pending outbox messages in FIFO order.
    pub fn pending_outbox(&self) -> rusqlite::Result<Vec<OutboxEntry>> {
        self.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, chat_jid, text, reply_to_id, created_at FROM outbox ORDER BY id ASC",
            )?;
            let rows = stmt
                .query_map([], |row| {
                    Ok(OutboxEntry {
                        id: row.get(0)?,
                        chat_jid: row.get(1)?,
                        text: row.get(2)?,
                        reply_to_id: row.get(3)?,
                        created_at: row.get(4)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Removes a flushed outbox entry by id.
    pub fn remove_outbox(&self, id: i64) -> rusqlite::Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM outbox WHERE id=?1", [id])?;
            Ok(())
        })
    }

    /// The coverage of one chat's history, the Go `HistoryCoverage`: the live
    /// counts off `messages` plus the request state off `history_coverage`.
    /// A chat with no local message has no anchor; a short batch that the
    /// phone once called the end stops being one when more arrived.
    pub fn history_coverage(&self, chat_id: &str) -> rusqlite::Result<HistoryCoverageData> {
        let chat_id = self.resolve_chat_id(chat_id)?;
        self.read(|conn| {
            let (local_message_count, oldest): (i64, Option<i64>) = conn.query_row(
                "SELECT count(*),min(timestamp) FROM messages
                 WHERE chat_jid=?1 AND kind<>'reaction'",
                params![chat_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let mut data = HistoryCoverageData {
                chat_id: chat_id.clone(),
                local_message_count: local_message_count.max(0) as u64,
                oldest_message_timestamp: oldest.unwrap_or(0),
                ..Default::default()
            };
            let stored: Option<HistoryCoverageData> = conn
                .query_row(
                    "SELECT state,revision,on_demand_added,last_requested_count,
                            last_received_count,last_added_count,last_requested_at,
                            retry_after,detail
                     FROM history_coverage WHERE chat_jid=?1",
                    params![chat_id],
                    |row| {
                        Ok(HistoryCoverageData {
                            chat_id: chat_id.clone(),
                            state: row.get(0)?,
                            revision: row.get::<_, i64>(1)?.max(0) as u64,
                            local_message_count: data.local_message_count,
                            oldest_message_timestamp: data.oldest_message_timestamp,
                            on_demand_added: row.get::<_, i64>(2)?.max(0) as u64,
                            last_requested_count: row.get::<_, i64>(3)?.max(0) as u32,
                            last_received_count: row.get::<_, i64>(4)?.max(0) as u32,
                            last_added_count: row.get::<_, i64>(5)?.max(0) as u32,
                            last_requested_at: row.get(6)?,
                            retry_after: row.get(7)?,
                            detail: row.get(8)?,
                        })
                    },
                )
                .optional()?;
            if let Some(stored) = stored {
                data.state = stored.state;
                data.revision = stored.revision;
                data.on_demand_added = stored.on_demand_added;
                data.last_requested_count = stored.last_requested_count;
                data.last_received_count = stored.last_received_count;
                data.last_added_count = stored.last_added_count;
                data.last_requested_at = stored.last_requested_at;
                data.retry_after = stored.retry_after;
                data.detail = stored.detail;
            } else {
                data.state = "unknown".into();
                data.detail = "Older WhatsApp history has not been checked".into();
            }
            if data.local_message_count == 0 {
                data.state = "no_anchor".into();
                data.detail =
                    "No local message is available to anchor an older-history request".into();
            } else if data.state == "exhausted" && data.last_received_count > 0 {
                data.state = "more_available".into();
                data.detail = "More older messages can be requested".into();
            }
            Ok(data)
        })
    }

    /// Saves one coverage row, bumping its revision like the Go
    /// `SaveHistoryCoverage` did, and answers the stored shape back.
    pub fn save_history_coverage(
        &self,
        mut data: HistoryCoverageData,
    ) -> rusqlite::Result<HistoryCoverageData> {
        let chat_id = self.resolve_chat_id(&data.chat_id)?;
        data.chat_id = chat_id.clone();
        data.revision += 1;
        self.write(|conn| {
            conn.execute(
                "INSERT INTO history_coverage(chat_jid,state,revision,on_demand_added,
                        last_requested_count,last_received_count,last_added_count,
                        last_requested_at,retry_after,detail)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
                 ON CONFLICT(chat_jid) DO UPDATE SET
                   state=excluded.state,revision=excluded.revision,
                   on_demand_added=excluded.on_demand_added,
                   last_requested_count=excluded.last_requested_count,
                   last_received_count=excluded.last_received_count,
                   last_added_count=excluded.last_added_count,
                   last_requested_at=excluded.last_requested_at,
                   retry_after=excluded.retry_after,detail=excluded.detail",
                params![
                    data.chat_id,
                    data.state,
                    data.revision as i64,
                    data.on_demand_added as i64,
                    data.last_requested_count as i64,
                    data.last_received_count as i64,
                    data.last_added_count as i64,
                    data.last_requested_at,
                    data.retry_after,
                    data.detail,
                ],
            )?;
            Ok(())
        })?;
        self.history_coverage(&chat_id)
    }

    /// The five history counters, the Go `HistoryOverview` query verbatim.
    pub fn history_overview(&self) -> rusqlite::Result<HistoryOverviewData> {
        self.read(|conn| {
            conn.query_row(
                "SELECT
                   (SELECT count(*) FROM messages WHERE kind<>'reaction'),
                   (SELECT count(DISTINCT chat_jid) FROM messages WHERE kind<>'reaction'),
                   (SELECT count(*) FROM history_coverage WHERE state='exhausted'),
                   (SELECT count(*) FROM chats WHERE jid NOT IN (SELECT chat_jid FROM history_coverage)),
                   (SELECT count(*) FROM chats WHERE jid NOT IN (SELECT DISTINCT chat_jid FROM messages WHERE kind<>'reaction'))",
                [],
                |row| {
                    Ok(HistoryOverviewData {
                        local_message_count: row.get::<_, i64>(0)?.max(0) as u64,
                        chats_with_messages: row.get::<_, i64>(1)?.max(0) as u64,
                        chats_checked: row.get::<_, i64>(2)?.max(0) as u64,
                        chats_unknown: row.get::<_, i64>(3)?.max(0) as u64,
                        chats_without_anchor: row.get::<_, i64>(4)?.max(0) as u64,
                    })
                },
            )
        })
    }

    /// The pending placeholder resends of one chat, oldest first, the rows
    /// the Go `ReserveLegacyReactionReplays` picked for one repair call.
    pub fn pending_legacy_replays(
        &self,
        chat_jid: &str,
        limit: u32,
    ) -> rusqlite::Result<Vec<LegacyReplayRow>> {
        let chat_id = self.resolve_chat_id(chat_jid)?;
        self.read(|conn| {
            let mut statement = conn.prepare(
                "SELECT chat_jid,transport_jid,event_message_id,sender_jid,timestamp,
                        from_me,status,request_id,requested_at,attempts
                 FROM legacy_reaction_replays
                 WHERE chat_jid=?1 AND completed_at=0
                 ORDER BY timestamp LIMIT ?2",
            )?;
            let rows = statement
                .query_map(params![chat_id, limit as i64], |row| {
                    Ok(LegacyReplayRow {
                        chat_jid: row.get(0)?,
                        transport_jid: row.get(1)?,
                        event_message_id: row.get(2)?,
                        sender_jid: row.get(3)?,
                        timestamp: row.get(4)?,
                        from_me: row.get::<_, i64>(5)? != 0,
                        status: row.get(6)?,
                        request_id: row.get(7)?,
                        requested_at: row.get(8)?,
                        attempts: row.get::<_, i64>(9)?.max(0) as u32,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Marks one replay as requested under this repair call, bumping its
    /// attempt count like the Go reservation did.
    pub fn mark_legacy_replay_requested(
        &self,
        chat_jid: &str,
        event_message_id: &str,
        request_id: &str,
    ) -> rusqlite::Result<()> {
        let chat_id = self.resolve_chat_id(chat_jid)?;
        let now = now_ms();
        self.write(|conn| {
            conn.execute(
                "UPDATE legacy_reaction_replays
                 SET request_id=?3,requested_at=?4,attempts=attempts+1
                 WHERE chat_jid=?1 AND event_message_id=?2",
                params![chat_id, event_message_id, request_id, now],
            )?;
            Ok(())
        })
    }

    /// Marks one replay as done after its placeholder round-trip.
    pub fn complete_legacy_replay(
        &self,
        chat_jid: &str,
        event_message_id: &str,
    ) -> rusqlite::Result<()> {
        let chat_id = self.resolve_chat_id(chat_jid)?;
        self.write(|conn| {
            conn.execute(
                "UPDATE legacy_reaction_replays SET completed_at=?3
                 WHERE chat_jid=?1 AND event_message_id=?2",
                params![chat_id, event_message_id, now_ms()],
            )?;
            Ok(())
        })
    }
}

/// The time of a row: the one it carries, or the moment it arrived when the
/// envelope had none. The Go reducer stamped the zero before storing it, so a
/// zero never lands in the timeline.
fn row_timestamp(message: &MessageRow) -> i64 {
    if message.timestamp == 0 {
        now_ms()
    } else {
        message.timestamp
    }
}
