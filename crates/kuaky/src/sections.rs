//! Secciones propias de la barra izquierda: filas fijas debajo del organizador con los
//! chats que el usuario quiere tener aparte (arreglos, un cliente…). Son chats normales:
//! solo cambia dónde salen.
//!
//! Lo que abre una sesión sale con ella. Las pospuestas y las terminadas bajan a sus
//! grupos de siempre, y vuelven aquí al despertar.

use super::triage::{SessionInfo, UndoStep, menu_item};
use super::*;
use crate::state::CustomSection;

/// Íconos para elegir. El primero es el de una sección nueva.
const ICONS: [&str; 14] = [
    "folder", "bug", "wrench", "sparkles", "rocket", "zap", "flask-conical", "book-open", "star", "flag", "briefcase", "users", "shield", "globe",
];
const MAX_NAME: usize = 40;

pub(super) struct Sections {
    pub list: Vec<CustomSection>,
    /// La última sesión que se vio en cada una: id de la sección → uid.
    last: HashMap<String, String>,
    name: Entity<InputState>,
    edit: Option<Edit>,
    /// Cuándo se cerró el cuadro: el clic que lo cierra no lo vuelve a abrir.
    closed: Option<Instant>,
}

/// El cuadro de una sección: nueva (`id` vacío) o una que ya existe.
#[derive(Clone)]
struct Edit {
    id: Option<String>,
    icon: &'static str,
}

/// Una sesión visible: su posición en `tabs`, sus datos y su última actividad.
type Shown = (usize, SessionInfo, jiff::Timestamp);

pub(super) fn icon_of(section: &CustomSection) -> &'static str {
    ICONS.into_iter().find(|i| *i == section.icon).unwrap_or(ICONS[0])
}

/// La sección de una sesión: en la que se puso, o la de quien la abrió.
fn holder(list: &[CustomSection], uid: &str, opener: impl Fn(&str) -> Option<String>) -> Option<usize> {
    let mut at = uid.to_string();
    // Tope por si un archivo editado a mano trae un ciclo.
    for _ in 0..16 {
        if let Some(k) = list.iter().position(|s| s.sessions.contains(&at)) {
            return Some(k);
        }
        at = opener(&at)?;
    }
    None
}

/// Deja la sesión solo en `section`, o en ninguna.
fn put(list: &mut [CustomSection], uid: &str, section: Option<&str>) {
    for s in list {
        s.sessions.retain(|u| u != uid);
        if Some(s.id.as_str()) == section {
            s.sessions.push(uid.to_string());
        }
    }
}

impl Sections {
    /// La primera vez trae una de ejemplo.
    pub fn restored(saved: Option<Vec<CustomSection>>, name: Entity<InputState>) -> Sections {
        let example = || vec![CustomSection { id: "bugs".into(), name: "Bug fixes".into(), icon: "bug".into(), ..Default::default() }];
        Sections { list: saved.unwrap_or_else(example), last: HashMap::new(), name, edit: None, closed: None }
    }

    pub fn put(&mut self, uid: &str, section: Option<&str>) {
        put(&mut self.list, uid, section);
    }

    /// Devuelve una sección borrada, sin las sesiones que ya están en otra.
    pub fn restore(&mut self, at: usize, mut section: CustomSection) {
        section.sessions.retain(|u| !self.list.iter().any(|s| s.sessions.contains(u)));
        self.list.insert(at.min(self.list.len()), section);
    }

    fn create(&mut self, name: &str, icon: &str) -> String {
        let id = format!("c{}-{}", jiff::Timestamp::now().as_millisecond(), self.list.len());
        self.list.push(CustomSection { id: id.clone(), name: crate::lines::short(name, MAX_NAME), icon: icon.into(), ..Default::default() });
        id
    }

    fn get_mut(&mut self, id: &str) -> Option<&mut CustomSection> {
        self.list.iter_mut().find(|s| s.id == id)
    }

    /// Dónde se puso a mano (no cuenta la de quien la abrió).
    fn own(&self, uid: &str) -> Option<&CustomSection> {
        self.list.iter().find(|s| s.sessions.iter().any(|u| u == uid))
    }
}

/// Lo que más pide atención de lo que hay dentro.
fn loudest(shown: &[Shown]) -> Option<SessionBadge> {
    [SessionBadge::NeedsYou, SessionBadge::Working, SessionBadge::Done].into_iter().find(|b| shown.iter().any(|(_, info, _)| info.badge == *b))
}

