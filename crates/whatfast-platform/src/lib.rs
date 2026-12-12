//! Las piezas de Whatfast que hablan con el sistema operativo.
//!
//! Todas viven fuera de GPUI: la ventana las llama, pero ninguna necesita un
//! `Window` ni un `App` para funcionar. Eso las deja usarse desde el proceso
//! que todavia no abrio la ventana (el lock de la instancia, el enlace con el
//! que el sistema abrio la app, la limpieza del update).
//!
//! - `app_lock`: el PIN del bloqueo, guardado como PBKDF2 con sal.
//! - `clipboard_image`: la foto del visor copiada como DIB de Windows o PNG.
//! - `deeplink`: el esquema `whatsapp://` y el enlace del arranque.
//! - `instance`: el lock de la instancia unica y su aviso a la que corre.
//! - `local_time`: el desfase de la zona horaria, preguntado al sistema.
//! - `notifications`: el toast nativo de las notificaciones.
//! - `update`: la descarga y la instalacion de la version nueva.

pub mod app_lock;
pub mod backend_kill;
pub mod clipboard_image;
pub mod deeplink;
pub mod instance;
pub mod local_time;
pub mod notifications;
pub mod update;
