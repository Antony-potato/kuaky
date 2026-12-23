//! Dónde trabaja el chat: su rama o worktree, aunque el agente se cambie a media
//! conversación, y la línea que lo dice debajo del título.
//!
//! La regla salió de conversaciones reales: entrar a un worktree (con un comando o
//! editando ahí) cuenta siempre; volver a la carpeta principal, solo con un comando,
//! porque muchos agentes terminan en su worktree y al final anotan algo en la principal.

use super::*;
use kuaky_git::Worktree;
use std::path::Path;

const MENU: &str = "kuaky:place";
/// Pistas que se recuerdan: de sobra para dar con la última que diga algo.
const MAX_HINTS: usize = 48;

/// Una carpeta donde el agente hizo algo.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Hint {
    path: PathBuf,
    /// Editó un archivo ahí, sin moverse a esa carpeta.
    edit: bool,
}

/// Carpeta entre comillas de "Created worktree at “/ruta/x” on branch…".
fn quoted_path(text: &str) -> Option<PathBuf> {
    let quote = |c: char| matches!(c, '"' | '“' | '”' | '`' | '\'');
    text.split(quote).filter(|part| !part.contains('\n')).find_map(kuaky_acp::absolute_path).map(PathBuf::from)
}

/// Lo que dice una herramienta sobre la carpeta de trabajo, de menos a más reciente.
fn hints_of(call: &ToolCall, home: &Path) -> Vec<Hint> {
    // Un subagente puede trabajar en su propia copia sin que el chat se mueva.
    if call.parent.is_some() || call.is_subagent() || call.status.as_deref() == Some("failed") {
        return Vec::new();
    }
    let moved = |path: PathBuf| Hint { path, edit: false };
    if call.tool_name.as_deref() == Some("ExitWorktree") {
        return vec![moved(home.to_path_buf())];
    }
    let mut out = Vec::new();
    if call.diffs.is_empty() && matches!(call.kind.as_deref(), Some("edit" | "delete" | "move")) {
        out.extend(call.locations.iter().map(|l| l.path.as_str()));
    }
    out.extend(call.diffs.iter().map(|d| d.path.as_str()));
    let mut out: Vec<Hint> = out
        .into_iter()
        .map(Path::new)
        .filter(|p| p.is_absolute())
        .filter_map(|p| Some(Hint { path: p.parent()?.to_path_buf(), edit: true }))
        .collect();
    let entered = (call.tool_name.as_deref() == Some("EnterWorktree")).then(|| call.text.as_deref().and_then(quoted_path)).flatten();
    if let Some(path) = entered.or_else(|| call.folder.as_ref().map(PathBuf::from)) {
        if path.is_absolute() {
            out.push(moved(path));
        } else if kuaky_acp::is_worktree_path(&path.to_string_lossy()) {
            // Otras rutas relativas no dicen desde dónde.
            out.push(moved(home.join(path)));
        }
    }
    out
}

/// Carpeta de trabajo según la última pista que cae en una de las copias del proyecto.
fn resolve(hints: &[Hint], trees: &[Worktree], home: &Path) -> PathBuf {
    for hint in hints.iter().rev() {
        let inside = trees.iter().filter(|w| hint.path.starts_with(&w.path)).max_by_key(|w| w.path.as_os_str().len());
        match inside {
            Some(w) if w.main && hint.edit => {}
            // Una subcarpeta de la principal sigue siendo su carpeta de siempre.
            Some(w) if w.main && home.starts_with(&w.path) && !trees.iter().any(|t| !t.main && home.starts_with(&t.path)) => return home.to_path_buf(),
            Some(w) => return w.path.clone(),
            None => {}
        }
    }
    home.to_path_buf()
}

impl ChatView {
    pub(super) fn note_place(&mut self, id: &str) {
        let call = self.turns.iter().rev().flat_map(|t| t.items.iter().rev()).find_map(|i| match i {
            Item::Tool(c) if c.id == id => Some(c),
            _ => None,
        });
        let Some(call) = call else { return };
        for mut hint in hints_of(call, &self.launch.cwd) {
            // `git worktree list` da rutas reales (en macOS `/tmp` es `/private/tmp`).
            hint.path = kuaky_git::real_path(&hint.path);
            self.place_hints.retain(|h| *h != hint);
            self.place_hints.push(hint);
        }
        let extra = self.place_hints.len().saturating_sub(MAX_HINTS);
        self.place_hints.drain(..extra);
    }

