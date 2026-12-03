//! Why is a run not moving? Turns queue counts and worker heartbeats into one answer per queue.
//! Pure: the caller supplies `now`.

use jiff::Timestamp;
use serde::Serialize;

use crate::timeline::{human, millis};

/// A worker silent for longer than this is gone. Workers report every 15 seconds.
pub const WORKER_STALE_SECONDS: i64 = 60;
/// A ready job older than this, with a worker alive, means the workers are behind.
pub const BACKLOG_SECONDS: i64 = 60;

/// What the app knows about one queue.
#[derive(Debug, Clone, Default)]
pub struct QueueFacts {
    /// Queue connection name.
    pub connection: String,
    /// Queue name.
    pub queue: String,
    /// Job counts, when the driver can count.
    pub sizes: Option<Sizes>,
    /// Jobs of this queue that failed for good, when the app keeps them.
    pub failed_jobs: Option<u64>,
    /// When each worker serving this queue last reported (RFC 3339). `None` when worker
    /// heartbeats are not recorded at all.
    pub workers: Option<Vec<String>>,
}

/// Job counts by state.
#[derive(Debug, Clone, Default)]
pub struct Sizes {
    /// Ready for a worker now.
    pub pending: u64,
    /// Waiting out a delay.
    pub delayed: u64,
    /// Being run.
    pub running: u64,
    /// When the next ready job was dispatched (RFC 3339), if the driver knows.
    pub oldest: Option<String>,
}

/// The answer for a queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// No live worker serves the queue.
    NoWorker,
    /// Workers are alive but ready jobs are waiting too long.
    Backlog,
    /// Nothing wrong seen.
    Healthy,
    /// Not enough is known to say.
    Unknown,
}

/// One row of the queues page.
#[derive(Debug, Clone, Serialize)]
pub struct QueueHealth {
    /// Queue connection name.
    pub connection: String,
    /// Queue name.
    pub queue: String,
    /// The answer.
    pub state: State,
    /// One sentence saying why.
    pub detail: String,
    /// Ready jobs.
    pub pending: Option<u64>,
    /// Delayed jobs.
    pub delayed: Option<u64>,
    /// Jobs being run.
    pub running: Option<u64>,
    /// How long the next ready job has waited.
    pub oldest: Option<String>,
    /// Failed jobs kept.
    pub failed_jobs: Option<u64>,
    /// Live workers, when heartbeats are recorded.
    pub workers: Option<usize>,
}

/// Judge every queue. Problems come first.
#[must_use]
pub fn judge(facts: Vec<QueueFacts>, now: Timestamp) -> Vec<QueueHealth> {
    let age = |at: &str| at.parse::<Timestamp>().ok().map(|at| millis(now - at));
    let mut rows: Vec<QueueHealth> = facts
        .into_iter()
        .map(|facts| {
            let alive = facts.workers.as_ref().map(|seen| {
                seen.iter()
                    .filter(|at| age(at).is_some_and(|ms| ms <= WORKER_STALE_SECONDS * 1000))
                    .count()
            });
            let last = facts
                .workers
                .iter()
                .flatten()
                .filter_map(|at| age(at))
                .min();
            let sizes = facts.sizes.as_ref();
            let oldest_ms = sizes
                .filter(|s| s.pending > 0)
                .and_then(|s| s.oldest.as_deref())
                .and_then(age);
            // `sync` runs jobs inside the request: there is nothing a worker could be late for.
            let (state, detail) = if facts.connection == "sync" {
                (State::Healthy, "Jobs run inside the request.".to_owned())
            } else {
                match alive {
                    None => (
                        State::Unknown,
                        "Worker heartbeats are not recorded. Run the migrations.".to_owned(),
                    ),
                    Some(0) => (
                        State::NoWorker,
                        last.map_or_else(
                            || "No worker has reported for this queue.".to_owned(),
                            |ms| format!("The last worker reported {} ago.", human(ms)),
                        ),
                    ),
                    Some(_) => match oldest_ms {
                        Some(ms) if ms > BACKLOG_SECONDS * 1000 => (
                            State::Backlog,
                            format!("The next job has waited {}. Add workers.", human(ms)),
                        ),
                        _ => (State::Healthy, "Workers are keeping up.".to_owned()),
                    },
                }
            };
            QueueHealth {
                state,
                detail,
                pending: sizes.map(|s| s.pending),
                delayed: sizes.map(|s| s.delayed),
                running: sizes.map(|s| s.running),
                oldest: oldest_ms.map(human),
                failed_jobs: facts.failed_jobs,
                workers: alive,
                connection: facts.connection,
                queue: facts.queue,
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        let rank = |s: State| match s {
            State::NoWorker => 0,
            State::Backlog => 1,
            State::Unknown => 2,
            State::Healthy => 3,
        };
        (rank(a.state), &a.connection, &a.queue).cmp(&(rank(b.state), &b.connection, &b.queue))
    });
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(second: i64) -> String {
        Timestamp::from_second(1_800_000_000 + second)
            .expect("in range")
            .to_string()
    }

    fn facts(queue: &str, pending: u64, oldest: i64, workers: Option<Vec<i64>>) -> QueueFacts {
        QueueFacts {
            connection: "database".into(),
            queue: queue.into(),
            sizes: Some(Sizes {
                pending,
                oldest: (pending > 0).then(|| at(oldest)),
                ..Sizes::default()
            }),
            failed_jobs: Some(0),
            workers: workers.map(|w| w.into_iter().map(at).collect()),
        }
    }

    #[test]
    fn stopped_behind_fine_and_unknown_are_told_apart() {
        let now = at(1000).parse().expect("a time");
        let rows = judge(
            vec![
                facts("fine", 1, 990, Some(vec![995])),
                facts("behind", 5, 100, Some(vec![995, 10])),
                facts("stopped", 5, 100, Some(vec![700])),
                facts("never", 0, 0, Some(vec![])),
                facts("blind", 0, 0, None),
            ],
            now,
        );
        let seen: Vec<_> = rows.iter().map(|r| (r.queue.as_str(), r.state)).collect();
        assert_eq!(
            seen,
            [
                ("never", State::NoWorker),
                ("stopped", State::NoWorker),
                ("behind", State::Backlog),
                ("blind", State::Unknown),
                ("fine", State::Healthy),
            ]
        );
        assert_eq!(rows[1].detail, "The last worker reported 5m 00s ago.");
        // Only the live worker counts.
        assert_eq!(rows[2].workers, Some(1));
        assert_eq!(rows[2].oldest.as_deref(), Some("15m 00s"));
    }

    #[test]
    fn the_sync_connection_needs_no_worker() {
        let mut sync = facts("default", 0, 0, Some(vec![]));
        sync.connection = "sync".into();
        assert_eq!(
            judge(vec![sync], Timestamp::UNIX_EPOCH)[0].state,
            State::Healthy
        );
    }
}
