//! La medida de las filas del hilo virtual.

use super::*;

impl Whatfast {
    pub(crate) fn measure_message_heights(
        &mut self,
        wrap_width: Pixels,
        font_size: Pixels,
        window: &mut Window,
    ) {
        let width_bucket = (wrap_width / px(8.)).round() as i32;
        if !self.store.message_sizes_need_measurement(width_bucket) {
            return;
        }
        let line_height = window.line_height();
        let mut sizes = Vec::with_capacity(self.store.messages.len());
        for index in 0..self.store.messages.len() {
            let height = if self.store.messages[index].is_zap {
                let message_id = self.store.messages[index].id.clone();
                if let Some(height) = self.store.cached_message_height(&message_id, width_bucket) {
                    height
                } else {
                    let height = f32::from(
                        self.measure_zap_message_height(index, wrap_width, font_size, window),
                    );
                    self.store
                        .cache_message_height(message_id, width_bucket, height);
                    height
                }
            } else if let Some(height) = {
                let message = &self.store.messages[index];
                self.store.cached_message_height(&message.id, width_bucket)
            } {
                height
            } else {
                let (id, text) = {
                    let message = &self.store.messages[index];
                    // El aviso de visualizacion unica tiene su propia medida:
                    // el texto de la fila es solo el adelanto de la lista.
                    let text = if is_view_once_message(message) {
                        String::new()
                    } else if let Some(label) = crate::calllog::bubble_label(message) {
                        label
                    } else if message
                        .content
                        .as_ref()
                        .is_some_and(ubicaciones::is_card_content)
                    {
                        // La tarjeta ya dice el nombre; la vista tampoco lo
                        // repite debajo.
                        String::new()
                    } else {
                        attachments::bubble_text(message).to_string()
                    };
                    // La medida y la vista del texto tienen que cortar los
                    // renglones en el mismo lugar (ver `message_html`): el
                    // tabulador se expande a cuatro espacios y el CR cuenta
                    // como salto de linea.
                    (
                        message.id.clone(),
                        text.replace("\r\n", "\n")
                            .replace('\r', "\n")
                            .replace('\t', "    "),
                    )
                };
                // En multilínea el texto usa el ancho completo y la fila de hora/estado
                // se coloca abajo en un v_flex con .gap_0p5().
                let is_multiline = text.contains('\n') || text.chars().count() > 38;
                // El ancho de `wrap_width` ya es el del texto de la burbuja
                // (vease `conversation_bubble_width` y `render_message`).
                // Medir con el ancho de la burbuja daba una linea de menos en
                // los mensajes que caen justo en el borde, y la fila siguiente
                // se pintaba encima de la ultima linea.
                let text_width = wrap_width;
                let (text_wrap_width, time_row_height) = if text.is_empty() {
                    (wrap_width, px(0.))
                } else if is_multiline {
                    (text_width, px(18. * self.ui_scale))
                } else {
                    let timestamp_ms = self.store.messages[index].timestamp_ms;
                    let label = bubble_time_label(timestamp_ms, local_offset_minutes(timestamp_ms));
                    let ticks = if self.store.messages[index].from_me {
                        px(18. * self.ui_scale)
                    } else {
                        px(0.)
                    };
                    let time_width = bubble_time_width(window, &label, font_size) + ticks;
                    let wrap = (wrap_width - time_width - px(8. * self.ui_scale)).max(px(60.));
                    (wrap, px(0.))
                };
                let text_height = if text.is_empty() {
                    px(0.)
                } else if self.settings.rich_documents
                    && let Some(doc_h) = crate::document::document_height(
                        window,
                        &text,
                        text_wrap_width,
                        font_size,
                        self.ui_scale,
                    )
                {
                    doc_h
                } else {
                    let text_shared: SharedString = text.as_str().into();
                    let run = window.text_style().to_run(text.len());
                    window
                        .text_system()
                        .shape_text(text_shared, font_size, &[run], Some(text_wrap_width), None)
                        .map(|lines| {
                            lines.iter().fold(px(0.), |height, line| {
                                height + line.size(line_height).height
                            })
                        })
                        .unwrap_or(line_height)
                };
                let image_height = match self.store.messages[index].content.as_ref() {
                    Some(proto::message::Content::Image(image)) => {
                        image_render_size(image, self.ui_scale, wrap_width).1
                    }
                    _ => px(0.),
                };
                let link_preview_height = match self.store.messages[index].content.as_ref() {
                    Some(proto::message::Content::Text(text)) if text.link_preview.is_some() => {
                        let preview = text.link_preview.as_ref();
                        let thumbnail =
                            preview.is_some_and(|preview| !preview.jpeg_thumbnail.is_empty());
                        let description =
                            preview.is_some_and(|preview| !preview.description.trim().is_empty());
                        // La tarjeta suma el borde, el relleno, los huecos y
                        // las lineas (titulo, descripcion si hay, dominio).
                        // Medirla de menos corria la fila siguiente encima de
                        // la ultima linea del texto.
                        let card = if description { 82. } else { 62. };
                        px((if thumbnail { 144. } else { 0. } + card) * self.ui_scale)
                    }
                    _ => px(0.),
                };
                // Las opciones de un bot: cada fila trae su texto, la
                // descripcion cuando la tiene, el relleno y el borde.
                let interactive_height = match self.store.messages[index].content.as_ref() {
                    Some(proto::message::Content::Interactive(interactive))
                        if !interactive.options.is_empty() =>
                    {
                        let mut rows = 0.0f32;
                        let mut last_section = String::new();
                        for option in interactive.options.iter() {
                            if !option.section.is_empty() && option.section != last_section {
                                last_section = option.section.clone();
                                rows += 22.;
                            }
                            rows += 36.;
                            if !option.description.is_empty() {
                                rows += 20.;
                            }
                        }
                        // Los huecos entre las filas.
                        rows += 4. * interactive.options.len() as f32;
                        px(rows * self.ui_scale)
                    }
                    _ => px(0.),
                };
                // La fila de fotos de la respuesta de un bot.
                let bot_pictures_height = match self.store.messages[index].content.as_ref() {
                    Some(proto::message::Content::Bot(bot)) if !bot.pictures.is_empty() => {
                        crate::render::bot_pictures_side(
                            bot.pictures.len(),
                            wrap_width,
                            self.ui_scale,
                        )
                    }
                    _ => px(0.),
                };
                let reaction_height = if reaction_counts(&self.store.messages[index]).is_empty() {
                    px(0.)
                } else {
                    px(30. * self.ui_scale)
                };
                let reply_height = if self.store.messages[index].reply_to_message_id.is_empty() {
                    px(0.)
                } else {
                    px(54. * self.ui_scale)
                };
                // Group messages carry a sender name/number line above the body.
                let sender_header_height = if !self.store.messages[index].from_me
                    && self
                        .store
                        .selected_chat()
                        .is_some_and(|chat| chat.kind() == proto::ChatKind::Group)
                {
                    px(22. * self.ui_scale)
                } else {
                    px(0.)
                };
                // The card of the attachment and the cards of the place and of
                // the contacts take room of their own.
                let attachment_height = self.attachment_height(&self.store.messages[index]);
                let card_height = match self.store.messages[index].content.as_ref() {
                    Some(content) if ubicaciones::is_card_content(content) => {
                        px(ubicaciones::card_height(content, self.ui_scale))
                    }
                    _ => px(0.),
                };
                let sticker = match self.store.messages[index].content.as_ref() {
                    Some(proto::message::Content::Image(image)) => image.sticker,
                    _ => false,
                };
                let starts_cluster = self.starts_cluster(index);
                let bubble_vertical_padding = if sticker {
                    px(0.)
                } else if self.density == Density::Compact {
                    px((if starts_cluster { 6. } else { 4. }) * self.ui_scale)
                } else {
                    px((if starts_cluster { 10. } else { 7. }) * self.ui_scale)
                };
                // El aviso y el enlace del mensaje de visualizacion unica se
                // miden como un solo bloque de texto: el circulo del 1 deja
                // su lugar a la izquierda.
                let view_once_height = if is_view_once_message(&self.store.messages[index]) {
                    let notice = if self.store.messages[index].from_me {
                        i18n::t(
                            "You sent a view once message. For added privacy, it can only be opened on your phone.",
                        )
                    } else {
                        i18n::t(
                            "You received a view once message. For added privacy, you can only open it on your phone.",
                        )
                    };
                    let block = format!("{notice}\n{}", i18n::t("More information"));
                    let wrap =
                        px((VIEW_ONCE_WIDTH - VIEW_ONCE_BADGE - 8.) * self.ui_scale).max(px(60.));
                    let shared: SharedString = block.as_str().into();
                    let run = window.text_style().to_run(block.len());
                    let measured = window
                        .text_system()
                        .shape_text(shared, font_size, &[run], Some(wrap), None)
                        .map(|lines| {
                            lines.iter().fold(px(0.), |height, line| {
                                height + line.size(line_height).height
                            })
                        })
                        .unwrap_or(line_height * 3.);
                    measured + px(4. * self.ui_scale)
                } else {
                    px(0.)
                };
                let time_fallback = if text.is_empty()
                    && !sticker
                    && (image_height > px(0.)
                        || attachment_height > px(0.)
                        || view_once_height > px(0.)
                        || card_height > px(0.))
                {
                    px(18. * self.ui_scale)
                } else {
                    px(0.)
                };
                // La burbuja apila sus hijos con un hueco de 4 px entre uno y
                // otro.
                let mut blocks = 0;
                if sender_header_height > px(0.) {
                    blocks += 1;
                }
                if reply_height > px(0.) {
                    blocks += 1;
                }
                if view_once_height > px(0.) {
                    blocks += 1;
                }
                if image_height > px(0.) && !sticker {
                    blocks += 1;
                }
                if link_preview_height > px(0.) {
                    blocks += 1;
                }
                if attachment_height > px(0.) {
                    blocks += 1;
                }
                if card_height > px(0.) {
                    blocks += 1;
                }
                if interactive_height > px(0.) {
                    blocks += 1;
                }
                if bot_pictures_height > px(0.) {
                    blocks += 1;
                }
                if !text.is_empty() || time_fallback > px(0.) {
                    blocks += 1;
                }
                if reaction_height > px(0.) {
                    blocks += 1;
                }
                let children_gap = if blocks > 1 {
                    px(4. * self.ui_scale * (blocks - 1) as f32)
                } else {
                    px(0.)
                };
                let height = text_height
                    + time_row_height
                    + image_height
                    + link_preview_height
                    + attachment_height
                    + card_height
                    + interactive_height
                    + bot_pictures_height
                    + view_once_height
                    + bubble_vertical_padding
                    + time_fallback
                    + reaction_height
                    + reply_height
                    + sender_header_height
                    + children_gap;
                // The model stores the heights as plain numbers: GPUI's
                // `Pixels` is a newtype over the same `f32`.
                let height = f32::from(height);
                self.store.cache_message_height(id, width_bucket, height);
                height
            };
            // The pill of the day is not part of the cached height: the day
            // of a message depends on the message before it, and that one
            // changes when older messages arrive.
            let cluster_extra =
                if index > 0 && self.starts_cluster(index) && !self.starts_a_day(index) {
                    px(CLUSTER_SEPARATOR_GAP * self.ui_scale)
                } else {
                    px(0.)
                };
            let separator_height = if self.starts_a_day(index) {
                let pad = if self.density == Density::Compact {
                    8.
                } else {
                    16.
                };
                px((DAY_SEPARATOR_HEIGHT + pad) * self.ui_scale)
            } else {
                px(0.)
            };
            let bottom_slack = if index + 1 == self.store.messages.len() {
                8. * self.ui_scale
            } else {
                0.
            };
            sizes.push(geom::size(
                geom::px(1.),
                height + f32::from(separator_height) + f32::from(cluster_extra) + bottom_slack,
            ));
        }
        self.store.set_measured_message_sizes(width_bucket, sizes);
    }

