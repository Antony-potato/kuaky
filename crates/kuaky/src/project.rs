//! Project workspace view: open agent sessions on the left, tabs in the center,
//! and one scrolling column of foldable sections on the right.

use crate::agent_status::AgentState;
use crate::agent_tasks::TaskWatcher;
use crate::lines::{LineKind, LineSession, LineStore};
use crate::chat_view::{ChatEvent, ChatLaunch, ChatStatus, ChatView, PlanUsage};
use crate::conflict_view::{ConflictEvent, ConflictView};
use crate::diff_view::DiffView;
use crate::file_tree::{FileTree, FileTreeEvent};
use crate::file_view::FileView;
use crate::graph_view::{GraphEvent, GraphView};
use crate::home::tilde;
use crate::icons;
use crate::motion::{self, Held, Menu, Stage};
use crate::quick_open::{QuickOpen, QuickOpenEvent};
use crate::search_view::{SearchEvent, SearchView};
use crate::state::{self, SavedSession};
use crate::style::{self, human};
use crate::terminal_view::{TerminalView, TerminalViewEvent};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::resizable::{ResizablePanelEvent, ResizableState, h_resizable, resizable_panel};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kuaky_git::{Branch, Change, MergeMethod, MergeOutcome, MergePreview, PrMergeMethod, PullRequest, Repo, Worktree};
use kuaky_term::Launch;
use kuaky_usage::{Agent, AgentLimits, UsageEvent};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

actions!(project, [NewTerminal, CloseTab, NextTab, PrevTab, QuickOpenFile, SearchProject, ToggleSidebar, ToggleRightColumn, OpenBrowser]);

#[path = "metro.rs"]
mod metro;
#[path = "prs.rs"]
mod prs;
#[path = "delegate.rs"]
pub(crate) mod delegate;
#[path = "artifacts.rs"]
mod artifacts;
#[path = "triage.rs"]
mod triage;
#[path = "autopilot.rs"]
mod autopilot;
pub use autopilot::WatchedPr;
pub(crate) use triage::short_age;
#[path = "compare.rs"]
mod compare;
#[path = "organizer.rs"]
mod organizer;
#[path = "sections.rs"]
mod sections;
#[path = "session_tree.rs"]
mod session_tree;
#[cfg(feature = "screenshot")]
#[path = "showcase.rs"]
mod showcase;
#[path = "right_panel.rs"]
mod right_panel;
#[path = "rails.rs"]
mod rails;
#[path = "doc_pane.rs"]
mod doc_pane;
#[path = "mascot.rs"]
pub(crate) mod mascot;
pub use compare::Comparison;
pub(crate) use prs::pr_numbers_in;
pub use metro::LiveSummary;

/// How to open an agent chat (ACP).
#[derive(Default)]
struct ChatOpts {
    resume: Option<String>,
    uid: Option<String>,
    title: Option<String>,
    line: Option<String>,
    draft: Option<String>,
    role: Option<String>,
    cwd: Option<PathBuf>,
    /// Dónde trabajaba la última vez, si el agente se había cambiado de carpeta.
    works_in: Option<PathBuf>,
    /// Sesión que la abrió con las herramientas de kuaky.
    opened_by: Option<String>,
    /// Abrir la pestaña sin cambiar a ella ni tomar el foco.
    background: bool,
    /// Restaurada en segundo plano: no arranca el proceso del agente hasta que el usuario la abra.
    lazy: bool,
    /// Modelo con el que empieza (comparar modelos).
    model: Option<String>,
}

/// How to start an agent terminal.
#[derive(Default)]
struct SpawnOpts {
    /// `None` = new conversation; `Some("")` = latest in the folder; `Some(id)` = that one.
    resume: Option<String>,
    custom_name: Option<String>,
    custom_color: Option<u32>,
    /// Keep this kuaky session ID (resumed sessions keep their metro line).
    uid: Option<String>,
    /// Metro line to attach the session to.
    line: Option<String>,
    /// Text left typed in the agent's input (not sent).
    paste: Option<String>,
    /// Connection role (review, tester, second opinion, relay).
    role: Option<String>,
    /// Extra CLI arguments for this launch only.
    extra_args: Option<String>,
}

pub fn init(cx: &mut App) {
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-t", NewTerminal, Some("Project")),
        KeyBinding::new("cmd-p", QuickOpenFile, Some("Project")),
        KeyBinding::new("cmd-shift-f", SearchProject, Some("Project")),
        KeyBinding::new("cmd-w", CloseTab, Some("Project")),
        KeyBinding::new("cmd-shift-]", NextTab, Some("Project")),
        KeyBinding::new("cmd-shift-[", PrevTab, Some("Project")),
        KeyBinding::new("cmd-b", ToggleSidebar, Some("Project")),
        KeyBinding::new("cmd-alt-b", ToggleRightColumn, Some("Project")),
        KeyBinding::new("cmd-shift-b", OpenBrowser, Some("Project")),
    ]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-t", NewTerminal, Some("Project && !Terminal")),
        KeyBinding::new("ctrl-p", QuickOpenFile, Some("Project && !Terminal")),
        KeyBinding::new("ctrl-shift-f", SearchProject, Some("Project && !Terminal")),
        KeyBinding::new("ctrl-shift-b", OpenBrowser, Some("Project && !Terminal")),
        KeyBinding::new("ctrl-shift-w", CloseTab, Some("Project && !Terminal")),
        KeyBinding::new("ctrl-tab", NextTab, Some("Project && !Terminal")),
        KeyBinding::new("ctrl-shift-tab", PrevTab, Some("Project && !Terminal")),
        KeyBinding::new("ctrl-b", ToggleSidebar, Some("Project && !Terminal")),
        KeyBinding::new("ctrl-alt-b", ToggleRightColumn, Some("Project && !Terminal")),
    ]);
}

/// Agent (or plain shell) that can be launched in a terminal session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Harness {
    Claude,
    Codex,
    Antigravity,
    Gemini,
    OpenCode,
    Shell,
}

impl Harness {
    pub(crate) const AGENTS: [Harness; 5] = [Harness::Claude, Harness::Codex, Harness::Antigravity, Harness::Gemini, Harness::OpenCode];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Harness::Claude => "Claude Code",
            Harness::Codex => "Codex",
            Harness::Antigravity => "Antigravity",
            Harness::Gemini => "Gemini CLI",
            Harness::OpenCode => "OpenCode",
            Harness::Shell => "Terminal",
        }
    }

    pub(crate) fn command(self) -> Option<&'static str> {
        match self {
            Harness::Claude => Some("claude"),
            Harness::Codex => Some("codex"),
            Harness::Antigravity => Some("agy"),
            Harness::Gemini => Some("gemini"),
            Harness::OpenCode => Some("opencode"),
            Harness::Shell => None,
        }
    }

    /// Program and arguments for ACP chat mode (kept in code for future native agent UI).
    #[allow(dead_code)]
    pub(crate) fn chat_command(self) -> Option<(PathBuf, Vec<String>)> {
        let (program, args): (&str, &[&str]) = match self {
            Harness::Claude => ("claude-agent-acp", &[]),
            Harness::Codex => ("codex-acp", &[]),
            Harness::Antigravity => ("agy", &["acp"]),
            Harness::Gemini => ("gemini", &["--acp"]),
            Harness::OpenCode => ("opencode", &["acp"]),
            Harness::Shell => return None,
        };
        if let Some(path) = kuaky_git::find_agent(program) {
            return Some((path, args.iter().map(|a| a.to_string()).collect()));
        }
        // Sin el adaptador instalado (lo normal en Windows), el oficial por npx
        // (como Zed), solo si la CLI del agente está instalada (usa su misma sesión).
        let package = match self {
            Harness::Claude => CLAUDE_ACP_PACKAGE,
            Harness::Codex => CODEX_ACP_PACKAGE,
            _ => return None,
        };
        kuaky_git::find_agent(self.command()?)?;
        let npx = kuaky_git::find_agent("npx")?;
        Some((npx, vec!["-y".into(), package.into()]))
    }

    /// Stable key used for persisted state and settings.
    pub(crate) fn key(self) -> &'static str {
        self.command().unwrap_or("shell")
    }

    pub(crate) fn from_key(key: &str) -> Option<Harness> {
        Harness::AGENTS.into_iter().chain([Harness::Shell]).find(|h| h.key() == key)
    }

    /// Arguments to resume a conversation: the given one, or the latest in the folder.
    fn resume_args(self, conversation: Option<&str>) -> String {
        let id = conversation.filter(|id| crate::agent_history::valid_id(id));
        match (self, id) {
            (Harness::Claude, Some(id)) => format!(" --resume {id}"),
            (Harness::Claude, None) => " --continue".into(),
            (Harness::Antigravity, Some(id)) => format!(" --conversation {id}"),
            (Harness::Antigravity, None) => " --continue".into(),
            (Harness::Codex, Some(id)) => format!(" resume {id}"),
            (Harness::Codex, None) => " resume --last".into(),
            _ => String::new(),
        }
    }

    pub(crate) fn agent(self) -> Option<Agent> {
        match self {
            Harness::Claude => Some(Agent::ClaudeCode),
            Harness::Codex => Some(Agent::Codex),
            Harness::Antigravity => Some(Agent::Antigravity),
            Harness::Gemini => Some(Agent::GeminiCli),
            Harness::OpenCode => Some(Agent::OpenCode),
            Harness::Shell => None,
        }
    }
}

/// Adaptador ACP de Codex (versión fija, la misma que ofrece el registro de Zed).
const CODEX_ACP_PACKAGE: &str = "@agentclientprotocol/codex-acp@2.10.0";
/// Adaptador ACP de Claude Code, mientras `claude_updates` baja el suyo.
const CLAUDE_ACP_PACKAGE: &str = "@agentclientprotocol/claude-agent-acp@0.119.2";

const SESSION_COLORS: &[(&str, u32)] = &[
    ("Teal", 0x5eead4),
    ("Violet", 0xa78bfa),
    ("Coral", 0xe07a5f),
    ("Blue", 0x60a5fa),
    ("Green", 0x4ade80),
    ("Amber", 0xfbbf24),
    ("Pink", 0xf472b6),
    ("Red", 0xf87171),
];

struct RenameSession {
    tab_id: usize,
    input: Entity<InputState>,
    color: Option<u32>,
    _sub: Subscription,
}

struct MergeModal {
    branch: String,
    base: String,
    worktree: Option<PathBuf>,
    preview: Option<Result<MergePreview, String>>,
    busy: bool,
    error: Option<String>,
}

enum TabKind {
    Terminal {
        view: Entity<TerminalView>,
        harness: Harness,
        worktree: Option<String>,
        cwd: PathBuf,
        custom_name: Option<String>,
        custom_color: Option<u32>,
    },
    File(Entity<FileView>),
    Diff(Entity<DiffView>),
    Conflicts(Entity<ConflictView>),
    #[allow(dead_code)]
    Chat { view: Entity<ChatView>, harness: Harness },
    Search(Entity<SearchView>),
    Review(Entity<crate::review_view::ReviewView>),
    Pr(Entity<crate::pr_view::PrView>),
    Canvas(Entity<crate::canvas_view::CanvasView>),
    Preview(Entity<crate::preview_view::PreviewView>),
    Compare(Entity<compare::CompareView>),
}

struct Tab {
    id: usize,
    kind: TabKind,
}

/// A session being dragged onto another metro line in the sidebar.
#[derive(Clone)]
pub(crate) struct DraggedSession {
    uid: String,
    title: SharedString,
}

impl Render for DraggedSession {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(style::muted())
            .bg(style::panel_hover())
            .text_sm()
            .text_color(style::text())
            .child(self.title.clone())
    }
}

/// Terminals and chats: shown in the left sidebar instead of the tab strip.
fn is_session(kind: &TabKind) -> bool {
    matches!(kind, TabKind::Terminal { .. } | TabKind::Chat { .. })
}

struct RightTerminal {
    id: usize,
    view: Entity<TerminalView>,
}

/// Secciones de la columna derecha, en el orden en que se apilan.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SidePanel {
    Branches,
    Session,
    Changes,
    Prs,
    Files,
    Map,
    Graph,
    Actions,
    Artifacts,
    Terminals,
}

impl SidePanel {
    pub(crate) const ALL: [SidePanel; 10] = [
        SidePanel::Branches,
        SidePanel::Session,
        SidePanel::Changes,
        SidePanel::Prs,
        SidePanel::Files,
        SidePanel::Map,
        SidePanel::Graph,
        SidePanel::Actions,
        SidePanel::Artifacts,
        SidePanel::Terminals,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            SidePanel::Session => "Plan",
            SidePanel::Changes => "Changes",
            SidePanel::Files => "Files",
            SidePanel::Map => "Map",
            SidePanel::Prs => "Pull requests",
            SidePanel::Branches => "Branches",
            SidePanel::Actions => "Actions",
            SidePanel::Graph => "History",
            SidePanel::Artifacts => "Diagrams and browser",
            SidePanel::Terminals => "Terminals",
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            SidePanel::Session => "session",
            SidePanel::Changes => "changes",
            SidePanel::Files => "files",
            SidePanel::Map => "map",
            SidePanel::Prs => "prs",
            SidePanel::Branches => "branches",
            SidePanel::Actions => "actions",
            SidePanel::Graph => "graph",
            SidePanel::Artifacts => "artifacts",
            SidePanel::Terminals => "terminals",
        }
    }

    /// One line for Settings, so each section is clear.
    pub(crate) fn about(self) -> &'static str {
        match self {
            SidePanel::Session => "The open session: its plan, subagents and pull request.",
            SidePanel::Changes => "Uncommitted changes in this folder.",
            SidePanel::Files => "Project file tree.",
            SidePanel::Map => "Goals and their sessions, as a small map.",
            SidePanel::Prs => "Open pull requests: merge, resolve conflicts, see which session made each one.",
            SidePanel::Branches => "Branches and worktrees (separate folders where an agent works on its own branch without touching yours).",
            SidePanel::Actions => "GitHub Actions: launch a workflow by hand (branch and inputs), follow its runs, re-run or cancel.",
            SidePanel::Graph => "Commit history as a graph, like VS Code.",
            SidePanel::Artifacts => "Diagrams the agents drew, and a preview of the running project.",
            SidePanel::Terminals => "Terminals beside the chat.",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            SidePanel::Session => "list-checks",
            SidePanel::Changes => "file-diff",
            SidePanel::Files => "files",
            SidePanel::Map => "route",
            SidePanel::Prs => "git-pull-request",
            SidePanel::Branches => "git-branch",
            SidePanel::Actions => "circle-play",
            SidePanel::Graph => "git-graph",
            SidePanel::Artifacts => "shapes",
            SidePanel::Terminals => "terminal",
        }
    }
}

/// Actividad de un agente en este proyecto.
struct ActivityRow {
    agent: Agent,
    model: Arc<str>,
    last: jiff::Timestamp,
    turns: u64,
    tokens: u64,
}

#[derive(Default)]
struct GitState {
    branch: Option<String>,
    default_branch: Option<String>,
    changes: Vec<Change>,
    /// Líneas agregadas y quitadas sin commit.
    changed_lines: (u64, u64),
    branches: Vec<Branch>,
    worktrees: Vec<Worktree>,
    prs: Option<Result<Vec<PullRequest>, String>>,
    prs_loading: bool,
    pr_action_error: Option<String>,
    pr_merging: Option<u64>,
    is_merging: bool,
}

pub struct ProjectView {
    root: PathBuf,
    repo: Option<Repo>,
    tabs: Vec<Tab>,
    active: Option<usize>,
    next_id: usize,
    tree: Entity<FileTree>,
    graph: Entity<GraphView>,
    actions: Entity<crate::actions_panel::ActionsPanel>,
    /// Columna derecha: secciones apiladas.
    right: right_panel::RightColumn,
    mascot: mascot::Mascot,
    /// Embedded terminals in the bottom-right zone.
    right_terminals: Vec<RightTerminal>,
    active_right_terminal: Option<usize>,
    git: GitState,
    /// Agents detected on this machine and their CLI path.
    installed: HashMap<Harness, PathBuf>,
    /// ACP-capable agents (kept for future native agent UI).
    #[allow(dead_code)]
    chat_agents: HashMap<Harness, (PathBuf, Vec<String>)>,
    /// Launch target chosen in the New Session menu (`false` = This folder, `true` = New branch).
    /// Línea a la que se agrega la sesión nueva (menú abierto en su encabezado).
    new_session_line: Option<String>,
    /// Cuándo se cerró el menú al pulsar fuera (para que su botón no lo reabra).
    new_session_closed: Option<Instant>,
    /// En el menú de una línea: la sesión se bifurca en una sub-línea.
    new_session_branch: bool,
    new_session_menu: bool,
    /// New sessions open as kuaky's own chat (ACP) instead of a terminal.
    previous_expanded: bool,
    activity: Vec<ActivityRow>,
    today_by_agent: HashMap<Agent, (u64, u64)>,
    limits: Vec<AgentLimits>,
    focus: FocusHandle,
    /// Previous sessions from the last time this project was open.
    previous: Vec<SavedSession>,
    quick_open: Option<Entity<QuickOpen>>,
    /// Servidores locales que muestran las terminales (panel Artifacts).
    local_urls: Vec<String>,
    /// Artefacto con "Delete?" a la vista (el segundo clic lo borra).
    deleting: Option<String>,
    rename_modal: Held<RenameSession>,
    merge_modal: Held<MergeModal>,
    /// Terminal currently resolving merge conflicts via an agent.
    conflict_agent_view: Option<Entity<TerminalView>>,
    /// Shown after the conflict-resolution agent finishes so the user can approve & complete merge.
    merge_approval_ready: bool,
    layout: Entity<ResizableState>,
    lsp: Entity<crate::lsp::LspStore>,
    /// Metro map: goals (lines) and their steps.
    lines: LineStore,
    /// Claude Code task lists per session uid.
    task_watchers: HashMap<String, TaskWatcher>,
    /// Full-screen board (`None` = closed).
    board: Held<metro::Board>,
    /// Chats conectados (revisor ↔ autor).
    relays: Vec<metro::Relay>,
    /// Chat al que se está siguiendo (abre los archivos que toca su agente).
    following: Option<Entity<ChatView>>,
    /// Center split: the session shown on the left and the file/diff/PR on the
    /// right (tab ids). Opening a file never hides the chat.
    shown_session: Option<usize>,
    shown_doc: Option<usize>,
    /// The right (document) side was closed with its ×.
    doc_hidden: bool,
    /// La lista de documentos abiertos está desplegada.
    docs_menu: bool,
    /// Columna derecha a la vista aunque haya un documento en su lugar.
    column_beside_doc: bool,
    center_split: Entity<ResizableState>,
    rails: rails::Rails,
    /// Left sidebar folded into a thin rail.
    left_collapsed: bool,
    /// Barra plegada: el cursor está sobre la columna de íconos.
    rail_hovered: bool,
    /// Barra plegada abierta encima de todo mientras el cursor está en ella.
    left_peek: bool,
    /// Sesión (uid) → PR que hizo.
    session_prs: HashMap<String, u64>,
    /// Sesiones (uid) con su lista de subagentes abierta; se guarda con el proyecto.
    subagents_open: std::collections::HashSet<String>,
    /// Líneas (id) cuyas sub-líneas están plegadas en la barra izquierda; se guarda con el proyecto.
    collapsed_lines: std::collections::HashSet<String>,
    /// Líneas (id) y sesiones (uid) desplegadas a mano: las que abrió un chat, y los
    /// objetivos de días anteriores, empiezan plegados. Se guarda con el proyecto.
    unfolded: std::collections::HashSet<String>,
    /// Líneas (id) fijadas arriba en la barra izquierda; se guarda con el proyecto.
    pinned_lines: std::collections::HashSet<String>,
    /// Muestra líneas archivadas en la barra izquierda en lugar de sesiones activas.
    sessions_archived_view: bool,
    /// Buscador rápido de sesiones/archivados abierto en la barra izquierda.
    session_search_open: bool,
    session_search: Entity<InputState>,
    sessions_scroll: ScrollHandle,
    organizer: organizer::Organizer,
    /// Secciones propias, debajo del organizador; se guardan con el proyecto.
    sections: sections::Sections,
    /// Filtro de fecha en la barra izquierda de sesiones; se guarda con el proyecto.
    session_filter: DateFilter,
    session_filter_menu: bool,
    session_filter_pick_day: bool,
    session_filter_closed: Option<Instant>,
    /// Barra como árbol por objetivo en vez de por estado; se guarda con el proyecto.
    group_by_line: bool,
    /// Solo las sesiones de esta línea (y sus sub-líneas) en la barra por estado.
    line_filter: Option<String>,
    /// Sesiones (uid) pospuestas, con la hora (Unix) a la que vuelven.
    snoozed: HashMap<String, i64>,
    /// Encargos entre sesiones: quien trabaja → quien espera su respuesta.
    reports: HashMap<String, String>,
    watched_prs: std::collections::BTreeMap<u64, WatchedPr>,
    comparisons: Vec<Comparison>,
    compare_modal: Held<compare::CompareModal>,
    /// Sesiones (uid) dadas por terminadas, y cuándo.
    settled: HashMap<String, i64>,
    /// Secciones plegables (pospuestas, terminadas) que el usuario abrió.
    open_sections: Vec<triage::Section>,
    /// Menú abierto de una sesión de la barra (id de su pestaña).
    row_menu: Option<(usize, triage::RowMenu)>,
    row_menu_closed: Option<(usize, Instant)>,
    snooze_hours: Entity<InputState>,
    undo: Option<triage::Undo>,
    undo_serial: usize,
    /// Sesiones (uid) que terminaron un turno y el usuario aún no ha visto.
    unseen_done: std::collections::HashSet<String>,
    /// Sesión resolviendo conflictos de un PR → se une cuando termine su turno.
    pending_merges: HashMap<String, u64>,
    /// Filtros y menús del panel de PRs (por fecha y autor, y menú de agentes para un PR).
    pr_date_filter: DateFilter,
    pr_author_filter: Option<String>,
    pr_filter_menu: Option<prs::PrFilterMenu>,
    /// La barra de filtros de los PRs está a la vista.
    pr_filters_shown: bool,
    pr_filter_pick_day: bool,
    pr_filter_closed: Option<Instant>,
    pr_session_menu: Option<u64>,
    pr_session_closed: Option<Instant>,
    /// Shown in the window (other projects stay open in the background).
    visible: bool,
    /// Suppresses intermediate `persist()` calls while restoring saved files/sessions in `new`.
    restoring: bool,
    _subs: Vec<Subscription>,
}

