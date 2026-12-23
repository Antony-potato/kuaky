//! La lista de sesiones como un árbol de archivos: cada objetivo es un título y
//! de él cuelgan sus sesiones; de cada sesión, las que ella abrió.
//!
//! Posponer y terminar sacan la sesión del árbol a las secciones plegadas de abajo.

use super::*;
use super::triage::SessionInfo;
use crate::lines::Line;
use std::collections::HashSet;

/// Lo que se corre cada nivel del árbol.
pub(super) const INDENT: f32 = 14.;
/// Centro del renglón del título: ahí llega el codo de la rama.
const MID: f32 = 12.;

/// Una sesión visible, con lo que hace falta para colocarla.
struct Leaf {
    uid: String,
    line: Option<String>,
    opened_by: Option<String>,
}

#[derive(Debug, PartialEq)]
enum What {
    /// Objetivo (id de la línea del mapa).
    Goal(String),
    /// Posición en la lista de sesiones visibles.
    Session(usize),
}

#[derive(Debug, PartialEq)]
struct Node {
    what: What,
    children: Vec<Node>,
}

/// `goals`: id de cada línea y el de la línea de la que sale.
fn build(leaves: &[Leaf], goals: &[(String, Option<String>)]) -> Vec<Node> {
    let at: HashMap<&str, usize> = leaves.iter().enumerate().map(|(i, l)| (l.uid.as_str(), i)).collect();
    let above: HashMap<&str, &str> = goals.iter().filter_map(|(id, p)| Some((id.as_str(), p.as_deref()?))).collect();
    // Si la movieron a otro objetivo, ya no cuelga de quien la abrió.
    let related = |child: usize, parent: usize| match (&leaves[child].line, &leaves[parent].line) {
        (Some(c), Some(p)) => c == p || above.get(c.as_str()) == Some(&p.as_str()),
        _ => true,
    };
    let direct = |i: usize| leaves[i].opened_by.as_deref().and_then(|u| at.get(u).copied()).filter(|p| *p != i && related(i, *p));
    // Un ciclo (archivo editado a mano) dejaría esas sesiones fuera del árbol.
    let opener = |i: usize| {
        let mut up = direct(i);
        for _ in 0..leaves.len() {
            match up {
                Some(p) if p == i => return None,
                Some(p) => up = direct(p),
                None => return direct(i),
            }
        }
        None
    };
    let mut opened: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut by_goal: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut loose = Vec::new();
    let known: HashSet<&str> = goals.iter().map(|(id, _)| id.as_str()).collect();
    for (i, leaf) in leaves.iter().enumerate() {
        match (opener(i), leaf.line.as_deref().filter(|l| known.contains(l))) {
            (Some(p), _) => opened.entry(p).or_default().push(i),
            (None, Some(line)) => by_goal.entry(line).or_default().push(i),
            (None, None) => loose.push(i),
        }
    }
    let mut subgoals: HashMap<&str, Vec<&str>> = HashMap::new();
    for (id, parent) in goals {
        if let Some(p) = parent.as_deref().filter(|p| *p != id && known.contains(p)) {
            subgoals.entry(p).or_default().push(id);
        }
    }

    fn session(i: usize, opened: &HashMap<usize, Vec<usize>>) -> Node {
        let children = opened.get(&i).into_iter().flatten().map(|c| session(*c, opened)).collect();
        Node { what: What::Session(i), children }
    }
    fn goal<'a>(
        id: &'a str,
        top: bool,
        by_goal: &HashMap<&str, Vec<usize>>,
        subgoals: &HashMap<&'a str, Vec<&'a str>>,
        opened: &HashMap<usize, Vec<usize>>,
        seen: &mut HashSet<&'a str>,
    ) -> Option<Node> {
        if !seen.insert(id) {
            return None;
        }
        let mut children: Vec<Node> = by_goal.get(id).into_iter().flatten().map(|i| session(*i, opened)).collect();
        for sub in subgoals.get(id).into_iter().flatten() {
            children.extend(goal(sub, false, by_goal, subgoals, opened, seen));
        }
        match children.len() {
            0 => None,
            // Una rama con una sola sesión no necesita título: es esa sesión.
            1 if !top => children.pop(),
            _ => Some(Node { what: What::Goal(id.to_string()), children }),
        }
    }
    let mut seen = HashSet::new();
    let is_top = |parent: &Option<String>| parent.as_deref().is_none_or(|p| !known.contains(p));
    let mut out: Vec<Node> =
        goals.iter().filter(|(_, p)| is_top(p)).filter_map(|(id, _)| goal(id, true, &by_goal, &subgoals, &opened, &mut seen)).collect();
    // Las que quedaron en un ciclo de líneas.
    for (id, _) in goals {
        if !seen.contains(id.as_str()) {
            out.extend(goal(id, true, &by_goal, &subgoals, &opened, &mut seen));
        }
    }
    out.extend(loose.into_iter().map(|i| session(i, &opened)));
    out
}

