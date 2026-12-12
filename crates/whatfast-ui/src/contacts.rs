//! Las vCards que la aplicacion escribe: la tarjeta de un contacto que se
//! comparte.
//!
//! WhatsApp Web manda el mismo formato que la agenda: `FN` con el nombre y
//! `TEL` con el numero, que lleva el identificador de WhatsApp (`waid`) para
//! que el receptor abra la conversacion y agregue el contacto sin adivinar
//! el formato del telefono.

use whatfast_core::phone;

/// La vCard de un contacto, con el numero internacional sin signos.
pub(crate) fn vcard(name: &str, digits: &str) -> String {
    let digits: String = digits
        .chars()
        .filter(|character| character.is_ascii_digit())
        .collect();
    let formatted = phone::format(&digits);
    let name = name.trim();
    // El `N` de la vCard va con los apellidos primero; el nombre completo en
    // el campo de la familia es lo que hacen los clientes cuando no saben
    // partirlo, y WhatsApp lo muestra igual.
    format!(
        "BEGIN:VCARD\nVERSION:3.0\nFN:{name}\nN:{name};;;;\nTEL;type=CELL;type=VOICE;waid={digits}:{formatted}\nEND:VCARD"
    )
}
