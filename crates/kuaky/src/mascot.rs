//! El pato de kuaky: vive en el hueco que deja la tarjeta derecha y hace lo mismo que
//! el agente del chat a la vista (escribe, lee, corre comandos, te llama, duerme…).
//! Dibujado con cuadros de color, sin imágenes: así sigue al tema y pesa nada.
//!
//! Es la única cosa de la interfaz que salta; ver las reglas en `motion.rs`.

use super::*;
use std::cell::Cell;
use std::rc::Rc;

/// Lo que está haciendo.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mood {
    Write,
    Read,
    Run,
    Think,
    /// Con cuántos subagentes.
    Team(usize),
    /// Espera algo tuyo.
    Ask,
    Done,
    Sleep,
}

/// Cuánto lugar tiene: debajo de la tarjeta, con lo que usa al lado y una línea de
/// texto; o debajo de la tira de íconos, él solo con una seña arriba.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Size {
    Full,
    Small,
}

impl Size {
    /// Ancho del lienzo, en puntos del dibujo.
    fn width(self) -> i32 {
        match self {
            Size::Full => W,
            Size::Small => 24,
        }
    }

    /// Tamaño de cada punto.
    fn dot(self) -> f32 {
        match self {
            Size::Full => 2.5,
            Size::Small => 2.,
        }
    }

    /// Alto que ocupa, con su texto; con menos hueco no sale.
    fn room(self) -> f32 {
        H as f32 * self.dot() + if self == Size::Full { 40. } else { 16. }
    }
}

/// Lienzo, en puntos del dibujo.
const W: i32 = 48;
const H: i32 = 38;
/// Donde pisa.
const GROUND: i32 = 34;
/// Cuadros de un ciclo: todas las repeticiones del dibujo lo dividen, para que no brinque.
const CYCLE: i32 = 96;
/// Dormido, un cuadro por segundo: no vale la pena repintar más.
const SLEEP_FPS: f32 = 1.;
const CELEBRATES: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ink {
    Body,
    Wing,
    Beak,
    /// El rojo del logo (el acento del tema).
    Scarf,
    Eye,
    Dark,
    Prop,
    Ground,
    Good,
}

struct Block {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    ink: Ink,
}

#[derive(Default)]
struct Pen(Vec<Block>);

impl Pen {
    fn put(&mut self, x: i32, y: i32, w: i32, h: i32, ink: Ink) {
        // Lo que se sale del lienzo se recorta.
        let (left, right) = (x.max(0), (x + w).min(W));
        let (top, bottom) = (y.max(0), (y + h).min(H));
        if right > left && bottom > top {
            self.0.push(Block { x: left, y: top, w: right - left, h: bottom - top, ink });
        }
    }

    fn duck(&mut self, x: i32, y: i32, mood: Mood, f: i32) {
        let (shut, down) = (mood == Mood::Sleep || f % 24 == 12, matches!(mood, Mood::Write | Mood::Read));
        self.put(x + 3, y + 15, 4, 5, Ink::Body);
        self.put(x + 5, y + 18, 17, 7, Ink::Body);
        self.put(x + 6, y + 17, 15, 9, Ink::Body);
        self.put(x + 8, y + 26, 11, 1, Ink::Wing);
        self.put(x + 13, y + 7, 9, 11, Ink::Body);
        self.put(x + 14, y + 6, 7, 1, Ink::Body);
        self.put(x + 13, y + 16, 9, 2, Ink::Scarf);
        self.put(x + 11, y + 17, 2, 4, Ink::Scarf);
        let look = match mood {
            _ if down => 1,
            Mood::Think => -1,
            _ => 0,
        };
        self.put(x + 18, y + look + if shut { 11 } else { 9 }, 2, if shut { 1 } else { 2 }, Ink::Eye);
        self.put(x + 22, y + 11 + look, 4, 2, Ink::Beak);
        if mood == Mood::Ask && f % 6 < 3 {
            self.put(x + 22, y + 14, 3, 1, Ink::Beak);
        }
        let wing = match mood {
            Mood::Write => f % 2,
            Mood::Done => -3,
            _ => 0,
        };
        self.put(x + 8, y + 19 + wing, 8, 4, Ink::Wing);
    }

