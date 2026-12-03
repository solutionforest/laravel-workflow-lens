//! Optional Laravel migration and event listeners for retained workflow summaries.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::RwLock;

use jiff::{SignedDuration, Timestamp, civil::Date, tz::TimeZone};
use laravel::config::{self, workflow::StoreConfig};
use laravel::db::{self, AnyConnection, Builder, col, exists, expr};
use laravel::event::{Dispatcher, Event};
use laravel::workflow::events::{RunCancelled, RunCompleted, RunFailed};
use laravel::workflow::{self, RunId};

use crate::laravel::{COLUMNS, RunTuple, row};
use crate::source::{HistoryQuery, HistoryRow, WORKFLOW_SAMPLE, WorkflowStats, WorkflowSummary};

const TABLE: &str = "workflow_lens_history";
/// The shortest retention accepted.
pub(crate) const MIN_RETENTION_DAYS: u32 = 7;
const TERMINAL: [&str; 3] = ["completed", "failed", "cancelled"];
/// The code version of this process, recorded on the runs it finishes.
static VERSION: RwLock<Option<String>> = RwLock::new(None);

/// Name the code this process runs, such as a git commit: `version(env!("GIT_SHA"))`. Runs that
/// finish or fail here are recorded with it, so a bad deploy stands out under Failures. Call it
/// in the builder your queue workers share; [`WorkflowLens::version`](crate::WorkflowLens::version)
/// does. An empty name records nothing.
pub fn version(name: impl Into<String>) {
    let name: String = name.into().trim().chars().take(64).collect();
    *VERSION
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = (!name.is_empty()).then_some(name);
}

fn current_version() -> Option<String> {
    VERSION
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Add the version column to a history table made before versions were recorded.
///
/// # Errors
///
/// Fails if the schema can't be read or changed.
pub async fn add_version_column(connection: &AnyConnection) -> laravel::Result<()> {
    if connection.schema().has_table(TABLE).await?
        && !connection.schema().has_column(TABLE, "version").await?
    {
        connection
            .schema()
            .alter(TABLE, |table| {
                table.string("version").length(64).nullable();
            })
            .await?;
    }
    Ok(())
}

fn cutoff(days: u32, now: Timestamp) -> Timestamp {
    now - SignedDuration::from_hours(i64::from(days) * 24)
}

/// How many summaries finished more than `days` ago; `None` without a history table.
pub(crate) async fn expired(days: u32) -> laravel::Result<Option<u64>> {
    if !installed().await? {
        return Ok(None);
    }
    let rows = db::table(TABLE).filter(col("finished_at").lt(cutoff(days, Timestamp::now())));
    Ok(Some(if days == 0 { 0 } else { rows.count().await? }))
}

/// Delete history summaries older than the retention set in Settings. Does nothing when retention
/// is off (the default). It deletes only this dashboard's `workflow_lens_history` rows: never the
/// framework's workflow tables, the recovery log or the metrics.
///
/// [`WorkflowLens`](crate::WorkflowLens) schedules it daily; to do so yourself:
///
/// ```no_run
/// laravel::Application::configure().with_schedule(|schedule, _| {
///     schedule
///         .call(laravel_workflow_lens::history::prune_expired)
///         .daily();
/// });
/// ```
///
/// # Errors
///
/// Fails if the history table can't be changed.
pub async fn prune_expired() -> laravel::Result<()> {
    prune(crate::laravel::active_settings().history_retention_days).await?;
    Ok(())
}

pub(crate) async fn prune(days: u32) -> laravel::Result<u64> {
    // A hand-edited file must not be able to wipe recent history.
    if days < MIN_RETENTION_DAYS || !installed().await? {
        return Ok(0);
    }
    db::table(TABLE)
        .filter(col("finished_at").lt(cutoff(days, Timestamp::now())))
        .delete()
        .await
}

/// The recorded version of each of `ids` that has one.
pub(crate) async fn versions(ids: &[String]) -> laravel::Result<BTreeMap<String, String>> {
    let mut found = BTreeMap::new();
    let connection = db::default_connection()?;
    if ids.is_empty()
        || !installed().await?
        || !connection.schema().has_column(TABLE, "version").await?
    {
        return Ok(found);
    }
    // In chunks, to stay under the database's bound-parameter limit.
    for chunk in ids.chunks(500) {
        let rows: Vec<(String, String)> = db::table(TABLE)
            .select(["id", "version"])
            .filter(col("id").is_in(chunk.to_vec()) & !col("version").is_null())
            .get()
            .await?;
        found.extend(rows);
    }
    Ok(found)
}

/// Create the history table and capture terminal runs still present in the workflow store.
/// Call from an application migration after creating Laravel's workflow tables.
///
/// # Errors
///
/// Fails if the table can't be created or the backfill can't read a run.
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
    add_version_column(connection).await?;

    // Backfill the runs the store already finished. Nothing to backfill with another store, or
    // when this migration runs before the app's own workflow tables exist.
    let config = config::config();
    let Some(StoreConfig::Database(store)) = config.workflow.stores.get(&config.workflow.default)
    else {
        return Ok(());
    };
    if !connection.schema().has_table(&store.runs_table).await? {
        return Ok(());
    }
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
            // Which code finished an older run is not known, so no version is claimed for it.
            capture(connection, id.parse()?, None).await?;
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
    capture(&db::default_connection()?, id, current_version()).await
}

