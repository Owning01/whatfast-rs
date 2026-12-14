//! La descarga y la apertura de fotos, adjuntos, audios y videos.

use super::*;

impl Whatfast {
    pub(crate) fn load_avatar(&mut self, chat_id: String) {
        if self.avatar_attempted.contains(&chat_id) || self.rpc.pending_media_count() >= 4 {
            return;
        }
        self.avatar_attempted.insert(chat_id.clone());
        self.request(
            rpc_request::Request::GetChatAvatar(whatfast_protocol::GetChatAvatarRequest {
                chat_id: chat_id.clone(),
            }),
            PendingRequest::Avatar { chat_id },
        );
    }

    pub(crate) fn load_participant_avatar(&mut self, participant_id: String) {
        if participant_id.is_empty()
            || self.participant_avatar_attempted.contains(&participant_id)
            || self.rpc.pending_media_count() >= 4
        {
            return;
        }
        self.participant_avatar_attempted
            .insert(participant_id.clone());
        self.request(
            rpc_request::Request::GetParticipantAvatar(
                whatfast_protocol::GetParticipantAvatarRequest {
                    participant_id: participant_id.clone(),
                },
            ),
            PendingRequest::ParticipantAvatar { participant_id },
        );
    }

    /// Downloads the media of a message that just arrived, without waiting for
    /// the bubble to scroll into view. The ceiling of the profile keeps a
    /// hostile chat from filling the disk; `0` means no ceiling.
    pub(crate) fn auto_download_message_media(&mut self, message: &Message) {
        if !self.store.sync_complete
            || self.is_status_message(&message.id)
            || self.is_status_chat_id(&message.chat_id)
        {
            return;
        }
        // La respuesta de un bot trae sus fotos: se piden apenas llega, sin
        // esperar a que alguien abra la conversacion.
        if matches!(
            message.content.as_ref(),
            Some(whatfast_protocol::message::Content::Bot(_))
        ) {
            self.queue_bot_pictures(&message.chat_id);
            self.pump_image_download_queue();
            return;
        }
        let max_bytes = u64::from(self.settings.auto_download_max_mb).saturating_mul(1024 * 1024);
        match auto_download_target(message, max_bytes) {
            AutoDownload::Image => {
                if let Some(whatfast_protocol::message::Content::Image(image)) =
                    message.content.as_ref()
                    && crate::helpers::image_needs_download(image)
                {
                    self.enqueue_message_image(message.chat_id.clone(), message.id.clone(), false);
                }
            }
            AutoDownload::Attachment => {
                if let Some(whatfast_protocol::message::Content::Attachment(attachment)) =
                    message.content.as_ref()
                    && (attachment.local_path.is_empty()
                        || !self.store.media_exists(&attachment.local_path))
                {
                    self.enqueue_message_attachment(
                        message.chat_id.clone(),
                        message.id.clone(),
                        false,
                    );
                }
            }
            AutoDownload::None => {}
        }
    }

    /// Pide las fotos de las respuestas de bots del chat abierto que falten.
    ///
    /// El mensaje del bot trae las direcciones firmadas, pero no el archivo:
    /// el sidecar lo baja y lo deja en la cache, igual que una foto del chat.
    pub(crate) fn queue_bot_pictures(&mut self, chat_id: &str) {
        let missing: Vec<(String, String)> = self
            .store
            .messages
            .iter()
            .filter(|message| message.chat_id == chat_id && !message.revoked)
            .filter_map(|message| match message.content.as_ref() {
                Some(whatfast_protocol::message::Content::Bot(bot)) => {
                    Some((message.id.clone(), bot.pictures.clone()))
                }
                _ => None,
            })
            .flat_map(|(message_id, pictures)| {
                pictures
                    .into_iter()
                    .map(move |picture| (message_id.clone(), picture.url))
            })
            .filter(|(_, url)| {
                !self.bot_pictures.contains_key(url)
                    && !self.bot_picture_requested.contains(url)
                    && !self.bot_picture_failures.contains(url)
            })
            .collect();
        for entry in missing {
            self.bot_picture_queue.push_back(entry);
        }
    }

    pub(crate) fn pump_image_download_queue(&mut self) {
        // Los audios salen antes que las fotos y con dos lugares propios: el
        // tope de cuatro es compartido, pero un audio no espera a que bajen
        // cuatro imagenes de otro chat.
        while self.rpc.pending_media_count() < 4 && self.pending_audio_downloads() < 2 {
            let Some((chat_id, message_id)) = self.audio_download_queue.pop_front() else {
                break;
            };
            let key = (chat_id.clone(), message_id.clone());
            if self.attachment_download_attempted.contains(&key) {
                continue;
            }
            let result = self.rpc.request_message_attachment(chat_id, message_id);
            if result.is_ok() {
                self.attachment_download_attempted.insert(key);
            } else {
                report_failed_request(&mut self.store, result);
                self.audio_download_queue.push_back(key);
                break;
            }
        }
        while self.rpc.pending_media_count() < 4 {
            let Some((chat_id, message_id)) = self.image_download_queue.pop_front() else {
                break;
            };
            let key = (chat_id.clone(), message_id.clone());
            if self.image_download_attempted.contains(&key) {
                continue;
            }
            let queued = self.request(
                rpc_request::Request::GetMessageImage(whatfast_protocol::GetMessageImageRequest {
                    chat_id: chat_id.clone(),
                    message_id: message_id.clone(),
                }),
                PendingRequest::MessageImage {
                    chat_id,
                    message_id,
                },
            );
            if queued {
                // La clave se marca recién cuando el pedido quedó encolado:
                // antes se marcaba y un transporte caído dejaba la foto sin
                // reintento para siempre.
                self.image_download_attempted.insert(key);
            } else {
                // El pedido no entró: la clave vuelve al final y se corta el
                // bombeo para no girar en vacío.
                self.image_download_queue.push_back(key);
                break;
            }
        }
        // Las fotos de los bots van con el mismo tope que las del chat.
        while self.rpc.pending_media_count() < 4 {
            let Some((message_id, url)) = self.bot_picture_queue.pop_front() else {
                break;
            };
            if self.bot_pictures.contains_key(&url)
                || self.bot_picture_requested.contains(&url)
                || self.bot_picture_failures.contains(&url)
            {
                continue;
            }
            let queued = self.request(
                rpc_request::Request::GetBotPicture(whatfast_protocol::GetBotPictureRequest {
                    message_id: message_id.clone(),
                    url: url.clone(),
                }),
                PendingRequest::BotPicture {
                    message_id: message_id.clone(),
                    url: url.clone(),
                },
            );
            if queued {
                self.bot_picture_requested.insert(url);
            } else {
                self.bot_picture_queue.push_front((message_id, url));
                break;
            }
        }
        // Los archivos comparten el tope de cuatro descargas con las fotos.
        // Un mensaje nuevo que llega con la cola llena se queda aqui hasta que
        // termine alguna de las que ya van en camino.
        while self.rpc.pending_media_count() < 4 {
            let Some((chat_id, message_id)) = self.attachment_download_queue.pop_front() else {
                break;
            };
            let key = (chat_id.clone(), message_id.clone());
            if self.attachment_download_attempted.contains(&key) {
                continue;
            }
            let result = self.rpc.request_message_attachment(chat_id, message_id);
            if result.is_ok() {
                self.attachment_download_attempted.insert(key);
            } else {
                report_failed_request(&mut self.store, result);
                self.attachment_download_queue.push_back(key);
                break;
            }
        }
    }