impl ProjectView {
    pub fn new(root: PathBuf, usage: Option<Arc<Vec<UsageEvent>>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tree = cx.new(|cx| FileTree::new(root.clone(), cx));
        let sub = cx.subscribe_in(&tree, window, |this, _, ev: &FileTreeEvent, window, cx| match ev {
            FileTreeEvent::OpenFile(path) => this.open_file(path.clone(), window, cx),
        });
        let repo = Repo::discover(&root);
        let graph = cx.new(|cx| GraphView::new(repo.clone(), cx));
        let saved_pins = state::get(cx).projects.get(root.to_string_lossy().as_ref()).map(|p| p.pinned_workflows.clone()).unwrap_or_default();
        let actions = cx.new(|_| crate::actions_panel::ActionsPanel::new(repo.clone(), saved_pins));
        let actions_sub = cx.subscribe_in(&actions, window, |this, _, ev: &crate::actions_panel::ActionsEvent, window, cx| match ev {
            crate::actions_panel::ActionsEvent::Finished { title, message } => {
                let shown = this.right_card_shown(cx) && this.is_section_open(SidePanel::Actions, cx);
                this.notify(title.clone(), message.clone(), shown, window, cx);
                cx.notify();
            }
            crate::actions_panel::ActionsEvent::Pinned => this.persist(cx),
        });
        let graph_sub = cx.subscribe_in(&graph, window, |this, _, ev: &GraphEvent, window, cx| match ev {
            GraphEvent::OpenCommit { hash, short_hash, subject } => {
                let Some(repo) = this.repo.clone() else { return };
                let h = hash.clone();
                this.open_diff(
                    format!("Commit {short_hash}"),
                    subject.clone(),
                    move || repo.diff_commit(&h),
                    window,
                    cx,
                );
            }
        });
        let layout = cx.new(|_| ResizableState::default());
        let layout_sub = cx.subscribe(&layout, |_, layout, _: &ResizablePanelEvent, cx| {
            let sizes = layout.read(cx).sizes().clone();
            // Un lado plegado mide 0: se queda con el ancho que tenía.
            let width = |i: usize| sizes.get(i).map(|w| f32::from(*w)).filter(|w| *w > 0.);
            state::update(cx, |s| {
                s.left_width = width(0).or(s.left_width);
                s.right_width = width(2).or(s.right_width);
            });
        });
        let key = root.to_string_lossy().into_owned();
        state::update(cx, |s| state::touch_recent(s, &key));
        let saved = state::get(cx).projects.get(&key).cloned().unwrap_or_default();
        // Sessions open when kuaky closed come back by themselves; the rest go to Previous.
        // (Agent terminals without a conversation ID stay in Previous: `--continue`
        // would reopen the same latest conversation for all of them.)
        let capture = std::env::var_os("KUAKY_SCREENSHOT").is_some();
        let (reopen, closed): (Vec<SavedSession>, Vec<SavedSession>) = saved.sessions.clone().into_iter().partition(|s| {
            s.open && !capture && (s.chat || s.harness == Harness::Shell.key() || s.conversation.as_deref().is_some_and(|c| !c.is_empty()))
        });
        let closed: Vec<SavedSession> = closed.into_iter().map(|mut s| {
            s.open = false;
            s
        }).collect();
        let previous = with_agent_history(closed, &root);
        let key_path = root.clone();
        let right = right_panel::RightColumn::new(&root);
        let session_search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter sessions…"));
        let session_search_sub = cx.subscribe(&session_search, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        let snooze_hours = cx.new(|cx| InputState::new(window, cx).placeholder("Hours, then Enter"));
        let snooze_sub = cx.subscribe(&snooze_hours, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.snooze_typed(cx);
            }
        });
        let section_name = cx.new(|cx| InputState::new(window, cx).placeholder("Section name"));
        let section_sub = cx.subscribe(&section_name, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.save_section(cx);
            }
        });
        let lsp = cx.new(|_| crate::lsp::LspStore::new(root.clone()));
        let lsp_sub = cx.subscribe_in(&lsp, window, |this, _, ev: &crate::lsp::LspStoreEvent, window, cx| match ev {
            crate::lsp::LspStoreEvent::OpenLocation { path, line, column } => {
                this.open_file_at(path.clone(), *line, *column, window, cx)
            }
        });
        let mut this = Self {
            activity: usage.as_deref().map(|u| activity_for(&root, u)).unwrap_or_default(),
            today_by_agent: usage.as_deref().map(|u| today_usage_by_agent(u)).unwrap_or_default(),
            root,
            repo,
            tabs: Vec::new(),
            active: None,
            next_id: 0,
            tree,
            graph,
            actions,
            right,
            right_terminals: Vec::new(),
            active_right_terminal: None,
            git: GitState::default(),
            installed: HashMap::new(),
            chat_agents: HashMap::new(),
            new_session_line: None,
            new_session_closed: None,
            new_session_branch: false,
            new_session_menu: false,
            previous_expanded: false,
            limits: Vec::new(),
            focus: cx.focus_handle(),
            previous,
            quick_open: None,
            local_urls: Vec::new(),
            deleting: None,
            rename_modal: Default::default(),
            merge_modal: Default::default(),
            conflict_agent_view: None,
            merge_approval_ready: false,
            layout,
            lsp,
            lines: {
                let mut lines = LineStore::load(&key_path);
                lines.prune_empty(&[]);
                lines
            },
            task_watchers: HashMap::new(),
            board: Default::default(),
            relays: Vec::new(),
            following: None,
            shown_session: None,
            shown_doc: None,
            doc_hidden: false,
            docs_menu: false,
            column_beside_doc: false,
            mascot: Default::default(),
            center_split: cx.new(|_| ResizableState::default()),
            rails: Default::default(),
            left_collapsed: state::get(cx).left_collapsed || (cfg!(feature = "screenshot") && std::env::var("KUAKY_DEMO_COLLAPSED").is_ok()),
            rail_hovered: false,
            left_peek: cfg!(feature = "screenshot") && std::env::var("KUAKY_DEMO_PEEK").is_ok(),
            session_prs: HashMap::new(),
            subagents_open: saved.subagents_open.iter().cloned().collect(),
            collapsed_lines: saved.collapsed_lines.iter().cloned().collect(),
            unfolded: saved.unfolded.iter().cloned().collect(),
            pinned_lines: saved.pinned_lines.iter().cloned().collect(),
            sessions_archived_view: false,
            session_search_open: false,
            session_search,
            sessions_scroll: ScrollHandle::new(),
            organizer: organizer::Organizer::restored(saved.organizer.clone()),
            sections: sections::Sections::restored(saved.sections.clone(), section_name),
            session_filter: DateFilter::from_key(&saved.session_filter),
            session_filter_menu: false,
            session_filter_pick_day: false,
            session_filter_closed: None,
            group_by_line: !saved.group_by_status,
            line_filter: None,
            snoozed: saved.snoozed.clone().into_iter().collect(),
            reports: HashMap::new(),
            watched_prs: saved.watched_prs.clone(),
            comparisons: saved.comparisons.clone(),
            compare_modal: Default::default(),
            settled: saved.settled.clone().into_iter().collect(),
            open_sections: Vec::new(),
            row_menu: None,
            row_menu_closed: None,
            snooze_hours,
            undo: None,
            undo_serial: 0,
            unseen_done: std::collections::HashSet::new(),
            pending_merges: HashMap::new(),
            pr_date_filter: DateFilter::All,
            pr_author_filter: None,
            pr_filter_menu: None,
            pr_filters_shown: false,
            pr_filter_pick_day: false,
            pr_filter_closed: None,
            pr_session_menu: None,
            pr_session_closed: None,
            visible: true,
            restoring: true,
            _subs: vec![sub, graph_sub, layout_sub, session_search_sub, snooze_sub, section_sub, lsp_sub],
        };
        this._subs.push(actions_sub);
        let actions_obs = cx.observe(&this.actions, |_, _, cx| cx.notify());
        this._subs.push(actions_obs);
        // Actions se sigue en segundo plano si el repo tiene workflows (para avisar al terminar).
        if this.root.join(".github").join("workflows").is_dir() && kuaky_git::find_program("gh").is_some() {
            let branch = this.git.branch.clone();
            this.actions.update(cx, |a, cx| {
                a.set_branch(branch);
                a.ensure_started(cx);
            });
        }
        this.start_map_refresh(cx);
        this.load_open_sections(cx);
        this.detect_agents(cx);
        crate::claude_updates::ensure_started(cx);
        this._subs.push(cx.observe_global::<crate::claude_updates::Updates>(|this, cx| this.detect_agents(cx)));
        this.start_git_refresh(cx);
        this.start_pr_refresh(cx);
        this.start_pr_watch(window, cx);
        this.start_limits_refresh(cx);
        for file in &saved.files {
            let path = this.root.join(file);
            if path.is_file() {
                this.open_file(path, window, cx);
            }
        }
        // El lienzo y el navegador vuelven como estaban; su webview se crea cuando se ven.
        if let Some(name) = saved.canvas.clone() {
            match name.is_empty() {
                true => drop(this.canvas_tab(window, cx)),
                false => this.open_artifact(name, window, cx),
            }
        }
        if let Some(url) = saved.browser.clone() {
            this.browser_tab(Some(url).filter(|u| !u.is_empty()), window, cx);
        }
        if !saved.files.is_empty() || saved.canvas.is_some() || saved.browser.is_some() {
            this.active = this.tabs.len().checked_sub(1);
        }
        let reopen_len = reopen.len();
        for (i, session) in reopen.into_iter().enumerate() {
            let background = i + 1 < reopen_len;
            this.previous.insert(0, session);
            this.resume_with(0, background, background, window, cx);
        }
        this.restoring = false;
        // Se empieza con el chat y la columna; los documentos quedan a un clic en ella.
        this.doc_hidden = true;
        this.persist(cx);
        this.find_workplaces(cx);
        this
    }

    pub fn sidebar_collapsed(&self) -> bool {
        self.left_collapsed
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    /// Focuses the active tab (when switching back to this project).
    pub fn focus_active(&self, window: &mut Window, cx: &mut App) {
        match self.active.and_then(|i| self.tabs.get(i)).map(|t| &t.kind) {
            Some(TabKind::Terminal { view, .. }) => {
                let handle = view.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            }
            Some(TabKind::Chat { view, .. }) => {
                view.update(cx, |v, cx| v.on_activated(window, cx));
            }
            _ => match self.organizer.view.clone().filter(|_| self.organizer.shown) {
                Some(view) => view.update(cx, |v, cx| v.on_activated(window, cx)),
                None => window.focus(&self.focus, cx),
            },
        }
    }

    pub fn on_settings_changed(&mut self, cx: &mut Context<Self>) {
        self.detect_agents(cx);
        cx.notify();
    }

    /// Saves open files and sessions for this project.
    fn persist(&self, cx: &mut Context<Self>) {
        if self.restoring {
            return;
        }
        let files: Vec<String> = self
            .tabs
            .iter()
            .filter_map(|t| match &t.kind {
                TabKind::File(f) => f.read(cx).path.strip_prefix(&self.root).ok().map(|p| p.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect();
        let mut sessions: Vec<SavedSession> = self.tabs.iter().filter_map(|t| self.saved_session(t, cx)).collect();
        for p in self.previous.iter().filter(|p| !p.from_history) {
            let mut p = p.clone();
            p.open = false;
            if !sessions.iter().any(|s| s.uid.is_some() && s.uid == p.uid) && !sessions.contains(&p) {
                sessions.push(p);
            }
        }
        // Solo las de sesiones que siguen guardadas.
        let mut subagents_open: Vec<String> =
            self.subagents_open.iter().filter(|u| sessions.iter().any(|s| s.uid.as_deref() == Some(u.as_str()))).cloned().collect();
        subagents_open.sort();
        let mut collapsed_lines: Vec<String> = self.collapsed_lines.iter().filter(|id| self.lines.get(id).is_some()).cloned().collect();
        collapsed_lines.sort();
        let still_here = |id: &str| self.lines.get(id).is_some() || sessions.iter().any(|s| s.uid.as_deref() == Some(id));
        let mut unfolded: Vec<String> = self.unfolded.iter().filter(|id| still_here(id)).cloned().collect();
        unfolded.sort();
        let mut pinned_lines: Vec<String> = self.pinned_lines.iter().filter(|id| self.lines.get(id).is_some()).cloned().collect();
        pinned_lines.sort();
        let pinned_workflows = self.actions.read(cx).pinned().to_vec();
        let session_filter = self.session_filter.to_key();
        let kept = |uid: &str| sessions.iter().any(|s| s.uid.as_deref() == Some(uid));
        let snoozed = self.snoozed.iter().filter(|(u, _)| kept(u)).map(|(u, t)| (u.clone(), *t)).collect();
        let settled = self.settled.iter().filter(|(u, _)| kept(u)).map(|(u, t)| (u.clone(), *t)).collect();
        let group_by_status = !self.group_by_line;
        let (watched_prs, comparisons) = (self.watched_prs.clone(), self.comparisons.clone());
        let canvas = self.tabs.iter().find_map(|t| match &t.kind {
            TabKind::Canvas(v) => Some(v.read(cx).current().unwrap_or_default()),
            _ => None,
        });
        let browser = self.tabs.iter().find_map(|t| match &t.kind {
            TabKind::Preview(v) => Some(v.read(cx).url.clone()),
            _ => None,
        });
        let key = self.root.to_string_lossy().into_owned();
        let organizer = self.saved_organizer(cx);
        let sections = Some(self.saved_sections());
        state::update(cx, |s| {
            s.projects.insert(
                key,
                state::ProjectState {
                    files,
                    sessions,
                    subagents_open,
                    collapsed_lines,
                    unfolded,
                    pinned_lines,
                    pinned_workflows,
                    session_filter,
                    group_by_status,
                    snoozed,
                    settled,
                    watched_prs,
                    comparisons,
                    canvas,
                    browser,
                    organizer,
                    sections,
                },
            );
        });
    }

    /// Lo necesario para volver a abrir esta sesión (`None` si no hay cómo retomarla).
    fn saved_session(&self, tab: &Tab, cx: &App) -> Option<SavedSession> {
        match &tab.kind {
            TabKind::Terminal { harness, worktree, cwd, view, custom_name, custom_color } if !view.read(cx).exited => {
                let v = view.read(cx);
                let conversation = v.agent_session.clone().or_else(|| match harness {
                    Harness::Antigravity => crate::agent_history::agy_current(cwd, v.started_at),
                    _ => None,
                });
                Some(SavedSession {
                    uid: Some(v.uid.clone()),
                    harness: harness.key().to_string(),
                    cwd: cwd.to_string_lossy().into_owned(),
                    worktree: worktree.clone(),
                    works_in: None,
                    custom_name: custom_name.clone(),
                    custom_color: *custom_color,
                    conversation,
                    chat: false,
                    open: true,
                    from_history: false,
                    updated: None,
                })
            }
            TabKind::Chat { view, harness } => {
                let v = view.read(cx);
                // El agente no guarda sesiones vacías: retomar una daría error.
                if v.is_blank() {
                    return None;
                }
                // Preserve resumed chats even before `session/load` finishes (or if it failed),
                // so opening another tab or restarting kuaky never drops still-connecting chats.
                let conversation = v.session.clone().or_else(|| v.launch.resume.clone());
                // Con el hilo guardado por kuaky se puede volver aunque este agente aún no tenga sesión.
                if conversation.is_none() && !v.keeps_thread() {
                    return None;
                }
                Some(SavedSession {
                    uid: Some(v.uid.clone()),
                    harness: harness.key().to_string(),
                    cwd: v.launch.cwd.to_string_lossy().into_owned(),
                    worktree: None,
                    works_in: (v.workdir != v.launch.cwd).then(|| v.workdir.to_string_lossy().into_owned()),
                    custom_name: v.title.clone(),
                    custom_color: None,
                    conversation,
                    chat: true,
                    open: true,
                    from_history: false,
                    updated: None,
                })
            }
            _ => None,
        }
    }

    fn resume(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.resume_with(index, false, false, window, cx);
    }

    fn resume_with(&mut self, index: usize, background: bool, lazy: bool, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.previous.len() {
            return;
        }
        let saved = self.previous.remove(index);
        let Some(harness) = Harness::from_key(&saved.harness) else {
            self.previous.insert(index, saved);
            return;
        };
        let cwd = PathBuf::from(&saved.cwd);
        let cwd = if cwd.is_dir() { cwd } else { self.root.clone() };
        if saved.chat {
            let opts = ChatOpts {
                resume: saved.conversation.clone(),
                uid: saved.uid.clone(),
                title: saved.custom_name.clone(),
                cwd: Some(cwd),
                works_in: saved.works_in.clone().map(PathBuf::from),
                background,
                lazy,
                ..Default::default()
            };
            if !self.open_chat_with(harness, opts, window, cx) {
                tracing::warn!(harness = harness.key(), "could not reopen chat session; keeping in previous");
                self.previous.insert(index, saved);
                self.persist(cx);
            }
            return;
        }
        let opts = SpawnOpts {
            resume: saved.conversation.clone().or(Some(String::new())),
            custom_name: saved.custom_name,
            custom_color: saved.custom_color,
            uid: saved.uid,
            ..Default::default()
        };
        self.spawn_terminal(harness, cwd, saved.worktree, opts, window, cx);
    }

    fn open_rename_modal(&mut self, tab_id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == tab_id) else { return };
        let TabKind::Terminal { view, custom_name, custom_color, .. } = &tab.kind else { return };
        let initial = custom_name.clone().unwrap_or_else(|| view.read(cx).auto_title().to_string());
        let color = *custom_color;
        let input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("Session name (empty = automatic)");
            s.set_value(initial, window, cx);
            s
        });
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.confirm_rename(window, cx);
            }
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        self.rename_modal.open(RenameSession { tab_id, input, color, _sub: sub });
        cx.notify();
    }

    fn confirm_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.rename_modal.as_ref() else { return };
        let raw = modal.input.read(cx).value().trim().to_string();
        let name = (!raw.is_empty()).then_some(raw);
        let (tab_id, color) = (modal.tab_id, modal.color);
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
            if let TabKind::Terminal { custom_name, custom_color, .. } = &mut tab.kind {
                *custom_name = name;
                *custom_color = color;
            }
        }
        self.persist(cx);
        self.close_rename(window, cx);
    }

    /// El teclado vuelve enseguida al chat, aunque el diálogo todavía vaya saliendo.
    fn close_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rename_modal.close() {
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    fn toggle_quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quick_open.take().is_some() {
            cx.notify();
            return;
        }
        let qo = cx.new(|cx| QuickOpen::new(self.root.clone(), window, cx));
        self._subs.push(cx.subscribe_in(&qo, window, |this, _, ev: &QuickOpenEvent, window, cx| {
            this.quick_open = None;
            if let QuickOpenEvent::Open(path) = ev {
                this.open_file(path.clone(), window, cx);
            }
            cx.notify();
        }));
        self.quick_open = Some(qo);
        cx.notify();
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Agents that are both installed (or configured with a custom path) and visible in settings.
    fn available_harnesses(&self, cx: &App) -> Vec<Harness> {
        let settings = &state::get(cx).settings;
        let mut out: Vec<Harness> = Harness::AGENTS
            .into_iter()
            .filter(|h| {
                if !settings.is_visible(h.key()) {
                    return false;
                }
                let custom = settings.agent(h.key()).binary_path;
                !custom.trim().is_empty() || self.installed.contains_key(h)
            })
            .collect();
        out.push(Harness::Shell);
        out
    }

    /// Agentes con los que puede seguir un chat (los visibles en Settings que hablan ACP).
    fn chat_targets(&self, cx: &App) -> Vec<crate::chat_view::ChatAgent> {
        let settings = &state::get(cx).settings;
        Harness::AGENTS
            .into_iter()
            .filter(|h| settings.is_visible(h.key()))
            .filter_map(|harness| {
                let (program, args) = self.chat_agents.get(&harness).cloned()?;
                Some(crate::chat_view::ChatAgent { harness, program, args })
            })
            .collect()
    }

    fn sync_chat_agents(&self, cx: &mut Context<Self>) {
        let agents = self.chat_targets(cx);
        for view in self.all_chats() {
            view.update(cx, |v, cx| {
                v.agents = agents.clone();
                v.renew_agent(false, cx);
                cx.notify();
            });
        }
    }

    /// El chat cambió de agente: pestaña, mapa y sesión guardada siguen al nuevo.
    fn on_agent_changed(&mut self, view: &Entity<ChatView>, window: &mut Window, cx: &mut Context<Self>) {
        let (uid, next, conversation) = {
            let v = view.read(cx);
            (v.uid.clone(), v.launch.harness, v.session.clone().or_else(|| v.launch.resume.clone()))
        };
        for tab in &mut self.tabs {
            if let TabKind::Chat { view: v, harness } = &mut tab.kind {
                if v == view {
                    *harness = next;
                }
            }
        }
        self.lines.set_agent(&uid, next.key(), &format!("{} · chat", next.label()), conversation);
        self.remember_section_agent(&uid, next);
        self.relay_agent_changed(&uid, next.label(), cx);
        view.update(cx, |v, cx| v.sync_placeholder(window, cx));
        self.persist(cx);
    }

    // ── agents and terminals ───────────────────────────────────────────

    fn detect_agents(&self, cx: &mut Context<Self>) {
        let settings = state::get(cx).settings.clone();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move {
                    let installed = Harness::AGENTS
                        .into_iter()
                        .filter_map(|h| {
                            let custom = settings.agent(h.key()).binary_path;
                            if !custom.trim().is_empty() {
                                return Some((h, PathBuf::from(custom.trim())));
                            }
                            Some((h, kuaky_git::find_agent(h.command()?)?))
                        })
                        .collect::<HashMap<_, _>>();
                    let chat = Harness::AGENTS
                        .into_iter()
                        .filter_map(|h| Some((h, h.chat_command()?)))
                        .collect::<HashMap<_, _>>();
                    (installed, chat)
                })
                .await;
            this.update(cx, |this, cx| {
                let (found, chat) = found;
                // Las capturas de desarrollo ponen agentes falsos antes de que termine la detección.
                #[cfg(feature = "screenshot")]
                let chat = {
                    let mut chat = chat;
                    chat.extend(this.chat_agents.iter().filter(|(_, c)| c.0 == Path::new("python3")).map(|(h, c)| (*h, c.clone())));
                    chat
                };
                this.chat_agents = chat;
                this.installed = found;
                this.sync_chat_agents(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Un paso de `KUAKY_DEMO_MOTION`: abre lo que esté cerrado, o al revés.
    #[cfg(feature = "screenshot")]
    pub fn demo_motion(&mut self, step: &str, window: &mut Window, cx: &mut Context<Self>) {
        match step {
            "bar" => self.toggle_sidebar(cx),
            "peek" => self.left_peek = !self.left_peek,
            "column" => self.toggle_right_column(cx),
            "fold" => self.demo_fold(window, cx),
            "doc" => self.open_file(self.root.join("README.md"), window, cx),
            "hide" => self.hide_doc(window, cx),
            "close" => self.close_tab(self.visible_doc().unwrap_or(usize::MAX), window, cx),
            "new" => self.new_session_menu = !self.new_session_menu,
            "filter" => self.session_filter_menu = !self.session_filter_menu,
            "undo" => match self.undo.take() {
                Some(_) => {}
                None => self.offer_undo("Settled “Refactor auth”".into(), Vec::new(), cx),
            },
            "docs" => self.docs_menu = !self.docs_menu,
            "row" if self.row_menu.is_some() => self.row_menu = None,
            "row" => self.row_menu = self.tabs.first().map(|t| (t.id, triage::RowMenu::Actions)),
            "terminals" if self.right_terminals.is_empty() => self.open_right_terminal(window, cx),
            "board" if self.board.is_some() => drop(self.board.close()),
            "board" => self.demo_map(true, window, cx),
            "compare" if self.compare_modal.is_some() => drop(self.compare_modal.close()),
            "compare" => self.open_compare_modal(window, cx),
            _ => {
                if let Some(p) = SidePanel::ALL.into_iter().find(|p| p.key() == step) {
                    let open = !self.is_section_open(p, cx);
                    self.demo_section(p, open, cx);
                }
            }
        }
        cx.notify();
    }

    /// Demo state for development screenshots.
    #[cfg(feature = "screenshot")]
    pub fn demo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Ok(scene) = std::env::var("KUAKY_DEMO_README") {
            self.showcase(scene, window, cx);
        }
        if let Ok(panel) = std::env::var("KUAKY_DEMO_PANEL") {
            // Varias separadas por coma; "none" pliega todas.
            state::update(cx, |s| s.right_open = Some(Vec::new()));
            for p in SidePanel::ALL.into_iter().filter(|p| panel.split(',').any(|k| k == p.key())) {
                self.show_section(p, cx);
            }
        }
        if std::env::var("KUAKY_DEMO_PRS").is_ok() {
            // Después del primer `gh`, que sin remoto falla y dejaría el error.
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(4)).await;
                this.update_in(cx, |this, window, cx| {
                    this.git.prs = Some(Ok(prs::demo_prs()));
                    if let Some(n) = std::env::var("KUAKY_DEMO_PR").ok().and_then(|n| n.parse().ok()) {
                        this.open_pr(n, window, cx);
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        // «x,y;x,y»: clics de verdad, uno por segundo.
        if let Ok(clicks) = std::env::var("KUAKY_DEMO_CLICK") {
            cx.spawn_in(window, async move |_, cx| {
                cx.background_executor().timer(Duration::from_millis(5500)).await;
                for (x, y) in clicks.split(';').filter_map(|c| c.split_once(',')).filter_map(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))) {
                    cx.update(|window, cx| crate::app::demo_click(point(px(x), px(y)), window, cx)).ok();
                    cx.background_executor().timer(Duration::from_millis(600)).await;
                }
            })
            .detach();
        }
        if std::env::var("KUAKY_DEMO_NEW_SESSION").is_ok() {
            self.new_session_menu = true;
        }
        if let Ok(mode) = std::env::var("KUAKY_DEMO_MAP") {
            self.demo_map(mode == "board", window, cx);
        }
        if std::env::var("KUAKY_DEMO_RIGHT_TERM").is_ok() {
            self.open_right_terminal(window, cx);
        }
        if std::env::var("KUAKY_DEMO_LIMITS").is_ok() {
            self.limits = crate::home::demo_limits();
            self.sync_usage(cx);
        }
        if std::env::var("KUAKY_DEMO_RENAME").is_ok() {
            if let Some(tab) = self.tabs.iter_mut().find(|t| matches!(t.kind, TabKind::Terminal { .. })) {
                let id = tab.id;
                if let TabKind::Terminal { custom_name, custom_color, .. } = &mut tab.kind {
                    *custom_name = Some("Refactor auth middleware".into());
                    *custom_color = Some(0xa78bfa);
                }
                self.open_rename_modal(id, window, cx);
            }
        }
        if std::env::var("KUAKY_DEMO_MERGE_MODAL").is_ok() {
            self.merge_modal.open(MergeModal {
                branch: "kuaky/claude-1124".into(),
                base: self.git.default_branch.clone().unwrap_or_else(|| "main".into()),
                worktree: None,
                preview: Some(Ok(MergePreview::Clean)),
                busy: false,
                error: None,
            });
        }
        if std::env::var("KUAKY_DEMO_CONFLICTS").is_ok() {
            if let Some(repo) = self.repo.clone() {
                let demo_path = std::env::temp_dir().join("kuaky-demo-conflict.rs");
                let sample = "fn greet(name: &str) -> String {\n<<<<<<< HEAD\n    format!(\"Hello, {name}!\")\n=======\n    format!(\"Welcome back, {name}!\")\n>>>>>>> feature/greeting\n}\n";
                let _ = std::fs::write(&demo_path, sample);
                let agents = vec![Harness::Claude, Harness::Antigravity];
                let view = cx.new(|cx| ConflictView::new(repo, vec![demo_path.to_string_lossy().into_owned()], agents, cx));
                self.push_tab(TabKind::Conflicts(view), window, cx);
            }
        }
        if let Ok(file) = std::env::var("KUAKY_DEMO_FILE") {
            self.open_file(self.root.join(file), window, cx);
            if let Ok(mode) = std::env::var("KUAKY_DEMO_LSP") {
                if let Some(TabKind::File(f)) = self.active.and_then(|i| self.tabs.get(i)).map(|t| &t.kind) {
                    f.update(cx, |f, cx| f.demo_lsp(mode, window, cx));
                }
            }
        }
        match std::env::var("KUAKY_DEMO_CHAT").as_deref() {
            Ok("mock") => {
                let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../kuaky-acp/tests/mock_agent.py");
                self.chat_agents.insert(Harness::Claude, (PathBuf::from("python3"), vec![script.to_string_lossy().into_owned()]));
                self.open_chat(Harness::Claude, window, cx);
            }
            Ok("switch") => {
                // Claude → Codex → Claude en el mismo chat, con un mensaje para cada uno.
                // `KUAKY_DEMO_STEPS=codex:hola,claude:sigue` cambia los pasos; `KUAKY_DEMO_UID` y
                // `KUAKY_DEMO_RESUME` abren un chat que ya existía.
                let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../kuaky-acp/tests/mock_agent.py");
                for h in [Harness::Claude, Harness::Codex] {
                    self.chat_agents.insert(h, (PathBuf::from("python3"), vec![script.to_string_lossy().into_owned(), h.key().into()]));
                }
                let opts = ChatOpts { uid: std::env::var("KUAKY_DEMO_UID").ok(), resume: std::env::var("KUAKY_DEMO_RESUME").ok(), ..Default::default() };
                self.open_chat_with(Harness::Claude, opts, window, cx);
                let steps = std::env::var("KUAKY_DEMO_STEPS").unwrap_or_else(|_| "claude:primero,codex:segundo,claude:tercero".into());
                if let Some(TabKind::Chat { view, .. }) = self.tabs.last().map(|t| &t.kind) {
                    let view = view.downgrade();
                    cx.spawn(async move |_, cx| {
                        for (agent, text) in steps.split(',').filter_map(|s| s.split_once(':')).filter_map(|(a, t)| Some((Harness::from_key(a)?, t))) {
                            let _ = view.update(cx, |v, cx| {
                                v.request_agent(agent, cx);
                                v.submit_text(text.into(), cx);
                            });
                            cx.background_executor().timer(Duration::from_secs(3)).await;
                        }
                    })
                    .detach();
                }
            }
            Ok("features") => {
                // Un chat con algo hecho y, encima, lo que pida `KUAKY_DEMO_DO`.
                let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../kuaky-acp/tests/mock_agent.py");
                for h in [Harness::Claude, Harness::Codex] {
                    self.chat_agents.insert(h, (PathBuf::from("python3"), vec![script.to_string_lossy().into_owned(), h.key().into()]));
                }
                let what = std::env::var("KUAKY_DEMO_DO").unwrap_or_default();
                let uid = std::env::var("KUAKY_DEMO_UID").ok();
                self.open_chat_with(Harness::Claude, ChatOpts { uid, ..Default::default() }, window, cx);
                let Some(TabKind::Chat { view, .. }) = self.tabs.last().map(|t| &t.kind) else { return };
                let view = view.clone();
                if what == "restored" {
                    return;
                }
                let first = std::env::var("KUAKY_DEMO_FIRST").unwrap_or_else(|_| "[quick] Queue edits offline and sync them on reconnect".into());
                // Vacío: el chat se queda sin estrenar.
                if !first.is_empty() {
                    view.update(cx, |v, cx| v.submit_text(first, cx));
                }
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(3)).await;
                    let _ = this.update_in(cx, |this, window, cx| match what.as_str() {
                        "find" => view.update(cx, |v, cx| v.demo_find("queue".into(), window, cx)),
                        "mention" | "mention-send" => {
                            let at = this.tabs.len();
                            this.open_chat_with(Harness::Codex, ChatOpts { background: true, title: Some("Fix login".into()), ..Default::default() }, window, cx);
                            if let Some(TabKind::Chat { view, .. }) = this.tabs.get(at).map(|t| &t.kind) {
                                view.update(cx, |v, cx| v.submit_text("[quick] Fix the login".into(), cx));
                            }
                        }
                        "select" | "select-quote" | "keys" => {}
                        "quote" => view.update(cx, |v, cx| v.demo_quote(cx)),
                        // Llega otra versión del agente (KUAKY_DEMO_NEW_AGENT) con el chat abierto.
                        "renew" => {
                            let program = PathBuf::from(std::env::var("KUAKY_DEMO_NEW_AGENT").unwrap_or_default());
                            if let Some((old, _)) = this.chat_agents.get_mut(&Harness::Claude) {
                                *old = program;
                            }
                            this.sync_chat_agents(cx);
                        }
                        "side" => this.open_side_chat(&view, "The queue drains oldest first.", window, cx),
                        "queue" | "steer" => view.update(cx, |v, cx| {
                            v.submit_text("[slow] Now add tests for the reconnect path".into(), cx);
                            for t in ["Use the fake clock instead of sleeping", "Update the README when you finish", "Open a pull request"] {
                                v.submit_text(t.into(), cx);
                            }
                        }),
                        "compare" => this.demo_compare(false, window, cx),
                        "compare-start" => this.demo_compare(true, window, cx),
                        // Objetivos con subramas, para ver el árbol de sesiones.
                        "tree" | "organizer" | "tidy" | "undo" => this.demo_tree(&view, window, cx),
                        "sections" | "section-edit" => {
                            this.demo_tree(&view, window, cx);
                            this.demo_sections(what == "section-edit", window, cx);
                        }
                        "report" => {
                            let uid = view.read(cx).uid.clone();
                            let args = serde_json::json!({ "agent": "codex", "title": "Write the tests", "task": "[quick] Write the reconnect tests" });
                            if let Err(err) = this.tool_open_session(&uid, &args, window, cx) {
                                eprintln!("open_session: {err}");
                            }
                        }
                        _ => {}
                    });
                    cx.background_executor().timer(Duration::from_secs(2)).await;
                    if matches!(what.as_str(), "organizer" | "tidy" | "undo") {
                        let _ = this.update_in(cx, |this, window, cx| {
                            let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../kuaky-mcp/tests/mock_delegator.py");
                            this.chat_agents.insert(Harness::Claude, (PathBuf::from("python3"), vec![script.to_string_lossy().into_owned()]));
                            this.open_organizer(window, cx);
                            if let Some(v) = this.organizer.view.clone().filter(|_| what != "organizer") {
                                v.update(cx, |v, cx| v.submit_text("tidy".into(), cx));
                            }
                        });
                        if what == "undo" {
                            cx.background_executor().timer(Duration::from_secs(5)).await;
                            let _ = this.update_in(cx, |this, window, cx| this.run_undo(window, cx));
                        }
                    }
                    if what == "organizer-back" {
                        let _ = this.update_in(cx, |this, window, cx| this.open_organizer(window, cx));
                    }
                    if let Some(send) = what.strip_prefix("mention") {
                        // La lista de menciones se refresca cada 3 s.
                        cx.background_executor().timer(Duration::from_secs(3)).await;
                        let _ = view.update_in(cx, |v, window, cx| match send {
                            "" => v.demo_type("Continue the work of @", window, cx),
                            _ => v.submit_text("[quick] Continue the work of @chat:fix-login".into(), cx),
                        });
                    }
                    if what.starts_with("select") || what == "keys" {
                        // Eventos de verdad: arrastrar con el mouse sobre la respuesta, y ⌘F.
                        let mut events = Vec::new();
                        let (from, to) = (point(px(292.), px(225.)), point(px(600.), px(225.)));
                        if what.starts_with("select") {
                            events.push(PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: from, click_count: 1, ..Default::default() }));
                            for x in [350., 450., 600.] {
                                events.push(PlatformInput::MouseMove(MouseMoveEvent {
                                    position: point(px(x), px(225.)),
                                    pressed_button: Some(MouseButton::Left),
                                    ..Default::default()
                                }));
                            }
                            events.push(PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: to, click_count: 1, ..Default::default() }));
                            if what == "select-quote" {
                                let on = point(px(515.), px(255.));
                                events.push(PlatformInput::MouseMove(MouseMoveEvent { position: on, ..Default::default() }));
                                events.push(PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: on, click_count: 1, ..Default::default() }));
                                events.push(PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: on, click_count: 1, ..Default::default() }));
                            }
                        }
                        for ev in events {
                            let _ = this.update_in(cx, |_, window, cx| window.defer(cx, |window, cx| {
                                // La ventana de las capturas está fuera de la pantalla y no se pinta sola.
                                window.draw(cx).clear(cx);
                                let _ = window.dispatch_event(ev, cx);
                                window.draw(cx).clear(cx);
                            }));
                            cx.background_executor().timer(Duration::from_millis(120)).await;
                        }
                        if what == "keys" {
                            for key in ["cmd-f", "q", "u", "e", "u", "e", "enter"] {
                                let key = Keystroke::parse(key).unwrap();
                                let _ = this.update_in(cx, |_, window, cx| window.defer(cx, move |window, cx| {
                                    let _ = window.dispatch_keystroke(key, cx);
                                }));
                                cx.background_executor().timer(Duration::from_millis(120)).await;
                            }
                        }
                    }
                    if what == "steer" {
                        let _ = view.update(cx, |v, cx| v.demo_steer(cx));
                    }
                })
                .detach();
            }
            Ok("triage") => {
                // Una sesión en cada sección de la barra.
                let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../kuaky-acp/tests/mock_agent.py");
                for h in [Harness::Claude, Harness::Codex] {
                    self.chat_agents.insert(h, (PathBuf::from("python3"), vec![script.to_string_lossy().into_owned(), h.key().into()]));
                }
                let demo = [
                    (Harness::Codex, "Rate limit the search API", "[ask] limit it"),
                    (Harness::Claude, "Fix flaky checkout test", "[slow] fix the flaky test"),
                    (Harness::Codex, "Rewrite the quickstart guide", "[quick] rewrite it"),
                    (Harness::Claude, "Upgrade to Node 24", "[quick] upgrade"),
                    (Harness::Claude, "Cache search results", "[quick] cache"),
                    (Harness::Claude, "Sync offline edits on reconnect", "[quick] Notes typed offline are lost on reload. Queue edits locally and sync them when we reconnect."),
                ];
                let mut uids = Vec::new();
                for (k, (h, title, prompt)) in demo.into_iter().enumerate() {
                    let uid = format!("demo{k}");
                    let opts = ChatOpts { uid: Some(uid.clone()), title: Some(title.into()), background: k + 1 < 6, ..Default::default() };
                    self.open_chat_with(h, opts, window, cx);
                    if let Some(TabKind::Chat { view, .. }) = self.tabs.last().map(|t| &t.kind) {
                        view.update(cx, |v, cx| v.submit_text(prompt.into(), cx));
                    }
                    uids.push(uid);
                }
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(4)).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.settle(&uids[3], cx);
                        this.snooze(&uids[4], jiff::Timestamp::now().as_second() + 7200, cx);
                        if std::env::var("KUAKY_DEMO_ROW_MENU").is_ok() {
                            let id = this.tabs[2].id;
                            this.open_row_menu(id, triage::RowMenu::Actions, window, cx);
                        }
                    });
                })
                .detach();
            }
            Ok("delegate") => {
                // Claude abre una sesión de Antigravity con las herramientas de kuaky.
                let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../kuaky-mcp/tests/mock_delegator.py");
                for h in [Harness::Claude, Harness::Antigravity] {
                    self.chat_agents.insert(h, (PathBuf::from("python3"), vec![script.to_string_lossy().into_owned()]));
                }
                self.open_chat(Harness::Claude, window, cx);
                if let Some(TabKind::Chat { view, .. }) = self.tabs.last().map(|t| &t.kind) {
                    view.update(cx, |v, cx| v.submit_text("delegate".into(), cx));
                }
            }
            Ok(_) => self.open_chat(Harness::Claude, window, cx),
            Err(_) => {}
        }
        if std::env::var("KUAKY_DEMO_QUICKOPEN").is_ok() {
            self.toggle_quick_open(window, cx);
        }
        if std::env::var("KUAKY_DEMO_DIFF").is_ok() {
            if let Some(repo) = self.repo.clone() {
                self.open_diff("Local changes".into(), "uncommitted".into(), move || repo.diff_worktree(), window, cx);
            }
        }
    }

    pub fn set_usage(&mut self, events: &[UsageEvent], cx: &mut Context<Self>) {
        self.activity = activity_for(&self.root, events);
        self.today_by_agent = today_usage_by_agent(events);
        self.sync_usage(cx);
        cx.notify();
    }

    /// Lo que enseña "Usage" debajo de la caja de cada chat.
    fn plan_usage(&self) -> Arc<PlanUsage> {
        let mut today: Vec<(Agent, u64, u64)> = self.today_by_agent.iter().map(|(a, (turns, tokens))| (*a, *turns, *tokens)).collect();
        today.retain(|(_, turns, tokens)| *turns > 0 || *tokens > 0);
        today.sort_by_key(|(_, _, tokens)| std::cmp::Reverse(*tokens));
        let recent = self.activity.iter().take(5).map(|a| (a.agent, style::model_name(&a.model), format!("{} · {}", human(a.tokens), ago(a.last)))).collect();
        Arc::new(PlanUsage { limits: self.limits.clone(), today, recent })
    }

    fn sync_usage(&self, cx: &mut Context<Self>) {
        let usage = self.plan_usage();
        for view in self.all_chats() {
            view.update(cx, |v, cx| {
                v.plan_usage = usage.clone();
                cx.notify();
            });
        }
    }

    pub fn open_terminal(&mut self, harness: Harness, window: &mut Window, cx: &mut Context<Self>) {
        self.new_session_menu = false;
        let settings = state::get(cx).settings.clone();
        let custom_path = settings.agent(harness.key()).binary_path;
        if harness != Harness::Shell && !self.installed.contains_key(&harness) {
            if !custom_path.trim().is_empty() {
                self.installed.insert(harness, PathBuf::from(custom_path.trim()));
            } else if let Some(path) = harness.command().and_then(kuaky_git::find_agent) {
                self.installed.insert(harness, path);
            }
        }
        let installed = harness == Harness::Shell || self.installed.contains_key(&harness);
        if !installed {
            return;
        }
        let (cwd, worktree) = match self.new_worktree(harness, cx) {
            Some((path, branch)) => (path, Some(branch)),
            None => (self.root.clone(), None),
        };
        self.spawn_terminal(harness, cwd, worktree, SpawnOpts::default(), window, cx);
    }

    /// Carpeta aparte (worktree + rama `kuaky/…`) si Settings lo pide para este agente.
    fn new_worktree(&self, harness: Harness, cx: &App) -> Option<(PathBuf, String)> {
        let settings = &state::get(cx).settings;
        if harness == Harness::Shell || !settings.agent(harness.key()).in_worktree() {
            return None;
        }
        self.create_worktree_for(harness, cx)
    }

    /// Worktree nuevo (rama `kuaky/<agente>-<fecha>`) para un agente.
    fn create_worktree_for(&self, harness: Harness, cx: &App) -> Option<(PathBuf, String)> {
        let settings = &state::get(cx).settings;
        let repo = self.repo.as_ref()?;
        let name = format!("{}-{}", harness.command().unwrap_or("agent"), jiff::Zoned::now().strftime("%m%d-%H%M%S"));
        let created = match settings.resolved_worktrees_dir() {
            Some(dir) => repo.create_worktree_in(&dir, &name),
            None => repo.create_worktree(&name),
        };
        match created {
            Ok(path) => Some((path, format!("kuaky/{name}"))),
            Err(err) => {
                tracing::warn!(%err, "failed to create worktree");
                None
            }
        }
    }

    /// "New session" abre este agente como chat (Settings → Agents; por defecto sí), si tiene chat.
    pub(crate) fn opens_as_chat(&self, harness: Harness, cx: &App) -> bool {
        harness != Harness::Shell
            && state::get(cx).settings.agent(harness.key()).as_chat()
            && (self.chat_agents.contains_key(&harness) || harness.chat_command().is_some())
    }

    /// Sesión nueva desde el menú: chat o terminal y carpeta según Settings → Agents.
    pub fn launch(&mut self, harness: Harness, window: &mut Window, cx: &mut Context<Self>) {
        self.new_session_menu = false;
        self.new_session_line = None;
        self.left_peek = false;
        if self.opens_as_chat(harness, cx) {
            let cwd = self.new_worktree(harness, cx).map(|(path, _)| path);
            self.open_chat_with(harness, ChatOpts { cwd, ..Default::default() }, window, cx);
        } else {
            self.open_terminal(harness, window, cx);
        }
    }

    /// La primera sesión, desde la bienvenida: abre el agente y le manda `message`. Si su chat
    /// todavía no se puede abrir, en una terminal.
    pub fn start_with(&mut self, harness: Harness, message: String, window: &mut Window, cx: &mut Context<Self>) {
        let message = message.trim().to_string();
        if self.opens_as_chat(harness, cx) || message.is_empty() {
            self.launch(harness, window, cx);
            let chat = self.active.and_then(|i| self.tabs.get(i)).and_then(|tab| match &tab.kind {
                TabKind::Chat { view, .. } => Some(view.clone()),
                _ => None,
            });
            if let Some(chat) = chat.filter(|_| !message.is_empty()) {
                chat.update(cx, |v, cx| v.submit_text(message, cx));
            }
            return;
        }
        // Claude y Codex reciben el primer mensaje como argumento; a los demás se les deja escrito.
        let as_arg = matches!(harness, Harness::Claude | Harness::Codex) && !message.starts_with('-');
        let opts = match as_arg {
            true => SpawnOpts { extra_args: Some(kuaky_git::shell_quote(&message)), ..Default::default() },
            false => SpawnOpts { paste: Some(message), ..Default::default() },
        };
        self.spawn_terminal(harness, self.root.clone(), None, opts, window, cx);
    }

    /// Lista de agentes para empezar una sesión (como el + de Zed). Con `line`,
    /// la sesión se suma a esa línea, en su carpeta.
    pub(crate) fn agent_menu(&self, line: Option<String>, cx: &mut Context<Self>) -> AnyElement {
        self.agent_menu_for(line.map(AgentMenuTarget::Line).unwrap_or(AgentMenuTarget::NewSession), cx)
    }

    /// Mismo menú de agentes reutilizado para iniciar una sesión con el contexto de un PR.
    pub(super) fn agent_menu_for_pr(&self, number: u64, cx: &mut Context<Self>) -> AnyElement {
        self.agent_menu_for(AgentMenuTarget::Pr(number), cx)
    }

    fn agent_menu_for(&self, target: AgentMenuTarget, cx: &mut Context<Self>) -> AnyElement {
        let harnesses = self.available_harnesses(cx);
        let is_line = matches!(target, AgentMenuTarget::Line(_));
        let is_pr = matches!(target, AgentMenuTarget::Pr(_));
        let target_tag = match &target {
            AgentMenuTarget::NewSession => String::new(),
            AgentMenuTarget::Line(id) => id.clone(),
            AgentMenuTarget::Pr(n) => format!("pr-{n}"),
        };
        let item = |h: Harness, this: &Self, cx: &mut Context<Self>| {
            let hint = (h != Harness::Shell && !this.opens_as_chat(h, cx) && !is_pr).then_some("terminal");
            let target = target.clone();
            h_flex()
                .id(SharedString::from(format!("launch-{}-{target_tag}", h.label())))
                .gap_2()
                .px_2()
                .py_1()
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .hover(|d| d.bg(style::panel_hover()))
                .child(harness_badge(h))
                .child(div().flex_1().min_w_0().truncate().child(h.label()))
                .when_some(hint, |d, t| d.child(div().text_xs().text_color(style::faint()).child(t)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    match target.clone() {
                        AgentMenuTarget::Line(line) if this.new_session_branch => this.branch_off_line(line, h, window, cx),
                        AgentMenuTarget::Line(line) => this.new_session_on_line(line, h, window, cx),
                        AgentMenuTarget::NewSession => this.launch(h, window, cx),
                        AgentMenuTarget::Pr(n) => {
                            this.pr_session_menu = None;
                            this.start_pr_session(n, h, None, window, cx);
                        }
                    }
                }))
                .into_any_element()
        };
        let agents: Vec<AnyElement> = harnesses.iter().filter(|h| **h != Harness::Shell).map(|h| item(*h, self, cx)).collect();
        let shell = (!is_pr).then(|| item(Harness::Shell, self, cx));
        let sep = || div().my_1().h(px(1.)).bg(style::border());
        v_flex()
            .id(SharedString::from(format!("agent-menu-{target_tag}")))
            .occlude()
            .w(px(220.))
            .p_1()
            .rounded_lg()
            .border_1()
            .border_color(style::border())
            .bg(style::panel())
            .shadow_lg()
            .text_color(style::text())
            // En una línea: seguir en ella o bifurcar una sub-línea (trabajo aparte del mismo tema).
            .when(is_line, |d| {
                let branch = self.new_session_branch;
                let chip = |id: &'static str, label: &'static str, on: bool, tip: &'static str| {
                    div()
                        .id(id)
                        .flex_1()
                        .px_2()
                        .py_0p5()
                        .rounded_md()
                        .text_xs()
                        .text_center()
                        .cursor_pointer()
                        .when(on, |d| d.bg(style::panel_hover()).text_color(style::text()))
                        .when(!on, |d| d.text_color(style::muted()))
                        .hover(|d| d.bg(style::panel_hover()))
                        .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                        .child(label)
                };
                d.child(
                    h_flex()
                        .gap_1()
                        .p_0p5()
                        .child(chip("menu-this-line", "This line", !branch, "Another session on the same line").on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.new_session_branch = false;
                            cx.notify();
                        })))
                        .child(chip("menu-sub-line", "Branch off", branch, "A sub-line under this one: separate work on the same topic").on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.new_session_branch = true;
                            cx.notify();
                        }))),
                )
                .child(div().my_1().h(px(1.)).bg(style::border()))
            })
            .when(agents.is_empty(), |d| d.child(div().px_2().py_1().text_xs().text_color(style::faint()).child("No agents found")))
            .children(agents)
            .when_some(shell, |d, shell| d.child(sep()).child(shell))
            .child(sep())
            .child(
                h_flex()
                    .id(SharedString::from(format!("agent-menu-settings-{target_tag}")))
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .text_xs()
                    .text_color(style::muted())
                    .cursor_pointer()
                    .hover(|d| d.bg(style::panel_hover()).text_color(style::text()))
                    .child(icons::ui("settings", px(13.), style::muted()))
                    .child("Configure agents…")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.new_session_menu = false;
                        this.new_session_line = None;
                        this.pr_session_menu = None;
                        window.dispatch_action(Box::new(crate::app::OpenSettings), cx);
                        cx.notify();
                    })),
            )
            .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                if is_pr {
                    if this.pr_session_menu.is_some() {
                        this.pr_session_menu = None;
                        this.pr_session_closed = Some(Instant::now());
                        cx.notify();
                    }
                } else if this.new_session_menu || this.new_session_line.is_some() {
                    this.new_session_menu = false;
                    this.new_session_line = None;
                    this.new_session_closed = Some(Instant::now());
                    this.left_peek = false;
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    /// ¿Se acaba de cerrar el menú al pulsar fuera? (el clic en su botón no lo reabre)
    pub(crate) fn menu_just_closed(&self) -> bool {
        self.new_session_closed.is_some_and(|t| t.elapsed() < Duration::from_millis(300))
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_terminal(
        &mut self,
        harness: Harness,
        cwd: PathBuf,
        worktree: Option<String>,
        opts: SpawnOpts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let SpawnOpts { resume, custom_name, custom_color, uid, line, paste, role, extra_args } = opts;
        let cfg = state::get(cx).settings.agent(harness.key());
        if harness != Harness::Shell && !self.installed.contains_key(&harness) {
            if !cfg.binary_path.trim().is_empty() {
                self.installed.insert(harness, PathBuf::from(cfg.binary_path.trim()));
            } else if let Some(path) = harness.command().and_then(kuaky_git::find_agent) {
                self.installed.insert(harness, path);
            }
        }
        let command = harness.command().map(|name| {
            let base = if !cfg.binary_path.trim().is_empty() {
                kuaky_git::shell_command(Path::new(cfg.binary_path.trim()))
            } else {
                match self.installed.get(&harness) {
                    Some(path) if kuaky_git::find_program(name).is_none() => kuaky_git::shell_command(path),
                    _ => name.to_string(),
                }
            };
            let mut full = match &resume {
                Some(id) => format!("{base}{}", harness.resume_args(Some(id.as_str()).filter(|s| !s.is_empty()))),
                None => base,
            };
            if !cfg.extra_args.trim().is_empty() {
                full.push(' ');
                full.push_str(cfg.extra_args.trim());
            }
            if let Some(extra) = extra_args.as_deref().filter(|e| !e.trim().is_empty()) {
                full.push(' ');
                full.push_str(extra.trim());
            }
            full
        });
        let mut env = Vec::new();
        let mut status_file = None;
        let mut command = command;
        if harness == Harness::Claude && cfg!(unix) {
            if let (Some(settings), Some(file)) = (crate::agent_status::claude_settings(), crate::agent_status::new_status_file()) {
                command = command.map(|c| format!("{c} --settings {}", kuaky_git::shell_command(settings)));
                env.push(("KUAKY_STATUS_FILE".to_string(), file.to_string_lossy().into_owned()));
                status_file = Some(file);
            }
        }
        let launch = Launch { cwd: cwd.clone(), command, prefill: None, env };
        let branch = worktree.clone();
        self.add_terminal(harness, launch, worktree, status_file, custom_name, custom_color, window, cx);
        let Some(Tab { kind: TabKind::Terminal { view, .. }, .. }) = self.tabs.last() else { return };
        let view = view.clone();
        let conversation = resume.filter(|id| crate::agent_history::valid_id(id));
        view.update(cx, |v, cx| {
            if let Some(uid) = uid {
                v.uid = uid;
            }
            if let Some(id) = &conversation {
                v.agent_session = Some(id.clone());
            }
            if let Some(text) = paste {
                v.paste_when_ready(text, cx);
            }
        });
        if harness != Harness::Shell {
            let uid = view.read(cx).uid.clone();
            let line_id = line
                .filter(|l| self.lines.get(l).is_some())
                .or_else(|| self.lines.line_of(&uid).map(|l| l.id.clone()))
                .unwrap_or_else(|| self.lines.create(&format!("New {} session", harness.label()), LineKind::Task, None, false));
            self.lines.attach(
                &line_id,
                LineSession {
                    uid: uid.clone(),
                    harness: harness.key().to_string(),
                    conversation: conversation.clone(),
                    cwd: cwd.to_string_lossy().into_owned(),
                    label: harness.label().to_string(),
                    last_active: jiff::Timestamp::now(),
                    role,
                    chat: false,
                    opened_by: None,
                },
            );
            if branch.is_some() {
                self.lines.set_branch(&line_id, branch);
            }
            if harness == Harness::Claude {
                if let Some(id) = &conversation {
                    self.task_watchers.insert(uid, TaskWatcher::for_claude_session(id));
                }
            }
        }
        self.persist(cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn add_terminal(
        &mut self,
        harness: Harness,
        launch: Launch,
        worktree: Option<String>,
        status_file: Option<PathBuf>,
        custom_name: Option<String>,
        custom_color: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cwd = launch.cwd.clone();
        let view = cx.new(|cx| TerminalView::new(harness.label(), launch, status_file, window, cx));
        let sub = cx.subscribe_in(&view, window, move |this, view, ev: &TerminalViewEvent, window, cx| {
            match ev {
                // While kuaky quits, terminals end too: don't save them as gone.
                TerminalViewEvent::Exited if !crate::app::quitting() => this.persist(cx),
                TerminalViewEvent::Exited => {}
                TerminalViewEvent::AgentState => {
                    this.on_agent_state(view, harness, window, cx);
                    let v = view.read(cx);
                    match v.agent_state {
                        Some(AgentState::Done) => {
                            let uid = v.uid.clone();
                            if !this.is_session_shown(&uid, cx) {
                                this.unseen_done.insert(uid.clone());
                            }
                            this.unshelve(&uid, cx);
                            this.lines.on_turn_done(&uid);
                        }
                        Some(AgentState::Working) => {
                            let uid = v.uid.clone();
                            this.unseen_done.remove(&uid);
                        }
                        _ => {}
                    }
                    this.persist(cx);
                }
                TerminalViewEvent::TitleChanged => {
                    this.on_session_title(view, harness, cx);
                    this.persist(cx);
                }
                TerminalViewEvent::Prompt(text) => {
                    let uid = view.read(cx).uid.clone();
                    this.unshelve(&uid, cx);
                    this.unseen_done.remove(&uid);
                    this.lines.on_prompt(&uid, text);
                }
            }
            cx.notify();
        });
        let obs = cx.observe(&view, |_, _, cx| cx.notify());
        self._subs.extend([sub, obs]);
        self.push_tab(TabKind::Terminal { view, harness, worktree, cwd, custom_name, custom_color }, window, cx);
    }

    fn open_right_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let launch = Launch { cwd: self.root.clone(), command: None, prefill: None, env: Vec::new() };
        let id = self.next_id;
        self.next_id += 1;
        let label = format!("Terminal {}", self.right_terminals.len() + 1);
        let view = cx.new(|cx| TerminalView::new(label, launch, None, window, cx));
        let obs = cx.observe(&view, |_, _, cx| cx.notify());
        self._subs.push(obs);
        self.right_terminals.push(RightTerminal { id, view });
        self.active_right_terminal = Some(self.right_terminals.len() - 1);
        self.show_section(SidePanel::Terminals, cx);
    }

    fn close_right_terminal(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.right_terminals.len() {
            return;
        }
        self.right_terminals.remove(index);
        if self.right_terminals.is_empty() {
            self.active_right_terminal = None;
        } else {
            self.active_right_terminal = Some(index.min(self.right_terminals.len() - 1));
        }
        cx.notify();
    }

    fn on_agent_state(&mut self, view: &Entity<TerminalView>, harness: Harness, window: &mut Window, cx: &mut Context<Self>) {
        let t = view.read(cx);
        let Some(state) = t.agent_state.clone() else { return };
        let was_working = t.previous_state == Some(AgentState::Working);
        if matches!(state, AgentState::Done) && was_working {
            let uid = t.uid.clone();
            self.finish_pending_merge(&uid, window, cx);
        }
        if matches!(state, AgentState::Done) && self.conflict_agent_view.as_ref() == Some(view) {
            self.conflict_agent_view = None;
            self.merge_approval_ready = true;
            if let Some(repo) = self.repo.clone() {
                self.open_diff(
                    "Conflict resolution diff".into(),
                    "review changes before completing merge".into(),
                    move || repo.diff_worktree(),
                    window,
                    cx,
                );
            }
            self.notify(
                format!("{} resolved conflicts", harness.label()),
                "Review the diff and click Complete merge.".into(),
                false,
                window,
                cx,
            );
            cx.notify();
            return;
        }
        let (title, message) = match &state {
            AgentState::NeedsYou(msg) => (format!("{} needs your permission", harness.label()), msg.clone()),
            AgentState::Done if was_working => (format!("{} finished", harness.label()), "Your turn.".to_string()),
            _ => return,
        };
        let is_active_tab = self
            .active
            .and_then(|i| self.tabs.get(i))
            .is_some_and(|tab| matches!(&tab.kind, TabKind::Terminal { view: v, .. } if v == view));
        self.notify(title, message, is_active_tab, window, cx);
    }

    fn notify(&mut self, title: String, message: String, is_active_tab: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Una captura corre fuera de la pantalla: sus avisos le llegarían a quien usa la Mac.
        if std::env::var_os("KUAKY_SCREENSHOT").is_some() {
            return;
        }
        let project = self.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let window_active = window.is_window_active();
        if !is_active_tab || !self.visible || !window_active {
            use gpui_kit::component::WindowExt as _;
            window.push_notification(
                gpui_kit::component::notification::Notification::new()
                    .title(format!("{title} · {project}"))
                    .message(message.clone()),
                cx,
            );
        }
        if !window_active {
            system_notification(&format!("{title} · {project}"), &message);
        }
    }

    /// Opens a shell with `text` prefilled (not executed until user presses Enter).
    fn prefilled_shell(&mut self, cwd: PathBuf, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let launch = Launch { cwd, command: None, prefill: Some(text), env: Vec::new() };
        self.add_terminal(Harness::Shell, launch, None, None, None, None, window, cx);
    }

    fn worktree_section(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let base = self.git.default_branch.clone().unwrap_or_else(|| "main".into());
        let worktrees: Vec<Worktree> = self.git.worktrees.iter().filter(|w| !w.main).cloned().collect();
        if worktrees.is_empty() {
            return None;
        }
        let action = |id: (&'static str, usize), label: &'static str| {
            div()
                .id(id)
                .px_1p5()
                .py_0p5()
                .rounded_sm()
                .text_xs()
                .cursor_pointer()
                .text_color(style::muted())
                .hover(|d| d.bg(style::bg()).text_color(style::text()))
                .child(label)
        };
        Some(
            v_flex()
                .gap_1()
                .pb_2()
                .mb_1()
                .border_b_1()
                .border_color(style::border())
                .child(div().px_2().text_xs().text_color(style::faint()).child(format!("WORKTREES · base {base}")))
                .child(
                    div()
                        .px_2()
                        .text_xs()
                        .text_color(style::faint())
                        .whitespace_normal()
                        .child("Separate folders where an agent works on its own branch without touching your files."),
                )
                .children(worktrees.into_iter().enumerate().map(|(i, wt)| {
                    let branch = wt.branch.clone().unwrap_or_else(|| "(detached)".into());
                    let name = wt.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let (wt1, wt2, wt3) = (wt.clone(), wt.clone(), wt.clone());
                    let (b1, b2, b3) = (base.clone(), branch.clone(), branch.clone());
                    v_flex()
                        .px_2()
                        .py_1()
                        .gap_0p5()
                        .rounded_md()
                        .hover(|d| d.bg(style::panel_hover()))
                        .child(
                            h_flex()
                                .gap_1p5()
                                .text_sm()
                                .child(icons::ui("git-branch", px(13.), style::text()))
                                .child(div().truncate().child(name)),
                        )
                        .child(div().text_xs().truncate().text_color(style::faint()).child(branch.clone()))
                        .child(
                            h_flex()
                                .gap_1()
                                .flex_wrap()
                                .child(action(("wt-diff", i), "changes").on_click(cx.listener(move |this, _, window, cx| {
                                    let Some(repo) = this.repo.clone() else { return };
                                    let (base, wt) = (b1.clone(), wt1.clone());
                                    let title = format!("Worktree {}", wt.branch.clone().unwrap_or_default());
                                    this.open_diff(
                                        title,
                                        format!("worktree changes against {base}"),
                                        move || repo.diff_worktree_branch(&base, &wt),
                                        window,
                                        cx,
                                    );
                                })))
                                .child(action(("wt-term", i), "terminal").on_click(cx.listener(move |this, _, window, cx| {
                                    this.add_terminal(
                                        Harness::Shell,
                                        Launch { cwd: wt2.path.clone(), command: None, prefill: None, env: Vec::new() },
                                        wt2.branch.clone(),
                                        None,
                                        None,
                                        None,
                                        window,
                                        cx,
                                    );
                                })))
                                .child(action(("wt-pr", i), "create PR").on_click(cx.listener(move |this, _, window, cx| {
                                    let text = format!("git push -u origin {b2} && gh pr create --fill --head {b2}");
                                    this.prefilled_shell(wt3.path.clone(), text, window, cx);
                                })))
                                .child(action(("wt-merge", i), "merge / discard").on_click(cx.listener({
                                    let wt_path = wt.path.clone();
                                    move |this, _, _, cx| {
                                        this.open_merge_modal(b3.clone(), Some(wt_path.clone()), cx);
                                    }
                                }))),
                        )
                }))
                .into_any_element(),
        )
    }

    #[allow(dead_code)]
    pub fn open_chat(&mut self, harness: Harness, window: &mut Window, cx: &mut Context<Self>) {
        self.open_chat_with(harness, ChatOpts::default(), window, cx);
    }

    /// Un chat con un agente, sin pestaña ni línea. `None`: ese agente no se puede abrir como chat.
    fn new_chat_view(&self, harness: Harness, opts: &ChatOpts, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<ChatView>> {
        let Some((program, args)) = self.chat_agents.get(&harness).cloned().or_else(|| harness.chat_command()) else {
            return None;
        };
        let cwd = opts.cwd.clone().filter(|c| c.is_dir()).unwrap_or_else(|| self.root.clone());
        // El uid va en las herramientas de kuaky (así sabe qué sesión las llama).
        let uid = opts.uid.clone().unwrap_or_else(crate::terminal_view::new_uid);
        let launch = ChatLaunch {
            harness,
            uid: uid.clone(),
            label: harness.label(),
            program,
            args,
            cwd: cwd.clone(),
            resume: opts.resume.clone(),
            draft: opts.draft.clone(),
            tools: delegate::mcp_server(&uid).into_iter().collect(),
            background: opts.background,
            lazy: opts.lazy,
            model: opts.model.clone(),
            organizer: uid.starts_with(kuaky_mcp::ORGANIZER_PREFIX),
        };
        let view = cx.new(|cx| ChatView::new(launch, window, cx));
        let (usage, root) = (self.plan_usage(), self.root.clone());
        let agents = self.chat_targets(cx);
        view.update(cx, |v, _| {
            v.agents = agents;
            v.plan_usage = usage;
            v.project = root;
            if let Some(title) = opts.title.clone().filter(|t| !t.is_empty()) {
                v.title = Some(title);
            }
            if let Some(path) = opts.works_in.clone() {
                v.workdir = path.clone();
                v.seed_place(path);
            }
        });
        Some(view)
    }

    /// Opens kuaky's own chat (ACP) with an agent, attached to a metro line.
    fn open_chat_with(&mut self, harness: Harness, opts: ChatOpts, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.new_session_menu = false;
        let Some(view) = self.new_chat_view(harness, &opts, window, cx) else { return false };
        let (uid, cwd) = {
            let v = view.read(cx);
            (v.uid.clone(), v.launch.cwd.clone())
        };
        let line_id = opts
            .line
            .filter(|l| self.lines.get(l).is_some())
            .or_else(|| self.lines.line_of(&uid).map(|l| l.id.clone()))
            .unwrap_or_else(|| self.lines.create(&format!("New {} chat", harness.label()), LineKind::Task, None, false));
        self.lines.attach(
            &line_id,
            LineSession {
                uid: uid.clone(),
                harness: harness.key().to_string(),
                conversation: opts.resume.clone(),
                cwd: cwd.to_string_lossy().into_owned(),
                label: format!("{} · chat", harness.label()),
                // Volver a abrir kuaky no cuenta como actividad.
                last_active: self.lines.session(&uid).filter(|_| opts.lazy).map(|s| s.last_active).unwrap_or_else(jiff::Timestamp::now),
                role: opts.role.clone(),
                chat: true,
                opened_by: opts.opened_by.clone(),
            },
        );
        let sub = cx.subscribe_in(&view, window, move |this, view, ev: &ChatEvent, window, cx| {
            let is_active_tab = this
                .active
                .and_then(|i| this.tabs.get(i))
                .is_some_and(|tab| matches!(&tab.kind, TabKind::Chat { view: v, .. } if v == view));
            let harness = view.read(cx).launch.harness;
            match ev {
                ChatEvent::AgentChanged => this.on_agent_changed(view, window, cx),
                ChatEvent::OpenDiff { title, patch } => {
                    let patch = patch.clone();
                    this.open_diff(title.clone(), "proposed agent change".into(), move || Ok(patch), window, cx);
                }
                ChatEvent::OpenReview { title, files } => this.open_review(view.clone(), title.clone(), files.clone(), window, cx),
                ChatEvent::NeedsYou(msg) => {
                    this.notify(format!("{} needs your permission", harness.label()), msg.clone(), is_active_tab, window, cx)
                }
                ChatEvent::TurnDone => {
                    let uid = view.read(cx).uid.clone();
                    if !this.is_session_shown(&uid, cx) {
                        this.unseen_done.insert(uid.clone());
                    }
                    this.unshelve(&uid, cx);
                    this.mascot_celebrates(&uid, cx);
                    this.lines.on_turn_done(&uid);
                    this.relay_turn_done(&uid, cx);
                    this.report_turn(&uid, None, cx);
                    this.finish_pending_merge(&uid, window, cx);
                    this.sync_session_prs(cx);
                    // El chat puede estar pasando ya a otro agente: se nombra al que respondió.
                    let agent = view.read(cx).last_agent().unwrap_or_else(|| harness.label().to_string());
                    this.notify(format!("{agent} finished"), "Your turn.".into(), is_active_tab, window, cx)
                }
                ChatEvent::Status => {
                    let v = view.read(cx);
                    if v.status == ChatStatus::Running {
                        let uid = v.uid.clone();
                        this.unseen_done.remove(&uid);
                    } else if let ChatStatus::Error(e) = &v.status {
                        let (uid, error) = (v.uid.clone(), e.to_string());
                        this.report_turn(&uid, Some(error), cx);
                    }
                }
                ChatEvent::Follow { path, line } => {
                    if view.read(cx).follow {
                        this.following = Some(view.clone());
                        this.open_file_at(path.clone(), line.saturating_sub(1), 0, window, cx);
                    }
                }
                ChatEvent::OpenPr(n) => this.open_pr(*n, window, cx),
                ChatEvent::WatchPr(n, on) => {
                    let uid = view.read(cx).uid.clone();
                    this.watch_pr(*n, &uid, *on, window, cx);
                }
                ChatEvent::OpenChanges => {
                    let cwd = view.read(cx).workdir.clone();
                    this.open_session_changes(&cwd, window, cx);
                }
                ChatEvent::OpenTerminal => {
                    let launch = Launch { cwd: view.read(cx).workdir.clone(), command: None, prefill: None, env: Vec::new() };
                    this.add_terminal(Harness::Shell, launch, None, None, None, None, window, cx);
                }
                ChatEvent::SideChat(quote) => this.open_side_chat(view, quote, window, cx),
                ChatEvent::MergePr(n) => {
                    let conflicts = this.open_prs().iter().find(|p| p.number == *n).is_some_and(|p| p.has_conflicts());
                    if conflicts {
                        this.resolve_and_merge(*n, window, cx);
                    } else {
                        this.merge_pr(*n, window, cx);
                    }
                }
                ChatEvent::RelayAuto(on) => {
                    let uid = view.read(cx).uid.clone();
                    this.set_relay_auto(&uid, *on, cx);
                }
                ChatEvent::OpenFile { path, line } => this.open_file_at(path.clone(), line.saturating_sub(1), 0, window, cx),
                ChatEvent::Prompt(text) => {
                    let uid = view.read(cx).uid.clone();
                    this.unshelve(&uid, cx);
                    this.unseen_done.remove(&uid);
                    // Los avisos de kuaky a una sesión no son un paso del objetivo.
                    if !text.starts_with("[From kuaky") {
                        this.lines.on_prompt(&uid, text);
                    }
                }
                ChatEvent::Plan(entries) => {
                    let uid = view.read(cx).uid.clone();
                    let tasks: Vec<crate::agent_tasks::AgentTask> = entries
                        .iter()
                        .map(|e| crate::agent_tasks::AgentTask {
                            subject: e.content.clone(),
                            status: match e.status.as_str() {
                                "completed" => crate::agent_tasks::TaskStatus::Completed,
                                "in_progress" => crate::agent_tasks::TaskStatus::InProgress,
                                _ => crate::agent_tasks::TaskStatus::Pending,
                            },
                        })
                        .collect();
                    this.lines.set_tasks(&uid, &tasks);
                }
                ChatEvent::Session(id) => {
                    let uid = view.read(cx).uid.clone();
                    this.lines.set_conversation(&uid, id);
                    this.persist(cx);
                }
                ChatEvent::Title(t) => {
                    let uid = view.read(cx).uid.clone();
                    this.lines.on_title(&uid, t);
                    this.persist(cx);
                }
            }
            cx.notify();
        });
        self._subs.push(sub);
        if opts.background {
            self.tabs.push(Tab { id: self.next_id, kind: TabKind::Chat { view, harness } });
            self.next_id += 1;
            self.persist(cx);
            cx.notify();
        } else {
            self.push_tab(TabKind::Chat { view, harness }, window, cx);
        }
        true
    }

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.tabs.iter().position(|t| matches!(t.kind, TabKind::Search(_))) {
            if let TabKind::Search(v) = &self.tabs[i].kind {
                v.update(cx, |v, cx| v.focus(window, cx));
            }
            self.active = Some(i);
            cx.notify();
            return;
        }
        let view = cx.new(|cx| SearchView::new(self.root.clone(), window, cx));
        self._subs.push(cx.subscribe_in(&view, window, |this, _, ev: &SearchEvent, window, cx| match ev {
            SearchEvent::Open { path, line, column } => this.open_file_at(path.clone(), *line, *column, window, cx),
        }));
        self.tabs.push(Tab { id: self.next_id, kind: TabKind::Search(view) });
        self.next_id += 1;
        self.active = Some(self.tabs.len() - 1);
        cx.notify();
    }

    /// Opens a file and places the cursor at 0-based `line`/`column`.
    pub fn open_file_at(&mut self, path: PathBuf, line: u32, column: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.open_file(path.clone(), window, cx);
        if let Some(TabKind::File(f)) = self.active.and_then(|i| self.tabs.get(i)).map(|t| &t.kind) {
            f.update(cx, |f, cx| f.goto(line, column, window, cx));
        }
    }

    fn push_tab(&mut self, kind: TabKind, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.push(Tab { id: self.next_id, kind });
        self.next_id += 1;
        self.activate(self.tabs.len() - 1, window, cx);
        self.persist(cx);
    }

    fn tab_uid(&self, tab: &Tab, cx: &App) -> Option<String> {
        match &tab.kind {
            TabKind::Terminal { view, .. } => Some(view.read(cx).uid.clone()),
            TabKind::Chat { view, .. } => Some(view.read(cx).uid.clone()),
            _ => None,
        }
    }

    fn is_session_shown(&self, uid: &str, cx: &App) -> bool {
        self.visible
            && self
                .shown_session
                .and_then(|id| self.tabs.iter().find(|t| t.id == id))
                .and_then(|t| self.tab_uid(t, cx))
                .as_deref()
                == Some(uid)
    }

    fn mark_session_seen(&mut self, tab_id: usize, cx: &App) {
        if let Some(uid) = self.tabs.iter().find(|t| t.id == tab_id).and_then(|t| self.tab_uid(t, cx)) {
            self.unseen_done.remove(&uid);
        }
    }

    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.active = Some(index);
        let seen_id = self.tabs.get(index).filter(|t| is_session(&t.kind)).map(|t| t.id);
        let terminal_focus = match self.tabs.get(index).map(|t| &t.kind) {
            Some(TabKind::Terminal { view, .. }) => Some(view.read(cx).focus_handle(cx)),
            _ => None,
        };
        let chat_view = match self.tabs.get(index).map(|t| &t.kind) {
            Some(TabKind::Chat { view, .. }) => Some(view.clone()),
            _ => None,
        };
        if let Some(id) = seen_id {
            self.mark_session_seen(id, cx);
            self.remember_section_visit(id, cx);
            self.reveal_in_tree(id, cx);
        }
        if let Some(handle) = terminal_focus {
            window.focus(&handle, cx);
        } else if let Some(view) = chat_view {
            view.update(cx, |v, cx| v.on_activated(window, cx));
        }
        cx.notify();
    }

    fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        let removed = self.tabs.remove(index);
        // Closing the last open session of a metro line archives the line.
        match &removed.kind {
            TabKind::Terminal { view, harness, .. } => {
                let uid = view.read(cx).uid.clone();
                self.unseen_done.remove(&uid);
                if *harness != Harness::Shell {
                    self.archive_if_last(&uid, cx);
                }
            }
            TabKind::Chat { view, .. } => {
                let uid = view.read(cx).uid.clone();
                self.unseen_done.remove(&uid);
                self.archive_if_last(&uid, cx);
            }
            _ => {}
        }
        if let TabKind::File(f) = &removed.kind {
            if let Some(uri) = f.read(cx).lsp_uri() {
                self.lsp.update(cx, |s, _| s.detach(&uri));
            }
        }
        self.persist(cx);
        let was_session = is_session(&removed.kind);
        if self.shown_session == Some(removed.id) {
            self.shown_session = None;
        }
        if !was_session {
            self.doc_closed(removed.id, index, window, cx);
        } else if self.organizer.shown {
            // El organizador sigue a la vista.
            self.active = None;
            self.focus_active(window, cx);
        } else if self.tabs.is_empty() {
            self.active = None;
            window.focus(&self.focus, cx);
        } else {
            // Next tab of the same kind (closing a file keeps the chat in place).
            let same = |t: &Tab| is_session(&t.kind) == was_session;
            let next = (index..self.tabs.len())
                .chain((0..index).rev())
                .find(|&i| same(&self.tabs[i]))
                .or_else(|| self.shown_session.and_then(|id| self.tabs.iter().position(|t| t.id == id)))
                .unwrap_or(index.min(self.tabs.len() - 1));
            self.activate(next, window, cx);
        }
        self.rails.closed(removed);
        cx.notify();
    }

    fn open_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| matches!(&t.kind, TabKind::File(f) if f.read(cx).path == path))
        {
            self.activate(i, window, cx);
            return;
        }
        let lsp = self.lsp.clone();
        let view = cx.new(|cx| FileView::new(path.clone(), Some(lsp), window, cx));
        self._subs.push(cx.observe(&view, |_, _, cx| cx.notify()));
        self.tree.update(cx, |t, cx| t.select(&path, cx));
        self.push_tab(TabKind::File(view), window, cx);
    }

    fn open_diff(
        &mut self,
        title: String,
        subtitle: String,
        load: impl FnOnce() -> anyhow::Result<String> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| matches!(&t.kind, TabKind::Diff(d) if d.read(cx).title == title))
        {
            self.tabs.remove(i);
        }
        let view = cx.new(|cx| DiffView::new(title, subtitle, load, cx));
        self.push_tab(TabKind::Diff(view), window, cx);
    }

    /// Revisión de un turno del chat: bloques para aceptar/rechazar y comentarios.
    fn open_review(
        &mut self,
        chat: Entity<ChatView>,
        title: String,
        files: Vec<(PathBuf, Option<String>, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::review_view::{ReviewEvent, ReviewView};
        if let Some(i) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Review(r) if r.read(cx).title.as_ref() == title)) {
            self.tabs.remove(i);
        }
        let root = self.root.clone();
        let view = cx.new(|cx| ReviewView::new(title, root, files, window, cx));
        let weak_chat = chat.downgrade();
        let sub = cx.subscribe_in(&view, window, move |this, _, ev: &ReviewEvent, window, cx| match ev {
            ReviewEvent::SendToAgent(text) => {
                let Some(chat) = weak_chat.upgrade() else { return };
                chat.update(cx, |c, cx| c.submit_text(text.clone(), cx));
                if let Some(i) = this.tabs.iter().position(|t| matches!(&t.kind, TabKind::Chat { view, .. } if *view == chat)) {
                    this.activate(i, window, cx);
                }
            }
            ReviewEvent::OpenFile { path, line } => this.open_file_at(path.clone(), line.saturating_sub(1), 0, window, cx),
        });
        self._subs.push(sub);
        self.push_tab(TabKind::Review(view), window, cx);
    }

    // ── git ─────────────────────────────────────────────────────────────

    /// Open PRs every 2 minutes (to link each session with its PR).
    fn start_pr_refresh(&self, cx: &mut Context<Self>) {
        if self.repo.is_none() || kuaky_git::find_program("gh").is_none() {
            return;
        }
        cx.spawn(async move |this, cx| loop {
            if this.update(cx, |this, cx| this.load_prs(cx)).is_err() {
                break;
            }
            cx.background_executor().timer(Duration::from_secs(120)).await;
        })
        .detach();
    }

    fn start_limits_refresh(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                let limits = cx.background_executor().spawn(async { kuaky_usage::load_all_limits() }).await;
                let alive = this
                    .update(cx, |this, cx| {
                        #[cfg(feature = "screenshot")]
                        let limits = if limits.is_empty() && std::env::var("KUAKY_DEMO_LIMITS").is_ok() {
                            crate::home::demo_limits()
                        } else {
                            limits
                        };
                        if this.limits != limits {
                            this.limits = limits;
                            this.sync_usage(cx);
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs(10)).await;
            }
        })
        .detach();
    }

    fn start_git_refresh(&self, cx: &mut Context<Self>) {
        let Some(repo) = self.repo.clone() else { return };
        cx.spawn(async move |this, cx| {
            let mut first = true;
            loop {
                let r = repo.clone();
                let with_branches = first;
                let (branch, changes, changed_lines, branches, default_branch, worktrees, is_merging) = cx
                    .background_executor()
                    .spawn(async move {
                        let changes = r.status().unwrap_or_default();
                        let changed_lines = r.changed_lines(&changes);
                        (
                            r.current_branch().ok(),
                            changes,
                            changed_lines,
                            r.branches().unwrap_or_default(),
                            if with_branches { r.default_branch() } else { None },
                            r.worktrees().unwrap_or_default(),
                            r.is_merging(),
                        )
                    })
                    .await;
                let alive = this
                    .update(cx, |this, cx| {
                        let branches_changed = this.git.branches != branches || this.git.branch != branch;
                        if this.git.branch != branch {
                            let b = branch.clone();
                            this.actions.update(cx, |a, _| a.set_branch(b));
                        }
                        this.git.branch = branch;
                        this.git.branches = branches;
                        this.git.worktrees = worktrees;
                        this.git.changed_lines = changed_lines;
                        if this.git.prs.is_some() {
                            this.sync_session_prs(cx);
                        }
                        this.git.is_merging = is_merging;
                        if !is_merging {
                            this.merge_approval_ready = false;
                        }
                        if first {
                            this.git.default_branch = default_branch;
                        }
                        if branches_changed {
                            this.graph.update(cx, |g, cx| g.refresh(cx));
                        }
                        if this.git.changes != changes {
                            this.git.changes = changes;
                            let root = repo.root().to_path_buf();
                            let changes = this.git.changes.clone();
                            this.tree.update(cx, |t, cx| t.set_changes(&root, &changes, cx));
                        }
                        cx.notify();
                    })
                    .is_ok();
                if !alive {
                    break;
                }
                first = false;
                cx.background_executor().timer(Duration::from_secs(3)).await;
            }
        })
        .detach();
    }

    fn load_prs(&mut self, cx: &mut Context<Self>) {
        let Some(repo) = self.repo.clone() else { return };
        if self.git.prs_loading {
            return;
        }
        self.git.prs_loading = true;
        cx.spawn(async move |this, cx| {
            let prs = cx.background_executor().spawn(async move { repo.pull_requests() }).await;
            this.update(cx, |this, cx| {
                this.git.prs_loading = false;
                this.git.prs = Some(prs.map_err(|e| format!("{e:#}")));
                this.sync_session_prs(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn open_merge_modal(&mut self, branch: String, worktree: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(repo) = self.repo.clone() else { return };
        let base = self.git.branch.clone().or_else(|| self.git.default_branch.clone()).unwrap_or_else(|| "main".into());
        self.merge_modal.open(MergeModal {
            branch: branch.clone(),
            base: base.clone(),
            worktree,
            preview: None,
            busy: false,
            error: None,
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { repo.preview_merge(&base, &branch).map_err(|e| format!("{e:#}")) })
                .await;
            this.update(cx, |this, cx| {
                if let Some(m) = this.merge_modal.as_mut() {
                    m.preview = Some(res);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn run_merge(&mut self, method: MergeMethod, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.repo.clone() else { return };
        let Some(modal) = self.merge_modal.as_mut() else { return };
        if modal.busy {
            return;
        }
        let branch = modal.branch.clone();
        modal.busy = true;
        modal.error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let b = branch.clone();
            let res = cx
                .background_executor()
                .spawn(async move { repo.merge_branch(&b, method).map_err(|e| format!("{e:#}")) })
                .await;
            this.update_in(cx, |this, window, cx| match res {
                Ok(MergeOutcome::Merged) => {
                    this.merge_modal.close();
                    this.graph.update(cx, |g, cx| g.refresh(cx));
                    this.notify(format!("Merged {branch}"), "Branch merged cleanly.".into(), false, window, cx);
                    cx.notify();
                }
                Ok(MergeOutcome::Conflicts(files)) => {
                    this.merge_modal.close();
                    this.git.is_merging = true;
                    this.open_conflicts(files, window, cx);
                    cx.notify();
                }
                Err(err) => {
                    if let Some(m) = this.merge_modal.as_mut() {
                        m.busy = false;
                        m.error = Some(err);
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn run_discard(&mut self, cx: &mut Context<Self>) {
        let Some(repo) = self.repo.clone() else { return };
        let Some(modal) = self.merge_modal.as_mut() else { return };
        if modal.busy {
            return;
        }
        let branch = modal.branch.clone();
        let wt = modal.worktree.clone();
        modal.busy = true;
        modal.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { repo.discard_branch(&branch, wt.as_deref()).map_err(|e| format!("{e:#}")) })
                .await;
            this.update(cx, |this, cx| match res {
                Ok(()) => {
                    this.merge_modal.close();
                    this.graph.update(cx, |g, cx| g.refresh(cx));
                    cx.notify();
                }
                Err(err) => {
                    if let Some(m) = this.merge_modal.as_mut() {
                        m.busy = false;
                        m.error = Some(err);
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn open_conflicts(&mut self, files: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.repo.clone() else { return };
        let agents: Vec<Harness> = self.available_harnesses(cx).into_iter().filter(|h| *h != Harness::Shell).collect();
        if let Some(i) = self.tabs.iter().position(|t| matches!(t.kind, TabKind::Conflicts(_))) {
            if let TabKind::Conflicts(v) = &self.tabs[i].kind {
                v.update(cx, |v, cx| {
                    v.set_agents(agents, cx);
                    v.reload(cx);
                });
            }
            self.activate(i, window, cx);
            return;
        }
        let view = cx.new(|cx| ConflictView::new(repo, files, agents, cx));
        let sub = cx.subscribe_in(&view, window, |this, _, ev: &ConflictEvent, window, cx| match ev {
            ConflictEvent::ResolveWithAgent { harness, files } => {
                this.resolve_conflicts_with_agent(*harness, files.clone(), window, cx);
            }
            ConflictEvent::MergeFinished => {
                this.merge_approval_ready = false;
                this.git.is_merging = false;
                this.graph.update(cx, |g, cx| g.refresh(cx));
                if let Some(i) = this.tabs.iter().position(|t| matches!(t.kind, TabKind::Conflicts(_))) {
                    this.close_tab(i, window, cx);
                }
                cx.notify();
            }
        });
        self._subs.push(sub);
        self.push_tab(TabKind::Conflicts(view), window, cx);
    }

    fn resolve_conflicts_with_agent(&mut self, harness: Harness, files: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let file_list = if files.is_empty() {
            "all conflicted files".to_string()
        } else {
            files.join(", ")
        };
        let prompt = format!(
            "Resolve the git merge conflicts in the following files: {file_list}. Keep the intent of both sides where appropriate, remove all conflict markers, and run the project tests to verify everything passes. Do NOT run git commit."
        );
        let cfg = state::get(cx).settings.agent(harness.key());
        let base = if !cfg.binary_path.trim().is_empty() {
            kuaky_git::shell_command(Path::new(cfg.binary_path.trim()))
        } else if let Some(name) = harness.command() {
            match self.installed.get(&harness) {
                Some(path) if kuaky_git::find_program(name).is_none() => kuaky_git::shell_command(path),
                _ => name.to_string(),
            }
        } else {
            return;
        };
        let mut cmd = base;
        if !cfg.extra_args.trim().is_empty() {
            cmd.push(' ');
            cmd.push_str(cfg.extra_args.trim());
        }
        let mut env = Vec::new();
        let mut status_file = None;
        if harness == Harness::Claude && cfg!(unix) {
            if let (Some(settings), Some(file)) = (crate::agent_status::claude_settings(), crate::agent_status::new_status_file()) {
                cmd = format!("{cmd} --settings {}", kuaky_git::shell_command(settings));
                env.push(("KUAKY_STATUS_FILE".to_string(), file.to_string_lossy().into_owned()));
                status_file = Some(file);
            }
        }
        let escaped_prompt = kuaky_git::shell_quote(&prompt);
        let full_cmd = format!("{cmd} {escaped_prompt}");
        let launch = Launch { cwd: self.root.clone(), command: Some(full_cmd), prefill: None, env };
        self.add_terminal(
            harness,
            launch,
            None,
            status_file,
            Some("Resolve conflicts".into()),
            Some(0xf87171),
            window,
            cx,
        );
        if let Some(TabKind::Terminal { view, .. }) = self.tabs.last().map(|t| &t.kind) {
            self.conflict_agent_view = Some(view.clone());
        }
    }

    fn complete_active_merge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.repo.clone() else { return };
        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { repo.complete_merge(None).map_err(|e| format!("{e:#}")) })
                .await;
            this.update_in(cx, |this, window, cx| match res {
                Ok(()) => {
                    this.merge_approval_ready = false;
                    this.git.is_merging = false;
                    this.graph.update(cx, |g, cx| g.refresh(cx));
                    if let Some(i) = this.tabs.iter().position(|t| matches!(t.kind, TabKind::Conflicts(_))) {
                        this.close_tab(i, window, cx);
                    }
                    this.notify("Merge completed".into(), "All conflicts resolved and committed.".into(), false, window, cx);
                    cx.notify();
                }
                Err(err) => {
                    this.notify("Cannot complete merge".into(), err, false, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn abort_active_merge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.repo.clone() else { return };
        cx.spawn_in(window, async move |this, cx| {
            let res = cx.background_executor().spawn(async move { repo.abort_merge() }).await;
            this.update_in(cx, |this, window, cx| {
                if res.is_ok() {
                    this.merge_approval_ready = false;
                    this.git.is_merging = false;
                    this.graph.update(cx, |g, cx| g.refresh(cx));
                    if let Some(i) = this.tabs.iter().position(|t| matches!(t.kind, TabKind::Conflicts(_))) {
                        this.close_tab(i, window, cx);
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn checkout(&mut self, branch: String, cx: &mut Context<Self>) {
        let Some(repo) = self.repo.clone() else { return };
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { repo.checkout(&branch) }).await;
            this.update(cx, |this, cx| {
                if let Err(err) = result {
                    tracing::warn!(%err, "checkout failed");
                    this.git.prs = this.git.prs.take();
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Un objetivo con dos agentes ayudando (uno abrió a otro), un plan con partes y un chat suelto.
    #[cfg(feature = "screenshot")]
    fn demo_tree(&mut self, main: &Entity<ChatView>, window: &mut Window, cx: &mut Context<Self>) {
        let uid = main.read(cx).uid.clone();
        for (agent, title, task) in [("codex", "Write the reconnect tests", "[quick] Tests"), ("claude", "Check the login flow", "[slow] [worktree] Login")] {
            let args = serde_json::json!({ "agent": agent, "title": title, "task": task });
            if let Err(err) = self.tool_open_session(&uid, &args, window, cx) {
                eprintln!("open_session: {err}");
            }
        }
        let nested = self.lines.opened_from(&uid).first().map(|(_, s)| s.uid.clone());
        if let Some(nested) = nested {
            let args = serde_json::json!({ "agent": "claude", "title": "Fake clock for the tests", "task": "[quick] Clock" });
            let _ = self.tool_open_session(&nested, &args, window, cx);
        }
        let plan = self.lines.create("Billing portal for clinics", LineKind::Plan, None, true);
        let part = self.lines.create("Invoices", LineKind::Feature, Some(plan.clone()), true);
        for (line, title) in [(&plan, "Design the payment page"), (&part, "Invoice PDF"), (&part, "Send invoices by email")] {
            let opts = ChatOpts { background: true, line: Some(line.clone()), title: Some(title.into()), ..Default::default() };
            self.open_chat_with(Harness::Codex, opts, window, cx);
        }
        self.open_chat_with(Harness::Claude, ChatOpts { background: true, title: Some("Why is the build slow?".into()), ..Default::default() }, window, cx);
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../kuaky-acp/tests/mock_agent.py");
        self.chat_agents.insert(Harness::Antigravity, (PathBuf::from("python3"), vec![script.to_string_lossy().into_owned(), "agy".into()]));
        self.open_chat_with(Harness::Antigravity, ChatOpts { background: true, title: Some("Weekly review of the open pull requests".into()), ..Default::default() }, window, cx);
        // El plan y los dos sueltos son de ayer; el último, de hace días.
        let hour = jiff::SignedDuration::from_hours(1);
        let titles = [("Design the payment page", 26), ("Invoice PDF", 27), ("Send invoices by email", 28), ("Why is the build slow?", 25), ("Weekly review of the open pull requests", 80)];
        let old: Vec<(String, i32)> = self.tabs.iter().filter_map(|t| {
            let TabKind::Chat { view, .. } = &t.kind else { return None };
            let v = view.read(cx);
            let (_, ago) = titles.iter().find(|(t, _)| v.title.as_ref().is_some_and(|x| x.as_str() == *t))?;
            Some((v.uid.clone(), *ago))
        }).collect();
        for s in self.lines.lines.iter_mut().flat_map(|l| l.sessions.iter_mut()) {
            if let Some((_, ago)) = old.iter().find(|(uid, _)| *uid == s.uid) {
                s.last_active -= hour * *ago;
            }
        }
    }

    // ── render ──────────────────────────────────────────────────────────

    /// Última actividad conocida de una sesión abierta (entre `LineSession::last_active`,
    /// la terminal y el chat).
    fn session_last_active(&self, tab: &Tab, cx: &App) -> jiff::Timestamp {
        let (uid, live_ts) = match &tab.kind {
            TabKind::Terminal { view, .. } => {
                let t = view.read(cx);
                (t.uid.clone(), Some(t.last_activity_at()))
            }
            TabKind::Chat { view, .. } => {
                let v = view.read(cx);
                (v.uid.clone(), v.last_activity_at())
            }
            _ => return jiff::Timestamp::now(),
        };
        let line_ts = self.lines.session(&uid).map(|s| s.last_active);
        match (line_ts, live_ts) {
            (Some(a), Some(b)) => a.max(b),
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => jiff::Timestamp::now(),
        }
    }

    fn session_filter_menu_just_closed(&self) -> bool {
        self.session_filter_closed.is_some_and(|t| t.elapsed() < Duration::from_millis(300))
    }

    /// Botón y menú de filtros de actividad junto al título SESSIONS.
    fn session_filter_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let line = self.line_filter.as_ref().filter(|_| !self.group_by_line).and_then(|id| self.lines.get(id)).map(|l| l.name.clone());
        let active = self.session_filter != DateFilter::All || line.is_some();
        let open = self.session_filter_menu;
        let label = match (line, &self.session_filter) {
            (Some(name), DateFilter::All) => name,
            (Some(name), date) => format!("{} · {name}", date.label()),
            (None, date) => date.label(),
        };
        h_flex()
            .id("session-filter-btn")
            .relative()
            .gap_1()
            .p_1()
            .items_center()
            .rounded_md()
            .cursor_pointer()
            .text_xs()
            .text_color(if active || open { style::text() } else { style::faint() })
            .when(active || open, |d| d.bg(style::panel_hover()))
            .hover(|d| d.bg(style::panel_hover()).text_color(style::text()))
            .tooltip(|window, cx| Tooltip::new("Group and filter sessions").build(window, cx))
            .child(icons::ui("list-filter", px(13.), if active || open { style::text() } else { style::muted() }))
            .when(active, |d| d.child(div().max_w(px(80.)).truncate().child(label)))
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.new_session_menu = false;
                this.new_session_line = None;
                this.session_filter_menu = !this.session_filter_menu && !this.session_filter_menu_just_closed();
                if this.session_filter_menu {
                    // Al abrir y no al cerrar: si no, el menú encogería mientras sale.
                    this.session_filter_pick_day = false;
                }
                cx.notify();
            }))
            .child(
                Menu::new(
                    "session-filter-menu",
                    div().top_full().left_0().mt_1(),
                    open.then(|| motion::body(cx, |this, cx| this.session_filter_popup(cx))),
                )
                .over_web(),
            )
            .into_any_element()
    }

    fn session_filter_popup(&self, cx: &mut Context<Self>) -> AnyElement {
        let today = jiff::Zoned::now().date();
        let item = |id: SharedString, text: String, target: DateFilter, cx: &mut Context<Self>| {
            let selected = self.session_filter == target;
            h_flex()
                .id(id)
                .gap_2()
                .px_2()
                .py_1()
                .rounded_md()
                .text_xs()
                .cursor_pointer()
                .text_color(if selected { style::text() } else { style::muted() })
                .when(selected, |d| d.bg(style::panel_hover()))
                .hover(|d| d.bg(style::panel_hover()).text_color(style::text()))
                .child(div().w(px(12.)).flex_none().when(selected, |d| d.child(icons::ui("check", px(11.), style::text()))))
                .child(div().flex_1().min_w_0().truncate().child(text))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.session_filter = target.clone();
                    this.session_filter_menu = false;
                    this.left_peek = false;
                    this.persist(cx);
                    cx.notify();
                }))
                .into_any_element()
        };
        let day_selected = matches!(self.session_filter, DateFilter::Day(_));
        let pick_open = self.session_filter_pick_day || day_selected;
        let days = DateFilter::last_14_days(today);
        v_flex()
            .id("session-filter-menu")
            .occlude()
            .w(px(196.))
            .p_1()
            .rounded_lg()
            .border_1()
            .border_color(style::border())
            .bg(style::panel())
            .shadow_lg()
            .text_color(style::text())
            .child(self.group_by_items(cx))
            .child(div().my_1().h(px(1.)).bg(style::border()))
            .child(item("sf-all".into(), "All".into(), DateFilter::All, cx))
            .child(item("sf-today".into(), "Today".into(), DateFilter::Today, cx))
            .child(item("sf-yesterday".into(), "Yesterday".into(), DateFilter::Yesterday, cx))
            .child(item("sf-week".into(), "This week".into(), DateFilter::ThisWeek, cx))
            .child(
                h_flex()
                    .id("sf-pick-day")
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .text_xs()
                    .cursor_pointer()
                    .text_color(if day_selected { style::text() } else { style::muted() })
                    .hover(|d| d.bg(style::panel_hover()).text_color(style::text()))
                    .child(
                        div()
                            .w(px(12.))
                            .flex_none()
                            .child(icons::ui(if pick_open { "chevron-down" } else { "chevron-right" }, px(11.), style::faint())),
                    )
                    .child("Pick a day…")
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.session_filter_pick_day = !this.session_filter_pick_day;
                        cx.notify();
                    })),
            )
            .when(pick_open, |d| {
                d.child(
                    div()
                        .id("sf-days-list")
                        .max_h(px(210.))
                        .overflow_y_scroll()
                        .pl_3()
                        .child(v_flex().children(days.into_iter().map(|(ymd, text)| {
                            item(SharedString::from(format!("sf-day-{ymd}")), text, DateFilter::Day(ymd), cx)
                        }))),
                )
            })
            .child(div().my_1().h(px(1.)).bg(style::border()))
            .child(item("sf-inactive".into(), "No activity today".into(), DateFilter::NoActivityToday, cx))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if this.session_filter_menu {
                    this.session_filter_menu = false;
                    this.session_filter_closed = Some(Instant::now());
                    this.left_peek = false;
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    /// Una sesión en un renglón (dos si hay algo que contar): a la izquierda su agente,
    /// a la derecha cómo va, su PR, hace cuánto y, si abrió otras, la flecha para verlas.
    fn session_row(&self, i: usize, tab: &Tab, now: Instant, spot: &session_tree::Spot, cx: &mut Context<Self>) -> Option<AnyElement> {
        let info = self.session_info(tab, now, cx)?;
        let tab_id = tab.id;
        let badge = info.badge;
        let can_rename = info.can_rename;
        let title = info.title.clone();
        let pr = self.session_prs.get(&info.uid).copied().map(|n| {
            let conflicts = self.git.prs.as_ref().and_then(|p| p.as_ref().ok()).is_some_and(|prs| prs.iter().any(|p| p.number == n && p.has_conflicts()));
            (n, conflicts)
        });
        let dragged = DraggedSession { uid: info.uid.clone(), title: title.clone() };
        let selected = self.shown_session == Some(tab_id);
        let unseen = badge == SessionBadge::Done;
        let section = self.section_of(&info.uid, badge);
        let shelved = matches!(section, triage::Section::Snoozed | triage::Section::Settled);
        let busy = matches!(badge, SessionBadge::Working | SessionBadge::NeedsYou);
        let menu = self.row_menu.filter(|(id, _)| *id == tab_id).map(|(_, m)| m);
        let group: SharedString = format!("session-row-{tab_id}").into();
        let doing = self.session_doing(tab, &info, selected, cx);
        // Debajo de "Yesterday" la hora de cada una sobra.
        let when = Some(self.session_when(tab, &info, cx)).filter(|_| !spot.hides_date(self.session_last_active(tab, cx)));
        // Con las que abrió plegadas, que se siga viendo si alguna pide atención.
        let mark = if info.status == "error" { badge } else { spot.badge(badge) };
        let tip: SharedString = {
            let mut tip = format!("{title}\n{}", info.status);
            if let Some(branch) = self.branch_label(&info) {
                tip.push_str(&format!(" · {branch}"));
            }
            if info.changed != (0, 0) {
                tip.push_str(&format!(" · +{} −{}", info.changed.0, info.changed.1));
            }
            if let Some((n, true)) = pr {
                tip.push_str(&format!("\nPR #{n} has conflicts"));
            }
            tip.into()
        };
        let (uid, onto) = (info.uid.clone(), info.uid.clone());
        let action = |id: &'static str, icon: &'static str, tip: &'static str| {
            div()
                .id((id, tab_id))
                .p_0p5()
                .rounded_sm()
                .hover(|d| d.bg(style::bg()))
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                .child(icons::ui(icon, px(12.), style::muted()))
                // El clic es del botón: la fila no se abre.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };
        let row = h_flex()
            .id(("session", tab_id))
            .relative()
            .group(group.clone())
            .on_drag(dragged, |d, _, _, cx| cx.new(|_| d.clone()))
            .gap_2()
            .pl(px(8. + session_tree::INDENT * spot.depth as f32))
            .pr_2()
            .py(px(4.))
            .items_start()
            .rounded_md()
            .cursor_pointer()
            .when(selected || menu.is_some(), |d| d.bg(style::panel_hover()))
            .hover(|d| d.bg(style::panel_hover()))
            .when(menu.is_none(), |d| d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
            // El último agente que se usó.
            .child(session_tree::icon_slot(small_badge(info.harness, px(14.))))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.))
                                    .when(unseen, |d| d.font_weight(FontWeight::MEDIUM))
                                    .text_color(if selected || unseen || busy { style::text() } else { style::muted() })
                                    .child(title),
                            )
                            .children(status_mark(tab_id, mark, info.status == "error"))
                            .when_some(pr, |d, (n, conflicts)| {
                                let color = if conflicts { style::warn() } else { style::muted() };
                                d.child(
                                    h_flex()
                                        .id(("session-pr", tab_id))
                                        .flex_none()
                                        .gap_0p5()
                                        .items_center()
                                        .text_size(px(11.))
                                        .text_color(color)
                                        .cursor_pointer()
                                        .hover(|d| d.text_color(style::text()))
                                        .child(icons::ui(if conflicts { "git-merge-conflict" } else { "git-pull-request" }, px(11.), color))
                                        .child(format!("{n}"))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.open_pr(n, window, cx);
                                        })),
                                )
                            })
                            .when(spot.pinned, |d| d.child(icons::ui("pin", px(11.), style::faint())))
                            .children(when.map(|when| div().flex_none().min_w(px(22.)).text_right().text_size(px(11.)).text_color(style::faint()).child(when)))
                            .children(spot.opened.as_ref().map(|o| self.fold_arrow(&info.uid, o, cx))),
                    )
                    .children(doing),
            )
            .child(
                h_flex()
                    .absolute()
                    // La flecha queda a la vista: también se usa con el cursor encima.
                    .right(px(if spot.opened.is_some() { 26. } else { 4. }))
                    .top(px(4.))
                    .pl_2()
                    .pr_1()
                    .gap_0p5()
                    .items_center()
                    .rounded_sm()
                    .bg(style::panel_hover())
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .map(|d| {
                        if shelved {
                            let tip = if section == triage::Section::Snoozed { "Wake now" } else { "Un-settle" };
                            return d.child(action("session-wake", "undo-2", tip).on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.unshelve(&uid, cx);
                            })));
                        }
                        d.child(action("session-snooze", "clock", "Snooze").on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.open_row_menu(tab_id, triage::RowMenu::Snooze, window, cx);
                        })))
                        .when(!busy, |d| {
                            d.child(action("session-settle", "circle-check", "Settle: done with this one").on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.settle(&uid, cx);
                            })))
                        })
                    })
                    .child(action("session-close", "x", "Close").on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_session(tab_id, window, cx);
                    }))),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    if can_rename && ev.click_count >= 2 {
                        this.open_rename_modal(tab_id, window, cx);
                    } else {
                        this.activate(i, window, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| this.open_row_menu(tab_id, triage::RowMenu::Actions, window, cx)),
            )
            .drag_over::<DraggedSession>(|s, _, _, _| s.bg(style::accent_alpha(0.18)))
            .on_drop(cx.listener(move |this, d: &DraggedSession, _, cx| this.drop_on_session(&d.uid, &onto, cx)))
            .child(
                Menu::new(
                    "row-menu",
                    div().top(px(28.)).right_0(),
                    menu.map(|menu| motion::body(cx, move |this, cx| this.row_menu_of(tab_id, menu, cx))),
                )
                .over_web(),
            )
            .into_any_element();
        let row = self.with_subagents(row, i, tab, spot.depth, cx);
        // Al cambiar de grupo entra con un fundido corto en su sitio nuevo.
        let id = SharedString::from(format!("row-in-{tab_id}-{section:?}"));
        Some(crate::motion::fade_in(div().child(row), id, crate::motion::FAST).into_any_element())
    }

    /// Subagentes visibles de una sesión (corriendo, o terminados hace menos de 2 min).
    fn session_subagents(&self, tab: &Tab, cx: &App) -> Vec<crate::agent_tasks::Subagent> {
        let now = jiff::Timestamp::now();
        let all = match &tab.kind {
            TabKind::Terminal { view, .. } => {
                let uid = view.read(cx).uid.clone();
                self.task_watchers.get(&uid).map(|w| w.subagents().to_vec()).unwrap_or_default()
            }
            TabKind::Chat { view, .. } => view.read(cx).subagents(),
            _ => Vec::new(),
        };
        all.into_iter().filter(|a| a.visible(now)).collect()
    }

    /// Debajo de la sesión: una línea plegable con sus subagentes.
    fn with_subagents(&self, row: AnyElement, i: usize, tab: &Tab, depth: usize, cx: &mut Context<Self>) -> AnyElement {
        let subs = self.session_subagents(tab, cx);
        if subs.is_empty() {
            return row;
        }
        let tab_id = tab.id;
        // Bajo el título de la sesión.
        let indent = 8. + session_tree::INDENT * (depth + 1) as f32;
        let uid = match &tab.kind {
            TabKind::Terminal { view, .. } => view.read(cx).uid.clone(),
            TabKind::Chat { view, .. } => view.read(cx).uid.clone(),
            _ => String::new(),
        };
        let open = self.subagents_open.contains(&uid) || (cfg!(feature = "screenshot") && std::env::var("KUAKY_DEMO_SUBAGENTS").is_ok());
        let running = subs.iter().filter(|a| a.running()).count();
        let summary = if running > 0 {
            format!("{running} subagent{} working", if running == 1 { "" } else { "s" })
        } else {
            format!("{} subagent{} done", subs.len(), if subs.len() == 1 { "" } else { "s" })
        };
        let now = jiff::Timestamp::now();
        let spinner = |id: SharedString, color: Hsla| crate::motion::spinner(id, color, px(11.)).into_any_element();
        const MAX_ROWS: usize = 4;
        let shown: Vec<&crate::agent_tasks::Subagent> = subs.iter().rev().take(MAX_ROWS).collect();
        let more = subs.len().saturating_sub(MAX_ROWS);
        v_flex()
            .child(row)
            .child(
                h_flex()
                    .id(("subagents", tab_id))
                    .pl(px(indent))
                    .pr_2()
                    .py(px(1.))
                    .gap_1()
                    .items_center()
                    .rounded_md()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(if running > 0 { style::muted() } else { style::faint() })
                    .hover(|d| d.bg(style::panel_hover()))
                    .child(icons::ui(if open { "chevron-down" } else { "chevron-right" }, px(11.), style::faint()))
                    .when(running > 0 && !open, |d| d.child(spinner(format!("subs-spin-{tab_id}").into(), style::muted().into())))
                    .child(div().truncate().child(summary))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.subagents_open.remove(&uid) {
                            this.subagents_open.insert(uid.clone());
                        }
                        this.persist(cx);
                        cx.notify();
                    })),
            )
            .when(open, |d| {
                d.children(shown.into_iter().enumerate().map(|(k, a)| {
                    let elapsed = a.done.unwrap_or(now).duration_since(a.started).as_secs().max(0) as u64;
                    let icon = if a.running() {
                        spinner(format!("sub-spin-{tab_id}-{k}").into(), style::muted().into())
                    } else if a.failed {
                        icons::ui("x", px(11.), style::bad()).into_any_element()
                    } else {
                        icons::ui("check", px(11.), style::faint()).into_any_element()
                    };
                    let id = a.id.clone();
                    let tip: SharedString = match &a.doing {
                        Some(doing) if a.running() => format!("{} · {}\nNow: {doing}", a.kind, a.what),
                        _ => format!("{} · {}", a.kind, a.what),
                    }
                    .into();
                    let doing = a.doing.clone().filter(|_| a.running());
                    h_flex()
                        .id(SharedString::from(format!("subagent-{tab_id}-{k}")))
                        .pl(px(indent + 15.))
                        .pr_2()
                        .py(px(1.))
                        .gap_1p5()
                        .items_center()
                        .rounded_md()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(if a.running() { style::muted() } else { style::faint() })
                        .hover(|d| d.bg(style::panel_hover()))
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        .child(icon)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(div().truncate().child(if a.what.is_empty() { a.kind.clone() } else { a.what.clone() }))
                                .when_some(doing, |d, doing| d.child(div().truncate().text_color(style::faint()).font_family(style::mono_font()).child(doing))),
                        )
                        .child(div().flex_none().text_color(style::faint()).child(style::duration(elapsed)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.activate(i, window, cx);
                            if let Some(TabKind::Chat { view, .. }) = this.tabs.get(i).map(|t| &t.kind) {
                                view.update(cx, |v, cx| v.reveal_tool(&id, cx));
                            }
                        }))
                        .into_any_element()
                }))
                .when(more > 0, |d| d.child(div().pl(px(indent + 15.)).text_xs().text_color(style::faint()).child(format!("+{more} more"))))
            })
            .into_any_element()
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.left_collapsed = !self.left_collapsed;
        self.left_peek = false;
        let collapsed = self.left_collapsed;
        state::update(cx, |s| s.left_collapsed = collapsed);
        if collapsed {
            self.new_session_menu = false;
            self.session_filter_menu = false;
        }
        cx.notify();
    }

    /// Folded sidebar: expand, new session, and one icon per open session.
    fn sidebar_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        v_flex()
            .id("sidebar-rail")
            // Al dejar el cursor encima, la barra completa se abre flotando (como en la app de Claude).
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.rail_hovered = *hovered;
                if *hovered && !this.left_peek {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(Duration::from_millis(150)).await;
                        let _ = this.update(cx, |this, cx| {
                            if this.rail_hovered && this.left_collapsed && !this.left_peek {
                                this.left_peek = true;
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
            }))
            .w(px(44.))
            .h_full()
            .flex_none()
            .py_2()
            .gap_1()
            .items_center()
            .border_r_1()
            .border_color(style::border())
            .bg(style::panel())
            .child(
                div()
                    .id("rail-new-session")
                    .p_1()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|d| d.bg(style::panel_hover()))
                    .tooltip(|window, cx| Tooltip::new("New session").build(window, cx))
                    .child(icons::ui("plus", px(15.), style::text()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.left_collapsed = false;
                        this.new_session_menu = true;
                        cx.notify();
                    })),
            )
            .child(self.organizer_rail(cx))
            .children(self.sections_rail(now, cx))
            .child(div().w(px(20.)).h(px(1.)).my_1().bg(style::border()))
            // Las de una sección propia están en su ícono.
            .children(self.tabs.iter().enumerate().filter(|(_, t)| is_session(&t.kind) && !self.listed_in_section(t, now, cx)).map(|(i, tab)| {
                let (harness, dot, title): (Harness, Hsla, String) = match &tab.kind {
                    TabKind::Terminal { view, harness, custom_name, .. } => {
                        let t = view.read(cx);
                        let (_, badge) = terminal_status(t, now, self.unseen_done.contains(&t.uid));
                        (*harness, badge.dot_color(), custom_name.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| t.auto_title().to_string()))
                    }
                    TabKind::Chat { view, harness } => {
                        let v = view.read(cx);
                        let (_, badge) = chat_status(v, self.unseen_done.contains(&v.uid));
                        (*harness, badge.dot_color(), v.title.clone().or_else(|| v.first_prompt().map(|p| crate::lines::short(p, 40))).unwrap_or_default())
                    }
                    _ => return div().into_any_element(),
                };
                let selected = self.shown_session == Some(tab.id);
                let tip: SharedString = title.into();
                div()
                    .id(("rail-session", tab.id))
                    .relative()
                    .p_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .when(selected, |d| d.bg(style::panel_hover()))
                    .hover(|d| d.bg(style::panel_hover()))
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .child(harness_badge(harness))
                    .child(div().absolute().top(px(3.)).right(px(3.)).size(px(7.)).rounded_full().border_1().border_color(style::panel()).bg(dot))
                    .on_click(cx.listener(move |this, _, window, cx| this.activate(i, window, cx)))
                    .into_any_element()
            }))
    }

    fn left_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let archived_count = self.lines.lines.iter().filter(|l| l.archived).count();
        let showing_archived = self.sessions_archived_view;
        let search_open = self.session_search_open;
        let has_query = !self.session_search.read(cx).value().trim().is_empty();

        v_flex()
            .size_full()
            .bg(style::panel())
            .child(
                v_flex()
                    .px_2()
                    .pt_2()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .gap_0p5()
                            .items_center()
                            .child(
                                h_flex()
                                    .id("new-session-btn")
                                    .relative()
                                    .flex_1()
                                    .min_w_0()
                                    .px_2()
                                    .py_1()
                                    .gap_2()
                                    .items_center()
                                    .rounded_md()
                                    .text_sm()
                                    .cursor_pointer()
                                    .when(self.new_session_menu, |d| d.bg(style::panel_hover()))
                                    .hover(|d| d.bg(style::panel_hover()))
                                    .child(icons::ui("square-pen", px(14.), style::muted()))
                                    .child(div().truncate().child("New session"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.new_session_line = None;
                                        this.new_session_menu = !this.new_session_menu && !this.menu_just_closed();
                                        cx.notify();
                                    }))
                                    // Lista de agentes flotando debajo.
                                    .child(
                                        Menu::new(
                                            "new-session-menu",
                                            div().top_full().left_0().mt_1(),
                                            self.new_session_menu.then(|| motion::body(cx, |this, cx| this.agent_menu(None, cx))),
                                        )
                                        .over_web(),
                                    ),
                            )
                            .when(!showing_archived, |d| d.child(self.session_filter_button(cx)))
                            .child(
                                div()
                                    .id("session-search-btn")
                                    .p_1()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .when(search_open || has_query, |d| d.bg(style::panel_hover()))
                                    .hover(|d| d.bg(style::panel_hover()))
                                    .tooltip(|window, cx| Tooltip::new("Search sessions").build(window, cx))
                                    .child(icons::ui("search", px(13.), if search_open || has_query { style::text() } else { style::muted() }))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.session_search_open = !this.session_search_open;
                                        if this.session_search_open {
                                            this.session_search.update(cx, |s, cx| s.focus(window, cx));
                                        } else {
                                            this.session_search.update(cx, |s, cx| s.set_value(String::new(), window, cx));
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                h_flex()
                                    .id("sessions-archived-btn")
                                    .gap_1()
                                    .px_1p5()
                                    .py_1()
                                    .items_center()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .when(showing_archived, |d| d.bg(style::panel_hover()))
                                    .hover(|d| d.bg(style::panel_hover()))
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(if showing_archived { "Back to active sessions" } else { "View archived sessions" }).build(window, cx)
                                    })
                                    .child(icons::ui("archive", px(13.), if showing_archived { style::text() } else { style::muted() }))
                                    .when(archived_count > 0, |d| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(if showing_archived { style::text() } else { style::faint() })
                                                .child(archived_count.to_string()),
                                        )
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sessions_archived_view = !this.sessions_archived_view;
                                        this.new_session_menu = false;
                                        this.new_session_line = None;
                                        this.session_filter_menu = false;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(self.organizer_row(cx))
                    .when(search_open, |d| {
                        d.child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                                    if ev.keystroke.key == "escape" {
                                        cx.stop_propagation();
                                        this.session_search_open = false;
                                        this.session_search.update(cx, |s, cx| s.set_value(String::new(), window, cx));
                                        cx.notify();
                                    }
                                }))
                                .child(div().flex_1().min_w_0().child(Input::new(&self.session_search).appearance(false)))
                                .child(
                                    div()
                                        .id("session-search-clear")
                                        .flex_none()
                                        .p_1()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .hover(|d| d.bg(style::panel_hover()))
                                        .child(icons::ui("x", px(12.), style::muted()))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.session_search_open = false;
                                            this.session_search.update(cx, |s, cx| s.set_value(String::new(), window, cx));
                                            cx.notify();
                                        })),
                                ),
                        )
                    }),
            )
            .when(!showing_archived, |d| d.child(self.custom_sections(now, cx)))
            .child(
                v_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .px_2()
                    .pt_1()
                    .gap_1()
                    .when(
                        !showing_archived && !self.tabs.iter().any(|t| matches!(t.kind, TabKind::Terminal { .. } | TabKind::Chat { .. })),
                        |d| d.child(div().px_2().text_xs().text_color(style::faint()).child("No open sessions")),
                    )
                    .child(
                        div()
                            .id("open-sessions")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.sessions_scroll)
                            // Soltar aquí una sesión la saca de su sección propia.
                            .on_drop(cx.listener(|this, d: &DraggedSession, _, cx| this.move_to_section(&d.uid, None, cx)))
                            .child(
                            v_flex().when(showing_archived, |d| d.gap_1()).children(if showing_archived {
                                self.archived_sessions_list(cx)
                            } else if self.group_by_line {
                                self.sessions_tree(now, cx)
                            } else {
                                self.sessions_by_status(now, cx)
                            }),
                        ),
                    )
                    .child(right_panel::more_below(&self.sessions_scroll, style::panel())),
            )
            .child(self.undo_bar(cx))
            .when(!self.previous.is_empty(), |d| {
                let expanded = self.previous_expanded;
                d.child(
                    v_flex()
                        .p_3()
                        .gap_1()
                        .border_t_1()
                        .border_color(style::border())
                        .child(
                            h_flex()
                                .id("toggle-previous")
                                .gap_1p5()
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.previous_expanded = !this.previous_expanded;
                                    cx.notify();
                                }))
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_1()
                                        .items_center()
                                        .child(icons::ui(if expanded { "chevron-down" } else { "chevron-right" }, px(12.), style::muted()))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_xs()
                                                .text_color(style::muted())
                                                .child(format!("PREVIOUS ({})", self.previous.len())),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("forget-previous")
                                        .flex_none()
                                        .px_1()
                                        .text_xs()
                                        .cursor_pointer()
                                        .text_color(style::faint())
                                        .hover(|d| d.text_color(style::text()))
                                        .child("Clear")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.previous.clear();
                                            this.persist(cx);
                                            cx.notify();
                                        })),
                                ),
                        )
                        .when(expanded, |d| {
                            d.children(self.previous.iter().enumerate().filter_map(|(i, p)| {
                                let h = Harness::from_key(&p.harness)?;
                                let title = p.custom_name.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| h.label().to_string());
                                let detail = p.worktree.clone().unwrap_or_else(|| {
                                    if p.from_history {
                                        let when = p.updated.map(|t| format!(" · {}", ago(t))).unwrap_or_default();
                                        format!("{} history{when}", h.label())
                                    } else if h.resume_args(None).is_empty() {
                                        "reopen".into()
                                    } else {
                                        "resume conversation".into()
                                    }
                                });
                                Some(
                                    h_flex()
                                        .id(("previous", i))
                                        .gap_2()
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .cursor_pointer()
                                        .when_some(p.custom_color, |d, c| d.border_l_2().border_color(style::lane(c)))
                                        .hover(|d| d.bg(style::panel_hover()))
                                        .child(harness_badge(h))
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .child(div().text_sm().truncate().child(title))
                                                .child(div().text_xs().truncate().text_color(style::faint()).child(detail)),
                                        )
                                        .child(div().flex_none().text_xs().text_color(style::text()).child("Resume"))
                                        .on_click(cx.listener(move |this, _, window, cx| this.resume(i, window, cx))),
                                )
                            }))
                        }),
                )
            })
    }

    /// "Following Claude Code" mientras el modo seguir te tiene fuera del chat.
    fn follow_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let chat = self.following.clone().filter(|c| c.read(cx).follow)?;
        let chat_tab = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Chat { view, .. } if *view == chat))?;
        if self.shown_session == Some(self.tabs[chat_tab].id) {
            return None;
        }
        let label = chat.read(cx).launch.label;
        let working = chat.read(cx).status == ChatStatus::Running;
        let (back, stop) = (chat.clone(), chat.clone());
        Some(
            h_flex()
                .px_3()
                .py_1()
                .gap_2()
                .items_center()
                .text_xs()
                .bg(style::accent_alpha(0.1))
                .border_b_1()
                .border_color(style::accent_alpha(0.3))
                .child(icons::ui("locate-fixed", px(12.), style::text()))
                .child(div().text_color(style::muted()).child(format!("Following {label}{}", if working { " · working" } else { "" })))
                .child(div().flex_1())
                .child(
                    div()
                        .id("follow-back")
                        .cursor_pointer()
                        .text_color(style::text())
                        .hover(|d| d.text_color(style::muted()))
                        .child("Back to chat")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            back.update(cx, |c, cx| c.set_follow(false, cx));
                            this.following = None;
                            if let Some(i) = this.tabs.iter().position(|t| matches!(&t.kind, TabKind::Chat { view, .. } if *view == back)) {
                                this.activate(i, window, cx);
                            }
                        })),
                )
                .child(
                    div()
                        .id("follow-stop")
                        .cursor_pointer()
                        .text_color(style::muted())
                        .hover(|d| d.text_color(style::text()))
                        .child("Stop following")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            stop.update(cx, |c, cx| c.set_follow(false, cx));
                            this.following = None;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    fn tab_view(kind: &TabKind) -> AnyElement {
        match kind {
            TabKind::Terminal { view, .. } => view.clone().into_any_element(),
            TabKind::File(v) => v.clone().into_any_element(),
            TabKind::Diff(v) => v.clone().into_any_element(),
            TabKind::Conflicts(v) => v.clone().into_any_element(),
            TabKind::Chat { view, .. } => view.clone().into_any_element(),
            TabKind::Search(v) => v.clone().into_any_element(),
            TabKind::Review(v) => v.clone().into_any_element(),
            TabKind::Pr(v) => v.clone().into_any_element(),
            TabKind::Canvas(v) => v.clone().into_any_element(),
            TabKind::Preview(v) => v.clone().into_any_element(),
            TabKind::Compare(v) => v.clone().into_any_element(),
        }
    }

    /// Keeps track of what each side of the center shows (called from render).
    fn update_shown(&mut self, cx: &App) {
        if let Some(tab) = self.active.and_then(|i| self.tabs.get(i)) {
            if is_session(&tab.kind) {
                self.shown_session = Some(tab.id);
                self.organizer.shown = false;
            } else {
                // Hiding the side makes the session active, so a document being
                // active again means you opened it: show the side (even the same tab).
                self.doc_hidden = false;
                self.shown_doc = Some(tab.id);
            }
        }
        if self.shown_session.is_some_and(|id| !self.tabs.iter().any(|t| t.id == id)) {
            self.shown_session = self.tabs.iter().rev().find(|t| is_session(&t.kind)).map(|t| t.id);
        }
        if self.shown_doc.is_some_and(|id| !self.tabs.iter().any(|t| t.id == id)) {
            self.shown_doc = self.tabs.iter().rev().find(|t| !is_session(&t.kind)).map(|t| t.id);
        }
        // Sin conversación al lado no hay de dónde volver a mostrarlo.
        if !self.has_chat_side() {
            self.doc_hidden = false;
        }
        // Al mostrar la sesión, se quita el aviso verde de "ya quedó listo".
        if self.visible {
            if let Some(id) = self.shown_session {
                self.mark_session_seen(id, cx);
            }
        }
    }

    /// El chat, o lo que haya en su lugar, y a su derecha el documento.
    fn center(&self, doc: rails::DocSide, cx: &mut Context<Self>) -> impl IntoElement {
        let session = self.shown_session.and_then(|id| self.tabs.iter().position(|t| t.id == id));
        let chat = session.is_some_and(|i| matches!(self.tabs[i].kind, TabKind::Chat { .. })) && !self.organizer.shown;
        let hold = if chat { motion::Hold::Column(ChatView::COLUMN + 48.) } else { motion::Hold::Left };
        let session_pane = session.map(|i| {
            div()
                .id("session-pane")
                .size_full()
                .min_w_0()
                // Clicking in the session makes it the active tab (⌘W, shortcuts).
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        if this.active != Some(i) {
                            this.active = Some(i);
                            cx.notify();
                        }
                    }),
                )
                .child(tab_in(&self.tabs[i], div().size_full().child(Self::tab_view(&self.tabs[i].kind))))
        });
        let organizer = self.organizer.view.clone().filter(|_| self.organizer.shown).map(|view| {
            div()
                .id("organizer-pane")
                .size_full()
                .min_w_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if this.active.take().is_some() {
                            cx.notify();
                        }
                    }),
                )
                .child(view)
        });
        let session_pane = organizer.or(session_pane);
        let content = match (session_pane, self.visible_doc()) {
            // El hueco del documento existe siempre, aunque esté escondido: si el chat cambiara
            // de sitio al abrir uno, se volvería a crear entero y la ventana parpadearía.
            (Some(s), _) => h_resizable("center-split")
                .with_state(&self.center_split)
                .with_handle_appearance(right_panel::quiet_handle())
                .child(
                    resizable_panel()
                        .size_range(px(right_panel::CHAT_MIN)..Pixels::MAX)
                        .child(motion::glide("chat-side", doc.key, hold, s)),
                )
                .child(
                    resizable_panel()
                        .size(px(doc.width))
                        .size_range(px(DOC_MIN)..px(doc.max))
                        .fixed()
                        .visible(doc.open),
                )
                .into_any_element(),
            // Sin chat al lado, el documento ocupa todo el centro.
            (None, Some(i)) => self.doc_pane(&self.tabs[i], cx),
            (None, None) => motion::glide(
                "empty-side",
                doc.key,
                motion::Hold::Column(0.),
                v_flex().size_full().child(div().flex_1().min_h_0().child(self.empty_state(cx))),
            )
            .into_any_element(),
        };
        v_flex()
            .size_full()
            .min_w_0()
            .when_some(self.follow_bar(cx), |d, bar| d.child(bar))
            .when(self.merge_approval_ready, |d| {
                d.child(
                    h_flex()
                        .px_3()
                        .py_2()
                        .gap_2()
                        .items_center()
                        .border_b_1()
                        .border_color(style::soft(style::good(), 0.5))
                        .bg(style::soft(style::good(), 0.1))
                        .text_xs()
                        .child(icons::ui("git-merge", px(14.), style::good()))
                        .child(
                            div()
                                .flex_1()
                                .text_color(style::text())
                                .child("Agent finished resolving conflicts. Review the diff and approve to finish merging."),
                        )
                        .child(
                            div()
                                .id("banner-complete-merge")
                                .px_2p5()
                                .py_1()
                                .rounded_md()
                                .font_weight(FontWeight::MEDIUM)
                                .cursor_pointer()
                                .bg(style::good())
                                .text_color(style::bg())
                                .child("Complete merge")
                                .on_click(cx.listener(|this, _, window, cx| this.complete_active_merge(window, cx))),
                        )
                        .child(
                            div()
                                .id("banner-dismiss")
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .text_color(style::muted())
                                .hover(|d| d.text_color(style::text()))
                                .child("Dismiss")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.merge_approval_ready = false;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(div().flex_1().min_h_0().relative().child(content).children(doc.card))
    }

    fn empty_state(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let launchers = self.available_harnesses(cx);
        let no_agents = launchers == [Harness::Shell];
        let shortcuts = if cfg!(target_os = "macos") {
            "⌘T new terminal · ⌘P quick open · ⌘⇧F search · ⌘W close tab · ⌘, settings"
        } else {
            "Ctrl+Shift+T new terminal · Ctrl+P quick open · Ctrl+Shift+F search · Ctrl+, settings"
        };
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_4()
            .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).when_some(style::display_font(), |d, f| d.font_family(f).text_3xl()).child(name))
            .child(div().text_sm().text_color(style::muted()).child(match &self.git.branch {
                Some(b) => format!("{} · branch {b}", tilde(&self.root)),
                None => tilde(&self.root),
            }))
            .child(h_flex().gap_2().mt_2().flex_wrap().justify_center().children(launchers.into_iter().map(|h| {
                h_flex()
                    .id(SharedString::from(format!("empty-{}", h.label())))
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(style::border())
                    .bg(style::panel())
                    .text_sm()
                    .cursor_pointer()
                    .hover(|d| d.bg(style::panel_hover()))
                    .child(harness_badge(h))
                    .child(h.label())
                    // Como "New session": chat o terminal según Settings → Agents.
                    .on_click(cx.listener(move |this, _, window, cx| this.launch(h, window, cx)))
            })).when(no_agents, |d| {
                d.child(
                    h_flex()
                        .id("empty-add-agent")
                        .gap_2()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .border_1()
                        .border_color(style::border())
                        .text_sm()
                        .text_color(style::muted())
                        .cursor_pointer()
                        .hover(|d| d.bg(style::panel_hover()).text_color(style::text()))
                        .child(icons::ui("plus", px(14.), style::muted()))
                        .child("Add an agent")
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::app::OpenSettings), cx))
                )
            }))
            .child(div().text_xs().text_color(style::faint()).child(shortcuts))
    }

    /// Right-panel tabs not hidden in Settings.
    fn pr_merge_method(&self, cx: &App) -> PrMergeMethod {
        match state::get(cx).settings.pr_merge_method.as_str() {
            "squash" => PrMergeMethod::Squash,
            "rebase" => PrMergeMethod::Rebase,
            _ => PrMergeMethod::Merge,
        }
    }

    fn open_all_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.repo.clone() else { return };
        let branch = self.git.branch.clone().unwrap_or_default();
        self.open_diff("Local changes".into(), format!("{branch} · uncommitted"), move || repo.diff_worktree(), window, cx);
    }

    fn changes_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.repo.is_none() {
            return panel_message("This folder is not a git repository.").into_any_element();
        }
        let conflicted: Vec<String> = self
            .git
            .changes
            .iter()
            .filter(|c| c.kind == kuaky_git::ChangeKind::Conflicted)
            .map(|c| c.path.clone())
            .collect();
        let has_conflicts = !conflicted.is_empty() || self.git.is_merging;
        div()
            .id("changes")
            .w_full()
            .child(
                v_flex()
                    .px_1p5()
                    .when(has_conflicts, |d| {
                        let files = conflicted.clone();
                        d.child(
                            v_flex()
                                .mb_2()
                                .p_2()
                                .gap_1p5()
                                .rounded_md()
                                .border_1()
                                .border_color(style::soft(style::bad(), 0.5))
                                .bg(style::soft(style::bad(), 0.08))
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .text_xs()
                                        .text_color(style::bad())
                                        .child(icons::ui("git-merge-conflict", px(13.), style::bad()))
                                        .child(if files.is_empty() {
                                            "Merge in progress".to_string()
                                        } else {
                                            format!("{} conflicted file(s)", files.len())
                                        }),
                                )
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .flex_wrap()
                                        .child(
                                            div()
                                                .id("open-conflict-resolver")
                                                .px_2()
                                                .py_0p5()
                                                .rounded_sm()
                                                .text_xs()
                                                .cursor_pointer()
                                                .bg(style::accent())
                                                .text_color(style::on_accent())
                                                .child("Resolve conflicts")
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.open_conflicts(files.clone(), window, cx);
                                                })),
                                        )
                                        .child(
                                            div()
                                                .id("changes-complete-merge")
                                                .px_2()
                                                .py_0p5()
                                                .rounded_sm()
                                                .text_xs()
                                                .cursor_pointer()
                                                .border_1()
                                                .border_color(style::soft(style::good(), 0.5))
                                                .text_color(style::good())
                                                .child("Complete merge")
                                                .on_click(cx.listener(|this, _, window, cx| this.complete_active_merge(window, cx))),
                                        )
                                        .child(
                                            div()
                                                .id("changes-abort-merge")
                                                .px_2()
                                                .py_0p5()
                                                .rounded_sm()
                                                .text_xs()
                                                .cursor_pointer()
                                                .text_color(style::muted())
                                                .hover(|d| d.text_color(style::bad()))
                                                .child("Abort")
                                                .on_click(cx.listener(|this, _, window, cx| this.abort_active_merge(window, cx))),
                                        ),
                                ),
                        )
                    })
                    .when(self.git.changes.is_empty(), |d| d.child(panel_message("No local changes.")))
                    .children(self.git.changes.iter().enumerate().map(|(i, c)| {
                        let change = c.clone();
                        let color: Hsla = match c.kind {
                            kuaky_git::ChangeKind::Untracked | kuaky_git::ChangeKind::Added => style::good().into(),
                            kuaky_git::ChangeKind::Deleted | kuaky_git::ChangeKind::Conflicted => style::bad().into(),
                            _ => style::warn().into(),
                        };
                        let (dir, file) = split_path(&c.path);
                        h_flex()
                            .id(("change", i))
                            .h(px(22.))
                            .gap_2()
                            .px_1p5()
                            .rounded_md()
                            .text_size(px(12.))
                            .cursor_pointer()
                            .hover(|d| d.bg(style::panel_hover()))
                            .child(div().w(px(13.)).flex_none().text_center().text_size(px(11.)).text_color(color).child(c.kind.letter()))
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(div().flex_none().child(file))
                                    .child(div().truncate().text_xs().text_color(style::faint()).child(dir)),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let Some(repo) = this.repo.clone() else { return };
                                let ch = change.clone();
                                this.open_diff(ch.path.clone(), "local change".into(), move || repo.diff_change(&ch), window, cx);
                            }))
                    })),
            )
            .into_any_element()
    }

    fn branches_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.repo.is_none() {
            return panel_message("This folder is not a git repository.").into_any_element();
        }
        let base = self.git.default_branch.clone();
        let worktrees = self.worktree_section(cx);
        div()
            .id("branches")
            .w_full()
            .child(
                v_flex()
                    .px_1p5()
                    .children(worktrees)
                    .when_some(base.clone(), |d, b| {
                        d.child(div().px_2().pb_1().text_xs().text_color(style::faint()).child(format!("click: diff against {b}")))
                    })
                    .children(self.git.branches.iter().enumerate().map(|(i, b)| {
                        let name = b.name.clone();
                        let checkout_name = b.name.clone();
                        let base = base.clone();
                        let is_base = base.as_deref() == Some(b.name.as_str());
                        h_flex()
                            .id(("branch", i))
                            .gap_2()
                            .px_1p5()
                            .py_0p5()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|d| d.bg(style::panel_hover()))
                            .child(
                                div()
                                    .w(px(8.))
                                    .text_xs()
                                    .text_color(style::text())
                                    .child(if b.current { "●" } else { "" }),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .text_size(px(12.))
                                            .child(div().truncate().child(b.name.clone()))
                                            .when(b.ahead > 0, |d| d.child(div().text_xs().text_color(style::good()).child(format!("↑{}", b.ahead))))
                                            .when(b.behind > 0, |d| d.child(div().text_xs().text_color(style::bad()).child(format!("↓{}", b.behind)))),
                                    )
                                    .child(div().text_size(px(11.)).text_color(style::faint()).truncate().child(format!(
                                        "{} · {}",
                                        ago_unix(b.updated),
                                        b.subject
                                    ))),
                            )
                            .when(!b.current, |d| {
                                let merge_branch = b.name.clone();
                                let wt_path = self
                                    .git
                                    .worktrees
                                    .iter()
                                    .find(|w| !w.main && w.branch.as_deref() == Some(b.name.as_str()))
                                    .map(|w| w.path.clone());
                                d.child(
                                    div()
                                        .id(("branch-merge", i))
                                        .flex_none()
                                        .p_1()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .hover(|d| d.bg(style::bg()))
                                        .tooltip(|window, cx| Tooltip::new("Merge, squash, or discard branch").build(window, cx))
                                        .child(icons::ui("git-merge", px(12.), style::muted()))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.open_merge_modal(merge_branch.clone(), wt_path.clone(), cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .id(("checkout", i))
                                        .flex_none()
                                        .px_1p5()
                                        .rounded_sm()
                                        .text_xs()
                                        .text_color(style::muted())
                                        .hover(|d| d.bg(style::bg()).text_color(style::text()))
                                        .child("switch")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.checkout(checkout_name.clone(), cx);
                                        })),
                                )
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let Some(repo) = this.repo.clone() else { return };
                                let head = name.clone();
                                let Some(base) = base.clone().filter(|_| !is_base) else { return };
                                let b2 = base.clone();
                                let h2 = head.clone();
                                this.open_diff(
                                    format!("{head} vs {base}"),
                                    format!("changes in {head} relative to {base}"),
                                    move || repo.diff_refs(&b2, &h2),
                                    window,
                                    cx,
                                );
                            }))
                    })),
            )
            .into_any_element()
    }

    fn graph_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.repo.is_none() {
            return panel_message("This folder is not a git repository.").into_any_element();
        }
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .px_2()
                    .py_1()
                    .justify_between()
                    .items_center()
                    .border_b_1()
                    .border_color(style::border())
                    .child(div().text_xs().text_color(style::faint()).child("click a commit to view diff"))
                    .child(
                        div()
                            .id("graph-refresh")
                            .p_1()
                            .rounded_sm()
                            .cursor_pointer()
                            .hover(|d| d.bg(style::panel_hover()))
                            .tooltip(|window, cx| Tooltip::new("Refresh graph").build(window, cx))
                            .child(icons::ui("refresh-cw", px(12.), style::muted()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.graph.update(cx, |g, cx| g.refresh(cx));
                            })),
                    ),
            )
            .child(div().flex_1().min_h_0().child(self.graph.clone()))
            .into_any_element()
    }

    fn merge_overlay(&self, modal: &MergeModal, at: Stage, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = modal.busy;
        let has_wt = modal.worktree.is_some();
        div()
            .id("merge-backdrop")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(style::soft(style::bg(), 0.55 * at.t))
            .on_click(cx.listener(|this, _, _, cx| {
                if !this.merge_modal.as_ref().is_some_and(|m| m.busy) {
                    this.merge_modal.close();
                    cx.notify();
                }
            }))
            .child(
                v_flex()
                    .id("merge-box")
                    .map(|d| at.rise(d))
                    .w(px(440.))
                    .p_4()
                    .gap_3()
                    .rounded_xl()
                    .border_1()
                    .border_color(style::border())
                    .bg(style::panel())
                    .shadow_lg()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(icons::ui("git-merge", px(16.), style::text()))
                                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("Merge or Discard")),
                            )
                            .child(
                                div()
                                    .id("merge-close")
                                    .p_0p5()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .hover(|d| d.bg(style::panel_hover()))
                                    .child(icons::ui("x", px(13.), style::muted()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.merge_modal.close();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .text_xs()
                            .text_color(style::muted())
                            .child(div().text_color(style::text()).font_weight(FontWeight::MEDIUM).child(modal.branch.clone()))
                            .child("→")
                            .child(div().text_color(style::text()).child(modal.base.clone())),
                    )
                    .child(
                        div().p_3().rounded_lg().bg(style::bg()).border_1().border_color(style::border()).child(match &modal.preview {
                            None => div().text_xs().text_color(style::muted()).child("Checking merge preview (git merge-tree)…").into_any_element(),
                            Some(Ok(MergePreview::Clean)) => h_flex()
                                .gap_2()
                                .items_center()
                                .text_xs()
                                .text_color(style::good())
                                .child(icons::ui("check", px(14.), style::good()))
                                .child("Clean ✓ — no merge conflicts detected.")
                                .into_any_element(),
                            Some(Ok(MergePreview::Conflicts(files))) => v_flex()
                                .gap_1p5()
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .text_xs()
                                        .text_color(style::bad())
                                        .child(icons::ui("git-merge-conflict", px(14.), style::bad()))
                                        .child(format!("Conflicts in {} file(s):", files.len())),
                                )
                                .children(files.iter().take(10).map(|f| {
                                    div()
                                        .pl_4()
                                        .text_xs()
                                        .font_family(style::mono_font())
                                        .text_color(style::muted())
                                        .truncate()
                                        .child(f.clone())
                                }))
                                .into_any_element(),
                            Some(Err(err)) => div().text_xs().text_color(style::bad()).child(err.clone()).into_any_element(),
                        }),
                    )
                    .when_some(modal.error.clone(), |d, e| {
                        d.child(div().text_xs().text_color(style::bad()).child(e))
                    })
                    .child(
                        h_flex()
                            .mt_1()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .id("modal-discard")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .text_xs()
                                    .cursor_pointer()
                                    .border_1()
                                    .border_color(style::soft(style::bad(), 0.45))
                                    .text_color(style::bad())
                                    .hover(|d| d.bg(style::soft(style::bad(), 0.12)))
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(if has_wt {
                                            "Delete worktree and force-delete branch"
                                        } else {
                                            "Force-delete branch"
                                        })
                                        .build(window, cx)
                                    })
                                    .child("Discard")
                                    .on_click(cx.listener(|this, _, _, cx| this.run_discard(cx))),
                            )
                            .child(div().flex_1())
                            .child(
                                div()
                                    .id("modal-squash")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .text_xs()
                                    .cursor_pointer()
                                    .border_1()
                                    .border_color(style::border())
                                    .text_color(style::text())
                                    .hover(|d| d.bg(style::panel_hover()))
                                    .child(if busy { "Working…" } else { "Squash" })
                                    .on_click(cx.listener(|this, _, window, cx| this.run_merge(MergeMethod::Squash, window, cx))),
                            )
                            .child(
                                div()
                                    .id("modal-merge")
                                    .px_3()
                                    .py_1()
                                    .rounded_md()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor_pointer()
                                    .bg(style::accent())
                                    .text_color(style::on_accent())
                                    .child(if busy { "Working…" } else { "Merge" })
                                    .on_click(cx.listener(|this, _, window, cx| this.run_merge(MergeMethod::Merge, window, cx))),
                            ),
                    ),
            )
    }

    fn rename_overlay(&self, modal: &RenameSession, at: Stage, cx: &mut Context<Self>) -> impl IntoElement {
        let selected_color = modal.color;
        div()
            .id("rename-backdrop")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(style::soft(style::bg(), 0.55 * at.t))
            .on_click(cx.listener(|this, _, window, cx| this.close_rename(window, cx)))
            .child(
                v_flex()
                    .id("rename-box")
                    .map(|d| at.rise(d))
                    .w(px(360.))
                    .p_4()
                    .gap_3()
                    .rounded_xl()
                    .border_1()
                    .border_color(style::border())
                    .bg(style::panel())
                    .shadow_lg()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                        if ev.keystroke.key == "escape" {
                            cx.stop_propagation();
                            this.close_rename(window, cx);
                        }
                    }))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("Rename session"))
                            .child(
                                div()
                                    .id("rename-close")
                                    .p_0p5()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .hover(|d| d.bg(style::panel_hover()))
                                    .child(icons::ui("x", px(13.), style::muted()))
                                    .on_click(cx.listener(|this, _, window, cx| this.close_rename(window, cx))),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .child(div().text_xs().text_color(style::muted()).child("Name"))
                            .child(Input::new(&modal.input)),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(div().text_xs().text_color(style::muted()).child("Color"))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .id("color-none")
                                            .px_2()
                                            .py_0p5()
                                            .rounded_md()
                                            .text_xs()
                                            .cursor_pointer()
                                            .border_1()
                                            .border_color(if selected_color.is_none() {
                                                style::text()
                                            } else {
                                                style::border()
                                            })
                                            .text_color(if selected_color.is_none() { style::text() } else { style::muted() })
                                            .child("Auto")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(m) = this.rename_modal.as_mut() {
                                                    m.color = None;
                                                    cx.notify();
                                                }
                                            })),
                                    )
                                    .children(SESSION_COLORS.iter().enumerate().map(|(ci, &(name, hex))| {
                                        let active = selected_color == Some(hex);
                                        let tip: SharedString = name.into();
                                        div()
                                            .id(("swatch", ci))
                                            .size(px(20.))
                                            .rounded_full()
                                            .cursor_pointer()
                                            .bg(style::lane(hex))
                                            .when(active, |d| d.border_2().border_color(style::text()))
                                            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(m) = this.rename_modal.as_mut() {
                                                    m.color = Some(hex);
                                                    cx.notify();
                                                }
                                            }))
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .mt_1()
                            .child(
                                div()
                                    .id("rename-cancel")
                                    .px_3()
                                    .py_1()
                                    .rounded_md()
                                    .text_xs()
                                    .cursor_pointer()
                                    .border_1()
                                    .border_color(style::border())
                                    .text_color(style::muted())
                                    .hover(|d| d.bg(style::panel_hover()).text_color(style::text()))
                                    .child("Cancel")
                                    .on_click(cx.listener(|this, _, window, cx| this.close_rename(window, cx))),
                            )
                            .child(
                                div()
                                    .id("rename-save")
                                    .px_3()
                                    .py_1()
                                    .rounded_md()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor_pointer()
                                    .bg(style::accent())
                                    .text_color(style::on_accent())
                                    .child("Save")
                                    .on_click(cx.listener(|this, _, window, cx| this.confirm_rename(window, cx))),
                            ),
                    ),
            )
    }
}

