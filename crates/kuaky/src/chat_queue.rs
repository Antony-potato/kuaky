//! Mensajes en cola: se reordenan, sobreviven a cerrar kuaky, pueden entrar al
//! turno en curso sin detenerlo y esperan a que se renueve el límite del plan.

use super::*;
use std::path::Path;

/// Por qué la cola no sale sola todavía.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub(super) enum Hold {
    /// Quedó de la última vez que se abrió kuaky: espera a que el usuario la mande.
    Restored,
    /// Se acabó el límite del plan: sigue a esta hora (Unix), si `auto`.
    /// `until` en 0: aún no se sabe cuándo se renueva.
    Limit { until: i64, auto: bool },
}

/// Margen después de la hora de renovación, por si los relojes no coinciden.
const LIMIT_MARGIN: i64 = 60;
const CONTINUE: &str = "The usage limit has reset. Continue where you left off.";
/// Con esto empiezan los avisos de sesiones hijas: varios seguidos se juntan en un solo mensaje.
const REPORT: &str = "[From kuaky, not written by the user]";

#[derive(Serialize, Deserialize, Default, PartialEq, Clone)]
struct Saved {
    messages: Vec<SavedMessage>,
    #[serde(default)]
    hold: Option<Hold>,
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
struct SavedMessage {
    text: String,
    /// (tipo, base64)
    #[serde(default)]
    images: Vec<(String, String)>,
}

fn queue_path(uid: &str) -> Option<PathBuf> {
    let safe = !uid.is_empty() && uid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    safe.then(|| Some(dirs::config_dir()?.join("kuaky").join("queues").join(format!("{uid}.json"))))?
}

fn write(path: &Path, saved: &Saved) -> std::io::Result<()> {
    if saved.messages.is_empty() && saved.hold.is_none() {
        return match std::fs::remove_file(path) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
            _ => Ok(()),
        };
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string(saved)?)?;
    std::fs::rename(&tmp, path)
}

/// ¿Este texto dice que se acabó el límite del plan? Solo mensajes cortos: una
/// respuesta larga que habla de límites no cuenta.
fn says_limit(text: &str) -> bool {
    let t = text.to_lowercase();
    t.chars().count() < 400
        && ["usage limit", "hit your limit", "limit reached", "hit your session limit", "hit your weekly limit", "out of usage", "rate limit reached"]
            .iter()
            .any(|p| t.contains(p))
}

/// Cuándo vuelve a haber uso: lo que dijo el agente, o la ventana llena que más tarda.
fn limit_reset(rejected: Option<i64>, limits: Option<&AgentLimits>, now: i64) -> Option<i64> {
    rejected.filter(|t| *t > now).or_else(|| {
        limits?.windows().filter(|w| w.used_pct >= 99.).filter_map(|w| w.resets_at).map(|t| t.as_second()).filter(|t| *t > now).max()
    })
}

/// Mueve un elemento de lugar (soltar uno sobre otro).
fn shift<T>(list: &mut Vec<T>, from: usize, to: usize) {
    if from < list.len() && to < list.len() && from != to {
        let item = list.remove(from);
        list.insert(to, item);
    }
}

/// Fila que se arrastra para cambiar el orden.
#[derive(Clone)]
struct DraggedMessage {
    chat: EntityId,
    index: usize,
    text: SharedString,
}

impl Render for DraggedMessage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .max_w(px(360.))
            .truncate()
            .rounded_md()
            .border_1()
            .border_color(style::border())
            .bg(style::panel_hover())
            .text_xs()
            .text_color(style::text())
            .child(self.text.clone())
    }
}

impl ChatView {
    // ── Guardar ────────────────────────────────────────────────────────

    fn queue_to_save(&self) -> Saved {
        Saved {
            messages: self
                .queue
                .iter()
                .map(|q| SavedMessage { text: q.text.clone(), images: q.images.iter().map(|i| (i.mime.clone(), i.data.clone())).collect() })
                .collect(),
            // "Quedó de la última vez" se deduce al abrir: no hace falta guardarlo.
            hold: self.hold.filter(|h| *h != Hold::Restored),
        }
    }