impl ProjectView {
    /// Posición de la sección propia en la que sale una sesión.
    pub(super) fn custom_section_of(&self, uid: &str) -> Option<usize> {
        // Se pregunta por cada fila en cada cuadro: sin nada dentro, no se busca.
        if self.sections.list.iter().all(|s| s.sessions.is_empty()) {
            return None;
        }
        holder(&self.sections.list, uid, |u| self.lines.session(u).and_then(|s| s.opened_by.clone()))
    }

    /// ¿Sale en una sección propia, y no en la lista general?
    pub(super) fn listed_in_section(&self, tab: &Tab, now: Instant, cx: &App) -> bool {
        self.session_info(tab, now, cx).is_some_and(|i| !self.section_of(&i.uid, i.badge).folds() && self.custom_section_of(&i.uid).is_some())
    }

    /// Las sesiones de cada sección, en el orden de `sections.list`.
    fn sessions_by_section(&self, now: Instant, cx: &App) -> Vec<Vec<Shown>> {
        let mut out: Vec<Vec<Shown>> = self.sections.list.iter().map(|_| Vec::new()).collect();
        for (i, tab) in self.tabs.iter().enumerate() {
            let Some(info) = self.session_info(tab, now, cx) else { continue };
            if self.section_of(&info.uid, info.badge).folds() {
                continue;
            }
            if let Some(k) = self.custom_section_of(&info.uid) {
                out[k].push((i, info, self.session_last_active(tab, cx)));
            }
        }
        out
    }

    /// Las secciones para guardar, sin las sesiones que kuaky ya no conoce.
    pub(super) fn saved_sections(&self) -> Vec<CustomSection> {
        let mut out = self.sections.list.clone();
        for s in &mut out {
            s.sessions.retain(|u| self.lines.session(u).is_some());
        }
        out
    }

    /// El próximo chat de esa sección empieza con el agente que se eligió en este.
    pub(super) fn remember_section_agent(&mut self, uid: &str, harness: Harness) {
        if let Some(k) = self.custom_section_of(uid) {
            self.sections.list[k].agent = harness.key().to_string();
        }
    }

    pub(super) fn remember_section_visit(&mut self, tab_id: usize, cx: &App) {
        let Some(uid) = self.tabs.iter().find(|t| t.id == tab_id).and_then(|t| self.tab_uid(t, cx)) else { return };
        if let Some(k) = self.custom_section_of(&uid) {
            self.sections.last.insert(self.sections.list[k].id.clone(), uid);
        }
    }

    // ── Abrir y mover ──────────────────────────────────────────────────

    /// La última sesión que viste en ella, o un chat nuevo si está vacía. Si ya la
    /// estás viendo, el clic la pliega o la despliega.
    fn open_section(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(k) = self.sections.list.iter().position(|s| s.id == id) else { return };
        let inside = self.sessions_by_section(Instant::now(), cx).swap_remove(k);
        let last = self.sections.last.get(id);
        let next = inside.iter().find(|(_, info, _)| Some(&info.uid) == last).or_else(|| inside.iter().max_by_key(|(_, _, at)| *at)).map(|(i, ..)| *i);
        let Some(next) = next else { return self.new_in_section(id, window, cx) };
        let seen = !self.organizer.shown && self.shown_session == Some(self.tabs[next].id);
        let section = &mut self.sections.list[k];
        section.folded = seen && !section.folded;
        if !seen {
            self.activate(next, window, cx);
        }
        self.persist(cx);
        cx.notify();
    }

    fn toggle_section(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(s) = self.sections.get_mut(id) {
            s.folded = !s.folded;
        }
        self.persist(cx);
        cx.notify();
    }

