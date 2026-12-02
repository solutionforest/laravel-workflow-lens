//! Groups failed runs by where and why they failed. Pure.

use serde::Serialize;

use crate::source::Failure;

/// Failed runs that failed in the same place for the same reason.
#[derive(Debug, Serialize)]
pub struct Group {
    /// Stable ID for URLs, derived from the workflow, step and error.
    pub key: String,
    /// The workflow's name.
    pub workflow: String,
    /// The step the runs failed at, when one is recorded.
    pub step: Option<String>,
    /// The first run's error. Runs whose errors differ only in IDs or numbers share a group.
    pub error: String,
    /// How many runs are in the group.
    pub count: usize,
    /// When the earliest run in the group failed (RFC 3339, UTC).
    pub first: Option<String>,
    /// When the latest run in the group failed (RFC 3339, UTC).
    pub latest: Option<String>,
    /// Which code versions the runs failed on, most common first; empty when not recorded.
    pub versions: String,
    /// The group's runs, newest first.
    #[serde(skip)]
    pub runs: Vec<Failure>,
}

/// Largest groups first, then the most recently failed.
#[must_use]
pub fn group(failures: Vec<Failure>) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for failure in failures {
        let error = failure
            .error
            .clone()
            .or_else(|| failure.run.error.clone())
            .unwrap_or_default();
        let key = key(
            &failure.run.workflow,
            failure.step.as_deref(),
            &shape(&error),
        );
        let at = failure.run.finished_at.clone();
        let index = if let Some(index) = groups.iter().position(|g| g.key == key) {
            index
        } else {
            groups.push(Group {
                key,
                workflow: failure.run.workflow.clone(),
                step: failure.step.clone(),
                error,
                count: 0,
                first: at.clone(),
                latest: at.clone(),
                versions: String::new(),
                runs: Vec::new(),
            });
            groups.len() - 1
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

/// The error with its IDs and numbers blanked, so "order 17 declined" and "order 18 declined"
/// (or two runs' UUIDs) group together. The group still shows the first run's full error.
fn shape(error: &str) -> String {
    let mut out = String::with_capacity(error.len());
    let mut chars = error.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_hexdigit() {
            // A run of hex digits and dashes (UUIDs, hashes) or plain digits counts as one ID
            // when it holds a digit; otherwise it is an ordinary word like "face" or "add".
            let mut token = c.to_string();
            while let Some(&n) = chars.peek() {
                if n.is_ascii_hexdigit() || n == '-' {
                    token.push(n);
                    chars.next();
                } else {
                    break;
                }
            }
            let word_char = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
            let starts_word = word_char(out.chars().last());
            if token.chars().any(|c| c.is_ascii_digit())
                && !starts_word
                && !word_char(chars.peek().copied())
            {
                out.push('#');
            } else {
                out.push_str(&token);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Fill each group's `versions` from the recorded version of each run, such as `a1b2 ×3, 9f0e ×1`.
pub fn tally_versions(groups: &mut [Group], versions: &std::collections::BTreeMap<String, String>) {
    for group in groups {
        let mut counts = std::collections::BTreeMap::<&str, usize>::new();
        for failure in &group.runs {
            if let Some(version) = versions.get(&failure.run.id) {
                *counts.entry(version).or_default() += 1;
            }
        }
        let mut counts: Vec<(&str, usize)> = counts.into_iter().collect();
        counts.sort_by(|a, b| (b.1, a.0).cmp(&(a.1, b.0)));
        group.versions = counts
            .iter()
            .map(|(version, count)| format!("{version} ×{count}"))
            .collect::<Vec<_>>()
            .join(", ");
    }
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
    fn versions_are_tallied_most_common_first_and_unknown_runs_are_skipped() {
        let mut groups = group(
            ["a", "b", "c", "d"]
                .iter()
                .map(|id| failure(id, "order", "charge", "declined", 1))
                .collect(),
        );
        let versions = [("a", "v2"), ("b", "v1"), ("c", "v2")]
            .into_iter()
            .map(|(id, v)| (id.to_owned(), v.to_owned()))
            .collect();
        tally_versions(&mut groups, &versions);
        assert_eq!(groups[0].versions, "v2 ×2, v1 ×1");
        tally_versions(&mut groups, &std::collections::BTreeMap::new());
        assert_eq!(groups[0].versions, "");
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

    #[test]
    fn ids_and_numbers_in_errors_do_not_split_a_group() {
        let groups = group(vec![
            failure(
                "a",
                "expense",
                "approve",
                "token `expense.7.approve` owned by run `01a23629-6546-71f4-80df-48531583d137`",
                1,
            ),
            failure(
                "b",
                "expense",
                "approve",
                "token `expense.8.approve` owned by run `01a23629-6548-7ffb-8473-5fd738ee93e1`",
                2,
            ),
            failure("c", "expense", "approve", "card declined", 3),
        ]);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].count, 2);
        // Ordinary words made of hex letters stay as they are.
        assert_eq!(shape("bad face at step 3"), "bad face at step #");
        assert_eq!(shape("user_42 failed"), "user_42 failed");
    }
}
