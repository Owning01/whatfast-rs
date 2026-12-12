//! Las fotos de perfil y los stickers.

use super::*;

/// Whether the cached avatar answer for one jid is younger than the Go
/// cache's day. An expired answer is asked again instead of trusted forever.
pub(crate) fn avatar_answer_is_fresh(media_dir: &Path, jid: &str) -> bool {
    let prefix = format!("avatar-{}-", crate::meta::hash_hex(jid.as_bytes()));
    let Ok(entries) = std::fs::read_dir(media_dir) else {
        return false;
    };
    entries.filter_map(Result::ok).any(|entry| {
        if !entry.file_name().to_string_lossy().starts_with(&prefix) {
            return false;
        }
        entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age < AVATAR_TTL)
    })
}

impl Server {
    /// The avatar answer for one jid, revalidated when the cached answer is
    /// older than a day, the Go cache's TTL. A failure is `avatar_unavailable`
    /// and retryable, like the Go's `ChatAvatar`/`Avatar` wrapper.
    pub(crate) async fn resolve_avatar(
        &self,
        session: &Session,
        jid: &str,
        group: bool,
    ) -> Result<String, Failure> {
        // A picture already on the disk is shown even when it is old: it is
        // better than an empty box while the new one arrives.
        let cached = crate::meta::avatar_known(&self.media_dir, jid)
            .then(|| crate::meta::cached_avatar_path(&self.media_dir, jid));
        if cached.is_some() && avatar_answer_is_fresh(&self.media_dir, jid) {
            return Ok(cached.unwrap_or_default());
        }
        // The fetch runs on its own task even when it does not finish in
        // time: it warms the cache, and the retry of the desktop hits the
        // fast path above. The request loop is free for the next request.
        // One fetch per jid: a second request while it runs answers at once.
        {
            let mut running = self
                .avatar_fetches
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if !running.insert(jid.to_owned()) {
                return match cached {
                    Some(path) => Ok(path),
                    None => Err(Failure::retryable(
                        "avatar_unavailable",
                        "the profile picture is still on its way",
                    )),
                };
            }
        }
        let client = session.client.clone();
        let media_dir = self.media_dir.clone();
        let running = Arc::clone(&self.avatar_fetches);
        let key = jid.to_owned();
        tokio::spawn(async move {
            let _ = crate::meta::ensure_avatar(&client, &media_dir, &key, group).await;
            running
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .remove(&key);
        });
        // The answer does not wait: waiting here holds the loop for every
        // other request, and the desktop retries when the fetch warms the
        // cache.
        cached.ok_or_else(|| {
            Failure::retryable("avatar_unavailable", "the profile picture is on its way")
        })
    }

    /// The cached file of one favourite sticker, when it is already on disk.
    ///
    /// The favourites that another device synced have no message row in this
    /// database; the file is the only copy the account can send from.
    pub(crate) fn favorite_sticker_file(&self, id: &str) -> rusqlite::Result<Option<String>> {
        let Some(favorite) = self.store.favorite_sticker(id)? else {
            return Ok(None);
        };
        let target = self.media_dir.join(format!("fav-{}.webp", favorite.id));
        if target.metadata().is_ok_and(|metadata| metadata.len() > 0) {
            return Ok(Some(target.to_string_lossy().into_owned()));
        }
        if !favorite.local_path.is_empty()
            && std::fs::metadata(&favorite.local_path).is_ok_and(|metadata| metadata.len() > 0)
        {
            return Ok(Some(favorite.local_path));
        }
        Ok(None)
    }

