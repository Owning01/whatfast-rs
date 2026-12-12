//! Los chats, sus direcciones, los contactos que se aprenden y el estado de leido.

use super::*;

impl Store {
    /// Inserts the conversation when missing. The Go contract: a chat row
    /// never loses its display state to an upsert of only the identity.
    ///
    /// Unlike `EnsureConversation`, the preferred address of an existing chat
    /// is left alone: this port keys the chat by its address, so switching it
    /// to the hidden-identity alias would unhook the contacts join. The
    /// reconciliation pass owns the fold.
    pub fn ensure_chat(&self, jid: &str, preferred_jid: &str) -> rusqlite::Result<()> {
        self.write(|conn| ensure_chat_in(conn, jid, preferred_jid))
    }

    /// One chat row with its derived `last_message_from_me` and the address
    /// alias, or `None` when the jid is unknown.
    ///
    /// The lookup is exact on purpose: this port's chat id *is* its address,
    /// the reconciliation deletes the retired row, and callers that hold an
    /// alias normalize it with `resolve_chat_id` first. (The Go `Chat`
    /// resolved inside the read because its ids were opaque.)
    pub fn chat(&self, jid: &str) -> rusqlite::Result<Option<ChatRow>> {
        self.read(|conn| {
            conn.query_row(
                &format!("{CHAT_SELECT} WHERE c.jid=?1"),
                params![jid],
                chat_from_row,
            )
            .optional()
        })
    }

