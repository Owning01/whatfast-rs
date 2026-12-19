//! El movimiento de la app.
//!
//! Una entrada corta y la misma curva en todos lados: un panel flotante
//! aparece con un golpe y se asienta en vez de saltar de la nada. El
//! movimiento toca solo opacidad y unos pocos pixeles, que es lo que GPUI
//! repinta sin reacomodar el resto de la ventana.
//!
//! La puerta es la frecuencia: un menu que se abre cientos de veces por dia
//! entra en 220 ms y 9 px; un dialogo, que aparece cada tanto, en 320 ms.
//! El desvanecido corre lineal de punta a punta y el recorrido lleva la curva:
//! si la curva se aplica tambien a la opacidad, el elemento llega al 87% en la
//! mitad del tiempo y el ojo no llega a ver que se movio.

use std::time::Duration;

use gpui::{Animation, AnimationExt, ElementId, px};

/// La curva del recorrido: arranca rapido y frena suave. `ease-in` se siente
/// lento justo en el momento que el usuario mira.
pub(crate) fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

/// Cuanto dura el golpe de un panel que aparece todos los dias.
pub(crate) const QUICK_MS: u64 = 220;

/// Cuanto dura la entrada de un dialogo.
pub(crate) const DIALOG_MS: u64 = 320;

/// Cuanto dura el latido de un punto que esta grabando.
pub(crate) const PULSE_MS: u64 = 1200;

/// Un panel que entra: opacidad completa y `from` pixeles de recorrido.
///
/// Con `from` positivo el panel empieza arriba y baja; con negativo empieza
/// abajo y sube, que es lo que hace un aviso anclado al pie. `from = 0` deja
/// solo el desvanecido, para un fondo que oscurece la ventana.
pub(crate) fn enter<E>(
    id: impl Into<ElementId>,
    panel: E,
    from: f32,
    duration_ms: u64,
) -> impl gpui::IntoElement
where
    E: gpui::IntoElement + gpui::Styled + 'static,
{
    panel.with_animation(
        id,
        Animation::new(Duration::from_millis(duration_ms)),
        move |element, progress| {
            let recorrido = ease_out(progress);
            element.opacity(progress).mt(px(from * (recorrido - 1.0)))
        },
    )
}

/// Un panel que llega y rebasa su sitio antes de sentarse.
///
/// GPUI exige que la curva de la animacion devuelva un valor entre 0 y 1, asi
/// que el rebote se calcula sobre el progreso ya suavizado y no en
/// `with_easing`. Con `from` negativo el elemento sube desde abajo, pasa un
/// poco el destino y vuelve: es el golpe de una reaccion nueva o de un badge
/// que cambia.
pub(crate) fn pop<E>(
    id: impl Into<ElementId>,
    panel: E,
    from: f32,
    duration_ms: u64,
) -> impl gpui::IntoElement
where
    E: gpui::IntoElement + gpui::Styled + 'static,
{
    panel.with_animation(
        id,
        Animation::new(Duration::from_millis(duration_ms)),
        move |element, progress| {
            let recorrido = ease_out(progress);
            let rebote = recorrido + 0.35 * (recorrido * std::f32::consts::PI).sin();
            element
                .opacity((progress * 2.0).min(1.0))
                .mt(px(from * (rebote - 1.0)))
        },
    )
}

/// Cuanto dura el golpe electrico de un Zap que aparece o se abre.
pub(crate) const ZAP_BURST_MS: u64 = 280;

/// Cuanto dura el pulso del rayo de un Zap activo.
pub(crate) const ZAP_PULSE_MS: u64 = 1200;

/// Cuanto dura el recorrido al pasar de un Zap a otro en el visor.
pub(crate) const ZAP_SLIDE_MS: u64 = 240;

/// Cuanto dura el destello al enviar un Zap.
pub(crate) const ZAP_FLASH_MS: u64 = 420;

/// La entrada de un Zap: un golpe electrico con rebote corto.
///
/// El rayo y la burbuja entran con un empujon que se pasa un poco de su
/// sitio y vuelve, en menos de 300 ms: se siente la chispa sin esperar.
pub(crate) fn zap_burst<E>(id: impl Into<ElementId>, panel: E, from: f32) -> impl gpui::IntoElement
where
    E: gpui::IntoElement + gpui::Styled + 'static,
{
    panel.with_animation(
        id,
        Animation::new(Duration::from_millis(ZAP_BURST_MS)),
        move |element, progress| {
            let recorrido = ease_out(progress);
            let rebote = recorrido + 0.4 * (recorrido * std::f32::consts::PI).sin();
            element
                .opacity((progress * 2.2).min(1.0))
                .mt(px(from * (rebote - 1.0)))
        },
    )
}

/// Un rayo que chispea mientras el Zap sigue activo.
///
/// Late la opacidad, sin mover nada: el contador de al lado no baila.
pub(crate) fn zap_pulse<E>(id: impl Into<ElementId>, panel: E) -> impl gpui::IntoElement
where
    E: gpui::IntoElement + gpui::Styled + 'static,
{
    panel.with_animation(
        id,
        Animation::new(Duration::from_millis(ZAP_PULSE_MS)).repeat(),
        |element, progress| {
            let chispa = (progress * std::f32::consts::TAU).sin() * 0.5 + 0.5;
            element.opacity(0.62 + 0.38 * chispa)
        },
    )
}

/// El recorrido lateral al pasar de un Zap a otro en el visor.
pub(crate) fn zap_slide<E>(id: impl Into<ElementId>, panel: E, from: f32) -> impl gpui::IntoElement
where
    E: gpui::IntoElement + gpui::Styled + 'static,
{
    panel.with_animation(
        id,
        Animation::new(Duration::from_millis(ZAP_SLIDE_MS)),
        move |element, progress| {
            let recorrido = ease_out(progress);
            element.opacity(progress).ml(px(from * (1.0 - recorrido)))
        },
    )
}

/// El destello del envio: el boton de mandar un Zap prende y se asienta.
pub(crate) fn zap_flash<E>(id: impl Into<ElementId>, panel: E) -> impl gpui::IntoElement
where
    E: gpui::IntoElement + gpui::Styled + 'static,
{
    panel.with_animation(
        id,
        Animation::new(Duration::from_millis(ZAP_FLASH_MS)),
        |element, progress| {
            let pico = (progress * std::f32::consts::PI).sin();
            element.opacity(0.55 + 0.45 * progress).mt(px(-4.0 * pico))
        },
    )
}

/// Un punto que late mientras la Grabacion sigue abierta.
///
/// La animacion se repite: sube y baja la opacidad sin mover nada, para que
/// el texto de al lado no se mueva en cada fotograma.
pub(crate) fn pulse<E>(id: impl Into<ElementId>, panel: E) -> impl gpui::IntoElement
where
    E: gpui::IntoElement + gpui::Styled + 'static,
{
    panel.with_animation(
        id,
        Animation::new(Duration::from_millis(PULSE_MS)).repeat(),
        |element, progress| {
            let onda = (progress * std::f32::consts::TAU).sin() * 0.5 + 0.5;
            element.opacity(0.45 + 0.55 * onda)
        },
    )
}
