//! Animaciones de la interfaz.
//!
//! Reglas (docs/diseno/temas.md §5): lo que se abre sale de donde vive y vuelve ahí
//! al cerrarse («sobre rieles»), nada rebota (salvo el pato, `mascot.rs`) y nada
//! pulsa en bucle salvo el progreso de un agente trabajando, que va a velocidad
//! constante. ⌘K, ⌘P y cambiar de sesión o de documento son instantáneos. Todo respeta
//! "Reducir movimiento" del sistema: con esa opción activa se pinta en su estado final.
//!
//! Abrir y cerrar:
//! - [`stage`] dice por dónde va (0..1) y si todavía se ve; se pregunta en cada cuadro,
//!   también cerrado. Si se corta a medias, sigue desde donde iba.
//! - [`Menu`] y [`Unroll`] recuerdan su contenido mientras salen; [`Held`] guarda el
//!   estado de un diálogo hasta que termina de irse.
//! - [`Glide`] corre lo que ya estaba (el chat) a su sitio nuevo sin volver a acomodarlo.
//!
//! Carga: lo que se repite (spinner, brillo, parpadeo, progreso) va con
//! `with_max_fps`, así la ventana se repinta 8-15 veces por segundo en vez de
//! 60 mientras un agente trabaja. Lo que pasa una vez dura menos de 320 ms.

