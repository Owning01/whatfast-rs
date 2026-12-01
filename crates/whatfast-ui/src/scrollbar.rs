//! La barra de desplazamiento de las listas y de las areas que se desplazan.
//!
//! GPUI no pinta ninguna barra: `uniform_list`, `v_virtual_list` y
//! `overflow_y_scroll` solo responden a la rueda del raton. Sin rueda, una
//! lista larga no se puede recorrer. La barra de `gpui_component` si se puede
//! arrastrar y acepta un clic para saltar, pero por defecto se esconde; este
//! modulo la deja siempre a la vista, en el borde derecho del area.

use gpui::{AnyElement, IntoElement as _, ParentElement as _, Pixels, Styled as _, div, px};
use gpui_component::scroll::{Scrollbar, ScrollbarHandle, ScrollbarShow};

/// El ancho del carril de la barra.
///
/// Es el mismo ancho que usa `gpui_component` para el area de la barra: si el
/// carril fuera mas angosto, la barra quedaria recortada a la izquierda.
pub(crate) const LANE: Pixels = px(16.);

/// Pinta la barra vertical de `handle`, siempre visible.
///
/// El area que se desplaza tiene que estar dentro de un contenedor
/// `relative()`, porque la barra se apoya en su esquina superior derecha y
/// cubre solo el borde: el contenido de abajo sigue recibiendo el puntero.
pub(crate) fn overlay<H>(id: &'static str, handle: &H) -> AnyElement
where
    H: ScrollbarHandle + Clone + 'static,
{
    // La barra se estira al alto del contenedor: el contenedor tiene que
    // medir lo mismo que el area visible, no mas.
    div()
        .absolute()
        .top_0()
        .right_0()
        .h_full()
        .w(LANE)
        .child(
            Scrollbar::vertical(handle)
                .id(id)
                .scrollbar_show(ScrollbarShow::Always),
        )
        .into_any_element()
}
