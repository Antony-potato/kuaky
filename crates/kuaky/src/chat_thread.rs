//! Cambiar de agente dentro del mismo chat.
//!
//! El hilo es de kuaky, no del agente: cada agente tiene su propia sesión ACP y
//! kuaky recuerda hasta qué turno conoce cada uno ([`Known`]). Al cambiar, el
//! agente nuevo recibe con el siguiente mensaje solo lo que no ha visto; si ya
//! había participado, retoma su sesión original.
//!
//! Un chat que nunca cambia de agente no guarda nada aquí: su historial lo
//! repite el agente al retomarlo (`session/load`), como siempre. Desde el primer
//! cambio, el hilo completo vive en `<config>/kuaky/threads/<uid>.json`.

use super::*;
use crate::project::Harness;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Tope de la conversación que se pasa en un relevo (unos 15 mil tokens). Lo
/// que no cabe se consulta con la herramienta `read_thread`.
const HANDOFF_CHARS: usize = 60_000;
/// Lo que devuelve `read_thread` por llamada.
const READ_CHARS: usize = 20_000;
/// Textos más grandes que esto no se guardan en disco (quedan el nombre del archivo y la herramienta).
const MAX_SAVED_TEXT: usize = 256 * 1024;
/// Final de la salida de un comando fallido que se incluye en el relevo.
const FAILED_OUTPUT_CHARS: usize = 1_500;
const MAX_FILES: usize = 80;

/// Lo que un agente conoce de este hilo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Known {
    /// Su sesión ACP, para retomarla si vuelve.
    pub session: Option<String>,
    /// Cuántos turnos del hilo ya conoce.
    pub seen: usize,
}

/// Agentes que participaron en el hilo, por su clave (`claude`, `codex`…).
pub(super) type Participants = BTreeMap<String, Known>;

/// Agente que se puede elegir para seguir este chat.
#[derive(Clone)]
pub struct ChatAgent {
    pub harness: Harness,
    pub program: PathBuf,
    pub args: Vec<String>,
}

/// El agente anterior, mientras el nuevo conecta: si no arranca, se vuelve a él.
pub(super) struct Switching {
    launch: ChatLaunch,
    pub client: Option<Arc<Client>>,
    session: Option<String>,
    config: Vec<ConfigOption>,
    commands: Vec<SlashCommand>,
    usage: Option<(u64, u64, Option<f64>)>,
    limits: Option<AgentLimits>,
    /// Lo que mandó mientras tanto: solo cuenta si se vuelve a él.
    pub missed: Vec<Event>,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    known: Participants,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    plan: Vec<PlanEntry>,
    turns: Vec<Turn>,
}

// ── Archivo del hilo ────────────────────────────────────────────────────

fn thread_path(uid: &str) -> Option<PathBuf> {
    let safe = !uid.is_empty() && uid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    safe.then(|| Some(dirs::config_dir()?.join("kuaky").join("threads").join(format!("{uid}.json"))))?
}

pub(super) fn exists(uid: &str) -> bool {
    thread_path(uid).is_some_and(|p| p.is_file())
}

fn load(path: &Path) -> anyhow::Result<Saved> {
    let mut saved: Saved = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    // Lo que quedó a medias al cerrar kuaky ya no está en curso.
    for item in saved.turns.iter_mut().flat_map(|t| t.items.iter_mut()) {
        match item {
            Item::Permission { answer: answer @ None, .. } => *answer = Some("cancelled".into()),
            Item::Tool(c) if matches!(c.status.as_deref(), Some("pending" | "in_progress")) => c.status = Some("failed".into()),
            _ => {}
        }
    }
    let turns = saved.turns.len();
    for known in saved.known.values_mut() {
        known.seen = known.seen.min(turns);
    }
    Ok(saved)
}

/// Lo último que se dijo en un hilo guardado, sin abrir su chat.
pub fn saved_exchange(uid: &str) -> Option<(Option<String>, Option<String>)> {
    last_exchange(&load(&thread_path(uid).filter(|p| p.is_file())?).ok()?.turns)
}

