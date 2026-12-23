//! Panel derecho **Actions**: los workflows de GitHub Actions del repo (con búsqueda,
//! filtros y fijados) para lanzarlos a mano, y su historial con re-run y cancelar.

use crate::icons;
use crate::style;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kuaky_git::{Repo, Workflow, WorkflowInput, WorkflowRun};
use std::collections::HashSet;
use std::time::Duration;

/// Una ejecución terminó y vale la pena avisar.
pub enum ActionsEvent {
    Finished { title: String, message: String },
    /// Cambiaron los workflows fijados: hay que guardarlos.
    Pinned,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Show {
    All,
    Pinned,
    Failed,
}

fn failed(run: &WorkflowRun) -> bool {
    matches!(run.conclusion.as_str(), "failure" | "startup_failure" | "timed_out")
}

fn last_run(workflow: u64, runs: &[WorkflowRun]) -> Option<&WorkflowRun> {
    runs.iter().find(|r| r.workflow_database_id == workflow)
}

/// Workflows que se listan: los fijados primero, sin mover el resto.
fn pick_workflows<'a>(list: &'a [Workflow], runs: &[WorkflowRun], query: &str, show: Show, pinned: &[String]) -> Vec<&'a Workflow> {
    let query = query.trim().to_lowercase();
    let is_pinned = |w: &Workflow| pinned.contains(&w.path);
    let mut out: Vec<&Workflow> = list
        .iter()
        .filter(|w| query.is_empty() || w.name.to_lowercase().contains(&query) || w.path.to_lowercase().contains(&query))
        .filter(|w| match show {
            Show::All => true,
            Show::Pinned => is_pinned(w),
            Show::Failed => last_run(w.id, runs).is_some_and(failed),
        })
        .collect();
    out.sort_by_key(|w| !is_pinned(w));
    out
}

/// Ejecuciones que se listan en el historial. `pinned`: ids de los workflows fijados.
fn pick_runs<'a>(runs: &'a [WorkflowRun], query: &str, show: Show, pinned: &[u64], only: Option<u64>) -> Vec<&'a WorkflowRun> {
    let query = query.trim().to_lowercase();
    runs.iter()
        .filter(|r| only.is_none_or(|id| r.workflow_database_id == id))
        .filter(|r| query.is_empty() || [&r.display_title, &r.workflow_name, &r.head_branch].iter().any(|t| t.to_lowercase().contains(&query)))
        .filter(|r| match show {
            Show::All => true,
            Show::Pinned => pinned.contains(&r.workflow_database_id),
            Show::Failed => failed(r),
        })
        .collect()
}

enum Field {
    Text(Entity<InputState>),
    Choice(String),
    Bool(bool),
}

struct RunForm {
    workflow: Workflow,
    branch: Entity<InputState>,
    fields: Vec<(WorkflowInput, Field)>,
}

pub struct ActionsPanel {
    repo: Option<Repo>,
    workflows: Option<Result<Vec<Workflow>, String>>,
    runs: Option<Result<Vec<WorkflowRun>, String>>,
    loading: bool,
    started: bool,
    /// En el historial, solo las ejecuciones de este workflow.
    filter: Option<u64>,
    /// Se ve el historial en lugar de los workflows.
    history: bool,
    /// Se crea al pintar por primera vez (necesita la ventana).
    query: Option<(Entity<InputState>, Subscription)>,
    show: Show,
    /// Rutas de los workflows fijados.
    pinned: Vec<String>,
    form: Option<RunForm>,
    busy: Option<String>,
    error: Option<String>,
    notice: Option<String>,
    branch: Option<String>,
    /// Pedir de nuevo pronto (tras lanzar algo, las ejecuciones tardan en aparecer).
    soon: bool,
    /// Ejecuciones que vimos corriendo (para notar cuándo terminan).
    seen_running: HashSet<u64>,
    /// Lanzadas o re-lanzadas desde kuaky: se avisa siempre al terminar.
    mine: HashSet<u64>,
    /// Workflows lanzados a mano desde kuaky y cuándo (su ejecución aparece después).
    launched: Vec<(u64, jiff::Timestamp)>,
}

impl EventEmitter<ActionsEvent> for ActionsPanel {}

