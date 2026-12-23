//! Barra izquierda por estado: lo que te necesita, lo que trabaja, lo que está
//! listo, lo pospuesto y lo terminado.
//!
//! Posponer y terminar no cierran nada: la sesión sigue abierta, solo cambia de
//! sección. Vuelve sola cuando pide algo, acaba un turno o le escribes.

use super::*;
use crate::palette::{Entry, Group, Icon, Run};

/// Sección de la barra a la que pertenece una sesión abierta.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Section {
    NeedsYou,
    Working,
    Ready,
    Snoozed,
    Settled,
}

impl Section {
    pub(crate) const ALL: [Section; 5] = [Section::NeedsYou, Section::Working, Section::Ready, Section::Snoozed, Section::Settled];

    pub(super) fn label(self) -> &'static str {
        match self {
            Section::NeedsYou => "Needs you",
            Section::Working => "Working",
            Section::Ready => "Ready",
            Section::Snoozed => "Snoozed",
            Section::Settled => "Settled",
        }
    }

    fn color(self) -> Hsla {
        match self {
            Section::NeedsYou => style::accent().into(),
            _ => style::muted().into(),
        }
    }

    /// Empieza plegada (solo título y cuántas hay).
    pub(super) fn folds(self) -> bool {
        matches!(self, Section::Snoozed | Section::Settled)
    }

    /// `until`: hora (Unix) hasta la que está pospuesta. Pedir algo siempre gana;
    /// una terminada que se puso a trabajar se ve trabajando.
    pub(super) fn of(badge: SessionBadge, until: Option<i64>, settled: bool, now: i64) -> Section {
        match badge {
            SessionBadge::NeedsYou => Section::NeedsYou,
            _ if until.is_some_and(|t| t > now) => Section::Snoozed,
            SessionBadge::Working => Section::Working,
            _ if settled => Section::Settled,
            _ => Section::Ready,
        }
    }
}

/// Menú de una fila (clic derecho, o el reloj para ir directo a posponer).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RowMenu {
    Actions,
    Snooze,
    /// A qué sección propia pasarla.
    Section,
}

/// Lo último que se hizo en la barra, por si fue sin querer.
pub(super) struct Undo {
    label: String,
    back: Vec<UndoStep>,
    /// Para que el temporizador de un aviso viejo no quite uno nuevo.
    serial: usize,
}

pub(super) enum UndoStep {
    /// Deja la sesión como estaba: pospuesta hasta / terminada desde.
    Shelf { uid: String, snoozed: Option<i64>, settled: Option<i64> },
    Reopen(Box<SavedSession>),
    Close { uid: String },
    Pin { line: String, pinned: bool },
    /// Nombre anterior de un objetivo.
    Goal { line: String, name: String, named: bool },
    /// Devuelve la sesión a su objetivo, aunque se haya quitado al quedar vacío.
    Move { uid: String, line: Box<crate::lines::Line> },
    /// La sección propia en la que estaba (`None`: en ninguna).
    Section { uid: String, section: Option<String> },
    /// Quita una sección que se creó sola, si quedó vacía.
    DropSection(String),
    /// Devuelve a su lugar una sección borrada.
    RestoreSection { at: usize, section: Box<state::CustomSection> },
}

const UNDO_FOR: Duration = Duration::from_secs(10);

/// Datos de una fila, iguales para chats y terminales.
pub(super) struct SessionInfo {
    pub uid: String,
    pub harness: Harness,
    pub title: SharedString,
    pub status: &'static str,
    pub badge: SessionBadge,
    pub cwd: PathBuf,
    pub worktree: Option<String>,
    pub can_rename: bool,
    /// Líneas agregadas y quitadas por el agente en este chat.
    pub changed: (usize, usize),
}

/// "now", "5m", "3h", "2d".
pub(crate) fn short_age(secs: i64) -> String {
    match secs.max(0) {
        s if s < 60 => "now".into(),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86_400 => format!("{}h", s / 3600),
        s => format!("{}d", s / 86_400),
    }
}

/// Cuánto falta, redondeado hacia arriba (59 min 10 s son "60m").
pub(super) fn time_left(secs: i64) -> String {
    match secs.max(1) {
        s if s <= 3600 => format!("{}m left", (s + 59) / 60),
        s if s <= 86_400 => format!("{}h left", (s + 3599) / 3600),
        s => format!("{}d left", (s + 86_399) / 86_400),
    }
}

/// Opciones de posponer con su hora.
fn snooze_options(now: &jiff::Zoned) -> Vec<(&'static str, i64)> {
    let secs = now.timestamp().as_second();
    let nine = |days: i64| {
        now.date()
            .checked_add(jiff::Span::new().days(days))
            .ok()
            .and_then(|d| d.at(9, 0, 0, 0).to_zoned(now.time_zone().clone()).ok())
            .map(|z| z.timestamp().as_second())
    };
    let to_monday = 7 - now.weekday().to_monday_zero_offset() as i64;
    let mut out = vec![("1 hour", secs + 3600), ("3 hours", secs + 3 * 3600)];
    out.extend(nine(1).map(|t| ("Tomorrow, 9:00", t)));
    // En domingo, "mañana" ya es el lunes.
    if to_monday > 1 {
        out.extend(nine(to_monday).map(|t| ("Monday, 9:00", t)));
    }
    out
}

