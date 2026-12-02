//! Optional Laravel migration and event listeners for retained workflow summaries.

use std::collections::BTreeMap;

use jiff::{Timestamp, civil::Date, tz::TimeZone};
use laravel::config::{self, workflow::StoreConfig};
use laravel::db::{self, AnyConnection, Builder, col, exists, expr};
use laravel::event::{Dispatcher, Event};
use laravel::workflow::events::{RunCancelled, RunCompleted, RunFailed};
use laravel::workflow::{self, RunId};

use crate::laravel::{COLUMNS, RunTuple, row};
use crate::source::{HistoryQuery, HistoryRow, WORKFLOW_SAMPLE, WorkflowStats, WorkflowSummary};

const TABLE: &str = "workflow_lens_history";
const TERMINAL: [&str; 3] = ["completed", "failed", "cancelled"];

/// Create the history table and capture terminal runs still present in the workflow store.
/// Call from an application migration after creating Laravel's workflow tables.
pub async fn migrate(connection: &AnyConnection) -> laravel::Result<()> {
    // Connection migrations can be retried if the backfill was interrupted.
    if !connection.schema().has_table(TABLE).await? {
        connection
            .schema()
            .create(TABLE, |table| {
                table.string("id").length(36).primary();
                table.string("workflow");
                table.string("status").length(16);
                table.text("error").nullable();
                table.timestamp("wake_at").nullable();
                table.timestamp("created_at");
                table.timestamp("finished_at");
                table.big_integer("step_count");
                table.text("attributes");
                table.index(["workflow", "created_at"]);
                table.index(["created_at", "id"]);
            })
            .await?;
    }

    let config = config::config();
    let Some(StoreConfig::Database(store)) = config.workflow.stores.get(&config.workflow.default)
    else {
        return Err(laravel::Error::msg(
            "Workflow Lens history requires a database workflow store",
        ));
    };
    let mut last_id = None::<String>;
    loop {
        let mut runs = connection
            .table(store.runs_table.as_str())
            .filter(col("status").is_in(TERMINAL))
            .order_by("id")
            .limit(250);
        if let Some(last) = last_id {
            runs = runs.filter(col("id").gt(last));
        }
        let ids: Vec<String> = runs.pluck("id").await?;
        if ids.is_empty() {
            return Ok(());
        }
        for id in &ids {
            capture(connection, id.parse()?).await?;
        }
        last_id = ids.into_iter().last();
    }
}

/// Register in `Application::configure().with_events(...)` so workers and CLI commands capture runs.
pub fn listen(events: &mut Dispatcher) {
    events.listen(|event: Event<RunCompleted>| async move { record(event.run_id).await });
    events.listen(|event: Event<RunFailed>| async move { record(event.run_id).await });
    events.listen(|event: Event<RunCancelled>| async move { record(event.run_id).await });
}

async fn record(id: RunId) -> laravel::Result<()> {
    capture(&db::default_connection()?, id).await
}

async fn capture(connection: &AnyConnection, id: RunId) -> laravel::Result<()> {
    let Some(run) = workflow::find(id).await? else {
        return Ok(());
    };
    let Some(finished_at) = run.finished_at() else {
        return Ok(());
    };
    let status = run.status().to_string();
    if !TERMINAL.contains(&status.as_str()) {
        return Ok(());
    }

    // Retain searchable labels, plus summary metadata. Respect Laravel's purge of error data.
    let attributes = run
        .attributes()
        .iter()
        .map(|(key, value)| format!("{key}={value}\n"))
        .collect::<String>();
    let values = db::values! {
        workflow: run.workflow(),
        status: status,
        error: run.error(),
        wake_at: run.wake_at(),
        created_at: run.created_at(),
        finished_at: finished_at,
        step_count: run.steps().len() as i64,
        attributes: attributes,
    };
    let id = id.to_string();
    let insert = values.clone().set("id", id.clone());
    let history = connection.table(TABLE);
    if history.insert_or_ignore(insert).await? == 0 {
        // An older event or a repeat backfill must never replace a newer outcome for the same run.
        history
            .filter(col("id").eq(id) & col("finished_at").lt(finished_at))
            .update(values)
            .await?;
    }
    Ok(())
}

async fn installed() -> laravel::Result<bool> {
    db::default_connection()?.schema().has_table(TABLE).await
}

