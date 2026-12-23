//! Mapa de metro: cada **línea** es un objetivo (plan, feature, bug o tarea);
//! sus **estaciones** son los pasos; las sesiones de agentes son los trenes.
//!
//! Las estaciones se crean solas mientras se habla con el agente:
//! - prompts del usuario (hooks de Claude Code);
//! - título de la terminal (resumen que pone el agente);
//! - lista de tareas del agente (`agent_tasks`);
//! - hitos de git (commits en la rama, PR, merge).
//!
//! Se guarda por proyecto en `<config>/kuaky/lines/<proyecto>.json`.

use crate::agent_tasks::{AgentTask, TaskStatus};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum LineKind {
    Plan,
    Feature,
    Bug,
    #[default]
    Task,
}

impl LineKind {
    pub const ALL: [LineKind; 4] = [LineKind::Plan, LineKind::Feature, LineKind::Bug, LineKind::Task];

    pub fn label(self) -> &'static str {
        match self {
            LineKind::Plan => "Plan",
            LineKind::Feature => "Feature",
            LineKind::Bug => "Bug",
            LineKind::Task => "Task",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum StationState {
    Done,
    Active,
    Pending,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum StationSource {
    Prompt,
    Title,
    Todo,
    Git,
    Manual,
    Connection,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Station {
    pub id: u64,
    pub title: String,
    /// Texto completo (p. ej. el prompt) cuando `title` es un resumen.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    pub state: StationState,
    pub source: StationSource,
    /// Sesión que la creó o la está recorriendo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    pub at: Timestamp,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LineSession {
    /// Identificador estable de la sesión en kuaky (`SavedSession::uid`).
    pub uid: String,
    pub harness: String,
    #[serde(default)]
    pub conversation: Option<String>,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub label: String,
    pub last_active: Timestamp,
    /// Sesión de chat propio (ACP) en vez de terminal.
    #[serde(default)]
    pub chat: bool,
    /// Tipo de conexión si llegó a revisar/probar lo de otra sesión.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Sesión (uid) que la abrió con las herramientas de kuaky (`open_session`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_by: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Line {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: LineKind,
    pub color: u32,
    /// Línea padre (sub-línea de un plan).
    #[serde(default)]
    pub parent: Option<String>,
    /// Rama propia (worktree) si la tiene.
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub stations: Vec<Station>,
    #[serde(default)]
    pub sessions: Vec<LineSession>,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub merged: bool,
    /// El nombre lo puso el usuario: no se cambia solo.
    #[serde(default)]
    pub named: bool,
    /// El nombre ya viene del título que puso el agente: no se cambia con títulos nuevos.
    #[serde(default)]
    pub titled: bool,
    pub created: Timestamp,
    pub updated: Timestamp,
    #[serde(default)]
    next_station: u64,
}

pub const PALETTE: [u32; 8] = [0x2dd4bf, 0xa78bfa, 0xfb923c, 0x60a5fa, 0xf472b6, 0xa3e635, 0xfacc15, 0xf87171];

impl Line {
    fn station_mut(&mut self, id: u64) -> Option<&mut Station> {
        self.stations.iter_mut().find(|s| s.id == id)
    }

    fn push(&mut self, title: String, detail: String, state: StationState, source: StationSource, session: Option<String>, now: Timestamp) -> u64 {
        self.next_station += 1;
        let id = self.next_station;
        self.stations.push(Station { id, title, detail, state, source, session, at: now });
        self.updated = now;
        id
    }

    /// Estación en curso de una sesión (prompt o título).
    fn active_of(&self, session: &str) -> Option<u64> {
        self.stations
            .iter()
            .rev()
            .find(|s| {
                s.session.as_deref() == Some(session)
                    && s.state == StationState::Active
                    && matches!(s.source, StationSource::Prompt | StationSource::Title)
            })
            .map(|s| s.id)
    }

    pub fn done_count(&self) -> usize {
        self.stations.iter().filter(|s| s.state == StationState::Done).count()
    }

    pub fn is_finished(&self) -> bool {
        self.merged || (self.archived && !self.stations.iter().any(|s| s.state == StationState::Active))
    }

    /// Lo último hecho y lo siguiente pendiente, para "¿En qué me quedé?".
    pub fn last_done(&self) -> Option<&Station> {
        self.stations.iter().filter(|s| s.state == StationState::Done).max_by_key(|s| s.at)
    }

    pub fn next_pending(&self) -> Option<&Station> {
        self.stations.iter().find(|s| s.state == StationState::Pending)
    }

    pub fn current(&self) -> Option<&Station> {
        self.stations.iter().rev().find(|s| s.state == StationState::Active)
    }

    /// Nota de relevo para una sesión nueva en esta línea (se deja escrita, no se envía).
    pub fn relay_note(&self) -> String {
        let mut out = format!("Context from kuaky — goal: {} ({}).", self.name, self.kind.label().to_lowercase());
        if let Some(branch) = &self.branch {
            out.push_str(&format!(" Branch: {branch}."));
        }
        let done: Vec<&str> = self.stations.iter().filter(|s| s.state == StationState::Done).map(|s| s.title.as_str()).collect();
        if !done.is_empty() {
            let tail = &done[done.len().saturating_sub(6)..];
            out.push_str(&format!(" Done so far: {}.", tail.join("; ")));
        }
        let pending: Vec<&str> =
            self.stations.iter().filter(|s| s.state != StationState::Done).map(|s| s.title.as_str()).take(6).collect();
        if !pending.is_empty() {
            out.push_str(&format!(" Still open: {}.", pending.join("; ")));
        }
        out
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Saved {
    #[serde(default)]
    lines: Vec<Line>,
}

pub struct LineStore {
    path: Option<PathBuf>,
    pub lines: Vec<Line>,
}

const MAX_STATIONS: usize = 60;

/// Lo último que falta escribir de cada archivo. El de un proyecto con cientos de líneas
/// pesa más de 1 MB: escribirlo desde la ventana la congelaba al terminar cada turno.
static PENDING: Mutex<BTreeMap<PathBuf, Vec<Line>>> = Mutex::new(BTreeMap::new());
static WRITING: Mutex<()> = Mutex::new(());

/// Despierta al hilo que escribe. Cabe un solo aviso: lo que llegue mientras tanto ya
/// está en `PENDING` cuando lo atienda.
static WAKE: LazyLock<flume::Sender<()>> = LazyLock::new(|| {
    let (tx, rx) = flume::bounded(1);
    let writer = std::thread::Builder::new().name("lines-save".into()).spawn(move || rx.iter().for_each(|()| flush()));
    if let Err(err) = writer {
        tracing::warn!(%err, "sin hilo para guardar las líneas: se escriben al momento");
    }
    tx
});

/// Escribe lo pendiente (también al salir de kuaky y antes de leer).
pub fn flush() {
    let _guard = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let next = PENDING.lock().unwrap_or_else(|e| e.into_inner()).pop_first();
        let Some((path, lines)) = next else { return };
        if let Err(err) = write(&path, lines) {
            tracing::warn!(%err, path = %path.display(), "no se pudieron guardar las líneas");
        }
    }
}

fn write(path: &Path, lines: Vec<Line>) -> std::io::Result<()> {
    let json = serde_json::to_string_pretty(&Saved { lines })?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)
}

impl LineStore {
    pub fn load(root: &Path) -> LineStore {
        Self::load_from(store_path(root))
    }

    fn load_from(path: Option<PathBuf>) -> LineStore {
        flush();
        let lines = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<Saved>(&s).ok())
            .map(|s| s.lines)
            .unwrap_or_default();
        LineStore { path, lines }
    }

    #[cfg(test)]
    pub fn in_memory() -> LineStore {
        LineStore { path: None, lines: Vec::new() }
    }

    /// Aquí solo se copia; convertir a JSON y escribir va en otro hilo.
    pub fn save(&self) {
        let Some(path) = &self.path else { return };
        PENDING.lock().unwrap_or_else(|e| e.into_inner()).insert(path.clone(), self.lines.clone());
        // Lleno: ya hay un aviso sin atender. Sin hilo que escuche, se escribe aquí.
        if let Err(flume::TrySendError::Disconnected(())) = WAKE.try_send(()) {
            flush();
        }
    }

    /// Carpeta para archivos de una línea (hallazgos de revisiones, propuestas).
    pub fn files_dir(&self, line_id: &str) -> Option<PathBuf> {
        let path = self.path.as_ref()?;
        Some(path.with_extension("").join(line_id))
    }

    pub fn get(&self, id: &str) -> Option<&Line> {
        self.lines.iter().find(|l| l.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Line> {
        self.lines.iter_mut().find(|l| l.id == id)
    }

    /// Línea a la que pertenece una sesión.
    pub fn line_of(&self, uid: &str) -> Option<&Line> {
        self.lines.iter().find(|l| l.sessions.iter().any(|s| s.uid == uid))
    }

    pub fn session(&self, uid: &str) -> Option<&LineSession> {
        self.lines.iter().flat_map(|l| &l.sessions).find(|s| s.uid == uid)
    }

    /// Sesión principal de la que salió esta (siguiendo `opened_by`); ella misma si nadie la abrió.
    pub fn root_of(&self, uid: &str) -> String {
        let mut root = uid.to_string();
        // Tope por si un archivo editado a mano trae un ciclo.
        for _ in 0..16 {
            match self.session(&root).and_then(|s| s.opened_by.clone()) {
                Some(parent) if parent != root => root = parent,
                _ => break,
            }
        }
        root
    }

    /// Sesiones abiertas desde `root` (a cualquier profundidad), con su línea.
    pub fn opened_from(&self, root: &str) -> Vec<(&Line, &LineSession)> {
        self.lines
            .iter()
            .flat_map(|l| l.sessions.iter().map(move |s| (l, s)))
            .filter(|(_, s)| s.uid != root && s.opened_by.is_some() && self.root_of(&s.uid) == root)
            .collect()
    }

    pub fn create(&mut self, name: &str, kind: LineKind, parent: Option<String>, named: bool) -> String {
        let now = Timestamp::now();
        let id = format!("l{}", now.as_millisecond());
        let id = if self.get(&id).is_some() { format!("{id}-{}", self.lines.len()) } else { id };
        let used: Vec<u32> = self.lines.iter().filter(|l| !l.is_finished()).map(|l| l.color).collect();
        let color = PALETTE.iter().copied().find(|c| !used.contains(c)).unwrap_or(PALETTE[self.lines.len() % PALETTE.len()]);
        self.lines.push(Line {
            id: id.clone(),
            name: name.to_string(),
            kind,
            color,
            parent,
            branch: None,
            stations: Vec::new(),
            sessions: Vec::new(),
            archived: false,
            merged: false,
            named,
            titled: false,
            created: now,
            updated: now,
            next_station: 0,
        });
        self.save();
        id
    }

    /// Asocia una sesión a una línea (la saca de cualquier otra).
    pub fn attach(&mut self, line_id: &str, mut session: LineSession) {
        // Quién la abrió no se pierde al moverla ni al retomarla.
        if session.opened_by.is_none() {
            session.opened_by = self.session(&session.uid).and_then(|s| s.opened_by.clone());
        }
        for l in &mut self.lines {
            if l.id != line_id {
                l.sessions.retain(|s| s.uid != session.uid);
            }
        }
        if let Some(line) = self.get_mut(line_id) {
            match line.sessions.iter_mut().find(|s| s.uid == session.uid) {
                Some(existing) => {
                    existing.last_active = session.last_active;
                    if session.conversation.is_some() {
                        existing.conversation = session.conversation;
                    }
                    if session.role.is_some() {
                        existing.role = session.role;
                    }
                    if session.opened_by.is_some() {
                        existing.opened_by = session.opened_by;
                    }
                }
                None => line.sessions.push(session),
            }
            line.archived = false;
            line.updated = Timestamp::now();
        }
        self.save();
    }

    /// La sesión sigue con otro agente, en el mismo chat.
    pub fn set_agent(&mut self, uid: &str, harness: &str, label: &str, conversation: Option<String>) {
        for s in self.lines.iter_mut().flat_map(|l| l.sessions.iter_mut()).filter(|s| s.uid == uid) {
            s.harness = harness.to_string();
            s.label = label.to_string();
            s.conversation = conversation.clone();
        }
        self.save();
    }

    pub fn set_conversation(&mut self, uid: &str, conversation: &str) {
        let mut changed = false;
        for line in &mut self.lines {
            for s in line.sessions.iter_mut().filter(|s| s.uid == uid) {
                if s.conversation.as_deref() != Some(conversation) {
                    s.conversation = Some(conversation.to_string());
                    changed = true;
                }
            }
        }
        if changed {
            self.save();
        }
    }

    fn line_for_session_mut(&mut self, uid: &str) -> Option<&mut Line> {
        self.lines.iter_mut().find(|l| l.sessions.iter().any(|s| s.uid == uid))
    }

    /// Nuevo prompt del usuario: la estación anterior de esa sesión queda hecha
    /// y se abre una nueva.
    pub fn on_prompt(&mut self, uid: &str, prompt: &str) {
        let now = Timestamp::now();
        let Some(line) = self.line_for_session_mut(uid) else { return };
        if let Some(prev) = line.active_of(uid) {
            if let Some(s) = line.station_mut(prev) {
                s.state = StationState::Done;
            }
        }
        line.push(short(prompt, 60), prompt.to_string(), StationState::Active, StationSource::Prompt, Some(uid.to_string()), now);
        // Nombre provisional hasta que el agente ponga su título.
        if !line.named && !line.titled && line.stations.iter().filter(|s| s.source == StationSource::Prompt).count() == 1 {
            line.name = short(prompt, 48);
        }
        touch_session(line, uid, now);
        trim(line);
        self.save();
    }

    /// El agente cambió el título de la terminal (resumen de la tarea actual).
    pub fn on_title(&mut self, uid: &str, title: &str) {
        let title = title.trim();
        if title.is_empty() {
            return;
        }
        let now = Timestamp::now();
        let Some(line) = self.line_for_session_mut(uid) else { return };
        let has_prompts = line.stations.iter().any(|s| s.session.as_deref() == Some(uid) && s.source == StationSource::Prompt);
        match line.active_of(uid) {
            // Con prompts (hooks): el título resume la estación en curso.
            Some(id) if has_prompts => {
                if let Some(s) = line.station_mut(id) {
                    if s.title != title {
                        s.title = short(title, 60);
                    }
                }
            }
            // Sin hooks: cada título distinto es un paso nuevo.
            Some(id) => {
                let same = line.station_mut(id).is_some_and(|s| s.title == short(title, 60));
                if !same {
                    if let Some(s) = line.station_mut(id) {
                        s.state = StationState::Done;
                    }
                    line.push(short(title, 60), String::new(), StationState::Active, StationSource::Title, Some(uid.to_string()), now);
                }
            }
            None => {
                line.push(short(title, 60), String::new(), StationState::Active, StationSource::Title, Some(uid.to_string()), now);
            }
        }
        // El primer título del agente de la sesión principal nombra la línea
        // (reemplaza el prompt provisional). Si lo renombraste tú, no se toca.
        let primary = line.sessions.iter().find(|s| s.uid == uid).is_some_and(|s| s.role.is_none() || s.role.as_deref() == Some("relay"));
        if !line.named && !line.titled && primary {
            let name = clean_title(title);
            if !name.is_empty() {
                line.name = short(&name, 48);
                line.titled = true;
            }
        }
        touch_session(line, uid, now);
        trim(line);
        self.save();
    }

    /// Terminó el turno del agente: la estación en curso de esa sesión queda hecha.
    pub fn on_turn_done(&mut self, uid: &str) {
        let Some(line) = self.line_for_session_mut(uid) else { return };
        let Some(id) = line.active_of(uid) else { return };
        let has_prompts = line.stations.iter().any(|s| s.session.as_deref() == Some(uid) && s.source == StationSource::Prompt);
        if has_prompts {
            if let Some(s) = line.station_mut(id) {
                s.state = StationState::Done;
            }
            line.updated = Timestamp::now();
            self.save();
        }
    }

    /// Lista de tareas del agente → estaciones (conserva las existentes por título).
    pub fn set_tasks(&mut self, uid: &str, tasks: &[AgentTask]) {
        let now = Timestamp::now();
        let Some(line) = self.line_for_session_mut(uid) else { return };
        let mut keep: Vec<u64> = Vec::new();
        for task in tasks {
            let state = match task.status {
                TaskStatus::Completed => StationState::Done,
                TaskStatus::InProgress => StationState::Active,
                TaskStatus::Pending => StationState::Pending,
            };
            let existing = line
                .stations
                .iter()
                .find(|s| s.source == StationSource::Todo && s.session.as_deref() == Some(uid) && s.title == short(&task.subject, 60) && !keep.contains(&s.id))
                .map(|s| s.id);
            let id = match existing {
                Some(id) => {
                    if let Some(s) = line.station_mut(id) {
                        if s.state != state {
                            s.state = state;
                            s.at = now;
                        }
                    }
                    id
                }
                None => line.push(short(&task.subject, 60), task.subject.clone(), state, StationSource::Todo, Some(uid.to_string()), now),
            };
            keep.push(id);
        }
        line.stations.retain(|s| !(s.source == StationSource::Todo && s.session.as_deref() == Some(uid)) || keep.contains(&s.id));
        line.updated = now;
        self.save();
    }

    /// Hitos de git de la rama de la línea.
    pub fn set_git(&mut self, line_id: &str, ahead: u32, merged: bool, pr: Option<(u64, String)>) {
        let now = Timestamp::now();
        let Some(line) = self.get_mut(line_id) else { return };
        let before = line.clone();
        let commits = (ahead > 0).then(|| format!("{ahead} commit{}", if ahead == 1 { "" } else { "s" }));
        upsert_git(line, "commits", commits, now);
        upsert_git(line, "pr", pr.map(|(n, title)| format!("PR #{n} · {}", short(&title, 40))), now);
        // Se integró a main después de haber tenido commits.
        let had_commits = line.stations.iter().any(|s| s.source == StationSource::Git);
        if merged && had_commits && !line.merged {
            line.merged = true;
            for s in line.stations.iter_mut().filter(|s| s.state == StationState::Active) {
                s.state = StationState::Done;
            }
            line.push("Merged".into(), String::new(), StationState::Done, StationSource::Git, None, now);
        }
        if *line != before {
            line.updated = now;
            self.save();
        }
    }

    pub fn add_station(&mut self, line_id: &str, title: &str, source: StationSource, session: Option<String>, state: StationState) {
        let now = Timestamp::now();
        if let Some(line) = self.get_mut(line_id) {
            line.push(short(title, 60), title.to_string(), state, source, session, now);
            trim(line);
        }
        self.save();
    }

    pub fn rename(&mut self, line_id: &str, name: &str) {
        if let Some(line) = self.get_mut(line_id) {
            line.name = name.trim().to_string();
            line.named = true;
        }
        self.save();
    }

    pub fn set_kind(&mut self, line_id: &str, kind: LineKind) {
        if let Some(line) = self.get_mut(line_id) {
            line.kind = kind;
        }
        self.save();
    }

    pub fn set_parent(&mut self, line_id: &str, parent: Option<String>) {
        if parent.as_deref() == Some(line_id) {
            return;
        }
        if let Some(line) = self.get_mut(line_id) {
            line.parent = parent;
        }
        self.save();
    }

    pub fn set_branch(&mut self, line_id: &str, branch: Option<String>) {
        if let Some(line) = self.get_mut(line_id) {
            if line.branch.is_none() {
                line.branch = branch;
            }
        }
        self.save();
    }

    pub fn set_archived(&mut self, line_id: &str, archived: bool) {
        if let Some(line) = self.get_mut(line_id) {
            line.archived = archived;
        }
        self.save();
    }

    /// Junta `from` dentro de `into` (sesiones y estaciones).
    pub fn merge_into(&mut self, from: &str, into: &str) {
        if from == into {
            return;
        }
        let Some(pos) = self.lines.iter().position(|l| l.id == from) else { return };
        let source = self.lines.remove(pos);
        if let Some(target) = self.get_mut(into) {
            for st in source.stations {
                let state = st.state;
                let id = target.push(st.title, st.detail, state, st.source, st.session, st.at);
                if let Some(s) = target.station_mut(id) {
                    s.at = st.at;
                }
            }
            target.stations.sort_by_key(|s| s.at);
            for s in source.sessions {
                if !target.sessions.iter().any(|t| t.uid == s.uid) {
                    target.sessions.push(s);
                }
            }
            if target.branch.is_none() {
                target.branch = source.branch;
            }
            trim(target);
        }
        for l in &mut self.lines {
            if l.parent.as_deref() == Some(from) {
                l.parent = Some(into.to_string());
            }
        }
        self.save();
    }

    /// Quita líneas provisionales que nunca tuvieron pasos ni nombre.
    pub fn prune_empty(&mut self, live: &[String]) {
        let before = self.lines.len();
        let parents: Vec<String> = self.lines.iter().filter_map(|l| l.parent.clone()).collect();
        self.lines.retain(|l| {
            l.named || !l.stations.is_empty() || l.sessions.iter().any(|s| live.contains(&s.uid)) || parents.contains(&l.id)
        });
        if self.lines.len() != before {
            self.save();
        }
    }

    /// Actividad más reciente de una línea y todo su subárbol (la propia línea,
    /// sus sub-líneas a cualquier profundidad y `last_active` de sus sesiones).
    pub fn tree_activity(&self, line: &Line) -> Timestamp {
        let mut seen = Vec::new();
        self.tree_activity_inner(line, &mut seen)
    }

    fn tree_activity_inner<'a>(&'a self, line: &'a Line, seen: &mut Vec<&'a str>) -> Timestamp {
        if seen.contains(&line.id.as_str()) {
            return line.updated;
        }
        seen.push(line.id.as_str());
        let mut best = line.updated;
        for s in &line.sessions {
            if s.last_active > best {
                best = s.last_active;
            }
        }
        for child in self.lines.iter().filter(|l| l.parent.as_deref() == Some(line.id.as_str())) {
            let child_best = self.tree_activity_inner(child, seen);
            if child_best > best {
                best = child_best;
            }
        }
        best
    }

    /// Líneas visibles en orden: sin terminar primero (más recientes arriba según
    /// la actividad más reciente de todo su árbol), cada sub-línea debajo de su padre.
    pub fn ordered(&self, include_finished: bool) -> Vec<(&Line, usize)> {
        let mut roots: Vec<(&Line, Timestamp)> = self
            .lines
            .iter()
            .filter(|l| l.parent.as_deref().is_none_or(|p| self.get(p).is_none()))
            .filter(|l| include_finished || !l.is_finished())
            .map(|l| (l, self.tree_activity(l)))
            .collect();
        roots.sort_by(|(a, ta), (b, tb)| a.is_finished().cmp(&b.is_finished()).then(tb.cmp(ta)));
        let mut out = Vec::new();
        for (root, _) in roots {
            self.push_tree(root, 0, include_finished, &mut out);
        }
        out
    }

    fn push_tree<'a>(&'a self, line: &'a Line, depth: usize, include_finished: bool, out: &mut Vec<(&'a Line, usize)>) {
        if out.iter().any(|(l, _)| l.id == line.id) || depth > 4 {
            return;
        }
        out.push((line, depth));
        let mut children: Vec<&Line> = self
            .lines
            .iter()
            .filter(|l| l.parent.as_deref() == Some(line.id.as_str()))
            .filter(|l| include_finished || !l.is_finished())
            .collect();
        children.sort_by_key(|l| l.created);
        for c in children {
            self.push_tree(c, depth + 1, include_finished, out);
        }
    }
}

fn touch_session(line: &mut Line, uid: &str, now: Timestamp) {
    if let Some(s) = line.sessions.iter_mut().find(|s| s.uid == uid) {
        s.last_active = now;
    }
}

fn upsert_git(line: &mut Line, tag: &str, title: Option<String>, now: Timestamp) {
    let marker = format!("git:{tag}");
    let pos = line.stations.iter().position(|s| s.source == StationSource::Git && s.detail == marker);
    match (pos, title) {
        (Some(i), Some(t)) => {
            if line.stations[i].title != t {
                line.stations[i].title = t;
                line.stations[i].at = now;
            }
        }
        (None, Some(t)) => {
            line.push(t, marker, StationState::Done, StationSource::Git, None, now);
        }
        (Some(i), None) if tag == "pr" => {
            line.stations.remove(i);
        }
        _ => {}
    }
}

fn trim(line: &mut Line) {
    while line.stations.len() > MAX_STATIONS {
        // Primero se van los pasos hechos más viejos.
        match line.stations.iter().position(|s| s.state == StationState::Done && s.source != StationSource::Git) {
            Some(i) => {
                line.stations.remove(i);
            }
            None => {
                line.stations.remove(0);
            }
        }
    }
}

/// Primera línea, sin espacios repetidos, recortada a `max` caracteres.
/// Quita adornos del título (p. ej. el `✳ ` que Claude Code pone delante).
pub fn clean_title(title: &str) -> String {
    title.trim().trim_start_matches(|c: char| !c.is_alphanumeric() && c != '¿' && c != '¡' && c != '(' && c != '"').trim().to_string()
}

pub fn short(text: &str, max: usize) -> String {
    let first = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let collapsed: String = first.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let head: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() { format!("{}…", head.trim_end()) } else { head }
}

fn store_path(root: &Path) -> Option<PathBuf> {
    let name: String = root
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    Some(dirs::config_dir()?.join("kuaky").join("lines").join(format!("{}.json", name.trim_matches('-'))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(uid: &str) -> LineSession {
        LineSession {
            uid: uid.into(),
            harness: "claude".into(),
            conversation: None,
            cwd: String::new(),
            label: String::new(),
            last_active: Timestamp::now(),
            role: None,
            chat: false,
            opened_by: None,
        }
    }

    #[test]
    fn what_was_just_saved_is_what_loads() {
        let dir = std::env::temp_dir().join(format!("kuaky-lines-{}", std::process::id()));
        let mut store = LineStore { path: Some(dir.join("app.json")), lines: Vec::new() };
        // Muchos guardados seguidos: queda el último, sin esperar a que se escriban todos.
        for i in 0..50 {
            store.create(&format!("Objetivo {i}"), LineKind::Task, None, true);
        }
        let back = LineStore::load_from(store.path.clone());
        assert_eq!(back.lines.len(), 50);
        assert_eq!(back.lines, store.lines);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sessions_opened_by_others_form_a_family() {
        let mut store = LineStore::in_memory();
        let main = store.create("Plan", LineKind::Plan, None, true);
        let sub = store.create("Tests", LineKind::Plan, Some(main.clone()), false);
        store.attach(&main, session("a"));
        store.attach(&sub, LineSession { opened_by: Some("a".into()), ..session("b") });
        store.attach(&sub, LineSession { opened_by: Some("b".into()), ..session("c") });
        store.attach(&main, session("other"));
        assert_eq!(store.root_of("c"), "a");
        assert_eq!(store.root_of("a"), "a");
        let family: Vec<&str> = store.opened_from("a").iter().map(|(_, s)| s.uid.as_str()).collect();
        assert_eq!(family, ["b", "c"]);
        // Al moverla o retomarla sin decir quién la abrió, se conserva.
        store.attach(&main, session("c"));
        assert_eq!(store.session("c").unwrap().opened_by.as_deref(), Some("b"));
    }

    #[test]
    fn prompts_become_stations_and_name_the_line() {
        let mut store = LineStore::in_memory();
        let id = store.create("New Claude Code session", LineKind::Task, None, false);
        store.attach(&id, session("s1"));
        store.on_prompt("s1", "Arregla el subrayado de errores del LSP\ncon detalles");
        store.on_title("s1", "Fix LSP underline");
        store.on_prompt("s1", "Ahora corre los tests");
        let line = store.get(&id).unwrap();
        assert_eq!(line.name, "Fix LSP underline", "el título del agente reemplaza al prompt");
        assert_eq!(line.stations.len(), 2);
        assert_eq!(line.stations[0].title, "Fix LSP underline");
        assert_eq!(line.stations[0].state, StationState::Done);
        assert_eq!(line.stations[1].state, StationState::Active);
        store.on_turn_done("s1");
        assert_eq!(store.get(&id).unwrap().stations[1].state, StationState::Done);
    }

    #[test]
    fn line_name_comes_from_the_first_agent_title() {
        let mut store = LineStore::in_memory();
        let id = store.create("New Claude Code chat", LineKind::Task, None, false);
        store.attach(&id, session("s1"));
        store.on_prompt("s1", "se me reinicio algo y al entrar al tablero se borraron mis preferencias");
        assert!(store.get(&id).unwrap().name.starts_with("se me reinicio algo"), "nombre provisional: el prompt");
        store.on_title("s1", "✳ Caché de Firestore");
        assert_eq!(store.get(&id).unwrap().name, "Caché de Firestore");
        store.on_title("s1", "Corriendo tests");
        assert_eq!(store.get(&id).unwrap().name, "Caché de Firestore", "títulos después no la renombran");

        // El título de un revisor no renombra la línea.
        let other = store.create("New Claude Code chat", LineKind::Task, None, false);
        store.attach(&other, session("main"));
        store.on_prompt("main", "arregla el login");
        let mut reviewer = session("rev");
        reviewer.role = Some("review".into());
        store.attach(&other, reviewer);
        store.on_title("rev", "Reviewing diff");
        assert_eq!(store.get(&other).unwrap().name, "arregla el login");

        // Un nombre puesto por ti se respeta.
        store.rename(&other, "Login");
        store.on_title("main", "Fix login redirect");
        assert_eq!(store.get(&other).unwrap().name, "Login");
    }

    #[test]
    fn titles_without_hooks_make_steps() {
        let mut store = LineStore::in_memory();
        let id = store.create("New Antigravity session", LineKind::Task, None, false);
        store.attach(&id, session("a1"));
        store.on_title("a1", "Reading code");
        store.on_title("a1", "Reading code");
        store.on_title("a1", "Writing tests");
        let line = store.get(&id).unwrap();
        assert_eq!(line.stations.len(), 2);
        assert_eq!(line.stations[0].state, StationState::Done);
        assert_eq!(line.name, "Reading code");
    }

    #[test]
    fn tasks_sync_and_git_merge_closes_the_line() {
        let mut store = LineStore::in_memory();
        let id = store.create("Plan", LineKind::Plan, None, true);
        store.attach(&id, session("s1"));
        let t = |s: &str, st| AgentTask { subject: s.into(), status: st };
        store.set_tasks("s1", &[t("A", TaskStatus::Completed), t("B", TaskStatus::InProgress), t("C", TaskStatus::Pending)]);
        store.set_tasks("s1", &[t("A", TaskStatus::Completed), t("B", TaskStatus::Completed), t("C", TaskStatus::InProgress)]);
        let line = store.get(&id).unwrap();
        assert_eq!(line.stations.len(), 3);
        assert_eq!(line.done_count(), 2);
        assert_eq!(line.name, "Plan", "un nombre puesto por el usuario no cambia");

        store.set_git(&id, 0, true, None);
        assert!(!store.get(&id).unwrap().merged, "sin commits no cuenta como merge");
        store.set_git(&id, 2, false, Some((7, "Add map".into())));
        store.set_git(&id, 0, true, None);
        let line = store.get(&id).unwrap();
        assert!(line.merged);
        assert!(line.is_finished());
        assert!(line.stations.iter().all(|s| s.state != StationState::Active));
    }

    #[test]
    fn merge_and_order_with_sublines() {
        let mut store = LineStore::in_memory();
        let plan = store.create("Plan", LineKind::Plan, None, true);
        let part = store.create("Parte", LineKind::Feature, Some(plan.clone()), true);
        let stray = store.create("Suelta", LineKind::Task, None, false);
        store.attach(&stray, session("x"));
        store.on_prompt("x", "algo");
        store.merge_into(&stray, &part);
        assert!(store.get(&stray).is_none());
        assert_eq!(store.get(&part).unwrap().stations.len(), 1);
        let order: Vec<(&str, usize)> = store.ordered(false).into_iter().map(|(l, d)| (l.name.as_str(), d)).collect();
        assert_eq!(order, [("Plan", 0), ("Parte", 1)]);
        assert!(store.get(&part).unwrap().relay_note().contains("Still open: algo"));
    }

    #[test]
    fn ordered_bubbles_root_by_deep_tree_and_session_activity() {
        let ts = |s: i64| Timestamp::from_second(s).unwrap();
        let mut store = LineStore::in_memory();
        let root_a = store.create("Root A", LineKind::Plan, None, true);
        let sub_1 = store.create("Sub 1", LineKind::Task, Some(root_a.clone()), true);
        let grand = store.create("Grandchild", LineKind::Task, Some(sub_1.clone()), true);
        let sub_2 = store.create("Sub 2", LineKind::Task, Some(root_a.clone()), true);
        let root_b = store.create("Root B", LineKind::Plan, None, true);

        // Fechas controladas: Root B es más reciente que todo el árbol de Root A.
        store.get_mut(&root_a).unwrap().created = ts(100);
        store.get_mut(&root_a).unwrap().updated = ts(100);
        store.get_mut(&sub_1).unwrap().created = ts(110);
        store.get_mut(&sub_1).unwrap().updated = ts(110);
        store.get_mut(&grand).unwrap().created = ts(120);
        store.get_mut(&grand).unwrap().updated = ts(120);
        store.get_mut(&sub_2).unwrap().created = ts(130);
        store.get_mut(&sub_2).unwrap().updated = ts(130);
        store.get_mut(&root_b).unwrap().created = ts(200);
        store.get_mut(&root_b).unwrap().updated = ts(200);

        let before: Vec<(&str, usize)> = store.ordered(true).into_iter().map(|(l, d)| (l.name.as_str(), d)).collect();
        assert_eq!(before, [("Root B", 0), ("Root A", 0), ("Sub 1", 1), ("Grandchild", 2), ("Sub 2", 1)]);

        // Actividad reciente en una sesión dentro de la nieta: sube todo el bloque de Root A
        // sin cambiar el orden de creación de las sub-líneas.
        let mut s = session("deep");
        s.last_active = ts(300);
        store.get_mut(&grand).unwrap().sessions.push(s);

        let after: Vec<(&str, usize)> = store.ordered(true).into_iter().map(|(l, d)| (l.name.as_str(), d)).collect();
        assert_eq!(after, [("Root A", 0), ("Sub 1", 1), ("Grandchild", 2), ("Sub 2", 1), ("Root B", 0)]);

        // También si Sub 2 tiene `updated` más reciente, Sub 1 sigue antes de Sub 2 por creación.
        store.get_mut(&sub_2).unwrap().updated = ts(400);
        let after_sub2: Vec<(&str, usize)> = store.ordered(true).into_iter().map(|(l, d)| (l.name.as_str(), d)).collect();
        assert_eq!(after_sub2, [("Root A", 0), ("Sub 1", 1), ("Grandchild", 2), ("Sub 2", 1), ("Root B", 0)]);
    }
}
