//! Cómo se acomodan la barra, el chat, el documento y la columna derecha, y cómo entran
//! y salen de sus bordes.
//!
//! El acomodo solo tiene huecos (con sus divisores): cada lado se pinta aparte, del ancho de
//! su hueco y siempre en el mismo sitio del árbol. Así puede salir resbalando cuando su hueco
//! ya se cerró, sin volver a crearse ni perder el scroll. El chat sí va en el acomodo: toma
//! su ancho final de una vez y se corre hasta ahí (`motion::Glide`).

use super::*;
use crate::motion::{AT_ONCE, Hold, PUSH, glide, settling, stage, whole};

/// La barra plegada en íconos.
const RAIL: f32 = 44.;
const BAR: std::ops::Range<f32> = 220.0..420.0;

/// Lo que se veía en el cuadro anterior, y lo que va saliendo.
#[derive(Default)]
pub(super) struct Rails {
    /// Pestaña del documento a la vista junto al chat, o del que va saliendo.
    doc: Option<usize>,
    /// La pestaña misma si se cerró: vive hasta que termina de salir.
    closed_doc: Option<Tab>,
    doc_width: Option<f32>,
    /// El documento ocupa el lugar de la columna derecha, no va a su lado.
    doc_over: bool,
    /// Barra asomada (flota con sombra), también mientras se recoge.
    peeked: bool,
    /// La tira de íconos sigue debajo de la tarjeta que se despliega.
    strip_under: bool,
    covered: bool,
    card: bool,
    strip: bool,
    chat_side: bool,
}

impl Rails {
    /// Se cerró una pestaña: si era el documento a la vista, se queda para verlo salir.
    pub(super) fn closed(&mut self, tab: Tab) {
        if self.doc == Some(tab.id) {
            self.closed_doc = Some(tab);
        }
    }
}

/// El documento junto al chat, para el centro.
pub(super) struct DocSide {
    /// Tiene hueco: está abierto (saliendo ya no).
    pub open: bool,
    pub width: f32,
    pub max: f32,
    /// La tarjeta, donde vaya en este cuadro.
    pub card: Option<AnyElement>,
    /// Cambia cuando algo se abrió o se cerró alrededor del chat.
    pub key: u8,
}

