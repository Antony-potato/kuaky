//! Mantiene al día el Claude Code de los chats.
//!
//! Los chats hablan con Claude por un adaptador (`claude-agent-acp`) que trae su propio Claude
//! Code, y un modelo nuevo solo sale con una versión que lo conozca. Antes kuaky usaba el que
//! hubiera bajado Zed, que no se actualiza si no abres Zed. Ahora baja el suyo de los releases
//! oficiales: revisa al abrir y cada 6 horas, y si hay uno más nuevo lo verifica, lo prueba y lo
//! deja en `kuaky_git::own_agents_dir()`. Los chats pasan a él sin perder la conversación
//! (`ChatView::renew_agent`).
//!
//! Si tienes tu propio `claude-agent-acp` en el PATH, se usa ese y aquí no se baja nada.

use gpui_kit::*;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const REPO: &str = "agentclientprotocol/claude-agent-acp";
const PROGRAM: &str = "claude-agent-acp";
/// Carpeta del adaptador dentro de `own_agents_dir()`.
const FOLDER: &str = "claude-acp";
const EVERY: Duration = Duration::from_secs(6 * 3600);

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Idle,
    Downloading,
    Failed(String),
}

#[derive(Default)]
pub struct Updates {
    status: Status,
    /// Revisando o bajando ahora mismo.
    busy: bool,
}

impl Global for Updates {}

/// Todavía puede aparecer el Claude Code de los chats: se está revisando o bajando.
pub fn is_busy(cx: &App) -> bool {
    cx.try_global::<Updates>().is_some_and(|u| u.busy)
}

pub fn status(cx: &App) -> Status {
    cx.try_global::<Updates>().map(|u| u.status.clone()).unwrap_or_default()
}

fn set(status: Status, busy: bool, cx: &mut App) {
    let now = cx.try_global::<Updates>();
    if now.is_none_or(|u| u.status != status || u.busy != busy) {
        cx.set_global(Updates { status, busy });
        cx.refresh_windows();
    }
}

/// Las capturas de desarrollo no bajan nada, salvo que se pida.
fn is_off() -> bool {
    std::env::var_os("KUAKY_SCREENSHOT").is_some() && std::env::var_os("KUAKY_DEMO_CLAUDE_UPDATE").is_none()
}

/// Empieza a revisar (una vez por proceso).
pub fn ensure_started(cx: &mut App) {
    if cx.has_global::<Loop>() {
        return;
    }
    cx.set_global(Loop);
    if is_off() {
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_secs(3)).await;
        cx.background_executor().spawn(async { remove_old(&kuaky_git::own_agents_dir().join(FOLDER)) }).await;
        loop {
            refresh(cx).await;
            cx.background_executor().timer(EVERY).await;
        }
    })
    .detach();
}

/// Ya se está revisando cada tanto.
struct Loop;

impl Global for Loop {}

/// Revisa ya, sin esperar a la siguiente vuelta: Claude Code se acaba de instalar y sin su
/// adaptador el primer chat no podría abrir.
pub fn check_now(cx: &mut App) {
    if !is_off() {
        cx.spawn(async move |cx| refresh(cx).await).detach();
    }
}

async fn refresh(cx: &mut AsyncApp) {
    let start = cx.update(|cx| {
        let start = !is_busy(cx) && crate::state::get(cx).settings.is_visible("claude");
        if start {
            set(status(cx), true, cx);
        }
        start
    });
    if !start {
        return;
    }
    let done = match cx.background_executor().spawn(async { check() }).await {
        Ok(Some(release)) => {
            tracing::info!(version = release.version, "bajando la versión nueva de Claude Code");
            cx.update(|cx| set(Status::Downloading, true, cx));
            let result = cx.background_executor().spawn(async move { install(&release, &kuaky_git::own_agents_dir()) }).await;
            if let Err(err) = &result {
                tracing::warn!(err = format!("{err:#}"), "no se pudo actualizar Claude Code");
            }
            Some(result.map_or_else(|e| Status::Failed(format!("{e:#}")), |_| Status::Idle))
        }
        Ok(None) => Some(Status::Idle),
        // Sin internet, por ejemplo: se sigue con la que hay.
        Err(err) => {
            tracing::info!(err = format!("{err:#}"), "no se pudo revisar si hay otra versión de Claude Code");
            None
        }
    };
    cx.update(|cx| set(done.unwrap_or_else(|| status(cx)), false, cx));
}

