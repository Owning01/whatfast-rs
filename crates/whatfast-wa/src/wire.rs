//! Store rows → bridge protos.
//!
//! The mapping mirrors the Go's `wireMessage` / `wireChat`: same fields, same
//! fallbacks. Identity enrichment (display names, phone numbers, avatars)
//! lands with the contacts wave; today the store row is the whole truth.

use whatfast_protocol::{
    AttachmentContent, BotContent, BotPicture, Chat as WireChat, ChatKind, ContactContent,
    ContactsContent, ImageContent, InteractiveContent, InteractiveOption, LocationContent,
    Message as WireMessage, PollContent, PollOption, PollVoter, Reaction as WireReaction,
    TextContent, UnsupportedContent,
};

use whatsapp_rust::waproto::whatsapp as wa;

use crate::db::{ChatRow, MessageRow, PollSnapshot, ReactionRow};

/// One contact of the JSON array that `contacts_json` stores.
#[derive(serde::Deserialize)]
struct StoredContact {
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    vcard: String,
}

/// The conversation kind of a chat, by the transport JID's server.
fn chat_kind(jid: &str) -> ChatKind {
    if jid.ends_with("@g.us") || jid.ends_with("@broadcast") {
        ChatKind::Group
    } else if jid.contains('@') {
        ChatKind::Direct
    } else {
        ChatKind::Other
    }
}

/// The digits of a jid's user half, the phone number a direct chat shows.
pub(crate) fn phone_digits(jid: &str) -> String {
    jid.split('@').next().unwrap_or("").to_owned()
}

/// The line breaks of a text, always as `\n`.
///
/// WhatsApp and the stored rows mix CRLF, LF and a lone CR. The window
/// splits a bubble in lines by `\n` and measures it with the text shaper of
/// the interface: a carriage return made the measure say one line, and the
/// rows after it overlapped the bubble.
fn normalize_newlines(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_owned();
    }
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// The wire chat of one store row. `muted` is true while the mute deadline
/// is in the future, matching the Go's rule.
pub fn wire_chat(chat: &ChatRow) -> WireChat {
    let now = crate::db::now_ms();
    WireChat {
        id: chat.jid.clone(),
        kind: chat_kind(&chat.address_jid) as i32,
        title: chat.display_title(),
        avatar_path: String::new(),
        last_message_preview: normalize_newlines(&chat.last_message_text),
        last_message_timestamp_ms: chat.last_message_at,
        unread_count: chat.unread_count.max(0) as u32,
        muted: chat.muted_until > now,
        pinned: chat.pinned,
        archived: chat.archived,
        phone_number: if chat.phone_number.is_empty() {
            phone_digits(&chat.address_jid)
        } else {
            chat.phone_number.clone()
        },
        contact_name: chat.contact_name.clone(),
        push_name: chat.push_name.clone(),
        business_name: chat.business_name.clone(),
        last_message_from_me: chat.last_message_from_me,
        transport_jid: chat.address_jid.clone(),
        blocked: chat.blocked,
        mute_until_ms: chat.muted_until,
    }
}

/// The wire status number of a stored status. Unknown numbers collapse to
/// unspecified rather than lying.
fn wire_status(status: i64) -> i32 {
    match status {
        1..=5 => status as i32,
        _ => 0,
    }
}

/// The wire message of one store row, content oneof included. A poll row is
/// served without its stored definition, which the oracle renders as an
/// unsupported payload; callers that can read the `polls` table use
/// [`wire_message_polled`].
pub fn wire_message(message: &MessageRow) -> WireMessage {
    wire_message_polled(message, None)
}

/// The wire message of one store row, with the poll definition when the
/// caller looked it up: the Go `wireMessage` rendered a poll only while its
/// `polls` row existed.
pub fn wire_message_polled(message: &MessageRow, poll: Option<&PollSnapshot>) -> WireMessage {
    let status = wire_status(message.status);
    let reactions = message.reactions.iter().map(wire_reaction).collect();
    let content = wire_content(message, poll);
    WireMessage {
        id: message.id.clone(),
        chat_id: message.chat_jid.clone(),
        sender_id: message.sender_jid.clone(),
        sender_name: String::new(),
        from_me: message.from_me,
        timestamp_ms: message.timestamp,
        status,
        edited: message.edited_at > 0,
        revoked: message.revoked,
        expires_at_ms: message.expires_at_ms,
        sender_phone_number: String::new(),
        sender_avatar_path: String::new(),
        reactions,
        reply_to_message_id: message.reply_to_id.clone(),
        forwarding_score: message.forwarding_score.max(0) as u32,
        mention_texts: Vec::new(),
        reply_to_chat_id: message.reply_to_chat_id.clone(),
        // La mencion de un estado se dibuja con el encabezado del estado
        // citado y su texto, como WhatsApp.
        status_mention: message.kind == "status_mention" || message.kind == "group_status_mention",
        is_zap: message.is_zap,
        content: Some(content),
    }
}

