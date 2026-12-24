//! La bienvenida: el cartel que ve quien abre kuaky por primera vez.
//!
//! Tres pasos: con qué agente, en qué carpeta y el primer mensaje. El dibujo y la cámara
//! están en `poster`; aquí, qué se elige y en qué orden entra el texto. La coreografía,
//! con sus tiempos, en docs/diseno/temas.md §6.

use crate::agents::{self, SignIn};
use crate::home::{HomeView, tilde};
use crate::motion;
use crate::poster::{BAR_WEIGHT, Colors, EYE, Frame, Pose, Scene};
use crate::project::Harness;
use crate::state;
use crate::style;
use crate::terminal_view::TerminalView;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::{TITLE_BAR_HEIGHT, TitleBar, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kuaky_term::Launch;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

/// Primera entrada completa: cabeza, pico, ojo, raya y texto.
const INTRO: Duration = Duration::from_millis(1150);
/// El texto espera a que el color nuevo ya esté detrás.
const TEXT_WAIT: Duration = Duration::from_millis(430);
const TEXT_IN: Duration = Duration::from_millis(560);
const TEXT_OUT: Duration = Duration::from_millis(130);
/// Lo que tarda en quitarse el cartel y dejar ver el proyecto.
pub const EXIT: Duration = Duration::from_millis(340);
/// Alto de cada fila, en unidades del boceto.
const ROW: f32 = 60.;
const MAX_FOLDERS: usize = 4;

const IDEAS: [&str; 3] = ["Explain how this project is organized", "Find a bug worth fixing today", "Write the tests this project is missing"];
/// Con más letras que estas, el mensaje pide más de una línea y las ideas se quitan.
const ONE_LINE: usize = 44;

pub enum WelcomeEvent {
    Skip,
    Start { folder: PathBuf, harness: Harness, message: String },
}

#[derive(Clone, Debug, PartialEq)]
enum AgentState {
    Looking,
    Missing,
    Installing,
    Failed(String),
    /// `signed`: `None` mientras se le pregunta.
    Found { path: PathBuf, signed: Option<SignIn> },
}

impl AgentState {
    fn label(&self) -> SharedString {
        match self {
            Self::Looking | Self::Found { signed: None, .. } => "Looking…".into(),
            Self::Missing => "Not installed".into(),
            Self::Installing => "Installing…".into(),
            Self::Failed(why) => why.clone().into(),
            Self::Found { signed: Some(SignIn::Yes), .. } => "Ready".into(),
            Self::Found { signed: Some(SignIn::No), .. } => "Not signed in".into(),
            Self::Found { signed: Some(SignIn::Unknown), .. } => "Installed".into(),
        }
    }

    /// Para elegir de entrada el que menos trabajo pide.
    fn rank(&self) -> u8 {
        match self {
            Self::Found { signed: Some(SignIn::Yes), .. } => 0,
            Self::Found { signed: None, .. } => 1,
            Self::Found { signed: Some(SignIn::Unknown), .. } => 2,
            Self::Found { .. } => 3,
            _ => 4,
        }
    }
}

/// Lo que hace la raya roja en el paso 1.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Next {
    Wait,
    Install,
    SignIn,
    Continue,
}

fn next(state: &AgentState) -> Next {
    match state {
        AgentState::Looking | AgentState::Installing | AgentState::Found { signed: None, .. } => Next::Wait,
        AgentState::Missing | AgentState::Failed(_) => Next::Install,
        AgentState::Found { signed: Some(SignIn::No), .. } => Next::SignIn,
        AgentState::Found { .. } => Next::Continue,
    }
}

/// Iniciando sesión en una terminal, dentro del cartel.
struct SigningIn {
    harness: Harness,
    terminal: Entity<TerminalView>,
    /// Se preguntó a mano y todavía no.
    not_yet: bool,
}

