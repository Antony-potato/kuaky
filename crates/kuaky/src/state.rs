//! Persistent application state: recent projects, panel sizes, settings,
//! and per-project open files and agent sessions.
//!
//! Stored in `<config>/kuaky/state.json` (on macOS,
//! `~/Library/Application Support/kuaky/state.json`).

use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
};

const MAX_RECENT: usize = 20;

fn default_true() -> bool {
    true
}

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct State {
    #[serde(default)]
    pub recent: Vec<RecentProject>,
    #[serde(default)]
    pub projects: HashMap<String, ProjectState>,
    #[serde(default)]
    pub left_width: Option<f32>,
    #[serde(default)]
    pub right_width: Option<f32>,
    /// Lo abierto en la columna derecha: una sección y, aparte, las terminales.
    #[serde(default)]
    pub right_open: Option<Vec<String>>,
    /// Columna derecha oculta.
    #[serde(default)]
    pub right_hidden: bool,
    /// Columna derecha plegada a una tira de íconos (`None` = todavía no se ha elegido).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_folded: Option<bool>,
    #[serde(default)]
    pub settings: Settings,
    /// Project open when kuaky was closed; reopened on launch (`None` = Home).
    #[serde(default)]
    pub last_open: Option<String>,
    /// Projects open as tabs when kuaky was closed (in tab order).
    #[serde(default)]
    pub open: Vec<String>,
    /// Left sidebar folded into a thin rail.
    #[serde(default)]
    pub left_collapsed: bool,
    /// Ya pasó por la bienvenida, o la saltó.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub welcomed: bool,
}

impl State {
    /// Nadie ha usado kuaky en esta computadora: toca la bienvenida. Quien actualiza desde una
    /// versión que no la tenía ya abrió algún proyecto, y no la ve.
    pub fn is_first_run(&self) -> bool {
        !self.welcomed && self.recent.is_empty() && self.open.is_empty() && self.last_open.is_none() && self.projects.is_empty()
    }
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
pub struct Settings {
    /// Per-agent configuration keyed by harness key (`claude`, `codex`, `agy`, `gemini`, `opencode`).
    #[serde(default)]
    pub agents: HashMap<String, AgentConfig>,
    /// Custom base directory for git worktrees (defaults to `~/.kuaky/worktrees`).
    #[serde(default)]
    pub worktrees_dir: String,
    /// Right-column sections the user removed (`files`, `changes`, `branches`, `prs`, `graph`…).
    #[serde(default)]
    pub hidden_panels: Vec<String>,
    /// How the single "Merge" button merges PRs: `merge`, `squash` or `rebase`.
    #[serde(default)]
    pub pr_merge_method: String,
    /// Last choices in the chat box per agent (model, mode, effort, toggles),
    /// applied to every new chat session: agent label → option id → value.
    #[serde(default)]
    pub chat_prefs: HashMap<String, HashMap<String, String>>,
    /// Tema de la interfaz (como Zed: modo + un tema claro y uno oscuro).
    #[serde(default)]
    pub theme: ThemeSettings,
    /// Sesiones que un agente puede tener abiertas a la vez con `open_session`,
    /// aparte de la principal. `None` = [`DEFAULT_SESSION_LIMIT`]; `Some(0)` = sin límite.
    #[serde(default)]
    pub session_limit: Option<u32>,
    /// Agente que se eligió para el organizador (clave del agente).
    #[serde(default)]
    pub organizer_agent: String,
    /// Sin el pato debajo de la columna derecha.
    #[serde(default)]
    pub hide_mascot: bool,
    /// Ícono en el Dock (clave de `app_icon::ALL`); vacío = el oficial.
    #[serde(default)]
    pub app_icon: String,
    /// No seguir solo cuando se renueva el límite del plan.
    #[serde(default)]
    pub no_auto_continue: bool,
    /// Modelos que ofreció cada agente la última vez: clave del agente → (valor, nombre).
    #[serde(default)]
    pub known_models: HashMap<String, Vec<(String, String)>>,
}

pub const DEFAULT_SESSION_LIMIT: u32 = 3;

/// `mode`: `system` (por defecto, sigue al sistema operativo), `light` o `dark`.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
pub struct ThemeSettings {
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub dark: String,
    #[serde(default)]
    pub light: String,
}

impl ThemeSettings {
    pub fn dark_or_default(&self) -> &str {
        if self.dark.is_empty() { crate::theme::DEFAULT_DARK } else { &self.dark }
    }

    pub fn light_or_default(&self) -> &str {
        if self.light.is_empty() { crate::theme::DEFAULT_LIGHT } else { &self.light }
    }
}

impl Settings {
    /// Tope de sesiones abiertas desde una conversación (`None` = sin límite).
    pub fn session_limit(&self) -> Option<usize> {
        match self.session_limit.unwrap_or(DEFAULT_SESSION_LIMIT) {
            0 => None,
            n => Some(n as usize),
        }
    }

