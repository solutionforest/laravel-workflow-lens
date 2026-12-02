//! Optional `workflow_lens_workers` table: each queue worker reports itself from a framework
//! tick, so the queues page can tell a stopped worker from a busy one.

use std::sync::OnceLock;

use jiff::{SignedDuration, Timestamp};
use laravel::db::{self, AnyConnection, col};
use laravel::foundation::{Host, host};
use laravel::workflow::RunId;

const TABLE: &str = "workflow_lens_workers";
/// This process, for as long as it lives.
static ID: OnceLock<String> = OnceLock::new();
/// Forget workers that stopped reporting this long ago.
const FORGET: SignedDuration = SignedDuration::from_hours(24);

/// Create the workers table. Call from an application migration.
///
/// # Errors
///
/// Fails if the schema can't be read or the table can't be created.
pub async fn migrate(connection: &AnyConnection) -> laravel::Result<()> {
    if !connection.schema().has_table(TABLE).await? {
        connection
            .schema()
            .create(TABLE, |table| {
                table.id();
                // One row per worker process and queue it serves.
                table.string("worker").length(36);
                table.string("connection");
                table.string("queue");
                table.timestamp("seen_at");
                table.index(["worker"]);
                table.index(["seen_at"]);
            })
            .await?;
    }
    Ok(())
}

/// Report this queue worker as alive. Does nothing outside `queue:work` or before the migration.
/// [`WorkflowLens`](crate::WorkflowLens) registers it; to do so yourself:
///
/// ```no_run
/// use laravel::time::ToSpan;
///
/// laravel::Application::configure().with_ticks(|ticks, _| {
///     ticks
///         .every(15.seconds(), laravel_workflow_lens::workers::beat)
///         .immediately()
///         .when(|host| host.is_worker());
/// });
/// ```
///
/// # Errors
///
/// Fails if the table can't be written.
pub async fn beat() -> laravel::Result<()> {
    let Some(Host::Worker { connection, queues }) = host() else {
        return Ok(());
    };
    if !installed().await? {
        return Ok(());
    }
    record(
        ID.get_or_init(|| RunId::generate().to_string()),
        &connection,
        &queues,
        Timestamp::now(),
    )
    .await
}

pub(crate) async fn record(
    worker: &str,
    connection: &str,
    queues: &[String],
    now: Timestamp,
) -> laravel::Result<()> {
    db::table(TABLE)
        .filter(col("worker").eq(worker) | col("seen_at").lt(now - FORGET))
        .delete()
        .await?;
    for queue in queues {
        db::table(TABLE)
            .insert(db::values! {
                worker: worker,
                connection: connection,
                queue: queue.as_str(),
                seen_at: now,
            })
            .await?;
    }
    Ok(())
}

async fn installed() -> laravel::Result<bool> {
    db::default_connection()?.schema().has_table(TABLE).await
}

/// `(connection, queue, seen_at)` of every remembered worker, or `None` without the table.
pub(crate) async fn all() -> laravel::Result<Option<Vec<(String, String, Timestamp)>>> {
    if !installed().await? {
        return Ok(None);
    }
    Ok(Some(
        db::table(TABLE)
            .select(["connection", "queue", "seen_at"])
            .limit(1000)
            .get()
            .await?,
    ))
}