    /// Reconstruye la proyeccion de filas y sus tamaños en cada dibujo.
    pub(crate) fn rebuild_display_rows(
        &mut self,
        bubble_width: Pixels,
        wrap_width: Pixels,
        font_size: Pixels,
        window: &mut Window,
    ) {
        let rows = photo_albums(&self.store.messages);
        let width_bucket = (wrap_width / px(8.)).round() as i32;
        let sizes = self.store.message_sizes();
        let scale = self.ui_scale;
        let mut display_sizes = Vec::with_capacity(rows.len());
        for (display_index, row) in rows.iter().enumerate() {
            let first = row.first_message_index();
            let separator_height = if self.starts_a_day(first) {
                let pad = if self.density == Density::Compact {
                    8.
                } else {
                    16.
                };
                px((DAY_SEPARATOR_HEIGHT + pad) * scale)
            } else {
                px(0.)
            };
            let cluster_extra =
                if first > 0 && self.starts_cluster(first) && !self.starts_a_day(first) {
                    px(CLUSTER_SEPARATOR_GAP * scale)
                } else {
                    px(0.)
                };
            let bottom_slack = if display_index + 1 == rows.len() {
                px(8. * scale)
            } else {
                px(0.)
            };
            // `message_sizes` ya trae el separador de dia, el salto de cluster
            // y el margen inferior de cada mensaje suelto: volver a sumarlos
            // duplicaba el espaciado de toda la conversacion. Un album no usa
            // esa medida porque mide su propia burbuja.
            let height = match row {
                ChatDisplayRow::Single(index) => {
                    px(sizes.get(*index).map(|entry| entry.height).unwrap_or(0.))
                }
                ChatDisplayRow::PhotoAlbum { indices } => {
                    // La clave incluye las reacciones y la edicion: el pie de
                    // reacciones cambia el alto y una edicion puede cambiar el
                    // epigrafe. Sin ellos la altura cacheada recortaba la
                    // burbuja hasta el siguiente cambio de ancho.
                    let edited = indices.iter().any(|&index| {
                        self.store
                            .messages
                            .get(index)
                            .is_some_and(|message| message.edited)
                    });
                    let reactions = album_reactions(&self.store.messages, indices);
                    let reaction_signature = reactions
                        .iter()
                        .map(|reaction| (reaction.emoji.as_str(), reaction.count))
                        .collect::<Vec<_>>();
                    let key = format!(
                        "album:{}:{}:{}:{}",
                        self.store.messages[indices[0]].id,
                        indices.len(),
                        u8::from(edited),
                        gpui::hash(&reaction_signature),
                    );
                    let base = if let Some(height) =
                        self.store.cached_message_height(&key, width_bucket)
                    {
                        height
                    } else {
                        let height = f32::from(self.measure_album_height(
                            indices,
                            bubble_width,
                            font_size,
                            window,
                        ));
                        self.store
                            .cache_message_height(key.clone(), width_bucket, height);
                        height
                    };
                    px(base) + separator_height + cluster_extra + bottom_slack
                }
                ChatDisplayRow::ZapPile { .. } => {
                    zap_pile_height(self.ui_scale) + separator_height + cluster_extra + bottom_slack
                }
            };
            display_sizes.push(size(px(1.), height));
        }
        self.display_sizes = Rc::new(display_sizes);
        self.display_rows = rows;
    }
}
