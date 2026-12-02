//! Groups failed runs by where and why they failed. Pure.

use serde::Serialize;

use crate::source::Failure;

#[derive(Debug, Serialize)]
pub struct Group {
    /// Stable ID for URLs, derived from the workflow, step and error.
    pub key: String,
    pub workflow: String,
    pub step: Option<String>,
    pub error: String,
    pub count: usize,
    pub first: Option<String>,
    pub latest: Option<String>,
    #[serde(skip)]
    pub runs: Vec<Failure>,
}

/// Largest groups first, then the most recently failed.
pub fn group(failures: Vec<Failure>) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for failure in failures {
        let error = failure
            .error
            .clone()
            .or_else(|| failure.run.error.clone())
            .unwrap_or_default();
        let key = key(&failure.run.workflow, failure.step.as_deref(), &error);
        let at = failure.run.finished_at.clone();
        let index = match groups.iter().position(|g| g.key == key) {
            Some(index) => index,
            None => {
                groups.push(Group {
                    key,
                    workflow: failure.run.workflow.clone(),
                    step: failure.step.clone(),
                    error,
                    count: 0,
                    first: at.clone(),
                    latest: at.clone(),
                    runs: Vec::new(),
                });
                groups.len() - 1
            }
        };
        let group = &mut groups[index];
        group.count += 1;
        // RFC 3339 UTC text from one formatter: compare as instants to ignore fraction width.
        let instant =
            |t: &Option<String>| t.as_deref().and_then(|t| t.parse::<jiff::Timestamp>().ok());
        if instant(&at) > instant(&group.latest) {
            group.latest = at.clone();
        }
        if at.is_some() && instant(&at) < instant(&group.first) {
            group.first = at;
        }
        group.runs.push(failure);
    }
    groups.sort_by(|a, b| (b.count, &b.latest, &a.key).cmp(&(a.count, &a.latest, &b.key)));
    groups
}

/// FNV-1a: stable across builds, unlike the standard hasher.
fn key(workflow: &str, step: Option<&str>, error: &str) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in [workflow, step.unwrap_or(""), error].join("\u{0}").bytes() {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::RunRow;

    fn failure(id: &str, workflow: &str, step: &str, error: &str, minute: u8) -> Failure {
        Failure {
            run: RunRow {
                id: id.into(),
                workflow: workflow.into(),
                status: "failed".into(),
                error: Some("run error".into()),
                wake_at: None,
                created_at: "2026-12-02T03:00:00Z".into(),
                finished_at: Some(format!("2026-12-02T03:{minute:02}:00Z")),
                waiting_for: vec![],
            },
            step: Some(step.into()),
            error: Some(error.into()),
        }
    }

    #[test]
    fn same_place_and_reason_form_one_group() {
        let groups = group(vec![
            failure("a", "order", "charge", "declined", 5),
            failure("b", "order", "charge", "declined", 1),
            failure("c", "order", "charge", "timeout", 9),
            failure("d", "email", "charge", "declined", 2),
        ]);
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].count, 2);
        assert_eq!(groups[0].first.as_deref(), Some("2026-12-02T03:01:00Z"));
        assert_eq!(groups[0].latest.as_deref(), Some("2026-12-02T03:05:00Z"));
        // Equal sizes: the most recent failure first.
        assert_eq!(groups[1].error, "timeout");
        assert_eq!(groups[0].key.len(), 16);
    }
}