pub struct WelcomeView {
    focus: FocusHandle,
    home: Entity<HomeView>,
    step: usize,
    /// Paso del que se viene: de ahí sale hacia qué lado entra el texto.
    came_from: usize,
    /// `false` solo en el primer cuadro: la entrada arranca en el segundo.
    awake: bool,
    leaving: bool,
    agents: Vec<(Harness, AgentState)>,
    agent: usize,
    /// Ya eligió: lo que se encuentre después no le cambia la selección.
    chosen: bool,
    signing_in: Option<SigningIn>,
    folders: Vec<PathBuf>,
    /// `folders.len()` = "Another folder".
    folder: usize,
    message: Entity<TextareaState>,
    /// Idea que se está escribiendo sola, completa.
    typing: Option<&'static str>,
    /// Mandó el mensaje, pero el chat de Claude todavía se está bajando.
    waiting: bool,
    blinks: u32,
    gaze: (f32, f32),
    demo: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<WelcomeEvent> for WelcomeView {}

impl WelcomeView {
    pub fn new(home: Entity<HomeView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let message = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 3).submit_on_enter(true));
        let subs = vec![
            cx.subscribe_in(&message, window, |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { shift: false, .. } => this.go_on(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
            cx.observe(&home, |this, _, cx| this.find_folders(cx)),
            // Vuelve del navegador o de instalar algo por su cuenta.
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.look(cx);
                }
            }),
            cx.observe_global_in::<crate::claude_updates::Updates>(window, |this, window, cx| {
                if this.waiting && !crate::claude_updates::is_busy(cx) {
                    this.start(window, cx);
                }
                cx.notify();
            }),
        ];
        let mut this = Self {
            focus: cx.focus_handle(),
            home,
            step: 0,
            came_from: 0,
            awake: false,
            leaving: false,
            agents: Harness::AGENTS.map(|h| (h, AgentState::Looking)).into(),
            agent: 0,
            chosen: false,
            signing_in: None,
            folders: Vec::new(),
            folder: 0,
            message,
            typing: None,
            waiting: false,
            blinks: 0,
            gaze: (0., 0.),
            demo: false,
            _subs: subs,
        };
        #[cfg(feature = "screenshot")]
        this.demo_state(window, cx);
        this.find_folders(cx);
        this.look(cx);
        window.focus(&this.focus, cx);
        this
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        match self.step {
            2 => self.message.update(cx, |m, cx| m.focus(window, cx)),
            _ => window.focus(&self.focus, cx),
        }
    }

    /// Se quita: la raya vuelve a ser cursor y el cartel se desvanece.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        self.leaving = true;
        cx.notify();
    }

    // ── agentes ────────────────────────────────────────────────────────

    fn look(&mut self, cx: &mut Context<Self>) {
        if self.demo {
            return;
        }
        let settings = state::get(cx).settings.clone();
        cx.spawn(async move |this, cx| {
            let custom = move |h: Harness| Some(settings.agent(h.key()).binary_path.trim().to_string()).filter(|p| !p.is_empty()).map(PathBuf::from);
            let found = cx.background_executor().spawn(async move { agents::detect(custom) }).await;
            this.update(cx, |this, cx| this.on_found(found, cx)).ok();
        })
        .detach();
    }

    fn on_found(&mut self, found: HashMap<Harness, PathBuf>, cx: &mut Context<Self>) {
        for (harness, state) in &mut self.agents {
            match (found.get(harness), &state) {
                (_, AgentState::Installing) => {}
                // Lo que ya se sabía sigue a la vista mientras se vuelve a preguntar.
                (Some(path), AgentState::Found { signed, .. }) => *state = AgentState::Found { path: path.clone(), signed: *signed },
                (Some(path), _) => *state = AgentState::Found { path: path.clone(), signed: None },
                (None, AgentState::Failed(_)) => {}
                (None, _) => *state = AgentState::Missing,
            }
        }
        self.prefer();
        // El chat de Claude necesita además su adaptador: se baja mientras elige carpeta.
        if found.contains_key(&Harness::Claude) && Harness::Claude.chat_command().is_none() {
            crate::claude_updates::check_now(cx);
        }
        for (harness, path) in found {
            cx.spawn(async move |this, cx| {
                let signed = cx.background_executor().spawn(async move { agents::sign_in(harness, &path) }).await;
                this.update(cx, |this, cx| this.on_signed(harness, signed, cx)).ok();
            })
            .detach();
        }
        cx.notify();
    }

    fn on_signed(&mut self, harness: Harness, answer: SignIn, cx: &mut Context<Self>) {
        let Some(i) = self.agents.iter().position(|(h, _)| *h == harness) else { return };
        let AgentState::Found { signed, .. } = &mut self.agents[i].1 else { return };
        let news = *signed != Some(answer);
        *signed = Some(answer);
        if news && answer == SignIn::Yes && i == self.agent {
            self.blinks += 1;
        }
        self.prefer();
        cx.notify();
    }

    fn prefer(&mut self) {
        if !self.chosen {
            self.agent = (0..self.agents.len()).min_by_key(|i| self.agents[*i].1.rank()).unwrap_or(0);
        }
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        let harness = self.harness();
        if !agents::installs_here(harness) {
            cx.open_url(agents::ANTIGRAVITY_URL);
            return;
        }
        self.agents[self.agent].1 = AgentState::Installing;
        cx.notify();
        if self.demo {
            return;
        }
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { agents::install(harness) }).await;
            this.update(cx, |this, cx| {
                if let Some((_, state)) = this.agents.iter_mut().find(|(h, _)| *h == harness) {
                    *state = result.map_or_else(AgentState::Failed, |_| AgentState::Looking);
                }
                this.look(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let harness = self.harness();
        let AgentState::Found { path, .. } = self.agents[self.agent].1.clone() else { return };
        let Some(command) = agents::login_command(harness, &path) else { return };
        #[cfg(feature = "screenshot")]
        let command = if self.demo { "echo 'Opening browser to sign in…'".to_string() } else { command };
        let launch = Launch { cwd: dirs::home_dir().unwrap_or_else(std::env::temp_dir), command: Some(command), prefill: None, env: Vec::new() };
        let terminal = cx.new(|cx| TerminalView::new(harness.label(), launch, None, window, cx));
        self.signing_in = Some(SigningIn { harness, terminal, not_yet: false });
        cx.notify();
        if self.demo {
            return;
        }
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let Ok(true) = this.update(cx, |this, _| this.signing_in.as_ref().is_some_and(|s| s.harness == harness)) else { return };
            let path = path.clone();
            if cx.background_executor().spawn(async move { agents::sign_in(harness, &path) }).await == SignIn::Yes {
                this.update_in(cx, |this, window, cx| this.signed_in(harness, window, cx)).ok();
                return;
            }
        })
        .detach();
    }

    fn signed_in(&mut self, harness: Harness, window: &mut Window, cx: &mut Context<Self>) {
        if self.signing_in.as_ref().is_some_and(|s| s.harness == harness) {
            self.close_sign_in(window, cx);
        }
        self.on_signed(harness, SignIn::Yes, cx);
    }

    fn close_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.signing_in = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// "I’ve signed in", sin esperar a la siguiente pregunta automática.
    fn check_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let harness = self.harness();
        let AgentState::Found { path, .. } = self.agents[self.agent].1.clone() else { return };
        cx.spawn_in(window, async move |this, cx| {
            let answer = cx.background_executor().spawn(async move { agents::sign_in(harness, &path) }).await;
            this.update_in(cx, |this, window, cx| match answer {
                SignIn::No => {
                    if let Some(s) = &mut this.signing_in {
                        s.not_yet = true;
                    }
                    cx.notify();
                }
                _ => this.signed_in(harness, window, cx),
            })
            .ok();
        })
        .detach();
    }

    fn harness(&self) -> Harness {
        self.agents[self.agent].0
    }

    // ── carpetas y mensaje ─────────────────────────────────────────────

    fn find_folders(&mut self, cx: &mut Context<Self>) {
        if self.demo {
            return;
        }
        let home_dir = dirs::home_dir();
        let mut folders = self.home.read(cx).recent_projects(cx);
        folders.retain(|p| Some(p) != home_dir.as_ref() && p.parent().is_some());
        folders.truncate(MAX_FOLDERS);
        if folders != self.folders {
            // La que ya eligió sigue siendo la misma aunque cambie de lugar.
            let picked = self.folders.get(self.folder).cloned();
            self.folder = picked.and_then(|p| folders.iter().position(|f| *f == p)).unwrap_or(0);
            self.folders = folders;
            cx.notify();
        }
    }

    fn pick_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Choose".into()) });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            this.update_in(cx, |this, window, cx| {
                this.folders.retain(|p| *p != path);
                this.folders.insert(0, path);
                this.folders.truncate(MAX_FOLDERS);
                this.folder = 0;
                this.go(2, window, cx);
            })
            .ok();
        })
        .detach();
    }

    fn folder_name(&self) -> Option<String> {
        self.folders.get(self.folder).map(|p| name_of(p))
    }

    /// La idea se escribe sola, encima de la raya.
    fn take_idea(&mut self, text: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.message.update(cx, |m, cx| m.focus(window, cx));
        if cx.reduce_motion() {
            self.message.update(cx, |m, cx| m.set_value(text, window, cx));
            return;
        }
        self.typing = Some(text);
        self.message.update(cx, |m, cx| m.set_value("", window, cx));
        cx.spawn_in(window, async move |this, cx| {
            let ends: Vec<usize> = text.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
            let mut shown = 0;
            for end in ends {
                cx.background_executor().timer(motion::paced(Duration::from_millis(11))).await;
                let go_on = this.update_in(cx, |this, window, cx| {
                    // Eligió otra, o ya está escribiendo encima.
                    let mine = this.typing == Some(text) && this.message.read(cx).value().as_ref() == &text[..shown];
                    if mine {
                        this.message.update(cx, |m, cx| m.set_value(&text[..end], window, cx));
                    }
                    mine
                });
                if !matches!(go_on, Ok(true)) {
                    return;
                }
                shown = end;
            }
            this.update(cx, |this, _| this.typing = None).ok();
        })
        .detach();
    }

    fn written(&self, cx: &App) -> String {
        match self.typing {
            Some(text) => text.to_string(),
            None => self.message.read(cx).value().trim().to_string(),
        }
    }

    // ── pasos ──────────────────────────────────────────────────────────

    fn go(&mut self, step: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.came_from = self.step;
        self.step = step;
        self.waiting = false;
        self.focus(window, cx);
        cx.notify();
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.signing_in.is_some() {
            self.close_sign_in(window, cx);
        } else if self.step > 0 {
            self.go(self.step - 1, window, cx);
        }
    }

    /// Lo que dice la raya roja.
    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.leaving {
            return;
        }
        match self.step {
            0 if self.signing_in.is_some() => self.check_sign_in(window, cx),
            0 => match next(&self.agents[self.agent].1) {
                Next::Wait => {}
                Next::Install => self.install(cx),
                Next::SignIn => self.sign_in(window, cx),
                Next::Continue => self.go(1, window, cx),
            },
            1 if self.folder >= self.folders.len() => self.pick_folder(window, cx),
            1 => self.go(2, window, cx),
            _ => {
                let no_chat = self.harness() == Harness::Claude && Harness::Claude.chat_command().is_none();
                if no_chat && crate::claude_updates::is_busy(cx) {
                    self.waiting = true;
                    cx.notify();
                } else {
                    self.start(window, cx);
                }
            }
        }
    }

    fn start(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.folders.get(self.folder).cloned() else { return };
        self.waiting = false;
        cx.emit(WelcomeEvent::Start { folder, harness: self.harness(), message: self.written(cx) });
    }

    fn choose(&mut self, i: usize, cx: &mut Context<Self>) {
        match self.step {
            0 => {
                self.chosen = true;
                if self.agent != i {
                    self.agent = i;
                    self.blinks += 1;
                }
            }
            _ => self.folder = i,
        }
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.signing_in.is_some() || self.step > 1 {
            return;
        }
        let (now, count) = if self.step == 0 { (self.agent, self.agents.len()) } else { (self.folder, self.folders.len() + 1) };
        match ev.keystroke.key.as_str() {
            "up" => self.choose(now.saturating_sub(1), cx),
            "down" => self.choose((now + 1).min(count - 1), cx),
            "enter" => self.go_on(window, cx),
            _ => return,
        }
        // Con el teclado, el pato mira la fila elegida.
        if self.step == 0 {
            self.gaze = (4.5, -2.5 + self.agent as f32 * 1.4);
        }
        cx.stop_propagation();
    }

    /// El ojo sigue al mouse.
    fn watch(&mut self, at: Point<Pixels>, frame: &Frame, top: f32, cx: &mut Context<Self>) {
        if self.step != 0 || self.leaving {
            return;
        }
        let eye = frame.logo().at(EYE);
        let (dx, dy) = (f32::from(at.x) - eye.0, f32::from(at.y) - top - eye.1);
        let far = dx.hypot(dy).max(1.);
        let reach = 5. * (far / (260. * frame.k)).min(1.);
        self.gaze = (dx / far * reach, dy / far * reach);
        cx.notify();
    }

    // ── dibujo ─────────────────────────────────────────────────────────

    /// Cuánto se ve el texto del paso `i` (reloj parejo; cada pieza le pone su curva) y de
    /// qué lado viene: al acercarse la cámara todo se corre a la derecha; al alejarse, al revés.
    fn presence(&self, i: usize, z: f32, window: &mut Window, cx: &mut App) -> (f32, f32) {
        let on = self.awake && !self.leaving && self.step == i;
        // Si se arrepintió a medio camino, la cámara tiene menos que recorrer.
        let far = if self.came_from == self.step { 1. } else { (z - i as f32).abs().min(1.) };
        let (wait, time) = if on { (TEXT_WAIT.mul_f32(far), TEXT_IN) } else { (Duration::ZERO, TEXT_OUT) };
        let t = motion::toward(("welcome-text", i), if on { 1. } else { 0. }, wait, time, |t| t, window, cx);
        let from = if i == self.step { self.came_from } else { self.step };
        (t, if from > i { 1. } else { -1. })
    }

    fn row(&self, page: &Page, i: usize, count: usize, name: SharedString, note: SharedString, on: bool, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let step = page.step;
        let start = 0.26 + 0.22 * (i as f32 / count.max(2) as f32).sqrt();
        let lit = motion::toward(("welcome-row", step * 10 + i), if on { 1. } else { 0.62 }, Duration::ZERO, motion::FAST, motion::enter(), window, cx);
        let u = page.frame.u;
        page.piece(h_flex(), start, start + 0.44, 18. - 2. * i as f32, window)
            .id(("welcome-row", step * 10 + i))
            .h(px(ROW * u))
            .gap_4()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(page.ink.opacity(0.22))
            .cursor_pointer()
            .group("welcome-row")
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when_some(style::display_font(), |d, f| d.font_family(f))
                    .text_size(px(30. * u))
                    .opacity(lit)
                    .group_hover("welcome-row", |d| d.opacity(1.))
                    .child(name),
            )
            .child(div().flex_none().max_w(px(270. * u)).truncate().text_size(px((14. * u).max(12.))).text_color(page.muted).child(note))
    }

    /// Las filas de un paso, con la línea de la elegida deslizándose entre ellas.
    fn list(&self, page: &Page, rows: Vec<Stateful<Div>>, chosen: usize, window: &mut Window, cx: &mut App) -> Div {
        let row = ROW * page.frame.u;
        let y = motion::toward(("welcome-line", page.step), chosen as f32, Duration::ZERO, motion::NORMAL, motion::enter(), window, cx);
        let line = motion::part(page.t, 0.5, 0.95);
        v_flex()
            .relative()
            .children(rows)
            // Crece desde la izquierda cuando las filas ya llegaron.
            .child(div().absolute().left_0().top(motion::whole((y + 1.) * row - 2., window)).h(px(2.)).w(relative(line)).bg(page.ink))
    }

    fn heading(&self, page: &Page, title: SharedString, text: SharedString, window: &Window) -> Div {
        let u = page.frame.u;
        v_flex()
            .child(
                page.piece(div(), 0., 0.62, 38., window)
                    .when_some(style::display_font(), |d, f| d.font_family(f))
                    .text_size(px(68. * u))
                    .line_height(px(74. * u))
                    // Al cambiar de título en el mismo paso, el nuevo se funde.
                    .child(motion::fade_in(div().child(title.clone()), SharedString::from(format!("title-{title}")), motion::NORMAL)),
            )
            .child(
                page.piece(div(), 0.14, 0.7, 26., window)
                    .mt(px(12. * u))
                    .mb(px(20. * u))
                    .text_size(px((18. * u).max(13.)))
                    .line_height(px((26. * u).max(19.)))
                    .text_color(page.muted)
                    .child(text),
            )
    }

    fn agents_page(&self, page: &Page, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if let Some(s) = &self.signing_in {
            let text = if s.not_yet { "Not signed in yet. Finish in your browser and try again." } else { "Your browser opens. Finish there and come back." };
            return self.heading(page, format!("Sign in to\n{}", s.harness.label()).into(), text.into(), window).child(
                page.piece(div(), 0.3, 0.9, 10., window)
                    .h(px(ROW * 4.6 * page.frame.u))
                    .overflow_hidden()
                    .rounded_md()
                    .border_1()
                    .border_color(page.ink.opacity(0.22))
                    .text_color(style::text())
                    .child(s.terminal.clone()),
            );
        }
        let count = self.agents.len();
        let rows = (0..count)
            .map(|i| {
                let (harness, state) = self.agents[i].clone();
                self.row(page, i, count, harness.label().into(), state.label(), i == self.agent, window, cx)
                    .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                        this.choose(i, cx);
                        if ev.click_count() > 1 {
                            this.go_on(window, cx);
                        }
                    }))
            })
            .collect();
        self.heading(page, "Who’s going\nto work?".into(), "kuaky runs the agents on your computer, with your own plan.".into(), window)
            .child(self.list(page, rows, self.agent, window, cx))
    }

    fn folders_page(&self, page: &Page, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let count = self.folders.len() + 1;
        let rows = (0..count)
            .map(|i| {
                let (name, note) = match self.folders.get(i) {
                    Some(p) => (name_of(p), p.parent().map(tilde).unwrap_or_default()),
                    None => (if i == 0 { "Choose a folder" } else { "Another folder" }.to_string(), String::new()),
                };
                self.row(page, i, count, name.into(), note.into(), i == self.folder, window, cx).on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                    this.choose(i, cx);
                    if i == this.folders.len() || ev.click_count() > 1 {
                        this.go_on(window, cx);
                    }
                }))
            })
            .collect();
        self.heading(page, "Where do\nthey work?".into(), "Open the folder of a project. You can add more later.".into(), window)
            .child(self.list(page, rows, self.folder, window, cx))
    }

    fn message_page(&self, page: &Page, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let short = self.message.read(cx).value().chars().count() <= ONE_LINE;
        let room = motion::toward("welcome-ideas", if short { 1. } else { 0. }, Duration::ZERO, motion::FAST, motion::enter(), window, cx);
        let rows: Vec<_> = IDEAS
            .into_iter()
            .enumerate()
            .map(|(i, idea)| {
                self.row(page, i, IDEAS.len(), idea.into(), "".into(), false, window, cx)
                    .on_click(cx.listener(move |this, _, window, cx| this.take_idea(idea, window, cx)))
            })
            .collect();
        self.heading(page, "What’s first?".into(), "Write it your way, or take one of these.".into(), window)
            .child(v_flex().max_w(px(760. * page.frame.u)).when(room > 0., |d| d.opacity(room).children(rows)))
    }

    /// El mensaje, escrito encima de la raya roja como sobre el cursor del logo.
    fn message_box(&self, page: &Page, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (frame, bar) = (&page.frame, page.frame.bar(2.));
        let u = frame.u;
        let empty = self.message.read(cx).value().is_empty();
        page.piece(div(), 0.3, 0.9, 12., window)
            .absolute()
            .left(motion::whole(bar.x + page.shift(0.3, 0.9, 12.), window))
            .bottom(px(frame.h - bar.y + 14. * u))
            .w(px(frame.w - 2. * bar.x))
            .when_some(style::display_font(), |d, f| d.font_family(f))
            .child(
                // El campo trae 10 px a cada lado: así la letra empieza donde empieza la raya.
                div().mx(px(-10.)).child(Textarea::new(&self.message).appearance(false).text_size(px(54. * u)).line_height(px(64. * u)).text_color(page.ink)),
            )
            .when(empty && self.typing.is_none(), |d| {
                d.child(div().absolute().left_0().bottom(px(8.)).text_size(px(54. * u)).line_height(px(64. * u)).text_color(page.muted.opacity(0.55)).child("Write it here"))
            })
    }

    /// Qué dice la raya, y si está ocupada.
    fn bar_label(&self, cx: &App) -> (String, bool) {
        let agent = self.harness().label();
        match self.step {
            0 if self.signing_in.is_some() => ("I’ve signed in".into(), false),
            0 => match &self.agents[self.agent].1 {
                AgentState::Looking | AgentState::Found { signed: None, .. } => ("Looking for agents".into(), true),
                AgentState::Installing => (format!("Installing {agent}"), true),
                AgentState::Failed(_) => ("Try again".into(), false),
                AgentState::Missing if !agents::installs_here(self.harness()) => (format!("Get {agent}"), false),
                AgentState::Missing => (format!("Install {agent}"), false),
                AgentState::Found { signed: Some(SignIn::No), .. } => (format!("Sign in to {agent}"), false),
                AgentState::Found { .. } => (format!("Continue with {agent}"), false),
            },
            1 => (self.folder_name().map_or("Choose a folder".into(), |n| format!("Work in {n}")), false),
            _ if self.waiting => (format!("Getting {agent} ready"), true),
            _ if self.written(cx).is_empty() => (self.folder_name().map_or("Open".into(), |n| format!("Open {n}")), false),
            _ => (format!("Send to {agent}"), false),
        }
    }

    fn bar(&self, frame: &Frame, colors: &Colors, z: f32, intro: f32, shrunk: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let grown = motion::part(intro, 0.42, 0.86) * (1. - shrunk);
        let r = Frame::grown(frame.bar(z), grown);
        let (label, busy) = self.bar_label(cx);
        let t = (z - 1.).clamp(0., 1.);
        let size = (22. + 12. * t) * frame.u;
        let red = colors.red;
        div()
            .id("welcome-go")
            .absolute()
            .left(px(r.x))
            .top(px(r.y))
            .w(px(r.w))
            .h(px(r.h))
            .overflow_hidden()
            .bg(red)
            .opacity((intro * 12. - 4.8).clamp(0., 1.))
            .cursor_pointer()
            .hover(move |d| d.bg(motion::mix(red, white(), 0.07)))
            .active(move |d| d.bg(motion::mix(red, black(), 0.12)))
            .on_click(cx.listener(|this, _, window, cx| this.go_on(window, cx)))
            .child(
                h_flex()
                    .size_full()
                    .px(px((26. + 14. * t) * frame.u))
                    .items_center()
                    .whitespace_nowrap()
                    .text_size(px(size))
                    .font_weight(BAR_WEIGHT)
                    .text_color(colors.on_red)
                    .opacity(((grown - 0.7) / 0.3).clamp(0., 1.))
                    .child(motion::swap_in(div().min_w_0().truncate().child(label.clone()), SharedString::from(format!("bar-{label}"))))
                    .when(busy, |d| d.child(motion::blink(div().child("_"), "welcome-busy"))),
            )
    }

    fn title_bar(&self, frame: &Frame, colors: &Colors, z: f32, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mac = cfg!(target_os = "macos");
        // Solo en macOS la barra va encima del cartel: en los demás, los botones de la
        // ventana los pinta el tema y no se verían sobre cualquier color.
        let on = |x: f32| {
            let i = frame.behind(z, (x, 17.));
            if mac { (colors.ink[i], colors.muted[i]) } else { (style::text().into(), style::muted().into()) }
        };
        let (brand, _) = on(110.);
        let (ink, muted) = on(frame.w - 80.);
        let link = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .px_2()
                .py_0p5()
                .text_sm()
                .text_color(muted)
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .child(text)
                .occlude()
                .on_mouse_down(MouseButton::Left, crate::app::no_drag)
        };
        TitleBar::new().when(mac, |d| d.bg(transparent_black()).border_color(transparent_black())).child(
            h_flex()
                .flex_1()
                .when(mac && window.is_fullscreen(), |d| d.ml(px(-80.)))
                .pr_2()
                .gap_1p5()
                .items_center()
                .text_sm()
                .text_color(brand)
                .child(div().size(px(11.)).rounded_full().bg(colors.red))
                .child(div().font_weight(FontWeight::SEMIBOLD).child("kuaky"))
                .child(div().flex_1())
                .when(self.step > 0 || self.signing_in.is_some(), |d| {
                    d.child(link("welcome-back", "Back").on_click(cx.listener(|this, _, window, cx| this.back(window, cx))))
                })
                .child(link("welcome-skip", "Skip for now").on_click(cx.listener(|_, _, _, cx| cx.emit(WelcomeEvent::Skip)))),
        )
    }
}