    pub(crate) fn load_message_image(&mut self, chat_id: String, message_id: String) {
        self.enqueue_message_image(chat_id, message_id, true);
    }

    pub(crate) fn enqueue_message_image(
        &mut self,
        chat_id: String,
        message_id: String,
        front: bool,
    ) {
        let key = (chat_id.clone(), message_id.clone());
        if self.image_download_attempted.contains(&key) {
            return;
        }
        if self.rpc.pending_media_count() >= 4 {
            enqueue_download(&mut self.image_download_queue, key, front);
            return;
        }
        let queued = self.request(
            rpc_request::Request::GetMessageImage(whatfast_protocol::GetMessageImageRequest {
                chat_id,
                message_id,
            }),
            PendingRequest::MessageImage {
                chat_id: key.0.clone(),
                message_id: key.1.clone(),
            },
        );
        if queued {
            self.image_download_attempted.insert(key);
        }
    }

    pub(crate) fn retry_message_image(&mut self, chat_id: String, message_id: String) {
        let key = (chat_id.clone(), message_id.clone());
        self.image_failures.remove(&key);
        self.image_download_attempted.remove(&key);
        self.store
            .set_message_image_paths(&chat_id, &message_id, String::new(), String::new());
        self.image_viewer = None;
        self.load_message_image(chat_id, message_id);
    }

    pub(crate) fn open_image_viewer(&mut self, viewer: ImageViewer) {
        self.image_viewer = Some(viewer);
        self.image_context_menu = None;
        self.viewer_reactions_open = false;
        self.viewer_info_open = false;
        self.emoji_target = None;
        self.reaction_details = None;
    }

    /// Marca el comienzo de una pulsacion sobre una foto de perfil.
    pub(crate) fn start_avatar_press(&mut self, key: String) {
        self.avatar_press = Some((key, Instant::now()));
    }

    /// Cierra la pulsacion y dice si duro lo suficiente para ampliar la foto.
    pub(crate) fn take_avatar_hold(&mut self, key: &str) -> bool {
        match self.avatar_press.take() {
            Some((pressed, at)) => pressed == key && at.elapsed() >= AVATAR_HOLD,
            None => false,
        }
    }

    /// Muestra la foto de perfil en grande, sobre la ventana entera.
    pub(crate) fn open_avatar_viewer(&mut self, path: String, name: String) {
        if path.is_empty() {
            return;
        }
        self.avatar_viewer = Some(AvatarViewer { path, name });
    }

    /// Opens the viewer of a picture of the conversation with every picture
    /// of the conversation in the gallery: the arrows and the strip of
    /// thumbnails walk them, the way WhatsApp does it.
    pub(crate) fn open_chat_image(&mut self, chat_id: String, message_id: String) {
        let mut gallery: Vec<ViewerItem> = self
            .store
            .messages
            .iter()
            .filter_map(|message| crate::render::viewer_item(&self.store, message))
            .collect();
        let Some(index) = gallery
            .iter()
            .position(|item| item.message_id == message_id)
        else {
            return;
        };
        // The header of the viewer names the sender: a direct chat without a
        // saved name falls back to the title of the conversation, and the
        // avatar falls back to the avatar of the chat.
        let (title, avatar) = self
            .store
            .chat(&chat_id)
            .map(|chat| (chat.title.clone(), chat.avatar_path.clone()))
            .unwrap_or_default();
        for item in &mut gallery {
            if item.from_me {
                item.sender_name = i18n::t("You").to_string();
            } else if item.sender_name.is_empty() {
                item.sender_name = title.clone();
            }
            if item.sender_avatar.is_empty() {
                item.sender_avatar = avatar.clone();
            }
        }
        let album_ids = crate::render::album_ids_for_message(&self.store.messages, &message_id);
        let mut viewer = ImageViewer {
            chat_id,
            message_id,
            path: String::new(),
            caption: String::new(),
            sticker: false,
            width: 0,
            height: 0,
            gallery,
            index: 0,
            zoom: 1.,
            album_ids,
        };
        viewer.show(index);
        self.open_image_viewer(viewer);
    }

    /// Moves the viewer to the previous or the next picture of the gallery.
    pub(crate) fn step_image_viewer(&mut self, forward: bool) {
        let messages = &self.store.messages;
        let Some(viewer) = self.image_viewer.as_mut() else {
            return;
        };
        let target = if forward {
            viewer.index + 1
        } else {
            viewer.index.saturating_sub(1)
        };
        viewer.show(target);
        // El album se recalcula con la foto que quedo en pantalla: si no, el
        // menu del visor seguia ofreciendo el grupo de la foto anterior.
        viewer.album_ids = crate::render::album_ids_for_message(messages, &viewer.message_id);
    }

    /// Zooms the picture of the viewer over its natural fit.
    pub(crate) fn zoom_image_viewer(&mut self, factor: f32) {
        if let Some(viewer) = self.image_viewer.as_mut() {
            viewer.zoom = (viewer.zoom * factor).clamp(0.5, 4.);
        }
    }

    /// Copies the picture on screen to the clipboard, the way WhatsApp does
    /// from the right click of the viewer.
    pub(crate) fn copy_viewed_image(&mut self, cx: &mut Context<Self>) {
        let Some(viewer) = self.image_viewer.as_ref() else {
            return;
        };
        let path = PathBuf::from(&viewer.path);
        match crate::clipboard_image::copy_image_file(&path) {
            Ok(()) => {
                self.store.toast_info = Some(i18n::t("Photo copied").into());
                self.clear_toast_info_later(cx);
            }
            Err(error) => {
                self.store.toast_error = Some(format!(
                    "{}: {error}",
                    i18n::t("The photo could not be copied")
                ));
            }
        }
        self.image_context_menu = None;
    }

