//! El detalle a la derecha del chat (un PR, un diagrama, un archivo…): una tarjeta
//! flotante que ocupa el lugar de la columna derecha y, al cerrarla, la devuelve. Si
//! hay varios abiertos se elige entre ellos desde su nombre, sin fila de pestañas.

use super::*;

/// Cómo se nombra un documento abierto.
struct DocLabel {
    icon: &'static str,
    color: Rgba,
    title: SharedString,
    /// Tiene cambios sin guardar.
    dirty: bool,
}

/// Qué sigue a la vista al cerrar un documento.
#[derive(Debug, PartialEq)]
enum AfterClose {
    /// Se cerró otro desde la lista: el que se veía sigue ahí.
    SameDoc,
    /// Era el que se veía: vuelve la columna derecha.
    Column,
    /// No hay chat al lado: se muestra otro documento.
    NextDoc,
}

fn after_close(was_shown: bool, hidden: bool, beside_chat: bool) -> AfterClose {
    match (beside_chat, was_shown || hidden) {
        (false, _) => AfterClose::NextDoc,
        (true, true) => AfterClose::Column,
        (true, false) => AfterClose::SameDoc,
    }
}

impl ProjectView {
    fn doc_label(&self, tab: &Tab, cx: &App) -> DocLabel {
        let label = |icon, title: SharedString| DocLabel { icon, color: style::muted(), title, dirty: false };
        match &tab.kind {
            TabKind::File(f) => {
                let f = f.read(cx);
                DocLabel { dirty: f.dirty, ..label("file", f.title().into()) }
            }
            TabKind::Diff(d) => label("git-compare", d.read(cx).title.clone()),
            TabKind::Conflicts(_) => DocLabel { color: style::bad(), ..label("git-merge-conflict", "Merge conflicts".into()) },
            TabKind::Search(_) => label("search", "Search".into()),
            TabKind::Review(r) => label("list-checks", r.read(cx).title.clone()),
            TabKind::Pr(v) => label("git-pull-request", format!("PR #{}", v.read(cx).number).into()),
            TabKind::Canvas(v) => label("shapes", v.read(cx).title()),
            TabKind::Compare(v) => label("columns-3", v.read(cx).title()),
            TabKind::Preview(v) => label("globe", v.read(cx).title()),
            TabKind::Terminal { .. } | TabKind::Chat { .. } => label("terminal", "Session".into()),
        }
    }

    /// El documento a la vista (su posición en `tabs`).
    pub(super) fn visible_doc(&self) -> Option<usize> {
        self.shown_doc.filter(|_| !self.doc_hidden).and_then(|id| self.tabs.iter().position(|t| t.id == id))
    }

    /// Hay una conversación (o el organizador) a la izquierda del documento.
    pub(super) fn has_chat_side(&self) -> bool {
        self.organizer.shown || self.shown_session.is_some()
    }

    fn doc_beside_chat(&self) -> bool {
        self.visible_doc().is_some() && self.has_chat_side()
    }

    /// La columna derecha se ve: ni oculta a mano ni reemplazada por un documento.
    pub fn right_column_shown(&self, cx: &App) -> bool {
        !state::get(cx).right_hidden && (self.column_beside_doc || !self.doc_beside_chat())
    }

    pub fn toggle_right_column(&mut self, cx: &mut Context<Self>) {
        let show = !self.right_column_shown(cx);
        if self.doc_beside_chat() {
            self.column_beside_doc = show;
            if show {
                state::update(cx, |s| s.right_hidden = false);
            }
        } else {
            state::update(cx, |s| s.right_hidden = !show);
        }
        cx.notify();
    }

    /// Enseña la columna, desplegada, aunque haya un documento en su lugar.
    pub(super) fn reveal_right_column(&mut self, cx: &mut Context<Self>) {
        self.column_beside_doc = self.doc_beside_chat();
        state::update(cx, |s| {
            s.right_hidden = false;
            s.right_folded = Some(false);
        });
    }