    fn legs(&mut self, x: i32, y: i32, walking: bool, f: i32) {
        let step = if walking { f % 4 } else { 0 };
        for (leg, lifted) in [(x + 9, step == 1), (x + 15, step == 3)] {
            let up = if lifted { 2 } else { 0 };
            self.put(leg, y, 2, GROUND - y - up, Ink::Beak);
            self.put(leg, GROUND - 1 - up, 4, 1, Ink::Beak);
        }
    }

    fn duckling(&mut self, x: i32, f: i32) {
        let y = 26 - f % 2;
        self.put(x, y + 2, 6, 4, Ink::Beak);
        self.put(x + 3, y - 1, 4, 4, Ink::Beak);
        self.put(x + 5, y, 1, 1, Ink::Dark);
        self.put(x + 7, y + 1, 1, 1, Ink::Scarf);
        self.put(x + 1, y + 6, 1, GROUND - y - 6, Ink::Prop);
        self.put(x + 4, y + 6, 1, GROUND - y - 6, Ink::Prop);
    }

    /// Lo que tiene al lado: la laptop, la hoja, la terminal…
    fn prop(&mut self, mood: Mood, f: i32) {
        match mood {
            Mood::Write => {
                self.put(32, 32, 13, 2, Ink::Prop);
                self.put(34, 22, 11, 10, Ink::Prop);
                self.put(35, 23, 9, 8, Ink::Dark);
                for (k, full) in [6, 4, 7].into_iter().enumerate() {
                    let k = k as i32;
                    self.put(36, 24 + k * 2, (f % 12 * 2 - k * 6).clamp(0, full), 1, if k == 1 { Ink::Good } else { Ink::Body });
                }
            }
            Mood::Read => {
                self.put(33, 20, 12, 14, Ink::Body);
                for k in 0..5 {
                    self.put(35, 22 + k * 2, if k % 2 == 1 { 5 } else { 8 }, 1, if k == f % 16 / 3 { Ink::Scarf } else { Ink::Wing });
                }
            }
            Mood::Run => {
                self.put(35, 6, 12, 9, Ink::Prop);
                self.put(36, 7, 10, 7, Ink::Dark);
                for (dx, dy) in [(0, 0), (1, 1), (0, 2)] {
                    self.put(37 + dx, 9 + dy, 1, 1, Ink::Good);
                }
                if f % 8 < 4 {
                    self.put(40, 11, 3, 1, Ink::Body);
                }
            }
            Mood::Think => {
                for k in 0..(f % 16 / 4) {
                    self.put(33 + k * 4, 8, 2, 2, Ink::Prop);
                }
            }
            Mood::Ask => {
                self.put(36, 5, 8, 11, Ink::Beak);
                self.put(37, 16, 2, 2, Ink::Beak);
                self.put(39, 7, 2, 5, Ink::Dark);
                self.put(39, 13, 2, 1, Ink::Dark);
            }
            Mood::Done => {
                for (x, y) in [(34, 12), (36, 14), (38, 12), (40, 10), (42, 8)] {
                    self.put(x, y, 2, 2, Ink::Good);
                }
                for (k, ink) in [Ink::Scarf, Ink::Beak, Ink::Body].into_iter().enumerate() {
                    let k = k as i32;
                    self.put(32 + k * 6, (f * 2 + k * 9) % 32, 1, 1, ink);
                }
            }
            Mood::Sleep => {
                for (k, (x, y, n)) in [(33, 21, 3), (37, 14, 4)].into_iter().enumerate() {
                    if f % 3 > k as i32 {
                        self.zed(x, y, n);
                    }
                }
            }
            Mood::Team(n) => {
                for k in 0..n.min(2) as i32 {
                    self.duckling(11 - k * 9, f + k);
                }
            }
        }
    }
}