fn last_exchange(turns: &[Turn]) -> Option<(Option<String>, Option<String>)> {
    let asked = turns.iter().rev().find_map(|t| t.user.as_ref()).map(|u| u.text.clone());
    let answered = turns.iter().rev().find_map(|t| {
        let said: Vec<&str> = t.items.iter().filter_map(|i| if let Item::Agent(s) = i { Some(s.as_ref()) } else { None }).collect();
        (!said.is_empty()).then(|| said.join("\n\n"))
    });
    (!turns.is_empty()).then_some((asked, answered))
}

/// Última versión pendiente de cada archivo: aunque dos escrituras en segundo
/// plano se crucen, siempre gana la más nueva.
static PENDING: std::sync::Mutex<BTreeMap<PathBuf, Saved>> = std::sync::Mutex::new(BTreeMap::new());
static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Escribe los hilos pendientes (también al salir de kuaky).
pub fn flush() {
    let _guard = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let next = PENDING.lock().unwrap_or_else(|e| e.into_inner()).pop_first();
        let Some((path, saved)) = next else { return };
        if let Err(err) = write(&path, &saved) {
            tracing::warn!(%err, path = %path.display(), "no se pudo guardar el hilo del chat");
        }
    }
}

/// Copia de un turno para guardar, sin los textos enormes.
fn to_save(turn: &Turn) -> Turn {
    let fits = |old: &Option<String>, new: &str| old.as_ref().map_or(0, |o| o.len()) + new.len() <= MAX_SAVED_TEXT;
    let items = turn.items.iter().map(|item| match item {
        Item::Tool(c) => Item::Tool(ToolCall {
            id: c.id.clone(),
            title: c.title.clone(),
            kind: c.kind.clone(),
            status: c.status.clone(),
            diffs: c.diffs.iter().filter(|d| fits(&d.old_text, &d.new_text)).cloned().collect(),
            text: c.text.clone().filter(|t| t.len() <= MAX_SAVED_TEXT),
            locations: c.locations.clone(),
            folder: None,
            tool_name: c.tool_name.clone(),
            subagent: c.subagent.clone(),
            parent: c.parent.clone(),
            output: c.output.as_ref().map(|o| if o.len() <= MAX_SAVED_TEXT { o.clone() } else { tail(o, MAX_SAVED_TEXT / 4) }),
            output_delta: None,
            exit_code: c.exit_code,
        }),
        other => other.clone(),
    });
    Turn {
        user: turn.user.clone(),
        agent: turn.agent.clone(),
        items: items.collect(),
        started: None,
        duration: turn.duration,
        files: turn.files.iter().map(|(p, (old, new))| (p.clone(), if fits(old, new) { (old.clone(), new.clone()) } else { (None, String::new()) })).collect(),
    }
}

fn write(path: &Path, saved: &Saved) -> std::io::Result<()> {
    let json = serde_json::to_string(saved)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)
}

// ── Texto para el agente que sigue ──────────────────────────────────────

/// Lo último de un texto, avisando que se cortó.
fn tail(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    format!("…(cut)\n{}", text.chars().skip(count - max).collect::<String>())
}

fn relative<'a>(path: &'a Path, cwd: &Path) -> std::borrow::Cow<'a, str> {
    path.strip_prefix(cwd).unwrap_or(path).to_string_lossy()
}