impl Node {
    fn sessions(&self) -> Vec<usize> {
        let mut out: Vec<usize> = match self.what {
            What::Session(i) => vec![i],
            What::Goal(_) => Vec::new(),
        };
        out.extend(self.children.iter().flat_map(Node::sessions));
        out
    }
}

/// ¿Dicen lo mismo? Cualquiera de los dos puede venir recortado.
fn same_title(a: &str, b: &str) -> bool {
    let clean = |t: &str| t.trim().trim_end_matches('…').trim_end().to_lowercase();
    let (a, b) = (clean(a), clean(b));
    a == b || (a.chars().count().min(b.chars().count()) >= 12 && (a.starts_with(&b) || b.starts_with(&a)))
}

/// Líneas de la rama a la izquierda de una fila. `last[k]`: su ancestro del nivel
/// `k` es el último de los suyos. `elbow`: la fila cuelga de la última línea; si no,
/// es una continuación (subagentes) y solo pasan las de arriba.
pub(super) fn branches(last: &[bool], elbow: bool) -> Vec<Div> {
    let line = || div().absolute().bg(style::faint()).opacity(0.55);
    let mut out = Vec::new();
    for (k, last_here) in last.iter().enumerate() {
        let x = px(INDENT * (k + 1) as f32);
        if elbow && k + 1 == last.len() {
            let down = line().left(x).top_0().w(px(1.));
            out.push(if *last_here { down.h(px(MID)) } else { down.bottom_0() });
            out.push(line().left(x).top(px(MID)).w(px(6.)).h(px(1.)));
        } else if !last_here {
            out.push(line().left(x).top_0().bottom_0().w(px(1.)));
        }
    }
    out
}