    pub fn agent(&self, key: &str) -> AgentConfig {
        self.agents.get(key).cloned().unwrap_or_default()
    }

    pub fn is_visible(&self, key: &str) -> bool {
        self.agents.get(key).map(|a| a.visible).unwrap_or(true)
    }

    pub fn resolved_worktrees_dir(&self) -> Option<PathBuf> {
        let raw = self.worktrees_dir.trim();
        if raw.is_empty() {
            return None;
        }
        if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\").filter(|_| cfg!(windows))) {
            if let Some(home) = dirs::home_dir() {
                return Some(home.join(rest));
            }
        }
        Some(PathBuf::from(raw))
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct AgentConfig {
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default)]
    pub binary_path: String,
    #[serde(default)]
    pub extra_args: String,
    /// How "New session" opens this agent: `chat` (default) or `terminal`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub open_as: String,
    /// Where it works: this folder (default) or `worktree` (a new branch in its own copy).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub workspace: String,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self { visible: true, binary_path: String::new(), extra_args: String::new(), open_as: String::new(), workspace: String::new() }
    }
}

impl AgentConfig {
    pub fn as_chat(&self) -> bool {
        self.open_as != "terminal"
    }

    pub fn in_worktree(&self) -> bool {
        self.workspace == "worktree"
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct RecentProject {
    pub path: String,
    /// Last opened (Unix seconds).
    pub opened: i64,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
pub struct ProjectState {
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub sessions: Vec<SavedSession>,
    /// Sessions (kuaky uid) whose subagent list was left unfolded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subagents_open: Vec<String>,
    /// Líneas (id) con sus sub-líneas plegadas en la barra izquierda.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collapsed_lines: Vec<String>,
    /// Líneas (id) y sesiones (uid) desplegadas a mano en la barra izquierda.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unfolded: Vec<String>,
    /// Líneas (id) fijadas arriba en la barra izquierda.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pinned_lines: Vec<String>,
    /// Workflows de Actions fijados (su ruta en el repo).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pinned_workflows: Vec<String>,
    /// Filtro de actividad activo en la lista de sesiones (`""` = All).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub session_filter: String,
    /// Barra izquierda agrupada por estado (por defecto, un árbol por objetivo).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub group_by_status: bool,
    /// Sesiones (uid) pospuestas → hora Unix a la que vuelven.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub snoozed: BTreeMap<String, i64>,
    /// Sesiones (uid) dadas por terminadas → cuándo.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settled: BTreeMap<String, i64>,
    /// PRs vigilados: número → quién recibe los avisos y qué se avisó ya.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub watched_prs: BTreeMap<u64, crate::project::WatchedPr>,
    /// Comparaciones de modelos hechas en este proyecto.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comparisons: Vec<crate::project::Comparison>,
    /// Pestaña del lienzo abierta, con el artefacto que mostraba ("" si ninguno).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<String>,
    /// Pestaña del navegador abierta, con su dirección ("" si ninguna).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser: Option<String>,
    /// Conversación con el organizador.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organizer: Option<SavedSession>,
    /// Secciones propias de la barra izquierda. `None`: nunca se tocaron, va la de ejemplo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sections: Option<Vec<CustomSection>>,
}

/// Sección de la barra izquierda que hizo el usuario, con sus chats.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
pub struct CustomSection {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub folded: bool,
    /// Agente del último chat que se empezó en ella (clave del agente).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub agent: String,
    /// Sesiones (uid) que se pusieron en ella.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sessions: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct SavedSession {
    /// Harness key (`claude`, `codex`, `shell`…).
    pub harness: String,
    pub cwd: String,
    #[serde(default)]
    pub worktree: Option<String>,
    /// Carpeta a la que se cambió el agente, si no es `cwd`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub works_in: Option<String>,
    #[serde(default)]
    pub custom_name: Option<String>,
    #[serde(default)]
    pub custom_color: Option<u32>,
    /// kuaky's session ID (links the session to its metro line).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid: Option<String>,
    /// The agent's own conversation ID, to resume exactly this conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    /// Opened as kuaky's own chat (ACP) instead of a terminal.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub chat: bool,
    /// It was open when kuaky closed: reopened automatically on launch.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
    /// Listed from the agent's own history (not saved by kuaky).
    #[serde(skip)]
    pub from_history: bool,
    /// Last activity, for history entries.
    #[serde(skip)]
    pub updated: Option<jiff::Timestamp>,
}

struct Persisted(State);
impl Global for Persisted {}

static WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static PENDING_WRITE: std::sync::Mutex<Option<(PathBuf, String)>> = std::sync::Mutex::new(None);

fn write_atomic(path: &std::path::Path, json: &str) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, json).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

fn flush_pending() {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let next = PENDING_WRITE.lock().unwrap_or_else(|e| e.into_inner()).take();
        let Some((path, json)) = next else { break };
        write_atomic(&path, &json);
    }
}

fn path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("kuaky").join("state.json"))
}