fn wire_content(
    message: &MessageRow,
    poll: Option<&PollSnapshot>,
) -> whatfast_protocol::message::Content {
    use whatfast_protocol::message::Content as C;
    if message.revoked || message.kind == "revoked" {
        return C::Unsupported(UnsupportedContent {
            type_name: "revoked".into(),
            fallback_text: normalize_newlines(&message.text),
        });
    }
    match message.kind.as_str() {
        "text" => C::Text(TextContent {
            text: normalize_newlines(&message.text),
            link_preview: wire_link_preview(message),
        }),
        // La mencion de un estado no trae texto propio: la fila guarda el
        // texto del estado citado, que es lo que muestra la burbuja debajo de
        // la cita, como WhatsApp.
        "status_mention" | "group_status_mention" => C::Text(TextContent {
            text: normalize_newlines(&message.text),
            link_preview: None,
        }),
        // La respuesta de un bot de IA: la tarjeta con su texto y sus fotos.
        // El texto y las direcciones salen del payload, que es el unico
        // lugar donde viajan.
        "rich_response" => match bot_parts(message) {
            Some(parts) => C::Bot(BotContent {
                text: normalize_newlines(&parts.text),
                pictures: parts
                    .pictures
                    .into_iter()
                    .map(|picture| BotPicture {
                        url: picture.url,
                        width: picture.width,
                        height: picture.height,
                        mime_type: picture.mime_type,
                    })
                    .collect(),
            }),
            None => C::Text(TextContent {
                text: normalize_newlines(&message.text),
                link_preview: None,
            }),
        },
        "image" | "sticker" => {
            // A sound sticker carries the short clip of its audio in the
            // media columns, next to the WebP of the image columns.
            let has_sound = message.kind == "sticker" && message.media_mime.starts_with("audio/");
            C::Image(ImageContent {
                caption: normalize_newlines(&message.image_caption),
                mime_type: message.image_mime.clone(),
                local_path: message.image_local_path.clone(),
                width: message.image_width.max(0) as u32,
                height: message.image_height.max(0) as u32,
                file_size: message.image_size.max(0) as u64,
                // The Go advertised the download affordance whenever the message
                // was live, whether or not the cache already held the file.
                downloadable: !message.revoked,
                sticker: message.kind == "sticker",
                animated: message.image_animated,
                thumbnail_path: String::new(),
                jpeg_thumbnail: message.image_thumbnail.clone(),
                audio_local_path: if has_sound {
                    message.media_local_path.clone()
                } else {
                    String::new()
                },
                audio_mime_type: if has_sound {
                    message.media_mime.clone()
                } else {
                    String::new()
                },
                audio_file_size: if has_sound {
                    message.media_size.max(0) as u64
                } else {
                    0
                },
                audio_duration_seconds: if has_sound {
                    message.media_duration.max(0) as u32
                } else {
                    0
                },
                audio_downloadable: has_sound
                    && !message.revoked
                    && !message.media_direct_path.is_empty(),
            })
        }
        "video" | "audio" | "document" => {
            // The Go schema stored every media kind in the `image_*` columns;
            // a migrated row still names its file there. The same rule the
            // download path uses decides which column group is authoritative.
            let descriptor_in_image_columns = message.media_direct_path.is_empty()
                && message.media_media_key.is_empty()
                && !message.image_direct_path.is_empty();
            let mime = if descriptor_in_image_columns && !message.image_mime.is_empty() {
                message.image_mime.clone()
            } else {
                message.media_mime.clone()
            };
            let local_path = if descriptor_in_image_columns && message.media_local_path.is_empty() {
                message.image_local_path.clone()
            } else {
                message.media_local_path.clone()
            };
            let file_size = if descriptor_in_image_columns {
                message.image_size
            } else {
                message.media_size
            };
            let width = if descriptor_in_image_columns {
                message.image_width
            } else {
                message.media_width
            };
            let height = if descriptor_in_image_columns {
                message.image_height
            } else {
                message.media_height
            };
            let animated = if descriptor_in_image_columns {
                message.image_animated
            } else {
                message.media_animated
            };
            C::Attachment(AttachmentContent {
                kind: message.kind.clone(),
                // An audio or a video has no caption of its own when the row
                // only carries the placeholder that the ingest wrote ("Voice
                // message", "Video"): that text is the preview of the chat
                // list, not a caption.
                caption: normalize_newlines(&if message.kind == "audio"
                    || message.kind == "video"
                    || message.kind == "document"
                {
                    message.media_caption.clone()
                } else if message.media_caption.is_empty() {
                    message.text.clone()
                } else {
                    message.media_caption.clone()
                }),
                mime_type: mime,
                file_name: message.media_file_name.clone(),
                local_path,
                file_size: file_size.max(0) as u64,
                width: width.max(0) as u32,
                height: height.max(0) as u32,
                duration_seconds: message.media_duration.max(0) as u32,
                animated,
                voice_note: message.media_voice,
                downloadable: !message.revoked,
            })
        }
        // Un contacto suelto se guarda con el tipo `contact` y una lista con
        // el tipo `contacts`: los dos son la misma tarjeta.
        "contact" | "contacts" => {
            let contacts: Vec<ContactContent> =
                serde_json::from_str::<Vec<StoredContact>>(&message.contacts_json)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|contact| ContactContent {
                        display_name: contact.display_name,
                        vcard: contact.vcard,
                    })
                    .collect();
            if contacts.is_empty() {
                // Sin la lista no hay tarjeta que dibujar: queda el nombre,
                // que es lo unico que la fila guarda como texto.
                C::Text(TextContent {
                    text: normalize_newlines(&message.text),
                    link_preview: None,
                })
            } else {
                C::Contacts(ContactsContent { contacts })
            }
        }
        "location" => C::Location(LocationContent {
            latitude: message.location_lat,
            longitude: message.location_lng,
            name: message.location_name.clone(),
            address: message.location_address.clone(),
            url: message.location_url.clone(),
            live: message.location_live,
        }),
        // A poll whose definition is gone renders as an unsupported payload,
        // exactly the Go fallback: the content lived in `polls`, not in the
        // message row.
        "poll" => match poll {
            Some(poll) => C::Poll(PollContent {
                question: poll.question.clone(),
                options: poll
                    .options
                    .iter()
                    .map(|option| PollOption {
                        name: option.name.clone(),
                        vote_count: option.votes,
                        selected_by_me: option.selected_by_me,
                        voters: option
                            .voters
                            .iter()
                            .map(|voter| PollVoter {
                                user_id: voter.jid.clone(),
                                display_name: String::new(),
                                avatar_path: String::new(),
                                from_me: voter.from_me,
                            })
                            .collect(),
                    })
                    .collect(),
                selectable_options_count: poll.selectable_count,
                total_voters: poll.total_voters,
            }),
            None => C::Unsupported(UnsupportedContent {
                type_name: message.kind.clone(),
                fallback_text: normalize_newlines(&message.text),
            }),
        },
        // Un mensaje de un bot de negocios: el texto y, cuando los trae, los
        // botones o las filas de la lista que el usuario puede tocar.
        "interactive" => match interactive_content(message) {
            Some(content) => C::Interactive(content),
            None => C::Unsupported(UnsupportedContent {
                type_name: message.kind.clone(),
                fallback_text: normalize_newlines(&message.text),
            }),
        },
        _ => C::Unsupported(UnsupportedContent {
            type_name: message.kind.clone(),
            fallback_text: normalize_newlines(&message.text),
        }),
    }
}