    /// Sends a favourite sticker whose stored message is gone: the cached
    /// file is fetched if it is missing, then uploaded like a new sticker.
    ///
    /// The favourites that another device synced have only a descriptor and a
    /// cached file; there is no message row to replay, so forwarding them can
    /// never work.
    pub(crate) async fn send_favorite_sticker(
        &self,
        session: &Session,
        request: &whatfast_protocol::SendStickerFromLibraryRequest,
    ) -> Result<crate::db::MessageRow, Failure> {
        let path = match self.favorite_sticker_file(&request.sticker_id)? {
            Some(path) => path,
            None => crate::media::fetch_favorite_sticker(
                session,
                &self.store,
                &self.media_dir,
                &request.sticker_id,
            )
            .await
            .map_err(|(code, message, retryable)| Failure {
                code,
                message,
                retryable,
            })?,
        };
        let webp_data = std::fs::read(&path).map_err(|error| {
            Failure::fatal("not_found", format!("reading the cached sticker: {error}"))
        })?;
        crate::media::send_sticker(
            session,
            &self.store,
            &request.client_message_id,
            &request.chat_id,
            &webp_data,
            &request.reply_to_message_id,
            &request.reply_to_chat_id,
            &path,
            None,
        )
        .await
        .map_err(|(code, message, retryable)| Failure {
            code,
            message,
            retryable,
        })
    }

    /// Sends one sticker of the library as a new sticker.
    ///
    /// The file on this disk goes up again instead of replaying the stored
    /// stanza: `forward_message` prepares the message for a forward, and
    /// WhatsApp showed the sticker as forwarded. The sound of a sound sticker
    /// rides with the new upload.
    pub(crate) async fn send_library_sticker(
        &self,
        session: &Session,
        request: &whatfast_protocol::SendStickerFromLibraryRequest,
    ) -> Result<crate::db::MessageRow, Failure> {
        let mut path = self.favorite_sticker_file(&request.sticker_id)?;
        // La fila de origen se busca siempre, aunque el archivo salga del
        // cache de favoritos: es la unica que puede traer el sonido.
        let mut source = None;
        if let Some((chat_id, message_id)) =
            self.store.message_by_sticker_id(&request.sticker_id)?
            && let Some(row) = self.store.message(&chat_id, &message_id)?
        {
            if path.is_none()
                && !row.image_local_path.is_empty()
                && std::path::Path::new(&row.image_local_path).is_file()
            {
                path = Some(row.image_local_path.clone());
            }
            source = Some(row);
        }
        let Some(path) = path else {
            // La fila existe pero su archivo no: el replay del payload sigue
            // siendo la unica forma de mandarla.
            if let Some(row) = source.as_ref() {
                return crate::send::forward_message(
                    session,
                    &self.store,
                    &row.chat_jid,
                    &row.id,
                    &request.chat_id,
                )
                .await
                .map_err(|(code, message, retryable)| Failure {
                    code,
                    message,
                    retryable,
                });
            }
            return self.send_favorite_sticker(session, request).await;
        };
        let webp_data = std::fs::read(&path).map_err(|error| {
            Failure::fatal("not_found", format!("reading the cached sticker: {error}"))
        })?;
        // El sonido del sticker puede no estar en el disco: se baja antes de
        // mandarlo, o el sticker saldria mudo.
        if let Some(row) = source.as_mut()
            && row.media_mime.starts_with("audio/")
            && !std::path::Path::new(&row.media_local_path).is_file()
            && !row.media_direct_path.is_empty()
            && let Ok(sound_path) = crate::media::fetch_message_sound(
                session,
                &self.store,
                &self.media_dir,
                &row.chat_jid,
                &row.id,
            )
            .await
        {
            row.media_local_path = sound_path;
        }
        let sound = source.as_ref().and_then(|row| {
            if row.media_mime.starts_with("audio/")
                && !row.media_local_path.is_empty()
                && std::path::Path::new(&row.media_local_path).is_file()
            {
                Some(crate::media::StickerSound {
                    path: &row.media_local_path,
                    mime: &row.media_mime,
                    duration_seconds: row.media_duration.max(0) as u32,
                })
            } else {
                None
            }
        });
        crate::media::send_sticker(
            session,
            &self.store,
            &request.client_message_id,
            &request.chat_id,
            &webp_data,
            &request.reply_to_message_id,
            &request.reply_to_chat_id,
            &path,
            sound,
        )
        .await
        .map_err(|(code, message, retryable)| Failure {
            code,
            message,
            retryable,
        })
    }

