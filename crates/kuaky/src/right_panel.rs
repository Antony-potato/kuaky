//! Columna derecha: una tarjeta flotante con una lista de filas (icono, nombre y dato
//! a la derecha), por grupos. Mide lo que su contenido y crece hacia abajo, como mucho
//! hasta el final de la ventana. Un clic abre el contenido de una fila justo debajo y cierra el de la que
//! estuviera abierta, así que todas las filas caben siempre: lo que se desplaza es
//! el contenido, con una marca abajo cuando queda más por ver. Las terminales van
//! aparte: se quedan abiertas junto con otra sección.
//!
//! Plegada queda en una tira de íconos y el chat usa ese ancho: un clic en un ícono
//! la abre en esa sección, y la fila de la carpeta la vuelve a plegar.

use super::mascot::Size;
use super::*;
use gpui_kit::base::ResizeHandleRenderer;
use std::rc::Rc;

/// Alto de cada fila de la lista.
const ROW: f32 = 30.;
/// Ancho de la tira de íconos, el mismo que la barra izquierda plegada.
const STRIP: f32 = 44.;
/// Lo que ocupa con su margen a los lados.
pub(super) const STRIP_SPACE: f32 = STRIP + 16.;
/// Entre qué anchos se arrastra la tarjeta.
pub(super) const WIDTH: std::ops::Range<f32> = 180.0..560.0;
/// Lo menos que le queda al chat: en una ventana angosta cede la tarjeta.
pub(super) const CHAT_MIN: f32 = 320.;
/// Alto de la terminal abierta, con sus pestañas, y hasta dónde baja si no cabe.
const TERMINAL: f32 = 280.;
const TERMINAL_MIN: f32 = 110.;
/// Aire debajo de una sección abierta.
const PAD: f32 = 6.;
/// Lo menos que se ve de la otra sección cuando la terminal también está abierta.
const BESIDE_TERMINAL: f32 = 48.;
/// Las filas van en grupos separados por una línea fina.
const GROUPS: [&[SidePanel]; 4] = [
    &[SidePanel::Branches, SidePanel::Session],
    &[SidePanel::Changes, SidePanel::Prs],
    &[SidePanel::Files, SidePanel::Map, SidePanel::Graph, SidePanel::Actions, SidePanel::Artifacts],
    &[SidePanel::Terminals],
];

/// Estado de la columna en esta ventana.
pub(super) struct RightColumn {
    /// Vacías que se piden desde ⌘K: se enseñan aunque no tengan nada.
    asked: Vec<SidePanel>,
    /// Desplazamiento de cada sección (la que se cierra lo conserva mientras se recoge).
    scrolls: HashMap<SidePanel, ScrollHandle>,
    /// El repo tiene workflows (se mira una vez: se pinta en cada cuadro).
    workflows: bool,
}

impl RightColumn {
    pub(super) fn new(root: &Path) -> Self {
        Self {
            asked: Vec::new(),
            scrolls: SidePanel::ALL.into_iter().map(|p| (p, ScrollHandle::new())).collect(),
            workflows: root.join(".github").join("workflows").is_dir(),
        }
    }
}

/// Divisor que no se ve hasta que pasas el mouse por encima.
pub(super) fn quiet_handle() -> ResizeHandleRenderer {
    Rc::new(|handle, _, _| {
        let line = style::soft(style::muted(), if handle.is_active() { 0.7 } else { 0.4 });
        let upright = handle.axis() == Axis::Horizontal;
        Some(
            div()
                .flex_none()
                .when(upright, |d| d.h_full().w(px(1.)))
                .when(!upright, |d| d.w_full().h(px(1.)))
                .when(handle.is_active(), |d| d.bg(line))
                .group_hover("handle", move |d| d.bg(line))
                .into_any_element(),
        )
    })
}

/// Marca de que hay más abajo: el final se desvanece y sale una flecha. Al llegar
/// al fondo desaparece. Va como último hijo de un contenedor `relative`.
pub(super) fn more_below(scroll: &ScrollHandle, bg: Rgba) -> impl IntoElement {
    const H: f32 = 36.;
    let scroll = scroll.clone();
    // Se decide al pintar: antes de eso no se sabe cuánto mide el contenido.
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            if scroll.max_offset().y + scroll.offset().y <= px(4.) {
                return;
            }
            let (clear, solid): (Hsla, Hsla) = (style::soft(bg, 0.), bg.into());
            window.paint_quad(fill(bounds, linear_gradient(180., linear_color_stop(clear, 0.), linear_color_stop(solid, 0.85))));
            let (x, y) = (bounds.center().x, bounds.bottom() - px(9.));
            let mut arrow = PathBuilder::stroke(px(1.6));
            arrow.move_to(point(x - px(4.5), y - px(4.5)));
            arrow.line_to(point(x, y));
            arrow.line_to(point(x + px(4.5), y - px(4.5)));
            if let Ok(path) = arrow.build() {
                window.paint_path(path, style::muted());
            }
        },
    )
    .absolute()
    .left_0()
    .right_0()
    .bottom_0()
    .h(px(H))
}