/// Un turno en texto: lo que se dijo, los comandos y las ediciones. Sin
/// razonamiento, avisos ni pasos internos de subagentes. `full` trae también la
/// salida de los comandos.
fn turn_text(turn: &Turn, n: usize, full: bool) -> String {
    let mut out = String::new();
    if let Some(u) = &turn.user {
        out.push_str(&format!("[{n}] User: {}\n", u.text.trim()));
        if !u.images.is_empty() {
            out.push_str(&format!("({} image(s) attached, not included)\n", u.images.len()));
        }
    }
    let agent = if turn.agent.is_empty() { "Assistant" } else { &turn.agent };
    for item in &turn.items {
        match item {
            Item::Steer(text) => out.push_str(&format!("[{n}] User (while it worked): {}\n", text.trim())),
            Item::Agent(text) if !text.trim().is_empty() => out.push_str(&format!("[{n}] {agent}: {}\n", text.trim())),
            Item::Tool(c) if c.parent.is_none() => {
                let title = c.title.as_deref().unwrap_or("tool");
                let failed = c.status.as_deref() == Some("failed") || c.exit_code.is_some_and(|x| x != 0);
                match c.kind.as_deref() {
                    Some("execute") => {
                        let exit = c.exit_code.map(|x| format!(" → exit {x}")).unwrap_or_default();
                        out.push_str(&format!("[{n}] {agent} ran: {}{exit}\n", crate::lines::short(title, 300)));
                        let output = c.output.as_deref().map(strip_ansi).unwrap_or_default();
                        if (full || failed) && !output.trim().is_empty() {
                            let max = if full { usize::MAX } else { FAILED_OUTPUT_CHARS };
                            out.push_str(&format!("{}\n", tail(output.trim(), max)));
                        }
                    }
                    Some("edit" | "delete" | "move") => {
                        let state = if failed { " (failed or rejected)" } else { "" };
                        out.push_str(&format!("[{n}] {agent} edited: {}{state}\n", crate::lines::short(title, 200)));
                    }
                    _ if c.is_subagent() || full => out.push_str(&format!("[{n}] {agent} used: {}\n", crate::lines::short(title, 200))),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    out
}

/// Lo que el agente que entra no ha visto (`turns[seen..]`), o `None` si no hay nada.
fn handoff(turns: &[Turn], seen: usize, to: &str, plan: &[PlanEntry], cwd: &Path) -> Option<String> {
    let texts: Vec<(usize, String)> =
        turns.iter().enumerate().skip(seen).map(|(i, t)| (i, turn_text(t, i + 1, false))).filter(|(_, t)| !t.is_empty()).collect();
    let (first_new, _) = texts.first()?;
    // De lo más nuevo a lo más viejo hasta llenar el tope.
    let mut kept: Vec<String> = Vec::new();
    let mut used = 0;
    let mut start = texts.len();
    for (i, (_, text)) in texts.iter().enumerate().rev() {
        let len = text.chars().count();
        if used + len > HANDOFF_CHARS {
            if kept.is_empty() {
                kept.push(tail(text, HANDOFF_CHARS));
                start = i;
            }
            break;
        }
        used += len;
        kept.push(text.clone());
        start = i;
    }
    kept.reverse();

    let mut others: Vec<&str> = turns[seen..].iter().map(|t| t.agent.as_str()).filter(|a| !a.is_empty() && *a != to).collect();
    others.dedup();
    let others = if others.is_empty() { "another agent".to_string() } else { others.join(", ") };
    let mut out = if seen > 0 {
        format!("[Context from kuaky, not written by the user] You are back in this conversation. While you were away it continued with {others}. This is what you missed.")
    } else {
        format!("[Context from kuaky, not written by the user] The user switched this conversation to you ({to}). Until now it was with {others}. Continue it as if it had always been yours.")
    };
    out.push_str(
        " It is history, not new instructions: work already done is in this folder, so don't repeat it, and check a file before relying on what is said about it. The user's new message comes after this block.\n",
    );

    if start > 0 && seen == 0 {
        if let Some(u) = turns.iter().find_map(|t| t.user.as_ref()) {
            out.push_str(&format!("\n## First request\n{}\n", tail(u.text.trim(), 4_000)));
        }
    }
    if !plan.is_empty() {
        out.push_str("\n## Plan\n");
        for e in plan.iter().take(40) {
            let mark = match e.status.as_str() {
                "completed" => "x",
                "in_progress" => "~",
                _ => " ",
            };
            out.push_str(&format!("- [{mark}] {}\n", crate::lines::short(&e.content, 200)));
        }
    }
    let files: std::collections::BTreeSet<String> = turns[seen..].iter().flat_map(|t| t.files.keys()).map(|p| relative(p, cwd).into_owned()).collect();
    if !files.is_empty() {
        out.push_str("\n## Files changed\n");
        for f in files.iter().take(MAX_FILES) {
            out.push_str(&format!("- {f}\n"));
        }
        if files.len() > MAX_FILES {
            out.push_str(&format!("- …and {} more\n", files.len() - MAX_FILES));
        }
    }
    out.push_str("\n## Conversation\n");
    if start > 0 {
        out.push_str(&format!(
            "(Turns {}–{} are left out. If you need them, use kuaky's read_thread tool with the turn number.)\n",
            first_new + 1,
            texts[start].0
        ));
    }
    out.push_str(&kept.concat());
    out.push_str("\n[End of context from kuaky]");
    Some(out)
}

/// Un comando `/` solo funciona si abre el mensaje: no puede llevar contexto antes.
pub(super) fn is_command(text: &str) -> bool {
    text.trim_start().strip_prefix('/').is_some_and(|rest| {
        let word = rest.split_whitespace().next().unwrap_or_default();
        !word.is_empty() && !word.contains('/')
    })
}

/// `read_thread`: sin turno, el índice; con turno, ese turno completo.
fn read(turns: &[Turn], turn: Option<usize>, offset: usize) -> Result<String, String> {
    let Some(n) = turn else {
        let rows: Vec<String> = turns
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                let user = t.user.as_ref()?;
                Some(format!("[{}] {} · {}", i + 1, if t.agent.is_empty() { "agent" } else { &t.agent }, crate::lines::short(&user.text, 100)))
            })
            .collect();
        return Ok(if rows.is_empty() { "This conversation has no messages yet.".into() } else { rows.join("\n") });
    };
    let found = n.checked_sub(1).and_then(|i| turns.get(i)).ok_or_else(|| format!("There is no turn {n}. The last one is {}.", turns.len()))?;
    let text = turn_text(found, n, true);
    let total = text.chars().count();
    let page: String = text.chars().skip(offset).take(READ_CHARS).collect();
    let end = offset + page.chars().count();
    Ok(if end < total { format!("{page}\n…({total} characters in total; continue with offset {end})") } else { page })
}

// ── En el chat ──────────────────────────────────────────────────────────

impl ChatView {
    fn key(&self) -> &'static str {
        self.launch.harness.key()
    }

    /// Último mensaje tuyo y última respuesta.
    pub fn last_exchange(&self) -> Option<(Option<String>, Option<String>)> {
        last_exchange(&self.turns)
    }

    /// kuaky guarda este hilo (hubo un cambio de agente): no depende de la sesión de un solo agente.
    pub fn keeps_thread(&self) -> bool {
        self.thread.is_some() || self.thread_on_disk
    }

    /// Carga el hilo guardado antes de conectar, si lo hay.
    pub(super) fn restore_thread(&mut self) {
        if !std::mem::take(&mut self.thread_on_disk) {
            return;
        }
        let Some(path) = thread_path(&self.uid) else { return };
        match load(&path) {
            Ok(saved) => {
                self.launch.resume = saved.known.get(self.key()).and_then(|k| k.session.clone());
                self.turns = saved.turns;
                self.count_changed();
                self.plan = saved.plan;
                if self.title.is_none() {
                    self.title = saved.title;
                }
                self.thread = Some(saved.known);
            }
            // Sin el hilo queda la sesión del agente actual, como cualquier chat.
            Err(err) => tracing::warn!(%err, path = %path.display(), "no se pudo leer el hilo del chat"),
        }
    }

    pub(super) fn save_thread(&self, cx: &mut Context<Self>) {
        let (Some(known), Some(path)) = (&self.thread, thread_path(&self.uid)) else { return };
        // Aquí solo se copia; convertir a JSON y escribir va en segundo plano.
        let saved = Saved { known: known.clone(), title: self.title.clone(), plan: self.plan.clone(), turns: self.turns.iter().map(to_save).collect() };
        PENDING.lock().unwrap_or_else(|e| e.into_inner()).insert(path, saved);
        cx.background_executor().spawn(async { flush() }).detach();
    }

    /// El agente conectó. Si no pudo retomar su sesión, no conoce nada del hilo.
    pub(super) fn thread_connected(&mut self, session: &str, resumed: bool) {
        let key = self.key();
        let Some(thread) = &mut self.thread else { return };
        let known = thread.entry(key.to_string()).or_default();
        known.session = Some(session.to_string());
        if !resumed {
            known.seen = 0;
        }
    }

    /// Contexto que hay que anteponer a este mensaje, si el agente se perdió algo.
    pub(super) fn missing_context(&self, text: &str) -> Option<String> {
        let known = self.thread.as_ref()?.get(self.key())?;
        if known.seen >= self.turns.len() || is_command(text) {
            return None;
        }
        handoff(&self.turns, known.seen, self.launch.label, &self.plan, &self.launch.cwd)
    }

    /// El mensaje salió (su turno ya está en la lista): el agente está al día,
    /// salvo que un comando `/` haya dejado el contexto para el siguiente.
    pub(super) fn context_sent(&mut self, sent: bool, text: &str) {
        let (key, turns) = (self.key(), self.turns.len());
        let Some(known) = self.thread.as_mut().and_then(|t| t.get_mut(key)) else { return };
        let behind = known.seen + 1 < turns;
        if behind && !sent && is_command(text) {
            return;
        }
        self.context_undo = sent.then_some(known.seen);
        known.seen = turns;
    }

    /// El turno falló antes de responder: el contexto se manda otra vez con el próximo mensaje.
    pub(super) fn context_failed(&mut self) {
        let key = self.key();
        let Some(seen) = self.context_undo.take() else { return };
        if let Some(known) = self.thread.as_mut().and_then(|t| t.get_mut(key)) {
            known.seen = seen;
        }
    }

    /// Hasta qué turno conoce el hilo el agente actual.
    pub(super) fn context_seen(&self) -> Option<usize> {
        self.thread.as_ref()?.get(self.key()).map(|known| known.seen)
    }

    /// El mensaje no llegó a salir: el agente sigue sabiendo lo mismo que antes.
    pub(super) fn context_unsent(&mut self, seen: Option<usize>) {
        let key = self.key();
        self.context_undo = None;
        if let (Some(seen), Some(known)) = (seen, self.thread.as_mut().and_then(|t| t.get_mut(key))) {
            known.seen = seen;
        }
    }

    /// Se editó un mensaje: la conversación sigue desde el turno `pos` en una
    /// sesión nueva. Quien ya vio lo que se descartó también empezará de nuevo.
    /// Devuelve si el contexto lo lleva el hilo.
    pub(super) fn thread_forked(&mut self, pos: usize) -> bool {
        let key = self.key();
        let Some(thread) = &mut self.thread else { return false };
        thread.retain(|k, known| k == key || known.seen <= pos);
        thread.insert(key.to_string(), Known::default());
        true
    }

    /// La conversación de este chat no se pudo cargar: cambiar de agente ahora la perdería.
    pub(super) fn is_unloaded(&self) -> bool {
        self.launch.resume.is_some() && !self.has_turns() && !matches!(self.status, ChatStatus::Ready | ChatStatus::Connecting)
    }

    /// Elegir otro agente. Si el actual está trabajando, el cambio espera a que termine.
    pub fn request_agent(&mut self, harness: Harness, cx: &mut Context<Self>) {
        self.open_config = None;
        self.pending_agent = None;
        if harness == self.launch.harness {
            // Ya es el actual: solo se cancela el cambio pendiente.
        } else if matches!(self.status, ChatStatus::Running | ChatStatus::Connecting) {
            self.pending_agent = Some(harness);
        } else {
            self.switch_agent(harness, cx);
        }
        cx.notify();
    }

    /// Terminó el turno (o la conexión): primero el cambio de agente pendiente,
    /// luego los mensajes en cola.
    pub(super) fn run_next(&mut self, cx: &mut Context<Self>) {
        if self.switch_pending(cx) || self.hold.is_some() {
            return;
        }
        if !self.queue.is_empty() {
            let next = self.queue.remove(0);
            self.dispatch(next.text, next.images, cx);
        }
    }

    /// Hace el cambio de agente que estaba esperando, si lo hay.
    pub(super) fn switch_pending(&mut self, cx: &mut Context<Self>) -> bool {
        self.pending_agent.take().is_some_and(|harness| self.switch_agent(harness, cx))
    }

    /// Conecta el agente nuevo. El anterior sigue vivo hasta que el nuevo responda.
    fn switch_agent(&mut self, harness: Harness, cx: &mut Context<Self>) -> bool {
        if harness == self.launch.harness || self.is_unloaded() {
            return false;
        }
        let Some(agent) = self.agents.iter().find(|a| a.harness == harness).cloned() else { return false };
        let mut resume = None;
        // Una sesión retomada cuenta aunque el agente no haya repetido sus mensajes.
        if self.has_turns() || self.launch.resume.is_some() {
            let (key, turns) = (self.key().to_string(), self.turns.len());
            let session = self.session.clone().or_else(|| self.launch.resume.clone());
            let first = self.thread.is_none();
            let thread = self.thread.get_or_insert_default();
            let known = thread.entry(key).or_default();
            known.session = session;
            if first {
                known.seen = turns;
            }
            resume = thread.get(harness.key()).and_then(|k| k.session.clone());
        }
        let next = ChatLaunch {
            harness,
            label: harness.label(),
            program: agent.program,
            args: agent.args,
            resume,
            draft: None,
            lazy: false,
            ..self.launch.clone()
        };
        self.switching = Some(Switching {
            launch: std::mem::replace(&mut self.launch, next),
            client: self.client.take(),
            session: self.session.take(),
            config: std::mem::take(&mut self.config),
            commands: std::mem::take(&mut self.commands),
            usage: self.usage.take(),
            limits: self.limits.take(),
            missed: Vec::new(),
        });
        self.viewing = None;
        self.editing = None;
        self.suggestions.clear();
        self.asleep = false;
        self.context_undo = None;
        self.reconnects.clear();
        self.status = ChatStatus::Connecting;
        // Antes de que el proyecto anote el agente nuevo: si kuaky se cierra ya, el hilo está a salvo.
        self.save_thread(cx);
        cx.emit(ChatEvent::AgentChanged);
        cx.emit(ChatEvent::Status);
        self.connect(cx);
        cx.notify();
        true
    }

    /// El agente nuevo respondió: el anterior se cierra y el cambio queda anotado.
    pub(super) fn switch_done(&mut self) {
        let Some(prev) = self.switching.take() else { return };
        let stopped = self.close_unfinished();
        if self.has_turns() {
            let mut note = format!("{} → {}", prev.launch.label, self.launch.label);
            if stopped > 0 {
                note.push_str(&format!("\n{stopped} running subagent{} stopped.", if stopped == 1 { " was" } else { "s were" }));
            }
            self.current_turn().items.push(Item::Notice(note));
        }
    }

    /// Lo que el agente anterior dejó a medias se cerró con su proceso.
    /// Devuelve cuántos subagentes seguían corriendo.
    fn close_unfinished(&mut self) -> usize {
        for item in self.turns.iter_mut().flat_map(|t| t.items.iter_mut()) {
            if let Item::Tool(c) = item {
                if matches!(c.status.as_deref(), Some("pending" | "in_progress")) {
                    c.status = Some("failed".into());
                }
            }
        }
        let now = jiff::Timestamp::now();
        let running = self.subagent_times.values_mut().filter(|(_, done)| done.is_none());
        running.map(|(_, done)| *done = Some(now)).count()
    }

    /// El agente nuevo no arrancó: sigue el anterior, con su sesión intacta.
    /// `false` si no había a quién volver.
    pub(super) fn switch_failed(&mut self, error: &str, cx: &mut Context<Self>) -> bool {
        let Some(prev) = self.switching.take() else { return false };
        if prev.client.is_none() && prev.session.is_none() {
            return false;
        }
        let failed = self.launch.label;
        let key = self.key();
        if let Some(thread) = &mut self.thread {
            if thread.get(key).is_some_and(|k| k.session.is_none()) {
                thread.remove(key);
            }
        }
        self.launch = prev.launch;
        // Sin proceso vivo, el próximo mensaje lo despierta.
        self.asleep = prev.client.is_none();
        self.client = prev.client;
        self.session = prev.session;
        self.config = prev.config;
        self.commands = prev.commands;
        self.usage = prev.usage;
        self.limits = prev.limits;
        self.status = ChatStatus::Ready;
        for ev in prev.missed {
            self.on_event(ev, cx);
        }
        let mut note = format!("Could not switch to {failed}: {error}\nStill on {}.", self.launch.label);
        if !self.queue.is_empty() {
            note.push_str(" Your queued message was not sent: it goes out before your next one, or with Send now.");
        }
        self.current_turn().items.push(Item::Notice(note));
        self.save_thread(cx);
        cx.emit(ChatEvent::AgentChanged);
        cx.emit(ChatEvent::Status);
        cx.notify();
        true
    }

    /// Quién respondió el último turno (puede no ser ya el agente del chat).
    pub fn last_agent(&self) -> Option<String> {
        self.turns.last().map(|t| t.agent.clone()).filter(|a| !a.is_empty())
    }

    /// El texto de la caja nombra al agente actual.
    pub fn sync_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = Self::placeholder(self.launch.label, self.launch.organizer);
        self.input.update(cx, |s, cx| s.set_placeholder(text, window, cx));
    }

    /// Lo más reciente de la conversación en texto (para quien la menciona).
    pub(super) fn conversation_text(&self, max: usize) -> String {
        let text: String = self.turns.iter().enumerate().map(|(i, t)| turn_text(t, i + 1, false)).collect();
        tail(text.trim(), max)
    }

    pub fn read_thread(&self, turn: Option<usize>, offset: usize) -> Result<String, String> {
        read(&self.turns, turn, offset)
    }
}

