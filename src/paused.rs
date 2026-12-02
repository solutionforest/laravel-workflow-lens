//! Sorts the entries that runs are stopped on into the Paused board's tabs. Pure: the caller
//! supplies `now`.

use jiff::Timestamp;
use serde::Serialize;

use crate::source::PausedEntry;
use crate::timeline::{human, millis};

/// A wake time this far in the past means nothing is advancing the run.
pub const GRACE_SECONDS: i64 = 60;

/// One entry a paused run is stopped on.
#[derive(Debug, Serialize)]
pub struct Row {
    /// The run's ID.
    pub run_id: String,
    /// The run's workflow.
    pub workflow: String,
    /// The sleep, wait or step name.
    pub name: String,
    /// The token to resume, for waits.
    pub token: Option<String>,
    /// Attempts so far, for a step waiting to retry.
    pub tries: u32,
    /// The last attempt's error, for a step waiting to retry.
    pub error: Option<String>,
    /// How long ago the run reached this entry.
    pub since: String,
    /// `in 2d 3h` or `3m 05s late`; `None` for a wait without a timeout.
    pub due: Option<String>,
    /// The due time (RFC 3339, UTC).
    pub due_at: Option<String>,
    /// Due more than [`GRACE_SECONDS`] ago and still not advanced.
    pub overdue: bool,
}

/// The Paused board's three tabs.
#[derive(Debug, Default, Serialize)]
pub struct Board {
    /// Soonest wake first.
    pub sleeping: Vec<Row>,
    /// Longest waiting first.
    pub waiting: Vec<Row>,
    /// Soonest retry first.
    pub backoff: Vec<Row>,
}

/// Sort paused entries into the board's tabs, each in its own order.
#[must_use]
pub fn board(entries: Vec<PausedEntry>, now: Timestamp) -> Board {
    let mut board = Board::default();
    let mut sleeping = Vec::new();
    let mut waiting = Vec::new();
    let mut backoff = Vec::new();
    for PausedEntry { run, step } in entries {
        let parse = |t: &Option<String>| t.as_deref().and_then(|t| t.parse::<Timestamp>().ok());
        let started = parse(&step.started_at).unwrap_or(now);
        let wake = parse(&step.wake_at);
        let late = wake.map(|wake| millis(now - wake));
        let is_wait = matches!(step.kind.as_str(), "wait" | "inbox");
        let row = Row {
            run_id: run.id,
            workflow: run.workflow,
            token: is_wait.then(|| token(&step.kind, &step.name)),
            name: step.name,
            tries: step.tries,
            error: step.error,
            since: human(millis(now - started)),
            due: late.map(|late| {
                if late > 0 {
                    format!("{} late", human(late))
                } else {
                    format!("in {}", human(-late))
                }
            }),
            due_at: step.wake_at,
            overdue: late.is_some_and(|late| late > GRACE_SECONDS * 1000),
        };
        match step.kind.as_str() {
            "sleep" => sleeping.push((wake, row)),
            "wait" | "inbox" => waiting.push((Some(started), row)),
            // A step without a wake time is not backing off.
            _ if wake.is_some() => backoff.push((wake, row)),
            _ => {}
        }
    }
    for (from, to) in [
        (sleeping, &mut board.sleeping),
        (waiting, &mut board.waiting),
        (backoff, &mut board.backoff),
    ] {
        let mut from = from;
        from.sort_by(|(a_at, a), (b_at, b)| {
            (a_at.is_none(), *a_at, &a.run_id, &a.name).cmp(&(
                b_at.is_none(),
                *b_at,
                &b.run_id,
                &b.name,
            ))
        });
        to.extend(from.into_iter().map(|(_, row)| row));
    }
    board
}

/// An inbox entry is named `<token> #<number>`.
fn token(kind: &str, name: &str) -> String {
    match name.rsplit_once(" #") {
        Some((token, _)) if kind == "inbox" => token.to_owned(),
        _ => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{RunRow, StepRow};

    fn at(second: i64) -> String {
        Timestamp::from_second(1_800_000_000 + second)
            .unwrap()
            .to_string()
    }

    fn entry(id: &str, kind: &str, name: &str, from: i64, wake: Option<i64>) -> PausedEntry {
        PausedEntry {
            run: RunRow {
                id: id.into(),
                workflow: "w".into(),
                status: "waiting".into(),
                error: None,
                wake_at: None,
                created_at: at(0),
                finished_at: None,
                waiting_for: vec![],
            },
            step: StepRow {
                kind: kind.into(),
                name: name.into(),
                status: "pending".into(),
                tries: 1,
                output: None,
                error: None,
                wake_at: wake.map(at),
                started_at: Some(at(from)),
                finished_at: None,
                timed_out: false,
            },
        }
    }

    #[test]
    fn entries_land_in_their_tab_in_order() {
        let board = board(
            vec![
                entry("late", "sleep", "sleep 1", 0, Some(500)),
                entry("soon", "sleep", "sleep 1", 0, Some(300)),
                entry("new", "wait", "b", 90, None),
                entry("old", "inbox", "votes #2", 10, Some(700)),
                entry("retry", "step", "charge", 0, Some(160)),
                entry("busy", "step", "charge", 0, None),
            ],
            at(100).parse().unwrap(),
        );
        let ids = |rows: &[Row]| rows.iter().map(|r| r.run_id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&board.sleeping), ["soon", "late"]);
        assert_eq!(ids(&board.waiting), ["old", "new"]);
        assert_eq!(ids(&board.backoff), ["retry"]);
        assert_eq!(board.waiting[0].token.as_deref(), Some("votes"));
        assert_eq!(board.waiting[1].due, None);
        assert_eq!(board.backoff[0].due.as_deref(), Some("in 1m 00s"));
    }

    #[test]
    fn overdue_only_after_the_grace_period() {
        let board = board(
            vec![
                entry("just", "sleep", "s", 0, Some(70)),
                entry("long", "sleep", "s", 0, Some(10)),
            ],
            at(100).parse().unwrap(),
        );
        assert!(board.sleeping[0].overdue && !board.sleeping[1].overdue);
        assert_eq!(board.sleeping[0].due.as_deref(), Some("1m 30s late"));
    }

    #[test]
    fn sorting_puts_missing_timestamps_last_and_breaks_ties_by_run_id() {
        let board = board(
            vec![
                entry("run-b", "sleep", "s", 0, None),
                entry("run-c", "sleep", "s", 0, Some(200)),
                entry("run-a", "sleep", "s", 0, Some(200)),
                entry("wait-2", "wait", "t2", 50, None),
                entry("wait-1", "wait", "t1", 50, None),
            ],
            at(100).parse().unwrap(),
        );
        let ids = |rows: &[Row]| rows.iter().map(|r| r.run_id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&board.sleeping), ["run-a", "run-c", "run-b"]);
        assert_eq!(ids(&board.waiting), ["wait-1", "wait-2"]);
    }
}
