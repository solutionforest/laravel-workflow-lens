//! Bulk retry and cancel as a Laravel Rust job batch: the framework tracks progress, skips the
//! rest when cancelled, and any queue worker does the work.

use laravel::queue::{self, BatchId, Queueable, job};

use crate::actions::{self, Action, Who};
use crate::laravel::DbSource;
use crate::source::{BulkProgress, BulkRequest};

/// Runs one job handles.
const CHUNK: usize = 100;
/// Marks our batches, so the dashboard never shows or cancels the app's own.
const NAME: &str = "workflow-lens: ";

#[derive(Queueable)]
struct BulkChunk {
    kind: String,
    ids: Vec<String>,
    actor_ip: String,
    actor: Option<String>,
}

#[job(name = "laravel-workflow-lens.bulk")]
impl BulkChunk {
    async fn handle(self) -> laravel::Result<()> {
        let who = Who {
            ip: &self.actor_ip,
            name: self.actor.as_deref(),
        };
        let mut failed = Vec::new();
        for id in &self.ids {
            // A run that no longer qualifies is skipped by the action itself, so running this job
            // twice changes nothing the second time.
            let action = Action {
                kind: &self.kind,
                run_id: id,
                token: "",
                value: "",
                context: Some("bulk"),
            };
            match actions::perform(&DbSource, action, &who).await {
                Ok(done) => failed.extend(done.problem),
                Err(e) => failed.push(e),
            }
        }
        match failed.first() {
            // The job is marked failed, so the batch shows it; the other runs were still done.
            Some(first) => Err(laravel::Error::msg(format!(
                "{} of {} runs had a problem, first: {first}",
                failed.len(),
                self.ids.len()
            ))),
            None => Ok(()),
        }
    }
}

pub(crate) async fn start(request: BulkRequest) -> laravel::Result<String> {
    let jobs: Vec<BulkChunk> = request
        .ids
        .chunks(CHUNK)
        .map(|ids| BulkChunk {
            kind: request.action.clone(),
            ids: ids.to_vec(),
            actor_ip: request.actor_ip.clone(),
            actor: request.actor.clone(),
        })
        .collect();
    let batch = queue::batch(jobs)
        .name(format!(
            "{NAME}{} {} runs",
            request.action,
            request.ids.len()
        ))
        // One chunk with a problem must not stop the others.
        .allow_failures()
        .await?;
    Ok(batch.to_string())
}

async fn find(id: &str) -> laravel::Result<Option<(BatchId, queue::Batch)>> {
    let Ok(id) = id.parse::<BatchId>() else {
        return Ok(None);
    };
    Ok(queue::find_batch(id)
        .await?
        .filter(|batch| batch.name().is_some_and(|name| name.starts_with(NAME)))
        .map(|batch| (id, batch)))
}

pub(crate) async fn progress(id: &str) -> laravel::Result<Option<BulkProgress>> {
    Ok(find(id).await?.map(|(_, batch)| BulkProgress {
        title: batch
            .name()
            .unwrap_or_default()
            .trim_start_matches(NAME)
            .to_owned(),
        percent: batch.progress(),
        failed_jobs: batch.failed_jobs(),
        finished: batch.is_finished(),
        cancelled: batch.is_cancelled(),
    }))
}

pub(crate) async fn cancel(id: &str) -> laravel::Result<bool> {
    let Some((id, _)) = find(id).await? else {
        return Ok(false);
    };
    queue::cancel_batch(id).await?;
    Ok(true)
}
