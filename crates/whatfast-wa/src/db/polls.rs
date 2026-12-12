//! Las encuestas: su foto guardada y el voto que ya se aplico.

use super::*;

impl Store {
    /// Records the poll content of a message the desktop can vote on. A
    /// re-delivered poll definition refreshes the row unless an aggregate
    /// snapshot already owns it, like the Go reducer.
    pub fn upsert_poll(
        &self,
        chat_jid: &str,
        message_id: &str,
        question: &str,
        options: &[String],
        selectable_count: u32,
    ) -> rusqlite::Result<()> {
        let chat_jid = self.resolve_chat_id(chat_jid)?;
        let mut options_json = String::from("[");
        for (index, option) in options.iter().enumerate() {
            if index > 0 {
                options_json.push(',');
            }
            options_json.push('"');
            for character in option.chars() {
                match character {
                    '"' => options_json.push_str("\\\""),
                    '\\' => options_json.push_str("\\\\"),
                    other => options_json.push(other),
                }
            }
            options_json.push('"');
        }
        options_json.push(']');
        self.write(|conn| {
            conn.execute(
                "INSERT INTO polls(chat_jid,message_id,question,selectable_count,options_json)
                 VALUES(?1,?2,?3,?4,?5)
                 ON CONFLICT(chat_jid,message_id) DO UPDATE SET
                   question=excluded.question,selectable_count=excluded.selectable_count,
                   options_json=excluded.options_json
                 WHERE polls.snapshot_at=0",
                rusqlite::params![
                    chat_jid,
                    message_id,
                    question,
                    selectable_count,
                    options_json
                ],
            )?;
            Ok(())
        })
    }

    /// The poll snapshots of one page, built the way the Go `Poll` read them:
    /// option names from `options_json` plus one tally per stored vote. Pages
    /// without polls answer an empty list.
    pub fn poll_snapshots(
        &self,
        chat_jid: &str,
        message_ids: &[String],
    ) -> rusqlite::Result<Vec<PollSnapshot>> {
        if message_ids.is_empty() {
            return Ok(Vec::new());
        }
        self.read(|conn| {
            let mut definition = conn.prepare(
                "SELECT question,selectable_count,total_voters,options_json
                 FROM polls WHERE chat_jid=?1 AND message_id=?2",
            )?;
            let mut votes = conn.prepare(
                "SELECT voter_jid,selected_json,from_me FROM poll_votes
                 WHERE chat_jid=?1 AND poll_message_id=?2",
            )?;
            let mut snapshots = Vec::new();
            for message_id in message_ids {
                let row = definition
                    .query_row(params![chat_jid, message_id], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)?,
                            row.get::<_, i64>(2)?,
                            row.get::<_, String>(3)?,
                        ))
                    })
                    .optional()?;
                let Some((question, selectable, total_voters, options_json)) = row else {
                    continue;
                };
                let mut snapshot = PollSnapshot {
                    message_id: message_id.clone(),
                    question,
                    selectable_count: selectable.max(0) as u32,
                    total_voters: total_voters.max(0) as u32,
                    options: decode_poll_option_names(&options_json)
                        .into_iter()
                        .map(|name| PollOptionRow {
                            name,
                            votes: 0,
                            selected_by_me: false,
                            voters: Vec::new(),
                        })
                        .collect(),
                };
                let stored = votes
                    .query_map(params![chat_jid, message_id], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, i64>(2)? != 0,
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                for (voter_jid, selected_json, from_me) in stored {
                    let mut selected = decode_json_strings(&selected_json);
                    if !selected.is_empty() {
                        snapshot.total_voters += 1;
                    }
                    for name in selected.drain(..) {
                        if let Some(option) = snapshot
                            .options
                            .iter_mut()
                            .find(|option| option.name == name)
                        {
                            option.votes += 1;
                            option.voters.push(PollVoterRow {
                                jid: voter_jid.clone(),
                                from_me,
                            });
                            if from_me {
                                option.selected_by_me = true;
                            }
                        }
                    }
                }
                snapshots.push(snapshot);
            }
            Ok(snapshots)
        })
    }

    /// Stores who created a poll and the secret its votes encrypt with, the
    /// two fields a later `VotePoll` needs and the definition row never had.
    pub fn set_poll_meta(
        &self,
        chat_jid: &str,
        message_id: &str,
        creator_jid: &str,
        secret: &[u8],
    ) -> rusqlite::Result<()> {
        let chat_jid = self.resolve_chat_id(chat_jid)?;
        self.write(|conn| {
            conn.execute(
                "UPDATE polls SET creator_jid=?3,message_secret=?4
                 WHERE chat_jid=?1 AND message_id=?2",
                params![chat_jid, message_id, creator_jid, secret],
            )?;
            Ok(())
        })
    }

    /// The key material of one stored poll, if the definition knows it.
    pub fn poll_meta(
        &self,
        chat_jid: &str,
        message_id: &str,
    ) -> rusqlite::Result<Option<PollMeta>> {
        let chat_id = self.resolve_chat_id(chat_jid)?;
        self.read(|conn| {
            conn.query_row(
                "SELECT creator_jid,message_secret FROM polls
                 WHERE chat_jid=?1 AND message_id=?2",
                params![chat_id, message_id],
                |row| {
                    Ok(PollMeta {
                        creator_jid: row.get(0)?,
                        message_secret: row.get(1)?,
                    })
                },
            )
            .optional()
        })
    }

    /// Records one vote on a stored poll, newest write wins per voter like
    /// the merge of the Go's `ApplyPollVote`.
    pub fn apply_poll_vote(
        &self,
        chat_jid: &str,
        poll_message_id: &str,
        voter_jid: &str,
        selected: &[String],
        timestamp: i64,
        from_me: bool,
    ) -> rusqlite::Result<()> {
        let chat_id = self.resolve_chat_id(chat_jid)?;
        let mut selected_json = String::from("[");
        for (index, option) in selected.iter().enumerate() {
            if index > 0 {
                selected_json.push(',');
            }
            selected_json.push('"');
            for character in option.chars() {
                match character {
                    '"' => selected_json.push_str("\\\""),
                    '\\' => selected_json.push_str("\\\\"),
                    other => selected_json.push(other),
                }
            }
            selected_json.push('"');
        }
        selected_json.push(']');
        self.write(|conn| {
            conn.execute(
                "INSERT INTO poll_votes(chat_jid,poll_message_id,voter_jid,selected_json,timestamp,from_me)
                 VALUES(?1,?2,?3,?4,?5,?6)
                 ON CONFLICT(chat_jid,poll_message_id,voter_jid) DO UPDATE SET
                   selected_json=excluded.selected_json,timestamp=excluded.timestamp,
                   from_me=excluded.from_me
                 WHERE excluded.timestamp>=poll_votes.timestamp",
                params![
                    chat_id,
                    poll_message_id,
                    voter_jid,
                    selected_json,
                    timestamp,
                    from_me as i64
                ],
            )?;
            Ok(())
        })
    }
}
