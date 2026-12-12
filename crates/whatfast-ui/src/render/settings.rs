//! La pantalla de ajustes.

use super::*;

impl Whatfast {
    /// The panel of the settings.
    ///
    /// The reference of WhatsApp Desktop (`docs/referencia/04-whatsapp-perfil.png`)
    /// draws the settings as the column of the left, with the profile at the
    /// top and one section per group of preferences. The sections keep the
    /// drawing on the left, the title in bold and the description in the
    /// muted color.
    pub(crate) fn render_settings(&self, cx: &mut Context<Self>) -> gpui::Div {
        let scale = self.ui_scale;
        let scale_percent = (self.ui_scale * 100.0).round() as u32;
        // El panel ocupa exactamente la columna lateral: 420 px fijos se
        // metian sobre la primera columna de mensajes de la conversacion.
        let settings_width = self.sidebar_width.max(360.) * scale;
        let logout_pending = self.rpc.logout_pending();
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let foreground = cx.theme().foreground;
        let secondary = cx.theme().secondary;
        let hover = cx.theme().muted;
        let accent = cx.theme().accent;
        let accent_foreground = cx.theme().accent_foreground;
        let view = cx.entity();
        // La busqueda filtra las secciones por su titulo y su descripcion, y
        // mientras hay algo escrito todas quedan abiertas: buscar es querer ver
        // lo que hay adentro.
        let query = self.settings_search.read(cx).value().trim().to_lowercase();
        let searching = !query.is_empty();

        // Cada configuracion es una fila plegable: cerrada muestra el icono
        // y el titulo, y al apretarla se abre con lo que tiene dentro. Una
        // sola abierta a la vez para que el panel no se vuelva una lista
        // infinita, y todas pegadas como una sola pieza.
        let fold_row = |id: &'static str,
                        icon: WhatfastIcon,
                        heading: &'static str,
                        description: &'static str,
                        status: &str,
                        control: gpui::Div| {
            // Una seccion que no coincide con la busqueda no se dibuja: un div
            // vacio no ocupa lugar en la columna.
            if searching
                && !heading.to_lowercase().contains(&query)
                && !description.to_lowercase().contains(&query)
            {
                return div();
            }
            let is_open = self.settings_open == Some(id) || searching;
            let view = view.clone();
            let chevron = if is_open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            };
            v_flex()
                .w_full()
                .border_b_1()
                .border_color(border)
                .child(
                    h_flex()
                        .id(id)
                        .w_full()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .rounded(px(6. * scale))
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .child(Icon::new(icon).with_size(px(18. * scale)).text_color(muted))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(heading),
                        )
                        .when(!status.is_empty(), |row| {
                            row.child(div().text_xs().text_color(muted).child(status.to_string()))
                        })
                        .child(
                            Icon::new(chevron)
                                .with_size(px(16. * scale))
                                .text_color(muted),
                        )
                        .on_click(move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                this.settings_open = if this.settings_open == Some(id) {
                                    None
                                } else {
                                    Some(id)
                                };
                                cx.notify();
                            });
                        }),
                )
                .when(is_open, |row| {
                    row.child(
                        v_flex()
                            .gap_3()
                            .px_3()
                            .pt_1()
                            .pb_3()
                            .when(!description.is_empty(), |column| {
                                column.child(div().text_xs().text_color(muted).child(description))
                            })
                            .child(control),
                    )
                })
        };

        // Las secciones que no llevan estado en el encabezado usan el atajo.
        let fold = |id: &'static str,
                    icon: WhatfastIcon,
                    heading: &'static str,
                    description: &'static str,
                    control: gpui::Div| {
            fold_row(id, icon, heading, description, "", control)
        };

        // A row of a switch: the label at the left and the switch at the
        // right. The switch hands its value to one method of the app.
        let toggle =
            |id: &'static str,
             label: &'static str,
             checked: bool,
             disabled: bool,
             action: fn(&mut Whatfast, bool, &mut Context<Whatfast>)| {
                let view = view.clone();
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .py_1()
                    // Las etiquetas largas no deben pegar el switch al borde.
                    .pr_4()
                    .child(div().flex_1().min_w_0().text_sm().child(label))
                    .child(
                        Switch::new(id)
                            .checked(checked)
                            .disabled(disabled)
                            .on_click(move |value, _window, cx| {
                                let value = *value;
                                view.update(cx, |this, cx| action(this, value, cx));
                            }),
                    )
            };

        // El estado que el encabezado plegado muestra a la derecha: el idioma
        // en uso y el nombre del tema activo.
        let language_status = i18n::languages()
            .into_iter()
            .find(|language| language.code == i18n::current_language())
            .map(|language| language.name)
            .unwrap_or_else(|| i18n::t("English"));
        let theme_status = tokens::theme_by_id(&self.theme_id, &self.custom_themes).name;

        // The scale of the interface.
        let scale_control = v_flex()
            .gap_1()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("decrease-ui-scale")
                            .label("\u{2212}")
                            .disabled(self.ui_scale <= MIN_UI_SCALE)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.adjust_ui_scale(-UI_SCALE_STEP, window, cx);
                            })),
                    )
                    .child(
                        div()
                            .w(px(64.))
                            .text_center()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{scale_percent}%")),
                    )
                    .child(
                        Button::new("increase-ui-scale")
                            .label("+")
                            .disabled(self.ui_scale >= MAX_UI_SCALE)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.adjust_ui_scale(UI_SCALE_STEP, window, cx);
                            })),
                    )
                    .child(
                        Button::new("reset-ui-scale")
                            .small()
                            .label(i18n::t("Reset"))
                            .disabled(self.ui_scale == 1.0)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.set_ui_scale(1.0, window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(i18n::t("Saved automatically for future launches.")),
            );

        // The density: the two pills of the reference.
        let mut density_control = h_flex().gap_2();
        for (index, (density, label)) in [
            (Density::Comfortable, i18n::t("Comfortable")),
            (Density::Compact, i18n::t("Compact")),
        ]
        .into_iter()
        .enumerate()
        {
            let selected = self.density == density;
            density_control = density_control.child(
                div()
                    .id(("density", index))
                    .px_3()
                    .py_1()
                    .rounded_full()
                    .text_sm()
                    .cursor_pointer()
                    .when(selected, |this| {
                        this.bg(accent).text_color(accent_foreground)
                    })
                    .when(!selected, |this| this.bg(hover).text_color(foreground))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_density(density, cx);
                    })),
            );
        }

        // The section of the interface: scale, density, layout and battery.
        let interface_control = v_flex()
            .gap_3()
            .mt_1()
            .child(scale_control)
            .child(density_control)
            .child(toggle(
                "split-view",
                i18n::t("Keep the chat list beside the conversation"),
                self.split_view,
                false,
                Whatfast::set_split_view,
            ))
            .child(toggle(
                "battery-saver",
                i18n::t("Battery saver"),
                self.battery_saver,
                false,
                Whatfast::set_battery_saver,
            ))
            .child(div().text_xs().text_color(muted).child(i18n::t(
                "The battery saver turns off the wallpaper and the smooth scrolling.",
            )));

        // The language: every embedded file is one row, with its name in its
        // own language.
        let mut language_rows = v_flex().gap_1().mt_1();
        for language in i18n::languages() {
            let active = i18n::current_language() == language.code;
            let code = language.code.to_string();
            language_rows = language_rows.child(
                h_flex()
                    .id(ElementId::Name(
                        format!("language-{}", language.code).into(),
                    ))
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(active, |this| this.bg(secondary))
                    .hover(move |this| this.bg(hover))
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(language.name),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(language.code.to_uppercase()),
                            ),
                    )
                    .when(active, |this| {
                        this.child(
                            Icon::new(WhatfastIcon::Check)
                                .with_size(px(18. * scale))
                                .text_color(accent),
                        )
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_language(code.clone(), window, cx);
                        cx.stop_propagation();
                    })),
            );
        }

        // The chats: how the composer sends.
        let chats_control = v_flex()
            .mt_1()
            .child(toggle(
                "enter-to-send",
                i18n::t("Enter sends the message"),
                self.enter_to_send,
                false,
                Whatfast::set_enter_to_send,
            ))
            .child(div().text_xs().text_color(muted).child(i18n::t(
                "Shift+Enter adds a line. With this off, Ctrl+Enter sends.",
            )));

        // Los estados: la tira de siempre o la galeria con todos a la vez.
        let statuses_control = v_flex()
            .mt_1()
            .child(toggle(
                "statuses-gallery",
                i18n::t("Show all statuses as a gallery"),
                self.settings.statuses_gallery,
                false,
                Whatfast::set_statuses_gallery,
            ))
            .child(div().text_xs().text_color(muted).child(i18n::t(
                "Every contact gets a row with all of their statuses, and the photos are downloaded to show them together.",
            )));

        // The notifications: the system toasts.
        let notifications_control = v_flex()
            .mt_1()
            .child(toggle(
                "notifications",
                i18n::t("Show notifications"),
                self.settings.notifications_enabled,
                false,
                Whatfast::set_notifications,
            ))
            .child(toggle(
                "notification-previews",
                i18n::t("Show a preview of the message"),
                self.settings.notification_previews,
                !self.settings.notifications_enabled,
                Whatfast::set_notification_previews,
            ))
            .child(
                Button::new("test-notification")
                    .outline()
                    .small()
                    .label(i18n::t("Send a test notification"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.test_notification();
                        cx.notify();
                    })),
            );

        // The sounds: one for a message that arrives and one for the message
        // that leaves. Every chip plays its sound when it is picked, so the
        // user hears the choice without waiting for a message.
        let sounds_control = v_flex()
            .mt_1()
            .gap_1()
            .child(toggle(
                "notification-sounds",
                i18n::t("Play sounds"),
                self.settings.sounds_enabled,
                false,
                Whatfast::set_sounds_enabled,
            ))
            .child(
                div()
                    .pt_1()
                    .text_sm()
                    .child(i18n::t("Sound when a message arrives")),
            )
            .child(sound_row(
                SoundEvent::Received,
                &self.settings.sound_received,
                self.settings.sounds_enabled,
                cx,
            ))
            .child(
                div()
                    .pt_1()
                    .text_sm()
                    .child(i18n::t("Sound when I send a message")),
            )
            .child(sound_row(
                SoundEvent::Sent,
                &self.settings.sound_sent,
                self.settings.sounds_enabled,
                cx,
            ))
            .child(
                div()
                    .pt_1()
                    .text_sm()
                    .child(i18n::t("Sound of a notification")),
            )
            .child(sound_row(
                SoundEvent::Notification,
                &self.settings.sound_notification,
                self.settings.sounds_enabled,
                cx,
            ));

        // La galeria de fondos: las imagenes que vienen con la aplicacion,
        // una imagen propia y el patron por defecto. La eleccion se guarda en
        // el perfil y se aplica sin reiniciar.
        whatfast_assets::ensure_installed();
        let wallpaper_is_set = !self.settings.chat_wallpaper.is_empty();
        let mut gallery = h_flex().flex_wrap().gap_2();
        for wallpaper in whatfast_assets::WALLPAPERS {
            let id = wallpaper.id;
            let active = self.settings.chat_wallpaper == whatfast_assets::relative_path(id);
            let tile = px(132. * scale);
            gallery = gallery.child(
                div()
                    .id(format!("gallery-wallpaper-{id}"))
                    .w(tile)
                    .cursor_pointer()
                    .rounded_md()
                    .border_1()
                    .border_color(if active { accent } else { border })
                    .overflow_hidden()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_gallery_wallpaper(id, cx);
                    }))
                    .child(
                        img(whatfast_assets::installed_path(id))
                            .w_full()
                            .h(px(74. * scale))
                            .object_fit(ObjectFit::Cover),
                    )
                    .child(
                        div()
                            .px_1()
                            .py_1()
                            .text_center()
                            .text_xs()
                            .text_color(if active { accent } else { muted })
                            .child(i18n::t(wallpaper.name)),
                    ),
            );
        }
        let opacity_pill = |id: &'static str, value: f32| {
            let active = (self.settings.chat_wallpaper_opacity - value).abs() < 0.01;
            Button::new(id)
                .small()
                .label(format!("{}%", (value * 100.) as u32))
                .when(active, |button| button.outline())
                .disabled(!wallpaper_is_set)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_chat_wallpaper_opacity(value, cx);
                }))
        };
        let chat_background_control = v_flex()
            .mt_1()
            .gap_2()
            .child(gallery)
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("wallpaper-pattern")
                            .small()
                            .label(i18n::t("Pattern"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.clear_chat_wallpaper(cx);
                            })),
                    )
                    .child(
                        Button::new("wallpaper-choose")
                            .small()
                            .label(i18n::t("Choose image..."))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.choose_chat_wallpaper(window, cx);
                            })),
                    )
                    .child(
                        Button::new("wallpaper-remove")
                            .small()
                            .label(i18n::t("Remove"))
                            .disabled(!wallpaper_is_set)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_chat_background(ChatBackground::None, cx);
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .flex_wrap()
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(i18n::t("Intensity")),
                    )
                    .child(opacity_pill("wallpaper-opacity-35", 0.35))
                    .child(opacity_pill("wallpaper-opacity-60", 0.6))
                    .child(opacity_pill("wallpaper-opacity-80", 0.8))
                    .child(opacity_pill("wallpaper-opacity-100", 1.0)),
            )
            .child(div().text_xs().text_color(muted).child(i18n::t(
                "A softer picture leaves the bubbles easier to read.",
            )));

        // The folder of "Save to folder".
        let download_text: SharedString = if self.settings.download_dir.is_empty() {
            i18n::t("Ask every time").into()
        } else {
            self.settings.download_dir.clone().into()
        };
        let storage_control = v_flex()
            .mt_1()
            .gap_2()
            .child(div().text_sm().text_color(muted).child(download_text))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("choose-download-dir")
                            .small()
                            .label(i18n::t("Choose folder"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.choose_download_dir(window, cx);
                            })),
                    )
                    .child(
                        Button::new("clear-download-dir")
                            .small()
                            .label(i18n::t("Ask every time"))
                            .disabled(self.settings.download_dir.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_download_dir(None, cx);
                            })),
                    ),
            );

        // The health of the local database: check it, repair it, and see
        // the last answer. The repair rebuilds the derived counters, so a
        // badge stuck by an old build clears here without reopening chats.
        let integrity_line: SharedString = if self.integrity_checking {
            i18n::t("Checking...").into()
        } else if let Some(status) = self.store.integrity_status.as_ref() {
            if status.database_ok && status.inconsistent_chats == 0 {
                i18n::t("The local database is consistent.").into()
            } else {
                format!(
                    "{} {}",
                    status.inconsistent_chats,
                    i18n::t("chats need repair")
                )
                .into()
            }
        } else {
            SharedString::from("")
        };
        let storage_health_control = v_flex()
            .mt_1()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("check-storage-health")
                            .small()
                            .label(i18n::t("Check now"))
                            .disabled(self.integrity_checking)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.load_integrity_status();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("repair-storage")
                            .small()
                            .label(i18n::t("Repair"))
                            .disabled(self.integrity_checking)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.repair_local_cache();
                                cx.notify();
                            })),
                    ),
            )
            .when(!integrity_line.is_empty(), |this| {
                this.child(div().text_sm().text_color(muted).child(integrity_line))
            });

        // The space the media cache takes on this device. The numbers come
        // from the sidecar, which only counts the files of this computer:
        // clearing them never touches the account, the phone or a message.
        let usage = self.storage_usage.as_ref();
        let total_bytes = usage.map(|usage| usage.total_bytes).unwrap_or(0);
        let total_files = usage.map(|usage| usage.total_files).unwrap_or(0);
        let total_line: SharedString = match usage {
            None => i18n::t("Reading the space of the media...").into(),
            Some(_) if total_files == 0 => i18n::t("There are no downloaded files.").into(),
            Some(_) => {
                let size_text = attachments::format_bytes(total_bytes);
                let files_text = total_files.to_string();
                i18n::t_args(
                    "{size} in {files} files",
                    &[("size", size_text.as_str()), ("files", files_text.as_str())],
                )
                .into()
            }
        };
        let mut storage_media_control = v_flex()
            .mt_1()
            .gap_2()
            .child(div().text_sm().child(total_line));
        if let Some(usage) = usage {
            // One row per kind: the label of the kind and what it takes. A
            // kind with no file is not a row, so the panel stays short.
            for bucket in &usage.buckets {
                if bucket.files == 0 {
                    continue;
                }
                let label: SharedString = match bucket.kind.as_str() {
                    "photo" => i18n::t("Photos").into(),
                    "video" => i18n::t("Videos").into(),
                    "audio" => i18n::t("Audio").into(),
                    "document" => i18n::t("Documents").into(),
                    "avatar" => i18n::t("Avatars").into(),
                    _ => i18n::t("Other files").into(),
                };
                storage_media_control = storage_media_control.child(
                    h_flex()
                        .justify_between()
                        .gap_4()
                        .child(div().text_sm().text_color(muted).child(label))
                        .child(
                            div()
                                .text_sm()
                                .text_color(muted)
                                .child(attachments::format_bytes(bucket.bytes)),
                        ),
                );
            }
            if !usage.folder.is_empty() {
                storage_media_control = storage_media_control.child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(usage.folder.clone()),
                );
            }
        }
        storage_media_control = storage_media_control.child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("refresh-media-cache")
                        .small()
                        .label(i18n::t("Refresh"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.load_storage_usage();
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("clear-media-cache")
                        .small()
                        .label(i18n::t("Clear media cache"))
                        .disabled(self.storage_clearing || total_files == 0)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.clear_media_cache();
                            cx.notify();
                        })),
                ),
        );

        // The catalog: the builtin themes and the ones the user made.
        let mut themes: Vec<AppTheme> = whatfast_core::theme::builtin_themes().to_vec();
        themes.extend(self.custom_themes.iter().cloned());
        // Grilla real de dos columnas en pares para que nunca desborde ni
        // envuelva nombres a la fuerza en el ancho lateral.
        let mut theme_rows = v_flex().gap_2().mt_1();
        for (pair_index, pair) in themes.chunks(2).enumerate() {
            let mut row_line = h_flex().w_full().gap_2();
            for (offset, theme) in pair.iter().enumerate() {
                let index = pair_index * 2 + offset;
                let selected = theme.id == self.theme_id;
                let custom = theme.builtin != Some(true);
                let delete_id = theme.id.clone();
                let select_id = theme.id.clone();
                let appearance = match theme.appearance {
                    ThemeAppearance::Dark => i18n::t("Dark"),
                    ThemeAppearance::Light => i18n::t("Light"),
                };
                let card = h_flex()
                    .id(("theme-row", index))
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .px_2()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .border_color(if selected { accent } else { border })
                    .cursor_pointer()
                    .when(selected, |this| this.bg(secondary))
                    .hover(move |this| this.bg(hover))
                    .child(
                        h_flex()
                            .flex_none()
                            .gap_1()
                            .items_center()
                            .justify_center()
                            .w(px(38. * scale))
                            .h(px(28. * scale))
                            .rounded_md()
                            .bg(tokens::token_color(theme, ThemeToken::BgApp))
                            .border_1()
                            .border_color(tokens::token_color(theme, ThemeToken::Border))
                            .child(
                                div()
                                    .size(px(9. * scale))
                                    .rounded_full()
                                    .bg(tokens::token_color(theme, ThemeToken::BubbleOutBg)),
                            )
                            .child(
                                div()
                                    .size(px(9. * scale))
                                    .rounded_full()
                                    .bg(tokens::token_color(theme, ThemeToken::Accent)),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(theme.name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(appearance),
                            ),
                    )
                    .when(selected, |this| {
                        this.child(
                            Icon::new(IconName::Check)
                                .with_size(px(14. * scale))
                                .text_color(accent),
                        )
                    })
                    .when(custom, |this| {
                        this.child(
                            div()
                                .id(("delete-theme", index))
                                .p_1()
                                .rounded_md()
                                .cursor_pointer()
                                .hover(move |style| style.bg(hover))
                                .child(
                                    Icon::new(WhatfastIcon::Trash)
                                        .with_size(px(14. * scale))
                                        .text_color(muted),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.delete_custom_theme(&delete_id, window, cx);
                                })),
                        )
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_theme(select_id.clone(), window, cx);
                    }));
                row_line = row_line.child(card);
            }
            if pair.len() == 1 {
                row_line = row_line.child(div().flex_1().min_w_0());
            }
            theme_rows = theme_rows.child(row_line);
        }

        // The editor of a custom theme: the accent of the palette.
        let mut accent_editor = v_flex().gap_2();
        if let Some(editing) = self.editing_theme.as_deref()
            && self.custom_themes.iter().any(|theme| theme.id == editing)
        {
            let id = editing.to_string();
            accent_editor = accent_editor
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(i18n::t("Accent color")),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .children(ACCENT_SWATCHES.iter().enumerate().map(|(index, color)| {
                            let id = id.clone();
                            let color = *color;
                            div()
                                .id(("accent-swatch", index))
                                .size(px(24. * scale))
                                .rounded_full()
                                .bg(rgb(color))
                                .border_1()
                                .border_color(border)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.set_theme_accent(&id, color, window, cx);
                                }))
                        })),
                );
        }

        let themes_control = v_flex()
            .mt_1()
            .gap_2()
            .child(theme_rows)
            .child(
                h_flex().child(
                    Button::new("new-theme")
                        .small()
                        .label(i18n::t("New theme"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.create_custom_theme(window, cx);
                        })),
                ),
            )
            .child(accent_editor);

        // The account.
        // Las cuentas de WhatsApp de este equipo. Cada una es un perfil con
        // su propia base y su propia sesion: la ventana abierta es una sola.
        let mut profiles_control = v_flex().gap_1();
        // El boton va arriba de la lista: es lo que se busca al abrir la
        // seccion, y abajo de una lista larga no se encuentra.
        profiles_control = profiles_control.child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .child(
                    Button::new("profile-add")
                        .small()
                        .label(i18n::t("Add account"))
                        .on_click(cx.listener(|this, _, _, cx| this.add_profile(cx))),
                )
                .when_some(self.profile_error.clone(), |row, error| {
                    row.child(div().text_xs().text_color(cx.theme().danger).child(error))
                }),
        );
        for (index, profile) in self.profiles.iter().enumerate() {
            let target_open = profile.target().map(str::to_string);
            let target_switch = profile.target().map(str::to_string);
            let name = match profile.name.as_deref() {
                Some(name) => name.to_string(),
                None => i18n::t("Default").to_string(),
            };
            let state = if profile.active {
                i18n::t("This window")
            } else if profile.running {
                i18n::t("Open in another window")
            } else if profile.linked {
                i18n::t("Linked")
            } else {
                i18n::t("Not linked yet")
            };
            let mut actions = h_flex().gap_2();
            if !profile.active {
                actions = actions.child(
                    Button::new(format!("profile-open-{index}"))
                        .small()
                        .label(i18n::t("Open"))
                        .disabled(profile.running)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_profile_window(target_open.clone(), cx);
                        })),
                );
                if !profile.running {
                    actions = actions.child(
                        Button::new(format!("profile-switch-{index}"))
                            .small()
                            .label(i18n::t("Use here"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.switch_profile(target_switch.clone(), cx);
                            })),
                    );
                }
            }
            profiles_control = profiles_control.child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .py_1()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().child(name))
                            .child(div().text_xs().text_color(muted).child(state)),
                    )
                    .child(actions),
            );
        }
        let account_control = h_flex().mt_1().child(
            Button::new("logout")
                .small()
                .danger()
                .label(if logout_pending {
                    i18n::t("Clearing\u{2026}")
                } else if self.confirming_logout {
                    i18n::t("Confirm")
                } else {
                    i18n::t("Log out")
                })
                .disabled(logout_pending)
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.confirming_logout {
                        this.request_logout();
                    } else {
                        this.confirming_logout = true;
                    }
                    cx.notify();
                })),
        );

        // The self-update: the version of this copy and the steps that
        // replace it. A check of the start only leaves a note when it finds
        // something; the panel is where the rest happens.
        let update_line = match self.update_phase {
            UpdatePhase::Idle => {
                i18n::t("The app asks the release for a newer version when it starts.").to_string()
            }
            UpdatePhase::Checking => i18n::t("Checking for updates\u{2026}").to_string(),
            UpdatePhase::UpToDate => i18n::t("Whatfast is up to date.").to_string(),
            UpdatePhase::Available => i18n::t_args(
                "Whatfast {version} is available.",
                &[("version", &self.update_version)],
            ),
            UpdatePhase::Downloading => {
                let received = self.update_received as f64 / (1024.0 * 1024.0);
                if self.update_total > 0 {
                    let total = self.update_total as f64 / (1024.0 * 1024.0);
                    i18n::t_args(
                        "Downloading {received} of {total} MB\u{2026}",
                        &[
                            ("received", &format!("{received:.1}")),
                            ("total", &format!("{total:.1}")),
                        ],
                    )
                } else {
                    i18n::t_args(
                        "Downloading {received} MB\u{2026}",
                        &[("received", &format!("{received:.1}"))],
                    )
                }
            }
            UpdatePhase::Ready => i18n::t_args(
                "Whatfast {version} is ready. Restart to install it.",
                &[("version", &self.update_version)],
            ),
            UpdatePhase::Installing => i18n::t("Installing the update\u{2026}").to_string(),
            UpdatePhase::Unsupported => {
                i18n::t("This platform has no package for the automatic update.").to_string()
            }
            UpdatePhase::Failed => {
                // Un 404 no es un error de la app: no hay paquete para esta
                // plataforma. No volcamos la URL completa en el panel.
                if self.update_error.contains("404") {
                    i18n::t("No update is available for this platform (404).").to_string()
                } else {
                    let detail: String = self.update_error.chars().take(120).collect();
                    i18n::t_args("The update failed: {error}", &[("error", &detail)])
                }
            }
        };
        let mut update_buttons = h_flex().gap_2();
        match self.update_phase {
            UpdatePhase::Available => {
                update_buttons = update_buttons.child(
                    Button::new("download-update")
                        .small()
                        .label(i18n::t("Download"))
                        .on_click(cx.listener(|this, _, _, cx| this.start_update_download(cx))),
                );
            }
            UpdatePhase::Ready => {
                update_buttons = update_buttons.child(
                    Button::new("install-update")
                        .small()
                        .label(i18n::t("Restart and install"))
                        .on_click(cx.listener(|this, _, _, cx| this.install_update(cx))),
                );
            }
            UpdatePhase::Checking | UpdatePhase::Downloading | UpdatePhase::Installing => {
                update_buttons = update_buttons.child(
                    Button::new("update-busy")
                        .small()
                        .label(i18n::t("Please wait\u{2026}"))
                        .disabled(true),
                );
            }
            _ => {
                update_buttons = update_buttons.child(
                    Button::new("check-updates")
                        .small()
                        .label(i18n::t("Check now"))
                        .on_click(cx.listener(|this, _, _, cx| this.start_update_check(false, cx))),
                );
            }
        }
        let update_control = v_flex()
            .mt_1()
            .gap_2()
            .child(div().text_sm().child(update_line))
            .child(div().text_xs().text_color(muted).child(i18n::t(
                "The update replaces the two executables and restarts Whatfast.",
            )))
            .child(update_buttons)
            .child(toggle(
                "check-updates",
                i18n::t("Check for updates when Whatfast starts"),
                self.check_updates,
                false,
                Whatfast::set_check_updates,
            ));

        // The about: the version and the privacy line.
        let about_control = v_flex()
            .mt_1()
            .gap_1()
            .child(
                div()
                    .text_sm()
                    .child(format!("Whatfast {}", env!("CARGO_PKG_VERSION"))),
            )
            .child(div().text_xs().text_color(muted).child(i18n::t(
                "The messages stay on this device and the credentials never enter the interface.",
            )));

        div()
            .absolute()
            // The column of the settings sits next to the column of icons,
            // the same way the reference draws it.
            .left(px(56. * scale))
            .right_0()
            .top_0()
            .bottom_0()
            // port: el panel de la referencia no oscurece el resto de la
            // ventana: la conversacion sigue visible al lado.
            // Without occlusion the clicks fall through to the conversation
            // below, which is behind the panel.
            .occlude()
            .flex()
            .justify_start()
            .child(
                v_flex()
                    .w(px(settings_width))
                    .max_w_full()
                    .h_full()
                    .border_r_1()
                    .border_color(border)
                    .bg(cx.theme().background)
                    .child(
                        h_flex()
                            .px_5()
                            .pt_5()
                            .pb_2()
                            .gap_3()
                            .items_center()
                            .border_b_1()
                            .border_color(border)
                            .child(
                                div()
                                    .size(px(52. * scale))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(secondary)
                                    .child(
                                        Icon::new(IconName::User)
                                            .with_size(px(26. * scale))
                                            .text_color(muted),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(px(20. * scale))
                                            .font_weight(FontWeight::BOLD)
                                            .child("Whatfast"),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(muted)
                                            .child(format!(
                                                "{}: {}",
                                                i18n::t("Profile"),
                                                crate::helpers::active_profile_badge()
                                                    .unwrap_or("Default")
                                            )),
                                    ),
                            )
                            .child(Button::new("close-settings").label("\u{00d7}").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.sidebar_view = SidebarView::Chats;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        v_flex()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .child(
                                div()
                                    .px_5()
                                    .pt_3()
                                    .child(Input::new(&self.settings_search).small()),
                            )
                            .child(
                        v_flex()
                            .id("settings-sections")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.settings_scroll)
                            .on_scroll_wheel(cx.listener(|this, event, window, cx| {
                                this.handle_smooth_scroll_input(
                                    ScrollSurface::Settings,
                                    event,
                                    window,
                                    cx,
                                );
                            }))
                            .px_5()
                            .pt_3()
                            .pb_6()
                            .gap_0()
                            .child(fold(
                                "Accounts",
                                WhatfastIcon::Messages,
                                i18n::t("Accounts"),
                                i18n::t(
                                    "Each account keeps its own chats and its own linked phone."
                                ),
                                profiles_control,
                            ))
                            .child(fold_row(
                                "Automatic replies",
                                WhatfastIcon::Reply,
                                i18n::t("Automatic replies"),
                                i18n::t(
                                    "Answers your chats while you are away, with the rules you write."
                                ),
                                &self.autoreply_panel.status(),
                                self.autoreply_panel.render(self, cx),
                            ))
                            .child(fold(
                                "Desktop & Export",
                                WhatfastIcon::Settings,
                                i18n::t("Desktop & Export"),
                                "",
                                v_flex()
                                    .gap_3()
                                    // Los interruptores van en filas limpias,
                                    // separados de los botones de exportar.
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .gap_3()
                                            .py_1()
                                            .pr_4()
                                            .child(div().text_sm().child(i18n::t("Autostart")))
                                            .child(
                                                Switch::new("toggle-autostart")
                                                    .checked(self.settings.autostart)
                                                    .on_click(cx.listener(|this, value, _, cx| {
                                                        let value = *value;
                                                        this.settings.autostart = value;
                                                        crate::tray::set_autostart(value);
                                                        this.save_settings();
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .gap_3()
                                            .py_1()
                                            .pr_4()
                                            .child(div().text_sm().child(i18n::t("Do Not Disturb")))
                                            .child(
                                                Switch::new("toggle-dnd")
                                                    .checked(self.do_not_disturb)
                                                    .on_click(cx.listener(|this, value, _, cx| {
                                                        this.do_not_disturb = *value;
                                                        this.save_settings();
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .flex_wrap()
                                            .child(
                                                Button::new("export-chat-txt")
                                                    .outline()
                                                    .small()
                                                    .label(i18n::t("Export TXT"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.export_active_chat_as("txt", cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("export-chat-json")
                                                    .outline()
                                                    .small()
                                                    .label(i18n::t("Export JSON"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.export_active_chat_as("json", cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("export-chat-html")
                                                    .outline()
                                                    .small()
                                                    .label(i18n::t("Export HTML"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.export_active_chat_as("html", cx);
                                                    })),
                                            ),
                                    ),
                            ))
                            .child(fold(
                                "Accessibility",
                                WhatfastIcon::Settings,
                                i18n::t("Accessibility"),
                                "",
                                v_flex()
                                    .gap_3()
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .gap_3()
                                            .py_1()
                                            .pr_4()
                                            .child(div().text_sm().child(i18n::t("High contrast")))
                                            .child(
                                                Switch::new("toggle-high-contrast")
                                                    .checked(self.high_contrast)
                                                    .on_click(cx.listener(|this, value, window, cx| {
                                                        this.high_contrast = *value;
                                                        this.apply_active_theme(window, cx);
                                                        this.save_settings();
                                                    })),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .gap_3()
                                            .py_1()
                                            .pr_4()
                                            .child(div().text_sm().child(i18n::t("Reduced motion")))
                                            .child(
                                                Switch::new("toggle-reduced-motion")
                                                    .checked(self.reduced_motion)
                                                    .on_click(cx.listener(|this, value, _, cx| {
                                                        this.reduced_motion = *value;
                                                        this.save_settings();
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .child(
                                        Button::new("open-shortcuts-help")
                                            .outline()
                                            .small()
                                            .label(i18n::t("Keyboard shortcuts"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.sidebar_view = SidebarView::Chats;
                                                this.show_shortcuts_help = true;
                                                cx.notify();
                                            })),
                                    ),
                            ))
                            .child(fold_row(
                                "Language",
                                WhatfastIcon::Globe,
                                i18n::t("Language"),
                                i18n::t("The language of the interface."),
                                language_status,
                                language_rows,
                            ))
                            .child(fold(
                                "Interface",
                                WhatfastIcon::Settings,
                                i18n::t("Interface"),
                                i18n::t("Scale, spacing and the layout of the window."),
                                interface_control,
                            ))
                            .child(fold(
                                "Chats",
                                WhatfastIcon::Messages,
                                i18n::t("Chats"),
                                i18n::t("How the composer sends a message."),
                                chats_control,
                            ))
                            .child(fold(
                                "Statuses",
                                WhatfastIcon::Status,
                                i18n::t("Statuses"),
                                i18n::t("How the statuses of the contacts are shown."),
                                statuses_control,
                            ))
                            .child(fold(
                                "Notifications",
                                WhatfastIcon::Bell,
                                i18n::t("Notifications"),
                                i18n::t("Toasts when a message arrives in the background."),
                                notifications_control,
                            ))
                            .child(fold(
                                "Sounds",
                                WhatfastIcon::Volume,
                                i18n::t("Sounds"),
                                i18n::t("The sounds of the messages that arrive and leave."),
                                sounds_control,
                            ))
                            .child(fold(
                                "Downloads",
                                WhatfastIcon::Download,
                                i18n::t("Downloads"),
                                i18n::t("The folder of \"Save to folder\"."),
                                storage_control,
                            ))
                            .child(fold(
                                "Media cache",
                                WhatfastIcon::Storage,
                                i18n::t("Media cache"),
                                i18n::t(
                                    "The photos, videos, audio and documents this device downloaded.",
                                ),
                                storage_media_control,
                            ))
                            .child(fold(
                                "Storage health",
                                WhatfastIcon::CheckDouble,
                                i18n::t("Storage health"),
                                i18n::t(
                                    "Check the local database and repair unread counters if needed.",
                                ),
                                storage_health_control,
                            ))
                            .child(fold(
                                "Chat background",
                                WhatfastIcon::Image,
                                i18n::t("Chat background"),
                                i18n::t("Choose the wallpaper behind your messages."),
                                chat_background_control,
                            ))
                            .child(fold_row(
                                "Themes",
                                WhatfastIcon::Palette,
                                i18n::t("Themes"),
                                i18n::t("The palette of the app and the themes you made."),
                                &theme_status,
                                themes_control,
                            ))
                            .child(fold(
                                "Account",
                                WhatfastIcon::Warning,
                                i18n::t("Log out"),
                                i18n::t("Sign out of this device and clear the local data."),
                                account_control,
                            ))
                            .child(fold(
                                "Updates",
                                WhatfastIcon::Download,
                                i18n::t("Updates"),
                                i18n::t("The version of Whatfast and its updates."),
                                update_control,
                            ))
                            .child(fold(
                                "About",
                                WhatfastIcon::Shield,
                                i18n::t("About"),
                                i18n::t("Whatfast keeps the messages on this device."),
                                about_control,
                            )),
                            )
                            .child(crate::scrollbar::overlay(
                                "settings-scrollbar",
                                &self.settings_scroll,
                            )),
                    ),
            )
    }
}