/// "5", "1.5" o "0,5" horas → segundos. Hasta un año.
fn hours(text: &str) -> Option<i64> {
    let h: f64 = text.trim().trim_end_matches(['h', 'H']).trim().replace(',', ".").parse().ok()?;
    (h.is_finite() && h > 0. && h <= 24. * 366.).then(|| (h * 3600.).round().max(60.) as i64)
}

/// Una opción de los menús de la barra.
pub(super) fn menu_item(id: impl Into<ElementId>, icon: &'static str, text: SharedString) -> Stateful<Div> {
    h_flex()
        .id(id)
        .gap_2()
        .px_2()
        .py_1()
        .items_center()
        .rounded_md()
        .text_xs()
        .cursor_pointer()
        .text_color(style::muted())
        .hover(|d| d.bg(style::panel_hover()).text_color(style::text()))
        .child(icons::ui(icon, px(12.), style::faint()))
        .child(text)
}

impl ProjectView {
    // ── Posponer, terminar, cerrar ─────────────────────────────────────

    pub(super) fn section_of(&self, uid: &str, badge: SessionBadge) -> Section {
        Section::of(badge, self.snoozed.get(uid).copied(), self.settled.contains_key(uid), jiff::Timestamp::now().as_second())
    }

    pub(super) fn shelf_step(&self, uid: &str) -> UndoStep {
        UndoStep::Shelf { uid: uid.into(), snoozed: self.snoozed.get(uid).copied(), settled: self.settled.get(uid).copied() }
    }

    pub(super) fn snooze(&mut self, uid: &str, until: i64, cx: &mut Context<Self>) {
        let step = self.shelf_step(uid);
        self.settled.remove(uid);
        self.snoozed.insert(uid.into(), until);
        let left = time_left(until - jiff::Timestamp::now().as_second());
        self.offer_undo(format!("Snoozed, {left}"), vec![step], cx);
        self.shelf_changed(cx);
    }

    pub(super) fn settle(&mut self, uid: &str, cx: &mut Context<Self>) {
        let step = self.shelf_step(uid);
        self.snoozed.remove(uid);
        self.unseen_done.remove(uid);
        self.settled.insert(uid.into(), jiff::Timestamp::now().as_second());
        self.offer_undo("Settled".into(), vec![step], cx);
        self.shelf_changed(cx);
    }

    /// Devuelve la sesión a su sección normal (a mano, o porque pasó algo en ella).
    pub(super) fn unshelve(&mut self, uid: &str, cx: &mut Context<Self>) {
        let was = self.snoozed.remove(uid).is_some() | self.settled.remove(uid).is_some();
        if was {
            self.shelf_changed(cx);
        }
    }

    /// Las pospuestas cuya hora ya llegó vuelven como novedad.
    pub(super) fn wake_snoozed(&mut self, cx: &mut Context<Self>) -> bool {
        let now = jiff::Timestamp::now().as_second();
        let due: Vec<String> = self.snoozed.iter().filter(|(_, t)| **t <= now).map(|(u, _)| u.clone()).collect();
        for uid in &due {
            self.snoozed.remove(uid);
            if !self.is_session_shown(uid, cx) {
                self.unseen_done.insert(uid.clone());
            }
        }
        if !due.is_empty() {
            self.shelf_changed(cx);
        }
        !due.is_empty()
    }

    pub(super) fn shelf_changed(&mut self, cx: &mut Context<Self>) {
        self.row_menu = None;
        self.persist(cx);
        cx.notify();
    }

