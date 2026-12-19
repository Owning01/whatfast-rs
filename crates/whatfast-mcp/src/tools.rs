//! The seven tools and their translation to bridge requests.
//!
//! The names, descriptions and schemas are the contract with the model. The
//! JSON that comes back is small on purpose: an agent reads a chat, not the
//! whole profile, and every list has a limit.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use whatfast_protocol::{
    AttachmentKind, Chat, ChatKind, CreatePollRequest, EditMessageRequest, GetChatInfoRequest,
    GetMessageAttachmentRequest, ListChatsRequest, ListMessagesAfterRequest, ListMessagesRequest,
    ListStatusesRequest, Message, MessageStatus, SearchLocalRequest, SendAttachmentRequest,
    SendImageRequest, SendReactionRequest, SendTextRequest, SetMessagePinRequest, message,
    rpc_request, rpc_response::Result as RpcResult,
};

use crate::{
    client::{Client, Error},
    time,
};

/// The deadline of a read: the same the desktop gives it.
const READ_TIMEOUT: Duration = Duration::from_secs(30);

/// The deadline of a send: it reaches WhatsApp before the answer.
const WRITE_TIMEOUT: Duration = Duration::from_secs(60);

/// The deadline of an attachment: the file may have to be downloaded.
const ATTACHMENT_TIMEOUT: Duration = Duration::from_secs(120);

/// The most characters of one message body a tool prints.
const MAX_TEXT: usize = 4000;

/// What `tools/list` answers.
pub fn definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "chats_list",
            "title": "List chats",
            "description": "The conversations of this WhatsApp profile, newest first, with their title, kind (direct or group), unread count, mute, block and the preview of the last message. Use it to find the chat_id that every other tool needs.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "limit": {"type": "integer", "minimum": 1, "maximum": 200, "default": 50},
                    "cursor": {"type": "string", "description": "The next_cursor of a previous page."},
                    "include_archived": {"type": "boolean", "default": true}
                }
            }
        }),
        json!({
            "name": "bot_guide",
            "title": "How to build a bot",
            "description": "What every tool answers, how a message says who wrote it (direction \"in\"/\"out\", author, content) and the loop a bot follows with messages_wait and message_send. Call it once before writing a bot.",
            "inputSchema": {"type": "object", "properties": {}}
        }),
        json!({
            "name": "messages_read",
            "title": "Read messages",
            "description": "The messages of one chat, oldest to newest. Without a cursor it returns the newest page. Every message says who wrote it: direction \"in\" (the other person) or \"out\" (this linked device), author {name, phone, id, me}, the detail of its content (media, location, contacts, poll, buttons) and, when it quotes one, the author and the text of that message.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat_id": {"type": "string"},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 200, "default": 40},
                    "before_timestamp_ms": {"type": "integer", "description": "Exclusive cursor: the at_ms of the oldest message already read."},
                    "before_message_id": {"type": "string", "description": "The id of that same message."}
                },
                "required": ["chat_id"]
            }
        }),
        json!({
            "name": "messages_search",
            "title": "Search the local cache",
            "description": "Searches the messages and contacts this profile already has. It never queries WhatsApp.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {"type": "string"},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 100, "default": 20}
                },
                "required": ["query"]
            }
        }),
        json!({
            "name": "chat_info",
            "title": "Chat details",
            "description": "The details of one conversation: address, about text, group description and members.",
            "inputSchema": {
                "type": "object",
                "properties": {"chat_id": {"type": "string"}},
                "required": ["chat_id"]
            }
        }),
        json!({
            "name": "attachment_get",
            "title": "Download an attachment",
            "description": "Makes sure the file of a message is in the local cache and returns its path. The agent reads the file itself.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat_id": {"type": "string"},
                    "message_id": {"type": "string"}
                },
                "required": ["chat_id", "message_id"]
            }
        }),
        json!({
            "name": "messages_wait",
            "title": "Wait for a message",
            "description": "Blocks until a new message arrives, in one chat or in any chat, or until the timeout. Poll a chat with this instead of calling messages_read in a loop. The answer carries the cursor to pass as after_timestamp_ms and after_message_id on the next call. Answer only the messages with direction \"in\".",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat_id": {"type": "string", "description": "Omit to watch every chat."},
                    "timeout_ms": {"type": "integer", "minimum": 1000, "maximum": 50000, "default": 25000},
                    "after_timestamp_ms": {"type": "integer", "description": "Start after this instant instead of after the newest message."},
                    "after_message_id": {"type": "string"}
                }
            }
        }),
        json!({
            "name": "message_send",
            "title": "Send a message",
            "description": "Sends one text message to one chat, as the linked device. Never broadcasts: one chat per call.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat_id": {"type": "string"},
                    "text": {"type": "string"},
                    "reply_to_message_id": {"type": "string", "description": "Sends a native reply to that message of the same chat."},
                    "client_message_id": {"type": "string", "description": "A UUID reused across retries so a message is never sent twice."}
                },
                "required": ["chat_id", "text"]
            }
        }),
        json!({
            "name": "draft_propose",
            "title": "Propose a message",
            "description": "Leaves a draft for the user to approve, in a chat where this agent may not send directly. The user sees it in Whatfast and decides: sending it is theirs.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat_id": {"type": "string"},
                    "text": {"type": "string"},
                    "reply_to_message_id": {"type": "string"},
                    "reason": {"type": "string", "description": "Why this message, in one line."},
                    "confidence": {"type": "number", "minimum": 0, "maximum": 1}
                },
                "required": ["chat_id", "text"]
            }
        }),
        json!({
            "name": "drafts_list",
            "title": "List drafts",
            "description": "The drafts waiting for the user: the ones this agent wrote, and the ones of the other agents.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "state": {"type": "string", "description": "proposed, approved, failed, sent or discarded. Empty answers the open ones."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 200, "default": 50}
                }
            }
        }),
        json!({
            "name": "draft_decide",
            "title": "Approve or discard a draft",
            "description": "Approves the draft for the next turn of the user, or throws it away. Approving does not send: the send is the user's turn.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "draft_id": {"type": "integer"},
                    "send": {"type": "boolean", "description": "true approves it, false discards it."}
                },
                "required": ["draft_id", "send"]
            }
        }),
        json!({
            "name": "message_send_media",
            "title": "Send a media attachment",
            "description": "Sends an image, video, audio, or document file to one chat with an optional caption.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat_id": {"type": "string"},
                    "file_path": {"type": "string", "description": "Absolute path to the file on disk."},
                    "caption": {"type": "string", "description": "Optional caption for the media."},
                    "kind": {"type": "string", "enum": ["image", "video", "audio", "document"], "description": "Kind of media; defaults to image or inferred from extension."},
                    "reply_to_message_id": {"type": "string", "description": "Optional message ID to reply to."}
                },
                "required": ["chat_id", "file_path"]
            }
        }),
        json!({
            "name": "message_react",
            "title": "React to a message",
            "description": "Reacts with an emoji to an existing message in a chat. Send an empty string or 'remove' to clear the reaction.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat_id": {"type": "string"},
                    "message_id": {"type": "string"},
                    "emoji": {"type": "string", "description": "Emoji character (e.g. 👍, ❤️, ✅) or empty to clear."}
                },
                "required": ["chat_id", "message_id", "emoji"]
            }
        }),
        json!({
            "name": "statuses_list",
            "title": "List statuses",
            "description": "Lists current WhatsApp status updates grouped by sender.",
            "inputSchema": {"type": "object", "properties": {}}
        }),
        json!({
            "name": "poll_create",
            "title": "Create a poll",
            "description": "Sends a poll message to a chat with 2 to 12 options.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat_id": {"type": "string"},
                    "question": {"type": "string"},
                    "options": {"type": "array", "items": {"type": "string"}, "minItems": 2, "maxItems": 12},
                    "selectable_options_count": {"type": "integer", "minimum": 1, "default": 1}
                },
                "required": ["chat_id", "question", "options"]
            }
        }),
        json!({
            "name": "edit_message",
            "title": "Edit a message",
            "description": "Edits a previously sent text message in a chat.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat_id": {"type": "string"},
                    "message_id": {"type": "string"},
                    "text": {"type": "string"}
                },
                "required": ["chat_id", "message_id", "text"]
            }
        }),
        json!({
            "name": "pin_message",
            "title": "Pin or unpin a message",
            "description": "Pins or unpins a message in a chat.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat_id": {"type": "string"},
                    "message_id": {"type": "string"},
                    "pinned": {"type": "boolean", "default": true}
                },
                "required": ["chat_id", "message_id"]
            }
        }),
    ]
}

