//! Al cerrar un chat o la app no queda vivo el agente que lanzó el adaptador.

use kuaky_acp::{Client, close_all};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// `tasklist` tarda en contestar.
const SOON: Duration = Duration::from_millis(if cfg!(windows) { 2000 } else { 500 });

fn open(name: &str, stubborn: bool) -> (anyhow::Result<Client>, PathBuf) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/mock_agent.py");
    let pid_file = std::env::temp_dir().join(format!("kuaky-acp-{}-{name}", std::process::id()));
    let mut env = vec![("KUAKY_MOCK_CHILD".to_string(), pid_file.to_string_lossy().into_owned())];
    if stubborn {
        env.push(("KUAKY_MOCK_STUBBORN".into(), "1".into()));
    }
    (Client::spawn(Path::new(if cfg!(windows) { "python" } else { "python3" }), &[script.to_string_lossy().into_owned()], &std::env::temp_dir(), &env), pid_file)
}

fn child_of(pid_file: &Path) -> u32 {
    let pid = std::fs::read_to_string(pid_file).unwrap().parse().unwrap();
    let _ = std::fs::remove_file(pid_file);
    pid
}

#[cfg(unix)]
fn alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

#[cfg(windows)]
fn alive(pid: u32) -> bool {
    let out = std::process::Command::new("tasklist").args(["/NH", "/FO", "CSV", "/FI", &format!("PID eq {pid}")]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

fn ends_within(pid: u32, limit: Duration) -> bool {
    let start = Instant::now();
    while alive(pid) {
        if start.elapsed() > limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

// Una sola prueba: `close_all` cierra los de todo el proceso.
#[test]
fn closing_takes_the_whole_agent() {
    // Cerrar un chat no hace esperar, aunque el agente se resista.
    let (chat, file) = open("chat", true);
    let agent = child_of(&file);
    assert!(alive(agent));
    let start = Instant::now();
    drop(chat.unwrap());
    assert!(start.elapsed() < Duration::from_millis(500));
    assert!(ends_within(agent, Duration::from_secs(5)));

    // Cerrar la app los termina a todos antes de volver.
    let (easy, file) = open("easy", false);
    let first = child_of(&file);
    let (stubborn, file) = open("stubborn", true);
    let second = child_of(&file);
    assert!(alive(first) && alive(second));
    close_all();
    assert!(ends_within(first, SOON) && ends_within(second, SOON));
    drop((easy, stubborn));

    // Y ya no se abre otro.
    assert!(open("late", false).0.is_err());
}
