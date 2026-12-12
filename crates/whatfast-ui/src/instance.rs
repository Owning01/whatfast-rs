//! El aviso a la instancia que ya corre, y el lock que la mantiene unica.
//!
//! El lock vive en `whatfast-platform`: es trabajo de archivos y de procesos,
//! sin ventana. Aca queda solo la parte que necesita una: el socket Unix que
//! trae adelante la ventana de la instancia que tiene el lock.

/// Lo que el lock de la instancia expone, con el nombre de siempre: las
/// llamadas de la ventana siguen diciendo `instance::...`.
pub(crate) use whatfast_platform::instance::{
    InstanceLock, is_running, release, show_running_instance,
};

/// Starts listening for wake requests from second launches on Unix (Linux X11/Wayland).
#[cfg(unix)]
pub(crate) fn start_wake_listener(window: &gpui::Window, cx: &gpui::App) {
    use std::io::Read as _;
    use std::os::unix::net::UnixListener;

    let socket_path =
        whatfast_model::paths::data_dir().join(whatfast_platform::instance::WAKE_SOCKET);
    let _ = std::fs::remove_file(&socket_path);
    let Ok(listener) = UnixListener::bind(&socket_path) else {
        return;
    };
    let (tx, rx) = async_channel::bounded::<()>(4);
    std::thread::Builder::new()
        .name("whatfast-wake".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let mut buf = [0u8; 8];
                let _ = stream.read(&mut buf);
                let _ = tx.try_send(());
            }
        })
        .ok();

    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        while rx.recv().await.is_ok() {
            let _ = handle.update(cx, |_, window, _| {
                window.activate_window();
            });
        }
    })
    .detach();
}

#[cfg(not(unix))]
pub(crate) fn start_wake_listener(_window: &gpui::Window, _cx: &gpui::App) {}
