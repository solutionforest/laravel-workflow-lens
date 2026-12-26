//! What the dashboard reads. The Laravel adapter implements [`Source`] over the workflow `Store`.

use jiff::{Timestamp, civil::Date};
use serde::Serialize;
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;

/// A boxed future, so [`Source`] stays object safe.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
/// A source's result; the error is a message the page shows.
pub type SourceResult<T> = Result<T, String>;
/// A run and its recorded entries.
pub type RunDetail = (RunRow, Vec<StepRow>);

/// Every run status, in lifecycle order.
pub const STATUSES: [&str; 6] = [
    "pending",
    "running",
    "waiting",
    "completed",
    "failed",
    "cancelled",
];

/// One run, as lists and pages show it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RunRow {
    /// The run's ID (a UUID).
    pub id: String,
    /// The workflow's name.
    pub workflow: String,
    /// One of [`STATUSES`].
    pub status: String,
    /// Why the run failed or was cancelled.
    pub error: Option<String>,
    /// When a sleeping or retrying run wakes (RFC 3339, UTC).
    pub wake_at: Option<String>,
    /// When the run started (RFC 3339, UTC).
    pub created_at: String,
    /// When the run ended (RFC 3339, UTC).
    pub finished_at: Option<String>,
    /// Tokens the run is waiting on (detail view only).
    #[serde(default)]
    pub waiting_for: Vec<String>,
}

/// One recorded entry of a run: a step, a sleep or a wait.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct StepRow {
    /// `step`, `sleep` or `wait`.
    pub kind: String,
    /// The entry's name (for a wait, its token).
    pub name: String,
    /// The entry's status.
    pub status: String,
    /// Attempts so far (steps only).
    pub tries: u32,
    /// The step's JSON output, when kept.
    pub output: Option<String>,
    /// The last attempt's error.
    pub error: Option<String>,
    /// When the entry wakes or times out (RFC 3339, UTC).
    pub wake_at: Option<String>,
    /// When the run first reached the entry.
    pub started_at: Option<String>,
    /// When the entry finished (RFC 3339, UTC).
    pub finished_at: Option<String>,
    /// A wait that ended without getting a value.
    pub timed_out: bool,
}

/// An entry an unfinished run is stopped on.
#[derive(Debug, Clone)]
pub struct PausedEntry {
    /// The paused run.
    pub run: RunRow,
    /// The entry it is stopped on.
    pub step: StepRow,
}

/// The Paused board looks at the entries of at most this many of the newest paused runs.
pub const PAUSED_LIMIT: usize = 500;

/// The entries paused runs are stopped on.
#[derive(Debug, Default)]
pub struct Paused {
    /// Newest runs first.
    pub entries: Vec<PausedEntry>,
    /// There were more runs than [`PAUSED_LIMIT`].
    pub capped: bool,
}

/// A failed run and the step it failed at.
#[derive(Debug, Clone)]
pub struct Failure {
    /// The failed run.
    pub run: RunRow,
    /// The step it failed at, if recorded.
    pub step: Option<String>,
    /// That step's error, if recorded.
    pub error: Option<String>,
}

/// The newest failed runs.
#[derive(Debug, Default)]
pub struct Failures {
    /// Newest first.
    pub failures: Vec<Failure>,
    /// There were more failed runs than [`WORKFLOW_SAMPLE`].
    pub capped: bool,
}

/// One operator action to remember.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry {
    /// The run acted on.
    pub run_id: String,
    /// `retry`, `cancel`, `resume` or `recover`.
    pub action: String,
    /// Where the request came from.
    pub actor_ip: String,
    /// Who asked, when an authorization gate names them.
    pub actor: Option<String>,
    /// What the action changed, e.g. the failed step a retry cleared.
    pub detail: Option<String>,
}

/// One audit log line, as the run page shows it.
#[derive(Debug, Clone, Serialize)]
pub struct AuditRow {
    /// `retry`, `cancel`, `resume` or `recover`.
    pub action: String,
    /// Where the request came from.
    pub actor_ip: Option<String>,
    /// Who asked, when an authorization gate named them.
    pub actor: Option<String>,
    /// What the action changed.
    pub detail: Option<String>,
    /// When (RFC 3339, UTC).
    pub created_at: String,
}

/// Runs one bulk action should change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BulkRequest {
    /// `retry` or `cancel`.
    pub action: String,
    /// The runs, fixed when the operator confirmed.
    pub ids: Vec<String>,
    /// Where the request came from.
    pub actor_ip: String,
    /// Who asked, when an authorization gate names them.
    pub actor: Option<String>,
}

/// How far a bulk action has come.
#[derive(Debug, Clone, Serialize)]
pub struct BulkProgress {
    /// Such as `retry 250 runs`.
    pub title: String,
    /// 0 to 100.
    pub percent: u8,
    /// Batches in which a run could not be done.
    pub failed_jobs: u64,
    /// Nothing is left to do.
    pub finished: bool,
    /// It was stopped.
    pub cancelled: bool,
}

