//! Los enlaces de WhatsApp que abren un chat desde afuera.
//!
//! Un enlace de la web (`https://wa.me/<numero>`) termina en una direccion
//! `whatsapp://` que el sistema entrega al programa que registra el enlace.
//! En Windows el dueño del enlace se guarda por usuario, en
//! `HKCU\Software\Classes`, pero una aplicacion empaquetada (MSIX) que
//! declare el mismo protocolo gana sobre esa clave: por eso lo que decide es
//! la asociacion del usuario, y la aplicacion se registra como una aplicacion
//! de "Programas predeterminados" y se pone primera ella misma.
//!
//! El enlace llega como argumento del proceso. Cuando ya hay una instancia
//! abierta, la segunda deja el enlace en un archivo del perfil y se va: la que
//! corre lo lee en el barrido de cada segundo y abre el chat.

use std::path::PathBuf;

/// El nombre de la aplicacion en "Programas predeterminados".
#[cfg(windows)]
const APP_NAME: &str = "Whatfast";
/// El ProgId que el sistema asocia al enlace `whatsapp://`.
#[cfg(windows)]
const PROG_ID: &str = "whatfast";
/// El protocolo de WhatsApp.
#[cfg(windows)]
const PROTOCOL: &str = "whatsapp";
/// El nombre del archivo donde la segunda instancia deja su enlace.
const PENDING_FILE: &str = "pending-url.txt";
/// El archivo que recuerda que la asociacion del enlace ya es de Whatfast.
#[cfg(windows)]
const ASSOCIATION_FILE: &str = "whatsapp-link.taken";

/// El enlace de WhatsApp de una direccion: el numero y el texto del borrador.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Link {
    /// Los digitos del numero internacional, sin `+`.
    pub phone: String,
    /// El texto que la web queria dejar en el compositor.
    pub text: String,
}

/// El enlace que abrio esta instancia, cuando el sistema la lanzo con el.
static STARTUP_LINK: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Guarda el enlace con el que arranco el proceso para abrirlo cuando la
/// cuenta este conectada y las conversaciones cargadas.
pub(crate) fn remember_startup(raw: &str) {
    if let Ok(mut slot) = STARTUP_LINK.lock() {
        *slot = Some(raw.to_owned());
    }
}

/// Toma el enlace que espera, una sola vez: primero el del arranque y despues
/// el que dejo una segunda instancia.
pub(crate) fn take_pending() -> Option<String> {
    if let Some(raw) = STARTUP_LINK.lock().ok().and_then(|mut slot| slot.take()) {
        return Some(raw);
    }
    let path = pending_path();
    let raw = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    let raw = raw.trim().to_owned();
    if raw.is_empty() { None } else { Some(raw) }
}

/// Deja un enlace para la instancia que ya corre.
///
/// El archivo se escribe aparte y se renombra, asi la instancia que lo lee
/// nunca ve medio enlace. Dos enlaces seguidos dejan el ultimo: abrir dos
/// conversaciones de un golpe no es lo que pidio el usuario.
pub(crate) fn queue(raw: &str) {
    if raw.trim().is_empty() {
        return;
    }
    let path = pending_path();
    let temporary = path.with_extension("txt.part");
    if std::fs::write(&temporary, raw.trim()).is_err() {
        return;
    }
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::rename(&temporary, &path);
}

/// El archivo del enlace pendiente, dentro del perfil del usuario.
fn pending_path() -> PathBuf {
    whatfast_model::paths::data_dir().join(PENDING_FILE)
}

/// El enlace de WhatsApp de los argumentos del proceso.
///
/// El sistema pasa la direccion como un argumento mas; tambien se acepta la
/// forma `--url <direccion>` para probar a mano.
pub(crate) fn url_from_args() -> Option<String> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let Some(index) = arguments.iter().position(|argument| argument == "--url") {
        return arguments
            .get(index + 1)
            .filter(|value| parse(value).is_some())
            .cloned();
    }
    arguments
        .iter()
        .find(|argument| parse(argument).is_some())
        .cloned()
}