impl Pen {
    /// La seña del pato chico, sobre su espalda: lo mismo que `prop`, en 10 puntos.
    fn sign(&mut self, mood: Mood, f: i32) {
        match mood {
            Mood::Write => {
                for (k, full) in [7, 5].into_iter().enumerate() {
                    let k = k as i32;
                    self.put(1, 9 + k * 2, (f % 12 - k * 4).clamp(0, full), 1, Ink::Prop);
                }
            }
            Mood::Read => {
                self.put(1, 5, 7, 8, Ink::Body);
                for k in 0..3 {
                    self.put(2, 6 + k * 2, if k == 1 { 3 } else { 5 }, 1, if k == f % 12 / 4 { Ink::Scarf } else { Ink::Wing });
                }
            }
            Mood::Run => {
                for (dx, dy) in [(0, 0), (1, 1), (2, 2), (1, 3), (0, 4)] {
                    self.put(1 + dx, 8 + dy, 1, 1, Ink::Good);
                }
                if f % 8 < 4 {
                    self.put(5, 12, 3, 1, Ink::Prop);
                }
            }
            Mood::Think => {
                for k in 0..(f % 16 / 4) {
                    self.put(1 + k * 3, 10, 2, 2, Ink::Prop);
                }
            }
            Mood::Ask => {
                self.put(4, 3, 3, 7, Ink::Beak);
                self.put(4, 11, 3, 2, Ink::Beak);
            }
            Mood::Done => {
                for (x, y) in [(0, 6), (2, 8), (4, 6), (6, 4), (8, 2)] {
                    self.put(x, y, 2, 2, Ink::Good);
                }
            }
            Mood::Sleep => {
                for (k, (x, y, n)) in [(7, 15, 3), (1, 8, 4)].into_iter().enumerate() {
                    if f % 3 > k as i32 {
                        self.zed(x, y, n);
                    }
                }
            }
            // Uno por subagente.
            Mood::Team(n) => {
                for k in 0..n.min(3) as i32 {
                    self.put(k * 4, 11 - (f + k) % 2, 3, 2, Ink::Beak);
                }
            }
        }
    }

    fn zed(&mut self, x: i32, y: i32, n: i32) {
        self.put(x, y, n, 1, Ink::Prop);
        for i in 1..n - 1 {
            self.put(x + n - 1 - i, y + i, 1, 1, Ink::Prop);
        }
        self.put(x, y + n - 1, n, 1, Ink::Prop);
    }
}

/// El dibujo del cuadro `f`, en el orden en que se pinta.
fn picture(mood: Mood, size: Size, f: i32) -> Vec<Block> {
    let mut pen = Pen::default();
    let wide = size.width();
    let walking = matches!(mood, Mood::Run | Mood::Team(_));
    pen.put(1, GROUND, wide - 2, 1, Ink::Ground);
    if walking {
        // El piso corre hacia atrás.
        for k in 0..4 {
            pen.put(wide - (f * 2 + k * 12) % W, GROUND + 2, 3, 1, Ink::Ground);
        }
    }
    let x = match mood {
        _ if size == Size::Small => -3,
        Mood::Team(_) => 20,
        Mood::Run => 8,
        _ => 5,
    };
    let y = match mood {
        Mood::Done => -(f % 6 - 3).abs(),
        Mood::Run | Mood::Team(_) => f % 2,
        Mood::Sleep => 7 + f % 2,
        _ => 0,
    };
    if mood != Mood::Sleep {
        pen.legs(x, y + 25, walking, f);
    }
    pen.duck(x, y, mood, f);
    match size {
        Size::Full => pen.prop(mood, f),
        Size::Small => pen.sign(mood, f),
    }
    pen.0
}

fn color(ink: Ink) -> Hsla {
    match ink {
        Ink::Body => rgb(0xefe8d8).into(),
        Ink::Wing => rgb(0xd2c7b0).into(),
        Ink::Beak => rgb(0xd99a3c).into(),
        Ink::Eye | Ink::Dark => rgb(0x14130f).into(),
        Ink::Scarf => style::accent().into(),
        Ink::Prop => style::faint().into(),
        Ink::Ground => style::border().into(),
        Ink::Good => rgb(0x8fae6b).into(),
    }
}

