//! Root window: title bar, active screen (Home or Project), and Settings modal.

use crate::home::{HomeEvent, HomeView, tilde};
use crate::icons;
use crate::motion::Held;
use crate::palette::{Entry, Group, Icon, Palette, PaletteEvent, Run};
use crate::project::{OpenBrowser, ProjectView, SearchProject};
use crate::settings::{SettingsEvent, SettingsView};
use crate::state;
use crate::style;
use crate::welcome::{WelcomeEvent, WelcomeView};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{TitleBar, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::PathBuf;

actions!(kuaky, [Quit, GoHome, OpenFolder, OpenSettings, Hide, HideOthers, ShowAll, Minimize, Zoom, OpenRepo, NextProject, PrevProject, CloseProject, OpenPalette, Welcome]);

const REPO_URL: &str = "https://github.com/Antony-potato/kuaky";

static QUITTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// kuaky is closing (sessions ending now must stay saved as open).
pub fn quitting() -> bool {
    QUITTING.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn init(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| {
        QUITTING.store(true, std::sync::atomic::Ordering::Relaxed);
        cx.quit()
    });
    cx.on_app_quit(|_| {
        QUITTING.store(true, std::sync::atomic::Ordering::Relaxed);
        crate::chat_view::flush_threads();
        crate::lines::flush();
        // Si no, los agentes seguirían trabajando sin que nadie los vea.
        kuaky_acp::close_all();
        async {}
    })
    .detach();
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &OpenRepo, cx| cx.open_url(REPO_URL));
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("cmd-o", OpenFolder, None),
        KeyBinding::new("cmd-shift-h", GoHome, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-alt-right", NextProject, None),
        KeyBinding::new("cmd-alt-left", PrevProject, None),
        KeyBinding::new("cmd-shift-w", CloseProject, None),
        KeyBinding::new("cmd-k", OpenPalette, None),
    ]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("ctrl-o", OpenFolder, Some("!Terminal")),
        KeyBinding::new("ctrl-shift-h", GoHome, Some("!Terminal")),
        KeyBinding::new("ctrl-,", OpenSettings, Some("!Terminal")),
        KeyBinding::new("ctrl-alt-right", NextProject, None),
        KeyBinding::new("ctrl-alt-left", PrevProject, None),
        KeyBinding::new("ctrl-k", OpenPalette, Some("!Terminal")),
    ]);
    set_menus(cx);
}

