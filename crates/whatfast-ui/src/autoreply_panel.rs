//! Las respuestas automaticas del perfil, en la pantalla de ajustes.
//!
//! La pantalla esta pensada para el usuario comun: un interruptor general, a
//! quien contesta, un mensaje de ausencia y una lista de preguntas frecuentes
//! que se carga con una plantilla de un clic. El probador de abajo evalua el
//! mensaje que escribe el usuario con el mismo motor que el sidecar, sin
//! enviar nada.
//!
//! La configuracion y las reglas viven en `agents.db`, al lado de la sesion:
//! la ventana las lee y las escribe ahi, y el backend las mira antes de
//! contestar cada mensaje.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AppContext as _, Context, ElementId, Entity, FontWeight, Hsla, ParentElement as _, Styled as _,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    switch::Switch,
    v_flex,
};
use whatfast_auto::autoreply::{
    AutoReplyConfig, AutoReplyRule, AutoReplyScope, AutoReplySkipReason, AwaySchedule, MatchMode,
    evaluate_message,
};
use whatfast_auto::{Db, Window as HoursWindow};
use whatfast_i18n as i18n;

use crate::app::Whatfast;
use crate::local_time::local_offset_minutes;

/// Las pausas naturales que ofrece la pantalla, en segundos.
const DELAYS: [u8; 3] = [1, 2, 5];

/// Los enfriamientos del mensaje general, en segundos.
const AWAY_COOLDOWNS: [i64; 4] = [900, 3_600, 21_600, 86_400];

/// Los enfriamientos de una regla, en segundos.
const RULE_COOLDOWNS: [i64; 4] = [60, 300, 1_800, 21_600];

/// Las plantillas de un clic: el nombre, los disparadores y la respuesta.
///
/// Los disparadores llevan las palabras del castellano y del ingles porque el
/// mensaje que llega puede estar en cualquiera de los dos; el usuario los
/// edita despues si quiere.
const TEMPLATES: [(&str, &str, &str); 4] = [
    (
        "Hours",
        "hours,horario,horario de atencion,abren,when are you open,open",
        "We are open Monday to Friday, from 9:00 to 18:00.",
    ),
    (
        "Prices",
        "price,prices,precio,precios,cuanto sale,cuanto cuesta,how much",
        "The prices are on our website. Tell us which product you are interested in and we will send you the list.",
    ),
    (
        "Location",
        "location,direccion,donde estan,where are you,address",
        "We are at 123 Main Street. You can also find us on the map of our profile.",
    ),
    (
        "Away",
        "away,ausencia,out of office,no estoy",
        "Thanks for writing. I am away right now and will answer as soon as I am back.",
    ),
];

/// Lo que la pantalla guarda entre un dibujo y el siguiente.
#[derive(Default)]
pub(crate) struct AutoreplyState {
    /// La configuracion del servicio.
    pub(crate) config: AutoReplyConfig,
    /// Las reglas de preguntas frecuentes, en el orden en que se evaluan.
    pub(crate) rules: Vec<AutoReplyRule>,
    /// La conexion a `agents.db`, cuando abrio.
    pub(crate) db: Option<Db>,
    /// La regla que se esta editando, o ninguna.
    pub(crate) editing: Option<i64>,
    /// Si el formulario de una regla esta abierto.
    pub(crate) form_open: bool,
    /// El modo de comparacion que se esta escribiendo.
    pub(crate) draft_mode: MatchMode,
    /// El enfriamiento que se esta escribiendo, en segundos.
    pub(crate) draft_cooldown: i64,
    /// Si el mensaje general se acaba de guardar.
    pub(crate) saved_message: bool,
    /// La linea de error de la ultima accion.
    pub(crate) error: Option<String>,
}

impl AutoreplyState {
    /// El estado de una pantalla que todavia no leyo el perfil.
    fn new() -> Self {
        Self {
            draft_cooldown: 300,
            ..Self::default()
        }
    }
}

/// La pantalla de las respuestas automaticas.
pub(crate) struct AutoreplyPanel {
    /// Lo que se guarda entre dibujos.
    state: Rc<RefCell<AutoreplyState>>,
    /// El mensaje general de ausencia.
    away_message: Entity<InputState>,
    /// La ventana de horas del mensaje general.
    away_hours: Entity<InputState>,
    /// Los disparadores de la regla que se escribe.
    trigger: Entity<InputState>,
    /// La respuesta de la regla que se escribe.
    reply: Entity<InputState>,
    /// El mensaje del probador.
    tester: Entity<InputState>,
}

