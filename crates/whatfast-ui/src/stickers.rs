//! The tray of the library of stickers.
//!
//! port: taken from the origin's `tauri/src/components/StickerTray.tsx`. The
//! lengths come from the stylesheet of the origin
//! (`tauri/src/styles.css`, the classes `sticker-tray`, `sticker-tab-strip`,
//! `sticker-pack-tab`, `sticker-grid` and `sticker-cell`).
//!
//! The look is the one of the reference of the desktop client of WhatsApp
//! (`docs/referencia/07-paneles-del-compositor.md`, "El panel de los
//! stickers"): a floating box over the composer, with the row of the packs,
//! the field of the search, the grid of the stickers and the three tabs of
//! the foot.
//!
//! The data is not here: the packs live in the store of the application
//! (`store.sticker_packs()`), and the panel only draws them. The three
//! actions it needs already exist in `app.rs`: `load_stickers()`,
//! `send_sticker_from_library()` and `choose_sticker()`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use whatfast_i18n as i18n;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, ElementId, Entity, InteractiveElement as _, IntoElement as _,
    ObjectFit, ParentElement as _, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Subscription, div, img, px,
};
use gpui_component::{
    ActiveTheme as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    tooltip::Tooltip,
    v_flex,
};

use whatfast_protocol::{Sticker, StickerPack};

use crate::app::Whatfast;

/// The height of the tray, in pixels, before the scale. The same base the
/// emoji picker uses, so the panel does not jump when the tab changes.
pub(crate) const TRAY_HEIGHT: f32 = 380.0;
/// The width of the body of the picker, in pixels, before the scale.
/// `render_emoji_picker` builds it from ten columns of 44px, a gap of 2px
/// and 8px of padding on each side: 10 * 46 - 2 + 16.
pub(crate) const TRAY_WIDTH: f32 = 474.0;
/// The side of one cell of the grid of stickers, in pixels, before the scale.
pub(crate) const CELL_SIZE: f32 = 76.0;
/// The side of one tab of the strip of packs, in pixels, before the scale.
pub(crate) const TAB_SIZE: f32 = 34.0;
/// The gap between two cells of the grid, in pixels, before the scale.
pub(crate) const CELL_GAP: f32 = 6.0;
/// The padding inside one cell of the grid, in pixels, before the scale.
const CELL_PADDING: f32 = 2.0;
/// The gap between the tray and the composer, in pixels, before the scale.
const COMPOSER_GAP: f32 = 8.0;
/// The text that the field of the search shows while it is empty.
const SEARCH_PLACEHOLDER: &str = "Search in the WhatsApp sticker store";

/// The state of the tray of the stickers.
#[derive(Default)]
pub(crate) struct StickerTrayState {
    /// The pack that is open in the tray.
    pub(crate) active_pack_id: String,
    /// The sticker that is being sent right now.
    pub(crate) sending: String,
    /// Whether the library was already asked for.
    ///
    /// port: the origin asks for the library the first time the tray opens,
    /// and only when nothing was loaded and nothing failed. The flag is the
    /// memory of that first question, so the tray never hammers the backend.
    pub(crate) requested: bool,
    /// The text of the search of the tray.
    pub(crate) query: String,
    /// The field of the search.
    ///
    /// The state of a field of text is born with a window, and the tray is
    /// drawn while the window is busy: the field waits for the end of the
    /// cycle of the effects (see `ensure_search_input`).
    pub(crate) search_input: Option<Entity<InputState>>,
    /// The subscription that hears the changes of the field of the search.
    pub(crate) search_subscription: Option<Subscription>,
    /// Whether the field of the search is being born right now.
    pub(crate) search_pending: bool,
}

/// The pack that is open in the tray.
///
/// port: `activePack` of the origin: the pack the user chose, or the first
/// one when the choice is not there anymore (the packs are reloaded from the
/// backend every now and then).
pub(crate) fn active_pack<'a>(
    packs: &'a [StickerPack],
    active_pack_id: &str,
) -> Option<&'a StickerPack> {
    if packs.is_empty() {
        return None;
    }
    packs
        .iter()
        .find(|pack| pack.id == active_pack_id)
        .or_else(|| packs.first())
}

