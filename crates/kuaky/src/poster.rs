//! El cartel de la bienvenida: el logo en grande y una cámara que se acerca.
//!
//! Hay un solo movimiento. La profundidad `z` va de 0 a 2, un entero por paso, y todo sale
//! de ella: al avanzar, la cámara se mete en el pico hasta que su color llena la ventana y
//! es el fondo del paso siguiente, y dentro crece el pico que sigue. Volver es alejarse por
//! el mismo camino. Por eso se puede cortar y regresar a medias sin saltos.
//!
//! La raya roja del logo es siempre el botón. Nunca se estira: 4 a 1, de cualquier tamaño.
//!
//! Usa los colores de la marca (docs/marca/MARCA.md) y no los del tema, como el pato.

use crate::motion::{self, mix};
use gpui_kit::{Bounds, FontWeight, Hsla, Path, PathBuilder, Pixels, Window, point, px, rgb};

/// Medidas del boceto. Todo lo demás es proporción.
const MOCK: (f32, f32) = (1360., 850.);
/// En pantallas enormes el dibujo crece con la ventana; las letras, hasta aquí.
const MAX_TEXT: f32 = 1.35;

/// Desde dónde se mete la cámara: el punto con más pico alrededor (unidades del logo).
const HEART: (f32, f32) = (174.6, 108.);
/// Radio del círculo más grande que cabe ahí.
const ROOM: f32 = 16.5;

/// Alto y ancho de la raya roja.
pub const BAR_RATIO: f32 = 4.;
/// La raya antes de ser botón: el cursor `_` del logo.
const CURSOR: f32 = 0.13;

pub struct Colors {
    /// Fondo, letra y letra secundaria de cada paso.
    pub ground: [Hsla; 3],
    pub ink: [Hsla; 3],
    pub muted: [Hsla; 3],
    beak: Hsla,
    pub red: Hsla,
    pub on_red: Hsla,
}

impl Colors {
    pub fn new(dark: bool) -> Self {
        let c = |hex: u32| Hsla::from(rgb(hex));
        let (sumi, pluma, papel, tinta) = (c(0x14120f), c(0xefe8d8), c(0xf3ecdd), c(0x1b1915));
        let (ceniza, tierra, pico) = (c(0xa89d8a), c(0x5e574b), c(0xd99a3c));
        let on_beak = c(0x3a2a0f);
        // El último fondo es el color de la cabeza: el contrario del tema.
        if dark {
            Self { ground: [sumi, pico, pluma], ink: [pluma, sumi, tinta], muted: [ceniza, on_beak, tierra], beak: pico, red: c(0xd1402a), on_red: c(0xfffaf0) }
        } else {
            Self { ground: [papel, pico, sumi], ink: [tinta, sumi, pluma], muted: [tierra, on_beak, ceniza], beak: c(0xb7791f), red: c(0xc8371f), on_red: c(0xfffaf0) }
        }
    }
}

/// Un logo puesto en la ventana: dónde cae su (0, 0) y cuánto mide una unidad.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cam {
    x: f32,
    y: f32,
    s: f32,
}

impl Cam {
    pub fn at(self, (x, y): (f32, f32)) -> (f32, f32) {
        (self.x + x * self.s, self.y + y * self.s)
    }

    fn unit(self, p: (f32, f32)) -> (f32, f32) {
        ((p.0 - self.x) / self.s, (p.1 - self.y) / self.s)
    }

    /// ¿`p` cae dentro del pico? (a menos de medio trazo de su línea)
    fn beak_covers(self, p: (f32, f32)) -> bool {
        let (x, y) = self.unit(p);
        let to_segment = |a: (f32, f32), b: (f32, f32)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let t = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy)).clamp(0., 1.);
            (x - a.0 - t * dx).hypot(y - a.1 - t * dy)
        };
        to_segment((142., 72.), (178., 108.)).min(to_segment((178., 108.), (142., 144.))) <= 14.142
    }

    fn head_covers(self, p: (f32, f32)) -> bool {
        let (x, y) = self.unit(p);
        (x - 64.).hypot(y - 108.) <= 64.
    }

    /// Con el corazón del pico en `p`.
    fn centered(p: (f32, f32), s: f32) -> Self {
        Self { x: p.0 - HEART.0 * s, y: p.1 - HEART.1 * s, s }
    }
}