fn attributes_table() -> String {
    let config = config::config();
    match config.workflow.stores.get(&config.workflow.default) {
        Some(StoreConfig::Database(store)) => store.attributes_table.clone(),
        _ => "workflow_attributes".into(),
    }
}

fn filtered(mut rows: Builder, query: &HistoryQuery) -> laravel::Result<Builder> {
    if let Some(status) = &query.runs.status {
        rows = rows.filter(col("status").eq(status.as_str()));
    }
    if let Some(workflow) = &query.runs.workflow {
        rows = rows.filter(col("workflow").eq(workflow.as_str()));
    }
    let midnight = |date: Date| TimeZone::UTC.to_timestamp(date.at(0, 0, 0, 0));
    if let Some(from) = query.from {
        rows = rows.filter(col("created_at").ge(midnight(from)?));
    }
    if let Some(through) = query.through.and_then(|date| date.tomorrow().ok()) {
        rows = rows.filter(col("created_at").lt(midnight(through)?));
    }
    Ok(rows)
}

fn archive_only(runs_table: &str) -> Builder {
    let live = db::table(runs_table)
        .filter(col(format!("{runs_table}.id")).eq(col(format!("{TABLE}.id"))));
    db::table(TABLE).filter(!exists(live))
}

pub(crate) async fn search(
    runs_table: &str,
    query: HistoryQuery,
) -> laravel::Result<Vec<HistoryRow>> {
    let mut live = filtered(db::table(runs_table), &query)?;
    let mut archive = filtered(archive_only(runs_table), &query)?;
    if !query.search.is_empty() {
        let needle = &query.search;
        let attributes = attributes_table();
        let match_attribute = db::table(attributes.as_str()).filter(
            col(format!("{attributes}.run_id")).eq(col(format!("{runs_table}.id")))
                & (col("name").contains(needle) | col("value").contains(needle)),
        );
        live = live.filter(col("id").contains(needle) | exists(match_attribute));
        archive = archive.filter(col("id").contains(needle) | col("attributes").contains(needle));
    }
    let live = live
        .select(COLUMNS)
        .add_select([expr(None::<db::Expr>).alias("step_count")]);
    let rows = if installed().await? {
        db::union_all([live, archive.select(COLUMNS).add_select(["step_count"])])
    } else {
        live
    };
    let found: Vec<HistoryTuple> = rows
        .order_by(col("created_at").desc())
        .order_by(col("id").desc())
        .offset(query.offset as u64)
        .limit(query.runs.limit as u64)
        .get()
        .await?;
    Ok(found.into_iter().map(history_row).collect())
}

pub(crate) async fn workflows(runs_table: &str) -> laravel::Result<Vec<WorkflowSummary>> {
    let columns = ["workflow", "status", "created_at", "finished_at"];
    let live = db::table(runs_table).select(columns);
    let rows = if installed().await? {
        db::union_all([live, archive_only(runs_table).select(columns)])
    } else {
        live
    };
    let mut stats = BTreeMap::<String, WorkflowStats>::new();
    // Bounded like the dashboard: the newest runs only, so a large history never loads in full.
    let rows: Vec<(String, String, Timestamp, Option<Timestamp>)> = rows
        .order_by(col("created_at").desc())
        .limit(WORKFLOW_SAMPLE as u64)
        .get()
        .await?;
    for (workflow, status, created, finished) in rows {
        stats
            .entry(workflow)
            .or_default()
            .add(&status, created, finished);
    }
    Ok(stats
        .into_iter()
        .map(|(name, stats)| stats.summarize(name))
        .collect())
}

pub(crate) async fn archived_run(id: &str) -> laravel::Result<Option<HistoryRow>> {
    if !installed().await? {
        return Ok(None);
    }
    let found: Option<HistoryTuple> = db::table(TABLE)
        .select(COLUMNS)
        .add_select(["step_count"])
        .filter(col("id").eq(id))
        .first()
        .await?;
    Ok(found.map(history_row))
}

type HistoryTuple = (
    String,
    String,
    String,
    Option<String>,
    Option<Timestamp>,
    Timestamp,
    Option<Timestamp>,
    Option<i64>,
);

fn history_row(
    (id, workflow, status, error, wake, created, finished, archived_steps): HistoryTuple,
) -> HistoryRow {
    let run: RunTuple = (id, workflow, status, error, wake, created, finished);
    HistoryRow {
        run: row(run),
        archived_steps,
    }
}

