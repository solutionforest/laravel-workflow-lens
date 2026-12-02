//! What the dashboard reads. The Laravel adapter implements [`Source`] over the workflow `Store`.

use serde::Serialize;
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
}

#[derive(Debug, Clone, Default)]
pub struct RunQuery {
    pub status: Option<String>,
    pub workflow: Option<String>,
    pub limit: usize,
}

pub trait Source: Send + Sync + 'static {
    /// Newest first.
    fn runs(&self, query: RunQuery) -> BoxFuture<'_, SourceResult<Vec<RunRow>>>;
    fn run(&self, id: &str) -> BoxFuture<'_, SourceResult<Option<RunDetail>>>;
    /// Runs that should have woken or whose lease expired.
    fn overdue(&self) -> BoxFuture<'_, SourceResult<Vec<RunRow>>>;
    /// Cancel an unfinished run. `Ok(false)`: it was not cancellable.
    fn cancel(&self, id: &str, reason: &str) -> BoxFuture<'_, SourceResult<bool>>;
    /// Put a failed run back in line to continue from the failed step. `Ok(false)`: it had not failed.
    fn retry(&self, id: &str) -> BoxFuture<'_, SourceResult<bool>>;
    /// Give a waiting token a JSON value. `Ok(false)`: no run waits on the token.
    fn resume(&self, token: &str, json: &str) -> BoxFuture<'_, SourceResult<bool>>;
}
