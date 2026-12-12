//! Los ajustes: temas, perfiles, PIN, actualizacion y permisos.

use super::*;

impl Whatfast {
    /// Copies the fields of the interface into the settings and stores them.
    pub(crate) fn save_settings(&mut self) {
        self.settings.ui_scale = self.ui_scale;
        self.settings.density = self.density;
        self.settings.enter_to_send = self.enter_to_send;
        self.settings.split_view = self.split_view;
        self.settings.battery_saver = self.battery_saver;
        self.settings.do_not_disturb = self.do_not_disturb;
        self.settings.high_contrast = self.high_contrast;
        self.settings.reduced_motion = self.reduced_motion;
        self.settings.theme_id = self.theme_id.clone();
        self.settings.custom_themes = self
            .custom_themes
            .iter()
            .filter_map(|theme| serde_json::to_value(theme).ok())
            .collect();
        if let Err(error) = model_settings::save(&self.settings) {
            self.store.toast_error = Some(format!(
                "{}: {error}",
                i18n::t("Could not save the settings")
            ));
        }
    }

    /// Locks the window when the profile asks for it and the user has been
    /// idle long enough. Activity is stamped by the keystrokes and the pointer.
    pub(crate) fn check_auto_lock(&mut self, cx: &mut Context<Self>) {
        if self.locked
            || self.settings.app_lock_hash.is_empty()
            || !crate::app_lock::should_auto_lock(
                self.last_activity,
                self.settings.auto_lock_minutes,
            )
        {
            return;
        }
        self.lock_now(cx);
    }

    pub(crate) fn lock_now(&mut self, cx: &mut Context<Self>) {
        if !self.settings.app_lock_hash.is_empty() {
            self.locked = true;
            self.pin_buffer.clear();
            self.lock_error = None;
        } else {
            self.sidebar_view = SidebarView::Settings;
            self.store.toast_info = Some(i18n::t("Set an App Lock PIN in Settings first").into());
        }
        cx.notify();
    }

    pub(crate) fn export_active_chat_txt(&mut self, cx: &mut Context<Self>) {
        self.export_active_chat_as("txt", cx);
    }