impl Render for ProjectView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_shown(cx);
        let rename = self.rename_modal.stage("rename", window, cx);
        let board = self.board.stage("board", window, cx);
        let merge = self.merge_modal.stage("merge", window, cx);
        let compare = self.compare_modal.stage("compare", window, cx);
        v_flex()
            .key_context("Project")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &NewTerminal, window, cx| this.open_terminal(Harness::Shell, window, cx)))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                if let Some(i) = this.active {
                    this.close_tab(i, window, cx);
                } else if this.organizer.shown {
                    this.hide_organizer(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| {
                if let Some(i) = this.active {
                    let n = this.tabs.len();
                    this.activate((i + 1) % n, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &PrevTab, window, cx| {
                if let Some(i) = this.active {
                    let n = this.tabs.len();
                    this.activate((i + n - 1) % n, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &QuickOpenFile, window, cx| this.toggle_quick_open(window, cx)))
            .on_action(cx.listener(|this, _: &SearchProject, window, cx| this.open_search(window, cx)))
            .on_action(cx.listener(|this, _: &OpenBrowser, window, cx| this.open_browser(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(cx.listener(|this, _: &ToggleRightColumn, _, cx| this.toggle_right_column(cx)))
            .size_full()
            .relative()
            .bg(style::bg())
            .child(
                div().flex_1().min_h_0().child(self.sides(window, cx)),
            )
            .when_some(self.quick_open.clone(), |d, qo| {
                d.child(
                    div()
                        .id("quick-open-overlay")
                        .absolute()
                        .inset_0()
                        .flex()
                        .justify_center()
                        .pt(px(72.))
                        .bg(style::soft(style::bg(), 0.55))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.quick_open = None;
                            cx.notify();
                        }))
                        .child(div().id("quick-open-box").on_click(|_, _, cx| cx.stop_propagation()).child(qo)),
                )
            })
            .children(self.rename_modal.seen().map(|m| self.rename_overlay(m, rename, cx)))
            .children(self.board.seen().map(|b| self.board_overlay(b, board, cx)))
            .children(self.merge_modal.seen().map(|m| self.merge_overlay(m, merge, cx)))
            .children(self.compare_modal.seen().map(|m| self.compare_overlay(m, compare, cx)))
            // Un diálogo que va saliendo ya no recibe clics.
            .children([rename, board, merge, compare].into_iter().find_map(Stage::shield))
            // Algo flota sobre el centro: el lienzo (ventana nativa) se esconde para no taparlo.
            // Los menús lo piden ellos (`Menu::over_web`).
            .when(
                self.quick_open.is_some()
                    || [rename, board, merge, compare].iter().any(|dialog| dialog.shown()),
                |d| {
                    crate::webview::cover();
                    d
                },
            )
    }
}

// ── helpers ──────────────────────────────────────────────────────────────

/// Filtro por fecha de última actividad (usado en la lista de sesiones y en la lista de PRs).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) enum DateFilter {
    #[default]
    All,
    Today,
    Yesterday,
    ThisWeek,
    /// Un día concreto (`YYYY-MM-DD`) de los últimos 14 días.
    Day(String),
    /// Última actividad anterior a hoy.
    NoActivityToday,
}

impl DateFilter {
    pub(crate) fn label(&self) -> String {
        match self {
            DateFilter::All => "All".into(),
            DateFilter::Today => "Today".into(),
            DateFilter::Yesterday => "Yesterday".into(),
            DateFilter::ThisWeek => "This week".into(),
            DateFilter::NoActivityToday => "No activity today".into(),
            DateFilter::Day(ymd) => ymd
                .parse::<jiff::civil::Date>()
                .map(|d| d.strftime("%b %d").to_string())
                .unwrap_or_else(|_| ymd.clone()),
        }
    }

    pub(crate) fn to_key(&self) -> String {
        match self {
            DateFilter::All => String::new(),
            DateFilter::Today => "today".into(),
            DateFilter::Yesterday => "yesterday".into(),
            DateFilter::ThisWeek => "week".into(),
            DateFilter::NoActivityToday => "inactive_today".into(),
            DateFilter::Day(ymd) => format!("day:{ymd}"),
        }
    }

    pub(crate) fn from_key(key: &str) -> Self {
        match key {
            "today" => DateFilter::Today,
            "yesterday" => DateFilter::Yesterday,
            "week" => DateFilter::ThisWeek,
            "inactive_today" => DateFilter::NoActivityToday,
            s if s.starts_with("day:") && s.len() > 4 => DateFilter::Day(s[4..].to_string()),
            _ => DateFilter::All,
        }
    }

    pub(crate) fn matches_date(&self, date: jiff::civil::Date, today: jiff::civil::Date) -> bool {
        match self {
            DateFilter::All => true,
            DateFilter::Today => date == today,
            DateFilter::Yesterday => today.yesterday().is_ok_and(|y| date == y),
            DateFilter::ThisWeek => {
                let start = today.checked_sub(jiff::Span::new().days(6)).unwrap_or(today);
                date >= start && date <= today
            }
            DateFilter::Day(ymd) => date.to_string() == *ymd,
            DateFilter::NoActivityToday => date < today,
        }
    }

    pub(crate) fn matches(&self, ts: jiff::Timestamp, today: jiff::civil::Date, tz: &jiff::tz::TimeZone) -> bool {
        if *self == DateFilter::All {
            return true;
        }
        self.matches_date(ts.to_zoned(tz.clone()).date(), today)
    }

    /// Lista de los últimos 14 días como `(YYYY-MM-DD, etiqueta legible)`.
    pub(crate) fn last_14_days(today: jiff::civil::Date) -> Vec<(String, String)> {
        (0..14)
            .filter_map(|offset| {
                let d = today.checked_sub(jiff::Span::new().days(offset)).ok()?;
                let ymd = d.to_string();
                let label = match offset {
                    0 => format!("Today · {}", d.strftime("%b %d")),
                    1 => format!("Yesterday · {}", d.strftime("%b %d")),
                    _ => d.strftime("%a, %b %d").to_string(),
                };
                Some((ymd, label))
            })
            .collect()
    }
}

/// Estado visual de una sesión en la barra izquierda (solo 3 estados llevan color o movimiento).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SessionBadge {
    /// Pide permiso o pregunta: rojo con pulso lento.
    NeedsYou,
    /// Terminó un turno y el usuario aún no la abre: verde.
    Done,
    /// Trabajando: spinner pequeño girando.
    Working,
    /// Todo lo demás (quieta ya vista, conectando, cerrada): gris.
    Idle,
}

impl SessionBadge {
    fn dot_color(self) -> Hsla {
        match self {
            SessionBadge::NeedsYou => style::accent().into(),
            SessionBadge::Done => style::good().into(),
            SessionBadge::Working => style::muted().into(),
            SessionBadge::Idle => style::faint().into(),
        }
    }
}

fn terminal_status(t: &TerminalView, now: Instant, unseen_done: bool) -> (&'static str, SessionBadge) {
    if !t.exited {
        if let Some(state) = &t.agent_state {
            let badge = match state {
                AgentState::Working => SessionBadge::Working,
                AgentState::NeedsYou(_) => SessionBadge::NeedsYou,
                AgentState::Done => {
                    if unseen_done {
                        SessionBadge::Done
                    } else {
                        SessionBadge::Idle
                    }
                }
                AgentState::Ended => SessionBadge::Idle,
            };
            return (state.label(), badge);
        }
    }
    if t.exited {
        ("exited", SessionBadge::Idle)
    } else if t.last_output.is_some_and(|o| now.duration_since(o) < Duration::from_secs(2)) {
        ("working", SessionBadge::Working)
    } else if unseen_done {
        ("idle", SessionBadge::Done)
    } else {
        ("idle", SessionBadge::Idle)
    }
}

/// Lo menos que mide el lado del documento.
const DOC_MIN: f32 = 280.;

/// El contenido de una pestaña, con su propia identidad. Se cambia de una a otra sin
/// fundido: empezar desde transparente se ve como un parpadeo en cada clic.
fn tab_in(tab: &Tab, content: Div) -> Stateful<Div> {
    content.id(("tab-in", tab.id))
}

/// Cómo va una sesión: mano con pulso si te espera, spinner si trabaja, palomita
/// verde si terminó y no la has visto, nada en el resto.
fn status_mark(tab_id: usize, state: SessionBadge, failed: bool) -> Option<AnyElement> {
    if failed {
        return Some(icons::ui("triangle-alert", px(13.), style::bad()).into_any_element());
    }
    Some(match state {
        SessionBadge::Working => {
            crate::motion::spinner(SharedString::from(format!("session-spin-{tab_id}")), style::text(), px(12.)).into_any_element()
        }
        SessionBadge::NeedsYou => {
            let anim = Animation::new(Duration::from_millis(1800))
                .repeat_synced()
                .with_max_fps(crate::motion::LOOP_FPS);
            div()
                .child(icons::ui("hand", px(13.), style::accent()))
                .with_animation(SharedString::from(format!("mark-pulse-{tab_id}")), anim, |d, t| {
                    // Pulso lento entre 0.35 y 1.0 de opacidad.
                    let o = 0.35 + 0.65 * (0.5 + 0.5 * (t * 2. * std::f32::consts::PI).cos());
                    d.opacity(o)
                })
                .into_any_element()
        }
        SessionBadge::Done => crate::motion::fade_in(
            div().child(icons::ui("check", px(13.), style::good())),
            SharedString::from(format!("mark-done-{tab_id}")),
            crate::motion::NORMAL,
        )
        .into_any_element(),
        SessionBadge::Idle => return None,
    })
}

fn chat_status(c: &ChatView, unseen_done: bool) -> (&'static str, SessionBadge) {
    if c.is_waiting_permission() {
        return ("needs permission", SessionBadge::NeedsYou);
    }
    match &c.status {
        ChatStatus::Connecting => ("connecting", SessionBadge::Idle),
        ChatStatus::Ready => (
            "your turn",
            if unseen_done { SessionBadge::Done } else { SessionBadge::Idle },
        ),
        ChatStatus::Running => ("working", SessionBadge::Working),
        ChatStatus::Error(_) => ("error", SessionBadge::Idle),
        ChatStatus::Exited => ("exited", SessionBadge::Idle),
    }
}

/// Background macOS system notification.
fn system_notification(title: &str, message: &str) {
    #[cfg(target_os = "macos")]
    {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!("display notification \"{}\" with title \"kuaky\" subtitle \"{}\"", esc(message), esc(title));
        std::thread::spawn(move || {
            let _ = std::process::Command::new("osascript").args(["-e", &script]).output();
        });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (title, message);
}


/// Destino de una acción elegida en `agent_menu_for`.
#[derive(Clone)]
enum AgentMenuTarget {
    NewSession,
    Line(String),
    Pr(u64),
}

/// Agent logo, or Lucide terminal icon for plain shell.
pub(crate) fn harness_badge(h: Harness) -> AnyElement {
    small_badge(h, px(18.))
}

/// El mismo logo a otro tamaño (en la lista de sesiones va pequeño).
pub(crate) fn small_badge(h: Harness, size: Pixels) -> AnyElement {
    match h.agent() {
        Some(agent) => icons::logo(icons::agent(agent), size).into_any_element(),
        None if size < px(16.) => icons::ui("terminal", size, style::muted()).into_any_element(),
        None => div()
            .size(px(18.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .bg(style::soft(style::muted(), 0.16))
            .child(icons::ui("terminal", px(12.), style::muted()))
            .into_any_element(),
    }
}

fn panel_message(text: impl Into<SharedString>) -> impl IntoElement {
    div().p_3().text_xs().text_color(style::muted()).child(text.into())
}

fn split_path(path: &str) -> (String, String) {
    match path.rsplit_once('/') {
        Some((dir, file)) => (dir.to_string(), file.to_string()),
        None => (String::new(), path.to_string()),
    }
}

/// Saved sessions plus the agent's own recent conversations in this folder
/// that kuaky does not already know, so they can be resumed.
fn with_agent_history(mut sessions: Vec<SavedSession>, root: &Path) -> Vec<SavedSession> {
    const MAX_FROM_HISTORY: usize = 6;
    let known: Vec<String> = sessions.iter().filter_map(|s| s.conversation.clone()).collect();
    let extra = crate::agent_history::agy_conversations(root)
        .into_iter()
        .filter(|c| !known.contains(&c.id))
        .take(MAX_FROM_HISTORY)
        .map(|c| SavedSession {
            uid: None,
            harness: Harness::Antigravity.key().to_string(),
            cwd: root.to_string_lossy().into_owned(),
            worktree: None,
            works_in: None,
            custom_name: Some(c.title),
            custom_color: None,
            conversation: Some(c.id),
            chat: false,
            open: false,
            from_history: true,
            updated: c.updated,
        });
    sessions.extend(extra);
    sessions
}

fn ago(ts: jiff::Timestamp) -> String {
    ago_unix(ts.as_second())
}

fn ago_unix(secs: i64) -> String {
    let now = jiff::Timestamp::now().as_second();
    match (now - secs).max(0) {
        s if s < 60 => "just now".into(),
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 86_400 => format!("{} h ago", s / 3600),
        s => format!("{} d ago", s / 86_400),
    }
}

/// Agent sessions whose working directory is inside `root`, newest first.
fn activity_for(root: &Path, events: &[UsageEvent]) -> Vec<ActivityRow> {
    let mut by_session: HashMap<(Agent, Arc<str>), ActivityRow> = HashMap::new();
    for e in events {
        let Some(p) = &e.project else { continue };
        if !Path::new(&**p).starts_with(root) {
            continue;
        }
        let row = by_session.entry((e.agent, e.session.clone())).or_insert_with(|| ActivityRow {
            agent: e.agent,
            model: e.model.clone(),
            last: e.ts,
            turns: 0,
            tokens: 0,
        });
        row.turns += 1;
        row.tokens += e.input_total() + e.output;
        if e.ts >= row.last {
            row.last = e.ts;
            row.model = e.model.clone();
        }
    }
    let mut rows: Vec<ActivityRow> = by_session.into_values().collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.last));
    rows
}

/// Respuestas y tokens de hoy agrupados por agente (en la zona horaria local).
fn today_usage_by_agent(events: &[UsageEvent]) -> HashMap<Agent, (u64, u64)> {
    let tz = jiff::tz::TimeZone::system();
    let today = jiff::Zoned::now().date();
    let mut out: HashMap<Agent, (u64, u64)> = HashMap::new();
    for e in events {
        if e.ts.to_zoned(tz.clone()).date() != today {
            continue;
        }
        let entry = out.entry(e.agent).or_default();
        entry.0 += 1;
        entry.1 += e.input_total() + e.output;
    }
    out
}

/// Fold/unfold button for the left sidebar.
pub(crate) fn sidebar_toggle(collapsed: bool) -> Stateful<Div> {
    let tip = if cfg!(target_os = "macos") {
        if collapsed { "Show sidebar (⌘B)" } else { "Hide sidebar (⌘B)" }
    } else if collapsed {
        "Show sidebar (Ctrl+B)"
    } else {
        "Hide sidebar (Ctrl+B)"
    };
    div()
        .id(if collapsed { "sidebar-expand" } else { "sidebar-collapse" })
        .flex_none()
        .p_1()
        .rounded_md()
        .cursor_pointer()
        .hover(|d| d.bg(style::panel_hover()))
        .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
        .child(icons::ui(if collapsed { "panel-left-open" } else { "panel-left-close" }, px(15.), style::muted()))
}

#[cfg(test)]
mod tests {
    use super::DateFilter;

    #[test]
    fn date_filter_matches_and_roundtrips() {
        let today = jiff::civil::date(2026, 11, 26);
        let yesterday = jiff::civil::date(2026, 11, 25);
        let four_days_ago = jiff::civil::date(2026, 11, 22);
        let two_weeks_ago = jiff::civil::date(2026, 11, 12);

        assert!(DateFilter::Today.matches_date(today, today));
        assert!(!DateFilter::Today.matches_date(yesterday, today));
        assert!(DateFilter::Yesterday.matches_date(yesterday, today));
        assert!(!DateFilter::Yesterday.matches_date(today, today));
        assert!(DateFilter::ThisWeek.matches_date(four_days_ago, today));
        assert!(!DateFilter::ThisWeek.matches_date(two_weeks_ago, today));
        assert!(DateFilter::NoActivityToday.matches_date(yesterday, today));
        assert!(!DateFilter::NoActivityToday.matches_date(today, today));
        assert!(DateFilter::Day("2026-11-22".into()).matches_date(four_days_ago, today));

        let days = DateFilter::last_14_days(today);
        assert_eq!(days.len(), 14);
        assert_eq!(days[0].0, "2026-11-26");
        assert_eq!(days[13].0, "2026-11-13");

        for f in [
            DateFilter::All,
            DateFilter::Today,
            DateFilter::Yesterday,
            DateFilter::ThisWeek,
            DateFilter::Day("2026-11-22".into()),
            DateFilter::NoActivityToday,
        ] {
            assert_eq!(DateFilter::from_key(&f.to_key()), f);
        }
    }
}