/// Native menu bar (macOS top bar).
fn set_menus(cx: &mut App) {
    use crate::project::{CloseTab, NewTerminal, NextTab, PrevTab, QuickOpenFile};
    use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
    cx.set_menus([
        Menu::new("kuaky").items([
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::separator(),
            MenuItem::action("Hide kuaky", Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action("Quit kuaky", Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action("Open Folder…", OpenFolder),
            MenuItem::action("Command Palette…", OpenPalette),
            MenuItem::action("Quick Open…", QuickOpenFile),
            MenuItem::action("Search in Project…", SearchProject),
            MenuItem::action("Browser", OpenBrowser),
            MenuItem::separator(),
            MenuItem::action("New Terminal", NewTerminal),
            MenuItem::action("Close Tab", CloseTab),
            MenuItem::action("Close Project", CloseProject),
            MenuItem::separator(),
            MenuItem::action("Home", GoHome),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("View").items([
            MenuItem::action("Home", GoHome),
            MenuItem::separator(),
            MenuItem::action("Next Tab", NextTab),
            MenuItem::action("Previous Tab", PrevTab),
            MenuItem::separator(),
            MenuItem::action("Next Project", NextProject),
            MenuItem::action("Previous Project", PrevProject),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", Zoom),
        ]),
        Menu::new("Help").items([MenuItem::action("Welcome to kuaky", Welcome), MenuItem::action("kuaky Repository", OpenRepo)]),
    ]);
}

pub struct KuakyApp {
    home: Entity<HomeView>,
    /// Open projects, as tabs in the title bar. They keep running when hidden.
    projects: Vec<Entity<ProjectView>>,
    /// Shown project (`None` = Home).
    active: Option<usize>,
    /// Observer of each open project (same order as `projects`).
    project_subs: Vec<Subscription>,
    settings: Held<Entity<SettingsView>>,
    /// Buscador ⌘K abierto.
    palette: Option<(Entity<Palette>, Subscription)>,
    /// La bienvenida, encima de todo mientras dure.
    welcome: Option<(Entity<WelcomeView>, Subscription)>,
    /// Memoria de kuaky y sus agentes (se mide cada 5 s).
    memory: Option<crate::memory::Usage>,
    _subscriptions: Vec<Subscription>,
}

impl KuakyApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let home = cx.new(HomeView::new);
        let sub = cx.subscribe_in(&home, window, |this, _, event: &HomeEvent, window, cx| match event {
            HomeEvent::OpenProject(path) => this.open_project(path.clone(), window, cx),
            HomeEvent::OpenLine(path, line) => {
                this.open_project(path.clone(), window, cx);
                if let Some(project) = this.current() {
                    project.update(cx, |p, cx| p.show_line(line.clone(), window, cx));
                }
            }
            HomeEvent::PickFolder => this.pick_folder(window, cx),
        });
        let obs = cx.observe(&home, |this, home, cx| {
            if let Some(events) = home.read(cx).events() {
                for project in &this.projects {
                    project.update(cx, |p, cx| p.set_usage(&events, cx));
                }
            }
        });
        // Con el modo "system", el tema sigue al claro/oscuro del sistema operativo.
        let appearance = cx.observe_window_appearance(window, |_, window, cx| crate::theme::apply(Some(window), cx));
        // Al cerrarse algo que tenía el teclado (buscar archivo, renombrar…) nadie se quedaba
        // con él y los atajos dejaban de servir hasta hacer clic.
        let lost = cx.on_focus_lost(window, |this, window, cx| {
            if let Some((welcome, _)) = &this.welcome {
                welcome.update(cx, |w, cx| w.focus(window, cx));
            } else if let Some(settings) = this.settings.as_ref() {
                settings.update(cx, |s, cx| s.focus(window, cx));
            } else if this.palette.is_none() {
                this.focus_project(window, cx);
            }
        });
        let mut this = Self {
            home,
            projects: Vec::new(),
            active: None,
            project_subs: Vec::new(),
            settings: Default::default(),
            palette: None,
            welcome: None,
            memory: None,
            _subscriptions: vec![sub, obs, appearance, lost],
        };
        this.watch_memory(cx);
        this.watch_tools(window, cx);
        // `KUAKY_DEMO_WELCOME=real` arranca como la app instalada: con lo guardado, o la bienvenida.
        let capture = std::env::var_os("KUAKY_SCREENSHOT").is_some() && std::env::var_os("KUAKY_DEMO_WELCOME").is_none_or(|w| w != "real");
        if let Some(path) = std::env::args().nth(1).map(PathBuf::from).filter(|p| p.is_dir()) {
            this.open_project(path, window, cx);
        } else if !capture && state::get(cx).is_first_run() {
            this.show_welcome(window, cx);
        } else if !capture {
            // Reopen the projects that were open when kuaky was closed.
            let saved = state::get(cx).clone();
            let mut open = saved.open.clone();
            if open.is_empty() {
                open.extend(saved.last_open.clone());
            }
            for path in open.iter().map(PathBuf::from).filter(|p| p.is_dir()) {
                this.open_project(path, window, cx);
            }
            match saved.last_open.as_deref().and_then(|l| this.index_of(std::path::Path::new(l), cx)) {
                Some(i) => this.activate(Some(i), window, cx),
                None => this.activate(None, window, cx),
            }
        }
        #[cfg(feature = "screenshot")]
        {
            // `KUAKY_DEMO_PROJECTS=a,b` opens more project tabs; `KUAKY_DEMO_HOME` ends on Home.
            if let Ok(more) = std::env::var("KUAKY_DEMO_PROJECTS") {
                for p in more.split(',').map(PathBuf::from).filter(|p| p.is_dir()) {
                    this.open_project(p, window, cx);
                }
                if this.projects.len() > 1 {
                    this.activate(Some(0), window, cx);
                }
            }
            if std::env::var("KUAKY_DEMO_HOME").is_ok() {
                this.activate(None, window, cx);
            }
            if let Ok(query) = std::env::var("KUAKY_DEMO_PALETTE") {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(std::time::Duration::from_secs(5)).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.toggle_palette(window, cx);
                        if let Some((p, _)) = &this.palette {
                            p.update(cx, |p, cx| p.demo_query(query, window, cx));
                        }
                    });
                })
                .detach();
            }
            if std::env::var("KUAKY_DEMO_WELCOME").is_ok_and(|w| w != "real") {
                this.show_welcome(window, cx);
            }
            if std::env::var("KUAKY_DEMO_SETTINGS").is_ok() {
                this.toggle_settings(window, cx);
            }
            match std::env::var("KUAKY_DEMO_MOTION") {
                Ok(steps) => Self::schedule_motion(steps, window, cx),
                Err(_) => Self::schedule_screenshot(window, cx),
            }
        }
        this
    }

    /// `KUAKY_DEMO_MOTION=bar,doc,close` hace cada cosa y guarda en la carpeta `KUAKY_SCREENSHOT`
    /// los cuadros de su animación; con `KUAKY_DEMO_SLOW=10` hay tiempo de tomarlos. `+` después
    /// de un paso toma solo sus primeros cuadros: el siguiente lo interrumpe.
    #[cfg(feature = "screenshot")]
    fn schedule_motion(steps: String, window: &mut Window, cx: &mut Context<Self>) {
        const FRAMES: u32 = 10;
        // La bienvenida dura más: se mira completa con los mismos cuadros.
        let whole = if std::env::var_os("KUAKY_DEMO_WELCOME").is_some() { crate::motion::VOYAGE * 14 / 10 } else { crate::motion::NORMAL };
        let Some(dir) = std::env::var_os("KUAKY_SCREENSHOT").map(PathBuf::from) else { return };
        let slow: u32 = std::env::var("KUAKY_DEMO_SLOW").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(7)).await;
            let (mut shots, mut draws) = (Vec::new(), Vec::new());
            for (n, step) in steps.split(',').enumerate() {
                let (step, frames) = step.strip_suffix('+').map_or((step, FRAMES + 2), |s| (s, 3));
                let every = if step == "skip" { crate::welcome::EXIT } else { whole } * slow / FRAMES;
                let key = step.strip_prefix("key-").and_then(|k| Keystroke::parse(k.to_string().leak()).ok());
                let click = step.strip_prefix("click-").and_then(|p| p.split_once(':')).and_then(|(x, y)| Some(point(px(x.parse().ok()?), px(y.parse().ok()?))));
                this.update_in(cx, |this, window, cx| match step {
                    "settings" => this.toggle_settings(window, cx),
                    "palette" => this.toggle_palette(window, cx),
                    "welcome" => this.show_welcome(window, cx),
                    // `key-down`: una tecla de verdad, con quien tenga el teclado.
                    _ if key.is_some() => {
                        if let Some(key) = key {
                            window.defer(cx, move |window, cx| {
                                window.dispatch_keystroke(key, cx);
                            });
                        }
                    }
                    // `click-300:400`: un clic de verdad en ese punto de la ventana.
                    _ if click.is_some() => {
                        if let Some(position) = click {
                            window.defer(cx, move |window, cx| {
                                let (button, modifiers, click_count) = (MouseButton::Left, Modifiers::default(), 1);
                                window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: None, modifiers }), cx);
                                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position, modifiers, click_count, first_mouse: false }), cx);
                                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, modifiers, click_count }), cx);
                            });
                        }
                    }
                    _ if this.welcome.is_some() => {
                        if let Some((w, _)) = &this.welcome {
                            w.update(cx, |w, cx| w.demo_motion(step, window, cx));
                        }
                    }
                    _ => {
                        if let Some(p) = this.current().cloned() {
                            p.update(cx, |p, cx| p.demo_motion(step, window, cx));
                        }
                    }
                })
                .ok();
                for f in 0..frames {
                    let shot = cx.update(|window, cx| {
                        window.refresh();
                        let start = std::time::Instant::now();
                        window.draw(cx).clear(cx);
                        draws.push(start.elapsed());
                        window.render_to_image()
                    });
                    if let Ok(Ok(img)) = shot {
                        shots.push((dir.join(format!("{n:02}-{step}-{f:02}.png")), img));
                    }
                    cx.background_executor().timer(every).await;
                }
            }
            draws.sort();
            if let (Some(half), Some(most)) = (draws.get(draws.len() / 2), draws.last()) {
                tracing::info!(?half, ?most, "lo que tarda en armarse un cuadro");
            }
            let save = move || shots.into_iter().for_each(|(path, img)| drop(img.save(path)));
            cx.background_executor().spawn(async move { save() }).await;
            cx.update(|_, cx| cx.quit()).ok();
        })
        .detach();
    }

    /// `KUAKY_SCREENSHOT=path.png` saves a window capture after a few seconds
    /// (`KUAKY_SCREENSHOT_DELAY`, default 6) and quits.
    #[cfg(feature = "screenshot")]
    fn schedule_screenshot(window: &mut Window, cx: &mut Context<Self>) {
        let Ok(path) = std::env::var("KUAKY_SCREENSHOT") else {
            return;
        };
        let delay: u64 = std::env::var("KUAKY_SCREENSHOT_DELAY")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(6);
        cx.spawn_in(window, async move |_, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(delay)).await;
            // An off-screen window gets no frames from macOS, so animations would be
            // captured at their first frame. Draw once, let them finish, then capture.
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .ok();
            cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
            cx.update(|window, cx| {
                window.refresh();
                let arena = window.draw(cx);
                arena.clear(cx);
                match window.render_to_image() {
                    Ok(img) => match img.save(&path) {
                        Ok(()) => tracing::info!(%path, "screenshot saved"),
                        Err(err) => tracing::error!(%err, "failed to save screenshot"),
                    },
                    Err(err) => tracing::error!(%err, "failed to render screenshot"),
                }
                cx.quit();
            })
            .ok();
        })
        .detach();
    }

    fn current(&self) -> Option<&Entity<ProjectView>> {
        self.active.and_then(|i| self.projects.get(i))
    }

    fn index_of(&self, path: &std::path::Path, cx: &App) -> Option<usize> {
        self.projects.iter().position(|p| p.read(cx).root() == path)
    }

    /// Shows project `i` (or Home) and saves which projects are open.
    fn activate(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.active = index.filter(|i| *i < self.projects.len());
        for (i, project) in self.projects.iter().enumerate() {
            let visible = Some(i) == self.active;
            project.update(cx, |p, _| p.set_visible(visible));
        }
        // Screenshot runs must not replace the user's open projects.
        if std::env::var_os("KUAKY_SCREENSHOT").is_none() {
            let open: Vec<String> = self.projects.iter().map(|p| p.read(cx).root().to_string_lossy().into_owned()).collect();
            let last = self.current().map(|p| p.read(cx).root().to_string_lossy().into_owned());
            state::update(cx, |s| {
                s.open = open;
                s.last_open = last;
            });
        }
        match self.current().cloned() {
            Some(project) => project.update(cx, |p, cx| p.focus_active(window, cx)),
            None => {
                self.home.update(cx, |home, cx| home.reload(cx));
                self.push_live(cx);
            }
        }
        cx.notify();
    }

    fn cycle(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.projects.len() as isize + 1; // + Home
        let pos = self.active.map(|i| i as isize + 1).unwrap_or(0);
        let next = (pos + delta).rem_euclid(n);
        self.activate((next > 0).then(|| next as usize - 1), window, cx);
    }

    /// Closes a project tab. Asks first if agents are still working in it.
    fn close_project(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.projects.get(index) else { return };
        let live = project.read(cx).live_summary(cx);
        let busy = live.working + live.needs_you;
        if busy == 0 {
            self.remove_project(index, window, cx);
            return;
        }
        let name = project_name(project.read(cx).root());
        let detail = format!(
            "{busy} agent session{} still running. They stop now; you can resume them later from Previous.",
            if busy == 1 { " is" } else { "s are" }
        );
        let answer = window.prompt(PromptLevel::Warning, &format!("Close {name}?"), Some(&detail), &["Close", "Cancel"], cx);
        let target = project.clone();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.ok() == Some(0) {
                this.update_in(cx, |this, window, cx| {
                    if let Some(i) = this.projects.iter().position(|p| *p == target) {
                        this.remove_project(i, window, cx);
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    fn remove_project(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.projects.remove(index);
        drop(self.project_subs.remove(index));
        let next = match self.active {
            Some(a) if a == index => index.checked_sub(1).or((!self.projects.is_empty()).then_some(0)),
            Some(a) if a > index => Some(a - 1),
            other => other,
        };
        self.activate(next, window, cx);
    }

    /// Live agent state of every open project, for Home's map.
    fn push_live(&self, cx: &mut Context<Self>) {
        let live: Vec<(PathBuf, crate::project::LiveSummary)> =
            self.projects.iter().map(|p| (p.read(cx).root().to_path_buf(), p.read(cx).live_summary(cx))).collect();
        self.home.update(cx, |home, cx| home.set_live(live, cx));
    }

    fn open_project(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.close_welcome(cx);
        let path = kuaky_git::real_path(&path);
        if let Some(i) = self.index_of(&path, cx) {
            self.activate(Some(i), window, cx);
            return;
        }
        let usage = self.home.read(cx).events();
        let project = cx.new(|cx| ProjectView::new(path, usage, window, cx));
        let obs = cx.observe(&project, |this, _, cx| {
            if this.active.is_none() {
                this.push_live(cx);
            }
            cx.notify();
        });
        self.project_subs.push(obs);
        // Demo data (screenshots) only goes into the first project: the one on the
        // command line. Others opened with `KUAKY_DEMO_PROJECTS` keep their real map.
        #[cfg(feature = "screenshot")]
        if self.projects.is_empty() {
            if let Ok(which) = std::env::var("KUAKY_DEMO_TERMINAL") {
                let harness = if which == "claude" { crate::project::Harness::Claude } else { crate::project::Harness::Shell };
                project.update(cx, |p, cx| p.open_terminal(harness, window, cx));
            }
            project.update(cx, |p, cx| p.demo(window, cx));
        }
        self.projects.push(project);
        self.activate(Some(self.projects.len() - 1), window, cx);
    }

    fn go_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_welcome(cx);
        self.activate(None, window, cx);
    }

    /// La primera vez, o desde Help → Welcome to kuaky.
    fn show_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.welcome.is_some() {
            return;
        }
        self.palette = None;
        self.close_settings(window, cx);
        let home = self.home.clone();
        let view = cx.new(|cx| WelcomeView::new(home, window, cx));
        let sub = cx.subscribe_in(&view, window, |this, _, ev: &WelcomeEvent, window, cx| match ev {
            WelcomeEvent::Skip => {
                this.close_welcome(cx);
                this.focus_project(window, cx);
            }
            WelcomeEvent::Start { folder, harness, message } => {
                // El proyecto se arma antes de quitar el cartel: así sale parejo.
                this.open_project(folder.clone(), window, cx);
                if let Some(project) = this.current().cloned() {
                    project.update(cx, |p, cx| p.start_with(*harness, message.clone(), window, cx));
                }
            }
        });
        self.welcome = Some((view, sub));
        cx.notify();
    }

    fn close_welcome(&mut self, cx: &mut Context<Self>) {
        let Some((view, _)) = &self.welcome else { return };
        let view = view.clone();
        view.update(cx, |w, cx| w.leave(cx));
        state::update(cx, |s| s.welcomed = true);
        let wait = if cx.reduce_motion() { std::time::Duration::ZERO } else { crate::motion::paced(crate::welcome::EXIT) };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| {
                if this.welcome.as_ref().is_some_and(|(w, _)| *w == view) {
                    this.welcome = None;
                    // El cursor de escribir vuelve a ser el del tema.
                    crate::theme::apply(None, cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.welcome.is_some() {
            return;
        }
        if self.settings.is_some() {
            self.close_settings(window, cx);
            return;
        }
        let view = cx.new(|cx| SettingsView::new(window, cx));
        let sub = cx.subscribe_in(&view, window, |this, _, ev: &SettingsEvent, window, cx| match ev {
            SettingsEvent::Close => this.close_settings(window, cx),
            SettingsEvent::Changed => {
                for project in &this.projects {
                    project.update(cx, |p, cx| p.on_settings_changed(cx));
                }
            }
        });
        self._subscriptions.push(sub);
        view.update(cx, |s, cx| s.focus(window, cx));
        self.settings.open(view);
        cx.notify();
    }

    /// El teclado vuelve enseguida a donde estaba, aunque Ajustes todavía vaya saliendo.
    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings.close() {
            return;
        }
        self.focus_project(window, cx);
        cx.notify();
    }

    fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.welcome.is_some() {
            return;
        }
        if self.palette.is_some() {
            self.close_palette(window, cx);
            return;
        }
        let current = self.current().cloned();
        let mut entries = Vec::new();
        // Primero lo del proyecto a la vista.
        if let Some(p) = &current {
            entries.extend(p.read(cx).palette_entries(None, cx));
        }
        for p in self.projects.iter().filter(|p| Some(*p) != current.as_ref()) {
            let name = project_name(p.read(cx).root());
            entries.extend(p.read(cx).palette_entries(Some(&name), cx));
        }
        entries.push(Entry::action("folder-open", "Open folder…", "", Run::OpenFolder));
        entries.push(Entry::action("house", "Home", "", Run::Home));
        entries.push(Entry::action("settings", "Settings", "", Run::Settings));
        entries.push(Entry::action("bot", "Welcome to kuaky", "", Run::Welcome));
        let shown = current.as_ref().map(|p| p.read(cx).root().to_path_buf());
        let open: Vec<PathBuf> = self.projects.iter().map(|p| p.read(cx).root().to_path_buf()).collect();
        let recent = state::get(cx).recent.iter().map(|r| PathBuf::from(&r.path)).filter(|p| !open.contains(p) && p.is_dir()).collect::<Vec<_>>();
        entries.extend(open.iter().chain(&recent).filter(|p| Some(*p) != shown.as_ref()).map(|p| Entry {
            group: Group::Projects,
            icon: Icon::Ui("folder"),
            title: project_name(p),
            detail: tilde(p),
            run: Run::Project(p.clone()),
        }));
        let view = cx.new(|cx| Palette::new(entries, shown, window, cx));
        let sub = cx.subscribe_in(&view, window, |this, _, ev: &PaletteEvent, window, cx| {
            this.close_palette(window, cx);
            if let PaletteEvent::Run(run) = ev {
                this.run_palette(run.clone(), window, cx);
            }
        });
        self.palette = Some((view, sub));
        cx.notify();
    }

    /// Cierra el buscador y devuelve el teclado a donde estaba.
    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.take().is_none() {
            return;
        }
        self.focus_project(window, cx);
        cx.notify();
    }

    fn focus_project(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(project) = self.current().cloned() {
            project.update(cx, |p, cx| p.focus_active(window, cx));
        }
    }

    fn run_palette(&mut self, run: Run, window: &mut Window, cx: &mut Context<Self>) {
        match run {
            Run::Project(path) => self.open_project(path, window, cx),
            Run::Session { root, uid } => {
                self.open_project(root, window, cx);
                if let Some(p) = self.current().cloned() {
                    p.update(cx, |p, cx| p.go_to_session(&uid, window, cx));
                }
            }
            Run::OpenFolder => self.pick_folder(window, cx),
            Run::Home => self.go_home(window, cx),
            Run::Settings => self.toggle_settings(window, cx),
            Run::Welcome => self.show_welcome(window, cx),
            other => {
                if let Some(p) = self.current().cloned() {
                    p.update(cx, |p, cx| p.run_palette(other, window, cx));
                }
            }
        }
    }

    fn pick_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                if let Some(path) = paths.into_iter().next() {
                    this.update_in(cx, |this, window, cx| this.open_project(path, window, cx)).ok();
                }
            }
        })
        .detach();
    }

    /// Atiende las herramientas que llaman los agentes de los chats (`kuaky mcp`):
    /// revisa el buzón cada 250 ms y pasa cada llamada al proyecto de ese chat.
    fn watch_tools(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mailbox) = crate::project::delegate::mailbox() else { return };
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
            let calls = cx.background_executor().spawn(async move { mailbox.take() }).await;
            for call in calls {
                let Ok(reply) = this.update_in(cx, |this, window, cx| this.tool_call(&call, window, cx)) else { return };
                let Some(reply) = reply else { continue };
                if let Err(err) = mailbox.answer(&call.id, &reply) {
                    tracing::warn!(%err, tool = call.tool, "no se pudo contestar la herramienta");
                }
            }
        })
        .detach();
    }

    fn tool_call(&mut self, call: &kuaky_mcp::Call, window: &mut Window, cx: &mut Context<Self>) -> Option<kuaky_mcp::Reply> {
        if call.session.starts_with(kuaky_mcp::ORGANIZER_PREFIX) {
            return Some(match self.organizer_call(call, window, cx) {
                Ok(text) => kuaky_mcp::Reply::ok(text),
                Err(text) => kuaky_mcp::Reply::error(text),
            });
        }
        let Some(project) = self.projects.iter().find(|p| p.read(cx).has_chat(&call.session, cx)).cloned() else {
            return Some(kuaky_mcp::Reply::error("This session is no longer open in kuaky."));
        };
        project.update(cx, |p, cx| p.tool_call(call, window, cx))
    }

    /// El organizador ve las sesiones de todos los proyectos abiertos; el suyo va primero.
    fn organizer_call(&mut self, call: &kuaky_mcp::Call, window: &mut Window, cx: &mut Context<Self>) -> Result<String, String> {
        let mut projects = self.projects.clone();
        projects.sort_by_key(|p| !p.read(cx).has_organizer(&call.session, cx));
        let own = projects.first().filter(|p| p.read(cx).has_organizer(&call.session, cx)).ok_or("This conversation is no longer open in kuaky.")?;
        let not_found = |uid: &str| format!("There is no session `{uid}`. See list_sessions.");
        let session = |v: &serde_json::Value| v.get("session").and_then(|s| s.as_str()).unwrap_or_default().to_string();
        match call.tool.as_str() {
            "list_sessions" => {
                let closed = call.args.get("closed").and_then(|c| c.as_bool()).unwrap_or(false);
                Ok(projects.iter().map(|p| p.read(cx).describe_sessions(closed, cx)).collect::<Vec<_>>().join("\n\n"))
            }
            "read_session" => {
                let uid = session(&call.args);
                let project = projects.iter().find(|p| p.read(cx).knows_session(&uid, cx)).ok_or_else(|| not_found(&uid))?;
                Ok(project.read(cx).describe_session(&uid, cx))
            }
            "read_thread" => own.read(cx).organizer_thread(&call.args, cx),
            "organize_sessions" => {
                let changes = call.args.get("changes").and_then(|c| c.as_array()).filter(|c| !c.is_empty()).ok_or("Missing `changes`.")?;
                let mut results: Vec<Result<String, String>> = changes.iter().map(|c| Err(not_found(&session(c)))).collect();
                for project in &projects {
                    let mine: Vec<usize> = (0..changes.len())
                        .filter(|i| results[*i].is_err() && project.read(cx).knows_session(&session(&changes[*i]), cx))
                        .collect();
                    if mine.is_empty() {
                        continue;
                    }
                    let actions: Vec<serde_json::Value> = mine.iter().map(|i| changes[*i].clone()).collect();
                    let done = project.update(cx, |p, cx| p.organize(&actions, window, cx));
                    for (i, result) in mine.into_iter().zip(done) {
                        results[i] = result;
                    }
                }
                let none_done = results.iter().all(|r| r.is_err());
                let text = results.into_iter().map(|r| r.unwrap_or_else(|e| format!("Not done: {e}"))).map(|t| format!("- {t}")).collect::<Vec<_>>().join("\n");
                if none_done { Err(text) } else { Ok(text) }
            }
            other => Err(format!("Unknown tool: {other}")),
        }
    }

    /// Mide la memoria cada 5 s; solo redibuja si cambió al menos 1 MB.
    fn watch_memory(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            let usage = cx.background_executor().spawn(async { crate::memory::sample() }).await;
            let Some(usage) = usage else { break };
            let alive = this
                .update(cx, |this, cx| {
                    let mb = |u: Option<crate::memory::Usage>| u.map(|u| (u.app >> 20, u.children >> 20, u.child_count));
                    if mb(this.memory) != mb(Some(usage)) {
                        this.memory = Some(usage);
                        cx.notify();
                    }
                })
                .is_ok();
            if !alive {
                break;
            }
            cx.background_executor().timer(std::time::Duration::from_secs(5)).await;
        })
        .detach();
    }

    /// Memoria en la barra de título: total, con el desglose al pasar el mouse.
    fn memory_chip(&self) -> Option<impl IntoElement> {
        use crate::memory::format;
        let usage = self.memory?;
        // Solo se enseña cuando ya es para revisar: más de 1.5 GB en kuaky.
        if usage.app <= 1536 << 20 {
            return None;
        }
        let tip: SharedString = format!(
            "Memory · kuaky {} · agents and tools {} ({} process{})",
            format(usage.app),
            format(usage.children),
            usage.child_count,
            if usage.child_count == 1 { "" } else { "es" },
        )
        .into();
        Some(
            div()
                .id("memory")
                .px_1p5()
                .py_0p5()
                .rounded_md()
                .text_xs()
                .text_color(style::warn())
                .hover(|d| d.bg(style::panel_hover()))
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .child(format(usage.total())),
        )
    }

    fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The title bar keeps 80 px for the macOS window buttons, which are hidden
        // in full screen: there, pull the content back to the left edge.
        let fullscreen = cfg!(target_os = "macos") && window.is_fullscreen();
        let mac = cfg!(target_os = "macos");
        let home_tip: SharedString = if mac { "Home (⌘⇧H)".into() } else { "Home (Ctrl+Shift+H)".into() };
        let settings_tip: SharedString = if mac { "Settings (⌘,)".into() } else { "Settings (Ctrl+,)".into() };
        let search_keys = if mac { "⌘K" } else { "Ctrl+K" };
        let open_tip: SharedString = if mac { "Open folder (⌘O)".into() } else { "Open folder (Ctrl+O)".into() };
        let has_project = self.active.is_some();
        let on_home = self.active.is_none();

        let tabs: Vec<AnyElement> = self
            .projects
            .iter()
            .enumerate()
            .map(|(i, project)| {
                let p = project.read(cx);
                let root = p.root().to_path_buf();
                let live = p.live_summary(cx);
                self.project_tab(i, &root, &live, cx).into_any_element()
            })
            .collect();

        TitleBar::new().child(
            h_flex()
                .flex_1()
                .min_w_0()
                .when(fullscreen, |d| d.ml(px(-80.)))
                .gap_1()
                .items_center()
                .text_sm()
                .when_some(self.current().map(|p| p.read(cx).sidebar_collapsed()), |d, collapsed| {
                    d.child(crate::project::sidebar_toggle(collapsed).mr_1().occlude().on_mouse_down(MouseButton::Left, no_drag).on_click(cx.listener(|this, _, _, cx| {
                        if let Some(p) = this.current() {
                            p.update(cx, |p, cx| p.toggle_sidebar(cx));
                        }
                    })))
                })
                .child(
                    h_flex()
                        .id("brand")
                        .gap_1p5()
                        .items_center()
                        .cursor_pointer()
                        .mr_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .map(|d| match style::brand_mark() {
                            // Carteles japoneses: un sol de acento y el nombre en tinta.
                            true => d
                                .text_color(style::text())
                                .child(div().size(px(11.)).rounded_full().bg(style::accent())),
                            false => d.text_color(style::accent()),
                        })
                        .child("kuaky")
                        .occlude().on_mouse_down(MouseButton::Left, no_drag)
                        .on_click(cx.listener(|this, _, window, cx| this.go_home(window, cx))),
                )
                .child(
                    h_flex()
                        .id("go-home")
                        .gap_1()
                        .px_2()
                        .py_0p5()
                        .rounded_md()
                        .cursor_pointer()
                        .when(on_home, |d| d.bg(style::panel_hover()))
                        .hover(|d| d.bg(style::panel_hover()))
                        .tooltip(move |window, cx| Tooltip::new(home_tip.clone()).build(window, cx))
                        .child(icons::ui("house", px(14.), if on_home { style::text() } else { style::muted() }))
                        .occlude().on_mouse_down(MouseButton::Left, no_drag)
                        .on_click(cx.listener(|this, _, window, cx| this.go_home(window, cx))),
                )
                .when(!tabs.is_empty(), |d| d.child(div().w(px(1.)).h(px(14.)).mx_1().bg(style::border())))
                .child(
                    div()
                        .id("project-tabs")
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .min_w_0()
                        .overflow_x_scroll()
                        .children(tabs),
                )
                .child(
                    div()
                        .id("open-project")
                        .p_1()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|d| d.bg(style::panel_hover()))
                        .tooltip(move |window, cx| Tooltip::new(open_tip.clone()).build(window, cx))
                        .child(icons::ui("plus", px(14.), style::muted()))
                        .occlude().on_mouse_down(MouseButton::Left, no_drag)
                        .on_click(cx.listener(|this, _, window, cx| this.pick_folder(window, cx))),
                )
                .child(div().flex_1())
                .children(self.memory_chip())
                .children(crate::updater::title_button(cx))
                .child(
                    h_flex()
                        .id("title-search")
                        .flex_none()
                        .px_2()
                        .py_0p5()
                        .gap_1p5()
                        .items_center()
                        .rounded_md()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(style::muted())
                        .hover(|d| d.bg(style::panel_hover()).text_color(style::text()))
                        .tooltip(|window, cx| Tooltip::new("Search sessions, files and actions").build(window, cx))
                        .child(icons::ui("search", px(13.), style::muted()))
                        .child(search_keys)
                        .occlude().on_mouse_down(MouseButton::Left, no_drag)
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_palette(window, cx))),
                )
                .when(has_project, |d| {
                    let hidden = self.current().is_some_and(|p| !p.read(cx).right_column_shown(cx));
                    d.child(
                        div()
                            .id("toggle-right-column")
                            .p_1()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|d| d.bg(style::panel_hover()))
                            .tooltip(move |window, cx| {
                                let keys = if cfg!(target_os = "macos") { "⌘⌥B" } else { "Ctrl+Alt+B" };
                                Tooltip::new(format!("{} right column ({keys})", if hidden { "Show" } else { "Hide" })).build(window, cx)
                            })
                            .child(icons::ui("panel-right", px(15.), if hidden { style::faint() } else { style::muted() }))
                            .occlude().on_mouse_down(MouseButton::Left, no_drag)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(project) = this.current() {
                                    project.update(cx, |p, cx| p.toggle_right_column(cx));
                                }
                            })),
                    )
                })
                .child(
                    div()
                        .id("open-settings")
                        .p_1()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|d| d.bg(style::panel_hover()))
                        .tooltip(move |window, cx| Tooltip::new(settings_tip.clone()).build(window, cx))
                        .child(icons::ui("settings", px(15.), style::muted()))
                        .occlude().on_mouse_down(MouseButton::Left, no_drag)
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_settings(window, cx))),
                ),
        )
    }

    /// One project in the title bar: name, live agent state and close button.
    fn project_tab(&self, i: usize, root: &std::path::Path, live: &crate::project::LiveSummary, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active == Some(i);
        let name = project_name(root);
        let group: SharedString = format!("ptab-{i}").into();
        let path_tip: SharedString = {
            let mut t = tilde(root);
            if live.needs_you > 0 {
                t.push_str(&format!(" · {} need{} you", live.needs_you, if live.needs_you == 1 { "s" } else { "" }));
            }
            if live.working > 0 {
                t.push_str(&format!(" · {} working", live.working));
            }
            t.into()
        };
        let dot = if live.needs_you > 0 {
            Some(style::accent())
        } else if live.working > 0 {
            Some(style::muted())
        } else {
            None
        };
        h_flex()
            .id(("project-tab", i))
            .group(group.clone())
            .flex_none()
            .gap_1p5()
            .pl_2()
            .pr_1()
            .py_0p5()
            .rounded_md()
            .cursor_pointer()
            .when(active, |d| d.bg(style::panel_hover()))
            .hover(|d| d.bg(style::panel_hover()))
            .tooltip(move |window, cx| Tooltip::new(path_tip.clone()).build(window, cx))
            .occlude().on_mouse_down(MouseButton::Left, no_drag)
            .on_click(cx.listener(move |this, _, window, cx| this.activate(Some(i), window, cx)))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| this.close_project(i, window, cx)),
            )
            .child(
                div()
                    .max_w(px(160.))
                    .truncate()
                    .text_color(if active { style::text() } else { style::muted() })
                    .child(name),
            )
            .when_some(dot, |d, c| d.child(div().size(px(6.)).rounded_full().bg(c)))
            .when(live.needs_you > 1, |d| d.child(div().text_xs().text_color(style::accent()).child(live.needs_you.to_string())))
            .child(
                div()
                    .id(("close-project", i))
                    .p_0p5()
                    .rounded_sm()
                    .when(!active, |d| d.invisible().group_hover(group, |s| s.visible()))
                    .hover(|d| d.bg(style::border()))
                    .child(icons::ui("x", px(11.), style::faint()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_project(i, window, cx);
                    })),
            )
    }
}