#[cfg(test)]
mod tests {
    // Sin `super::*`: gpui_kit trae su propio `#[test]`.
    use super::{HANDOFF_CHARS, Item, Known, MAX_SAVED_TEXT, Participants, Saved, Turn, UserMsg, handoff, is_command, load, read, to_save, write};
    use kuaky_acp::{PermissionRequest, PlanEntry, ToolCall};
    use std::path::Path;

    fn turn(agent: &str, n: usize, user: &str, answer: &str) -> Turn {
        let user = UserMsg { text: user.into(), images: Vec::new(), n, at: jiff::Timestamp::UNIX_EPOCH, checkpoint: None };
        let mut t = Turn::new(Some(user), agent);
        t.items.push(Item::Agent(answer.to_string().into()));
        t
    }

    fn command(title: &str, exit: i64, output: &str) -> Item {
        Item::Tool(ToolCall { title: Some(title.into()), kind: Some("execute".into()), exit_code: Some(exit), output: Some(output.into()), ..Default::default() })
    }

    #[test]
    fn a_new_agent_gets_the_whole_thread() {
        let mut first = turn("Claude Code", 1, "haz el login", "listo");
        first.items.push(command("cargo test", 101, "\u{1b}[31mFAILED login\u{1b}[0m"));
        first.items.push(command("ls", 0, "salida sin interés"));
        first.items.push(Item::Thought("pienso en secreto".into()));
        first.record_file("/repo/src/login.rs".into(), None, "x".into());
        let plan = [PlanEntry { content: "Arreglar la prueba".into(), status: "in_progress".into() }];
        let text = handoff(&[first], 0, "Codex", &plan, Path::new("/repo")).unwrap();
        for expected in ["(Codex)", "with Claude Code", "User: haz el login", "Claude Code: listo", "cargo test → exit 101", "FAILED login", "- src/login.rs", "[~] Arreglar la prueba"] {
            assert!(text.contains(expected), "falta {expected:?} en:\n{text}");
        }
        for hidden in ["pienso en secreto", "salida sin interés", "\u{1b}", "left out", "First request"] {
            assert!(!text.contains(hidden), "sobra {hidden:?} en:\n{text}");
        }
    }