    pub(super) fn offer_undo(&mut self, label: String, back: Vec<UndoStep>, cx: &mut Context<Self>) {
        self.undo_serial += 1;
        let serial = self.undo_serial;
        self.undo = Some(Undo { label, back, serial });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(UNDO_FOR).await;
            let _ = this.update(cx, |this, cx| {
                if this.undo.as_ref().is_some_and(|u| u.serial == serial) {
                    this.undo = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn run_undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(undo) = self.undo.take() else { return };
        // Varias a la vez vuelven sin mostrarse: si no, arrancarían todas y quedarías en la última.
        let behind = self.organizer.shown || undo.back.iter().filter(|s| matches!(s, UndoStep::Reopen(_))).count() > 1;
        for step in undo.back {
            match step {
                UndoStep::Shelf { uid, snoozed, settled } => {
                    match snoozed {
                        Some(t) => self.snoozed.insert(uid.clone(), t),
                        None => self.snoozed.remove(&uid),
                    };
                    match settled {
                        Some(t) => self.settled.insert(uid, t),
                        None => self.settled.remove(&uid),
                    };
                }
                UndoStep::Reopen(saved) => {
                    // Si entre tanto se reabrió por otro lado, no se duplica.
                    if self.tabs.iter().any(|t| self.tab_uid(t, cx) == saved.uid) {
                        continue;
                    }
                    self.previous.retain(|p| p.uid != saved.uid);
                    self.previous.insert(0, *saved);
                    self.resume_with(0, behind, behind, window, cx);
                }
                UndoStep::Close { uid } => {
                    if let Some(i) = self.tabs.iter().position(|t| self.tab_uid(t, cx).as_deref() == Some(uid.as_str())) {
                        self.close_tab(i, window, cx);
                    }
                }
                UndoStep::Pin { line, pinned } => self.set_pinned(line, pinned),
                UndoStep::Goal { line, name, named } => {
                    if let Some(l) = self.lines.get_mut(&line) {
                        l.name = name;
                        l.named = named;
                    }
                    self.lines.save();
                }
                UndoStep::Move { uid, line } => {
                    let id = line.id.clone();
                    if self.lines.get(&id).is_none() {
                        let mut line = *line;
                        line.sessions.clear();
                        self.lines.lines.push(line);
                    }
                    self.move_session_to(&uid, &id, cx);
                }
                UndoStep::Section { uid, section } => self.sections.put(&uid, section.as_deref()),
                UndoStep::DropSection(id) => self.sections.list.retain(|s| s.id != id || !s.sessions.is_empty()),
                UndoStep::RestoreSection { at, section } => self.sections.restore(at, *section),
            }
        }
        self.shelf_changed(cx);
    }

    /// Cierra una sesión desde la barra; se puede deshacer si hay cómo retomarla.
    pub(super) fn close_session(&mut self, tab_id: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_sessions(vec![tab_id], window, cx);
    }

    pub(super) fn close_sessions(&mut self, ids: Vec<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let mut back = Vec::new();
        let count = ids.len();
        for id in ids {
            let Some(i) = self.tabs.iter().position(|t| t.id == id) else { continue };
            let step = self.tab_uid(&self.tabs[i], cx).map(|uid| self.shelf_step(&uid));
            if let Some(saved) = self.saved_session(&self.tabs[i], cx) {
                back.push(UndoStep::Reopen(Box::new(saved)));
                back.extend(step);
            }
            self.close_tab(i, window, cx);
        }
        self.row_menu = None;
        if !back.is_empty() {
            self.offer_undo(if count == 1 { "Closed".into() } else { format!("Closed {count} sessions") }, back, cx);
        }
        cx.notify();
    }

    // ── Buscador ⌘K ────────────────────────────────────────────────────

    /// Lo que aporta este proyecto al buscador. `other`: su nombre, si no es el que está a la vista.
    pub(crate) fn palette_entries(&self, other: Option<&str>, cx: &App) -> Vec<Entry> {
        let now = Instant::now();
        let session = |uid: &str| Run::Session { root: self.root.clone(), uid: uid.into() };
        let mut open: Vec<(usize, jiff::Timestamp, Entry)> = self
            .tabs
            .iter()
            .filter_map(|tab| {
                let info = self.session_info(tab, now, cx)?;
                let section = self.section_of(&info.uid, info.badge);
                let place = other.map(String::from).or_else(|| self.branch_label(&info)).unwrap_or_default();
                let detail = if place.is_empty() { section.label().to_string() } else { format!("{place} · {}", section.label()) };
                let rank = Section::ALL.iter().position(|s| *s == section).unwrap_or(0);
                let entry = Entry { group: Group::Sessions, icon: Icon::Agent(info.harness), title: info.title.to_string(), detail, run: session(&info.uid) };
                Some((rank, self.session_last_active(tab, cx), entry))
            })
            .collect();
        open.sort_by_key(|(rank, at, _)| (*rank, std::cmp::Reverse(*at)));
        let mut out: Vec<Entry> = open.into_iter().map(|(_, _, e)| e).collect();
        // Cerradas: una por línea, la última sesión que tuvo.
        let live = self.trains(cx);
        for line in &self.lines.lines {
            if line.sessions.iter().any(|s| live.contains_key(&s.uid)) {
                continue;
            }
            let Some(last) = line.sessions.iter().max_by_key(|s| s.last_active) else { continue };
            let Some(harness) = Harness::from_key(&last.harness) else { continue };
            let when = ago(last.last_active);
            let detail = other.map(|o| format!("{o} · {when}")).unwrap_or(when);
            out.push(Entry { group: Group::Closed, icon: Icon::Agent(harness), title: line.name.clone(), detail, run: session(&last.uid) });
        }
        if other.is_some() {
            return out;
        }
        let key = |mac: &'static str, rest: &'static str| if cfg!(target_os = "macos") { mac } else { rest };
        out.extend(self.available_harnesses(cx).into_iter().filter(|h| *h != Harness::Shell).map(|h| Entry {
            group: Group::Actions,
            icon: Icon::Agent(h),
            title: format!("New {} session", h.label()),
            detail: String::new(),
            run: Run::NewSession(h),
        }));
        let shown = self.shown_session.and_then(|id| self.tabs.iter().find(|t| t.id == id));
        if let Some(info) = shown.and_then(|t| self.session_info(t, now, cx)) {
            if matches!(self.section_of(&info.uid, info.badge), Section::Ready) {
                out.push(Entry::action("circle-check", "Settle this session", "", Run::SettleCurrent));
            }
            out.push(Entry::action("clock", "Snooze this session…", "", Run::SnoozeCurrent));
        }
        if shown.is_some_and(|t| matches!(t.kind, TabKind::Chat { .. })) {
            out.push(Entry::action("search", "Find in this chat", key("⌘F", "Ctrl+F"), Run::FindInChat));
        }
        out.push(Entry::action("columns-3", "Compare models on one task…", "", Run::Compare));
        out.extend(self.comparisons.iter().rev().map(|c| {
            Entry::action("columns-3", &format!("Comparison: {}", crate::lines::short(&c.task, 60)), "", Run::OpenComparison(c.id.clone()))
        }));
        out.push(Entry::action("terminal", "New terminal", key("⌘T", "Ctrl+Shift+T"), Run::NewTerminal));
        out.push(Entry::action("search", "Search in project", key("⌘⇧F", "Ctrl+Shift+F"), Run::SearchProject));
        out.push(Entry::action("list-tree", "Open the organizer", "", Run::Organizer));
        out.extend(self.sections.list.iter().map(|s| {
            Entry::action(sections::icon_of(s), &format!("New chat in {}", s.name), "", Run::NewInSection(s.id.clone()))
        }));
        out.push(Entry::action("plus", "New section…", "", Run::NewSection));
        out.push(Entry::action("route", "Open the map", "", Run::Map));
        out.push(Entry::action("globe", "Browser", key("⌘⇧B", "Ctrl+Shift+B"), Run::Browser));
        out.push(Entry::action("panel-left", "Toggle sidebar", key("⌘B", "Ctrl+B"), Run::ToggleSidebar));
        out.push(Entry::action("panel-right", "Toggle right column", key("⌘⌥B", "Ctrl+Alt+B"), Run::ToggleRight));
        out.extend(self.visible_panels(cx).into_iter().map(|p| Entry::action(p.icon(), &format!("Show {}", p.label()), "", Run::Panel(p))));
        out
    }

    pub(crate) fn go_to_session(&mut self, uid: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_session(uid, window, cx);
    }

    pub(crate) fn run_palette(&mut self, run: Run, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.shown_session.and_then(|id| self.tabs.iter().find(|t| t.id == id));
        let shown = shown.and_then(|t| Some((t.id, self.tab_uid(t, cx)?)));
        match run {
            Run::File(path) => self.open_file(path, window, cx),
            Run::NewSession(h) => self.launch(h, window, cx),
            Run::Panel(p) => self.show_section(p, cx),
            Run::ToggleRight => self.toggle_right_column(cx),
            Run::SettleCurrent => {
                if let Some((_, uid)) = shown {
                    self.settle(&uid, cx);
                }
            }
            Run::SnoozeCurrent => {
                if let Some((id, _)) = shown {
                    // El menú sale en su fila: la barra y su sección tienen que verse.
                    self.left_collapsed = false;
                    self.sessions_archived_view = false;
                    self.open_row_menu(id, RowMenu::Snooze, window, cx);
                }
            }
            Run::FindInChat => {
                if let Some(chat) = shown.and_then(|(_, uid)| self.chat_view_of(&uid, cx)) {
                    chat.update(cx, |v, cx| v.open_find(window, cx));
                }
            }
            Run::Compare => self.open_compare_modal(window, cx),
            Run::OpenComparison(id) => {
                if let Some(c) = self.comparisons.iter().find(|c| c.id == id).cloned() {
                    self.open_comparison(c, window, cx);
                }
            }
            Run::SearchProject => self.open_search(window, cx),
            Run::NewTerminal => self.open_terminal(Harness::Shell, window, cx),
            Run::Browser => self.open_browser(window, cx),
            Run::Map => self.open_board(None, window, cx),
            Run::Organizer => self.open_organizer(window, cx),
            Run::NewInSection(id) => self.new_in_section(&id, window, cx),
            Run::NewSection => {
                self.left_collapsed = false;
                self.sessions_archived_view = false;
                self.edit_section(None, window, cx);
            }
            Run::ToggleSidebar => self.toggle_sidebar(cx),
            _ => {}
        }
    }

    // ── Datos de cada fila ─────────────────────────────────────────────

    pub(super) fn session_info(&self, tab: &Tab, now: Instant, cx: &App) -> Option<SessionInfo> {
        match &tab.kind {
            TabKind::Terminal { view, harness, worktree, custom_name, cwd, .. } => {
                let t = view.read(cx);
                let (status, badge) = terminal_status(t, now, self.unseen_done.contains(&t.uid));
                Some(SessionInfo {
                    uid: t.uid.clone(),
                    harness: *harness,
                    title: custom_name.as_ref().filter(|s| !s.is_empty()).map(|s| SharedString::from(s.clone())).unwrap_or_else(|| t.auto_title()),
                    status,
                    badge,
                    cwd: cwd.clone(),
                    worktree: worktree.clone(),
                    can_rename: true,
                    changed: (0, 0),
                })
            }
            TabKind::Chat { view, harness } => {
                let v = view.read(cx);
                let (status, badge) = chat_status(v, self.unseen_done.contains(&v.uid));
                let title = v
                    .title
                    .clone()
                    .or_else(|| v.first_prompt().map(|p| crate::lines::short(p, 40)))
                    .unwrap_or_else(|| format!("{} · chat", harness.label()));
                Some(SessionInfo {
                    uid: v.uid.clone(),
                    harness: *harness,
                    title: title.into(),
                    status,
                    badge,
                    cwd: v.workdir.clone(),
                    worktree: None,
                    can_rename: false,
                    changed: v.lines_changed(),
                })
            }
            _ => None,
        }
    }

    /// Rama de la carpeta de la sesión, sin tocar el disco (se pinta en cada cuadro).
    pub(super) fn branch_label(&self, info: &SessionInfo) -> Option<String> {
        info.worktree
            .clone()
            .or_else(|| self.git.worktrees.iter().find(|w| w.path == info.cwd).and_then(|w| w.branch.clone()))
            .or_else(|| (info.cwd == self.root).then(|| self.git.branch.clone()).flatten())
    }

    /// Su rama, si no es la que tiene puesta la carpeta del proyecto.
    pub(super) fn own_branch(&self, info: &SessionInfo) -> Option<String> {
        self.branch_label(info).filter(|b| Some(b) != self.git.branch.as_ref())
    }

    /// ¿Pasa la búsqueda, el filtro de fecha y el de línea?
    pub(super) fn session_matches(&self, tab: &Tab, info: &SessionInfo, query: &str, today: jiff::civil::Date, tz: &jiff::tz::TimeZone, cx: &App) -> bool {
        let line = self.lines.line_of(&info.uid);
        if let Some(only) = &self.line_filter {
            // La línea elegida y sus sub-líneas.
            let mut at = line;
            let mut hops = 0;
            loop {
                match at {
                    Some(l) if &l.id == only => break,
                    Some(l) if hops < 8 => {
                        hops += 1;
                        at = l.parent.as_deref().and_then(|p| self.lines.get(p));
                    }
                    _ => return false,
                }
            }
        }
        if self.session_filter != DateFilter::All && !self.session_filter.matches(self.session_last_active(tab, cx), today, tz) {
            return false;
        }
        query.is_empty()
            || info.title.to_lowercase().contains(query)
            || info.harness.label().to_lowercase().contains(query)
            || self.branch_label(info).is_some_and(|b| b.to_lowercase().contains(query))
            || line.is_some_and(|l| l.name.to_lowercase().contains(query))
    }

    /// Primeras opciones del menú de filtros: cómo agrupar y, por estado, qué línea ver.
    pub(super) fn group_by_items(&self, cx: &mut Context<Self>) -> Div {
        let row = |id: SharedString, text: String, on: bool| {
            h_flex()
                .id(id)
                .gap_2()
                .px_2()
                .py_1()
                .rounded_md()
                .text_xs()
                .cursor_pointer()
                .text_color(if on { style::text() } else { style::muted() })
                .hover(|d| d.bg(style::panel_hover()).text_color(style::text()))
                .child(div().w(px(12.)).flex_none().when(on, |d| d.child(icons::ui("check", px(11.), style::text()))))
                .child(div().flex_1().min_w_0().truncate().child(text))
        };
        let group = |by_line: bool, text: &str, cx: &mut Context<Self>| {
            row(format!("group-{by_line}").into(), text.into(), self.group_by_line == by_line).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.group_by_line = by_line;
                this.line_filter = None;
                this.session_filter_menu = false;
                this.persist(cx);
                cx.notify();
            }))
        };
        let mut out = v_flex().child(group(true, "Group by goal", cx)).child(group(false, "Group by status", cx));
        // Las líneas con alguna sesión abierta.
        let live = self.trains(cx);
        let lines: Vec<(String, String)> = self
            .lines
            .ordered(true)
            .into_iter()
            .filter(|(l, _)| l.sessions.iter().any(|s| live.contains_key(&s.uid)))
            .map(|(l, _)| (l.id.clone(), l.name.clone()))
            .collect();
        if !self.group_by_line && lines.len() > 1 {
            let all = row("line-any".into(), "Every line".into(), self.line_filter.is_none()).on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.line_filter = None;
                this.session_filter_menu = false;
                cx.notify();
            }));
            let rows: Vec<_> = lines
                .into_iter()
                .map(|(id, name)| {
                    let on = self.line_filter.as_ref() == Some(&id);
                    row(format!("line-only-{id}").into(), name, on).on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.line_filter = Some(id.clone());
                        this.session_filter_menu = false;
                        cx.notify();
                    }))
                })
                .collect();
            out = out
                .child(div().my_1().h(px(1.)).bg(style::border()))
                .child(div().id("line-filter-list").max_h(px(170.)).overflow_y_scroll().child(v_flex().child(all).children(rows)));
        }
        out
    }

    // ── Lista ──────────────────────────────────────────────────────────

    pub(super) fn sessions_by_status(&self, now: Instant, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let tz = jiff::tz::TimeZone::system();
        let today = jiff::Zoned::now().date();
        let query = self.session_search.read(cx).value().trim().to_lowercase();
        let mut groups: Vec<Vec<usize>> = vec![Vec::new(); Section::ALL.len()];
        let mut above = false;
        for (i, tab) in self.tabs.iter().enumerate() {
            let Some(info) = self.session_info(tab, now, cx) else { continue };
            if !self.session_matches(tab, &info, &query, today, &tz, cx) {
                continue;
            }
            let section = self.section_of(&info.uid, info.badge);
            if !section.folds() && self.custom_section_of(&info.uid).is_some() {
                above = true;
                continue;
            }
            let k = Section::ALL.iter().position(|s| *s == section).unwrap_or(0);
            groups[k].push(i);
        }
        if groups.iter().all(Vec::is_empty) {
            let filtered = self.session_filter != DateFilter::All || !query.is_empty() || self.line_filter.is_some();
            return match filtered && !above && self.tabs.iter().any(|t| is_session(&t.kind)) {
                true => vec![self.no_matches(cx)],
                false => Vec::new(),
            };
        }
        let mut out = Vec::new();
        for (section, rows) in Section::ALL.into_iter().zip(groups) {
            out.extend(self.section_rows(section, rows, !query.is_empty(), now, cx));
        }
        out
    }

    /// El título de una sección y, si está desplegada, sus sesiones (posiciones en `tabs`).
    pub(super) fn section_rows(&self, section: Section, mut rows: Vec<usize>, unfold: bool, now: Instant, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if rows.is_empty() {
            return Vec::new();
        }
        let uid = |i: usize| self.tab_uid(&self.tabs[i], cx).unwrap_or_default();
        let pinned = |i: usize| self.lines.line_of(&uid(i)).is_some_and(|l| self.pinned_lines.contains(&l.id));
        match section {
            // Las que trabajan cambian de hora a cada rato: se quedan en su sitio.
            Section::NeedsYou | Section::Working => rows.sort_by_cached_key(|i| (!pinned(*i), *i)),
            Section::Ready | Section::Settled => {
                rows.sort_by_cached_key(|i| (!pinned(*i), std::cmp::Reverse(self.session_last_active(&self.tabs[*i], cx))))
            }
            Section::Snoozed => rows.sort_by_cached_key(|i| self.snoozed.get(&uid(*i)).copied()),
        }
        // Una búsqueda enseña también lo plegado.
        let open = !section.folds() || unfold || self.open_sections.contains(&section);
        let mut out = vec![self.section_header(section, rows.iter().map(|i| self.tabs[*i].id).collect(), open, cx)];
        if open {
            out.extend(rows.into_iter().filter_map(|i| self.session_row(i, &self.tabs[i], now, &session_tree::Spot::default(), cx)));
        }
        out
    }

    fn section_header(&self, section: Section, ids: Vec<usize>, open: bool, cx: &mut Context<Self>) -> AnyElement {
        let label = section.label();
        let group: SharedString = format!("section-{label}").into();
        let count = ids.len();
        h_flex()
            .id(group.clone())
            .group(group.clone())
            .mt_2()
            .px_2()
            .py_0p5()
            .gap_1()
            .items_center()
            .text_xs()
            .text_color(section.color())
            .child(label)
            .child(div().text_color(style::faint()).child(count.to_string()))
            .child(div().flex_1())
            .when(section == Section::Settled, |d| {
                d.child(
                    div()
                        .id("settled-close-all")
                        .invisible()
                        .group_hover(group, |s| s.visible())
                        .px_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .text_color(style::faint())
                        .hover(|d| d.text_color(style::text()).bg(style::panel_hover()))
                        .tooltip(|window, cx| Tooltip::new("Close every settled session. They stay in Archived.").build(window, cx))
                        .child("Close all")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.close_sessions(ids.clone(), window, cx);
                        })),
                )
            })
            .when(section.folds(), |d| {
                d.cursor_pointer()
                    .rounded_sm()
                    .hover(|d| d.text_color(style::text()))
                    .child(icons::ui(if open { "chevron-down" } else { "chevron-right" }, px(11.), style::faint()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        match this.open_sections.iter().position(|s| *s == section) {
                            Some(i) => drop(this.open_sections.remove(i)),
                            None => this.open_sections.push(section),
                        }
                        cx.notify();
                    }))
            })
            .into_any_element()
    }

    pub(super) fn no_matches(&self, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .px_2()
            .py_2()
            .gap_2()
            .items_center()
            .text_xs()
            .text_color(style::faint())
            .child("No sessions match this filter.")
            .child(
                div()
                    .id("session-filter-reset")
                    .cursor_pointer()
                    .text_color(style::text())
                    .hover(|d| d.text_color(style::text()))
                    .child("Show all")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.session_filter = DateFilter::All;
                        this.line_filter = None;
                        this.session_search.update(cx, |s, cx| s.set_value(String::new(), window, cx));
                        this.persist(cx);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// Segunda línea, solo si hay algo que contar: qué te pide o qué hace ahora y, en
    /// la sesión abierta, en qué rama trabaja cuando no es la de la carpeta.
    pub(super) fn session_doing(&self, tab: &Tab, info: &SessionInfo, selected: bool, cx: &App) -> Option<Div> {
        let activity = match &tab.kind {
            TabKind::Chat { view, .. } => view.read(cx).activity(),
            _ => None,
        };
        let needs_you = info.badge == SessionBadge::NeedsYou;
        let activity = activity.or_else(|| needs_you.then(|| info.status.to_string()));
        let branch = self.own_branch(info).filter(|_| selected);
        if activity.is_none() && branch.is_none() {
            return None;
        }
        let both = activity.is_some() && branch.is_some();
        Some(
            h_flex()
                .gap_1()
                .items_center()
                .text_size(px(11.))
                .text_color(style::faint())
                .when_some(branch, |d, b| d.child(icons::ui("git-branch", px(10.), style::faint())).child(div().min_w_0().truncate().child(b)))
                .when(both, |d| d.child("·"))
                .when_some(activity, |d, a| {
                    d.child(div().min_w_0().truncate().when(both, |d| d.flex_none().max_w(px(110.))).when(needs_you, |d| d.text_color(style::accent())).child(a))
                }),
        )
    }

    /// A la derecha de la fila: hace cuánto, o cuánto le falta si está pospuesta.
    pub(super) fn session_when(&self, tab: &Tab, info: &SessionInfo, cx: &App) -> String {
        let now = jiff::Timestamp::now().as_second();
        match self.section_of(&info.uid, info.badge) {
            Section::Snoozed => time_left(self.snoozed.get(&info.uid).copied().unwrap_or(0) - now),
            _ => short_age(now - self.session_last_active(tab, cx).as_second()),
        }
    }

    // ── Menú de fila ───────────────────────────────────────────────────

    pub(super) fn open_row_menu(&mut self, tab_id: usize, menu: RowMenu, window: &mut Window, cx: &mut Context<Self>) {
        let just_closed = self.row_menu_closed.is_some_and(|(id, t)| id == tab_id && t.elapsed() < Duration::from_millis(300));
        let same = self.row_menu == Some((tab_id, menu));
        self.row_menu = (!same && !just_closed).then_some((tab_id, menu));
        self.snooze_hours.update(cx, |s, cx| s.set_value(String::new(), window, cx));
        cx.notify();
    }

    pub(super) fn snooze_typed(&mut self, cx: &mut Context<Self>) {
        let Some((tab_id, _)) = self.row_menu else { return };
        let Some(secs) = hours(&self.snooze_hours.read(cx).value()) else { return };
        let Some(uid) = self.tabs.iter().find(|t| t.id == tab_id).and_then(|t| self.tab_uid(t, cx)) else { return };
        self.snooze(&uid, jiff::Timestamp::now().as_second() + secs, cx);
    }

    /// El menú de la sesión `tab_id`, con sus datos de ahora.
    pub(super) fn row_menu_of(&self, tab_id: usize, menu: RowMenu, cx: &mut Context<Self>) -> AnyElement {
        let info = self.tabs.iter().find(|t| t.id == tab_id).and_then(|t| self.session_info(t, Instant::now(), cx));
        match info {
            Some(info) => self.row_menu_popup(tab_id, &info, menu, cx),
            None => div().into_any_element(),
        }
    }

    fn row_menu_popup(&self, tab_id: usize, info: &SessionInfo, menu: RowMenu, cx: &mut Context<Self>) -> AnyElement {
        let section = self.section_of(&info.uid, info.badge);
        let line = self.lines.line_of(&info.uid).map(|l| l.id.clone());
        let pinned = line.as_ref().is_some_and(|l| self.pinned_lines.contains(l));
        let body = v_flex()
            .id("session-row-menu")
            .occlude()
            .w(px(184.))
            .p_1()
            .rounded_lg()
            .border_1()
            .border_color(style::border())
            .bg(style::panel())
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                if this.row_menu.take().is_some() {
                    this.row_menu_closed = Some((tab_id, Instant::now()));
                    this.left_peek = false;
                    cx.notify();
                }
            }));
        if menu == RowMenu::Snooze {
            let options = snooze_options(&jiff::Zoned::now());
            return body
                .child(div().px_2().py_1().text_xs().text_color(style::faint()).child("Snooze for"))
                .children(options.into_iter().map(|(label, until)| {
                    let uid = info.uid.clone();
                    menu_item(label, "clock", label.into()).on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.snooze(&uid, until, cx);
                    }))
                }))
                .child(div().px_1().pt_1().child(Input::new(&self.snooze_hours)))
                .into_any_element();
        }
        if menu == RowMenu::Section {
            return body.children(self.section_choices(&info.uid, cx)).into_any_element();
        }
        let shelved = matches!(section, Section::Snoozed | Section::Settled);
        let busy = matches!(info.badge, SessionBadge::Working | SessionBadge::NeedsYou);
        let (settle_uid, wake_uid) = (info.uid.clone(), info.uid.clone());
        body.when(!shelved && !busy, |d| {
            d.child(menu_item("row-settle", "circle-check", "Settle".into()).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.settle(&settle_uid, cx);
            })))
        })
        .when(shelved, |d| {
            let text = if section == Section::Snoozed { "Wake now" } else { "Un-settle" };
            d.child(menu_item("row-wake", "undo-2", text.into()).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.unshelve(&wake_uid, cx);
            })))
        })
        .child(menu_item("row-snooze", "clock", "Snooze…".into()).on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.row_menu = Some((tab_id, RowMenu::Snooze));
            cx.notify();
        })))
        .when(!self.sections.list.is_empty(), |d| {
            d.child(menu_item("row-section", "folder", "Move to section…".into()).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.row_menu = Some((tab_id, RowMenu::Section));
                cx.notify();
            })))
        })
        .when_some(line, |d, line| {
            let map = line.clone();
            d.child(menu_item("row-pin", "pin", if pinned { "Unpin".into() } else { "Pin to top".into() }).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if !this.pinned_lines.remove(&line) {
                    this.pinned_lines.insert(line.clone());
                }
                this.shelf_changed(cx);
            })))
            .child(menu_item("row-map", "route", "Open on the map".into()).on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.row_menu = None;
                this.open_board(Some(map.clone()), window, cx);
            })))
        })
        .when(info.can_rename, |d| {
            d.child(menu_item("row-rename", "pencil", "Rename…".into()).on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.row_menu = None;
                this.open_rename_modal(tab_id, window, cx);
            })))
        })
        .child(div().my_1().h(px(1.)).bg(style::border()))
        .child(menu_item("row-close", "x", "Close".into()).on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.close_session(tab_id, window, cx);
        })))
        .into_any_element()
    }

    /// "Settled · Undo": se asoma al pie de la barra durante unos segundos.
    pub(super) fn undo_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let label = self.undo.as_ref().map(|undo| SharedString::from(undo.label.clone()));
        let bar = label.map(|label| {
            motion::body(cx, move |_, cx| {
                h_flex()
                    .mx_3()
                    .mb_2()
                    .px_3()
                    .py_1p5()
                    .gap_2()
                    .items_center()
                    .rounded_md()
                    .border_1()
                    .border_color(style::border())
                    .bg(style::panel_hover())
                    .text_xs()
                    .child(div().flex_1().min_w_0().truncate().text_color(style::muted()).child(label.clone()))
                    .child(
                        div()
                            .id("sidebar-undo")
                            .cursor_pointer()
                            .text_color(style::text())
                            .hover(|d| d.text_color(style::muted()))
                            .child("Undo")
                            .on_click(cx.listener(|this, _, window, cx| this.run_undo(window, cx))),
                    )
                    .into_any_element()
            })
        });
        motion::Unroll::new("undo-bar", bar)
    }
}

