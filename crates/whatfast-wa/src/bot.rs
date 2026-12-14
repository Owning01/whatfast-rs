//! Las respuestas enriquecidas de un bot de IA (Meta AI).
//!
//! El mensaje no trae texto en el sobre: el cuerpo y las fotos viven en
//! `richResponseMessage`. El texto sale de sus tramos y las fotos del JSON de
//! la respuesta unificada, que es la misma tarjeta que dibuja el cliente
//! oficial.

use std::path::{Path, PathBuf};

use whatsapp_rust::waproto::whatsapp as wa;

/// Una foto de la respuesta, tal como la anuncia el JSON del bot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Picture {
    /// La direccion del CDN de WhatsApp, firmada por tiempo.
    pub url: String,
    pub width: u32,
    pub height: u32,
    pub mime_type: String,
}

/// Lo que la tarjeta dibuja: el texto y las fotos.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Parts {
    pub text: String,
    pub pictures: Vec<Picture>,
}

/// El texto de la respuesta: los tramos de texto, uno por linea en blanco.
///
/// Es lo que la fila guarda como cuerpo, asi la lista de chats y la busqueda
/// muestran la respuesta y no la etiqueta generica.
pub(crate) fn text(rich: &wa::AIRichResponseMessage) -> String {
    let mut blocks: Vec<String> = Vec::new();
    for submessage in &rich.submessages {
        let block = submessage.message_text.as_deref().unwrap_or("").trim();
        if !block.is_empty() && !blocks.iter().any(|seen| seen == block) {
            blocks.push(block.to_owned());
        }
    }
    if blocks.is_empty()
        && let Some(markdown) = unified_text(rich)
    {
        blocks.push(markdown);
    }
    blocks.join("\n\n")
}

/// La respuesta entera: el texto y las fotos del JSON.
pub(crate) fn parts(rich: &wa::AIRichResponseMessage) -> Parts {
    Parts {
        text: text(rich),
        pictures: pictures(rich),
    }
}

/// Las fotos que el JSON de la respuesta anuncia, sin repetir.
fn pictures(rich: &wa::AIRichResponseMessage) -> Vec<Picture> {
    let Some(json) = unified_json(rich) else {
        return Vec::new();
    };
    let mut pictures: Vec<Picture> = Vec::new();
    collect_pictures(&json, &mut pictures);
    pictures
}

/// El texto del ultimo tramo del JSON, cuando los tramos del sobre vinieron
/// vacios.
fn unified_text(rich: &wa::AIRichResponseMessage) -> Option<String> {
    let json = unified_json(rich)?;
    let mut found: Option<String> = None;
    find_markdown(&json, &mut found);
    found
}

/// El JSON de `unifiedResponse`, que es el modelo de vistas de la tarjeta.
fn unified_json(rich: &wa::AIRichResponseMessage) -> Option<serde_json::Value> {
    let unified = rich.unified_response.as_option()?;
    let data = unified.data.as_deref()?;
    serde_json::from_slice(data).ok()
}

fn find_markdown(value: &serde_json::Value, found: &mut Option<String>) {
    match value {
        serde_json::Value::Object(map) => {
            let is_text = map
                .get("__typename")
                .and_then(|name| name.as_str())
                .is_some_and(|name| name == "GenAIMarkdownTextUXPrimitive");
            if is_text
                && let Some(text) = map.get("text").and_then(|text| text.as_str())
                && !text.trim().is_empty()
            {
                *found = Some(text.trim().to_owned());
            }
            for child in map.values() {
                find_markdown(child, found);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                find_markdown(item, found);
            }
        }
        _ => {}
    }
}