async fn capture(
    connection: &AnyConnection,
    id: RunId,
    version: Option<String>,
) -> laravel::Result<()> {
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
        .fold(String::new(), |mut text, (key, value)| {
            let _ = writeln!(text, "{key}={value}");
            text
        });
    let values = db::values! {
        workflow: run.workflow(),
        status: status,
        error: run.error(),
        wake_at: run.wake_at(),
        created_at: run.created_at(),
        finished_at: finished_at,
        step_count: crate::timeline::to_i64(run.steps().len()),
        attributes: attributes,
    };
    let mut values = values;
    // Until the app migrates, an older table keeps working without the version.
    if connection.schema().has_column(TABLE, "version").await? {
        values = values.set("version", version);
    }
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

/// `*` becomes `%`; the characters `like` treats specially match only themselves.
fn like_pattern(filter: &str) -> String {
    filter
        .chars()
        .flat_map(|c| match c {
            '*' => [None, Some('%')],
            '%' | '_' | '\\' => [Some('\\'), Some(c)],
            c => [None, Some(c)],
        })
        .flatten()
        .collect()
}

fn filtered(mut rows: Builder, query: &HistoryQuery) -> laravel::Result<Builder> {
    if let Some(status) = &query.runs.status {
        rows = rows.filter(col("status").eq(status.as_str()));
    }
    if let Some(workflow) = &query.runs.workflow {
        rows = if workflow.contains('*') {
            rows.filter(col("workflow").like(like_pattern(workflow)))
        } else {
            rows.filter(col("workflow").eq(workflow.as_str()))
        };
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
    for (name, value) in &query.attributes {
        let attributes = attributes_table();
        let exact = db::table(attributes.as_str()).filter(
            col(format!("{attributes}.run_id")).eq(col(format!("{runs_table}.id")))
                & col("name").eq(name.as_str())
                & col("value").eq(value.as_str()),
        );
        live = live.filter(exists(exact));
        // An archived run keeps its attributes as `name=value` lines.
        let pair = format!("{name}={value}\n");
        archive = archive.filter(
            col("attributes").starts_with(&pair) | col("attributes").contains(format!("\n{pair}")),
        );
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

#[cfg(all(test, any(feature = "sqlite", feature = "mysql", feature = "postgres")))]
mod tests {
    use laravel::queue::Queueable;
    use laravel::testing::{MakesConsoleRequests, RunsWorkflows};
    use laravel::time::ToSpan;
    use laravel::workflow::{Run, workflow};

    use super::*;
    use crate::RunQuery;
    use crate::test_db;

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
            from: Some(jiff::civil::date(2025, 1, 2)),
            through: Some(jiff::civil::date(2025, 1, 2)),
            search: search.into(),
            attributes: Vec::new(),
            offset,
        }
    }

    /// Runs finished in 2025 are old by any retention.
    async fn assert_retention() -> laravel::Result<()> {
        let total = db::table(TABLE).count().await?;
        for refused in [0, 1, 6] {
            assert_eq!(prune(refused).await?, 0, "{refused} days");
        }
        assert_eq!(expired(0).await?, Some(0));
        assert_eq!(expired(7).await?, Some(total));
        // Retention longer than their age keeps them, and counting deleted nothing.
        assert_eq!(prune(36_500).await?, 0);
        assert_eq!(db::table(TABLE).count().await?, total);
        Ok(())
    }

    /// Old rows go; one dated now stays.
    async fn assert_prune() -> laravel::Result<()> {
        // The test clock is in 2025; retention compares with the real time.
        db::table(TABLE)
            .insert(db::values! {
                id: "recent",
                workflow: "order",
                status: "completed",
                created_at: Timestamp::now(),
                finished_at: Timestamp::now(),
                step_count: 0_i64,
                attributes: "",
            })
            .await?;
        let total = db::table(TABLE).count().await?;
        assert_eq!(prune(7).await?, total - 1);
        let left: Vec<String> = db::table(TABLE).pluck("id").await?;
        assert_eq!(left, ["recent"]);
        Ok(())
    }

    async fn assert_versions(completed: &str, failed: &str) -> laravel::Result<()> {
        let ids = vec![
            completed.to_owned(),
            failed.to_owned(),
            "missing".to_owned(),
        ];
        let found = versions(&ids).await?;
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[completed], "v1");
        assert_eq!(found[failed], "v2");
        // A table from before the column keeps working, then gains it.
        let connection = db::default_connection()?;
        connection
            .schema()
            .alter(TABLE, |table| {
                table.drop_column("version");
            })
            .await?;
        assert!(versions(&ids).await?.is_empty());
        capture(&connection, failed.parse()?, Some("v3".into())).await?;
        add_version_column(&connection).await?;
        add_version_column(&connection).await?;
        assert!(versions(&ids).await?.is_empty());
        Ok(())
    }

    /// `page` skips that many of the two `order` runs, which exist live or archived.
    async fn assert_advanced(page: usize) -> laravel::Result<()> {
        let ask = |workflow: &str, key: &str, value: &str| {
            let mut q = query(page, "");
            q.runs.workflow = Some(workflow.into());
            q.attributes = vec![(key.into(), value.into())];
            q
        };
        let found = search("workflow_runs", ask("ORD*", "channel", "partner_100%")).await?;
        assert_eq!(found.len(), 1, "wildcard and attribute");
        for (workflow, key, value) in [
            ("ord_r*", "channel", "partner_100%"),
            ("order", "channel", "partner"),
            ("order", "annel", "partner_100%"),
            ("order", "channel", "partnerX100%"),
        ] {
            let found = search("workflow_runs", ask(workflow, key, value)).await?;
            assert!(found.is_empty(), "{workflow} {key}:{value}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn terminal_events_capture_searchable_summaries_that_survive_prune() -> laravel::Result<()>
    {
        let (builder, _guard) = test_db::builder().await;
        let app = builder.with_events(|events, _| listen(events)).create();
        app.travel_to("2025-01-02T00:00:00Z".parse::<Timestamp>()?);
        app.scope(async || {
            test_db::fresh().await?;
            let conn = db::default_connection()?;
            assert!(search("workflow_runs", query(0, "")).await?.is_empty());
            migrate(&conn).await
        })
        .await?;

        version("v1");
        let completed = app.workflow(Order { fail: false }).await;
        app.travel(1.hours());
        version("v2");
        let failed = app.workflow(Order { fail: true }).await;
        let cancelled = app.workflow(Reminder).await;

        app.scope(async || {
            assert!(workflow::cancel(cancelled.id()).await?);
            assert_eq!(db::table(TABLE).count().await?, 3);

            // Exact attributes and wildcards, on live rows.
            assert_advanced(0).await?;

            assert_versions(&completed.id().to_string(), &failed.id().to_string()).await?;
            assert_retention().await?;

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
            // Exact attributes and wildcards, on the archive.
            assert_advanced(1).await?;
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
            // Last, because it empties what the checks above read.
            assert_prune().await?;
            Ok(())
        })
        .await
    }
}