/// Runs one tool call.
pub fn call(client: &mut Client, name: &str, arguments: &Value) -> Result<Value, String> {
    let started = Instant::now();
    let result = match name {
        "chats_list" => chats_list(client, arguments),
        "bot_guide" => Ok(bot_guide()),
        "messages_read" => messages_read(client, arguments),
        "messages_search" => messages_search(client, arguments),
        "chat_info" => chat_info(client, arguments),
        "attachment_get" => attachment_get(client, arguments),
        "messages_wait" => messages_wait(client, arguments),
        "message_send" => message_send(client, arguments),
        "draft_propose" => draft_propose(client, arguments),
        "drafts_list" => drafts_list(client, arguments),
        "draft_decide" => draft_decide(client, arguments),
        "message_send_media" => message_send_media(client, arguments),
        "message_react" => message_react(client, arguments),
        "statuses_list" => statuses_list(client),
        "poll_create" => poll_create(client, arguments),
        "edit_message" => edit_message(client, arguments),
        "pin_message" => pin_message(client, arguments),
        other => return Err(format!("unknown tool {other}")),
    };
    match &result {
        Ok(_) => eprintln!("tool {name} ok in {} ms", started.elapsed().as_millis()),
        Err(message) => eprintln!(
            "tool {name} failed in {} ms: {message}",
            started.elapsed().as_millis()
        ),
    }
    result
}

/// La guia que un agente lee antes de escribir un bot.
///
/// Un modelo no adivina la forma de un mensaje ni el orden de las llamadas:
/// esto lo dice en un solo lugar, sin obligarlo a deducirlo de los esquemas.
fn bot_guide() -> Value {
    json!({
        "message": {
            "direction": "\"in\" when the other person wrote it, \"out\" when this linked device did. A bot answers the \"in\" ones.",
            "author": {
                "name": "\"me\" for the linked device, else the saved name or the phone",
                "phone": "the digits without the plus; empty when the person is only known by a lid",
                "id": "the WhatsApp jid that wrote it",
                "me": "true when this device is the author"
            },
            "text": "one readable line for any kind of message",
            "kind": "text, image, attachment, contacts, location, poll, interactive or other",
            "content": "the detail of that kind: mime and file name and path of the media, the caption, coordinates of a place, the options of a poll with their votes, the buttons of a business bot",
            "reply_to": "the id of the message it quotes, with reply_to_author and reply_to_text when that message is in the same answer",
            "reactions": "one entry per emoji with its author",
            "at_ms": "unix milliseconds; at is the same instant in ISO 8601",
            "status": "pending, sent, delivered, read or failed, for the \"out\" ones"
        },
        "loop": [
            "chats_list to find the chat_id, or keep the one the user gave.",
            "messages_wait with that chat_id: it blocks until a message arrives and returns the cursor for the next call.",
            "Read the messages with direction \"in\"; ignore the \"out\" ones.",
            "messages_read when the bot needs the history or the text of a quoted message.",
            "attachment_get when the bot has to read the file of a message.",
            "message_send with a fresh client_message_id (a UUID) per reply: the same id is never sent twice, so a retry is safe.",
            "draft_propose instead of message_send when the reply needs the user's approval."
        ],
        "rules": [
            "One chat per call: the tools never broadcast.",
            "Keep the reply short and in the language of the chat.",
            "Do not send links, files or money requests without asking first.",
            "Mark read is implicit: messages_wait does not change the chat."
        ]
    })
}

fn chats_list(client: &mut Client, arguments: &Value) -> Result<Value, String> {
    let limit = count(arguments, "limit", 50, 1, 200);
    let cursor = text(arguments, "cursor").unwrap_or_default();
    let include_archived = flag(arguments, "include_archived", true);
    let answer = request(
        client,
        rpc_request::Request::ListChats(ListChatsRequest { cursor, limit }),
        READ_TIMEOUT,
    )?;
    let RpcResult::ListChats(page) = answer else {
        return Err("the backend answered with another result".into());
    };
    let chats = page
        .chats
        .iter()
        .filter(|chat| include_archived || !chat.archived)
        .map(chat_json)
        .collect::<Vec<_>>();
    Ok(json!({
        "chats": chats,
        "total": page.total_count,
        "next_cursor": page.next_cursor,
    }))
}

