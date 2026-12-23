//! ⌘F dentro de la conversación, y citar una parte de una respuesta.

use super::*;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::text::{RangeHighlight, TextViewState};
use std::ops::Range;

/// Un lugar donde aparece lo buscado.
#[derive(Clone, PartialEq, Debug)]
struct Hit {
    turn: usize,
    /// Parte del turno; `None`: tu mensaje.
    item: Option<usize>,
    /// En el texto que se ve (sin las marcas de Markdown).
    range: Range<usize>,
}

pub(super) struct Find {
    input: Entity<InputState>,
    query: String,
    hits: Vec<Hit>,
    current: usize,
    /// Respuestas con resultados: su texto y la vista que los resalta.
    views: HashMap<(usize, usize), (SharedString, Entity<TextViewState>)>,
    _sub: Subscription,
}

/// Texto seleccionado con el mouse, y dónde se soltó (relativo a la conversación).
pub(super) struct Quote {
    text: String,
    at: Point<Pixels>,
}

/// Dónde aparece `query` en `text`, sin distinguir mayúsculas.
fn find_all(text: &str, query: &str) -> Vec<Range<usize>> {
    let wanted: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if wanted.is_empty() {
        return Vec::new();
    }
    // Cada letra ya en minúscula, con el trozo del original de donde salió.
    let letters: Vec<(char, usize, usize)> =
        text.char_indices().flat_map(|(i, c)| c.to_lowercase().map(move |l| (l, i, i + c.len_utf8()))).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + wanted.len() <= letters.len() {
        if wanted.iter().zip(&letters[i..]).all(|(w, (l, ..))| w == l) {
            out.push(letters[i].1..letters[i + wanted.len() - 1].2);
            i += wanted.len();
        } else {
            i += 1;
        }
    }
    out
}

/// El texto como cita de Markdown.
pub fn as_quote(text: &str) -> String {
    text.trim().lines().map(|l| if l.trim().is_empty() { ">".to_string() } else { format!("> {}", l.trim_end()) }).collect::<Vec<_>>().join("\n")
}

