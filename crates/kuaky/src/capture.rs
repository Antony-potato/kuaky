//! Guarda la ventana como imagen, para las capturas del README y las de desarrollo.
//!
//! La ventana se dibuja fuera de la pantalla, así que no trae ni las esquinas ni los tres
//! botones que pone macOS: se añaden aquí.

use gpui_kit::{App, Window};
use image::{Rgba, RgbaImage};

/// Radio de las esquinas y centro de los botones (los pone `TitleBar::window_options`), en puntos.
const CORNER: f32 = 11.;
const BUTTONS: [(f32, [u8; 3]); 3] = [(16., [0xff, 0x5f, 0x57]), (36., [0xfe, 0xbc, 0x2e]), (56., [0x28, 0xc8, 0x40])];
const BUTTON_Y: f32 = 16.;
const BUTTON_RADIUS: f32 = 6.;
/// El filo de la ventana: sobre un fondo parecido al suyo no se sabría dónde acaba.
const EDGE: [u8; 3] = [0x80, 0x7a, 0x70];
const EDGE_ALPHA: f32 = 0.35;

/// `KUAKY_SCREENSHOT_SCALE=2` captura al doble, aunque la pantalla no sea Retina, y con el
/// acabado de una ventana de verdad.
pub fn save(path: &str, window: &mut Window, cx: &mut App) -> anyhow::Result<()> {
    let scale: Option<f32> = std::env::var("KUAKY_SCREENSHOT_SCALE").ok().and_then(|s| s.parse().ok());
    if let Some(scale) = scale {
        window.set_scale_factor(scale);
        set_drawable_size(window, scale)?;
    }
    window.refresh();
    window.draw(cx).clear(cx);
    let mut img = window.render_to_image()?;
    if let Some(scale) = scale {
        finish(&mut img, scale);
    }
    img.save(path)?;
    Ok(())
}

fn blend(px: &mut Rgba<u8>, color: [u8; 3], a: f32) {
    for (channel, value) in px.0.iter_mut().zip(color) {
        *channel = (*channel as f32 * (1. - a) + value as f32 * a).round() as u8;
    }
}

/// Cuánto cubre un círculo el píxel que está a `distance` de su centro (borde suave de un píxel).
fn cover(distance: f32, radius: f32) -> f32 {
    (radius - distance + 0.5).clamp(0., 1.)
}

fn finish(img: &mut RgbaImage, scale: f32) {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let corner = CORNER * scale;
    for (x, y, px) in img.enumerate_pixels_mut() {
        let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
        if y < 2. * BUTTON_Y * scale {
            for (cx, color) in BUTTONS {
                blend(px, color, cover((x - cx * scale).hypot(y - BUTTON_Y * scale), BUTTON_RADIUS * scale));
            }
        }
        let (dx, dy) = ((corner - x.min(w - x)).max(0.), (corner - y.min(h - y)).max(0.));
        // Distancia al borde, medida desde el centro de la esquina más cercana.
        let out = dx.hypot(dy);
        blend(px, EDGE, EDGE_ALPHA * (1. - cover(out, corner - scale)));
        if dx > 0. && dy > 0. {
            let Rgba([.., alpha]) = px;
            *alpha = (*alpha as f32 * cover(out, corner)).round() as u8;
        }
    }
}

/// GPUI dibuja la imagen del tamaño de la capa de Metal, que sigue a la pantalla.
#[cfg(target_os = "macos")]
fn set_drawable_size(window: &Window, scale: f32) -> anyhow::Result<()> {
    use objc2::{Encode, Encoding, msg_send, runtime::AnyObject};
    #[repr(C)]
    struct Size(f64, f64);
    // SAFETY: es la misma forma que `CGSize`.
    unsafe impl Encode for Size {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }
    let handle = raw_window_handle::HasWindowHandle::window_handle(window).map_err(|e| anyhow::anyhow!("{e}"))?;
    let raw_window_handle::RawWindowHandle::AppKit(handle) = handle.as_raw() else { anyhow::bail!("not an AppKit window") };
    let view = handle.ns_view.as_ptr() as *mut AnyObject;
    let size = window.viewport_size();
    let size = Size(f64::from(f32::from(size.width) * scale), f64::from(f32::from(size.height) * scale));
    // SAFETY: la vista vive mientras viva la ventana, y su capa es la `CAMetalLayer` de GPUI.
    unsafe {
        let layer: *mut AnyObject = msg_send![view, layer];
        let _: () = msg_send![layer, setDrawableSize: size];
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn set_drawable_size(_: &Window, _: f32) -> anyhow::Result<()> {
    anyhow::bail!("KUAKY_SCREENSHOT_SCALE only works on macOS")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_the_corners_and_draws_the_buttons() {
        let mut img = RgbaImage::from_pixel(400, 300, Rgba([20, 18, 15, 255]));
        finish(&mut img, 2.);
        assert_eq!(img.get_pixel(0, 0).0[3], 0);
        assert_eq!(img.get_pixel(399, 299).0[3], 0);
        assert_eq!(img.get_pixel(32, 32).0, [0xff, 0x5f, 0x57, 255]);
        assert_eq!(img.get_pixel(200, 150).0, [20, 18, 15, 255]);
    }
}
