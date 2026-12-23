//! Los mensajes lejos de la vista no se arman en cada cuadro: dejan un hueco de su mismo
//! alto. Armarlos todos costaba medio milisegundo por mensaje, y en una conversación larga
//! ninguna animación llegaba a tiempo (88 mensajes: 44 ms por cuadro).
//!
//! Un mensaje solo se cambia por su hueco si ya se midió con este ancho y no ha cambiado.

use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Default)]
pub(super) struct Offscreen {
    seen: Vec<Seen>,
    /// Ancho de la conversación en el cuadro anterior al último.
    width: Pixels,
    jumping: bool,
}

#[derive(Clone, Copy, Default)]
struct Seen {
    mark: Option<u64>,
    height: Option<Pixels>,
    /// En el último cuadro se armó entero: el alto que quedó es el suyo.
    drawn: bool,
}

impl Offscreen {
    /// El scroll va a saltar a otro mensaje, y a dónde llega se sabe al acomodar: ese cuadro
    /// se arma entero para no enseñar un hueco.
    pub(super) fn jump(&mut self) {
        self.jumping = true;
    }

    /// El texto de un mensaje se procesa aparte y puede terminar después de medirlo: se mide
    /// otra vez. Devuelve si en pantalla había un hueco.
    pub(super) fn forget(&mut self, index: usize) -> bool {
        self.seen.get_mut(index).is_some_and(|seen| !std::mem::take(seen).drawn)
    }

    /// El alto del hueco de cada mensaje; `None`: hay que armarlo.
    ///
    /// `marks`: qué contiene cada uno (`None`: siempre se arma). `places`: dónde quedaron en
    /// el último cuadro, sin contar el scroll. `follow`: la vista está pegada al final.
    fn gaps(&mut self, marks: &[Option<u64>], places: &[Bounds<Pixels>], view: Bounds<Pixels>, offset: Pixels, follow: bool, whole: bool) -> Vec<Option<Pixels>> {
        // Mientras cambia el ancho los altos medidos no sirven: se arma todo hasta que se quede quieto.
        let steady = view.size.width > px(0.) && std::mem::replace(&mut self.width, view.size.width) == view.size.width;
        let whole = std::mem::take(&mut self.jumping) || whole || !steady;
        let measured = places.len() == self.seen.len();
        for (i, seen) in self.seen.iter_mut().enumerate() {
            if seen.drawn {
                seen.height = places.get(i).filter(|_| measured).map(|b| b.size.height);
            } else if !steady {
                seen.height = None;
            }
        }
        self.seen.resize(marks.len(), Seen::default());
        // Lo que se ve y una pantalla más a cada lado.
        let room = view.size.height;
        let end = places.last().map_or(px(0.), |b| b.bottom());
        let near = |b: &Bounds<Pixels>| {
            let (top, bottom) = (b.top() + offset - view.top(), b.bottom() + offset - view.top());
            (bottom > -room && top < room * 2.) || (follow && b.bottom() > end - room * 2.)
        };
        let gap = |(i, (seen, mark)): (usize, (&mut Seen, &Option<u64>))| {
            // Olvidado se queda sin marca, así que también entra aquí.
            if mark.is_none() || seen.mark != *mark {
                *seen = Seen { mark: *mark, ..Seen::default() };
            }
            let gap = seen.height.filter(|_| !whole && measured && !places.get(i).is_none_or(near));
            seen.drawn = gap.is_none();
            gap
        };
        self.seen.iter_mut().zip(marks).enumerate().map(gap).collect()
    }
}

impl ChatView {
    /// Lleva el mensaje `index` arriba de la vista.
    pub(super) fn jump_to(&self, index: usize) {
        self.offscreen.borrow_mut().jump();
        self.scroll.scroll_to_top_of_item(index);
    }

    pub(super) fn gaps(&self, turns: &[&Turn], window: &mut Window, cx: &mut Context<Self>) -> Vec<Option<Pixels>> {
        // Copiar lo seleccionado lee los textos que están en pantalla, y buscar los resalta.
        let whole = self.find.is_some() || gpui_kit::base::TextSelection::has_selection(window, cx);
        let common = self.common_mark(window);
        let last = turns.len().saturating_sub(1);
        let marks: Vec<Option<u64>> = turns.iter().enumerate().map(|(i, t)| (i != last).then(|| turn_mark(t, common)).flatten()).collect();
        let places: Vec<Bounds<Pixels>> = (0..self.scroll.children_count()).filter_map(|i| self.scroll.bounds_for_item(i)).collect();
        self.offscreen.borrow_mut().gaps(&marks, &places, self.scroll.bounds(), self.scroll.offset().y, self.stick_bottom, whole)
    }

    /// Lo que cambia el alto de cualquier mensaje: qué está desplegado, el detalle, la letra…
    fn common_mark(&self, window: &Window) -> u64 {
        let mut h = DefaultHasher::new();
        std::mem::discriminant(&self.detail).hash(&mut h);
        (self.expanded.len(), self.open_steps.len(), self.branches.len(), self.viewing, self.editing).hash(&mut h);
        (self.subagent_times.len(), self.subagent_times.values().filter(|(_, done)| done.is_some()).count()).hash(&mut h);
        (f32::from(window.rem_size()).to_bits(), window.scale_factor().to_bits()).hash(&mut h);
        h.finish()
    }
}