fn between(a: (f32, f32), b: (f32, f32), t: f32) -> (f32, f32) {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// El cartel en una ventana de este tamaño.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub w: f32,
    pub h: f32,
    /// Escala del dibujo y de los márgenes.
    pub k: f32,
    /// Escala de las letras y de la raya.
    pub u: f32,
}

impl Frame {
    pub fn new(w: f32, h: f32) -> Self {
        let k = (w / MOCK.0).min(h / MOCK.1);
        Self { w, h, k, u: k.min(MAX_TEXT) }
    }

    /// Dónde va el texto de cada paso: izquierda, arriba y ancho.
    pub fn column(&self, step: usize) -> (f32, f32, f32) {
        if step < 2 {
            let left = self.w * 716. / MOCK.0;
            (left, 112. * self.k, (560. * self.u).min(self.w - left - 40. * self.k))
        } else {
            (96. * self.k, 104. * self.k, self.w - 192. * self.k)
        }
    }

    pub fn bar(&self, z: f32) -> Rect {
        let of = |left: f32, bottom: f32, w: f32| {
            let (w, h) = (w * self.u, w * self.u / BAR_RATIO);
            Rect { x: left, y: self.h - bottom * self.k - h, w, h }
        };
        let (a, b) = (of(self.column(0).0, 72., 440.), of(self.column(2).0, 80., 640.));
        let t = (z - 1.).clamp(0., 1.);
        let mid = |a: f32, b: f32| a + (b - a) * t;
        Rect { x: mid(a.x, b.x), y: mid(a.y, b.y), w: mid(a.w, b.w), h: mid(a.h, b.h) }
    }

    /// La raya creciendo desde el cursor (0) hasta ser botón (1), apoyada en su esquina.
    pub fn grown(bar: Rect, t: f32) -> Rect {
        let k = CURSOR + (1. - CURSOR) * t;
        Rect { x: bar.x, y: bar.y + bar.h * (1. - k), w: bar.w * k, h: bar.h * k }
    }

    /// El logo del paso 1, y el pico del paso 2.
    pub fn logo(&self) -> Cam {
        self.rest(-322., -78., 5.)
    }

    fn next_beak(&self) -> Cam {
        self.rest(-1112., -458., 9.)
    }

    fn rest(&self, x: f32, y: f32, s: f32) -> Cam {
        Cam { x: x * self.k, y: self.h / 2. + (y - MOCK.1 / 2.) * self.k, s: s * self.k }
    }

    /// Lo que mide una unidad cuando el pico ya tapa las cuatro esquinas.
    fn flooded(&self) -> f32 {
        self.w.hypot(self.h) / 2. / ROOM * 1.06
    }

    /// La cámara metiéndose en el pico de `from`. El zoom es exponencial: se siente parejo.
    fn dive(&self, from: Cam, t: f32) -> Cam {
        let s = from.s * (self.flooded() / from.s).powf(t);
        Cam::centered(between(from.at(HEART), (self.w / 2., self.h / 2.), t), s)
    }

    /// Con la cámara en `z`, de qué paso es el color que hay detrás de `p`. Con eso, lo que va
    /// sobre la barra de título se lee siempre, también mientras el dibujo le pasa por encima.
    pub fn behind(&self, z: f32, p: (f32, f32)) -> usize {
        let step = (z.max(0.).floor() as usize).min(2);
        let t = z - step as f32;
        let from = if step == 0 { self.logo() } else { self.next_beak() };
        let cam = self.dive(from, t);
        match step {
            0 if cam.head_covers(p) || (t > 0. && self.born(t).beak_covers(p)) => 2,
            0 | 1 if cam.beak_covers(p) => step + 1,
            _ => step,
        }
    }

    /// El pico siguiente, que crece dentro del que se está abriendo.
    fn born(&self, t: f32) -> Cam {
        let (a, b) = (self.logo(), self.next_beak());
        let ratio = self.flooded() / a.s;
        let grown = (ratio.powf(t) - 1.) / (ratio - 1.);
        Cam::centered(between(a.at(HEART), b.at(HEART), t), b.s * grown)
    }
}

/// Lo que hace la cabeza aparte de la cámara.
#[derive(Clone, Copy)]
pub struct Pose {
    /// Entrada, la primera vez: 0..1.
    pub intro: f32,
    /// Hacia dónde mira, en unidades del logo.
    pub gaze: (f32, f32),
    /// Párpado: 0 cerrado, 1 abierto.
    pub open: f32,
}

#[derive(Clone, Copy, Debug)]
enum Shape {
    Head { cam: Cam, gaze: (f32, f32), open: f32 },
    /// El fondo detrás del ojo.
    Socket(Cam),
    Beak(Cam),
}