fn name_of(path: &std::path::Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| tilde(path))
}

/// Un paso a medio entrar o salir.
struct Page {
    step: usize,
    frame: Frame,
    ink: Hsla,
    muted: Hsla,
    t: f32,
    side: f32,
}

impl Page {
    fn shift(&self, from: f32, to: f32, travel: f32) -> f32 {
        self.side * travel * self.frame.u * (1. - motion::part(self.t, from, to))
    }

    /// Una pieza del texto con su tramo del reloj. Lo importante entra antes y recorre más.
    fn piece(&self, el: Div, from: f32, to: f32, travel: f32, window: &Window) -> Div {
        el.relative().left(motion::whole(self.shift(from, to, travel), window)).opacity(motion::part(self.t, from, to))
    }
}

impl Render for WelcomeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.awake && !self.held() {
            // La entrada sale de un cuadro ya pintado: así no se pierde su arranque.
            cx.on_next_frame(window, |this, _, cx| {
                this.awake = true;
                cx.notify();
            });
        }
        let dark = style::is_dark();
        let colors = Colors::new(dark);
        // El cursor de escribir es el del logo; al quitarse el cartel vuelve el del tema.
        if component::Theme::global(cx).caret != colors.red {
            component::Theme::global_mut(cx).caret = colors.red;
        }
        let size = window.viewport_size();
        let top = if cfg!(target_os = "macos") { 0. } else { f32::from(TITLE_BAR_HEIGHT) };
        let frame = Frame::new(size.width.into(), f32::from(size.height) - top);

        let none = Duration::ZERO;
        let z = motion::toward("welcome-zoom", self.step as f32, none, motion::VOYAGE, motion::travel(), window, cx);
        let intro = motion::toward("welcome-intro", if self.awake { 1. } else { 0. }, none, INTRO, |t| t, window, cx);
        // El fundido va parejo en el tiempo; con la curva de la raya se vería como un corte.
        let exit = motion::toward("welcome-exit", if self.leaving { 1. } else { 0. }, none, EXIT, |t| t, window, cx);
        let shrunk = motion::travel()((exit / 0.7).min(1.));
        let blink = motion::toward("welcome-blink", self.blinks as f32, none, motion::NORMAL, |t| t, window, cx).fract();
        let gaze = |id: &'static str, to: f32, window: &mut Window, cx: &mut App| motion::toward(id, to, none, motion::NORMAL, motion::enter(), window, cx);
        let gaze = (gaze("welcome-gaze-x", self.gaze.0, window, cx), gaze("welcome-gaze-y", self.gaze.1, window, cx));

        let pose = Pose { intro, gaze, open: if blink > 0. { (2. * blink - 1.).abs() } else { 1. } };
        let scene = Scene::new(&frame, &colors, z, pose);

        let mut pages = Vec::new();
        for step in 0..3 {
            let (t, side) = self.presence(step, z, window, cx);
            if t <= 0. {
                continue;
            }
            let page = Page { step, frame, ink: colors.ink[step], muted: colors.muted[step], t, side };
            let (left, y, width) = frame.column(step);
            let body = match step {
                0 => self.agents_page(&page, window, cx),
                1 => self.folders_page(&page, window, cx),
                _ => self.message_page(&page, window, cx),
            };
            pages.push(body.absolute().left(px(left)).top(px(y)).w(px(width)).text_color(page.ink));
            if step == 2 {
                pages.push(self.message_box(&page, window, cx));
            }
        }
        let bar = frame.bar(2.);
        let waiting = self.waiting.then(|| {
            div()
                .id("welcome-terminal")
                .absolute()
                .left(px(bar.x + bar.w + 24. * frame.u))
                .top(px(bar.y + bar.h / 2. - 10.))
                .text_sm()
                .text_color(colors.muted[2])
                .cursor_pointer()
                .hover(|d| d.text_color(colors.ink[2]))
                .child("Use the terminal instead")
                .on_click(cx.listener(|this, _, window, cx| this.start(window, cx)))
        });

        div()
            .id("welcome")
            .absolute()
            .inset_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .opacity(1. - ((exit - 0.3) / 0.7).clamp(0., 1.))
            // Al irse ya no estorba: el proyecto de abajo recibe los clics.
            .when(!self.leaving, |d| d.occlude())
            .track_focus(&self.focus)
            .key_context("Welcome")
            .on_key_down(cx.listener(Self::on_key))
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" && this.signing_in.is_none() {
                    this.back(window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| this.watch(ev.position, &frame, top, cx)))
            .when(top > 0., |d| d.child(self.title_bar(&frame, &colors, z, window, cx)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(canvas(|_, _, _| {}, move |bounds, _, window, _| scene.paint(bounds, window)).absolute().inset_0())
                    .children(pages)
                    .child(self.bar(&frame, &colors, z, intro, shrunk, cx))
                    .children(waiting)
                    .when(top == 0., |d| d.child(div().absolute().top_0().left_0().right_0().child(self.title_bar(&frame, &colors, z, window, cx)))),
            )
    }
}