    /// Quita el documento de la vista sin cerrarlo; vuelve la columna derecha.
    pub(super) fn hide_doc(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.doc_hidden = true;
        self.docs_menu = false;
        self.column_beside_doc = false;
        self.active = self.shown_session.filter(|_| !self.organizer.shown).and_then(|id| self.tabs.iter().position(|t| t.id == id));
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Tras quitar de `tabs` el documento que estaba en `index`.
    pub(super) fn doc_closed(&mut self, id: usize, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let was_shown = self.shown_doc == Some(id);
        if was_shown {
            // El que se ofrece para volver a abrir.
            self.shown_doc = self.tabs.iter().rev().find(|t| !is_session(&t.kind)).map(|t| t.id);
        }
        match after_close(was_shown, self.doc_hidden, self.has_chat_side()) {
            AfterClose::Column => self.hide_doc(window, cx),
            AfterClose::SameDoc => {
                // Las posiciones se movieron: se vuelve a apuntar a lo que estaba activo.
                self.active = self.active.map(|i| if i > index { i - 1 } else { i }).filter(|i| *i < self.tabs.len());
            }
            AfterClose::NextDoc => {
                let next = (index..self.tabs.len()).chain((0..index).rev()).find(|&i| !is_session(&self.tabs[i].kind));
                // Sin más documentos, el último chat abierto.
                match next.or(self.tabs.len().checked_sub(1)) {
                    Some(i) => self.activate(i, window, cx),
                    None => {
                        self.active = None;
                        window.focus(&self.focus, cx);
                    }
                }
            }
        }
    }

    /// `tab` puede ser una que ya se cerró y va saliendo.
    pub(super) fn doc_pane(&self, tab: &Tab, cx: &mut Context<Self>) -> AnyElement {
        // Un PR mide lo que su contenido; un archivo o un lienzo usan todo el alto.
        let fits = matches!(tab.kind, TabKind::Pr(_));
        let content = v_flex().min_h_0().when(!fits, |d| d.flex_1()).child(Self::tab_view(&tab.kind));
        v_flex()
            .size_full()
            .min_w_0()
            .p_2()
            .bg(style::bg())
            .child(
                v_flex()
                    .w_full()
                    .min_h_0()
                    .when(!fits, |d| d.flex_1())
                    .pb_1p5()
                    .overflow_hidden()
                    .rounded_xl()
                    .border_1()
                    .border_color(style::border())
                    .bg(style::panel())
                    .shadow_md()
                    .child(self.doc_header(tab, cx))
                    .child(motion::Unroll::new("docs-menu", self.docs_menu.then(|| {
                        let shown = tab.id;
                        motion::body(cx, move |this, cx| this.docs_list(shown, cx))
                    })))
                    .child(tab_in(tab, content)),
            )
            .into_any_element()
    }

    /// Qué es, para cambiar a otro abierto, y a la derecha lo que se puede hacer con él.
    fn doc_header(&self, tab: &Tab, cx: &mut Context<Self>) -> impl IntoElement {
        let doc = self.doc_label(tab, cx);
        let id = tab.id;
        let actions = match &tab.kind {
            TabKind::Pr(v) => v.clone().update(cx, |v, cx| v.actions(cx)),
            _ => Vec::new(),
        };
        let others = self.tabs.iter().filter(|t| !is_session(&t.kind) && t.id != id).count();
        h_flex()
            .flex_none()
            .h(px(38.))
            .px_2()
            .gap_1()
            .items_center()
            .child(
                h_flex()
                    .id("doc-name")
                    .min_w_0()
                    .px_1p5()
                    .py_0p5()
                    .gap_1p5()
                    .items_center()
                    .rounded_md()
                    .cursor_pointer()
                    .text_size(px(13.))
                    .text_color(style::muted())
                    .hover(|d| d.bg(style::panel_hover()).text_color(style::text()))
                    .child(icons::ui(doc.icon, px(14.), doc.color))
                    .child(div().min_w_0().truncate().child(doc.title))
                    .when(doc.dirty, |d| d.child(div().flex_none().size(px(6.)).rounded_full().bg(style::text())))
                    .when(others > 0, |d| d.child(div().flex_none().text_color(style::faint()).child(format!("+{others}"))))
                    .child(icons::ui("chevron-down", px(12.), style::faint()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.docs_menu = !this.docs_menu;
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .children(actions)
            .child(
                icons::button("doc-close", "x")
                    .tooltip(|window, cx| Tooltip::new(if cfg!(target_os = "macos") { "Close (⌘W)" } else { "Close (Ctrl+W)" }).build(window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| this.close_doc(id, window, cx))),
            )
    }

    fn close_doc(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
            self.close_tab(i, window, cx);
        }
    }

    fn show_doc(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.docs_menu = false;
        if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
            self.activate(i, window, cx);
        }
    }

    /// Los documentos abiertos, debajo del nombre (empuja el contenido: no tapa un lienzo).
    fn docs_list(&self, shown: usize, cx: &mut Context<Self>) -> AnyElement {
        let row = |id: SharedString, icon: &'static str, color: Rgba| {
            h_flex()
                .id(id)
                .h(px(28.))
                .px_2()
                .gap_2()
                .items_center()
                .rounded_md()
                .cursor_pointer()
                .hover(|d| d.bg(style::panel_hover()))
                .child(icons::ui(icon, px(14.), color))
        };
        let docs: Vec<AnyElement> = self
            .tabs
            .iter()
            .filter(|t| !is_session(&t.kind))
            .map(|tab| {
                let (id, doc) = (tab.id, self.doc_label(tab, cx));
                let group: SharedString = format!("doc-row-{id}").into();
                row(group.clone(), doc.icon, doc.color)
                    .group(group.clone())
                    .when(id == shown, |d| d.bg(style::panel_hover()))
                    .child(div().flex_1().min_w_0().truncate().child(doc.title))
                    .when(doc.dirty, |d| d.child(div().flex_none().size(px(6.)).rounded_full().bg(style::text())))
                    .child(
                        div()
                            .id(("doc-row-close", id))
                            .flex_none()
                            .p_0p5()
                            .rounded_sm()
                            .invisible()
                            .group_hover(group, |d| d.visible())
                            .hover(|d| d.bg(style::border()))
                            .child(icons::ui("x", px(12.), style::muted()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_doc(id, window, cx);
                            })),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.show_doc(id, window, cx)))
                    .into_any_element()
            })
            .collect();
        v_flex()
            .flex_none()
            .mx_2()
            .mb_1()
            .p_1()
            .rounded_lg()
            .border_1()
            .border_color(style::border())
            .text_size(px(13.))
            .child(v_flex().id("doc-list").max_h(px(240.)).overflow_y_scroll().children(docs))
            .child(div().mx_1().my_1().h(px(1.)).bg(style::soft(style::border(), 0.7)))
            .child(row("doc-browser".into(), "globe", style::muted()).child("Open the browser").on_click(cx.listener(|this, _, window, cx| {
                this.docs_menu = false;
                this.open_browser(window, cx);
            })))
            .when(self.has_chat_side(), |d| {
                d.child(
                    row("doc-hide".into(), "panel-right-close", style::muted())
                        .child("Hide without closing")
                        .on_click(cx.listener(|this, _, window, cx| this.hide_doc(window, cx))),
                )
            })
            .into_any_element()
    }

    /// El documento al que se vuelve cuando ninguno está a la vista.
    fn hidden_doc(&self) -> Option<&Tab> {
        if self.visible_doc().is_some() {
            return None;
        }
        let last = self.tabs.iter().find(|t| Some(t.id) == self.shown_doc);
        last.or_else(|| self.tabs.iter().rev().find(|t| !is_session(&t.kind)))
    }

    /// Lo mismo que [`Self::open_docs_row`], en la tira de íconos.
    pub(super) fn open_docs_icon(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tab = self.hidden_doc()?;
        let (id, doc) = (tab.id, self.doc_label(tab, cx));
        Some(
            Self::strip_icon("strip-open-doc", icons::ui(doc.icon, px(16.), style::muted()), format!("{} · still open", doc.title))
                .on_click(cx.listener(move |this, _, window, cx| this.show_doc(id, window, cx)))
                .into_any_element(),
        )
    }

    /// En la columna derecha: vuelve a los documentos que quedaron abiertos.
    pub(super) fn open_docs_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tab = self.hidden_doc()?;
        let (id, doc) = (tab.id, self.doc_label(tab, cx));
        let others = self.tabs.iter().filter(|t| !is_session(&t.kind)).count() - 1;
        Some(
            Self::list_row("right-open-doc", doc.icon)
                .cursor_pointer()
                .hover(|d| d.bg(style::panel_hover()))
                .tooltip(|window, cx| Tooltip::new("Still open. Click to go back to it").build(window, cx))
                .child(div().flex_1().min_w_0().truncate().child(doc.title))
                .when(doc.dirty, |d| d.child(div().flex_none().size(px(6.)).rounded_full().bg(style::text())))
                .when(others > 0, |d| d.child(div().flex_none().text_color(style::faint()).child(format!("+{others}"))))
                .on_click(cx.listener(move |this, _, window, cx| this.show_doc(id, window, cx)))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{AfterClose, after_close};

    #[test]
    fn closing_the_shown_document_brings_the_column_back() {
        assert_eq!(after_close(true, false, true), AfterClose::Column);
        // Cerrar otro desde la lista no quita el que se ve.
        assert_eq!(after_close(false, false, true), AfterClose::SameDoc);
        // Sin chat al lado no hay a dónde volver mientras quede otro.
        assert_eq!(after_close(true, false, false), AfterClose::NextDoc);
    }
}