    /// One page of chats, newest first, with the total and the exclusive
    /// cursor of the next page ("at:jid" of the last row, empty when done).
    ///
    /// Status updates and channel subscriptions never surface as chat rows:
    /// they have their own surfaces in the client, exactly like the Go
    /// `Chats` query.
    pub fn chats_page(
        &self,
        cursor_at: i64,
        cursor_jid: &str,
        limit: u32,
    ) -> rusqlite::Result<(Vec<ChatRow>, u64, String)> {
        let limit = clamp_limit(limit);
        self.read(|conn| {
            // The Go answered the page from the filtered query but the total
            // from ChatCount, which counts every stored conversation.
            let total: i64 = conn.query_row("SELECT COUNT(*) FROM chats", [], |row| row.get(0))?;
            // One extra row tells whether a next page exists; the Go asked
            // for limit+1 and only then built a cursor.
            let mut statement = conn.prepare(&format!(
                "{CHAT_SELECT} WHERE c.preferred_jid NOT IN ('status@broadcast')
                    AND c.preferred_jid NOT LIKE '%@newsletter'
                    AND ((?1 = 0 AND ?2 = '')
                      OR (c.last_message_at < ?1)
                      OR (c.last_message_at = ?1 AND c.jid < ?2))
                 ORDER BY c.last_message_at DESC, c.jid DESC LIMIT ?3"
            ))?;
            let mut rows = statement
                .query_map(params![cursor_at, cursor_jid, limit + 1], chat_from_row)?
                .collect::<Result<Vec<_>, _>>()?;
            let has_more = rows.len() as u32 > limit;
            if has_more {
                rows.truncate(limit as usize);
            }
            let next_cursor = if has_more {
                rows.last()
                    .map(|chat| format!("{}:{}", chat.last_message_at, chat.jid))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            Ok((rows, total as u64, next_cursor))
        })
    }

    /// Sets the chat display flags the desktop owns (mute/archive/pin/block
    /// live in this profile: the linked-device transport does not expose
    /// app-state for them). A flag set before the first message creates the
    /// conversation, like the Go `SetChatPinned`/`SetChatBlocked`.
    pub fn set_chat_flag(&self, jid: &str, column: ChatFlag, value: bool) -> rusqlite::Result<()> {
        let jid = self.resolve_chat_id(jid)?;
        self.write(|conn| {
            conn.execute(
                "INSERT INTO chats(jid,preferred_jid) VALUES(?1,?1)
                 ON CONFLICT(jid) DO NOTHING",
                params![jid],
            )?;
            conn.execute(
                "INSERT INTO chat_addresses(jid,chat_jid,last_seen_at) VALUES(?1,?1,?2)
                 ON CONFLICT(jid) DO NOTHING",
                params![jid, now_ms()],
            )?;
            conn.execute(
                &format!("UPDATE chats SET {}=?1 WHERE jid=?2", column.as_str()),
                params![value as i64, jid],
            )?;
            Ok(())
        })
    }

    /// Records a mute-until instant (zero unmutes), creating the conversation
    /// when the mute arrives before its first message.
    pub fn set_chat_mute(&self, jid: &str, mute_until: i64) -> rusqlite::Result<()> {
        let jid = self.resolve_chat_id(jid)?;
        self.write(|conn| {
            conn.execute(
                "INSERT INTO chats(jid,preferred_jid) VALUES(?1,?1)
                 ON CONFLICT(jid) DO NOTHING",
                params![jid],
            )?;
            conn.execute(
                "INSERT INTO chat_addresses(jid,chat_jid,last_seen_at) VALUES(?1,?1,?2)
                 ON CONFLICT(jid) DO NOTHING",
                params![jid, now_ms()],
            )?;
            conn.execute(
                "UPDATE chats SET muted_until=?1 WHERE jid=?2",
                params![mute_until, jid],
            )?;
            Ok(())
        })
    }

    /// Names a conversation (the group-subject backfill). An empty name never
    /// erases a known one, and the conversation is created when the subject
    /// arrives first, like the Go `UpsertChatName`.
    pub fn set_chat_name(&self, jid: &str, name: &str) -> rusqlite::Result<()> {
        let jid = self.resolve_chat_id(jid)?;
        if name.is_empty() {
            return Ok(());
        }
        self.write(|conn| {
            conn.execute(
                "INSERT INTO chats(jid,preferred_jid) VALUES(?1,?1)
                 ON CONFLICT(jid) DO NOTHING",
                params![jid],
            )?;
            conn.execute(
                "INSERT INTO chat_addresses(jid,chat_jid,last_seen_at) VALUES(?1,?1,?2)
                 ON CONFLICT(jid) DO NOTHING",
                params![jid, now_ms()],
            )?;
            conn.execute("UPDATE chats SET name=?1 WHERE jid=?2", params![name, jid])?;
            Ok(())
        })
    }

    /// The canonical chat of one jid, in the Go `resolveChatTx` order: a chat
    /// row with that id, then a registered address, then a redirect, then the
    /// value itself.
    pub fn resolve_chat_id(&self, jid: &str) -> rusqlite::Result<String> {
        self.read(|conn| Self::resolve_chat_id_in(conn, jid))
    }

    /// El cuerpo de `resolve_chat_id`, sobre una conexión que el llamador ya
    /// tiene abierta.
    pub(super) fn resolve_chat_id_in(conn: &Connection, jid: &str) -> rusqlite::Result<String> {
        if let Some(id) = conn
            .query_row("SELECT jid FROM chats WHERE jid=?1", [jid], |row| {
                row.get::<_, String>(0)
            })
            .optional()?
        {
            return Ok(id);
        }
        if let Some(id) = conn
            .query_row(
                "SELECT chat_jid FROM chat_addresses WHERE jid=?1",
                [jid],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        {
            return Ok(id);
        }
        conn.query_row(
            "SELECT new_chat_jid FROM chat_redirects WHERE old_chat_jid=?1",
            [jid],
            |row| row.get(0),
        )
        .optional()
        .map(|redirected| redirected.unwrap_or_else(|| jid.to_owned()))
    }

    /// Registers one address form under its chat, keeping the previous
    /// mapping when the two disagree.
    ///
    /// Returns the pair of the old and the new canonical chat when the
    /// registration moved an existing conversation: the caller merges them.
    pub fn adopt_address(
        &self,
        address: &str,
        chat_jid: &str,
    ) -> rusqlite::Result<Option<(String, String)>> {
        self.write(|conn| {
            let previous: Option<String> = conn
                .query_row(
                    "SELECT chat_jid FROM chat_addresses WHERE jid=?1",
                    [address],
                    |row| row.get(0),
                )
                .optional()?;
            conn.execute(
                "INSERT INTO chat_addresses(jid,chat_jid,last_seen_at) VALUES(?1,?2,?3)
                 ON CONFLICT(jid) DO UPDATE SET chat_jid=excluded.chat_jid,last_seen_at=excluded.last_seen_at",
                params![address, chat_jid, now_ms()],
            )?;
            Ok(match previous {
                Some(old) if old != chat_jid => Some((old, chat_jid.to_owned())),
                _ => None,
            })
        })
    }

    /// Folds the loser chat into the winner: messages, reactions, polls,
    /// votes, pins, sends and display flags move over, both addresses point
    /// at the winner, and the loser's jid redirects to it forever.
    ///
    /// The caller creates the winner chat first (`ensure_chat`), so there is
    /// always a row to fold into.
    ///
    /// port: the trimmed version of `MergeChats` of the Go store — the
    /// journal, legacy-reaction and history-coverage tables it also carried
    /// are not ported. Colliding rows are merged column by column instead of
    /// dropped, so a download path, a newer edit or a newer vote survives the
    /// fold.
    pub fn merge_chats(&self, winner: &str, loser: &str) -> rusqlite::Result<()> {
        if winner == loser {
            return Ok(());
        }
        self.write(|conn| {
            conn.execute(
                "INSERT INTO messages(
                   id,chat_jid,transport_jid,sender_jid,text,timestamp,from_me,status,kind,
                   reply_to_id,reply_to_chat_id,edited_at,revoked,forwarding_score,unread,
                   image_mime,image_caption,image_thumbnail,image_local_path,image_direct_path,
                   image_media_key,image_file_sha256,image_file_enc_sha256,image_width,image_height,
                   image_size,image_animated,media_mime,media_file_name,media_local_path,
                   media_direct_path,media_media_key,media_file_sha256,media_file_enc_sha256,
                   media_width,media_height,media_size,media_duration,media_voice,media_animated,
                   media_caption,contacts_json,location_lat,location_lng,location_name,
                   location_address,location_url,location_live,link_preview_url,link_preview_title,
                   link_preview_description,link_preview_thumbnail,link_preview_width,
                   link_preview_height,payload)
                 SELECT id,?1,transport_jid,sender_jid,text,timestamp,from_me,status,kind,
                   reply_to_id,reply_to_chat_id,edited_at,revoked,forwarding_score,unread,
                   image_mime,image_caption,image_thumbnail,image_local_path,image_direct_path,
                   image_media_key,image_file_sha256,image_file_enc_sha256,image_width,image_height,
                   image_size,image_animated,media_mime,media_file_name,media_local_path,
                   media_direct_path,media_media_key,media_file_sha256,media_file_enc_sha256,
                   media_width,media_height,media_size,media_duration,media_voice,media_animated,
                   media_caption,contacts_json,location_lat,location_lng,location_name,
                   location_address,location_url,location_live,link_preview_url,link_preview_title,
                   link_preview_description,link_preview_thumbnail,link_preview_width,
                   link_preview_height,payload
                 FROM messages WHERE chat_jid=?2
                 ON CONFLICT(chat_jid,id) DO UPDATE SET
                   transport_jid=CASE WHEN excluded.transport_jid LIKE '%@lid' OR messages.transport_jid=''
                                      THEN excluded.transport_jid ELSE messages.transport_jid END,
                   sender_jid=excluded.sender_jid,
                   timestamp=max(messages.timestamp,excluded.timestamp),
                   from_me=excluded.from_me,
                   status=CASE WHEN excluded.status=5 AND messages.status<=1 THEN 5
                               WHEN excluded.status=5 THEN messages.status
                               WHEN messages.status=5 THEN excluded.status
                               ELSE max(messages.status,excluded.status) END,
                   kind=excluded.kind,
                   reply_to_id=excluded.reply_to_id,
                   reply_to_chat_id=excluded.reply_to_chat_id,
                   text=CASE WHEN excluded.edited_at>=messages.edited_at THEN excluded.text ELSE messages.text END,
                   edited_at=max(messages.edited_at,excluded.edited_at),
                   revoked=(messages.revoked OR excluded.revoked),
                   forwarding_score=max(messages.forwarding_score,excluded.forwarding_score),
                   unread=(messages.unread OR excluded.unread),
                   image_mime=CASE WHEN excluded.image_mime<>'' THEN excluded.image_mime ELSE messages.image_mime END,
                   image_caption=CASE WHEN excluded.image_caption<>'' THEN excluded.image_caption ELSE messages.image_caption END,
                   image_thumbnail=CASE WHEN length(excluded.image_thumbnail)>0 THEN excluded.image_thumbnail ELSE messages.image_thumbnail END,
                   image_local_path=CASE WHEN excluded.image_local_path<>'' THEN excluded.image_local_path ELSE messages.image_local_path END,
                   image_direct_path=CASE WHEN excluded.image_direct_path<>'' THEN excluded.image_direct_path ELSE messages.image_direct_path END,
                   image_media_key=CASE WHEN length(excluded.image_media_key)>0 THEN excluded.image_media_key ELSE messages.image_media_key END,
                   image_file_sha256=CASE WHEN length(excluded.image_file_sha256)>0 THEN excluded.image_file_sha256 ELSE messages.image_file_sha256 END,
                   image_file_enc_sha256=CASE WHEN length(excluded.image_file_enc_sha256)>0 THEN excluded.image_file_enc_sha256 ELSE messages.image_file_enc_sha256 END,
                   image_width=max(messages.image_width,excluded.image_width),
                   image_height=max(messages.image_height,excluded.image_height),
                   image_size=max(messages.image_size,excluded.image_size),
                   image_animated=(messages.image_animated OR excluded.image_animated),
                   media_mime=CASE WHEN excluded.media_mime<>'' THEN excluded.media_mime ELSE messages.media_mime END,
                   media_file_name=CASE WHEN excluded.media_file_name<>'' THEN excluded.media_file_name ELSE messages.media_file_name END,
                   media_local_path=CASE WHEN excluded.media_local_path<>'' THEN excluded.media_local_path ELSE messages.media_local_path END,
                   media_direct_path=CASE WHEN excluded.media_direct_path<>'' THEN excluded.media_direct_path ELSE messages.media_direct_path END,
                   media_media_key=CASE WHEN length(excluded.media_media_key)>0 THEN excluded.media_media_key ELSE messages.media_media_key END,
                   media_file_sha256=CASE WHEN length(excluded.media_file_sha256)>0 THEN excluded.media_file_sha256 ELSE messages.media_file_sha256 END,
                   media_file_enc_sha256=CASE WHEN length(excluded.media_file_enc_sha256)>0 THEN excluded.media_file_enc_sha256 ELSE messages.media_file_enc_sha256 END,
                   media_width=max(messages.media_width,excluded.media_width),
                   media_height=max(messages.media_height,excluded.media_height),
                   media_size=max(messages.media_size,excluded.media_size),
                   media_duration=max(messages.media_duration,excluded.media_duration),
                   media_voice=(messages.media_voice OR excluded.media_voice),
                   media_animated=(messages.media_animated OR excluded.media_animated),
                   media_caption=CASE WHEN excluded.media_caption<>'' THEN excluded.media_caption ELSE messages.media_caption END,
                   contacts_json=CASE WHEN excluded.contacts_json<>'' THEN excluded.contacts_json ELSE messages.contacts_json END,
                   location_lat=CASE WHEN excluded.kind='location' THEN excluded.location_lat ELSE messages.location_lat END,
                   location_lng=CASE WHEN excluded.kind='location' THEN excluded.location_lng ELSE messages.location_lng END,
                   location_name=CASE WHEN excluded.location_name<>'' THEN excluded.location_name ELSE messages.location_name END,
                   location_address=CASE WHEN excluded.location_address<>'' THEN excluded.location_address ELSE messages.location_address END,
                   location_url=CASE WHEN excluded.location_url<>'' THEN excluded.location_url ELSE messages.location_url END,
                   location_live=(messages.location_live OR excluded.location_live),
                   link_preview_url=CASE WHEN excluded.link_preview_url<>'' THEN excluded.link_preview_url ELSE messages.link_preview_url END,
                   link_preview_title=CASE WHEN excluded.link_preview_title<>'' THEN excluded.link_preview_title ELSE messages.link_preview_title END,
                   link_preview_description=CASE WHEN excluded.link_preview_description<>'' THEN excluded.link_preview_description ELSE messages.link_preview_description END,
                   link_preview_thumbnail=CASE WHEN length(excluded.link_preview_thumbnail)>0 THEN excluded.link_preview_thumbnail ELSE messages.link_preview_thumbnail END,
                   link_preview_width=max(messages.link_preview_width,excluded.link_preview_width),
                   link_preview_height=max(messages.link_preview_height,excluded.link_preview_height),
                   payload=CASE WHEN length(excluded.payload)>0 THEN excluded.payload ELSE messages.payload END",
                params![winner, loser],
            )?;
            conn.execute(
                "INSERT INTO polls(chat_jid,message_id,question,selectable_count,total_voters,options_json,snapshot_at)
                 SELECT ?1,message_id,question,selectable_count,total_voters,options_json,snapshot_at
                 FROM polls WHERE chat_jid=?2
                 ON CONFLICT(chat_jid,message_id) DO UPDATE SET
                   question=excluded.question,selectable_count=excluded.selectable_count,
                   total_voters=excluded.total_voters,options_json=excluded.options_json,
                   snapshot_at=excluded.snapshot_at
                 WHERE excluded.snapshot_at>=polls.snapshot_at",
                params![winner, loser],
            )?;
            conn.execute(
                "INSERT INTO poll_votes(chat_jid,poll_message_id,voter_jid,selected_json,timestamp,from_me)
                 SELECT ?1,v.poll_message_id,v.voter_jid,v.selected_json,v.timestamp,v.from_me
                 FROM poll_votes v
                 WHERE v.chat_jid=?2
                   AND v.timestamp>COALESCE((SELECT p.snapshot_at FROM polls p
                                             WHERE p.chat_jid=?1 AND p.message_id=v.poll_message_id),0)
                 ON CONFLICT(chat_jid,poll_message_id,voter_jid) DO UPDATE SET
                   selected_json=excluded.selected_json,timestamp=excluded.timestamp,from_me=excluded.from_me
                 WHERE excluded.timestamp>=poll_votes.timestamp",
                params![winner, loser],
            )?;
            conn.execute(
                "INSERT INTO pinned_messages(chat_jid,message_id,pinned_at,pinned_by,pinned)
                 SELECT ?1,message_id,pinned_at,pinned_by,pinned
                 FROM pinned_messages WHERE chat_jid=?2
                 ON CONFLICT(chat_jid,message_id) DO UPDATE SET
                   pinned_at=excluded.pinned_at,pinned_by=excluded.pinned_by,pinned=excluded.pinned
                 WHERE excluded.pinned_at>=pinned_messages.pinned_at",
                params![winner, loser],
            )?;
            conn.execute("DELETE FROM messages WHERE chat_jid=?1", params![loser])?;
            conn.execute(
                "UPDATE messages SET reply_to_chat_id=?1 WHERE reply_to_chat_id=?2",
                params![winner, loser],
            )?;
            conn.execute(
                "INSERT INTO reactions(chat_jid,message_id,sender_jid,emoji,timestamp,from_me)
                 SELECT ?1,message_id,sender_jid,emoji,timestamp,from_me
                 FROM reactions WHERE chat_jid=?2
                 ON CONFLICT(chat_jid,message_id,sender_jid) DO UPDATE SET
                   emoji=excluded.emoji,timestamp=excluded.timestamp,from_me=excluded.from_me
                 WHERE excluded.timestamp>=reactions.timestamp",
                params![winner, loser],
            )?;
            conn.execute("DELETE FROM reactions WHERE chat_jid=?1", params![loser])?;
            // PN and LID aliases of this device collapse to the newest self
            // reaction after the fold, like the Go merge.
            conn.execute(
                "DELETE FROM reactions WHERE chat_jid=?1 AND from_me=1 AND EXISTS (
                   SELECT 1 FROM reactions newer
                   WHERE newer.chat_jid=reactions.chat_jid AND newer.message_id=reactions.message_id
                     AND newer.from_me=1
                     AND (newer.timestamp>reactions.timestamp
                       OR (newer.timestamp=reactions.timestamp AND newer.rowid>reactions.rowid))
                 )",
                params![winner],
            )?;
            for table in ["outgoing_requests", "outgoing_reactions"] {
                conn.execute(
                    &format!("UPDATE {table} SET chat_jid=?1 WHERE chat_jid=?2"),
                    params![winner, loser],
                )?;
            }
            conn.execute(
                "UPDATE chat_addresses SET chat_jid=?1 WHERE chat_jid=?2",
                params![winner, loser],
            )?;
            conn.execute(
                "INSERT OR REPLACE INTO chat_redirects(old_chat_jid,new_chat_jid) VALUES(?1,?2)",
                params![loser, winner],
            )?;
            conn.execute(
                "UPDATE chat_redirects SET new_chat_jid=?1 WHERE new_chat_jid=?2",
                params![winner, loser],
            )?;
            // Display flags: the loser's title only fills an unnamed winner,
            // mute and block take the maximum, and the archive state follows
            // the newer conversation (the Go merge rule).
            conn.execute(
                "UPDATE chats SET
                   name=CASE WHEN name='' THEN (SELECT name FROM chats WHERE jid=?2) ELSE name END,
                   muted_until=max(muted_until,(SELECT muted_until FROM chats WHERE jid=?2)),
                   archived=CASE WHEN (SELECT last_message_at FROM chats WHERE jid=?2)>last_message_at
                                 THEN (SELECT archived FROM chats WHERE jid=?2) ELSE archived END,
                   blocked=max(blocked,(SELECT blocked FROM chats WHERE jid=?2))
                 WHERE jid=?1",
                params![winner, loser],
            )?;
            conn.execute("DELETE FROM chats WHERE jid=?1", params![loser])?;
            Ok(())
        })?;
        self.refresh_chat_pointer(winner)
    }

