//! Los procesos de los agentes. Un adaptador (`claude-agent-acp`) lanza a su vez al
//! agente, así que terminar solo el adaptador dejaba a este trabajando sin nadie que
//! lo viera. Cada adaptador va en su propio grupo y se cierra el grupo entero. En
//! Windows el grupo es un "job", que además se cierra solo si kuaky se cae.

use std::{
    io,
    process::{Child, Command},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// Lo que se espera a que un agente guarde y termine antes de forzarlo.
const GRACE: Duration = Duration::from_secs(2);

pub(crate) type Agent = Arc<Process>;

pub(crate) struct Process {
    child: Mutex<Child>,
    #[cfg(windows)]
    job: Option<std::os::windows::io::OwnedHandle>,
}

impl Process {
    pub(crate) fn child(&self) -> MutexGuard<'_, Child> {
        lock(&self.child)
    }
}

struct Running {
    agents: Vec<Agent>,
    /// La app se está cerrando: ya no se abre ninguno.
    closing: bool,
}

static RUNNING: Mutex<Running> = Mutex::new(Running { agents: Vec::new(), closing: false });

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Lanza un agente y lo anota para poder cerrarlo.
pub(crate) fn start(cmd: &mut Command) -> io::Result<Agent> {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(cmd, 0);
    // Con la lista tomada, uno que arranca justo al cerrar no se escapa.
    let mut running = lock(&RUNNING);
    if running.closing {
        return Err(io::Error::other("kuaky is closing"));
    }
    let child = cmd.spawn()?;
    let agent = Arc::new(Process {
        #[cfg(windows)]
        job: job_for(&child),
        child: Mutex::new(child),
    });
    running.agents.push(agent.clone());
    Ok(agent)
}

/// Cierra un agente sin hacer esperar a quien lo pide.
pub(crate) fn stop(agent: Agent) {
    // Ya terminado por `close_all`: su número podría ser de otro programa.
    if !lock(&RUNNING).agents.iter().any(|a| Arc::ptr_eq(a, &agent)) {
        return;
    }
    ask_to_end(&agent);
    std::thread::spawn(move || {
        finish(std::slice::from_ref(&agent));
        lock(&RUNNING).agents.retain(|a| !Arc::ptr_eq(a, &agent));
    });
}

/// Cierra todos los agentes y espera a que terminen (como mucho [`GRACE`]). Para
/// cuando se cierra la app: después de esto no se puede abrir ninguno.
pub fn close_all() {
    let agents = {
        let mut running = lock(&RUNNING);
        running.closing = true;
        std::mem::take(&mut running.agents)
    };
    agents.iter().for_each(ask_to_end);
    finish(&agents);
}

fn finish(agents: &[Agent]) {
    let deadline = Instant::now() + GRACE;
    while agents.iter().any(is_alive) {
        if Instant::now() >= deadline {
            agents.iter().filter(|a| is_alive(a)).for_each(force);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    for agent in agents {
        let _ = agent.child().wait();
    }
}

#[cfg(unix)]
fn signal(agent: &Agent, signal: i32) -> bool {
    let group = agent.child().id() as libc::pid_t;
    // SAFETY: `killpg` solo recibe números; el grupo es el que creó `start`.
    unsafe { libc::killpg(group, signal) == 0 }
}

#[cfg(unix)]
fn ask_to_end(agent: &Agent) {
    signal(agent, libc::SIGTERM);
}

#[cfg(unix)]
fn force(agent: &Agent) {
    signal(agent, libc::SIGKILL);
}

/// Queda alguien del grupo, aunque el adaptador ya haya terminado.
#[cfg(unix)]
fn is_alive(agent: &Agent) -> bool {
    let _ = agent.child().try_wait();
    signal(agent, 0)
}

/// Un "job" con el agente y todo lo que lance, que termina al soltarlo.
#[cfg(windows)]
fn job_for(child: &Child) -> Option<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::JobObjects::*;
    // SAFETY: `job` es nuestro (lo cierra `OwnedHandle`), `limits` vive durante la llamada y
    // el proceso sigue abierto mientras exista `child`.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return None;
        }
        let job = OwnedHandle::from_raw_handle(job);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        // `BREAKAWAY_OK`: hay herramientas que fallan si no pueden lanzar algo aparte.
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
        let size = size_of_val(&limits) as u32;
        let ready = SetInformationJobObject(job.as_raw_handle(), JobObjectExtendedLimitInformation, (&raw const limits).cast(), size) != 0
            && AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) != 0;
        ready.then_some(job)
    }
}

/// En Windows no hay señales: se termina el job entero, aunque el adaptador ya no esté.
#[cfg(windows)]
fn ask_to_end(agent: &Agent) {
    use std::os::windows::io::AsRawHandle;
    if let Some(job) = &agent.job {
        // SAFETY: el job sigue abierto mientras exista `agent`.
        unsafe { windows_sys::Win32::System::JobObjects::TerminateJobObject(job.as_raw_handle(), 1) };
    } else {
        force(agent);
    }
}

#[cfg(windows)]
fn force(agent: &Agent) {
    let _ = agent.child().kill();
}

#[cfg(windows)]
fn is_alive(agent: &Agent) -> bool {
    matches!(agent.child().try_wait(), Ok(None))
}