impl AutoreplyPanel {
    /// Crea la pantalla con sus cinco campos y lee el perfil.
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Whatfast>) -> Self {
        let away_message = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::t(
                    "Example: Thanks for writing! I will answer as soon as I can.",
                ))
                .auto_grow(2, 4)
        });
        let away_hours = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("09:00-18:00")
                .clean_on_escape()
        });
        let trigger = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::t("hours, price, location"))
                .clean_on_escape()
        });
        let reply = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::t("What the answer says."))
                .auto_grow(2, 4)
        });
        let tester = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::t("Write a message to see what would happen."))
                .clean_on_escape()
        });
        let panel = Self {
            state: Rc::new(RefCell::new(AutoreplyState::new())),
            away_message,
            away_hours,
            trigger,
            reply,
            tester,
        };
        panel.load(window, cx);
        panel
    }

    /// El campo del probador: la ventana lo escucha para evaluar el mensaje
    /// mientras se escribe.
    pub(crate) fn tester_input(&self) -> Entity<InputState> {
        self.tester.clone()
    }

    /// La etiqueta del encabezado plegado: encendido con cuantas reglas, o
    /// apagado.
    pub(crate) fn status(&self) -> String {
        let state = self.state.borrow();
        if !state.config.enabled {
            return i18n::t("Off").to_string();
        }
        let count = state
            .rules
            .iter()
            .filter(|rule| rule.enabled)
            .count()
            .to_string();
        i18n::t_args("Active · {count} rules", &[("count", &count)])
    }

    /// Lee la configuracion y las reglas del perfil, y pone los campos en sus
    /// valores.
    fn load(&self, window: &mut Window, cx: &mut Context<Whatfast>) {
        let mut state = self.state.borrow_mut();
        state.error = None;
        match crate::agents_panel::open_database(&crate::agents_panel::database_path()) {
            Ok(db) => {
                match db.autoreply_config() {
                    Ok(config) => state.config = config,
                    Err(error) => {
                        state.error = Some(i18n::t_args(
                            "The automatic replies could not be read: {error}",
                            &[("error", crate::helpers::user_error(error))],
                        ));
                    }
                }
                match db.list_autoreply_rules() {
                    Ok(rules) => state.rules = rules,
                    Err(error) => {
                        state.error = Some(i18n::t_args(
                            "The rules could not be read: {error}",
                            &[("error", crate::helpers::user_error(error))],
                        ));
                    }
                }
                state.db = Some(db);
            }
            Err(error) => {
                state.db = None;
                state.error = Some(i18n::t_args(
                    "The automatic replies could not be opened: {error}",
                    &[("error", crate::helpers::user_error(&error))],
                ));
            }
        }
        let message = state.config.away_message.clone();
        let hours = state.config.away_window.clone();
        drop(state);
        if !message.is_empty() {
            self.away_message
                .update(cx, |input, cx| input.set_value(message, window, cx));
        }
        self.away_hours
            .update(cx, |input, cx| input.set_value(hours, window, cx));
    }

    /// Vuelve a leer la configuracion y las reglas sin tocar los campos.
    fn reload_lists(&self) {
        let db = { self.state.borrow().db.clone() };
        let Some(db) = db else {
            return;
        };
        let mut state = self.state.borrow_mut();
        match db.autoreply_config() {
            Ok(config) => state.config = config,
            Err(error) => {
                state.error = Some(i18n::t_args(
                    "The automatic replies could not be read: {error}",
                    &[("error", crate::helpers::user_error(error))],
                ));
            }
        }
        match db.list_autoreply_rules() {
            Ok(rules) => state.rules = rules,
            Err(error) => {
                state.error = Some(i18n::t_args(
                    "The rules could not be read: {error}",
                    &[("error", crate::helpers::user_error(error))],
                ));
            }
        }
    }

    /// Guarda la configuracion que esta en memoria.
    fn persist_config(&self) -> bool {
        let db = { self.state.borrow().db.clone() };
        let Some(db) = db else {
            return false;
        };
        let config = { self.state.borrow().config.clone() };
        match db.save_autoreply_config(&config) {
            Ok(()) => true,
            Err(error) => {
                self.state.borrow_mut().error = Some(i18n::t_args(
                    "The change could not be saved: {error}",
                    &[("error", crate::helpers::user_error(error))],
                ));
                false
            }
        }
    }

    /// Cambia la configuracion y la guarda.
    fn change_config(&self, change: impl FnOnce(&mut AutoReplyConfig)) {
        {
            let mut state = self.state.borrow_mut();
            change(&mut state.config);
        }
        self.persist_config();
    }

    /// Guarda el mensaje general y su horario.
    fn save_away_message(&self, window: &mut Window, cx: &mut Context<Whatfast>) {
        let text = self.away_message.read(cx).value().to_string();
        let hours = self.away_hours.read(cx).value().trim().to_string();
        if !hours.is_empty() && HoursWindow::parse(&hours).is_none() {
            self.state.borrow_mut().error =
                Some(i18n::t("The hours look like 09:00-18:00.").to_string());
            return;
        }
        {
            let mut state = self.state.borrow_mut();
            state.config.away_message = text;
            if !hours.is_empty() {
                state.config.away_window = hours;
            }
            state.saved_message = false;
            state.error = None;
        }
        if self.persist_config() {
            self.state.borrow_mut().saved_message = true;
        }
        let _ = window;
        cx.notify();
    }

    /// Enciende o apaga una regla.
    fn set_rule_enabled(&self, id: i64, enabled: bool) {
        let db = { self.state.borrow().db.clone() };
        if let Some(db) = db
            && let Err(error) = db.set_autoreply_rule_enabled(id, enabled)
        {
            self.state.borrow_mut().error = Some(i18n::t_args(
                "The rule could not be changed: {error}",
                &[("error", crate::helpers::user_error(error))],
            ));
        }
        self.reload_lists();
    }

    /// Borra una regla, y cierra el formulario si era la que se editaba.
    fn delete_rule(&self, id: i64) {
        let db = { self.state.borrow().db.clone() };
        if let Some(db) = db
            && let Err(error) = db.delete_autoreply_rule(id)
        {
            self.state.borrow_mut().error = Some(i18n::t_args(
                "The rule could not be deleted: {error}",
                &[("error", crate::helpers::user_error(error))],
            ));
        }
        {
            let mut state = self.state.borrow_mut();
            if state.editing == Some(id) {
                state.editing = None;
                state.form_open = false;
            }
        }
        self.reload_lists();
    }

    /// Sube o baja una regla en el orden de la lista.
    fn move_rule(&self, id: i64, up: bool) {
        let neighbour = {
            let state = self.state.borrow();
            let Some(index) = state.rules.iter().position(|rule| rule.id == id) else {
                return;
            };
            let other = if up {
                index.checked_sub(1)
            } else {
                Some(index + 1)
            };
            other
                .and_then(|other| state.rules.get(other))
                .map(|rule| rule.id)
        };
        let Some(neighbour) = neighbour else {
            return;
        };
        let db = { self.state.borrow().db.clone() };
        if let Some(db) = db
            && let Err(error) = db.swap_autoreply_rule_priority(id, neighbour)
        {
            self.state.borrow_mut().error = Some(i18n::t_args(
                "The order could not be changed: {error}",
                &[("error", crate::helpers::user_error(error))],
            ));
        }
        self.reload_lists();
    }

    /// Abre el formulario vacio.
    fn start_form(&self, window: &mut Window, cx: &mut Context<Whatfast>) {
        {
            let mut state = self.state.borrow_mut();
            state.form_open = true;
            state.editing = None;
            state.draft_mode = MatchMode::Contains;
            state.draft_cooldown = 300;
            state.error = None;
        }
        self.trigger
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.reply
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    /// Abre el formulario con una regla.
    fn edit_rule(&self, id: i64, window: &mut Window, cx: &mut Context<Whatfast>) {
        let rule = {
            let state = self.state.borrow();
            state.rules.iter().find(|rule| rule.id == id).cloned()
        };
        let Some(rule) = rule else {
            return;
        };
        {
            let mut state = self.state.borrow_mut();
            state.form_open = true;
            state.editing = Some(rule.id);
            state.draft_mode = rule.match_mode;
            state.draft_cooldown = rule.cooldown_secs;
            state.error = None;
        }
        let triggers = rule.triggers.clone();
        let reply = rule.reply_text.clone();
        self.trigger
            .update(cx, |input, cx| input.set_value(triggers, window, cx));
        self.reply
            .update(cx, |input, cx| input.set_value(reply, window, cx));
    }

    /// Cierra el formulario y limpia sus campos.
    fn cancel_form(&self, window: &mut Window, cx: &mut Context<Whatfast>) {
        {
            let mut state = self.state.borrow_mut();
            state.form_open = false;
            state.editing = None;
            state.error = None;
        }
        self.trigger
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.reply
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    /// Guarda la regla del formulario: la nueva o la que se editaba.
    fn submit_form(&self, window: &mut Window, cx: &mut Context<Whatfast>) {
        let triggers = self.trigger.read(cx).value().trim().to_string();
        let reply = self.reply.read(cx).value().trim().to_string();
        if triggers.is_empty() || reply.is_empty() {
            self.state.borrow_mut().error =
                Some(i18n::t("A rule needs a trigger and a reply.").to_string());
            return;
        }
        let db = { self.state.borrow().db.clone() };
        let Some(db) = db else {
            return;
        };
        let rule = {
            let state = self.state.borrow();
            let editing = state
                .editing
                .and_then(|id| state.rules.iter().find(|rule| rule.id == id));
            let priority = editing.map(|rule| rule.priority).unwrap_or_else(|| {
                state
                    .rules
                    .iter()
                    .map(|rule| rule.priority)
                    .max()
                    .unwrap_or(-1)
                    + 1
            });
            let name = match editing {
                Some(rule) if !rule.name.trim().is_empty() => rule.name.clone(),
                _ => first_trigger(&triggers),
            };
            AutoReplyRule {
                id: state.editing.unwrap_or(0),
                enabled: editing.map(|rule| rule.enabled).unwrap_or(true),
                priority,
                name,
                triggers,
                match_mode: state.draft_mode,
                reply_text: reply,
                cooldown_secs: state.draft_cooldown,
                created_ms: 0,
            }
        };
        match db.upsert_autoreply_rule(&rule, now_ms()) {
            Ok(_) => {
                let mut state = self.state.borrow_mut();
                state.form_open = false;
                state.editing = None;
                state.error = None;
            }
            Err(error) => {
                self.state.borrow_mut().error = Some(i18n::t_args(
                    "The rule could not be saved: {error}",
                    &[("error", crate::helpers::user_error(error))],
                ));
            }
        }
        self.reload_lists();
        self.trigger
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.reply
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    /// Carga una de las plantillas de un clic como una regla nueva.
    fn apply_template(&self, index: usize) {
        let Some((name, triggers, reply)) = TEMPLATES.get(index) else {
            return;
        };
        let db = { self.state.borrow().db.clone() };
        let Some(db) = db else {
            return;
        };
        let rule = {
            let state = self.state.borrow();
            let priority = state
                .rules
                .iter()
                .map(|rule| rule.priority)
                .max()
                .unwrap_or(-1)
                + 1;
            AutoReplyRule {
                id: 0,
                enabled: true,
                priority,
                name: i18n::t(name).to_string(),
                triggers: (*triggers).to_string(),
                match_mode: MatchMode::Contains,
                reply_text: i18n::t(reply).to_string(),
                cooldown_secs: 300,
                created_ms: 0,
            }
        };
        if let Err(error) = db.upsert_autoreply_rule(&rule, now_ms()) {
            self.state.borrow_mut().error = Some(i18n::t_args(
                "The rule could not be saved: {error}",
                &[("error", crate::helpers::user_error(error))],
            ));
        }
        self.reload_lists();
    }

    /// El dibujo de la seccion entera.
    pub(crate) fn render(&self, app: &Whatfast, cx: &mut Context<Whatfast>) -> gpui::Div {
        let scale = app.ui_scale;
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        let (config, rules, editing, form_open, draft_mode, draft_cooldown, saved, error) = {
            let state = self.state.borrow();
            (
                state.config.clone(),
                state.rules.clone(),
                state.editing,
                state.form_open,
                state.draft_mode,
                state.draft_cooldown,
                state.saved_message,
                state.error.clone(),
            )
        };

        let mut section = v_flex()
            .w_full()
            .gap(px(14. * scale))
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_3()
                            .pr_4()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .child(i18n::t("Enable automatic replies")),
                            )
                            .child(
                                Switch::new("autoreply-enabled")
                                    .checked(config.enabled)
                                    .on_click(cx.listener(|this, value, _, cx| {
                                        let value = *value;
                                        this.autoreply_panel
                                            .change_config(|config| config.enabled = value);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(i18n::t(
                                "It answers the messages that arrive on this device, with the rules you write.",
                            )),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(i18n::t(
                        "Who it replies to",
                    )))
                    .child(
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                Button::new("autoreply-scope-direct")
                                    .small()
                                    .when(config.scope != AutoReplyScope::All, |button| {
                                        button.primary()
                                    })
                                    .when(config.scope == AutoReplyScope::All, |button| {
                                        button.outline()
                                    })
                                    .label(i18n::t("Private chats only"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.autoreply_panel.change_config(|config| {
                                            config.scope = AutoReplyScope::Direct;
                                        });
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("autoreply-scope-all")
                                    .small()
                                    .when(config.scope == AutoReplyScope::All, |button| {
                                        button.primary()
                                    })
                                    .when(config.scope != AutoReplyScope::All, |button| {
                                        button.outline()
                                    })
                                    .label(i18n::t("All chats"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.autoreply_panel.change_config(|config| {
                                            config.scope = AutoReplyScope::All;
                                        });
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(self.toggle_row(
                        cx,
                        "autoreply-skip-archived",
                        i18n::t("Skip archived chats"),
                        config.skip_archived,
                        |config, value| config.skip_archived = value,
                    ))
                    .child(self.toggle_row(
                        cx,
                        "autoreply-skip-muted",
                        i18n::t("Skip muted chats"),
                        config.skip_muted,
                        |config, value| config.skip_muted = value,
                    ))
                    .child(self.toggle_row(
                        cx,
                        "autoreply-quote-reply",
                        i18n::t("Reply quoting the message"),
                        config.quote_reply,
                        |config, value| config.quote_reply = value,
                    ))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .flex_wrap()
                            .child(div().text_xs().text_color(muted).child(i18n::t(
                                "Wait before replying",
                            )))
                            .children(DELAYS.into_iter().map(|seconds| {
                                let active = config.delay_secs == seconds;
                                Button::new(ElementId::named_usize("autoreply-delay", seconds as usize))
                                    .small()
                                    .when(active, |button| button.primary())
                                    .when(!active, |button| button.outline())
                                    .label(i18n::t_args("{count}s", &[("count", &seconds.to_string())]))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.autoreply_panel
                                            .change_config(|config| config.delay_secs = seconds);
                                        cx.notify();
                                    }))
                            })),
                    ),
            )
            .child(self.render_away(&config, saved, scale, cx))
            .child(self.render_rules(
                &rules,
                editing,
                form_open,
                draft_mode,
                draft_cooldown,
                scale,
                cx,
            ))
            .child(self.render_tester(app, &config, &rules, scale, cx));

        if let Some(error) = error {
            section = section.child(div().text_xs().text_color(danger).child(error));
        }
        section
    }

    /// La tarjeta del mensaje general de ausencia.
    fn render_away(
        &self,
        config: &AutoReplyConfig,
        saved: bool,
        scale: f32,
        cx: &mut Context<Whatfast>,
    ) -> gpui::Div {
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let card_bg = cx.theme().secondary;
        let accent = cx.theme().accent;
        let mut card = v_flex()
            .w_full()
            .gap_2()
            .p(px(12. * scale))
            .rounded_md()
            .border_1()
            .border_color(border)
            .bg(card_bg)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(i18n::t("General automatic message")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(i18n::t("One message for when no rule matches.")),
                            ),
                    )
                    .child(
                        Switch::new("autoreply-away-enabled")
                            .checked(config.away_enabled)
                            .on_click(cx.listener(|this, value, _, cx| {
                                let value = *value;
                                this.autoreply_panel
                                    .change_config(|config| config.away_enabled = value);
                                cx.notify();
                            })),
                    ),
            );
        if !config.away_enabled {
            return card;
        }
        card = card
            .child(
                h_flex().gap_2().flex_wrap().children(
                    [
                        (AwaySchedule::Always, i18n::t("Always")),
                        (AwaySchedule::OutsideWindow, i18n::t("Outside hours")),
                        (AwaySchedule::InsideWindow, i18n::t("During hours")),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (schedule, label))| {
                        let active = config.away_schedule == schedule;
                        Button::new(ElementId::named_usize("autoreply-away-schedule", index))
                            .small()
                            .when(active, |button| button.primary())
                            .when(!active, |button| button.outline())
                            .label(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.autoreply_panel
                                    .change_config(|config| config.away_schedule = schedule);
                                cx.notify();
                            }))
                    }),
                ),
            )
            .when(config.away_schedule != AwaySchedule::Always, |card| {
                card.child(
                    v_flex()
                        .gap_1()
                        .child(div().text_xs().text_color(muted).child(i18n::t("Hours")))
                        .child(
                            div()
                                .w(px(160. * scale))
                                .child(Input::new(&self.away_hours).small()),
                        ),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(div().text_xs().text_color(muted).child(i18n::t("Cooldown")))
                    .children(
                        AWAY_COOLDOWNS
                            .into_iter()
                            .enumerate()
                            .map(|(index, seconds)| {
                                let active = config.away_cooldown_secs == seconds;
                                Button::new(ElementId::named_usize(
                                    "autoreply-away-cooldown",
                                    index,
                                ))
                                .small()
                                .when(active, |button| button.primary())
                                .when(!active, |button| button.outline())
                                .label(duration_label(seconds))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.autoreply_panel.change_config(|config| {
                                            config.away_cooldown_secs = seconds
                                        });
                                        cx.notify();
                                    },
                                ))
                            }),
                    ),
            )
            .child(Input::new(&self.away_message))
            .child(div().text_xs().text_color(muted).child(i18n::t(
                "You can use {nombre} to greet with the name of the contact.",
            )))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("autoreply-away-save")
                            .primary()
                            .small()
                            .label(i18n::t("Save message"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.autoreply_panel.save_away_message(window, cx);
                            })),
                    )
                    .when(saved, |row| {
                        row.child(div().text_xs().text_color(accent).child(i18n::t("Saved")))
                    }),
            );
        card
    }

    /// La tarjeta de las reglas de preguntas frecuentes.
    #[allow(clippy::too_many_arguments)]
    fn render_rules(
        &self,
        rules: &[AutoReplyRule],
        editing: Option<i64>,
        form_open: bool,
        draft_mode: MatchMode,
        draft_cooldown: i64,
        scale: f32,
        cx: &mut Context<Whatfast>,
    ) -> gpui::Div {
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let card_bg = cx.theme().secondary;
        let count = rules.len().to_string();
        let mut card = v_flex()
            .w_full()
            .gap_2()
            .p(px(12. * scale))
            .rounded_md()
            .border_1()
            .border_color(border)
            .bg(card_bg)
            .child(
                v_flex()
                    .min_w_0()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(i18n::t("FAQ rules")),
                    )
                    .child(div().text_xs().text_color(muted).child(i18n::t_args(
                        "The questions your contacts ask the most. {count} rules.",
                        &[("count", &count)],
                    ))),
            );
        if !form_open {
            card = card.child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(i18n::t("Start from a template")),
                    )
                    .child(h_flex().gap_2().flex_wrap().children(
                        TEMPLATES.iter().enumerate().map(|(index, (name, _, _))| {
                            Button::new(ElementId::named_usize("autoreply-template", index))
                                .outline()
                                .small()
                                .label(i18n::t(name))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.autoreply_panel.apply_template(index);
                                    cx.notify();
                                }))
                        }),
                    )),
            );
        }
        if rules.is_empty() && !form_open {
            card = card.child(
                div()
                    .w_full()
                    .p(px(10. * scale))
                    .rounded_md()
                    .border_1()
                    .border_color(border)
                    .text_sm()
                    .text_color(muted)
                    .child(i18n::t(
                        "No rule yet. Add the first question your contacts ask.",
                    )),
            );
        }
        for (index, rule) in rules.iter().enumerate() {
            card = card.child(self.render_rule(rule, index, rules.len(), editing, scale, cx));
        }
        if form_open {
            card = card.child(self.render_form(draft_mode, draft_cooldown, editing, scale, cx));
        } else {
            card = card.child(
                Button::new("autoreply-rule-new")
                    .outline()
                    .small()
                    .label(i18n::t("Add rule"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.autoreply_panel.start_form(window, cx);
                        cx.notify();
                    })),
            );
        }
        card
    }

    /// Una regla de la lista.
    fn render_rule(
        &self,
        rule: &AutoReplyRule,
        index: usize,
        total: usize,
        editing: Option<i64>,
        scale: f32,
        cx: &mut Context<Whatfast>,
    ) -> gpui::Div {
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let foreground = cx.theme().foreground;
        let accent = cx.theme().accent;
        let background = cx.theme().background;
        let id = rule.id;
        let on = rule.enabled;
        let triggers: Vec<String> = rule
            .trigger_list()
            .into_iter()
            .take(4)
            .map(str::to_owned)
            .collect();
        let mode = match_mode_label(rule.match_mode);
        let name = if rule.name.trim().is_empty() {
            i18n::t("Rule").to_string()
        } else {
            rule.name.clone()
        };
        let preview = short_text(&rule.reply_text, 96);
        let being_edited = editing == Some(id);
        v_flex()
            .w_full()
            .gap_1()
            .p(px(10. * scale))
            .rounded_md()
            .border_1()
            .border_color(if being_edited { accent } else { border })
            .bg(background)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .min_w_0()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(name),
                            )
                            .child(badge(mode, accent, scale)),
                    )
                    .child(
                        Switch::new(ElementId::named_usize("autoreply-rule-switch", index))
                            .checked(on)
                            .on_click(cx.listener(move |this, value, _, cx| {
                                let value = *value;
                                this.autoreply_panel.set_rule_enabled(id, value);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex().gap_1().flex_wrap().children(
                    triggers
                        .into_iter()
                        .map(|trigger| chip(trigger, border, scale)),
                ),
            )
            .child(div().text_xs().text_color(muted).child(preview))
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new(ElementId::named_usize("autoreply-rule-up", index))
                            .ghost()
                            .small()
                            .label("\u{2191}")
                            .disabled(index == 0)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.autoreply_panel.move_rule(id, true);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(ElementId::named_usize("autoreply-rule-down", index))
                            .ghost()
                            .small()
                            .label("\u{2193}")
                            .disabled(index + 1 >= total)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.autoreply_panel.move_rule(id, false);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(ElementId::named_usize("autoreply-rule-edit", index))
                            .outline()
                            .small()
                            .label(i18n::t("Edit"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.autoreply_panel.edit_rule(id, window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(ElementId::named_usize("autoreply-rule-delete", index))
                            .ghost()
                            .small()
                            .label(i18n::t("Delete"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.autoreply_panel.delete_rule(id);
                                cx.notify();
                            })),
                    ),
            )
            .when(!rule.is_ready(), |row| {
                row.child(
                    div()
                        .text_xs()
                        .text_color(foreground)
                        .child(i18n::t("This rule has no triggers or no reply yet.")),
                )
            })
    }

    /// El formulario de una regla.
    fn render_form(
        &self,
        draft_mode: MatchMode,
        draft_cooldown: i64,
        editing: Option<i64>,
        scale: f32,
        cx: &mut Context<Whatfast>,
    ) -> gpui::Div {
        let muted = cx.theme().muted_foreground;
        let label = |text: &'static str, muted: Hsla| div().text_xs().text_color(muted).child(text);
        v_flex()
            .gap_2()
            .p(px(10. * scale))
            .rounded_md()
            .border_1()
            .border_color(cx.theme().accent)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if editing.is_some() {
                        i18n::t("Edit rule")
                    } else {
                        i18n::t("New rule")
                    }),
            )
            .child(label(i18n::t("When a message has"), muted))
            .child(Input::new(&self.trigger).small())
            .child(
                h_flex().gap_2().flex_wrap().children(
                    [
                        (MatchMode::Contains, i18n::t("Contains")),
                        (MatchMode::Exact, i18n::t("Exact")),
                        (MatchMode::StartsWith, i18n::t("Starts with")),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (mode, name))| {
                        let active = draft_mode == mode;
                        Button::new(ElementId::named_usize("autoreply-mode", index))
                            .small()
                            .when(active, |button| button.primary())
                            .when(!active, |button| button.outline())
                            .label(name)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.autoreply_panel.set_draft_mode(mode);
                                cx.notify();
                            }))
                    }),
                ),
            )
            .child(label(i18n::t("Reply with"), muted))
            .child(Input::new(&self.reply))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(label(i18n::t("Cooldown"), muted))
                    .children(
                        RULE_COOLDOWNS
                            .into_iter()
                            .enumerate()
                            .map(|(index, seconds)| {
                                let active = draft_cooldown == seconds;
                                Button::new(ElementId::named_usize(
                                    "autoreply-rule-cooldown",
                                    index,
                                ))
                                .small()
                                .when(active, |button| button.primary())
                                .when(!active, |button| button.outline())
                                .label(duration_label(seconds))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.autoreply_panel.set_draft_cooldown(seconds);
                                        cx.notify();
                                    },
                                ))
                            }),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("autoreply-rule-save")
                            .primary()
                            .small()
                            .label(if editing.is_some() {
                                i18n::t("Save rule")
                            } else {
                                i18n::t("Add rule")
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.autoreply_panel.submit_form(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("autoreply-rule-cancel")
                            .outline()
                            .small()
                            .label(i18n::t("Cancel"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.autoreply_panel.cancel_form(window, cx);
                                cx.notify();
                            })),
                    ),
            )
    }

    /// El probador en vivo: el mismo motor, sin enviar nada.
    fn render_tester(
        &self,
        app: &Whatfast,
        config: &AutoReplyConfig,
        rules: &[AutoReplyRule],
        scale: f32,
        cx: &mut Context<Whatfast>,
    ) -> gpui::Div {
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let danger = cx.theme().danger;
        let card_bg = cx.theme().secondary;
        let probe = self.tester.read(cx).value().to_string();
        let now = now_ms();
        let mut card = v_flex()
            .w_full()
            .gap_2()
            .p(px(12. * scale))
            .rounded_md()
            .border_1()
            .border_color(border)
            .bg(card_bg)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(i18n::t("Test a message")),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(i18n::t("Write a message to see what would happen.")),
            )
            .child(Input::new(&self.tester).small());
        if probe.trim().is_empty() {
            return card;
        }
        match evaluate_message(
            config,
            rules,
            &probe,
            i18n::t("Contact"),
            now,
            local_offset_minutes(now),
        ) {
            Ok(decision) => {
                let (name, text, quote) = match decision {
                    whatfast_auto::AutoReplyDecision::Reply {
                        rule_name,
                        text,
                        quote_reply,
                        ..
                    } => (rule_name, text, quote_reply),
                };
                let name = if name.trim().is_empty() {
                    i18n::t("General message").to_string()
                } else {
                    name
                };
                let theme = app.active_theme();
                let (_, out) = crate::tokens::bubble_colors(&theme);
                let (_, text_color) = crate::tokens::bubble_text_colors(&theme);
                card = card.child(
                    v_flex()
                        .gap_1()
                        .max_w(px(320. * scale))
                        .px(px(10. * scale))
                        .py(px(8. * scale))
                        .rounded_lg()
                        .bg(gpui::Hsla::from(out))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(gpui::Hsla::from(text_color))
                                .child(name),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(gpui::Hsla::from(text_color))
                                .child(text),
                        )
                        .when(quote, |bubble| {
                            bubble.child(
                                div()
                                    .text_xs()
                                    .text_color(gpui::Hsla::from(text_color))
                                    .child(i18n::t("It quotes the message.")),
                            )
                        }),
                );
            }
            Err(reason) => {
                card = card.child(
                    div()
                        .text_xs()
                        .text_color(danger)
                        .child(skip_reason(reason)),
                );
            }
        }
        card
    }
}

