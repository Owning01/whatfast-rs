//! The native GPUI user interface of Whatfast.
//!
//! This crate replaces the SolidJS webview of the previous client. It is
//! the destination of the batches B-U1..B-U8 of the migration plan
//! (`PLAN.md`).
//!
//! Layer rules (see `RULEBOOK.md`):
//! - no webview, no DOM, no browser engine: GPUI paints directly
//! - the domain rules live in `whatfast-core`, the wire contract in
//!   `whatfast-protocol` and the data model in `whatfast-model`: this crate
//!   only renders and dispatches
//! - the linked-device credentials never enter this process: they live in
//!   the Go sidecar and only the RPC results reach here
//!
//! The modules:
//! - `app`: the state of the application and the actions that change it
//! - `rpc`: the lifecycle of the requests towards the sidecar
//! - `render`: the drawing of every panel
//! - `attachments`: the card of a file that comes with a message
//! - `composer_attachments`: the pictures that wait for the send button
//! - `emoji_recent`: the emojis that the user used lately
//! - `helpers`: the free functions used by the drawing
//! - `icons`: the icon set of the web client
//! - `instance`: the wake request of a second launch, over the lock of
//!   `whatfast-platform`
//! - `media_editor`: the crop and the rotation of a picture
//! - `members`: the panel of the members of a group
//! - `message_actions`: the menu of a message, the forward, the poll and
//!   the clip of the composer
//! - `navrail`: the column of icons at the left
//! - `newsletters`: the panel of the channels
//! - `quick_ask`: the fast mode of the chat, a question to an agent
//! - `automations_panel`: the tasks of the timer, under the drafts
//! - `statuses`: the strip of the states of the contacts
//! - `stickers`: the tray of the stickers
//! - `tabs`: the strip of open chats
//! - `text`: the pure helpers of the text of a message
//! - `tokens`: the theme tokens and the scale of the interface
//! - `ubicaciones`: the card of a place and the card of a contact
//!
//! The modules of the system (`app_lock`, `clipboard_image`, `deeplink`,
//! `local_time`, `notifications`, `update`), the capture (`call_audio`,
//! `call_video`, `recording`) and the assets (`wallpapers`) live in their own
//! crates, without GPUI.

// Whatfast is a window, not a console program: with the `windows` subsystem
// the executable does not open a black terminal behind the interface when it
// is started from the desktop, from the Start menu or from the installer.
#![cfg_attr(windows, windows_subsystem = "windows")]

// Los buffers pequenos y efimeros (Protobuf, imagenes, audio) pasan por
// mimalloc: menos contencion entre el hilo de UI, el del video y los workers.
#[global_allocator]
static GLOBAL_ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

use gpui::{AppContext as _, KeyBinding, WindowBounds, WindowOptions, px, size};
use gpui_component::Root;
// The system pieces, the capture and the assets live in their own crates. The
// modules keep their name at the root, so the call sites of the window did not
// have to change.
use whatfast_media::{call_audio, call_video, recording};
use whatfast_platform::{app_lock, clipboard_image, deeplink, local_time, notifications, update};

mod agents_panel;
mod app;
mod attachments;
mod audio;
mod automations_panel;
mod autoreply_panel;
mod call_view;
mod calllog;
mod chat_drafts;
mod command_palette;
mod composer_attachments;
mod composer_drafts;
mod contacts;
mod dev_stats;
mod document;
mod emoji_font;
mod emoji_recent;
mod export;
mod gif_tray;
mod harness_logos;
mod helpers;
mod icons;
mod image_cache;
mod instance;
mod media_editor;
mod media_overlays;
mod members;
mod message_actions;
mod mini_player;
mod motion;
mod navrail;
mod newsletters;
mod profiles;
mod quick_ask;
mod render;
mod rpc;
mod scrollbar;
mod shortcuts_help;
mod sounds;
mod spellcheck;
mod status_seen;
mod statuses;
mod stickers;
mod tabs;
mod text;
mod tokens;
mod translate;
mod tray;
mod ubicaciones;
mod video;

use app::Whatfast;

