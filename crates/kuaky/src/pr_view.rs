//! Un pull request en una sola página: título, estado con su botón (*Merge*, o
//! *Resolve & merge* si tiene conflictos), descripción y archivos. Los cambios de un
//! archivo se abren debajo de él.

use crate::project::Harness;
use crate::style;
use gpui_kit::component::diff::{Diff, DiffFile, DiffMode, DiffState};
use gpui_kit::component::text::TextView;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kuaky_git::{PrDetail, PullRequest, Repo};
use std::time::{Duration, Instant};

pub enum PrEvent {
    Merge(u64),
    ResolveAndMerge(u64),
    /// Abrir la sesión ligada a este PR.
    OpenSession(String),
    /// Empezar una sesión nueva para trabajar en este PR con el agente elegido.
    StartSession { number: u64, harness: Harness, body: Option<String> },
}

/// Más filas que estas no se pintan de una vez: el archivo se desplaza por dentro.
const MAX_ROWS: usize = 200;

#[derive(Clone)]
struct ChangedFile {
    diff: DiffFile,
    /// Filas que ocupa su diff.
    rows: usize,
}

/// Archivos de un patch, con lo que mide cada uno.
fn changed_files(patch: &str) -> anyhow::Result<Vec<ChangedFile>> {
    let files = DiffFile::parse(patch).map_err(|e| anyhow::anyhow!("{e}"))?;
    let rows = patch_rows(patch);
    Ok(files.into_iter().enumerate().map(|(i, diff)| ChangedFile { diff, rows: rows.get(i).copied().unwrap_or(MAX_ROWS) }).collect())
}

/// Filas de cada archivo del patch: sus líneas y una por cada bloque (`@@`).
fn patch_rows(patch: &str) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    let mut in_hunk = false;
    for line in patch.lines() {
        if line.starts_with("diff --git ") {
            out.push(0);
            in_hunk = false;
        } else if let Some(rows) = out.last_mut() {
            in_hunk |= line.starts_with("@@");
            // «\ No newline at end of file» no es una línea del archivo.
            *rows += usize::from(in_hunk && !line.starts_with('\\'));
        }
    }
    out
}

pub struct PrView {
    pub number: u64,
    pr: PullRequest,
    detail: Option<Result<PrDetail, String>>,
    files: Option<Result<Vec<ChangedFile>, String>>,
    /// El diff del archivo abierto (uno a la vez).
    diff: Entity<DiffState>,
    open_file: Option<SharedString>,
    show_body: bool,
    show_files: bool,
    /// Sesión que hizo o trabaja en el PR: (uid, nombre).
    session: Option<(String, String)>,
    /// Agentes disponibles para "Start session…".
    agents: Vec<Harness>,
    session_menu: bool,
    session_menu_closed: Option<Instant>,
    /// "Merging…" / "Resolving…" mientras corre.
    pub busy: Option<String>,
    pub error: Option<String>,
}

impl EventEmitter<PrEvent> for PrView {}

impl PrView {
    pub fn new(
        repo: Repo,
        pr: PullRequest,
        session: Option<(String, String)>,
        agents: Vec<Harness>,
        cx: &mut Context<Self>,
    ) -> Self {
        let number = pr.number;
        let diff = cx.new(|cx| DiffState::new([], cx).with_mode(DiffMode::Unified));
        let this = PrView {
            number,
            pr,
            detail: None,
            files: None,
            diff,
            open_file: None,
            show_body: true,
            show_files: true,
            session,
            agents,
            session_menu: false,
            session_menu_closed: None,
            busy: None,
            error: None,
        };
        this.load(repo, cx);
        this
    }

    pub fn reload(&mut self, repo: Repo, cx: &mut Context<Self>) {
        self.load(repo, cx);
    }

    pub fn set_pr(&mut self, pr: PullRequest, session: Option<(String, String)>, agents: Vec<Harness>, cx: &mut Context<Self>) {
        self.pr = pr;
        self.session = session;
        self.agents = agents;
        if self.session.is_some() {
            self.session_menu = false;
        }
        cx.notify();
    }

    fn menu_just_closed(&self) -> bool {
        self.session_menu_closed.is_some_and(|t| t.elapsed() < Duration::from_millis(300))
    }

    fn current_body(&self) -> Option<String> {
        self.detail
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .map(|d| d.body.clone())
            .filter(|b| !b.trim().is_empty())
            .or_else(|| (!self.pr.body.trim().is_empty()).then(|| self.pr.body.clone()))
    }