impl ProjectView {
    pub(super) fn sessions_tree(&self, now: Instant, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let tz = jiff::tz::TimeZone::system();
        let today = jiff::Zoned::now().date();
        let query = self.session_search.read(cx).value().trim().to_lowercase();
        let mut shown: Vec<(usize, SessionInfo, jiff::Timestamp)> = Vec::new();
        let mut shelved: [Vec<usize>; 2] = Default::default();
        let mut above = false;
        for (i, tab) in self.tabs.iter().enumerate() {
            let Some(info) = self.session_info(tab, now, cx) else { continue };
            if !self.session_matches(tab, &info, &query, today, &tz, cx) {
                continue;
            }
            match self.section_of(&info.uid, info.badge) {
                triage::Section::Snoozed => shelved[0].push(i),
                triage::Section::Settled => shelved[1].push(i),
                // Las de una sección propia ya salen arriba.
                _ if self.custom_section_of(&info.uid).is_some() => above = true,
                _ => shown.push((i, info, self.session_last_active(tab, cx))),
            }
        }
        if shown.is_empty() && shelved.iter().all(Vec::is_empty) {
            let filtered = self.session_filter != DateFilter::All || !query.is_empty();
            return if filtered && !above && self.tabs.iter().any(|t| is_session(&t.kind)) { vec![self.no_matches(cx)] } else { Vec::new() };
        }
        let leaves: Vec<Leaf> = shown
            .iter()
            .map(|(_, info, _)| Leaf {
                uid: info.uid.clone(),
                line: self.lines.line_of(&info.uid).map(|l| l.id.clone()),
                opened_by: self.lines.session(&info.uid).and_then(|s| s.opened_by.clone()),
            })
            .collect();
        let goals: Vec<(String, Option<String>)> = self.lines.lines.iter().map(|l| (l.id.clone(), l.parent.clone())).collect();
        let mut roots = build(&leaves, &goals);
        self.sort_nodes(&mut roots, &shown);
        let mut out = Vec::new();
        for root in &roots {
            // El título sobra cuando la única sesión se llama igual (o la línea aún no tiene nombre).
            let root = match (&root.what, root.children.as_slice()) {
                (What::Goal(id), [only]) if self.lines.get(id).is_some_and(|l| self.title_repeats(l, only, &shown)) => only,
                _ => root,
            };
            self.push_node(root, &mut Vec::new(), !query.is_empty(), &shown, now, &mut out, cx);
        }
        for (section, rows) in [triage::Section::Snoozed, triage::Section::Settled].into_iter().zip(shelved) {
            out.extend(self.section_rows(section, rows, !query.is_empty(), now, cx));
        }
        out
    }

    /// Las sesiones de una sección propia, sin títulos de objetivo: solo cuáles abrió cada una.
    pub(super) fn section_tree(&self, shown: &[(usize, SessionInfo, jiff::Timestamp)], now: Instant, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let leaves: Vec<Leaf> = shown
            .iter()
            .map(|(_, info, _)| Leaf { uid: info.uid.clone(), line: None, opened_by: self.lines.session(&info.uid).and_then(|s| s.opened_by.clone()) })
            .collect();
        let mut nodes = build(&leaves, &[]);
        self.sort_nodes(&mut nodes, shown);
        let mut out = Vec::new();
        for (k, node) in nodes.iter().enumerate() {
            self.push_node(node, &mut vec![k + 1 == nodes.len()], false, shown, now, &mut out, cx);
        }
        out
    }

    /// Primero lo fijado y lo que te necesita; lo que trabaja no se mueve de lugar entre sí.
    fn sort_nodes(&self, nodes: &mut [Node], shown: &[(usize, SessionInfo, jiff::Timestamp)]) {
        nodes.sort_by_cached_key(|node| {
            let inside = node.sessions();
            let has = |badge: SessionBadge| inside.iter().any(|i| shown[*i].1.badge == badge);
            let pinned = inside.iter().any(|i| self.lines.line_of(&shown[*i].1.uid).is_some_and(|l| self.pinned_lines.contains(&l.id)))
                || matches!(&node.what, What::Goal(id) if self.pinned_lines.contains(id));
            let working = has(SessionBadge::Working);
            let latest = inside.iter().map(|i| shown[*i].2).max().filter(|_| !working);
            (!pinned, !has(SessionBadge::NeedsYou), !working, std::cmp::Reverse(latest))
        });
    }

    fn title_repeats(&self, line: &Line, only: &Node, shown: &[(usize, SessionInfo, jiff::Timestamp)]) -> bool {
        let What::Session(i) = only.what else { return false };
        (!line.named && !line.titled && line.stations.is_empty()) || same_title(&line.name, &shown[i].1.title)
    }

