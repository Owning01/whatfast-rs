//! Respuestas automaticas: que contesta un mensaje, cuando, y como lo dice.
//!
//! Dos clases de respuesta viven aca. Las reglas de preguntas frecuentes
//! comparan el mensaje con sus disparadores y contestan con su texto; el
//! mensaje general de ausencia contesta los mensajes que ninguna regla tomo,
//! dentro de las horas que el usuario eligio. El evaluador es puro: recibe la
//! configuracion y las reglas y devuelve una decision, y nada de este archivo
//! toca la base, la red ni la sesion.
//!
//! El ritmo y el techo de las respuestas son del que llama: `AutoReplyDecision`
//! lleva la espera antes del envio, y el enfriamiento de cada regla se reclama
//! en la tabla de `autoreply_log` antes de que el mensaje salga, asi dos
//! backends no pueden contestar el mismo mensaje.

use std::fmt;

use crate::grant::Window;

/// A quien contesta el servicio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoReplyScope {
    /// Solo las conversaciones privadas.
    Direct,
    /// Todas, grupos incluidos.
    All,
    /// Solo los chats que el usuario eligio.
    Chosen,
}

impl AutoReplyScope {
    /// El nombre que guarda la tabla.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::All => "all",
            Self::Chosen => "chosen",
        }
    }

    /// El alcance de un nombre guardado.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "direct" => Some(Self::Direct),
            "all" => Some(Self::All),
            "chosen" => Some(Self::Chosen),
            _ => None,
        }
    }
}

impl fmt::Display for AutoReplyScope {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Cuando contesta el mensaje de ausencia, respecto de la ventana de horas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AwaySchedule {
    /// A toda hora.
    Always,
    /// Solo fuera de la ventana: la ausencia del horario de trabajo.
    OutsideWindow,
    /// Solo dentro de la ventana: el horario de atencion.
    InsideWindow,
}

impl AwaySchedule {
    /// El nombre que guarda la tabla.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Always => "always",
            Self::OutsideWindow => "outside_window",
            Self::InsideWindow => "inside_window",
        }
    }

    /// El horario de un nombre guardado.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "always" => Some(Self::Always),
            "outside_window" => Some(Self::OutsideWindow),
            "inside_window" => Some(Self::InsideWindow),
            _ => None,
        }
    }
}

impl fmt::Display for AwaySchedule {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Como se compara un disparador con el mensaje.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MatchMode {
    /// El disparador aparece en cualquier parte del mensaje.
    #[default]
    Contains,
    /// El mensaje es el disparador, entero.
    Exact,
    /// El mensaje empieza con el disparador.
    StartsWith,
}

impl MatchMode {
    /// El nombre que guarda la tabla.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Contains => "contains",
            Self::Exact => "exact",
            Self::StartsWith => "starts_with",
        }
    }

    /// El modo de un nombre guardado.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "contains" => Some(Self::Contains),
            "exact" => Some(Self::Exact),
            "starts_with" => Some(Self::StartsWith),
            _ => None,
        }
    }
}

impl fmt::Display for MatchMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// La configuracion general del servicio: una sola fila del perfil.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoReplyConfig {
    /// Si el servicio contesta.
    pub enabled: bool,
    /// A que chats contesta.
    pub scope: AutoReplyScope,
    /// Los chats de `AutoReplyScope::Chosen`.
    pub chosen_chats: Vec<String>,
    /// Si salta las conversaciones archivadas.
    pub skip_archived: bool,
    /// Si salta las conversaciones silenciadas.
    pub skip_muted: bool,
    /// Si el mensaje general de ausencia esta encendido.
    pub away_enabled: bool,
    /// El texto del mensaje general. Acepta `{nombre}`.
    pub away_message: String,
    /// Cuando sale el mensaje general.
    pub away_schedule: AwaySchedule,
    /// La ventana de horas del mensaje general, `HH:MM-HH:MM`.
    pub away_window: String,
    /// Cuanto espera entre dos mensajes generales al mismo chat.
    pub away_cooldown_secs: i64,
    /// La pausa natural antes de cada respuesta, en segundos.
    pub delay_secs: u8,
    /// Si la respuesta cita el mensaje que la disparo.
    pub quote_reply: bool,
}

impl Default for AutoReplyConfig {
    /// Apagado, solo privados, con las horas de oficina y una pausa de dos
    /// segundos: lo que un usuario que no toca nada espera de fabrica.
    fn default() -> Self {
        Self {
            enabled: false,
            scope: AutoReplyScope::Direct,
            chosen_chats: Vec::new(),
            skip_archived: true,
            skip_muted: true,
            away_enabled: false,
            away_message: String::new(),
            away_schedule: AwaySchedule::Always,
            away_window: "09:00-18:00".to_owned(),
            away_cooldown_secs: 21_600,
            delay_secs: 2,
            quote_reply: true,
        }
    }
}

