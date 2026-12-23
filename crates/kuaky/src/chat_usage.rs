//! Medidores de la fila de abajo: cuánto contexto lleva el chat y cuánto queda de los planes.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Meter {
    Context,
    Plan,
}

/// Uso que no es solo de este chat. Lo arma el proyecto y lo comparten todos los suyos.
#[derive(Default)]
pub struct PlanUsage {
    pub limits: Vec<AgentLimits>,
    /// Agente, respuestas y tokens de hoy.
    pub today: Vec<(Agent, u64, u64)>,
    /// Agente, modelo y "1.2M · 3h ago" en este proyecto.
    pub recent: Vec<(Agent, String, String)>,
}

/// Cuánto lleva la ventana más llena de un plan; la que ya se reinició cuenta como vacía.
fn fullest(limits: &AgentLimits, now: jiff::Timestamp) -> Option<f64> {
    limits.windows().map(|w| if w.resets_at.is_some_and(|t| t <= now) { 0. } else { w.used_pct }).max_by(f64::total_cmp)
}

impl ChatView {
    fn toggle_meter(&mut self, meter: Meter, cx: &mut Context<Self>) {
        let just_closed = self.meter_closed.take().is_some_and(|(m, at)| m == meter && at.elapsed() < Duration::from_millis(400));
        self.meter_open = (self.meter_open != Some(meter) && !just_closed).then_some(meter);
        if self.meter_open == Some(Meter::Plan) {
            self.load_limits(cx);
        }
        cx.notify();
    }

    /// Límites de todos los planes; los de este agente, los más nuevos que se conozcan.
    fn all_limits(&self) -> Vec<&AgentLimits> {
        let own = self.limits.as_ref().filter(|l| l.has_any());
        let mut all: Vec<&AgentLimits> = self.plan_usage.limits.iter().filter(|l| own.is_none_or(|o| o.agent != l.agent)).collect();
        if let Some(own) = own {
            all.insert(0, own);
        }
        all
    }

    /// Contexto y uso, a la derecha de la fila de abajo.
    pub(super) fn meters(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let now = jiff::Timestamp::now();
        let context = self.context_used().map(|pct| {
            let color = level_color(pct, 65., 85.);
            let face = h_flex().gap_1().items_center().text_color(color).child(ring(pct, color)).child(format!("{pct:.0}%"));
            self.meter(Meter::Context, "How much of this chat's context is used", face.into_any_element(), cx)
        });
        // El del agente de este chat; si no tiene plan, el más gastado de los demás.
        let agent = self.launch.harness.agent();
        let all = self.all_limits();
        let used = all
            .iter()
            .find(|l| Some(l.agent) == agent)
            .and_then(|l| fullest(l, now))
            .or_else(|| all.iter().filter_map(|l| fullest(l, now)).max_by(f64::total_cmp));
        let face = h_flex().gap_1().items_center().child("Usage").when_some(used, |d, pct| {
            d.child(div().text_color(level_color(pct, 75., 90.)).child(format!("{pct:.0}%")))
        });
        let plan = self.meter(Meter::Plan, "Plan limits and what was used today", face.into_any_element(), cx);
        context.into_iter().chain([plan]).collect()
    }

