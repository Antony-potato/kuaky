//! PATH del shell de login.
//!
//! Una app abierta desde el Dock de macOS recibe un PATH mínimo
//! (`/usr/bin:/bin:…`), sin Homebrew ni las rutas de tus herramientas. Para
//! encontrar `gh`, `claude`, `codex` o `agy` se pregunta una vez al shell de
//! login cuál es su PATH.

use std::{
    ffi::OsString,
    path::PathBuf,
    process::{Command, Stdio},
    sync::OnceLock,
};

static PATH: OnceLock<OsString> = OnceLock::new();

/// PATH completo del usuario (el del proceso más el del shell de login).
pub fn login_path() -> &'static OsString {
    PATH.get_or_init(|| {
        let current = std::env::var_os("PATH").unwrap_or_default();
        let mut dirs: Vec<PathBuf> = shell_path().map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
        for d in std::env::split_paths(&current) {
            if !dirs.contains(&d) {
                dirs.push(d);
            }
        }
        std::env::join_paths(dirs).unwrap_or(current)
    })
}

#[cfg(unix)]
fn shell_path() -> Option<OsString> {
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".into());
    // Marcadores para ignorar lo que impriman los archivos de inicio del shell.
    let out = Command::new(shell)
        .args(["-l", "-i", "-c", "printf '__KUAKY__%s__KUAKY__' \"$PATH\""])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let start = text.find("__KUAKY__")? + "__KUAKY__".len();
    let end = start + text[start..].find("__KUAKY__")?;
    Some(OsString::from(&text[start..end]))
}

#[cfg(windows)]
fn shell_path() -> Option<OsString> {
    None
}

/// Ruta completa de un programa usando el PATH de login.
pub fn find_program(name: &str) -> Option<PathBuf> {
    let exts: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat", ""] } else { &[""] };
    std::env::split_paths(login_path()).find_map(|dir| {
        exts.iter()
            .map(|ext| dir.join(format!("{name}{ext}")))
            .find(|p| p.is_file())
    })
}

/// Busca la CLI de un agente: primero en el PATH de login y luego en las
/// carpetas donde otros editores instalan agentes (p. ej. Zed guarda Claude
/// Code en `external_agents/registry/claude-acp/<versión>/claude`) y en la de los que
/// baja kuaky ([`own_agents_dir`]).
pub fn find_agent(name: &str) -> Option<PathBuf> {
    if let Some(p) = find_program(name) {
        return Some(p);
    }
    let exe = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    let registries = zed_agent_registries().into_iter().chain([own_agents_dir()]);
    let mut candidates: Vec<PathBuf> = newest_in(registries, &exe).into_iter().collect();
    let home = home_dir();
    candidates.extend(
        [".claude/local", ".local/bin", ".bun/bin", ".npm-global/bin"]
            .iter()
            .map(|d| home.join(d).join(&exe))
            .filter(|p| p.is_file()),
    );
    // La versión instalada más reciente.
    candidates.into_iter().max_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())
}

/// La versión más alta de `exe` en carpetas con la forma `<registro>/<agente>/<versión>/<exe>`.
/// Las que empiezan con punto son descargas a medias.
fn newest_in(registries: impl IntoIterator<Item = PathBuf>, exe: &str) -> Option<PathBuf> {
    let inside = |dir: PathBuf| {
        let entries = std::fs::read_dir(dir).into_iter().flatten().filter_map(Result::ok);
        entries.filter(|e| !e.file_name().to_string_lossy().starts_with('.')).map(|e| e.path())
    };
    registries
        .into_iter()
        .flat_map(inside)
        .flat_map(inside)
        .map(|version| version.join(exe))
        .filter(|p| p.is_file())
        .max_by_key(|p| agent_version(p))
}

/// La versión de un agente según su carpeta: `0.119.2` (kuaky) o `v_0.110.0_11b2…` (Zed).
pub fn agent_version(program: &std::path::Path) -> Vec<u64> {
    let folder = program.parent().and_then(|p| p.file_name()).unwrap_or_default().to_string_lossy();
    let number = folder.trim_start_matches(['v', '_']).split('_').next().unwrap_or_default();
    number.split('.').map_while(|n| n.parse().ok()).collect()
}

/// Donde kuaky guarda los agentes que baja: `<agente>/<versión>/`.
pub fn own_agents_dir() -> PathBuf {
    let home = home_dir();
    let data = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| home.join("AppData/Local"))
    } else {
        home.join(".local/share")
    };
    data.join("kuaky/agents")
}

fn zed_agent_registries() -> Vec<PathBuf> {
    let home = home_dir();
    let mut dirs = vec![
        home.join("Library/Application Support/Zed/external_agents/registry"),
        home.join(".local/share/zed/external_agents/registry"),
    ];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join("Zed/external_agents/registry"));
    }
    dirs
}

fn home_dir() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// Texto para ejecutar `path` desde el shell, con comillas si hace falta.
pub fn shell_command(path: &std::path::Path) -> String {
    let s = path.to_string_lossy();
    if cfg!(windows) {
        format!("& {}", shell_quote(&s))
    } else if s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c)) {
        s.into_owned()
    } else {
        shell_quote(&s)
    }
}

/// `text` entre comillas, como un solo argumento del shell (PowerShell en Windows).
pub fn shell_quote(text: &str) -> String {
    let quote = if cfg!(windows) { "''" } else { "'\\''" };
    format!("'{}'", text.replace('\'', quote))
}

/// La ruta real de `path` (sin enlaces ni `..`), o la misma si no existe. En Windows, sin el
/// `\\?\` que agrega `canonicalize`: ni git ni `cmd` (los agentes de npm) aceptan esa forma.
pub fn real_path(path: &std::path::Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// `Command` con el PATH de login y sin abrir consola en Windows.
pub fn command(program: &str) -> Command {
    let resolved = find_program(program).map(|p| p.into_os_string()).unwrap_or_else(|| program.into());
    let mut cmd = Command::new(resolved);
    cmd.env("PATH", login_path());
    cmd.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::{agent_version, newest_in, real_path};
    use std::path::Path;

    #[test]
    fn real_paths_are_usable_by_other_programs() {
        let dir = real_path(&std::env::temp_dir());
        assert!(dir.is_dir() && dir.is_absolute());
        assert!(!dir.to_string_lossy().starts_with(r"\\?\"), "{}", dir.display());
        assert_eq!(real_path(Path::new("/no/such/kuaky")), Path::new("/no/such/kuaky"));
    }

    #[test]
    fn picks_the_highest_agent_version() {
        assert_eq!(agent_version(Path::new("/x/claude-acp/v_0.110.0_11b278_d8e7/claude-agent-acp")), [0, 110, 0]);
        assert_eq!(agent_version(Path::new("/x/claude-acp/0.119.2/claude-agent-acp")), [0, 119, 2]);

        let root = std::env::temp_dir().join(format!("kuaky-agents-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["zed/claude-acp/v_0.99.1_aa", "own/claude-acp/0.119.2", "own/claude-acp/0.119.10", "own/.download/0.200.0"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join("agent"), "").unwrap();
        }
        let found = newest_in([root.join("zed"), root.join("own"), root.join("missing")], "agent");
        assert_eq!(found, Some(root.join("own/claude-acp/0.119.10/agent")));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
