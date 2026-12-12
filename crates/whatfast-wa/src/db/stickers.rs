//! Los stickers: los favoritos y el sonido de cada uno.

use super::*;

impl Store {
    /// The most recent live sticker row matching a sticker id (the plaintext
    /// or ciphertext file hash, hex): the (chat, message) pair that can resend it.
    pub fn message_by_sticker_id(
        &self,
        sticker_id: &str,
    ) -> rusqlite::Result<Option<(String, String)>> {
        self.read(|conn| {
            conn.query_row(
                "SELECT chat_jid,id FROM messages
                 WHERE kind='sticker' AND revoked=0
                   AND (LOWER(HEX(image_file_sha256))=LOWER(?1) OR LOWER(HEX(image_file_enc_sha256))=LOWER(?1))
                 ORDER BY (image_local_path <> '') DESC, timestamp DESC, id DESC LIMIT 1",
                params![sticker_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
        })
    }

    /// Looks up a sticker's source chat, message, and local cache path.
    pub fn sticker_source_and_path(
        &self,
        sticker_id: &str,
    ) -> rusqlite::Result<Option<(String, String, String)>> {
        self.read(|conn| {
            conn.query_row(
                "SELECT chat_jid, id, image_local_path FROM messages
                 WHERE kind='sticker' AND revoked=0
                   AND (LOWER(HEX(image_file_enc_sha256))=LOWER(?1) OR LOWER(HEX(image_file_sha256))=LOWER(?1))
                 ORDER BY (image_local_path <> '') DESC, timestamp DESC, id DESC LIMIT 1",
                params![sticker_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
            )
            .optional()
        })
    }

    /// The sticker messages that can supply bytes, newest first, bounded by
    /// `limit` (2000 by default, 5000 at most), the Go
    /// `RecentStickerMessages` scan. Only rows with a known plaintext hash
    /// are candidates.
    pub fn recent_sticker_messages(
        &self,
        limit: u32,
        only_sent: bool,
    ) -> rusqlite::Result<Vec<StickerCandidateRow>> {
        let limit = if limit == 0 || limit > 5000 {
            2000
        } else {
            limit
        };
        // The recent pack only wants the stickers this account sent, and the
        // caller can ask for them without walking every incoming one.
        let query = if only_sent {
            "SELECT chat_jid,id,from_me,timestamp,image_mime,image_file_sha256,
                    image_width,image_height,image_animated,image_local_path
             FROM messages
             WHERE kind='sticker' AND revoked=0 AND from_me<>0
                   AND image_file_sha256<>X''
             ORDER BY timestamp DESC,id DESC LIMIT ?1"
        } else {
            "SELECT chat_jid,id,from_me,timestamp,image_mime,image_file_sha256,
                    image_width,image_height,image_animated,image_local_path
             FROM messages
             WHERE kind='sticker' AND revoked=0 AND image_file_sha256<>X''
             ORDER BY timestamp DESC,id DESC LIMIT ?1"
        };
        self.read(|conn| {
            let mut statement = conn.prepare(query)?;
            let rows = statement
                .query_map(params![limit], |row| {
                    let digest: Vec<u8> = row.get(5)?;
                    Ok(StickerCandidateRow {
                        id: hex_lower(&digest),
                        chat_jid: row.get(0)?,
                        message_id: row.get(1)?,
                        from_me: row.get::<_, i64>(2)? != 0,
                        timestamp: row.get(3)?,
                        mime: row.get(4)?,
                        width: row.get(6)?,
                        height: row.get(7)?,
                        animated: row.get::<_, i64>(8)? != 0,
                        local_path: row.get(9)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// The stickers WhatsApp synced as favourited on a linked device, newest
    /// first, bounded like the Go `FavoriteStickers` (300 by default).
    pub fn favorite_stickers(&self, limit: u32) -> rusqlite::Result<Vec<FavoriteStickerRow>> {
        let limit = if limit == 0 || limit > 1000 {
            300
        } else {
            limit
        };
        self.read(|conn| {
            let mut statement = conn.prepare(
                "SELECT id,mime_type,direct_path,media_key,file_enc_sha256,width,height,
                        animated,file_size,local_path,updated_at
                 FROM sticker_favorites ORDER BY updated_at DESC,id DESC LIMIT ?1",
            )?;
            let rows = statement
                .query_map(params![limit], favorite_sticker_from_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// One favourite sticker by its id (hex of the encrypted file hash).
    pub fn favorite_sticker(&self, id: &str) -> rusqlite::Result<Option<FavoriteStickerRow>> {
        self.read(|conn| {
            conn.query_row(
                "SELECT id,mime_type,direct_path,media_key,file_enc_sha256,width,height,
                        animated,file_size,local_path,updated_at
                 FROM sticker_favorites WHERE id=?1",
                params![id],
                favorite_sticker_from_row,
            )
            .optional()
        })
    }

    /// Records or refreshes one favourite synced from another device. The
    /// local cache path survives the refresh: the bytes did not change.
    pub fn upsert_favorite_sticker(&self, favorite: &FavoriteStickerRow) -> rusqlite::Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO sticker_favorites(id,mime_type,direct_path,media_key,file_enc_sha256,
                   width,height,animated,file_size,local_path,updated_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
                 ON CONFLICT(id) DO UPDATE SET
                   mime_type=excluded.mime_type,direct_path=excluded.direct_path,
                   media_key=excluded.media_key,file_enc_sha256=excluded.file_enc_sha256,
                   width=excluded.width,height=excluded.height,animated=excluded.animated,
                   file_size=excluded.file_size,updated_at=excluded.updated_at",
                params![
                    favorite.id,
                    favorite.mime,
                    favorite.direct_path,
                    favorite.media_key,
                    favorite.file_enc_sha256,
                    favorite.width,
                    favorite.height,
                    favorite.animated as i64,
                    favorite.file_size,
                    favorite.local_path,
                    favorite.updated_at,
                ],
            )?;
            Ok(())
        })
    }

    /// Un-favourites one sticker; true when a row actually went away, so the
    /// caller only announces a change that happened.
    pub fn remove_favorite_sticker(&self, id: &str) -> rusqlite::Result<bool> {
        self.write(|conn| {
            let changed = conn.execute("DELETE FROM sticker_favorites WHERE id=?1", params![id])?;
            Ok(changed > 0)
        })
    }

    /// Points one favourite at its downloaded cache file.
    pub fn set_favorite_sticker_local_path(
        &self,
        id: &str,
        local_path: &str,
    ) -> rusqlite::Result<()> {
        self.write(|conn| {
            conn.execute(
                "UPDATE sticker_favorites SET local_path=?1 WHERE id=?2",
                params![local_path, id],
            )?;
            Ok(())
        })
    }
}