    fn meter(&self, meter: Meter, tip: &'static str, face: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let open = self.meter_open == Some(meter);
        h_flex()
            .id(SharedString::from(format!("meter-{meter:?}")))
            .relative()
            .flex_none()
            .px_1p5()
            .py_0p5()
            .rounded_md()
            .cursor_pointer()
            .hover(|d| d.bg(style::panel_hover()))
            .when(open, |d| d.bg(style::panel_hover()))
            .when(!open, |d| d.tooltip(move |window, cx| Tooltip::new(tip).build(window, cx)))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_meter(meter, cx)))
            .child(face)
            // Sale encima, alineado a la derecha: el botón está al borde de la caja.
            .child(
                Menu::new(
                    "meter-popup",
                    div().bottom_full().right_0().mb_2(),
                    open.then(|| motion::body(cx, move |this, cx| this.meter_panel(meter, cx))),
                )
                .up(),
            )
            .into_any_element()
    }

    fn meter_panel(&self, meter: Meter, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .id("meter-panel")
            .occlude()
            .w(px(300.))
            .max_h(px(460.))
            .overflow_y_scroll()
            .p_3()
            .gap_3()
            .shadow_lg()
            .rounded_lg()
            .border_1()
            .border_color(style::border())
            .bg(style::panel())
            .text_color(style::text())
            .map(|d| match meter {
                Meter::Context => d.children(self.context_section(cx)),
                Meter::Plan => d.child(self.plan_section()),
            })
            .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                this.meter_open = None;
                this.meter_closed = Some((meter, Instant::now()));
                cx.notify();
            }))
            .into_any_element()
    }

    /// Límites de cada plan, lo gastado hoy y la actividad reciente en el proyecto.
    fn plan_section(&self) -> Div {
        let now = jiff::Timestamp::now();
        let tz = jiff::tz::TimeZone::system();
        let line = |agent: Agent, left: String, right: String| {
            h_flex()
                .gap_2()
                .items_center()
                .text_xs()
                .child(crate::icons::logo(crate::icons::agent(agent), px(13.)))
                .child(div().flex_1().min_w_0().truncate().child(left))
                .child(div().flex_none().text_color(style::faint()).child(right))
        };
        let heading = |text: &'static str| div().text_xs().text_color(style::faint()).child(text);
        let limits = self.all_limits();
        let own = self.launch.harness.agent();
        // Hay agentes que no dicen cuánto queda de su plan: se avisa en vez de callarlo.
        let silent = own.is_some() && !limits.iter().any(|l| Some(l.agent) == own);
        let usage = &self.plan_usage;
        v_flex()
            .gap_3()
            .children(limits.iter().map(|l| {
                let updated = l.updated_at.map(|ts| crate::home::ago(ts, now)).unwrap_or_default();
                v_flex()
                    .gap_1p5()
                    .child(line(l.agent, l.agent.name().to_string(), updated))
                    .children(l.windows().map(|w| limit_row(w, now, &tz)))
            }))
            .when(silent, |d| {
                let text = match self.plan_agent() {
                    Some(_) => format!("{}'s limits show up after its next reply.", self.launch.label),
                    None => format!("{} doesn't share its plan limits.", self.launch.label),
                };
                d.child(div().text_xs().text_color(style::faint()).whitespace_normal().child(text))
            })
            .when(!usage.today.is_empty(), |d| {
                d.child(v_flex().gap_1().child(heading("Today")).children(usage.today.iter().map(|(a, turns, tokens)| {
                    line(*a, a.name().to_string(), format!("{turns} repl{} · {}", if *turns == 1 { "y" } else { "ies" }, human(*tokens)))
                })))
            })
            .when(!usage.recent.is_empty(), |d| {
                d.child(v_flex().gap_1().child(heading("In this project")).children(usage.recent.iter().map(|(a, model, note)| line(*a, model.clone(), note.clone()))))
            })
    }

    /// Tokens usados de la ventana, costo y el botón para compactar.
    fn context_section(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (used, size, cost) = self.usage?;
        let pct = (used as f64 / size as f64 * 100.).clamp(0., 100.);
        let color = level_color(pct, 65., 85.);
        let can_compact = self.commands.iter().any(|c| c.name == "compact");
        Some(
            v_flex()
                .gap_1p5()
                .child(
                    h_flex()
                        .items_center()
                        .child(div().text_xs().child("Context in this chat"))
                        .child(div().flex_1())
                        .child(div().text_xs().text_color(color).child(format!("{pct:.0}%"))),
                )
                .child(meter_bar(pct, color))
                .child(
                    h_flex()
                        .text_xs()
                        .text_color(style::muted())
                        .child(format!("{} of {} tokens", human(used), human(size)))
                        .child(div().flex_1())
                        .when_some(cost, |d, c| d.child(format!("cost {}", style::money(c)))),
                )
                .when(can_compact, |d| d.child(self.compact_row(pct, cx))),
        )
    }

    /// Aviso según lo lleno y botón que manda `/compact` (en cola si el agente trabaja).
    fn compact_row(&self, pct: f64, cx: &mut Context<Self>) -> impl IntoElement {
        let (hint, hint_color) = if pct >= 85. {
            ("Almost full. Compact now to keep working without losing the thread.", style::bad())
        } else if pct >= 65. {
            ("Filling up. Compacting summarizes the conversation to free space.", style::warn())
        } else {
            ("Compacting summarizes the conversation to free space.", style::faint())
        };
        let urgent = pct >= 85.;
        let tip = if self.status == ChatStatus::Running { "Runs when the agent finishes this turn" } else { "Sends /compact" };
        h_flex()
            .gap_2()
            .pt_1()
            .items_center()
            .child(div().flex_1().min_w_0().text_xs().text_color(hint_color).whitespace_normal().child(hint))
            .child(
                div()
                    .id("compact-now")
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .text_xs()
                    .cursor_pointer()
                    .map(|d| {
                        if urgent {
                            d.border_color(style::accent()).bg(style::accent()).text_color(style::on_accent())
                        } else {
                            d.border_color(style::border()).text_color(style::text()).hover(|d| d.bg(style::panel_hover()))
                        }
                    })
                    .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                    .child("Compact")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.meter_open = None;
                        this.submit_text("/compact".into(), cx);
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::fullest;
    use kuaky_usage::{Agent, AgentLimits, RateWindow};

    #[test]
    fn a_window_that_already_reset_does_not_count() {
        let now: jiff::Timestamp = "2026-12-22T12:00:00Z".parse().unwrap();
        let window = |label: &str, used_pct: f64, at: &str| {
            Some(RateWindow { label: label.into(), used_pct, remaining_pct: 100. - used_pct, resets_at: Some(at.parse().unwrap()) })
        };
        let limits = AgentLimits {
            agent: Agent::ClaudeCode,
            primary: window("5h", 95., "2026-12-22T11:00:00Z"),
            secondary: window("week", 40., "2026-12-25T00:00:00Z"),
            model_week: None,
            updated_at: None,
        };
        assert_eq!(fullest(&limits, now), Some(40.));
    }
}