use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::base::motion::{MotionReveal, MotionStatus, Transition, TransitionId, transition_with_status};
use gpui_kit::{
    Anchor, Animation, AnimationElement, AnimationExt as _, AnyElement, App, Bounds, ContentMask, Context, Div, Element, ElementId,
    GlobalElementId, Hsla, InspectorElementId, InteractiveElement as _, IntoElement, LayoutId, ParentElement, Pixels, RenderOnce, ScrollEvent,
    ScrollHandle, Styled, Window, anchored, deferred, div, point, px, size,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const FAST: Duration = Duration::from_millis(160);
pub const NORMAL: Duration = Duration::from_millis(240);
pub const SLOW: Duration = Duration::from_millis(320);
/// El viaje entre dos pasos de la bienvenida: se ve una vez en la vida, tiene más aire.
pub const VOYAGE: Duration = Duration::from_millis(760);
/// Desfase entre filas de una lista.
pub const STAGGER: Duration = Duration::from_millis(50);
/// A partir de esta fila ya no se espera más: entran todas juntas.
pub const MAX_STAGGERED: usize = 8;

/// Entrada: arranca rápido y aterriza con cola larga (out-expo).
pub fn enter() -> impl Fn(f32) -> f32 {
    cubic_bezier(0.16, 1.0, 0.3, 1.0)
}

/// Salida de lo que flota: se queda un instante y se va acelerando.
fn leave() -> impl Fn(f32) -> f32 {
    cubic_bezier(0.4, 0.0, 1.0, 1.0)
}

/// Lo que cruza la pantalla: arranca y frena igual (in-out-quart).
pub fn travel() -> impl Fn(f32) -> f32 {
    cubic_bezier(0.76, 0.0, 0.24, 1.0)
}

/// Llega, se pasa apenas y vuelve. Solo para el pato: nada más rebota.
pub fn overshoot(t: f32) -> f32 {
    let u = t.clamp(0., 1.) - 1.;
    1. + 2.1 * u * u * u + 1.1 * u * u
}

/// El tramo `from..to` de un avance 0..1, con la curva de entrada: así varias piezas
/// comparten un solo reloj y entran encimadas.
pub fn part(t: f32, from: f32, to: f32) -> f32 {
    enter()(((t - from) / (to - from)).clamp(0., 1.))
}

/// Un valor que va hacia `target`. Si el destino cambia a medias, sigue desde donde iba.
/// Igual que [`stage`], la primera vez adopta lo que haya.
pub fn toward(id: impl Into<ElementId>, target: f32, wait: Duration, duration: Duration, ease: impl Fn(f32) -> f32 + 'static, window: &mut Window, cx: &mut App) -> f32 {
    let policy = Transition::new(paced(duration)).delay(paced(wait)).ease(ease);
    let now = transition_with_status(TransitionId::from(id.into()), target, policy, window, cx);
    if matches!(now.status, MotionStatus::Running | MotionStatus::Delayed) { now.value } else { target }
}

/// Una sola vez, con la curva de entrada.
pub fn once(duration: Duration) -> Animation {
    Animation::new(duration).with_easing(enter())
}

/// Aparece con un fundido, sin desplazarse.
pub fn fade_in<E>(el: E, id: impl Into<ElementId>, duration: Duration) -> AnimationElement<E>
where
    E: IntoElement + Styled + 'static,
{
    el.with_animation(id, once(duration), |el, t| el.opacity(t))
}

/// Un texto que cambia en su sitio: arranca tenue y no de cero, para que su lugar no quede
/// vacío ni un cuadro.
pub fn swap_in<E>(el: E, id: impl Into<ElementId>) -> AnimationElement<E>
where
    E: IntoElement + Styled + 'static,
{
    el.with_animation(id, once(FAST), |el, t| el.opacity(0.45 + 0.55 * t))
}

/// La fila `index` de una lista: pasa de tenue a su color normal después de
/// esperar su turno. No se mueve.
pub fn row_in<E>(el: E, id: impl Into<ElementId>, index: usize) -> AnimationElement<E>
where
    E: IntoElement + Styled + 'static,
{
    let delay = STAGGER * index.min(MAX_STAGGERED) as u32;
    let total = delay + NORMAL;
    let ease = enter();
    let start = delay.as_secs_f32() / total.as_secs_f32();
    el.with_animation(id, Animation::new(total), move |el, t| {
        let local = ((t - start) / (1. - start)).clamp(0., 1.);
        el.opacity(0.25 + 0.75 * ease(local))
    })
}

// ── Abrir y cerrar ─────────────────────────────────────────────────────

/// Cuánto tarda en abrirse y en cerrarse. Cerrar es siempre más corto: ya decidiste.
#[derive(Clone, Copy)]
pub struct Pace {
    open: Duration,
    close: Duration,
    /// Al cerrarse se va acelerando. Lo que empuja frena también al cerrarse, porque lo
    /// que movió sigue en pantalla y tiene que aterrizar.
    drops: bool,
}

/// Lo que empuja a lo demás: barra, columna derecha, documento, secciones.
pub const PUSH: Pace = Pace { open: NORMAL, close: FAST, drops: false };
/// Lo que flota encima: diálogos y Ajustes.
pub const FLOAT: Pace = Pace { open: NORMAL, close: Duration::from_millis(130), drops: true };
/// Menús: se abren muchas veces, casi no se notan.
pub const MENU: Pace = Pace { open: FAST, close: Duration::from_millis(90), drops: true };
/// Sin animación: el cambio no lo pidió nadie en ese sitio.
pub const AT_ONCE: Pace = Pace { open: Duration::ZERO, close: Duration::ZERO, drops: false };

/// `KUAKY_DEMO_SLOW=10`: todo lo que se abre y se cierra, diez veces más lento (para mirarlo
/// cuadro a cuadro; solo en capturas de desarrollo).
pub fn paced(d: Duration) -> Duration {
    #[cfg(feature = "screenshot")]
    if let Some(slow) = std::env::var("KUAKY_DEMO_SLOW").ok().and_then(|v| v.parse::<u32>().ok()) {
        return d * slow;
    }
    d
}

impl Pace {
    fn transition(self, open: bool) -> Transition {
        let t = Transition::new(paced(if open { self.open } else { self.close }));
        if self.drops && !open { t.ease(leave()) } else { t.ease(enter()) }
    }
}

/// Por dónde va algo que se abre y se cierra.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stage {
    /// 0 cerrado, 1 abierto; ya trae la curva.
    pub t: f32,
    pub open: bool,
    pub moving: bool,
}

impl Stage {
    /// Hay que pintarlo: está abierto o todavía va saliendo.
    pub fn shown(self) -> bool {
        self.open || self.moving
    }

    pub fn leaving(self) -> bool {
        !self.open && self.moving
    }

    /// Un diálogo sube 8 px mientras aparece, y baja al irse.
    pub fn rise<E: Styled>(self, el: E) -> E {
        el.relative().top(px(8. * (1. - self.t))).opacity(self.t)
    }

