//! El estado de lectura de los chats y la validacion de la respuesta citada.

use super::*;

impl Server {
    /// Sends the read receipts for the unread rows the desktop acknowledged,
    /// grouped by transport chat and author like the Go `MarkRead`, and marks
    /// exactly those rows read.
    /// Apaga el contador de la conversacion en los otros dispositivos.
    ///
    /// El recibo de leido avisa al autor del mensaje; esta mutacion de app
    /// state es la que sincroniza el estado de la conversacion entre los
    /// dispositivos vinculados. Sin ella la ventana marcaba leido y el
    /// telefono seguia mostrando el chat sin leer.
    ///
    /// El rango de mensajes queda vacio a proposito: la API lo admite cuando
    /// el cliente no tiene la base completa, y el contador es lo unico que
    /// esta llamada mueve.
    pub(crate) fn sync_chat_read(&self, session: &Session, transport: &str) {
        let Ok(chat) = transport.parse::<whatsapp_rust::Jid>() else {
            return;
        };
        let client = session.client.clone();
        tokio::spawn(async move {
            if let Err(error) = client
                .chat_actions()
                .mark_chat_as_read(&chat, true, None)
                .await
            {
                tracing::warn!("WhatsApp mark_chat_as_read failed: {error}");
            }
        });
    }

    pub(crate) fn sync_chat_clear(
        &self,
        session: &Session,
        transport: &str,
        delete_starred: bool,
        delete_media: bool,
    ) {
        let Ok(chat) = transport.parse::<whatsapp_rust::Jid>() else {
            return;
        };
        let client = session.client.clone();
        tokio::spawn(async move {
            if let Err(error) = client
                .chat_actions()
                .clear_chat(&chat, delete_starred, delete_media, None)
                .await
            {
                tracing::warn!("WhatsApp clear_chat failed: {error}");
            }
        });
    }

    pub(crate) fn sync_chat_delete(&self, session: &Session, transport: &str, delete_media: bool) {
        let Ok(chat) = transport.parse::<whatsapp_rust::Jid>() else {
            return;
        };
        let client = session.client.clone();
        tokio::spawn(async move {
            if let Err(error) = client
                .chat_actions()
                .delete_chat(&chat, delete_media, None)
                .await
            {
                tracing::warn!("WhatsApp delete_chat failed: {error}");
            }
        });
    }

    pub(crate) async fn mark_read_rows(
        &self,
        session: &Session,
        chat_id: &str,
        rows: Vec<crate::db::UnreadRow>,
    ) -> Result<(), Failure> {
        if rows.is_empty() {
            // No flagged row, but the cached counter may still say unread:
            // recompute it so a drifted badge heals on open.
            self.store.mark_read_ids(chat_id, &[])?;
            return Ok(());
        }
        let mut groups: Vec<(String, String, Vec<String>)> = Vec::new();
        for row in &rows {
            match groups
                .iter_mut()
                .find(|group| group.0 == row.transport_jid && group.1 == row.sender_jid)
            {
                Some(group) => group.2.push(row.id.clone()),
                None => groups.push((
                    row.transport_jid.clone(),
                    row.sender_jid.clone(),
                    vec![row.id.clone()],
                )),
            }
        }
        for (transport, sender, ids) in groups {
            let Ok(chat) = transport.parse::<whatsapp_rust::Jid>() else {
                return Err(Failure::fatal(
                    "invalid_argument",
                    format!("not a WhatsApp JID: {transport}"),
                ));
            };
            let sender_jid = super::groups::receipt_participant(&transport, &sender);
            let raw: Vec<String> = rows
                .iter()
                .filter(|row| row.transport_jid == transport && row.sender_jid == sender)
                .map(|row| row.id.clone())
                .collect();
            let _ = self.store.mark_read_ids(chat_id, &raw);
            // La confirmacion de leido es una llamada a la red: va en su
            // propia tarea para que el pedido conteste en cuanto la base
            // quedo marcada. El bucle atiende un pedido por vez, y una
            // llamada lenta deja a la ventana esperando por todo lo demas.
            let client = session.client.clone();
            tokio::spawn(async move {
                let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
                if let Err(error) = client.mark_as_read(&chat, sender_jid.as_ref(), &ids).await {
                    tracing::warn!("WhatsApp mark_as_read network call failed: {error}");
                }
            });
        }
        Ok(())
    }

    /// The Go `validateReplyTarget`: a reply chat without its message is a
    /// bug, and a message that is not stored cannot be quoted.
    pub(crate) fn validate_reply_target(
        &self,
        chat_id: &str,
        reply_chat_id: &str,
        reply_message_id: &str,
    ) -> Result<(), Failure> {
        if reply_message_id.is_empty() {
            if !reply_chat_id.is_empty() {
                return Err(Failure::fatal(
                    "invalid_argument",
                    "reply_to_chat_id requires reply_to_message_id",
                ));
            }
            return Ok(());
        }
        let reply_chat = if reply_chat_id.is_empty() {
            chat_id
        } else {
            reply_chat_id
        };
        match self.store.message(reply_chat, reply_message_id) {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(Failure::fatal(
                "invalid_argument",
                "reply target was not found in this chat",
            )),
            Err(error) => Err(Failure::from(error)),
        }
    }
}
