//! Los agentes de esta computadora: buscarlos, instalarlos y saber si ya tienen sesión.
//! Lo usan la bienvenida (`welcome`) y Ajustes. Todo aquí tarda: se llama en segundo plano.

use crate::project::Harness;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Antigravity no se instala por comando: se baja de su página.
pub const ANTIGRAVITY_URL: &str = "https://antigravity.google";

/// Lo que tarda en contestar un agente al que se le pregunta por su sesión.
const ANSWER_WITHIN: Duration = Duration::from_secs(10);

/// Instalador oficial de cada agente (sin pedir nada en la terminal).
fn install_command(harness: Harness) -> Option<(&'static str, &'static [&'static str])> {
    Some(match harness {
        Harness::Claude if cfg!(windows) => ("powershell", &["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", "irm https://claude.ai/install.ps1 | iex"]),
        Harness::Claude => ("bash", &["-c", "curl -fsSL https://claude.ai/install.sh | bash"]),
        Harness::Codex => ("npm", &["install", "-g", "@openai/codex"]),
        Harness::Gemini => ("npm", &["install", "-g", "@google/gemini-cli"]),
        Harness::OpenCode => ("npm", &["install", "-g", "opencode-ai"]),
        Harness::Antigravity | Harness::Shell => return None,
    })
}

/// Se instala desde kuaky; si no, hay que ir a su página.
pub fn installs_here(harness: Harness) -> bool {
    install_command(harness).is_some()
}

/// Corre el instalador oficial. El error es una línea para enseñar tal cual.
pub fn install(harness: Harness) -> Result<(), String> {
    let (program, args) = install_command(harness).ok_or("Install it from its website")?;
    if kuaky_git::find_program(program).is_none() {
        return Err(if program == "npm" { "Needs Node.js (nodejs.org)".into() } else { format!("Needs {program}") });
    }
    let out = kuaky_git::command(program).args(args).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    Err(err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("Install failed").trim().to_string())
}

/// Los agentes que hay, con su programa. `custom` da la ruta puesta a mano en Ajustes.
pub fn detect(custom: impl Fn(Harness) -> Option<PathBuf>) -> HashMap<Harness, PathBuf> {
    Harness::AGENTS.into_iter().filter_map(|h| Some((h, custom(h).or_else(|| kuaky_git::find_agent(h.command()?))?))).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignIn {
    Yes,
    No,
    /// El agente no tiene cómo preguntarle: se sabrá con el primer mensaje.
    Unknown,
}

/// Le pregunta al propio agente. kuaky nunca lee sus credenciales.
pub fn sign_in(harness: Harness, program: &Path) -> SignIn {
    let args: &[&str] = match harness {
        Harness::Claude => &["auth", "status"],
        Harness::Codex => &["login", "status"],
        _ => return SignIn::Unknown,
    };
    match output_within(kuaky_git::command(&program.to_string_lossy()).args(args), ANSWER_WITHIN) {
        Some((ok, text)) => read_sign_in(harness, ok, &text),
        None => SignIn::Unknown,
    }
}

fn read_sign_in(harness: Harness, ok: bool, text: &str) -> SignIn {
    match harness {
        Harness::Claude => match serde_json::from_str::<serde_json::Value>(text).ok().and_then(|v| v.get("loggedIn")?.as_bool()) {
            Some(true) => SignIn::Yes,
            Some(false) => SignIn::No,
            // Una versión vieja, sin `auth status`.
            None => SignIn::Unknown,
        },
        Harness::Codex if text.to_lowercase().contains("not logged in") => SignIn::No,
        Harness::Codex if ok => SignIn::Yes,
        _ => SignIn::Unknown,
    }
}

/// Lo que se escribe en una terminal para iniciar sesión (abre el navegador).
pub fn login_command(harness: Harness, program: &Path) -> Option<String> {
    let args = match harness {
        Harness::Claude => "auth login",
        Harness::Codex => "login",
        _ => return None,
    };
    Some(format!("{} {args}", kuaky_git::shell_command(program)))
}

/// Salida y éxito de `cmd`, o `None` si no arranca o se pasa del tiempo.
fn output_within(cmd: &mut Command, limit: Duration) -> Option<(bool, String)> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().ok()?;
    let start = Instant::now();
    // Contestan un par de líneas: caben en la tubería, no hace falta irlas leyendo.
    while child.try_wait().ok()?.is_none() {
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let out = child.wait_with_output().ok()?;
    Some((out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))))
}

#[cfg(test)]
mod tests {
    use super::{SignIn, login_command, read_sign_in};
    use crate::project::Harness;
    use std::path::Path;

    #[test]
    fn reads_what_each_agent_answers() {
        let claude = |t: &str| read_sign_in(Harness::Claude, true, t);
        assert_eq!(claude(r#"{"loggedIn": true, "authMethod": "claude.ai"}"#), SignIn::Yes);
        assert_eq!(claude(r#"{"loggedIn": false, "authMethod": "none"}"#), SignIn::No);
        assert_eq!(claude("error: unknown command 'auth'"), SignIn::Unknown);
        assert_eq!(read_sign_in(Harness::Codex, true, "Logged in using ChatGPT"), SignIn::Yes);
        // Aunque algún día salga con éxito: manda lo que dice.
        assert_eq!(read_sign_in(Harness::Codex, true, "Not logged in"), SignIn::No);
        assert_eq!(read_sign_in(Harness::Codex, false, "Not logged in"), SignIn::No);
        assert_eq!(read_sign_in(Harness::Codex, false, "unrecognized subcommand"), SignIn::Unknown);
        assert_eq!(read_sign_in(Harness::Gemini, true, ""), SignIn::Unknown);
    }

    #[test]
    fn only_agents_that_can_be_asked_sign_in_here() {
        // En Windows la terminal es PowerShell: la ruta va entre comillas y con `&`.
        let claude = if cfg!(windows) { "& '/a/claude' auth login" } else { "/a/claude auth login" };
        assert_eq!(login_command(Harness::Claude, Path::new("/a/claude")).as_deref(), Some(claude));
        assert!(login_command(Harness::OpenCode, Path::new("/a/opencode")).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn an_agent_that_never_answers_does_not_hang_kuaky() {
        use super::output_within;
        use std::time::Duration;
        let quick = output_within(std::process::Command::new("sh").args(["-c", "echo hola; exit 1"]), Duration::from_secs(5));
        assert_eq!(quick, Some((false, "hola\n".into())));
        assert_eq!(output_within(std::process::Command::new("sleep").arg("30"), Duration::from_millis(120)), None);
    }
}