#[cfg(all(test, feature = "sqlite"))]
mod tests {
    use laravel::Application;
    use laravel::config::database::ConnectionConfig;
    use laravel::queue::Queueable;
    use laravel::testing::{MakesConsoleRequests, RunsWorkflows};
    use laravel::time::ToSpan;
    use laravel::workflow::{Run, workflow};

    use super::*;
    use crate::RunQuery;

    mod schema {
        laravel::workflow::tables!();
    }

    #[derive(Queueable)]
    struct Order {
        fail: bool,
    }

    #[workflow(name = "order")]
    impl Order {
        async fn handle(self, run: &Run) -> laravel::Result<()> {
            run.set_attribute("channel", "partner_100%");
            run.step("charge", async {
                if self.fail {
                    return Err(laravel::Error::msg("Payment declined"));
                }
                Ok(())
            })
            .tries(1)
            .await
        }
    }

    #[derive(Queueable)]
    struct Reminder;

    #[workflow(name = "reminder")]
    impl Reminder {
        async fn handle(self, run: &Run) -> laravel::Result<()> {
            run.sleep(3.days()).await
        }
    }

    fn query(offset: usize, search: &str) -> HistoryQuery {
        HistoryQuery {
            runs: RunQuery {
                limit: 1,
                workflow: Some("order".into()),
                ..RunQuery::default()
            },
            from: Some("2025-01-02".parse().unwrap()),
            through: Some("2025-01-02".parse().unwrap()),
            search: search.into(),
            offset,
        }
    }

    #[tokio::test]
    async fn terminal_events_capture_searchable_summaries_that_survive_prune() -> laravel::Result<()>
    {
        let app = Application::configure()
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_env("WORKFLOW_STORE", "database")
            .with_config(|config, _| {
                config.database.default = "primary".into();
                config
                    .database
                    .connections
                    .insert("primary".into(), ConnectionConfig::new("sqlite::memory:"));
            })
            .with_events(|events, _| listen(events))
            .create();
        app.travel_to("2025-01-02T00:00:00Z".parse::<Timestamp>()?);
        app.scope(async || {
            let conn = db::default_connection()?;
            conn.transaction(schema::migrate).await?;
            assert!(search("workflow_runs", query(0, "")).await?.is_empty());
            migrate(&conn).await
        })
        .await?;

        let completed = app.workflow(Order { fail: false }).await;
        app.travel(1.hours());
        let failed = app.workflow(Order { fail: true }).await;
        let cancelled = app.workflow(Reminder).await;

        app.scope(async || {
            assert!(workflow::cancel(cancelled.id()).await?);
            assert_eq!(db::table(TABLE).count().await?, 3);

            // Prefer the live record while the original run exists.
            let mut active = query(0, "partner_100%");
            active.runs.status = Some("failed".into());
            assert_eq!(
                search("workflow_runs", active).await?[0].archived_steps,
                None
            );

            // Simulate an existing terminal run for an installation backfill.
            db::table(TABLE)
                .filter(col("id").eq(completed.id().to_string()))
                .delete()
                .await?;
            migrate(&db::default_connection()?).await?;
            assert_eq!(db::table(TABLE).count().await?, 3);
            Ok::<_, laravel::Error>(())
        })
        .await?;

        app.travel(1.hours());
        app.command("workflow:prune --hours=0")
            .await
            .assert_successful();
        app.scope(async || {
            assert!(workflow::find(failed.id()).await?.is_none());
            let first = search("workflow_runs", query(0, "partner_100%")).await?;
            assert_eq!(first[0].run.id, failed.id().to_string());
            assert_eq!(first[0].archived_steps, Some(1));
            assert!(
                first[0]
                    .run
                    .error
                    .as_deref()
                    .is_some_and(|s| s.contains("Payment declined"))
            );
            let second = search("workflow_runs", query(1, "partner_100%")).await?;
            assert_eq!(second[0].run.id, completed.id().to_string());
            assert!(
                search("workflow_runs", query(0, "partnerX100%"))
                    .await?
                    .is_empty()
            );
            let restored = archived_run(&cancelled.id().to_string()).await?.unwrap();
            assert_eq!(restored.run.status, "cancelled");
            let summaries = workflows("workflow_runs").await?;
            let order = &summaries[0];
            assert_eq!((order.total, order.success_rate), (2, Some(50.0)));
            assert_eq!(order.latest_failure, Some("2025-01-02T01:00:00Z".into()));
            Ok(())
        })
        .await
    }
}
