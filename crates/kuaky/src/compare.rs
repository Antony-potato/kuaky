//! La misma tarea a varios agentes o modelos, cada uno en su copia del
//! proyecto (worktree), y una pestaña para verlos lado a lado y quedarse con uno.

use super::*;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::text::TextView;

/// Una comparación. Se guarda con el proyecto.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Comparison {
    pub id: String,
    pub task: String,
    pub contenders: Vec<Contender>,
}

#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Contender {
    /// Sesión que hace la tarea.
    pub uid: String,
    pub harness: String,
    /// Modelo elegido; vacío: el que use el agente.
    #[serde(default)]
    pub model: String,
    pub branch: String,
    pub path: PathBuf,
}

/// Cuántas comparaciones se recuerdan por proyecto.
const KEEP: usize = 12;

/// Lo elegido en la ventana: agente y, si se quiso, un modelo (valor, nombre).
pub(super) type Pick = (Harness, Option<(String, String)>);

pub(super) struct CompareModal {
    input: Entity<TextareaState>,
    picked: Vec<Pick>,
    busy: bool,
    error: Option<String>,
}

/// Nombre de carpeta y rama: agente, modelo y hora; `n` evita repetidos.
fn copy_name(agent: &str, model: &str, stamp: &str, n: usize) -> String {
    let model: String = model.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let model: String = model.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-").chars().take(24).collect();
    let model = model.trim_end_matches('-');
    if model.is_empty() { format!("{agent}-{stamp}-{n}") } else { format!("{agent}-{model}-{stamp}-{n}") }
}

fn count_patch(patch: &str) -> (usize, usize) {
    patch.lines().fold((0, 0), |(a, r), l| match l.as_bytes().first() {
        Some(b'+') if !l.starts_with("+++") => (a + 1, r),
        Some(b'-') if !l.starts_with("---") => (a, r + 1),
        _ => (a, r),
    })
}

// ── La pestaña ─────────────────────────────────────────────────────────

