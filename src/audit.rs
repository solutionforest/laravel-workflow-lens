//! Optional `workflow_lens_audit` table: who retried, cancelled, resumed or recovered what, and
//! the `workflow:recover` heartbeat. Without the table the dashboard works and records nothing.

use jiff::Timestamp;
use laravel::db::{self, AnyConnection, col};
use laravel::event::Event;
use laravel::schedule::TaskResult;

use crate::source::{AuditEntry, AuditRow};

const TABLE: &str = "workflow_lens_audit";
const HEARTBEAT: &str = "heartbeat";

/// `action`, `actor_ip`, `detail`, `created_at`, then the name (or `action` again).
type LogRow = (
    String,
    Option<String>,
    Option<String>,
    Timestamp,
    Option<String>,
);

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
                table.string("actor").nullable();
                table.text("detail").nullable();
                table.timestamp("created_at");
                table.index(["run_id", "id"]);
                table.index(["action", "created_at"]);
            })
            .await?;
    } else if !connection.schema().has_column(TABLE, "actor").await? {
        // A table made before authorization gates: add the name column.
        connection
            .schema()
            .alter(TABLE, |table| {
                table.string("actor").nullable();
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
    insert("", HEARTBEAT, None, None, None).await
}

async fn installed() -> laravel::Result<bool> {
    db::default_connection()?.schema().has_table(TABLE).await
}

async fn has_actor() -> laravel::Result<bool> {
    db::default_connection()?
        .schema()
        .has_column(TABLE, "actor")
        .await
}

async fn insert(
    run_id: &str,
    action: &str,
    actor_ip: Option<&str>,
    actor: Option<&str>,
    detail: Option<&str>,
) -> laravel::Result<()> {
    let mut values = db::values! {
        run_id: run_id,
        action: action,
        actor_ip: actor_ip,
        detail: detail,
        created_at: Timestamp::now(),
    };
    // Until the app migrates, an older table keeps working without the name.
    if let Some(actor) = actor
        && has_actor().await?
    {
        values = values.set("actor", actor.to_owned());
    }
    db::table(TABLE).insert(values).await?;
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
        entry.actor.as_deref(),
        entry.detail.as_deref(),
    )
    .await
}

pub(crate) async fn log(run_id: &str) -> laravel::Result<Vec<AuditRow>> {
    if !installed().await? {
        return Ok(Vec::new());
    }
    let actor = has_actor().await?;
    let mut columns = vec!["action", "actor_ip", "detail", "created_at"];
    // An older table has no name column; selecting `action` again keeps one row shape.
    columns.push(if actor { "actor" } else { "action" });
    let rows: Vec<LogRow> = db::table(TABLE)
        .select(columns)
        .filter(col("run_id").eq(run_id))
        .order_by(col("id"))
        .limit(200)
        .get()
        .await?;
    Ok(rows
        .into_iter()
        .map(|(action, actor_ip, detail, at, name)| AuditRow {
            action,
            actor_ip,
            actor: name.filter(|_| actor),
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
