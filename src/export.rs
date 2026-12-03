//! Run history as CSV or JSON. Pure.

use std::fmt::Write as _;

use serde_json::json;

use crate::source::HistoryRow;

/// Most runs one export holds, newest first.
pub const LIMIT: usize = 50_000;

const HEADER: &str = "id,workflow,status,created_at,finished_at,archived,error";

/// RFC 4180 CSV. Cells a spreadsheet would run as a formula are prefixed with `'`.
#[must_use]
pub fn csv(rows: &[HistoryRow]) -> String {
    let mut out = format!("{HEADER}\r\n");
    for row in rows {
        let run = &row.run;
        let cells = [
            run.id.as_str(),
            &run.workflow,
            &run.status,
            &run.created_at,
            run.finished_at.as_deref().unwrap_or(""),
            if row.archived_steps.is_some() {
                "yes"
            } else {
                "no"
            },
            run.error.as_deref().unwrap_or(""),
        ];
        let line: Vec<String> = cells.into_iter().map(cell).collect();
        let _ = write!(out, "{}\r\n", line.join(","));
    }
    out
}

fn cell(text: &str) -> String {
    // Spreadsheets evaluate a cell starting with these, quoted or not, which would let a workflow's
    // error message run a formula on the machine of whoever opens the file.
    let risky = text
        .trim_start_matches(' ')
        .starts_with(['=', '+', '-', '@', '\t', '\r', '\n']);
    let guard = if risky { "'" } else { "" };
    format!("\"{guard}{}\"", text.replace('"', "\"\""))
}

/// `{"truncated": bool, "runs": [...]}`.
#[must_use]
pub fn json(rows: &[HistoryRow], truncated: bool) -> String {
    let runs: Vec<_> = rows
        .iter()
        .map(|row| {
            let run = &row.run;
            json!({
                "id": run.id,
                "workflow": run.workflow,
                "status": run.status,
                "created_at": run.created_at,
                "finished_at": run.finished_at,
                "archived": row.archived_steps.is_some(),
                "error": run.error,
            })
        })
        .collect();
    json!({ "truncated": truncated, "runs": runs }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::RunRow;

    fn row(workflow: &str, error: &str) -> HistoryRow {
        HistoryRow {
            run: RunRow {
                id: "1".into(),
                workflow: workflow.into(),
                status: "failed".into(),
                error: Some(error.into()),
                wake_at: None,
                created_at: "2026-12-02T00:00:00Z".into(),
                finished_at: None,
                waiting_for: vec![],
            },
            archived_steps: Some(2),
        }
    }

    #[test]
    fn quoting_and_formula_guard() {
        let text = csv(&[row("a,b", "said \"no\"\nthen left")]);
        assert!(text.starts_with("id,workflow,"));
        assert!(text.contains("\"a,b\""), "{text}");
        assert!(text.contains("\"said \"\"no\"\"\nthen left\""), "{text}");
        for formula in [
            "=1+1",
            "+1",
            "-1",
            "@SUM(A1)",
            "  =HYPERLINK(\"x\")",
            "\t=1",
            "\n=1",
        ] {
            let text = csv(&[row("w", formula)]);
            assert!(text.contains("\"'"), "{formula:?}: {text}");
        }
        assert!(!csv(&[row("w", "a=b")]).contains("\"'"));
    }

    #[test]
    fn json_says_when_it_is_cut() {
        let value: serde_json::Value =
            serde_json::from_str(&json(&[row("w", "e")], true)).expect("json");
        assert_eq!(value["truncated"], true);
        assert_eq!(value["runs"][0]["archived"], true);
        assert!(value["runs"][0]["finished_at"].is_null());
    }
}
