//! Lo que las sesiones hacen sin que el usuario esté encima: saber en qué carpeta y
//! rama trabaja cada una, y avisar a quien las abrió cuando terminan.

use super::*;
use crate::chat_view::{MentionTarget, Mentionable, as_quote, chat_token};

/// Respuesta de una sesión que se le pasa a quien la abrió.
const REPORT_CHARS: usize = 6_000;

impl ProjectView {
    // ── Lo que cada chat sabe del proyecto ─────────────────────────────

    /// Los chats de las sesiones.
    pub(super) fn all_chats(&self) -> Vec<Entity<ChatView>> {
        self.tabs
            .iter()
            .filter_map(|t| match &t.kind {
                TabKind::Chat { view, .. } => Some(view.clone()),
                _ => None,
            })
            .collect()
    }

    /// Chats de Claude guardados antes de que kuaky anotara a qué worktree se fue el
    /// agente: se lee una vez de su propio archivo, sin abrir la conversación.
    pub(super) fn find_workplaces(&self, cx: &mut Context<Self>) {
        let unknown: Vec<(Entity<ChatView>, String)> = self
            .all_chats()
            .into_iter()
            .filter_map(|view| {
                let v = view.read(cx);
                let session = v.launch.resume.clone().filter(|_| v.launch.harness == Harness::Claude && v.workdir == v.launch.cwd)?;
                Some((view, session))
            })
            .collect();
        if unknown.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let ids: Vec<String> = unknown.iter().map(|(_, id)| id.clone()).collect();
            let found = cx.background_executor().spawn(async move { ids.iter().map(|id| crate::agent_tasks::claude_folder(id)).collect::<Vec<_>>() }).await;
            this.update(cx, |this, cx| {
                for ((view, _), folder) in unknown.into_iter().zip(found) {
                    if let Some(folder) = folder {
                        view.update(cx, |v, _| v.seed_place(folder));
                    }
                }
                this.sync_chats(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Rama y lo que se puede mencionar con `@`.
    pub(super) fn sync_chats(&mut self, cx: &mut Context<Self>) {
        let mut taken: Vec<String> = Vec::new();
        let mut list: Vec<Mentionable> = Vec::new();
        for tab in &self.tabs {
            let TabKind::Chat { view, .. } = &tab.kind else { continue };
            let v = view.read(cx);
            // Sin mensajes ni título no hay nada que mencionar.
            let Some(title) = v.title.clone().or_else(|| v.first_prompt().map(|p| crate::lines::short(p, 60))) else { continue };
            let token = chat_token(&title, &taken);
            taken.push(token.clone());
            list.push(Mentionable { token, title, target: MentionTarget::Chat { uid: v.uid.clone(), harness: v.launch.harness, view: view.downgrade() } });
        }
        list.extend(self.open_prs().into_iter().map(|p| Mentionable {
            token: format!("#{}", p.number),
            title: p.title,
            target: MentionTarget::Pr { number: p.number, branch: p.head_ref_name, base: p.base_ref_name, url: p.url, body: p.body },
        }));
        let list = std::sync::Arc::new(list);
        let mut moved = false;
        for view in self.all_chats() {
            let workdir = view.read(cx).find_place(&self.git.worktrees);
            let place = self.branch_of(&workdir);
            view.update(cx, |v, cx| {
                v.mentionables = list.clone();
                if v.place != place || v.workdir != workdir {
                    moved |= v.workdir != workdir;
                    v.workdir = workdir;
                    v.place = place;
                    cx.notify();
                }
            });
        }
        if moved {
            // La lista y el PR de cada sesión salen de su carpeta.
            self.sync_session_prs(cx);
            self.persist(cx);
            cx.notify();
        }
    }

    /// Un chat nuevo para preguntar por una parte de la respuesta de `from`, sin interrumpirlo.
    pub(super) fn open_side_chat(&mut self, from: &Entity<ChatView>, quote: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_chats(cx);
        let (uid, harness, cwd, list) = {
            let v = from.read(cx);
            (v.uid.clone(), v.launch.harness, v.launch.cwd.clone(), v.mentionables.clone())
        };
        let source = list.iter().find(|m| matches!(&m.target, MentionTarget::Chat { uid: u, .. } if *u == uid)).cloned();
        let mention = source.as_ref().map(|m| format!("About @{}:\n\n", m.token)).unwrap_or_default();
        let opts = ChatOpts {
            line: self.lines.line_of(&uid).map(|l| l.id.clone()),
            cwd: Some(cwd),
            draft: Some(format!("{mention}{}\n\n", as_quote(quote))),
            role: Some("side".into()),
            ..Default::default()
        };
        if !self.open_chat_with(harness, opts, window, cx) {
            return;
        }
        if let (Some(TabKind::Chat { view, .. }), Some(m)) = (self.tabs.last().map(|t| &t.kind), source) {
            view.update(cx, |v, _| v.know_mention(m));
        }
    }

    /// Los cambios de la carpeta de una sesión: el panel si es la del proyecto, o su diff si es una copia.
    pub(super) fn open_session_changes(&mut self, cwd: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let copy = self.git.worktrees.iter().find(|w| !w.main && w.path == cwd).cloned();
        let (Some(wt), Some(repo)) = (copy, self.repo.clone()) else {
            self.show_section(SidePanel::Changes, cx);
            return;
        };
        let base = self.git.default_branch.clone().unwrap_or_else(|| "main".into());
        let title = format!("Worktree {}", wt.branch.clone().unwrap_or_default());
        self.open_diff(title, format!("worktree changes against {base}"), move || repo.diff_worktree_branch(&base, &wt), window, cx);
    }

    // ── Avisar a quien abrió la sesión ─────────────────────────────────

    /// `child` tiene un encargo de `parent`: al terminar su turno, `parent` recibe la respuesta.
    pub(super) fn expect_report(&mut self, child: &str, parent: &str) {
        self.reports.insert(child.to_string(), parent.to_string());
    }

    /// La sesión `child` terminó su turno (o falló, con `error`).
    pub(super) fn report_turn(&mut self, child: &str, error: Option<String>, cx: &mut Context<Self>) {
        if !self.reports.contains_key(child) {
            return;
        }
        let Some(view) = self.chat_view_of(child, cx) else { return };
        let (label, title, answer, busy) = {
            let v = view.read(cx);
            let title = v.title.clone().or_else(|| self.lines.line_of(child).map(|l| l.name.clone())).unwrap_or_default();
            // Todavía le queda algo por hacer: se avisa cuando acabe de verdad.
            (v.launch.label, title, v.last_answer(), v.queued() > 0 || v.waiting_for_limit())
        };
        if busy {
            return;
        }
        let Some(parent) = self.reports.remove(child).and_then(|p| self.chat_view_of(&p, cx)) else { return };
        let body = match (&error, answer) {
            (Some(e), _) => format!("It stopped with an error: {}", crate::lines::short(e, 400)),
            (None, Some(a)) => {
                let count = a.chars().count();
                let text: String = a.chars().skip(count.saturating_sub(REPORT_CHARS)).collect();
                format!("Its answer:\n\n{text}")
            }
            (None, None) => "It finished without writing an answer.".into(),
        };
        let text = format!(
            "The session you gave work to finished its turn: \"{title}\" ({label}, `{child}`). {body}\n\n\
             Check its result if your work depends on it, then tell the user where things stand."
        );
        parent.update(cx, |v, cx| v.report_from_session(text, cx));
    }
}