    fn load(&self, repo: Repo, cx: &mut Context<Self>) {
        let number = self.number;
        cx.spawn(async move |this, cx| {
            let r = repo.clone();
            let (detail, patch) = cx
                .background_executor()
                .spawn(async move {
                    let detail = r.pr_detail(number).map_err(|e| format!("{e:#}"));
                    let patch = r
                        .pr_diff(number)
                        .and_then(|p| changed_files(&p))
                        .map_err(|e| format!("{e:#}"));
                    (detail, patch)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.detail = Some(detail);
                this.files = Some(patch);
                #[cfg(feature = "screenshot")]
                this.demo();
                // Al recargar sigue abierto el mismo archivo, con sus cambios nuevos.
                if let Some(path) = this.open_file.take() {
                    this.toggle_file(path, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Datos de ejemplo para capturas (`KUAKY_DEMO_PRS`): el repo de prueba no tiene remoto.
    #[cfg(feature = "screenshot")]
    fn demo(&mut self) {
        if std::env::var("KUAKY_DEMO_PRS").is_err() {
            return;
        }
        let file = |path: &str, lines: &str| {
            let (added, removed) = (lines.matches("\n+").count(), lines.matches("\n-").count());
            let context = lines.matches("\n ").count();
            format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,{} +1,{} @@{lines}\n", removed + context, added + context)
        };
        let patch = [
            file("src/queue.rs", "\n pub struct Queue {\n-    items: Vec<Edit>,\n+    items: VecDeque<Edit>,\n+    path: PathBuf,\n }"),
            file("src/sync/replay.rs", "\n fn replay(queue: &mut Queue) {\n-    for edit in &queue.items {\n+    while let Some(edit) = queue.items.pop_front() {\n         send(edit);\n     }\n }"),
            file("tests/offline.rs", "\n #[test]\n+fn edits_survive_a_reload() {}"),
        ]
        .concat();
        let body = "## What happened\n\nEdits made while offline were **lost on reload**.\n\n- Every edit is written to disk before it is sent.\n- The queue drains oldest first.";
        self.detail = Some(Ok(PrDetail { body: body.into(), state: "OPEN".into(), merge_state_status: "CLEAN".into(), ..Default::default() }));
        self.files = Some(changed_files(&patch).map_err(|e| e.to_string()));
        self.open_file = std::env::var("KUAKY_DEMO_PR_FILE").ok().map(Into::into);
    }

    /// Abre los cambios de un archivo debajo de él, o los cierra.
    fn toggle_file(&mut self, path: SharedString, cx: &mut Context<Self>) {
        let file = match &self.files {
            Some(Ok(files)) if self.open_file.as_ref() != Some(&path) => files.iter().find(|f| *f.diff.path() == path).map(|f| f.diff.clone()),
            _ => None,
        };
        self.open_file = file.is_some().then_some(path);
        self.diff.update(cx, |s, cx| s.set_files(file, cx));
        cx.notify();
    }

    fn conflicts(&self) -> bool {
        match &self.detail {
            Some(Ok(d)) => d.has_conflicts(),
            _ => self.pr.has_conflicts(),
        }
    }

    fn status(&self) -> (String, Hsla) {
        if let Some(Ok(d)) = &self.detail {
            if d.state == "MERGED" {
                return ("Merged".into(), style::merged().into());
            }
        }
        if self.pr.is_draft {
            return ("Draft".into(), style::muted().into());
        }
        if self.conflicts() {
            return ("Has conflicts with the base branch".into(), style::bad().into());
        }
        let state = match &self.detail {
            Some(Ok(d)) => d.merge_state_status.clone(),
            _ => self.pr.merge_state_status.clone(),
        };
        match state.as_str() {
            "CLEAN" | "HAS_HOOKS" => ("Ready to merge".into(), style::good().into()),
            "BEHIND" => ("Behind the base branch (can still merge)".into(), style::warn().into()),
            "BLOCKED" => ("Blocked: needs approval or checks".into(), style::warn().into()),
            "UNSTABLE" => ("Checks failing".into(), style::warn().into()),
            _ => ("Checking…".into(), style::muted().into()),
        }
    }
}

/// Botón principal de un PR: *Merge* o *Resolve & merge*.
pub fn merge_button(id: impl Into<ElementId>, conflicts: bool, small: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .when(small, |d| d.px_2().py_0p5().text_xs())
        .when(!small, |d| d.px_3().py_1().text_sm())
        .rounded_md()
        .cursor_pointer()
        .font_weight(FontWeight::MEDIUM)
        .when(conflicts, |d| d.bg(style::soft(style::warn(), 0.18)).text_color(style::warn()).hover(|d| d.bg(style::soft(style::warn(), 0.28))))
        .when(!conflicts, |d| d.bg(style::text()).text_color(style::bg()).hover(|d| d.opacity(0.9)))
        .child(if conflicts { "Resolve & merge" } else { "Merge" })
}

impl PrView {
    /// Lo que va en el encabezado de la tarjeta: su sesión (o empezar una) y GitHub.
    pub fn actions(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let number = self.number;
        let session = match self.session.clone() {
            Some((uid, name)) => {
                let tip: SharedString = format!("Open session: {}", crate::lines::short(&name, 60)).into();
                crate::icons::button("pr-session", "message-square")
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(PrEvent::OpenSession(uid.clone()))))
                    .into_any_element()
            }
            None => {
                let menu_open = self.session_menu;
                let agents = self.agents.clone();
                let body = self.current_body();
                crate::icons::button("pr-start-session", "message-square-plus")
                    .relative()
                    .when(menu_open, |d| d.bg(style::panel_hover()))
                    .tooltip(|window, cx| Tooltip::new("Start an agent session with this PR's context").build(window, cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.session_menu = !this.session_menu && !this.menu_just_closed();
                        cx.notify();
                    }))
                    .when(menu_open, |d| {
                        crate::webview::cover();
                        d.child(
                            deferred(
                                div().absolute().top_full().right_0().mt_1().child(
                                    v_flex()
                                        .id("pr-view-agent-menu")
                                        .occlude()
                                        .w(px(200.))
                                        .p_1()
                                        .rounded_lg()
                                        .border_1()
                                        .border_color(style::border())
                                        .bg(style::panel())
                                        .shadow_lg()
                                        .text_color(style::text())
                                        .when(agents.is_empty(), |d| {
                                            d.child(div().px_2().py_1().text_xs().text_color(style::faint()).child("No agents found"))
                                        })
                                        .children(agents.into_iter().map(|h| {
                                            let body = body.clone();
                                            h_flex()
                                                .id(SharedString::from(format!("pr-view-launch-{}", h.key())))
                                                .gap_2()
                                                .px_2()
                                                .py_1()
                                                .rounded_md()
                                                .text_sm()
                                                .cursor_pointer()
                                                .hover(|d| d.bg(style::panel_hover()))
                                                .child(crate::project::harness_badge(h))
                                                .child(div().flex_1().min_w_0().truncate().child(h.label()))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.session_menu = false;
                                                    cx.emit(PrEvent::StartSession { number, harness: h, body: body.clone() });
                                                    cx.notify();
                                                }))
                                        }))
                                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                            if this.session_menu {
                                                this.session_menu = false;
                                                this.session_menu_closed = Some(Instant::now());
                                                cx.notify();
                                            }
                                        })),
                                ),
                            )
                            .with_priority(1),
                        )
                    })
                    .into_any_element()
            }
        };
        let url = self.pr.url.clone();
        let github = crate::icons::button("pr-open-github", "external-link")
            .tooltip(|window, cx| Tooltip::new("Open on GitHub").build(window, cx))
            .on_click(move |_, _, cx| cx.open_url(&url))
            .into_any_element();
        vec![session, github]
    }

    fn file_row(&self, file: &ChangedFile, row_height: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let path = file.diff.path().clone();
        let open = self.open_file.as_ref() == Some(&path);
        let (folder, name) = path.rsplit_once('/').map_or(("", path.as_ref()), |(f, n)| (f, n));
        let (added, removed) = (file.diff.additions(), file.diff.deletions());
        let tip = path.clone();
        let row = h_flex()
            .id(SharedString::from(format!("pr-file-{path}")))
            .h(px(28.))
            .px_2()
            .gap_2()
            .items_center()
            .rounded_md()
            .cursor_pointer()
            .when(open, |d| d.bg(style::panel_hover()))
            .hover(|d| d.bg(style::panel_hover()))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(crate::icons::ui(if open { "chevron-down" } else { "chevron-right" }, px(12.), style::faint()))
            .child(div().flex_none().max_w(relative(0.7)).truncate().child(name.to_string()))
            .child(div().flex_1().min_w_0().truncate().text_color(style::faint()).child(folder.to_string()))
            .when(added > 0, |d| d.child(div().flex_none().text_color(style::good()).child(format!("+{added}"))))
            .when(removed > 0, |d| d.child(div().flex_none().text_color(style::bad()).child(format!("−{removed}"))))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_file(path.clone(), cx)));
        if !open {
            return row.into_any_element();
        }
        let changes = if file.diff.is_binary() || file.rows == 0 {
            div().px_2().py_1().text_xs().text_color(style::muted()).child("Nothing to show for this file.").into_any_element()
        } else {
            div()
                .h(row_height * file.rows.min(MAX_ROWS) as f32 + px(12.))
                .rounded_md()
                .overflow_hidden()
                .child(Diff::new(&self.diff).header_visible(false).size_full())
                .into_any_element()
        };
        v_flex().child(row).child(div().my_1().child(changes)).into_any_element()
    }
}

