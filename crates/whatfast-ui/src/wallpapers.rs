//! Los fondos de chat que vienen con la aplicacion.
//!
//! Las imagenes se generan con Google Flow y se entregan en `assets/wallpapers`.
//! Se copian al perfil la primera vez que se abre la galeria: el ajuste
//! guarda una ruta relativa al perfil, igual que con un fondo elegido a mano,
//! y mover la aplicacion no rompe la imagen.

use std::path::PathBuf;

use whatfast_model::paths::config_dir;

/// Un fondo de la galeria. `name` es la clave del traductor.
pub(crate) struct Wallpaper {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    bytes: &'static [u8],
}

pub(crate) static WALLPAPERS: &[Wallpaper] = &[
    Wallpaper {
        id: "night-paper",
        name: "Starry night",
        bytes: include_bytes!("../assets/wallpapers/01-night-paper.jpg"),
    },
    Wallpaper {
        id: "desert-dunes",
        name: "Desert dunes",
        bytes: include_bytes!("../assets/wallpapers/02-desert-dunes.jpg"),
    },
    Wallpaper {
        id: "botanical",
        name: "Deep forest",
        bytes: include_bytes!("../assets/wallpapers/03-botanical.jpg"),
    },
    Wallpaper {
        id: "watercolor",
        name: "Soft watercolor",
        bytes: include_bytes!("../assets/wallpapers/04-watercolor.jpg"),
    },
    Wallpaper {
        id: "neon-rain",
        name: "Neon rain",
        bytes: include_bytes!("../assets/wallpapers/05-neon-rain.jpg"),
    },
    Wallpaper {
        id: "ocean",
        name: "Calm ocean",
        bytes: include_bytes!("../assets/wallpapers/06-ocean.jpg"),
    },
    Wallpaper {
        id: "sakura",
        name: "Cherry blossoms",
        bytes: include_bytes!("../assets/wallpapers/07-sakura.jpg"),
    },
    Wallpaper {
        id: "tiles",
        name: "Tile pattern",
        bytes: include_bytes!("../assets/wallpapers/08-tiles.jpg"),
    },
    Wallpaper {
        id: "misty-mountains",
        name: "Misty mountains",
        bytes: include_bytes!("../assets/wallpapers/09-misty-mountains.jpg"),
    },
    Wallpaper {
        id: "coffee-bokeh",
        name: "Coffee lights",
        bytes: include_bytes!("../assets/wallpapers/10-coffee-bokeh.jpg"),
    },
];

static INSTALLED: std::sync::OnceLock<()> = std::sync::OnceLock::new();

/// El nombre relativo al perfil con el que se guarda un fondo de la galeria.
pub(crate) fn relative_path(id: &str) -> String {
    format!("wallpapers/gallery-{id}.jpg")
}

/// El archivo del fondo dentro del perfil.
pub(crate) fn installed_path(id: &str) -> PathBuf {
    config_dir().join(relative_path(id))
}

/// Copia los fondos al perfil una sola vez por proceso.
///
/// La galeria y el render piden la misma ruta. Si el archivo ya esta, no se
/// toca: un fondo elegido por el usuario nunca se sobrescribe.
pub(crate) fn ensure_installed() {
    INSTALLED.get_or_init(|| {
        let directory = config_dir().join("wallpapers");
        if std::fs::create_dir_all(&directory).is_err() {
            return;
        }
        for wallpaper in WALLPAPERS {
            let path = directory.join(format!("gallery-{}.jpg", wallpaper.id));
            if !path.is_file() {
                let _ = std::fs::write(path, wallpaper.bytes);
            }
        }
    });
}

/// Busca un fondo de la galeria por su identificador.
pub(crate) fn by_id(id: &str) -> Option<&'static Wallpaper> {
    WALLPAPERS.iter().find(|wallpaper| wallpaper.id == id)
}