#[cfg(test)]
mod tests {
    // Sin `*`: traería el `#[test]` de GPUI.
    use super::{Section, SessionBadge, hours, short_age, snooze_options, time_left};

    #[test]
    fn each_session_lands_in_one_section() {
        use SessionBadge::*;
        assert_eq!(Section::of(Idle, None, false, 100), Section::Ready);
        assert_eq!(Section::of(Done, None, false, 100), Section::Ready);
        assert_eq!(Section::of(Working, None, false, 100), Section::Working);
        assert_eq!(Section::of(Idle, None, true, 100), Section::Settled);
        assert_eq!(Section::of(Idle, Some(200), false, 100), Section::Snoozed);
        // Pospuesta que sigue trabajando no molesta; si pide algo, sí.
        assert_eq!(Section::of(Working, Some(200), false, 100), Section::Snoozed);
        assert_eq!(Section::of(NeedsYou, Some(200), true, 100), Section::NeedsYou);
        // Terminada que se puso a trabajar; pospuesta que ya venció.
        assert_eq!(Section::of(Working, None, true, 100), Section::Working);
        assert_eq!(Section::of(Idle, Some(100), false, 100), Section::Ready);
    }

    #[test]
    fn snooze_hours_accept_what_people_type() {
        assert_eq!(hours("5"), Some(18_000));
        assert_eq!(hours(" 1,5 h"), Some(5_400));
        assert_eq!(hours("0.001"), Some(60));
        for bad in ["", "0", "-2", "mañana", "nan", "inf", "99999"] {
            assert_eq!(hours(bad), None, "{bad}");
        }
    }