/// Lo que se le pide al agente cuando todavía no hay nada listo para subir.
const CREATE_PR_PROMPT: &str = "Commit the pending changes, on a new branch if we are on the default one, push it and open a pull request. Show me the link when it's ready.";

/// Qué hace el botón de la fila de cambios.
#[derive(Debug, PartialEq)]
enum PrStep {
    /// La rama ya tiene un PR abierto.
    Open(u64),
    /// Falta hacer commit (o la rama): se le pide al agente.
    Ask,
    /// Rama propia y limpia: solo falta subirla.
    Push(String),
}

fn pr_step(branch: Option<&str>, default: Option<&str>, dirty: bool, open_pr: Option<u64>) -> Option<PrStep> {
    let own_branch = branch.filter(|b| Some(*b) != default);
    match (own_branch, open_pr) {
        (Some(_), Some(n)) => Some(PrStep::Open(n)),
        _ if dirty => Some(PrStep::Ask),
        (Some(b), None) if default.is_some() => Some(PrStep::Push(b.to_string())),
        _ => None,
    }
}

/// Solo hay una abierta además de las terminales: si quedaron varias de una versión
/// anterior, cuenta la última.
fn is_open(keys: &[String], p: SidePanel) -> bool {
    let terminals = SidePanel::Terminals;
    match p == terminals {
        true => keys.iter().any(|k| k == terminals.key()),
        false => keys.iter().rfind(|k| *k != terminals.key()).is_some_and(|k| k == p.key()),
    }
}

/// Plegada o no. Mientras no se haya elegido, solo si no hay nada abierto en ella.
fn is_folded(chosen: Option<bool>, open: Option<&[String]>) -> bool {
    chosen.unwrap_or_else(|| open.is_none_or(|keys| keys.is_empty()))
}

/// Hasta dónde puede ensancharse la tarjeta en una ventana de `window` con `left`
/// ocupado a la izquierda.
pub(super) fn max_width(window: f32, left: f32) -> f32 {
    (window - left - CHAT_MIN).clamp(WIDTH.start, WIDTH.end)
}

/// Lo que queda abierto al abrir o cerrar `p`.
fn with_section(keys: &[String], p: SidePanel, open: bool) -> Vec<String> {
    SidePanel::ALL
        .into_iter()
        .filter(|other| match *other == p {
            true => open,
            // Cierra a las de su clase; terminales y secciones no se estorban.
            false => is_open(keys, *other) && (*other == SidePanel::Terminals || p == SidePanel::Terminals),
        })
        .map(|other| other.key().to_string())
        .collect()
}

impl ProjectView {
    pub(super) fn is_section_open(&self, p: SidePanel, cx: &App) -> bool {
        state::get(cx).right_open.as_ref().is_some_and(|keys| is_open(keys, p))
    }

    pub(super) fn right_folded(&self, cx: &App) -> bool {
        let s = state::get(cx);
        is_folded(s.right_folded, s.right_open.as_deref())
    }

    /// La tarjeta está a la vista: ni oculta ni plegada.
    pub(super) fn right_card_shown(&self, cx: &App) -> bool {
        self.right_column_shown(cx) && !self.right_folded(cx)
    }

    /// Lo que estaba abierto se queda como estaba para cuando se vuelva a desplegar.
    fn fold_right_column(&mut self, fold: bool, window: &mut Window, cx: &mut Context<Self>) {
        state::update(cx, |s| s.right_folded = Some(fold));
        match fold {
            // Si se escribía en una terminal de la tarjeta, el teclado vuelve al chat.
            true => self.focus_active(window, cx),
            false => self.load_open_sections(cx),
        }
        cx.notify();
    }

    fn set_section_open(&mut self, p: SidePanel, open: bool, cx: &mut Context<Self>) {
        // Abrir o cerrar algo es usar la tarjeta: ya no se pliega por quedar vacía.
        if state::get(cx).right_folded != Some(false) {
            state::update(cx, |s| s.right_folded = Some(false));
        }
        if self.is_section_open(p, cx) != open {
            if open {
                self.right.scrolls.insert(p, ScrollHandle::new());
            }
            state::update(cx, |s| s.right_open = Some(with_section(s.right_open.as_deref().unwrap_or_default(), p, open)));
        }
        if open {
            self.load_section(p, cx);
        }
        cx.notify();
    }

