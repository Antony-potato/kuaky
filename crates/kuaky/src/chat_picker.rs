//! Un solo botón para el agente, el modelo y el esfuerzo del chat.

use super::*;
use crate::project::{Harness, harness_badge};

/// Id de este menú en `open_config` (comparte el "solo uno abierto" con las demás opciones).
const PICKER: &str = "kuaky:picker";

/// Opciones que viven en el selector y no como botón propio.
pub(super) fn in_picker(category: &str) -> bool {
    matches!(category, "model" | "thought_level")
}

/// Nombre del valor elegido de una opción.
fn current_name(opt: &ConfigOption) -> &str {
    opt.options.iter().find(|v| v.value == opt.current).map(|v| v.name.as_str()).unwrap_or(&opt.current)
}

impl ChatView {
    fn option(&self, category: &str) -> Option<&ConfigOption> {
        self.config.iter().find(|o| o.category == category && !o.options.is_empty())
    }

    /// El botón: qué agente, con qué modelo y cuánto esfuerzo.
    pub(super) fn picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let switchable = !self.is_unloaded() && self.agents.iter().any(|a| a.harness != self.launch.harness);
        let model = self.option("model");
        let effort = self.option("thought_level");
        if !switchable && model.is_none() && effort.is_none() {
            return None;
        }
        let open = self.open_config.as_deref() == Some(PICKER);
        let mut label = match self.pending_agent {
            Some(next) => format!("{} → {}", self.launch.label, next.label()),
            None => model.map(current_name).unwrap_or(self.launch.label).to_string(),
        };
        if let Some(e) = effort.filter(|_| self.pending_agent.is_none()) {
            label.push_str(&format!(" · {}", current_name(e)));
        }
        let tip = if self.pending_agent.is_some() { "Switches when this turn ends" } else { "Agent, model and effort" };
        let menu = open.then(|| self.picker_menu(switchable, cx));
        Some(
            h_flex()
                .id("chat-picker")
                .relative()
                .gap_1()
                .px_1p5()
                .py_0p5()
                .items_center()
                .rounded_md()
                .text_xs()
                .text_color(if open { style::text() } else { style::muted() })
                .when(open, |d| d.bg(style::panel_hover()))
                .cursor_pointer()
                .hover(|d| d.bg(style::panel_hover()))
                .when(!open, |d| d.tooltip(move |window, cx| Tooltip::new(tip).build(window, cx)))
                .child(harness_badge(self.launch.harness))
                .child(div().max_w(px(240.)).truncate().child(label))
                .child(crate::icons::ui("chevron-down", px(11.), style::faint()))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(PICKER, cx)))
                // Pegado a la derecha del botón, sin salirse de la ventana.
                .when_some(menu, |d, menu| {
                    let menu = anchored().anchor(Anchor::BottomRight).snap_to_window_with_margin(px(8.)).child(menu);
                    d.child(deferred(div().absolute().top(px(-4.)).right_0().child(menu)).with_priority(1))
                })
                .into_any_element(),
        )
    }

    /// Bajo los modelos: si se está bajando otra versión de Claude Code, o ya está lista y este
    /// chat sigue con la anterior (los modelos nuevos solo salen con la nueva).
    fn update_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::claude_updates::Status;
        let note = |text: String| div().px_3().py_1p5().border_t_1().border_color(style::border()).text_xs().text_color(style::muted()).whitespace_normal().child(text);
        if self.newer_program().is_some() && !self.asleep {
            if self.status != ChatStatus::Ready {
                return Some(note(format!("A new {} is ready. You can switch when this turn ends.", self.launch.label)).into_any_element());
            }
            return Some(
                note(format!("A new {} is ready. Click to use it here: the conversation stays, but anything the agent left running stops.", self.launch.label))
                    .id("picker-renew")
                    .cursor_pointer()
                    .text_color(style::text())
                    .hover(|d| d.bg(style::panel_hover()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.open_config = None;
                        this.renew_agent(true, cx);
                    }))
                    .into_any_element(),
            );
        }
        if self.launch.harness != Harness::Claude {
            return None;
        }
        match crate::claude_updates::status(cx) {
            Status::Idle => None,
            Status::Downloading => Some(note("Downloading the new Claude Code. New models show up here when it's ready.".into()).into_any_element()),
            Status::Failed(e) => Some(note(format!("Could not update Claude Code: {e}")).into_any_element()),
        }
    }

    fn picker_menu(&self, switchable: bool, cx: &mut Context<Self>) -> AnyElement {
        let chosen = self.pending_agent.unwrap_or(self.launch.harness);
        let heading = |text: &'static str| div().px_2().py_1().text_xs().text_color(style::faint()).child(text);
        let agents = switchable.then(|| {
            v_flex()
                .w(px(168.))
                .flex_none()
                .p_1()
                .border_r_1()
                .border_color(style::border())
                .child(heading("Agent"))
                .children(self.agents.iter().map(|a| {
                    let harness = a.harness;
                    h_flex()
                        .id(SharedString::from(format!("agent-{}", harness.key())))
                        .px_2()
                        .py_1()
                        .gap_2()
                        .items_center()
                        .rounded_md()
                        .text_sm()
                        .cursor_pointer()
                        .when(harness == chosen, |d| d.bg(style::panel_hover()))
                        .hover(|d| d.bg(style::panel_hover()))
                        .child(harness_badge(harness))
                        .child(div().flex_1().min_w_0().truncate().child(harness.label()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.request_agent(harness, cx);
                        }))
                }))
        });
        let model = self.option("model").cloned();
        let effort = self.option("thought_level").cloned();
        let options = v_flex()
            .w(px(280.))
            .min_w_0()
            .child(
                v_flex()
                    .id("picker-models")
                    .max_h(px(300.))
                    .overflow_y_scroll()
                    .p_1()
                    .child(heading("Model"))
                    .map(|d| match model {
                        Some(opt) => d.children(opt.options.iter().map(|v| {
                            let selected = v.value == opt.current;
                            let (id, value) = (opt.id.clone(), v.value.clone());
                            h_flex()
                                .id(SharedString::from(format!("model-{}", v.value)))
                                .px_2()
                                .py_1()
                                .gap_2()
                                .items_start()
                                .rounded_md()
                                .cursor_pointer()
                                .hover(|d| d.bg(style::panel_hover()))
                                .child(div().w(px(14.)).pt(px(5.)).when(selected, |d| d.child(crate::icons::ui("check", px(12.), style::text()))))
                                .child(
                                    v_flex().flex_1().min_w_0().child(div().text_sm().child(v.name.clone())).when_some(v.description.clone(), |d, desc| {
                                        d.child(div().text_xs().text_color(style::faint()).whitespace_normal().child(desc))
                                    }),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.set_config(id.clone(), value.clone(), cx);
                                }))
                        })),
                        // Sin conectar todavía no hay lista de modelos.
                        None => d.child(div().px_2().pb_1().text_xs().text_color(style::muted()).whitespace_normal().child(
                            if self.config.is_empty() { "Models show up once the agent connects." } else { "This agent picks its own model." },
                        )),
                    }),
            )
            .children(self.update_note(cx))
            .when_some(effort, |d, opt| {
                d.child(
                    v_flex().p_1().border_t_1().border_color(style::border()).child(heading("Effort")).child(
                        h_flex().px_1().pb_1().gap_1().flex_wrap().children(opt.options.iter().map(|v| {
                            let selected = v.value == opt.current;
                            let (id, value) = (opt.id.clone(), v.value.clone());
                            div()
                                .id(SharedString::from(format!("effort-{}", v.value)))
                                .px_2()
                                .py_0p5()
                                .rounded_md()
                                .border_1()
                                .text_xs()
                                .cursor_pointer()
                                .border_color(if selected { style::muted().into() } else { style::border() })
                                .text_color(if selected { style::text() } else { style::muted() })
                                .hover(|d| d.bg(style::panel_hover()))
                                .child(v.name.clone())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    // Se ajusta junto con el modelo: el menú sigue abierto.
                                    this.set_config(id.clone(), value.clone(), cx);
                                    this.open_config = Some(PICKER.into());
                                }))
                        })),
                    ),
                )
            });
        h_flex()
            .id("picker-menu")
            .occlude()
            .items_start()
            .shadow_lg()
            .rounded_lg()
            .border_1()
            .border_color(style::border())
            .bg(style::panel())
            .children(agents)
            .child(options)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.config_closed = this.open_config.take().map(|id| (id, Instant::now()));
                cx.notify();
            }))
            .into_any_element()
    }
}