    /// Último hijo de lo que va saliendo: ya no recibe clics (un doble clic en un menú
    /// abriría dos sesiones) ni los deja pasar a lo de atrás.
    pub fn shield(self) -> Option<Div> {
        self.leaving().then(|| div().absolute().inset_0().occlude())
    }
}

/// Pregúntalo en cada `render`, abierto o cerrado: el estado vive mientras se pregunte.
/// La primera vez adopta lo que haya, así nada se anima al abrir kuaky ni al cambiar de proyecto.
pub fn stage(id: impl Into<ElementId>, open: bool, pace: Pace, window: &mut Window, cx: &mut App) -> Stage {
    let target = if open { 1. } else { 0. };
    let now = transition_with_status(TransitionId::from(id.into()), target, pace.transition(open), window, cx);
    let moving = matches!(now.status, MotionStatus::Running | MotionStatus::Delayed);
    Stage { t: if moving { now.value } else { target }, open, moving }
}

/// `x` a píxeles enteros de la pantalla: si no, el texto tiembla mientras se mueve.
pub fn whole(x: f32, window: &Window) -> Pixels {
    let scale = window.scale_factor();
    px((x * scale).round() / scale)
}

/// Si `key` cambió hace menos de lo que dura abrir algo (y pide cuadros hasta entonces).
pub fn settling(id: impl Into<ElementId>, key: u8, window: &mut Window, cx: &mut App) -> bool {
    let now = transition_with_status(TransitionId::from(id.into()), f32::from(key), Transition::new(paced(NORMAL)), window, cx);
    matches!(now.status, MotionStatus::Running | MotionStatus::Delayed)
}

/// El estado de un diálogo. Al cerrarlo se guarda para seguir pintándolo mientras sale;
/// para todo lo demás ya no está.
pub struct Held<T> {
    open: Option<T>,
    leaving: Option<T>,
}

impl<T> Default for Held<T> {
    fn default() -> Self {
        Self { open: None, leaving: None }
    }
}

impl<T> Held<T> {
    pub fn open(&mut self, value: T) {
        *self = Self { open: Some(value), leaving: None };
    }

    /// `false` si ya estaba cerrado.
    pub fn close(&mut self) -> bool {
        let was_open = self.open.is_some();
        if was_open {
            self.leaving = self.open.take();
        }
        was_open
    }

    pub fn is_some(&self) -> bool {
        self.open.is_some()
    }

    pub fn as_ref(&self) -> Option<&T> {
        self.open.as_ref()
    }

    pub fn as_mut(&mut self) -> Option<&mut T> {
        self.open.as_mut()
    }

    /// Lo que se pinta: lo abierto, o lo que va saliendo.
    pub fn seen(&self) -> Option<&T> {
        self.open.as_ref().or(self.leaving.as_ref())
    }

    /// En cada `render`: suelta lo guardado cuando ya salió.
    pub fn stage(&mut self, id: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> Stage {
        let stage = stage(id, self.open.is_some(), FLOAT, window, cx);
        if !stage.shown() {
            self.leaving = None;
        }
        stage
    }
}

/// Cómo se arma algo que se abre: se vuelve a llamar en cada cuadro, también al salir.
pub type Body = Rc<dyn Fn(&mut App) -> AnyElement>;

pub fn body<V: 'static>(cx: &Context<V>, build: impl Fn(&mut V, &mut Context<V>) -> AnyElement + 'static) -> Body {
    let view = cx.entity().downgrade();
    Rc::new(move |cx| match view.upgrade() {
        Some(view) => view.update(cx, |this, cx| build(this, cx)),
        None => div().into_any_element(),
    })
}

/// Por dónde va, y su contenido mientras se vea (cerrado, el último que tuvo).
fn kept(id: &ElementId, body: Option<Body>, pace: Pace, window: &mut Window, cx: &mut App) -> (Stage, Option<Body>) {
    let last = ElementId::NamedChild(id.clone().into(), "last-body".into());
    let last = window.use_keyed_state(last, cx, |_, _| Rc::new(RefCell::new(None::<Body>))).read(cx).clone();
    let stage = stage(id.clone(), body.is_some(), pace, window, cx);
    let body = body.or_else(|| last.borrow().clone()).filter(|_| stage.shown());
    last.replace(body.clone());
    (stage, body)
}

