//! Las cuentas de WhatsApp de este equipo.
//!
//! Un perfil es una cuenta aparte: la configuracion en
//! `%APPDATA%\whatfast\profiles\<nombre>`, la base y la sesion vinculada en
//! `%LOCALAPPDATA%\whatfast\profiles\<nombre>`. Dos ventanas con perfiles
//! distintos tienen dos sidecars y dos sesiones, cada una con su numero.
//!
//! Esta pieza solo describe y abre cuentas: no toca la sesion ni la base.

use std::path::PathBuf;

use whatfast_model::paths;
use whatfast_model::settings;

/// El nombre que la interfaz le da a la cuenta sin perfil.
pub(crate) const DEFAULT_PROFILE: &str = "Default";

/// Una cuenta que existe en el disco.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Profile {
    /// El nombre que toma `--profile`; `None` para la cuenta sin perfil.
    pub(crate) name: Option<String>,
    /// Si esta ventana es esa cuenta.
    pub(crate) active: bool,
    /// Si la cuenta ya vinculo un telefono (`session.db` con contenido).
    pub(crate) linked: bool,
    /// Si otra ventana tiene abierta esta cuenta ahora mismo.
    pub(crate) running: bool,
}

impl Profile {
    /// El nombre para mostrar: el de la cuenta o el de la cuenta principal.
    pub(crate) fn display(&self) -> &str {
        self.name.as_deref().unwrap_or(DEFAULT_PROFILE)
    }

    /// El nombre que se pasa al ejecutable; `None` es la cuenta principal.
    pub(crate) fn target(&self) -> Option<&str> {
        self.name.as_deref()
    }
}

/// La cuenta de este proceso, si tiene una.
pub(crate) fn active_name() -> Option<String> {
    std::env::var(paths::PROFILE_VARIABLE)
        .ok()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
}

/// El titulo de la ventana: dos cuentas abiertas no se confunden en Alt-Tab.
pub(crate) fn window_title() -> String {
    match active_name() {
        Some(name) => format!("Whatfast \u{2014} {name}"),
        None => "Whatfast".to_string(),
    }
}

/// Si el nombre sirve como carpeta de un perfil.
///
/// Sin separadores y sin puntos: el nombre se une a la raiz del perfil, y un
/// `..` sacaria la cuenta de su carpeta.
pub(crate) fn valid_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty()
        && name.chars().count() <= 40
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.ends_with(' ')
        && name.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, ' ' | '-' | '_')
        })
}

/// La carpeta de configuracion de una cuenta.
pub(crate) fn config_folder(name: &str) -> PathBuf {
    paths::profiles_folder(&paths::config_root()).join(name)
}

/// La carpeta de datos de una cuenta.
pub(crate) fn data_folder(name: &str) -> PathBuf {
    paths::profiles_folder(&paths::data_root()).join(name)
}

/// Si la cuenta ya tiene una sesion vinculada.
fn linked(name: Option<&str>) -> bool {
    let folder = match name {
        Some(name) => data_folder(name),
        None => paths::data_root(),
    };
    std::fs::metadata(folder.join("session.db")).is_ok_and(|metadata| metadata.len() > 0)
}

/// Las cuentas del disco, la principal primero.
///
/// Se miran las dos raices porque la configuracion y los datos viven en
/// carpetas distintas; un perfil que solo tiene una de las dos igual existe.
pub(crate) fn list() -> Vec<Profile> {
    let active = active_name();
    let mut names: Vec<String> = Vec::new();
    for root in [paths::config_root(), paths::data_root()] {
        let Ok(entries) = std::fs::read_dir(paths::profiles_folder(&root)) else {
            continue;
        };
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if valid_name(&name) && !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names.sort_by_key(|name| name.to_lowercase());

    let mut list = Vec::with_capacity(names.len() + 1);
    list.push(Profile {
        name: None,
        active: active.is_none(),
        linked: linked(None),
        running: crate::instance::is_running(&paths::data_root()),
    });
    for name in names {
        list.push(Profile {
            active: active.as_deref() == Some(name.as_str()),
            linked: linked(Some(&name)),
            running: crate::instance::is_running(&data_folder(&name)),
            name: Some(name),
        });
    }
    list
}

/// El nombre libre siguiente de una cuenta nueva: `Cuenta 2`, `Cuenta 3`...
pub(crate) fn next_name(existing: &[Profile]) -> String {
    for number in 2.. {
        let candidate = format!("Cuenta {number}");
        if !existing
            .iter()
            .any(|profile| profile.display().eq_ignore_ascii_case(candidate.as_str()))
            && !config_folder(&candidate).exists()
            && !data_folder(&candidate).exists()
        {
            return candidate;
        }
    }
    "Cuenta".to_string()
}

/// Crea la carpeta de una cuenta y hereda los ajustes de la cuenta actual.
///
/// El PIN no se copia: el bloqueo es de cada perfil, y la cuenta nueva no
/// tiene por que abrirse con el PIN de la otra.
pub(crate) fn create(name: &str) -> std::io::Result<()> {
    let name = name.trim();
    if !valid_name(name) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the name of the account is not valid",
        ));
    }
    let config = config_folder(name);
    if config.exists() || data_folder(name).exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "the account already exists",
        ));
    }
    std::fs::create_dir_all(&config)?;
    std::fs::create_dir_all(data_folder(name))?;
    let mut inherited = settings::load();
    inherited.app_lock_salt.clear();
    inherited.app_lock_hash.clear();
    inherited.auto_lock_minutes = 0;
    let result = settings::save_to(&config.join("settings.json"), &inherited);
    if let Err(error) = &result {
        // Una cuenta sin ajustes igual sirve: los ajustes se escriben al
        // primer cambio. No dejamos carpetas vacias si no se pudo escribir.
        let _ = std::fs::remove_dir_all(&config);
        let _ = std::fs::remove_dir_all(data_folder(name));
        return Err(std::io::Error::new(error.kind(), error.to_string()));
    }
    Ok(())
}

/// Abre una cuenta en una ventana propia.
///
/// La instancia nueva toma el lock de su propio perfil: la ventana actual
/// sigue abierta con su sesion.
pub(crate) fn open(name: Option<&str>) -> std::io::Result<()> {
    let executable = std::env::current_exe()?;
    let mut command = std::process::Command::new(executable);
    match name {
        Some(name) => {
            command.arg("--profile").arg(name);
        }
        None => {
            command.arg("--profile-default");
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    command.spawn().map(|_| ())
}

/// Lee `--profile` antes de cualquier carpeta del perfil.
///
/// Se llama al principio del arranque, cuando el proceso todavia no abrio
/// hilos: cambiar el entorno despues seria una carrera con los demas.
pub(crate) fn apply_arguments() {
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--profile" => {
                let Some(name) = arguments.next() else {
                    break;
                };
                let name = name.trim();
                if valid_name(name) {
                    // SAFETY: el proceso es de un solo hilo en este punto.
                    unsafe { std::env::set_var(paths::PROFILE_VARIABLE, name) };
                }
            }
            "--profile-default" => {
                // SAFETY: el proceso es de un solo hilo en este punto.
                unsafe { std::env::remove_var(paths::PROFILE_VARIABLE) };
            }
            _ => {}
        }
    }
}