#[derive(Clone, Debug, PartialEq)]
struct Release {
    version: String,
    url: String,
    asset: String,
    sha256: String,
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    digest: Option<String>,
}

/// El paquete para esta computadora.
fn asset_name() -> Option<String> {
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        _ => return None,
    };
    Some(match std::env::consts::OS {
        "macos" => format!("{PROGRAM}-darwin-{arch}.zip"),
        "windows" => format!("{PROGRAM}-windows-{arch}.zip"),
        "linux" => format!("{PROGRAM}-linux-{arch}.tar.gz"),
        _ => return None,
    })
}

/// El último release, si es más nuevo que `current` y trae el paquete `asset` con su huella.
fn pick(json: &str, asset: &str, current: &str) -> anyhow::Result<Option<Release>> {
    let release: GithubRelease = serde_json::from_str(json)?;
    let version = release.tag_name.trim_start_matches('v').to_string();
    // Va en una ruta y en una dirección: solo números y puntos.
    anyhow::ensure!(!version.is_empty() && version.chars().all(|c| c.is_ascii_digit() || c == '.'), "odd version: {version}");
    if !crate::updater::newer(&version, current) {
        return Ok(None);
    }
    let Some(sha256) = release.assets.iter().find(|a| a.name == asset).and_then(|a| a.digest.as_deref()?.strip_prefix("sha256:")) else {
        return Ok(None);
    };
    Ok(Some(Release {
        url: format!("https://github.com/{REPO}/releases/download/{}/{asset}", release.tag_name),
        asset: asset.to_string(),
        sha256: sha256.to_ascii_lowercase(),
        version,
    }))
}

fn check() -> anyhow::Result<Option<Release>> {
    let Some(asset) = asset_name() else { return Ok(None) };
    if kuaky_git::find_program(PROGRAM).is_some() {
        return Ok(None);
    }
    let current = kuaky_git::find_agent(PROGRAM);
    // Sin Claude Code en esta computadora no hay nada que actualizar.
    if current.is_none() && kuaky_git::find_agent("claude").is_none() {
        return Ok(None);
    }
    let current = current.map(|p| kuaky_git::agent_version(&p)).unwrap_or_default();
    let current = current.iter().map(u64::to_string).collect::<Vec<_>>().join(".");
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let out = run(kuaky_git::command("curl").args(["-fsSL", "--max-time", "30", &url]))?;
    pick(&String::from_utf8_lossy(&out), &asset, &current)
}

fn run(cmd: &mut Command) -> anyhow::Result<Vec<u8>> {
    let out = cmd.output()?;
    anyhow::ensure!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(out.stdout)
}

/// Baja, verifica y prueba la versión nueva antes de ponerla donde la buscan los chats.
fn install(release: &Release, agents: &Path) -> anyhow::Result<()> {
    // Empieza con punto: `find_agent` no mira las descargas a medias.
    let work = agents.join(".download");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    let result = (|| {
        let file = work.join(&release.asset);
        run(kuaky_git::command("curl").args(["-fsSL", "--retry", "3", "--connect-timeout", "30", "-o"]).arg(&file).arg(&release.url))?;
        anyhow::ensure!(sha256(&file)? == release.sha256, "the download is damaged");
        let ready = unpack(&file, &work)?;
        let exe = ready.join(if cfg!(windows) { format!("{PROGRAM}.exe") } else { PROGRAM.into() });
        // Abre y contesta en esta computadora, o se queda la de antes.
        let path = vec![("PATH".to_string(), kuaky_git::login_path().to_string_lossy().into_owned())];
        drop(kuaky_acp::Client::spawn(&exe, &[], &work, &path)?);
        let dest = agents.join(FOLDER).join(&release.version);
        std::fs::create_dir_all(agents.join(FOLDER))?;
        let _ = std::fs::remove_dir_all(&dest);
        // Windows no la deja mover hasta que termina el proceso de la prueba.
        let mut tries = 0;
        while let Err(err) = std::fs::rename(&ready, &dest) {
            tries += 1;
            anyhow::ensure!(tries < 20, "could not put the new version in place: {err}");
            std::thread::sleep(Duration::from_millis(250));
        }
        anyhow::Ok(())
    })();
    let _ = std::fs::remove_dir_all(&work);
    result
}