/// `outline`: en un tema claro el pato crema se perdería contra el fondo.
fn paint(blocks: &[Block], dot: f32, outline: bool, bounds: Bounds<Pixels>, window: &mut Window) {
    let quad = |b: &Block, grow: f32, color: Hsla| {
        let at = |n: i32| px(n as f32 * dot);
        let origin = bounds.origin + point(at(b.x) - px(grow), at(b.y) - px(grow));
        fill(Bounds::new(origin, size(at(b.w) + px(grow * 2.), at(b.h) + px(grow * 2.))), color)
    };
    if outline {
        for b in blocks.iter().filter(|b| b.ink == Ink::Body) {
            window.paint_quad(quad(b, 1., style::muted().into()));
        }
    }
    for b in blocks {
        window.paint_quad(quad(b, 0., color(b.ink)));
    }
}

/// Estado del pato en esta ventana.
#[derive(Default)]
pub(super) struct Mascot {
    /// Veces que le hiciste clic (cada una es un salto).
    hops: usize,
    /// Chat que acaba de terminar, y cuándo.
    done: Option<(String, Instant)>,
    /// Cabe debajo de la tarjeta; se sabe al acomodar la columna.
    room: Rc<Cell<bool>>,
}

impl ProjectView {
    /// Un chat terminó su turno: lo festeja un momento.
    pub(super) fn mascot_celebrates(&mut self, uid: &str, cx: &mut Context<Self>) {
        self.mascot.done = Some((uid.to_string(), Instant::now()));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CELEBRATES).await;
            this.update(cx, |_, cx| cx.notify()).ok();
        })
        .detach();
    }

    /// Qué hace el pato y qué dice debajo, según la conversación a la vista.
    fn mascot_mood(&self, cx: &App) -> (Mood, String) {
        #[cfg(feature = "screenshot")]
        if let Some(demo) = demo_mood() {
            return demo;
        }
        let tab = self.tabs.iter().find(|t| Some(t.id) == self.shown_session).filter(|_| !self.organizer.shown);
        let (uid, now) = match tab.map(|t| &t.kind) {
            Some(TabKind::Chat { view, .. }) => (view.read(cx).uid.clone(), view.read(cx).mood()),
            Some(TabKind::Terminal { view, .. }) => {
                let v = view.read(cx);
                let mood = match terminal_status(v, Instant::now(), false).1 {
                    SessionBadge::Working => Some((Mood::Write, "Working".to_string())),
                    SessionBadge::NeedsYou => Some((Mood::Ask, "Needs you".to_string())),
                    _ => None,
                };
                (v.uid.clone(), mood)
            }
            _ => return (Mood::Sleep, String::new()),
        };
        let just_done = self.mascot.done.as_ref().is_some_and(|(u, at)| *u == uid && at.elapsed() < CELEBRATES);
        now.unwrap_or_else(|| if just_done { (Mood::Done, "Done".into()) } else { (Mood::Sleep, String::new()) })
    }

    /// Llena lo que sobra debajo de la tarjeta o de la tira. Si no cabe, no sale.
    pub(super) fn mascot(&self, size: Size, cx: &mut Context<Self>) -> Option<AnyElement> {
        if state::get(cx).settings.hide_mascot {
            return None;
        }
        let room = self.mascot.room.clone();
        let fits = room.get();
        let me = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, window, _| {
                let fits = bounds.size.height >= px(size.room());
                if room.replace(fits) != fits {
                    window.on_next_frame(move |_, cx| {
                        me.update(cx, |_, cx| cx.notify()).ok();
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        Some(
            v_flex()
                .relative()
                .flex_1()
                // El pato chico mide un poco más que la tira.
                .when(size == Size::Small, |d| d.mx(px(-4.)))
                .min_h_0()
                .overflow_hidden()
                .items_center()
                .justify_end()
                .child(measure)
                .when(fits, |d| d.child(self.mascot_scene(size, cx)))
                .into_any_element(),
        )
    }

    fn mascot_scene(&self, size: Size, cx: &mut Context<Self>) -> impl IntoElement {
        let (mood, text) = self.mascot_mood(cx);
        let outline = crate::theme::with(|p| p.appearance == crate::theme::Appearance::Light);
        let fps = if mood == Mood::Sleep { SLEEP_FPS } else { crate::motion::LOOP_FPS };
        let cycle = Animation::new(Duration::from_secs_f32(CYCLE as f32 / fps)).repeat_synced().with_max_fps(fps);
        let draw = move |f: i32| canvas(|_, _, _| {}, move |bounds, _, window, _| paint(&picture(mood, size, f), size.dot(), outline, bounds, window)).size_full();
        // Dormido y con kuaky en segundo plano no se repinta nada.
        let drawing = match mood == Mood::Sleep && cx.active_window().is_none() {
            true => draw(2).into_any_element(),
            false => div()
                .size_full()
                .with_animation(SharedString::from(format!("mascot-{mood:?}")), cycle, move |d, t| {
                    d.child(draw(((t * CYCLE as f32) as i32).min(CYCLE - 1)))
                })
                .into_any_element(),
        };
        let hops = self.mascot.hops;
        let duck = div().relative().w(px(size.width() as f32 * size.dot())).h(px(H as f32 * size.dot())).child(drawing);
        let duck = match hops {
            0 => duck.into_any_element(),
            _ => duck
                .with_animation(("mascot-hop", hops), Animation::new(Duration::from_millis(380)), |d, t| d.top(px(-44. * t * (1. - t))))
                .into_any_element(),
        };
        v_flex()
            .id("mascot")
            .flex_none()
            .w_full()
            .items_center()
            .pb_1()
            .cursor_pointer()
            .child(duck)
            .map(|d| match size {
                Size::Full => d.child(
                    div()
                        .h(px(18.))
                        .max_w_full()
                        .px_2()
                        .truncate()
                        .text_xs()
                        .text_color(if mood == Mood::Ask { style::text() } else { style::muted() })
                        .child(text),
                ),
                Size::Small if text.is_empty() => d,
                Size::Small => d.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx)),
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.mascot.hops += 1;
                // Si te está esperando, te lleva a lo que pide.
                if let (Mood::Ask, Some(chat)) = (mood, this.shown_chat().cloned()) {
                    chat.update(cx, |v, cx| v.show_latest(cx));
                }
                cx.notify();
            }))
    }
}

