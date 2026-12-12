//! Los recursos que viajan dentro del ejecutable de Whatfast.
//!
//! Dos familias, y ninguna toca GPUI:
//!
//! - La fuente de los emojis de Google (Noto Color Emoji), el dibujo que usa
//!   WhatsApp en Android. Viaja incrustada porque los emojis del sistema son
//!   otro dibujo: el mismo smile no es el de la chat.
//! - Los fondos de la galeria del chat. Se copian al perfil la primera vez
//!   que se abre la galeria, y el ajuste guarda una ruta relativa al perfil,
//!   asi mover la aplicacion no rompe la imagen.
//!
//! El crate entrega bytes y rutas: la interfaz decide como los pinta y en que
//! sistema de texto los registra.

/// La fuente de los emojis de Google, la misma que pinta Android.
///
/// Es un bitmap (CBDT/CBLC), el formato que leen DirectWrite y FreeType: el
/// mismo archivo sirve en Windows y en Linux.
pub const NOTO_COLOR_EMOJI_BYTES: &[u8] = include_bytes!("../assets/fonts/NotoColorEmoji.ttf");

pub mod wallpapers;

pub use wallpapers::{
    WALLPAPERS, Wallpaper, by_id, ensure_installed, installed_path, relative_path,
};