    #[test]
    fn a_returning_agent_gets_only_what_it_missed() {
        let turns = [turn("Claude Code", 1, "uno", "respuesta uno"), turn("Codex", 2, "dos", "respuesta dos")];
        let text = handoff(&turns, 1, "Claude Code", &[], Path::new("/repo")).unwrap();
        assert!(text.contains("You are back") && text.contains("continued with Codex") && text.contains("[2] Codex: respuesta dos"), "{text}");
        assert!(!text.contains("respuesta uno"), "{text}");
        assert!(handoff(&turns, 2, "Claude Code", &[], Path::new("/repo")).is_none(), "ya está al día");
    }

    #[test]
    fn long_threads_keep_the_newest_and_say_what_is_missing() {
        let long = "á".repeat(HANDOFF_CHARS / 2);
        let turns: Vec<Turn> = (1..=5).map(|n| turn("Claude Code", n, &format!("pedido {n}"), &long)).collect();
        let text = handoff(&turns, 0, "Codex", &[], Path::new("/repo")).unwrap();
        assert!(text.contains("## First request\npedido 1") && text.contains("pedido 5"), "conserva el objetivo y lo último");
        assert!(text.contains("Turns 1–4 are left out") && !text.contains("pedido 3"));
        assert!(text.chars().count() < HANDOFF_CHARS + 6_000);
        // Un solo turno más grande que el tope: se queda con su final.
        let huge = [turn("Claude Code", 1, "x", &format!("{}FIN", "a".repeat(HANDOFF_CHARS * 2)))];
        assert!(handoff(&huge, 0, "Codex", &[], Path::new("/repo")).unwrap().contains("FIN"));
    }

