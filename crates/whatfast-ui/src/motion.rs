//! El movimiento de la app.
//!
//! Una entrada corta y la misma curva en todos lados: un panel flotante
//! aparece con un golpe y se asienta en vez de saltar de la nada. El
//! movimiento toca solo opacidad y unos pocos pixeles, que es lo que GPUI
//! repinta sin reacomodar el resto de la ventana.
//!
//! La puerta es la frecuencia: un menu que se abre cientos de veces por dia
//! entra en 120 ms y 3 px; un dialogo, que aparece cada tanto, en 180 ms.

use std::time::Duration;

use gpui::{Animation, AnimationExt, ElementId, px};

/// La curva que ya usan los adjuntos y las pestañas: arranca rapido y frena
/// suave. `ease-in` se siente lento justo en el momento que el usuario mira.
pub(crate) fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

/// Cuanto dura el golpe de un panel que aparece todos los dias.
pub(crate) const QUICK_MS: u64 = 120;

/// Cuanto dura la entrada de un dialogo.
pub(crate) const DIALOG_MS: u64 = 180;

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
        Animation::new(Duration::from_millis(duration_ms)).with_easing(ease_out),
        move |element, progress| element.opacity(progress).mt(px(from * (progress - 1.0))),
    )
}