/// The label of a pack in the strip of tabs.
///
/// port: the origin writes `pack.name.slice(0, 2).toUpperCase()`.
pub(crate) fn pack_label(name: &str) -> String {
    name.chars().take(2).collect::<String>().to_uppercase()
}

/// The translation key of a built-in pack, when the name is one of them.
///
/// The origin cuts the name of the pack to two letters ("FA", "RE", "FR"),
/// which is too short to read. The built-in packs get their full translated
/// name; a pack added by the user keeps the short label of the origin.
fn pack_i18n_key(value: &str) -> Option<&'static str> {
    match value {
        "From your chats" | "all" => Some("From your chats"),
        "Favorites" | "Favorite" | "Favourites" | "Favourite" | "Favoritos" | "FA"
        | "favorites" => Some("Favorites"),
        "Recent" | "Recents" | "Recently used" | "Recientes" | "RE" | "recent" => Some("Recent"),
        "Frequent" | "Frequently used" | "Frecuentes" | "FR" | "frequent" => Some("Frequent"),
        _ => None,
    }
}

/// Whether a sticker answers to the text of the search.
///
/// The stickers of the protocol do not carry a name yet (the `Sticker` of
/// `bridge.proto` has the id, the path and the measures), so the search
/// looks at the id of the sticker.
pub(crate) fn sticker_matches(sticker: &Sticker, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    sticker.id.to_lowercase().contains(&query.to_lowercase())
}

/// The path of the local copy of one sticker.
///
/// port: `stickerLocalPath` of the origin: the sticker of the pack whose id
/// matches, with the path of its local copy. A sticker that was never
/// downloaded has no path, and the tray draws a placeholder for it.
pub(crate) fn sticker_local_path<'a>(pack: &'a StickerPack, sticker_id: &str) -> Option<&'a str> {
    pack.stickers
        .iter()
        .find(|sticker| sticker.id == sticker_id)
        .map(|sticker| sticker.local_path.as_str())
        .filter(|path| !path.is_empty())
}

/// The tray of the library of stickers.
#[derive(Default)]
pub(crate) struct StickerTray {
    /// The state of the tray.
    state: Rc<RefCell<StickerTrayState>>,
    /// La posicion de la rejilla de stickers.
    grid_scroll: ScrollHandle,
}

impl StickerTray {
    /// Draws the tray of the stickers.
    ///
    /// The tray asks for the library the first time it is drawn and the
    /// library is still empty, the way the origin asks for it when the tray
    /// opens.
    pub(crate) fn render(&self, app: &Whatfast, cx: &mut Context<Whatfast>) -> gpui::Div {
        let scale = app.ui_scale;
        self.ensure_loaded(app, cx);
        self.ensure_search_input(cx);

        let packs = app.store.sticker_packs();
        let active = {
            let state = self.state.borrow();
            active_pack(packs, &state.active_pack_id)
        };
        let sending = self.state.borrow().sending.clone();
        let query = self.state.borrow().query.clone();

        // El panel cuelga del ancla que se apoya en el borde de arriba del
        // campo, asi que solo deja el hueco de la referencia contra el campo:
        // la bandeja de las fotos queda por debajo del ancla y no hay que
        // sumar su alto.
        v_flex()
            .mx(px(8. * scale))
            .mb(px(COMPOSER_GAP * scale))
            .h(px(TRAY_HEIGHT * scale))
            .w(px(TRAY_WIDTH * scale))
            .min_w(px(TRAY_WIDTH * scale))
            .max_w(px(TRAY_WIDTH * scale))
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_lg()
            .bg(cx.theme().popover)
            .overflow_hidden()
            // La bandeja flota sobre la conversacion: sin esto el clic de un
            // sticker tambien llega a la lista de mensajes que queda detras.
            .occlude()
            // La rueda dentro de la bandeja mueve sus rejillas, no la
            // conversacion que queda detras.
            .on_scroll_wheel(cx.listener(|_, _, _, cx| cx.stop_propagation()))
            .child(self.render_tabs(app, packs, cx))
            // El buscador, con la lupa dentro, como en la referencia.
            .child(self.render_search(app, cx))
            .child(self.render_body(app, active, &sending, &query, cx))
            // Los tabs del pie, los mismos del panel de los emojis.
            .child(app.render_panel_tabs(cx))
    }

