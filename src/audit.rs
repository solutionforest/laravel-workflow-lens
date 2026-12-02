//! Optional `workflow_lens_audit` table: who retried, cancelled, resumed or recovered what, and
//! the `workflow:recover` heartbeat. Without the table the dashboard works and records nothing.

use jiff::Timestamp;
use laravel::db::{self, AnyConnection, col};
use laravel::event::Event;
use laravel::schedule::TaskResult;

use crate::source::{AuditEntry, AuditRow};

const TABLE: &str = "workflow_lens_audit";
const HEARTBEAT: &str = "heartbeat";

/// Create the audit table. Call from an application migration.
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
                table.string("run_id").length(36);
                table.string("action").length(16);
                table.string("actor_ip").length(45).nullable();
                table.text("detail").nullable();
                table.timestamp("created_at");
                table.index(["run_id", "id"]);
                table.index(["action", "created_at"]);
            })
            .await?;
    }
    Ok(())
}

/// Note that `workflow:recover` just succeeded. Hook it to the schedule:
///
/// ```no_run
/// laravel::Application::configure().with_schedule(|schedule, _| {
///     schedule
///         .command("workflow:recover")
///         .every_five_minutes()
///         .on_success(laravel_workflow_lens::audit::record_recover);
/// });
/// ```
///
/// # Errors
///
/// Fails if the audit table can't be written.
pub async fn record_recover(_: Event<TaskResult>) -> laravel::Result<()> {
    if !installed().await? {
        return Ok(());
    }
    // One heartbeat row is enough.
    db::table(TABLE)
        .filter(col("action").eq(HEARTBEAT))
        .delete()
        .await?;
    insert("", HEARTBEAT, None, None).await
}

async fn installed() -> laravel::Result<bool> {
    db::default_connection()?.schema().has_table(TABLE).await
}

async fn insert(
    run_id: &str,
    action: &str,
    actor_ip: Option<&str>,
    detail: Option<&str>,
) -> laravel::Result<()> {
    db::table(TABLE)
        .insert(db::values! {
            run_id: run_id,
            action: action,
            actor_ip: actor_ip,
            detail: detail,
            created_at: Timestamp::now(),
        })
        .await?;
    Ok(())
}

pub(crate) async fn write(entry: AuditEntry) -> laravel::Result<()> {
    if !installed().await? {
        return Ok(());
    }
    insert(
        &entry.run_id,
        &entry.action,
        Some(&entry.actor_ip),
        entry.detail.as_deref(),
    )
    .await
}

pub(crate) async fn log(run_id: &str) -> laravel::Result<Vec<AuditRow>> {
    if !installed().await? {
        return Ok(Vec::new());
    }
    let rows: Vec<(String, Option<String>, Option<String>, Timestamp)> = db::table(TABLE)
        .select(["action", "actor_ip", "detail", "created_at"])
        .filter(col("run_id").eq(run_id))
        .order_by(col("id"))
        .limit(200)
        .get()
        .await?;
    Ok(rows
        .into_iter()
        .map(|(action, actor_ip, detail, at)| AuditRow {
            action,
            actor_ip,
            detail,
            created_at: at.to_string(),
        })
        .collect())
}

/// `None`: no audit table, or no heartbeat recorded yet.
pub(crate) async fn last_recover() -> laravel::Result<Option<String>> {
    if !installed().await? {
        return Ok(None);
    }
    let rows: Vec<(String, Timestamp)> = db::table(TABLE)
        .select(["action", "created_at"])
        .filter(col("action").eq(HEARTBEAT))
        .order_by(col("id").desc())
        .limit(1)
        .get()
        .await?;
    Ok(rows.into_iter().next().map(|(_, at)| at.to_string()))
}