/// Título de una parte de la página, que se pliega con un clic.
fn part(id: &'static str, title: &'static str, note: String, open: bool) -> Stateful<Div> {
    h_flex()
        .id(id)
        .gap_1p5()
        .items_center()
        .cursor_pointer()
        .text_size(px(13.))
        .child(div().font_weight(FontWeight::MEDIUM).child(title))
        .child(div().text_color(style::faint()).child(note))
        .child(crate::icons::ui(if open { "chevron-down" } else { "chevron-right" }, px(12.), style::faint()))
}

impl Render for PrView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let number = self.number;
        let conflicts = self.conflicts();
        let (status, status_color) = self.status();
        let merged = matches!(&self.detail, Some(Ok(d)) if d.state == "MERGED");
        // La misma cuenta que hace el componente `Diff` para sus filas.
        let row_height = window.rem_size() * (f32::from(cx.theme().mono_font_size) / 16.) * 1.6;
        let line = || div().flex_none().my_3().h(px(1.)).bg(style::soft(style::border(), 0.7));
        let message = |text: String, color: Rgba| div().pt_2().text_size(px(13.)).text_color(color).whitespace_normal().child(text).into_any_element();

        let status_row = h_flex()
            .gap_2()
            .items_center()
            .text_size(px(13.))
            .child(div().flex_none().size(px(8.)).rounded_full().bg(status_color))
            .child(div().flex_1().min_w_0().child(status))
            .when_some(self.busy.clone(), |d, b| d.child(div().flex_none().text_color(style::muted()).child(b)))
            .when(self.busy.is_none() && !merged && !self.pr.is_draft, |d| {
                d.child(merge_button("pr-view-merge", conflicts, false).on_click(cx.listener(move |this, _, _, cx| {
                    this.error = None;
                    cx.emit(if conflicts { PrEvent::ResolveAndMerge(number) } else { PrEvent::Merge(number) });
                })))
            });
        let body = self.show_body.then(|| match &self.detail {
            None => message("Loading…".into(), style::muted()),
            Some(Err(e)) => message(e.clone(), style::bad()),
            Some(Ok(d)) if d.body.trim().is_empty() => message("No description.".into(), style::muted()),
            Some(Ok(d)) => div().pt_2().text_sm().child(TextView::markdown("pr-body", d.body.clone())).into_any_element(),
        });
        let count = match &self.files {
            Some(Ok(files)) => files.len().to_string(),
            _ => String::new(),
        };
        let files = self.show_files.then(|| match self.files.clone() {
            None => message("Loading…".into(), style::muted()),
            Some(Err(e)) => message(e, style::bad()),
            Some(Ok(files)) => v_flex()
                .pt_1p5()
                .mx(px(-8.))
                .text_size(px(12.5))
                .children(files.iter().map(|f| self.file_row(f, row_height, cx)))
                .into_any_element(),
        });
        v_flex()
            .id("pr-page")
            .w_full()
            .min_h_0()
            .overflow_y_scroll()
            .px_4()
            .pt_1()
            .pb_3()
            .child(div().flex_none().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(self.pr.title.clone()))
            .child(
                h_flex()
                    .flex_none()
                    .pt_1()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .text_color(style::muted())
                    .child(div().flex_none().child(self.pr.author.login.clone()))
                    .child(div().min_w_0().truncate().font_family(style::mono_font()).child(format!("{} → {}", self.pr.head_ref_name, self.pr.base_ref_name)))
                    .child(div().flex_none().text_color(style::good()).child(format!("+{}", self.pr.additions)))
                    .child(div().flex_none().text_color(style::bad()).child(format!("−{}", self.pr.deletions))),
            )
            .child(line())
            .child(div().flex_none().child(status_row))
            .when_some(self.error.clone(), |d, e| d.child(div().flex_none().child(message(e, style::bad()))))
            .child(line())
            .child(part("pr-description", "Description", String::new(), self.show_body).flex_none().on_click(cx.listener(|this, _, _, cx| {
                this.show_body = !this.show_body;
                cx.notify();
            })))
            .children(body.map(|b| div().flex_none().child(b)))
            .child(line())
            .child(part("pr-files", "Files changed", count, self.show_files).flex_none().on_click(cx.listener(|this, _, _, cx| {
                this.show_files = !this.show_files;
                cx.notify();
            })))
            .children(files.map(|f| div().flex_none().child(f)))
    }
}

#[cfg(test)]
mod tests {
    use super::patch_rows;

    #[test]
    fn measures_each_file_of_a_patch() {
        let patch = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,2 +1,2 @@\n x\n-y\n+z\n\\ No newline at end of file\ndiff --git a/i.png b/i.png\nBinary files differ\n";
        assert_eq!(patch_rows(patch), [4, 0]);
    }
}
