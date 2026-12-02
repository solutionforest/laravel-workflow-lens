//! What retry, cancel and resume do, shared by the page and the bulk queue job: act, write the
//! audit entry, and queue the retried run.

use crate::source::{AuditEntry, Source};

/// Who asked, for the audit log.
pub(crate) struct Who<'a> {
    pub(crate) ip: &'a str,
    pub(crate) name: Option<&'a str>,
}

/// One action on one run.
pub(crate) struct Action<'a> {
    /// `retry`, `cancel` or `resume`.
    pub(crate) kind: &'a str,
    pub(crate) run_id: &'a str,
    /// A resume's token and JSON value.
    pub(crate) token: &'a str,
    pub(crate) value: &'a str,
    /// Added to the audit detail, such as the bulk operation it belongs to.
    pub(crate) context: Option<&'a str>,
}

pub(crate) struct Done {
    pub(crate) applied: bool,
    pub(crate) queued: bool,
    /// A follow-up that went wrong after the action itself happened.
    pub(crate) problem: Option<String>,
}

async fn apply(source: &dyn Source, action: &Action<'_>) -> Result<bool, String> {
    match action.kind {
        "cancel" => {
            source
                .cancel(action.run_id, "cancelled from workflow-lens")
                .await
        }
        "retry" => source.retry(action.run_id).await,
        "resume" => {
            let token = action.token.trim();
            let value = Some(action.value)
                .filter(|v| !v.trim().is_empty())
                .unwrap_or("null");
            if token.is_empty() {
                return Err("a token is required".into());
            }
            if serde_json::from_str::<serde_json::Value>(value).is_err() {
                return Err("the value must be valid JSON, e.g. true or \"approved\"".into());
            }
            source.resume(token, value).await
        }
        other => Err(format!("unknown action `{other}`")),
    }
}

/// Add an entry to the audit log.
pub(crate) async fn record(
    source: &dyn Source,
    run_id: &str,
    action: &str,
    detail: Option<String>,
    who: &Who<'_>,
) -> Result<(), String> {
    source
        .audit(AuditEntry {
            run_id: run_id.to_owned(),
            action: action.to_owned(),
            actor_ip: who.ip.to_owned(),
            actor: who.name.map(str::to_owned),
            detail,
        })
        .await
        .map_err(|e| format!("not written to the audit log: {e}"))
}

/// Run one action, remembering it. A retry deletes the failed step, so what it said is read first
/// and kept in the audit log.
pub(crate) async fn perform(
    source: &dyn Source,
    action: Action<'_>,
    who: &Who<'_>,
) -> Result<Done, String> {
    let detail = match action.kind {
        "retry" => source.run(action.run_id).await?.map(|(_, steps)| {
            steps
                .iter()
                .filter(|s| s.status == "failed")
                .map(|s| {
                    format!(
                        "step `{}` had failed after {} {}: {}",
                        s.name,
                        s.tries,
                        if s.tries == 1 { "try" } else { "tries" },
                        s.error.as_deref().unwrap_or("no error recorded")
                    )
                })
                .collect::<Vec<_>>()
                .join("; ")
        }),
        "resume" => Some(format!("token `{}`", action.token.trim())),
        _ => None,
    };
    let detail = match (detail, action.context) {
        (Some(detail), Some(context)) if !detail.is_empty() => Some(format!("{context}: {detail}")),
        (_, Some(context)) => Some(context.to_owned()),
        (detail, None) => detail,
    };
    let mut done = Done {
        applied: apply(source, &action).await?,
        queued: false,
        problem: None,
    };
    if done.applied {
        done.problem = record(source, action.run_id, action.kind, detail, who)
            .await
            .err();
        if action.kind == "retry" {
            match source.requeue(action.run_id).await {
                Ok(queued) => done.queued = queued,
                Err(e) => done.problem = Some(format!("could not queue it now: {e}")),
            }
        }
    }
    Ok(done)
}