    /// The sticker library, the three packs the Go `StickerLibrary` answered:
    /// the synced favourites, the account's own recent sends, and every
    /// sticker message still in local history.
    pub(crate) fn sticker_library(&self) -> rusqlite::Result<Vec<whatfast_protocol::StickerPack>> {
        let favorites = self.store.favorite_stickers(0)?;
        let favorite_ids: Vec<&str> = favorites
            .iter()
            .map(|favorite| favorite.id.as_str())
            .collect();
        let favorite_pack = favorites
            .iter()
            .map(|favorite| {
                let target = self.media_dir.join(format!("fav-{}.webp", favorite.id));
                let mut local_path =
                    if target.exists() && target.metadata().map(|m| m.len() > 0).unwrap_or(false) {
                        target.to_string_lossy().into_owned()
                    } else if !favorite.local_path.is_empty()
                        && std::path::Path::new(&favorite.local_path).exists()
                    {
                        favorite.local_path.clone()
                    } else {
                        String::new()
                    };
                let mut source_chat_id = String::new();
                let mut source_message_id = String::new();
                if local_path.is_empty()
                    && let Ok(Some((chat, msg, path))) =
                        self.store.sticker_source_and_path(&favorite.id)
                {
                    source_chat_id = chat;
                    source_message_id = msg;
                    if !path.is_empty() && std::path::Path::new(&path).exists() {
                        local_path = path;
                    }
                }
                whatfast_protocol::Sticker {
                    id: favorite.id.clone(),
                    local_path,
                    mime_type: favorite.mime.clone(),
                    animated: favorite.animated,
                    width: favorite.width as i32,
                    height: favorite.height as i32,
                    favorite: true,
                    last_used_ms: favorite.updated_at,
                    source_chat_id,
                    source_message_id,
                }
            })
            .collect();
        // Cada pack pide solo lo suyo: recorrer todas las filas para llenar
        // los dos costaba miles de `exists()` y congelaba el loop.
        let candidates = self
            .store
            .recent_sticker_messages(STICKER_PACK_LIMIT as u32, false)?;
        let recent = self
            .store
            .recent_sticker_messages(STICKER_PACK_LIMIT as u32, true)?;
        let mut all_pack = Vec::with_capacity(candidates.len().min(STICKER_PACK_LIMIT));
        let mut recent_pack = Vec::with_capacity(recent.len().min(STICKER_PACK_LIMIT));
        for candidate in &candidates {
            if all_pack.len() >= STICKER_PACK_LIMIT {
                break;
            }
            if all_pack
                .iter()
                .any(|sticker: &whatfast_protocol::Sticker| sticker.id == candidate.id)
            {
                continue;
            }
            let favorite = favorite_ids.contains(&candidate.id.as_str());
            all_pack.push(self.sticker_candidate(candidate, favorite));
        }
        for candidate in &recent {
            if recent_pack.len() >= STICKER_PACK_LIMIT {
                break;
            }
            if recent_pack
                .iter()
                .any(|sticker: &whatfast_protocol::Sticker| sticker.id == candidate.id)
            {
                continue;
            }
            let favorite = favorite_ids.contains(&candidate.id.as_str());
            recent_pack.push(self.sticker_candidate(candidate, favorite));
        }
        Ok(vec![
            whatfast_protocol::StickerPack {
                id: "favorites".into(),
                name: "Favourites".into(),
                stickers: favorite_pack,
            },
            whatfast_protocol::StickerPack {
                id: "recent".into(),
                name: "Recently used".into(),
                stickers: recent_pack,
            },
            whatfast_protocol::StickerPack {
                id: "all".into(),
                name: "From your chats".into(),
                stickers: all_pack,
            },
        ])
    }

