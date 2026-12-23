//! Lo que se mira de un PR vigilado: pruebas, conflictos y comentarios.

use crate::{Repo, gh_in};
use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PrWatch {
    /// `OPEN`, `MERGED` o `CLOSED`.
    pub state: String,
    /// Commit al que corresponden las pruebas.
    pub head: String,
    pub author: String,
    pub conflicts: bool,
    pub approved: bool,
    /// Pruebas que fallaron: (nombre, enlace).
    pub failed: Vec<(String, String)>,
    pub pending: usize,
    pub passed: usize,
    pub comments: Vec<PrComment>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PrComment {
    pub id: String,
    pub author: String,
    /// Dueño, miembro o colaborador del repositorio.
    pub from_team: bool,
    pub body: String,
    /// Archivo y línea, si es un comentario sobre el código.
    pub place: Option<String>,
    /// `CHANGES_REQUESTED`, `APPROVED`… si es una revisión.
    pub review: Option<String>,
}

fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default()
}

fn team(association: &str) -> bool {
    matches!(association, "OWNER" | "MEMBER" | "COLLABORATOR")
}

/// `view`: `gh pr view --json …`; `inline`: comentarios sobre líneas del código (API de GitHub).
pub(crate) fn parse(view: &Value, inline: &Value) -> PrWatch {
    let mut out = PrWatch {
        state: text(view, "state"),
        head: text(view, "headRefOid"),
        author: view.pointer("/author/login").and_then(Value::as_str).unwrap_or_default().into(),
        conflicts: text(view, "mergeable") == "CONFLICTING" || text(view, "mergeStateStatus") == "DIRTY",
        approved: text(view, "reviewDecision") == "APPROVED",
        ..Default::default()
    };
    for check in list(view, "statusCheckRollup") {
        // GitHub Actions trae `conclusion`; los estados clásicos, `state`.
        let name = [text(check, "name"), text(check, "context")].into_iter().find(|n| !n.is_empty()).unwrap_or_default();
        let link = [text(check, "detailsUrl"), text(check, "targetUrl")].into_iter().find(|n| !n.is_empty()).unwrap_or_default();
        let result = [text(check, "conclusion"), text(check, "state")].into_iter().find(|n| !n.is_empty()).unwrap_or_default();
        match result.as_str() {
            "FAILURE" | "ERROR" | "TIMED_OUT" | "STARTUP_FAILURE" | "ACTION_REQUIRED" => out.failed.push((name, link)),
            "SUCCESS" | "NEUTRAL" | "SKIPPED" => out.passed += 1,
            "CANCELLED" | "STALE" => {}
            _ => out.pending += 1,
        }
    }
    let author = |v: &Value| v.pointer("/author/login").or_else(|| v.pointer("/user/login")).and_then(Value::as_str).unwrap_or_default().to_string();
    for c in list(view, "comments") {
        out.comments.push(PrComment {
            id: text(c, "id"),
            author: author(c),
            from_team: team(&text(c, "authorAssociation")),
            body: text(c, "body"),
            place: None,
            review: None,
        });
    }
    for r in list(view, "reviews") {
        let state = text(r, "state");
        // Una revisión sin texto solo importa si pide cambios (sus comentarios llegan aparte).
        if text(r, "body").trim().is_empty() && state != "CHANGES_REQUESTED" {
            continue;
        }
        out.comments.push(PrComment {
            id: text(r, "id"),
            author: author(r),
            from_team: team(&text(r, "authorAssociation")),
            body: text(r, "body"),
            place: None,
            review: Some(state),
        });
    }
    for c in inline.as_array().map(Vec::as_slice).unwrap_or_default() {
        let line = c.get("line").or_else(|| c.get("original_line")).and_then(Value::as_u64);
        let path = text(c, "path");
        out.comments.push(PrComment {
            id: c.get("id").map(|i| format!("line-{i}")).unwrap_or_default(),
            author: author(c),
            from_team: team(&text(c, "author_association")),
            body: text(c, "body"),
            place: Some(line.map(|l| format!("{path}:{l}")).unwrap_or(path)),
            review: None,
        });
    }
    out
}

impl Repo {
    /// Cómo va un PR ahora mismo.
    pub fn pr_watch(&self, number: u64) -> anyhow::Result<PrWatch> {
        let fields = "state,headRefOid,author,mergeable,mergeStateStatus,reviewDecision,statusCheckRollup,comments,reviews";
        let view: Value = serde_json::from_str(&gh_in(self.root(), &["pr", "view", &number.to_string(), "--json", fields])?)?;
        let inline = gh_in(self.root(), &["api", &format!("repos/{{owner}}/{{repo}}/pulls/{number}/comments?per_page=100&sort=created&direction=desc")])?;
        Ok(parse(&view, &serde_json::from_str(&inline)?))
    }
}

#[cfg(test)]
mod tests {
    use super::parse;
    use serde_json::json;

    #[test]
    fn reads_checks_reviews_and_comments() {
        let view = json!({
            "state": "OPEN", "headRefOid": "abc", "author": {"login": "ana"}, "mergeable": "MERGEABLE", "mergeStateStatus": "UNSTABLE",
            "reviewDecision": "CHANGES_REQUESTED",
            "statusCheckRollup": [
                {"__typename": "CheckRun", "name": "test", "status": "COMPLETED", "conclusion": "FAILURE", "detailsUrl": "https://x/1"},
                {"__typename": "CheckRun", "name": "lint", "status": "COMPLETED", "conclusion": "SUCCESS"},
                {"__typename": "CheckRun", "name": "build", "status": "IN_PROGRESS", "conclusion": ""},
                {"__typename": "StatusContext", "context": "deploy", "state": "ERROR", "targetUrl": "https://x/2"}
            ],
            "comments": [{"id": "c1", "author": {"login": "leo"}, "authorAssociation": "MEMBER", "body": "nice"}],
            "reviews": [
                {"id": "r1", "author": {"login": "leo"}, "authorAssociation": "MEMBER", "body": "", "state": "COMMENTED"},
                {"id": "r2", "author": {"login": "leo"}, "authorAssociation": "MEMBER", "body": "", "state": "CHANGES_REQUESTED"}
            ]
        });
        let inline = json!([{"id": 9, "user": {"login": "eva"}, "author_association": "NONE", "body": "rename", "path": "a.rs", "line": 4}]);
        let w = parse(&view, &inline);
        assert_eq!(w.failed, [("test".to_string(), "https://x/1".to_string()), ("deploy".into(), "https://x/2".into())]);
        assert_eq!((w.passed, w.pending, w.conflicts, w.approved), (1, 1, false, false));
        let ids: Vec<&str> = w.comments.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["c1", "r2", "line-9"]);
        assert_eq!(w.comments[2].place.as_deref(), Some("a.rs:4"));
        assert!(!w.comments[2].from_team);
    }
}