impl AutoReplyConfig {
    /// La ventana de horas del mensaje general, cuando el texto se puede leer.
    pub fn away_hours(&self) -> Option<Window> {
        Window::parse(&self.away_window)
    }

    /// Si el mensaje general esta encendido y tiene texto.
    pub fn away_ready(&self) -> bool {
        self.away_enabled && !self.away_message.trim().is_empty()
    }
}

/// Una regla de preguntas frecuentes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutoReplyRule {
    /// La fila, `0` antes de insertarse.
    pub id: i64,
    /// Si la regla contesta.
    pub enabled: bool,
    /// El orden de la lista: menor primero.
    pub priority: i64,
    /// El nombre que el usuario le puso.
    pub name: String,
    /// Las palabras o frases que la disparan, separadas por coma o salto de
    /// linea.
    pub triggers: String,
    /// Como se compara cada disparador.
    pub match_mode: MatchMode,
    /// Lo que contesta.
    pub reply_text: String,
    /// Cuanto espera entre dos respuestas de la regla al mismo chat.
    pub cooldown_secs: i64,
    /// Cuando se creo.
    pub created_ms: i64,
}

impl AutoReplyRule {
    /// Los disparadores de la regla, sin los vacios.
    pub fn trigger_list(&self) -> Vec<&str> {
        self.triggers
            .split([',', '\n'])
            .map(str::trim)
            .filter(|trigger| !trigger.is_empty())
            .collect()
    }

    /// Si la regla es util: necesita al menos un disparador y un texto.
    pub fn is_ready(&self) -> bool {
        !self.trigger_list().is_empty() && !self.reply_text.trim().is_empty()
    }
}

/// Lo que el servicio decidio.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutoReplyDecision {
    /// Sale este texto.
    Reply {
        /// `away` para el mensaje general, `rule:<id>` para una regla.
        rule_key: String,
        /// El nombre de la regla, vacio en el mensaje general.
        rule_name: String,
        /// El texto, con `{nombre}` ya reemplazado.
        text: String,
        /// Si conviene citar el mensaje que la disparo.
        quote_reply: bool,
        /// La pausa natural antes del envio, en segundos.
        delay_secs: u8,
    },
}

impl AutoReplyDecision {
    /// La clave de la respuesta: `away` o `rule:<id>`.
    pub fn rule_key(&self) -> &str {
        match self {
            Self::Reply { rule_key, .. } => rule_key,
        }
    }
}

/// Por que no hubo respuesta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoReplySkipReason {
    /// El servicio esta apagado.
    Disabled,
    /// El mensaje no tiene texto que comparar.
    EmptyText,
    /// El chat no entra en el alcance elegido.
    ScopeExcluded,
    /// El mensaje general no corresponde a esta hora.
    OutsideSchedule,
    /// Ninguna regla coincide y no hay mensaje general.
    NoMatch,
    /// La ultima respuesta todavia esta en su enfriamiento.
    OnCooldown,
}

impl AutoReplySkipReason {
    /// El nombre para el registro.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::EmptyText => "empty_text",
            Self::ScopeExcluded => "scope_excluded",
            Self::OutsideSchedule => "outside_schedule",
            Self::NoMatch => "no_match",
            Self::OnCooldown => "on_cooldown",
        }
    }
}

impl fmt::Display for AutoReplySkipReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// El texto como se compara: minusculas, sin tildes, sin espacios de mas.
///
/// Los disparadores y el mensaje pasan por aca, asi `"¿Cuanto sale?"` coincide
/// con `"cuanto sale"` aunque el usuario escriba acentos o no.
pub fn normalize_for_match(input: &str) -> String {
    let lowered = input.to_lowercase();
    let mut out = String::with_capacity(lowered.len());
    let mut pending_space = false;
    for character in lowered.chars() {
        if character.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(fold_diacritic(character));
    }
    out
}

/// La letra sin su tilde o su diacritico.
fn fold_diacritic(character: char) -> char {
    match character {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'é' | 'è' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
        'í' | 'ì' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
        'ú' | 'ù' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ý' | 'ÿ' => 'y',
        'ś' | 'ŝ' | 'ş' | 'š' => 's',
        'ź' | 'ż' | 'ž' => 'z',
        'ł' => 'l',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
        'ŕ' | 'ř' => 'r',
        'ţ' | 'ť' => 't',
        'ď' | 'đ' => 'd',
        other => other,
    }
}