    #[cfg(feature = "screenshot")]
    pub(super) fn demo_fold(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.fold_right_column(!self.right_folded(cx), window, cx);
    }

    #[cfg(feature = "screenshot")]
    pub(super) fn demo_section(&mut self, p: SidePanel, open: bool, cx: &mut Context<Self>) {
        self.set_section_open(p, open, cx);
    }

    /// Enseña una sección desde fuera (⌘K, un clic en los cambios del chat).
    pub(super) fn show_section(&mut self, p: SidePanel, cx: &mut Context<Self>) {
        if !self.right.asked.contains(&p) {
            self.right.asked.push(p);
        }
        self.reveal_right_column(cx);
        state::update(cx, |s| s.settings.hidden_panels.retain(|k| k != p.key()));
        self.set_section_open(p, true, cx);
    }

    /// Pide los datos que la sección necesita al abrirse.
    fn load_section(&mut self, p: SidePanel, cx: &mut Context<Self>) {
        match p {
            SidePanel::Prs if self.git.prs.is_none() => self.load_prs(cx),
            SidePanel::Graph => self.graph.update(cx, |g, cx| g.refresh(cx)),
            SidePanel::Artifacts => self.refresh_local_urls(cx),
            SidePanel::Actions => {
                let branch = self.git.branch.clone();
                self.actions.update(cx, |a, cx| {
                    a.set_branch(branch);
                    a.ensure_started(cx);
                });
            }
            _ => {}
        }
    }

    /// Al abrir el proyecto: carga lo que quedó abierto la última vez.
    pub(super) fn load_open_sections(&mut self, cx: &mut Context<Self>) {
        for p in SidePanel::ALL {
            if self.is_section_open(p, cx) && self.has_content(p, cx) {
                self.load_section(p, cx);
            }
        }
    }

    /// Las filas no aparecen ni desaparecen según lo que tengan: solo faltan las que
    /// no aplican (sin repo, sin workflows, o un chat sin plan, subagentes ni PR).
    fn has_content(&self, p: SidePanel, cx: &App) -> bool {
        match p {
            SidePanel::Session => self.shown_chat().is_some_and(|v| v.read(cx).has_details(&self.root)),
            SidePanel::Branches | SidePanel::Changes | SidePanel::Prs | SidePanel::Graph => self.repo.is_some(),
            SidePanel::Actions => self.right.workflows,
            SidePanel::Files | SidePanel::Map | SidePanel::Artifacts | SidePanel::Terminals => true,
        }
    }

    pub(super) fn shown_chat(&self) -> Option<&Entity<ChatView>> {
        match &self.tabs.iter().find(|t| Some(t.id) == self.shown_session)?.kind {
            TabKind::Chat { view, .. } => Some(view),
            _ => None,
        }
    }

    /// Las que no se quitaron en Settings (⌘K ofrece todas estas).
    pub(super) fn visible_panels(&self, cx: &App) -> Vec<SidePanel> {
        let hidden = &state::get(cx).settings.hidden_panels;
        SidePanel::ALL.into_iter().filter(|p| !hidden.iter().any(|h| h == p.key())).collect()
    }

    /// Las secciones que tocan ahora, por grupos.
    fn shown_groups(&self, cx: &App) -> Vec<Vec<SidePanel>> {
        let visible = self.visible_panels(cx);
        let applies = |p: &SidePanel| visible.contains(p) && (self.has_content(*p, cx) || self.right.asked.contains(p));
        GROUPS.iter().map(|group| group.iter().copied().filter(applies).collect()).collect()
    }

    pub(super) fn right_panel(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows = vec![self.folder_row(cx).into_any_element()];
        rows.extend(self.open_docs_row(cx));
        for (g, shown) in self.shown_groups(cx).into_iter().enumerate() {
            let mut group: Vec<AnyElement> = shown.into_iter().map(|p| self.right_section(p, window, cx)).collect();
            if g == 0 {
                group.extend(self.context_row(cx));
            }
            if g > 0 && !group.is_empty() {
                rows.push(div().flex_none().mx_3().my_1p5().h(px(1.)).bg(style::soft(style::border(), 0.7)).into_any_element());
            }
            rows.append(&mut group);
        }
        // Las filas no se encogen; el contenido abierto sí, para que quepan todas.
        // Solo en una ventana muy baja se desplaza la tarjeta entera.
        let card = v_flex()
            .id("right-column")
            .w_full()
            .min_h_0()
            .py_1p5()
            .overflow_y_scroll()
            .rounded_xl()
            .border_1()
            .border_color(style::border())
            .bg(style::panel())
            .shadow_md()
            .children(rows);
        v_flex().size_full().p_2().bg(style::bg()).child(card).children(self.mascot(Size::Full, cx))
    }