impl ProjectView {
    pub(super) fn sides(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let saved = state::get(cx);
        let (left, right) = (saved.left_width.unwrap_or(248.).max(BAR.start), saved.right_width.unwrap_or(256.));
        let column_hidden = saved.right_hidden;
        let folded = self.left_collapsed;
        let card = self.right_card_shown(cx);
        let strip = self.right_column_shown(cx) && !card;
        let chat_side = self.has_chat_side();
        let doc = self.visible_doc().filter(|_| chat_side).map(|i| self.tabs[i].id);
        let covered = doc.is_some() && !self.column_beside_doc;

        // Anchos: los que dejó el divisor; si el hueco está cerrado, los guardados.
        let sizes = self.layout.read(cx).sizes().clone();
        let size = |i: usize| sizes.get(i).map(|w| f32::from(*w)).filter(|w| *w > 0.);
        let bar_width = size(0).unwrap_or(left).clamp(BAR.start, BAR.end);
        let taken = if folded { RAIL } else { left };
        let window_width = f32::from(window.viewport_size().width);
        let right_max = right_panel::max_width(window_width, taken);
        let card_width = size(2).unwrap_or(right).min(right_max).max(right_panel::WIDTH.start);
        let beside = match (card, strip) {
            (true, _) => right.min(right_max),
            (_, true) => right_panel::STRIP_SPACE,
            _ => 0.,
        };
        let center = window_width - taken - beside;

        // Por dónde va cada uno. Si el documento tapa o destapa la columna, ella no se mueve;
        // entre plegada y desplegada solo se mueve la tarjeta.
        let last = &self.rails;
        let (uncovered, swapped) = (covered != last.covered, (last.strip && card) || (last.card && strip));
        let doc_pace = if chat_side == last.chat_side { PUSH } else { AT_ONCE };
        let bar_at = stage("bar", !folded || self.left_peek, PUSH, window, cx);
        let doc_at = stage("doc", doc.is_some(), doc_pace, window, cx);
        let card_at = stage("card", card, if uncovered { AT_ONCE } else { PUSH }, window, cx);
        let strip_at = stage("strip", strip, if uncovered || swapped { AT_ONCE } else { PUSH }, window, cx);
        let key = u8::from(folded) | u8::from(doc.is_some()) << 1 | u8::from(card) << 2 | u8::from(strip) << 3;
        let moving = settling("sides", key | u8::from(self.left_peek) << 4, window, cx);

        let split = self.center_split.read(cx).sizes().get(1).map(|w| f32::from(*w)).filter(|w| *w > 0.);
        let rails = &mut self.rails;
        let doc_max = (center - right_panel::CHAT_MIN).max(DOC_MIN);
        if doc.is_some() {
            let width = split.or(rails.doc_width).unwrap_or(center / 2.).clamp(DOC_MIN, doc_max);
            (rails.doc, rails.closed_doc, rails.doc_width, rails.doc_over) = (doc, None, Some(width), covered);
        } else if !doc_at.shown() {
            (rails.doc, rails.closed_doc) = (None, None);
        }
        rails.strip_under = strip || (rails.strip_under && card && card_at.moving);
        rails.peeked = self.left_peek || (rails.peeked && folded && bar_at.moving);
        (rails.covered, rails.card, rails.strip, rails.chat_side) = (covered, card, strip, chat_side);
        let (doc_over, strip_under, peeked) = (rails.doc_over, rails.strip_under, rails.peeked);
        let doc_width = rails.doc_width.unwrap_or(DOC_MIN);

        // ── Documento: resbala desde la derecha, por encima de la columna si ocupa su lugar.
        let rails = &self.rails;
        let doc_tab = rails.closed_doc.as_ref().or_else(|| self.tabs.iter().find(|t| Some(t.id) == rails.doc));
        let doc_card = doc_tab.filter(|_| doc_at.shown()).map(|tab| {
            // Al salir, la columna ya recuperó su hueco: el documento sigue pegado a la ventana.
            let edge = if doc.is_none() && doc_over { -beside } else { 0. };
            let card = div()
                .absolute()
                .top_0()
                .bottom_0()
                .right(whole(edge - doc_width * (1. - doc_at.t), window))
                .w(px(doc_width))
                .child(self.doc_pane(tab, cx))
                .children(doc_at.shield());
            glide("doc-side", u8::from(doc_over), Hold::Left, card).beside(!doc_over).into_any_element()
        });

        // ── Columna derecha: la tarjeta sale entera por la derecha y destapa la tira.
        let under_doc = covered && doc_at.moving && !column_hidden;
        let folded_right = self.right_folded(cx);
        let mut column: Vec<AnyElement> = Vec::new();
        if strip_at.shown() || strip_under || (under_doc && folded_right) {
            let out = if strip_at.moving { right_panel::STRIP_SPACE * (1. - strip_at.t) } else { 0. };
            column.push(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(whole(-out, window))
                    .child(self.right_strip(cx))
                    .children(strip_at.shield())
                    .into_any_element(),
            );
        }
        if card_at.shown() || (under_doc && !folded_right) {
            let out = if card_at.moving { card_width * (1. - card_at.t) } else { 0. };
            column.push(
                div()
                    .id("right-side")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(whole(-out, window))
                    .w(px(card_width))
                    .child(self.right_panel(window, cx))
                    .children(card_at.shield())
                    .into_any_element(),
            );
        }

        // ── Barra: sale del borde izquierdo, por encima de los íconos. Asomada es la misma.
        let bar = bar_at.shown().then(|| {
            div()
                .id("sidebar")
                .absolute()
                .top_0()
                .bottom_0()
                .left(whole(-bar_width * (1. - bar_at.t), window))
                .w(px(bar_width))
                .when(folded, |d| d.occlude())
                .when(peeked, |d| d.shadow_lg())
                .when(folded && self.left_peek, |d| {
                    d.on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        // Con un menú suyo abierto no se pliega (el menú sale fuera de la barra).
                        if !*hovered
                            && !this.new_session_menu
                            && this.new_session_line.is_none()
                            && !this.session_filter_menu
                            && this.row_menu.is_none()
                        {
                            this.left_peek = false;
                            this.rail_hovered = false;
                            cx.notify();
                        }
                    }))
                })
                .child(self.left_sidebar(cx))
                .children(bar_at.shield())
                .into_any_element()
        });

        // En reposo van debajo, para que el divisor quede encima; mientras algo se mueve van
        // arriba, porque el chat se pinta corrido y pasaría sobre ellos.
        let doc_moves_over = doc_at.moving && doc_over;
        if doc_at.leaving() && !doc_over {
            // Sale por debajo de la columna: un lienzo, que es una ventana nativa, la taparía.
            crate::webview::cover();
        }
        let (column_below, column_above) = if moving && !doc_moves_over { (Vec::new(), column) } else { (column, Vec::new()) };
        let (bar_below, bar_above) = if moving || folded { (None, bar) } else { (bar, None) };

        let doc = DocSide { open: doc.is_some(), width: doc_width, max: doc_max, card: doc_card, key };
        let center = self.center(doc, cx);
        // Un solo acomodo para todo: al plegar un lado su hueco se esconde sin perder el
        // ancho, el otro no se mueve y el chat no se vuelve a crear.
        let layout = h_resizable("project-layout")
            .with_state(&self.layout)
            .with_handle_appearance(right_panel::quiet_handle())
            .child(resizable_panel().size(px(left)).size_range(px(BAR.start)..px(BAR.end)).fixed().visible(!folded))
            .child(resizable_panel().child(center))
            .child(
                resizable_panel().size(px(right)).size_range(px(right_panel::WIDTH.start)..px(right_max)).fixed().visible(card),
            );
        div()
            .size_full()
            .relative()
            .when(folded || bar_at.moving, |d| {
                d.child(div().absolute().top_0().bottom_0().left_0().child(self.sidebar_rail(cx)))
            })
            .children(bar_below)
            .children(column_below)
            .child(
                h_flex()
                    .size_full()
                    .when(folded, |d| d.child(div().flex_none().w(px(RAIL))))
                    .child(div().flex_1().min_w_0().h_full().child(layout))
                    .when(strip, |d| d.child(div().flex_none().w(px(right_panel::STRIP_SPACE)))),
            )
            .children(column_above)
            .children(bar_above)
            .into_any_element()
    }
}