// ── capturas de desarrollo ─────────────────────────────────────────────

#[cfg(not(feature = "screenshot"))]
impl WelcomeView {
    fn held(&self) -> bool {
        false
    }
}

#[cfg(feature = "screenshot")]
impl WelcomeView {
    /// Para tomar la entrada cuadro a cuadro, espera a su paso de `KUAKY_DEMO_MOTION`.
    fn held(&self) -> bool {
        std::env::var("KUAKY_DEMO_MOTION").is_ok_and(|m| m.starts_with("intro"))
    }

    /// `KUAKY_DEMO_WELCOME=1|2|3` abre en ese paso, y `KUAKY_DEMO_AGENTS=ready|out|none` pone
    /// agentes inventados. Con `KUAKY_DEMO_WELCOME=real` busca los de esta computadora.
    fn demo_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(step) = std::env::var("KUAKY_DEMO_WELCOME").ok().filter(|s| s != "real") else { return };
        self.demo = true;
        let found = |signed| AgentState::Found { path: "/usr/local/bin/agent".into(), signed: Some(signed) };
        let states = match std::env::var("KUAKY_DEMO_AGENTS").as_deref() {
            Ok("none") => [AgentState::Missing, AgentState::Missing, AgentState::Missing, AgentState::Missing, AgentState::Missing],
            Ok("out") => [found(SignIn::No), AgentState::Missing, AgentState::Missing, AgentState::Failed("Needs Node.js (nodejs.org)".into()), AgentState::Missing],
            _ => [found(SignIn::Yes), found(SignIn::Yes), AgentState::Missing, found(SignIn::Unknown), AgentState::Missing],
        };
        for ((_, state), demo) in self.agents.iter_mut().zip(states) {
            *state = demo;
        }
        let code = dirs::home_dir().unwrap_or_default().join("code");
        self.folders = ["tienda", "reservas-api", "sitio"].map(|n| code.join(n)).into();
        self.step = step.parse::<usize>().unwrap_or(1).clamp(1, 3) - 1;
        self.came_from = self.step;
        if self.step == 2 {
            self.message.update(cx, |m, cx| m.set_value(IDEAS[0], window, cx));
        }
    }

    /// Un paso de `KUAKY_DEMO_MOTION`.
    pub fn demo_motion(&mut self, step: &str, window: &mut Window, cx: &mut Context<Self>) {
        match step {
            "next" => self.go_on(window, cx),
            "back" => self.back(window, cx),
            "down" => self.choose((self.agent + 1).min(self.agents.len() - 1), cx),
            "idea" => self.take_idea(IDEAS[1], window, cx),
            "skip" => cx.emit(WelcomeEvent::Skip),
            // La carpeta que daría el diálogo del sistema.
            "folder" => self.folders = std::env::var("KUAKY_DEMO_FOLDER").map(PathBuf::from).into_iter().collect(),
            "intro" => self.awake = true,
            _ => {}
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{AgentState, IDEAS, Next, ONE_LINE, next};
    use crate::agents::SignIn;

    fn found(signed: Option<SignIn>) -> AgentState {
        AgentState::Found { path: "/bin/claude".into(), signed }
    }

    #[test]
    fn the_red_bar_always_has_the_next_thing_to_do() {
        assert_eq!(next(&AgentState::Missing), Next::Install);
        assert_eq!(next(&AgentState::Failed("Needs Node.js".into())), Next::Install, "se puede reintentar");
        assert_eq!(next(&found(Some(SignIn::No))), Next::SignIn);
        assert_eq!(next(&found(Some(SignIn::Yes))), Next::Continue);
        assert_eq!(next(&found(Some(SignIn::Unknown))), Next::Continue, "no saber no detiene a nadie");
        for busy in [AgentState::Looking, AgentState::Installing, found(None)] {
            assert_eq!(next(&busy), Next::Wait);
        }
    }

    #[test]
    fn the_agent_that_asks_for_less_goes_first() {
        let mut all = [AgentState::Missing, found(Some(SignIn::No)), found(Some(SignIn::Unknown)), found(None), found(Some(SignIn::Yes))];
        all.sort_by_key(|s| s.rank());
        assert_eq!(all[0], found(Some(SignIn::Yes)));
        assert_eq!(all[4], AgentState::Missing);
    }

    #[test]
    fn every_idea_fits_in_one_line() {
        assert!(IDEAS.iter().all(|i| i.chars().count() <= ONE_LINE));
    }
}