    /// The strip of the tabs of the packs.
    ///
    /// The reference draws the categories of the stickers with a drawing each
    /// one and the active one with a green line under it. The app has the
    /// packs of the library instead of the categories: they are the tabs of
    /// the row, with the short name of the pack, the active one marked with
    /// the accent of the theme and the rest dimmed.
    fn render_tabs(
        &self,
        app: &Whatfast,
        packs: &[StickerPack],
        cx: &mut Context<Whatfast>,
    ) -> gpui::Stateful<gpui::Div> {
        let scale = app.ui_scale;
        if packs.is_empty() {
            return div().id("sticker-tabs-empty");
        }
        let active = {
            let state = self.state.borrow();
            active_pack(packs, &state.active_pack_id).map(|pack| pack.id.clone())
        };
        let hover = cx.theme().muted;
        h_flex()
            .id("sticker-tab-strip")
            .flex_none()
            .gap(px(2.))
            .px(px(8. * scale))
            .py(px(6. * scale))
            .border_b_1()
            .border_color(cx.theme().border)
            .overflow_x_scroll()
            .children(packs.iter().enumerate().map(|(index, pack)| {
                let selected = active.as_deref() == Some(pack.id.as_str());
                let pack_id = pack.id.clone();
                let state = self.state.clone();
                let label_key = pack_i18n_key(&pack.name).or_else(|| pack_i18n_key(&pack.id));
                let label = match label_key {
                    Some(key) => i18n::t(key).to_string(),
                    None => pack_label(&pack.name),
                };
                let tooltip_text = match label_key {
                    Some(key) => i18n::t(key).to_string(),
                    None => pack.name.clone(),
                };
                div()
                    .id(ElementId::named_usize("sticker-pack-tab", index))
                    .h(px(TAB_SIZE * scale))
                    .px(px(6. * scale))
                    .flex_none()
                    .rounded_sm()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(if selected {
                        cx.theme().foreground
                    } else {
                        cx.theme().muted_foreground
                    })
                    .cursor_pointer()
                    // La activa lleva el fondo verde suave y la linea verde
                    // debajo, como la categoria activa de la referencia.
                    .when(selected, |tab| {
                        tab.bg(cx.theme().accent.opacity(0.16))
                            .border_b_2()
                            .border_color(cx.theme().accent)
                    })
                    .hover(move |style| style.bg(hover))
                    .tooltip({
                        let text: gpui::SharedString = tooltip_text.into();
                        move |window, cx| Tooltip::new(text.clone()).build(window, cx)
                    })
                    .child(label)
                    .on_click(cx.listener(move |_app, _, _, cx| {
                        state.borrow_mut().active_pack_id = pack_id.clone();
                        cx.notify();
                    }))
            }))
    }