    /// Dónde trabajaba la última vez: lo que se sabe antes de cargar la conversación.
    pub fn seed_place(&mut self, path: PathBuf) {
        self.place_hints.insert(0, Hint { path, edit: false });
    }

    /// Carpeta donde trabaja ahora, entre las copias del proyecto.
    pub fn find_place(&self, trees: &[Worktree]) -> PathBuf {
        // Sin repositorio, o antes de leerlo, queda la que ya se sabía.
        if trees.is_empty() { self.workdir.clone() } else { resolve(&self.place_hints, trees, &self.launch.cwd) }
    }

    fn folder_name(&self) -> String {
        self.workdir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// Debajo del título: rama, si es una copia o tu carpeta, cambios y PR.
    pub(super) fn place_line(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let own_copy = self.workdir != self.project;
        let open = self.open_config.as_deref() == Some(MENU);
        let (added, removed) = self.changed;
        let path: SharedString = self.workdir.to_string_lossy().into_owned().into();
        let (icon, name) = match &self.place {
            Some(branch) => ("git-branch", branch.clone()),
            None => ("folder", self.folder_name()),
        };
        let menu = open.then(|| motion::body(cx, |this, cx| this.place_menu(cx)));
        h_flex()
            .px_6()
            .pb_1p5()
            .gap_2()
            .items_center()
            .text_xs()
            .text_color(style::muted())
            .child(
                h_flex()
                    .id("chat-place")
                    .relative()
                    .min_w_0()
                    .h(px(22.))
                    .ml(px(-6.))
                    .px_1p5()
                    .gap_2()
                    .items_center()
                    .rounded_md()
                    .cursor_pointer()
                    .when(open, |d| d.bg(style::panel_hover()))
                    .hover(|d| d.bg(style::panel_hover()))
                    .when(!open, |d| d.tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx)))
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap_1()
                            .items_center()
                            .child(crate::icons::ui(icon, px(12.), style::muted()))
                            .child(div().min_w_0().truncate().child(name)),
                    )
                    .child(div().flex_none().text_color(style::faint()).child(if own_copy { "Worktree" } else { "Local" }))
                    .when(added + removed > 0, |d| {
                        d.child(
                            h_flex()
                                .flex_none()
                                .gap_1()
                                .child(div().text_color(style::good()).child(format!("+{added}")))
                                .child(div().text_color(style::bad()).child(format!("−{removed}"))),
                        )
                    })
                    .child(crate::icons::ui("chevron-down", px(11.), style::faint()))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(MENU, cx)))
                    .child(Menu::new("place-popup", div().top(px(26.)).left_0(), menu).snap(Anchor::TopLeft)),
            )
            .when_some(self.pr, |d, (n, conflicts)| {
                d.child(
                    h_flex()
                        .id("chat-pr")
                        .flex_none()
                        .gap_1()
                        .h(px(22.))
                        .px_1p5()
                        .items_center()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|d| d.bg(style::panel_hover()).text_color(style::text()))
                        .tooltip(|window, cx| Tooltip::new("This session's pull request").build(window, cx))
                        .child(crate::icons::ui("git-pull-request", px(12.), style::muted()))
                        .child(format!("#{n}"))
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(ChatEvent::OpenPr(n)))),
                )
                .child(
                    crate::pr_view::merge_button("chat-pr-merge", conflicts, true)
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(ChatEvent::MergePr(n)))),
                )
            })
    }

    fn place_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let row = |id: &'static str, icon: &'static str, label: &'static str| {
            h_flex()
                .id(id)
                .px_2()
                .py_1()
                .gap_2()
                .items_center()
                .rounded_md()
                .cursor_pointer()
                .hover(|d| d.bg(style::panel_hover()))
                .child(crate::icons::ui(icon, px(13.), style::muted()))
                .child(label)
        };
        let reveal = if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in file manager" };
        v_flex()
            .id("place-menu")
            .occlude()
            .w(px(200.))
            .p_1()
            .rounded_lg()
            .border_1()
            .border_color(style::border())
            .bg(style::panel())
            .shadow_lg()
            .text_color(style::text())
            .child(row("place-changes", "file-diff", "See changes").on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.open_config = None;
                cx.emit(ChatEvent::OpenChanges);
                cx.notify();
            })))
            .child(row("place-terminal", "terminal", "Open terminal here").on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.open_config = None;
                cx.emit(ChatEvent::OpenTerminal);
                cx.notify();
            })))
            .child(row("place-reveal", "folder", reveal).on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.open_config = None;
                cx.reveal_path(&this.workdir);
                cx.notify();
            })))
            .when_some(self.place.clone(), |d, branch| {
                d.child(row("place-copy", "copy", "Copy branch name").on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.open_config = None;
                    cx.write_to_clipboard(ClipboardItem::new_string(branch.clone()));
                    cx.notify();
                })))
            })
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.config_closed = this.open_config.take().map(|id| (id, Instant::now()));
                cx.notify();
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Hint, hints_of, resolve};
    use kuaky_acp::{Location, ToolCall};
    use kuaky_git::Worktree;
    use std::path::Path;

    const HOME: &str = "/p/app";

    /// Las rutas de estas pruebas, absolutas también en Windows.
    fn at(path: &str) -> String {
        if cfg!(windows) && path.starts_with('/') { format!("C:{path}") } else { path.into() }
    }

    fn trees() -> Vec<Worktree> {
        let tree = |path: &str, main| Worktree { path: at(path).into(), branch: Some(path.rsplit('/').next().unwrap().into()), main };
        vec![tree(HOME, true), tree("/p/app/.claude/worktrees/fix", false), tree("/k/other", false)]
    }

    fn place(calls: &[ToolCall], home: &str) -> String {
        let home = at(home);
        let hints: Vec<Hint> = calls.iter().flat_map(|c| hints_of(c, Path::new(&home))).collect();
        let place = resolve(&hints, &trees(), Path::new(&home)).to_string_lossy().into_owned();
        if cfg!(windows) { place.trim_start_matches("C:").replace('\\', "/") } else { place }
    }

    fn run(folder: &str) -> ToolCall {
        ToolCall { kind: Some("execute".into()), folder: Some(at(folder)), ..Default::default() }
    }

    fn edit(path: &str) -> ToolCall {
        ToolCall { kind: Some("edit".into()), locations: vec![Location { path: at(path), line: None }], ..Default::default() }
    }

    #[test]
    fn follows_the_agent_into_a_worktree() {
        const FIX: &str = "/p/app/.claude/worktrees/fix";
        assert_eq!(place(&[], HOME), HOME);
        assert_eq!(place(&[run(FIX)], HOME), FIX);
        assert_eq!(place(&[run(".claude/worktrees/fix")], HOME), FIX);
        assert_eq!(place(&[edit("/p/app/.claude/worktrees/fix/src/a.rs")], HOME), FIX);
        let enter = ToolCall {
            tool_name: Some("EnterWorktree".into()),
            text: Some(format!("Created worktree at “{}” on branch “fix”. The session is now…", at(FIX))),
            ..Default::default()
        };
        assert_eq!(place(&[enter.clone()], HOME), FIX);
        let exit = ToolCall { tool_name: Some("ExitWorktree".into()), ..Default::default() };
        assert_eq!(place(&[enter, exit], HOME), HOME);
    }

    #[test]
    fn notes_in_the_main_folder_do_not_move_it() {
        const FIX: &str = "/p/app/.claude/worktrees/fix";
        assert_eq!(place(&[run(FIX), edit("/p/app/PLAN.md")], HOME), FIX);
        // Con un comando sí volvió; carpetas ajenas y rutas relativas no dicen nada.
        assert_eq!(place(&[run(FIX), run(HOME)], HOME), HOME);
        assert_eq!(place(&[run(FIX), run("/tmp/x"), run("src")], HOME), FIX);
        // El worktree ya no existe: la carpeta que lo contenía.
        assert_eq!(place(&[run("/p/app/.claude/worktrees/gone")], HOME), HOME);
    }

    #[test]
    fn a_session_in_its_own_copy_stays_there() {
        assert_eq!(place(&[], "/k/other"), "/k/other");
        assert_eq!(place(&[edit("/p/app/a.rs")], "/k/other"), "/k/other");
        // Los subagentes no mueven al chat.
        let sub = ToolCall { parent: Some("a1".into()), ..run(HOME) };
        assert_eq!(place(&[sub], "/k/other"), "/k/other");
        // Desde una subcarpeta de la principal, volver es volver ahí.
        assert_eq!(place(&[run(HOME)], "/p/app/web"), "/p/app/web");
    }
}