/// `tar` abre también los `.zip` en macOS y Windows. Ahí se usa el del sistema: el de Git,
/// que puede ir antes en el PATH, no abre `.zip` y toma `C:` por otra computadora.
fn unpack(file: &Path, work: &Path) -> anyhow::Result<PathBuf> {
    let ready = work.join("unpacked");
    std::fs::create_dir_all(&ready)?;
    let tar = match std::env::var_os("SystemRoot").filter(|_| cfg!(windows)) {
        Some(root) => Path::new(&root).join("System32").join("tar.exe").to_string_lossy().into_owned(),
        None => "tar".to_string(),
    };
    run(kuaky_git::command(&tar).arg("-xf").arg(file).arg("-C").arg(&ready))?;
    Ok(ready)
}

fn sha256(file: &Path) -> anyhow::Result<String> {
    let mut file = std::fs::File::open(file)?;
    let (mut hash, mut buf) = (Sha256::new(), vec![0; 1 << 20]);
    loop {
        match file.read(&mut buf)? {
            0 => break,
            n => hash.update(&buf[..n]),
        }
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Borra las versiones anteriores que bajó kuaky (cada una ocupa casi 500 MB). Se llama al
/// abrir: los chats de esta vez ya arrancan con la última.
fn remove_old(folder: &Path) {
    let mut versions: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().filter_map(Result::ok).map(|e| e.path()).filter(|p| p.is_dir()).collect();
    versions.sort_by_key(|dir| kuaky_git::agent_version(&dir.join(PROGRAM)));
    versions.pop();
    for dir in versions.into_iter().filter(|dir| !in_use(dir)) {
        if let Err(err) = std::fs::remove_dir_all(&dir) {
            tracing::info!(%err, dir = %dir.display(), "no se pudo borrar una versión vieja de Claude Code");
        }
    }
}

/// Algún proceso corre desde `dir` (otro kuaky abierto). Ante la duda, sí.
#[cfg(unix)]
fn in_use(dir: &Path) -> bool {
    match run(kuaky_git::command("ps").args(["-axo", "command="])) {
        Ok(out) => String::from_utf8_lossy(&out).contains(&*dir.to_string_lossy()),
        Err(_) => true,
    }
}

/// Windows no deja mover una carpeta con un programa abierto.
#[cfg(not(unix))]
fn in_use(dir: &Path) -> bool {
    let aside = dir.with_extension("old");
    std::fs::rename(dir, &aside).and_then(|_| std::fs::rename(&aside, dir)).is_err()
}

#[cfg(test)]
mod tests {
    // No `super::*`: trae el `test` de GPUI.
    use super::{PROGRAM, pick, remove_old, sha256};

    const LATEST: &str = r#"{"tag_name":"v0.119.2","assets":[
        {"name":"claude-agent-acp-darwin-arm64.zip","digest":"sha256:0A17"},
        {"name":"claude-agent-acp-linux-x64.tar.gz","digest":null}]}"#;

    #[test]
    fn picks_only_newer_releases_with_a_checksum() {
        let mac = "claude-agent-acp-darwin-arm64.zip";
        let got = pick(LATEST, mac, "0.110.0").unwrap().unwrap();
        assert_eq!((got.version.as_str(), got.sha256.as_str()), ("0.119.2", "0a17"));
        assert_eq!(got.url, "https://github.com/agentclientprotocol/claude-agent-acp/releases/download/v0.119.2/claude-agent-acp-darwin-arm64.zip");
        // Sin ninguna instalada también se baja.
        assert!(pick(LATEST, mac, "").unwrap().is_some());
        assert!(pick(LATEST, mac, "0.119.2").unwrap().is_none());
        assert!(pick(LATEST, mac, "0.120.0").unwrap().is_none());
        assert!(pick(LATEST, "claude-agent-acp-linux-x64.tar.gz", "0.110.0").unwrap().is_none());
        assert!(pick(r#"{"tag_name":"v../../x","assets":[]}"#, mac, "0.1.0").is_err());
    }

    #[test]
    fn hashes_files_and_keeps_only_the_last_version() {
        let root = std::env::temp_dir().join(format!("kuaky-claude-upd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for v in ["0.99.1", "0.119.2", "0.119.10"] {
            std::fs::create_dir_all(root.join(v)).unwrap();
            std::fs::write(root.join(v).join(PROGRAM), "abc").unwrap();
        }
        assert_eq!(sha256(&root.join("0.99.1").join(PROGRAM)).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        remove_old(&root);
        let left: Vec<_> = std::fs::read_dir(&root).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["0.119.10"]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