    /// Recomputes the derived state of one chat from its rows, the way the Go
    /// `RepairDerivedState` did: the pointer, its preview, the unread counter
    /// and the last sender. Reaction pseudo-messages never count.
    pub fn refresh_chat_pointer(&self, jid: &str) -> rusqlite::Result<()> {
        self.write(|conn| Self::refresh_chat_pointer_in(conn, jid))
    }

    /// The pointer of one chat, on a connection the caller already holds.
    ///
    /// A revoked row is never the preview: the four subqueries skip it and
    /// the chat falls back to the last message that can be seen.
    fn refresh_chat_pointer_in(conn: &Connection, jid: &str) -> rusqlite::Result<()> {
        conn.execute(
            "UPDATE chats SET
               last_message_id=COALESCE((SELECT id FROM messages WHERE chat_jid=?1 AND kind<>'reaction' AND revoked=0 ORDER BY timestamp DESC,id DESC LIMIT 1),''),
               last_message_text=COALESCE((SELECT CASE
                    WHEN text<>'' THEN text
                    WHEN image_caption<>'' THEN image_caption
                    WHEN media_caption<>'' THEN media_caption
                    ELSE '' END
                  FROM messages WHERE chat_jid=?1 AND kind<>'reaction' AND revoked=0 ORDER BY timestamp DESC,id DESC LIMIT 1),''),
               last_message_at=COALESCE((SELECT timestamp FROM messages WHERE chat_jid=?1 AND kind<>'reaction' AND revoked=0 ORDER BY timestamp DESC,id DESC LIMIT 1),0),
               unread_count=(SELECT count(*) FROM messages WHERE chat_jid=?1 AND kind<>'reaction' AND revoked=0 AND unread=1)
             WHERE jid=?1",
            params![jid],
        )?;
        Ok(())
    }