/// Fuera del acomodo: un hijo vacío de verdad añadiría el `gap` de su fila.
fn nothing() -> AnyElement {
    div().absolute().into_any_element()
}

/// Un menú que se despliega desde su botón y se recoge hacia él. Va siempre como hijo del
/// botón, con `body` en `None` mientras esté cerrado.
#[derive(IntoElement)]
pub struct Menu {
    id: ElementId,
    place: Div,
    body: Option<Body>,
    up: bool,
    snap: Option<Anchor>,
    over_web: bool,
}

impl Menu {
    /// `place`: dónde sale respecto a su botón (`div().top_full().left_0()`…).
    pub fn new(id: impl Into<ElementId>, place: Div, body: Option<Body>) -> Self {
        Self { id: id.into(), place, body, up: false, snap: None, over_web: false }
    }

    /// Sale encima de su botón, no debajo.
    pub fn up(mut self) -> Self {
        self.up = true;
        self
    }

    /// Se corre lo que haga falta para no salirse de la ventana.
    pub fn snap(mut self, corner: Anchor) -> Self {
        self.snap = Some(corner);
        self
    }

    /// Puede quedar sobre un lienzo o el navegador, que son ventanas nativas: se esconden.
    pub fn over_web(mut self) -> Self {
        self.over_web = true;
        self
    }
}

impl RenderOnce for Menu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (stage, Some(body)) = kept(&self.id, self.body, MENU, window, cx) else { return nothing() };
        if self.over_web {
            crate::webview::cover();
        }
        let content = div().relative().opacity(stage.t).child(body(cx)).children(stage.shield());
        let menu = Unfold { t: stage.t, up: self.up, child: content.into_any_element() }.into_any_element();
        let menu = match self.snap {
            Some(corner) => anchored().anchor(corner).snap_to_window_with_margin(px(8.)).child(menu).into_any_element(),
            None => menu,
        };
        deferred(self.place.absolute().child(menu)).with_priority(1).into_any_element()
    }
}

/// Recorta a su hijo desde el lado de su botón. No cambia el acomodo: solo lo que se ve.
struct Unfold {
    t: f32,
    up: bool,
    child: AnyElement,
}

impl Unfold {
    /// Lo que ya se ve al empezar: que no nazca de una línea.
    const FROM: f32 = 0.4;
    /// Sitio para la sombra, que cae fuera del menú.
    const SHADOW: f32 = 40.;

    fn mask(&self, b: Bounds<Pixels>) -> Option<ContentMask<Pixels>> {
        if self.t >= 1. {
            return None;
        }
        let shadow = px(Self::SHADOW);
        let seen = b.size.height * (Self::FROM + (1. - Self::FROM) * self.t) + shadow * self.t;
        let y = if self.up { b.bottom() - seen } else { b.top() - shadow };
        let bounds = Bounds::new(point(b.left() - shadow, y), size(b.size.width + shadow * 2., seen + shadow));
        Some(ContentMask { bounds })
    }
}

impl Element for Unfold {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        window.with_content_mask(self.mask(bounds), |window| self.child.prepaint(window, cx));
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        window.with_content_mask(self.mask(bounds), |window| self.child.paint(window, cx));
    }
}

/// Algo que crece en su sitio y empuja lo de abajo (o lo de arriba, si está al pie).
#[derive(IntoElement)]
pub struct Unroll {
    id: ElementId,
    body: Option<Body>,
}

impl Unroll {
    pub fn new(id: impl Into<ElementId>, body: Option<Body>) -> Self {
        Self { id: id.into(), body }
    }
}

impl RenderOnce for Unroll {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (stage, Some(body)) = kept(&self.id, self.body, PUSH, window, cx) else { return nothing() };
        let content = div().relative().flex().flex_col().w_full().opacity(stage.t).child(body(cx)).children(stage.shield());
        // `flex_none`: si falta alto cede lo de al lado, no un aviso de una línea.
        div().flex_none().w_full().child(MotionReveal::new(self.id, stage.t, content.into_any_element())).into_any_element()
    }
}

/// Dónde empieza a leerse lo que se corre: ese borde es el que no puede saltar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hold {
    /// Una terminal: el texto va pegado a la izquierda.
    Left,
    /// Un chat: una columna de este ancho, centrada; si no cabe, también empieza a la izquierda.
    Column(f32),
}