    /// One history sticker as a wire entry: the cache path when the file is
    /// already there, the message that can supply it otherwise.
    pub(crate) fn sticker_candidate(
        &self,
        candidate: &crate::db::StickerCandidateRow,
        favorite: bool,
    ) -> whatfast_protocol::Sticker {
        // El camino que ya guardo la descarga se prueba primero: casi todas
        // las filas lo tienen, y el `exists()` del camino calculado solo se
        // paga cuando falta.
        let local_path = if !candidate.local_path.is_empty()
            && std::path::Path::new(&candidate.local_path).exists()
        {
            candidate.local_path.clone()
        } else {
            let cached = crate::media::cached_media_path(
                &self.media_dir,
                &candidate.chat_jid,
                &candidate.message_id,
                &candidate.mime,
                "",
            );
            if cached.exists() && cached.metadata().map(|m| m.len() > 0).unwrap_or(false) {
                cached.to_string_lossy().into_owned()
            } else {
                String::new()
            }
        };
        whatfast_protocol::Sticker {
            id: candidate.id.clone(),
            local_path,
            mime_type: candidate.mime.clone(),
            animated: candidate.animated,
            width: candidate.width as i32,
            height: candidate.height as i32,
            favorite,
            last_used_ms: candidate.timestamp,
            source_chat_id: candidate.chat_jid.clone(),
            source_message_id: candidate.message_id.clone(),
        }
    }

    /// Prefetches missing favourite and recent stickers from WhatsApp CDN in background.
    pub(crate) fn spawn_sticker_prefetch(&self) {
        let Some(session) = self.session.clone() else {
            return;
        };
        if self.sticker_prefetch.swap(true, Ordering::SeqCst) {
            return;
        }
        let store = self.store.clone();
        let media_dir = self.media_dir.clone();
        let events = self.events.clone();
        let guard = PrefetchGuard(self.sticker_prefetch.clone());

        tokio::spawn(async move {
            let _guard = guard;
            let favorites = match store.favorite_stickers(0) {
                Ok(favs) => favs,
                Err(_) => return,
            };

            let missing_favs: Vec<String> = favorites
                .into_iter()
                .filter(|fav| {
                    if fav.direct_path.is_empty() {
                        return false;
                    }
                    let target = media_dir.join(format!("fav-{}.webp", fav.id));
                    !target.exists() || target.metadata().map(|m| m.len() == 0).unwrap_or(true)
                })
                .map(|fav| fav.id)
                .collect();

            let mut count = 0;
            for id in missing_favs {
                if crate::media::fetch_favorite_sticker(&session, &store, &media_dir, &id)
                    .await
                    .is_ok()
                {
                    count += 1;
                    if count % 6 == 0 {
                        let _ = events
                            .send(whatfast_protocol::BackendEvent {
                                sequence: 0,
                                event: Some(
                                    whatfast_protocol::backend_event::Event::StickersChanged(
                                        whatfast_protocol::StickersChanged {},
                                    ),
                                ),
                            })
                            .await;
                    }
                }
            }

            if let Ok(candidates) = store.recent_sticker_messages(60, false) {
                for candidate in candidates {
                    let cached = crate::media::cached_media_path(
                        &media_dir,
                        &candidate.chat_jid,
                        &candidate.message_id,
                        &candidate.mime,
                        "",
                    );
                    if !cached.exists()
                        && crate::media::fetch_message_media(
                            &session,
                            &store,
                            &media_dir,
                            &candidate.chat_jid,
                            &candidate.message_id,
                        )
                        .await
                        .is_ok()
                    {
                        count += 1;
                        if count % 6 == 0 {
                            let _ = events
                                .send(whatfast_protocol::BackendEvent {
                                    sequence: 0,
                                    event: Some(
                                        whatfast_protocol::backend_event::Event::StickersChanged(
                                            whatfast_protocol::StickersChanged {},
                                        ),
                                    ),
                                })
                                .await;
                        }
                    }
                }
            }

            if count > 0 && count % 6 != 0 {
                let _ = events
                    .send(whatfast_protocol::BackendEvent {
                        sequence: 0,
                        event: Some(whatfast_protocol::backend_event::Event::StickersChanged(
                            whatfast_protocol::StickersChanged {},
                        )),
                    })
                    .await;
            }
        });
    }
}