impl AutoreplyPanel {
    /// Una fila de interruptor con su etiqueta a la izquierda.
    fn toggle_row(
        &self,
        cx: &mut Context<Whatfast>,
        id: &'static str,
        label: &'static str,
        checked: bool,
        set: fn(&mut AutoReplyConfig, bool),
    ) -> gpui::Div {
        h_flex()
            .justify_between()
            .items_center()
            .gap_3()
            .py_1()
            .pr_4()
            .child(div().flex_1().min_w_0().text_sm().child(label))
            .child(Switch::new(id).checked(checked).on_click(cx.listener(
                move |this, value, _, cx| {
                    let value = *value;
                    this.autoreply_panel
                        .change_config(|config| set(config, value));
                    cx.notify();
                },
            )))
    }

    /// El modo que se esta escribiendo en el formulario.
    fn set_draft_mode(&self, mode: MatchMode) {
        self.state.borrow_mut().draft_mode = mode;
    }

    /// El enfriamiento que se esta escribiendo en el formulario.
    fn set_draft_cooldown(&self, seconds: i64) {
        self.state.borrow_mut().draft_cooldown = seconds;
    }
}

/// Una etiqueta chica de una palabra clave.
fn chip(text: String, border: Hsla, scale: f32) -> gpui::Div {
    div()
        .px(px(6. * scale))
        .py(px(1. * scale))
        .rounded_full()
        .border_1()
        .border_color(border)
        .text_xs()
        .child(text)
}