impl Hold {
    fn edge(self, left: f32, width: f32) -> f32 {
        match self {
            Hold::Left => left,
            Hold::Column(column) => left + ((width - column) / 2.).max(0.),
        }
    }
}

/// Lo que ya estaba en pantalla y cambia de sitio porque algo se abrió o se cerró al lado.
/// Se acomoda una sola vez, en su sitio final, y se pinta corrido hasta llegar: animar el
/// ancho volvería a partir los renglones en cada cuadro.
///
/// Solo se anima cuando cambia `key`; arrastrar un divisor o la ventana lo mueve de una vez.
pub struct Glide {
    id: ElementId,
    key: u8,
    hold: Hold,
    pace: Option<Duration>,
    child: AnyElement,
}

pub fn glide(id: impl Into<ElementId>, key: u8, hold: Hold, child: impl IntoElement) -> Glide {
    Glide { id: id.into(), key, hold, pace: None, child: child.into_any_element() }
}

impl Glide {
    /// Si no cambia de ancho hay que decirle si lo de al lado se abre o se cierra.
    pub fn beside(mut self, opening: bool) -> Self {
        self.pace = Some(if opening { PUSH.open } else { PUSH.close });
        self
    }
}

#[derive(Clone, Copy)]
struct Ride {
    key: u8,
    hold: Hold,
    width: f32,
    /// Dónde se vio por última vez.
    seen: f32,
    from: f32,
    start: Option<(Instant, Duration)>,
}

impl Ride {
    /// Dónde se ve ahora, si su sitio es `place`.
    fn step(last: Option<Self>, place: f32, width: f32, (key, hold, pace): (u8, Hold, Option<Duration>), now: Instant) -> Self {
        let Some(mut ride) = last.filter(|r| r.hold == hold) else {
            return Self { key, hold, width, seen: place, from: place, start: None };
        };
        if ride.key != key {
            // Perdió sitio: algo se abrió al lado, y eso tarda más que cerrarse.
            let duration = pace.unwrap_or(if width < ride.width { PUSH.open } else { PUSH.close });
            (ride.key, ride.from, ride.start) = (key, ride.seen, Some((now, paced(duration))));
        }
        ride.start = ride.start.filter(|(start, duration)| now.saturating_duration_since(*start) < *duration);
        ride.width = width;
        ride.seen = match ride.start {
            // El sitio se lee en cada cuadro: el acomodo tarda uno en asentarse.
            Some((start, duration)) => {
                let t = now.saturating_duration_since(start).as_secs_f32() / duration.as_secs_f32();
                ride.from + (place - ride.from) * enter()(t)
            }
            None => place,
        };
        ride
    }
}

impl Element for Glide {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        let width = f32::from(bounds.size.width);
        let place = self.hold.edge(f32::from(bounds.left()), width);
        let (now, still) = (cx.background_executor().now(), cx.reduce_motion());
        let ride = window.with_element_state(id.expect("Glide tiene id"), |last: Option<Ride>, _| {
            let ride = Ride::step(last.filter(|_| !still), place, width, (self.key, self.hold, self.pace), now);
            (ride, ride)
        });
        if ride.start.is_some() {
            window.request_animation_frame();
        }
        let offset = whole(ride.seen - place, window);
        window.with_element_offset(point(offset, px(0.)), |window| self.child.prepaint(window, cx));
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.child.paint(window, cx);
    }
}

// ── Lo que se repite ───────────────────────────────────────────────────

/// Cuadros por segundo de lo que se repite.
pub const LOOP_FPS: f32 = 8.;
/// Brillo del verbo y barra de progreso: un poco más fluidos.
pub const SMOOTH_FPS: f32 = 15.;

/// Glifos del spinner, como el de Claude Code: ida y vuelta. Sin `✳`: Windows
/// lo pinta con la fuente de emoji (un cuadro verde); `✱` no es emoji.
const SPINNER: [&str; 10] = ["·", "✢", "✱", "✶", "✻", "✽", "✻", "✶", "✱", "✢"];