impl ActionsPanel {
    pub fn new(repo: Option<Repo>, pinned: Vec<String>) -> ActionsPanel {
        ActionsPanel {
            repo,
            workflows: None,
            runs: None,
            loading: false,
            started: false,
            filter: None,
            history: false,
            query: None,
            show: Show::All,
            pinned,
            form: None,
            busy: None,
            error: None,
            notice: None,
            branch: None,
            soon: false,
            seen_running: HashSet::new(),
            mine: HashSet::new(),
            launched: Vec::new(),
        }
    }

    pub fn pinned(&self) -> &[String] {
        &self.pinned
    }

    pub fn history(&self) -> bool {
        self.history
    }

    /// Cambia entre los workflows y las ejecuciones recientes.
    pub fn show_history(&mut self, show: bool, cx: &mut Context<Self>) {
        self.history = show;
        self.filter = None;
        self.show = Show::All;
        self.notice = None;
        cx.notify();
    }

    fn toggle_pin(&mut self, path: &str, cx: &mut Context<Self>) {
        match self.pinned.iter().position(|p| p == path) {
            Some(i) => drop(self.pinned.remove(i)),
            None => self.pinned.push(path.to_string()),
        }
        cx.emit(ActionsEvent::Pinned);
        cx.notify();
    }

    pub fn set_branch(&mut self, branch: Option<String>) {
        self.branch = branch;
    }

    /// Empieza a cargar (la primera vez que se abre el panel) y se refresca solo:
    /// cada 8 s si algo corre, cada minuto si no.
    pub fn ensure_started(&mut self, cx: &mut Context<Self>) {
        if self.started || self.repo.is_none() {
            return;
        }
        self.started = true;
        cx.spawn(async move |this, cx| loop {
            let Ok(Some(job)) = this.update(cx, |this, cx| this.load_job(cx)) else { break };
            job.await;
            let fast = this.update(cx, |this, _| std::mem::take(&mut this.soon) || this.any_running()).unwrap_or(false);
            cx.background_executor().timer(Duration::from_secs(if fast { 8 } else { 60 })).await;
        })
        .detach();
    }

    /// Ejecuciones en curso (para el número de la pestaña).
    pub fn running_count(&self) -> usize {
        match &self.runs {
            Some(Ok(runs)) => runs.iter().filter(|r| r.running()).count(),
            _ => 0,
        }
    }