    pub(crate) fn export_active_chat_as(&mut self, format: &str, cx: &mut Context<Self>) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            self.store.toast_error = Some(i18n::t("Select a conversation first").into());
            cx.notify();
            return;
        };
        let title = self
            .store
            .chat(&chat_id)
            .map(|c| c.title.clone())
            .unwrap_or_else(|| chat_id.clone());
        let messages = self.store.messages.clone();
        match crate::export::export_chat_file(&title, &messages, format) {
            Ok(path) => {
                self.store.toast_info =
                    Some(format!("{}: {}", i18n::t("Exported"), path.display()));
            }
            Err(err) => {
                self.store.toast_error = Some(i18n::t_args(
                    "The export failed: {error}",
                    &[("error", &err.to_string())],
                ));
            }
        }
        cx.notify();
    }

    /// Paints the active theme and measures the messages again.
    pub(crate) fn apply_active_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let theme = self.active_theme();
        let light = theme.appearance == ThemeAppearance::Light;
        Theme::change(
            if light {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            },
            Some(window),
            cx,
        );
        tokens::apply_theme(&theme, self.ui_scale, cx);
        tokens::apply_accessibility_colors(self.high_contrast, !light, cx);
        apply_theme_scale(self.ui_scale, window, cx);
        self.store.invalidate_all_message_heights();
        cx.notify();
    }

    /// Chooses one theme of the catalog.
    pub(crate) fn select_theme(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.theme_id = id;
        self.apply_active_theme(window, cx);
        self.save_settings();
    }

    pub(crate) fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The quick button walks between the two palettes of the app; the
        // settings panel is the place for the rest of the catalog.
        let light = self.active_theme().appearance == ThemeAppearance::Light;
        let id = if light {
            "whatsapp-dark"
        } else {
            "whatsapp-light"
        };
        self.select_theme(id.to_string(), window, cx);
    }

    pub(crate) fn set_ui_scale(&mut self, scale: f32, window: &mut Window, cx: &mut Context<Self>) {
        self.ui_scale = normalized_ui_scale(scale);
        apply_theme_scale(self.ui_scale, window, cx);
        self.store.invalidate_all_message_heights();
        self.save_settings();
        cx.notify();
    }

    pub(crate) fn adjust_ui_scale(
        &mut self,
        delta: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_ui_scale(self.ui_scale + delta, window, cx);
    }

    /// Chooses the language of the interface.
    pub(crate) fn set_language(
        &mut self,
        code: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !i18n::set_language(&code) {
            return;
        }
        self.settings.language = code;
        self.refresh_placeholders(window, cx);
        self.save_settings();
        cx.notify();
    }

    /// Rewrites the placeholders after a change of language.
    ///
    /// The placeholder is a value of the input, so it does not follow the
    /// global language on its own.
    pub(crate) fn refresh_placeholders(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |input, cx| {
            input.set_placeholder(i18n::t("Type a message"), window, cx)
        });
        self.emoji_search.update(cx, |input, cx| {
            input.set_placeholder(i18n::t("Search emoji"), window, cx)
        });
        self.search_input.update(cx, |input, cx| {
            input.set_placeholder(i18n::t("Search or start a new chat"), window, cx)
        });
    }

    /// The air between the rows of the list and the messages.
    pub(crate) fn set_density(&mut self, density: Density, cx: &mut Context<Self>) {
        if self.density == density {
            return;
        }
        self.density = density;
        self.store.invalidate_all_message_heights();
        self.save_settings();
        cx.notify();
    }

    /// Whether a plain Enter sends the message.
    pub(crate) fn set_enter_to_send(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.enter_to_send == enabled {
            return;
        }
        self.enter_to_send = enabled;
        self.save_settings();
        cx.notify();
    }

    /// Whether a message in the background shows a toast of the system.
    pub(crate) fn set_notifications(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.settings.notifications_enabled == enabled {
            return;
        }
        self.settings.notifications_enabled = enabled;
        self.save_settings();
        cx.notify();
    }

    /// Whether the toast includes the text of the message.
    pub(crate) fn set_notification_previews(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.settings.notification_previews == enabled {
            return;
        }
        self.settings.notification_previews = enabled;
        self.save_settings();
        cx.notify();
    }

    /// Whether the chat list stays beside the conversation on narrow windows.
    pub(crate) fn set_split_view(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.split_view == enabled {
            return;
        }
        self.split_view = enabled;
        self.save_settings();
        cx.notify();
    }

    /// Whether the wallpaper and the smooth scroll are off.
    pub(crate) fn set_battery_saver(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.battery_saver == enabled {
            return;
        }
        self.battery_saver = enabled;
        self.images
            .update(cx, |cache, _| cache.set_battery_saver(enabled));
        if enabled {
            self.stop_smooth_scroll(ScrollSurface::Messages);
            self.stop_smooth_scroll(ScrollSurface::ChatList);
        }
        self.save_settings();
        cx.notify();
    }

    /// Whether the view of the statuses shows the gallery of every author.
    ///
    /// Turning it on fetches the media of the statuses already in the store:
    /// the gallery paints all of them together, so the photos have to be on
    /// disk before the cards ask for them.
    pub(crate) fn set_statuses_gallery(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.settings.statuses_gallery == enabled {
            return;
        }
        self.settings.statuses_gallery = enabled;
        self.save_settings();
        if enabled {
            self.download_status_media();
        }
        cx.notify();
    }

    /// Sets whether the app asks for a newer release when it starts.
    pub(crate) fn set_check_updates(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.check_updates == enabled {
            return;
        }
        self.check_updates = enabled;
        self.settings.check_updates = enabled;
        self.save_settings();
        cx.notify();
    }

    /// Asks the release for a newer version.
    ///
    /// The request lives in its own thread: the check waits on the network,
    /// and the window keeps painting while it does. `automatic` is the check
    /// of the start: it only tells the user when it finds something.
    pub(crate) fn start_update_check(&mut self, automatic: bool, cx: &mut Context<Self>) {
        if matches!(
            self.update_phase,
            UpdatePhase::Checking
                | UpdatePhase::Downloading
                | UpdatePhase::Installing
                | UpdatePhase::Ready
        ) {
            return;
        }
        if !crate::update::enabled() {
            self.update_phase = UpdatePhase::Failed;
            self.update_error = i18n::t("The automatic update is off in this copy.").to_string();
            cx.notify();
            return;
        }
        let Some(manifest_name) = crate::update::platform_manifest() else {
            self.update_phase = UpdatePhase::Unsupported;
            cx.notify();
            return;
        };
        self.update_phase = UpdatePhase::Checking;
        self.update_error.clear();
        self.update_received = 0;
        self.update_total = 0;
        cx.notify();
        let (sender, receiver) = async_channel::unbounded();
        let base = crate::update::base_url();
        let name = manifest_name.to_string();
        let started = std::thread::Builder::new()
            .name("whatfast-update-check".to_string())
            .spawn(move || {
                let event = match crate::update::check(&base, &name) {
                    Ok(Some(manifest)) => crate::update::Event::Found(manifest),
                    Ok(None) => crate::update::Event::Current,
                    Err(error) => crate::update::Event::Failed(error),
                };
                let _ = sender.send_blocking(event);
            });
        if started.is_err() {
            self.update_phase = UpdatePhase::Failed;
            self.update_error = i18n::t("The update could not be checked.").to_string();
            cx.notify();
            return;
        }
        self.watch_update(receiver, automatic, cx);
    }

    /// Follows the events of the thread of the update until it ends.
    pub(crate) fn watch_update(
        &mut self,
        receiver: async_channel::Receiver<crate::update::Event>,
        automatic: bool,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            while let Ok(event) = receiver.recv().await {
                let Ok(keep) =
                    this.update(cx, |this, cx| this.on_update_event(event, automatic, cx))
                else {
                    break;
                };
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    /// Paints one note of the update thread in the state of the panel.
    pub(crate) fn on_update_event(
        &mut self,
        event: crate::update::Event,
        automatic: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        match event {
            crate::update::Event::Found(manifest) => {
                self.update_version = manifest.version.clone();
                self.update_manifest = Some(manifest);
                self.update_phase = UpdatePhase::Available;
                self.update_error.clear();
                if automatic {
                    self.store.toast_info = Some(i18n::t_args(
                        "Whatfast {version} is available. Open Settings, Updates.",
                        &[("version", &self.update_version)],
                    ));
                    self.clear_toast_info_later(cx);
                }
            }
            crate::update::Event::Current => {
                self.update_phase = UpdatePhase::UpToDate;
                self.update_error.clear();
            }
            crate::update::Event::Failed(error) => {
                self.update_phase = UpdatePhase::Failed;
                self.update_error = error;
            }
            crate::update::Event::Progress { received, total } => {
                self.update_phase = UpdatePhase::Downloading;
                self.update_received = received;
                self.update_total = total;
            }
            crate::update::Event::Downloaded(folder) => {
                self.update_phase = UpdatePhase::Ready;
                self.update_staging = Some(folder);
                self.update_ready_at = Some(Instant::now());
                self.update_received = 0;
                self.update_total = 0;
                self.store.toast_info = Some(i18n::t_args(
                    "Whatfast {version} is ready. Restart from Settings, Updates.",
                    &[("version", &self.update_version)],
                ));
                self.clear_toast_info_later(cx);
            }
        }
        cx.notify();
        true
    }

    /// Downloads the two files of the release that the check found.
    pub(crate) fn start_update_download(&mut self, cx: &mut Context<Self>) {
        if self.update_phase != UpdatePhase::Available {
            return;
        }
        let Some(manifest) = self.update_manifest.clone() else {
            return;
        };
        self.update_phase = UpdatePhase::Downloading;
        self.update_error.clear();
        self.update_received = 0;
        self.update_total = 0;
        cx.notify();
        let (sender, receiver) = async_channel::unbounded();
        let base = crate::update::base_url();
        let staging = crate::update::staging_root();
        let started = std::thread::Builder::new()
            .name("whatfast-update-download".to_string())
            .spawn(move || {
                let mut last = 0u64;
                let progress_sender = sender.clone();
                let mut progress = move |received: u64, total: u64| {
                    // One note per half a megabyte keeps the interface from
                    // repainting for every chunk of 64 KiB.
                    if received.saturating_sub(last) >= 512 * 1024
                        || (total > 0 && received == total)
                    {
                        last = received;
                        let _ = progress_sender
                            .send_blocking(crate::update::Event::Progress { received, total });
                    }
                };
                let event = match crate::update::download(&manifest, &base, &staging, &mut progress)
                {
                    Ok(folder) => crate::update::Event::Downloaded(folder),
                    Err(error) => crate::update::Event::Failed(error),
                };
                let _ = sender.send_blocking(event);
            });
        if started.is_err() {
            self.update_phase = UpdatePhase::Failed;
            self.update_error = i18n::t("The update could not be downloaded.").to_string();
            cx.notify();
            return;
        }
        self.watch_update(receiver, false, cx);
    }

    /// Replaces the two executables with the downloaded ones and starts the
    /// new copy.
    pub(crate) fn install_update(&mut self, cx: &mut Context<Self>) {
        if self.update_phase != UpdatePhase::Ready {
            return;
        }
        // `update_phase` already rejects a second click: it becomes
        // `Installing` below. The old 1500 ms sleep only hid the click and
        // left no message when the user tried again.
        let (Some(manifest), Some(staging)) =
            (self.update_manifest.clone(), self.update_staging.clone())
        else {
            return;
        };
        self.update_phase = UpdatePhase::Installing;
        self.update_error.clear();
        cx.notify();
        // The sidecar runs the executable of the backend: it has to end
        // before the files move. The interface is about to exit, so a
        // backend that does not answer is not a reason to stay.
        self.save_drafts_now();
        self.rpc.stop_backend();
        let exe = std::env::current_exe().unwrap_or_default();
        match crate::update::install(&manifest, &staging, &exe) {
            Ok(installed) => {
                // The download is spent: a restart must never offer the same
                // files again, even if the new build reports the old version.
                let _ = std::fs::remove_dir_all(&staging);
                // The new copy takes the lock that this one releases, and the
                // exit is immediate: this process must never write the lock
                // file again.
                crate::instance::release();
                let _ = std::process::Command::new(&installed).spawn();
                std::process::exit(0);
            }
            Err(error) => {
                self.update_phase = UpdatePhase::Failed;
                // The sidecar was stopped to move its executable. A failed
                // swap must bring it back, or the window stays without a
                // backend until the app is closed and opened again.
                match self.rpc.restart_backend() {
                    Ok(()) => {
                        self.update_error = error;
                        report_failed_request(&mut self.store, self.rpc.request_reconnect());
                    }
                    Err(restart) => {
                        self.update_error = format!("{error} · {restart}");
                        self.store.toast_error = Some(i18n::t_args(
                            "The update failed: {error}",
                            &[("error", &self.update_error)],
                        ));
                    }
                }
                cx.notify();
            }
        }
    }

    /// Sets the directory of "Save to folder"; `None` asks every time.
    pub(crate) fn set_download_dir(&mut self, directory: Option<PathBuf>, cx: &mut Context<Self>) {
        self.settings.download_dir = directory
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.save_settings();
        cx.notify();
    }

    /// Asks the user for the directory of the downloads.
    pub(crate) fn choose_download_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(i18n::t("Choose the folder for the downloads").into()),
        });
        let view = cx.entity();
        cx.spawn_in(window, async move |_, window| {
            let paths = selected.await.ok()?.ok()??;
            let path = paths.into_iter().next()?;
            window
                .update(|_window, cx| {
                    view.update(cx, |this, cx| {
                        this.set_download_dir(Some(path), cx);
                        cx.notify();
                    })
                })
                .ok()
        })
        .detach();
    }

    /// Makes a custom theme from the one in use, so the user can paint it.
    pub(crate) fn create_custom_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut theme = self.active_theme();
        let count = self.custom_themes.len() + 1;
        let number = count.to_string();
        theme.id = format!("custom-{}", Uuid::new_v4());
        theme.name = i18n::t_args("My theme {count}", &[("count", &number)]);
        // A theme of the user is not builtin: the catalog can edit or delete
        // it, and the builtin ones stay read-only.
        theme.builtin = None;
        let id = theme.id.clone();
        self.custom_themes.push(theme);
        self.theme_id = id.clone();
        self.editing_theme = Some(id);
        self.apply_active_theme(window, cx);
        self.save_settings();
    }

    /// Deletes one custom theme.
    pub(crate) fn delete_custom_theme(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.custom_themes.retain(|theme| theme.id != id);
        if self.theme_id == id {
            // Back to the palette of the app, which always exists.
            self.theme_id.clear();
        }
        if self.editing_theme.as_deref() == Some(id) {
            self.editing_theme = None;
        }
        self.apply_active_theme(window, cx);
        self.save_settings();
    }

    /// Paints the accent of a custom theme with one color of the palette.
    pub(crate) fn set_theme_accent(
        &mut self,
        id: &str,
        color: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hex = format!("#{color:06x}");
        if let Some(theme) = self.custom_themes.iter_mut().find(|theme| theme.id == id) {
            theme.tokens.set(ThemeToken::Accent, &hex);
            theme
                .tokens
                .set(ThemeToken::AccentHover, &shade_color(color, 0.82));
            theme
                .tokens
                .set(ThemeToken::AccentSoft, &rgba_color(color, 0.18));
            theme
                .tokens
                .set(ThemeToken::AccentFg, accent_foreground(color));
            theme.tokens.set(ThemeToken::QuoteBar, &hex);
        }
        if self.theme_id == id {
            self.apply_active_theme(window, cx);
        }
        self.save_settings();
        cx.notify();
    }

    /// Sets the radius of the bubbles; `None` keeps the one of the theme.
    pub(crate) fn set_bubble_radius(&mut self, radius: Option<f32>, cx: &mut Context<Self>) {
        self.settings.bubble_radius = radius.unwrap_or(-1.0);
        self.settings.normalize();
        self.store.invalidate_all_message_heights();
        self.save_settings();
        cx.notify();
    }

    /// Sets the widest bubble, as a part of the width of the thread;
    /// `None` keeps the width of the reference.
    pub(crate) fn set_bubble_width(&mut self, width: Option<f32>, cx: &mut Context<Self>) {
        self.settings.bubble_width = width.unwrap_or(-1.0);
        self.settings.normalize();
        self.store.invalidate_all_message_heights();
        self.save_settings();
        cx.notify();
    }

    /// Sets the size of the text of the messages, as a part of the one of
    /// the interface.
    pub(crate) fn set_message_font_scale(&mut self, scale: f32, cx: &mut Context<Self>) {
        self.settings.message_font_scale = scale;
        self.settings.normalize();
        self.store.invalidate_all_message_heights();
        self.save_settings();
        cx.notify();
    }

    /// Chooses where the background of the conversation comes from.
    pub(crate) fn set_chat_background(
        &mut self,
        background: ChatBackground,
        cx: &mut Context<Self>,
    ) {
        if self.settings.chat_background == background && background == ChatBackground::Image {
            return;
        }
        self.settings.chat_background = background;
        // Elegir el patron o el fondo del tema saca la imagen: si quedara el
        // nombre, volver a la galeria mostraria una imagen que no se pinta.
        if background != ChatBackground::Image {
            self.settings.chat_wallpaper.clear();
        }
        self.save_settings();
        cx.notify();
    }

    /// Refresca la lista de cuentas y limpia el error anterior.
    pub(crate) fn refresh_profiles(&mut self, cx: &mut Context<Self>) {
        self.profiles = crate::profiles::list();
        self.profile_error = None;
        cx.notify();
    }

    /// Abre una cuenta en su propia ventana, con su propio sidecar.
    pub(crate) fn open_profile_window(&mut self, target: Option<String>, cx: &mut Context<Self>) {
        match crate::profiles::open(target.as_deref()) {
            Ok(()) => self.profile_error = None,
            Err(error) => self.profile_error = Some(error.to_string()),
        }
        cx.notify();
    }

    /// Cambia esta ventana a otra cuenta: el proceso se relanza con el perfil
    /// nuevo y esta instancia suelta su lock antes de irse.
    ///
    /// Solo se ofrece para una cuenta que no este abierta en otra ventana: dos
    /// sidecars de la misma sesion se pelearian por la base.
    pub(crate) fn switch_profile(&mut self, target: Option<String>, cx: &mut Context<Self>) {
        match crate::profiles::open(target.as_deref()) {
            Ok(()) => {
                crate::instance::release();
                cx.quit();
            }
            Err(error) => {
                self.profile_error = Some(error.to_string());
                cx.notify();
            }
        }
    }

    /// Crea una cuenta con el nombre libre siguiente y la abre para vincular
    /// el telefono desde ese perfil.
    pub(crate) fn add_profile(&mut self, cx: &mut Context<Self>) {
        let name = crate::profiles::next_name(&self.profiles);
        match crate::profiles::create(&name) {
            Ok(()) => {
                self.refresh_profiles(cx);
                self.open_profile_window(Some(name), cx);
            }
            Err(error) => {
                self.profile_error = Some(error.to_string());
                cx.notify();
            }
        }
    }

    /// Paints the plain background of the conversation; an empty value asks
    /// the theme.
    pub(crate) fn set_chat_background_color(&mut self, color: String, cx: &mut Context<Self>) {
        self.settings.chat_background_color = color;
        self.settings.normalize();
        self.save_settings();
        cx.notify();
    }

    /// Puts a picture behind the messages. The path is relative to the
    /// profile, the same way a picture picked by the user is saved.
    pub(crate) fn set_chat_wallpaper(&mut self, relative: String, cx: &mut Context<Self>) {
        self.settings.chat_wallpaper = relative;
        self.settings.chat_background = ChatBackground::Image;
        self.settings.normalize();
        self.save_settings();
        cx.notify();
    }

    /// Picks one of the pictures that ship with the app.
    pub(crate) fn select_gallery_wallpaper(&mut self, id: &'static str, cx: &mut Context<Self>) {
        if whatfast_assets::by_id(id).is_none() {
            return;
        }
        whatfast_assets::ensure_installed();
        self.set_chat_wallpaper(whatfast_assets::relative_path(id), cx);
    }

    /// Asks the user for the image of the background.
    ///
    /// The image is copied into the profile, so moving the profile or
    /// importing a theme never breaks it: the setting keeps a name relative
    /// to the profile, never the path the user picked.
    pub(crate) fn choose_chat_wallpaper(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(i18n::t("Choose an image for the background").into()),
        });
        let view = cx.entity();
        cx.spawn_in(window, async move |_, window| {
            let paths = selected.await.ok()?.ok()??;
            let path = paths.into_iter().next()?;
            window
                .update(|window, cx| {
                    view.update(cx, |this, cx| {
                        this.copy_chat_wallpaper(&path, window, cx);
                        cx.notify();
                    })
                })
                .ok()
        })
        .detach();
    }

    /// Copies an image into the profile and makes it the background.
    pub(crate) fn copy_chat_wallpaper(
        &mut self,
        path: &Path,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let extension = path
            .extension()
            .map(|extension| extension.to_string_lossy().to_lowercase())
            .filter(|extension| matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "webp"))
            .unwrap_or_else(|| "png".to_string());
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.store.toast_error =
                    Some(format!("{}: {error}", i18n::t("Could not read the image")));
                return;
            }
        };
        // The name is the hash of the content: the same picture picked
        // twice is one file, and the name never depends on the folder.
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&bytes, &mut hasher);
        let name = format!("{:016x}.{extension}", std::hash::Hasher::finish(&hasher));
        let directory = whatfast_model::paths::config_dir().join("wallpapers");
        if let Err(error) = std::fs::create_dir_all(&directory)
            .and_then(|()| std::fs::write(directory.join(&name), &bytes))
        {
            self.store.toast_error =
                Some(format!("{}: {error}", i18n::t("Could not copy the image")));
            return;
        }
        self.set_chat_wallpaper(format!("wallpapers/{name}"), cx);
    }

    /// How solid the image of the background is.
    pub(crate) fn set_chat_wallpaper_opacity(&mut self, opacity: f32, cx: &mut Context<Self>) {
        self.settings.chat_wallpaper_opacity = opacity;
        self.settings.normalize();
        self.save_settings();
        cx.notify();
    }

    /// Takes the image of the background out, back to the pattern.
    pub(crate) fn clear_chat_wallpaper(&mut self, cx: &mut Context<Self>) {
        self.set_chat_background(ChatBackground::Pattern, cx);
    }

    /// Copies a theme under a new name, so the user paints a copy instead of
    /// starting from an empty palette.
    pub(crate) fn duplicate_theme(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = whatfast_core::theme::builtin_themes()
            .iter()
            .find(|theme| theme.id == id)
            .cloned()
            .or_else(|| {
                self.custom_themes
                    .iter()
                    .find(|theme| theme.id == id)
                    .cloned()
            });
        let Some(source) = source else {
            return;
        };
        let count = self.custom_themes.len() + 1;
        let number = count.to_string();
        let name = i18n::t_args("My theme {count}", &[("count", &number)]);
        let mut theme = whatfast_core::theme::clone_theme(&source, &name);
        theme.id = format!("custom-{}", Uuid::new_v4());
        let id = theme.id.clone();
        self.custom_themes.push(theme);
        self.theme_id = id.clone();
        self.editing_theme = Some(id);
        self.editing_token = None;
        self.apply_active_theme(window, cx);
        self.save_settings();
    }

    /// Writes the JSON of a theme where the user picks.
    pub(crate) fn export_theme(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let theme = whatfast_core::theme::builtin_themes()
            .iter()
            .find(|theme| theme.id == id)
            .cloned()
            .or_else(|| {
                self.custom_themes
                    .iter()
                    .find(|theme| theme.id == id)
                    .cloned()
            });
        let Some(theme) = theme else {
            return;
        };
        let json = whatfast_core::theme::export_theme(&theme);
        let directory = if self.settings.download_dir.trim().is_empty() {
            whatfast_model::paths::config_dir()
        } else {
            PathBuf::from(self.settings.download_dir.trim())
        };
        let suggested = format!("{}.json", theme.id);
        let selected = cx.prompt_for_new_path(&directory, Some(&suggested));
        let view = cx.entity();
        cx.spawn_in(window, async move |_, window| {
            let path = selected.await.ok()?.ok()??;
            let failure = std::fs::write(&path, json)
                .err()
                .map(|error| error.to_string());
            window
                .update(|_, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(error) = failure {
                            this.store.toast_error =
                                Some(format!("{}: {error}", i18n::t("Could not save the theme")));
                        }
                        cx.notify();
                    })
                })
                .ok()
        })
        .detach();
    }

    /// Reads a theme file of the user and adds it to the catalog.
    ///
    /// The file is normalized on the way in: a token that is not a plain
    /// value falls back to the one of the base theme, so a theme file cannot
    /// paint something the window cannot read.
    pub(crate) fn import_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(i18n::t("Choose a theme file").into()),
        });
        let view = cx.entity();
        cx.spawn_in(window, async move |_, window| {
            let path = selected.await.ok()?.ok()??.into_iter().next()?;
            let text = std::fs::read_to_string(&path).ok()?;
            let value: serde_json::Value = serde_json::from_str(&text).ok()?;
            window
                .update(|window, cx| {
                    view.update(cx, |this, cx| {
                        this.add_imported_theme(value, window, cx);
                        cx.notify();
                    })
                })
                .ok()
        })
        .detach();
    }

    /// Adds the theme of a file, with an id of its own.
    pub(crate) fn add_imported_theme(
        &mut self,
        value: serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut theme) = whatfast_core::theme::normalize_theme(&value) else {
            self.store.toast_error = Some(i18n::t("That file is not a theme").to_string());
            return;
        };
        theme.id = format!("custom-{}", Uuid::new_v4());
        theme.builtin = None;
        let id = theme.id.clone();
        self.custom_themes.push(theme);
        self.theme_id = id.clone();
        self.editing_theme = Some(id);
        self.editing_token = None;
        self.apply_active_theme(window, cx);
        self.save_settings();
    }

    /// Starts editing one token of the theme being edited.
    pub(crate) fn begin_editing_token(
        &mut self,
        token: ThemeToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let theme = self.editing_theme.as_deref().and_then(|id| {
            self.custom_themes
                .iter()
                .find(|theme| theme.id == id)
                .cloned()
        });
        let Some(theme) = theme else {
            return;
        };
        let value = theme.tokens.get(token).to_string();
        self.editing_token = Some(token);
        self.theme_token_draft = value.clone();
        self.theme_token_input.update(cx, |input, cx| {
            input.set_value(value, window, cx);
        });
        cx.notify();
    }

    /// Writes the value of the field into the token being edited.
    ///
    /// The value is checked before it lands: a theme file cannot carry a
    /// declaration, and the same rule holds for the field.
    pub(crate) fn apply_theme_token(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(token), Some(id)) = (self.editing_token, self.editing_theme.clone()) else {
            return;
        };
        let value = self.theme_token_draft.trim().to_string();
        if value.is_empty() {
            return;
        }
        if let Some(theme) = self.custom_themes.iter_mut().find(|theme| theme.id == id) {
            theme.tokens.set(token, &value);
        }
        if self.theme_id == id {
            self.apply_active_theme(window, cx);
        }
        self.save_settings();
    }

    /// Opens the dialog that confirms the logout of the menu of the chats.
    pub(crate) fn ask_logout(&mut self, cx: &mut Context<Self>) {
        self.chat_list_menu = false;
        self.confirm_logout_open = true;
        cx.notify();
    }

    /// Checks the PIN of the lock screen and opens the window.
    pub(crate) fn try_unlock(&mut self, cx: &mut Context<Self>) {
        let pin = self.pin_buffer.clone();
        if crate::app_lock::verify(
            &pin,
            &self.settings.app_lock_salt,
            &self.settings.app_lock_hash,
        ) {
            self.locked = false;
            self.lock_error = None;
        } else {
            self.lock_error = Some(i18n::t("Wrong PIN. Try again.").to_string());
        }
        self.pin_buffer.clear();
        cx.notify();
    }

    /// Takes one key of the lock screen: the digits, backspace and enter. It
    /// returns whether the key belonged to the screen.
    pub(crate) fn lock_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        match key {
            "enter" => self.try_unlock(cx),
            "backspace" => {
                self.pin_buffer.pop();
                self.lock_error = None;
                cx.notify();
            }
            "escape" => {}
            _ => {
                let mut characters = key.chars();
                let (Some(character), None) = (characters.next(), characters.next()) else {
                    return false;
                };
                if !character.is_ascii_digit()
                    || self.pin_buffer.len() >= crate::app_lock::MAX_PIN_LENGTH
                {
                    return false;
                }
                self.pin_buffer.push(character);
                self.lock_error = None;
                cx.notify();
            }
        }
        true
    }

    /// Opens the PIN dialog: the setup when there is no PIN yet, and the
    /// removal when there is one.
    pub(crate) fn open_pin_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chat_list_menu = false;
        let mode = if self.settings.app_lock_hash.is_empty() {
            PinDialogMode::Enable
        } else {
            PinDialogMode::Disable
        };
        let pin = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::t("PIN"))
                .masked(true)
        });
        let repeat = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::t("Repeat the PIN"))
                .masked(true)
        });
        pin.update(cx, |input, cx| input.focus(window, cx));
        self.pin_dialog = Some(PinDialog {
            mode,
            pin,
            repeat,
            error: None,
        });
        cx.notify();
    }

    /// Closes the PIN dialog without a change.
    pub(crate) fn close_pin_dialog(&mut self, cx: &mut Context<Self>) {
        self.pin_dialog = None;
        cx.notify();
    }

    /// Stores the new PIN, or deletes the one that was there.
    pub(crate) fn submit_pin_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.pin_dialog.as_ref() else {
            return;
        };
        let pin = dialog.pin.read(cx).value().trim().to_string();
        let repeat = dialog.repeat.read(cx).value().trim().to_string();
        match dialog.mode {
            PinDialogMode::Enable => {
                if !crate::app_lock::is_valid_pin(&pin) {
                    if let Some(dialog) = self.pin_dialog.as_mut() {
                        dialog.error = Some(i18n::t("The PIN needs 4 to 8 digits").to_string());
                    }
                    cx.notify();
                    return;
                }
                if pin != repeat {
                    if let Some(dialog) = self.pin_dialog.as_mut() {
                        dialog.error = Some(i18n::t("The two PINs are not the same").to_string());
                    }
                    cx.notify();
                    return;
                }
                let salt = crate::app_lock::new_salt();
                let hash = crate::app_lock::hash_pin(&pin, &salt);
                self.settings.app_lock_salt = salt;
                self.settings.app_lock_hash = hash;
            }
            PinDialogMode::Disable => {
                if !crate::app_lock::verify(
                    &pin,
                    &self.settings.app_lock_salt,
                    &self.settings.app_lock_hash,
                ) {
                    if let Some(dialog) = self.pin_dialog.as_mut() {
                        dialog.error = Some(i18n::t("Wrong PIN. Try again.").to_string());
                    }
                    cx.notify();
                    return;
                }
                self.settings.app_lock_salt.clear();
                self.settings.app_lock_hash.clear();
                self.locked = false;
            }
        }
        self.pin_dialog = None;
        self.save_settings();
        cx.notify();
    }

    /// Opens the dialog that creates a group, from the menu of the column.
    pub(crate) fn open_create_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chat_list_menu = false;
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(i18n::t("Group name")));
        name.update(cx, |input, cx| input.focus(window, cx));
        let filter =
            cx.new(|cx| InputState::new(window, cx).placeholder(i18n::t("Search participants")));
        self.create_group = Some(CreateGroupState {
            name,
            filter,
            selected: HashSet::new(),
            pending: false,
        });
        cx.notify();
    }

    /// Closes the group dialog without creating anything.
    pub(crate) fn close_create_group(&mut self, cx: &mut Context<Self>) {
        self.create_group = None;
        cx.notify();
    }

    /// Marks or unmarks one contact of the list of the group.
    pub(crate) fn toggle_group_participant(&mut self, jid: String, cx: &mut Context<Self>) {
        let Some(state) = self.create_group.as_mut() else {
            return;
        };
        if !state.selected.remove(&jid) {
            state.selected.insert(jid);
        }
        cx.notify();
    }

    /// Sends the creation of the group with the name and the marked contacts.
    pub(crate) fn submit_create_group(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.create_group.as_ref() else {
            return;
        };
        if state.pending {
            return;
        }
        let subject = state.name.read(cx).value().trim().to_string();
        if subject.is_empty() || state.selected.is_empty() {
            return;
        }
        let participant_jids: Vec<String> = state.selected.iter().cloned().collect();
        if let Some(state) = self.create_group.as_mut() {
            state.pending = true;
        }
        self.request(
            rpc_request::Request::CreateGroup(whatfast_protocol::CreateGroupRequest {
                subject,
                participant_jids,
            }),
            PendingRequest::CreateGroup,
        );
        cx.notify();
    }

    pub(crate) fn begin_pairing(&mut self) {
        self.auth_probe = 0;
        self.account_ready = false;
        if self.store.screen == Screen::Pairing
            && self
                .rpc
                .pending_requests()
                .any(|pending| matches!(pending, PendingRequest::Pairing))
        {
            return;
        }
        self.store.clear_account_state();
        self.rpc.clear_pending();
        self.store.screen = Screen::Pairing;
        self.store.connection = ConnectionState::Pairing;
        self.message_generation = self.message_generation.wrapping_add(1);
        self.pending_prepend_anchor = None;
        self.sync_complete_reloaded = false;
        self.last_event_sequence = 0;
        self.confirming_logout = false;
        self.avatar_attempted.clear();
        self.avatar_retries.clear();
        self.participant_avatar_attempted.clear();
        self.image_download_attempted.clear();
        self.image_download_queue.clear();
        self.image_failures.clear();
        self.reaction_repair_attempted.clear();
        self.latest_reaction_intents.clear();
        self.poll_vote_generations.clear();
        self.pending_poll_votes.clear();
        self.pending_message_deletes.clear();
        self.pin_generations.clear();
        self.attachment_download_attempted.clear();
        self.attachment_download_queue.clear();
        self.audio_download_queue.clear();
        self.attachment_failures.clear();
        self.attachment_open_requested = None;
        self.attachment_save_requested = None;
        // The state stays until the thread answers: a note that was already
        // being coded is deleted when its file comes out, never sent.
        self.discard_voice_recording();
        self.integrity_checking = false;
        self.sticker_library_loading = false;
        self.newsletters_loading = false;
        self.selected_newsletter = None;
        self.emoji_target = None;
        self.reaction_details = None;
        self.image_viewer = None;
        self.replying_to_message_id = None;
        self.chat_drafts.clear();
        self.recent_chat_ids.clear();
        self.chat_switcher = None;
        self.chat_info = None;
        self.store.set_chat_filter(ChatFilter::All);
        self.drafts_dirty = true;
        self.save_drafts_now();
        self.request(
            rpc_request::Request::StartPairing(whatfast_protocol::StartPairingRequest {}),
            PendingRequest::Pairing,
        );
    }

    /// Pide los codigos de vinculacion sin cambiar de pantalla.
    ///
    /// La pantalla del QR se abre recien cuando llega un codigo de verdad: un
    /// "sin vincular" del arranque, que es la sesion todavia sin abrir, no
    /// alcanza para mostrarle el QR al usuario.
    pub(crate) fn request_pairing(&mut self) {
        if self
            .rpc
            .pending_requests()
            .any(|pending| matches!(pending, PendingRequest::Pairing))
        {
            return;
        }
        self.request(
            rpc_request::Request::StartPairing(whatfast_protocol::StartPairingRequest {}),
            PendingRequest::Pairing,
        );
    }

    /// Vuelve a preguntar el estado de la cuenta un instante despues.
    ///
    /// Solo mientras la ventana siga en `Starting`: si el usuario ya entro a
    /// las conversaciones, un "sin vincular" no lo saca de ahi.
    pub(crate) fn schedule_auth_probe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, window| {
            Timer::after(AUTH_PROBE_DELAY).await;
            let _ = window.update(|_, cx| {
                view.update(cx, |this, cx| {
                    // Con la cuenta ya contestada, o con el QR en pantalla, no
                    // hay nada que volver a preguntar.
                    if this.account_ready
                        || matches!(this.store.screen, Screen::Pairing | Screen::Fatal)
                    {
                        return;
                    }
                    if this
                        .rpc
                        .pending_requests()
                        .any(|pending| matches!(pending, PendingRequest::Auth))
                    {
                        return;
                    }
                    this.request(
                        rpc_request::Request::GetAuthState(
                            whatfast_protocol::GetAuthStateRequest {},
                        ),
                        PendingRequest::Auth,
                    );
                    cx.notify();
                })
            });
        })
        .detach();
    }

    pub(crate) fn request_logout(&mut self) {
        if self.rpc.logout_pending() {
            return;
        }
        self.request(
            rpc_request::Request::Logout(whatfast_protocol::LogoutRequest {}),
            PendingRequest::Logout,
        );
    }
}
