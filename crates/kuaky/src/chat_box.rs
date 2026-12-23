//! La caja de escribir y la fila de abajo.
//!
//! La caja solo tiene el texto, «+» y enviar. Debajo: a la izquierda dónde trabaja
//! el chat (carpeta, copia y rama); a la derecha con qué (modo, agente y modelo,
//! detalle, contexto y uso).

use super::*;

impl ChatView {
    pub(super) fn message_box(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let running = self.status == ChatStatus::Running;
        let has_text = !self.input.read(cx).value().trim().is_empty() || !self.attachments.is_empty();
        let weak = cx.entity().downgrade();
        let textarea = Textarea::new(&self.input).appearance(false).on_paste(move |item, _, cx| {
            let images: Vec<(ImageFormat, Vec<u8>)> = item
                .entries()
                .iter()
                .filter_map(|e| match e {
                    ClipboardEntry::Image(img) => Some((img.format, img.bytes.clone())),
                    _ => None,
                })
                .collect();
            if images.is_empty() {
                return false;
            }
            let _ = weak.update(cx, |this, cx| this.add_images(images, cx));
            true
        });
        v_flex()
            .w_full()
            .max_w(px(Self::COLUMN))
            .mx_auto()
            .rounded_xl()
            .border_1()
            .border_color(style::border())
            .bg(style::panel())
            .when(!self.attachments.is_empty(), |d| {
                d.child(h_flex().px_3().pt_3().gap_2().flex_wrap().children(self.attachments.iter().enumerate().map(|(i, a)| {
                    div()
                        .relative()
                        .child(img_el(a.image.clone()).h(px(56.)).max_w(px(96.)).rounded_md())
                        .child(
                            div()
                                .id(("drop-image", i))
                                .absolute()
                                .top(px(-6.))
                                .right(px(-6.))
                                .p_0p5()
                                .rounded_full()
                                .bg(style::panel_hover())
                                .border_1()
                                .border_color(style::border())
                                .cursor_pointer()
                                .child(crate::icons::ui("x", px(10.), style::muted()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.attachments.remove(i);
                                    cx.notify();
                                })),
                        )
                })))
            })
            .child(div().px_2().pt_2().min_h(px(44.)).child(textarea))
            .child(
                h_flex()
                    .px_2()
                    .pb_2()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id("attach-image")
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_lg()
                            .cursor_pointer()
                            .hover(|d| d.bg(style::panel_hover()))
                            .tooltip(|window, cx| Tooltip::new(format!("Attach images (or paste with {PASTE_KEY})")).build(window, cx))
                            .child(crate::icons::ui("plus", px(16.), style::muted()))
                            .on_click(cx.listener(|this, _, window, cx| this.pick_images(window, cx))),
                    )
                    .child(self.send_button(running, has_text, cx)),
            )
    }

    fn send_button(&self, running: bool, has_text: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let button = div().id("chat-send").size(px(28.)).flex().items_center().justify_center().rounded_lg().cursor_pointer();
        if running && !has_text {
            return button
                .bg(style::text())
                .tooltip(|window, cx| Tooltip::new("Stop (Esc)").build(window, cx))
                .child(div().size(px(9.)).rounded_sm().bg(style::bg()))
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx)));
        }
        let tip = if running { "Queue message (sent when the agent finishes)" } else { "Send (Enter)" };
        button
            .bg(if has_text { style::accent() } else { style::panel_hover() })
            .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
            .child(crate::icons::ui("arrow-up", px(16.), if has_text { style::on_accent() } else { style::faint() }))
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
    }

    pub(super) fn box_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .w_full()
            .max_w(px(Self::COLUMN))
            .mx_auto()
            .px_2()
            .gap_x_3()
            .flex_wrap()
            .items_center()
            .text_xs()
            .text_color(style::muted())
            .child(
                h_flex()
                    .ml_auto()
                    .max_w_full()
                    .h(px(24.))
                    .gap_0p5()
                    .items_center()
                    .children(self.config_controls(cx))
                    .children(self.picker(cx))
                    .child(self.detail_button(cx))
                    .children(self.meters(cx)),
            )
    }

    /// Cuánto se enseña de lo que hace el agente.
    fn detail_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tip: SharedString = format!("Detail: {} (Normal → Thinking → Verbose)", self.detail.label()).into();
        let icon = match self.detail {
            Detail::Normal => "eye-off",
            Detail::Thinking => "eye",
            Detail::Verbose => "scan-eye",
        };
        div()
            .id("detail-level")
            .flex_none()
            .p_1()
            .rounded_md()
            .cursor_pointer()
            .hover(|d| d.bg(style::panel_hover()))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(crate::icons::ui(icon, px(13.), if self.detail == Detail::Normal { style::faint() } else { style::text() }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.detail = this.detail.next();
                cx.notify();
            }))
    }

    /// Selectores del agente (modo y demás): listas y on/off.
    fn config_controls(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let order = |c: &str| match c {
            "mode" => 0,
            _ => 1,
        };
        let mut config: Vec<&ConfigOption> = self.config.iter().filter(|o| !o.options.is_empty() && !chat_picker::in_picker(&o.category)).collect();
        config.sort_by_key(|o| order(&o.category));
        config
            .into_iter()
            .take(5)
            .map(|opt| {
                let id = opt.id.clone();
                let name: SharedString = opt.name.clone().into();
                // Opción de dos valores tipo on/off → interruptor.
                let toggle = (opt.options.len() == 2).then(|| {
                    let on = opt.options.iter().find(|v| matches!(v.value.to_lowercase().as_str(), "on" | "true" | "enabled" | "yes"))?;
                    let off = opt.options.iter().find(|v| v.value != on.value)?;
                    Some((on.value.clone(), off.value.clone()))
                });
                if let Some(Some((on, off))) = toggle {
                    let is_on = opt.current == on;
                    let next = if is_on { off } else { on };
                    return h_flex()
                        .id(SharedString::from(format!("cfg-{}", opt.id)))
                        .gap_1p5()
                        .px_1p5()
                        .py_0p5()
                        .items_center()
                        .rounded_md()
                        .text_xs()
                        .text_color(style::muted())
                        .cursor_pointer()
                        .hover(|d| d.bg(style::panel_hover()))
                        .child(opt.name.clone())
                        .child(
                            div()
                                .w(px(24.))
                                .h(px(14.))
                                .p(px(2.))
                                .rounded_full()
                                .bg(if is_on { style::accent().into() } else { style::border() })
                                .child(div().size(px(10.)).rounded_full().bg(style::text()).when(is_on, |d| d.ml(px(10.)))),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.set_config(id.clone(), next.clone(), cx)))
                        .into_any_element();
                }
                let value = opt.options.iter().find(|v| v.value == opt.current).map(|v| v.name.clone()).unwrap_or_else(|| opt.current.clone());
                let open = self.open_config.as_deref() == Some(opt.id.as_str());
                let menu = open.then(|| {
                    let id = opt.id.clone();
                    motion::body(cx, move |this, cx| this.config_menu(&id, cx))
                });
                h_flex()
                    .id(SharedString::from(format!("cfg-{}", opt.id)))
                    .relative()
                    .gap_0p5()
                    .px_1p5()
                    .py_0p5()
                    .items_center()
                    .rounded_md()
                    .text_xs()
                    .text_color(if open { style::text() } else { style::muted() })
                    .when(open, |d| d.bg(style::panel_hover()))
                    .cursor_pointer()
                    .hover(|d| d.bg(style::panel_hover()))
                    .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
                    .child(value)
                    .child(crate::icons::ui("chevron-down", px(11.), style::faint()))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_menu(&id, cx)))
                    // La lista sale encima de su botón, flotando sobre el chat.
                    .child(Menu::new("config-popup", div().bottom_full().right_0().mb_1(), menu).up())
                    .into_any_element()
            })
            .collect()
    }
}