    /// Compara con la carga anterior: avisa de las que terminaron.
    fn track(&mut self, runs: &[WorkflowRun], first: bool) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for r in runs {
            // Ejecución de un workflow que lanzaste tú desde aquí.
            if r.event == "workflow_dispatch" {
                if let Ok(created) = r.created_at.parse::<jiff::Timestamp>() {
                    if let Some(k) = self.launched.iter().position(|(w, at)| *w == r.workflow_database_id && created >= *at - jiff::SignedDuration::from_secs(30)) {
                        self.launched.remove(k);
                        self.mine.insert(r.database_id);
                    }
                }
            }
            if r.running() {
                self.seen_running.insert(r.database_id);
                continue;
            }
            if first || !self.seen_running.remove(&r.database_id) {
                continue;
            }
            let mine = self.mine.remove(&r.database_id);
            let failed = failed(r);
            let on_my_branch = self.branch.as_deref() == Some(r.head_branch.as_str());
            if !(mine || (failed && on_my_branch)) {
                continue;
            }
            let result = match r.conclusion.as_str() {
                "success" => "passed",
                "cancelled" => "was cancelled",
                "skipped" => "was skipped",
                _ if failed => "failed",
                other => other,
            };
            out.push((format!("{} {result}", r.workflow_name), format!("#{} · {} · {}", r.number, r.head_branch, r.display_title)));
        }
        self.launched.retain(|(_, at)| jiff::Timestamp::now().duration_since(*at).as_secs() < 600);
        out
    }

    fn any_running(&self) -> bool {
        matches!(&self.runs, Some(Ok(runs)) if runs.iter().any(WorkflowRun::running))
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = self.load_job(cx) {
            cx.spawn(async move |_, _| job.await).detach();
        }
    }

    fn load_job(&mut self, cx: &mut Context<Self>) -> Option<Task<()>> {
        let repo = self.repo.clone()?;
        self.loading = true;
        cx.notify();
        Some(cx.spawn(async move |this, cx| {
            let (workflows, runs) = cx
                .background_executor()
                .spawn(async move { (repo.workflows().map_err(|e| format!("{e:#}")), repo.workflow_runs(30).map_err(|e| format!("{e:#}"))) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                this.workflows = Some(workflows);
                if let Ok(list) = &runs {
                    let first = this.runs.is_none();
                    for (title, message) in this.track(list, first) {
                        cx.emit(ActionsEvent::Finished { title, message });
                    }
                }
                this.runs = Some(runs);
                cx.notify();
            });
        }))
    }

    fn open_form(&mut self, workflow: Workflow, window: &mut Window, cx: &mut Context<Self>) {
        let branch_name = self.branch.clone().unwrap_or_else(|| "main".into());
        let branch = cx.new(|cx| InputState::new(window, cx).default_value(branch_name));
        let fields = workflow
            .dispatch
            .clone()
            .unwrap_or_default()
            .into_iter()
            .map(|input| {
                let field = match input.kind.as_str() {
                    "boolean" => Field::Bool(input.default == "true"),
                    "choice" if !input.options.is_empty() => {
                        Field::Choice(if input.default.is_empty() { input.options[0].clone() } else { input.default.clone() })
                    }
                    _ => {
                        let (default, hint) = (input.default.clone(), input.description.clone());
                        Field::Text(cx.new(|cx| InputState::new(window, cx).default_value(default).placeholder(hint)))
                    }
                };
                (input, field)
            })
            .collect();
        self.error = None;
        self.notice = None;
        self.form = Some(RunForm { workflow, branch, fields });
        cx.notify();
    }

    fn dispatch(&mut self, cx: &mut Context<Self>) {
        let (Some(repo), Some(form)) = (self.repo.clone(), self.form.as_ref()) else { return };
        let branch = form.branch.read(cx).value().trim().to_string();
        if branch.is_empty() {
            self.error = Some("Pick a branch to run on.".into());
            cx.notify();
            return;
        }
        let mut inputs = Vec::new();
        for (input, field) in &form.fields {
            let value = match field {
                Field::Text(state) => state.read(cx).value().to_string(),
                Field::Choice(v) => v.clone(),
                Field::Bool(b) => b.to_string(),
            };
            if input.required && value.trim().is_empty() {
                self.error = Some(format!("“{}” is required.", input.name));
                cx.notify();
                return;
            }
            if !value.is_empty() {
                inputs.push((input.name.clone(), value));
            }
        }
        let workflow = form.workflow.clone();
        self.launched.push((workflow.id, jiff::Timestamp::now()));
        self.busy = Some(format!("Starting {}…", workflow.name));
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (name, id) = (workflow.name.clone(), workflow.id);
            let b = branch.clone();
            let result = cx.background_executor().spawn(async move { repo.run_workflow(&workflow, &b, &inputs) }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                match result {
                    Ok(()) => {
                        this.form = None;
                        // Se pasa al historial para verlo correr.
                        this.show_history(true, cx);
                        this.filter = Some(id);
                        this.notice = Some(format!("Started {name} on {branch}. It shows up here in a few seconds."));
                        this.soon = true;
                    }
                    Err(e) => this.error = Some(format!("{e:#}")),
                }
                cx.notify();
            });
            // GitHub tarda unos segundos en listar la ejecución nueva.
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = this.update(cx, |this, cx| this.refresh(cx));
        })
        .detach();
    }

    fn run_action(&mut self, run: u64, what: RunAction, cx: &mut Context<Self>) {
        let Some(repo) = self.repo.clone() else { return };
        if !matches!(what, RunAction::Cancel) {
            self.mine.insert(run);
            // Un re-run vuelve a la misma ejecución: se la vuelve a ver correr.
            self.seen_running.remove(&run);
        }
        self.error = None;
        self.notice = None;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    match what {
                        RunAction::Cancel => repo.cancel_run(run),
                        RunAction::Rerun => repo.rerun(run, false),
                        RunAction::RerunFailed => repo.rerun(run, true),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.notice = Some(match what {
                            RunAction::Cancel => "Cancelling…".into(),
                            _ => "Re-run started.".into(),
                        });
                        this.soon = true;
                    }
                    Err(e) => this.error = Some(format!("{e:#}")),
                }
                cx.notify();
            });
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = this.update(cx, |this, cx| this.refresh(cx));
        })
        .detach();
    }

    fn workflow_row(&self, w: &Workflow, last: Option<&WorkflowRun>, cx: &mut Context<Self>) -> AnyElement {
        let id = w.id;
        let disabled = w.state != "active";
        let form = self.form.as_ref().filter(|f| f.workflow.id == id);
        let pinned = self.pinned.contains(&w.path);
        let manual = w.dispatch.is_some() && !disabled;
        let how = match &w.dispatch {
            _ if disabled => "Disabled on GitHub.",
            Some(_) => "Click to see its runs.",
            None => "Runs on its own triggers (push, PR…). Add `workflow_dispatch:` under `on:` to launch it from here.",
        };
        let tip: SharedString = format!("{}\n{}\n{how}", w.name, w.path).into();
        let group: SharedString = format!("workflow-{id}").into();
        let (path, wf, open) = (w.path.clone(), w.clone(), form.is_some());
        let row = h_flex()
            .id(group.clone())
            .group(group.clone())
            .relative()
            .h(px(28.))
            .px_2()
            .gap_2()
            .items_center()
            .rounded_md()
            .cursor_pointer()
            .text_size(px(13.))
            .when(open, |d| d.bg(style::panel_hover()))
            .hover(|d| d.bg(style::panel_hover()))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(match last {
                Some(r) => run_icon(r, ("wf-spin", id as usize)),
                None => icons::ui("workflow", px(13.), style::faint()).into_any_element(),
            })
            .child(div().flex_1().min_w_0().truncate().text_color(if disabled { style::faint() } else { style::text() }).child(w.name.clone()))
            .child(
                small(format!("workflow-pin-{id}").into(), "pin", if pinned { "Unpin" } else { "Pin to the top" }, if pinned { style::text() } else { style::muted() })
                    // Oculto no ocupa lugar: sale encima del nombre al pasar el mouse.
                    .when(!pinned, |d| {
                        d.absolute().top(px(4.)).right(px(if manual { 32. } else { 6. })).bg(style::panel_hover()).invisible().group_hover(group, |d| d.visible())
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_pin(&path, cx);
                    })),
            )
            .when(manual, |d| {
                d.child(small(format!("workflow-run-{id}").into(), "play", "Run…", style::text()).on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    if open {
                        this.form = None;
                        this.error = None;
                        cx.notify();
                    } else {
                        this.open_form(wf.clone(), window, cx);
                    }
                })))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.show_history(true, cx);
                this.filter = Some(id);
            }));
        match form {
            Some(form) => v_flex().child(row).child(self.form_view(form, cx)).into_any_element(),
            None => row.into_any_element(),
        }
    }

    fn form_view(&self, form: &RunForm, cx: &mut Context<Self>) -> AnyElement {
        let label = |text: String| div().text_xs().text_color(style::muted()).child(text);
        v_flex()
            .mt_1()
            .mb_2()
            .p_2()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(style::border())
            .child(v_flex().gap_1().child(label("Branch".into())).child(Input::new(&form.branch)))
            .children(form.fields.iter().enumerate().map(|(i, (input, field))| {
                let title = if input.required { format!("{} *", input.name) } else { input.name.clone() };
                let control = match field {
                    Field::Text(state) => Input::new(state).into_any_element(),
                    Field::Bool(on) => {
                        let on = *on;
                        h_flex()
                            .id(("wf-bool", i))
                            .gap_2()
                            .items_center()
                            .cursor_pointer()
                            .text_xs()
                            .child(
                                div()
                                    .w(px(24.))
                                    .h(px(14.))
                                    .p(px(2.))
                                    .rounded_full()
                                    .bg(if on { style::muted() } else { style::border() })
                                    .child(div().size(px(10.)).rounded_full().bg(style::text()).when(on, |d| d.ml(px(10.)))),
                            )
                            .child(if on { "true" } else { "false" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(Field::Bool(b)) = this.form.as_mut().and_then(|f| f.fields.get_mut(i)).map(|f| &mut f.1) {
                                    *b = !*b;
                                }
                                cx.notify();
                            }))
                            .into_any_element()
                    }
                    Field::Choice(current) => h_flex()
                        .gap_1()
                        .flex_wrap()
                        .children(input.options.iter().enumerate().map(|(k, opt)| {
                            let selected = opt == current;
                            let value = opt.clone();
                            div()
                                .id(("wf-choice", i * 100 + k))
                                .px_2()
                                .py_0p5()
                                .rounded_md()
                                .border_1()
                                .border_color(if selected { style::text().into() } else { style::border() })
                                .text_xs()
                                .text_color(if selected { style::text() } else { style::muted() })
                                .cursor_pointer()
                                .hover(|d| d.bg(style::panel_hover()))
                                .child(opt.clone())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(Field::Choice(v)) = this.form.as_mut().and_then(|f| f.fields.get_mut(i)).map(|f| &mut f.1) {
                                        *v = value.clone();
                                    }
                                    cx.notify();
                                }))
                        }))
                        .into_any_element(),
                };
                v_flex()
                    .gap_1()
                    .child(label(title))
                    .when(!input.description.is_empty() && !matches!(field, Field::Text(_)), |d| {
                        d.child(div().text_xs().text_color(style::faint()).whitespace_normal().child(input.description.clone()))
                    })
                    .child(control)
            }))
            // Junto a los botones: es donde se está mirando al lanzar.
            .children(self.error.clone().map(|e| div().text_xs().text_color(style::bad()).whitespace_normal().child(e)))
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        div()
                            .id("wf-cancel")
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .text_xs()
                            .text_color(style::muted())
                            .cursor_pointer()
                            .hover(|d| d.bg(style::panel_hover()))
                            .child("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.form = None;
                                this.error = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("wf-start")
                            .px_3()
                            .py_0p5()
                            .rounded_md()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .bg(style::text())
                            .text_color(style::bg())
                            .cursor_pointer()
                            .hover(|d| d.opacity(0.9))
                            .child(if self.busy.is_some() { "Starting…" } else { "Run" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.busy.is_none() {
                                    this.dispatch(cx);
                                }
                            })),
                    ),
            )
            .into_any_element()
    }

    fn run_row(&self, run: &WorkflowRun, cx: &mut Context<Self>) -> AnyElement {
        let id = run.database_id;
        let url = run.url.clone();
        let group: SharedString = format!("run-{id}").into();
        let when = run.created_at.parse::<jiff::Timestamp>().ok().map(ago).unwrap_or_default();
        let detail = [run.workflow_name.as_str(), run.head_branch.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · ");
        let tip: SharedString = format!("{}\n#{} · {}\nOpen its logs on GitHub", run.display_title, run.number, run.event).into();
        let small = |id: SharedString, icon: &'static str, tip: &'static str| small(id, icon, tip, style::muted());
        let failed = run.conclusion == "failure";
        h_flex()
            .id(("run", id as usize))
            .group(group.clone())
            .relative()
            .px_2()
            .py_1()
            .gap_2()
            .items_start()
            .rounded_md()
            .cursor_pointer()
            .hover(|d| d.bg(style::panel_hover()))
            .child(div().pt_0p5().child(run_icon(run, ("run-spin", id as usize))))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().text_size(px(13.)).child(run.display_title.clone()))
                    .child(
                        h_flex()
                            .gap_2()
                            .text_xs()
                            .text_color(style::faint())
                            .child(div().flex_1().min_w_0().truncate().child(detail))
                            .child(div().flex_none().child(when)),
                    ),
            )
            .child(
                h_flex()
                    .absolute()
                    .top(px(3.))
                    .right(px(4.))
                    .rounded_sm()
                    .bg(style::panel_hover())
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .when(run.running(), |d| {
                        d.child(small(format!("cancel-{id}").into(), "square", "Cancel run").on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.run_action(id, RunAction::Cancel, cx);
                        })))
                    })
                    .when(failed, |d| {
                        d.child(small(format!("rerun-failed-{id}").into(), "rotate-cw", "Re-run failed jobs").on_click(cx.listener(
                            move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.run_action(id, RunAction::RerunFailed, cx);
                            },
                        )))
                    })
                    .when(!run.running() && !failed, |d| {
                        d.child(small(format!("rerun-{id}").into(), "rotate-cw", "Re-run").on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.run_action(id, RunAction::Rerun, cx);
                        })))
                    }),
            )
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_click(move |_, _, cx| cx.open_url(&url))
            .into_any_element()
    }
}

