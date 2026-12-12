//! Las llamadas en el hilo: el aviso que WhatsApp deja cuando una llamada
//! entra, sale o se pierde.
//!
//! WhatsApp Web dibuja este mensaje como una fila con el auricular (o la
//! camara) a la izquierda, el resultado de la llamada en texto y la duracion
//! debajo; la perdida va en rojo. El sidecar manda el hecho como un texto en
//! ingles ("Missed call", "Video call (1m5s)"): aca se lee ese texto y se
//! vuelve a escribir en el idioma de la aplicacion.
//!
//! El texto de la burbuja sale de este modulo tanto en la vista como en la
//! medida de los mensajes, asi la etiqueta traducida ocupa el mismo lugar en
//! las dos y la fila siguiente no se pinta encima.

use whatfast_i18n as i18n;
use whatfast_protocol as proto;

/// Los comienzos con los que el sidecar escribe un aviso de llamada. Son
/// los del Go original: el texto del mensaje, sin campo aparte.
const CALL_LOG_PREFIXES: [&str; 4] = [
    "\u{1F4DE} Call",
    "\u{1F4F9} Video call",
    "Missed call",
    "Missed video call",
];

/// Lo que dice un aviso de llamada.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CallLog {
    /// La llamada fue con video.
    pub video: bool,
    /// Nadie atendio: WhatsApp la pinta en rojo.
    pub missed: bool,
    /// El que llamo corto antes de que atendieran.
    pub declined: bool,
    /// La duracion en segundos, cuando la llamada se atendio.
    pub seconds: u64,
}

impl CallLog {
    /// El aviso de una llamada, cuando el mensaje es uno.
    pub(crate) fn of(message: &proto::Message) -> Option<Self> {
        let Some(proto::message::Content::Text(text)) = message.content.as_ref() else {
            return None;
        };
        let raw = text.text.as_str();
        // Un mensaje propio del usuario que empiece igual tambien cae aca: es
        // el mismo precio que paga WhatsApp Web con el texto del aviso.
        if !CALL_LOG_PREFIXES
            .iter()
            .any(|prefix| raw.starts_with(prefix))
        {
            return None;
        }
        let lowered = raw.to_ascii_lowercase();
        Some(Self {
            video: lowered.contains("video"),
            missed: lowered.contains("missed"),
            declined: lowered.contains("declined"),
            seconds: duration_seconds(raw),
        })
    }

    /// El texto de la fila, en el idioma de la aplicacion.
    pub(crate) fn label(&self) -> String {
        let mut label = match (self.missed, self.video) {
            (true, true) => i18n::t("Missed video call").to_string(),
            (true, false) => i18n::t("Missed call").to_string(),
            (false, true) => i18n::t("Video call").to_string(),
            (false, false) => i18n::t("Call").to_string(),
        };
        if self.declined {
            label.push_str(" (");
            label.push_str(i18n::t("Declined"));
            label.push(')');
        }
        if self.seconds > 0 {
            label.push_str(" · ");
            label.push_str(&clock(self.seconds));
        }
        label
    }
}

/// El texto de la burbuja de un aviso de llamada, cuando el mensaje es uno.
pub(crate) fn bubble_label(message: &proto::Message) -> Option<String> {
    CallLog::of(message).map(|log| log.label())
}

/// La duracion en segundos de un aviso del sidecar ("1m5s", "45s", "1h2m3s").
fn duration_seconds(raw: &str) -> u64 {
    let Some(open) = raw.rfind('(') else {
        return 0;
    };
    let Some(close) = raw[open..].find(')').map(|offset| open + offset) else {
        return 0;
    };
    let inner = &raw[open + 1..close];
    let mut total = 0u64;
    let mut digits = String::new();
    for character in inner.chars() {
        if character.is_ascii_digit() {
            digits.push(character);
            continue;
        }
        let value = digits.parse::<u64>().unwrap_or(0);
        digits.clear();
        total += match character {
            'h' => value * 3600,
            'm' => value * 60,
            's' => value,
            _ => 0,
        };
    }
    // "1:05" tambien se acepta, por si el sidecar cambia el formato.
    if total == 0 && digits.is_empty() && inner.contains(':') {
        let mut parts = inner
            .split(':')
            .filter_map(|part| part.trim().parse::<u64>().ok());
        if let (Some(first), Some(last)) = (parts.next(), parts.next()) {
            total = first * 60 + last;
        }
    }
    total
}

/// Una duracion como la escribe WhatsApp: "1:05", "0:45", "1:02:03".
fn clock(seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let seconds = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}
