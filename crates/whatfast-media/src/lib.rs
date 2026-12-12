//! La captura, el audio y el video de Whatfast, sin GPUI.
//!
//! - `recording`: la nota de voz del compositor (`cpal` + `opus-pure`).
//! - `call_audio`: la captura y la reproduccion de una llamada.
//! - `call_video`: los frames de la camara y de la pantalla, y su
//!   decodificacion con ffmpeg.
//!
//! Los modulos que dibujan (`audio.rs`, `video.rs`, `media_editor.rs`) se
//! quedan en `whatfast-ui`: usan `Context`, `Window` y `RenderImage`.

pub mod call_audio;
pub mod call_video;
pub mod recording;