    /// The field of the search.
    ///
    /// The reference draws a field with the green border of the accent and
    /// the magnifier inside. The field of text is born with the first
    /// drawing of the tray: until then the row shows the same field, but
    /// without the cursor.
    fn render_search(&self, app: &Whatfast, cx: &mut Context<Whatfast>) -> gpui::Div {
        let scale = app.ui_scale;
        let input = self.state.borrow().search_input.clone();
        let magnifier = || {
            Icon::new(IconName::Search)
                .with_size(px(16. * scale))
                .text_color(cx.theme().muted_foreground)
        };
        h_flex()
            .flex_none()
            .px_3()
            .pt_2()
            .pb_2()
            .gap_2()
            .child(match input {
                Some(input) => Input::new(&input)
                    .w_full()
                    .h(px(36. * scale))
                    .rounded_full()
                    .bg(cx.theme().input)
                    .border_1()
                    .border_color(cx.theme().accent)
                    .prefix(magnifier())
                    .into_any_element(),
                None => div()
                    .w_full()
                    .h(px(36. * scale))
                    .rounded_full()
                    .bg(cx.theme().input)
                    .border_1()
                    .border_color(cx.theme().accent)
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(magnifier())
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(i18n::t(SEARCH_PLACEHOLDER)),
                    )
                    .into_any_element(),
            })
    }

    /// The grid of the stickers of the open pack.
    fn render_body(
        &self,
        app: &Whatfast,
        active: Option<&StickerPack>,
        sending: &str,
        query: &str,
        cx: &mut Context<Whatfast>,
    ) -> gpui::Stateful<gpui::Div> {
        let scale = app.ui_scale;
        let Some(pack) = active else {
            return self.render_empty(cx);
        };
        if pack.stickers.is_empty() {
            return self.render_empty(cx);
        }
        let stickers = pack
            .stickers
            .iter()
            .filter(|sticker| sticker_matches(sticker, query))
            .collect::<Vec<_>>();
        // La descarga de los stickers la hace el sidecar en segundo plano
        // (`ListStickers` arranca el prefetch) y avisa con `StickersChanged`.
        // Pedir cien imagenes desde la rejilla saturaba el loop del backend:
        // cada descarga fallida lo retenia segundos y todo lo demas vencia.
        v_flex()
            .id("sticker-grid-wrap")
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                h_flex()
                    .id("sticker-grid")
                    .size_full()
                    .flex_wrap()
                    // Las celdas arrancan arriba: la rejilla no se estira en el alto
                    // que sobra.
                    .items_start()
                    .content_start()
                    .gap(px(CELL_GAP * scale))
                    .px(px(10. * scale))
                    .pt(px(10. * scale))
                    // El hueco de abajo deja la ultima fila entera por encima de la
                    // barra de pestañas del pie, que no debe cortarla a la mitad.
                    .pb(px(18. * scale))
                    .overflow_hidden()
                    .overflow_y_scroll()
                    // La primera celda es el boton de crear un sticker.
                    .child(self.render_create(app, cx))
                    .children(stickers.iter().enumerate().map(|(index, sticker)| {
                        let sticker_id = sticker.id.clone();
                        let path = sticker_local_path(pack, &sticker.id).map(PathBuf::from);
                        let busy = sending == sticker.id;
                        let state = self.state.clone();
                        div()
                            .id(ElementId::named_usize("sticker-cell", index))
                            .size(px(CELL_SIZE * scale))
                            .flex_none()
                            .rounded_sm()
                            .p(px(CELL_PADDING * scale))
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|style| style.bg(cx.theme().muted))
                            .when(busy, |cell| cell.opacity(0.5))
                            .child(match path {
                                // La rejilla pide el archivo como cuadro quieto: son
                                // cientos de celdas y animarlas todas cuesta CPU y
                                // memoria. El chat y el visor si animan.
                                Some(path) => div().child(
                                    img(crate::image_cache::still_image_source(&path))
                                        .size(px((CELL_SIZE - 2. * CELL_PADDING) * scale))
                                        .object_fit(ObjectFit::Contain),
                                ),
                                None => div()
                                    .size(px((CELL_SIZE - 2. * CELL_PADDING) * scale))
                                    .rounded_sm()
                                    .bg(cx.theme().muted)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        Icon::new(IconName::GalleryVerticalEnd)
                                            .with_size(px(20. * scale))
                                            .text_color(cx.theme().muted_foreground),
                                    ),
                            })
                            .on_click(cx.listener(move |app, _, _, cx| {
                                if !state.borrow().sending.is_empty() {
                                    return;
                                }
                                state.borrow_mut().sending = sticker_id.clone();
                                app.send_sticker_from_library(sticker_id.clone());
                                // port: the origin waits for the answer of the backend
                                // before it lets the user send another sticker. The
                                // request of the client does not wait, so the cell
                                // is released at the end of the turn.
                                let released = state.clone();
                                cx.defer(move |_cx| {
                                    released.borrow_mut().sending.clear();
                                });
                                cx.notify();
                            }))
                    }))
                    .when(stickers.is_empty(), |grid| {
                        grid.child(
                            div()
                                .w_full()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(i18n::t("No stickers found.")),
                        )
                    })
                    .track_scroll(&self.grid_scroll),
            )
            .child(crate::scrollbar::overlay(
                "sticker-grid-scrollbar",
                &self.grid_scroll,
            ))
    }

    /// The first cell of the grid: the button that turns a picture of the
    /// computer into a sticker.
    fn render_create(
        &self,
        app: &Whatfast,
        cx: &mut Context<Whatfast>,
    ) -> gpui::Stateful<gpui::Div> {
        let scale = app.ui_scale;
        div()
            .id("sticker-create")
            .size(px(CELL_SIZE * scale))
            .flex_none()
            .rounded_sm()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_1()
            .cursor_pointer()
            .hover(|style| style.bg(cx.theme().muted))
            .child(
                Icon::new(IconName::Plus)
                    .with_size(px(24. * scale))
                    .text_color(cx.theme().accent),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().foreground)
                    .child(i18n::t("Create")),
            )
            .on_click(cx.listener(|app, _, window, cx| {
                app.choose_sticker(window, cx);
            }))
    }

    /// The message of the tray when there is nothing to show.
    fn render_empty(&self, cx: &mut Context<Whatfast>) -> gpui::Stateful<gpui::Div> {
        let state = self.state.clone();
        v_flex()
            .id("sticker-empty")
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap_2()
            .p(px(20.))
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(i18n::t("No stickers yet."))
            .child(i18n::t(
                "Stickers you have sent or received appear here, along with anything you have favourited.",
            ))
            .child(
                Button::new("sticker-retry")
                    .secondary()
                    .small()
                    .label(i18n::t("Retry"))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        state.borrow_mut().requested = false;
                        app.load_stickers();
                        cx.notify();
                    })),
            )
    }

    /// Asks for the library when it is not there yet.
    ///
    /// The question cannot be asked while the application draws: the
    /// application is borrowed by then, so the request waits for the next turn
    /// of the loop.
    fn ensure_loaded(&self, app: &Whatfast, cx: &mut Context<Whatfast>) {
        if !app.store.sticker_packs().is_empty() || app.sticker_library_loading {
            return;
        }
        {
            let mut state = self.state.borrow_mut();
            if state.requested {
                return;
            }
            state.requested = true;
        }
        cx.spawn(async move |weak, cx| {
            weak.update(cx, |app, cx| {
                app.load_stickers();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Creates the field of the search the first time the tray is drawn.
    ///
    /// The state of a field of text is born with a window, and the tray is
    /// drawn while the window is busy with the drawing: the field waits for
    /// the end of the cycle of the effects, where the window is free again.
    fn ensure_search_input(&self, cx: &mut Context<Whatfast>) {
        {
            let mut state = self.state.borrow_mut();
            if state.search_input.is_some() || state.search_pending {
                return;
            }
            state.search_pending = true;
        }
        let state = self.state.clone();
        let weak = cx.weak_entity();
        let entity_id = cx.entity_id();
        cx.defer(move |app| {
            let created = app.with_window(entity_id, |window, cx| {
                let input = cx
                    .new(|cx| InputState::new(window, cx).placeholder(i18n::t(SEARCH_PLACEHOLDER)));
                // Los cambios del campo son los de la busqueda.
                weak.update(cx, |_this, cx| {
                    let subscription = cx.observe(&input, {
                        let state = state.clone();
                        move |_this, input, cx| {
                            let query = input.read(cx).value().to_string();
                            state.borrow_mut().query = query;
                            cx.notify();
                        }
                    });
                    state.borrow_mut().search_subscription = Some(subscription);
                })
                .ok();
                input
            });
            match created {
                Some(input) => {
                    state.borrow_mut().search_input = Some(input);
                    state.borrow_mut().search_pending = false;
                    // El campo recien nacido tiene que aparecer.
                    weak.update(app, |_this, cx| cx.notify()).ok();
                }
                None => {
                    // La ventana no estaba lista: el proximo dibujo lo
                    // vuelve a intentar.
                    state.borrow_mut().search_pending = false;
                }
            }
        });
    }
}
