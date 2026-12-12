//! Los canales: sus publicaciones y la entrada por invitacion.

use super::*;

/// The invite key of a channel link, the Go `SubscribeNewsletter` trim: a
/// full `https://whatsapp.com/channel/<key>` keeps only its last segment.
pub(crate) fn newsletter_invite_key(raw: &str) -> Option<String> {
    let key = match raw.rsplit_once('/') {
        Some((_, tail)) if raw.contains("whatsapp.com/channel/") => tail,
        _ => raw,
    };
    let key = key.trim();
    if key.is_empty() || key.len() > 128 {
        return None;
    }
    Some(key.to_owned())
}

/// One channel post as a store row, so the wire layer renders it exactly like
/// a stored message. Posts are not persisted: the Go mapped them on the way
/// out too.
pub(crate) fn newsletter_post_row(
    jid: &str,
    post: &whatsapp_rust::NewsletterMessage,
) -> Option<crate::db::MessageRow> {
    let content = post.message.as_ref()?;
    let mut row = crate::db::MessageRow {
        id: post
            .message_id
            .as_ref()
            .map(|id| id.to_string())
            .unwrap_or_default(),
        chat_jid: jid.to_owned(),
        transport_jid: jid.to_owned(),
        sender_jid: jid.to_owned(),
        timestamp: (post.timestamp as i64).saturating_mul(1000),
        from_me: post.is_sender,
        kind: "text".into(),
        ..Default::default()
    };
    fill_post_content(content, &mut row);
    Some(row)
}