/// Spinner de "trabajando": un glifo que cambia 8 veces por segundo.
pub fn spinner(id: impl Into<ElementId>, color: impl Into<Hsla>, size: Pixels) -> AnimationElement<Div> {
    let frame = 1. / LOOP_FPS;
    let anim = Animation::new(Duration::from_secs_f32(frame * SPINNER.len() as f32)).repeat_synced().with_max_fps(LOOP_FPS);
    div()
        .w(size)
        .flex_none()
        .flex()
        .justify_center()
        .text_size(size)
        .line_height(size)
        .text_color(color.into())
        .with_animation(id, anim, |d, t| d.child(SPINNER[((t * SPINNER.len() as f32) as usize).min(SPINNER.len() - 1)]))
}

/// Scroll vertical que se desliza con la rueda del ratón: en Windows cada
/// clic salta 3 líneas de golpe y se ve a brincos; así llega en ~150 ms. El
/// trackpad (píxeles) y "Reducir movimiento" se aplican tal cual.
/// Uso: `.overflow_y_hidden().track_scroll(&s.handle)` + `on_scroll` → [`Self::wheel`],
/// y [`Self::tick`] al principio de `render`.
pub struct SmoothScroll {
    pub handle: ScrollHandle,
    target: Option<Pixels>,
    last: Option<Instant>,
}

impl SmoothScroll {
    pub fn new() -> Self {
        Self { handle: ScrollHandle::new(), target: None, last: None }
    }

    pub fn wheel(&mut self, ev: &ScrollEvent, window: &Window, cx: &App) {
        let max = self.handle.max_offset().y;
        let dy = ev.delta.pixel_delta(window.line_height()).y;
        if ev.delta.precise() || cx.reduce_motion() {
            self.target = None;
            self.handle.set_offset(point(px(0.), (self.handle.offset().y + dy).clamp(-max, px(0.))));
        } else {
            // Clics seguidos suman al destino pendiente, no al punto a medio camino.
            let from = self.target.unwrap_or_else(|| self.handle.offset().y);
            self.target = Some((from + dy).clamp(-max, px(0.)));
            self.last = None;
        }
    }

    /// Un paso hacia el destino; pide otro cuadro mientras no llegue.
    pub fn tick(&mut self, window: &Window) {
        let Some(target) = self.target else { return };
        let now = Instant::now();
        let dt = self.last.map_or(1. / 60., |t| now.duration_since(t).as_secs_f32().min(0.1));
        self.last = Some(now);
        let y = self.handle.offset().y;
        let next = y + (target - y) * (1. - (-dt / 0.045).exp());
        if (target - next).abs() < px(0.5) {
            self.handle.set_offset(point(px(0.), target));
            self.target = None;
        } else {
            self.handle.set_offset(point(px(0.), next));
            window.request_animation_frame();
        }
    }
}

/// Parpadeo lento (un ciclo por segundo) para lo que está en curso.
pub fn blink<E>(el: E, id: impl Into<ElementId>) -> AnimationElement<E>
where
    E: IntoElement + Styled + 'static,
{
    let anim = Animation::new(Duration::from_millis(1000)).repeat_synced().with_max_fps(LOOP_FPS);
    el.with_animation(id, anim, |el, t| el.opacity(if t < 0.5 { 1. } else { 0.35 }))
}

/// Texto con un brillo que lo recorre de izquierda a derecha, como el verbo
/// de Claude Code mientras trabaja. Para textos cortos (una palabra o dos).
pub fn shimmer(id: impl Into<ElementId>, text: String, base: Hsla, bright: Hsla) -> AnimationElement<Div> {
    let chars: Vec<String> = text.chars().map(String::from).collect();
    let n = chars.len().max(1) as f32;
    let anim = Animation::new(Duration::from_millis(1800)).repeat_synced().with_max_fps(SMOOTH_FPS);
    div().flex().with_animation(id, anim, move |d, t| {
        // El brillo entra por la izquierda y sale por la derecha (3 letras de ancho).
        let center = -3. + t * (n + 6.);
        d.children(chars.iter().enumerate().map(|(i, ch)| {
            let glow = (1. - ((i as f32 - center).abs() / 3.)).clamp(0., 1.);
            div().text_color(mix(base, bright, glow)).child(ch.clone())
        }))
    })
}

/// Color intermedio.
pub fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b) = (gpui_kit::Rgba::from(a), gpui_kit::Rgba::from(b));
    gpui_kit::Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
    .into()
}

