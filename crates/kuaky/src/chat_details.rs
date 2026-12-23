//! Lo que la columna derecha cuenta del chat a la vista: plan, subagentes, PR y contexto.

use super::*;

const ROW: f32 = 22.;

impl ChatView {
    /// Pasos hechos y totales del plan.
    pub fn plan_progress(&self) -> Option<(usize, usize)> {
        (!self.plan.is_empty()).then(|| (self.plan.iter().filter(|e| e.status == "completed").count(), self.plan.len()))
    }

    /// Vigilar el PR: este chat recibe un mensaje cuando fallan sus pruebas, entra en conflicto o lo comentan.
    fn watch_pr_button(&self, n: u64, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.watching_pr;
        h_flex()
            .id("details-watch-pr")
            .px_1p5()
            .py_0p5()
            .gap_1()
            .items_center()
            .rounded_md()
            .cursor_pointer()
            .text_color(if on { style::text() } else { style::muted() })
            .hover(|d| d.bg(style::panel_hover()))
            .tooltip(move |window, cx| {
                Tooltip::new(if on {
                    "Stop watching this pull request"
                } else {
                    "Failed checks, conflicts and team comments are sent to this chat so the agent fixes them"
                })
                .build(window, cx)
            })
            .child(crate::icons::ui(if on { "eye" } else { "bell" }, px(12.), if on { style::text() } else { style::muted() }))
            .child(if on { "Watching" } else { "Watch" })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.watching_pr = !on;
                cx.emit(ChatEvent::WatchPr(n, !on));
                cx.notify();
            }))
    }

    /// Cuánto del contexto lleva usado, en %.
    pub fn context_used(&self) -> Option<f64> {
        let (used, size, _) = self.usage.filter(|(_, size, _)| *size > 0)?;
        Some((used as f64 / size as f64 * 100.).clamp(0., 100.))
    }

    /// Hay algo que contar del chat además de la conversación.
    pub fn has_details(&self, project: &std::path::Path) -> bool {
        self.workdir != project || !self.plan.is_empty() || self.pr.is_some() || !self.subagents().is_empty()
    }

    /// Deja `text` escrito en la caja, sin enviarlo; lo que ya hubiera se conserva arriba.
    pub fn suggest(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |s, cx| {
            let before = s.value().trim_end().to_string();
            let value = if before.is_empty() { text.to_string() } else { format!("{before}\n\n{text}") };
            s.set_value(value, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    /// `project` es la carpeta de la ventana: las filas de rama y cambios de la columna son de ahí.
    pub fn details(&self, project: &std::path::Path, cx: &mut Context<Self>) -> AnyElement {
        let row = |icon: &'static str, color: Hsla| h_flex().min_h(px(ROW)).gap_2().items_center().child(crate::icons::ui(icon, px(13.), color));
        let heading = |text: String| div().pt_1p5().text_color(style::faint()).child(text);
        let muted: Hsla = style::muted().into();
        let subagents = self.subagents();
        let running = subagents.iter().filter(|s| s.running()).count();
        v_flex()
            .px_3()
            .text_size(px(12.))
            // La sesión trabaja en su propia copia: su rama y sus cambios son otros.
            .when(self.workdir != project, |d| {
                let (added, removed) = self.changed;
                let folder = self.workdir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                d.child(
                    row("git-branch", muted)
                        .id("details-changes")
                        .cursor_pointer()
                        .hover(|d| d.text_color(style::muted()))
                        .tooltip(|window, cx| Tooltip::new("This session works in its own copy. View its changes").build(window, cx))
                        .child(div().flex_1().min_w_0().truncate().child(self.place.clone().unwrap_or(folder)))
                        .when(added + removed > 0, |d| {
                            d.child(div().text_color(style::good()).child(format!("+{added}")))
                                .child(div().text_color(style::bad()).child(format!("−{removed}")))
                        })
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(ChatEvent::OpenChanges))),
                )
            })
            .when_some(self.pr, |d, (n, conflicts)| {
                d.child(
                    row("git-pull-request", muted)
                        .child(
                            div()
                                .id("details-pr")
                                .cursor_pointer()
                                .hover(|d| d.text_color(style::muted()))
                                .child(format!("#{n}"))
                                .on_click(cx.listener(move |_, _, _, cx| cx.emit(ChatEvent::OpenPr(n)))),
                        )
                        .when(conflicts, |d| d.child(div().text_color(style::bad()).child("Conflicts")))
                        .child(div().flex_1())
                        .child(self.watch_pr_button(n, cx)),
                )
            })
            // El avance del plan ya va en el título de la sección.
            .when(!self.plan.is_empty(), |d| {
                d.children(self.plan.iter().map(|e| {
                    let (icon, color): (&'static str, Hsla) = match e.status.as_str() {
                        "completed" => ("circle-check", style::good().into()),
                        "in_progress" => ("loader-circle", style::text().into()),
                        _ => ("circle", style::faint().into()),
                    };
                    h_flex()
                        .min_h(px(ROW))
                        .py(px(2.))
                        .gap_2()
                        .items_start()
                        .child(div().pt(px(2.)).child(crate::icons::ui(icon, px(13.), color)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_normal()
                                .when(e.status != "in_progress", |d| d.text_color(style::muted()))
                                .child(e.content.clone()),
                        )
                }))
            })
            .when(!subagents.is_empty(), |d| {
                let title = if running > 0 { format!("Subagents, {running} running") } else { "Subagents".into() };
                d.child(heading(title)).children(subagents.into_iter().rev().take(8).enumerate().map(|(i, s)| {
                    let (icon, color): (&'static str, Hsla) = match (s.running(), s.failed) {
                        (true, _) => ("loader-circle", style::text().into()),
                        (_, true) => ("x", style::bad().into()),
                        _ => ("check", style::faint().into()),
                    };
                    let id = s.id.clone();
                    v_flex()
                        .id(("details-subagent", i))
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|d| d.bg(style::panel_hover()))
                        .child(row(icon, color).child(div().flex_1().min_w_0().truncate().child(s.what.clone())))
                        .when_some(s.doing.clone().filter(|_| s.running()), |d, doing| {
                            d.child(div().pl(px(21.)).text_size(px(11.)).truncate().text_color(style::faint()).child(doing))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| this.reveal_tool(&id, cx)))
                }))
            })
            .into_any_element()
    }
}