fn main() {
    // La cuenta (`--profile`) se lee antes que todo: la carpeta de los
    // ajustes, la base y el lock del perfil dependen de ella.
    profiles::apply_arguments();
    dev_stats::record_boot_start();
    // The same executable is the MCP server of the agents: `whatfast mcp
    // --agent <id>` runs before any window exists and before the instance
    // lock, because an agent works while the application is open.
    let mut arguments = std::env::args().skip(1);
    if arguments.next().as_deref() == Some("mcp") {
        #[cfg(feature = "mcp")]
        std::process::exit(whatfast_mcp::run(arguments.collect::<Vec<_>>()));
        #[cfg(not(feature = "mcp"))]
        {
            eprintln!(
                "This build of Whatfast has no MCP server: compile it with the `mcp` feature."
            );
            std::process::exit(1);
        }
    }
    // An update of a previous run left the old executables beside the new
    // ones, and the copy that was waiting for the restart is not needed: the
    // profile of this run shows `ready.json` when it still is.
    update::cleanup();
    // El enlace con el que el sistema abrio la aplicacion (`whatsapp://`).
    let startup_link = deeplink::url_from_args();
    // One instance only: two sidecars with the same device session would
    // confuse the server and could invalidate the session of the phone.
    let Some(_lock) = instance::InstanceLock::acquire(&whatfast_model::paths::data_dir()) else {
        // El enlace de esta apertura es de la instancia que ya corre: se deja
        // en el perfil y el barrido de ella lo abre.
        if let Some(link) = startup_link.as_deref() {
            deeplink::queue(link);
        }
        // The window of the other instance may be hidden in the tray: this
        // launch is the request to show it.
        instance::show_running_instance();
        std::process::exit(1);
    };
    // El esquema `whatsapp://` apunta al ejecutable de esta corrida: el
    // registro se reescribe solo cuando el comando guardado es otro.
    deeplink::register_scheme();
    if let Some(link) = startup_link.as_deref() {
        deeplink::remember_startup(link);
    }
    // The source of the assets is the one of `gpui_component` plus the icons
    // of Whatfast: without it the icons of the app are not painted.
    gpui_platform::application()
        .with_assets(crate::icons::WhatfastAssets::new())
        .run(|cx| {
            // Los emojis de WhatsApp son los de Google: la fuente viaja con
            // la aplicacion y entra en el sistema de texto antes de la
            // primera ventana.
            emoji_font::install(cx);
            dev_stats::record_emoji_font_ready();
            gpui_component::init(cx);
            cx.bind_keys([
                KeyBinding::new("ctrl-tab", app::CycleRecentChat, None),
                KeyBinding::new("ctrl-shift-tab", app::CycleRecentChatReverse, None),
                // Las tres vistas que no son conversaciones: los estados, los
                // canales y los archivados.
                KeyBinding::new("ctrl-shift-s", app::ToggleStates, None),
                KeyBinding::new("ctrl-shift-n", app::ToggleChannels, None),
                KeyBinding::new("ctrl-shift-a", app::ToggleAgents, None),
                KeyBinding::new("ctrl-shift-h", app::ToggleArchived, None),
                // Accesibilidad de teclado y atajos de navegacion:
                KeyBinding::new("ctrl-f", app::FocusSearch, None),
                KeyBinding::new("cmd-f", app::FocusSearch, None),
                // El modo rapido del chat: una pregunta sobre la conversacion
                // abierta, con la respuesta en el cuadro de escribir.
                KeyBinding::new("ctrl-shift-q", app::OpenQuickAsk, None),
                KeyBinding::new("escape", app::EscapeAction, None),
                KeyBinding::new("ctrl-down", app::ScrollToBottomAction, None),
                KeyBinding::new("end", app::ScrollToBottomAction, None),
                KeyBinding::new("ctrl-up", app::ScrollToTopAction, None),
                KeyBinding::new("home", app::ScrollToTopAction, None),
                KeyBinding::new("pageup", app::PageUpMessages, None),
                KeyBinding::new("pagedown", app::PageDownMessages, None),
                KeyBinding::new("alt-up", app::SelectPreviousChat, None),
                KeyBinding::new("alt-down", app::SelectNextChat, None),
                KeyBinding::new("ctrl-,", app::OpenSettingsAction, None),
                KeyBinding::new("cmd-,", app::OpenSettingsAction, None),
                KeyBinding::new("ctrl-shift-d", app::OpenDevStats, None),
                KeyBinding::new("ctrl-k", app::OpenCommandPalette, None),
                KeyBinding::new("cmd-k", app::OpenCommandPalette, None),
                KeyBinding::new("ctrl-l", app::LockAppAction, None),
                KeyBinding::new("cmd-l", app::LockAppAction, None),
                KeyBinding::new("f6", app::CyclePaneFocus, None),
                KeyBinding::new("shift-f6", app::CyclePaneFocusReverse, None),
                KeyBinding::new("ctrl-e", app::FocusComposerAction, None),
                KeyBinding::new("cmd-e", app::FocusComposerAction, None),
                KeyBinding::new("ctrl-=", app::ZoomInAction, None),
                KeyBinding::new("ctrl-+", app::ZoomInAction, None),
                KeyBinding::new("cmd-=", app::ZoomInAction, None),
                KeyBinding::new("ctrl--", app::ZoomOutAction, None),
                KeyBinding::new("cmd--", app::ZoomOutAction, None),
                KeyBinding::new("ctrl-0", app::ZoomResetAction, None),
                KeyBinding::new("cmd-0", app::ZoomResetAction, None),
                KeyBinding::new("ctrl-/", app::ToggleShortcutsHelp, None),
                KeyBinding::new("cmd-/", app::ToggleShortcutsHelp, None),
                KeyBinding::new("f1", app::ToggleShortcutsHelp, None),
            ]);
            // The theme of Whatfast goes over the one of `gpui_component`: the
            // mode comes first, because `Theme::change` rewrites every color from
            // the configuration of the mode. The profile chooses the theme and
            // the language before the window exists, so the first frame is
            // already in the language and the colors of the user.
            let settings = whatfast_model::settings::load();
            let scale = tokens::normalized_ui_scale(settings.ui_scale);
            let custom: Vec<whatfast_core::theme::Theme> = settings
                .custom_themes
                .iter()
                .filter_map(whatfast_core::theme::normalize_theme)
                .collect();
            let theme = tokens::theme_by_id(&settings.theme_id, &custom);
            gpui_component::Theme::change(
                if theme.appearance == whatfast_core::theme::ThemeAppearance::Light {
                    gpui_component::ThemeMode::Light
                } else {
                    gpui_component::ThemeMode::Dark
                },
                None,
                cx,
            );
            tokens::apply_theme(&theme, scale, cx);
            tokens::apply_accessibility_colors(
                settings.high_contrast,
                theme.appearance != whatfast_core::theme::ThemeAppearance::Light,
                cx,
            );
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(size(px(1180.), px(760.)), cx)),
                window_min_size: Some(size(px(480.), px(560.))),
                ..Default::default()
            };
            cx.spawn(async move |cx| {
                let opened = cx.open_window(options, |window, cx| {
                    // The title is what the taskbar and Alt-Tab show: without
                    // it the window of the app has no name in the system.
                    window.set_window_title(&profiles::window_title());
                    let app = cx.new(|cx| Whatfast::new(window, cx));
                    dev_stats::record_window_ready();
                    // Fallback for when focus is lost or points at an unmounted
                    // element: in that state the root div is off the dispatch path
                    // and its on_action handlers never run, so also handle the
                    // switcher actions globally. When the root handlers do run
                    // they stop propagation, which keeps these from firing twice.
                    let window_handle = window.window_handle();
                    let weak = app.downgrade();
                    cx.on_action(move |_: &app::CycleRecentChat, cx| {
                        Whatfast::cycle_recent_chat_from_global(&weak, window_handle, false, cx);
                    });
                    let weak = app.downgrade();
                    cx.on_action(move |_: &app::CycleRecentChatReverse, cx| {
                        Whatfast::cycle_recent_chat_from_global(&weak, window_handle, true, cx);
                    });
                    cx.new(|cx| Root::new(app, window, cx))
                });
                if opened.is_err() {
                    // There is no window to show the error in, so the process has
                    // to say it in the only place that is left.
                    warn("Whatfast could not open its window.");
                    std::process::exit(1);
                }
            })
            .detach();
        });
}

/// Says a message that happens before there is a window to show it in.
///
/// The executable of Windows has no console (`windows_subsystem`), so the
/// message goes in a dialog of the system.
fn warn(message: &str) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MessageBoxW};
        let titulo: Vec<u16> = "Whatfast".encode_utf16().chain(Some(0)).collect();
        let texto: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
        // SAFETY: the two strings are vectors of `u16` that end in a zero, so
        // the call reads them as the `PCWSTR` that Windows expects.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                texto.as_ptr(),
                titulo.as_ptr(),
                MB_OK | MB_ICONWARNING,
            );
        }
    }
    #[cfg(not(windows))]
    {
        eprintln!("{message}");
    }
}
