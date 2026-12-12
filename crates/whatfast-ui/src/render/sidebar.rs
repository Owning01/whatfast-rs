//! La columna de chats: la lista, sus menus y las vistas que no son conversaciones.

use super::*;

impl Whatfast {
    pub(crate) fn render_chats(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let selected = self.store.selected_chat_id.clone();
        // The split view keeps the list beside the conversation: on a narrow
        // window the list would hide when a chat opens.
        let compact = !self.split_view && window.viewport_size().width < px(800. * self.ui_scale);
        // La columna de los chats se esconde con su boton, pero no cuando no
        // hay ninguna conversacion abierta: ahi no quedaria nada en la
        // ventana y no habria donde tocar para traerla de vuelta. La regla es
        // la misma que usan los botones del riel para abrirla y cerrarla.
        let show_sidebar = self.sidebar_visible(compact);
        // El ancho que entra en esta ventana: el que guardo el usuario se
        // achica con la ventana para que la conversacion no desaparezca.
        let column_width = self.sidebar_width_for(window.viewport_size().width);
        // Mientras se arrastra el borde de la columna, el puntero se sigue
        // con un escucha de la ventana entera: a los pocos pixeles el puntero
        // sale del asa y el borde no recibiria mas movimientos.
        if self.sidebar_dragging {
            let moved = cx.entity().downgrade();
            window.on_mouse_event(move |event: &MouseMoveEvent, _phase, window, cx| {
                let viewport_w = window.viewport_size().width;
                let _ = moved.update(cx, |this, cx| {
                    if !this.sidebar_dragging {
                        return;
                    }
                    let rail = crate::navrail::column_width(this.ui_scale);
                    let width = (f32::from(event.position.x) - f32::from(rail)) / this.ui_scale;
                    let max_ratio =
                        ((f32::from(viewport_w) - f32::from(rail)) * 0.45) / this.ui_scale;
                    let max_allowed = crate::app::MAX_SIDEBAR_WIDTH
                        .min(max_ratio.max(crate::app::MIN_SIDEBAR_WIDTH));
                    this.sidebar_width = width.clamp(crate::app::MIN_SIDEBAR_WIDTH, max_allowed);
                    cx.notify();
                });
            });
            let released = cx.entity().downgrade();
            window.on_mouse_event(move |_: &MouseUpEvent, _phase, _window, cx| {
                let _ = released.update(cx, |this, cx| {
                    if this.sidebar_dragging {
                        this.sidebar_dragging = false;
                        cx.notify();
                    }
                });
            });
        }
        if self.video_seek_dragging.is_some() {
            let moved = cx.entity().downgrade();
            window.on_mouse_event(move |event: &MouseMoveEvent, _phase, window, cx| {
                let _ = moved.update(cx, |this, cx| {
                    let Some(key) = this.video_seek_dragging.clone() else {
                        return;
                    };
                    let Some(bounds) = this.video_seek_drag_bounds else {
                        return;
                    };
                    let duration = this.video_seek_drag_duration;
                    if duration <= 0.0 {
                        return;
                    }
                    let width = f32::from(bounds.size.width).max(1.0);
                    let fraction = ((f32::from(event.position.x) - f32::from(bounds.origin.x))
                        / width)
                        .clamp(0.0, 1.0);
                    let dispatch = this
                        .video_seek_last_sent_at
                        .is_none_or(|at| at.elapsed() >= std::time::Duration::from_millis(45));
                    this.seek_video(key, fraction * duration, dispatch, window, cx);
                });
            });
            let released = cx.entity().downgrade();
            window.on_mouse_event(move |event: &MouseUpEvent, _phase, window, cx| {
                let _ = released.update(cx, |this, cx| {
                    let Some(key) = this.video_seek_dragging.take() else {
                        return;
                    };
                    let bounds = this.video_seek_drag_bounds.take();
                    let duration = this.video_seek_drag_duration;
                    this.video_seek_suppress_click = true;
                    cx.on_next_frame(window, |this, _, _| {
                        this.video_seek_suppress_click = false;
                    });
                    if let Some(bounds) = bounds
                        && duration > 0.0
                    {
                        let width = f32::from(bounds.size.width).max(1.0);
                        let fraction = ((f32::from(event.position.x) - f32::from(bounds.origin.x))
                            / width)
                            .clamp(0.0, 1.0);
                        this.seek_video(key, fraction * duration, true, window, cx);
                    } else {
                        cx.notify();
                    }
                });
            });
        }
        let show_conversation = !compact || selected.is_some();
        // En una ventana angosta la columna que reemplaza a los chats (los
        // estados, los canales, los archivados) se queda con todo el ancho:
        // el panel que la acompana no entra y la columna sola no puede dejar
        // un hueco muerto al lado.
        let full_column = compact && !show_conversation;
        let view = self.sidebar_view;
        let states_open = view == SidebarView::States;
        let channels_open = view == SidebarView::Channels;
        let archived_open = view == SidebarView::Archived;
        let agents_open = view == SidebarView::Agents;
        // El menu de los filtros: lo abre la flecha del final de la fila de
        // los chips y elige el filtro de la columna.
        let filter_menu = cx.try_global::<ChatFilterMenu>();
        let filter_menu_open = filter_menu.is_some_and(|menu| menu.open);
        let filter_menu_position = filter_menu
            .map(|menu| menu.position)
            .unwrap_or(point(px(0.), px(0.)));
        let filter_menu_active = self.store.chat_filter();
        let filter_menu_scale = self.ui_scale;
        let filter_menu_hover = cx.theme().muted;
        let filter_menu_foreground = cx.theme().foreground;
        let filter_menu_accent = cx.theme().accent;
        let filter_menu_panel = cx.theme().popover;
        let filter_menu_border = cx.theme().muted_foreground.opacity(0.22);
        let filter_menu_viewport = window.viewport_size();
        h_flex()
            .size_full()
            // The menu de los filtros se dibuja encima de la columna, asi
            // que la raiz es la que lo posiciona.
            .relative()
            // El menu de los filtros se cierra con la tecla de escape, como
            // los otros menus de la aplicacion.
            .capture_key_down(cx.listener(|_this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape"
                    && cx
                        .try_global::<ChatFilterMenu>()
                        .is_some_and(|menu| menu.open)
                {
                    cx.default_global::<ChatFilterMenu>().open = false;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            // The column of icons is the left edge of the window: it is the
            // navigation of the web client, the same way.
            .child(
                div()
                    .h_full()
                    .flex_none()
                    .when(self.active_focus_zone == FocusZone::NavRail, |el| {
                        el.border_2().border_color(cx.theme().ring)
                    })
                    .child(self.nav_rail.clone()),
            )
            .when(show_sidebar, |root| {
                root.child(
                    div()
                        .relative()
                        .h_full()
                        .flex_none()
                        .when(full_column, |column| column.flex_1())
                        .when(!full_column, |column| {
                            column.w(px(column_width * self.ui_scale))
                        })
                        .child(if agents_open {
                            // The screen of the agents is its own view: the column of
                            // the harnesses takes the place of the chats.
                            self.render_agents(cx)
                        } else if states_open {
                            // The states are their own view: they take the place of
                            // the column of chats.
                            self.render_states(cx)
                        } else if channels_open {
                            // The channels are their own view too.
                            self.render_channels(cx)
                        } else if archived_open {
                            // The archived conversations are their own view.
                            self.render_archived(cx)
                        } else {
                            self.render_sidebar(cx)
                        }),
                )
            })
            .when(show_conversation, |root| {
                if agents_open {
                    // The screen of the agents is open: the permissions and
                    // the tray of drafts sit next to the list of the harnesses.
                    root.child(self.agents_panel.render_panel(self, cx))
                } else if self.selected_newsletter.is_some() {
                    // A channel is open: its posts take the place of the
                    // conversation.
                    root.child(self.newsletter_panel.render(self, cx))
                } else if states_open {
                    // The view of the states is open: the panel of the
                    // composer sits next to the list of the states.
                    root.child(self.status_strip.render_panel(self, cx))
                } else if channels_open {
                    // The view of the channels is open: the panel of the
                    // discovery sits next to the list of the channels.
                    root.child(self.render_channels_panel(cx))
                } else {
                    let dock_info =
                        self.chat_info.is_some() && window.viewport_size().width >= px(1080.);
                    // Cambiar de chat desvanece la conversacion entera: la
                    // lista de mensajes cambia de golpe y sin esto parece que
                    // la ventana se reescribio.
                    let conversacion = format!(
                        "conversation-in-{}",
                        self.store.selected_chat_id.clone().unwrap_or_default()
                    );
                    root.child(crate::motion::enter(
                        conversacion,
                        self.render_conversation(compact, window, cx),
                        0.0,
                        crate::motion::QUICK_MS,
                    ))
                    // The panel of the members is docked next to the
                    // conversation of a group.
                    .child(self.member_panel.render(self, cx))
                    .when(dock_info, |r| {
                        r.child(
                            div()
                                .w(px(360. * self.ui_scale))
                                .h_full()
                                .flex_none()
                                .border_l_1()
                                .border_color(cx.theme().border)
                                .bg(cx.theme().background)
                                .child(self.render_chat_info(cx)),
                        )
                    })
                }
            })
            // El asa del ancho de la columna: seis pixeles sobre su borde
            // derecho y encima de todo, porque la barra de desplazamiento de
            // la lista de los chats queda justo debajo.
            .when(show_sidebar && !full_column, |root| {
                let rail = crate::navrail::column_width(self.ui_scale);
                let left = rail + px(column_width * self.ui_scale) - px(3.);
                root.child(
                    div()
                        .id("sidebar-resize")
                        .absolute()
                        .top_0()
                        .left(left)
                        .h_full()
                        .w(px(6. * self.ui_scale))
                        .cursor(CursorStyle::ResizeLeftRight)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.sidebar_dragging = true;
                                cx.notify();
                            }),
                        ),
                )
            })
            .when(filter_menu_open, |root| {
                // Los filtros del menu: los de la fila de los chips y el de
                // los archivados, que es su propia vista.
                let filters = [
                    ChatFilter::All,
                    ChatFilter::Unread,
                    ChatFilter::Favorites,
                    ChatFilter::Groups,
                    ChatFilter::Mentions,
                    ChatFilter::Archived,
                ];
                let width = px(210. * filter_menu_scale);
                let height = px(34. * filter_menu_scale * filters.len() as f32)
                    + px(12. * filter_menu_scale);
                // El menu no sale de la ventana.
                let left = filter_menu_position
                    .x
                    .min(filter_menu_viewport.width - width - px(8.))
                    .max(px(8.));
                let top = filter_menu_position
                    .y
                    .min(filter_menu_viewport.height - height - px(8.))
                    .max(px(8.));
                let mut menu = v_flex()
                    .w(width)
                    .rounded_md()
                    .border_1()
                    .border_color(filter_menu_border)
                    .bg(filter_menu_panel)
                    .py(px(4.));
                for (index, filter) in filters.into_iter().enumerate() {
                    let selected = filter == filter_menu_active;
                    let color = if selected {
                        filter_menu_accent
                    } else {
                        filter_menu_foreground
                    };
                    menu = menu.child(
                        div()
                            .id(("chat-filter-menu-item", index))
                            .w_full()
                            .px_3()
                            .py(px(6.))
                            .flex()
                            .gap_3()
                            .items_center()
                            .text_sm()
                            .cursor_pointer()
                            .hover(move |style| style.bg(filter_menu_hover))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.set_chat_filter(filter, window, cx);
                                // Los archivados son su propia vista: la
                                // columna los muestra en la de los archivados.
                                if filter == ChatFilter::Archived {
                                    this.sidebar_view = SidebarView::Archived;
                                }
                                cx.default_global::<ChatFilterMenu>().open = false;
                                // El clic no sigue hacia la fila de la lista,
                                // que esta debajo del menu: al abrir una
                                // conversacion el filtro vuelve a ser el de
                                // todos.
                                cx.stop_propagation();
                                cx.notify();
                            }))
                            // El filtro que esta puesto lleva el visto.
                            .child(if selected {
                                div().flex_none().w(px(16. * filter_menu_scale)).child(
                                    Icon::new(IconName::Check)
                                        .with_size(px(14. * filter_menu_scale))
                                        .text_color(filter_menu_accent),
                                )
                            } else {
                                div().flex_none().w(px(16. * filter_menu_scale))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .text_color(color)
                                    .child(i18n::t(filter.label())),
                            ),
                    );
                }
                root.child(
                    // El fondo que cierra el menu con cualquier clic fuera de
                    // el, el mismo patron que el menu de la fila.
                    div()
                        .id("chat-filter-menu-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_click(cx.listener(|_this, _, _, cx| {
                            cx.default_global::<ChatFilterMenu>().open = false;
                            // El clic no sigue hacia la fila de la lista:
                            // abrir el menu no abre una conversacion.
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .on_aux_click(cx.listener(|_this, _, _, cx| {
                            cx.default_global::<ChatFilterMenu>().open = false;
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .child(menu.absolute().left(left).top(top)),
                )
            })
    }

    /// The row of filters of the column of chats.
    ///
    /// port: the `.chat-filters` row of the origin
    /// (`tauri/src/styles.css`): the chips scroll sideways, the active one
    /// wears the accent of the theme.
    ///
    /// The reference draws a round button with an arrow at the end of the
    /// row: it opens the menu of the filters that do not fit in the row.
    pub(crate) fn render_chat_filters(
        &mut self,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let active = self.store.chat_filter();
        let accent = cx.theme().accent;
        let border = cx.theme().border;
        let hover = cx.theme().muted;
        let foreground = cx.theme().muted_foreground;
        let ui_scale = self.ui_scale;
        h_flex()
            .id("chat-filters")
            .flex_none()
            .gap(px(4.))
            // Aire sobre los chips: el anillo de foco del buscador no debe
            // tocar "Todos". La columna derecha deja que el ultimo chip
            // ("Mentions") se deslice entero en vez de quedar cortado.
            .pt(px(8.))
            .pb(px(8.))
            .pr(px(4.))
            .overflow_x_scroll()
            .children(ChatFilter::ALL.into_iter().map(|filter| {
                let selected = filter == active && self.active_chat_folder.is_none();
                div()
                    .id(ElementId::Name(
                        format!("chat-filter-{}", filter.label()).into(),
                    ))
                    .flex_none()
                    .px(px(9.))
                    .py(px(5.))
                    .rounded_full()
                    .border_1()
                    .border_color(if selected { accent } else { border })
                    .text_xs()
                    .cursor_pointer()
                    // El chip activo de la referencia lleva el verde del
                    // tema de fondo y el texto del mismo verde.
                    .when(selected, |chip| {
                        chip.bg(cx.theme().selection).text_color(accent)
                    })
                    .when(!selected, |chip| chip.text_color(cx.theme().foreground))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.active_chat_folder = None;
                        this.set_chat_filter(filter, window, cx);
                        // Eligir un chip cierra el menu de los filtros.
                        cx.default_global::<ChatFilterMenu>().open = false;
                        cx.notify();
                    }))
                    .child(i18n::t(filter.label()))
            }))
            .children(self.settings.chat_folders.iter().map(|folder| {
                let name = folder.name.clone();
                let selected = self.active_chat_folder.as_deref() == Some(name.as_str());
                let name_click = name.clone();
                div()
                    .id(ElementId::Name(format!("chat-folder-{name}").into()))
                    .flex_none()
                    .px(px(11.))
                    .py(px(5.))
                    .rounded_full()
                    .border_1()
                    .border_color(if selected { accent } else { border })
                    .text_xs()
                    .cursor_pointer()
                    .when(selected, |chip| {
                        chip.bg(cx.theme().selection).text_color(accent)
                    })
                    .when(!selected, |chip| chip.text_color(cx.theme().foreground))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.active_chat_folder = Some(name_click.clone());
                        this.set_chat_filter(ChatFilter::All, window, cx);
                        cx.default_global::<ChatFilterMenu>().open = false;
                        cx.notify();
                    }))
                    .child(name)
            }))
            // El boton de la flecha de la referencia: esta al final de la
            // fila y abre el menu de los filtros de la columna.
            .child(
                div()
                    .id("chat-filter-menu-button")
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(30. * ui_scale))
                    .rounded_full()
                    .border_1()
                    .border_color(border)
                    .text_color(foreground)
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(|_this, event: &ClickEvent, _, cx| {
                        let menu = cx.default_global::<ChatFilterMenu>();
                        menu.open = !menu.open;
                        // El menu se abre donde esta el puntero, como el
                        // menu de la fila de la conversacion.
                        menu.position = event.mouse_position().unwrap_or(point(px(0.), px(0.)));
                        cx.notify();
                    }))
                    .child(Icon::new(IconName::ChevronDown).with_size(px(14. * ui_scale))),
            )
    }

    /// The view of the agents, the column that replaces the chats.
    ///
    /// The column lists the harnesses of this machine; the pane of the
    /// permissions and the tray of drafts are drawn by the panel of the right.
    pub(crate) fn render_agents(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        self.agents_panel.render_list(self, cx)
    }

    /// The view of the states, the column that replaces the chats.
    pub(crate) fn render_states(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let scale = self.ui_scale;
        let foreground = cx.theme().foreground;
        let hover = cx.theme().muted;
        v_flex()
            .h_full()
            .w_full()
            .flex_none()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                v_flex()
                    .flex_none()
                    .px(px(20. * scale))
                    .py_2()
                    .gap_1()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(24. * scale))
                                    .font_weight(FontWeight::BOLD)
                                    .child(i18n::t("States")),
                            )
                            .child(
                                // El boton del estado nuevo: en la referencia es
                                // un circulo con el borde, no el relleno verde.
                                div()
                                    .id("new-status")
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(22. * scale))
                                    .rounded_full()
                                    .border(px(1.5 * scale))
                                    .border_color(foreground)
                                    .text_color(foreground)
                                    .cursor_pointer()
                                    .hover(move |style| style.bg(hover))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.status_strip.publish_photo_status(window, cx);
                                    }))
                                    .child(Icon::new(IconName::Plus).with_size(px(12. * scale))),
                            ),
                    ),
            )
            // La barra de los estados, siempre a la vista: se arrastra o
            // se hace clic en el carril.
            .child(
                v_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(self.status_strip.render_view(self, cx))
                    .child(crate::scrollbar::overlay(
                        "statuses-scrollbar",
                        self.status_strip
                            .view_scroll(self.settings.statuses_gallery),
                    )),
            )
    }

    /// The view of the channels, the column that replaces the chats.
    pub(crate) fn render_channels(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let scale = self.ui_scale;
        // El borde del boton del canal nuevo: en la referencia es un anillo
        // gris, no el relleno verde del boton de la columna de los chats.
        let ring = cx.theme().muted_foreground.opacity(0.55);
        let hover = cx.theme().muted;
        v_flex()
            .h_full()
            .w_full()
            .flex_none()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                v_flex()
                    .flex_none()
                    .px_3()
                    .py_2()
                    .gap_1()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(24. * scale))
                                    .font_weight(FontWeight::BOLD)
                                    .child(i18n::t("Channels")),
                            )
                            .child(
                                // El boton de crear un canal: la referencia lo
                                // dibuja con el borde y no con el relleno
                                // verde del boton de la columna de los chats.
                                div()
                                    .id("new-channel")
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(22. * scale))
                                    .rounded_full()
                                    .border_2()
                                    .border_color(ring)
                                    .text_color(cx.theme().foreground)
                                    .cursor_pointer()
                                    .hover(move |style| style.bg(hover))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.newsletter_panel.open_create();
                                        cx.notify();
                                    }))
                                    .child(Icon::new(IconName::Plus).with_size(px(12. * scale))),
                            ),
                    )
                    // El buscador va con el titulo: en la referencia los dos
                    // arrancan en la misma columna.
                    .child(
                        div().pt_1().child(
                            Input::new(self.newsletter_panel.search_input())
                                .w_full()
                                .h(px(38. * scale))
                                .rounded_full()
                                .bg(cx.theme().input)
                                .border_1()
                                .border_color(cx.theme().border)
                                .prefix(
                                    Icon::new(IconName::Search)
                                        .with_size(px(17. * scale))
                                        .text_color(cx.theme().muted_foreground),
                                ),
                        ),
                    ),
            )
            .child(self.newsletter_panel.render_list(self, cx))
            .child(self.newsletter_panel.render_list_footer(cx))
    }

    /// The panel that sits next to the list of channels.
    ///
    /// The reference draws the bubble of the brand at the top, the big title
    /// of the discovery and the phrase that explains what a channel is.
    pub(crate) fn render_channels_panel(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let scale = self.ui_scale;
        let muted = cx.theme().muted_foreground;
        v_flex()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .p_4()
            // El dibujo de la burbuja va arriba del todo.
            .child(
                div()
                    .mb(px(26. * scale))
                    .child(self.channels_bubble(64. * scale, cx)),
            )
            .child(
                div()
                    .mb(px(10. * scale))
                    .text_size(px(30. * scale))
                    .text_color(cx.theme().foreground)
                    .text_center()
                    .child(i18n::t("Discover channels")),
            )
            .child(
                v_flex()
                    .items_center()
                    .gap(px(2. * scale))
                    .child(
                        div()
                            .text_size(px(15. * scale))
                            .text_color(muted)
                            .text_center()
                            .child(i18n::t(
                                "Entertainment, news, sports, lifestyle, people and much more.",
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(15. * scale))
                            .text_color(muted)
                            .text_center()
                            .child(i18n::t("Follow the channels you like.")),
                    ),
            )
    }

    /// The bubble of the discovery of the channels.
    ///
    /// The reference draws a big bubble with the eyes of the brand: a circle
    /// with a point at the bottom left, two arcs and a dot inside. The
    /// drawing is a canvas: the body is one path, so the gray of the bubble
    /// does not pile up where the shapes meet, and the eyes are holes of the
    /// color of the panel.
    pub(crate) fn channels_bubble(&self, diameter: f32, cx: &mut Context<Self>) -> gpui::Div {
        // El cuerpo de la burbuja es un gris apagado y los ojos son el fondo
        // del panel: el dibujo es un agujero, no una mancha.
        let body_color = cx.theme().muted_foreground.opacity(0.33);
        let hole = cx.theme().background;
        div().size(px(diameter)).child(
            canvas(
                move |bounds, _, _| bounds,
                move |bounds, _, window, _| {
                    let side = bounds.size.width.to_f64() as f32;
                    let origin_x = bounds.origin.x.to_f64() as f32;
                    let origin_y = bounds.origin.y.to_f64() as f32;
                    let radius = side * 0.42;
                    let center_x = origin_x + side * 0.56;
                    let center_y = origin_y + side * 0.44;

                    // El cuerpo: el circulo de la burbuja y, pegada a el,
                    // la punta de abajo a la izquierda. Es un solo camino
                    // para que el gris no se junte dos veces.
                    let mut body_path = gpui::PathBuilder::default();
                    body_path.move_to(point(
                        px(center_x - radius * 0.94),
                        px(center_y + radius * 0.34),
                    ));
                    // El arco largo del circulo: desde la punta de la
                    // izquierda, por arriba, por la derecha y por abajo,
                    // hasta el notch de la punta.
                    body_path.arc_to(
                        point(px(radius), px(radius)),
                        px(0.),
                        true,
                        true,
                        point(px(center_x - radius * 0.34), px(center_y + radius * 0.94)),
                    );
                    // La punta: la arista de adentro y la de afuera.
                    body_path.cubic_bezier_to(
                        point(px(center_x - radius * 0.92), px(center_y + radius * 1.03)),
                        point(px(center_x - radius * 0.62), px(center_y + radius * 1.02)),
                        point(px(center_x - radius * 0.74), px(center_y + radius * 1.02)),
                    );
                    body_path.cubic_bezier_to(
                        point(px(center_x - radius * 0.94), px(center_y + radius * 0.34)),
                        point(px(center_x - radius * 1.02), px(center_y + radius * 0.85)),
                        point(px(center_x - radius * 1.00), px(center_y + radius * 0.55)),
                    );
                    body_path.close();
                    if let Ok(path) = body_path.build() {
                        window.paint_path(path, body_color);
                    }

                    // Los dos ojos: un arco a cada lado del punto.
                    for side in [-1., 1.] {
                        let mut eye = gpui::PathBuilder::stroke(px(radius * 0.17));
                        eye.move_to(point(
                            px(center_x + side * radius * 0.53),
                            px(center_y - radius * 0.36),
                        ));
                        eye.cubic_bezier_to(
                            point(
                                px(center_x + side * radius * 0.53),
                                px(center_y + radius * 0.36),
                            ),
                            point(
                                px(center_x + side * radius * 0.70),
                                px(center_y - radius * 0.13),
                            ),
                            point(
                                px(center_x + side * radius * 0.70),
                                px(center_y + radius * 0.13),
                            ),
                        );
                        if let Ok(path) = eye.build() {
                            window.paint_path(path, hole);
                        }
                    }

                    // El punto del medio.
                    window.paint_quad(gpui::PaintQuad {
                        bounds: gpui::Bounds {
                            origin: point(
                                px(center_x - radius * 0.15),
                                px(center_y - radius * 0.15),
                            ),
                            size: size(px(radius * 0.30), px(radius * 0.30)),
                        },
                        corner_radii: gpui::Corners::all(px(radius * 0.15)),
                        background: hole.into(),
                        border_widths: gpui::Edges::default(),
                        border_color: gpui::transparent_black(),
                        border_style: gpui::BorderStyle::default(),
                    });
                },
            )
            .size_full(),
        )
    }

    /// The view of the archived conversations, the column that replaces the
    /// chats.
    ///
    /// The reference explains at the top that the archived conversations stay
    /// archived when they receive a message.
    pub(crate) fn render_archived(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let scale = self.ui_scale;
        let muted = cx.theme().muted_foreground;
        let visible_chat_ids = self.store.chat_ids(ChatFilter::Archived);
        let visible_for_list = visible_chat_ids.clone();
        let list_id = "archived-chat-list";
        v_flex()
            .h_full()
            .w_full()
            .flex_none()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                v_flex()
                    .flex_none()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .child(
                        div()
                            .text_size(px(24. * scale))
                            .font_weight(FontWeight::BOLD)
                            .child(i18n::t("Archived")),
                    )
                    .child(div().text_sm().text_color(muted).child(i18n::t(
                        "When they receive new messages, these chats stay archived.",
                    ))),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        uniform_list(
                            list_id,
                            visible_for_list.len(),
                            cx.processor(move |this, range: Range<usize>, _, cx| {
                                this.render_chat_row(&visible_for_list, range, cx)
                            }),
                        )
                        .h_full()
                        .track_scroll(&self.chat_scroll),
                    )
                    .child(crate::scrollbar::overlay(
                        "archived-chat-scrollbar",
                        &self.chat_scroll,
                    )),
            )
    }

    /// One row of the list of conversations.
    ///
    /// The same row is drawn by the column of chats and by the view of the
    /// archived conversations.
    pub(crate) fn render_chat_row(
        &mut self,
        visible: &[String],
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::Stateful<gpui::Div>> {
        let ui_scale = self.ui_scale;
        let dark = cx.theme().is_dark();
        // La fila elegida y la que tiene el cursor por encima usan los
        // colores del tema: asi respetan la paleta de la referencia.
        let selected_background = cx.theme().secondary;
        let hover_background = cx.theme().muted;
        // La altura de las dos lineas de la fila: la del nombre y la del
        // preview. La columna de la derecha (la hora y los dibujitos) las
        // usa como altura de sus dos lineas, para que quede alineada con el
        // texto.
        let font_size = cx.theme().font_size;
        let title_line = font_size * LINE_HEIGHT;
        let preview_line = font_size * PREVIEW_FONT_RATIO * LINE_HEIGHT;
        range
            .map(|index| {
                let Some(chat) = visible
                    .get(index)
                    .and_then(|id| self.store.chat(id))
                    .cloned()
                else {
                    return div()
                        .id(("loading-chat", index))
                        .h(px(if self.density == Density::Compact {
                            64.
                        } else {
                            72.
                        }))
                        .px_4()
                        .flex()
                        .items_center()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(i18n::t("Loading more chats…"));
                };
                let selected = self.store.selected_chat_id.as_deref() == Some(chat.id.as_str());
                let selecting = self.selection.is_some();
                let checked = self
                    .selection
                    .as_ref()
                    .is_some_and(|selection| selection.ids.contains(&chat.id));
                let highlighted = checked || (selected && !selecting);
                // La foto lleva el circulo verde cuando la persona subio un
                // estado que todavia no se abrio, y ese circulo se clickea
                // para verlo: el clic no abre la conversacion.
                let has_status =
                    crate::statuses::group_of_chat(self.store.statuses(), &chat).is_some();
                let status_gesture = has_status && !selecting;
                let (unseen_status, segments) = if let Some(group) =
                    crate::statuses::group_of_chat(self.store.statuses(), &chat)
                {
                    let state = self.status_strip.state();
                    let has_unseen = crate::statuses::has_unseen(&state.borrow(), group);
                    let last_seen = state.borrow().seen.get(&group.sender_id).copied();
                    (
                        has_unseen,
                        crate::statuses::status_segments(group, last_seen),
                    )
                } else {
                    (false, Vec::new())
                };
                let avatar = if unseen_status {
                    crate::statuses::status_avatar(
                        &chat.title,
                        &chat.avatar_path,
                        49. * ui_scale,
                        chat.kind() == proto::ChatKind::Group,
                        segments,
                        cx,
                    )
                } else {
                    avatar_element_of(
                        &chat.title,
                        &chat.avatar_path,
                        px(49. * ui_scale),
                        chat.kind() == proto::ChatKind::Group,
                        cx,
                    )
                };
                let avatar = avatar.id(ElementId::named_usize("chat-avatar", index));
                // La foto abre el estado aunque ya se haya visto: el toque
                // corto lo muestra y el largo la amplia.
                let avatar = if status_gesture {
                    let chat_of_the_status = chat.clone();
                    crate::helpers::avatar_gesture(
                        avatar,
                        format!("chat-avatar:{}", chat.id),
                        chat.avatar_path.clone(),
                        chat.title.clone(),
                        move |this, _, cx| {
                            crate::statuses::open_status_of(this, &chat_of_the_status, cx);
                        },
                        cx,
                    )
                } else {
                    avatar
                };
                let typing_preview =
                    self.typing_label(&chat.id, chat.kind() == proto::ChatKind::Group);
                let row_typing = typing_preview.is_some();
                let preview = typing_preview.unwrap_or_else(|| chat_subtitle(&chat));
                // Whether the conversation is a favorite of the profile: the
                // star of the row.
                let is_favorite = self.store.is_favorite(&chat.id);
                // The time of the last message goes at the right of the title,
                // the same way the reference draws it.
                let chat_time = chat_time_label(chat.last_message_timestamp_ms, now_ms());
                div()
                    .id(ElementId::named_usize("chat-row", index))
                    .w_full()
                    .px_3()
                    .py_2()
                    .when(self.density == Density::Compact, |row| row.py_1())
                    .flex()
                    .gap_3()
                    .items_center()
                    .rounded_md()
                    .bg(if highlighted {
                        selected_background
                    } else {
                        gpui::transparent_black()
                    })
                    .hover(move |style| style.bg(hover_background))
                    .on_click(cx.listener({
                        let chat_id = chat.id.clone();
                        move |this, _, window, cx| {
                            if this.selection.is_some() {
                                this.toggle_chat_selection(chat_id.clone(), cx);
                            } else {
                                this.open_chat(chat_id.clone(), window, cx);
                            }
                            cx.notify();
                        }
                    }))
                    // El boton derecho abre el menu de la conversacion, el
                    // mismo que el origen abre con el `contextmenu`.
                    .on_aux_click(cx.listener({
                        let chat_id = chat.id.clone();
                        move |this, event: &ClickEvent, _, cx| {
                            if event.is_secondary() {
                                let position =
                                    event.mouse_position().unwrap_or(point(px(0.), px(0.)));
                                this.open_chat_context_menu(chat_id.clone(), position, cx);
                            }
                        }
                    }))
                    .when(selecting, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .size(px(22. * ui_scale))
                                .rounded_full()
                                .border_1()
                                .border_color(if checked {
                                    cx.theme().accent
                                } else {
                                    cx.theme().muted_foreground
                                })
                                .bg(if checked {
                                    cx.theme().accent
                                } else {
                                    gpui::transparent_black()
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(checked, |dot| {
                                    dot.child(
                                        Icon::new(IconName::Check)
                                            .with_size(px(13. * ui_scale))
                                            .text_color(gpui::white()),
                                    )
                                }),
                        )
                    })
                    .child(avatar)
                    .child(
                        // El texto de la conversacion: el nombre en la
                        // primera linea y el preview en la segunda.
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                h_flex().w_full().items_center().child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(one_line(&chat.title)),
                                ),
                            )
                            .child(
                                h_flex().w_full().items_center().child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .text_color(if row_typing {
                                            if dark {
                                                gpui::Hsla::from(rgb(0x25d366))
                                            } else {
                                                gpui::Hsla::from(rgb(DARK_GREEN))
                                            }
                                        } else {
                                            cx.theme().muted_foreground
                                        })
                                        .child(one_line(&preview)),
                                ),
                            ),
                    )
                    .child(
                        // La columna de la derecha: la hora arriba, alineada
                        // con el nombre, y los dibujitos de la conversacion
                        // abajo, como los dibuja la referencia.
                        v_flex()
                            .flex_none()
                            .items_end()
                            .gap_1()
                            .child(
                                h_flex()
                                    .flex_none()
                                    .h(title_line)
                                    .items_center()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(chat_time),
                            )
                            .child(
                                h_flex()
                                    .flex_none()
                                    .h(preview_line)
                                    .items_center()
                                    .gap_1()
                                    // port: the flags of the row of the origin
                                    // (`tauri/src/components/Sidebar.tsx`, the
                                    // `chat-flags` block): the silence, the
                                    // favorite and the pin of the conversation.
                                    .when(chat.muted, |line| {
                                        line.child(
                                            Icon::new(WhatfastIcon::Bell)
                                                .with_size(px(14. * ui_scale))
                                                .text_color(cx.theme().muted_foreground),
                                        )
                                    })
                                    .when(is_favorite, |line| {
                                        line.child(
                                            Icon::new(IconName::StarFill)
                                                .with_size(px(13. * ui_scale))
                                                .text_color(cx.theme().muted_foreground),
                                        )
                                    })
                                    .when(chat.pinned, |line| {
                                        line.child(
                                            Icon::new(WhatfastIcon::Pin)
                                                .with_size(px(14. * ui_scale))
                                                .text_color(cx.theme().muted_foreground),
                                        )
                                    })
                                    .when(chat.unread_count > 0, |line| {
                                        line.child(crate::motion::pop(
                                            format!("unread-pop-{}-{}", chat.id, chat.unread_count),
                                            div()
                                                .flex_shrink_0()
                                                .min_w(px(18.))
                                                .h(px(18.))
                                                .px_1p5()
                                                .rounded_full()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .bg(rgb(0x25d366))
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(0x0b141a))
                                                .child(chat.unread_count.to_string()),
                                            -15.0,
                                            crate::motion::QUICK_MS,
                                        ))
                                    }),
                            ),
                    )
            })
            .collect::<Vec<_>>()
    }

    /// The menu of the options of a conversation.
    ///
    /// The reference of WhatsApp Desktop has many more rows (the calls, the
    /// temporary messages, the export, the report): the menu only draws the
    /// ones the app can do, in the same order.
    pub(crate) fn render_chat_menu(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let Some(menu) = self.chat_menu.as_ref() else {
            return div().id("chat-menu-empty");
        };
        let Some(chat) = self.store.chat(&menu.chat_id).cloned() else {
            return div().id("chat-menu-empty");
        };
        let ui_scale = self.ui_scale;
        let is_favorite = self.store.is_favorite(&chat.id);
        let is_group = chat.kind() == proto::ChatKind::Group;
        // Solo las acciones que la app puede hacer: antes se dibujaban doce
        // filas apagadas que nunca respondian y hacian el menu gigante.
        let mut entries: Vec<ChatMenuEntry> = vec![
            ChatMenuEntry::Item(Box::new((
                Some(ChatMenuAction::Info),
                if is_group {
                    i18n::t("Group info")
                } else {
                    i18n::t("Contact info")
                }
                .into(),
                Icon::new(IconName::Info),
            ))),
            ChatMenuEntry::Item(Box::new((
                Some(ChatMenuAction::Search),
                i18n::t("Search").into(),
                Icon::new(IconName::Search),
            ))),
            ChatMenuEntry::Item(Box::new((
                Some(ChatMenuAction::Mute),
                if chat.muted {
                    i18n::t("Unmute notifications")
                } else {
                    i18n::t("Mute notifications")
                }
                .into(),
                Icon::new(WhatfastIcon::Bell),
            ))),
            ChatMenuEntry::Item(Box::new((
                Some(ChatMenuAction::Sound),
                i18n::t("Sound of this chat").into(),
                Icon::new(WhatfastIcon::Volume),
            ))),
            ChatMenuEntry::Item(Box::new((
                Some(ChatMenuAction::Favorite),
                if is_favorite {
                    i18n::t("Remove from favorites")
                } else {
                    i18n::t("Add to favorites")
                }
                .into(),
                Icon::new(IconName::Heart),
            ))),
        ];
        // Bloquear solo tiene sentido en un contacto, nunca en un grupo.
        if !is_group {
            entries.push(ChatMenuEntry::Item(Box::new((
                Some(ChatMenuAction::Block),
                if chat.blocked {
                    i18n::t("Unblock contact")
                } else {
                    i18n::t("Block contact")
                }
                .into(),
                Icon::new(WhatfastIcon::Shield),
            ))));
        }
        entries.push(ChatMenuEntry::Item(Box::new((
            Some(ChatMenuAction::Clear),
            i18n::t("Clear chat").into(),
            Icon::new(WhatfastIcon::Close),
        ))));
        entries.push(ChatMenuEntry::Item(Box::new((
            Some(ChatMenuAction::Delete),
            i18n::t("Delete chat").into(),
            Icon::new(WhatfastIcon::Trash),
        ))));

        let hover = cx.theme().muted;
        let foreground = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        let panel = cx.theme().popover;
        let border = cx.theme().muted_foreground.opacity(0.22);
        let width = px(240. * ui_scale);
        let height = px(38. * ui_scale * entries.len() as f32) + px(12. * ui_scale);
        let viewport = window.viewport_size();
        let left = menu
            .position
            .x
            .min(viewport.width - width - px(8.))
            .max(px(8.));
        let top = menu
            .position
            .y
            .min(viewport.height - height - px(8.))
            .max(px(8.));
        let chat_id = chat.id.clone();

        let mut panel = v_flex()
            .w(width)
            .rounded_md()
            .border_1()
            .border_color(border)
            .bg(panel)
            .py(px(4.));
        for (index, entry) in entries.into_iter().enumerate() {
            let ChatMenuEntry::Item(item) = entry;
            let (action, label, icon) = *item;
            let is_destructive = matches!(
                action,
                Some(ChatMenuAction::Block | ChatMenuAction::Delete)
            );
            let color = if action.is_none() {
                muted
            } else if is_destructive {
                danger
            } else {
                foreground
            };
            // Las filas que la app todavia no puede hacer se dibujan apagadas
            // y sin accion: no alcanza con que no tengan el clic, porque el
            // menu se arma con las dos clases de fila.
            let mut row = div()
                .id(("chat-menu-item", index))
                .w_full()
                .px_3()
                .py(px(8.))
                .flex()
                .gap_3()
                .items_center()
                .text_sm()
                .text_color(color)
                .child(icon.with_size(px(16. * ui_scale)).text_color(color))
                .child(div().flex_1().truncate().text_color(color).child(label));
            if let Some(action) = action {
                row = row
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener({
                        let chat_id = chat_id.clone();
                        move |this, _, window, cx| {
                            this.run_chat_menu_action(action, chat_id.clone(), window, cx);
                        }
                    }));
            }
            panel = panel.child(row);
        }
        // El fondo que cierra el menu con cualquier clic fuera de el.
        div()
            .id("chat-menu-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_chat_menu(cx);
                cx.stop_propagation();
            }))
            .on_aux_click(cx.listener(|this, _, _, cx| {
                this.close_chat_menu(cx);
                cx.stop_propagation();
            }))
            .child(crate::motion::enter(
                "chat-menu-panel-in",
                panel.absolute().left(left).top(top),
                9.0,
                crate::motion::QUICK_MS,
            ))
    }

    /// The picker of the sound of one conversation.
    ///
    /// It opens from the menu of the options of the chat. The first row
    /// clears the choice and follows the sound of the profile; the built-ins
    /// and silence come next, and the last row opens a file of the user. The
    /// choice plays once when it is picked, so the user hears it before the
    /// next message.
    pub(crate) fn render_chat_sound_menu(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let Some(menu) = self.chat_sound_menu.as_ref() else {
            return div().id("chat-sound-menu-empty");
        };
        let Some(chat) = self.store.chat(&menu.chat_id).cloned() else {
            return div().id("chat-sound-menu-empty");
        };
        let ui_scale = self.ui_scale;
        let chosen_value = self.settings.chat_sound(&chat.id).map(str::to_string);
        let chosen = chosen_value.as_deref().and_then(SoundChoice::parse);
        let chat_id = chat.id.clone();

        let foreground = cx.theme().foreground;
        let accent = cx.theme().accent;
        let muted = cx.theme().muted_foreground;
        let hover = cx.theme().muted;
        let panel_color = cx.theme().popover;
        let border = cx.theme().muted_foreground.opacity(0.22);
        let width = px(240. * ui_scale);
        let viewport = window.viewport_size();
        let left = menu
            .position
            .x
            .min(viewport.width - width - px(8.))
            .max(px(8.));
        let top = menu.position.y.min(viewport.height - px(80.)).max(px(8.));

        // The row of one choice: the label, the value it stores and whether
        // it is the one the chat has now.
        let mut choices: Vec<(String, String, Option<String>, bool)> = Vec::new();
        choices.push((
            i18n::t("Follow the profile").to_string(),
            "default".to_string(),
            None,
            chosen_value.is_none(),
        ));
        for builtin in BuiltinSound::ALL {
            let value = SoundChoice::Builtin(builtin).encode();
            choices.push((
                i18n::t(builtin_label(builtin)).to_string(),
                format!("builtin-{}", builtin.id()),
                Some(value),
                chosen == Some(SoundChoice::Builtin(builtin)),
            ));
        }
        choices.push((
            i18n::t("No sound").to_string(),
            "none".to_string(),
            Some("none".to_string()),
            chosen == Some(SoundChoice::None),
        ));

        let mut rows = v_flex()
            .id("chat-sound-rows")
            .max_h(viewport.height - px(24.))
            .overflow_y_scroll();
        for (label, key, value, active) in choices {
            let color = if active { accent } else { foreground };
            let row = h_flex()
                .id(SharedString::from(format!("chat-sound-{key}")))
                .w_full()
                .px_3()
                .py(px(8.))
                .gap_3()
                .items_center()
                .text_sm()
                .text_color(color)
                .when(active, |row| row.font_weight(FontWeight::SEMIBOLD))
                .child(
                    div()
                        .w(px(16. * ui_scale))
                        .flex_none()
                        .when(active, |slot| {
                            slot.child(
                                Icon::new(IconName::Check)
                                    .with_size(px(14. * ui_scale))
                                    .text_color(color),
                            )
                        }),
                )
                .child(div().flex_1().truncate().child(label))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .when(active, |hint| hint.text_color(accent))
                        .child(if active {
                            i18n::t("Current").to_string()
                        } else {
                            String::new()
                        }),
                );
            let chat_id = chat_id.clone();
            rows = rows.child(
                row.cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_chat_sound(chat_id.clone(), value.clone(), cx);
                    })),
            );
        }

        // The file of the user: the name it has, or the invitation to pick.
        let file_label = chosen
            .as_ref()
            .and_then(SoundChoice::file_name)
            .unwrap_or_else(|| i18n::t("Choose a file…").to_string());
        let file_active = matches!(chosen, Some(SoundChoice::File(_)));
        let color = if file_active { accent } else { foreground };
        let chat_id_for_file = chat.id.clone();
        rows = rows.child(
            h_flex()
                .id("chat-sound-file")
                .w_full()
                .px_3()
                .py(px(8.))
                .gap_3()
                .items_center()
                .text_sm()
                .text_color(color)
                .child(div().w(px(16. * ui_scale)).flex_none())
                .child(div().flex_1().truncate().child(file_label))
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.choose_chat_sound_file(chat_id_for_file.clone(), window, cx);
                })),
        );

        let panel = v_flex()
            .w(width)
            .max_h(viewport.height - px(24.))
            .rounded_md()
            .border_1()
            .border_color(border)
            .bg(panel_color)
            .py(px(4.))
            .child(rows);
        // El fondo que cierra el menu con cualquier clic fuera de el.
        div()
            .id("chat-sound-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_chat_sound_menu(cx);
                cx.stop_propagation();
            }))
            .on_aux_click(cx.listener(|this, _, _, cx| {
                this.close_chat_sound_menu(cx);
                cx.stop_propagation();
            }))
            .child(crate::motion::enter(
                "chat-menu-panel-in",
                panel.absolute().left(left).top(top),
                9.0,
                crate::motion::QUICK_MS,
            ))
    }

    /// The menu that the right click opens on a row of the list of
    /// conversations.
    ///
    /// port: the `chat-context-menu` of the origin
    /// (`tauri/src/components/Sidebar.tsx`): the items are the ones of the
    /// origin, in the same order, and the menu opens where the pointer is.
    pub(crate) fn render_chat_context_menu(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let Some(menu) = self.chat_context_menu.as_ref() else {
            return div().id("chat-context-menu-empty");
        };
        let Some(chat) = self.store.chat(&menu.chat_id).cloned() else {
            return div().id("chat-context-menu-empty");
        };
        let ui_scale = self.ui_scale;
        let is_group = chat.kind() == proto::ChatKind::Group;
        let is_favorite = self.store.is_favorite(&chat.id);
        // Los items del menu, en el orden del origen.
        let items: Vec<(ChatContextAction, SharedString, Icon)> = vec![
            (
                ChatContextAction::Pin,
                if chat.pinned {
                    i18n::t("Unpin chat")
                } else {
                    i18n::t("Pin chat")
                }
                .into(),
                Icon::new(WhatfastIcon::Pin),
            ),
            (
                ChatContextAction::Mute,
                if chat.muted {
                    i18n::t("Unmute notifications")
                } else {
                    i18n::t("Mute notifications")
                }
                .into(),
                Icon::new(WhatfastIcon::Bell),
            ),
            (
                ChatContextAction::Archive,
                if chat.archived {
                    i18n::t("Unarchive chat")
                } else {
                    i18n::t("Archive chat")
                }
                .into(),
                Icon::new(WhatfastIcon::Archive),
            ),
            (
                ChatContextAction::Favorite,
                if is_favorite {
                    i18n::t("Remove from favorites")
                } else {
                    i18n::t("Add to favorites")
                }
                .into(),
                Icon::new(if is_favorite {
                    IconName::StarFill
                } else {
                    IconName::Star
                }),
            ),
            (
                if chat.unread_count > 0 {
                    ChatContextAction::MarkRead
                } else {
                    ChatContextAction::MarkUnread
                },
                if chat.unread_count > 0 {
                    i18n::t("Mark as read")
                } else {
                    i18n::t("Mark as unread")
                }
                .into(),
                Icon::new(WhatfastIcon::CheckDouble),
            ),
        ];
        // El origen pone un separador antes de bloquear, y solo deja
        // bloquear a los contactos que no son grupos.
        let mut entries: Vec<ChatContextEntry> = items
            .into_iter()
            .map(|item| ChatContextEntry::Item(Box::new(item)))
            .collect();
        if !is_group {
            entries.push(ChatContextEntry::Separator);
            entries.push(ChatContextEntry::Item(Box::new((
                ChatContextAction::Block,
                if chat.blocked {
                    i18n::t("Unblock contact")
                } else {
                    i18n::t("Block contact")
                }
                .into(),
                Icon::new(WhatfastIcon::Shield),
            ))));
        }
        entries.push(ChatContextEntry::Separator);
        entries.push(ChatContextEntry::Item(Box::new((
            ChatContextAction::Clear,
            i18n::t("Clear chat").into(),
            Icon::new(WhatfastIcon::Close),
        ))));
        entries.push(ChatContextEntry::Item(Box::new((
            ChatContextAction::Delete,
            i18n::t("Delete chat").into(),
            Icon::new(WhatfastIcon::Trash),
        ))));

        let hover = cx.theme().muted;
        let foreground = cx.theme().foreground;
        let danger = cx.theme().danger;
        let panel = cx.theme().popover;
        // El borde del menu y el separador son una linea clara sobre el
        // panel: con el color del borde del tema no se ven.
        let border = cx.theme().muted_foreground.opacity(0.22);
        let width = px(240. * ui_scale);
        // El menu no sale de la ventana.
        let viewport = window.viewport_size();
        let height = px(34. * ui_scale * entries.len() as f32) + px(24. * ui_scale);
        let left = menu
            .position
            .x
            .min(viewport.width - width - px(8.))
            .max(px(8.));
        let top = menu
            .position
            .y
            .min(viewport.height - height - px(8.))
            .max(px(8.));
        let chat_id = chat.id.clone();

        let mut panel = v_flex()
            .w(width)
            .rounded_md()
            .border_1()
            .border_color(border)
            .bg(panel)
            .py(px(4.));
        for (index, entry) in entries.into_iter().enumerate() {
            let (action, label, icon) = match entry {
                ChatContextEntry::Separator => {
                    panel = panel.child(div().h(px(1.)).my(px(4.)).mx_2().bg(border));
                    continue;
                }
                ChatContextEntry::Item(item) => *item,
            };
            let is_destructive = matches!(
                action,
                ChatContextAction::Block | ChatContextAction::Delete
            );
            let color = if is_destructive { danger } else { foreground };
            panel = panel.child(
                div()
                    .id(("chat-context-item", index))
                    .w_full()
                    .px_3()
                    .py(px(6.))
                    .flex()
                    .gap_3()
                    .items_center()
                    .text_sm()
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener({
                        let chat_id = chat_id.clone();
                        move |this, _, _, cx| {
                            this.run_chat_context_action(action, chat_id.clone(), cx);
                        }
                    }))
                    .child(icon.with_size(px(16. * ui_scale)).text_color(color))
                    .child(div().flex_1().truncate().text_color(color).child(label)),
            );
        }
        // El fondo que cierra el menu con cualquier clic fuera de el.
        div()
            .id("chat-context-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_chat_context_menu(cx);
                cx.stop_propagation();
            }))
            .on_aux_click(cx.listener(|this, _, _, cx| {
                this.close_chat_context_menu(cx);
                cx.stop_propagation();
            }))
            .child(crate::motion::enter(
                "chat-menu-panel-in",
                panel.absolute().left(left).top(top),
                9.0,
                crate::motion::QUICK_MS,
            ))
    }

    /// El menu de tres puntos de la columna de los chats, con las acciones
    /// que muestra WhatsApp: nuevo grupo, destacados, seleccionar, marcar
    /// todo leido, bloqueo y cerrar sesion.
    pub(crate) fn render_chat_list_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let scale = self.ui_scale;
        let foreground = cx.theme().foreground;
        let panel = cx.theme().popover;
        let border = cx.theme().muted_foreground.opacity(0.22);
        let hover = cx.theme().muted;
        let danger = cx.theme().danger;
        let width = px(248. * scale);
        let height = px(6. * 38. * scale + 16. * scale);
        // Las acciones que todavia no tienen backend o pantalla: se ven
        // apagadas y el clic dice por que.
        let pending = i18n::t("Not available yet");
        let row = |id: (&'static str, usize),
                   icon: Icon,
                   label: &'static str,
                   color: gpui::Hsla,
                   enabled: bool| {
            div()
                .id(id)
                .w_full()
                .h(px(38. * scale))
                .px(px(14. * scale))
                .gap(px(12. * scale))
                .flex()
                .items_center()
                .text_sm()
                .cursor_pointer()
                .when(!enabled, |row| row.opacity(0.45))
                .hover(move |style| style.bg(hover))
                .child(icon.with_size(px(17. * scale)).text_color(color))
                .child(div().flex_1().truncate().text_color(color).child(label))
        };
        let panel = v_flex()
            .id("chat-list-menu-panel")
            .absolute()
            .top(px(54. * scale))
            .right(px(10. * scale))
            .w(width)
            .max_h(height)
            .py(px(8. * scale))
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(panel)
            .shadow_lg()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                row(
                    ("chat-list-new-group", 0),
                    Icon::new(IconName::User),
                    i18n::t("New group"),
                    foreground,
                    true,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_create_group(window, cx);
                })),
            )
            .child(
                row(
                    ("chat-list-starred", 0),
                    Icon::new(IconName::StarFill),
                    i18n::t("Starred messages"),
                    foreground,
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.store.toast_info = Some(pending.into());
                    this.clear_toast_info_later(cx);
                    this.chat_list_menu = false;
                    cx.notify();
                })),
            )
            .child(
                row(
                    ("chat-list-select", 0),
                    Icon::new(IconName::CircleCheck),
                    i18n::t("Select chats"),
                    foreground,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.start_chat_selection(cx);
                })),
            )
            .child(
                row(
                    ("chat-list-read", 0),
                    Icon::new(IconName::Check),
                    i18n::t("Mark all as read"),
                    foreground,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.mark_all_chats_read(cx);
                })),
            )
            .child(
                row(
                    ("chat-list-lock", 0),
                    Icon::new(WhatfastIcon::Shield),
                    i18n::t("App lock"),
                    foreground,
                    true,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_pin_dialog(window, cx);
                })),
            )
            .child(div().h(px(1.)).my(px(6.)).mx(px(12.)).bg(border))
            .child(
                row(
                    ("chat-list-logout", 0),
                    Icon::new(IconName::CircleX),
                    i18n::t("Log out"),
                    danger,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.ask_logout(cx);
                })),
            );
        div()
            .id("chat-list-menu-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_click(cx.listener(|this, _, _, cx| {
                this.chat_list_menu = false;
                cx.stop_propagation();
                cx.notify();
            }))
            .on_aux_click(cx.listener(|this, _, _, cx| {
                this.chat_list_menu = false;
                cx.stop_propagation();
                cx.notify();
            }))
            .child(crate::motion::enter(
                "chat-list-menu-in",
                panel,
                9.0,
                crate::motion::QUICK_MS,
            ))
    }

    pub(crate) fn render_sidebar(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let ui_scale = self.ui_scale;
        let total = self.store.total_chats;
        let chat_filter = self.store.chat_filter();
        let mut visible_chat_ids = self.store.chat_ids(chat_filter);
        if let Some(ref folder_name) = self.active_chat_folder
            && let Some(folder) = self
                .settings
                .chat_folders
                .iter()
                .find(|f| &f.name == folder_name)
        {
            let filtered: Vec<String> = visible_chat_ids
                .iter()
                .filter(|id| folder.chat_ids.contains(id))
                .cloned()
                .collect();
            visible_chat_ids = std::rc::Rc::new(filtered);
        }
        let search_active = self.search_query.trim().chars().count() >= 2;
        let visible_count = visible_chat_ids.len();
        let has_more = !self.store.next_chat_cursor.is_empty();
        let virtual_count = visible_count + usize::from(has_more);
        let list_id = "inbox-chat-list";
        let local_status = if self.store.sync_active {
            format!(
                "{} chats · scanned {} chats · {} messages",
                total, self.store.sync_chats, self.store.sync_messages
            )
        } else {
            format!("{} chats", total)
        };
        let visible_for_list = visible_chat_ids.clone();
        let profile_badge = crate::helpers::active_profile_badge();
        v_flex()
            .h_full()
            .w_full()
            .relative()
            .flex_none()
            .border_r_1()
            .border_color(if self.active_focus_zone == FocusZone::ChatList {
                cx.theme().ring
            } else {
                cx.theme().border
            })
            .when(self.active_focus_zone == FocusZone::ChatList, |el| {
                el.border_t_2().border_color(cx.theme().ring)
            })
            .child(
                v_flex()
                    // The header grows with its content: the strip of the
                    // states is a part of it.
                    .px_3()
                    .py_2()
                    .gap_1()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(24. * ui_scale))
                                            .font_weight(FontWeight::BOLD)
                                            .child(i18n::t("Chats")),
                                    )
                                    .when_some(profile_badge, |row, profile| {
                                        row.child(
                                            div()
                                                .px_2()
                                                .py_0p5()
                                                .rounded_full()
                                                .bg(cx.theme().accent.opacity(0.16))
                                                .text_xs()
                                                .text_color(cx.theme().accent)
                                                .child(profile),
                                        )
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    // El boton que esconde la columna: la
                                    // conversacion ocupa entonces toda la
                                    // ventana.
                                    .child(
                                        Button::new("hide-sidebar")
                                            .small()
                                            .rounded(px(9999.))
                                            .icon(WhatfastIcon::Sidebar)
                                            .tooltip(i18n::t("Hide chat list"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.sidebar_hidden = true;
                                                // El riel se entera por el
                                                // mismo camino que los botones:
                                                // ninguno queda encendido con
                                                // la columna cerrada.
                                                this.sync_shell(cx);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("settings")
                                            .small()
                                            .rounded(px(9999.))
                                            .icon(IconName::Settings)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.sidebar_view =
                                                    if this.sidebar_view == SidebarView::Settings {
                                                        SidebarView::Chats
                                                    } else {
                                                        SidebarView::Settings
                                                    };
                                                if this.sidebar_view == SidebarView::Settings {
                                                    if this.settings_open.is_none() {
                                                        this.settings_open = Some("Accounts");
                                                    }
                                                    this.profiles = crate::profiles::list();
                                                    this.profile_error = None;
                                                }
                                                this.reaction_details = None;
                                                this.image_viewer = None;
                                                cx.notify();
                                            })),
                                    )
                                    // El menu de tres puntos de la columna:
                                    // nuevo grupo, destacados, seleccion,
                                    // marcar todo leido, bloqueo y salir.
                                    .child(
                                        Button::new("chat-list-menu")
                                            .small()
                                            .rounded(px(9999.))
                                            .icon(IconName::EllipsisVertical)
                                            .tooltip(i18n::t("Menu"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.chat_list_menu = !this.chat_list_menu;
                                                cx.notify();
                                            })),
                                    )
                                    // El boton verde abre un chat nuevo: le
                                    // da el foco al buscador, como en la
                                    // referencia.
                                    .child({
                                        let accent_hover = cx.theme().primary_hover;
                                        div()
                                            .id("new-chat")
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(32. * ui_scale))
                                            .rounded_full()
                                            .bg(cx.theme().accent)
                                            .text_color(cx.theme().accent_foreground)
                                            .cursor_pointer()
                                            .hover(move |style| style.bg(accent_hover))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.focus_search(window, cx);
                                            }))
                                            .child(
                                                Icon::new(IconName::Plus)
                                                    .with_size(px(18. * ui_scale)),
                                            )
                                    }),
                            ),
                    )
                    // La barra de la seleccion multiple, cuando esta
                    // encendida: cuantos hay y que se les puede hacer.
                    .when(self.selection.is_some(), |column| {
                        column.child(self.render_chat_selection_bar(cx))
                    })
                    .child(
                        // El buscador de la referencia lleva la lupa dentro y
                        // es una pastilla con el fondo un poco mas claro que
                        // el de la columna.
                        div().pt_1().child(
                            Input::new(&self.search_input)
                                .w_full()
                                .h(px(38. * ui_scale))
                                .rounded_full()
                                .bg(cx.theme().input)
                                .cleanable(true)
                                .prefix(
                                    Icon::new(IconName::Search)
                                        .with_size(px(17. * ui_scale))
                                        .text_color(cx.theme().muted_foreground),
                                ),
                        ),
                    )
                    // The row of filters sits under the search, the same way
                    // the web client draws it.
                    .child(self.render_chat_filters(cx)),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .when(!search_active, |list| {
                        list.child(
                            uniform_list(
                                list_id,
                                virtual_count,
                                cx.processor(move |this, range: Range<usize>, _, cx| {
                                    let loaded = visible_for_list.len();
                                    if range.end >= loaded
                                        && !this.store.next_chat_cursor.is_empty()
                                    {
                                        this.load_chats(this.store.next_chat_cursor.clone());
                                    }
                                    if this.store.connection == proto::ConnectionState::Connected
                                        && this.rpc.pending_media_count() < 4
                                        && let Some(chat_id) = range.clone().find_map(|index| {
                                            visible_for_list.get(index).and_then(|chat_id| {
                                                this.store.chat(chat_id).and_then(|chat| {
                                                    // port: the origin asks for the
                                                    // avatar of every chat it
                                                    // draws (`tauri/src/components/
                                                    // Sidebar.tsx`).
                                                    (chat.avatar_path.is_empty()
                                                        && !this
                                                            .avatar_attempted
                                                            .contains(&chat.id))
                                                    .then(|| chat.id.clone())
                                                })
                                            })
                                        })
                                    {
                                        this.load_avatar(chat_id);
                                    }
                                    this.render_chat_row(&visible_for_list, range, cx)
                                }),
                            )
                            .h_full()
                            .track_scroll(&self.chat_scroll)
                            .on_scroll_wheel(cx.listener(
                                |this, event, window, cx| {
                                    this.handle_smooth_scroll_input(
                                        ScrollSurface::ChatList,
                                        event,
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        )
                    })
                    .when(!search_active && visible_count == 0 && !has_more, |list| {
                        list.child(
                            v_flex()
                                .absolute()
                                .inset_0()
                                .items_center()
                                .justify_center()
                                .gap_2()
                                .px_4()
                                .child(
                                    Icon::new(IconName::Inbox)
                                        .with_size(px(28. * ui_scale))
                                        .text_color(cx.theme().muted_foreground.opacity(0.6)),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .text_center()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(empty_label(chat_filter)),
                                ),
                        )
                    })
                    .when(search_active, |list| {
                        list.child(self.render_search_results(cx))
                    })
                    // La barra queda a la vista aunque no haya rueda de
                    // raton: se arrastra o se hace clic en el carril. Con el
                    // buscador abierto manda la barra de los resultados.
                    .when(!search_active, |list| {
                        list.child(crate::scrollbar::overlay(
                            "chat-list-scrollbar",
                            &self.chat_scroll,
                        ))
                    }),
            )
            // El pie de la columna lleva el estado de la sincronizacion, como
            // la franja del cliente web y como la referencia (que no la
            // muestra arriba del todo). Mientras el buscador esta abierto no
            // se pinta: la referencia solo muestra los resultados.
            .when(!search_active, |column| {
                column.child(
                    v_flex()
                        .flex_none()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .child(
                            div()
                                .px_3()
                                .pt_2()
                                .truncate()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(local_status),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(3.))
                                .rounded_full()
                                .overflow_hidden()
                                .bg(cx.theme().secondary)
                                .when(self.store.sync_active, |track| {
                                    track.flex().justify_center().child(
                                        div()
                                            .h_full()
                                            .w(px(72.))
                                            .rounded_full()
                                            .bg(cx.theme().accent),
                                    )
                                })
                                .when(self.store.sync_complete, |track| {
                                    track.child(
                                        div()
                                            .h_full()
                                            .w_full()
                                            .rounded_full()
                                            .bg(cx.theme().accent),
                                    )
                                }),
                        ),
                )
            })
            // El menu flota sobre la columna, anclado arriba a la derecha.
            .when(self.chat_list_menu, |column| {
                column.child(self.render_chat_list_menu(cx))
            })
    }

    /// La barra de la seleccion multiple, debajo del titulo de la columna:
    /// cuantos chats hay marcados y las acciones en lote.
    pub(crate) fn render_chat_selection_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self
            .selection
            .as_ref()
            .map_or(0, |selection| selection.ids.len());
        let enabled = count > 0;
        crate::motion::enter(
            format!("chat-selection-bar-in-{count}"),
            h_flex()
                .items_center()
                .gap_1()
                .py_1()
                .child(
                    Button::new("cancel-chat-selection")
                        .small()
                        .icon(WhatfastIcon::Close)
                        .tooltip(i18n::t("Cancel"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cancel_chat_selection(cx);
                        })),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(i18n::t_args(
                            "{count} selected",
                            &[("count", &count.to_string())],
                        )),
                )
                .child(
                    Button::new("selection-mark-read")
                        .small()
                        .icon(IconName::Check)
                        .tooltip(i18n::t("Mark as read"))
                        .disabled(!enabled)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.selection_mark_read(cx);
                        })),
                )
                .child(
                    Button::new("selection-mute")
                        .small()
                        .icon(WhatfastIcon::Bell)
                        .tooltip(i18n::t("Mute"))
                        .disabled(!enabled)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.selection_mute(cx);
                        })),
                )
                .child(
                    Button::new("selection-archive")
                        .small()
                        .icon(WhatfastIcon::Archive)
                        .tooltip(i18n::t("Archive"))
                        .disabled(!enabled)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.selection_archive(cx);
                        })),
                )
                .child(
                    Button::new("selection-pin")
                        .small()
                        .icon(WhatfastIcon::Pin)
                        .tooltip(i18n::t("Pin"))
                        .disabled(!enabled)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.selection_pin(cx);
                        })),
                ),
            -18.0,
            crate::motion::QUICK_MS,
        )
    }

    /// La barra de la seleccion multiple de los mensajes: el contador, la
    /// salida y el borrado de todo lo marcado.
    pub(crate) fn render_message_selection_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.message_selection.as_ref().map_or(0, |selection| {
            self.store
                .messages
                .iter()
                .filter(|message| selection.ids.contains(&message.id))
                .count()
        });
        let enabled = count > 0;
        let has_text = self.selection_has_copyable();
        let forwardable = self.selection_has_forwardable();
        crate::motion::enter(
            format!("message-selection-bar-in-{count}"),
            h_flex()
                .flex_none()
                .h(px(52. * self.ui_scale))
                .px_4()
                .gap_2()
                .items_center()
                .border_b_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().secondary)
                .child(
                    Button::new("cancel-message-selection")
                        .small()
                        .icon(WhatfastIcon::Close)
                        .tooltip(i18n::t("Cancel"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cancel_message_selection(cx);
                        })),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(i18n::t_args(
                            "{count} selected",
                            &[("count", &count.to_string())],
                        )),
                )
                .child(
                    Button::new("copy-selected-messages")
                        .small()
                        .icon(WhatfastIcon::Copy)
                        .tooltip(i18n::t("Copy"))
                        .disabled(!has_text)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.copy_selected_messages(cx);
                        })),
                )
                .child(
                    Button::new("forward-selected-messages")
                        .small()
                        .icon(WhatfastIcon::Forward)
                        .tooltip(i18n::t("Forward"))
                        .disabled(!forwardable)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.forward_selected_messages(window, cx);
                        })),
                )
                .child(
                    Button::new("delete-selected-messages")
                        .small()
                        .danger()
                        .icon(WhatfastIcon::Trash)
                        .tooltip(i18n::t("Delete"))
                        .disabled(!enabled)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let message_ids = this.selected_message_ids();
                            if message_ids.is_empty() {
                                return;
                            }
                            this.confirm_delete_message = Some(ConfirmDeleteMessage {
                                message_ids,
                                delete_for_everyone: false,
                            });
                            cx.notify();
                        })),
                ),
            -18.0,
            crate::motion::QUICK_MS,
        )
    }

    pub(crate) fn render_chat_switcher(&self, cx: &mut Context<Self>) -> gpui::Div {
        let Some(switcher) = self.chat_switcher.as_ref() else {
            return div();
        };
        let highlighted = switcher.highlighted;
        let chats = switcher
            .chat_ids
            .iter()
            .filter_map(|chat_id| self.store.chat(chat_id).cloned())
            .collect::<Vec<_>>();
        let selected_background = if cx.theme().is_dark() {
            rgb(0x173f35)
        } else {
            rgb(0xd9fdd3)
        };
        let hover_background = if cx.theme().is_dark() {
            rgb(0x202c33)
        } else {
            rgb(0xf0f2f5)
        };
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .bg(rgba(0x00000088))
            .child(crate::motion::enter(
                "chat-switcher-panel-in",
                v_flex()
                    .w(px(500. * self.ui_scale))
                    .max_w_full()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .h(px(56. * self.ui_scale))
                            .px_4()
                            .items_center()
                            .justify_between()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(i18n::t("Recent chats")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{} of {}", highlighted + 1, chats.len())),
                            ),
                    )
                    .children(chats.into_iter().enumerate().map(|(index, chat)| {
                        let chat_id = chat.id.clone();
                        let preview = if chat.last_message_preview.trim().is_empty() {
                            if chat.phone_number.trim().is_empty() {
                                i18n::t("No messages yet").to_string()
                            } else {
                                whatfast_core::phone::format(&chat.phone_number)
                            }
                        } else {
                            chat_preview(&chat.last_message_preview)
                        };
                        let avatar = avatar_element(
                            &chat.title,
                            &chat.avatar_path,
                            px(40. * self.ui_scale),
                            cx,
                        );
                        h_flex()
                            .id(("recent-chat", index))
                            .h(px(64. * self.ui_scale))
                            .px_4()
                            .gap_3()
                            .items_center()
                            .overflow_hidden()
                            .cursor_pointer()
                            .when(index == highlighted, |row| row.bg(selected_background))
                            .hover(move |style| style.bg(hover_background))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.commit_chat_switcher_to(chat_id.clone(), window, cx);
                                cx.notify();
                            }))
                            .child(avatar)
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .truncate()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(one_line(&chat.title)),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .truncate()
                                            .text_sm()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(one_line(&preview)),
                                    ),
                            )
                            .when(chat.archived, |row| {
                                row.child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(i18n::t("Archived")),
                                )
                            })
                    }))
                    .child(
                        div()
                            .px_4()
                            .py_3()
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(i18n::t("Release Ctrl to switch · Esc to cancel")),
                    ),
                -18.0,
                crate::motion::DIALOG_MS,
            ))
    }
}