    /// Chat nuevo en la sección, con el último agente que se usó en ella.
    pub(super) fn new_in_section(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(section) = self.sections.get_mut(id) else { return };
        section.folded = false;
        let used = Harness::from_key(&section.agent);
        let agents: Vec<Harness> = self
            .available_harnesses(cx)
            .into_iter()
            .filter(|h| *h != Harness::Shell && (self.chat_agents.contains_key(h) || h.chat_command().is_some()))
            .collect();
        let chosen = used
            .filter(|h| agents.contains(h))
            .or_else(|| agents.iter().copied().find(|h| self.opens_as_chat(*h, cx)))
            .or_else(|| agents.first().copied());
        let Some(harness) = chosen else {
            self.notify("No agent for this section".into(), "Install one that works in chat, or show it in Settings → Agents.".into(), false, window, cx);
            return;
        };
        self.board.close();
        self.left_peek = false;
        let uid = crate::terminal_view::new_uid();
        self.sections.put(&uid, Some(id));
        let cwd = self.new_worktree(harness, cx).map(|(path, _)| path);
        self.open_chat_with(harness, ChatOpts { uid: Some(uid), cwd, ..Default::default() }, window, cx);
    }

    /// Cómo volver a dejar la sesión donde está.
    fn section_step(&self, uid: &str) -> UndoStep {
        UndoStep::Section { uid: uid.into(), section: self.sections.own(uid).map(|s| s.id.clone()) }
    }

    /// Pasa la sesión a una sección, o la devuelve a la lista general.
    pub(super) fn move_to_section(&mut self, uid: &str, to: Option<&str>, cx: &mut Context<Self>) {
        let from = self.sections.own(uid);
        if from.map(|s| s.id.as_str()) != to {
            let left = from.map(|s| s.name.clone()).unwrap_or_default();
            let step = self.section_step(uid);
            self.sections.put(uid, to);
            let label = match to.and_then(|id| self.sections.get_mut(id)) {
                Some(s) => {
                    s.folded = false;
                    format!("Moved to {}", s.name)
                }
                None => format!("Out of {left}"),
            };
            self.offer_undo(label, vec![step], cx);
        }
        self.shelf_changed(cx);
    }

    /// Lo que pide el organizador: por nombre, y si no existe la crea. Sin nombre, la saca.
    pub(super) fn organize_section(&mut self, uid: &str, name: Option<&str>) -> Result<(String, Vec<UndoStep>), String> {
        let mut steps = vec![self.section_step(uid)];
        let Some(name) = name else {
            let from = self.sections.own(uid).map(|s| s.name.clone()).ok_or("it is not in a section.")?;
            self.sections.put(uid, None);
            return Ok((format!("out of the section \"{from}\""), steps));
        };
        let found = self.sections.list.iter().find(|s| s.name.to_lowercase() == name.to_lowercase()).map(|s| s.id.clone());
        let id = found.unwrap_or_else(|| {
            let id = self.sections.create(name, ICONS[0]);
            steps.push(UndoStep::DropSection(id.clone()));
            id
        });
        self.sections.put(uid, Some(&id));
        Ok((format!("to the section \"{name}\""), steps))
    }

    // ── Crear, cambiar y borrar ────────────────────────────────────────