/// Lee el enlace de WhatsApp de una direccion.
///
/// Acepta las formas que la web usa: `whatsapp://send` y `whatsapp://chat`
/// con `phone` y `text`, y `wa.me`, `api.whatsapp.com` o
/// `web.whatsapp.com` con el numero en la ruta o en `phone`.
pub(crate) fn parse(raw: &str) -> Option<Link> {
    let raw = raw.trim();
    let (scheme, rest) = raw.split_once("://")?;
    match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" => parse_web(rest),
        "whatsapp" | "whatsapp-desktop" => parse_scheme(rest),
        _ => None,
    }
}

/// The link of a web address: the number travels in the path or in `phone`.
fn parse_web(rest: &str) -> Option<Link> {
    let (host, path_and_query) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    let host = host.to_ascii_lowercase();
    let supported = matches!(
        host.as_str(),
        "wa.me" | "api.whatsapp.com" | "web.whatsapp.com" | "www.whatsapp.com"
    );
    if !supported {
        return None;
    }
    let (path, query) = match path_and_query.split_once('?') {
        Some((path, query)) => (path, query),
        None => (path_and_query, ""),
    };
    // El primer tramo de la ruta es el numero (`wa.me/54911...`) o el verbo
    // de la pagina (`/send`), y en ese caso el numero viene en la consulta.
    let mut phone = path
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or_default()
        .to_owned();
    let mut text = String::new();
    for (key, value) in pairs(query) {
        match key {
            "phone" => phone = value,
            "text" => text = value,
            _ => {}
        }
    }
    Some(Link {
        phone: digits(&phone)?,
        text,
    })
}

/// The link of a `whatsapp://` address: the number travels in the query.
fn parse_scheme(rest: &str) -> Option<Link> {
    let rest = rest.trim_end_matches('/');
    let query = match rest.split_once('?') {
        Some((_, query)) => query,
        // `whatsapp://5491122334455`: el numero solo.
        None => rest,
    };
    let mut phone = String::new();
    let mut text = String::new();
    for (key, value) in pairs(query) {
        match key {
            "phone" | "abid" => phone = value,
            "text" => text = value,
            _ => {}
        }
    }
    // Sin claves, la consulta es el numero.
    if phone.is_empty() && !query.contains('=') {
        phone = percent_decode(query);
    }
    Some(Link {
        phone: digits(&phone)?,
        text,
    })
}

/// The decoded key and value of every pair of a query, in order.
fn pairs(query: &str) -> Vec<(&str, String)> {
    let mut out = Vec::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = match pair.split_once('=') {
            Some((key, value)) => (key, value),
            None => (pair, ""),
        };
        out.push((key, percent_decode(value)));
    }
    out
}

/// The digits of a phone number, without the `+` of the international form.
fn digits(text: &str) -> Option<String> {
    let phone: String = text
        .chars()
        .filter(|character| character.is_ascii_digit())
        .collect();
    if phone.len() < 5 {
        return None;
    }
    Some(phone)
}

/// Decodes the escapes of a query value (`%20`, `+`).
fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                let high = (bytes[index + 1] as char).to_digit(16);
                let low = (bytes[index + 2] as char).to_digit(16);
                match (high, low) {
                    (Some(high), Some(low)) => {
                        out.push((high * 16 + low) as u8);
                        index += 3;
                    }
                    _ => {
                        out.push(b'%');
                        index += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Escribe un valor de texto en el registro del usuario, creando la clave
/// cuando falta.
#[cfg(windows)]
fn registry_write(key: &str, name: Option<&str>, data: &str) -> bool {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegSetValueExW,
    };

    let key: Vec<u16> = key.encode_utf16().chain(std::iter::once(0)).collect();
    let name: Option<Vec<u16>> =
        name.map(|name| name.encode_utf16().chain(std::iter::once(0)).collect());
    let data: Vec<u16> = data.encode_utf16().chain(std::iter::once(0)).collect();
    let mut handle: windows_sys::Win32::System::Registry::HKEY = std::ptr::null_mut();
    // SAFETY: los tres textos terminan en cero y el identificador se cierra
    // antes de salir.
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            0,
            std::ptr::null(),
            0,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut handle,
            std::ptr::null_mut(),
        )
    };
    if status != ERROR_SUCCESS {
        return false;
    }
    let status = unsafe {
        RegSetValueExW(
            handle,
            name.as_ref().map_or(std::ptr::null(), |name| name.as_ptr()),
            0,
            REG_SZ,
            data.as_ptr().cast(),
            (data.len() * std::mem::size_of::<u16>()) as u32,
        )
    };
    // SAFETY: el identificador salio de una creacion que devolvio exito.
    unsafe {
        RegCloseKey(handle);
    }
    status == ERROR_SUCCESS
}

