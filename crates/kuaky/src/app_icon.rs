//! El ícono de la app en el Dock: el oficial o uno de los alternos de la marca
//! (ver `docs/marca/MARCA.md`).
//!
//! El alterno se pone con la app corriendo y nunca se escribe en `kuaky.app`: eso
//! rompería su firma. Con la app cerrada, el Dock muestra el oficial.

use crate::state;
use gpui_kit::{App, Image, ImageFormat};
use std::sync::{Arc, LazyLock};

pub struct AppIcon {
    /// Lo que se guarda en los ajustes; vacío = el oficial.
    pub key: &'static str,
    pub label: &'static str,
    png: &'static [u8],
}

macro_rules! icon {
    ($key:literal, $label:literal, $file:literal) => {
        AppIcon { key: $key, label: $label, png: include_bytes!(concat!("../assets/app-icons/", $file)) }
    };
}

pub static ALL: [AppIcon; 6] = [
    icon!("", "kuaky", "oficial.png"),
    icon!("lines", "Three lines", "tres-lineas.png"),
    icon!("row", "In a row", "patos-en-fila.png"),
    icon!("face", "Face to face", "de-frente.png"),
    icon!("poster", "Poster", "cartel.png"),
    icon!("shapes", "Three shapes", "tres-formas.png"),
];

/// Solo en macOS: en Windows el ícono lo ponen el instalador y sus accesos directos.
pub const AVAILABLE: bool = cfg!(target_os = "macos");

/// Miniaturas, en el orden de [`ALL`].
pub fn thumbnails() -> &'static [Arc<Image>] {
    static CELL: LazyLock<Vec<Arc<Image>>> =
        LazyLock::new(|| ALL.iter().map(|i| Arc::new(Image::from_bytes(ImageFormat::Png, i.png.to_vec()))).collect());
    &CELL
}

/// El elegido; el oficial si lo guardado ya no existe.
fn find(key: &str) -> &'static AppIcon {
    ALL.iter().find(|i| i.key == key).unwrap_or(&ALL[0])
}

pub fn chosen(cx: &App) -> &'static AppIcon {
    find(&state::get(cx).settings.app_icon)
}

/// Al abrir: el oficial ya viene en la app, no hay nada que cambiar.
pub fn init(cx: &App) {
    let icon = chosen(cx);
    if !icon.key.is_empty() {
        show(icon);
    }
}

pub fn choose(key: &'static str, cx: &mut App) {
    state::update(cx, |s| s.settings.app_icon = key.to_string());
    show(chosen(cx));
}

#[cfg(target_os = "macos")]
fn show(icon: &AppIcon) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    let Some(main) = MainThreadMarker::new() else { return };
    // Sin imagen, el Dock vuelve al ícono de la app.
    let image = if icon.key.is_empty() { None } else { ns_image(icon) };
    // SAFETY: estamos en el hilo principal y la imagen vive hasta que AppKit la retiene.
    unsafe { NSApplication::sharedApplication(main).setApplicationIconImage(image.as_deref()) };
}

#[cfg(not(target_os = "macos"))]
fn show(_: &AppIcon) {}

#[cfg(target_os = "macos")]
fn ns_image(icon: &AppIcon) -> Option<objc2::rc::Retained<objc2_app_kit::NSImage>> {
    use objc2::AnyThread as _;
    objc2_app_kit::NSImage::initWithData(objc2_app_kit::NSImage::alloc(), &objc2_foundation::NSData::with_bytes(icon.png))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_or_empty_falls_back_to_the_official_one() {
        assert_eq!(find("").label, "kuaky");
        assert_eq!(find("ya-no-existe").label, "kuaky");
        assert_eq!(find("row").label, "In a row");
    }

    #[test]
    fn every_icon_is_a_square_png_with_its_own_key() {
        for (n, icon) in ALL.iter().enumerate() {
            let png = image::load_from_memory(icon.png).unwrap_or_else(|e| panic!("{}: {e}", icon.label));
            assert_eq!((png.width(), png.height()), (512, 512), "{}", icon.label);
            assert!(ALL[..n].iter().all(|other| other.key != icon.key), "clave repetida: {}", icon.key);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_dock_can_read_every_icon() {
        for icon in &ALL {
            let image = ns_image(icon).unwrap_or_else(|| panic!("AppKit no lee {}", icon.label));
            assert!(image.isValid(), "{}", icon.label);
        }
    }
}
