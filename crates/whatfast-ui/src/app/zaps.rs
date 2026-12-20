//! Los Zaps de WhatsApp: fotos y videos efimeros que duran 24 horas.

use super::*;

/// Lo que dura un Zap desde que se envia: 24 horas.
pub(crate) const ZAP_TTL_MS: i64 = 86_400_000;

/// El video de un Zap dura hasta 12 segundos.
pub(crate) const ZAP_MAX_VIDEO_SECONDS: u32 = 12;

/// Cuanto se queda una foto de un Zap antes de pasar a la siguiente.
pub(crate) const ZAP_PHOTO_MS: u64 = 6_000;

/// Cada cuanto el reloj del visor revisa si el Zap actual termino.
const ZAP_TICK_MS: u64 = 100;

/// El reloj del sistema en milisegundos desde la epoca.
pub(crate) fn zap_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0)
}

/// Cuando expira un Zap, con la fecha del mensaje como respaldo.
pub(crate) fn zap_expires_at_ms(message: &Message) -> i64 {
    if message.expires_at_ms > 0 {
        message.expires_at_ms
    } else if message.is_zap {
        message.timestamp_ms + ZAP_TTL_MS
    } else {
        0
    }
}

/// Si el Zap ya cumplio sus 24 horas.
pub(crate) fn zap_expired_at(message: &Message, now_ms: i64) -> bool {
    message.is_zap && zap_expires_at_ms(message) > 0 && now_ms >= zap_expires_at_ms(message)
}

/// Si el Zap sigue activo y se puede abrir.
pub(crate) fn zap_active_at(message: &Message, now_ms: i64) -> bool {
    message.is_zap && !message.revoked && !zap_expired_at(message, now_ms)
}

/// El tiempo que le queda a un Zap en horas o minutos, para la burbuja.
pub(crate) fn zap_remaining_label(expires_at_ms: i64, now_ms: i64) -> String {
    let remaining = expires_at_ms.saturating_sub(now_ms);
    if remaining <= 0 {
        return i18n::t("Zap expired").to_string();
    }
    let minutes = (remaining + 59_999) / 60_000;
    let hours = minutes / 60;
    if hours > 0 {
        let hours_text = hours.to_string();
        return i18n::t_args("{hours}h", &[("hours", &hours_text)]);
    }
    let minutes_text = minutes.max(1).to_string();
    i18n::t_args("{minutes}m", &[("minutes", &minutes_text)])
}

/// El aviso del visor: cuanto le queda al Zap para vencer.
pub(crate) fn zap_viewer_expiry_label(expires_at_ms: i64, now_ms: i64) -> String {
    let remaining = expires_at_ms.saturating_sub(now_ms);
    if remaining <= 0 {
        return i18n::t("Zap expired").to_string();
    }
    let minutes = (remaining + 59_999) / 60_000;
    let hours = minutes / 60;
    let rest = minutes % 60;
    let time = if hours > 0 {
        let hours_text = hours.to_string();
        if rest > 0 {
            let minutes_text = rest.to_string();
            i18n::t_args(
                "{hours}h {minutes}m",
                &[("hours", &hours_text), ("minutes", &minutes_text)],
            )
        } else {
            i18n::t_args("{hours}h", &[("hours", &hours_text)])
        }
    } else {
        let minutes_text = minutes.max(1).to_string();
        i18n::t_args("{minutes}m", &[("minutes", &minutes_text)])
    };
    i18n::t_args("Expires in {time}", &[("time", time.as_str())])
}

/// Un Zap tal como lo abre el visor a pantalla completa.
#[derive(Clone, Debug)]
pub(crate) struct ZapViewerItem {
    pub(crate) message_id: String,
    /// La foto ya en el disco; vacia cuando todavia no se descargo.
    pub(crate) path: String,
    pub(crate) caption: String,
    pub(crate) sender_name: String,
    pub(crate) sender_avatar: String,
    pub(crate) timestamp_ms: i64,
    pub(crate) expires_at_ms: i64,
    /// El video del Zap, cuando es un video en vez de una foto.
    pub(crate) video: Option<whatfast_protocol::AttachmentContent>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) from_me: bool,
}

