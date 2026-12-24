//! ⌘K: un solo buscador para sesiones, proyectos, archivos y acciones.
//!
//! Vive en la ventana (no en un proyecto) para que también encuentre las
//! sesiones de los otros proyectos abiertos y funcione desde Inicio.

use crate::project::{Harness, SidePanel};
use crate::quick_open;
use crate::style;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::{path::PathBuf, sync::Arc};

/// Filas por grupo; con la caja vacía se ven menos para que quepa todo.
const PER_GROUP: usize = 7;
const PER_GROUP_EMPTY: usize = 5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Sessions,
    Actions,
    Projects,
    Files,
    Closed,
}

impl Group {
    const ALL: [Group; 5] = [Group::Sessions, Group::Actions, Group::Projects, Group::Files, Group::Closed];

    fn label(self) -> &'static str {
        match self {
            Group::Sessions => "Sessions",
            Group::Actions => "Actions",
            Group::Projects => "Projects",
            Group::Files => "Files",
            Group::Closed => "Closed sessions",
        }
    }
}

/// Lo que pasa al elegir una fila.
#[derive(Clone, PartialEq, Debug)]
pub enum Run {
    /// Ir a una sesión (o retomarla) del proyecto dado.
    Session { root: PathBuf, uid: String },
    Project(PathBuf),
    File(PathBuf),
    NewSession(Harness),
    Compare,
    /// Volver a una comparación ya hecha.
    OpenComparison(String),
    Panel(SidePanel),
    SettleCurrent,
    SnoozeCurrent,
    FindInChat,
    SearchProject,
    NewTerminal,
    Browser,
    Map,
    Organizer,
    /// Chat nuevo en una sección propia (id).
    NewInSection(String),
    NewSection,
    ToggleSidebar,
    ToggleRight,
    OpenFolder,
    Home,
    Settings,
    Welcome,
}

#[derive(Clone)]
pub enum Icon {
    Agent(Harness),
    Ui(&'static str),
}

#[derive(Clone)]
pub struct Entry {
    pub group: Group,
    pub icon: Icon,
    pub title: String,
    /// A la derecha, en gris: proyecto, estado o atajo. También se busca en él.
    pub detail: String,
    pub run: Run,
}

impl Entry {
    pub fn action(icon: &'static str, title: &str, detail: &str, run: Run) -> Entry {
        Entry { group: Group::Actions, icon: Icon::Ui(icon), title: title.into(), detail: detail.into(), run }
    }
}

pub enum PaletteEvent {
    Run(Run),
    Dismiss,
}

pub struct Palette {
    input: Entity<InputState>,
    entries: Vec<Entry>,
    root: Option<PathBuf>,
    files: Arc<Vec<String>>,
    results: Vec<Entry>,
    selected: usize,
    scroll: ScrollHandle,
    _sub: Subscription,
}

impl EventEmitter<PaletteEvent> for Palette {}

impl Palette {
    /// `root`: proyecto a la vista, para buscar también en sus archivos.
    pub fn new(entries: Vec<Entry>, root: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search sessions, projects, files and actions…"));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| match ev {
            InputEvent::Change => this.refilter(cx),
            InputEvent::PressEnter { .. } => this.confirm(cx),
            _ => {}
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        if let Some(root) = root.clone() {
            cx.spawn(async move |this, cx| {
                let files = cx.background_executor().spawn(async move { quick_open::list_files(&root) }).await;
                let _ = this.update(cx, |this, cx| {
                    this.files = Arc::new(files);
                    // Los archivos llegan después: no se pierde la fila elegida.
                    let kept = this.selected;
                    this.refilter(cx);
                    this.selected = kept.min(this.results.len().saturating_sub(1));
                });
            })
            .detach();
        }
        let mut this = Self {
            input,
            entries,
            root,
            files: Arc::new(Vec::new()),
            results: Vec::new(),
            selected: 0,
            scroll: ScrollHandle::new(),
            _sub: sub,
        };
        this.refilter(cx);
        this
    }

    #[cfg(feature = "screenshot")]
    pub fn demo_query(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |s, cx| s.set_value(text, window, cx));
        self.refilter(cx);
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let query = self.input.read(cx).value().trim().to_string();
        let mut found = matching(&self.entries, &query);
        if let Some(root) = self.root.as_ref().filter(|_| !query.is_empty()) {
            found.extend(quick_open::search(&self.files, &query, PER_GROUP).into_iter().map(|(i, _)| {
                let path = &self.files[i];
                let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
                Entry { group: Group::Files, icon: Icon::Ui("file"), title: name.into(), detail: dir.into(), run: Run::File(root.join(path)) }
            }));
        }
        self.results = grouped(found, if query.is_empty() { PER_GROUP_EMPTY } else { PER_GROUP });
        self.selected = 0;
        cx.notify();
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = self.results.get(self.selected) {
            cx.emit(PaletteEvent::Run(e.run.clone()));
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let last = self.results.len().saturating_sub(1);
        match ev.keystroke.key.as_str() {
            "down" => self.selected = if self.selected >= last { 0 } else { self.selected + 1 },
            "up" => self.selected = if self.selected == 0 { last } else { self.selected - 1 },
            "escape" => cx.emit(PaletteEvent::Dismiss),
            _ => return,
        }
        // Los títulos de grupo también ocupan un lugar en la lista.
        self.scroll.scroll_to_item(self.row_of(self.selected));
        cx.stop_propagation();
        cx.notify();
    }

