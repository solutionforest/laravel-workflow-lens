//! Turns a run's recorded entries into Gantt bars, and compares them with a reference path.
//! Pure: the caller supplies `now`.

use jiff::Timestamp;
use serde::Serialize;

use crate::source::{RunRow, StepRow};

/// One Gantt bar: an entry of the run placed on the run's time axis.
#[derive(Debug, Serialize)]
pub struct Bar {
    /// The entry.
    #[serde(flatten)]
    pub step: StepRow,
    /// Position and size on the run's time axis, in percent.
    pub offset: f64,
    /// Width on the time axis, in percent.
    pub width: f64,
    /// How long the entry took, readable.
    pub duration: String,
    /// What an unfinished entry is doing: sleep countdown, wait time or retry backoff.
    pub state: Option<String>,
    /// True for the entry the run is currently stopped on.
    pub active: bool,
}

/// A reference entry this run hasn't reached.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Upcoming {
    /// `step`, `sleep` or `wait`.
    pub kind: String,
    /// The entry's name.
    pub name: String,
}

/// How far a run is along the path of its workflow's newest completed run.
#[derive(Debug, Serialize)]
pub struct Path {
    /// Reference entries this run has completed.
    pub done: usize,
    /// Entries in the reference path.
    pub total: usize,
    /// Reference entries this run has not reached.
    pub upcoming: Vec<Upcoming>,
}

/// A run's timeline.
#[derive(Debug, Serialize)]
pub struct Timeline {
    /// One bar per recorded entry, in order.
    pub bars: Vec<Bar>,
    /// Progress against the reference path, when there is one.
    pub path: Option<Path>,
    /// Whether the run can still change, so the page should keep refreshing.
    pub live: bool,
    /// Length of the time axis.
    pub span: String,
}

/// Whether a run with this status can still change.
#[must_use]
pub fn is_live(status: &str) -> bool {
    matches!(status, "pending" | "running" | "waiting")
}

/// Lay out a run's entries as bars, and compare them with `reference` (the entries of the
/// workflow's newest completed run), as of `now`.
#[must_use]
pub fn build(
    run: &RunRow,
    steps: Vec<StepRow>,
    reference: Option<&[StepRow]>,
    now: Timestamp,
) -> Timeline {
    let live = is_live(&run.status);
    let parse = |text: &Option<String>| text.as_deref().and_then(|t| t.parse::<Timestamp>().ok());
    let start = run.created_at.parse::<Timestamp>().unwrap_or(now);
    let latest_step = steps
        .iter()
        .filter_map(|s| parse(&s.finished_at).or_else(|| parse(&s.started_at)))
        .max();
    let end = if live {
        latest_step.map_or(now, |t| now.max(t))
    } else {
        let finished = parse(&run.finished_at).or(latest_step).unwrap_or(now);
        latest_step.map_or(finished, |t| finished.max(t))
    };
    let total_ms = millis(end - start).max(1);
    let total = total_ms as f64;

    let path = reference
        .filter(|reference| !reference.is_empty())
        .map(|reference| compare(&steps, reference));
    let bars = steps
        .into_iter()
        .map(|step| {
            let from = parse(&step.started_at).unwrap_or(start);
            let unfinished = step.status == "pending";
            let to = parse(&step.finished_at).unwrap_or(if unfinished { end } else { from });
            let offset = ((from - start).as_millis() as f64 / total * 100.0).clamp(0.0, 99.5);
            let width = ((to - from).as_millis() as f64 / total * 100.0).clamp(0.5, 100.0 - offset);
            let active = live && unfinished;
            let state = active.then(|| state(&step, from, parse(&step.wake_at), now));
            Bar {
                duration: human(millis(to - from)),
                offset: round(offset),
                width: round(width),
                state,
                active,
                step,
            }
        })
        .collect();
    Timeline {
        bars,
        path,
        live,
        span: human(total_ms),
    }
}