/// The string of an optional proto field, empty when it is not set.
fn field(value: &Option<String>) -> String {
    value.clone().unwrap_or_default()
}

/// The payload without its envelopes: an ephemeral wrapper hides the same
/// message the top level carries.
fn peel(message: &wa::Message) -> wa::Message {
    if let Some(inner) = message.ephemeral_message.as_option() {
        let inner = inner.message.as_option().cloned().unwrap_or_default();
        return peel(&inner);
    }
    message.clone()
}

/// The options of an interactive message of a business bot.
///
/// The payload is decoded here and not at ingest time because the reply has to
/// echo the id or the JSON of the button that was pressed, and only the wire
/// proto carries them.
fn interactive_content(message: &MessageRow) -> Option<InteractiveContent> {
    if message.payload.is_empty() {
        return None;
    }
    let proto = whatsapp_rust::waproto::codec::message_decode(&message.payload).ok()?;
    let content = peel(&proto);
    let mut content_out = InteractiveContent::default();
    if let Some(buttons) = content.buttons_message.as_option() {
        content_out.text = field(&buttons.content_text);
        content_out.footer = field(&buttons.footer_text);
        for button in buttons.buttons.iter() {
            let label = button
                .button_text
                .as_option()
                .map(|text| field(&text.display_text))
                .unwrap_or_default();
            if label.is_empty() {
                continue;
            }
            let native = button.native_flow_info.as_option();
            content_out.options.push(InteractiveOption {
                label,
                description: String::new(),
                section: String::new(),
                kind: if native.is_some() {
                    "native_flow".into()
                } else {
                    "button".into()
                },
                flow_name: native.map(|info| field(&info.name)).unwrap_or_default(),
                payload_json: native
                    .map(|info| field(&info.params_json))
                    .unwrap_or_default(),
                id: field(&button.button_id),
            });
        }
    } else if let Some(interactive) = content.interactive_message.as_option() {
        content_out.title = interactive
            .header
            .as_option()
            .map(|header| field(&header.title))
            .unwrap_or_default();
        content_out.text = interactive
            .body
            .as_option()
            .map(|body| field(&body.text))
            .unwrap_or_default();
        content_out.footer = interactive
            .footer
            .as_option()
            .map(|footer| field(&footer.text))
            .unwrap_or_default();
        if let Some(wa::message::interactive_message::InteractiveMessage::NativeFlowMessage(flow)) =
            interactive.interactive_message.as_ref()
        {
            for button in flow.buttons.iter() {
                let params = field(&button.button_params_json);
                let name = field(&button.name);
                let label = display_text_of(&params).unwrap_or_else(|| name.clone());
                if label.is_empty() {
                    continue;
                }
                content_out.options.push(InteractiveOption {
                    label,
                    description: String::new(),
                    section: String::new(),
                    kind: "native_flow".into(),
                    flow_name: name,
                    payload_json: params.clone(),
                    id: params,
                });
            }
        }
    } else if let Some(list) = content.list_message.as_option() {
        content_out.title = field(&list.title);
        content_out.text = field(&list.description);
        content_out.footer = field(&list.footer_text);
        content_out.button_text = field(&list.button_text);
        for section in list.sections.iter() {
            let section_title = field(&section.title);
            for row in section.rows.iter() {
                let label = field(&row.title);
                if label.is_empty() {
                    continue;
                }
                content_out.options.push(InteractiveOption {
                    label,
                    description: field(&row.description),
                    section: section_title.clone(),
                    kind: "list".into(),
                    flow_name: String::new(),
                    payload_json: String::new(),
                    id: field(&row.row_id),
                });
            }
        }
    }
    if content_out.options.is_empty() {
        return None;
    }
    Some(content_out)
}