/// Qué contiene un mensaje, sin leer sus textos. `None`: se arma siempre, porque espera algo
/// de ti o porque su alto cambia solo (las imágenes se leen aparte).
fn turn_mark(turn: &Turn, common: u64) -> Option<u64> {
    if turn.user.as_ref().is_some_and(|u| !u.images.is_empty()) {
        return None;
    }
    let mut h = DefaultHasher::new();
    common.hash(&mut h);
    turn.user.as_ref().map(|u| (u.n, u.text.len(), u.checkpoint.is_some())).hash(&mut h);
    (turn.duration.is_some(), turn.files.len(), turn.items.len()).hash(&mut h);
    for item in &turn.items {
        std::mem::discriminant(item).hash(&mut h);
        match item {
            Item::Permission { answer: None, .. } => return None,
            Item::Permission { answer: Some(text), .. } | Item::Notice(text) | Item::Steer(text) => text.len().hash(&mut h),
            Item::Agent(text) | Item::Thought(text) => text.len().hash(&mut h),
            Item::Tool(c) => {
                (&c.status, c.title.as_ref().map(String::len), c.text.as_ref().map(String::len), c.diffs.len(), c.locations.len()).hash(&mut h);
            }
        }
    }
    Some(h.finish())
}

#[cfg(test)]
mod tests {
    // Sin `super::*`: gpui_kit trae su propio `#[test]`.
    use super::{Item, Offscreen, Turn, turn_mark};
    use gpui_kit::{Bounds, Pixels, point, px, size};

    const TALL: f32 = 300.;

    /// Veinte mensajes de 300 px en una vista de 600.
    fn stack(n: usize, width: f32) -> Vec<Bounds<Pixels>> {
        (0..n).map(|i| Bounds::new(point(px(0.), px(i as f32 * TALL)), size(px(width), px(TALL)))).collect()
    }

    fn view(width: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(0.), px(0.)), size(px(width), px(600.)))
    }

    fn drawn(gaps: &[Option<Pixels>]) -> Vec<usize> {
        gaps.iter().enumerate().filter(|(_, g)| g.is_none()).map(|(i, _)| i).collect()
    }

    /// Los dos cuadros que hacen falta para medir.
    fn measured(marks: &[Option<u64>]) -> Offscreen {
        let mut o = Offscreen::default();
        let places = stack(marks.len(), 800.);
        assert_eq!(drawn(&o.gaps(marks, &[], Bounds::default(), px(0.), false, false)).len(), marks.len());
        assert_eq!(drawn(&o.gaps(marks, &places, view(800.), px(0.), false, false)).len(), marks.len());
        o
    }

    fn marks(n: usize) -> Vec<Option<u64>> {
        (0..n).map(|i| (i + 1 < n).then_some(i as u64)).collect()
    }

    #[test]
    fn far_messages_leave_a_gap_of_their_height() {
        let (marks, places) = (marks(20), stack(20, 800.));
        let mut o = measured(&marks);
        // Arriba del todo: la vista, una pantalla más y el último, que sigue vivo.
        let gaps = o.gaps(&marks, &places, view(800.), px(0.), false, false);
        assert_eq!(drawn(&gaps), [0, 1, 2, 3, 19]);
        assert_eq!(gaps[10], Some(px(TALL)));
        // A la mitad: una pantalla más hacia cada lado.
        assert_eq!(drawn(&o.gaps(&marks, &places, view(800.), px(-3000.), false, false)), [8, 9, 10, 11, 12, 13, 19]);
        // Pegado al final, aunque el scroll todavía no haya llegado.
        assert_eq!(drawn(&o.gaps(&marks, &places, view(800.), px(-5400.), true, false)), [16, 17, 18, 19]);
    }

    #[test]
    fn what_changed_or_may_be_needed_is_drawn() {
        let (mut marks, places) = (marks(20), stack(20, 800.));
        let mut o = measured(&marks);
        let at_top = |o: &mut Offscreen, marks: &[Option<u64>], whole| drawn(&o.gaps(marks, &places, view(800.), px(0.), false, whole));
        assert_eq!(at_top(&mut o, &marks, false).len(), 5);
        // Cambió uno: se arma una vez para medirlo.
        marks[10] = Some(999);
        assert_eq!(at_top(&mut o, &marks, false), [0, 1, 2, 3, 10, 19]);
        assert_eq!(at_top(&mut o, &marks, false), [0, 1, 2, 3, 19]);
        // Su texto terminó de procesarse tarde: igual, y avisa que había un hueco.
        assert!(o.forget(12) && !o.forget(2));
        assert_eq!(at_top(&mut o, &marks, false), [0, 1, 2, 3, 12, 19]);
        assert_eq!(at_top(&mut o, &marks, false), [0, 1, 2, 3, 19]);
        // Con texto seleccionado, o a punto de saltar a otro sitio: todos.
        assert_eq!(at_top(&mut o, &marks, true).len(), 20);
        o.jump();
        assert_eq!(at_top(&mut o, &marks, false).len(), 20);
        assert_eq!(at_top(&mut o, &marks, false).len(), 5);
    }

    #[test]
    fn heights_are_measured_again_when_the_width_changes() {
        let marks = marks(20);
        let mut o = measured(&marks);
        let mut frame = |width: f32| drawn(&o.gaps(&marks, &stack(20, width), view(width), px(0.), false, false)).len();
        assert_eq!(frame(800.), 5);
        // Arrastrando el borde cada cuadro tiene otro ancho: nunca se usan altos viejos.
        assert_eq!([frame(790.), frame(780.), frame(770.)], [20, 20, 20]);
        assert_eq!(frame(770.), 5);
    }

    #[test]
    fn the_mark_follows_what_changes_the_height() {
        let mut turn = Turn::new(None, "Claude Code");
        let empty = turn_mark(&turn, 1);
        turn.items.push(Item::Agent("hola".into()));
        let short = turn_mark(&turn, 1);
        turn.items[0] = Item::Agent("hola de nuevo".into());
        let long = turn_mark(&turn, 1);
        assert!(empty != short && short != long && long == turn_mark(&turn, 1));
        assert_ne!(long, turn_mark(&turn, 2));
    }
}