fn round(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn state(step: &StepRow, since: Timestamp, wake: Option<Timestamp>, now: Timestamp) -> String {
    let waited = human(millis(now - since));
    let until = wake.map(|wake| millis(wake - now));
    match step.kind.as_str() {
        "sleep" => match until {
            Some(ms) if ms > 0 => format!("Sleeping · wakes in {}", human(ms)),
            Some(_) => "Sleeping · wake is due".into(),
            None => format!("Sleeping for {waited}"),
        },
        "wait" | "inbox" => match until {
            Some(ms) if ms > 0 => {
                format!(
                    "Waiting for a value for {waited} · times out in {}",
                    human(ms)
                )
            }
            Some(_) => format!("Waiting for a value for {waited} · timeout is due"),
            None => format!("Waiting for a value for {waited}"),
        },
        _ if until.is_some() => match until {
            Some(ms) if ms > 0 => format!(
                "Attempt {} failed · attempt {} in {}",
                step.tries,
                step.tries + 1,
                human(ms)
            ),
            _ => format!(
                "Attempt {} failed · attempt {} is due",
                step.tries,
                step.tries + 1
            ),
        },
        _ => format!("In progress for {waited}"),
    }
}

/// Wait tokens carry record IDs (`expense.7.approve`), so their digit runs are ignored when
/// matching entries across runs. Step and sleep names (`sleep 1`) are matched exactly.
fn key(kind: &str, name: &str) -> (String, String) {
    if !matches!(kind, "wait" | "inbox") {
        return (kind.to_owned(), name.to_owned());
    }
    let mut normal = String::new();
    for c in name.chars() {
        if !c.is_ascii_digit() {
            normal.push(c);
        } else if !normal.ends_with('*') {
            normal.push('*');
        }
    }
    (kind.to_owned(), normal)
}

fn compare(steps: &[StepRow], reference: &[StepRow]) -> Path {
    let mut unmatched: Vec<(&StepRow, bool)> = steps.iter().map(|s| (s, false)).collect();
    let mut done = 0;
    let mut upcoming = Vec::new();
    for expected in reference {
        let wanted = key(&expected.kind, &expected.name);
        match unmatched
            .iter_mut()
            .find(|(s, used)| !used && key(&s.kind, &s.name) == wanted)
        {
            Some((step, used)) => {
                *used = true;
                done += usize::from(step.status == "completed");
            }
            None => upcoming.push(Upcoming {
                kind: expected.kind.clone(),
                // The other run's record ID would be wrong here.
                name: if wanted.1.contains('*') {
                    wanted.1
                } else {
                    expected.name.clone()
                },
            }),
        }
    }
    Path {
        done,
        total: reference.len(),
        upcoming,
    }
}

/// Whole milliseconds in `span`, saturating at the `i64` range (about 292 million years).
#[must_use]
pub fn millis(span: jiff::SignedDuration) -> i64 {
    i64::try_from(span.as_millis()).unwrap_or(if span.is_negative() {
        i64::MIN
    } else {
        i64::MAX
    })
}

/// Saturating conversion for counts that a database stores as signed integers.
#[must_use]
pub fn to_i64(count: impl TryInto<i64>) -> i64 {
    count.try_into().unwrap_or(i64::MAX)
}

/// A duration a person can read: `420ms`, `4.2s`, `3m 05s`, `2h 05m`, `2d 3h`.
#[must_use]
pub fn human(ms: i64) -> String {
    let ms = ms.max(0);
    let s = ms / 1000;
    match s {
        0 => format!("{ms}ms"),
        1..60 => format!("{}.{}s", s, ms % 1000 / 100),
        60..3600 => format!("{}m {:02}s", s / 60, s % 60),
        3600..86400 => format!("{}h {:02}m", s / 3600, s % 3600 / 60),
        _ => format!("{}d {}h", s / 86400, s % 86400 / 3600),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(second: i64) -> String {
        Timestamp::from_second(1_800_000_000 + second)
            .unwrap()
            .to_string()
    }

    fn now(second: i64) -> Timestamp {
        at(second).parse().unwrap()
    }

    fn run(status: &str, finished: Option<i64>) -> RunRow {
        RunRow {
            id: "r".into(),
            workflow: "w".into(),
            status: status.into(),
            error: None,
            wake_at: None,
            created_at: at(0),
            finished_at: finished.map(at),
            waiting_for: vec![],
        }
    }

    fn step(kind: &str, name: &str, status: &str, from: i64, to: Option<i64>) -> StepRow {
        StepRow {
            kind: kind.into(),
            name: name.into(),
            status: status.into(),
            tries: 1,
            output: None,
            error: None,
            wake_at: None,
            started_at: Some(at(from)),
            finished_at: to.map(at),
            timed_out: false,
        }
    }

    #[test]
    fn bars_are_proportional_to_the_finished_run() {
        let t = build(
            &run("completed", Some(10)),
            vec![
                step("step", "a", "completed", 0, Some(4)),
                step("step", "b", "completed", 5, Some(10)),
            ],
            None,
            now(999),
        );
        assert!(!t.live);
        assert_eq!((t.bars[0].offset, t.bars[0].width), (0.0, 40.0));
        assert_eq!((t.bars[1].offset, t.bars[1].width), (50.0, 50.0));
        assert_eq!(t.bars[1].duration, "5.0s");
        assert_eq!(t.span, "10.0s");
    }

    #[test]
    fn unfinished_entries_describe_what_they_are_doing() {
        let mut sleep = step("sleep", "sleep 1", "pending", 0, None);
        sleep.wake_at = Some(at(100 + 2 * 86400 + 3 * 3600));
        let mut retry = step("step", "charge", "pending", 50, None);
        retry.tries = 2;
        retry.wake_at = Some(at(130));
        let wait = step("wait", "approve", "pending", 40, None);
        let t = build(
            &run("waiting", None),
            vec![sleep, retry, wait],
            None,
            now(100),
        );
        let states: Vec<_> = t.bars.iter().map(|b| b.state.clone().unwrap()).collect();
        assert_eq!(states[0], "Sleeping · wakes in 2d 3h");
        assert_eq!(states[1], "Attempt 2 failed · attempt 3 in 30.0s");
        assert_eq!(states[2], "Waiting for a value for 1m 00s");
        assert!(t.live && t.bars.iter().all(|b| b.active));
        assert_eq!(t.bars[2].width, 60.0);
    }

    #[test]
    fn a_cancelled_run_has_no_active_entry() {
        let t = build(
            &run("cancelled", Some(10)),
            vec![step("sleep", "s", "pending", 2, None)],
            None,
            now(500),
        );
        assert!(!t.bars[0].active && t.bars[0].state.is_none());
        assert_eq!(t.bars[0].width, 80.0);
    }

    #[test]
    fn reference_path_ignores_record_ids() {
        let reference = vec![
            step("step", "create", "completed", 0, Some(1)),
            step("wait", "user.7.confirm", "completed", 1, Some(2)),
            step("step", "finish", "completed", 2, Some(3)),
        ];
        let t = build(
            &run("waiting", None),
            vec![
                step("step", "create", "completed", 0, Some(1)),
                step("wait", "user.8.confirm", "pending", 1, None),
            ],
            Some(&reference),
            now(5),
        );
        let path = t.path.unwrap();
        assert_eq!((path.done, path.total), (1, 3));
        assert_eq!(
            path.upcoming,
            vec![Upcoming {
                kind: "step".into(),
                name: "finish".into()
            }]
        );
    }

    #[test]
    fn numbered_sleeps_and_steps_keep_their_names() {
        let reference = vec![
            step("sleep", "sleep 1", "completed", 0, Some(1)),
            step("step", "part 2", "completed", 1, Some(2)),
        ];
        let t = build(
            &run("waiting", None),
            vec![step("step", "part 3", "completed", 0, Some(1))],
            Some(&reference),
            now(5),
        );
        let names: Vec<_> = t
            .path
            .unwrap()
            .upcoming
            .into_iter()
            .map(|u| u.name)
            .collect();
        assert_eq!(names, ["sleep 1", "part 2"]);
    }

    #[test]
    fn overdue_and_timeless_unfinished_states_read_naturally() {
        let mut due_sleep = step("sleep", "sleep 1", "pending", 0, None);
        due_sleep.wake_at = Some(at(90));
        let no_wake_sleep = step("sleep", "sleep 2", "pending", 40, None);
        let mut due_wait = step("wait", "approve", "pending", 40, None);
        due_wait.wake_at = Some(at(100));
        let mut timed_wait = step("wait", "confirm", "pending", 40, None);
        timed_wait.wake_at = Some(at(160));
        let mut due_retry = step("step", "charge", "pending", 50, None);
        due_retry.tries = 2;
        due_retry.wake_at = Some(at(95));

        let t = build(
            &run("waiting", None),
            vec![due_sleep, no_wake_sleep, due_wait, timed_wait, due_retry],
            None,
            now(100),
        );
        let states: Vec<_> = t.bars.iter().map(|b| b.state.clone().unwrap()).collect();
        assert_eq!(states[0], "Sleeping · wake is due");
        assert_eq!(states[1], "Sleeping for 1m 00s");
        assert_eq!(states[2], "Waiting for a value for 1m 00s · timeout is due");
        assert_eq!(
            states[3],
            "Waiting for a value for 1m 00s · times out in 1m 00s"
        );
        assert_eq!(states[4], "Attempt 2 failed · attempt 3 is due");
    }

    #[test]
    fn empty_reference_produces_no_expected_path() {
        let t = build(
            &run("failed", Some(5)),
            vec![step("step", "a", "failed", 0, Some(5))],
            Some(&[]),
            now(100),
        );
        assert!(t.path.is_none());
    }

    #[test]
    fn finished_run_without_finished_at_uses_latest_step_time() {
        let t = build(
            &run("failed", None),
            vec![step("step", "a", "failed", 0, Some(4))],
            None,
            now(500),
        );
        assert_eq!(t.span, "4.0s");
        assert_eq!(t.bars[0].width, 100.0);
    }

    #[test]
    fn durations_read_well() {
        for (ms, text) in [
            (420, "420ms"),
            (4_200, "4.2s"),
            (185_000, "3m 05s"),
            (7_500_000, "2h 05m"),
            (-5, "0ms"),
        ] {
            assert_eq!(human(ms), text);
        }
    }
}