fn collect_pictures(value: &serde_json::Value, pictures: &mut Vec<Picture>) {
    match value {
        serde_json::Value::Object(map) => {
            let is_image = map
                .get("__typename")
                .and_then(|name| name.as_str())
                .is_some_and(|name| name == "GenAIImagePrimitive");
            if is_image
                && let Some(picture) = picture_of(map)
                && !pictures.iter().any(|seen| seen.url == picture.url)
            {
                pictures.push(picture);
            }
            for child in map.values() {
                collect_pictures(child, pictures);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_pictures(item, pictures);
            }
        }
        _ => {}
    }
}

/// La foto de una primitiva: la vista previa, o la imagen entera cuando no
/// hay vista previa.
fn picture_of(map: &serde_json::Map<String, serde_json::Value>) -> Option<Picture> {
    let image = map
        .get("preview_image")
        .or_else(|| map.get("full_image"))?
        .as_object()?;
    let url = image.get("url")?.as_str()?.trim().to_owned();
    if !is_bot_media_url(&url) {
        return None;
    }
    Some(Picture {
        url,
        width: number(image.get("width")),
        height: number(image.get("height")),
        mime_type: image
            .get("mime_type")
            .and_then(|kind| kind.as_str())
            .unwrap_or_default()
            .to_owned(),
    })
}

fn number(value: Option<&serde_json::Value>) -> u32 {
    match value {
        Some(serde_json::Value::Number(number)) => number
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or(0),
        // El JSON de la tarjeta trae los tamanos como texto.
        Some(serde_json::Value::String(text)) => text.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

/// Solo se baja lo que viene del CDN de WhatsApp: una direccion de otro
/// origen en el JSON de un bot es una puerta que no se abre.
pub(crate) fn is_bot_media_url(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    parsed.host_str().is_some_and(|host| {
        let host = host.to_ascii_lowercase();
        host == "whatsapp.net"
            || host.ends_with(".whatsapp.net")
            || host == "fbcdn.net"
            || host.ends_with(".fbcdn.net")
            || host.ends_with(".cdninstagram.com")
    })
}

/// Donde se guarda la foto de una direccion: el nombre es el hash de la
/// direccion entera, asi dos respuestas no se pisan.
pub(crate) fn picture_path(media_dir: &Path, url: &str) -> PathBuf {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in url.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    media_dir.join("bot").join(format!("{hash:016x}.png"))
}

/// El tope de una foto del bot: la vista previa que dibuja el cliente oficial
/// pesa unos cientos de KB.
const MAX_PICTURE_BYTES: u64 = 16 * 1024 * 1024;

/// El plazo de la descarga de una foto.
const PICTURE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// Baja la foto de la direccion que el mensaje anuncio.
///
/// Bloquea: la llama el pool de bloqueo del sidecar, igual que la vista
/// previa de un enlace.
pub(crate) fn download(url: &str) -> Result<Vec<u8>, (String, bool)> {
    if !is_bot_media_url(url) {
        return Err(("the picture is not hosted by WhatsApp".into(), false));
    }
    // El estado se lee aca y no como error de la libreria: un 403 dice
    // "este enlace firmado vencio", que no es lo mismo que un corte de red.
    let config = ureq::config::Config::builder()
        .timeout_global(Some(PICTURE_TIMEOUT))
        .http_status_as_error(false)
        .build();
    let response = ureq::Agent::new_with_config(config)
        .get(url)
        .header("User-Agent", "WhatsApp/2.26")
        .call()
        .map_err(|error| (error.to_string(), true))?;
    let status = response.status();
    if !status.is_success() {
        // Un enlace vencido no se arregla reintentando; un 5xx, si.
        return Err((
            format!("the picture answered {status}"),
            status.is_server_error(),
        ));
    }
    response
        .into_body()
        .into_with_config()
        .limit(MAX_PICTURE_BYTES)
        .read_to_vec()
        .map_err(|error| (error.to_string(), true))
}

/// El mensaje del sobre, cuando es la respuesta de un bot.
pub(crate) fn rich_response(message: &wa::Message) -> Option<&wa::AIRichResponseMessage> {
    message.rich_response_message.as_option()
}
