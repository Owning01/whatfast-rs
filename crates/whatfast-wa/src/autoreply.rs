//! Las respuestas automaticas del perfil, disparadas por los mensajes que
//! entran.
//!
//! El mensaje llega por el mismo evento que la ventana dibuja, y el servicio
//! decide sin preguntar: una regla de preguntas frecuentes que coincide, o el
//! mensaje general de ausencia cuando la hora corresponde. Antes de enviar
//! reclama el enfriamiento de la respuesta en `agents.db`, asi dos backends no
//! contestan el mismo mensaje, y espera la pausa natural que el usuario eligio
//! para que la respuesta no salga pegada al mensaje.
//!
//! Nada de un chat propio se contesta: el mensaje del usuario, un mensaje
//! revocado, un estado o un canal se descartan antes de mirar la base.

use std::{sync::Arc, time::Duration};

use async_channel::Sender;
use whatfast_auto::autoreply::{AutoReplyConfig, AutoReplyDecision, evaluate_message};
use whatfast_protocol::{
    BackendEvent, Message, MessageUpserted, SendTextRequest, message as proto_message,
};

use crate::{db::ChatRow, db::Store, guard::Guard, session::Session};

/// Cuanto puede tener un mensaje para considerarse nuevo.
///
/// Un mensaje que llega por el *history sync* puede ser de hace meses: mirar
/// solo el evento pondria al servicio a contestar la historia entera.
const FRESH_MS: i64 = 120_000;

/// Los chats que nunca reciben una respuesta automatica.
fn ignored_chat(chat_id: &str) -> bool {
    chat_id.is_empty()
        || chat_id == "status@broadcast"
        || chat_id.ends_with("@newsletter")
        || chat_id.ends_with("@broadcast")
}

/// Whether the conversation is a group: the answer of a rule never lands in a
/// group when the scope is the private ones.
fn is_group_chat(chat: &ChatRow, chat_id: &str) -> bool {
    [
        chat.address_jid.as_str(),
        chat.preferred_jid.as_str(),
        chat.jid.as_str(),
        chat_id,
    ]
    .into_iter()
    .any(|jid| jid.ends_with("@g.us"))
}

/// El texto que el servicio compara: el del mensaje o el pie de su foto.
fn text_of(message: &Message) -> Option<String> {
    let text = match message.content.as_ref()? {
        proto_message::Content::Text(text) => text.text.trim(),
        proto_message::Content::Image(image) => image.caption.trim(),
        _ => return None,
    };
    if text.is_empty() {
        None
    } else {
        Some(text.to_owned())
    }
}

/// El enfriamiento que le corresponde a la respuesta.
fn cooldown_of(
    decision: &AutoReplyDecision,
    cfg: &AutoReplyConfig,
    rules: &[whatfast_auto::AutoReplyRule],
) -> i64 {
    let key = decision.rule_key();
    if key == "away" {
        return cfg.away_cooldown_secs;
    }
    key.strip_prefix("rule:")
        .and_then(|id| id.parse::<i64>().ok())
        .and_then(|id| rules.iter().find(|rule| rule.id == id))
        .map(|rule| rule.cooldown_secs)
        .unwrap_or(300)
}

