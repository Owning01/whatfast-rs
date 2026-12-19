//! El estado de la ventana: la construccion de `Whatfast`, el scroll suave y lo
//! que no es de un dominio con nombre propio.

use super::*;

impl Whatfast {
    /// Builds the application: the inputs, the subscriptions, the thread that
    /// reads from the backend and the sweep of the requests that time out.
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut settings = model_settings::load();
        // The language of the file decides the first frame; an unknown code
        // (a hand-edited file, a removed language) falls back to English.
        if !i18n::set_language(&settings.language) {
            i18n::set_language(i18n::DEFAULT_LANGUAGE);
            settings.language = i18n::DEFAULT_LANGUAGE.to_string();
        }
        let ui_scale = normalized_ui_scale(settings.ui_scale);
        settings.ui_scale = ui_scale;
        // The custom themes are JSON in the settings file: they are
        // normalized on the way in, so a hand-edited theme cannot paint a
        // color that GPUI cannot parse.
        let custom_themes: Vec<AppTheme> = settings
            .custom_themes
            .iter()
            .filter_map(whatfast_core::theme::normalize_theme)
            .collect();
        tokens::apply_theme(
            &tokens::theme_by_id(&settings.theme_id, &custom_themes),
            ui_scale,
            cx,
        );
        apply_theme_scale(ui_scale, window, cx);
        let density = settings.density;
        let enter_to_send = settings.enter_to_send;
        let split_view = settings.split_view;
        let battery_saver = settings.battery_saver;
        let check_updates = settings.check_updates;
        let theme_id = settings.theme_id.clone();
        let fake = std::env::args().any(|arg| arg == "--fake-backend")
            || std::env::var_os("WHATFAST_FAKE").is_some();
        // `--settings` abre la ventana en los ajustes: sirve para un acceso
        // directo y para mirar el panel sin recorrer la lista de chats.
        let start_in_settings = std::env::args().any(|arg| arg == "--settings");
        let (rpc, startup_error) = match RpcClient::start(fake) {
            Ok(rpc) => (rpc, None),
            Err(error) => (RpcClient::disconnected(), Some(error.to_string())),
        };
        let receiver = rpc.incoming();
        let composer = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::t("Type a message"))
                // El campo crece con el texto, de una a seis lineas: el
                // mensaje largo se ve entero mientras se escribe y el pegado
                // conserva los saltos de linea. En una sola linea, el
                // componente borraba los `\n` del portapapeles.
                .auto_grow(COMPOSER_MIN_ROWS, COMPOSER_MAX_ROWS)
                // Enter is decided in the subscription: the input has no
                // setter for this and the setting changes at runtime.
                .submit_on_enter(false)
        });
        let zap_caption_input = cx
            .new(|cx| InputState::new(window, cx).placeholder(i18n::t("Add a caption (optional)")));
        let images = crate::image_cache::BoundedImageCache::new(cx);
        images.update(cx, |cache, _| cache.set_battery_saver(battery_saver));
        let emoji_search =
            cx.new(|cx| InputState::new(window, cx).placeholder(i18n::t("Search emoji")));
        let chat_search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::t("Find in chat"))
                .clean_on_escape()
        });
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                // port: the placeholder of the origin
                // (`tauri/src/lib/i18n.ts`, `sidebar.searchPlaceholder`).
                .placeholder(i18n::t("Search or start a new chat"))
                .clean_on_escape()
        });
        // The field of the value of a token of a theme, in the editor.
        let theme_token_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::t("#rrggbb"))
                .clean_on_escape()
        });
        let settings_search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::t("Search settings..."))
                .clean_on_escape()
        });
        // La pantalla de las respuestas automaticas se crea antes de la
        // ventana para que su probador pueda avisar cada tecla: el resultado
        // se evalua mientras se escribe.
        let autoreply_panel = AutoreplyPanel::new(window, cx);
        let autoreply_tester = autoreply_panel.tester_input();
        let focus_handle = cx.focus_handle();
        // GPUI only routes key events along the focused path. Anchor focus to
        // the app root from the start so shortcuts work before (and after) any
        // text input holds focus.
        focus_handle.focus(window, cx);
        // The column of icons and the strip of tabs report what the user
        // pressed; the app answers them. The weak entity of the app is what
        // the handlers use to get back to the state.
        let shell_view = cx.entity();
        let rail_view = shell_view.clone();
        let nav_rail = cx.new(|_| {
            NavRail::new(ui_scale).on_action(move |action, window, cx| {
                rail_view.update(cx, |this, cx| {
                    this.on_nav_action(action, window, cx);
                    cx.notify();
                });
            })
        });
        let tab_view = shell_view.clone();
        let tab_strip = cx.new(|cx| {
            TabStrip::new(cx, "whatfast", ui_scale).on_action(move |action, window, cx| {
                // The action runs at the end of the effect cycle: every
                // gesture of the strip ends in `sync_shell`, which updates the
                // strip itself, and GPUI refuses to update an entity inside
                // its own event handler. Answering the click right here closed
                // the app with "cannot update TabStrip while it is already
                // being updated".
                tab_view.update(cx, |_this, cx| {
                    cx.defer_in(window, move |this, window, cx| {
                        this.on_tab_action(action, window, cx);
                        cx.notify();
                    });
                });
            })
        });
        let attachment_view = shell_view.clone();
        let attachment_bar = cx.new(|_| {
            AttachmentBar::new(ui_scale).on_action(move |action, window, cx| {
                attachment_view.update(cx, |this, cx| {
                    this.on_attachment_action(action, window, cx);
                    cx.notify();
                });
            })
        });
        // The card of the fast mode is built before the subscriptions: the
        // return key of its field sends the question, and the subscription is
        // the only way to hear it.
        let quick_ask = QuickAsk::new(window, cx);
        let quick_ask_input = quick_ask.input().clone();
        // La barra del volumen del video empieza con todo el sonido.
        let volume_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(1.0)
                .step(0.05)
                .default_value(1.0)
        });
        let _subscriptions = vec![
            cx.subscribe_in(&composer, window, {
                let composer = composer.clone();
                move |this, _, event, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        // El campo tambien escribe la respuesta de un estado:
                        // ese texto no es un borrador del chat ni un aviso de
                        // que el usuario esta escribiendo en el.
                        if this.status_strip.viewer_open() {
                            cx.notify();
                        } else {
                            let text = composer.read(cx).value().to_string();
                            let composing = !text.trim().is_empty();
                            this.refresh_composer_link(&text);
                            this.update_active_draft_text(text);
                            let picker_was_open = this.mention_picker.is_some();
                            this.refresh_mention_picker(cx);
                            this.signal_typing(composing);
                            // Abrir o cerrar el panel de las menciones cambia el
                            // pie del chat, y el campo se queda con el texto del
                            // cuadro anterior: el caracter que abrio el panel no
                            // se veia hasta el proximo clic. Se avisa al campo
                            // para que se pinte de nuevo.
                            if picker_was_open != this.mention_picker.is_some() {
                                this.composer.update(cx, |_, cx| cx.notify());
                            }
                            cx.notify();
                        }
                    }
                    if let InputEvent::PressEnter {
                        secondary, shift, ..
                    } = event
                    {
                        // Ctrl+Enter always sends. Otherwise the setting
                        // decides: with Enter-to-send on, a plain Enter
                        // sends; with it off, the Enter already inserted a
                        // newline and only Ctrl+Enter sends.
                        if *secondary || (this.enter_to_send && !*shift) {
                            // The input inserts the newline before it emits
                            // the event (`submit_on_enter(false)`), so the
                            // newline of the submit is taken out before the
                            // text goes to the conversation.
                            let value = this.composer.read(cx).value().to_string();
                            if let Some(trimmed) = value.strip_suffix('\n') {
                                let trimmed = trimmed.to_string();
                                this.composer
                                    .update(cx, |input, cx| input.set_value(trimmed, window, cx));
                            }
                            // The pictures of the tray win over the text: the
                            // return key sends them with the text as their
                            // caption, the same way the button of the send
                            // does.
                            this.submit_composer(window, cx);
                        }
                    }
                }
            }),
            cx.subscribe_in(&emoji_search, window, {
                let emoji_search = emoji_search.clone();
                move |this, _, event, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.emoji_query = emoji_search.read(cx).value().to_string();
                        this.rebuild_emoji_results();
                        cx.notify();
                    }
                }
            }),
            cx.subscribe_in(&chat_search_input, window, {
                let chat_search_input = chat_search_input.clone();
                move |this, _, event, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        let query = chat_search_input.read(cx).value().to_string();
                        this.set_chat_search_query(query, cx);
                    }
                }
            }),
            cx.subscribe_in(&search_input, window, {
                let search_input = search_input.clone();
                move |this, _, event, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        let query = search_input.read(cx).value().to_string();
                        this.set_search_query(query, cx);
                    }
                }
            }),
            // La busqueda de los ajustes filtra las secciones mientras se
            // escribe: cada cambio del campo vuelve a dibujar el panel.
            cx.subscribe_in(&settings_search, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            // El probador de las respuestas automaticas evalua el mensaje en
            // cada cambio, igual que el motor del backend.
            cx.subscribe_in(&autoreply_tester, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            // The value of a token of the editor of the themes.
            cx.subscribe_in(&theme_token_input, window, {
                let theme_token_input = theme_token_input.clone();
                move |this, _, event, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.theme_token_draft = theme_token_input.read(cx).value().to_string();
                        cx.notify();
                    }
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.apply_theme_token(window, cx);
                    }
                }
            }),
            // The return key of the card of the fast mode asks the question,
            // the same way the button of the card does.
            cx.subscribe_in(&quick_ask_input, window, {
                move |this, _, event, _, cx| {
                    if matches!(event, InputEvent::PressEnter { .. })
                        && this.quick_ask.is_open()
                        && !this.quick_ask.is_waiting()
                    {
                        this.submit_quick_ask(cx);
                        cx.notify();
                    }
                }
            }),
        ];
        let view = cx.entity();
        cx.spawn_in(window, async move |_, window| {
            while let Ok(message) = receiver.recv().await {
                // Los eventos de un mismo instante (una ráfaga de mensajes de
                // un grupo, un historial que llega por partes) se atienden en
                // un solo turno y un solo `notify`: antes cada evento pedía su
                // propio cuadro.
                let mut batch = vec![message];
                while let Ok(next) = receiver.try_recv() {
                    batch.push(next);
                    if batch.len() >= 512 {
                        break;
                    }
                }
                if window
                    .update(|window, cx| {
                        view.update(cx, |this, cx| {
                            for message in batch {
                                this.handle_bridge(message, window, cx);
                            }
                            this.flush_pending_chat_sync();
                            cx.notify();
                        })
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let timeout_view = cx.entity();
        cx.spawn_in(window, async move |_, window| {
            loop {
                Timer::after(TIMEOUT_SWEEP_INTERVAL).await;
                if window
                    .update(|window, cx| {
                        timeout_view.update(cx, |this, cx| {
                            this.expire_stalled_requests(window, cx);
                            this.check_auto_lock(cx);
                            cx.notify();
                        })
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        // The lock screen starts on when the profile has a PIN: the window
        // shows nothing until the PIN is written.
        let locked = !settings.app_lock_hash.is_empty();
        let mut this = Self {
            rpc,
            store: Store::default(),
            call_capture: None,
            call_playback: None,
            call_audio_id: None,
            call_camera: None,
            call_decoder: None,
            local_decoder: None,
            call_video_id: None,
            call_video_generation: 0,
            call_video: crate::call_view::CallVideo::default(),
            composer,
            pending_images: PendingImages::default(),
            pending_files: PendingFiles::default(),
            drop_flash: None,
            drop_flash_serial: 0,
            chat_search_open: false,
            chat_search_input: chat_search_input.clone(),
            chat_search_query: String::new(),
            chat_search_matches: Vec::new(),
            chat_search_current: 0,
            search_input,
            search_query: String::new(),
            search_results: SearchResults::default(),
            search_generation: 0,
            search_highlighted: 0,
            search_error: None,
            search_scroll: VirtualListScrollHandle::new(),
            search_smooth_scroll: SmoothScrollState::default(),
            search_target_message_id: None,
            pending_search_scroll_id: None,
            pending_top_scroll_id: None,
            emoji_search,
            emoji_query: String::new(),
            emoji_category: EmojiCategory::All,
            emoji_results: Rc::new(filter_emojis(EmojiCategory::All, "")),
            emoji_target: None,
            reaction_details: None,
            image_viewer: None,
            zap_viewer: None,
            zap_composer: None,
            zap_caption_input,
            zap_flash_serial: 0,
            zap_viewer_generation: 0,
            avatar_viewer: None,
            avatar_press: None,
            image_context_menu: None,
            viewer_reactions_open: false,
            viewer_info_open: false,
            replying_to_message_id: None,
            chat_drafts: crate::composer_drafts::load(),
            drafts_dirty: false,
            drafts_saved_at: Instant::now(),
            toast_error_seen: None,
            toast_error_at: Instant::now(),
            recent_chat_ids: Vec::new(),
            chat_switcher: None,
            chat_info: None,
            chat_context_menu: None,
            participant_menu: None,
            private_reply: None,
            pending_private_reply: None,
            chat_menu: None,
            chat_sound_menu: None,
            mention_picker: None,
            mention_directories: HashMap::new(),
            mention_directory_pending: HashSet::new(),
            typing_indicators: HashMap::new(),
            typing_signal: None,
            focus_handle,
            sidebar_view: if start_in_settings {
                SidebarView::Settings
            } else {
                SidebarView::Chats
            },
            settings_open: Some("Accounts"),
            profiles: crate::profiles::list(),
            profile_error: None,
            backend_restarting: false,
            pending_chat_sync_ts: None,
            dev_stats_open: false,
            dev_stats_snapshot: None,
            command_palette: crate::command_palette::CommandPaletteState::default(),
            active_focus_zone: FocusZone::Composer,
            focused_message_id: None,
            show_shortcuts_help: false,
            high_contrast: settings.high_contrast,
            reduced_motion: settings.reduced_motion,
            do_not_disturb: settings.do_not_disturb,
            active_chat_folder: None,
            last_activity: Instant::now(),
            offline_outbox: Vec::new(),
            ui_scale,
            settings,
            check_updates,
            update_phase: UpdatePhase::Idle,
            update_version: String::new(),
            update_error: String::new(),
            update_manifest: None,
            update_staging: None,
            update_received: 0,
            update_total: 0,
            update_ready_at: None,
            density,
            message_wrap_width: px(536.),
            enter_to_send,
            split_view,
            battery_saver,
            theme_id,
            custom_themes,
            editing_theme: None,
            editing_token: None,
            theme_token_draft: String::new(),
            theme_token_input,
            notifier: Notifier::new(),
            sounds: Sounds::new(),
            chat_scroll: UniformListScrollHandle::new(),
            chat_smooth_scroll: SmoothScrollState::default(),
            message_scroll: VirtualListScrollHandle::new(),
            message_smooth_scroll: SmoothScrollState::default(),
            chat_info_scroll: ScrollHandle::new(),
            chat_info_smooth_scroll: SmoothScrollState::default(),
            settings_scroll: ScrollHandle::new(),
            settings_smooth_scroll: SmoothScrollState::default(),
            settings_search,
            emoji_scroll: UniformListScrollHandle::new(),
            reaction_details_scroll: UniformListScrollHandle::new(),
            command_palette_scroll: ScrollHandle::new(),
            shortcuts_help_scroll: ScrollHandle::new(),
            dev_stats_scroll: ScrollHandle::new(),
            create_group_scroll: ScrollHandle::new(),
            chat_info_media_scroll: ScrollHandle::new(),
            newsletter_list_scroll: ScrollHandle::new(),
            newsletter_posts_scroll: ScrollHandle::new(),
            scroll_to_bottom_generation: None,
            messages_scrolled_up: false,
            sticky_date_label: None,
            last_event_sequence: 0,
            auth_probe: 0,
            account_ready: false,
            pending_prepend_anchor: None,
            newer_load_failed: false,
            mark_read_retry_at: None,
            message_generation: 0,
            sync_complete_reloaded: false,
            confirming_logout: false,
            avatar_attempted: HashSet::new(),
            avatar_retries: HashMap::new(),
            participant_avatar_attempted: HashSet::new(),
            image_download_attempted: HashSet::new(),
            image_download_queue: VecDeque::new(),
            image_failures: HashMap::new(),
            bot_pictures: HashMap::new(),
            bot_picture_requested: HashSet::new(),
            bot_picture_failures: HashSet::new(),
            bot_picture_queue: VecDeque::new(),
            sticker_preparing: false,
            reaction_repair_attempted: HashSet::new(),
            latest_reaction_intents: HashMap::new(),
            poll_vote_generations: HashMap::new(),
            pending_poll_votes: HashMap::new(),
            pending_message_deletes: HashMap::new(),
            pin_generations: HashMap::new(),
            attachment_download_attempted: HashSet::new(),
            attachment_download_queue: VecDeque::new(),
            audio_download_queue: VecDeque::new(),
            attachment_failures: HashMap::new(),
            attachment_open_requested: None,
            attachment_save_requested: None,
            attachment_play_requested: None,
            sticker_sound_wanted: HashSet::new(),
            video: VideoPlayback::default(),
            video_fullscreen: false,
            video_engine: VideoEngine::new(),
            video_volume: 1.0,
            video_muted: false,
            volume_slider: volume_slider.clone(),
            video_tick: false,
            video_seek_dragging: None,
            video_seek_drag_bounds: None,
            video_seek_drag_duration: 0.0,
            video_seek_suppress_click: false,
            video_seek_last_sent_at: None,
            video_seek_pending: None,
            tray: None,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            sidebar_hidden: false,
            chat_list_menu: false,
            confirm_logout_open: false,
            confirm_delete_message: None,
            confirm_chat_action: None,
            view_once_info_open: false,
            create_group: None,
            selection: None,
            message_selection: None,
            display_rows: Vec::new(),
            display_sizes: Rc::new(Vec::new()),
            pending_image_saves: HashMap::new(),
            image_save_batches: HashMap::new(),
            locked,
            pin_buffer: String::new(),
            lock_error: None,
            pin_dialog: None,
            sidebar_dragging: false,
            voice: VoiceState::default(),
            voice_audio: VoiceAudio::new(),
            voice_tick: false,
            recorder: VoiceRecorder::new(),
            recording: None,
            recording_tick: false,
            integrity_checking: false,
            storage_usage: None,
            storage_clearing: false,
            sticker_library_loading: false,
            sticker_refresh_pending: false,
            pending_link: None,
            pending_link_at: None,
            pending_link_check_at: Instant::now(),
            newsletters_loading: false,
            selected_newsletter: None,
            last_status_refresh: Instant::now(),
            nav_rail,
            tab_strip,
            media_editor: None,
            media_editor_target: MediaEditorTarget::Chat,
            media_editor_subscription: None,
            confirm_delete_status: None,
            newsletter_panel: NewsletterPanel::new(window, cx),
            status_strip: StatusStrip::new(window, cx),
            agents_panel: AgentsPanel::new(window, cx),
            quick_ask,
            agent_drafts: Vec::new(),
            agent_drafts_read: Instant::now(),
            automations_panel: AutomationsPanel::new(window, cx),
            autoreply_panel,
            member_panel: MemberPanel::default(),
            sticker_tray: StickerTray::default(),
            sticker_tray_open: false,
            gif_tray: crate::gif_tray::GifTray::default(),
            gif_tray_open: false,
            composer_link: ComposerLinkPreview::default(),
            panel_tab: PanelTab::Emoji,
            message_menu: None,
            forward_picker: None,
            poll_composer: None,
            attachment_bar,
            images,
            _subscriptions,
        };
        // El icono de la bandeja: cerrar la ventana la esconde y la
        // aplicacion sigue con la sesion del telefono.
        this.tray = crate::tray::Tray::install(window, &*cx, cx.entity().downgrade());
        crate::instance::start_wake_listener(window, &*cx);
        // La barra del volumen del video es la que manda: cada vez que el
        // usuario la mueve, el sonido del reproductor la sigue.
        let volume = cx.subscribe(&this.volume_slider, |this, _, event: &SliderEvent, cx| {
            if let SliderEvent::Change(value) = event {
                this.set_video_volume(value.end(), cx);
            }
        });
        this._subscriptions.push(volume);
        if startup_error.is_some() {
            this.store.screen = Screen::Fatal;
            this.store.fatal_error = Some(
                i18n::t("Whatfast could not start its local backend. Restart Whatfast.").into(),
            );
            return this;
        }
        // The favorites belong to the profile, not to the account: they come
        // from the file of the profile and not from the sidecar.
        this.store
            .set_favorite_chat_ids(favorites::load_favorites());
        // The stars belong to the profile too: the linked device has no RPC
        // for the star of WhatsApp.
        this.store.set_starred_messages(starred::load_starred());
        this.request(
            rpc_request::Request::Hello(whatfast_protocol::HelloRequest {
                desktop_version: env!("CARGO_PKG_VERSION").into(),
                minimum_protocol_version: PROTOCOL_VERSION,
                maximum_protocol_version: PROTOCOL_VERSION,
                ..Default::default()
            }),
            PendingRequest::Hello,
        );
        // A download that was waiting for a restart is offered again, and the
        // start asks the release for a newer version unless the profile
        // turned the check off.
        if let Some((manifest, folder)) = crate::update::ready() {
            this.update_version = manifest.version.clone();
            this.update_manifest = Some(manifest);
            this.update_staging = Some(folder);
            this.update_phase = UpdatePhase::Ready;
            this.update_ready_at = Some(Instant::now());
        }
        if this.check_updates && this.update_phase == UpdatePhase::Idle {
            this.start_update_check(true, cx);
        }
        this
    }

    pub(crate) fn smooth_scroll_state_mut(
        &mut self,
        surface: ScrollSurface,
    ) -> &mut SmoothScrollState {
        match surface {
            ScrollSurface::ChatList => &mut self.chat_smooth_scroll,
            ScrollSurface::Search => &mut self.search_smooth_scroll,
            ScrollSurface::Messages => &mut self.message_smooth_scroll,
            ScrollSurface::ChatInfo => &mut self.chat_info_smooth_scroll,
            ScrollSurface::Settings => &mut self.settings_smooth_scroll,
        }
    }

    pub(crate) fn smooth_scroll_handle(&self, surface: ScrollSurface) -> ScrollHandle {
        match surface {
            ScrollSurface::ChatList => self.chat_scroll.0.borrow().base_handle.clone(),
            ScrollSurface::Search => self.search_scroll.base_handle().clone(),
            ScrollSurface::Messages => self.message_scroll.base_handle().clone(),
            ScrollSurface::ChatInfo => self.chat_info_scroll.clone(),
            ScrollSurface::Settings => self.settings_scroll.clone(),
        }
    }

    pub(crate) fn stop_smooth_scroll(&mut self, surface: ScrollSurface) {
        self.smooth_scroll_state_mut(surface).finish();
    }

    pub(crate) fn handle_smooth_scroll_input(
        &mut self,
        surface: ScrollSurface,
        event: &ScrollWheelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ScrollDelta::Lines(delta) = event.delta else {
            // A touchpad gesture should take over immediately from any
            // mouse-wheel animation still in flight.
            self.stop_smooth_scroll(surface);
            return;
        };
        if self.battery_saver {
            // Without the inertia the wheel moves the list in one step: no
            // frame every 16 ms while the fingers are not on the wheel.
            let handle = self.smooth_scroll_handle(surface);
            let offset = handle.offset();
            let maximum = handle.max_offset().y;
            let distance = delta.y * 20.0 * self.ui_scale;
            let target_y = (offset.y + px(distance)).clamp(-maximum, px(0.));
            handle.set_offset(point(offset.x, target_y));
            cx.notify();
            return;
        }
        let Some(generation) = self
            .smooth_scroll_state_mut(surface)
            .push_wheel(delta.y, Instant::now())
        else {
            return;
        };

        let view = cx.entity();
        cx.spawn_in(window, async move |_, window| {
            let mut last_frame = Instant::now();
            loop {
                Timer::after(SMOOTH_SCROLL_FRAME).await;
                let now = Instant::now();
                let elapsed = now
                    .duration_since(last_frame)
                    .as_secs_f32()
                    .clamp(0.001, 0.05);
                last_frame = now;
                let keep_running = window
                    .update(|_, cx| {
                        view.update(cx, |this, cx| {
                            let Some(distance) = this
                                .smooth_scroll_state_mut(surface)
                                .advance(generation, elapsed)
                            else {
                                return false;
                            };
                            let handle = this.smooth_scroll_handle(surface);
                            let offset = handle.offset();
                            let maximum = handle.max_offset().y;
                            let target_y = (offset.y + px(distance)).clamp(-maximum, px(0.));
                            if maximum <= px(0.) || target_y == offset.y {
                                this.stop_smooth_scroll(surface);
                                return false;
                            }
                            handle.set_offset(point(offset.x, target_y));
                            cx.notify();
                            true
                        })
                    })
                    .unwrap_or(false);
                if !keep_running {
                    break;
                }
            }
        })
        .detach();
    }

    /// Sweeps the requests that outlived their deadline and undoes what they
    /// had already changed locally.
    pub(crate) fn expire_stalled_requests(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Los borradores del compositor se escriben con un debounce: el
        // barrido de un segundo es el reloj que los baja al disco.
        self.save_drafts_if_due();
        // La tarjeta del link tambien espera una pausa: el barrido pide la
        // que quedo quieta.
        self.poll_composer_link();
        // Un enlace `whatsapp://` de afuera abre su conversacion.
        self.poll_pending_link(window, cx);
        // La bandeja de stickers refresca una vez por barrido y no una vez
        // por aviso: una biblioteca de cientos de stickers avisa cada seis
        // descargas, y una lista por aviso era el relampago de la rejilla.
        if self.sticker_refresh_pending {
            if !self.sticker_tray_open {
                // Sin bandeja no hay nada que redibujar: la apertura pide la
                // lista entera igual.
                self.sticker_refresh_pending = false;
            } else if !self.sticker_library_loading {
                self.load_stickers();
            }
        }
        // El aviso de error también se cierra solo: si cambió el texto, el
        // reloj arranca de nuevo; si no, a los ocho segundos se va. Un toast
        // que queda para siempre tapa el botón que está debajo.
        if self.store.toast_error != self.toast_error_seen {
            self.toast_error_seen = self.store.toast_error.clone();
            self.toast_error_at = Instant::now();
        } else if self.store.toast_error.is_some()
            && self.toast_error_at.elapsed() >= Duration::from_secs(8)
        {
            self.store.toast_error = None;
            self.toast_error_seen = None;
            cx.notify();
        }
        // Piggyback on the 1s sweep: typing indicators expire locally because
        // the peer's terminal "paused" update can be lost.
        let now = Instant::now();
        self.typing_indicators.retain(|_, indicators| {
            indicators.retain(|_, indicator| indicator.expires_at > now);
            !indicators.is_empty()
        });
        // The drafts of the agents come from another process, which writes
        // them in `agents.db` while the conversation is open. The band reads
        // them again every few seconds, so a new draft shows up in the chat
        // without the user leaving it.
        if self.store.screen == Screen::Chats
            && self.store.selected_chat_id.is_some()
            && self.agent_drafts_read.elapsed() >= crate::chat_drafts::REFRESH
        {
            self.reload_agent_drafts();
        }
        // port: the statuses arrive without a push event, so the client polls
        // the store every forty five seconds to keep them fresh.
        if self.store.connection == ConnectionState::Connected
            && self.last_status_refresh.elapsed() >= STATUS_REFRESH
        {
            self.last_status_refresh = Instant::now();
            self.load_statuses();
        }
        for (_, pending) in self.rpc.expire() {
            match pending {
                PendingRequest::Hello | PendingRequest::Auth => {
                    self.store.screen = Screen::Fatal;
                    self.store.fatal_error = Some(
                        i18n::t("The local backend stopped responding during startup. Restart Whatfast to reconnect.").into(),
                    );
                }
                PendingRequest::Avatar { chat_id } => {
                    self.avatar_attempted.remove(&chat_id);
                }
                PendingRequest::ParticipantAvatar { participant_id } => {
                    self.participant_avatar_attempted.remove(&participant_id);
                }
                PendingRequest::ChatInfo { chat_id } => {
                    if let Some(state) = self.chat_info.as_mut()
                        && state.chat_id == chat_id
                    {
                        state.loading = false;
                        state.error =
                            Some(i18n::t("Loading chat info timed out. Try again.").into());
                    }
                }
                PendingRequest::MentionDirectory { chat_id } => {
                    self.mention_directory_pending.remove(&chat_id);
                }
                PendingRequest::MessageImage {
                    chat_id,
                    message_id,
                } => {
                    let sticker = self
                        .store
                        .message(&message_id)
                        .and_then(|message| message.content.as_ref())
                        .is_some_and(|content| {
                            matches!(content, whatfast_protocol::message::Content::Image(image) if image.sticker)
                        });
                    let key = (chat_id, message_id);
                    self.image_failures.insert(
                        key.clone(),
                        if sticker {
                            i18n::t("Sticker download timed out · Click to retry").into()
                        } else {
                            i18n::t("Photo download timed out · Click to retry").into()
                        },
                    );
                    // A save that was waiting for this download never
                    // reaches the copy step: closing it keeps the batch from
                    // showing "Downloading N/M" for the rest of the session.
                    if let Some(pending) = self.pending_image_saves.remove(&key) {
                        self.finish_image_save(&pending.batch_id, false, cx);
                    }
                    self.pump_image_download_queue();
                }
                PendingRequest::Search { generation, .. }
                    if generation == self.search_generation =>
                {
                    self.search_error = Some(i18n::t("Search timed out. Try again.").into());
                }
                PendingRequest::SendText {
                    chat_id,
                    draft_text,
                    reply_to_message_id,
                    mentions,
                    draft_id,
                } => {
                    // A row of the tray that timed out is marked failed, and
                    // its text does not come back to the field of the message:
                    // the row of the tray is where the user tries again.
                    if self.agents_panel.fail_send(draft_id, &chat_id, &draft_text) {
                        self.store.toast_error =
                            Some(i18n::t("Sending timed out. Try again.").into());
                        continue;
                    }
                    let restored = self.restore_failed_draft(
                        &chat_id,
                        &draft_text,
                        reply_to_message_id,
                        &mentions,
                        window,
                        cx,
                    );
                    self.store.toast_error = Some(
                        if restored {
                            i18n::t("Sending timed out. Your draft was restored; try again.")
                        } else {
                            i18n::t("Sending timed out. Try again.")
                        }
                        .into(),
                    );
                }
                PendingRequest::SendImage {
                    chat_id,
                    draft_text,
                    reply_to_message_id,
                    image_path,
                } => {
                    let restored = self.restore_failed_draft(
                        &chat_id,
                        &draft_text,
                        reply_to_message_id.clone(),
                        &[],
                        window,
                        cx,
                    );
                    self.return_failed_image(&image_path);
                    self.store.toast_error = Some(
                        if restored {
                            i18n::t("Sending timed out. Your draft was restored; try again.")
                        } else {
                            i18n::t("Sending timed out. Try again.")
                        }
                        .into(),
                    );
                }
                PendingRequest::SendAttachment {
                    chat_id,
                    draft_text,
                    reply_to_message_id,
                    tray_file,
                } => {
                    if !draft_text.is_empty() || reply_to_message_id.is_some() {
                        self.restore_failed_draft(
                            &chat_id,
                            &draft_text,
                            reply_to_message_id.clone(),
                            &[],
                            window,
                            cx,
                        );
                    }
                    if let Some((path, kind)) = tray_file {
                        self.return_failed_file(&path, kind);
                    }
                }
                PendingRequest::SendZap { .. } => {
                    if let Some(state) = self.zap_composer.as_mut() {
                        state.pending = false;
                        state.error = Some(i18n::t("Sending timed out. Try again.").into());
                    }
                }
                PendingRequest::SendReaction {
                    chat_id,
                    message_id,
                    client_reaction_id,
                    ..
                } => {
                    self.clear_reaction_intent_if_current(
                        &chat_id,
                        &message_id,
                        &client_reaction_id,
                    );
                    self.store.toast_error = Some(i18n::t("Reaction timed out. Try again.").into());
                }
                PendingRequest::MarkRead {
                    chat_id,
                    previous_unread,
                } => {
                    if self.store.selected_chat_id.as_deref() != Some(chat_id.as_str()) {
                        self.store.restore_unread(&chat_id, previous_unread);
                        self.store.last_mark_read_id = None;
                    } else {
                        // El aviso no llego al telefono: se prueba de nuevo en
                        // unos segundos, sin un pedido por cuadro mientras la
                        // conexion vuelve.
                        self.store.last_mark_read_id = None;
                        self.mark_read_retry_at = Some(Instant::now() + MARK_READ_RETRY);
                    }
                }
                PendingRequest::Messages { prepend: true, .. } => {
                    self.pending_prepend_anchor = None;
                    self.store.toast_error =
                        Some(i18n::t("Loading messages timed out. Try again.").into());
                }
                PendingRequest::MessagesAfter { .. } => {
                    self.newer_load_failed = true;
                    self.store.toast_error =
                        Some(i18n::t("Loading newer messages timed out. Try again.").into());
                }
                PendingRequest::Logout => {
                    self.confirming_logout = false;
                    self.store.toast_error = Some(i18n::t("Logout timed out. Try again.").into());
                }
                PendingRequest::CreateGroup => {
                    if let Some(state) = self.create_group.as_mut() {
                        state.pending = false;
                    }
                    self.store.toast_error = Some(i18n::t("The group could not be created").into());
                }
                PendingRequest::Search { .. } => {}
                // Best-effort presence broadcast; peers expire it on their own.
                PendingRequest::SetTyping => {}
                PendingRequest::SetChatPin {
                    chat_id,
                    previous_pinned,
                } => {
                    self.store.set_chat_pinned(&chat_id, previous_pinned);
                    self.store.toast_error =
                        Some(i18n::t("Pinning the chat timed out. Try again.").into());
                }
                PendingRequest::SetChatArchive {
                    chat_id,
                    previous_archived,
                } => {
                    self.store.set_chat_archived(&chat_id, previous_archived);
                    self.store.toast_error =
                        Some(i18n::t("Archiving the chat timed out. Try again.").into());
                }
                PendingRequest::SetChatMute {
                    chat_id,
                    previous_muted,
                    previous_mute_until_ms,
                } => {
                    self.store
                        .set_chat_muted(&chat_id, previous_muted, previous_mute_until_ms);
                    self.store.toast_error =
                        Some(i18n::t("Muting the chat timed out. Try again.").into());
                }
                PendingRequest::SetChatBlock {
                    chat_id,
                    previous_blocked,
                } => {
                    self.store.set_chat_blocked(&chat_id, previous_blocked);
                    self.store.toast_error =
                        Some(i18n::t("Blocking the chat timed out. Try again.").into());
                }
                PendingRequest::DeleteMessage {
                    chat_id,
                    message_id,
                } => {
                    if let Some(previous) = self
                        .pending_message_deletes
                        .remove(&(chat_id.clone(), message_id.clone()))
                    {
                        self.store.restore_message(previous);
                    }
                    self.store.toast_error =
                        Some(i18n::t("Deleting the message timed out. Try again.").into());
                }
                PendingRequest::VotePoll {
                    chat_id,
                    poll_message_id,
                    generation,
                } => {
                    self.rollback_poll_vote(&chat_id, &poll_message_id, generation);
                    self.store.toast_error = Some(i18n::t("The vote timed out. Try again.").into());
                }
                PendingRequest::EditMessage {
                    chat_id,
                    message_id,
                    draft_text,
                } => {
                    self.restore_failed_edit(&chat_id, &message_id, &draft_text, window, cx);
                    self.store.toast_error = Some(
                        i18n::t(
                            "Editing the message timed out. Your draft was restored; try again.",
                        )
                        .into(),
                    );
                }
                PendingRequest::OlderHistory { chat_id } => {
                    report_failed_request(
                        &mut self.store,
                        self.rpc.request_history_coverage(chat_id.clone()),
                    );
                    self.store.toast_error =
                        Some(i18n::t("Asking for older history timed out. Try again.").into());
                }
                PendingRequest::Reconnect => {
                    self.store.connection = ConnectionState::Offline;
                    self.store.connection_detail = i18n::t("Reconnect failed").into();
                    self.store.toast_error =
                        Some(i18n::t("Reconnect timed out. Try again.").into());
                }
                PendingRequest::IntegrityStatus | PendingRequest::RepairLocalCache => {
                    self.integrity_checking = false;
                    self.store.toast_error =
                        Some(i18n::t("Checking the local storage timed out. Try again.").into());
                }
                PendingRequest::StorageUsage | PendingRequest::ClearMediaCache => {
                    self.storage_clearing = false;
                    self.store.toast_error = Some(
                        i18n::t("Reading the space of the media timed out. Try again.").into(),
                    );
                }
                PendingRequest::Stickers => {
                    self.sticker_library_loading = false;
                    self.store.toast_error =
                        Some(i18n::t("Loading the stickers timed out. Try again.").into());
                }
                // The card of the composer is best effort: a page that takes
                // too long leaves the text without a card, never a toast.
                PendingRequest::LinkPreview { url } => {
                    if self.composer_link.url == *url {
                        self.composer_link.loading = false;
                    }
                }
                PendingRequest::Newsletters => {
                    self.newsletters_loading = false;
                    self.store.toast_error =
                        Some(i18n::t("Loading the newsletters timed out. Try again.").into());
                }
                PendingRequest::MessageAttachment {
                    chat_id,
                    message_id,
                } => {
                    let key = (chat_id.clone(), message_id.clone());
                    self.attachment_open_requested = None;
                    // The arrow of the download waits for this file: a
                    // download that never arrived must not save a later one.
                    forget_attachment_request(&mut self.attachment_save_requested, &key);
                    self.attachment_failures.insert(
                        key.clone(),
                        i18n::t("Downloading the file timed out · Click to retry").into(),
                    );
                    self.store.invalidate_height(&message_id);
                    self.fail_waiting_video(
                        &key,
                        i18n::t("Downloading the file timed out · Click to retry"),
                    );
                    self.pump_image_download_queue();
                }
                PendingRequest::ChatMedia { chat_id, category } => {
                    // The media tab of the chat info must not spin forever
                    // when the list fails or takes too long.
                    if let Some(state) = self.chat_info.as_mut()
                        && state.chat_id == *chat_id
                        && state.media_tab == *category
                    {
                        state.media_loading = false;
                    }
                }
                PendingRequest::AgentAsk { .. } => {
                    self.quick_ask
                        .fail(i18n::t("The agent did not answer in time.").to_string());
                }
                PendingRequest::Schedules
                | PendingRequest::SchedulePut
                | PendingRequest::SchedulePause { .. }
                | PendingRequest::ScheduleRemove { .. } => {
                    self.automations_panel
                        .fail(i18n::t("The automations did not answer in time.").to_string());
                }
                _ => {
                    self.store.toast_error =
                        Some(i18n::t("Backend request timed out. Try again.").into());
                }
            }
        }
    }

    pub(crate) fn mark_read(&mut self) {
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            return;
        };
        // La puerta de la lista se dibuja en cada cuadro: con un pedido en
        // vuelo no se manda otro, o una rafaga de eventos llenaba la cola de
        // confirmaciones y el sidecar no daba abasto.
        if self.rpc.pending_requests().any(|pending| {
            matches!(
                pending,
                PendingRequest::MarkRead {
                    chat_id: pending_chat,
                    ..
                } if pending_chat == &chat_id
            )
        }) {
            return;
        }
        if self
            .mark_read_retry_at
            .is_some_and(|at| Instant::now() < at)
        {
            return;
        }
        let previous_unread = self.store.mark_selected_chat_read_locally().unwrap_or(0);
        let through_message_id = self
            .store
            .messages
            .iter()
            .rev()
            .find(|message| !message.from_me)
            .map(|message| message.id.clone())
            .unwrap_or_default();
        // Sin un mensaje entrante a la vista no hay nada que confirmar: la
        // apertura de la conversacion ya mando su recibo.
        if through_message_id.is_empty() {
            return;
        }
        if self.store.last_mark_read_id.as_deref() == Some(through_message_id.as_str())
            && previous_unread == 0
        {
            return;
        }
        self.store.last_mark_read_id = Some(through_message_id.clone());
        self.request(
            rpc_request::Request::MarkRead(whatfast_protocol::MarkReadRequest {
                chat_id,
                through_message_id,
            }),
            PendingRequest::MarkRead {
                // port: the same quirk as in `send_text`.
                chat_id: self.store.selected_chat_id.clone().unwrap_or_default(),
                previous_unread,
            },
        );
    }

    /// Asks the sidecar for the progress of the synchronization.
    pub(crate) fn load_sync_status(&mut self) {
        report_failed_request(&mut self.store, self.rpc.request_sync_status());
    }

    /// Asks WhatsApp for more history of one conversation.
    pub(crate) fn request_older_history(&mut self, chat_id: String) {
        report_failed_request(&mut self.store, self.rpc.request_older_history(chat_id));
    }

    /// Asks the sidecar for the coverage of the history of one conversation.
    pub(crate) fn load_history_coverage(&mut self, chat_id: String) {
        report_failed_request(&mut self.store, self.rpc.request_history_coverage(chat_id));
    }

    /// Asks the sidecar for the summary of the history of the account.
    pub(crate) fn load_history_overview(&mut self) {
        report_failed_request(&mut self.store, self.rpc.request_history_overview());
    }

    /// Asks the sidecar for the health of the local database.
    pub(crate) fn load_integrity_status(&mut self) {
        self.integrity_checking = true;
        report_failed_request(&mut self.store, self.rpc.request_integrity_status());
    }

    /// Repairs the local database of the sidecar.
    pub(crate) fn repair_local_cache(&mut self) {
        self.integrity_checking = true;
        report_failed_request(&mut self.store, self.rpc.request_repair_local_cache());
    }

    /// Reads the space the media cache takes on this device.
    ///
    /// The answer paints the breakdown of the settings panel: nothing here
    /// talks to WhatsApp, only to the folder of this computer.
    pub(crate) fn load_storage_usage(&mut self) {
        report_failed_request(&mut self.store, self.rpc.request_storage_usage());
    }

    /// Deletes the files of the media cache of this device.
    ///
    /// Only the copies this computer downloaded: the account, the phone and
    /// the conversation stay as they are, and the app fetches a file again
    /// when the user opens the message.
    pub(crate) fn clear_media_cache(&mut self) {
        if self.storage_clearing {
            return;
        }
        self.storage_clearing = true;
        report_failed_request(&mut self.store, self.rpc.request_clear_media_cache());
    }

    /// Asks the sidecar to reconnect to WhatsApp.
    ///
    /// port: the origin refuses to reconnect when the account is already
    /// connected, and it shows the state of the connection while it waits.
    pub(crate) fn request_reconnect(&mut self) {
        if self.store.connection == ConnectionState::Connected
            || self.store.connection == ConnectionState::Connecting
        {
            return;
        }
        self.store.connection = ConnectionState::Connecting;
        // Sin detalle propio: la cabecera del chat muestra el estado
        // traducido ("connecting...").
        self.store.connection_detail.clear();
        report_failed_request(&mut self.store, self.rpc.request_reconnect());
    }

    /// Asks the sidecar to stop.
    pub(crate) fn shutdown(&mut self) {
        self.save_drafts_now();
        report_failed_request(&mut self.store, self.rpc.request_shutdown());
    }

    /// Keeps the column of icons and the strip of tabs in sync with the state
    /// of the app.
    pub(crate) fn sync_shell(&mut self, cx: &mut Context<Self>) {
        let link = match self.store.screen {
            Screen::Pairing => LinkState::Pairing,
            _ => LinkState::Linked,
        };
        let view = self.sidebar_view;
        // Los no leidos de la lista y los estados sin ver: los dos datos que
        // la referencia pinta como el circulo del numero y el punto verde.
        // El estado no es una conversacion y su contador crece solo: sumarlo
        // dejaba un numero que la lista nunca baja.
        let unread: u32 = self
            .store
            .chats
            .iter()
            .filter(|chat| !chat.archived && !self.is_status_chat(chat))
            .map(|chat| chat.unread_count)
            .sum();
        let states_unseen = {
            let state = self.status_strip.state();
            let state = state.borrow();
            self.store
                .statuses()
                .iter()
                .any(|group| crate::statuses::has_unseen(&state, group))
        };
        // El boton de los chats se enciende solo con la columna a la vista:
        // si el panel esta cerrado, ningun boton queda activo.
        let sidebar_open = !self.sidebar_hidden;
        self.nav_rail.update(cx, |rail, _| {
            rail.set_link(link);
            rail.set_sidebar_open(sidebar_open);
            rail.set_view(view);
            rail.set_unread(unread);
            rail.set_states_unseen(states_unseen);
        });
        let entries: Vec<TabEntry> = self
            .recent_chat_ids
            .iter()
            .filter_map(|chat_id| self.store.chat(chat_id))
            .map(TabEntry::from_chat)
            .collect();
        let selected = self.store.selected_chat_id.clone().unwrap_or_default();
        let active = if entries.iter().any(|entry| entry.chat_id == selected) {
            selected
        } else {
            String::new()
        };
        self.tab_strip.update(cx, |strip, _| {
            strip.set_tabs(entries, active);
        });
    }

    /// Whether the conversation is the broadcast of the states.
    ///
    /// The states live in their own strip, but the backend announces their
    /// chat like any other: without this filter a status that arrives raises
    /// a toast titled "status" and grows a counter that the list never shows.
    pub(crate) fn is_status_chat(&self, chat: &whatfast_protocol::Chat) -> bool {
        let statuses = self.store.statuses_chat_id();
        chat.id == "status@broadcast"
            || chat.transport_jid == "status@broadcast"
            || (!statuses.is_empty() && chat.id == statuses)
    }

    /// The same test for the identifier of a message.
    pub(crate) fn is_status_chat_id(&self, chat_id: &str) -> bool {
        let statuses = self.store.statuses_chat_id();
        chat_id == "status@broadcast" || (!statuses.is_empty() && chat_id == statuses)
    }

    /// Whether the message is one of the statuses of the profile.
    pub(crate) fn is_status_message(&self, message_id: &str) -> bool {
        self.store
            .statuses()
            .iter()
            .flat_map(|group| group.messages.iter())
            .any(|message| message.id == message_id)
    }

    /// The "typing…" line for a chat, or None when nobody is typing there.
    /// `group` picks the phrasing that names the member.
    pub(crate) fn typing_label(&self, chat_id: &str, group: bool) -> Option<String> {
        let indicators = self.typing_indicators.get(chat_id)?;
        format_typing_label(indicators, group, Instant::now(), |sender_id, indicator| {
            if let Some(name) = self.participant_display_name(chat_id, sender_id) {
                return name;
            }
            // Un jid crudo no es un nombre. Sin agenda, la linea dice
            // "Someone" en vez de repetir el numero del remitente.
            let raw = indicator.sender_name.trim();
            if raw.is_empty() || raw.contains('@') {
                String::new()
            } else {
                raw.to_string()
            }
        })
    }

    /// El nombre visible de un miembro del grupo, con la misma cadena que la
    /// cabecera de la burbuja: la agenda del grupo, el titulo de su chat y,
    /// si no hay nombre, nada (el llamador decide el texto).
    pub(crate) fn participant_display_name(
        &self,
        chat_id: &str,
        sender_id: &str,
    ) -> Option<String> {
        if let Some(participant) = self.mention_directories.get(chat_id).and_then(|members| {
            members.iter().find(|m| {
                m.participant_id == sender_id
                    || (!m.phone_number.is_empty() && sender_id.starts_with(&m.phone_number))
                    || (!m.participant_id.is_empty()
                        && sender_id.split('@').next() == m.participant_id.split('@').next())
            })
        }) {
            let name = crate::text::mention_display_name(participant);
            if !name.trim().is_empty() {
                return Some(name);
            }
        }
        let digits = sender_id.split('@').next().unwrap_or("").trim();
        if digits.is_empty() {
            return None;
        }
        let chat = self.store.chats.iter().find(|c| {
            let c_id = c.id.split('@').next().unwrap_or("");
            !c_id.is_empty() && c_id == digits
        })?;
        let title = chat.title.trim();
        (!title.is_empty()).then(|| title.to_string())
    }

    /// Broadcasts the local composing state, re-signalling at most once per
    /// TYPING_RESIGNAL window while the draft keeps changing.
    pub(crate) fn signal_typing(&mut self, composing: bool) {
        if self.store.connection != ConnectionState::Connected {
            return;
        }
        let Some(chat_id) = self.store.selected_chat_id.clone() else {
            return;
        };
        match (&self.typing_signal, composing) {
            (Some((signaled, at)), true)
                if *signaled == chat_id && at.elapsed() < TYPING_RESIGNAL =>
            {
                return;
            }
            (None, false) => return,
            (Some((signaled, _)), false) if *signaled != chat_id => {
                self.typing_signal = None;
                return;
            }
            _ => {}
        }
        self.typing_signal = composing.then(|| (chat_id.clone(), Instant::now()));
        self.request(
            rpc_request::Request::SetTyping(whatfast_protocol::SetTypingRequest {
                chat_id,
                typing: composing,
            }),
            PendingRequest::SetTyping,
        );
    }

    /// The size of the text of the messages: the one of the interface times
    /// the scale of the profile.
    pub(crate) fn message_font_size(&self, cx: &App) -> Pixels {
        px(f32::from(cx.theme().font_size) * self.settings.message_font_scale)
    }

    /// The widest bubble of the thread.
    ///
    /// Without a preference it is the width of the reference; with one it is
    /// that part of the thread, never narrower than a short line of text.
    pub(crate) fn bubble_max_width(&self) -> Pixels {
        match self.settings.bubble_width() {
            // Never narrower than an attachment card: a bubble that is
            // narrower than its content pushes the layout of the thread.
            Some(part) => px((f32::from(self.message_wrap_width) * part).max(320. * self.ui_scale)),
            None => px(560.),
        }
    }

    /// The theme in use, as the settings ask.
    pub(crate) fn active_theme(&self) -> AppTheme {
        tokens::theme_by_id(&self.theme_id, &self.custom_themes)
    }
}