    #[allow(clippy::too_many_arguments)]
    fn push_node(
        &self,
        node: &Node,
        last: &mut Vec<bool>,
        unfold: bool,
        shown: &[(usize, SessionInfo, jiff::Timestamp)],
        now: Instant,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let mut open = true;
        match &node.what {
            What::Session(i) => {
                let tab = shown[*i].0;
                out.extend(self.session_row(tab, &self.tabs[tab], now, last, !node.children.is_empty(), cx));
            }
            What::Goal(id) => {
                let Some(line) = self.lines.get(id) else { return };
                open = unfold || !self.collapsed_lines.contains(id);
                let badges: Vec<SessionBadge> = node.sessions().into_iter().map(|i| shown[i].1.badge).collect();
                out.push(self.goal_row(line, last, open, &badges, cx));
            }
        }
        if !open {
            return;
        }
        for (k, child) in node.children.iter().enumerate() {
            last.push(k + 1 == node.children.len());
            self.push_node(child, last, unfold, shown, now, out, cx);
            last.pop();
        }
    }

    /// El título de un objetivo. Un clic lo pliega, como una carpeta.
    fn goal_row(&self, line: &Line, last: &[bool], open: bool, badges: &[SessionBadge], cx: &mut Context<Self>) -> AnyElement {
        let id = line.id.clone();
        let group: SharedString = format!("goal-{id}").into();
        let pinned = self.pinned_lines.contains(&id);
        let adding = self.new_session_line.as_deref() == Some(id.as_str());
        let steps = match (line.done_count(), line.stations.len()) {
            (_, 0) => String::new(),
            (done, total) => format!("\n{done} of {total} steps done"),
        };
        let tip: SharedString = format!("{}{steps}", line.name).into();
        let action = |name: &str, icon: &'static str, tip: &'static str, on: bool| {
            div()
                .id(SharedString::from(format!("goal-{name}-{id}")))
                .flex_none()
                .p_0p5()
                .rounded_sm()
                .hover(|d| d.bg(style::border()))
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                .child(icons::ui(icon, px(12.), if on { style::text() } else { style::muted() }))
        };
        // Plegado, que se siga viendo si algo de adentro pide atención o trabaja.
        let inside = [SessionBadge::NeedsYou, SessionBadge::Working, SessionBadge::Done].into_iter().find(|b| badges.contains(b));
        let (pin_id, map_id, add_id, drop_id) = (id.clone(), id.clone(), id.clone(), id.clone());
        h_flex()
            .id(group.clone())
            .group(group.clone())
            .relative()
            .min_h(px(24.))
            .when(last.is_empty(), |d| d.mt_1())
            .pl(px(8. + INDENT * last.len() as f32))
            .pr_1()
            .gap_1p5()
            .items_center()
            .rounded_md()
            .cursor_pointer()
            .text_size(px(12.))
            .text_color(style::muted())
            .hover(|d| d.bg(style::panel_hover()).text_color(style::text()))
            .children(branches(last, true))
            .child(icons::ui(if open { "chevron-down" } else { "chevron-right" }, px(12.), style::faint()))
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(line.name.clone()))
            .when(pinned, |d| d.child(icons::ui("pin", px(11.), style::faint())))
            .when(!open, |d| {
                d.children(inside.and_then(|b| status_mark(line.created.as_millisecond() as usize, b, false)))
                    .child(div().flex_none().text_color(style::faint()).child(badges.len().to_string()))
            })
            .child(
                h_flex()
                    .absolute()
                    .right(px(4.))
                    .top(px(3.))
                    .rounded_sm()
                    .bg(style::panel_hover())
                    .when(!adding, |d| d.invisible().group_hover(group, |s| s.visible()))
                    .child(action("pin", "pin", if pinned { "Unpin" } else { "Pin to top" }, pinned).on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if !this.pinned_lines.remove(&pin_id) {
                            this.pinned_lines.insert(pin_id.clone());
                        }
                        this.persist(cx);
                        cx.notify();
                    })))
                    .child(action("map", "route", "Open on the map", false).on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.open_board(Some(map_id.clone()), window, cx);
                    })))
                    .child(action("add", "plus", "New session for this goal", adding).on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.new_session_menu = false;
                        this.new_session_branch = false;
                        this.new_session_line = if adding || this.menu_just_closed() { None } else { Some(add_id.clone()) };
                        cx.notify();
                    }))),
            )
            .child(
                Menu::new("line-menu", div().top_full().right_0().mt_1(), adding.then(|| {
                    let line = line.id.clone();
                    motion::body(cx, move |this, cx| this.agent_menu(Some(line.clone()), cx))
                }))
                .over_web(),
            )
            .when(!adding, |d| d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
            // Soltar una sesión aquí la pasa a este objetivo.
            .drag_over::<DraggedSession>(|s, _, _, _| s.bg(style::accent_alpha(0.18)))
            .on_drop(cx.listener(move |this, d: &DraggedSession, _, cx| {
                this.sections.put(&d.uid, None);
                this.move_session_to(&d.uid, &drop_id, cx);
                this.persist(cx);
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.collapsed_lines.remove(&id) {
                    this.collapsed_lines.insert(id.clone());
                }
                this.persist(cx);
                cx.notify();
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Leaf, Node, What, build, same_title};

    fn leaf(uid: &str, line: &str, opened_by: Option<&str>) -> Leaf {
        Leaf { uid: uid.into(), line: (!line.is_empty()).then(|| line.into()), opened_by: opened_by.map(Into::into) }
    }

    fn goals(list: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
        list.iter().map(|(id, p)| (id.to_string(), p.map(Into::into))).collect()
    }

    /// `login[0[1] 2]`: el objetivo login con la sesión 0 (que abrió la 1) y la 2.
    fn text(nodes: &[Node]) -> String {
        nodes
            .iter()
            .map(|n| {
                let name = match &n.what {
                    What::Goal(id) => id.clone(),
                    What::Session(i) => i.to_string(),
                };
                if n.children.is_empty() { name } else { format!("{name}[{}]", text(&n.children)) }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn sessions_hang_from_the_one_that_opened_them() {
        let all = [leaf("a", "login", None), leaf("b", "tests", Some("a")), leaf("c", "docs", Some("b")), leaf("d", "login", None)];
        let lines = goals(&[("login", None), ("tests", Some("login")), ("docs", Some("tests"))]);
        assert_eq!(text(&build(&all, &lines)), "login[0[1[2]] 3]");
    }

    #[test]
    fn a_branch_keeps_its_goal_when_the_parent_is_closed() {
        let lines = goals(&[("login", None), ("tests", Some("login")), ("docs", Some("login"))]);
        // Movida a otro objetivo: manda a dónde la movieron.
        let moved = [leaf("a", "login", None), leaf("b", "billing", Some("a"))];
        assert_eq!(text(&build(&moved, &goals(&[("login", None), ("billing", None)]))), "login[0] billing[1]");
        // Una sola sesión en la rama: va directo bajo el objetivo.
        assert_eq!(text(&build(&[leaf("b", "tests", Some("closed"))], &lines)), "login[0]");
        let two = [leaf("b", "tests", None), leaf("c", "tests", None), leaf("d", "docs", None)];
        assert_eq!(text(&build(&two, &lines)), "login[tests[0 1] 2]");
    }

    #[test]
    fn nothing_is_lost_with_broken_data() {
        // Terminales sin objetivo, líneas que ya no existen y ciclos.
        let all = [leaf("a", "", None), leaf("b", "gone", None), leaf("c", "x", Some("d")), leaf("d", "x", Some("c")), leaf("e", "x", Some("e"))];
        let tree = build(&all, &goals(&[("x", Some("y")), ("y", Some("x"))]));
        let mut found: Vec<usize> = tree.iter().flat_map(Node::sessions).collect();
        found.sort();
        assert_eq!(found, [0, 1, 2, 3, 4]);
    }

    #[test]
    fn a_title_is_not_shown_twice() {
        assert!(same_title("Portal de limpieza: citas", "portal de limpieza…"));
        assert!(same_title("Login", "login"));
        assert!(!same_title("Login", "Login y registro"));
        assert!(!same_title("Origen de los extras", "Bot asistente interno"));
    }
}
