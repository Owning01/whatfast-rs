//! Los estados: la ventana de 24 horas y la identidad de quien publica.

use super::*;

/// WhatsApp expires a status after 24 hours; the list only shows that window.
pub(crate) const STATUS_WINDOW_MS: i64 = 24 * 60 * 60 * 1000;

/// Statuses older than 2 days are permanently deleted from the local database
/// and their cached media files are removed from disk.
pub(crate) const STATUS_RETENTION_MS: i64 = 2 * 24 * 60 * 60 * 1000;

/// The name and the phone number one status author is shown with.
///
/// port: `preferredContactName` of the Go: the saved name of the contact, then
/// its business name, then the push name it chose, then its phone number, and
/// the digits of the jid when the store knows nothing about the author. The
/// status senders arrive as `@lid`, so the store row is the only source of a
/// human name and the plain row of the message carries none.
pub(crate) fn status_identity(
    store: &Store,
    session: Option<&Session>,
    sender_jid: &str,
) -> (String, String) {
    let contact = store.contact(sender_jid).ok().flatten();
    let (mut name, mut phone) = match contact {
        Some((contact_name, push_name, business_name, phone_number)) => {
            let name = [contact_name, business_name, push_name, phone_number.clone()]
                .into_iter()
                .find(|candidate| !candidate.trim().is_empty())
                .unwrap_or_default();
            (name, phone_number)
        }
        None => (String::new(), String::new()),
    };
    if name.is_empty()
        && let Some(session) = session
        && let Some((id_name, id_phone)) = session.identity.lookup_name(sender_jid)
    {
        name = id_name;
        if phone.is_empty() {
            phone = id_phone;
        }
    }
    let digits = crate::wire::phone_digits(sender_jid);
    let name = if name.is_empty() {
        // The number stands for the sender, written the way WhatsApp writes
        // it: the digits of the jid alone were a run of thirteen digits.
        whatfast_core::phone::format(&digits)
    } else {
        name
    };
    let phone = if phone.is_empty() { digits } else { phone };
    (name, phone)
}
