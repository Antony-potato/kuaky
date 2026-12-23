//! El organizador: una conversación aparte de las sesiones que las ve todas,
//! cuenta en qué va cada una y las acomoda (terminar, posponer, cerrar, mover de
//! objetivo…). No hace el trabajo.
//!
//! No vive en `tabs`: así no sale en la lista de sesiones, en el mapa, en ⌘K ni en
//! las menciones. Sus herramientas pasan por la app, que le junta todos los
//! proyectos abiertos (ver `app::organizer_call`).

use super::triage::{Section, SessionInfo, UndoStep, short_age, time_left};
use super::*;
use crate::lines::{StationState, short};
use kuaky_mcp::ORGANIZER_PREFIX;
use serde_json::Value;

/// Cuántas cerradas se listan, de la más reciente a la más vieja.
const MAX_CLOSED: usize = 40;
/// Texto de la última respuesta de una sesión que se le enseña.
const MAX_ANSWER: usize = 4_000;

#[derive(Default)]
pub(super) struct Organizer {
    pub view: Option<Entity<ChatView>>,
    /// Está en el centro, en lugar de una sesión.
    pub shown: bool,
    /// Contestó mientras veías otra cosa.
    unseen: bool,
    /// La sesión que se veía antes de abrirlo (id de pestaña).
    back: Option<usize>,
    /// Conversación de la vez pasada: no arranca nada hasta que se abre.
    saved: Option<SavedSession>,
}

impl Organizer {
    pub fn restored(saved: Option<SavedSession>) -> Organizer {
        Organizer { saved, ..Default::default() }
    }
}

fn text<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// Lo último de un texto largo.
fn tail(text: &str) -> String {
    let count = text.chars().count();
    match count > MAX_ANSWER {
        true => format!("…{}", text.chars().skip(count - MAX_ANSWER).collect::<String>()),
        false => text.to_string(),
    }
}

impl ProjectView {
    /// Los chats de las sesiones y el del organizador.
    pub(super) fn all_chats(&self) -> Vec<Entity<ChatView>> {
        let chats = self.tabs.iter().filter_map(|t| match &t.kind {
            TabKind::Chat { view, .. } => Some(view.clone()),
            _ => None,
        });
        chats.chain(self.organizer.view.clone()).collect()
    }

    pub(crate) fn has_organizer(&self, uid: &str, cx: &App) -> bool {
        self.organizer.view.as_ref().is_some_and(|v| v.read(cx).uid == uid)
    }