    /// Plegada: los íconos de las mismas filas. Su nombre y su dato salen al pasar el
    /// mouse, y un clic despliega la tarjeta en esa sección.
    pub(super) fn right_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let folder = icons::ui("folder", px(16.), style::muted());
        let mut items = vec![
            Self::strip_icon("strip-folder", folder, format!("{} · unfold", self.folder_name()))
                .on_click(cx.listener(|this, _, window, cx| this.fold_right_column(false, window, cx)))
                .into_any_element(),
        ];
        items.extend(self.open_docs_icon(cx));
        for (g, shown) in self.shown_groups(cx).into_iter().enumerate() {
            let mut group: Vec<AnyElement> = shown.into_iter().map(|p| self.section_icon(p, cx)).collect();
            if g == 0 {
                group.extend(self.context_icon(cx));
            }
            if g > 0 && !group.is_empty() {
                items.push(div().flex_none().w(px(20.)).my_1p5().h(px(1.)).bg(style::soft(style::border(), 0.7)).into_any_element());
            }
            items.append(&mut group);
        }
        let strip = v_flex()
            .id("right-strip")
            .w(px(STRIP))
            .min_h_0()
            .py_1p5()
            .items_center()
            .overflow_y_scroll()
            .rounded_xl()
            .border_1()
            .border_color(style::border())
            .bg(style::panel())
            .shadow_md()
            .children(items);
        v_flex().flex_none().h_full().p_2().bg(style::bg()).child(strip).children(self.mascot(Size::Small, cx))
    }

    /// Un ícono de la tira.
    pub(super) fn strip_icon(id: impl Into<ElementId>, icon: impl IntoElement, tip: String) -> Stateful<Div> {
        let tip: SharedString = tip.into();
        div()
            .id(id)
            .size(px(ROW))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .hover(|d| d.bg(style::panel_hover()))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(icon)
    }

    fn section_icon(&self, p: SidePanel, cx: &mut Context<Self>) -> AnyElement {
        Self::strip_icon(
            SharedString::from(format!("strip-{}", p.key())),
            icons::ui(p.icon(), px(16.), style::muted()),
            self.section_tip(p, cx),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            // Sin terminales, su ícono abre la primera (y con ella la tarjeta).
            if p == SidePanel::Terminals && this.right_terminals.is_empty() {
                return this.open_right_terminal(window, cx);
            }
            this.fold_right_column(false, window, cx);
            if !this.is_empty_section(p) {
                this.set_section_open(p, true, cx);
            }
        }))
        .into_any_element()
    }

    fn context_icon(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let used = self.shown_chat()?.read(cx).context_used()?;
        let ring = crate::chat_view::ring(used, crate::chat_view::level_color(used, 65., 85.));
        Some(
            Self::strip_icon("strip-context", ring, format!("Context · {used:.0}% used"))
                .on_click(cx.listener(|this, _, window, cx| this.fold_right_column(false, window, cx)))
                .into_any_element(),
        )
    }

    /// Lo que dice la fila de `p`, en una línea.
    fn section_tip(&self, p: SidePanel, cx: &App) -> String {
        let name = match p {
            SidePanel::Branches => self.git.branch.clone().unwrap_or_else(|| p.label().into()),
            SidePanel::Changes if self.git.is_merging => "Merge in progress".into(),
            SidePanel::Changes if self.git.changes.is_empty() => "No changes".into(),
            SidePanel::Changes => {
                let (added, removed) = self.git.changed_lines;
                format!("Changes · +{} −{}", style::thousands(added), style::thousands(removed))
            }
            _ => p.label().into(),
        };
        match self.section_count(p, cx) {
            Some(count) => format!("{name} · {count}"),
            None => name,
        }
    }

    /// Base de todas las filas: icono y lo que siga.
    pub(super) fn list_row(id: impl Into<ElementId>, icon: &'static str) -> Stateful<Div> {
        h_flex()
            .id(id)
            .h(px(ROW))
            .flex_none()
            .mx_1p5()
            .px_1p5()
            .gap_2()
            .items_center()
            .rounded_md()
            .text_size(px(13.))
            .child(icons::ui(icon, px(15.), style::muted()))
    }

    fn folder_name(&self) -> String {
        self.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| tilde(&self.root))
    }

    /// La carpeta del proyecto y dónde está. Un clic pliega la tarjeta.
    fn folder_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let place = self.root.parent().map(tilde).unwrap_or_default().trim_end_matches('/').to_string();
        let tip: SharedString = format!("{} · fold to icons", tilde(&self.root)).into();
        Self::list_row("right-folder", "folder")
            .cursor_pointer()
            .hover(|d| d.bg(style::panel_hover()))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(div().flex_none().max_w(px(150.)).truncate().child(self.folder_name()))
            .child(div().flex_1().min_w_0().truncate().text_color(style::faint()).child(format!("· {place}")))
            .child(icons::ui("chevrons-right", px(13.), style::faint()))
            .on_click(cx.listener(|this, _, window, cx| this.fold_right_column(true, window, cx)))
    }

    /// Cuánto del contexto lleva el chat a la vista.
    fn context_row(&self, cx: &App) -> Option<AnyElement> {
        let used = self.shown_chat()?.read(cx).context_used()?;
        Some(
            Self::list_row("right-context", "gauge")
                .tooltip(|window, cx| Tooltip::new("How much of this chat's context is used").build(window, cx))
                .child(div().flex_1().child("Context"))
                .child(Self::percent(used, 65., 85.))
                .into_any_element(),
        )
    }

    /// Porcentaje con su anillo, del color que toque según lo lleno que esté.
    fn percent(used: f64, warn: f64, bad: f64) -> Div {
        let color = crate::chat_view::level_color(used, warn, bad);
        h_flex().flex_none().gap_1p5().items_center().text_color(color).child(format!("{used:.0}%")).child(crate::chat_view::ring(used, color))
    }

    /// Nombre de la fila: la rama actual, las líneas cambiadas o el de la sección.
    fn section_label(&self, p: SidePanel, cx: &App) -> AnyElement {
        let text = |t: String| div().min_w_0().truncate().child(t).into_any_element();
        match p {
            SidePanel::Branches => text(self.git.branch.clone().unwrap_or_else(|| p.label().into())),
            SidePanel::Session if self.shown_chat().is_none_or(|v| v.read(cx).plan_progress().is_none()) => text("Session".into()),
            SidePanel::Changes if self.git.is_merging => text("Merge in progress".into()),
            SidePanel::Changes if self.git.changes.is_empty() => div().text_color(style::muted()).child("No changes").into_any_element(),
            SidePanel::Changes => {
                let (added, removed) = self.git.changed_lines;
                h_flex()
                    .flex_none()
                    .gap_1p5()
                    .child(div().text_color(style::good()).child(format!("+{}", style::thousands(added))))
                    .when(removed > 0, |d| d.child(div().text_color(style::bad()).child(format!("−{}", style::thousands(removed)))))
                    .into_any_element()
            }
            _ => text(p.label().into()),
        }
    }

    /// Nada que desplegar: la fila informa o hace otra cosa al pulsarla.
    fn is_empty_section(&self, p: SidePanel) -> bool {
        match p {
            SidePanel::Changes => self.git.changes.is_empty() && !self.git.is_merging,
            SidePanel::Terminals => self.right_terminals.is_empty(),
            _ => false,
        }
    }

    fn pr_step(&self) -> Option<PrStep> {
        let branch = self.git.branch.as_deref();
        let open = self.open_prs().iter().find(|pr| Some(pr.head_ref_name.as_str()) == branch).map(|pr| pr.number);
        pr_step(branch, self.git.default_branch.as_deref(), !self.git.changes.is_empty(), open)
    }

    fn pr_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (label, tip) = match self.pr_step()? {
            PrStep::Open(n) => (format!("PR #{n}"), "Open this branch's pull request"),
            PrStep::Ask => ("Create PR".into(), "Writes the request in the chat. You send it"),
            PrStep::Push(_) => ("Create PR".into(), "Prepares the command in a terminal. You run it"),
        };
        Some(
            div()
                .id("right-create-pr")
                .flex_none()
                .px_2()
                .py_0p5()
                .rounded_md()
                .text_size(px(12.))
                .bg(style::panel_hover())
                .text_color(style::text())
                .hover(|d| d.bg(style::border()))
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                .child(label)
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.create_pr(window, cx);
                }))
                .into_any_element(),
        )
    }

    /// Nunca sube nada por su cuenta: deja el mensaje o el comando listo.
    fn create_pr(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.pr_step() {
            None => {}
            Some(PrStep::Open(n)) => self.open_pr(n, window, cx),
            Some(PrStep::Push(b)) => {
                self.prefilled_shell(self.root.clone(), format!("git push -u origin {b} && gh pr create --fill --head {b}"), window, cx)
            }
            Some(PrStep::Ask) => {
                // Un chat en su propio worktree no ve los cambios de esta carpeta.
                let here = self.shown_chat().filter(|v| v.read(cx).workdir == self.root).cloned();
                if let Some(chat) = here {
                    chat.update(cx, |v, cx| v.suggest(CREATE_PR_PROMPT, window, cx));
                } else if let Some(agent) = self.chat_targets(cx).first() {
                    let opts = ChatOpts { draft: Some(CREATE_PR_PROMPT.into()), ..Default::default() };
                    self.open_chat_with(agent.harness, opts, window, cx);
                }
            }
        }
        cx.notify();
    }

    fn right_section(&self, p: SidePanel, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let key = p.key();
        let group: SharedString = format!("section-{key}").into();
        let empty = self.is_empty_section(p);
        // Solo se anima abrirla o cerrarla; que se quede sin contenido la pliega de una vez.
        let at = motion::stage(SharedString::from(format!("section-{key}")), self.is_section_open(p, cx), motion::PUSH, window, cx);
        let open = at.open && !empty;
        let header = Self::list_row(group.clone(), p.icon())
            .group(group.clone())
            .when(!empty || p == SidePanel::Terminals, |d| d.cursor_pointer().hover(|d| d.bg(style::panel_hover())))
            .child(self.section_label(p, cx))
            .when(!empty, |d| d.child(icons::ui(if open { "chevron-down" } else { "chevron-right" }, px(12.), style::faint())))
            .child(div().flex_1())
            .children(self.section_action(p, group, cx))
            .children(self.section_note(p, cx))
            .when(p == SidePanel::Changes, |d| d.children(self.pr_button(cx)))
            .on_click(cx.listener(move |this, _, window, cx| {
                // Sin terminales, su fila abre la primera.
                if p == SidePanel::Terminals && this.right_terminals.is_empty() {
                    return this.open_right_terminal(window, cx);
                }
                if !this.is_empty_section(p) {
                    this.set_section_open(p, !open, cx);
                }
            }));
        if !at.shown() || empty {
            return header.into_any_element();
        }
        // Mientras se abre o se cierra mide solo una parte de su alto; lo de adentro ya está
        // en su sitio, así no se vuelve a acomodar en cada cuadro.
        let part = |full: f32| px(full * at.t);
        let scroll = self.right.scrolls[&p].clone();
        let body = div().relative().flex().flex_col().min_h_0().opacity(at.t).when(at.moving, |d| d.overflow_hidden());
        let body = match p {
            SidePanel::Terminals => {
                // La terminal no cambia de alto a medias: partiría sus renglones.
                let content = div().flex().flex_col().min_h_0().map(|d| if at.moving { d.flex_none().h(px(TERMINAL - PAD)) } else { d.flex_1() });
                body.flex_1().child(content.child(self.section_body(p, cx)))
            }
            // Su lista solo pinta lo que se ve: necesita un alto, el de todas sus filas.
            SidePanel::Graph => {
                let (height, list) = self.graph.read(cx).content();
                body.h(part(height + 33.))
                    .pl_3()
                    .child(self.section_body(p, cx))
                    .when(!at.moving, |d| d.child(more_below(&list, style::panel())))
            }
            _ => {
                let full = f32::from(scroll.bounds().size.height + scroll.max_offset().y);
                body.when(at.moving, |d| d.max_h(part(full)))
                    .child(
                        div()
                            .id(SharedString::from(format!("section-body-{key}")))
                            .min_h_0()
                            .pl_3()
                            .overflow_y_scroll()
                            .track_scroll(&scroll)
                            .child(self.section_body(p, cx)),
                    )
                    .when(!at.moving, |d| d.child(more_below(&scroll, style::panel())))
            }
        };
        let beside = self.is_section_open(SidePanel::Terminals, cx) && !self.right_terminals.is_empty();
        v_flex()
            .pb(part(PAD))
            .map(|mut d| match p {
                SidePanel::Terminals => d.h(px(ROW) + part(TERMINAL)).min_h(px(ROW) + part(TERMINAL_MIN)),
                _ => {
                    // Si no caben las dos, la terminal también cede, pero menos.
                    d.style().flex_shrink = Some(3.);
                    // Encima de los commits va una línea con el botón de recargar.
                    let top = if p == SidePanel::Graph { 33. } else { 0. };
                    d.min_h(if beside { px(ROW) + part(top + BESIDE_TERMINAL) } else { px(ROW) })
                }
            })
            .child(header)
            .child(body.children(at.shield()))
            .into_any_element()
    }

    /// Dato corto a la derecha de la fila.
    fn section_note(&self, p: SidePanel, cx: &App) -> Option<AnyElement> {
        let count = self.section_count(p, cx)?;
        Some(div().flex_none().text_color(style::faint()).child(count).into_any_element())
    }

    fn section_count(&self, p: SidePanel, cx: &App) -> Option<String> {
        let count = |n: usize| (n > 0).then(|| n.to_string());
        match p {
            SidePanel::Session => {
                let (done, total) = self.shown_chat()?.read(cx).plan_progress()?;
                Some(format!("{done}/{total}"))
            }
            SidePanel::Prs => count(self.open_prs().len()),
            SidePanel::Actions => match self.actions.read(cx).running_count() {
                0 => None,
                n => Some(format!("{n} running")),
            },
            SidePanel::Map => count(self.lines.lines.iter().filter(|l| !l.archived).count()),
            SidePanel::Terminals => count(self.right_terminals.len()),
            _ => None,
        }
    }

    /// Botón que sale al pasar el mouse por la fila.
    fn section_action(&self, p: SidePanel, group: SharedString, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (icon, tip) = match p {
            SidePanel::Changes if !self.git.changes.is_empty() => ("git-compare", "View all changes"),
            SidePanel::Prs => ("list-filter", "Filter pull requests"),
            SidePanel::Map => ("maximize-2", "Open the full map"),
            SidePanel::Terminals => ("plus", "New terminal"),
            SidePanel::Actions if self.actions.read(cx).history() => ("clock", "Back to workflows"),
            SidePanel::Actions => ("clock", "Recent runs"),
            _ => return None,
        };
        let on = match p {
            SidePanel::Prs => self.pr_filters_shown,
            SidePanel::Actions => self.actions.read(cx).history() && self.is_section_open(p, cx),
            _ => false,
        };
        // En Actions el historial es la mitad de la sección: el botón no se esconde.
        let always = on || (p == SidePanel::Actions && self.is_section_open(p, cx));
        Some(
            div()
                .id(SharedString::from(format!("section-action-{}", p.key())))
                .flex_none()
                .p_0p5()
                .rounded_sm()
                .when(!always, |d| d.invisible().group_hover(group, |s| s.visible()))
                .hover(|d| d.bg(style::border()))
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                .child(icons::ui(icon, px(13.), if on { style::text() } else { style::muted() }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    match p {
                        SidePanel::Map => this.open_board(None, window, cx),
                        SidePanel::Changes => this.open_all_changes(window, cx),
                        SidePanel::Actions => {
                            // Con la sección cerrada, abre directo el historial.
                            let open = this.is_section_open(p, cx);
                            this.actions.update(cx, |a, cx| {
                                let show = !(open && a.history());
                                a.show_history(show, cx)
                            });
                            if !open {
                                this.set_section_open(p, true, cx);
                                this.load_section(p, cx);
                            }
                        }
                        SidePanel::Prs => {
                            // Con la sección cerrada, el filtro también la abre.
                            this.pr_filters_shown = !(this.pr_filters_shown && this.is_section_open(p, cx));
                            this.pr_filter_menu = None;
                            this.set_section_open(p, true, cx);
                        }
                        _ => this.open_right_terminal(window, cx),
                    }
                }))
                .into_any_element(),
        )
    }

    fn section_body(&self, p: SidePanel, cx: &mut Context<Self>) -> AnyElement {
        match p {
            SidePanel::Session => self.session_section(cx),
            SidePanel::Files => self.tree.clone().into_any_element(),
            SidePanel::Changes => self.changes_panel(cx).into_any_element(),
            SidePanel::Branches => self.branches_panel(cx).into_any_element(),
            SidePanel::Prs => self.prs_panel_view(cx),
            SidePanel::Actions => self.actions.clone().into_any_element(),
            SidePanel::Graph => self.graph_panel(cx).into_any_element(),
            SidePanel::Artifacts => self.artifacts_panel(cx).into_any_element(),
            SidePanel::Map => self.mini_map(cx),
            SidePanel::Terminals => self.terminals_section(cx),
        }
    }

    /// Lo que está haciendo el chat a la vista: plan, subagentes y PR.
    fn session_section(&self, cx: &mut Context<Self>) -> AnyElement {
        match self.shown_chat().cloned() {
            Some(chat) if chat.read(cx).has_details(&self.root) => chat.update(cx, |v, cx| v.details(&self.root, cx)),
            _ => panel_message("This session has no plan yet.").into_any_element(),
        }
    }

    fn terminals_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let active_view = self.active_right_terminal.and_then(|i| self.right_terminals.get(i)).map(|rt| rt.view.clone());
        v_flex()
            .size_full()
            // Si no, se queda con el alto de las líneas que ya tenía y tapa las últimas.
            .min_h_0()
            .child(
                h_flex()
                    .id("right-term-tabs")
                    .flex_none()
                    .px_3()
                    .pb_1()
                    .gap_1()
                    .overflow_x_scroll()
                    .children(self.right_terminals.iter().enumerate().map(|(i, rt)| {
                        let active = self.active_right_terminal == Some(i);
                        let label = rt.view.read(cx).title.clone().unwrap_or_else(|| rt.view.read(cx).label.clone());
                        h_flex()
                            .id(("rterm", rt.id))
                            .flex_none()
                            .px_1p5()
                            .py_0p5()
                            .gap_1()
                            .items_center()
                            .rounded_sm()
                            .text_xs()
                            .cursor_pointer()
                            .text_color(if active { style::text() } else { style::muted() })
                            .when(active, |d| d.bg(style::panel_hover()))
                            .hover(|d| d.text_color(style::text()))
                            .child(div().max_w(px(110.)).truncate().child(label))
                            .child(
                                div()
                                    .id(("rterm-close", rt.id))
                                    .flex_none()
                                    .rounded_sm()
                                    .hover(|d| d.bg(style::border()))
                                    .child(icons::ui("x", px(11.), style::faint()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.close_right_terminal(i, cx);
                                    })),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.active_right_terminal = Some(i);
                                if let Some(rt) = this.right_terminals.get(i) {
                                    let h = rt.view.read(cx).focus_handle(cx);
                                    window.focus(&h, cx);
                                }
                                cx.notify();
                            }))
                    })),
            )
            .when_some(active_view, |d, view| d.child(div().flex_1().min_h_0().overflow_hidden().child(view)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{GROUPS, PrStep, SidePanel, is_folded, is_open, max_width, pr_step, with_section};

    #[test]
    fn the_terminal_stays_open_beside_another_section() {
        use SidePanel::{Files, Prs, Terminals};
        let keys = |list: &[SidePanel]| list.iter().map(|p| p.key().to_string()).collect::<Vec<_>>();
        let both = with_section(&keys(&[Terminals]), Files, true);
        assert!(is_open(&both, Terminals) && is_open(&both, Files));
        // Otra sección cierra la anterior, no la terminal.
        let next = with_section(&both, Prs, true);
        assert!(is_open(&next, Terminals) && is_open(&next, Prs) && !is_open(&next, Files));
        assert_eq!(with_section(&next, Terminals, false), keys(&[Prs]));
        assert_eq!(with_section(&next, Prs, false), keys(&[Terminals]));
        // Varias de una versión anterior: cuenta la última.
        let old = keys(&[Files, Prs]);
        assert!(is_open(&old, Prs) && !is_open(&old, Files));
        assert_eq!(with_section(&old, Terminals, true), keys(&[Prs, Terminals]));
    }

    #[test]
    fn it_starts_folded_only_with_nothing_open() {
        assert!(is_folded(None, None) && is_folded(None, Some(&[])));
        assert!(!is_folded(None, Some(&["prs".to_string()])));
        // Lo que se eligió manda, haya algo abierto o no.
        assert!(is_folded(Some(true), Some(&["prs".to_string()])));
        assert!(!is_folded(Some(false), Some(&[])));
    }

    #[test]
    fn a_narrow_window_takes_width_from_the_card_not_the_chat() {
        assert_eq!(max_width(1600., 248.), 560.);
        assert_eq!(max_width(960., 420.), 220.);
        // Nunca menos que su mínimo.
        assert_eq!(max_width(700., 420.), 180.);
    }

    /// Una sección fuera de los grupos no saldría nunca en la columna.
    #[test]
    fn every_section_has_one_place() {
        let placed: Vec<_> = GROUPS.iter().flat_map(|g| g.iter().map(|p| p.key())).collect();
        assert_eq!(placed, SidePanel::ALL.map(|p| p.key()));
    }

    #[test]
    fn pr_button_picks_the_next_step() {
        let main = Some("main");
        assert_eq!(pr_step(main, main, true, None), Some(PrStep::Ask));
        assert_eq!(pr_step(main, main, false, None), None);
        assert_eq!(pr_step(Some("fix"), main, true, None), Some(PrStep::Ask));
        assert_eq!(pr_step(Some("fix"), main, false, None), Some(PrStep::Push("fix".into())));
        assert_eq!(pr_step(Some("fix"), main, true, Some(7)), Some(PrStep::Open(7)));
        // Un PR que sale de la rama principal (un fork) no es el de estos cambios.
        assert_eq!(pr_step(main, main, true, Some(7)), Some(PrStep::Ask));
        // Sin saber cuál es la principal no se ofrece subir nada.
        assert_eq!(pr_step(Some("fix"), None, false, None), None);
    }

    #[test]
    fn section_keys_are_unique() {
        let keys: std::collections::HashSet<_> = SidePanel::ALL.iter().map(|p| p.key()).collect();
        assert_eq!(keys.len(), SidePanel::ALL.len());
    }
}
