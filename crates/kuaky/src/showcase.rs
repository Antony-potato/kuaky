//! Las escenas del README (`KUAKY_DEMO_README=chat|usage|map|pr|compare`).
//!
//! Solo abren lo que se ve; los datos los pone `script/capturas` (proyecto, agentes, `gh` y
//! consumo inventados), que es también quien las captura.

use super::*;
use crate::lines::{StationSource, StationState};

const OFFLINE: &str = "Edits made without connection disappear if the page reloads. Can you fix it?";
const PULL_REQUEST: &str = "The tests pass. Open a pull request";
const RECONNECT: &str = "Test what happens when the connection comes back";
const SAFARI: &str = "The checkout total is wrong on Safari";
const CACHE: &str = "Add a cache to the product search and test it";

/// Lo que tarda la app en leer el PATH y encontrar los agentes.
const AGENTS_READY: Duration = Duration::from_secs(2);
/// Lo que tardan los agentes de mentira en contestar.
const ANSWERED: Duration = Duration::from_secs(6);

impl ProjectView {
    pub(super) fn showcase(&mut self, scene: String, window: &mut Window, cx: &mut Context<Self>) {
        self.limits = crate::home::demo_limits();
        self.sync_usage(cx);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(AGENTS_READY).await;
            let line = this.update_in(cx, |this, window, cx| {
                if scene != "compare" {
                    return Some(this.showcase_sessions(if scene == "pr" { PULL_REQUEST } else { OFFLINE }, window, cx));
                }
                let claude = |id: &str, name: &str| (Harness::Claude, Some((id.to_string(), name.to_string())));
                let picked = vec![claude("opus", "Opus 5.6"), claude("sonnet", "Sonnet 5.6"), (Harness::Codex, None)];
                this.demo_compare_on(CACHE, picked, window, cx);
                None
            });
            cx.background_executor().timer(ANSWERED).await;
            let _ = this.update_in(cx, |this, window, cx| match (scene.as_str(), line.ok().flatten()) {
                ("map", Some(line)) => this.demo_board(line, 0.9, window, cx),
                ("pr", _) => {
                    this.open_pr(214, window, cx);
                    if let Some(TabKind::Pr(pr)) = this.tabs.last().map(|t| &t.kind) {
                        pr.update(cx, |pr, _| pr.demo_open_file("src/sync/replay.rs"));
                    }
                }
                ("compare", _) => {
                    let chats: Vec<_> = this.tabs.iter().filter_map(|t| if let TabKind::Chat { view, .. } = &t.kind { Some(view.clone()) } else { None }).collect();
                    for (chat, seconds) in chats.into_iter().zip([252, 98, 175]) {
                        chat.update(cx, |v, cx| v.demo_work_time(Duration::from_secs(seconds), cx));
                    }
                }
                _ => {}
            });
        })
        .detach();
    }

    /// Tres sesiones a la vez: la primera con el mensaje de la escena, otra trabaja y otra ya terminó.
    /// Devuelve el objetivo de la primera.
    fn showcase_sessions(&mut self, first: &str, window: &mut Window, cx: &mut Context<Self>) -> String {
        let search = self.lines.create("Faster search", LineKind::Feature, None, true);
        for (step, state) in [("Measure it", StationState::Done), ("Cache results", StationState::Done), ("Measure again", StationState::Pending)] {
            self.lines.add_station(&search, step, StationSource::Manual, None, state);
        }
        let tax = self.lines.create("Tax on receipts", LineKind::Task, None, true);
        for step in ["Read the tax", "Print it"] {
            self.lines.add_station(&tax, step, StationSource::Manual, None, StationState::Done);
        }
        self.lines.set_git(&tax, 1, false, Some((205, "Receipts show the tax".into())));
        self.lines.set_git(&tax, 0, true, None);
        let safari = self.lines.create("Safari checkout", LineKind::Bug, None, true);
        let main = self.lines.create("Sell offline", LineKind::Plan, None, true);
        let tests = self.lines.create("Reconnection", LineKind::Feature, Some(main.clone()), true);
        for (harness, line, title, text) in [
            (Harness::Claude, main.clone(), "Keep offline edits", first),
            (Harness::Codex, tests, "Reconnect tests", RECONNECT),
            (Harness::Claude, safari, "Safari checkout", SAFARI),
        ] {
            let at = self.tabs.len();
            let opts = ChatOpts { line: Some(line), title: Some(title.into()), background: at > 0, ..Default::default() };
            self.open_chat_with(harness, opts, window, cx);
            if let Some(TabKind::Chat { view, .. }) = self.tabs.get(at).map(|t| &t.kind) {
                view.update(cx, |v, cx| v.submit_text(text.into(), cx));
            }
        }
        main
    }
}