/// Una etiqueta del modo de comparacion de una regla.
fn badge(text: &'static str, accent: Hsla, scale: f32) -> gpui::Div {
    div()
        .px(px(7. * scale))
        .py(px(1. * scale))
        .rounded_full()
        .bg(accent.opacity(0.14))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(accent)
        .child(text)
}

/// El nombre del modo de comparacion, traducido.
fn match_mode_label(mode: MatchMode) -> &'static str {
    i18n::t(match mode {
        MatchMode::Contains => "Contains",
        MatchMode::Exact => "Exact",
        MatchMode::StartsWith => "Starts with",
    })
}

/// La etiqueta de un enfriamiento: minutos hasta la hora, horas despues.
fn duration_label(seconds: i64) -> String {
    if seconds < 3_600 {
        i18n::t_args("{count} min", &[("count", &(seconds / 60).to_string())])
    } else {
        i18n::t_args("{count} h", &[("count", &(seconds / 3_600).to_string())])
    }
}

/// El nombre de una regla nueva: su primer disparador, recortado.
fn first_trigger(triggers: &str) -> String {
    triggers
        .split([',', '\n'])
        .map(str::trim)
        .find(|trigger| !trigger.is_empty())
        .unwrap_or_default()
        .chars()
        .take(48)
        .collect()
}

/// Un texto en una linea, recortado al largo de la fila.
fn short_text(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let mut cut: String = flat.chars().take(max).collect();
    cut.push('\u{2026}');
    cut
}

/// La razon por la que no habria respuesta, para el probador.
fn skip_reason(reason: AutoReplySkipReason) -> String {
    i18n::t(match reason {
        AutoReplySkipReason::Disabled => "Automatic replies are off.",
        AutoReplySkipReason::EmptyText => "The message has no text to match.",
        AutoReplySkipReason::ScopeExcluded => "This chat is outside the scope of the replies.",
        AutoReplySkipReason::OutsideSchedule => {
            "The general message only goes out at the hours you set."
        }
        AutoReplySkipReason::NoMatch => "No rule matches and there is no general message.",
        AutoReplySkipReason::OnCooldown => "The rule is still in its cooldown for this chat.",
    })
    .to_string()
}

/// The milliseconds since the epoch, the clock the rules keep.
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}