/// Which runs to list.
#[derive(Debug, Clone, Default)]
pub struct RunQuery {
    /// Only runs with this status.
    pub status: Option<String>,
    /// Only runs of this workflow.
    pub workflow: Option<String>,
    /// At most this many runs.
    pub limit: usize,
}

/// A run history search: filters, dates, text and paging.
#[derive(Debug, Clone)]
pub struct HistoryQuery {
    /// Status, workflow and page size.
    pub runs: RunQuery,
    /// Runs started on or after this UTC date.
    pub from: Option<Date>,
    /// Runs started on or before this UTC date.
    pub through: Option<Date>,
    /// Matches run IDs, attribute names and attribute values; empty matches all.
    pub search: String,
    /// Attributes that must each equal the given value.
    pub attributes: Vec<(String, String)>,
    /// Runs to skip, for paging.
    pub offset: usize,
}

/// A run in the history: live, or an archived summary.
#[derive(Debug, Serialize)]
pub struct HistoryRow {
    /// The run.
    #[serde(flatten)]
    pub run: RunRow,
    /// Available for runs whose original record has been pruned.
    pub archived_steps: Option<i64>,
}

/// Outcomes and timing for one workflow.
#[derive(Debug, Serialize)]
pub struct WorkflowSummary {
    /// The workflow's name.
    pub workflow: String,
    /// Runs in the sample.
    pub total: usize,
    /// Completed runs as a percentage of finished runs.
    pub success_rate: Option<f64>,
    /// Average start-to-finish time of finished runs, in milliseconds.
    pub average_ms: Option<f64>,
    /// 95th percentile start-to-finish time, in milliseconds.
    pub p95_ms: Option<i64>,
    /// When a run last failed (RFC 3339, UTC).
    pub latest_failure: Option<String>,
}

#[derive(Default)]
pub(crate) struct WorkflowStats {
    total: usize,
    ended: usize,
    completed: usize,
    durations: Vec<i64>,
    latest_failure: Option<Timestamp>,
}

impl WorkflowStats {
    pub(crate) fn add(&mut self, status: &str, created: Timestamp, finished: Option<Timestamp>) {
        self.total += 1;
        if matches!(status, "completed" | "failed" | "cancelled") {
            self.ended += 1;
            self.completed += usize::from(status == "completed");
        }
        if let Some(finished) = finished {
            self.durations
                .push(crate::timeline::millis(finished - created).max(0));
            if status == "failed" {
                self.latest_failure = self.latest_failure.max(Some(finished));
            }
        }
    }

    pub(crate) fn summarize(mut self, workflow: String) -> WorkflowSummary {
        self.durations.sort_unstable();
        let size = self.durations.len();
        WorkflowSummary {
            workflow,
            total: self.total,
            success_rate: (self.ended > 0)
                .then_some(self.completed as f64 * 100.0 / self.ended as f64),
            average_ms: (size > 0)
                .then(|| self.durations.iter().map(|&ms| ms as f64).sum::<f64>() / size as f64),
            p95_ms: (size > 0).then(|| self.durations[size - size / 20 - 1]),
            latest_failure: self.latest_failure.map(|date| date.to_string()),
        }
    }
}

/// One 5-minute metrics bucket for a workflow (or `"*"` for all workflows).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct MetricPoint {
    /// The bucket's start (RFC 3339, UTC).
    pub bucket: String,
    /// The workflow, or `"*"` for all of them.
    pub workflow: String,
    /// Runs that finished in the bucket.
    pub total: u64,
    /// Of those, completed.
    pub completed: u64,
    /// Of those, failed.
    pub failed: u64,
    /// Of those, cancelled.
    pub cancelled: u64,
    /// 95th percentile start-to-finish time, in milliseconds.
    pub p95_ms: i64,
}

/// Trend buckets for a window.
#[derive(Debug, Default)]
pub struct MetricSeries {
    /// Oldest bucket first.
    pub points: Vec<MetricPoint>,
    /// Every workflow with data, for the filter.
    pub workflows: Vec<String>,
    /// True when read from persisted `workflow_lens_metrics` snapshots.
    pub from_snapshots: bool,
}

/// The Workflows page summarizes at most this many of the newest runs, so one page load stays bounded.
pub const WORKFLOW_SAMPLE: usize = 10_000;