/// Todo lo que se pinta con la cámara en `z`, de atrás para adelante.
pub struct Scene {
    ground: Hsla,
    shapes: Vec<(Shape, Hsla)>,
}

impl Scene {
    pub fn new(frame: &Frame, colors: &Colors, z: f32, pose: Pose) -> Self {
        let mut shapes = Vec::new();
        let step = (z.max(0.).floor() as usize).min(2);
        let t = z - step as f32;
        // La cabeza entera es del color del último fondo: por ahí sigue la cámara.
        let head = colors.ground[2];
        match step {
            0 => {
                let mut cam = frame.dive(frame.logo(), t);
                // Entra la cabeza desde la izquierda y luego le sale el pico.
                cam.x -= 330. * frame.k * (1. - motion::part(pose.intro, 0., 0.56));
                let mut beak = cam;
                beak.x -= 70. * cam.s * (1. - motion::overshoot((pose.intro - 0.3) / 0.36));
                let wake = motion::part(pose.intro, 0.6, 0.8);
                shapes.push((Shape::Beak(beak), mix(colors.beak, colors.ground[1], t)));
                if pose.intro < 1. {
                    // Mientras el pico sale de atrás de la cabeza, no se asoma por el ojo.
                    shapes.push((Shape::Socket(cam), colors.ground[0]));
                }
                shapes.push((Shape::Head { cam, gaze: pose.gaze, open: pose.open * wake }, head));
                if t > 0. {
                    shapes.push((Shape::Beak(frame.born(t)), head));
                }
            }
            1 => shapes.push((Shape::Beak(frame.dive(frame.next_beak(), t)), head)),
            _ => {}
        }
        Self { ground: colors.ground[step], shapes }
    }

    pub fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        window.paint_quad(gpui_kit::fill(bounds, self.ground));
        let (dx, dy) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
        for (shape, color) in &self.shapes {
            let path = match *shape {
                Shape::Head { cam, gaze, open } => head(Cam { x: cam.x + dx, y: cam.y + dy, ..cam }, gaze, open),
                Shape::Socket(cam) => socket(Cam { x: cam.x + dx, y: cam.y + dy, ..cam }),
                Shape::Beak(cam) => beak(Cam { x: cam.x + dx, y: cam.y + dy, ..cam }),
            };
            if let Some(path) = path {
                window.paint_path(path, *color);
            }
        }
    }
}

/// Centro del ojo del logo.
pub const EYE: (f32, f32) = (86., 92.);

/// Un dibujo en unidades del logo, puesto en la ventana.
struct Pen {
    cam: Cam,
    path: PathBuilder,
    at: (f32, f32),
}

impl Pen {
    fn new(cam: Cam) -> Self {
        Self { cam, path: PathBuilder::fill(), at: (0., 0.) }
    }

    fn p(&self, at: (f32, f32)) -> gpui_kit::Point<Pixels> {
        let (x, y) = self.cam.at(at);
        point(px(x), px(y))
    }

    fn start(&mut self, at: (f32, f32)) {
        let p = self.p(at);
        self.path.move_to(p);
        self.at = at;
    }

    fn line(&mut self, to: (f32, f32)) {
        let p = self.p(to);
        self.path.line_to(p);
        self.at = to;
    }

    /// Un cuarto de vuelta hasta `to`, saliendo hacia `corner` (donde se cruzan las dos
    /// tangentes). A este tamaño los arcos de `PathBuilder` se ven con esquinas.
    fn quarter(&mut self, corner: (f32, f32), to: (f32, f32)) {
        const KAPPA: f32 = 0.552_285;
        let (a, b) = (self.p(between(self.at, corner, KAPPA)), self.p(between(to, corner, KAPPA)));
        let to_window = self.p(to);
        self.path.cubic_bezier_to(to_window, a, b);
        self.at = to;
    }

    fn ellipse(&mut self, (x, y): (f32, f32), rx: f32, ry: f32) {
        self.start((x - rx, y));
        self.quarter((x - rx, y - ry), (x, y - ry));
        self.quarter((x + rx, y - ry), (x + rx, y));
        self.quarter((x + rx, y + ry), (x, y + ry));
        self.quarter((x - rx, y + ry), (x - rx, y));
        self.path.close();
    }
}