/// The label a native flow button shows, which travels in its JSON.
fn display_text_of(params: &str) -> Option<String> {
    let parsed: serde_json::Value = serde_json::from_str(params).ok()?;
    for key in ["display_text", "text", "title"] {
        if let Some(text) = parsed.get(key).and_then(|value| value.as_str())
            && !text.is_empty()
        {
            return Some(text.to_owned());
        }
    }
    None
}

/// The text message's link preview, when the row carries one.
fn wire_link_preview(message: &MessageRow) -> Option<whatfast_protocol::LinkPreview> {
    if message.link_preview_url.is_empty() {
        return None;
    }
    Some(whatfast_protocol::LinkPreview {
        url: message.link_preview_url.clone(),
        title: message.link_preview_title.clone(),
        description: message.link_preview_description.clone(),
        jpeg_thumbnail: message.link_preview_thumbnail.clone(),
        thumbnail_width: message.link_preview_width.max(0) as u32,
        thumbnail_height: message.link_preview_height.max(0) as u32,
    })
}

pub fn wire_reaction(reaction: &ReactionRow) -> WireReaction {
    WireReaction {
        chat_id: reaction.chat_jid.clone(),
        message_id: reaction.message_id.clone(),
        sender_id: reaction.sender_jid.clone(),
        emoji: reaction.emoji.clone(),
        timestamp_ms: reaction.timestamp,
        from_me: reaction.from_me,
        sender_name: String::new(),
        sender_phone_number: String::new(),
        sender_avatar_path: String::new(),
    }
}

/// El texto y las fotos de la respuesta de un bot, leidos del payload.
fn bot_parts(message: &MessageRow) -> Option<crate::bot::Parts> {
    let decoded = whatsapp_rust::waproto::codec::message_decode(&message.payload).ok()?;
    let parts = crate::bot::parts(crate::bot::rich_response(&decoded)?);
    (!parts.text.is_empty() || !parts.pictures.is_empty()).then_some(parts)
}