#[derive(Clone, Copy)]
enum RunAction {
    Cancel,
    Rerun,
    RerunFailed,
}

/// Estado de una ejecución: girando, ✓, ✗, cancelada…
fn run_icon(run: &WorkflowRun, id: (&'static str, usize)) -> AnyElement {
    if run.running() {
        let color: Hsla = if run.status == "in_progress" { style::accent().into() } else { style::muted().into() };
        return crate::motion::spinner(SharedString::from(format!("{}-{}", id.0, id.1)), color, px(13.)).into_any_element();
    }
    let (icon, color): (&'static str, Hsla) = match run.conclusion.as_str() {
        "success" => ("circle-check", style::good().into()),
        "failure" | "startup_failure" | "timed_out" => ("circle-x", style::bad().into()),
        "cancelled" => ("ban", style::faint().into()),
        "skipped" | "neutral" => ("circle-slash", style::faint().into()),
        "action_required" => ("circle-dot", style::warn().into()),
        _ => ("circle-dot", style::faint().into()),
    };
    icons::ui(icon, px(13.), color).into_any_element()
}

fn ago(ts: jiff::Timestamp) -> String {
    crate::project::short_age(jiff::Timestamp::now().duration_since(ts).as_secs())
}

/// Botón de icono dentro de una fila.
fn small(id: SharedString, icon: &'static str, tip: &'static str, color: Rgba) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .p_1()
        .rounded_sm()
        .cursor_pointer()
        .hover(|d| d.bg(style::border()))
        .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
        .child(icons::ui(icon, px(12.), color))
}