/// The Go `extractMessageContent` arms a channel post actually uses. Content
/// kinds this port does not model (payments, events, interactive payloads)
/// stay as an empty text post.
pub(crate) fn fill_post_content(
    content: &whatsapp_rust::waproto::whatsapp::Message,
    row: &mut crate::db::MessageRow,
) {
    let text = |field: &Option<String>| field.clone().unwrap_or_default();
    if let Some(image) = content.image_message.as_option() {
        row.kind = "image".into();
        row.text = text(&image.caption);
        row.image_mime = text(&image.mimetype);
        row.image_caption = text(&image.caption);
        row.image_direct_path = text(&image.direct_path);
        row.image_media_key = image.media_key.clone().unwrap_or_default();
        row.image_file_sha256 = image.file_sha256.clone().unwrap_or_default();
        row.image_file_enc_sha256 = image.file_enc_sha256.clone().unwrap_or_default();
        row.image_width = image.width.unwrap_or(0) as i64;
        row.image_height = image.height.unwrap_or(0) as i64;
        row.image_size = image.file_length.unwrap_or(0) as i64;
        row.image_thumbnail = image.jpeg_thumbnail.clone().unwrap_or_default();
        return;
    }
    if let Some(sticker) = content.sticker_message.as_option() {
        row.kind = "sticker".into();
        row.text = "Sticker".into();
        row.image_mime = text(&sticker.mimetype);
        row.image_direct_path = text(&sticker.direct_path);
        row.image_media_key = sticker.media_key.clone().unwrap_or_default();
        row.image_file_sha256 = sticker.file_sha256.clone().unwrap_or_default();
        row.image_file_enc_sha256 = sticker.file_enc_sha256.clone().unwrap_or_default();
        row.image_width = sticker.width.unwrap_or(0) as i64;
        row.image_height = sticker.height.unwrap_or(0) as i64;
        row.image_size = sticker.file_length.unwrap_or(0) as i64;
        row.image_animated =
            sticker.is_animated.unwrap_or(false) || sticker.is_lottie.unwrap_or(false);
        return;
    }
    let video = content
        .video_message
        .as_option()
        .or_else(|| content.ptv_message.as_option());
    if let Some(video) = video {
        row.kind = "video".into();
        row.text = text(&video.caption);
        row.media_mime = text(&video.mimetype);
        row.media_caption = text(&video.caption);
        row.media_direct_path = text(&video.direct_path);
        row.media_media_key = video.media_key.clone().unwrap_or_default();
        row.media_file_sha256 = video.file_sha256.clone().unwrap_or_default();
        row.media_file_enc_sha256 = video.file_enc_sha256.clone().unwrap_or_default();
        row.media_width = video.width.unwrap_or(0) as i64;
        row.media_height = video.height.unwrap_or(0) as i64;
        row.media_size = video.file_length.unwrap_or(0) as i64;
        row.media_duration = video.seconds.unwrap_or(0) as i64;
        row.media_animated = video.gif_playback.unwrap_or(false);
        return;
    }
    if let Some(audio) = content.audio_message.as_option() {
        row.kind = "audio".into();
        let voice = audio.ptt.unwrap_or(false);
        row.text = if voice {
            "Voice message".into()
        } else {
            "Audio".into()
        };
        row.media_mime = text(&audio.mimetype);
        row.media_direct_path = text(&audio.direct_path);
        row.media_media_key = audio.media_key.clone().unwrap_or_default();
        row.media_file_sha256 = audio.file_sha256.clone().unwrap_or_default();
        row.media_file_enc_sha256 = audio.file_enc_sha256.clone().unwrap_or_default();
        row.media_size = audio.file_length.unwrap_or(0) as i64;
        row.media_duration = audio.seconds.unwrap_or(0) as i64;
        row.media_voice = voice;
        return;
    }
    let document = content.document_message.as_option().or_else(|| {
        content
            .document_with_caption_message
            .as_option()
            .and_then(|wrapper| wrapper.message.as_option())
            .and_then(|inner| inner.document_message.as_option())
    });
    if let Some(document) = document {
        row.kind = "document".into();
        let file_name = text(&document.file_name);
        let title = text(&document.title);
        row.text = [
            text(&document.caption),
            if file_name.is_empty() {
                title
            } else {
                file_name
            },
        ]
        .into_iter()
        .find(|candidate| !candidate.is_empty())
        .unwrap_or_else(|| "Document".into());
        row.media_mime = text(&document.mimetype);
        row.media_caption = text(&document.caption);
        row.media_file_name = text(&document.file_name);
        row.media_direct_path = text(&document.direct_path);
        row.media_media_key = document.media_key.clone().unwrap_or_default();
        row.media_file_sha256 = document.file_sha256.clone().unwrap_or_default();
        row.media_file_enc_sha256 = document.file_enc_sha256.clone().unwrap_or_default();
        row.media_size = document.file_length.unwrap_or(0) as i64;
        return;
    }
    if let Some(location) = content.location_message.as_option() {
        row.kind = "location".into();
        row.text = {
            let name = text(&location.name);
            let address = text(&location.address);
            if name.is_empty() { address } else { name }
        };
        row.location_lat = location.degrees_latitude.unwrap_or(0.0);
        row.location_lng = location.degrees_longitude.unwrap_or(0.0);
        row.location_name = text(&location.name);
        row.location_address = text(&location.address);
        row.location_url = text(&location.url);
        row.location_live = location.is_live.unwrap_or(false);
        return;
    }
    if let Some(live) = content.live_location_message.as_option() {
        row.kind = "location".into();
        row.text = text(&live.caption);
        row.location_lat = live.degrees_latitude.unwrap_or(0.0);
        row.location_lng = live.degrees_longitude.unwrap_or(0.0);
        row.location_name = text(&live.caption);
        row.location_live = true;
        return;
    }
    if let Some(poll) = poll_creation(content) {
        row.kind = "poll".into();
        let question = text(&poll.name);
        let mut poll_text = format!("Poll: {question}");
        for option in &poll.options {
            let name = text(&option.option_name);
            if !name.is_empty() {
                poll_text.push_str("\n• ");
                poll_text.push_str(&name);
            }
        }
        row.text = poll_text;
        return;
    }
    if let Some(conversation) = content.conversation.as_ref()
        && !conversation.is_empty()
    {
        row.text = conversation.clone();
        return;
    }
    if let Some(extended) = content.extended_text_message.as_option() {
        row.text = text(&extended.text);
        let matched = text(&extended.matched_text);
        if !matched.is_empty() {
            row.link_preview_url = matched;
            row.link_preview_title = text(&extended.title);
            row.link_preview_description = text(&extended.description);
            row.link_preview_thumbnail = extended.jpeg_thumbnail.clone().unwrap_or_default();
            row.link_preview_width = extended.thumbnail_width.unwrap_or(0) as i64;
            row.link_preview_height = extended.thumbnail_height.unwrap_or(0) as i64;
        }
    }
}

impl Server {
    /// The channel posts of one newsletter, newest first, mapped to wire
    /// messages. The limit is the Go `NewsletterMessages` clamp: zero, a
    /// negative or an over-100 limit becomes 25.
    pub(crate) async fn newsletter_messages(
        &self,
        session: &Session,
        jid: &str,
        limit: i32,
    ) -> Result<Vec<whatfast_protocol::Message>, Failure> {
        let parsed = jid
            .parse::<whatsapp_rust::Jid>()
            .map_err(|_| Failure::fatal("newsletter_unavailable", "invalid channel jid"))?;
        if !parsed.is_newsletter() {
            return Err(Failure::fatal(
                "newsletter_unavailable",
                "invalid channel jid",
            ));
        }
        let count = if limit <= 0 || limit > 100 {
            25
        } else {
            limit as u32
        };
        let posts = session
            .client
            .newsletter()
            .get_messages(&parsed, count, None)
            .await
            .map_err(|error| Failure {
                code: "newsletter_unavailable".into(),
                message: format!("{error}"),
                retryable: false,
            })?;
        Ok(posts
            .iter()
            .filter_map(|post| newsletter_post_row(jid, post))
            .map(|row| crate::wire::wire_message(&row))
            .collect())
    }
}