    /// Recomputes the pointer of every chat that has messages but no preview.
    ///
    /// A LID to phone-number merge copies the rows into the winner without
    /// going through the writer that maintains `last_message_*`; those chats
    /// ended at the bottom of the sidebar with an empty preview. The pass is
    /// cheap and runs at start, so a profile written by an older build heals
    /// without the user pressing the repair button.
    pub fn repair_empty_chat_pointers(&self) -> rusqlite::Result<usize> {
        self.write(|conn| {
            let jids = {
                let mut statement = conn.prepare(
                    "SELECT jid FROM chats
                     WHERE (last_message_at=0 OR last_message_id='')
                       AND EXISTS (SELECT 1 FROM messages WHERE chat_jid=chats.jid)",
                )?;
                let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            for jid in &jids {
                Self::refresh_chat_pointer_in(conn, jid)?;
            }
            Ok(jids.len())
        })
    }

    /// Every chat jid that carries one of the given addresses, so a
    /// reconciliation pass can find the twins the ingest created.
    pub fn chats_of_addresses(&self, addresses: &[String]) -> rusqlite::Result<Vec<String>> {
        if addresses.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = addresses.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        self.read(|conn| {
            let mut statement = conn.prepare(&format!(
                "SELECT DISTINCT chat_jid FROM chat_addresses WHERE jid IN ({placeholders})"
            ))?;
            let rows = statement
                .query_map(rusqlite::params_from_iter(addresses.iter()), |row| {
                    row.get::<_, String>(0)
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Every chat row that lives under a hidden-identity jid: the inputs of
    /// the reconciliation pass.
    pub fn lid_chats(&self) -> rusqlite::Result<Vec<String>> {
        self.read(|conn| {
            let mut statement = conn.prepare("SELECT jid FROM chats WHERE jid LIKE '%@lid'")?;
            let rows = statement
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// The jids of group chats whose name is still empty, oldest activity
    /// first, capped: the backfill walks them slowly.
    pub fn unnamed_groups(&self, limit: u32) -> rusqlite::Result<Vec<String>> {
        self.read(|conn| {
            let mut statement = conn.prepare(
                "SELECT jid FROM chats
                 WHERE preferred_jid LIKE '%@g.us' AND name=''
                 ORDER BY last_message_at DESC LIMIT ?1",
            )?;
            let rows = statement
                .query_map(params![limit], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Learns one contact's names, never erasing what it already knows.
    /// Answers whether any name actually changed.
    pub fn learn_contact(
        &self,
        jid: &str,
        contact_name: &str,
        push_name: &str,
        business_name: &str,
    ) -> rusqlite::Result<bool> {
        self.write(|conn| Self::learn_contact_in(conn, jid, contact_name, push_name, business_name))
    }

    /// Learns the names of one chunk of the history in a single transaction.
    ///
    /// The sync carries the push names of hundreds of conversations at once;
    /// committing each one turned the import into one transaction per contact.
    pub fn learn_contacts(&self, contacts: &[(String, String)]) -> rusqlite::Result<()> {
        self.write(|conn| {
            for (jid, push_name) in contacts {
                Self::learn_contact_in(conn, jid, "", push_name, "")?;
            }
            Ok(())
        })
    }

    /// El cuerpo de `learn_contact`, sobre una conexión que el llamador ya
    /// tiene abierta.
    fn learn_contact_in(
        conn: &Connection,
        jid: &str,
        contact_name: &str,
        push_name: &str,
        business_name: &str,
    ) -> rusqlite::Result<bool> {
        let before: Option<(String, String, String)> = conn
            .query_row(
                "SELECT contact_name,push_name,business_name FROM contacts WHERE jid=?1",
                [jid],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        conn.execute(
            "INSERT INTO contacts(jid,contact_name,push_name,business_name,phone_number,updated_at)
             VALUES(?1,?2,?3,?4,'',?5)
             ON CONFLICT(jid) DO UPDATE SET
               contact_name=CASE WHEN excluded.contact_name<>'' THEN excluded.contact_name ELSE contacts.contact_name END,
               push_name=CASE WHEN excluded.push_name<>'' THEN excluded.push_name ELSE contacts.push_name END,
               business_name=CASE WHEN excluded.business_name<>'' THEN excluded.business_name ELSE contacts.business_name END,
               updated_at=excluded.updated_at",
            rusqlite::params![jid, contact_name, push_name, business_name, now_ms()],
        )?;
        let after: Option<(String, String, String)> = conn
            .query_row(
                "SELECT contact_name,push_name,business_name FROM contacts WHERE jid=?1",
                [jid],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        Ok(before != after)
    }

    /// One contact's presentation row, or none.
    pub fn contact(&self, jid: &str) -> rusqlite::Result<Option<(String, String, String, String)>> {
        self.read(|conn| {
            conn.query_row(
                "SELECT contact_name,push_name,business_name,phone_number
                 FROM contacts WHERE jid=?1",
                params![jid],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()
        })
    }

    /// The unread rows a read receipt still owes through one message, plus
    /// which refusal the Go `UnreadThrough` answered: the message is missing,
    /// it is outgoing, or the rows themselves.
    pub fn unread_through(
        &self,
        chat_jid: &str,
        message_id: &str,
    ) -> rusqlite::Result<UnreadThrough> {
        let chat_jid = self.resolve_chat_id(chat_jid)?;
        self.read(|conn| {
            let anchor = conn
                .query_row(
                    "SELECT timestamp,from_me FROM messages WHERE chat_jid=?1 AND id=?2",
                    params![chat_jid, message_id],
                    |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)? != 0)),
                )
                .optional()?;
            let Some((timestamp, from_me)) = anchor else {
                return Ok(UnreadThrough::Missing);
            };
            if from_me {
                return Ok(UnreadThrough::Outgoing);
            }
            let mut statement = conn.prepare(
                "SELECT id,transport_jid,sender_jid,timestamp FROM messages
                 WHERE chat_jid=?1 AND unread=1 AND from_me=0
                   AND (timestamp<?2 OR (timestamp=?2 AND id<=?3))
                 ORDER BY timestamp,id",
            )?;
            let rows = statement
                .query_map(params![chat_jid, timestamp, message_id], |row| {
                    Ok(UnreadRow {
                        id: row.get(0)?,
                        transport_jid: row.get(1)?,
                        sender_jid: row.get(2)?,
                        timestamp: row.get(3)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(UnreadThrough::Rows(rows))
        })
    }

    /// The stored row of one incoming message, whether or not it is still
    /// flagged unread. The read receipt of a message that another device
    /// already marked read still needs its anchor: without that receipt the
    /// phone keeps showing the message as unread.
    pub fn read_anchor(
        &self,
        chat_jid: &str,
        message_id: &str,
    ) -> rusqlite::Result<Option<UnreadRow>> {
        let chat_jid = self.resolve_chat_id(chat_jid)?;
        self.read(|conn| {
            conn.query_row(
                "SELECT id,transport_jid,sender_jid,timestamp FROM messages
                 WHERE chat_jid=?1 AND id=?2 AND from_me=0",
                params![chat_jid, message_id],
                |row| {
                    Ok(UnreadRow {
                        id: row.get(0)?,
                        transport_jid: row.get(1)?,
                        sender_jid: row.get(2)?,
                        timestamp: row.get(3)?,
                    })
                },
            )
            .optional()
        })
    }

    /// The newest incoming row of one conversation, whether or not it is
    /// still flagged unread. It is the anchor of the read receipt when the
    /// window opens a chat that its own database already marked read: the
    /// flag only records what this window saw, and the phone keeps its badge
    /// until a receipt reaches it.
    pub fn newest_incoming(&self, chat_jid: &str) -> rusqlite::Result<Option<UnreadRow>> {
        let chat_jid = self.resolve_chat_id(chat_jid)?;
        self.read(|conn| {
            conn.query_row(
                "SELECT id,transport_jid,sender_jid,timestamp FROM messages
                 WHERE chat_jid=?1 AND from_me=0 AND kind<>'reaction'
                 ORDER BY timestamp DESC, id DESC LIMIT 1",
                params![chat_jid],
                |row| {
                    Ok(UnreadRow {
                        id: row.get(0)?,
                        transport_jid: row.get(1)?,
                        sender_jid: row.get(2)?,
                        timestamp: row.get(3)?,
                    })
                },
            )
            .optional()
        })
    }

    /// Returns all unread incoming rows of one conversation.
    pub fn all_unread_rows(&self, chat_jid: &str) -> rusqlite::Result<Vec<UnreadRow>> {
        let chat_jid = self.resolve_chat_id(chat_jid)?;
        self.read(|conn| {
            let mut statement = conn.prepare(
                "SELECT id,transport_jid,sender_jid,timestamp FROM messages
                 WHERE chat_jid=?1 AND unread=1 AND from_me=0
                 ORDER BY timestamp,id",
            )?;
            let rows = statement
                .query_map(params![chat_jid], |row| {
                    Ok(UnreadRow {
                        id: row.get(0)?,
                        transport_jid: row.get(1)?,
                        sender_jid: row.get(2)?,
                        timestamp: row.get(3)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Marks every message in the conversation read and resets unread_count to 0.
    pub fn mark_all_read(&self, chat_jid: &str) -> rusqlite::Result<()> {
        let chat_jid = self.resolve_chat_id(chat_jid)?;
        self.write(|conn| {
            conn.execute(
                "UPDATE messages SET unread=0 WHERE chat_jid=?1",
                params![chat_jid],
            )?;
            conn.execute(
                "UPDATE chats SET unread_count=0 WHERE jid=?1",
                params![chat_jid],
            )?;
            Ok(())
        })
    }

    /// Marks the given rows read and refreshes the cached counter from the
    /// rows themselves, the Go `MarkReadIDs`. The counter recomputes even
    /// when no row was dirty: a counter inflated without flagged rows heals
    /// the next time the chat opens instead of sticking forever.
    pub fn mark_read_ids(&self, chat_jid: &str, ids: &[String]) -> rusqlite::Result<()> {
        let chat_jid = self.resolve_chat_id(chat_jid)?;
        self.write(|conn| {
            for id in ids {
                conn.execute(
                    "UPDATE messages SET unread=0 WHERE chat_jid=?1 AND id=?2",
                    params![chat_jid, id],
                )?;
            }
            conn.execute(
                "UPDATE chats SET unread_count=(SELECT COUNT(*) FROM messages
                   WHERE chat_jid=?1 AND kind<>'reaction' AND unread=1) WHERE jid=?1",
                params![chat_jid],
            )?;
            Ok(())
        })
    }

    /// The subscribed newsletters, newest subscription first, like the Go
    /// `Newsletters`.
    pub fn list_newsletters(&self) -> rusqlite::Result<Vec<whatfast_protocol::Newsletter>> {
        self.read(|conn| {
            let mut statement = conn.prepare(
                "SELECT jid,name,subscribed_at,muted FROM newsletters ORDER BY subscribed_at DESC",
            )?;
            let rows = statement
                .query_map([], |row| {
                    Ok(whatfast_protocol::Newsletter {
                        jid: row.get(0)?,
                        name: row.get(1)?,
                        subscribed_at_ms: row.get::<_, i64>(2)?,
                        muted: row.get::<_, i64>(3)? != 0,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Records one newsletter subscription (or a rename). A re-subscribe
    /// refreshes the subscription instant, exactly like `UpsertNewsletter`.
    pub fn upsert_newsletter(&self, jid: &str, name: &str, muted: bool) -> rusqlite::Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO newsletters(jid,name,subscribed_at,muted) VALUES(?1,?2,?3,?4)
                 ON CONFLICT(jid) DO UPDATE SET name=excluded.name,subscribed_at=excluded.subscribed_at",
                rusqlite::params![jid, name, now_ms(), muted as i64],
            )?;
            Ok(())
        })
    }

    /// Removes one newsletter subscription.
    pub fn remove_newsletter(&self, jid: &str) -> rusqlite::Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM newsletters WHERE jid=?1", params![jid])?;
            Ok(())
        })
    }

    /// Queries a chat's stored media, documents, and link messages along with
    /// total counts for the Chat Info gallery.
    pub fn list_chat_media(
        &self,
        chat_jid: &str,
        category: &str,
        limit: usize,
    ) -> rusqlite::Result<(Vec<MessageRow>, u32, u32, u32)> {
        let limit = limit.clamp(1, 200) as i64;
        self.read(|conn| {
            let media_count: u32 = conn.query_row(
                "SELECT COUNT(*) FROM messages
                 WHERE chat_jid=?1 AND revoked=0 AND kind IN ('image','video')",
                params![chat_jid],
                |r| r.get(0),
            )?;
            let doc_count: u32 = conn.query_row(
                "SELECT COUNT(*) FROM messages
                 WHERE chat_jid=?1 AND revoked=0 AND (kind='document' OR (kind='attachment' AND media_kind NOT IN ('audio','video','image')))",
                params![chat_jid],
                |r| r.get(0),
            )?;
            let link_count: u32 = conn.query_row(
                "SELECT COUNT(*) FROM messages
                 WHERE chat_jid=?1 AND revoked=0 AND kind<>'reaction'
                   AND (text LIKE '%http://%' OR text LIKE '%https://%' OR image_caption LIKE '%http://%' OR image_caption LIKE '%https://%')",
                params![chat_jid],
                |r| r.get(0),
            )?;
            let filter_sql = match category {
                "docs" => "AND (kind='document' OR (kind='attachment' AND media_kind NOT IN ('audio','video','image')))",
                "links" => "AND (text LIKE '%http://%' OR text LIKE '%https://%' OR image_caption LIKE '%http://%' OR image_caption LIKE '%https://%')",
                _ => "AND kind IN ('image','video')",
            };
            let sql = format!(
                "SELECT * FROM messages
                 WHERE chat_jid=?1 AND revoked=0 AND kind<>'reaction' {filter_sql}
                 ORDER BY timestamp DESC, id DESC
                 LIMIT ?2"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt
                .query_map(params![chat_jid, limit], message_from_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((rows, media_count, doc_count, link_count))
        })
    }

    /// Vacía todos los mensajes de una conversación y reinicia su vista previa
    /// sin quitar el chat de la lista.
    pub fn clear_chat(&self, chat_jid: &str) -> rusqlite::Result<Option<ChatRow>> {
        self.write(|tx| {
            for sql in [
                "DELETE FROM poll_votes WHERE chat_jid=?1",
                "DELETE FROM polls WHERE chat_jid=?1",
                "DELETE FROM reactions WHERE chat_jid=?1",
                "DELETE FROM pinned_messages WHERE chat_jid=?1",
                "DELETE FROM reaction_repair_jobs WHERE chat_jid=?1",
                "DELETE FROM legacy_reaction_replays WHERE chat_jid=?1",
                "DELETE FROM messages WHERE chat_jid=?1",
            ] {
                tx.execute(sql, params![chat_jid])?;
            }
            tx.execute(
                "UPDATE chats
                 SET last_message_id='', last_message_text='', last_message_at=0, unread_count=0
                 WHERE jid=?1",
                params![chat_jid],
            )?;
            tx.query_row(
                "SELECT jid,preferred_jid,name,last_message_id,last_message_text,last_message_at,
                        unread_count,muted_until,archived,pinned,blocked
                 FROM chats WHERE jid=?1",
                params![chat_jid],
                chat_from_row,
            )
            .optional()
        })
    }

    /// Elimina por completo un chat y todos sus mensajes/registros asociados.
    pub fn delete_chat(&self, chat_jid: &str) -> rusqlite::Result<()> {
        self.write(|tx| {
            for sql in [
                "DELETE FROM poll_votes WHERE chat_jid=?1",
                "DELETE FROM polls WHERE chat_jid=?1",
                "DELETE FROM reactions WHERE chat_jid=?1",
                "DELETE FROM pinned_messages WHERE chat_jid=?1",
                "DELETE FROM reaction_repair_jobs WHERE chat_jid=?1",
                "DELETE FROM legacy_reaction_replays WHERE chat_jid=?1",
                "DELETE FROM inbound_messages WHERE chat_jid=?1",
                "DELETE FROM inbound_events WHERE chat_jid=?1",
                "DELETE FROM outgoing_requests WHERE chat_jid=?1",
                "DELETE FROM outgoing_reactions WHERE chat_jid=?1",
                "DELETE FROM outbox WHERE chat_jid=?1",
                "DELETE FROM history_coverage WHERE chat_jid=?1",
                "DELETE FROM messages WHERE chat_jid=?1",
                "DELETE FROM chat_addresses WHERE chat_jid=?1",
            ] {
                tx.execute(sql, params![chat_jid])?;
            }
            tx.execute(
                "DELETE FROM chat_redirects WHERE old_chat_jid=?1 OR new_chat_jid=?1",
                params![chat_jid],
            )?;
            tx.execute("DELETE FROM chats WHERE jid=?1", params![chat_jid])?;
            Ok(())
        })
    }
}