    /// Se llama en cada cambio del chat: solo escribe si la cola cambió.
    pub(super) fn save_queue(&mut self) {
        use std::hash::{Hash as _, Hasher as _};
        let mut hasher = std::hash::DefaultHasher::new();
        for q in &self.queue {
            (&q.text, q.images.len()).hash(&mut hasher);
        }
        let mark = (hasher.finish(), self.hold);
        if self.queue_mark == Some(mark) {
            return;
        }
        // La primera vez, sin nada que guardar ni borrar.
        let first = self.queue_mark.replace(mark).is_none();
        if first && self.queue.is_empty() && self.hold.is_none() {
            return;
        }
        let Some(path) = queue_path(&self.uid) else { return };
        // Poca cosa y en orden: se escribe aquí mismo para no perderlo si kuaky se cierra.
        if let Err(err) = write(&path, &self.queue_to_save()) {
            tracing::warn!(%err, "no se pudo guardar la cola del chat");
        }
    }

    pub(super) fn restore_queue(&mut self, cx: &mut Context<Self>) {
        let Some(saved) = queue_path(&self.uid).and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str::<Saved>(&t).ok()) else {
            return;
        };
        use base64::Engine as _;
        self.queue = saved
            .messages
            .into_iter()
            .map(|m| Queued {
                text: m.text,
                images: m
                    .images
                    .into_iter()
                    .filter_map(|(mime, data)| {
                        let bytes = base64::engine::general_purpose::STANDARD.decode(data).ok()?;
                        Some(Attachment::new(ImageFormat::from_mime_type(&mime)?, bytes))
                    })
                    .collect(),
            })
            .collect();
        self.hold = saved.hold.or((!self.queue.is_empty()).then_some(Hold::Restored));
        if matches!(self.hold, Some(Hold::Limit { .. })) {
            self.watch_limit(cx);
        }
    }

    // ── Límite del plan ────────────────────────────────────────────────

    /// El turno terminó: si fue porque se acabó el límite, la cola espera a que se renueve.
    pub(super) fn check_limit(&mut self, error: Option<&str>, cx: &mut Context<Self>) {
        let rejected = self.limit_rejected.take();
        let hit = match error {
            Some(e) => says_limit(e),
            None => self.last_line().is_some_and(|t| says_limit(&t)),
        };
        if !hit {
            return;
        }
        let now = jiff::Timestamp::now().as_second();
        match limit_reset(rejected, self.limits.as_ref(), now) {
            Some(until) => self.wait_for_reset(until, cx),
            // Sin hora solo se confía en un error: el texto solo podría estar hablando de límites.
            None if error.is_some() => {
                self.hold = Some(Hold::Limit { until: 0, auto: false });
                self.load_limits(cx);
            }
            None => {}
        }
    }

    fn wait_for_reset(&mut self, until: i64, cx: &mut Context<Self>) {
        self.hold = Some(Hold::Limit { until, auto: !crate::state::get(cx).settings.no_auto_continue });
        self.watch_limit(cx);
    }

    /// Llegaron los límites del plan (Codex los da después del turno): si esperaba
    /// sin saber hasta cuándo, ya se sabe.
    pub(super) fn limits_arrived(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.hold, Some(Hold::Limit { until: 0, .. })) {
            return;
        }
        if let Some(until) = limit_reset(None, self.limits.as_ref(), jiff::Timestamp::now().as_second()) {
            self.wait_for_reset(until, cx);
        }
    }

    /// Lo último que escribió el agente en este turno: el aviso del límite llega
    /// al final, aunque antes haya trabajado un buen rato.
    fn last_line(&self) -> Option<String> {
        let text = self.turns.last()?.items.iter().rev().find_map(|i| if let Item::Agent(t) = i { Some(t) } else { None })?;
        text.lines().rev().find(|l| !l.trim().is_empty()).map(str::to_string)
    }

    /// ¿Está parado por el límite del plan?
    pub fn waiting_for_limit(&self) -> bool {
        matches!(self.hold, Some(Hold::Limit { .. }))
    }

    /// Revisa cada poco si ya pasó la hora (así también funciona si la computadora durmió).
    fn watch_limit(&mut self, cx: &mut Context<Self>) {
        self.limit_watch += 1;
        let watch = self.limit_watch;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(20)).await;
                let keep = this.update(cx, |this, cx| {
                    let Some(Hold::Limit { until, auto }) = this.hold.filter(|_| this.limit_watch == watch) else { return false };
                    if auto && jiff::Timestamp::now().as_second() >= until + LIMIT_MARGIN {
                        this.resume_queue(cx);
                        return false;
                    }
                    cx.notify();
                    true
                });
                if !keep.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Sigue: manda la cola o, si estaba vacía, pide continuar donde iba.
    fn resume_queue(&mut self, cx: &mut Context<Self>) {
        let was_limit = self.waiting_for_limit();
        self.hold = None;
        if self.queue.is_empty() && was_limit {
            self.queue.push(Queued { text: CONTINUE.into(), images: Vec::new() });
        }
        if matches!(self.status, ChatStatus::Ready | ChatStatus::Error(_) | ChatStatus::Exited) {
            self.run_next(cx);
        }
        cx.notify();
    }

    // ── Entrar al turno en curso ───────────────────────────────────────

    /// ¿El agente acepta correcciones sin detenerse?
    fn can_steer(&self) -> bool {
        self.status == ChatStatus::Running && self.client.as_ref().is_some_and(|c| c.capabilities.steering)
    }

    fn steer(&mut self, index: usize, cx: &mut Context<Self>) {
        let (Some(client), Some(session)) = (self.client.clone().filter(|_| index < self.queue.len()), self.session.clone()) else { return };
        let message = self.queue.remove(index);
        let blocks = self.prompt_blocks(&message.text, &message.images, cx);
        let conn = self.conn;
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { client.steer(&session, &blocks) }).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(true) if this.conn == conn => this.current_turn().items.push(Item::Steer(message.text)),
                    Ok(true) => {}
                    // El turno terminó justo antes: sale como un mensaje normal.
                    Ok(false) => {
                        this.queue.insert(0, message);
                        if this.status == ChatStatus::Ready {
                            this.run_next(cx);
                        }
                    }
                    Err(err) => {
                        this.queue.insert(0, message);
                        this.current_turn().items.push(Item::Notice(format!("Could not add the message to this turn: {err:#}. It is still in the queue.")));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    #[cfg(feature = "screenshot")]
    pub fn demo_steer(&mut self, cx: &mut Context<Self>) {
        self.steer(0, cx);
    }

    /// ⌘↵ mientras trabaja: lo escrito entra al turno en curso. `false` si no se puede.
    pub(super) fn steer_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let text = self.input.read(cx).value().trim().to_string();
        if !self.can_steer() || self.editing.is_some() || (text.is_empty() && self.attachments.is_empty()) {
            return false;
        }
        self.input.update(cx, |s, cx| s.set_value("", window, cx));
        self.suggestions.clear();
        let images = std::mem::take(&mut self.attachments);
        self.queue.push(Queued { text, images });
        self.steer(self.queue.len() - 1, cx);
        true
    }

    /// Aviso de una sesión que este agente abrió. Si ya hay uno en cola, se juntan.
    pub fn report_from_session(&mut self, text: String, cx: &mut Context<Self>) {
        if let Some(last) = self.queue.last_mut().filter(|q| q.text.starts_with(REPORT)) {
            last.text.push_str(&format!("\n\n---\n\n{text}"));
            cx.notify();
            return;
        }
        self.submit_text(format!("{REPORT} {text}"), cx);
    }

    // ── En pantalla ────────────────────────────────────────────────────

    pub(super) fn queue_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.queue.is_empty() && self.hold.is_none() {
            return None;
        }
        let steer = self.can_steer();
        let chat = cx.entity_id();
        let link = |id: (&'static str, usize), label: &'static str, tip: &'static str| {
            div()
                .id(id)
                .flex_none()
                .cursor_pointer()
                .hover(|d| d.text_color(style::text()))
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                .child(label)
        };
        let total = self.queue.len();
        Some(
            v_flex()
                .w_full()
                .max_w(px(Self::COLUMN))
                .mx_auto()
                .mb_1()
                .rounded_lg()
                .border_1()
                .border_color(style::border())
                .bg(style::panel())
                .overflow_hidden()
                .children(self.hold.map(|h| self.hold_row(h, cx)))
                .children(self.queue.iter().enumerate().map(|(i, q)| {
                    let text = crate::lines::short(&q.text, 300);
                    let shown = match q.images.len() {
                        0 => text,
                        n => format!("{text} [+{n} image{}]", if n == 1 { "" } else { "s" }),
                    };
                    let dragged = DraggedMessage { chat, index: i, text: shown.clone().into() };
                    h_flex()
                        .id(("queued", i))
                        .group(SharedString::from(format!("queued-{i}")))
                        .gap_2()
                        .px_2()
                        .py_1p5()
                        .items_center()
                        .text_xs()
                        .text_color(style::muted())
                        .when(i > 0 || self.hold.is_some(), |d| d.border_t_1().border_color(style::border()))
                        .when(total > 1, |d| {
                            d.cursor_grab()
                                .on_drag(dragged, |d, _, _, cx| cx.new(|_| d.clone()))
                                .drag_over::<DraggedMessage>(|d, _, _, _| d.bg(style::panel_hover()))
                                .on_drop(cx.listener(move |this, d: &DraggedMessage, _, cx| {
                                    if d.chat == cx.entity_id() {
                                        shift(&mut this.queue, d.index, i);
                                        cx.notify();
                                    }
                                }))
                        })
                        .child(crate::icons::ui(if total > 1 { "grip-vertical" } else { "clock" }, px(12.), style::faint()))
                        .child(div().flex_1().min_w_0().truncate().text_color(style::text()).child(shown))
                        .when(i > 0, |d| {
                            d.child(link(("queue-first", i), "First", "Send this one before the others").on_click(cx.listener(move |this, _, _, cx| {
                                shift(&mut this.queue, i, 0);
                                cx.notify();
                            })))
                        })
                        .when(steer, |d| {
                            d.child(
                                link(("queue-steer", i), "Steer", "Add it to the current turn without stopping the agent")
                                    .text_color(style::text())
                                    .on_click(cx.listener(move |this, _, _, cx| this.steer(i, cx))),
                            )
                        })
                        .child(link(("queue-now", i), "Send now", "Stops the current turn and sends it").on_click(cx.listener(move |this, _, _, cx| {
                            shift(&mut this.queue, i, 0);
                            this.hold = None;
                            // Sin turno en curso no hay nada que detener: sale ya.
                            match this.status {
                                ChatStatus::Ready | ChatStatus::Error(_) => this.run_next(cx),
                                _ => this.stop(cx),
                            }
                        })))
                        .child(link(("queue-edit", i), "Edit", "Take it back to the message box").on_click(cx.listener(move |this, _, window, cx| {
                            let q = this.queue.remove(i);
                            this.attachments.extend(q.images);
                            this.input.update(cx, |s, cx| s.set_value(q.text, window, cx));
                            cx.notify();
                        })))
                        .child(
                            div()
                                .id(("queue-drop", i))
                                .flex_none()
                                .cursor_pointer()
                                .tooltip(|window, cx| Tooltip::new("Remove").build(window, cx))
                                .child(crate::icons::ui("x", px(11.), style::faint()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.queue.remove(i);
                                    if this.queue.is_empty() && this.hold == Some(Hold::Restored) {
                                        this.hold = None;
                                    }
                                    cx.notify();
                                })),
                        )
                }))
                .into_any_element(),
        )
    }

    /// Por qué está parado, y qué se puede hacer.
    fn hold_row(&self, hold: Hold, cx: &mut Context<Self>) -> AnyElement {
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .flex_none()
                .px_2()
                .py_0p5()
                .rounded_md()
                .border_1()
                .border_color(style::border())
                .text_color(style::text())
                .cursor_pointer()
                .hover(|d| d.bg(style::panel_hover()))
                .child(label)
        };
        let row = |icon: &'static str, text: String| {
            h_flex()
                .px_2()
                .py_1p5()
                .gap_2()
                .items_center()
                .text_xs()
                .child(crate::icons::ui(icon, px(12.), style::warn()))
                .child(div().flex_1().min_w_0().whitespace_normal().child(text))
        };
        match hold {
            Hold::Restored => row("clock", "Not sent yet, from the last time kuaky was open.".into())
                .child(button("queue-resume", "Send").on_click(cx.listener(|this, _, _, cx| this.resume_queue(cx))))
                .into_any_element(),
            Hold::Limit { until: 0, .. } => row("hourglass", "Usage limit reached.".into())
                .child(button("limit-now", "Try now").on_click(cx.listener(|this, _, _, cx| this.resume_queue(cx))))
                .into_any_element(),
            Hold::Limit { until, auto } => {
                let at = jiff::Timestamp::from_second(until + LIMIT_MARGIN)
                    .map(|t| {
                        let (t, now) = (jiff::Zoned::new(t, jiff::tz::TimeZone::system()), jiff::Zoned::now());
                        t.strftime(if t.date() == now.date() { "%H:%M" } else { "%a %H:%M" }).to_string()
                    })
                    .unwrap_or_default();
                let text = if auto { format!("Usage limit reached. This chat continues at {at}.") } else { format!("Usage limit reached until {at}.") };
                row("hourglass", text)
                    .child(button("limit-now", "Try now").on_click(cx.listener(|this, _, _, cx| this.resume_queue(cx))))
                    .child(button("limit-auto", if auto { "Don't continue" } else { "Continue then" }).on_click(cx.listener(move |this, _, _, cx| {
                        this.hold = Some(Hold::Limit { until, auto: !auto });
                        cx.notify();
                    })))
                    .into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Hold, Saved, SavedMessage, limit_reset, says_limit, shift, write};
    use kuaky_usage::{Agent, AgentLimits, RateWindow};

    #[test]
    fn reorders() {
        let mut v = vec!["a", "b", "c"];
        shift(&mut v, 2, 0);
        assert_eq!(v, ["c", "a", "b"]);
        shift(&mut v, 0, 2);
        assert_eq!(v, ["a", "b", "c"]);
        shift(&mut v, 7, 0);
        assert_eq!(v, ["a", "b", "c"]);
    }

    #[test]
    fn recognizes_a_limit_message_but_not_talk_about_limits() {
        assert!(says_limit("You've hit your limit · resets 3pm"));
        assert!(says_limit("Claude AI usage limit reached|1700000000"));
        assert!(!says_limit("Done: the test passes."));
        assert!(!says_limit(&format!("I added a usage limit to the API. {}", "More detail. ".repeat(60))));
    }

    #[test]
    fn reset_time_comes_from_the_agent_or_the_full_window() {
        let at = |s: i64| jiff::Timestamp::from_second(s).ok();
        let limits = AgentLimits {
            agent: Agent::ClaudeCode,
            primary: Some(RateWindow::from_used("5h", 100., at(2_000))),
            secondary: Some(RateWindow::from_used("week", 40., at(9_000))),
            model_week: None,
            updated_at: None,
        };
        assert_eq!(limit_reset(Some(5_000), Some(&limits), 1_000), Some(5_000));
        assert_eq!(limit_reset(None, Some(&limits), 1_000), Some(2_000));
        // Si la hora ya pasó, no hay nada que esperar (y no entra en bucle).
        assert_eq!(limit_reset(Some(900), Some(&limits), 3_000), None);
    }

    #[test]
    fn an_empty_queue_leaves_no_file() {
        let path = std::env::temp_dir().join(format!("kuaky-queue-{}.json", std::process::id()));
        let saved = Saved { messages: vec![SavedMessage { text: "hola".into(), images: vec![] }], hold: Some(Hold::Limit { until: 5, auto: true }) };
        write(&path, &saved).unwrap();
        let back: Saved = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(back == saved);
        write(&path, &Saved::default()).unwrap();
        assert!(!path.exists());
        write(&path, &Saved::default()).unwrap();
    }
}
