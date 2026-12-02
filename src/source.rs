//! What the dashboard reads. The Laravel adapter implements [`Source`] over the workflow `Store`.

use jiff::{Timestamp, civil::Date};
use serde::Serialize;
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type SourceResult<T> = Result<T, String>;
pub type RunDetail = (RunRow, Vec<StepRow>);

pub const STATUSES: [&str; 6] = [
    "pending",
    "running",
    "waiting",
    "completed",
    "failed",
    "cancelled",
];

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RunRow {
    pub id: String,
    pub workflow: String,
    pub status: String,
    pub error: Option<String>,
    pub wake_at: Option<String>,
    pub created_at: String,
    pub finished_at: Option<String>,
    /// Tokens the run is waiting on (detail view only).
    #[serde(default)]
    pub waiting_for: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct StepRow {
    pub kind: String,
    pub name: String,
    pub status: String,
    pub tries: u32,
    pub output: Option<String>,
    pub error: Option<String>,
    pub wake_at: Option<String>,
    /// When the run first reached the entry.
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    /// A wait that ended without getting a value.
    pub timed_out: bool,
}

/// An entry an unfinished run is stopped on.
#[derive(Debug, Clone)]
pub struct PausedEntry {
    pub run: RunRow,
    pub step: StepRow,
}

/// The Paused board looks at the entries of at most this many of the newest paused runs.
pub const PAUSED_LIMIT: usize = 500;

#[derive(Debug, Default)]
pub struct Paused {
    pub entries: Vec<PausedEntry>,
    /// There were more runs than [`PAUSED_LIMIT`].
    pub capped: bool,
}

/// A failed run and the step it failed at.
#[derive(Debug, Clone)]
pub struct Failure {
    pub run: RunRow,
    pub step: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Default)]
pub struct Failures {
    pub failures: Vec<Failure>,
    /// There were more failed runs than [`WORKFLOW_SAMPLE`].
    pub capped: bool,
}

/// One operator action to remember.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry {
    pub run_id: String,
    pub action: String,
    pub actor_ip: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuditRow {
    pub action: String,
    pub actor_ip: Option<String>,
    pub detail: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Default)]
pub struct RunQuery {
    pub status: Option<String>,
    pub workflow: Option<String>,
    pub limit: usize,
}

#[derive(Debug, Clone)]
pub struct HistoryQuery {
    pub runs: RunQuery,
    pub from: Option<Date>,
    pub through: Option<Date>,
    pub search: String,
    pub offset: usize,
}

#[derive(Debug, Serialize)]
pub struct HistoryRow {
    #[serde(flatten)]
    pub run: RunRow,
    /// Available for runs whose original record has been pruned.
    pub archived_steps: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct WorkflowSummary {
    pub workflow: String,
    pub total: usize,
    pub success_rate: Option<f64>,
    pub average_ms: Option<f64>,
    pub p95_ms: Option<i64>,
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
                .push((finished - created).as_millis().max(0) as i64);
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
                .then(|| self.completed as f64 * 100.0 / self.ended as f64),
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
    pub bucket: String,
    pub workflow: String,
    pub total: u64,
    pub completed: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub p95_ms: i64,
}

#[derive(Debug, Default)]
pub struct MetricSeries {
    pub points: Vec<MetricPoint>,
    pub workflows: Vec<String>,
    /// True when read from persisted `workflow_lens_metrics` snapshots.
    pub from_snapshots: bool,
}

/// The Workflows page summarizes at most this many of the newest runs, so one page load stays bounded.
pub const WORKFLOW_SAMPLE: usize = 10_000;

pub trait Source: Send + Sync + 'static {
    /// Newest first.
    fn runs(&self, query: RunQuery) -> BoxFuture<'_, SourceResult<Vec<RunRow>>>;
    /// Newest first. Sources with persistent history should override this to filter and page in storage.
    fn history(&self, query: HistoryQuery) -> BoxFuture<'_, SourceResult<Vec<HistoryRow>>> {
        Box::pin(async move {
            let limit = query.runs.limit;
            let filtered =
                query.from.is_some() || query.through.is_some() || !query.search.is_empty();
            let runs = self
                .runs(RunQuery {
                    limit: if filtered {
                        usize::MAX
                    } else {
                        query.offset.saturating_add(limit)
                    },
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

    fn archived_run(&self, _id: &str) -> BoxFuture<'_, SourceResult<Option<HistoryRow>>> {
        Box::pin(async { Ok(None) })
    }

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

    /// Remember an operator action. Does nothing where there is nowhere to keep it.
    fn audit(&self, _entry: AuditEntry) -> BoxFuture<'_, SourceResult<()>> {
        Box::pin(async { Ok(()) })
    }

    /// Oldest first.
    fn audit_log(&self, _run_id: &str) -> BoxFuture<'_, SourceResult<Vec<AuditRow>>> {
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