    /// Copies a message the way WhatsApp does: the picture of an image
    /// message, and the text of anything else.
    pub(crate) fn copy_message(
        &mut self,
        message_id: String,
        text: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(message) = self.store.message(&message_id)
            && !message.revoked
            && let Some(whatfast_protocol::message::Content::Image(image)) = &message.content
        {
            match crate::clipboard_image::copy_image_content(image) {
                Ok(()) => {
                    self.store.toast_info = Some(i18n::t("Photo copied").into());
                    self.clear_toast_info_later(cx);
                }
                Err(error) => {
                    self.store.toast_error = Some(format!(
                        "{}: {error}",
                        i18n::t("The photo could not be copied")
                    ));
                }
            }
            return;
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
    }

    /// Opens a file with the default application of the system: the "Open
    /// with" of the menu of the viewer.
    pub(crate) fn open_file_externally(&mut self, path: &str, cx: &mut Context<Self>) {
        let path = Path::new(path);
        if path.as_os_str().is_empty() || !path.is_file() {
            self.store.toast_error = Some(i18n::t("That file is no longer available").into());
            self.image_context_menu = None;
            return;
        }
        cx.open_with_system(path);
        self.image_context_menu = None;
    }

    /// Saves the picture on screen where the user chooses: the "Save as…" of
    /// the viewer opens the dialog of the system, the way WhatsApp does.
    pub(crate) fn save_viewed_image_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(viewer) = self.image_viewer.as_ref() else {
            return;
        };
        let source = PathBuf::from(&viewer.path);
        if !source.is_file() {
            self.store.toast_error = Some(i18n::t("That file is no longer available").into());
            self.image_context_menu = None;
            cx.notify();
            return;
        }
        let caption = viewer.caption.trim().to_string();
        let stem = {
            let caption = sanitize_file_name(&caption.chars().take(60).collect::<String>());
            if caption.is_empty() {
                "photo".to_string()
            } else {
                caption
            }
        };
        let extension = source
            .extension()
            .map(|extension| extension.to_string_lossy().into_owned())
            .unwrap_or_else(|| "jpg".to_string());
        let suggested = format!("{stem}.{extension}");
        let directory = self.download_directory();
        let selected = cx.prompt_for_new_path(&directory, Some(&suggested));
        self.image_context_menu = None;
        let view = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, window| {
            let Ok(Ok(Some(destination))) = selected.await else {
                return;
            };
            let copy_source = source.clone();
            let copy_destination = destination.clone();
            let result = window
                .background_spawn(async move {
                    // La copia muere en un `.part`: el archivo elegido aparece
                    // entero o no aparece, nunca a medias.
                    let partial = copy_destination
                        .with_file_name(format!(".whatfast-{}.part", uuid::Uuid::new_v4()));
                    let result = std::fs::copy(&copy_source, &partial)
                        .and_then(|_| std::fs::rename(&partial, &copy_destination));
                    if result.is_err() {
                        let _ = std::fs::remove_file(&partial);
                    }
                    result.map(|_| copy_destination)
                })
                .await;
            window
                .update(|_window, cx| {
                    view.update(cx, |this, cx| {
                        match result {
                            Ok(destination) => {
                                this.store.toast_error = None;
                                this.store.toast_info = Some(i18n::t_args(
                                    "Saved to {path}",
                                    &[("path", &destination.display().to_string())],
                                ));
                                this.clear_toast_info_later(cx);
                            }
                            Err(error) => {
                                this.store.toast_error = Some(format!(
                                    "{}: {error}",
                                    i18n::t("The file could not be saved")
                                ));
                            }
                        }
                        cx.notify();
                    })
                    .ok()
                })
                .ok();
        })
        .detach();
    }

    /// La carpeta donde arranca el dialogo de "Guardar como…": la de las
    /// descargas configurada, o la del sistema.
    pub(crate) fn download_directory(&self) -> PathBuf {
        let configured = PathBuf::from(self.settings.download_dir.trim());
        if configured.is_dir() {
            return configured;
        }
        if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
            let downloads = home.join("Downloads");
            if downloads.is_dir() {
                return downloads;
            }
            if home.is_dir() {
                return home;
            }
        }
        std::env::temp_dir()
    }

    /// Closes the viewer and leaves the conversation on the message of the
    /// photo: the "Go to message" of the menu.
    pub(crate) fn go_to_viewed_message(&mut self) {
        let Some(viewer) = self.image_viewer.as_ref() else {
            return;
        };
        let message_id = viewer.message_id.clone();
        self.image_viewer = None;
        self.image_context_menu = None;
        self.scroll_to_message(&message_id);
    }

    /// Searches the caption of the photo on the web; with no caption it opens
    /// the images page of the search engine.
    pub(crate) fn search_viewed_image(&mut self, cx: &mut Context<Self>) {
        let Some(viewer) = self.image_viewer.as_ref() else {
            return;
        };
        let caption = viewer.caption.trim().to_string();
        let url = if caption.is_empty() {
            "https://www.google.com/imghp".to_string()
        } else {
            format!(
                "https://www.google.com/search?q={}",
                crate::helpers::percent_encode(&caption)
            )
        };
        cx.open_url(&url);
        self.image_context_menu = None;
    }

    pub(crate) fn advance_status_viewer(&mut self, cx: &mut Context<Self>) {
        let state = self.status_strip.state();
        let groups = self.store.statuses().to_vec();
        crate::statuses::move_viewer(self, &state, true, &groups, cx);
    }

    pub(crate) fn previous_status_viewer(&mut self, cx: &mut Context<Self>) {
        let state = self.status_strip.state();
        let groups = self.store.statuses().to_vec();
        crate::statuses::move_viewer(self, &state, false, &groups, cx);
    }

    pub(crate) fn toggle_status_viewer_pause(&mut self, cx: &mut Context<Self>) {
        self.status_strip.toggle_pause(self, cx);
    }

    /// Asks for the photo or the video of every status that is not on disk.
    ///
    /// The viewer already fetches the one it shows; the gallery shows every
    /// status of every author at once, so this fetches the whole strip. The
    /// queue of the client caps the requests in flight and the cards paint
    /// the embedded preview until each file lands.
    pub(crate) fn download_status_media(&mut self) {
        let pending: Vec<(String, String, bool)> = self
            .store
            .statuses()
            .iter()
            .flat_map(|group| group.messages.iter())
            .filter_map(|message| match message.content.as_ref() {
                Some(whatfast_protocol::message::Content::Image(image))
                    if image.local_path.is_empty()
                        || !self.store.media_exists(&image.local_path) =>
                {
                    Some((message.chat_id.clone(), message.id.clone(), false))
                }
                Some(whatfast_protocol::message::Content::Attachment(attachment))
                    if crate::video::is_video(attachment)
                        && (attachment.local_path.is_empty()
                            || !self.store.media_exists(&attachment.local_path)) =>
                {
                    Some((message.chat_id.clone(), message.id.clone(), true))
                }
                _ => None,
            })
            .collect();
        for (chat_id, message_id, video) in pending {
            if video {
                self.load_message_attachment(chat_id, message_id);
            } else {
                self.load_message_image(chat_id, message_id);
            }
        }
    }

    /// Downloads the file of one attachment into the local cache.
    pub(crate) fn load_message_attachment(&mut self, chat_id: String, message_id: String) {
        self.enqueue_message_attachment(chat_id, message_id, true);
    }

    /// Los audios del chat que todavia no estan en el disco, del mas nuevo al
    /// mas viejo y con un tope: se piden apenas se abre la conversacion, asi
    /// tocar una nota la hace sonar en el acto en vez de esperar la descarga.
    pub(crate) fn queue_chat_audios(&mut self, chat_id: &str, limit: usize) {
        let pending: Vec<(String, String)> = self
            .store
            .messages
            .iter()
            .rev()
            .filter(|message| message.chat_id == chat_id)
            .filter_map(|message| match message.content.as_ref() {
                Some(whatfast_protocol::message::Content::Attachment(attachment))
                    if crate::attachments::audio_needs_download(&self.store, attachment) =>
                {
                    Some((message.chat_id.clone(), message.id.clone()))
                }
                _ => None,
            })
            .take(limit)
            .collect();
        for (chat_id, message_id) in pending {
            self.enqueue_message_attachment(chat_id, message_id, false);
        }
    }

    /// Whether the message is an audio: a voice note or an audio file.
    pub(crate) fn message_is_audio(&self, message_id: &str) -> bool {
        self.store.message(message_id).is_some_and(|message| {
            matches!(
                message.content.as_ref(),
                Some(whatfast_protocol::message::Content::Attachment(attachment))
                    if attachment.kind == "audio"
            )
        })
    }

    /// How many audio downloads are in flight.
    pub(crate) fn pending_audio_downloads(&self) -> usize {
        self.rpc
            .pending_requests()
            .filter(|request| match request {
                PendingRequest::MessageAttachment { message_id, .. } => {
                    self.message_is_audio(message_id)
                }
                _ => false,
            })
            .count()
    }

    pub(crate) fn enqueue_message_attachment(
        &mut self,
        chat_id: String,
        message_id: String,
        front: bool,
    ) {
        let key = (chat_id.clone(), message_id.clone());
        if self.attachment_download_attempted.contains(&key) {
            return;
        }
        // Un audio va a la cola de los audios y adelante: es chico y el
        // usuario lo toca ni bien llega. El resto de los archivos espera su
        // turno en la cola general.
        if self.message_is_audio(&message_id) {
            enqueue_download(&mut self.audio_download_queue, key, true);
            self.pump_image_download_queue();
            return;
        }
        if self.rpc.pending_media_count() >= 4 {
            enqueue_download(&mut self.attachment_download_queue, key, front);
            return;
        }
        // La clave se marca recien cuando el pedido entro: si el transporte
        // estaba caido, el archivo vuelve a la cola en vez de perder su
        // oportunidad para siempre.
        let result = self.rpc.request_message_attachment(chat_id, message_id);
        if result.is_ok() {
            self.attachment_download_attempted.insert(key);
        } else {
            report_failed_request(&mut self.store, result);
            enqueue_download(&mut self.attachment_download_queue, key, front);
        }
    }

    /// Downloads the file of one attachment again, after a failure.
    pub(crate) fn retry_message_attachment(&mut self, chat_id: String, message_id: String) {
        let key = (chat_id.clone(), message_id.clone());
        self.attachment_failures.remove(&key);
        self.store.invalidate_height(&message_id);
        self.attachment_download_attempted.remove(&key);
        self.store
            .set_message_attachment_path(&chat_id, &message_id, String::new());
        self.load_message_attachment(chat_id, message_id);
    }

    /// The attachment of a message, if it has one.
    ///
    /// The message can be in the open thread or in the statuses, which live in
    /// another list: the player and the download use the same attachment.
    pub(crate) fn message_attachment(
        &self,
        message_id: &str,
    ) -> Option<whatfast_protocol::AttachmentContent> {
        let attachment_of = |message: &whatfast_protocol::Message| match message.content.as_ref() {
            Some(whatfast_protocol::message::Content::Attachment(attachment)) => {
                Some(attachment.clone())
            }
            _ => None,
        };
        self.store
            .message(message_id)
            .and_then(attachment_of)
            .or_else(|| {
                self.store
                    .statuses()
                    .iter()
                    .flat_map(|group| group.messages.iter())
                    .find(|message| message.id == message_id)
                    .and_then(attachment_of)
            })
    }

    /// The attachment of a message, if it is a video.
    pub(crate) fn video_attachment(
        &self,
        message_id: &str,
    ) -> Option<whatfast_protocol::AttachmentContent> {
        self.message_attachment(message_id)
            .filter(crate::video::is_video)
    }

    /// El primer boton del video: reproduce, pausa o sigue donde estaba.
    ///
    /// El archivo que no esta en el disco se pide al sidecar y arranca solo
    /// cuando llega; el que ya esta se reproduce en la burbuja, sin abrir el
    /// reproductor del sistema.
    pub(crate) fn toggle_video_playback(
        &mut self,
        chat_id: String,
        message_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key: VideoKey = (chat_id, message_id);
        if self.video.is_for(&key) {
            // Con el archivo en camino, otro clic vuelve a empezar: si la
            // descarga se trabo, el usuario no queda encerrado.
            if self.video.waiting {
                self.stop_video();
            } else if self.video.is_running() {
                self.video_engine.pause();
                self.video.playing = false;
                cx.notify();
                return;
            } else if self.video.active {
                self.video_engine.resume();
                self.video.playing = true;
                cx.notify();
                return;
            }
        }
        self.stop_video();
        self.start_video_session(&key, window, cx);
        cx.notify();
    }

    /// Abre la sesion del video de un mensaje: con el archivo en el disco
    /// arranca ya, y sin el pide la descarga.
    /// Apaga o prende el sonido del video sin perder el volumen elegido.
    ///
    /// El boton mira lo que suena en la sesion, no la preferencia guardada:
    /// el video de un estado arranca en silencio aunque la preferencia sea
    /// con sonido, y el primer clic le devuelve el sonido a esa sesion.
    pub(crate) fn toggle_video_mute(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let silent = self.video.muted || self.video.volume <= 0.0;
        self.video_muted = !silent;
        // Prender el sonido con el volumen en cero no se oye: el boton
        // devuelve la mitad, que es lo que hace cualquier reproductor.
        if !self.video_muted && self.video_volume <= 0.0 {
            self.video_volume = 0.5;
            self.volume_slider.update(cx, |slider, cx| {
                slider.set_value(0.5, window, cx);
            });
        }
        self.apply_video_volume(cx);
    }

    /// El volumen que el usuario solto en la barra del reproductor.
    pub(crate) fn set_video_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        self.video_volume = volume.clamp(0.0, 1.0);
        // Mover la barra es pedir sonido: si estaba en silencio, vuelve.
        if self.video_volume > 0.0 {
            self.video_muted = false;
        }
        self.apply_video_volume(cx);
    }

    /// Lleva el volumen y el silencio al reproductor y a la burbuja.
    pub(crate) fn apply_video_volume(&mut self, cx: &mut Context<Self>) {
        self.video.volume = self.video_volume;
        self.video.muted = self.video_muted;
        self.video_engine.set_volume(self.video.effective_volume());
        cx.notify();
    }

    pub(crate) fn start_video_session(
        &mut self,
        key: &VideoKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(attachment) = self.video_attachment(&key.1) else {
            return;
        };
        let path = attachment.local_path.clone();
        self.video = VideoPlayback {
            key: Some(key.clone()),
            duration: attachment.duration_seconds as f32,
            ..Default::default()
        };
        // El video de un estado arranca en silencio: el visor se abre solo al
        // tocar la tarjeta y su sonido no puede tapar lo que el usuario esta
        // haciendo. El boton del reproductor lo enciende para esa sesion.
        let status = self.is_status_chat_id(&key.0);
        self.video.volume = self.video_volume;
        self.video.muted = status || self.video_muted;
        self.video_engine.set_volume(self.video.effective_volume());
        if !path.is_empty() && Path::new(&path).is_file() {
            self.video.path = path.clone();
            self.video.active = true;
            self.video.playing = true;
            self.video_engine.play(key.clone(), Path::new(&path));
            self.start_video_tick(window, cx);
            return;
        }
        // El archivo no esta: se baja (si no venia bajando ya) y el video
        // arranca cuando llega.
        let already_downloading = self.attachment_download_attempted.contains(key)
            && !self.attachment_failures.contains_key(key);
        self.store
            .set_message_attachment_path(&key.0, &key.1, String::new());
        self.video.waiting = true;
        self.attachment_play_requested = Some(key.clone());
        if !already_downloading {
            self.attachment_failures.remove(key);
            self.attachment_download_attempted.remove(key);
            self.store.invalidate_height(&key.1);
            self.load_message_attachment(key.0.clone(), key.1.clone());
        }
    }

    /// Abre el video en el visor que ocupa la ventana entera.
    ///
    /// Un video que todavia no esta en el disco arranca su descarga y el
    /// visor muestra la caja negra hasta que llega el primer cuadro.
    pub(crate) fn open_video_fullscreen(
        &mut self,
        chat_id: String,
        message_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key: VideoKey = (chat_id, message_id);
        if !self.video.is_for(&key) {
            self.stop_video();
            self.start_video_session(&key, window, cx);
        }
        self.video_fullscreen = true;
        cx.notify();
    }

    /// Cierra el visor del video y deja el reproductor en la burbuja.
    pub(crate) fn close_video_fullscreen(&mut self, cx: &mut Context<Self>) {
        self.video_fullscreen = false;
        cx.notify();
    }

    /// Unblocks a video that waited for an attachment that never arrived.
    pub(crate) fn fail_waiting_video(
        &mut self,
        key: &(String, String),
        message: impl Into<gpui::SharedString>,
    ) {
        if self.attachment_play_requested.as_ref() == Some(key) {
            self.attachment_play_requested = None;
            self.video.waiting = false;
            self.video.error = Some(message.into());
        }
    }

    /// Salta el reproductor de video a un segundo concreto (al tocar o arrastrar
    /// la barra de progreso, o al usar las flechas del teclado).
    pub(crate) fn seek_video(
        &mut self,
        key: VideoKey,
        seconds: f32,
        dispatch_engine: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fallback_duration = self
            .video_attachment(&key.1)
            .map_or(0.0, |attachment| attachment.duration_seconds as f32);
        let duration = if self.video.is_for(&key) {
            self.video.duration.max(fallback_duration)
        } else {
            fallback_duration
        };
        let target = if duration > 0.0 {
            seconds.clamp(0.0, duration)
        } else {
            seconds.max(0.0)
        };
        if !self.video.is_for(&key) || !self.video.active {
            if !dispatch_engine {
                return;
            }
            self.stop_video();
            self.start_video_session(&key, window, cx);
            if self.video.waiting {
                self.video_seek_pending = Some((key, target));
                cx.notify();
                return;
            }
            if !self.video.active {
                cx.notify();
                return;
            }
        }
        if self.video.waiting {
            self.video_seek_pending = Some((key, target));
            cx.notify();
            return;
        }
        self.video.position = target;
        if dispatch_engine {
            self.video.seek_generation += 1;
            self.video_engine.seek(target, self.video.seek_generation);
            self.video_seek_last_sent_at = Some(std::time::Instant::now());
        }
        cx.notify();
    }

    /// Adelanta o retrocede el video activo una cantidad de segundos.
    pub(crate) fn step_active_video(
        &mut self,
        delta_seconds: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.video.key.clone() else {
            return;
        };
        let target = self.video.position + delta_seconds;
        self.seek_video(key, target, true, window, cx);
    }

    /// Corta el video que se esta mirando.
    pub(crate) fn stop_video(&mut self) {
        if self.video.active {
            self.video_engine.stop();
        }
        self.attachment_play_requested = None;
        self.video_fullscreen = false;
        self.video_seek_dragging = None;
        self.video_seek_drag_bounds = None;
        self.video_seek_drag_duration = 0.0;
        self.video_seek_suppress_click = false;
        self.video_seek_last_sent_at = None;
        self.video_seek_pending = None;
        self.video = VideoPlayback::default();
    }

    /// El reloj que mueve los cuadros del video.
    pub(crate) fn start_video_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.video_tick {
            return;
        }
        self.video_tick = true;
        let view = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, window| {
            loop {
                // Con el video andando se mira cada cuadro; en pausa alcanza
                // con mirar de vez en cuando.
                let running = window.update(|_, cx| {
                    view.update(cx, |this, _| {
                        let step = if this.video.playing {
                            crate::video::TICK_MS
                        } else {
                            100
                        };
                        (this.video.active, step)
                    })
                });
                let Ok(Ok((active, step))) = running else {
                    break;
                };
                if !active {
                    break;
                }
                Timer::after(Duration::from_millis(step)).await;
                let painted = window.update(|_, cx| {
                    view.update(cx, |this, cx| {
                        this.tick_video(cx);
                        let active = this.video.active;
                        if !active {
                            this.video_tick = false;
                        }
                        active
                    })
                });
                match painted {
                    Ok(Ok(true)) => {}
                    _ => break,
                }
            }
            // Toda salida del reloj apaga la bandera: antes, un error de la
            // ventana o del modelo la dejaba en `true` y el siguiente video no
            // arrancaba su reloj.
            let _ = window.update(|_, cx| {
                view.update(cx, |this, _| {
                    this.video_tick = false;
                })
            });
        })
        .detach();
    }

    /// Recoge los cuadros que el hilo del video dejo listos.
    pub(crate) fn tick_video(&mut self, cx: &mut Context<Self>) {
        // A video is watched in its conversation: it stops when the chat
        // changes. A status is the exception: it is watched over whatever chat
        // is open.
        if let Some((chat_id, message_id)) = self.video.key.clone()
            && self.store.selected_chat_id.as_deref() != Some(chat_id.as_str())
            && !self.is_status_message(&message_id)
        {
            self.stop_video();
            cx.notify();
            return;
        }
        while let Some(event) = self.video_engine.try_recv() {
            match event {
                crate::video::VideoEvent::Duration { key, duration } => {
                    if self.video.is_for(&key) && duration > self.video.duration {
                        self.video.duration = duration;
                    }
                }
                crate::video::VideoEvent::Frame {
                    key,
                    frame,
                    position,
                    generation,
                } => {
                    if !self.video.is_for(&key) || generation < self.video.seek_generation {
                        continue;
                    }
                    if let Some(image) = crate::video::render_image(frame) {
                        self.video.frame = Some(image);
                    }
                    if self.video_seek_dragging.as_ref() != Some(&key) {
                        self.video.position = position;
                    }
                }
                crate::video::VideoEvent::Finished { key } => {
                    if self.video.is_for(&key) {
                        // El ultimo cuadro se queda en la burbuja, con el
                        // boton de reproducir otra vez.
                        self.video.playing = false;
                        self.video.active = false;
                        self.video.position = self.video.duration;
                    }
                }
                crate::video::VideoEvent::Failed { key, message } => {
                    // The engine explains the failure in English for the log;
                    // the bubble says it in one line the reader understands.
                    eprintln!("video: {message}");
                    if self.video.is_for(&key) {
                        self.video.error = Some(i18n::t("The video could not be played.").into());
                        self.video.playing = false;
                        self.video.active = false;
                        self.video.waiting = false;
                    }
                }
            }
        }
        cx.notify();
    }

    /// Opens the file of one attachment.
    ///
    /// The file that is already in the disk goes to the program of the
    /// system, and the one that is not there is asked for to the sidecar: it
    /// goes to the program of the system when it arrives.
    ///
    /// port: `openAttachment` of `tauri/src/state/app.ts` opens the file
    /// that is in the disk and downloads the one that is not there.
    pub(crate) fn open_message_attachment(
        &mut self,
        chat_id: String,
        message_id: String,
        cx: &mut Context<Self>,
    ) {
        let key = (chat_id.clone(), message_id.clone());
        // A download that failed before is asked again.
        if self.attachment_failures.remove(&key).is_some() {
            self.attachment_download_attempted.remove(&key);
            self.store.invalidate_height(&message_id);
        }
        let Some(attachment) = self.message_attachment(&message_id) else {
            // The message has no attachment: there is nothing to open.
            return;
        };
        let path = attachment.local_path;
        if !path.is_empty() && Path::new(&path).is_file() {
            self.open_file_with_the_system(&path, cx);
            return;
        }
        // The file is not in the disk: the path that the message had is
        // stale, and the file is asked for again.
        self.store
            .set_message_attachment_path(&chat_id, &message_id, String::new());
        self.attachment_open_requested = Some(key);
        self.load_message_attachment(chat_id, message_id);
    }

    /// Opens one file with the program of the system.
    ///
    /// port: the menu of the clip of the composer opens the file that the
    /// user chose with the same url (`file:///C:/...`).
    pub(crate) fn open_file_with_the_system(&mut self, path: &str, cx: &mut Context<Self>) {
        let url = format!("file:///{}", path.replace('\\', "/"));
        cx.open_url(&url);
    }

    /// Copies an attachment that is already on the disk into the folder of the
    /// downloads.
    ///
    /// When the settings do not name a folder, the system asks for one. The
    /// copy never overwrites a file: a number goes before the extension.
    pub(crate) fn save_message_attachment(
        &mut self,
        chat_id: String,
        message_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(attachment) = self.message_attachment(&message_id) else {
            self.store.toast_error = Some(i18n::t("That file is no longer available").into());
            cx.notify();
            return;
        };
        if !attachment.local_path.is_empty() && Path::new(&attachment.local_path).is_file() {
            let name = self.attachment_download_name(&message_id, &attachment);
            self.save_file_to_downloads(PathBuf::from(&attachment.local_path), name, window, cx);
            return;
        }
        // The file is not in the disk yet: the arrow asks for the download
        // and the copy happens when the file arrives, without opening it.
        let key = (chat_id.clone(), message_id.clone());
        self.store
            .set_message_attachment_path(&chat_id, &message_id, String::new());
        self.attachment_failures.remove(&key);
        self.attachment_download_attempted.remove(&key);
        self.store.invalidate_height(&message_id);
        self.attachment_save_requested = Some(key);
        self.load_message_attachment(chat_id, message_id);
        cx.notify();
    }

    /// Saves one picture of the viewer into the folder of the downloads.
    pub(crate) fn save_image_to_downloads(
        &mut self,
        path: String,
        caption: String,
        sticker: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if path.is_empty() || !Path::new(&path).is_file() {
            self.store.toast_error = Some(i18n::t("That file is no longer available").into());
            cx.notify();
            return;
        }
        let stem = {
            let caption = caption.trim();
            if caption.is_empty() {
                if sticker {
                    "sticker".to_string()
                } else {
                    "photo".to_string()
                }
            } else {
                caption.chars().take(60).collect::<String>()
            }
        };
        self.save_file_to_downloads(PathBuf::from(path), Some(stem), window, cx);
    }

    /// El nombre con el que se guarda un adjunto: el que trae el archivo, o
    /// el tipo y la fecha del mensaje cuando el backend no lo nombra (casi
    /// todos los audios), en vez del hash del cache.
    pub(crate) fn attachment_download_name(
        &self,
        message_id: &str,
        attachment: &whatfast_protocol::AttachmentContent,
    ) -> Option<String> {
        if !attachment.file_name.trim().is_empty() {
            return Some(attachment.file_name.clone());
        }
        let timestamp_ms = self
            .store
            .message(message_id)
            .map(|message| message.timestamp_ms)
            .filter(|timestamp| *timestamp > 0)?;
        let extension = Path::new(&attachment.local_path)
            .extension()
            .map(|extension| extension.to_string_lossy().into_owned())
            .unwrap_or_default();
        let kind = if attachment.voice_note {
            "nota-de-voz"
        } else {
            match attachment.kind.trim() {
                "audio" => "audio",
                "video" => "video",
                _ => "documento",
            }
        };
        let stamp = crate::helpers::file_stamp(timestamp_ms);
        Some(if extension.is_empty() {
            format!("{kind}-{stamp}")
        } else {
            format!("{kind}-{stamp}.{extension}")
        })
    }

    /// Copies one file into the folder of the downloads.
    ///
    /// "Download" never asks: the file goes to the folder of the settings, or
    /// to the folder of downloads of the system, the way WhatsApp does it. A
    /// dialog here left the copy waiting for an answer that the user did not
    /// expect, and the arrow looked like it saved nothing. Asking where is
    /// the "Save as…", which goes through its own dialog.
    pub(crate) fn save_file_to_downloads(
        &mut self,
        source: PathBuf,
        suggested_name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let directory = self.download_directory();
        self.copy_attachment_to(&source, &directory, suggested_name, window, cx);
    }

    /// Copies the file, with a number when the name is taken.
    ///
    /// The copy runs on the executor of the background: a video of a few
    /// hundred megabytes takes long enough to freeze the window if the bytes
    /// travelled in the thread of the interface.
    pub(crate) fn copy_attachment_to(
        &mut self,
        source: &Path,
        directory: &Path,
        suggested_name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The name of the profile wins: the cache of the backend names the
        // files by hash and the user expects the name of the document, or the
        // caption of the picture. A name without an extension takes the one
        // of the file that is copied.
        let mut name = suggested_name
            .as_deref()
            .map(sanitize_file_name)
            .filter(|name| !name.is_empty())
            .or_else(|| {
                source
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            });
        if let Some(name) = name.as_mut()
            && Path::new(name.as_str()).extension().is_none()
            && let Some(extension) = source.extension()
            && !extension.is_empty()
        {
            name.push('.');
            name.push_str(&extension.to_string_lossy());
        }
        let Some(name) = name else {
            self.store.toast_error = Some(i18n::t("The file could not be saved").into());
            return;
        };
        let stem = Path::new(&name)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| name.clone());
        let extension = Path::new(&name)
            .extension()
            .map(|extension| format!(".{}", extension.to_string_lossy()))
            .unwrap_or_default();
        let source = source.to_path_buf();
        let directory = directory.to_path_buf();
        let copy = cx.background_spawn(async move {
            // The name is reserved with `create_new`, which is atomic: two
            // files with the same name saved at once cannot pick the same
            // destination. In Windows `rename` replaces the target, so
            // checking `exists()` and then copying silently lost one.
            let destination = reserve_destination(&directory, &stem, &extension)?;
            // A copy that dies halfway leaves a `.part` file, never half
            // of the destination: the rename is the instant that makes
            // the file visible in the folder.
            let partial = directory.join(format!(".whatfast-{}.part", uuid::Uuid::new_v4()));
            let result = std::fs::copy(&source, &partial)
                .and_then(|_| std::fs::rename(&partial, &destination));
            if result.is_err() {
                let _ = std::fs::remove_file(&partial);
                // The destination was created by this copy: removing it
                // keeps the folder free of empty files after a failure.
                let _ = std::fs::remove_file(&destination);
            }
            if result.is_ok() {
                // copy trae la fecha del origen: el archivo que el usuario
                // acaba de guardar aparecia enterrado entre los viejos de la
                // carpeta, y parecia que no se habia guardado.
                if let Ok(file) = std::fs::OpenOptions::new().write(true).open(&destination) {
                    let _ = file.set_modified(std::time::SystemTime::now());
                }
            }
            result.map(|_| destination)
        });
        let view = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, window| {
            let result = copy.await;
            window
                .update(|_window, cx| {
                    view.update(cx, |this, cx| {
                        match result {
                            // El aviso de exito sólo sale con el archivo en
                            // su lugar: una copia que no dejó nada no puede
                            // decir que guardó.
                            Ok(destination) if destination.is_file() => {
                                this.store.toast_error = None;
                                this.store.toast_info = Some(i18n::t_args(
                                    "Saved to {path}",
                                    &[("path", &destination.display().to_string())],
                                ));
                                this.clear_toast_info_later(cx);
                            }
                            Ok(destination) => {
                                this.store.toast_error = Some(format!(
                                    "{}: {}",
                                    i18n::t("The file could not be saved"),
                                    destination.display()
                                ));
                            }
                            Err(error) => {
                                this.store.toast_error = Some(format!(
                                    "{}: {error}",
                                    i18n::t("The file could not be saved")
                                ));
                            }
                        }
                        cx.notify();
                    })
                    .ok()
                })
                .ok()
        })
        .detach();
    }

    /// Guarda una sola foto del mensaje. `always_prompt` fuerza el dialogo de
    /// "Guardar como", que es lo que pide la accion del mismo nombre.
    pub(crate) fn save_message_image(
        &mut self,
        chat_id: String,
        message_id: String,
        always_prompt: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_image_album(vec![(chat_id, message_id)], always_prompt, window, cx);
    }

    /// Guarda todas las fotos de un album con una sola carpeta y un solo
    /// aviso de progreso.
    pub(crate) fn save_image_album(
        &mut self,
        keys: Vec<(String, String)>,
        always_prompt: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if keys.is_empty() {
            return;
        }
        let batch_id = Uuid::new_v4().to_string();
        self.image_save_batches.insert(
            batch_id.clone(),
            ImageSaveBatch {
                total: keys.len(),
                done: 0,
                failed: 0,
                directory: PathBuf::new(),
            },
        );
        self.report_image_save_progress(0, keys.len());
        let configured = self.settings.download_dir.trim().to_string();
        if !configured.is_empty() && !always_prompt {
            let directory = PathBuf::from(configured);
            self.begin_image_album_save(keys, directory, batch_id, window, cx);
            return;
        }
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(i18n::t("Choose the folder for the downloads").into()),
        });
        let view = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, window| {
            let directory = selected
                .await
                .ok()
                .and_then(|paths| paths.ok())
                .flatten()
                .and_then(|mut paths| paths.pop());
            window
                .update(|window, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(directory) = directory {
                            this.begin_image_album_save(keys, directory, batch_id, window, cx);
                        } else {
                            // El usuario cancelo el dialogo: no queda ningun
                            // aviso de descarga colgado.
                            this.image_save_batches.remove(&batch_id);
                            this.store.toast_info = None;
                        }
                        cx.notify();
                    })
                    .ok()
                })
                .ok()
        })
        .detach();
    }

    /// Copia las fotos que ya estan en disco y pide las que no estan.
    pub(crate) fn begin_image_album_save(
        &mut self,
        keys: Vec<(String, String)>,
        directory: PathBuf,
        batch_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(batch) = self.image_save_batches.get_mut(&batch_id) {
            batch.directory = directory.clone();
        }
        for (chat_id, message_id) in keys {
            let Some(message) = self.store.message(&message_id).cloned() else {
                self.finish_image_save(&batch_id, false, cx);
                continue;
            };
            let Some(image) = message.content.as_ref().and_then(|content| match content {
                whatfast_protocol::message::Content::Image(image) => Some(image.clone()),
                _ => None,
            }) else {
                self.finish_image_save(&batch_id, false, cx);
                continue;
            };
            let viewer_path = image_viewer_path(&image);
            let row_path = image_row_path(&image);
            let source = if !viewer_path.is_empty() && self.store.media_exists(viewer_path) {
                viewer_path.to_string()
            } else if !row_path.is_empty() && self.store.media_exists(row_path) {
                row_path.to_string()
            } else {
                String::new()
            };
            let caption = message_text(&message).trim();
            let stem = if caption.is_empty() {
                "photo".to_string()
            } else {
                let cleaned = sanitize_file_name(&caption.chars().take(60).collect::<String>());
                if cleaned.is_empty() {
                    "photo".to_string()
                } else {
                    cleaned
                }
            };
            let raw_path = if viewer_path.is_empty() {
                row_path
            } else {
                viewer_path
            };
            // La extension es la del archivo en disco. Si la foto todavia no
            // se descargo no hay formato que copiar, y el nombre queda sin
            // extension: `copy_image_for_batch` le pone la del archivo que
            // llegue, sea PNG, WebP o JPEG.
            let extension = Path::new(raw_path)
                .extension()
                .map(|extension| extension.to_string_lossy().into_owned())
                .filter(|extension| !extension.is_empty());
            let suggested_name = match extension {
                Some(extension) => format!("{stem}.{extension}"),
                None => stem,
            };
            if !source.is_empty() && Path::new(&source).is_file() {
                self.copy_image_for_batch(
                    PathBuf::from(source),
                    directory.clone(),
                    suggested_name,
                    batch_id.clone(),
                    window,
                    cx,
                );
            } else {
                let key = (chat_id.clone(), message_id.clone());
                self.pending_image_saves.insert(
                    key.clone(),
                    PendingImageSave {
                        directory: directory.clone(),
                        suggested_name,
                        batch_id: batch_id.clone(),
                    },
                );
                self.image_failures.remove(&key);
                self.image_download_attempted.remove(&key);
                self.load_message_image(chat_id, message_id);
            }
        }
    }

    /// Copia una foto en segundo plano, sin repetir un nombre existente, y avisa
    /// al grupo al que pertenece cuando termina.
    pub(crate) fn copy_image_for_batch(
        &mut self,
        source: PathBuf,
        directory: PathBuf,
        suggested_name: String,
        batch_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut name = sanitize_file_name(&suggested_name);
        if name.is_empty() {
            name = source
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "photo.jpg".to_string());
        }
        if Path::new(&name).extension().is_none()
            && let Some(extension) = source.extension()
            && !extension.is_empty()
        {
            name.push('.');
            name.push_str(&extension.to_string_lossy());
        }
        let stem = Path::new(&name)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| name.clone());
        let extension = Path::new(&name)
            .extension()
            .map(|extension| format!(".{}", extension.to_string_lossy()))
            .unwrap_or_default();
        let copy = cx.background_spawn(async move {
            // El nombre se reserva con `create_new`, que es atomico: dos hilos
            // del mismo album que llegan con "photo.jpg" no pueden crear el
            // mismo archivo. En Windows `rename` sobrescribe el destino, asi
            // que comprobar `exists()` antes de copiar perdia fotos.
            let destination = match reserve_destination(&directory, &stem, &extension) {
                Ok(path) => path,
                Err(error) => return Err(error),
            };
            let partial = directory.join(format!(".whatfast-{}.part", uuid::Uuid::new_v4()));
            let result = std::fs::copy(&source, &partial)
                .and_then(|_| std::fs::rename(&partial, &destination));
            if result.is_err() {
                let _ = std::fs::remove_file(&partial);
                // El destino lo creo esta copia: se borra para no dejar un
                // archivo vacio con el nombre de la foto.
                let _ = std::fs::remove_file(&destination);
            }
            result
        });
        let view = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, window| {
            let result = copy.await;
            window
                .update(|_window, cx| {
                    view.update(cx, |this, cx| {
                        this.finish_image_save(&batch_id, result.is_ok(), cx);
                        cx.notify();
                    })
                    .ok()
                })
                .ok()
        })
        .detach();
    }

    /// Cuenta una foto del grupo y escribe el aviso final cuando llega la
    /// ultima.
    pub(crate) fn finish_image_save(
        &mut self,
        batch_id: &str,
        success: bool,
        cx: &mut Context<Self>,
    ) {
        let (total, done, failed, directory, finished) = {
            let Some(batch) = self.image_save_batches.get_mut(batch_id) else {
                return;
            };
            if success {
                batch.done += 1;
            } else {
                batch.failed += 1;
            }
            let done = batch.done + batch.failed;
            (
                batch.total,
                done,
                batch.failed,
                batch.directory.clone(),
                done >= batch.total,
            )
        };
        if !finished {
            self.report_image_save_progress(done, total);
            return;
        }
        self.image_save_batches.remove(batch_id);
        if failed == 0 {
            self.store.toast_error = None;
            self.store.toast_info = Some(i18n::t_args(
                "Saved {total} photos to {folder}",
                &[
                    ("total", &total.to_string()),
                    ("folder", &directory.display().to_string()),
                ],
            ));
        } else {
            self.store.toast_info = None;
            self.store.toast_error = Some(i18n::t("Some photos could not be downloaded").into());
        }
        self.clear_toast_info_later(cx);
        cx.notify();
    }

    pub(crate) fn report_image_save_progress(&mut self, done: usize, total: usize) {
        self.store.toast_error = None;
        self.store.toast_info = Some(i18n::t_args(
            "Downloading {done}/{total} photos…",
            &[("done", &done.to_string()), ("total", &total.to_string())],
        ));
    }

    /// Takes the green notice out after a moment.
    pub(crate) fn clear_toast_info_later(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            Timer::after(Duration::from_secs(4)).await;
            let _ = this.update(cx, |this, cx| {
                this.store.toast_info = None;
                cx.notify();
            });
        })
        .detach();
    }

    /// Publishes a status picture that was cropped, rotated and/or given caption/emojis.
    pub(crate) fn publish_edited_status(
        &mut self,
        edit: crate::media_editor::MediaEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = edit.path.clone();
        let caption = edit.caption.clone();
        let extension = source
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("png")
            .to_owned();
        let destination = whatfast_model::paths::data_dir()
            .join("edited")
            .join(format!("{}.{extension}", uuid::Uuid::new_v4()));
        let parent = destination
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .to_path_buf();
        let task_edit = edit.clone();
        let edited = cx.background_spawn(async move {
            std::fs::create_dir_all(parent)
                .map_err(|error| error.to_string())
                .and_then(|()| crate::media_editor::apply_media_edit(&task_edit, &destination))?;
            Ok::<std::path::PathBuf, String>(destination)
        });
        let state = self.status_strip.state();
        let view = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, window| {
            let prepared = edited.await;
            window
                .update(|_, cx| {
                    view.update(cx, |this, cx| {
                        if let Ok(destination) = prepared {
                            let path_str = destination.to_string_lossy().into_owned();
                            crate::statuses::publish_photo_status_with_caption(
                                this, &state, &path_str, &caption, cx,
                            );
                        }
                    })
                    .ok();
                })
                .ok();
        })
        .detach();
    }

    /// Deletes a status message (both from local store and from backend).
    pub(crate) fn delete_status(&mut self, message_id: &str, cx: &mut Context<Self>) {
        let chat_id = crate::statuses::statuses_chat_id(self);
        let mut groups = self.store.statuses().to_vec();
        let mut removed = false;
        for group in &mut groups {
            if let Some(pos) = group.messages.iter().position(|m| m.id == message_id) {
                group.messages.remove(pos);
                removed = true;
                break;
            }
        }
        if removed {
            groups.retain(|g| !g.messages.is_empty());
            self.store.set_statuses(chat_id, groups);
            if !message_id.starts_with("local-status-") {
                let _ = self.rpc.request_delete_message(
                    "status@broadcast".to_string(),
                    message_id.to_string(),
                    true,
                );
            }
            let state = self.status_strip.state();
            let mut inner = state.borrow_mut();
            if let Some(viewer) = inner.viewer.as_mut() {
                let groups_ref = self.store.statuses();
                if let Some(group) = groups_ref.get(viewer.group_index) {
                    if viewer.message_index >= group.messages.len() {
                        viewer.message_index = group.messages.len().saturating_sub(1);
                    }
                } else if !groups_ref.is_empty() {
                    viewer.group_index = viewer.group_index.min(groups_ref.len() - 1);
                    viewer.message_index = 0;
                } else {
                    inner.viewer = None;
                }
            }
            drop(inner);
            self.stop_video();
            self.store.toast_info = Some(i18n::t("Status deleted").into());
            cx.notify();
        }
    }
}