/// La sustitucion del nombre en el texto de una respuesta.
///
/// `{nombre}` y `{name}` son el mismo marcador. Sin nombre el marcador
/// desaparece sin dejar un hueco de espacios.
fn fill_name(text: &str, sender_name: &str) -> String {
    let name = sender_name.trim();
    let filled = text.replace("{nombre}", name).replace("{name}", name);
    let mut out = String::with_capacity(filled.len());
    let mut pending_space = false;
    for character in filled.chars() {
        if character.is_whitespace() {
            if character == '\n' {
                out.push('\n');
                pending_space = false;
            } else {
                pending_space = !out.is_empty();
            }
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(character);
    }
    out.trim().to_owned()
}

/// Decide si un mensaje se contesta, y con que.
///
/// Las reglas habilitadas se recorren por `priority` y despues por `id`. Si
/// ninguna coincide, el mensaje general de ausencia es la ultima palabra,
/// siempre que la hora local -la del perfil, con su `offset_minutes`- caiga en
/// el horario que eligio el usuario.
pub fn evaluate_message(
    cfg: &AutoReplyConfig,
    rules: &[AutoReplyRule],
    text: &str,
    sender_name: &str,
    now_ms: i64,
    offset_minutes: i32,
) -> Result<AutoReplyDecision, AutoReplySkipReason> {
    if !cfg.enabled {
        return Err(AutoReplySkipReason::Disabled);
    }
    let message = normalize_for_match(text);
    if message.is_empty() {
        return Err(AutoReplySkipReason::EmptyText);
    }
    let mut ordered: Vec<&AutoReplyRule> = rules.iter().filter(|rule| rule.enabled).collect();
    ordered.sort_by_key(|rule| (rule.priority, rule.id));
    let mut matched_without_text = false;
    for rule in ordered {
        let hit = rule.trigger_list().into_iter().any(|trigger| {
            let trigger = normalize_for_match(trigger);
            !trigger.is_empty() && matches_trigger(&message, &trigger, rule.match_mode)
        });
        if !hit {
            continue;
        }
        let reply = fill_name(&rule.reply_text, sender_name);
        if reply.is_empty() {
            matched_without_text = true;
            continue;
        }
        return Ok(AutoReplyDecision::Reply {
            rule_key: format!("rule:{}", rule.id),
            rule_name: rule.name.clone(),
            text: reply,
            quote_reply: cfg.quote_reply,
            delay_secs: cfg.delay_secs.clamp(1, 10),
        });
    }
    if cfg.away_ready() {
        if !away_active(cfg, now_ms, offset_minutes) {
            return Err(AutoReplySkipReason::OutsideSchedule);
        }
        let reply = fill_name(&cfg.away_message, sender_name);
        if reply.is_empty() {
            return Err(AutoReplySkipReason::EmptyText);
        }
        return Ok(AutoReplyDecision::Reply {
            rule_key: "away".to_owned(),
            rule_name: String::new(),
            text: reply,
            quote_reply: cfg.quote_reply,
            delay_secs: cfg.delay_secs.clamp(1, 10),
        });
    }
    if matched_without_text {
        return Err(AutoReplySkipReason::EmptyText);
    }
    Err(AutoReplySkipReason::NoMatch)
}

/// Si el mensaje general corresponde a esta hora.
fn away_active(cfg: &AutoReplyConfig, now_ms: i64, offset_minutes: i32) -> bool {
    if cfg.away_schedule == AwaySchedule::Always {
        return true;
    }
    let Some(window) = cfg.away_hours() else {
        // Un horario que no se puede leer no abre ni cierra la puerta: el
        // mensaje sale, que es lo que el usuario encendio.
        return true;
    };
    let local = now_ms + i64::from(offset_minutes) * 60_000;
    let minute_of_day = (local.rem_euclid(86_400_000) / 60_000) as u16;
    let inside = window.contains(minute_of_day);
    match cfg.away_schedule {
        AwaySchedule::Always => true,
        AwaySchedule::OutsideWindow => !inside,
        AwaySchedule::InsideWindow => inside,
    }
}

/// La comparacion de un disparador ya normalizado con el mensaje normalizado.
fn matches_trigger(message: &str, trigger: &str, mode: MatchMode) -> bool {
    match mode {
        MatchMode::Contains => message.contains(trigger),
        MatchMode::Exact => message == trigger,
        MatchMode::StartsWith => message.starts_with(trigger),
    }
}