fn head(cam: Cam, gaze: (f32, f32), open: f32) -> Option<Path> {
    let mut pen = Pen::new(cam);
    pen.ellipse((64., 108.), 64., 64.);
    // Un ojo cerrado es una raya fina, no un hueco que desaparece.
    pen.ellipse((EYE.0 + gaze.0, EYE.1 + gaze.1), 12., 12. * open.clamp(0.07, 1.));
    pen.path.build().ok()
}

fn socket(cam: Cam) -> Option<Path> {
    let mut pen = Pen::new(cam);
    // Con lugar para que el ojo mire a los lados.
    pen.ellipse(EYE, 20., 20.);
    pen.path.build().ok()
}

/// El pico del logo: un trazo de 28,28 con puntas redondas, dibujado por su contorno.
fn beak(cam: Cam) -> Option<Path> {
    let mut pen = Pen::new(cam);
    pen.start((152., 62.));
    pen.line((188., 98.));
    pen.quarter((198., 108.), (188., 118.));
    pen.line((152., 154.));
    pen.quarter((142., 164.), (132., 154.));
    pen.quarter((122., 144.), (132., 134.));
    pen.line((158., 108.));
    pen.line((132., 82.));
    pen.quarter((122., 72.), (132., 62.));
    pen.quarter((142., 52.), (152., 62.));
    pen.path.close();
    pen.path.build().ok()
}

/// Peso de la letra de la raya.
pub const BAR_WEIGHT: FontWeight = FontWeight::SEMIBOLD;

#[cfg(test)]
mod tests {
    // Sin `super::*`: gpui_kit trae su propio `#[test]`.
    use super::{BAR_RATIO, Cam, Frame};

    const SIZES: [(f32, f32); 6] = [(960., 640.), (1360., 900.), (1360., 850.), (1920., 1080.), (2560., 1440.), (3440., 1000.)];

    #[test]
    fn the_beak_becomes_the_whole_background() {
        for (w, h) in SIZES {
            let f = Frame::new(w, h);
            for from in [f.logo(), f.next_beak()] {
                let end = f.dive(from, 1.);
                for corner in [(0., 0.), (w, 0.), (0., h), (w, h)] {
                    assert!(end.beak_covers(corner), "{w}x{h}: queda una esquina sin tapar");
                }
            }
        }
    }

    #[test]
    fn the_camera_starts_and_ends_exactly_on_each_step() {
        for (w, h) in SIZES {
            let f = Frame::new(w, h);
            let same = |a: Cam, b: Cam| (a.x - b.x).abs() < 0.1 && (a.y - b.y).abs() < 0.1 && (a.s - b.s).abs() < 0.001;
            assert!(same(f.dive(f.logo(), 0.), f.logo()));
            assert!(same(f.born(1.), f.next_beak()), "el pico que nace termina en su sitio");
            assert!(f.born(0.).s < 0.001, "en el paso 1 no se ve");
        }
    }

    #[test]
    fn the_red_bar_is_never_stretched_nor_leaves_the_window() {
        for (w, h) in SIZES {
            let f = Frame::new(w, h);
            for i in 0..=20 {
                let bar = f.bar(i as f32 / 10.);
                for r in [bar, Frame::grown(bar, i as f32 / 20.)] {
                    assert!((r.w / r.h - BAR_RATIO).abs() < 0.001);
                    assert!(r.x >= 0. && r.x + r.w <= w && r.y >= 0. && r.y + r.h <= h, "{w}x{h}: {r:?}");
                }
            }
        }
    }

    #[test]
    fn what_is_behind_the_title_bar_is_known_at_every_moment() {
        for (w, h) in SIZES {
            let f = Frame::new(w, h);
            for corner in [(100., 17.), (w - 60., 17.)] {
                let seen: Vec<usize> = (0..=40).map(|i| f.behind(i as f32 / 20., corner)).collect();
                assert_eq!((seen[0], seen[20], seen[40]), (0, 1, 2), "{w}x{h}: quieto, el color es el del paso");
            }
            // A la derecha no llega la cabeza: el color cambia una sola vez por paso.
            let right: Vec<usize> = (0..=200).map(|i| f.behind(i as f32 / 100., (w - 60., 17.))).collect();
            assert!(right.is_sorted(), "{w}x{h}");
        }
    }

    #[test]
    fn text_and_beak_do_not_touch_when_still() {
        for (w, h) in SIZES {
            let f = Frame::new(w, h);
            let tip = f.next_beak().at((192.2, 108.)).0;
            assert!(tip + 40. * f.k < f.column(1).0, "{w}x{h}: el pico pisa el texto");
        }
    }
}