pub enum CompareEvent {
    Open(String),
    Changes(PathBuf),
    Merge { branch: String, path: PathBuf },
    AskCommit(String),
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Stats {
    added: usize,
    removed: usize,
    /// Tiene cambios sin commit: todavía no se puede unir todo.
    dirty: bool,
}

pub struct CompareView {
    pub comparison: Comparison,
    chats: HashMap<String, (WeakEntity<ChatView>, Subscription)>,
    stats: HashMap<String, Stats>,
}

impl EventEmitter<CompareEvent> for CompareView {}

impl CompareView {
    pub fn new(comparison: Comparison, repo: Option<Repo>, base: String, cx: &mut Context<Self>) -> Self {
        // Los cambios se cuentan con git: así entran también los hechos por comandos.
        if let Some(repo) = repo {
            cx.spawn(async move |this, cx| {
                loop {
                    let Ok(contenders) = this.read_with(cx, |v, _| v.comparison.contenders.clone()) else { break };
                    let (repo, base) = (repo.clone(), base.clone());
                    let stats: HashMap<String, Stats> = cx
                        .background_executor()
                        .spawn(async move {
                            contenders
                                .into_iter()
                                .filter(|c| c.path.is_dir())
                                .filter_map(|c| {
                                    let wt = kuaky_git::Worktree { path: c.path.clone(), branch: Some(c.branch), main: false };
                                    let (added, removed) = count_patch(&repo.diff_worktree_branch(&base, &wt).ok()?);
                                    let dirty = Repo::discover(&c.path)?.status().is_ok_and(|s| !s.is_empty());
                                    Some((c.uid, Stats { added, removed, dirty }))
                                })
                                .collect()
                        })
                        .await;
                    let alive = this.update(cx, |v, cx| {
                        if v.stats != stats {
                            v.stats = stats;
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                    cx.background_executor().timer(Duration::from_secs(6)).await;
                }
            })
            .detach();
        }
        CompareView { comparison, chats: HashMap::new(), stats: HashMap::new() }
    }

    pub fn title(&self) -> SharedString {
        format!("Compare · {}", crate::lines::short(&self.comparison.task, 22)).into()
    }

    /// Los chats abiertos de esta comparación (cambian si se cierran o se vuelven a abrir).
    pub fn set_chats(&mut self, open: &[(String, Entity<ChatView>)], cx: &mut Context<Self>) {
        let before = self.chats.len();
        self.chats.retain(|uid, (view, _)| open.iter().any(|(u, v)| u == uid && v.entity_id() == view.entity_id()));
        let mut changed = self.chats.len() != before;
        for (uid, view) in open {
            if self.comparison.contenders.iter().any(|c| c.uid == *uid) && !self.chats.contains_key(uid) {
                let sub = cx.observe(view, |_, _, cx| cx.notify());
                self.chats.insert(uid.clone(), (view.downgrade(), sub));
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    fn column(&self, i: usize, c: &Contender, cx: &mut Context<Self>) -> AnyElement {
        let harness = Harness::from_key(&c.harness);
        let chat = self.chats.get(&c.uid).and_then(|(v, _)| v.upgrade());
        let (status, color, answer, time) = match &chat {
            Some(chat) => {
                let v = chat.read(cx);
                let (status, badge) = chat_status(v, false);
                let started = v.has_turns();
                let status = match (&v.status, started) {
                    (ChatStatus::Ready, true) => "finished",
                    (ChatStatus::Ready, false) => "not loaded",
                    _ => status,
                };
                (status, badge.dot_color(), v.last_answer(), v.work_time())
            }
            None => ("closed", style::faint().into(), None, None),
        };
        let running = matches!(status, "working" | "connecting" | "needs permission");
        let stats = self.stats.get(&c.uid).copied();
        let exists = c.path.is_dir();
        let uid = c.uid.clone();
        let button = |id: &'static str, label: &'static str, on: bool| {
            div()
                .id((id, i))
                .px_2()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(style::border())
                .text_xs()
                .when(on, |d| d.cursor_pointer().hover(|d| d.bg(style::panel_hover())))
                .when(!on, |d| d.text_color(style::faint()))
                .child(label)
        };
        let has_changes = stats.is_some_and(|s| s.added + s.removed > 0 || s.dirty);
        let dirty = stats.is_some_and(|s| s.dirty);
        let (path, merge_path, branch) = (c.path.clone(), c.path.clone(), c.branch.clone());
        let ask = c.uid.clone();
        v_flex()
            .id(("contender", i))
            .flex_1()
            .min_w(px(300.))
            .h_full()
            .rounded_lg()
            .border_1()
            .border_color(style::border())
            .bg(style::panel())
            .overflow_hidden()
            .child(
                v_flex()
                    .p_3()
                    .gap_1p5()
                    .border_b_1()
                    .border_color(style::border())
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .children(harness.map(harness_badge))
                            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(harness.map(|h| h.label()).unwrap_or("Agent")))
                            .when(!c.model.is_empty(), |d| d.child(div().min_w_0().truncate().text_sm().text_color(style::muted()).child(c.model.clone()))),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .text_xs()
                            .text_color(style::muted())
                            .child(div().size(px(6.)).rounded_full().bg(color))
                            .child(status)
                            .when_some(time.filter(|t| t.as_secs() > 0), |d, t| d.child(style::duration(t.as_secs())))
                            .when_some(stats, |d, s| {
                                d.child(div().text_color(style::good()).child(format!("+{}", s.added)))
                                    .child(div().text_color(style::bad()).child(format!("−{}", s.removed)))
                            }),
                    )
                    .child(div().text_xs().text_color(style::faint()).truncate().child(c.branch.clone()))
                    .child(
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .child(button("cmp-open", "Open chat", true).on_click(cx.listener(move |_, _, _, cx| cx.emit(CompareEvent::Open(uid.clone())))))
                            .child(button("cmp-changes", "Changes", exists && has_changes).when(exists && has_changes, |d| {
                                d.on_click(cx.listener(move |_, _, _, cx| cx.emit(CompareEvent::Changes(path.clone()))))
                            }))
                            .map(|d| match (exists && has_changes && !running, dirty) {
                                (true, true) => d.child(
                                    button("cmp-commit", "Ask it to commit", true)
                                        .tooltip(|window, cx| Tooltip::new("It has changes without a commit, and only commits can be merged").build(window, cx))
                                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(CompareEvent::AskCommit(ask.clone())))),
                                ),
                                (ready, _) => d.child(button("cmp-merge", "Merge…", ready).when(ready, |d| {
                                    d.on_click(
                                        cx.listener(move |_, _, _, cx| cx.emit(CompareEvent::Merge { branch: branch.clone(), path: merge_path.clone() })),
                                    )
                                })),
                            }),
                    ),
            )
            .child(
                div().id(("contender-answer", i)).flex_1().min_h_0().overflow_y_scroll().p_3().text_sm().map(|d| match answer {
                    Some(text) => d.child(TextView::markdown(("cmp-answer", i), text)),
                    None => d.text_color(style::faint()).child(match status {
                        "closed" => "This session is closed. Open the chat to see its answer.",
                        "not loaded" => "Open the chat to load its answer.",
                        _ => "No answer yet.",
                    }),
                }),
            )
            .into_any_element()
    }
}

impl Render for CompareView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let contenders = self.comparison.contenders.clone();
        let columns: Vec<AnyElement> = contenders.iter().enumerate().map(|(i, c)| self.column(i, c, cx)).collect();
        v_flex()
            .size_full()
            .bg(style::bg())
            .text_color(style::text())
            .child(
                v_flex()
                    .id("compare-task")
                    .flex_none()
                    .max_h(px(110.))
                    .overflow_y_scroll()
                    .px_4()
                    .py_3()
                    .gap_1()
                    .child(div().text_xs().text_color(style::muted()).child("SAME TASK, SEPARATE COPIES"))
                    .child(div().text_sm().whitespace_normal().child(self.comparison.task.clone())),
            )
            .child(h_flex().id("compare-columns").flex_1().min_h_0().overflow_x_scroll().px_4().pb_4().gap_3().items_start().children(columns))
    }
}

// ── En el proyecto ─────────────────────────────────────────────────────

impl ProjectView {
    pub(super) fn open_compare_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 10).placeholder("What should they all do?"));
        input.update(cx, |s, cx| s.focus(window, cx));
        self.compare_modal.open(CompareModal {
            input,
            picked: Vec::new(),
            busy: false,
            error: self.repo.is_none().then(|| "This folder is not a git repository, so the agents can't get separate copies.".into()),
        });
        cx.notify();
    }

    /// Mientras crea las copias no se puede cancelar.
    fn cancel_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.compare_modal.as_ref().is_some_and(|m| !m.busy) {
            self.compare_modal.close();
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    /// Crea las copias en segundo plano y le manda la tarea a cada uno.
    fn start_comparison(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.repo.clone() else { return };
        let dir = state::get(cx).settings.resolved_worktrees_dir();
        let Some(modal) = self.compare_modal.as_mut() else { return };
        let task = modal.input.read(cx).value().trim().to_string();
        if modal.busy || modal.picked.len() < 2 || task.is_empty() {
            return;
        }
        modal.busy = true;
        modal.error = None;
        let picked = modal.picked.clone();
        let stamp = jiff::Zoned::now().strftime("%m%d-%H%M%S").to_string();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let made: Result<Vec<(Pick, PathBuf, String)>, String> = cx
                .background_executor()
                .spawn(async move {
                    let mut made: Vec<(Pick, PathBuf, String)> = Vec::new();
                    for (n, pick) in picked.into_iter().enumerate() {
                        let model = pick.1.as_ref().map(|(_, name)| name.as_str()).unwrap_or_default();
                        let name = copy_name(pick.0.command().unwrap_or("agent"), model, &stamp, n + 1);
                        let created = match &dir {
                            Some(dir) => repo.create_worktree_in(dir, &name),
                            None => repo.create_worktree(&name),
                        };
                        match created {
                            Ok(path) => made.push((pick, path, format!("kuaky/{name}"))),
                            Err(err) => {
                                // Las copias recién hechas no tienen nada: se deshacen.
                                for (_, path, branch) in &made {
                                    let _ = repo.discard_branch(branch, Some(path));
                                }
                                return Err(format!("Could not create the copies: {err:#}"));
                            }
                        }
                    }
                    Ok(made)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match made {
                Ok(made) => {
                    this.compare_modal.close();
                    this.launch_comparison(task, made, window, cx);
                }
                Err(err) => {
                    if let Some(m) = this.compare_modal.as_mut() {
                        m.busy = false;
                        m.error = Some(err);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn launch_comparison(&mut self, task: String, made: Vec<(Pick, PathBuf, String)>, window: &mut Window, cx: &mut Context<Self>) {
        let title = crate::lines::short(&task, 48);
        let parent = self.lines.create(&format!("Compare: {title}"), LineKind::Task, None, false);
        if let Some(line) = self.lines.get_mut(&parent) {
            line.titled = true;
        }
        let mut contenders = Vec::new();
        for ((harness, model), path, branch) in made {
            let model_name = model.as_ref().map(|(_, n)| n.clone()).unwrap_or_default();
            let name = if model_name.is_empty() { harness.label().to_string() } else { format!("{} · {model_name}", harness.label()) };
            let line = self.lines.create(&name, LineKind::Task, Some(parent.clone()), false);
            if let Some(l) = self.lines.get_mut(&line) {
                l.titled = true;
            }
            self.lines.set_branch(&line, Some(branch.clone()));
            let before = self.tabs.len();
            let opts = ChatOpts {
                line: Some(line),
                cwd: Some(path.clone()),
                title: Some(format!("{name}: {title}")),
                background: true,
                model: model.map(|(value, _)| value),
                ..Default::default()
            };
            self.open_chat_with(harness, opts, window, cx);
            let Some(TabKind::Chat { view, .. }) = self.tabs.get(before).map(|t| &t.kind) else { continue };
            let prompt = format!(
                "{task}\n\n[From kuaky] You work in your own copy of the project ({}, branch {branch}). Stay inside it. \
                 When you finish, commit your work on that branch without pushing it, and explain briefly what you did and why.",
                path.display()
            );
            let uid = view.read(cx).uid.clone();
            view.update(cx, |v, cx| v.submit_text(prompt, cx));
            contenders.push(Contender { uid, harness: harness.key().into(), model: model_name, branch, path });
        }
        self.lines.save();
        let comparison = Comparison { id: crate::terminal_view::new_uid(), task, contenders };
        self.comparisons.push(comparison.clone());
        let extra = self.comparisons.len().saturating_sub(KEEP);
        self.comparisons.drain(..extra);
        self.open_comparison(comparison, window, cx);
        self.persist(cx);
    }

    pub(super) fn open_comparison(&mut self, comparison: Comparison, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Compare(v) if v.read(cx).comparison.id == comparison.id));
        if let Some(i) = open {
            self.activate(i, window, cx);
            return;
        }
        let base = self.git.branch.clone().or_else(|| self.git.default_branch.clone()).unwrap_or_else(|| "main".into());
        let repo = self.repo.clone();
        let view = cx.new(|cx| CompareView::new(comparison, repo, base, cx));
        let sub = cx.subscribe_in(&view, window, |this, _, ev: &CompareEvent, window, cx| match ev {
            CompareEvent::Open(uid) => this.focus_session(uid, window, cx),
            CompareEvent::Changes(path) => this.open_session_changes(path, window, cx),
            CompareEvent::Merge { branch, path } => this.open_merge_modal(branch.clone(), Some(path.clone()), cx),
            CompareEvent::AskCommit(uid) => {
                this.focus_session(uid, window, cx);
                if let Some(chat) = this.chat_view_of(uid, cx) {
                    chat.update(cx, |v, cx| v.submit_text("Commit your work on this branch, without pushing it. Don't change anything else.".into(), cx));
                }
            }
        });
        self._subs.push(sub);
        self.push_tab(TabKind::Compare(view), window, cx);
        self.sync_chats(cx);
    }

    pub(super) fn compare_overlay(&self, modal: &CompareModal, at: Stage, cx: &mut Context<Self>) -> impl IntoElement {
        let known = state::get(cx).settings.known_models.clone();
        let agents: Vec<Harness> = self.chat_targets(cx).into_iter().map(|a| a.harness).collect();
        let total = modal.picked.len();
        let ready = total >= 2 && !modal.busy && self.repo.is_some() && !modal.input.read(cx).value().trim().is_empty();
        let rows: Vec<AnyElement> = agents
            .iter()
            .map(|h| {
                let h = *h;
                let models = known.get(h.key()).cloned().unwrap_or_default();
                let no_models = models.is_empty();
                let picks: Vec<Pick> = std::iter::once((h, None)).chain(models.into_iter().map(|m| (h, Some(m)))).collect();
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(h_flex().w(px(130.)).flex_none().pt_1().gap_2().items_center().text_sm().child(harness_badge(h)).child(h.label()))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .flex_wrap()
                            .children(picks.into_iter().enumerate().map(|(i, pick)| {
                                let on = modal.picked.contains(&pick);
                                let label = pick.1.as_ref().map(|(_, name)| name.clone()).unwrap_or_else(|| "Current model".into());
                                div()
                                    .id(SharedString::from(format!("pick-{}-{i}", h.key())))
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(if on { style::muted() } else { style::border() })
                                    .text_xs()
                                    .text_color(if on { style::text() } else { style::muted() })
                                    .when(on, |d| d.bg(style::panel_hover()))
                                    .cursor_pointer()
                                    .hover(|d| d.bg(style::panel_hover()))
                                    .child(label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let Some(m) = this.compare_modal.as_mut().filter(|m| !m.busy) else { return };
                                        match m.picked.iter().position(|p| *p == pick) {
                                            Some(at) => drop(m.picked.remove(at)),
                                            None => m.picked.push(pick.clone()),
                                        }
                                        cx.notify();
                                    }))
                            }))
                            .when(no_models, |d| {
                                d.child(div().pt_1().text_xs().text_color(style::faint()).child("Its models show up here after you open a chat with it"))
                            }),
                    )
                    .into_any_element()
            })
            .collect();
        div()
            .id("compare-backdrop")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .bg(style::soft(style::bg(), 0.55 * at.t))
            .child(
                v_flex()
                    .id("compare-box")
                    .map(|d| at.rise(d))
                    .w(px(620.))
                    .max_h(relative(0.86))
                    .p_4()
                    .gap_3()
                    .rounded_xl()
                    .border_1()
                    .border_color(style::border())
                    .bg(style::panel())
                    .shadow_lg()
                    .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                        // Con algo escrito no se cierra por un clic afuera.
                        if this.compare_modal.as_ref().is_some_and(|m| m.input.read(cx).value().trim().is_empty()) {
                            this.cancel_compare(window, cx);
                        }
                    }))
                    .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                        if ev.keystroke.key == "escape" && this.compare_modal.as_ref().is_some_and(|m| !m.busy) {
                            cx.stop_propagation();
                            this.cancel_compare(window, cx);
                        }
                    }))
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("Compare models on one task"))
                    .child(Textarea::new(&modal.input))
                    .child(div().id("compare-agents").min_h_0().overflow_y_scroll().child(v_flex().gap_2p5().children(rows)))
                    .when_some(modal.error.clone(), |d, e| d.child(div().text_xs().text_color(style::bad()).whitespace_normal().child(e)))
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .child(div().flex_1().min_w_0().text_xs().text_color(style::faint()).whitespace_normal().child(match total {
                                0 | 1 => "Pick at least two. Each one works in its own copy, starting from your last commit.".to_string(),
                                n => format!("{n} sessions, each in its own copy from your last commit. Each one uses your plan."),
                            }))
                            .child(
                                div()
                                    .id("compare-cancel")
                                    .px_3()
                                    .py_1()
                                    .rounded_md()
                                    .text_sm()
                                    .text_color(style::muted())
                                    .cursor_pointer()
                                    .hover(|d| d.bg(style::panel_hover()))
                                    .child("Cancel")
                                    .on_click(cx.listener(|this, _, window, cx| this.cancel_compare(window, cx))),
                            )
                            .child(
                                div()
                                    .id("compare-start")
                                    .px_3()
                                    .py_1()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(if ready { style::muted() } else { style::border() })
                                    .text_sm()
                                    .text_color(if ready { style::text() } else { style::faint() })
                                    .when(ready, |d| d.cursor_pointer().hover(|d| d.bg(style::panel_hover())))
                                    .child(if modal.busy { "Creating copies…" } else { "Start" })
                                    .when(ready, |d| d.on_click(cx.listener(|this, _, window, cx| this.start_comparison(window, cx)))),
                            ),
                    ),
            )
    }

    #[cfg(feature = "screenshot")]
    pub(super) fn demo_compare(&mut self, start: bool, window: &mut Window, cx: &mut Context<Self>) {
        let agents = self.chat_targets(cx).into_iter().map(|a| (a.harness, None)).take(3).collect();
        self.demo_fill_compare("[quick] Add a cache to the product search and test it", agents, window, cx);
        if start {
            self.start_comparison(window, cx);
        }
    }

    #[cfg(feature = "screenshot")]
    pub(super) fn demo_compare_on(&mut self, task: &str, picked: Vec<Pick>, window: &mut Window, cx: &mut Context<Self>) {
        self.demo_fill_compare(task, picked, window, cx);
        self.start_comparison(window, cx);
    }

    #[cfg(feature = "screenshot")]
    fn demo_fill_compare(&mut self, task: &str, picked: Vec<Pick>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_compare_modal(window, cx);
        if let Some(m) = self.compare_modal.as_mut() {
            m.picked = picked;
            m.input.clone().update(cx, |s, cx| s.set_value(task.to_string(), window, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{copy_name, count_patch};

    #[test]
    fn copies_get_a_readable_unique_name() {
        assert_eq!(copy_name("claude", "Opus 5.6 (1M)", "1127-101112", 1), "claude-opus-5-6-1m-1127-101112-1");
        assert_eq!(copy_name("codex", "", "1127-101112", 2), "codex-1127-101112-2");
    }

    #[test]
    fn counts_only_changed_lines() {
        assert_eq!(count_patch("--- a/x\n+++ b/x\n@@ -1 +1,2 @@\n-uno\n+dos\n+tres\n cuatro\n"), (2, 1));
    }
}
