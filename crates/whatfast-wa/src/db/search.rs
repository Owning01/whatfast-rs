//! La busqueda de chats, contactos y mensajes.

use super::*;

impl Store {
    /// The conversations whose name matches, ranked the Go `SearchLocal` way:
    /// fuzzy score plus the conversation bonus, then recency, then jid.
    ///
    /// Every conversation is considered, direct or group, not one page of
    /// chats: a conversation with an old last message is still searchable in
    /// the oracle, and the sidebar shows the "Chats" section of the reference.
    pub fn search_chats(&self, query: &str, limit: u32) -> rusqlite::Result<Vec<ChatRow>> {
        let matcher = SearchMatcher::new(query);
        let chats = self.read(|conn| {
            let mut statement = conn.prepare(&format!(
                "{CHAT_SELECT} ORDER BY c.last_message_at DESC, c.jid DESC"
            ))?;
            let rows = statement
                .query_map([], chat_from_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })?;
        let mut ranked: Vec<(i64, ChatRow)> = chats
            .into_iter()
            .filter_map(|chat| {
                let title = chat.display_title();
                matcher.score(&title).map(|score| (score + 250, chat))
            })
            .collect();
        ranked.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then(b.1.last_message_at.cmp(&a.1.last_message_at))
                .then(a.1.jid.cmp(&b.1.jid))
        });
        ranked.truncate(limit as usize);
        Ok(ranked.into_iter().map(|(_, chat)| chat).collect())
    }

    /// The contacts of the local address book whose name matches, best score
    /// first. A contact that is both in the book and in a conversation is one
    /// row, and the one with the conversation wins.
    pub fn search_contacts(&self, query: &str, limit: u32) -> rusqlite::Result<Vec<ContactRow>> {
        let matcher = SearchMatcher::new(query);
        let contacts = self.read(|conn| {
            let mut statement = conn.prepare(
                "SELECT k.jid, COALESCE(c.jid,''), k.contact_name, k.push_name,
                        k.business_name, k.phone_number
                 FROM contacts k
                 LEFT JOIN chats c ON c.preferred_jid = k.jid",
            )?;
            let rows = statement
                .query_map([], |row| {
                    let jid: String = row.get(0)?;
                    let chat_id: String = row.get(1)?;
                    let contact_name: String = row.get(2)?;
                    let push_name: String = row.get(3)?;
                    let business_name: String = row.get(4)?;
                    let mut phone_number: String = row.get(5)?;
                    if phone_number.is_empty() && jid.ends_with("@s.whatsapp.net") {
                        phone_number = crate::wire::phone_digits(&jid);
                    }
                    let display_name = [
                        contact_name.as_str(),
                        business_name.as_str(),
                        push_name.as_str(),
                    ]
                    .into_iter()
                    .find(|name| !name.is_empty())
                    .unwrap_or("")
                    .to_owned();
                    Ok(ContactRow {
                        jid,
                        chat_id,
                        display_name,
                        secondary_name: push_name,
                        phone_number,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })?;
        let mut ranked: Vec<(i64, ContactRow)> = contacts
            .into_iter()
            .filter(|contact| !contact.display_name.is_empty())
            .filter_map(|contact| {
                let score = matcher
                    .score(&contact.display_name)
                    .or_else(|| matcher.score(&contact.phone_number))?;
                Some((score + 300, contact))
            })
            .collect();
        ranked.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then(a.1.chat_id.is_empty().cmp(&b.1.chat_id.is_empty()))
                .then(a.1.jid.cmp(&b.1.jid))
        });
        // The same person can be stored twice, once per address (`@lid` and
        // `@s.whatsapp.net`). The reference lists the contact once; the entry
        // with the conversation and the number wins, and two people with the
        // same name and different numbers are still two rows.
        let mut unique: Vec<ContactRow> = Vec::new();
        for (_, contact) in ranked {
            let repeated = unique.iter().any(|existing| {
                existing
                    .display_name
                    .eq_ignore_ascii_case(&contact.display_name)
                    && (existing.phone_number == contact.phone_number
                        || existing.phone_number.is_empty()
                        || contact.phone_number.is_empty())
            });
            if !repeated {
                unique.push(contact);
            }
        }
        unique.truncate(limit as usize);
        Ok(unique)
    }

    /// The messages whose indexed fields match, best score first.
    ///
    /// The Go filtered candidates through an FTS5 trigram index and rescored
    /// them with its fuzzy matcher; this port keeps the matcher and turns the
    /// trigrams into OR'd LIKE probes, so typos, partial words, captions,
    /// file names and locations still match without the extra virtual table.
    pub fn search_messages(
        &self,
        query: &str,
        limit: u32,
    ) -> rusqlite::Result<Vec<(ChatRow, MessageRow)>> {
        let mut has_kind: Option<&'static str> = None;
        let mut has_link = false;
        let mut from_filter: Option<String> = None;
        let mut clean_tokens: Vec<&str> = Vec::new();
        for token in query.split_whitespace() {
            let lower = token.to_ascii_lowercase();
            match lower.as_str() {
                "has:photo" | "has:image" => has_kind = Some("image"),
                "has:video" => has_kind = Some("video"),
                "has:doc" | "has:document" => has_kind = Some("document"),
                "has:audio" | "has:voice" => has_kind = Some("audio"),
                "has:link" => has_link = true,
                _ if lower.starts_with("from:") && token.len() > 5 => {
                    from_filter = Some(token[5..].to_ascii_lowercase());
                }
                _ => clean_tokens.push(token),
            }
        }
        let clean_query = clean_tokens.join(" ");
        let has_facets = has_kind.is_some() || has_link || from_filter.is_some();

        let limit = if limit == 0 || limit > 20 { 20 } else { limit };
        let matcher = SearchMatcher::new(&clean_query);
        let trigrams = search_trigrams(&matcher.query);
        if trigrams.is_empty() && !has_facets {
            return Ok(Vec::new());
        }

        let mut extra_sql = String::new();
        if let Some(kind) = has_kind {
            extra_sql.push_str(&format!(" AND m.kind='{kind}'"));
        }
        if has_link {
            extra_sql.push_str(" AND (m.text LIKE '%http://%' OR m.text LIKE '%https://%')");
        }

        let candidates = if trigrams.is_empty() {
            let sql = format!(
                "SELECT m.chat_jid, m.id, m.timestamp, m.text, m.image_caption,
                        m.media_file_name, m.contacts_json, m.location_name,
                        m.location_address
                 FROM messages m
                 WHERE m.kind<>'reaction' AND m.revoked=0 {extra_sql}
                 ORDER BY m.timestamp DESC, m.id DESC
                 LIMIT 256"
            );
            self.read(|conn| {
                let mut statement = conn.prepare(&sql)?;
                let rows = statement
                    .query_map([], |row| {
                        Ok(SearchCandidate {
                            chat_jid: row.get(0)?,
                            message_id: row.get(1)?,
                            timestamp: row.get(2)?,
                            text: row.get(3)?,
                            image_caption: row.get(4)?,
                            media_file_name: row.get(5)?,
                            contacts_json: row.get(6)?,
                            location_name: row.get(7)?,
                            location_address: row.get(8)?,
                            score: 100,
                        })
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            })?
        } else {
            let terms = trigrams
                .iter()
                .map(|trigram| format!("\"{}\"", trigram.replace('"', "\"\"")))
                .collect::<Vec<_>>()
                .join(" OR ");
            let sql = format!(
                "SELECT m.chat_jid, m.id, m.timestamp, m.text, m.image_caption,
                        m.media_file_name, m.contacts_json, m.location_name,
                        m.location_address
                 FROM messages m
                 JOIN messages_fts ON messages_fts.rowid = m.rowid
                 WHERE messages_fts MATCH ?1
                   AND m.kind<>'reaction' AND m.revoked=0 {extra_sql}
                 ORDER BY bm25(messages_fts), m.timestamp DESC, m.id DESC
                 LIMIT 512"
            );
            self.read(|conn| {
                let mut statement = conn.prepare(&sql)?;
                let rows = statement
                    .query_map([&terms], |row| {
                        Ok(SearchCandidate {
                            chat_jid: row.get(0)?,
                            message_id: row.get(1)?,
                            timestamp: row.get(2)?,
                            text: row.get(3)?,
                            image_caption: row.get(4)?,
                            media_file_name: row.get(5)?,
                            contacts_json: row.get(6)?,
                            location_name: row.get(7)?,
                            location_address: row.get(8)?,
                            score: 0,
                        })
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            })?
        };
        let mut hits: Vec<SearchCandidate> = candidates
            .into_iter()
            .filter_map(|mut candidate| {
                if !trigrams.is_empty() {
                    candidate.score = score_search_candidate(&matcher, &candidate)?;
                }
                Some(candidate)
            })
            .collect();
        hits.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then(b.timestamp.cmp(&a.timestamp))
                .then(a.chat_jid.cmp(&b.chat_jid))
                .then(a.message_id.cmp(&b.message_id))
        });
        let mut out = Vec::with_capacity(limit as usize);
        for hit in hits {
            if out.len() >= limit as usize {
                break;
            }
            let chat = self.chat(&hit.chat_jid)?;
            let message = self.message(&hit.chat_jid, &hit.message_id)?;
            if let (Some(chat), Some(message)) = (chat, message) {
                if let Some(ref from_q) = from_filter {
                    let hay = format!("{} {} {}", chat.name, message.sender_jid, chat.jid)
                        .to_ascii_lowercase();
                    if !hay.contains(from_q.as_str()) {
                        continue;
                    }
                }
                out.push((chat, message));
            }
        }
        Ok(out)
    }
}