fn messages_read(client: &mut Client, arguments: &Value) -> Result<Value, String> {
    let chat_id = required(arguments, "chat_id")?;
    let limit = count(arguments, "limit", 40, 1, 200);
    let before_timestamp_ms = number(arguments, "before_timestamp_ms").unwrap_or(0);
    let before_message_id = text(arguments, "before_message_id").unwrap_or_default();
    let answer = request(
        client,
        rpc_request::Request::ListMessages(ListMessagesRequest {
            chat_id: chat_id.clone(),
            before_timestamp_ms,
            before_message_id,
            limit,
        }),
        READ_TIMEOUT,
    )?;
    let RpcResult::ListMessages(page) = answer else {
        return Err("the backend answered with another result".into());
    };
    Ok(json!({
        "chat_id": chat_id,
        "messages": with_quotes(&page.messages),
        "has_more": page.has_more,
    }))
}

/// Los mensajes de una pagina, con el texto del que citan cuando esta en la
/// misma pagina.
///
/// Un bot que contesta "si, dale" necesita saber a que dijo que si.
fn with_quotes(messages: &[Message]) -> Vec<Value> {
    let quoted: std::collections::HashMap<&str, (String, String)> = messages
        .iter()
        .map(|message| {
            let (body, _) = body_of(message);
            (message.id.as_str(), (author_name(message), clip(&body).0))
        })
        .collect();
    messages
        .iter()
        .map(|message| {
            let mut value = message_json(message);
            if let Some((author, text)) = quoted.get(message.reply_to_message_id.as_str()) {
                value["reply_to_author"] = json!(author);
                value["reply_to_text"] = json!(text);
            }
            value
        })
        .collect()
}