fn message(text: impl Into<SharedString>, color: Rgba) -> AnyElement {
    div().px_2().py_1p5().text_xs().text_color(color).whitespace_normal().child(text.into()).into_any_element()
}

impl ActionsPanel {
    /// Datos de ejemplo para capturas: el repo de prueba no tiene remoto.
    /// `KUAKY_DEMO_ACTIONS=list|form|history`.
    #[cfg(feature = "screenshot")]
    fn demo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(what) = std::env::var("KUAKY_DEMO_ACTIONS") else { return };
        if matches!(&self.workflows, Some(Ok(list)) if !list.is_empty()) {
            return;
        }
        let yaml = "on:\n  workflow_dispatch:\n    inputs:\n      environment:\n        type: choice\n        options: [staging, production]\n      dry_run:\n        type: boolean\n        default: true\n      note:\n        description: Shown in the release notes\n";
        let flow = |id: u64, name: &str, manual: bool| Workflow {
            id,
            name: name.into(),
            path: format!(".github/workflows/{id}.yml"),
            state: "active".into(),
            dispatch: manual.then(|| kuaky_git::actions::dispatch_inputs(yaml)).flatten(),
        };
        let list = vec![
            flow(1, "CI", false),
            flow(2, "Deploy web to staging", true),
            flow(3, "Lint and types", false),
            flow(4, "Release desktop app", true),
            flow(5, "Nightly database backup", true),
        ];
        let runs = [(1, "success", "Cache the product search"), (3, "failure", "Queue edits while offline"), (4, "success", "Release 1.4"), (2, "", "Deploy web to staging")]
            .iter()
            .enumerate()
            .filter_map(|(i, (w, conclusion, title))| {
                serde_json::from_value(serde_json::json!({
                    "databaseId": i, "number": 200 + i, "displayTitle": title, "workflowName": list[*w as usize - 1].name, "workflowDatabaseId": w,
                    "status": if conclusion.is_empty() { "in_progress" } else { "completed" }, "conclusion": conclusion, "headBranch": "feat/offline-sync",
                    "event": "push", "url": "", "createdAt": (jiff::Timestamp::now() - jiff::SignedDuration::from_mins(7 * i as i64)).to_string()
                }))
                .ok()
            })
            .collect();
        self.pinned = vec![list[3].path.clone()];
        if what == "form" {
            self.open_form(list[3].clone(), window, cx);
        }
        self.history = what == "history";
        self.workflows = Some(Ok(list));
        self.runs = Some(Ok(runs));
    }

    fn search_row(&self, input: &Entity<InputState>, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .h(px(28.))
            .pl_2()
            .pr_1()
            .gap_1()
            .items_center()
            .rounded_md()
            .border_1()
            .border_color(style::border())
            .child(icons::ui("search", px(12.), style::faint()))
            .child(div().flex_1().min_w_0().child(Input::new(input).small().appearance(false)))
            .child(
                small("actions-refresh".into(), "refresh-cw", "Refresh", if self.loading { style::faint() } else { style::muted() })
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
    }

    fn chips(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex().gap_1().children([(Show::All, "All"), (Show::Pinned, "Pinned"), (Show::Failed, "Failed")].map(|(show, name)| {
            let on = self.show == show;
            div()
                .id(name)
                .px_2()
                .py_0p5()
                .rounded_md()
                .text_xs()
                .cursor_pointer()
                .text_color(if on { style::text() } else { style::muted() })
                .when(on, |d| d.bg(style::panel_hover()))
                .hover(|d| d.text_color(style::text()))
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.show = show;
                    cx.notify();
                }))
        }))
    }

    /// En el historial de un solo workflow: cuál es, y cómo volver a ver todos.
    fn only_row(&self, name: String, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .id("actions-only")
            .px_2()
            .py_1()
            .gap_1p5()
            .items_center()
            .rounded_md()
            .cursor_pointer()
            .text_xs()
            .text_color(style::muted())
            .hover(|d| d.bg(style::panel_hover()))
            .tooltip(|window, cx| Tooltip::new("Show the runs of every workflow").build(window, cx))
            .child(div().min_w_0().truncate().child(format!("Only {name}")))
            .child(icons::ui("x", px(11.), style::faint()))
            .on_click(cx.listener(|this, _, _, cx| {
                this.filter = None;
                cx.notify();
            }))
    }

    fn workflow_list(&self, query: &str, cx: &mut Context<Self>) -> AnyElement {
        let runs = self.runs.as_ref().and_then(|r| r.as_ref().ok()).map_or(&[][..], |r| r);
        match &self.workflows {
            None => message("Loading workflows…", style::muted()),
            Some(Err(e)) => message(e.clone(), style::bad()),
            Some(Ok(list)) if list.is_empty() => message("No workflows in .github/workflows.", style::muted()),
            Some(Ok(list)) => {
                let shown = pick_workflows(list, runs, query, self.show, &self.pinned);
                if shown.is_empty() {
                    return message(if self.show == Show::Pinned && query.is_empty() { "Pin the ones you use most with the pin on their row." } else { "No workflows match." }, style::muted());
                }
                v_flex().children(shown.into_iter().map(|w| self.workflow_row(w, last_run(w.id, runs), cx))).into_any_element()
            }
        }
    }

    fn run_list(&self, query: &str, cx: &mut Context<Self>) -> AnyElement {
        match &self.runs {
            None => message("Loading runs…", style::muted()),
            Some(Err(e)) => message(e.clone(), style::bad()),
            Some(Ok(runs)) => {
                let flows = self.workflows.as_ref().and_then(|w| w.as_ref().ok()).map_or(&[][..], |w| w);
                let pinned: Vec<u64> = flows.iter().filter(|w| self.pinned.contains(&w.path)).map(|w| w.id).collect();
                let shown = pick_runs(runs, query, self.show, &pinned, self.filter);
                let only = self.filter.and_then(|id| flows.iter().find(|w| w.id == id)).map(|w| w.name.clone());
                v_flex()
                    .children(only.map(|name| self.only_row(name, cx)))
                    .when(shown.is_empty(), |d| d.child(message("No recent runs here.", style::muted())))
                    .children(shown.into_iter().map(|r| self.run_row(r, cx)))
                    .into_any_element()
            }
        }
    }
}