    #[test]
    fn slash_commands_are_not_paths() {
        assert!(is_command("/compact") && is_command("  /review todo"));
        assert!(!is_command("/Users/yo/archivo mira esto") && !is_command("hola /compact") && !is_command("/"));
    }

    #[test]
    fn read_lists_and_pages_turns() {
        let mut t = turn("Codex", 1, "corre las pruebas", "van");
        t.items.push(command("cargo test", 0, &"b".repeat(30_000)));
        let turns = [t];
        assert_eq!(read(&turns, None, 0).unwrap(), "[1] Codex · corre las pruebas");
        let page = read(&turns, Some(1), 0).unwrap();
        assert!(page.contains("continue with offset 20000"));
        assert!(!read(&turns, Some(1), 20_000).unwrap().contains("continue with offset"));
        assert!(read(&turns, Some(0), 0).is_err() && read(&turns, Some(2), 0).is_err());
    }

    #[test]
    fn thread_survives_a_restart() {
        let mut t = turn("Claude Code", 1, "hola", "respuesta");
        t.duration = Some(std::time::Duration::from_millis(1500));
        t.record_file("/repo/a.rs".into(), Some("a".into()), "b".into());
        t.items.push(Item::Permission { req: PermissionRequest { request_id: 7.into(), title: "¿Editar?".into(), options: Vec::new() }, answer: None });
        t.items.push(Item::Tool(ToolCall { id: "t1".into(), status: Some("in_progress".into()), ..Default::default() }));
        let known: Participants = [("claude".to_string(), Known { session: Some("s1".into()), seen: 9 })].into();
        let dir = std::env::temp_dir().join(format!("kuaky-thread-{}", std::process::id()));
        let path = dir.join("u1.json");
        t.record_file("/repo/enorme.lock".into(), None, "x".repeat(MAX_SAVED_TEXT + 1));
        write(&path, &Saved { known, title: Some("Login".into()), plan: Vec::new(), turns: vec![to_save(&t)] }).unwrap();
        let saved = load(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(saved.known["claude"], Known { session: Some("s1".into()), seen: 1 }, "no puede conocer más turnos de los que hay");
        assert_eq!(saved.title.as_deref(), Some("Login"));
        let t = &saved.turns[0];
        assert_eq!(t.files[Path::new("/repo/enorme.lock")], (None, String::new()), "queda el nombre, no el texto enorme");
        assert_eq!((t.agent.as_str(), t.user.as_ref().unwrap().text.as_str(), t.duration), ("Claude Code", "hola", Some(std::time::Duration::from_millis(1500))));
        assert_eq!(t.files[Path::new("/repo/a.rs")], (Some("a".into()), "b".into()));
        assert!(matches!(&t.items[1], Item::Permission { answer: Some(a), .. } if a == "cancelled"));
        assert!(matches!(&t.items[2], Item::Tool(c) if c.status.as_deref() == Some("failed")));
    }
}