    /// Posición en la lista pintada (con un título por grupo) de un resultado.
    fn row_of(&self, index: usize) -> usize {
        let headers = (0..=index).filter(|&i| self.results.get(i).is_some_and(|e| i == 0 || self.results[i - 1].group != e.group)).count();
        index + headers
    }
}

/// Las filas donde aparecen todas las palabras; las del título van primero.
fn matching(entries: &[Entry], query: &str) -> Vec<Entry> {
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(String::from).collect();
    if words.is_empty() {
        // Lo cerrado solo aparece si se busca.
        return entries.iter().filter(|e| e.group != Group::Closed).cloned().collect();
    }
    let mut scored: Vec<(u32, &Entry)> = entries
        .iter()
        .filter_map(|e| {
            let title = e.title.to_lowercase();
            let detail = e.detail.to_lowercase();
            let mut score = 0;
            for w in &words {
                score += if title.starts_with(w.as_str()) {
                    4
                } else if title.split(|c: char| !c.is_alphanumeric()).any(|t| t.starts_with(w.as_str())) {
                    3
                } else if title.contains(w.as_str()) {
                    2
                } else if detail.contains(w.as_str()) {
                    0
                } else {
                    return None;
                };
            }
            Some((score, e))
        })
        .collect();
    scored.sort_by_key(|(s, _)| std::cmp::Reverse(*s));
    scored.into_iter().map(|(_, e)| e.clone()).collect()
}

/// Junta por grupo, en orden fijo, con un tope por grupo.
fn grouped(found: Vec<Entry>, cap: usize) -> Vec<Entry> {
    Group::ALL.into_iter().flat_map(|g| found.iter().filter(move |e| e.group == g).take(cap).cloned().collect::<Vec<_>>()).collect()
}

impl Render for Palette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        for (i, e) in self.results.iter().enumerate() {
            if i == 0 || self.results[i - 1].group != e.group {
                rows.push(div().px_2().pt_2().pb_0p5().text_xs().text_color(style::faint()).child(e.group.label()).into_any_element());
            }
            let icon = match e.icon {
                Icon::Agent(h) => crate::project::harness_badge(h),
                Icon::Ui(name) => crate::icons::ui(name, px(14.), style::muted()).into_any_element(),
            };
            rows.push(
                h_flex()
                    .id(("palette-row", i))
                    .px_2()
                    .py_1()
                    .gap_2()
                    .items_center()
                    .rounded_md()
                    .text_sm()
                    .cursor_pointer()
                    .when(i == self.selected, |d| d.bg(style::panel_hover()))
                    .hover(|d| d.bg(style::panel_hover()))
                    .child(div().w(px(18.)).flex_none().flex().justify_center().child(icon))
                    .child(div().flex_1().min_w_0().truncate().child(e.title.clone()))
                    .child(div().flex_none().max_w(px(220.)).truncate().text_xs().text_color(style::faint()).child(e.detail.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = i;
                        this.confirm(cx);
                    }))
                    .into_any_element(),
            );
        }
        v_flex()
            .w(px(600.))
            .max_h(px(480.))
            .rounded_xl()
            .border_1()
            .border_color(style::border())
            .bg(style::panel())
            .shadow_lg()
            .overflow_hidden()
            .capture_key_down(cx.listener(Self::on_key))
            .child(div().p_2().border_b_1().border_color(style::border()).child(Input::new(&self.input).appearance(false)))
            .child(div().id("palette-results").flex_1().overflow_y_scroll().track_scroll(&self.scroll).px_1().pb_1().children(rows))
            .when(self.results.is_empty(), |d| d.child(div().p_3().text_xs().text_color(style::muted()).child("No results")))
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, Group, Icon, Run, grouped, matching};

    fn entry(group: Group, title: &str, detail: &str) -> Entry {
        Entry { group, icon: Icon::Ui("file"), title: title.into(), detail: detail.into(), run: Run::Home }
    }

    #[test]
    fn finds_every_word_and_ranks_titles_first() {
        let all = [
            entry(Group::Sessions, "Fix checkout test", "shop"),
            entry(Group::Sessions, "Shop banner", "web"),
            entry(Group::Closed, "Old shop work", "shop"),
        ];
        let titles = |q: &str| matching(&all, q).into_iter().map(|e| e.title).collect::<Vec<_>>();
        assert_eq!(titles("shop"), ["Shop banner", "Old shop work", "Fix checkout test"]);
        assert_eq!(titles("test shop"), ["Fix checkout test"]);
        assert!(titles("zzz").is_empty());
        // Sin buscar, lo cerrado no estorba.
        assert_eq!(titles("").len(), 2);
    }

    #[test]
    fn groups_keep_their_order_and_limit() {
        let mut all: Vec<Entry> = (0..9).map(|i| entry(Group::Files, &format!("f{i}"), "")).collect();
        all.push(entry(Group::Sessions, "s", ""));
        let out = grouped(all, 3);
        assert_eq!(out.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["s", "f0", "f1", "f2"]);
    }
}