/// Para cada botón de la barra de título, junto con `.occlude()`. En Windows toda la
/// barra es zona de arrastre: si nadie detiene el clic, Windows empieza a mover la
/// ventana, se queda con el soltar del mouse y el `on_click` nunca llega.
/// `.occlude()` saca al botón de esa zona: Windows lo trata como área normal y no
/// depende de `WM_NCLBUTTONUP`, que en algunos equipos (touchpads, tap) no llega.
pub(crate) fn no_drag(_: &MouseDownEvent, _: &mut Window, cx: &mut App) {
    cx.stop_propagation();
}

fn project_name(root: &std::path::Path) -> String {
    root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| tilde(root))
}

impl Render for KuakyApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.settings.stage("settings", window, cx);
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(style::bg())
            .text_color(style::text())
            .on_action(cx.listener(|this, _: &GoHome, window, cx| this.go_home(window, cx)))
            .on_action(cx.listener(|this, _: &NextProject, window, cx| this.cycle(1, window, cx)))
            .on_action(cx.listener(|this, _: &PrevProject, window, cx| this.cycle(-1, window, cx)))
            .on_action(cx.listener(|this, _: &CloseProject, window, cx| {
                if let Some(i) = this.active {
                    this.close_project(i, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenFolder, window, cx| this.pick_folder(window, cx)))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| this.toggle_settings(window, cx)))
            .on_action(cx.listener(|this, _: &OpenPalette, window, cx| this.toggle_palette(window, cx)))
            .on_action(cx.listener(|this, _: &Welcome, window, cx| this.show_welcome(window, cx)))
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            // Un clic en kuaky devuelve el teclado si lo tenía el lienzo o el navegador.
            .capture_any_mouse_down(|_, _, _| crate::webview::release_focus())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .child(self.title_bar(window, cx))
            .child(crate::motion::fade_in(
                // Al cambiar entre Home y un proyecto, la vista nueva entra con un fundido corto.
                div().flex_1().min_h_0().map(|d| match self.current() {
                    Some(project) => d.child(project.clone()),
                    None => d.child(self.home.clone()),
                }),
                SharedString::from(format!("view-{:?}", self.active)),
                crate::motion::FAST,
            ))
            .when_some(self.settings.seen().cloned(), |d, view| {
                d.child(
                    div()
                        .id("settings-overlay")
                        .absolute()
                        .inset_0()
                        // Nothing behind the modal gets the mouse (scrolling here
                        // used to scroll the chat too).
                        .occlude()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(style::soft(style::bg(), 0.6 * settings.t))
                        .on_click(cx.listener(|this, _, window, cx| this.close_settings(window, cx)))
                        .child(settings.rise(div().id("settings-box").on_click(|_, _, cx| cx.stop_propagation()).child(view)))
                        .children(settings.shield()),
                )
            })
            .when_some(self.palette.as_ref().map(|(p, _)| p.clone()), |d, view| {
                d.child(
                    div()
                        .id("palette-overlay")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .flex()
                        .justify_center()
                        .items_start()
                        .pt(px(96.))
                        .bg(style::soft(style::bg(), 0.55))
                        .on_click(cx.listener(|this, _, window, cx| this.close_palette(window, cx)))
                        // Sin animación: se abre con el teclado muchas veces al día.
                        .child(div().id("palette-box").on_click(|_, _, cx| cx.stop_propagation()).child(view)),
                )
            })
            .children(self.welcome.as_ref().map(|(w, _)| w.clone()))
            .when(settings.shown() || self.palette.is_some() || self.welcome.is_some(), |d| {
                crate::webview::cover();
                d
            })
            // Último en pintarse: decide si cada lienzo (ventana nativa) se ve en este cuadro.
            .child(canvas(|_, _, _| {}, |_, _, _, _| crate::webview::end_frame()).absolute().size_0())
    }
}
/// Un clic de verdad en `at`, con el mouse encima antes (capturas de desarrollo).
#[cfg(feature = "screenshot")]
pub fn demo_click(at: gpui_kit::Point<gpui_kit::Pixels>, window: &mut Window, cx: &mut App) {
    use gpui_kit::{Modifiers, MouseMoveEvent, MouseUpEvent, PlatformInput};
    window.draw(cx).clear(cx);
    window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: None, modifiers: Modifiers::default() }), cx);
    window.draw(cx).clear(cx);
    let (button, modifiers, click_count) = (MouseButton::Left, Modifiers::default(), 1);
    window.dispatch_event(PlatformInput::MouseDown(gpui_kit::MouseDownEvent { button, position: at, modifiers, click_count, first_mouse: false }), cx);
    window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position: at, modifiers, click_count }), cx);
    window.draw(cx).clear(cx);
}