    /// Abre el cuadro de una sección; `None`, para crear una.
    pub(super) fn edit_section(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.sections.closed.is_some_and(|t| t.elapsed() < Duration::from_millis(300)) {
            return;
        }
        let section = id.as_ref().and_then(|id| self.sections.list.iter().find(|s| &s.id == id));
        let (name, icon) = section.map(|s| (s.name.clone(), icon_of(s))).unwrap_or((String::new(), ICONS[0]));
        self.sections.edit = Some(Edit { id, icon });
        self.sections.name.update(cx, |s, cx| {
            s.set_value(name, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    fn close_section_editor(&mut self, cx: &mut Context<Self>) {
        if self.sections.edit.take().is_some() {
            self.sections.closed = Some(Instant::now());
            cx.notify();
        }
    }

    pub(super) fn save_section(&mut self, cx: &mut Context<Self>) {
        let name = self.sections.name.read(cx).value().trim().to_string();
        let Some(edit) = self.sections.edit.clone().filter(|_| !name.is_empty()) else { return };
        match edit.id {
            None => drop(self.sections.create(&name, edit.icon)),
            Some(id) => {
                if let Some(s) = self.sections.get_mut(&id) {
                    s.name = crate::lines::short(&name, MAX_NAME);
                    s.icon = edit.icon.into();
                }
            }
        }
        self.persist(cx);
        self.close_section_editor(cx);
    }

    /// Borra la sección; sus sesiones vuelven a la lista general.
    fn delete_section(&mut self, id: &str, cx: &mut Context<Self>) {
        self.close_section_editor(cx);
        let Some(at) = self.sections.list.iter().position(|s| s.id == id) else { return };
        let section = self.sections.list.remove(at);
        self.offer_undo(format!("Deleted {}", section.name), vec![UndoStep::RestoreSection { at, section: Box::new(section) }], cx);
        self.shelf_changed(cx);
    }

    fn section_editor(&self, edit: Edit, cx: &mut Context<Self>) -> AnyElement {
        let icons = ICONS.into_iter().map(|icon| {
            let on = icon == edit.icon;
            div()
                .id(icon)
                .p_1()
                .rounded_md()
                .cursor_pointer()
                .when(on, |d| d.bg(style::panel_hover()))
                .hover(|d| d.bg(style::panel_hover()))
                .child(icons::ui(icon, px(14.), if on { style::text() } else { style::muted() }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(edit) = &mut this.sections.edit {
                        edit.icon = icon;
                        cx.notify();
                    }
                }))
        });
        let icons = h_flex().flex_wrap().gap_1().children(icons.collect::<Vec<_>>());
        let save = if edit.id.is_some() { "Save" } else { "Create" };
        let delete = edit.id.map(|id| {
            menu_item("section-delete", "trash", "Delete".into())
                .tooltip(|window, cx| Tooltip::new("Its chats go back to the list").build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.delete_section(&id, cx)))
        });
        v_flex()
            .id("section-editor")
            .occlude()
            .w(px(204.))
            .p_2()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(style::border())
            .bg(style::panel())
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_section_editor(cx)))
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.close_section_editor(cx);
                }
            }))
            .child(Input::new(&self.sections.name))
            .child(icons)
            .child(
                h_flex().justify_between().items_center().child(div().children(delete)).child(
                    div()
                        .id("section-save")
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .text_xs()
                        .cursor_pointer()
                        .bg(style::panel_hover())
                        .hover(|d| d.bg(style::border()))
                        .child(save)
                        .on_click(cx.listener(|this, _, _, cx| this.save_section(cx))),
                ),
            )
            .into_any_element()
    }

    /// El cuadro que cuelga de una fila, si es el que está abierto.
    fn section_menu(&self, id: Option<&str>, cx: &mut Context<Self>) -> Menu {
        let edit = self.sections.edit.clone().filter(|e| e.id.as_deref() == id);
        Menu::new("section-menu", div().top_full().left_0().mt_1(), edit.map(|e| motion::body(cx, move |this, cx| this.section_editor(e.clone(), cx)))).over_web()
    }

    /// Opciones de "Move to section…" en el menú de una sesión.
    pub(super) fn section_choices(&self, uid: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let own = self.sections.own(uid).map(|s| s.id.clone());
        let choice = |k: usize, icon: &'static str, text: String, to: Option<String>, cx: &mut Context<Self>| {
            let (uid, on) = (uid.to_string(), own == to);
            menu_item(("row-to-section", k), icon, text.into())
                .when(on, |d| d.text_color(style::text()).child(div().flex_1()).child(icons::ui("check", px(11.), style::text())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.move_to_section(&uid, to.as_deref(), cx);
                }))
                .into_any_element()
        };
        let mut out = vec![div().px_2().py_1().text_xs().text_color(style::faint()).child("Move to section").into_any_element()];
        for (k, s) in self.sections.list.iter().enumerate() {
            out.push(choice(k, icon_of(s), s.name.clone(), Some(s.id.clone()), cx));
        }
        if own.is_some() {
            out.push(choice(self.sections.list.len(), "x", "No section".into(), None, cx));
        }
        out
    }

    // ── Barra izquierda ────────────────────────────────────────────────

    /// Las secciones con sus sesiones. Con muchas, se desplazan aparte de la lista general.
    pub(super) fn custom_sections(&self, now: Instant, cx: &mut Context<Self>) -> AnyElement {
        let tz = jiff::tz::TimeZone::system();
        let today = jiff::Zoned::now().date();
        let query = self.session_search.read(cx).value().trim().to_lowercase();
        let mut rows = Vec::new();
        for (k, mut shown) in self.sessions_by_section(now, cx).into_iter().enumerate() {
            shown.retain(|(i, info, _)| self.session_matches(&self.tabs[*i], info, &query, today, &tz, cx));
            // Buscando, solo las que tienen algo, y desplegadas.
            if !query.is_empty() && shown.is_empty() {
                continue;
            }
            let open = !query.is_empty() || !self.sections.list[k].folded;
            rows.push(self.section_row(k, &shown, open, cx));
            if open {
                rows.extend(self.section_tree(&shown, now, cx));
            }
        }
        div()
            .id("custom-sections")
            .flex_none()
            .max_h(relative(0.5))
            .overflow_y_scroll()
            .px_2()
            .child(
                v_flex()
                    .pt_0p5()
                    .gap_0p5()
                    .children(rows)
                    .when(query.is_empty(), |d| d.child(self.new_section_row(cx)))
                    .child(div().mx_2().my_1().h(px(1.)).bg(style::border())),
            )
            .into_any_element()
    }

    fn section_row(&self, k: usize, shown: &[Shown], open: bool, cx: &mut Context<Self>) -> AnyElement {
        let section = &self.sections.list[k];
        let id = section.id.clone();
        let group: SharedString = format!("own-section-{id}").into();
        // Plegada, su fila hace de la sesión que se está viendo.
        let here = !open && !self.organizer.shown && shown.iter().any(|(i, ..)| self.shown_session == Some(self.tabs[*i].id));
        let mark = loudest(shown).filter(|_| !open).and_then(|b| status_mark(usize::MAX - 1 - k, b, false));
        let color = if here { style::text() } else { style::muted() };
        let action = |name: &'static str, icon: &'static str, tip: SharedString| {
            div()
                .id(name)
                .flex_none()
                .p_0p5()
                .rounded_sm()
                .hover(|d| d.bg(style::border()))
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .child(icons::ui(icon, px(12.), style::muted()))
        };
        // El ícono se vuelve la flecha de plegar al pasar el cursor.
        let fold = {
            let (id, group) = (id.clone(), group.clone());
            let layer = |icon: &'static str, color| div().absolute().inset_0().child(icons::ui(icon, px(14.), color));
            div()
                .id("section-fold")
                .relative()
                .size(px(14.))
                .flex_none()
                .map(|d| match shown.is_empty() {
                    true => d.child(layer(icon_of(section), color)),
                    false => d
                        .child(layer(icon_of(section), color).group_hover(group.clone(), |s| s.invisible()))
                        .child(layer(if open { "chevron-down" } else { "chevron-right" }, style::muted()).invisible().group_hover(group, |s| s.visible()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle_section(&id, cx);
                        })),
                })
        };
        let (open_id, edit_id, menu_id, add_id, drop_id) = (id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
        h_flex()
            .id(group.clone())
            .group(group.clone())
            .relative()
            .pl_2()
            .pr_1()
            .py_1()
            .gap_2()
            .items_center()
            .rounded_md()
            .text_sm()
            .cursor_pointer()
            .when(here, |d| d.bg(style::panel_hover()))
            .hover(|d| d.bg(style::panel_hover()))
            .child(fold)
            .child(div().flex_1().min_w_0().truncate().child(section.name.clone()))
            .children(mark)
            .child(action("section-edit", "pencil", "Rename, change icon or delete".into()).invisible().group_hover(group, |s| s.visible()).on_click(cx.listener(
                move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.edit_section(Some(edit_id.clone()), window, cx);
                },
            )))
            .when(!shown.is_empty(), |d| d.child(div().flex_none().text_xs().text_color(style::faint()).child(shown.len().to_string())))
            .child(action("section-add", "plus", format!("New chat in {}", section.name).into()).on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.new_in_section(&add_id, window, cx);
            })))
            .child(self.section_menu(Some(&id), cx))
            .drag_over::<DraggedSession>(|s, _, _, _| s.bg(style::accent_alpha(0.18)))
            .on_drop(cx.listener(move |this, d: &DraggedSession, _, cx| this.move_to_section(&d.uid, Some(&drop_id), cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, window, cx| this.edit_section(Some(menu_id.clone()), window, cx)))
            .on_click(cx.listener(move |this, _, window, cx| this.open_section(&open_id, window, cx)))
            .into_any_element()
    }

    fn new_section_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .id("new-section")
            .relative()
            .px_2()
            .py_0p5()
            .gap_2()
            .items_center()
            .rounded_md()
            .text_xs()
            .text_color(style::faint())
            .cursor_pointer()
            .hover(|d| d.bg(style::panel_hover()).text_color(style::text()))
            .child(div().w(px(14.)).flex_none().flex().justify_center().child(icons::ui("plus", px(12.), style::faint())))
            .child("New section")
            .child(self.section_menu(None, cx))
            .on_click(cx.listener(|this, _, window, cx| this.edit_section(None, window, cx)))
    }

    /// Con la barra plegada: un ícono por sección, con lo que pide lo de adentro.
    pub(super) fn sections_rail(&self, now: Instant, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let inside = self.sessions_by_section(now, cx);
        self.sections
            .list
            .iter()
            .zip(inside)
            .enumerate()
            .map(|(k, (section, shown))| {
                let here = !self.organizer.shown && shown.iter().any(|(i, ..)| self.shown_session == Some(self.tabs[*i].id));
                let mark = loudest(&shown).and_then(|b| status_mark(usize::MAX - 1 - k, b, false));
                let (id, name) = (section.id.clone(), SharedString::from(section.name.clone()));
                div()
                    .id(("rail-section", k))
                    .p_1()
                    .rounded_md()
                    .cursor_pointer()
                    .when(here, |d| d.bg(style::panel_hover()))
                    .hover(|d| d.bg(style::panel_hover()))
                    .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
                    .child(mark.unwrap_or_else(|| icons::ui(icon_of(section), px(15.), style::muted()).into_any_element()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        // Aquí no hay nada que plegar.
                        if !here {
                            this.open_section(&id, window, cx);
                        }
                    }))
                    .into_any_element()
            })
            .collect()
    }

    /// Un par de secciones con sesiones, para las capturas.
    #[cfg(feature = "screenshot")]
    pub(super) fn demo_sections(&mut self, editing: bool, window: &mut Window, cx: &mut Context<Self>) {
        let uids: Vec<String> = self.tabs.iter().filter_map(|t| self.tab_uid(t, cx)).collect();
        for uid in uids.iter().rev().take(3) {
            self.sections.put(uid, Some("bugs"));
        }
        let id = self.sections.create("Guesty", "briefcase");
        self.sections.put(&uids[0], Some(&id));
        if editing {
            self.edit_section(Some(id), window, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{CustomSection, ICONS, holder, icon_of, put};
    use gpui_kit::{AssetSource, assets::AllAssets};

    fn section(id: &str, sessions: &[&str]) -> CustomSection {
        CustomSection { id: id.into(), name: id.into(), sessions: sessions.iter().map(|s| s.to_string()).collect(), ..Default::default() }
    }

    #[test]
    fn what_a_session_opens_shows_with_it() {
        let list = [section("bugs", &["a"]), section("guesty", &["c"])];
        let opener = |uid: &str| match uid {
            "b" => Some("a".to_string()),
            "c" => Some("b".to_string()),
            "d" => Some("c".to_string()),
            // Un ciclo no se queda dando vueltas.
            "x" => Some("y".to_string()),
            "y" => Some("x".to_string()),
            _ => None,
        };
        assert_eq!(holder(&list, "a", opener), Some(0));
        assert_eq!(holder(&list, "b", opener), Some(0));
        // La que se puso a mano gana a la de quien la abrió.
        assert_eq!(holder(&list, "c", opener), Some(1));
        assert_eq!(holder(&list, "d", opener), Some(1));
        assert_eq!(holder(&list, "x", opener), None);
        assert_eq!(holder(&list, "z", opener), None);
    }

    #[test]
    fn a_session_is_in_one_section_at_most() {
        let mut list = [section("bugs", &["a", "b"]), section("guesty", &[])];
        put(&mut list, "a", Some("guesty"));
        put(&mut list, "a", Some("guesty"));
        assert_eq!((list[0].sessions.join(" "), list[1].sessions.join(" ")), ("b".into(), "a".into()));
        put(&mut list, "a", None);
        assert!(list[1].sessions.is_empty());
    }

    #[test]
    fn every_icon_exists_and_an_unknown_one_falls_back() {
        for name in ICONS {
            assert!(AllAssets.load(&format!("icons/{name}.svg")).ok().flatten().is_some(), "missing bundled icon: {name}");
        }
        assert_eq!(icon_of(&CustomSection { icon: "nope".into(), ..Default::default() }), ICONS[0]);
        assert_eq!(icon_of(&CustomSection { icon: "bug".into(), ..Default::default() }), "bug");
    }
}