/// Lee un valor de texto del registro del usuario; vacio cuando la clave o el
/// valor no estan.
#[cfg(windows)]
fn registry_read(key: &str, name: Option<&str>) -> String {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, KEY_QUERY_VALUE, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
    };

    let key: Vec<u16> = key.encode_utf16().chain(std::iter::once(0)).collect();
    let name: Option<Vec<u16>> =
        name.map(|name| name.encode_utf16().chain(std::iter::once(0)).collect());
    let mut handle: windows_sys::Win32::System::Registry::HKEY = std::ptr::null_mut();
    // SAFETY: la clave termina en cero y el identificador se cierra antes de
    // salir.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut handle,
        )
    };
    if status != ERROR_SUCCESS {
        return String::new();
    }
    let mut size = 0u32;
    let status = unsafe {
        RegQueryValueExW(
            handle,
            name.as_ref().map_or(std::ptr::null(), |name| name.as_ptr()),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS || size == 0 {
        // SAFETY: el identificador salio de una apertura que devolvio exito.
        unsafe {
            RegCloseKey(handle);
        }
        return String::new();
    }
    let mut buffer = vec![0u8; size as usize];
    let status = unsafe {
        RegQueryValueExW(
            handle,
            name.as_ref().map_or(std::ptr::null(), |name| name.as_ptr()),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            buffer.as_mut_ptr(),
            &mut size,
        )
    };
    // SAFETY: el identificador salio de una apertura que devolvio exito.
    unsafe {
        RegCloseKey(handle);
    }
    if status != ERROR_SUCCESS {
        return String::new();
    }
    // El valor es una cadena de UTF-16: cada par de bytes es una unidad, y la
    // que vale cero cierra el texto.
    let units: Vec<u16> = buffer
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_ne_bytes(*pair))
        .take_while(|unit| *unit != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// Registers Whatfast as the application of the `whatsapp://` addresses.
///
/// Two things are written under the current user, so no administrator rights
/// are needed: the handler of the address, which points at the executable of
/// this run (an update that moves the program rewrites it on the next start),
/// and the entry of the app in the default programs list, which is what lets
/// the system hand it the link.
#[cfg(windows)]
pub(crate) fn register_scheme() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let exe = exe.to_string_lossy().into_owned();
    let command = format!("\"{exe}\" \"%1\"");
    // El ProgId del enlace y el nombre clasico del protocolo: el segundo
    // queda como candidato si la aplicacion de WhatsApp no esta instalada.
    for key in [
        format!("Software\\Classes\\{PROG_ID}"),
        format!("Software\\Classes\\{PROTOCOL}"),
    ] {
        if registry_read(&format!("{key}\\shell\\open\\command"), None) == command {
            continue;
        }
        registry_write(&key, None, "URL:WhatsApp protocol");
        registry_write(&key, Some("URL Protocol"), "");
        registry_write(&format!("{key}\\DefaultIcon"), None, &format!("{exe},0"));
        registry_write(&format!("{key}\\shell\\open\\command"), None, &command);
    }
    // La ficha de la aplicacion en "Programas predeterminados": sin esto el
    // sistema no la ofrece para el enlace y no se la puede poner primera.
    let capabilities = format!("Software\\{APP_NAME}\\Capabilities");
    registry_write(&capabilities, Some("ApplicationName"), APP_NAME);
    registry_write(
        &capabilities,
        Some("ApplicationDescription"),
        "Los mensajes de WhatsApp en una ventana nativa.",
    );
    registry_write(
        &format!("{capabilities}\\URLAssociations"),
        Some(PROTOCOL),
        PROG_ID,
    );
    registry_write(
        "Software\\RegisteredApplications",
        Some(APP_NAME),
        &capabilities,
    );
    // La lista de programas con los que se puede abrir el enlace: es la que
    // muestra el sistema cuando el usuario elige a mano.
    registry_write(
        &format!("Software\\Classes\\{PROTOCOL}\\OpenWithProgids"),
        Some(PROG_ID),
        "",
    );
    // La asociacion se toma una sola vez: si el usuario despues elige otra
    // aplicacion, la eleccion es suya y no se le pisa en cada arranque.
    if link_is_ours() {
        return;
    }
    let marker = whatfast_model::paths::data_dir().join(ASSOCIATION_FILE);
    if marker.exists() {
        return;
    }
    take_association();
    if link_is_ours() {
        let _ = std::fs::write(&marker, APP_NAME);
    }
}

/// Si el sistema entrega el enlace `whatsapp://` a esta aplicacion.
///
/// La eleccion vive en `UrlAssociations\whatsapp\UserChoice`, y solo existe
/// cuando el usuario la eligio (o cuando no hay otra aplicacion que lo pida):
/// una aplicacion empaquetada que declare el protocolo gana sobre la clave
/// clasica, asi que esa clave sola no dice nada.
#[cfg(windows)]
fn link_is_ours() -> bool {
    registry_read(
        "Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\whatsapp\\UserChoice",
        Some("ProgId"),
    )
    .eq_ignore_ascii_case(PROG_ID)
}

/// Pone a Whatfast primera en la asociacion del enlace, cuando todavia no lo
/// es.
///
/// La clave del registro no alcanza mientras otra aplicacion empaquetada
/// declare el mismo protocolo: lo que manda es la asociacion del usuario, y
/// es la que escribe la interfaz de "Programas predeterminados".
#[cfg(windows)]
fn take_association() {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::Win32::UI::Shell::{
        AL_EFFECTIVE, AT_URLPROTOCOL, ApplicationAssociationRegistration,
        IApplicationAssociationRegistration,
    };
    use windows::core::HSTRING;

    let app = HSTRING::from(APP_NAME);
    let protocol = HSTRING::from(PROTOCOL);
    // SAFETY: la instancia vive mientras dure la funcion y los textos son
    // cadenas propias; el apartamento es el de la ventana.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(registration) = CoCreateInstance::<_, IApplicationAssociationRegistration>(
            &ApplicationAssociationRegistration,
            None,
            CLSCTX_INPROC_SERVER,
        ) else {
            return;
        };
        let is_default = registration
            .QueryAppIsDefault(&protocol, AT_URLPROTOCOL, AL_EFFECTIVE, &app)
            .is_ok_and(|value| value.as_bool());
        if is_default {
            return;
        }
        // Una aplicacion empaquetada que declare el protocolo gana sobre esta
        // llamada: Windows se queda con ella y el usuario la cambia en
        // Configuracion. La llamada queda para las maquinas sin ella.
        if let Err(error) = registration.SetAppAsDefault(&app, &protocol, AT_URLPROTOCOL) {
            eprintln!("whatsapp link: the association could not be taken: {error}");
        }
    }
}

/// Registers Whatfast as the application of the `whatsapp://` addresses in
/// the desktop entry of the current user.
#[cfg(target_os = "linux")]
pub(crate) fn register_scheme() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let dir = PathBuf::from(home).join(".local/share/applications");
    let _ = std::fs::create_dir_all(&dir);
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Whatfast\nExec={} %u\nMimeType=x-scheme-handler/whatsapp;\nNoDisplay=true\n",
        exe.to_string_lossy()
    );
    let path = dir.join("whatfast.desktop");
    if std::fs::read_to_string(&path).is_ok_and(|current| current == entry) {
        return;
    }
    let _ = std::fs::write(path, entry);
}

/// macOS registers the schemes in the `Info.plist` of the signed bundle.
#[cfg(not(any(windows, target_os = "linux")))]
pub(crate) fn register_scheme() {}