    #[test]
    fn snooze_options_are_in_the_future() {
        let at = |s: &str| s.parse::<jiff::Zoned>().unwrap();
        // Miércoles: mañana y el lunes. Domingo: solo mañana (ya es lunes).
        let wed = at("2026-12-23T22:00:00[UTC]");
        let opts = snooze_options(&wed);
        assert_eq!(opts.len(), 4);
        assert!(opts.iter().all(|(_, t)| *t > wed.timestamp().as_second()));
        assert_eq!(opts[3].1, at("2026-12-28T09:00:00[UTC]").timestamp().as_second());
        assert_eq!(snooze_options(&at("2026-12-27T10:00:00[UTC]")).len(), 3);
        // Lunes: "Monday" es el de la semana que viene.
        assert_eq!(snooze_options(&at("2026-12-28T08:00:00[UTC]"))[3].1, at("2027-01-04T09:00:00[UTC]").timestamp().as_second());
    }

    #[test]
    fn ages_and_time_left_are_short() {
        assert_eq!(short_age(-5), "now");
        assert_eq!(short_age(125), "2m");
        assert_eq!(short_age(7300), "2h");
        assert_eq!(short_age(200_000), "2d");
        assert_eq!(time_left(3600), "60m left");
        assert_eq!(time_left(3601), "2h left");
        assert_eq!(time_left(-3), "1m left");
    }
}