/// El estado del visor a pantalla completa de los Zaps.
#[derive(Clone, Debug)]
pub(crate) struct ZapViewerState {
    pub(crate) chat_id: String,
    pub(crate) items: Vec<ZapViewerItem>,
    pub(crate) index: usize,
    pub(crate) paused: bool,
    /// Milisegundos acumulados del Zap actual antes del tramo en curso.
    pub(crate) elapsed_ms: u64,
    pub(crate) started_at: Option<Instant>,
    /// Se incrementa al abrir o navegar para que la barra arranque de cero.
    pub(crate) progress_anim_epoch: u64,
    /// Identifica la generacion del visor: los relojes viejos se apagan solos.
    pub(crate) transition_serial: u64,
    pub(crate) transition_forward: bool,
    /// El rayo entra con su chispa al abrir cada Zap.
    pub(crate) revealed: bool,
    /// La clave del video del Zap actual, cuando es un video.
    pub(crate) video_key: Option<VideoKey>,
}

impl ZapViewerState {
    pub(crate) fn new(chat_id: String, items: Vec<ZapViewerItem>, index: usize) -> Self {
        let now = Instant::now();
        Self {
            chat_id,
            items,
            index,
            paused: false,
            elapsed_ms: 0,
            started_at: Some(now),
            progress_anim_epoch: 1,
            transition_serial: 1,
            transition_forward: true,
            revealed: true,
            video_key: None,
        }
    }

    pub(crate) fn current(&self) -> Option<&ZapViewerItem> {
        self.items.get(self.index)
    }

    pub(crate) fn reset_progress(&mut self, now: Instant, paused: bool) {
        self.paused = paused;
        self.elapsed_ms = 0;
        self.started_at = (!paused).then_some(now);
        self.progress_anim_epoch = self.progress_anim_epoch.wrapping_add(1);
    }

    pub(crate) fn pause_at(&mut self, now: Instant) {
        if let Some(started) = self.started_at.take() {
            let delta = now.saturating_duration_since(started).as_millis() as u64;
            self.elapsed_ms = self.elapsed_ms.saturating_add(delta).min(ZAP_PHOTO_MS);
        }
        self.paused = true;
    }

    pub(crate) fn resume_at(&mut self, now: Instant) {
        self.paused = false;
        if self.started_at.is_none() {
            self.started_at = Some(now);
            self.progress_anim_epoch = self.progress_anim_epoch.wrapping_add(1);
        }
    }

    pub(crate) fn total_elapsed_ms(&self, now: Instant) -> u64 {
        let running = self.started_at.map_or(0, |started| {
            now.saturating_duration_since(started).as_millis() as u64
        });
        self.elapsed_ms.saturating_add(running).min(ZAP_PHOTO_MS)
    }

    pub(crate) fn progress_fraction(&self, now: Instant) -> f32 {
        (self.total_elapsed_ms(now) as f32 / ZAP_PHOTO_MS as f32).clamp(0.0, 1.0)
    }
}

/// Si el archivo del Zap es una foto o un video corto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ZapMediaKind {
    Photo,
    Video,
}

/// El estado del compositor de un Zap: la foto o el video elegido y el aviso.
#[derive(Clone, Debug)]
pub(crate) struct ZapComposerState {
    pub(crate) chat_id: String,
    pub(crate) path: Option<PathBuf>,
    pub(crate) kind: Option<ZapMediaKind>,
    pub(crate) duration_seconds: Option<u32>,
    /// La miniatura del video elegido, extraida con ffmpeg para el modal.
    pub(crate) poster_path: Option<PathBuf>,
    pub(crate) error: Option<String>,
    pub(crate) pending: bool,
    pub(crate) capturing: bool,
    pub(crate) probing: bool,
    /// Generacion del sondeo del video: un resultado viejo no pisa al nuevo.
    pub(crate) probe_serial: u64,
}

impl ZapComposerState {
    pub(crate) fn ready(&self) -> bool {
        self.path.is_some()
            && self.kind.is_some()
            && !self.pending
            && !self.capturing
            && !self.probing
    }
}

/// Clasifica el archivo elegido para un Zap: foto o video.
fn zap_media_kind(path: &Path) -> Option<ZapMediaKind> {
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())?;
    if matches!(
        ext.as_str(),
        "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "avif" | "heic" | "heif"
    ) {
        Some(ZapMediaKind::Photo)
    } else if matches!(
        ext.as_str(),
        "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" | "3gp"
    ) {
        Some(ZapMediaKind::Video)
    } else {
        None
    }
}

