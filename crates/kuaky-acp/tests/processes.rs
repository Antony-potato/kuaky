//! Al cerrar un chat o la app no queda vivo el agente que lanzó el adaptador.
#![cfg(unix)]

use kuaky_acp::{Client, close_all};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn open(name: &str, stubborn: bool) -> (anyhow::Result<Client>, PathBuf) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/mock_agent.py");
    let pid_file = std::env::temp_dir().join(format!("kuaky-acp-{}-{name}", std::process::id()));
    let mut env = vec![("KUAKY_MOCK_CHILD".to_string(), pid_file.to_string_lossy().into_owned())];
    if stubborn {
        env.push(("KUAKY_MOCK_STUBBORN".into(), "1".into()));
    }
    (Client::spawn(Path::new("python3"), &[script.to_string_lossy().into_owned()], &std::env::temp_dir(), &env), pid_file)
}

fn child_of(pid_file: &Path) -> i32 {
    let pid = std::fs::read_to_string(pid_file).unwrap().parse().unwrap();
    let _ = std::fs::remove_file(pid_file);
    pid
}

fn alive(pid: i32) -> bool {
    unsafe { libc::kill(pid, 0) == 0 }
}

fn ends_within(pid: i32, limit: Duration) -> bool {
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
    assert!(ends_within(first, Duration::from_millis(500)) && ends_within(second, Duration::from_millis(500)));
    drop((easy, stubborn));

    // Y ya no se abre otro.
    assert!(open("late", false).0.is_err());
}