/// Contesta el mensaje que acaba de entrar, cuando el servicio esta encendido
/// y la regla o la ausencia lo piden.
///
/// Devuelve si una respuesta quedo en camino. La respuesta sale en su propia
/// tarea: la pausa natural puede durar segundos y el bucle del backend tiene
/// una sesion que atender.
pub fn maybe_spawn(
    guard: Option<&Arc<Guard>>,
    store: &Arc<Store>,
    session: Option<Arc<Session>>,
    events: &Sender<BackendEvent>,
    upserted: &MessageUpserted,
    now_ms: i64,
) -> bool {
    let (Some(guard), Some(session)) = (guard, session) else {
        return false;
    };
    let Some(message) = upserted.message.as_ref() else {
        return false;
    };
    if message.from_me || message.revoked {
        return false;
    }
    let chat_id = message.chat_id.clone();
    if ignored_chat(&chat_id) {
        return false;
    }
    // Un mensaje viejo viene del *history sync*: el servicio solo contesta lo
    // que acaba de llegar.
    if message.timestamp_ms <= 0 || now_ms.saturating_sub(message.timestamp_ms) > FRESH_MS {
        return false;
    }
    let Some(text) = text_of(message) else {
        return false;
    };
    let cfg = match guard.db().autoreply_config() {
        Ok(cfg) => cfg,
        Err(error) => {
            tracing::warn!("la configuracion de respuestas automaticas no se leyo: {error}");
            return false;
        }
    };
    if !cfg.enabled {
        return false;
    }
    let chat = match store.chat(&chat_id) {
        Ok(Some(chat)) => chat,
        Ok(None) => return false,
        Err(error) => {
            tracing::warn!("el chat {chat_id} no se leyo: {error}");
            return false;
        }
    };
    let is_group = is_group_chat(&chat, &chat_id);
    match cfg.scope {
        whatfast_auto::AutoReplyScope::Direct if is_group => return false,
        whatfast_auto::AutoReplyScope::Chosen
            if !cfg
                .chosen_chats
                .iter()
                .any(|chosen| chosen == &chat_id || chosen == &chat.jid) =>
        {
            return false;
        }
        _ => {}
    }
    if cfg.skip_archived && chat.archived {
        return false;
    }
    if cfg.skip_muted && chat.muted_until > now_ms {
        return false;
    }
    let rules = match guard.db().list_autoreply_rules() {
        Ok(rules) => rules,
        Err(error) => {
            tracing::warn!("las reglas de respuestas automaticas no se leyeron: {error}");
            return false;
        }
    };
    let decision = match evaluate_message(
        &cfg,
        &rules,
        &text,
        &message.sender_name,
        now_ms,
        whatfast_auto::local::offset_now(),
    ) {
        Ok(decision) => decision,
        Err(reason) => {
            tracing::trace!("el mensaje de {chat_id} no se contesta: {reason}");
            return false;
        }
    };
    let cooldown = cooldown_of(&decision, &cfg, &rules);
    match guard
        .db()
        .try_claim_autoreply(&chat_id, decision.rule_key(), cooldown, now_ms)
    {
        Ok(true) => {}
        Ok(false) => {
            tracing::debug!(
                "{chat_id} esta en el enfriamiento de {}",
                decision.rule_key()
            );
            return false;
        }
        Err(error) => {
            tracing::warn!("el enfriamiento de {chat_id} no se reclamo: {error}");
            return false;
        }
    }
    let AutoReplyDecision::Reply {
        rule_key,
        rule_name,
        text,
        quote_reply,
        delay_secs,
    } = decision;
    let quote = quote_reply && !message.id.is_empty();
    let request = SendTextRequest {
        client_message_id: crate::send::uuid4(),
        chat_id: chat_id.clone(),
        text,
        reply_to_message_id: if quote {
            message.id.clone()
        } else {
            String::new()
        },
        reply_to_chat_id: if quote {
            chat_id.clone()
        } else {
            String::new()
        },
        ..SendTextRequest::default()
    };
    let guard = Arc::clone(guard);
    let store = Arc::clone(store);
    let events = events.clone();
    tokio::spawn(async move {
        // La pausa natural: una respuesta que sale en el mismo instante que el
        // mensaje delata a la maquina.
        tokio::time::sleep(Duration::from_secs(u64::from(delay_secs.clamp(1, 10)))).await;
        // El usuario pudo apagar el servicio durante la pausa.
        match guard.db().autoreply_config() {
            Ok(current) if !current.enabled => return,
            Ok(_) => {}
            Err(error) => {
                tracing::warn!("la configuracion de respuestas automaticas no se releyo: {error}");
                return;
            }
        }
        match crate::send::send_text(&session, &store, &request).await {
            Ok(row) => {
                let _ = events.send(crate::ingest::message_upserted(&row)).await;
                match crate::send::refresh_chat_pointer(&store, &row.chat_jid) {
                    Ok(chat) => {
                        let _ = events.send(crate::ingest::chat_upserted(chat)).await;
                    }
                    Err(error) => {
                        tracing::warn!("el puntero del chat no se refresco: {error}");
                    }
                }
                tracing::info!(
                    "la respuesta automatica {rule_key} ({rule_name}) salio para {chat_id}"
                );
            }
            Err((code, message, _)) => {
                tracing::warn!(
                    "la respuesta automatica {rule_key} no salio para {chat_id} ({code}): {message}"
                );
            }
        }
    });
    true
}