/// Hasta la 0.2.7, en Windows las carpetas se guardaban como `\\?\C:\x`. Sin esto, los
/// proyectos de antes saldrían otra vez como nuevos, sin sus sesiones.
fn plain_paths(json: String, windows: bool) -> String {
    const VERBATIM: &str = r"\\\\?\\";
    if !windows || !json.contains(VERBATIM) {
        return json;
    }
    // `\\?\UNC\servidor` no tiene una forma corta que sirva igual: se queda.
    json.replace(r"\\\\?\\UNC", "\0").replace(VERBATIM, "").replace('\0', r"\\\\?\\UNC")
}

pub fn init(cx: &mut App) {
    let state = path()
        .and_then(|p| match std::fs::read_to_string(&p) {
            Ok(s) => match serde_json::from_str(&plain_paths(s, cfg!(windows))) {
                Ok(state) => Some(state),
                Err(err) => {
                    tracing::warn!(path = %p.display(), %err, "failed to parse state.json; starting with default state");
                    None
                }
            },
            Err(_) => None,
        })
        .unwrap_or_default();
    cx.set_global(Persisted(state));
}

pub fn get(cx: &App) -> &State {
    &cx.global::<Persisted>().0
}

/// Mutates state and writes it atomically to disk.
pub fn update(cx: &mut App, f: impl FnOnce(&mut State)) {
    let state = &mut cx.global_mut::<Persisted>().0;
    let before = serde_json::to_string(state).ok();
    f(state);
    let Ok(json) = serde_json::to_string_pretty(state) else { return };
    if before.as_deref() == serde_json::to_string(state).ok().as_deref() {
        return;
    }
    let Some(path) = path() else { return };
    *PENDING_WRITE.lock().unwrap_or_else(|e| e.into_inner()) = Some((path, json));
    cx.background_executor().spawn(async move { flush_pending() }).detach();
}

pub fn touch_recent(state: &mut State, project: &str) {
    state.recent.retain(|r| r.path != project);
    state.recent.insert(0, RecentProject { path: project.to_string(), opened: jiff::Timestamp::now().as_second() });
    state.recent.truncate(MAX_RECENT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_saved_by_older_windows_versions_are_found() {
        let mut old = State { open: vec![r"\\?\C:\p\app".into(), r"\\?\UNC\nas\app".into()], ..Default::default() };
        old.projects.insert(r"\\?\C:\p\app".into(), ProjectState::default());
        let json = serde_json::to_string_pretty(&old).unwrap();
        let now: State = serde_json::from_str(&plain_paths(json.clone(), true)).unwrap();
        assert_eq!(now.open, [r"C:\p\app", r"\\?\UNC\nas\app"]);
        assert!(now.projects.contains_key(r"C:\p\app"));
        assert_eq!(plain_paths(json.clone(), false), json);
    }

    #[test]
    fn only_a_brand_new_user_is_welcomed() {
        assert!(State::default().is_first_run());
        let mut old: State = serde_json::from_str(r#"{"recent": [{"path": "/p/app", "opened": 1}]}"#).unwrap();
        assert!(!old.is_first_run(), "actualizó desde una versión sin bienvenida");
        old = State { welcomed: true, ..Default::default() };
        let again: State = serde_json::from_str(&serde_json::to_string(&old).unwrap()).unwrap();
        assert!(!again.is_first_run(), "la saltó: no vuelve a salir");
    }

    #[test]
    fn concurrent_flushes_preserve_latest_valid_state() {
        let dir = std::env::temp_dir().join(format!("kuaky-state-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("state.json");

        let mut handles = Vec::new();
        for i in 0..32u32 {
            let mut st = State::default();
            st.left_width = Some(i as f32);
            let json = serde_json::to_string_pretty(&st).unwrap();
            *PENDING_WRITE.lock().unwrap() = Some((file.clone(), json));
            handles.push(std::thread::spawn(flush_pending));
        }
        for h in handles {
            h.join().unwrap();
        }
        let content = std::fs::read_to_string(&file).unwrap();
        let parsed: State = serde_json::from_str(&content).expect("state.json must stay valid JSON");
        assert_eq!(parsed.left_width, Some(31.0), "latest snapshot must win");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