/// What the dashboard reads and does. `laravel::DbSource` (with the `laravel` feature) implements it over Laravel
/// Rust's workflow tables; tests implement it over fixtures. Defaults cover what can be derived
/// from the required methods.
pub trait Source: Send + Sync + 'static {
    /// Newest first.
    fn runs(&self, query: RunQuery) -> BoxFuture<'_, SourceResult<Vec<RunRow>>>;
    /// Newest first. Sources with persistent history should override this to filter and page in storage.
    fn history(&self, query: HistoryQuery) -> BoxFuture<'_, SourceResult<Vec<HistoryRow>>> {
        Box::pin(async move {
            // This fallback has no attributes to look at, so asking for one matches nothing.
            if !query.attributes.is_empty() {
                return Ok(Vec::new());
            }
            let limit = query.runs.limit;
            // A wildcard can't be passed to `runs`, which matches names exactly.
            let wildcard = query.runs.workflow.clone().filter(|w| w.contains('*'));
            let filtered = query.from.is_some()
                || query.through.is_some()
                || !query.search.is_empty()
                || wildcard.is_some();
            let runs = self
                .runs(RunQuery {
                    limit: if filtered {
                        usize::MAX
                    } else {
                        query.offset.saturating_add(limit)
                    },
                    workflow: query.runs.workflow.filter(|_| wildcard.is_none()),
                    ..query.runs
                })
                .await?;
            Ok(runs
                .into_iter()
                .filter(|run| {
                    let date = run
                        .created_at
                        .get(..10)
                        .and_then(|date| date.parse::<Date>().ok());
                    query
                        .from
                        .is_none_or(|from| date.is_some_and(|date| date >= from))
                        && query
                            .through
                            .is_none_or(|through| date.is_some_and(|date| date <= through))
                        && run.id.contains(&query.search)
                        && wildcard
                            .as_deref()
                            .is_none_or(|w| crate::query::workflow_matches(w, &run.workflow))
                })
                .skip(query.offset)
                .take(limit)
                .map(|run| HistoryRow {
                    run,
                    archived_steps: None,
                })
                .collect())
        })
    }

    /// Outcomes and timing per workflow, over the newest [`WORKFLOW_SAMPLE`] runs.
    fn workflows(&self) -> BoxFuture<'_, SourceResult<Vec<WorkflowSummary>>> {
        Box::pin(async move {
            let mut stats = BTreeMap::<String, WorkflowStats>::new();
            for run in self
                .runs(RunQuery {
                    limit: WORKFLOW_SAMPLE,
                    ..RunQuery::default()
                })
                .await?
            {
                if let Ok(created) = run.created_at.parse() {
                    stats.entry(run.workflow).or_default().add(
                        &run.status,
                        created,
                        run.finished_at.and_then(|date| date.parse().ok()),
                    );
                }
            }
            Ok(stats
                .into_iter()
                .map(|(name, stats)| stats.summarize(name))
                .collect())
        })
    }

    /// The archived summary of a run whose original record was pruned. `None` without history.
    fn archived_run(&self, _id: &str) -> BoxFuture<'_, SourceResult<Option<HistoryRow>>> {
        Box::pin(async { Ok(None) })
    }

    /// A run and its entries; `None` when the store has no such run.
    fn run(&self, id: &str) -> BoxFuture<'_, SourceResult<Option<RunDetail>>>;
    /// The entries of the newest completed run of `workflow` other than `exclude`: the path a run
    /// is expected to follow. `None` when there is no such run (yet, or any more).
    fn reference(
        &self,
        workflow: &str,
        exclude: &str,
    ) -> BoxFuture<'_, SourceResult<Option<Vec<StepRow>>>> {
        let (workflow, exclude) = (workflow.to_owned(), exclude.to_owned());
        Box::pin(async move {
            let completed = self
                .runs(RunQuery {
                    status: Some("completed".into()),
                    workflow: Some(workflow),
                    limit: 2,
                })
                .await?;
            match completed.into_iter().find(|run| run.id != exclude) {
                Some(run) => Ok(self.run(&run.id).await?.map(|(_, steps)| steps)),
                None => Ok(None),
            }
        })
    }
    /// The newest failed runs with their failed step.
    fn failures(&self) -> BoxFuture<'_, SourceResult<Failures>> {
        Box::pin(async move {
            let mut runs = self
                .runs(RunQuery {
                    status: Some("failed".into()),
                    workflow: None,
                    limit: WORKFLOW_SAMPLE + 1,
                })
                .await?;
            let capped = runs.len() > WORKFLOW_SAMPLE;
            runs.truncate(WORKFLOW_SAMPLE);
            let mut failures = Vec::new();
            for run in runs {
                let failed = self
                    .run(&run.id)
                    .await?
                    .and_then(|(_, steps)| steps.into_iter().find(|step| step.status == "failed"));
                let (step, error) = failed.map_or((None, None), |s| (Some(s.name), s.error));
                failures.push(Failure { run, step, error });
            }
            Ok(Failures { failures, capped })
        })
    }

    /// Queue the job that advances a run now. `Ok(false)`: this source cannot, so
    /// `workflow:recover` has to pick it up.
    fn requeue(&self, _id: &str) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async { Ok(false) })
    }

    /// Which of `ids` are running runs whose worker lease has run out. Callers ask about the runs
    /// they show, so no run is missed however many have lost their lease.
    fn lease_lost(&self, _ids: Vec<String>) -> BoxFuture<'_, SourceResult<Vec<String>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Hand a bulk action to background workers. `Ok(None)`: this source can't.
    fn bulk_start(&self, _request: BulkRequest) -> BoxFuture<'_, SourceResult<Option<String>>> {
        Box::pin(async { Ok(None) })
    }

    /// `Ok(None)`: no bulk action has this ID.
    fn bulk_progress(&self, _id: &str) -> BoxFuture<'_, SourceResult<Option<BulkProgress>>> {
        Box::pin(async { Ok(None) })
    }

    /// Stop a bulk action. `Ok(false)`: no bulk action has this ID.
    fn bulk_cancel(&self, _id: &str) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async { Ok(false) })
    }

    /// Remember an operator action. Does nothing where there is nowhere to keep it.
    fn audit(&self, _entry: AuditEntry) -> BoxFuture<'_, SourceResult<()>> {
        Box::pin(async { Ok(()) })
    }

    /// Oldest first.
    fn audit_log(&self, _run_id: &str) -> BoxFuture<'_, SourceResult<Vec<AuditRow>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// How many history summaries a retention of `days` would delete. `Ok(None)`: not known.
    fn expired_history(&self, _days: u32) -> BoxFuture<'_, SourceResult<Option<u64>>> {
        Box::pin(async { Ok(None) })
    }

    /// The code version that finished each of `ids`, for those where it was recorded.
    fn versions(&self, _ids: Vec<String>) -> BoxFuture<'_, SourceResult<BTreeMap<String, String>>> {
        Box::pin(async { Ok(BTreeMap::new()) })
    }

    /// A run's stored payloads, unmasked: the panel masks them. `None` when there is no such run.
    fn payload(&self, _id: &str) -> BoxFuture<'_, SourceResult<Option<crate::payload::Payload>>> {
        Box::pin(async { Ok(None) })
    }

    /// What is known about each queue the workflows or workers use.
    fn queues(&self) -> BoxFuture<'_, SourceResult<Vec<crate::queues::QueueFacts>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// When `workflow:recover` last reported success, if the app reports it.
    fn last_recover(&self) -> BoxFuture<'_, SourceResult<Option<String>>> {
        Box::pin(async { Ok(None) })
    }

    /// 5-minute trend buckets over the last `hours`. Sources with a snapshot table should override
    /// this; the default aggregates the newest runs on the fly.
    fn metrics(
        &self,
        workflow: Option<String>,
        hours: u32,
    ) -> BoxFuture<'_, SourceResult<MetricSeries>> {
        Box::pin(async move {
            let runs = self
                .runs(RunQuery {
                    limit: WORKFLOW_SAMPLE,
                    ..RunQuery::default()
                })
                .await?;
            Ok(crate::metrics::series_from_runs(
                &runs,
                workflow.as_deref(),
                hours,
                Timestamp::now(),
            ))
        })
    }

    /// The pending entries of waiting and pending runs.
    fn paused(&self) -> BoxFuture<'_, SourceResult<Paused>> {
        Box::pin(async move {
            let mut runs = Vec::new();
            for status in ["waiting", "pending"] {
                runs.extend(
                    self.runs(RunQuery {
                        status: Some(status.into()),
                        workflow: None,
                        limit: PAUSED_LIMIT + 1,
                    })
                    .await?,
                );
            }
            let mut paused = Paused {
                capped: runs.len() > PAUSED_LIMIT,
                ..Paused::default()
            };
            for run in runs.into_iter().take(PAUSED_LIMIT) {
                if let Some((_, steps)) = self.run(&run.id).await? {
                    paused.entries.extend(
                        steps
                            .into_iter()
                            .filter(|step| step.status == "pending")
                            .map(|step| PausedEntry {
                                run: run.clone(),
                                step,
                            }),
                    );
                }
            }
            Ok(paused)
        })
    }
    /// Runs that should have woken or whose lease expired.
    fn overdue(&self) -> BoxFuture<'_, SourceResult<Vec<RunRow>>>;
    /// Cancel an unfinished run. `Ok(false)`: it was not cancellable.
    fn cancel(&self, id: &str, reason: &str) -> BoxFuture<'_, SourceResult<bool>>;
    /// Put a failed run back in line to continue from the failed step. `Ok(false)`: it had not failed.
    fn retry(&self, id: &str) -> BoxFuture<'_, SourceResult<bool>>;
    /// Give a waiting token a JSON value. `Ok(false)`: no run waits on the token.
    fn resume(&self, token: &str, json: &str) -> BoxFuture<'_, SourceResult<bool>>;
}