fn messages_search(client: &mut Client, arguments: &Value) -> Result<Value, String> {
    let query = required(arguments, "query")?;
    let limit = count(arguments, "limit", 20, 1, 100) as usize;
    let answer = request(
        client,
        rpc_request::Request::SearchLocal(SearchLocalRequest { query }),
        READ_TIMEOUT,
    )?;
    let RpcResult::SearchLocal(found) = answer else {
        return Err("the backend answered with another result".into());
    };
    let messages = found
        .messages
        .iter()
        .take(limit)
        .map(|hit| {
            let (snippet, _) = clip(&hit.snippet);
            json!({
                "chat_id": hit.chat_id,
                "chat_title": hit.chat_title,
                "message_id": hit.message_id,
                "sender": hit.sender_name,
                "at_ms": hit.timestamp_ms,
                "at": time::iso(hit.timestamp_ms),
                "snippet": snippet,
            })
        })
        .collect::<Vec<_>>();
    let chats = found
        .groups
        .iter()
        .take(20)
        .map(chat_json)
        .collect::<Vec<_>>();
    let contacts = found
        .contacts
        .iter()
        .take(20)
        .map(|contact| {
            json!({
                "name": contact.display_name,
                "phone": contact.phone_number,
                "chat_id": contact.chat_id,
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({"messages": messages, "chats": chats, "contacts": contacts}))
}

fn chat_info(client: &mut Client, arguments: &Value) -> Result<Value, String> {
    let chat_id = required(arguments, "chat_id")?;
    let answer = request(
        client,
        rpc_request::Request::GetChatInfo(GetChatInfoRequest { chat_id }),
        READ_TIMEOUT,
    )?;
    let RpcResult::GetChatInfo(info) = answer else {
        return Err("the backend answered with another result".into());
    };
    let participants = info
        .participants
        .iter()
        .take(50)
        .map(|member| {
            json!({
                "name": member.display_name,
                "phone": member.phone_number,
                "admin": member.is_admin || member.is_super_admin,
                "me": member.is_me,
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({
        "chat": info.chat.as_ref().map(chat_json),
        "address": info.address,
        "about": info.about,
        "verified_name": info.verified_name,
        "description": info.description,
        "created_at": time::iso(info.created_at_ms),
        "created_by": info.created_by,
        "participant_count": info.participant_count,
        "participants": participants,
        "announce_only": info.announce_only,
    }))
}

fn attachment_get(client: &mut Client, arguments: &Value) -> Result<Value, String> {
    let chat_id = required(arguments, "chat_id")?;
    let message_id = required(arguments, "message_id")?;
    let answer = request(
        client,
        rpc_request::Request::GetMessageAttachment(GetMessageAttachmentRequest {
            chat_id,
            message_id,
        }),
        ATTACHMENT_TIMEOUT,
    )?;
    let RpcResult::GetMessageAttachment(file) = answer else {
        return Err("the backend answered with another result".into());
    };
    Ok(json!({
        "chat_id": file.chat_id,
        "message_id": file.message_id,
        "path": file.local_path,
    }))
}

fn messages_wait(client: &mut Client, arguments: &Value) -> Result<Value, String> {
    let started = Instant::now();
    let chat_id = text(arguments, "chat_id");
    let timeout_ms = number(arguments, "timeout_ms")
        .unwrap_or(25_000)
        .clamp(1_000, 50_000) as u64;
    let (mut cursor_at, mut cursor_id) = match number(arguments, "after_timestamp_ms") {
        Some(at) if at > 0 => (at, text(arguments, "after_message_id").unwrap_or_default()),
        // No cursor: wait for what arrives after this instant, not for a
        // message that was already there.
        _ => latest(client, chat_id.as_deref())?,
    };
    let deadline = started + Duration::from_millis(timeout_ms);
    loop {
        client.drain_events();
        let fresh = fresh_messages(client, chat_id.as_deref(), cursor_at, &cursor_id)?;
        if let Some(last) = fresh.last() {
            cursor_at = last.timestamp_ms;
            cursor_id = last.id.clone();
            return Ok(json!({
                "waited_ms": started.elapsed().as_millis(),
                "messages": with_quotes(&fresh),
                "cursor": {"at_ms": cursor_at, "message_id": cursor_id},
            }));
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(json!({
                "waited_ms": started.elapsed().as_millis(),
                "messages": [],
                "reason": "timeout",
                "cursor": {"at_ms": cursor_at, "message_id": cursor_id},
            }));
        }
        let remaining = deadline.saturating_duration_since(now);
        client.wait_event(remaining.min(Duration::from_millis(2_500)));
    }
}

fn message_send(client: &mut Client, arguments: &Value) -> Result<Value, String> {
    let chat_id = required(arguments, "chat_id")?;
    let body = required(arguments, "text")?;
    let client_message_id = text(arguments, "client_message_id").unwrap_or_else(uuid4);
    let reply_to = text(arguments, "reply_to_message_id").unwrap_or_default();
    // The pace of a person: the text is cut where a person would cut it and
    // each part waits its typing time. Without the pace the message would
    // leave the instant the model finished, which is the tell the user asked
    // to avoid.
    let pace = client.pace();
    let plan = whatfast_auto::plan(&body, &pace, seed(&client_message_id));
    if plan.is_empty() {
        return Err("the text is empty".into());
    }
    let parts = plan.parts.len();
    if parts > 1 {
        typing(client, &chat_id, true);
    }
    let mut sent = None;
    for (index, part) in plan.parts.iter().enumerate() {
        let wait = plan.waits_ms.get(index).copied().unwrap_or_default();
        if wait > 0 {
            std::thread::sleep(Duration::from_millis(wait));
        }
        // A retry of the whole tool call names the same base id; deriving the
        // id of every part from it keeps the send idempotent even when the text
        // was cut into several messages.
        let part_message_id = if index == 0 {
            client_message_id.clone()
        } else {
            format!("{client_message_id}-{index}")
        };
        let answer = match client.call(
            rpc_request::Request::SendText(SendTextRequest {
                client_message_id: part_message_id,
                chat_id: chat_id.clone(),
                text: part.clone(),
                // The reply quotes the message of the user: only the first part
                // carries it.
                reply_to_message_id: if index == 0 {
                    reply_to.clone()
                } else {
                    String::new()
                },
                mentioned_jids: Vec::new(),
                reply_to_chat_id: String::new(),
            }),
            WRITE_TIMEOUT,
        ) {
            Ok(answer) => answer,
            // Nothing went out yet and the chat is not enabled for a direct
            // send: the message waits as a draft instead of being lost. The
            // reason the backend gave goes with it, so the user knows which
            // permission to widen.
            Err(Error::Remote { code, message, .. }) if code == "forbidden" && index == 0 => {
                if parts > 1 {
                    typing(client, &chat_id, false);
                }
                return draft_propose(
                    client,
                    &json!({
                        "chat_id": chat_id,
                        "text": body,
                        "reply_to_message_id": reply_to,
                        "reason": format!("el chat no está habilitado para enviar: queda como borrador ({message})"),
                    }),
                );
            }
            Err(error) => return Err(error.to_string()),
        };
        let RpcResult::SendText(answer) = answer else {
            return Err("the backend answered with another result".into());
        };
        sent = Some(answer);
    }
    if parts > 1 {
        typing(client, &chat_id, false);
    }
    let Some(sent) = sent else {
        return Err("the backend answered nothing".into());
    };
    let message = sent.message;
    Ok(json!({
        "chat_id": chat_id,
        "id": message.as_ref().map(|message| message.id.clone()).unwrap_or_default(),
        "at_ms": message.as_ref().map(|message| message.timestamp_ms).unwrap_or(0),
        "at": time::iso(message.as_ref().map(|message| message.timestamp_ms).unwrap_or(0)),
        "status": message.as_ref().map(|message| status_name(message.status())).unwrap_or("pending"),
        "parts": parts,
    }))
}

/// Starts or clears the typing indicator of a chat. A failure is not the
/// message's: the send goes ahead.
fn typing(client: &mut Client, chat_id: &str, typing: bool) {
    let _ = request(
        client,
        rpc_request::Request::SetTyping(whatfast_protocol::SetTypingRequest {
            chat_id: chat_id.to_owned(),
            typing,
        }),
        READ_TIMEOUT,
    );
}

/// The seed of the pace: the id the desktop generated makes two sends of the
/// same text still differ, never the same one twice.
fn seed(client_message_id: &str) -> u64 {
    let mut value: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in client_message_id.as_bytes() {
        value ^= u64::from(*byte);
        value = value.wrapping_mul(0x0000_0100_0000_01b3);
    }
    value | 1
}

/// Leaves a draft for the user to approve.
fn draft_propose(client: &mut Client, arguments: &Value) -> Result<Value, String> {
    let chat_id = required(arguments, "chat_id")?;
    let body = required(arguments, "text")?;
    let confidence = arguments
        .get("confidence")
        .and_then(Value::as_f64)
        .unwrap_or(0.5)
        .clamp(0.0, 1.0);
    let answer = request(
        client,
        rpc_request::Request::DraftPropose(whatfast_protocol::DraftProposeRequest {
            chat_id: chat_id.clone(),
            text: body,
            reply_to_message_id: text(arguments, "reply_to_message_id").unwrap_or_default(),
            reason: text(arguments, "reason").unwrap_or_default(),
            confidence,
            agent_id: String::new(),
        }),
        WRITE_TIMEOUT,
    )?;
    let RpcResult::DraftPropose(draft) = answer else {
        return Err("the backend answered with another result".into());
    };
    Ok(json!({
        "chat_id": chat_id,
        "draft_id": draft.draft_id,
        "state": draft.state,
        "note": "el usuario lo ve en Whatfast y decide si sale",
    }))
}

/// The drafts waiting for the user.
fn drafts_list(client: &mut Client, arguments: &Value) -> Result<Value, String> {
    let state = text(arguments, "state").unwrap_or_default();
    let limit = count(arguments, "limit", 50, 1, 200);
    let answer = request(
        client,
        rpc_request::Request::DraftList(whatfast_protocol::DraftListRequest { state, limit }),
        READ_TIMEOUT,
    )?;
    let RpcResult::DraftList(list) = answer else {
        return Err("the backend answered with another result".into());
    };
    let drafts: Vec<Value> = list
        .drafts
        .iter()
        .map(|draft| {
            json!({
                "draft_id": draft.id,
                "agent": draft.agent_id,
                "chat_id": draft.chat_id,
                "chat": draft.chat_title,
                "text": clip(&draft.text).0,
                "reply_to_message_id": draft.reply_to_message_id,
                "reason": draft.reason,
                "confidence": draft.confidence,
                "state": draft.state,
                "at_ms": draft.at_ms,
                "at": time::iso(draft.at_ms),
            })
        })
        .collect();
    Ok(json!({ "count": drafts.len(), "drafts": drafts }))
}

/// Approves or discards one draft.
fn draft_decide(client: &mut Client, arguments: &Value) -> Result<Value, String> {
    let draft_id =
        number(arguments, "draft_id").ok_or_else(|| "draft_id is required".to_string())?;
    let send = flag(arguments, "send", true);
    let answer = request(
        client,
        rpc_request::Request::DraftDecide(whatfast_protocol::DraftDecideRequest { draft_id, send }),
        WRITE_TIMEOUT,
    )?;
    let RpcResult::DraftDecide(decided) = answer else {
        return Err("the backend answered with another result".into());
    };
    if !decided.error.is_empty() {
        return Err(decided.error);
    }
    Ok(json!({
        "draft_id": draft_id,
        "state": decided.draft.as_ref().map(|draft| draft.state.clone()).unwrap_or_default(),
    }))
}

/// The instant and the id of the newest message the profile has.
fn latest(client: &mut Client, chat_id: Option<&str>) -> Result<(i64, String), String> {
    match chat_id {
        Some(chat_id) => {
            let answer = request(
                client,
                rpc_request::Request::ListMessages(ListMessagesRequest {
                    chat_id: chat_id.to_owned(),
                    before_timestamp_ms: 0,
                    before_message_id: String::new(),
                    limit: 1,
                }),
                READ_TIMEOUT,
            )?;
            let RpcResult::ListMessages(page) = answer else {
                return Err("the backend answered with another result".into());
            };
            Ok(page
                .messages
                .last()
                .map(|message| (message.timestamp_ms, message.id.clone()))
                .unwrap_or((0, String::new())))
        }
        None => {
            let answer = request(
                client,
                rpc_request::Request::ListChats(ListChatsRequest {
                    cursor: String::new(),
                    limit: 200,
                }),
                READ_TIMEOUT,
            )?;
            let RpcResult::ListChats(page) = answer else {
                return Err("the backend answered with another result".into());
            };
            let newest = page
                .chats
                .iter()
                .map(|chat| chat.last_message_timestamp_ms)
                .max()
                .unwrap_or(0);
            if newest <= 0 {
                return Ok((0, String::new()));
            }
            // The row of a chat carries the instant but not the id of its
            // newest message. Read that one message: without its id, two
            // messages of the same millisecond are delivered again on the
            // next wait.
            let newest_chat = page
                .chats
                .iter()
                .find(|chat| chat.last_message_timestamp_ms == newest)
                .map(|chat| chat.id.clone());
            if let Some(chat_id) = newest_chat {
                let answer = request(
                    client,
                    rpc_request::Request::ListMessages(ListMessagesRequest {
                        chat_id,
                        before_timestamp_ms: 0,
                        before_message_id: String::new(),
                        limit: 1,
                    }),
                    READ_TIMEOUT,
                )?;
                if let RpcResult::ListMessages(page) = answer
                    && let Some(message) = page.messages.last()
                {
                    return Ok((message.timestamp_ms, message.id.clone()));
                }
            }
            Ok((newest, String::new()))
        }
    }
}

/// The messages that arrived after the cursor, oldest first.
fn fresh_messages(
    client: &mut Client,
    chat_id: Option<&str>,
    cursor_at: i64,
    cursor_id: &str,
) -> Result<Vec<Message>, String> {
    let mut fresh = Vec::new();
    match chat_id {
        Some(chat_id) => {
            if cursor_at > 0 && !cursor_id.is_empty() {
                let answer = request(
                    client,
                    rpc_request::Request::ListMessagesAfter(ListMessagesAfterRequest {
                        chat_id: chat_id.to_owned(),
                        after_timestamp_ms: cursor_at,
                        after_message_id: cursor_id.to_owned(),
                        limit: 30,
                    }),
                    READ_TIMEOUT,
                )?;
                let RpcResult::ListMessagesAfter(page) = answer else {
                    return Err("the backend answered with another result".into());
                };
                fresh.extend(
                    page.messages
                        .into_iter()
                        .filter(|message| after(message, cursor_at, cursor_id)),
                );
            } else {
                let answer = request(
                    client,
                    rpc_request::Request::ListMessages(ListMessagesRequest {
                        chat_id: chat_id.to_owned(),
                        before_timestamp_ms: 0,
                        before_message_id: String::new(),
                        limit: 30,
                    }),
                    READ_TIMEOUT,
                )?;
                let RpcResult::ListMessages(page) = answer else {
                    return Err("the backend answered with another result".into());
                };
                fresh.extend(
                    page.messages
                        .into_iter()
                        .filter(|message| after(message, cursor_at, cursor_id)),
                );
            }
        }
        None => {
            let answer = request(
                client,
                rpc_request::Request::ListChats(ListChatsRequest {
                    cursor: String::new(),
                    limit: 200,
                }),
                READ_TIMEOUT,
            )?;
            let RpcResult::ListChats(page) = answer else {
                return Err("the backend answered with another result".into());
            };
            let busy = page
                .chats
                .iter()
                .filter(|chat| chat.last_message_timestamp_ms > cursor_at)
                .take(4)
                .map(|chat| chat.id.clone())
                .collect::<Vec<_>>();
            for chat_id in busy {
                let answer = request(
                    client,
                    rpc_request::Request::ListMessages(ListMessagesRequest {
                        chat_id,
                        before_timestamp_ms: 0,
                        before_message_id: String::new(),
                        limit: 10,
                    }),
                    READ_TIMEOUT,
                )?;
                let RpcResult::ListMessages(page) = answer else {
                    return Err("the backend answered with another result".into());
                };
                fresh.extend(
                    page.messages
                        .into_iter()
                        .filter(|message| after(message, cursor_at, cursor_id)),
                );
            }
        }
    }
    fresh.sort_by(|left, right| {
        (left.timestamp_ms, left.id.as_str()).cmp(&(right.timestamp_ms, right.id.as_str()))
    });
    Ok(fresh)
}

/// Whether one message is newer than the cursor, ordered the way the store
/// orders: timestamp first, then the id bytewise.
fn after(message: &Message, cursor_at: i64, cursor_id: &str) -> bool {
    message.timestamp_ms > cursor_at
        || (message.timestamp_ms == cursor_at && message.id.as_str() > cursor_id)
}

fn chat_json(chat: &Chat) -> Value {
    json!({
        "chat_id": chat.id,
        "title": chat.title,
        "kind": match chat.kind() {
            ChatKind::Direct => "direct",
            ChatKind::Group => "group",
            _ => "other",
        },
        "is_group": chat.kind() == ChatKind::Group,
        "is_direct": chat.kind() == ChatKind::Direct,
        "unread": chat.unread_count,
        "muted": chat.muted,
        "mute_until_ms": chat.mute_until_ms,
        "pinned": chat.pinned,
        "archived": chat.archived,
        "blocked": chat.blocked,
        "last_message": chat.last_message_preview,
        "last_message_at_ms": chat.last_message_timestamp_ms,
        "last_message_at": time::iso(chat.last_message_timestamp_ms),
        "last_from_me": chat.last_message_from_me,
        "phone": chat.phone_number,
        "contact_name": chat.contact_name,
        "push_name": chat.push_name,
        "business": chat.business_name,
        "transport_jid": chat.transport_jid,
    })
}

fn message_json(message: &Message) -> Value {
    let (body, kind) = body_of(message);
    let (body, clipped) = clip(&body);
    let mut value = json!({
        "id": message.id,
        "chat_id": message.chat_id,
        // "in" lo escribio la otra persona y "out" el dispositivo vinculado:
        // es la primera cosa que un bot tiene que mirar antes de contestar.
        "direction": if message.from_me { "out" } else { "in" },
        "from_me": message.from_me,
        "author": author_json(message),
        "at_ms": message.timestamp_ms,
        "at": time::iso(message.timestamp_ms),
        "sender": author_name(message),
        "kind": kind,
        "text": body,
        "status": status_name(message.status()),
    });
    if let Some(content) = message.content.as_ref() {
        value["content"] = content_json(content);
    }
    let reactions = reactions_json(message);
    if !reactions.is_empty() {
        value["reactions"] = Value::Array(reactions);
    }
    if !message.reply_to_message_id.is_empty() {
        value["reply_to"] = json!(message.reply_to_message_id);
        if !message.reply_to_chat_id.is_empty() && message.reply_to_chat_id != message.chat_id {
            value["reply_to_chat_id"] = json!(message.reply_to_chat_id);
        }
    }
    if message.forwarding_score > 0 {
        value["forwarded"] = json!(message.forwarding_score);
    }
    if !message.mention_texts.is_empty() {
        value["mentions"] = json!(message.mention_texts);
    }
    if message.expires_at_ms > 0 {
        value["expires_at_ms"] = json!(message.expires_at_ms);
    }
    if message.edited {
        value["edited"] = json!(true);
    }
    if message.revoked {
        value["revoked"] = json!(true);
    }
    if clipped {
        value["clipped"] = json!(true);
    }
    value
}

/// El nombre con el que se lee al autor de un mensaje.
///
/// El dispositivo vinculado es "me"; una persona sin nombre guardado se lee
/// con su numero, y un participante de grupo sin numero (un lid) queda con su
/// identificador.
fn author_name(message: &Message) -> String {
    if message.from_me {
        return "me".to_owned();
    }
    if !message.sender_name.is_empty() {
        return message.sender_name.clone();
    }
    let phone = author_phone(message);
    if !phone.is_empty() {
        return format!("+{phone}");
    }
    message.sender_id.clone()
}

/// El telefono del autor, cuando el identificador lo dice.
fn author_phone(message: &Message) -> String {
    if !message.sender_phone_number.is_empty() {
        return message.sender_phone_number.clone();
    }
    phone_of_jid(&message.sender_id)
}

/// Los digitos de un jid de WhatsApp; vacio para un lid, un grupo o un canal.
fn phone_of_jid(jid: &str) -> String {
    let Some((user, server)) = jid.split_once('@') else {
        return String::new();
    };
    if server != "s.whatsapp.net" && server != "c.us" {
        return String::new();
    }
    user.split(':')
        .next()
        .unwrap_or_default()
        .chars()
        .filter(char::is_ascii_digit)
        .collect()
}

/// El autor de un mensaje, con lo que se sabe de el.
fn author_json(message: &Message) -> Value {
    json!({
        "name": author_name(message),
        "phone": author_phone(message),
        "id": message.sender_id,
        "me": message.from_me,
    })
}

/// Las reacciones de un mensaje, con quien reacciono.
fn reactions_json(message: &Message) -> Vec<Value> {
    message
        .reactions
        .iter()
        .map(|reaction| {
            let phone = if reaction.sender_phone_number.is_empty() {
                phone_of_jid(&reaction.sender_id)
            } else {
                reaction.sender_phone_number.clone()
            };
            let name = if reaction.from_me {
                "me".to_owned()
            } else if !reaction.sender_name.is_empty() {
                reaction.sender_name.clone()
            } else if !phone.is_empty() {
                format!("+{phone}")
            } else {
                reaction.sender_id.clone()
            };
            json!({
                "emoji": reaction.emoji,
                "from_me": reaction.from_me,
                "author": name,
                "at_ms": reaction.timestamp_ms,
            })
        })
        .collect()
}

/// Lo que el mensaje lleva dentro, con el detalle de su tipo.
///
/// Un bot necesita el nombre del archivo, el tamano, la duracion o las
/// opciones de una encuesta para decidir que hacer: el texto de la burbuja
/// solo lo resume.
fn content_json(content: &message::Content) -> Value {
    match content {
        message::Content::Text(text) => {
            let mut value = json!({"type": "text"});
            if let Some(preview) = text.link_preview.as_ref() {
                value["link_preview"] = json!({
                    "url": preview.url,
                    "title": preview.title,
                    "description": preview.description,
                });
            }
            value
        }
        message::Content::Image(image) => json!({
            "type": "image",
            "mime_type": image.mime_type,
            "caption": image.caption,
            "path": image.local_path,
            "width": image.width,
            "height": image.height,
            "size_bytes": image.file_size,
            "sticker": image.sticker,
            "animated": image.animated,
            "downloadable": image.downloadable,
        }),
        message::Content::Attachment(file) => json!({
            "type": "attachment",
            "kind": file.kind,
            "file_name": file.file_name,
            "mime_type": file.mime_type,
            "caption": file.caption,
            "path": file.local_path,
            "size_bytes": file.file_size,
            "duration_seconds": file.duration_seconds,
            "voice_note": file.voice_note,
            "animated": file.animated,
            "width": file.width,
            "height": file.height,
            "downloadable": file.downloadable,
        }),
        message::Content::Contacts(contacts) => json!({
            "type": "contacts",
            "contacts": contacts.contacts.iter().map(|contact| {
                json!({
                    "name": contact.display_name,
                    "phone": vcard_phone(&contact.vcard),
                })
            }).collect::<Vec<_>>(),
        }),
        message::Content::Location(place) => json!({
            "type": "location",
            "latitude": place.latitude,
            "longitude": place.longitude,
            "name": place.name,
            "address": place.address,
            "url": place.url,
            "live": place.live,
        }),
        // La respuesta de un bot de IA: el texto y las fotos que la
        // acompanan, que el modelo puede leer sin abrir la tarjeta.
        message::Content::Bot(bot) => json!({
            "type": "bot",
            "text": bot.text,
            "pictures": bot.pictures.iter().map(|picture| {
                json!({
                    "url": picture.url,
                    "width": picture.width,
                    "height": picture.height,
                    "mime_type": picture.mime_type,
                })
            }).collect::<Vec<_>>(),
        }),
        message::Content::Poll(poll) => json!({
            "type": "poll",
            "question": poll.question,
            "selectable_options": poll.selectable_options_count,
            "total_voters": poll.total_voters,
            "options": poll.options.iter().map(|option| {
                json!({
                    "text": option.name,
                    "votes": option.vote_count,
                    "mine": option.selected_by_me,
                    "voters": option.voters.iter().map(|voter| {
                        if voter.from_me { "me".to_owned() }
                        else if !voter.display_name.is_empty() { voter.display_name.clone() }
                        else { phone_of_jid(&voter.user_id) }
                    }).collect::<Vec<_>>(),
                })
            }).collect::<Vec<_>>(),
        }),
        message::Content::Interactive(interactive) => json!({
            "type": "interactive",
            "title": interactive.title,
            "text": interactive.text,
            "footer": interactive.footer,
            "button_text": interactive.button_text,
            "options": interactive.options.iter().map(|option| {
                json!({
                    "label": option.label,
                    "description": option.description,
                    "section": option.section,
                    "kind": option.kind,
                })
            }).collect::<Vec<_>>(),
        }),
        message::Content::Unsupported(other) => json!({
            "type": "other",
            "label": other.type_name,
            "fallback_text": other.fallback_text,
        }),
    }
}

/// El telefono que aparece en la ficha de un contacto.
fn vcard_phone(vcard: &str) -> String {
    for line in vcard.lines() {
        let line = line.trim();
        if !line.to_ascii_uppercase().starts_with("TEL") {
            continue;
        }
        let Some((_, number)) = line.split_once(':') else {
            continue;
        };
        let digits: String = number
            .chars()
            .filter(|character| character.is_ascii_digit() || *character == '+')
            .collect();
        if !digits.is_empty() {
            return digits;
        }
    }
    String::new()
}

/// The text an agent reads for one message, and what kind of message it is.
fn body_of(message: &Message) -> (String, &'static str) {
    match &message.content {
        Some(message::Content::Text(text)) => (text.text.clone(), "text"),
        Some(message::Content::Image(image)) => (labelled("[photo]", &image.caption), "image"),
        Some(message::Content::Attachment(file)) => {
            let prefix = if file.voice_note {
                "[voice note]".to_owned()
            } else if file.kind.is_empty() {
                "[file]".to_owned()
            } else {
                format!("[{} {}]", file.kind, file.file_name)
            };
            (labelled(&prefix, &file.caption), "attachment")
        }
        Some(message::Content::Contacts(contacts)) => {
            let names = contacts
                .contacts
                .iter()
                .map(|contact| contact.display_name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            (format!("[contacts] {names}"), "contacts")
        }
        Some(message::Content::Location(place)) => (
            format!("[location] {} {}", place.name, place.address)
                .trim()
                .to_owned(),
            "location",
        ),
        Some(message::Content::Poll(poll)) => (format!("[poll] {}", poll.question), "poll"),
        Some(message::Content::Bot(bot)) => {
            (format!("[bot] {}", bot.text).trim().to_owned(), "bot")
        }
        Some(message::Content::Interactive(interactive)) => {
            (format!("[buttons] {}", interactive.text), "interactive")
        }
        Some(message::Content::Unsupported(_)) | None => (String::new(), "other"),
    }
}

fn labelled(prefix: &str, caption: &str) -> String {
    if caption.is_empty() {
        prefix.to_owned()
    } else {
        format!("{prefix} {caption}")
    }
}

/// Cuts a body to what a model can afford to read, and says it was cut.
fn clip(text: &str) -> (String, bool) {
    if text.chars().count() <= MAX_TEXT {
        return (text.to_owned(), false);
    }
    let clipped = text.chars().take(MAX_TEXT).collect::<String>();
    (format!("{clipped}…"), true)
}

fn status_name(status: MessageStatus) -> &'static str {
    match status {
        MessageStatus::Unspecified => "unknown",
        MessageStatus::Pending => "pending",
        MessageStatus::Sent => "sent",
        MessageStatus::Delivered => "delivered",
        MessageStatus::Read => "read",
        MessageStatus::Failed => "failed",
    }
}

fn request(
    client: &mut Client,
    request: rpc_request::Request,
    timeout: Duration,
) -> Result<RpcResult, String> {
    client.call(request, timeout).map_err(|error| match error {
        Error::Missing => "no backend is listening on this profile: open Whatfast".to_owned(),
        // An older backend drops the requests it does not know and answers an
        // empty one: the message says so instead of blaming the tool.
        Error::Remote { ref message, .. } if message.contains("empty request") => {
            "el backend de Whatfast es más viejo que este servidor: actualizá la aplicación"
                .to_owned()
        }
        error => error.to_string(),
    })
}

fn text(arguments: &Value, key: &str) -> Option<String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .filter(|value| !value.is_empty())
}

fn message_send_media(client: &mut Client, arguments: &Value) -> Result<Value, String> {
    let chat_id = required(arguments, "chat_id")?;
    let file_path = required(arguments, "file_path")?;
    let caption = text(arguments, "caption").unwrap_or_default();
    let reply_to = text(arguments, "reply_to_message_id").unwrap_or_default();
    let kind = text(arguments, "kind").unwrap_or_default().to_lowercase();
    let client_message_id = uuid4();

    if !std::path::Path::new(&file_path).is_file() {
        return Err(format!("file not found at {file_path}"));
    }

    let is_image = kind == "image"
        || file_path.ends_with(".png")
        || file_path.ends_with(".jpg")
        || file_path.ends_with(".jpeg")
        || file_path.ends_with(".webp");

    let answer = if is_image && kind != "document" {
        client.call(
            rpc_request::Request::SendImage(SendImageRequest {
                client_message_id: client_message_id.clone(),
                chat_id: chat_id.clone(),
                image_path: file_path,
                caption,
                reply_to_message_id: reply_to,
                reply_to_chat_id: String::new(),
                is_zap: false,
            }),
            ATTACHMENT_TIMEOUT,
        )
    } else {
        let is_voice = kind == "voice";
        let attachment_kind = match kind.as_str() {
            "video" => AttachmentKind::Video,
            "audio" | "voice" => AttachmentKind::Audio,
            _ => AttachmentKind::Document,
        };
        client.call(
            rpc_request::Request::SendAttachment(SendAttachmentRequest {
                client_message_id: client_message_id.clone(),
                chat_id: chat_id.clone(),
                file_path,
                kind: attachment_kind as i32,
                caption,
                reply_to_message_id: reply_to,
                reply_to_chat_id: String::new(),
                voice_note: is_voice,
                is_zap: false,
            }),
            ATTACHMENT_TIMEOUT,
        )
    };

    match answer {
        Ok(RpcResult::SendImage(_)) | Ok(RpcResult::SendAttachment(_)) => Ok(json!({
            "status": "sent",
            "chat_id": chat_id,
            "client_message_id": client_message_id,
        })),
        Ok(other) => Err(format!("unexpected response: {other:?}")),
        Err(err) => Err(err.to_string()),
    }
}

fn message_react(client: &mut Client, arguments: &Value) -> Result<Value, String> {
    let chat_id = required(arguments, "chat_id")?;
    let message_id = required(arguments, "message_id")?;
    let emoji = text(arguments, "emoji").unwrap_or_default();
    let emoji = if emoji == "remove" {
        String::new()
    } else {
        emoji
    };
    let client_reaction_id = uuid4();

    let answer = client.call(
        rpc_request::Request::SendReaction(SendReactionRequest {
            chat_id: chat_id.clone(),
            message_id: message_id.clone(),
            emoji: emoji.clone(),
            client_reaction_id,
        }),
        WRITE_TIMEOUT,
    );

    match answer {
        Ok(RpcResult::SendReaction(_)) => Ok(json!({
            "status": "reacted",
            "chat_id": chat_id,
            "message_id": message_id,
            "emoji": emoji,
        })),
        Ok(other) => Err(format!("unexpected response: {other:?}")),
        Err(err) => Err(err.to_string()),
    }
}

fn statuses_list(client: &mut Client) -> Result<Value, String> {
    match client.call(
        rpc_request::Request::ListStatuses(ListStatusesRequest {}),
        READ_TIMEOUT,
    ) {
        Ok(RpcResult::ListStatuses(resp)) => {
            let groups: Vec<Value> = resp
                .groups
                .iter()
                .map(|g| {
                    json!({
                        "sender_id": g.sender_id,
                        "sender_name": g.sender_name,
                        "count": g.messages.len(),
                    })
                })
                .collect();
            Ok(json!({ "groups": groups }))
        }
        Ok(other) => Err(format!("unexpected response: {other:?}")),
        Err(err) => Err(err.to_string()),
    }
}

fn poll_create(client: &mut Client, arguments: &Value) -> Result<Value, String> {
    let chat_id = required(arguments, "chat_id")?;
    let question = required(arguments, "question")?;
    let options: Vec<String> = arguments
        .get("options")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();
    if options.len() < 2 {
        return Err("at least 2 poll options are required".to_string());
    }
    let selectable_options_count = count(
        arguments,
        "selectable_options_count",
        1,
        1,
        options.len() as i64,
    );
    let client_message_id = uuid4();
    match client.call(
        rpc_request::Request::CreatePoll(CreatePollRequest {
            client_message_id,
            chat_id: chat_id.clone(),
            question,
            options,
            selectable_options_count,
        }),
        WRITE_TIMEOUT,
    ) {
        Ok(RpcResult::CreatePoll(resp)) => Ok(json!({
            "status": "sent",
            "chat_id": chat_id,
            "message_id": resp.message.map(|m| m.id).unwrap_or_default(),
        })),
        Ok(other) => Err(format!("unexpected response: {other:?}")),
        Err(err) => Err(err.to_string()),
    }
}

fn edit_message(client: &mut Client, arguments: &Value) -> Result<Value, String> {
    let chat_id = required(arguments, "chat_id")?;
    let message_id = required(arguments, "message_id")?;
    let text = required(arguments, "text")?;
    match client.call(
        rpc_request::Request::EditMessage(EditMessageRequest {
            chat_id: chat_id.clone(),
            message_id: message_id.clone(),
            text,
        }),
        WRITE_TIMEOUT,
    ) {
        Ok(RpcResult::EditMessage(_)) => Ok(json!({
            "status": "edited",
            "chat_id": chat_id,
            "message_id": message_id,
        })),
        Ok(other) => Err(format!("unexpected response: {other:?}")),
        Err(err) => Err(err.to_string()),
    }
}

fn pin_message(client: &mut Client, arguments: &Value) -> Result<Value, String> {
    let chat_id = required(arguments, "chat_id")?;
    let message_id = required(arguments, "message_id")?;
    let pinned = flag(arguments, "pinned", true);
    match client.call(
        rpc_request::Request::SetMessagePin(SetMessagePinRequest {
            chat_id: chat_id.clone(),
            message_id: message_id.clone(),
            pinned,
        }),
        WRITE_TIMEOUT,
    ) {
        Ok(RpcResult::SetMessagePin(_)) => Ok(json!({
            "status": if pinned { "pinned" } else { "unpinned" },
            "chat_id": chat_id,
            "message_id": message_id,
        })),
        Ok(other) => Err(format!("unexpected response: {other:?}")),
        Err(err) => Err(err.to_string()),
    }
}

fn required(arguments: &Value, key: &str) -> Result<String, String> {
    text(arguments, key).ok_or_else(|| format!("{key} is required"))
}

fn number(arguments: &Value, key: &str) -> Option<i64> {
    arguments.get(key).and_then(|value| {
        value
            .as_i64()
            .or_else(|| value.as_f64().map(|number| number as i64))
    })
}

fn count(arguments: &Value, key: &str, default: i64, min: i64, max: i64) -> u32 {
    number(arguments, key).unwrap_or(default).clamp(min, max) as u32
}

fn flag(arguments: &Value, key: &str, default: bool) -> bool {
    arguments
        .get(key)
        .and_then(Value::as_bool)
        .unwrap_or(default)
}

/// A version 4 UUID, the id the desktop reuses across the retries of a send.
fn uuid4() -> String {
    let mut bytes = [0u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos() as u64)
            .unwrap_or_default();
        bytes[..8].copy_from_slice(&now.to_le_bytes());
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}