impl Render for ActionsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(feature = "screenshot")]
        self.demo(window, cx);
        if self.repo.is_none() {
            return div().px_2().child(message("This folder is not a git repository.", style::muted())).into_any_element();
        }
        let input = match &self.query {
            Some((input, _)) => input.clone(),
            None => {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
                let sub = cx.subscribe(&input, |_, _, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Change) {
                        cx.notify();
                    }
                });
                self.query = Some((input.clone(), sub));
                input
            }
        };
        let query = input.read(cx).value().to_string();
        let form_shown = self.form.is_some() && !self.history;
        v_flex()
            .id("actions-panel")
            .w_full()
            .px_2()
            .pb_1()
            .gap_1()
            .child(self.search_row(&input, cx))
            .child(self.chips(cx))
            .when(!form_shown, |d| d.children(self.error.clone().map(|e| message(e, style::bad()))))
            .when_some(self.notice.clone(), |d, n| {
                let id = SharedString::from(format!("notice-{n}"));
                d.child(crate::motion::fade_in(div().child(message(n, style::muted())), id, crate::motion::NORMAL))
            })
            .child(if self.history { self.run_list(&query, cx) } else { self.workflow_list(&query, cx) })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{ActionsPanel, Show, pick_runs, pick_workflows};
    use kuaky_git::{Workflow, WorkflowRun};

    fn run(id: u64, status: &str, conclusion: &str, branch: &str, event: &str) -> WorkflowRun {
        serde_json::from_value(serde_json::json!({
            "databaseId": id, "number": id, "displayTitle": "t", "workflowName": "CI", "workflowDatabaseId": 7,
            "status": status, "conclusion": conclusion, "headBranch": branch, "event": event,
            "createdAt": jiff::Timestamp::now().to_string(), "url": ""
        }))
        .unwrap()
    }

    #[test]
    fn finds_workflows_with_the_pinned_ones_first() {
        let flow = |id: u64, name: &str| Workflow { id, name: name.into(), path: format!("{id}.yml"), state: "active".into(), dispatch: None };
        let list = [flow(1, "CI"), flow(7, "Deploy web"), flow(3, "Deploy docs")];
        let runs = [run(2, "completed", "success", "main", "push"), run(1, "completed", "failure", "main", "push")];
        let pinned = ["3.yml".to_string()];
        let names = |query, show| pick_workflows(&list, &runs, query, show, &pinned).iter().map(|w| w.name.as_str()).collect::<Vec<_>>();
        assert_eq!(names("", Show::All), ["Deploy docs", "CI", "Deploy web"]);
        assert_eq!(names(" deploy ", Show::All), ["Deploy docs", "Deploy web"]);
        assert_eq!(names("", Show::Pinned), ["Deploy docs"]);
        // Cuenta la última: falló antes, pero ya pasó.
        assert!(names("", Show::Failed).is_empty());
        let ids = |query, show, only| pick_runs(&runs, query, show, &[], only).iter().map(|r| r.database_id).collect::<Vec<_>>();
        assert_eq!(ids("", Show::Failed, None), [1]);
        assert_eq!(ids("main", Show::All, Some(7)), [2, 1]);
        assert!(ids("", Show::All, Some(3)).is_empty());
    }

    #[test]
    fn announces_only_what_matters() {
        let mut p = ActionsPanel::new(None, Vec::new());
        p.set_branch(Some("main".into()));
        // Primera carga: lo que ya terminó no se anuncia.
        assert!(p.track(&[run(1, "completed", "failure", "main", "push")], true).is_empty());
        p.track(&[run(2, "in_progress", "", "main", "push"), run(3, "in_progress", "", "other", "push"), run(4, "in_progress", "", "other", "push")], false);
        p.mine.insert(4);
        let done = p.track(&[run(2, "completed", "failure", "main", "push"), run(3, "completed", "failure", "other", "push"), run(4, "completed", "success", "other", "push")], false);
        // Falló en tu rama → sí; falló en otra rama → no; lanzada por ti → sí aunque pasó.
        assert_eq!(done.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>(), ["CI failed", "CI passed"]);
        // Lanzada a mano desde kuaky: su ejecución nueva cuenta como tuya.
        p.launched.push((7, jiff::Timestamp::now()));
        p.track(&[run(5, "queued", "", "other", "workflow_dispatch")], false);
        assert_eq!(p.track(&[run(5, "completed", "cancelled", "other", "workflow_dispatch")], false).len(), 1);
    }
}