/// Pide la duracion de un video al ffmpeg o al ffprobe de la maquina.
fn probe_video_seconds(path: &Path) -> Option<f32> {
    use std::process::{Command, Stdio};
    let ffmpeg = crate::call_video::ffmpeg()?;
    // Primero el ffprobe que vive al lado del ffmpeg.
    if let Some(folder) = ffmpeg.parent() {
        for name in ["ffprobe.exe", "ffprobe"] {
            let candidate = folder.join(name);
            if !candidate.is_file() {
                continue;
            }
            let mut command = Command::new(&candidate);
            command
                .args([
                    "-v",
                    "error",
                    "-show_entries",
                    "format=duration",
                    "-of",
                    "default=noprint_wrappers=1:nokey=1",
                ])
                .arg(path)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            no_console_window(&mut command);
            if let Ok(output) = command.output()
                && output.status.success()
                && let Ok(text) = String::from_utf8(output.stdout)
                && let Ok(seconds) = text.trim().parse::<f32>()
            {
                return Some(seconds);
            }
        }
    }
    // Si no hay ffprobe, el ffmpeg imprime la duracion en su salida de error.
    let mut command = Command::new(&ffmpeg);
    command
        .args(["-hide_banner", "-i"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    no_console_window(&mut command);
    let output = command.output().ok()?;
    let text = String::from_utf8_lossy(&output.stderr);
    let start = text.find("Duration:")? + "Duration:".len();
    let clock = text[start..].trim_start().split([',', ' ']).next()?;
    let mut parts = clock.split(':');
    let hours = parts.next()?.parse::<f32>().ok()?;
    let minutes = parts.next()?.parse::<f32>().ok()?;
    let seconds = parts.next()?.parse::<f32>().ok()?;
    Some(hours * 3600.0 + minutes * 60.0 + seconds)
}

fn no_console_window(command: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = command;
    }
}

/// Extrae el primer cuadro de un video para la vista previa del modal.
fn extract_video_poster(path: &Path) -> Option<PathBuf> {
    use std::process::{Command, Stdio};
    let ffmpeg = crate::call_video::ffmpeg()?;
    let poster = std::env::temp_dir().join(format!("whatfast-zap-poster-{}.jpg", Uuid::new_v4()));
    let mut command = Command::new(&ffmpeg);
    command
        .args(["-hide_banner", "-loglevel", "error", "-y", "-ss", "0", "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-vf", "scale=480:-2", "-q:v", "5"])
        .arg(&poster)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    no_console_window(&mut command);
    let status = command.status().ok()?;
    (status.success() && poster.is_file()).then_some(poster)
}

/// Toma una foto con la camara del sistema usando el ffmpeg de la maquina.
#[cfg(not(any(windows, target_os = "linux")))]
fn capture_camera_photo() -> Result<PathBuf, String> {
    Err("the camera is not available on this system".to_string())
}

/// Toma una foto con la camara del sistema usando el ffmpeg de la maquina.
#[cfg(any(windows, target_os = "linux"))]
fn capture_camera_photo() -> Result<PathBuf, String> {
    use std::process::{Command, Stdio};
    let ffmpeg =
        crate::call_video::ffmpeg().ok_or_else(|| "ffmpeg is not installed".to_string())?;
    let devices = crate::call_video::devices(&ffmpeg);
    let device = devices
        .into_iter()
        .next()
        .ok_or_else(|| "there is no camera".to_string())?;
    let path = std::env::temp_dir().join(format!("whatfast-zap-{}.jpg", Uuid::new_v4()));
    let mut command = Command::new(&ffmpeg);
    command.args(["-hide_banner", "-loglevel", "error", "-y"]);
    #[cfg(windows)]
    {
        let input = format!("video={device}");
        command.args(["-f", "dshow", "-i", &input]);
    }
    #[cfg(target_os = "linux")]
    {
        command.args(["-f", "v4l2", "-i", &device]);
    }
    command
        .args(["-frames:v", "1", "-q:v", "2"])
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    no_console_window(&mut command);
    let status = command.status().map_err(|error| error.to_string())?;
    if !status.success() || !path.is_file() {
        return Err("the camera did not return a photo".to_string());
    }
    Ok(path)
}

impl Whatfast {
    /// Abre el visor de Zaps para la lista de mensajes de la pila.
    ///
    /// `start` es la posicion del Zap tocado dentro de la pila.
    pub(crate) fn open_zap_viewer(
        &mut self,
        chat_id: String,
        message_ids: &[String],
        start: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut items = Vec::new();
        let mut target = start;
        for (position, message_id) in message_ids.iter().enumerate() {
            let Some(item) = self.zap_item(message_id) else {
                if position < start {
                    target = target.saturating_sub(1);
                }
                continue;
            };
            items.push(item);
        }
        if items.is_empty() {
            return;
        }
        let index = target.min(items.len() - 1);
        // Pedir las fotos que todavia no estan en el disco.
        for item in items
            .iter()
            .filter(|item| item.video.is_none() && item.path.is_empty())
        {
            self.load_message_image(chat_id.clone(), item.message_id.clone());
        }
        self.stop_video();
        self.zap_viewer_generation = self.zap_viewer_generation.wrapping_add(1).max(1);
        let serial = self.zap_viewer_generation;
        let mut state = ZapViewerState::new(chat_id, items, index);
        state.transition_serial = serial;
        self.zap_viewer = Some(state);
        self.zap_start_item_video(window, cx);
        self.zap_spawn_tick(serial, window, cx);
        cx.notify();
    }

    /// Traduce un mensaje de Zap al elemento que dibuja el visor.
    fn zap_item(&self, message_id: &str) -> Option<ZapViewerItem> {
        let message = self.store.message(message_id)?;
        if !message.is_zap || message.revoked {
            return None;
        }
        let (path, caption, video, width, height) = match message.content.as_ref()? {
            whatfast_protocol::message::Content::Image(image) => {
                let row_path = image_row_path(image).to_string();
                let viewer_path = image_viewer_path(image).to_string();
                let path = crate::helpers::image_source_candidates(image, &row_path, &viewer_path)
                    .into_iter()
                    .find(|path| !path.is_empty() && self.store.media_exists(path))
                    .unwrap_or_default()
                    .to_string();
                (
                    path,
                    image.caption.trim().to_string(),
                    None,
                    image.width,
                    image.height,
                )
            }
            whatfast_protocol::message::Content::Attachment(attachment)
                if crate::video::is_video(attachment) =>
            {
                let path = attachment.local_path.clone();
                (
                    if !path.is_empty() && self.store.media_exists(&path) {
                        path
                    } else {
                        String::new()
                    },
                    attachment.caption.trim().to_string(),
                    Some(attachment.clone()),
                    attachment.width,
                    attachment.height,
                )
            }
            _ => return None,
        };
        let chat = self.store.chat(&message.chat_id);
        let sender_name = if message.from_me {
            i18n::t("You").to_string()
        } else if !message.sender_name.trim().is_empty() {
            message.sender_name.trim().to_string()
        } else if let Some(chat) = chat {
            chat.title.clone()
        } else {
            i18n::t("Unknown contact").to_string()
        };
        let sender_avatar = if message.from_me || !message.sender_avatar_path.is_empty() {
            message.sender_avatar_path.clone()
        } else {
            chat.map(|chat| chat.avatar_path.clone())
                .unwrap_or_default()
        };
        Some(ZapViewerItem {
            message_id: message.id.clone(),
            path,
            caption,
            sender_name,
            sender_avatar,
            timestamp_ms: message.timestamp_ms,
            expires_at_ms: zap_expires_at_ms(message),
            video,
            width,
            height,
            from_me: message.from_me,
        })
    }

    /// Arranca el video del Zap actual cuando es un video.
    fn zap_start_item_video(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((chat_id, message_id)) = self.zap_viewer.as_ref().and_then(|viewer| {
            let item = viewer.current()?;
            item.video
                .as_ref()
                .map(|_| (viewer.chat_id.clone(), item.message_id.clone()))
        }) else {
            if let Some(viewer) = self.zap_viewer.as_mut() {
                viewer.video_key = None;
            }
            return;
        };
        let key: VideoKey = (chat_id, message_id);
        self.stop_video();
        self.start_video_session(&key, window, cx);
        if let Some(viewer) = self.zap_viewer.as_mut() {
            viewer.video_key = Some(key);
        }
    }

    /// Cierra el visor y detiene el video o el reloj.
    pub(crate) fn close_zap_viewer(&mut self, cx: &mut Context<Self>) {
        if self.zap_viewer.is_some() {
            self.stop_video();
            self.zap_viewer = None;
            self.zap_viewer_generation = self.zap_viewer_generation.wrapping_add(1).max(1);
            cx.notify();
        }
    }

    /// Despierta el reloj que avanza un Zap al terminar.
    fn zap_spawn_tick(&mut self, serial: u64, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, window| {
            loop {
                Timer::after(Duration::from_millis(ZAP_TICK_MS)).await;
                let keep = window.update(|window, cx| {
                    view.update(cx, |this, cx| this.zap_viewer_tick(serial, window, cx))
                });
                match keep {
                    Ok(Ok(true)) => {}
                    _ => break,
                }
            }
        })
        .detach();
    }

    /// Un paso del reloj del visor: avanza cuando el Zap actual termino.
    fn zap_viewer_tick(
        &mut self,
        serial: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(viewer) = self.zap_viewer.as_ref() else {
            return false;
        };
        if viewer.transition_serial != serial {
            return false;
        }
        if viewer.paused {
            return true;
        }
        let Some(item) = viewer.current().cloned() else {
            return false;
        };
        if item.video.is_some() {
            let key = (viewer.chat_id.clone(), item.message_id.clone());
            let finished = self.video.is_for(&key)
                && self.video.error.is_none()
                && !self.video.active
                && !self.video.playing
                && !self.video.waiting
                && self.video.position > 0.0;
            if finished {
                self.step_zap_viewer(true, window, cx);
                return false;
            }
            return true;
        }
        if viewer.total_elapsed_ms(Instant::now()) >= ZAP_PHOTO_MS {
            self.step_zap_viewer(true, window, cx);
            return false;
        }
        true
    }

    /// Pasa al Zap siguiente o al anterior en la pila del visor.
    pub(crate) fn step_zap_viewer(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let action = {
            let Some(viewer) = self.zap_viewer.as_ref() else {
                return;
            };
            if forward {
                if viewer.index + 1 >= viewer.items.len() {
                    None
                } else {
                    Some(Some(viewer.index + 1))
                }
            } else if viewer.index == 0 {
                Some(Some(0))
            } else {
                Some(Some(viewer.index - 1))
            }
        };
        let Some(target) = action else {
            self.close_zap_viewer(cx);
            return;
        };
        let Some(target) = target else {
            return;
        };
        self.stop_video();
        self.zap_viewer_generation = self.zap_viewer_generation.wrapping_add(1).max(1);
        let serial = self.zap_viewer_generation;
        {
            let Some(viewer) = self.zap_viewer.as_mut() else {
                return;
            };
            viewer.index = target;
            viewer.transition_forward = forward;
            viewer.transition_serial = serial;
            viewer.revealed = true;
            viewer.video_key = None;
            viewer.reset_progress(Instant::now(), false);
        }
        self.zap_start_item_video(window, cx);
        self.zap_spawn_tick(serial, window, cx);
        cx.notify();
    }

    /// Pausa o reanuda el Zap actual.
    pub(crate) fn toggle_zap_viewer_pause(&mut self, cx: &mut Context<Self>) {
        let Some(viewer) = self.zap_viewer.as_mut() else {
            return;
        };
        let now = Instant::now();
        if viewer.paused {
            let was_video = viewer.current().is_some_and(|item| item.video.is_some());
            viewer.resume_at(now);
            if was_video
                && let Some(key) = viewer.video_key.clone()
                && self.video.is_for(&key)
                && self.video.active
                && !self.video.playing
            {
                self.video_engine.resume();
                self.video.playing = true;
            }
        } else {
            let was_video = viewer.current().is_some_and(|item| item.video.is_some());
            viewer.pause_at(now);
            if was_video
                && let Some(key) = viewer.video_key.clone()
                && self.video.is_for(&key)
                && self.video.is_running()
            {
                self.video_engine.pause();
                self.video.playing = false;
            }
        }
        cx.notify();
    }

    /// Vuelve a empezar el Zap actual: el boton "Repetir".
    pub(crate) fn repeat_zap_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.zap_viewer.is_none() {
            return;
        }
        self.zap_viewer_generation = self.zap_viewer_generation.wrapping_add(1).max(1);
        let serial = self.zap_viewer_generation;
        let serial_for_video = {
            let Some(viewer) = self.zap_viewer.as_mut() else {
                return;
            };
            viewer.revealed = true;
            viewer.transition_serial = serial;
            viewer.reset_progress(Instant::now(), false);
            viewer.current().is_some_and(|item| item.video.is_some())
        };
        if serial_for_video {
            self.zap_start_item_video(window, cx);
        }
        self.zap_spawn_tick(serial, window, cx);
        cx.notify();
    }

    /// Abre el modal para enviar un Zap en la conversacion abierta.
    pub(crate) fn open_zap_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            self.store.toast_error = Some(i18n::t("Choose a conversation before sending").into());
            cx.notify();
            return;
        };
        if self.store.connection != ConnectionState::Connected {
            self.store.toast_error = Some(i18n::t("Reconnect to WhatsApp before sending").into());
            cx.notify();
            return;
        }
        self.zap_caption_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.zap_composer = Some(ZapComposerState {
            chat_id,
            path: None,
            kind: None,
            duration_seconds: None,
            poster_path: None,
            error: None,
            pending: false,
            capturing: false,
            probing: false,
            probe_serial: 0,
        });
        self.store.toast_error = None;
        cx.notify();
    }

    /// Cierra el modal del Zap cuando no hay un envio en curso.
    pub(crate) fn close_zap_composer(&mut self, cx: &mut Context<Self>) {
        let pending = self
            .zap_composer
            .as_ref()
            .is_some_and(|state| state.pending);
        if !pending {
            self.zap_composer = None;
            cx.notify();
        }
    }

    /// Abre el selector del sistema y el archivo elegido queda en el modal.
    pub(crate) fn choose_zap_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(i18n::t("Choose photo or video").into()),
        });
        let view = cx.entity();
        cx.spawn_in(window, async move |_, window| {
            let Some(path) = selected
                .await
                .ok()
                .and_then(|result| result.ok())
                .flatten()
                .and_then(|paths| paths.into_iter().next())
            else {
                return;
            };
            window
                .update(|window, cx| {
                    view.update(cx, |this, cx| {
                        this.set_zap_media_path(path, window, cx);
                        cx.notify();
                    })
                })
                .ok();
        })
        .detach();
    }

    /// El archivo elegido entra al modal: una foto lista o un video a revisar.
    pub(crate) fn set_zap_media_path(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = zap_media_kind(&path) else {
            if let Some(state) = self.zap_composer.as_mut() {
                state.error = Some(i18n::t("The file is not a photo or a video.").into());
            }
            cx.notify();
            return;
        };
        let serial = {
            let Some(state) = self.zap_composer.as_mut() else {
                return;
            };
            state.path = Some(path.clone());
            state.kind = Some(kind);
            state.duration_seconds = None;
            state.poster_path = None;
            state.error = None;
            state.probe_serial = state.probe_serial.wrapping_add(1);
            state.probing = kind == ZapMediaKind::Video;
            state.probe_serial
        };
        if kind != ZapMediaKind::Video {
            cx.notify();
            return;
        }
        // El video se sondea fuera del hilo que dibuja: la duracion decide si
        // entra en los 12 segundos de un Zap.
        let view = cx.entity();
        cx.spawn_in(window, async move |_, window| {
            let probe_path = path.clone();
            let (seconds, poster) = smol::unblock(move || {
                let seconds = probe_video_seconds(&probe_path);
                let poster =
                    if seconds.is_some_and(|value| value <= ZAP_MAX_VIDEO_SECONDS as f32 + 0.05) {
                        extract_video_poster(&probe_path)
                    } else {
                        None
                    };
                (seconds, poster)
            })
            .await;
            window
                .update(|_, cx| {
                    view.update(cx, |this, cx| {
                        let Some(state) = this.zap_composer.as_mut() else {
                            return;
                        };
                        if state.probe_serial != serial {
                            return;
                        }
                        state.probing = false;
                        state.poster_path = poster;
                        match seconds {
                            Some(seconds) if seconds > ZAP_MAX_VIDEO_SECONDS as f32 + 0.05 => {
                                state.error = Some(
                                    i18n::t(
                                        "The video is too long for a Zap (maximum 12 seconds).",
                                    )
                                    .into(),
                                );
                                state.path = None;
                                state.kind = None;
                                state.duration_seconds = None;
                                state.poster_path = None;
                            }
                            Some(seconds) => {
                                let rounded = (seconds.ceil() as u32).max(1);
                                state.duration_seconds = Some(rounded);
                            }
                            None => {}
                        }
                        cx.notify();
                    })
                })
                .ok();
        })
        .detach();
    }

    /// Toma una foto con la camara del sistema si hay ffmpeg y dispositivo.
    pub(crate) fn capture_zap_camera(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::call_video::ffmpeg().is_none() {
            if let Some(state) = self.zap_composer.as_mut() {
                state.error =
                    Some(i18n::t("The camera is not available. Choose a file instead.").into());
            }
            cx.notify();
            return;
        }
        {
            let Some(state) = self.zap_composer.as_mut() else {
                return;
            };
            if state.capturing {
                return;
            }
            state.capturing = true;
            state.error = None;
        }
        let view = cx.entity();
        cx.spawn_in(window, async move |_, window| {
            let result = smol::unblock(capture_camera_photo).await;
            window
                .update(|window, cx| {
                    view.update(cx, |this, cx| {
                        let Some(state) = this.zap_composer.as_mut() else {
                            return;
                        };
                        state.capturing = false;
                        match result {
                            Ok(path) => {
                                this.set_zap_media_path(path, window, cx);
                            }
                            Err(_) => {
                                state.error = Some(
                                    i18n::t(
                                        "The camera could not take the photo. Choose a file instead.",
                                    )
                                    .into(),
                                );
                            }
                        }
                        cx.notify();
                    })
                })
                .ok();
        })
        .detach();
    }

    /// Manda el Zap del modal: la foto viaja como Zap y el video como Zap.
    pub(crate) fn send_zap_composer(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.zap_composer.as_ref() else {
            return;
        };
        if state.pending || state.capturing || state.probing {
            return;
        }
        let (Some(path), Some(kind)) = (state.path.clone(), state.kind) else {
            return;
        };
        let chat_id = state.chat_id.clone();
        let caption = self.zap_caption_input.read(cx).value().trim().to_string();
        if caption.len() > MAX_CAPTION_BYTES {
            if let Some(state) = self.zap_composer.as_mut() {
                state.error = Some(i18n::t_args(
                    "Caption is too long ({count} of {max} bytes)",
                    &[
                        ("count", &caption.len().to_string()),
                        ("max", &MAX_CAPTION_BYTES.to_string()),
                    ],
                ));
            }
            cx.notify();
            return;
        }
        if self.store.connection != ConnectionState::Connected {
            if let Some(state) = self.zap_composer.as_mut() {
                state.error = Some(i18n::t("Reconnect to WhatsApp before sending").into());
            }
            cx.notify();
            return;
        }
        self.store.toast_error = None;
        let path_text = path.to_string_lossy().into_owned();
        let sent = match kind {
            ZapMediaKind::Photo => {
                self.rpc
                    .request_send_zap_image(chat_id.clone(), path_text, caption)
            }
            ZapMediaKind::Video => {
                self.rpc
                    .request_send_zap_video(chat_id.clone(), path_text, caption)
            }
        };
        let queued = sent.is_ok();
        report_failed_request(&mut self.store, sent);
        if let Some(state) = self.zap_composer.as_mut() {
            state.pending = queued;
            state.error = None;
        }
        cx.notify();
    }

    /// Un Zap enviado llega al hilo: se cierra el modal y suena el envio.
    pub(crate) fn finish_zap_sent(
        &mut self,
        message: Message,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected = self.store.selected_chat_id.as_deref() == Some(message.chat_id.as_str());
        self.store.upsert_message(message);
        if selected {
            self.scroll_to_bottom_generation = Some(self.message_generation);
        }
        self.play_sent_sound();
        self.zap_flash_serial = self.zap_flash_serial.wrapping_add(1);
        self.zap_composer = None;
        self.zap_caption_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }
}