/// `KUAKY_DEMO_MASCOT=write|read|run|think|team|ask|done|sleep`.
#[cfg(feature = "screenshot")]
fn demo_mood() -> Option<(Mood, String)> {
    let (mood, text) = match std::env::var("KUAKY_DEMO_MASCOT").ok()?.as_str() {
        "write" => (Mood::Write, "Editing app.rs"),
        "read" => (Mood::Read, "Reading state.rs"),
        "run" => (Mood::Run, "Running a command"),
        "think" => (Mood::Think, "Thinking"),
        "team" => (Mood::Team(3), "3 agents working"),
        "ask" => (Mood::Ask, "Needs your OK"),
        "done" => (Mood::Done, "Done"),
        _ => (Mood::Sleep, ""),
    };
    Some((mood, text.into()))
}

#[cfg(test)]
mod tests {
    use super::{CYCLE, Mood, Size, picture};

    #[test]
    fn the_loop_closes_without_a_jump() {
        let moods = [Mood::Write, Mood::Read, Mood::Run, Mood::Think, Mood::Team(2), Mood::Ask, Mood::Done, Mood::Sleep];
        for (mood, size) in moods.into_iter().flat_map(|m| [(m, Size::Full), (m, Size::Small)]) {
            let shape = |f| picture(mood, size, f).iter().map(|b| (b.x, b.y, b.w, b.h)).collect::<Vec<_>>();
            assert_eq!(shape(0), shape(CYCLE), "{mood:?}");
            assert!((1..CYCLE).any(|f| shape(f) != shape(0)), "{mood:?} no se mueve");
        }
    }
}