impl ChatView {
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(find) = &self.find {
            find.input.update(cx, |s, cx| s.focus(window, cx));
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in this chat"));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| match ev {
            InputEvent::Change => this.refresh_find(true, cx),
            InputEvent::PressEnter { shift, .. } => this.find_step(if *shift { -1 } else { 1 }, cx),
            _ => {}
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        self.find = Some(Find { input, query: String::new(), hits: Vec::new(), current: 0, views: HashMap::new(), _sub: sub });
        cx.notify();
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        self.input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// Busca otra vez. `typed`: cambió lo escrito, así que salta al resultado
    /// más reciente; si solo creció la conversación, no mueve nada.
    pub(super) fn refresh_find(&mut self, typed: bool, cx: &mut Context<Self>) {
        let Some(mut find) = self.find.take() else { return };
        let query = find.input.read(cx).value().trim().to_string();
        let mut hits = Vec::new();
        let mut views = HashMap::new();
        for (ti, turn) in self.shown_turns().into_iter().enumerate() {
            if let Some(u) = &turn.user {
                hits.extend(find_all(&u.text, &query).into_iter().map(|range| Hit { turn: ti, item: None, range }));
            }
            for (ii, item) in turn.items.iter().enumerate() {
                let Item::Agent(text) = item else { continue };
                if find_all(text, &query).is_empty() && !text.contains(['*', '`', '_', '[']) {
                    continue;
                }
                let state = match find.views.remove(&(ti, ii)) {
                    Some((old, state)) if old == *text => state,
                    _ => cx.new(|cx| TextViewState::markdown(text, cx)),
                };
                let found = find_all(state.read(cx).rendered_text().as_str(), &query);
                if !found.is_empty() {
                    hits.extend(found.into_iter().map(|range| Hit { turn: ti, item: Some(ii), range }));
                    views.insert((ti, ii), (text.clone(), state));
                }
            }
        }
        find.current = if typed || find.query != query { hits.len().saturating_sub(1) } else { find.current.min(hits.len().saturating_sub(1)) };
        find.query = query;
        find.hits = hits;
        find.views = views;
        self.find = Some(find);
        self.paint_hits(cx);
        if typed {
            self.show_hit(cx);
        }
        cx.notify();
    }

    fn find_step(&mut self, delta: i32, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else { return };
        let total = find.hits.len() as i32;
        if total == 0 {
            return;
        }
        find.current = (find.current as i32 + delta).rem_euclid(total) as usize;
        self.paint_hits(cx);
        self.show_hit(cx);
        cx.notify();
    }

    /// Resalta los resultados; el actual, más fuerte.
    fn paint_hits(&self, cx: &mut Context<Self>) {
        let Some(find) = &self.find else { return };
        for ((ti, ii), (_, state)) in &find.views {
            let marks: Vec<RangeHighlight> = find
                .hits
                .iter()
                .enumerate()
                .filter(|(_, h)| h.turn == *ti && h.item == Some(*ii))
                .map(|(i, h)| RangeHighlight::new(h.range.clone(), hit_color(i == find.current)))
                .collect();
            state.update(cx, |s, cx| {
                let _ = s.set_range_highlights(marks, cx);
            });
        }
    }

    fn show_hit(&mut self, cx: &mut Context<Self>) {
        let Some((hit, view)) = self.find.as_ref().and_then(|f| {
            let hit = f.hits.get(f.current)?.clone();
            let view = hit.item.and_then(|ii| f.views.get(&(hit.turn, ii))).map(|(_, s)| s.clone());
            Some((hit, view))
        }) else {
            return;
        };
        self.stick_bottom = false;
        self.scroll.scroll_to_top_of_item(hit.turn);
        if let Some(view) = view {
            view.update(cx, |s, cx| {
                let _ = s.reveal_range(hit.range, cx);
            });
        }
    }

    /// La respuesta `(ti, ii)` con sus resultados resaltados, si los tiene.
    pub(super) fn found_answer(&self, ti: usize, ii: usize, text: &SharedString) -> Option<AnyElement> {
        let (known, state) = self.find.as_ref()?.views.get(&(ti, ii))?;
        // Mientras llega más texto se pinta la normal, hasta la próxima búsqueda.
        if known != text {
            return None;
        }
        let scroll = self.scroll.clone();
        let view = TextView::new(state).on_reveal(move |line, window, _| {
            let shown = scroll.bounds();
            let mut offset = scroll.offset();
            // A un tercio de alto: debajo del mensaje fijo y con contexto arriba.
            offset.y -= line.top() - shown.top() - shown.size.height / 3.;
            offset.y = offset.y.clamp(-scroll.max_offset().y, px(0.));
            scroll.set_offset(offset);
            window.refresh();
        });
        Some(div().text_sm().child(view).into_any_element())
    }

    /// Tu mensaje con sus resultados resaltados, si los tiene.
    pub(super) fn found_prompt(&self, ti: usize, text: &str) -> Option<AnyElement> {
        let find = self.find.as_ref()?;
        let marks: Vec<(Range<usize>, HighlightStyle)> = find
            .hits
            .iter()
            .enumerate()
            .filter(|(_, h)| h.turn == ti && h.item.is_none() && text.get(h.range.clone()).is_some())
            .map(|(i, h)| (h.range.clone(), HighlightStyle { background_color: Some(hit_color(i == find.current)), ..Default::default() }))
            .collect();
        (!marks.is_empty()).then(|| StyledText::new(text.to_string()).with_highlights(marks).into_any_element())
    }

    pub(super) fn find_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let find = self.find.as_ref()?;
        let count = match (find.query.is_empty(), find.hits.len()) {
            (true, _) => String::new(),
            (_, 0) => "No results".into(),
            (_, n) => format!("{}/{n}", find.current + 1),
        };
        let button = |id: &'static str, icon: &'static str, tip: &'static str| {
            div()
                .id(id)
                .p_1()
                .rounded_md()
                .cursor_pointer()
                .hover(|d| d.bg(style::panel_hover()))
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                .child(crate::icons::ui(icon, px(13.), style::muted()))
        };
        Some(
            h_flex()
                .id("chat-find")
                .flex_none()
                .w_full()
                .px_3()
                .py_1()
                .gap_1()
                .items_center()
                // Fila propia: no tapa el primer mensaje.
                .border_b_1()
                .border_color(style::border())
                .bg(style::panel())
                .child(crate::icons::ui("search", px(13.), style::faint()))
                .child(div().flex_1().min_w_0().child(Input::new(&find.input).appearance(false)))
                .child(div().flex_none().text_xs().text_color(style::faint()).child(count))
                .child(button("find-prev", "arrow-up", "Previous (Shift+Enter)").on_click(cx.listener(|this, _, _, cx| this.find_step(-1, cx))))
                .child(button("find-next", "arrow-down", "Next (Enter)").on_click(cx.listener(|this, _, _, cx| this.find_step(1, cx))))
                .child(button("find-close", "x", "Close (Esc)").on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))))
                .into_any_element(),
        )
    }

    // ── Citar ──────────────────────────────────────────────────────────

    /// Se soltó el mouse en la conversación: si quedó texto seleccionado, ofrece citarlo.
    pub(super) fn selection_ended(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        // La selección termina de aplicarse después de este evento.
        cx.defer_in(window, move |this, window, cx| {
            let text = gpui_kit::base::TextSelection::selected_text(window, cx).trim().to_string();
            let bounds = this.scroll.bounds();
            let quote = (!text.is_empty() && bounds.contains(&at)).then(|| Quote { text, at: at - bounds.origin });
            if quote.is_some() || this.quote.is_some() {
                this.quote = quote;
                cx.notify();
            }
        });
        cx.notify();
    }

    pub(super) fn quote_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let quote = self.quote.as_ref()?;
        let button = |id: &'static str, icon: &'static str, label: &'static str| {
            h_flex()
                .id(id)
                .px_2()
                .py_1()
                .gap_1p5()
                .items_center()
                .rounded_md()
                .text_xs()
                .cursor_pointer()
                .hover(|d| d.bg(style::panel_hover()))
                .child(crate::icons::ui(icon, px(12.), style::muted()))
                .child(label)
        };
        let width = f32::from(self.scroll.bounds().size.width);
        let left = (f32::from(quote.at.x) - 130.).clamp(8., (width - 270.).max(8.));
        // Debajo de donde se soltó; cerca del final, encima.
        let height = f32::from(self.scroll.bounds().size.height);
        let y = f32::from(quote.at.y);
        let top = if y + 52. > height { y - 48. } else { y + 14. };
        Some(
            h_flex()
                .id("quote-bar")
                .occlude()
                .absolute()
                .left(px(left))
                .top(px(top.max(4.)))
                .p_0p5()
                .rounded_lg()
                .border_1()
                .border_color(style::border())
                .bg(style::panel())
                .shadow_lg()
                .child(button("quote-add", "quote", "Quote").on_click(cx.listener(|this, _, window, cx| {
                    let Some(q) = this.quote.take() else { return };
                    let typed = this.input.read(cx).value().to_string();
                    let gap = if typed.trim().is_empty() { String::new() } else { format!("{}\n\n", typed.trim_end()) };
                    this.input.update(cx, |s, cx| {
                        s.set_value(format!("{gap}{}\n\n", as_quote(&q.text)), window, cx);
                        s.focus(window, cx);
                    });
                    cx.notify();
                })))
                .child(button("quote-side", "message-square-plus", "Ask in side chat").on_click(cx.listener(|this, _, _, cx| {
                    let Some(q) = this.quote.take() else { return };
                    cx.emit(ChatEvent::SideChat(q.text));
                    cx.notify();
                })))
                .child(button("quote-copy", "copy", "Copy").on_click(cx.listener(|this, _, _, cx| {
                    let Some(q) = this.quote.take() else { return };
                    cx.write_to_clipboard(ClipboardItem::new_string(q.text));
                    cx.notify();
                })))
                .into_any_element(),
        )
    }

    #[cfg(feature = "screenshot")]
    pub fn demo_find(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(window, cx);
        if let Some(input) = self.find.as_ref().map(|f| f.input.clone()) {
            input.update(cx, |s, cx| s.set_value(text, window, cx));
            self.refresh_find(true, cx);
        }
    }

    #[cfg(feature = "screenshot")]
    pub fn demo_type(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |s, cx| s.set_value(text.to_string(), window, cx));
        self.update_suggestions(cx);
        cx.notify();
    }

    #[cfg(feature = "screenshot")]
    pub fn demo_quote(&mut self, cx: &mut Context<Self>) {
        self.quote = Some(Quote { text: "Every edit is written before it is sent.".into(), at: point(px(240.), px(150.)) });
        cx.notify();
    }
}

fn hit_color(current: bool) -> Hsla {
    style::soft(style::warn(), if current { 0.55 } else { 0.22 })
}

#[cfg(test)]
mod tests {
    use super::{as_quote, find_all};

    #[test]
    fn finds_without_caring_about_case_and_keeps_byte_ranges() {
        let text = "Ñandú: cola, COLA y Cola";
        let found: Vec<&str> = find_all(text, "cola").into_iter().map(|r| &text[r]).collect();
        assert_eq!(found, ["cola", "COLA", "Cola"]);
        assert_eq!(&text[find_all(text, "ñandÚ")[0].clone()], "Ñandú");
        assert!(find_all(text, "").is_empty());
        assert!(find_all("ab", "abc").is_empty());
        // "İ" en minúscula son dos letras: el rango sigue siendo válido.
        assert_eq!(find_all("xİy", "y"), vec![3..4]);
    }

    #[test]
    fn quotes_every_line() {
        assert_eq!(as_quote("uno\n\ndos  \n"), "> uno\n>\n> dos");
    }
}