    pub(super) fn open_organizer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.organizer.view.is_none() && !self.start_organizer(window, cx) {
            self.notify("No agent for the organizer".into(), "Install one that works in chat, or show it in Settings → Agents.".into(), false, window, cx);
            return;
        }
        self.board.close();
        self.new_session_menu = false;
        if !self.organizer.shown {
            self.organizer.back = self.shown_session.take();
        }
        self.organizer.shown = true;
        self.organizer.unseen = false;
        if self.active.and_then(|i| self.tabs.get(i)).is_some_and(|t| is_session(&t.kind)) {
            self.active = None;
        }
        if let Some(view) = self.organizer.view.clone() {
            view.update(cx, |v, cx| v.on_activated(window, cx));
        }
        cx.notify();
    }

    /// Vuelve a la sesión que se veía antes.
    pub(super) fn hide_organizer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.organizer.shown = false;
        let back = self.organizer.back.take();
        let at = |id: Option<usize>| self.tabs.iter().position(|t| Some(t.id) == id);
        if let Some(i) = at(back).or_else(|| self.tabs.iter().rposition(|t| is_session(&t.kind))) {
            self.activate(i, window, cx);
        }
        cx.notify();
    }

    fn start_organizer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let saved = self.organizer.saved.clone();
        let settings = state::get(cx).settings.clone();
        // El de la última conversación, el que se eligió antes o el primero que haya.
        let wanted = saved.as_ref().and_then(|s| Harness::from_key(&s.harness)).or_else(|| Harness::from_key(&settings.organizer_agent));
        let visible = Harness::AGENTS.into_iter().filter(|h| settings.is_visible(h.key()));
        for harness in wanted.into_iter().chain(visible) {
            let same = saved.as_ref().filter(|s| s.harness == harness.key());
            let opts = ChatOpts {
                resume: same.and_then(|s| s.conversation.clone()),
                uid: Some(same.and_then(|s| s.uid.clone()).unwrap_or_else(|| format!("{ORGANIZER_PREFIX}{}", crate::terminal_view::new_uid()))),
                ..Default::default()
            };
            let Some(view) = self.new_chat_view(harness, &opts, window, cx) else { continue };
            let sub = cx.subscribe_in(&view, window, Self::on_organizer_event);
            self._subs.push(sub);
            self.organizer.view = Some(view);
            return true;
        }
        false
    }

    fn on_organizer_event(&mut self, view: &Entity<ChatView>, ev: &ChatEvent, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.organizer.shown;
        match ev {
            ChatEvent::NeedsYou(msg) => self.notify("The organizer needs your permission".into(), msg.clone(), shown, window, cx),
            ChatEvent::TurnDone => {
                self.organizer.unseen = !shown || !self.visible;
                self.notify("The organizer answered".into(), "Your turn.".into(), shown, window, cx);
                self.persist(cx);
            }
            ChatEvent::AgentChanged => {
                view.update(cx, |v, cx| v.sync_placeholder(window, cx));
                let key = view.read(cx).launch.harness.key().to_string();
                state::update(cx, |s| s.settings.organizer_agent = key);
                self.persist(cx);
            }
            ChatEvent::Session(_) => self.persist(cx),
            ChatEvent::OpenDiff { title, patch } => {
                let patch = patch.clone();
                self.open_diff(title.clone(), "proposed agent change".into(), move || Ok(patch), window, cx);
            }
            ChatEvent::OpenReview { title, files } => self.open_review(view.clone(), title.clone(), files.clone(), window, cx),
            ChatEvent::OpenFile { path, line } => self.open_file_at(path.clone(), line.saturating_sub(1), 0, window, cx),
            ChatEvent::OpenPr(n) => self.open_pr(*n, window, cx),
            _ => {}
        }
        cx.notify();
    }

    pub(super) fn saved_organizer(&self, cx: &App) -> Option<SavedSession> {
        let Some(view) = &self.organizer.view else { return self.organizer.saved.clone() };
        let v = view.read(cx);
        // Sin mensajes no hay conversación que retomar.
        if !v.has_turns() && v.launch.resume.is_none() && !v.keeps_thread() {
            return None;
        }
        Some(SavedSession {
            uid: Some(v.uid.clone()),
            harness: v.launch.harness.key().to_string(),
            cwd: v.launch.cwd.to_string_lossy().into_owned(),
            worktree: None,
            works_in: None,
            custom_name: None,
            custom_color: None,
            conversation: v.session.clone().or_else(|| v.launch.resume.clone()),
            chat: true,
            open: true,
            from_history: false,
            updated: None,
        })
    }

    // ── Barra izquierda ────────────────────────────────────────────────

    fn organizer_mark(&self, cx: &App) -> Option<AnyElement> {
        let v = self.organizer.view.as_ref()?.read(cx);
        status_mark(usize::MAX, chat_status(v, self.organizer.unseen).1, matches!(v.status, ChatStatus::Error(_)))
    }

    pub(super) fn organizer_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.organizer.shown;
        let harness = match &self.organizer.view {
            Some(v) => Some(v.read(cx).launch.harness),
            None => self.organizer.saved.as_ref().and_then(|s| Harness::from_key(&s.harness)),
        };
        h_flex()
            .id("organizer")
            .px_2()
            .py_1()
            .gap_2()
            .items_center()
            .rounded_md()
            .text_sm()
            .cursor_pointer()
            .when(shown, |d| d.bg(style::panel_hover()))
            .hover(|d| d.bg(style::panel_hover()))
            .tooltip(|window, cx| Tooltip::new("Ask what's going on in all your sessions, and have them tidied up").build(window, cx))
            .child(icons::ui("list-tree", px(14.), if shown { style::text() } else { style::muted() }))
            .child(div().flex_1().min_w_0().truncate().child("Organizer"))
            .children(self.organizer_mark(cx))
            .children(harness.map(|h| small_badge(h, px(13.))))
            .on_click(cx.listener(|this, _, window, cx| this.open_organizer(window, cx)))
    }

    pub(super) fn organizer_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.organizer.shown;
        div()
            .id("rail-organizer")
            .p_1()
            .rounded_md()
            .cursor_pointer()
            .when(shown, |d| d.bg(style::panel_hover()))
            .hover(|d| d.bg(style::panel_hover()))
            .tooltip(|window, cx| Tooltip::new("Organizer").build(window, cx))
            .child(self.organizer_mark(cx).unwrap_or_else(|| icons::ui("list-tree", px(15.), style::muted()).into_any_element()))
            .on_click(cx.listener(|this, _, window, cx| this.open_organizer(window, cx)))
    }

    // ── Herramientas ───────────────────────────────────────────────────

    pub(crate) fn knows_session(&self, uid: &str, cx: &App) -> bool {
        self.lines.session(uid).is_some() || self.session_tab(uid, cx).is_some()
    }

    fn session_tab(&self, uid: &str, cx: &App) -> Option<usize> {
        self.tabs.iter().position(|t| self.tab_uid(t, cx).as_deref() == Some(uid))
    }

    /// Todas las sesiones del proyecto, una por renglón. `closed`: también las cerradas.
    pub(crate) fn describe_sessions(&self, closed: bool, cx: &App) -> String {
        let now = Instant::now();
        let name = self.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let branch = self.git.branch.as_ref().map(|b| format!(", folder on branch {b}")).unwrap_or_default();
        let mut out = vec![format!("# {name} ({}{branch})", self.root.display())];
        if !self.sections.list.is_empty() {
            let names: Vec<String> = self.sections.list.iter().map(|s| format!("\"{}\"", s.name)).collect();
            out.push(format!("Sections of the sidebar: {}", names.join(", ")));
        }
        let before = out.len();
        for tab in &self.tabs {
            if let Some(info) = self.session_info(tab, now, cx) {
                out.push(format!("- {}", self.describe(tab, &info, cx)));
            }
        }
        if out.len() == before {
            out.push("No open sessions.".into());
        }
        let mut gone: Vec<_> = self
            .lines
            .lines
            .iter()
            .flat_map(|l| l.sessions.iter().map(move |s| (l, s)))
            .filter(|(_, s)| self.session_tab(&s.uid, cx).is_none())
            .collect();
        gone.sort_by_key(|(_, s)| std::cmp::Reverse(s.last_active));
        match closed {
            _ if gone.is_empty() => {}
            false => out.push(format!("({} closed sessions not listed; ask with closed: true)", gone.len())),
            true => {
                let cut = if gone.len() > MAX_CLOSED { format!(", the newest {MAX_CLOSED}") } else { String::new() };
                out.push(format!("Closed sessions ({}{cut}):", gone.len()));
                for (line, s) in gone.into_iter().take(MAX_CLOSED) {
                    let agent = Harness::from_key(&s.harness).map(|h| h.label()).unwrap_or(&s.harness);
                    let age = short_age(jiff::Timestamp::now().as_second() - s.last_active.as_second());
                    let steps = format!("{} of {} steps done", line.done_count(), line.stations.len());
                    out.push(format!("- `{}` · {agent} · closed · goal \"{}\" · {steps} · last active {age}", s.uid, line.name));
                }
            }
        }
        out.join("\n")
    }

    fn describe(&self, tab: &Tab, info: &SessionInfo, cx: &App) -> String {
        let mut parts = vec![format!("`{}`", info.uid), format!("\"{}\"", info.title), info.harness.label().to_string()];
        let section = self.section_of(&info.uid, info.badge);
        let doing = match &tab.kind {
            TabKind::Chat { view, .. } => view.read(cx).activity(),
            _ => None,
        };
        parts.push(match (section, doing) {
            (Section::Snoozed, _) => format!("Snoozed, {}", self.session_when(tab, info, cx)),
            (Section::NeedsYou | Section::Working, Some(doing)) if doing != section.label() => format!("{}: {doing}", section.label()),
            _ => section.label().to_string(),
        });
        if let Some(line) = self.lines.line_of(&info.uid) {
            let parent = line.parent.as_deref().and_then(|p| self.lines.get(p)).map(|p| format!(" (part of \"{}\")", p.name)).unwrap_or_default();
            parts.push(format!("goal \"{}\"{parent}", line.name));
            if self.pinned_lines.contains(&line.id) {
                parts.push("pinned".into());
            }
            if !line.stations.is_empty() {
                let step = line.current().map(|s| format!(", now: {}", short(&s.title, 80))).unwrap_or_default();
                parts.push(format!("{} of {} steps done{step}", line.done_count(), line.stations.len()));
            }
        }
        if let Some(k) = self.custom_section_of(&info.uid) {
            parts.push(format!("section \"{}\"", self.sections.list[k].name));
        }
        if let Some(by) = self.lines.session(&info.uid).and_then(|s| s.opened_by.as_ref()) {
            parts.push(format!("opened by `{by}`"));
        }
        parts.extend(self.branch_label(info).map(|b| format!("branch {b}")));
        if info.changed != (0, 0) {
            parts.push(format!("+{} −{} lines", info.changed.0, info.changed.1));
        }
        parts.extend(self.session_prs.get(&info.uid).map(|n| format!("PR #{n}")));
        let age = short_age(jiff::Timestamp::now().as_second() - self.session_last_active(tab, cx).as_second());
        parts.push(format!("last active {age}"));
        parts.join(" · ")
    }

    /// Lo que se sabe de una sesión, abierta o cerrada, sin arrancar su agente.
    pub(crate) fn describe_session(&self, uid: &str, cx: &App) -> String {
        let tab = self.session_tab(uid, cx).map(|i| &self.tabs[i]);
        let info = tab.and_then(|t| Some((t, self.session_info(t, Instant::now(), cx)?)));
        let mut out = match (&info, self.lines.line_of(uid)) {
            (Some((tab, info)), _) => vec![self.describe(tab, info, cx)],
            (None, Some(line)) => vec![format!("`{uid}` · goal \"{}\" · closed", line.name)],
            (None, None) => vec![format!("`{uid}`")],
        };
        if let Some(line) = self.lines.line_of(uid).filter(|l| !l.stations.is_empty()) {
            out.push("Steps of its goal:".into());
            for s in &line.stations {
                let mark = match s.state {
                    StationState::Done => "x",
                    StationState::Active => "~",
                    _ => " ",
                };
                out.push(format!("- [{mark}] {}", s.title));
            }
        }
        // Una sesión restaurada sin abrir no tiene sus mensajes en memoria: quizá estén en disco.
        let talk = match tab.map(|t| &t.kind) {
            Some(TabKind::Chat { view, .. }) if view.read(cx).has_turns() => view.read(cx).last_exchange(),
            _ => crate::chat_view::saved_exchange(uid),
        };
        match talk {
            Some((asked, answered)) => {
                out.extend(asked.map(|t| format!("\nThe user's last message:\n{}", tail(&t))));
                out.push(answered.map(|t| format!("\nIts latest answer:\n{}", tail(&t))).unwrap_or_else(|| "\nNo answer yet.".into()));
            }
            None => out.push("\nIts messages aren't loaded; the above is what kuaky knows without opening it.".into()),
        }
        out.join("\n")
    }

    /// Aplica los cambios que pidió el organizador. Todo se deshace junto.
    pub(crate) fn organize(&mut self, actions: &[Value], window: &mut Window, cx: &mut Context<Self>) -> Vec<Result<String, String>> {
        // Nada de esto cambia lo que estás viendo ni dónde escribes.
        let focus = window.focused(cx);
        let id_at = |this: &Self, i: Option<usize>| i.and_then(|i| this.tabs.get(i)).map(|t| t.id);
        let (active, shown, doc) = (id_at(self, self.active), self.shown_session, self.shown_doc);
        let mut steps: Vec<Vec<UndoStep>> = Vec::new();
        let results: Vec<_> = actions.iter().map(|a| self.organize_one(a, &mut steps, window, cx)).collect();
        let exists = |this: &Self, id: Option<usize>| id.is_some_and(|id| this.tabs.iter().any(|t| t.id == id));
        if self.organizer.shown || exists(self, active) {
            self.active = self.tabs.iter().position(|t| Some(t.id) == active);
            self.shown_session = shown.filter(|id| exists(self, Some(*id)));
            self.shown_doc = doc.filter(|id| exists(self, Some(*id)));
            if let Some(focus) = focus {
                window.focus(&focus, cx);
            }
        }
        if !steps.is_empty() {
            let label = if steps.len() == 1 { "Organizer: 1 change".into() } else { format!("Organizer: {} changes", steps.len()) };
            // Lo último que se hizo se deshace primero.
            self.offer_undo(label, steps.into_iter().rev().flatten().collect(), cx);
        }
        self.persist(cx);
        cx.notify();
        results
    }

    fn organize_one(&mut self, action: &Value, steps: &mut Vec<Vec<UndoStep>>, window: &mut Window, cx: &mut Context<Self>) -> Result<String, String> {
        let uid = text(action, "session").ok_or("Missing `session`.")?.to_string();
        let what = text(action, "action").ok_or("Missing `action`.")?;
        if what == "reopen" {
            if self.session_tab(&uid, cx).is_some() {
                return Err(format!("`{uid}` is already open."));
            }
            self.reopen_behind(&uid, window, cx)?;
            steps.push(vec![UndoStep::Close { uid: uid.clone() }]);
            return Ok(format!("Reopened `{uid}`; it loads when the user opens it."));
        }
        let at = self.session_tab(&uid, cx).ok_or_else(|| format!("`{uid}` is not open."))?;
        let info = self.session_info(&self.tabs[at], Instant::now(), cx).ok_or("Not a session.")?;
        let title = info.title.clone();
        let quiet = || match info.badge {
            SessionBadge::Working => Err(format!("\"{title}\" is still working: left as it was.")),
            SessionBadge::NeedsYou => Err(format!("\"{title}\" is waiting for the user: left as it was.")),
            _ => Ok(()),
        };
        let goal = self.lines.line_of(&uid).map(|l| l.id.clone());
        match what {
            "settle" => {
                quiet()?;
                steps.push(vec![self.shelf_step(&uid)]);
                self.settle(&uid, cx);
                Ok(format!("Settled \"{title}\"."))
            }
            "snooze" => {
                quiet()?;
                let hours = action.get("hours").and_then(Value::as_f64).filter(|h| *h > 0. && *h <= 8760.).ok_or("`snooze` needs `hours` (up to 8760).")?;
                steps.push(vec![self.shelf_step(&uid)]);
                let secs = ((hours * 3600.) as i64).max(60);
                self.snooze(&uid, jiff::Timestamp::now().as_second() + secs, cx);
                Ok(format!("Snoozed \"{title}\", {}.", time_left(secs)))
            }
            "wake" => {
                steps.push(vec![self.shelf_step(&uid)]);
                self.unshelve(&uid, cx);
                Ok(format!("\"{title}\" is back in the list."))
            }
            "close" => {
                quiet()?;
                // Un chat sin estrenar se cierra sin más: no hay nada que volver a abrir.
                if matches!(&self.tabs[at].kind, TabKind::Chat { view, .. } if view.read(cx).is_blank()) {
                    self.close_tab(at, window, cx);
                    return Ok(format!("Closed \"{title}\"; it was empty."));
                }
                // Solo se cierra lo que se puede volver a abrir.
                let saved = self.saved_session(&self.tabs[at], cx).filter(|s| s.conversation.is_some() || s.chat);
                let Some(saved) = saved.filter(|_| info.harness != Harness::Shell) else {
                    return Err(format!("\"{title}\" could not be reopened later, so only the user can close it."));
                };
                steps.push(vec![UndoStep::Reopen(Box::new(saved)), self.shelf_step(&uid)]);
                self.close_tab(at, window, cx);
                Ok(format!("Closed \"{title}\"."))
            }
            "pin" | "unpin" => {
                let goal = goal.ok_or("This session has no goal to pin.")?;
                steps.push(vec![UndoStep::Pin { line: goal.clone(), pinned: self.pinned_lines.contains(&goal) }]);
                self.set_pinned(goal, what == "pin");
                Ok(format!("{} the goal of \"{title}\".", if what == "pin" { "Pinned" } else { "Unpinned" }))
            }
            "rename_goal" => {
                let name = short(text(action, "name").ok_or("`rename_goal` needs `name`.")?, 80);
                let goal = goal.ok_or("This session has no goal.")?;
                let line = self.lines.get_mut(&goal).ok_or("This session has no goal.")?;
                let old = std::mem::replace(&mut line.name, name.clone());
                let named = std::mem::replace(&mut line.named, true);
                self.lines.save();
                steps.push(vec![UndoStep::Goal { line: goal, name: old.clone(), named }]);
                Ok(format!("Renamed the goal \"{old}\" to \"{name}\"."))
            }
            "move" => {
                let name = short(text(action, "goal").ok_or("`move` needs `goal`: the name of an existing goal, or a new one.")?, 80);
                let old = goal.and_then(|g| self.lines.get(&g)).cloned().ok_or("This session can't be moved: it has no goal.")?;
                if old.name.eq_ignore_ascii_case(&name) {
                    return Err(format!("\"{title}\" is already under \"{name}\"."));
                }
                let found = self.lines.lines.iter().find(|l| !l.archived && l.name.to_lowercase() == name.to_lowercase()).map(|l| l.id.clone());
                let target = found.unwrap_or_else(|| self.lines.create(&name, old.kind, None, true));
                self.move_session_to(&uid, &target, cx);
                steps.push(vec![UndoStep::Move { uid, line: Box::new(old) }]);
                Ok(format!("Moved \"{title}\" under \"{name}\"."))
            }
            "section" => {
                let (where_to, step) = self.organize_section(&uid, text(action, "name")).map_err(|e| format!("\"{title}\": {e}"))?;
                steps.push(step);
                Ok(format!("Moved \"{title}\" {where_to}."))
            }
            other => Err(format!("Unknown action `{other}`.")),
        }
    }

    pub(super) fn set_pinned(&mut self, line: String, on: bool) {
        match on {
            true => self.pinned_lines.insert(line),
            false => self.pinned_lines.remove(&line),
        };
    }

    /// Reabre una sesión cerrada sin mostrarla. Un chat no arranca su agente hasta que se abre.
    fn reopen_behind(&mut self, uid: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let line = self.lines.line_of(uid).cloned().ok_or_else(|| format!("kuaky doesn't know the session `{uid}`."))?;
        let s = line.sessions.iter().find(|s| s.uid == uid).cloned().ok_or("Unknown session.")?;
        if !s.chat {
            return Err(format!("`{uid}` ran in a terminal: only the user can reopen it."));
        }
        let harness = Harness::from_key(&s.harness).ok_or("Unknown agent.")?;
        self.previous.retain(|p| p.uid.as_deref() != Some(uid));
        let opts = ChatOpts {
            resume: s.conversation,
            uid: Some(uid.to_string()),
            title: Some(line.name.clone()),
            line: Some(line.id.clone()),
            cwd: Some(PathBuf::from(&s.cwd)),
            background: true,
            lazy: true,
            ..Default::default()
        };
        match self.open_chat_with(harness, opts, window, cx) {
            true => Ok(()),
            false => Err(format!("{} can't be opened as a chat on this machine.", harness.label())),
        }
    }
}