/// Valor intermedio entre `from` y `to` para el avance `t` (0..1).
pub fn lerp(from: f64, to: f64, t: f32) -> f64 {
    from + (to - from) * t as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_of_a_clock_wait_their_turn_and_land() {
        assert_eq!(part(0.2, 0.3, 0.8), 0.);
        assert!(part(0.5, 0.3, 0.8) > 0.5, "arranca rápido");
        assert_eq!(part(0.9, 0.3, 0.8), 1.);
        assert!(overshoot(0.).abs() < 1e-6 && (overshoot(1.) - 1.).abs() < 1e-6);
        let top = (0..100).map(|i| overshoot(i as f32 / 100.)).fold(0., f32::max);
        assert!((1.02..1.1).contains(&top), "se pasa apenas: {top}");
    }

    #[test]
    fn enter_curve_starts_and_ends_in_place() {
        let f = enter();
        assert!(f(0.).abs() < 1e-3);
        assert!((f(1.) - 1.).abs() < 1e-3);
        // La entrada va adelantada: a mitad de tiempo ya recorrió casi todo.
        assert!(enter()(0.5) > 0.85);
        assert_eq!(lerp(10., 20., 0.5), 15.);
    }

    #[test]
    fn leaving_starts_slow_and_push_always_brakes() {
        assert!(leave()(0.5) < 0.4);
        assert!(PUSH.close < PUSH.open && FLOAT.close < FLOAT.open && MENU.close < MENU.open);
        assert!(!PUSH.drops && FLOAT.drops && MENU.drops);
    }

    #[test]
    fn a_closed_dialog_is_gone_but_still_painted() {
        let mut held = Held::default();
        assert!(!held.close());
        held.open(1);
        assert!(held.is_some() && held.close());
        assert!(!held.is_some() && held.as_mut().is_none());
        assert_eq!(held.seen(), Some(&1));
        // Reabrir a medio salir enseña lo nuevo, no lo que se iba.
        held.open(2);
        assert_eq!(held.seen(), Some(&2));
    }

    #[test]
    fn glide_moves_only_when_something_opened_or_closed() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let step = |last, place, width, key, ms| Ride::step(Some(last), place, width, (key, Hold::Left, None), at(ms));
        let rest = Ride::step(None, 500., 900., (0, Hold::Left, None), t0);
        assert_eq!((rest.seen, rest.start.is_none()), (500., true));
        // Arrastrar el divisor: se mueve de una vez.
        let dragged = step(rest, 520., 860., 0, 10);
        assert_eq!((dragged.seen, dragged.start.is_none()), (520., true));
        // Se abre la barra: arranca donde estaba y llega a su sitio.
        let opened = step(dragged, 600., 700., 1, 20);
        assert_eq!(opened.seen, 520.);
        let half = step(opened, 600., 700., 1, 60);
        assert!(half.seen > 540. && half.seen < 600.);
        // Se cierra a medias: sigue desde donde se veía, sin saltar.
        let back = step(half, 520., 860., 0, 60);
        assert_eq!(back.seen, half.seen);
        let done = step(back, 520., 860., 0, 60 + 160);
        assert_eq!((done.seen, done.start.is_none()), (520., true));
    }

    #[test]
    fn a_chat_holds_the_edge_of_its_text() {
        let chat = Hold::Column(800.);
        // Cabe centrada: manda el centro. No cabe: el borde izquierdo.
        assert_eq!((chat.edge(200., 1000.), chat.edge(40., 1320.)), (300., 300.));
        assert_eq!((chat.edge(248., 700.), Hold::Left.edge(248., 1000.)), (248., 248.));
    }

    #[test]
    fn a_menu_unfolds_from_its_button() {
        let b = Bounds::new(point(px(100.), px(100.)), size(px(200.), px(300.)));
        let mask = |t, up| Unfold { t, up, child: div().into_any_element() }.mask(b).map(|m| m.bounds);
        let (down, up) = (mask(0., false).unwrap(), mask(0., true).unwrap());
        assert_eq!((down.top(), down.bottom()), (px(60.), px(220.)));
        assert_eq!((up.top(), up.bottom()), (px(280.), px(440.)));
        // Abierto del todo no recorta nada: la sombra se ve entera.
        assert!(mask(1., false).is_none());
    }
}
