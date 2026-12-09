//! Laravel Rust adapter: mounts the dashboard on the app's router and reads runs through the
//! configured workflow `Store`, so any store works (database, memory, custom).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use jiff::{SignedDuration, Timestamp};
use laravel::config::queue::FailedJobs;
use laravel::db::{self, col};
use laravel::prelude::*;
use laravel::view::Html;
use laravel::workflow::{self, RunId};

use crate::audit;
use crate::bulk;
use crate::history;
use crate::metrics;
use crate::panel::{Panel, Req};
use crate::paused;
use crate::payload::Payload;
use crate::queues::{QueueFacts, Sizes};
use crate::rules::{Actor, Settings};
use crate::settings::{FileSettings, SettingsStore};
use crate::source::{
    AuditEntry, AuditRow, BoxFuture, BulkProgress, BulkRequest, Failure, Failures, HistoryQuery,
    HistoryRow, MetricSeries, PAUSED_LIMIT, Paused, PausedEntry, RunQuery, RunRow, Source,
    SourceResult, StepRow, WORKFLOW_SAMPLE, WorkflowSummary,
};
use crate::workers;

/// How the app mounts the dashboard.
#[derive(Debug, Clone)]
pub struct Config {
    /// URL prefix, `/workflows` by default.
    pub prefix: String,
    /// Where the settings panel saves changes.
    pub settings_path: PathBuf,
    /// The workflow waits table, `workflow_waits` unless renamed.
    pub waits_table: String,
    /// The workflow steps table, `workflow_steps` unless renamed.
    pub steps_table: String,
    /// The workflow runs table, `workflow_runs` unless the app's workflow config renames it.
    pub runs_table: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            prefix: "/workflows".into(),
            settings_path: "storage/app/workflow-lens.json".into(),
            runs_table: "workflow_runs".into(),
            steps_table: "workflow_steps".into(),
            waits_table: "workflow_waits".into(),
        }
    }
}

static PANEL: OnceLock<Panel> = OnceLock::new();
static WAITS_TABLE: OnceLock<String> = OnceLock::new();
static SETTINGS_PATH: OnceLock<PathBuf> = OnceLock::new();
static GATE: OnceLock<Gate> = OnceLock::new();
static IGNORE_IP_RULES: OnceLock<()> = OnceLock::new();

/// What an authorization gate returns: who this is, or `None` to refuse.
pub type GateFuture<'a> = BoxFuture<'a, laravel::Result<Option<Actor>>>;

pub(crate) type Gate = Arc<dyn for<'a> Fn(&'a Request) -> GateFuture<'a> + Send + Sync>;

/// Decide who may open the dashboard, with your app's own authentication and policies. Call it
/// before [`mount`], and mount in `routing.web` so the session is available.
/// [`WorkflowLens::authorize`](crate::WorkflowLens::authorize) does both for you.
///
/// The IP rules still apply unless you also call [`ignore_ip_rules`]. The Prometheus endpoint
/// and static assets don't ask the gate, because a scraper has no session.
pub fn authorize<F>(gate: F)
where
    F: for<'a> Fn(&'a Request) -> GateFuture<'a> + Send + Sync + 'static,
{
    set_gate(Arc::new(gate));
}

pub(crate) fn set_gate(gate: Gate) {
    // The dashboard mounts once per process, so the first gate wins.
    let _ = GATE.set(gate);
}

/// Let the gate alone decide who gets in. Call before [`mount`]. It has no effect without a gate,
/// so removing the gate can never open the dashboard to everyone.
pub fn ignore_ip_rules() {
    let _ = IGNORE_IP_RULES.set(());
}

/// Register the dashboard. Call it from the app's routes, e.g. `laravel_workflow_lens::mount(route, Config::default())`.
///
/// # Panics
///
/// Panics if called twice: one app mounts one dashboard.
pub fn mount(route: &mut Router, config: Config) {
    let _ = SETTINGS_PATH.set(config.settings_path.clone());
    let store = Box::new(FileSettings(config.settings_path.clone()));
    mount_with_store(route, config, store);
}

/// Register the dashboard with a custom [`SettingsStore`], such as
/// [`ReadOnlySettings`](crate::ReadOnlySettings) for a locked public demo.
///
/// # Panics
///
/// Panics if called twice: one app mounts one dashboard.
pub fn mount_with_store(route: &mut Router, config: Config, store: Box<dyn SettingsStore>) {
    use_tables(&config);
    let _ = WAITS_TABLE.set(config.waits_table);
    let panel = Panel::new(
        &config.prefix,
        &config.runs_table,
        &config.steps_table,
        Arc::new(DbSource),
        store,
    );
    let panel = if IGNORE_IP_RULES.get().is_some() && GATE.get().is_some() {
        panel.without_ip_rules()
    } else {
        panel
    };
    assert!(
        PANEL.set(panel).is_ok(),
        "laravel_workflow_lens::mount was called twice"
    );
    route.prefix(&config.prefix).group(|route| {
        route.get("/", show);
        route.get("/{*path}", show);
        route.post("/{*path}", save);
    });
}

#[laravel::input]
struct PostForm {
    enabled: Option<String>,
    read_only: Option<String>,
    prometheus: Option<String>,
    alerts_enabled: Option<String>,
    slack_webhook: Option<String>,
    mail_to: Option<String>,
    workflow_rules: Option<String>,
    pagerduty_key: Option<String>,
    webhook_url: Option<String>,
    failure_rate_percent: Option<String>,
    min_runs: Option<String>,
    overdue_threshold: Option<String>,
    heartbeat_max_age_minutes: Option<String>,
    cooldown_minutes: Option<String>,
    rules: Option<String>,
    history_retention_days: Option<String>,
    expected: Option<String>,
    trace_url: Option<String>,
    name: Option<String>,
    show_payloads: Option<String>,
    mask: Option<String>,
    token: Option<String>,
    value: Option<String>,
    action: Option<String>,
    ids: Option<String>,
    status: Option<String>,
    from: Option<String>,
    through: Option<String>,
    search: Option<String>,
    page: Option<String>,
    workflow: Option<String>,
}

async fn show(request: Request) -> laravel::Result<Response> {
    respond(&request, BTreeMap::new()).await
}

async fn save(mut request: Request) -> laravel::Result<Response> {
    request.load_input().await?;
    let form = request.parse::<PostForm>()?;
    let mut fields = BTreeMap::new();
    for (name, value) in [
        ("enabled", form.enabled),
        ("read_only", form.read_only),
        ("prometheus", form.prometheus),
        ("show_payloads", form.show_payloads),
        ("mask", form.mask),
        ("alerts_enabled", form.alerts_enabled),
        ("slack_webhook", form.slack_webhook),
        ("mail_to", form.mail_to),
        ("workflow_rules", form.workflow_rules),
        ("pagerduty_key", form.pagerduty_key),
        ("webhook_url", form.webhook_url),
        ("failure_rate_percent", form.failure_rate_percent),
        ("min_runs", form.min_runs),
        ("overdue_threshold", form.overdue_threshold),
        ("heartbeat_max_age_minutes", form.heartbeat_max_age_minutes),
        ("cooldown_minutes", form.cooldown_minutes),
        ("rules", form.rules),
        ("history_retention_days", form.history_retention_days),
        ("expected", form.expected),
        ("trace_url", form.trace_url),
        ("name", form.name),
        ("token", form.token),
        ("value", form.value),
        ("action", form.action),
        ("ids", form.ids),
        ("status", form.status),
        ("from", form.from),
        ("through", form.through),
        ("search", form.search),
        ("page", form.page),
        ("workflow", form.workflow),
    ] {
        if let Some(value) = value {
            fields.insert(name.to_owned(), value);
        }
    }
    // The settings form always sends `rules`; an empty box means "no rules".
    if request.path().ends_with("/settings") {
        fields.entry("rules".to_owned()).or_default();
    }
    respond(&request, fields).await
}

async fn respond(request: &Request, form: BTreeMap<String, String>) -> laravel::Result<Response> {
    let panel = PANEL.get().expect("mount ran before the first request");
    let prefix = panel.base_path();
    let path = request.path().strip_prefix(prefix).unwrap_or("/");
    let query = request.uri().query().map_or_default(|q| {
        q.split('&')
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (decode(k), decode(v)))
            .collect()
    });
    let path = if path.is_empty() { "/" } else { path };
    let actor = match GATE.get() {
        // A scraper has no session; `/metrics` keeps its own switch and the IP rules. Without
        // IP rules there would be nothing left to guard it, so then the gate is asked.
        Some(_)
            if path.starts_with("/assets/")
                || (path == "/metrics" && IGNORE_IP_RULES.get().is_none()) =>
        {
            Actor::anonymous()
        }
        Some(gate) => match gate(request).await? {
            Some(actor) => actor,
            None => return Ok((StatusCode::FORBIDDEN, "Forbidden").into_response()),
        },
        None => Actor::anonymous(),
    };
    let resp = panel
        .handle(Req {
            actor,
            method: request.method().to_string(),
            path: path.into(),
            query,
            form,
            ip: request.ip(),
            htmx: request.header("hx-request").is_some(),
        })
        .await;
    let status = StatusCode::from_u16(resp.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut response = (status, Html::raw(resp.body)).into_response();
    response.headers_mut().insert(
        "content-type",
        resp.content_type.parse().expect("static header"),
    );
    response
        .headers_mut()
        .insert("cache-control", "no-store".parse().expect("static header"));
    if resp.status == 200
        && let Some(name) = path.strip_prefix("/export/")
        && matches!(name, "runs.csv" | "runs.json")
    {
        response.headers_mut().insert(
            "content-disposition",
            format!("attachment; filename=\"{name}\"")
                .parse()
                .expect("a name from a fixed list"),
        );
    }
    Ok(response)
}

fn decode(text: &str) -> String {
    let bytes = text.replace('+', " ").into_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(&String::from_utf8_lossy(&bytes[i + 1..i + 3]), 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Reads the workflow tables. The framework's `Store::list` can't be called from outside it (its
/// `Filter` is `#[non_exhaustive]` with no constructor), so listing queries the tables directly.
/// Run detail goes through the public `workflow::find`, which works with any store.
#[derive(Debug, Clone, Copy, Default)]
pub struct DbSource;

pub(crate) type RunTuple = (
    String,
    String,
    String,
    Option<String>,
    Option<Timestamp>,
    Timestamp,
    Option<Timestamp>,
);
pub(crate) const COLUMNS: [&str; 7] = [
    "id",
    "workflow",
    "status",
    "error",
    "wake_at",
    "created_at",
    "finished_at",
];

/// The runs and steps tables, also for processes that serve no routes, such as queue workers.
static TABLES: OnceLock<(String, String)> = OnceLock::new();

pub(crate) fn use_tables(config: &Config) {
    let _ = TABLES.set((config.runs_table.clone(), config.steps_table.clone()));
}

fn table() -> &'static str {
    TABLES.get().map_or("workflow_runs", |t| &t.0)
}

/// Where settings are saved, for processes that run schedules but never mount routes.
pub(crate) fn use_settings_path(path: &std::path::Path) {
    let _ = SETTINGS_PATH.set(path.to_path_buf());
}

pub(crate) fn runs_table() -> &'static str {
    table()
}

pub(crate) fn active_settings() -> Settings {
    if let Some(path) = SETTINGS_PATH.get() {
        return FileSettings(path.clone()).load();
    }
    if let Some(panel) = PANEL.get() {
        return panel.settings();
    }
    FileSettings(Config::default().settings_path).load()
}

fn steps_table() -> &'static str {
    TABLES.get().map_or("workflow_steps", |t| &t.1)
}

fn waits_table() -> &'static str {
    WAITS_TABLE.get().map_or("workflow_waits", String::as_str)
}

type EntryTuple = (
    String,
    String,
    String,
    String,
    i64,
    Option<String>,
    Option<Timestamp>,
    Timestamp,
);

pub(crate) fn row(
    (id, workflow, status, error, wake_at, created_at, finished_at): RunTuple,
) -> RunRow {
    RunRow {
        id,
        workflow,
        status,
        error,
        wake_at: wake_at.map(|t| t.to_string()),
        created_at: created_at.to_string(),
        finished_at: finished_at.map(|t| t.to_string()),
        waiting_for: Vec::new(),
    }
}

/// Stands in for the framework's private advance job (`laravel-rust` 0.3.0): the same name and
/// data, so a worker runs the framework's own handler for it. Not registered with `#[job]`, so
/// it never claims the name; `handle` only runs if the framework stops registering that name.
#[derive(serde::Serialize, serde::Deserialize, laravel::queue::Queueable)]
struct Advance {
    run_id: RunId,
}

impl laravel::queue::Job for Advance {
    const NAME: &'static str = "laravel.workflow.advance.v1";

    #[allow(
        clippy::unused_async_trait_impl,
        reason = "the trait method is async; this stand-in never awaits"
    )]
    async fn handle(self, _: &laravel::queue::Attempt) -> laravel::Result<()> {
        Err(laravel::Error::msg(
            "workflow-lens: the framework no longer handles `laravel.workflow.advance.v1`",
        ))
    }
}

/// Queue the job that advances `id`, through the framework's own dispatch, on the run's
/// connection and queue, as the framework does when a run wakes. Works with every queue driver.
async fn queue_advance(id: RunId) -> laravel::Result<bool> {
    let key = id.to_string();
    let rows: Vec<(String, String, String)> = db::table(table())
        .select(["workflow", "connection", "queue"])
        .filter(col("id").eq(key))
        .limit(1)
        .get()
        .await?;
    let Some((workflow, connection, queue)) = rows.into_iter().next() else {
        return Ok(false);
    };
    laravel::queue::dispatch(Advance { run_id: id })
        .on_connection(connection)
        .on_queue(queue)
        .display_name(format!("workflow {workflow}"))
        .await?;
    Ok(true)
}

/// The queues unfinished runs use plus the ones workers serve, each with what the framework's
/// queue manager can count.
async fn queue_facts() -> laravel::Result<Vec<QueueFacts>> {
    let mut names: BTreeSet<(String, String)> = db::table(table())
        .select(["connection", "queue"])
        .filter(col("status").is_in(["pending", "running", "waiting"]))
        .distinct()
        .limit(100)
        .get()
        .await?
        .into_iter()
        .collect();
    let workers = workers::all().await?;
    names.extend(
        workers
            .iter()
            .flatten()
            .map(|(connection, queue, _)| (connection.clone(), queue.clone())),
    );

    let config = laravel::config();
    let failed = match &config.queue.failed {
        FailedJobs::Database(failed) => {
            let connection = match &failed.connection {
                Some(name) => db::connection(name)?,
                None => db::default_connection()?,
            };
            connection
                .schema()
                .has_table(failed.table.as_str())
                .await?
                .then_some((connection, failed.table.clone()))
        }
        _ => None,
    };

    let manager = laravel::queue::manager();
    let mut facts = Vec::new();
    for (connection, queue) in names {
        // A queue whose backend is down or no longer configured still gets its row.
        let sizes = manager.sizes(&connection, &queue).await.ok().flatten();
        let failed_jobs = match &failed {
            Some((database, table)) => Some(
                database
                    .table(table.as_str())
                    .filter(
                        col("connection").eq(connection.as_str()) & col("queue").eq(queue.as_str()),
                    )
                    .count()
                    .await?,
            ),
            None => None,
        };
        facts.push(QueueFacts {
            workers: workers.as_ref().map(|all| {
                all.iter()
                    .filter(|(c, q, _)| *c == connection && *q == queue)
                    .map(|(_, _, seen)| seen.to_string())
                    .collect()
            }),
            sizes: sizes.map(|s| Sizes {
                pending: s.pending,
                delayed: s.delayed,
                running: s.reserved,
                oldest: s.oldest_pending.map(|t| t.to_string()),
            }),
            failed_jobs,
            connection,
            queue,
        });
    }
    Ok(facts)
}

type PayloadRow = (String, String, Option<String>, String, bool);

/// The run's stored JSON. Reads only the `logged` half of the context: what an app marked hidden
/// stays in the database.
async fn stored_payload(id: &str) -> laravel::Result<Option<Payload>> {
    let rows: Vec<PayloadRow> = db::table(table())
        .select(["input", "context", "output", "status", "purge_data"])
        .filter(col("id").eq(id))
        .limit(1)
        .get()
        .await?;
    let Some((input, context, output, status, purge)) = rows.into_iter().next() else {
        return Ok(None);
    };
    let logged = serde_json::from_str::<serde_json::Value>(&context)
        .ok()
        .and_then(|mut context| context.get_mut("logged").map(serde_json::Value::take))
        .filter(|logged| logged.as_object().is_some_and(|map| !map.is_empty()));
    let steps: Vec<(String, Option<String>)> = db::table(steps_table())
        .select(["name", "output"])
        .filter(col("run_id").eq(id) & !col("output").is_null())
        .order_by(col("started_at"))
        .limit(200)
        .get()
        .await?;
    let purged = purge && !["pending", "running", "waiting"].contains(&status.as_str());
    Ok(Some(Payload {
        input: (!purged).then_some(input),
        context: logged.map(|logged| logged.to_string()),
        output: output.filter(|output| output != "null"),
        steps: steps
            .into_iter()
            .filter_map(|(name, output)| Some((name, output?)))
            // A step that returns nothing stores `null`.
            .filter(|(_, output)| output != "null")
            .collect(),
        purged,
    }))
}

impl Source for DbSource {
    fn runs(&self, query: RunQuery) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        Box::pin(async move {
            let mut runs = db::table(table()).select(COLUMNS);
            if let Some(status) = query.status {
                runs = runs.filter(col("status").eq(status));
            }
            if let Some(workflow) = query.workflow {
                runs = runs.filter(col("workflow").eq(workflow));
            }
            let rows: Vec<RunTuple> = runs
                .order_by(col("id").desc())
                .limit(query.limit as u64)
                .get()
                .await
                .map_err(|e| e.to_string())?;
            Ok(rows.into_iter().map(row).collect())
        })
    }

    fn history(&self, query: HistoryQuery) -> BoxFuture<'_, SourceResult<Vec<HistoryRow>>> {
        Box::pin(async move {
            history::search(table(), query)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn workflows(&self) -> BoxFuture<'_, SourceResult<Vec<WorkflowSummary>>> {
        Box::pin(async { history::workflows(table()).await.map_err(|e| e.to_string()) })
    }

    fn archived_run(&self, id: &str) -> BoxFuture<'_, SourceResult<Option<HistoryRow>>> {
        let id = id.to_owned();
        Box::pin(async move { history::archived_run(&id).await.map_err(|e| e.to_string()) })
    }

    fn run(&self, id: &str) -> BoxFuture<'_, SourceResult<Option<crate::source::RunDetail>>> {
        let id = id.parse::<RunId>();
        Box::pin(async move {
            let Ok(id) = id else { return Ok(None) };
            let Some(info) = workflow::find(id).await.map_err(|e| e.to_string())? else {
                return Ok(None);
            };
            let run = RunRow {
                id: info.id().to_string(),
                workflow: info.workflow().to_owned(),
                status: info.status().to_string(),
                error: info.error().map(str::to_owned),
                wake_at: info.wake_at().map(|time| time.to_string()),
                created_at: info.created_at().to_string(),
                finished_at: info.finished_at().map(|time| time.to_string()),
                waiting_for: info.waiting_for().map(str::to_owned).collect(),
            };
            let steps = info
                .steps()
                .iter()
                .map(|step| StepRow {
                    kind: step.kind().as_str().to_owned(),
                    name: step.name().to_owned(),
                    status: step.status().as_str().to_owned(),
                    tries: step.tries(),
                    output: None,
                    error: step.error().map(str::to_owned),
                    wake_at: step.wake_at().map(|time| time.to_string()),
                    started_at: Some(step.started_at().to_string()),
                    finished_at: step.finished_at().map(|time| time.to_string()),
                    timed_out: step.timed_out(),
                })
                .collect();
            Ok(Some((run, steps)))
        })
    }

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
            let mut steps = BTreeMap::new();
            // In chunks, to stay under the database's bound-parameter limit.
            for chunk in runs.chunks(500) {
                let ids: Vec<&str> = chunk.iter().map(|run| run.id.as_str()).collect();
                let rows: Vec<(String, String, Option<String>)> = db::table(steps_table())
                    .select(["run_id", "name", "error"])
                    .filter(col("status").eq("failed") & col("run_id").is_in(ids))
                    .get()
                    .await
                    .map_err(|e| e.to_string())?;
                steps.extend(
                    rows.into_iter()
                        .map(|(id, name, error)| (id, (name, error))),
                );
            }
            let failures = runs
                .into_iter()
                .map(|run| {
                    let (step, error) = steps
                        .remove(&run.id)
                        .map_or((None, None), |(name, error)| (Some(name), error));
                    Failure { run, step, error }
                })
                .collect();
            Ok(Failures { failures, capped })
        })
    }

    /// The framework's advance job is private, so this dispatches a stand-in with the same name and
    /// data, which the worker runs with the framework's own handler.
    fn requeue(&self, id: &str) -> BoxFuture<'_, SourceResult<bool>> {
        let id = id.parse::<RunId>();
        Box::pin(async move {
            let Ok(id) = id else { return Ok(false) };
            queue_advance(id).await.map_err(|e| e.to_string())
        })
    }

    fn lease_lost(&self, ids: Vec<String>) -> BoxFuture<'_, SourceResult<Vec<String>>> {
        Box::pin(async move {
            if ids.is_empty() {
                return Ok(Vec::new());
            }
            db::table(table())
                .filter(
                    col("id").is_in(ids)
                        & col("status").eq("running")
                        & (col("leased_until").is_null()
                            | col("leased_until").le(Timestamp::now())),
                )
                .pluck("id")
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn audit(&self, entry: AuditEntry) -> BoxFuture<'_, SourceResult<()>> {
        Box::pin(async move { audit::write(entry).await.map_err(|e| e.to_string()) })
    }

    fn audit_log(&self, run_id: &str) -> BoxFuture<'_, SourceResult<Vec<AuditRow>>> {
        let run_id = run_id.to_owned();
        Box::pin(async move { audit::log(&run_id).await.map_err(|e| e.to_string()) })
    }

    fn last_recover(&self) -> BoxFuture<'_, SourceResult<Option<String>>> {
        Box::pin(async { audit::last_recover().await.map_err(|e| e.to_string()) })
    }

    fn metrics(
        &self,
        workflow: Option<String>,
        hours: u32,
    ) -> BoxFuture<'_, SourceResult<MetricSeries>> {
        Box::pin(async move {
            metrics::load(table(), workflow.as_deref(), hours)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn bulk_start(&self, request: BulkRequest) -> BoxFuture<'_, SourceResult<Option<String>>> {
        Box::pin(async move {
            bulk::start(request)
                .await
                .map(Some)
                .map_err(|e| e.to_string())
        })
    }

    fn bulk_progress(&self, id: &str) -> BoxFuture<'_, SourceResult<Option<BulkProgress>>> {
        let id = id.to_owned();
        Box::pin(async move { bulk::progress(&id).await.map_err(|e| e.to_string()) })
    }

    fn bulk_cancel(&self, id: &str) -> BoxFuture<'_, SourceResult<bool>> {
        let id = id.to_owned();
        Box::pin(async move { bulk::cancel(&id).await.map_err(|e| e.to_string()) })
    }

    fn expired_history(&self, days: u32) -> BoxFuture<'_, SourceResult<Option<u64>>> {
        Box::pin(async move { history::expired(days).await.map_err(|e| e.to_string()) })
    }

    fn versions(&self, ids: Vec<String>) -> BoxFuture<'_, SourceResult<BTreeMap<String, String>>> {
        Box::pin(async move { history::versions(&ids).await.map_err(|e| e.to_string()) })
    }

    fn payload(&self, id: &str) -> BoxFuture<'_, SourceResult<Option<Payload>>> {
        let id = id.to_owned();
        Box::pin(async move { stored_payload(&id).await.map_err(|e| e.to_string()) })
    }

    fn queues(&self) -> BoxFuture<'_, SourceResult<Vec<QueueFacts>>> {
        Box::pin(async { queue_facts().await.map_err(|e| e.to_string()) })
    }

    fn paused(&self) -> BoxFuture<'_, SourceResult<Paused>> {
        Box::pin(async move {
            let mut runs: Vec<RunTuple> = db::table(table())
                .select(COLUMNS)
                .filter(col("status").is_in(["pending", "waiting"]))
                .order_by(col("id").desc())
                .limit(PAUSED_LIMIT as u64 + 1)
                .get()
                .await
                .map_err(|e| e.to_string())?;
            let capped = runs.len() > PAUSED_LIMIT;
            runs.truncate(PAUSED_LIMIT);
            let runs: BTreeMap<String, RunRow> = runs
                .into_iter()
                .map(row)
                .map(|run| (run.id.clone(), run))
                .collect();
            if runs.is_empty() {
                return Ok(Paused::default());
            }
            let ids: Vec<&str> = runs.keys().map(String::as_str).collect();
            let entries: Vec<EntryTuple> = db::table(steps_table())
                .select([
                    "run_id",
                    "kind",
                    "name",
                    "status",
                    "tries",
                    "error",
                    "wake_at",
                    "started_at",
                ])
                .filter(col("status").eq("pending") & col("run_id").is_in(ids))
                .get()
                .await
                .map_err(|e| e.to_string())?;
            let entries = entries
                .into_iter()
                .filter_map(
                    |(run_id, kind, name, status, tries, error, wake_at, started_at)| {
                        Some(PausedEntry {
                            run: runs.get(&run_id)?.clone(),
                            step: StepRow {
                                kind,
                                name,
                                status,
                                tries: u32::try_from(tries).unwrap_or(0),
                                output: None,
                                error,
                                wake_at: wake_at.map(|t| t.to_string()),
                                started_at: Some(started_at.to_string()),
                                finished_at: None,
                                timed_out: false,
                            },
                        })
                    },
                )
                .collect();
            Ok(Paused { entries, capped })
        })
    }

    /// The same three cases the framework's own `overdue` covers, each past a grace period: a wake
    /// time that passed, a running run whose worker lease ran out, and a resumed wait that nothing
    /// advanced.
    fn overdue(&self) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        Box::pin(async move {
            let cutoff = Timestamp::now() - SignedDuration::from_secs(paused::GRACE_SECONDS);
            let mut resumed: Vec<String> = db::table(waits_table())
                .filter(!col("number").is_null() & col("resumed_at").le(cutoff))
                .order_by(col("run_id"))
                .limit(PAUSED_LIMIT as u64)
                .pluck("run_id")
                .await
                .map_err(|e| e.to_string())?;
            resumed.dedup();
            let due = col("status").is_in(["pending", "waiting"]) & col("wake_at").le(cutoff);
            let abandoned = col("status").eq("running")
                & (col("leased_until").is_null() | col("leased_until").le(cutoff));
            let mut overdue = due | abandoned;
            if !resumed.is_empty() {
                overdue |= col("status").eq("waiting") & col("id").is_in(resumed);
            }
            let rows: Vec<RunTuple> = db::table(table())
                .select(COLUMNS)
                .filter(overdue)
                .order_by(col("id"))
                .limit(50)
                .get()
                .await
                .map_err(|e| e.to_string())?;
            Ok(rows.into_iter().map(row).collect())
        })
    }

    fn cancel(&self, id: &str, reason: &str) -> BoxFuture<'_, SourceResult<bool>> {
        let id = id.parse::<RunId>();
        let reason = reason.to_owned();
        Box::pin(async move {
            let Ok(id) = id else { return Ok(false) };
            workflow::cancel(id)
                .reason(reason)
                .await
                .map_err(|e| e.to_string())
        })
    }

    /// The framework's `Store::retry` is not public, so this makes the same two writes it makes:
    /// the failed run goes back to `pending` with a wake time of now, and its failed steps are
    /// deleted. Queueing the job is `requeue`; where that cannot, `workflow:recover` picks the
    /// run up as overdue.
    fn retry(&self, id: &str) -> BoxFuture<'_, SourceResult<bool>> {
        let id = id.parse::<RunId>();
        Box::pin(async move {
            let Ok(id) = id else { return Ok(false) };
            let key = id.to_string();
            let retried = db::table(table())
                .filter(
                    col("id").eq(key.clone())
                        & col("status").eq("failed")
                        & col("purge_data").eq(false),
                )
                .update(db::values! {
                    status: "pending",
                    error: None::<String>,
                    wake_at: Timestamp::now(),
                    finished_at: None::<Timestamp>,
                })
                .await
                .map_err(|e| e.to_string())?;
            if retried == 0 {
                return Ok(false);
            }
            db::table(steps_table())
                .filter(col("run_id").eq(key) & col("status").eq("failed"))
                .delete()
                .await
                .map_err(|e| e.to_string())?;
            Ok(true)
        })
    }

    fn resume(&self, token: &str, json: &str) -> BoxFuture<'_, SourceResult<bool>> {
        let token = token.to_owned();
        let value = serde_json::from_str::<serde_json::Value>(json);
        Box::pin(async move {
            let value = value.map_err(|e| e.to_string())?;
            let resumed = workflow::resume(workflow::Token::<serde_json::Value>::new(token), value)
                .await
                .map_err(|e| e.to_string())?;
            Ok(!matches!(resumed, workflow::Resumed::NotFound))
        })
    }
}

#[cfg(all(test, any(feature = "sqlite", feature = "mysql", feature = "postgres")))]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use laravel::queue::Queueable;
    use laravel::testing::RunsWorkflows;
    use laravel::workflow::{Run, Status, workflow};

    use super::*;
    use crate::test_db;

    static GATEWAY_UP: AtomicBool = AtomicBool::new(false);

    #[derive(Queueable)]
    struct Charge;

    #[workflow(name = "charge")]
    impl Charge {
        async fn handle(self, run: &Run) -> laravel::Result<()> {
            run.step("charge card", async {
                if GATEWAY_UP.load(Ordering::SeqCst) {
                    Ok(())
                } else {
                    Err(laravel::Error::msg("gateway offline"))
                }
            })
            .tries(1)
            .await
        }
    }

    /// The stand-in advance job is handled by the framework: retry + requeue finishes the run
    /// with no `workflow:recover`.
    #[tokio::test]
    async fn requeue_advances_a_retried_run_through_the_framework() -> laravel::Result<()> {
        let (builder, _guard) = test_db::builder().await;
        let app = builder.create();
        app.scope(async || test_db::fresh().await).await?;
        GATEWAY_UP.store(false, Ordering::SeqCst);

        let failed = app.workflow(Charge).await;
        GATEWAY_UP.store(true, Ordering::SeqCst);
        app.scope(async || {
            let id = failed.id();
            assert_eq!(workflow::find(id).await?.unwrap().status(), Status::Failed);
            let id = id.to_string();
            assert!(DbSource.retry(&id).await.map_err(laravel::Error::msg)?);
            assert!(DbSource.requeue(&id).await.map_err(laravel::Error::msg)?);
            let run = workflow::find(failed.id()).await?.unwrap();
            assert_eq!(run.status(), Status::Completed, "{:?}", run.error());
            // An unknown run queues nothing.
            assert!(
                !DbSource
                    .requeue(&laravel::str::uuid7().to_string())
                    .await
                    .map_err(laravel::Error::msg)?
            );
            Ok(())
        })
        .await
    }

    #[derive(Queueable)]
    struct Approval {
        id: i64,
    }

    #[workflow(name = "approval")]
    impl Approval {
        async fn handle(self, run: &Run) -> laravel::Result<()> {
            run.wait_for::<bool>(format!("approval.{}", self.id))
                .await?;
            Ok(())
        }
    }

    fn ok<T>(result: SourceResult<T>) -> laravel::Result<T> {
        result.map_err(laravel::Error::msg)
    }

    async fn stored_payloads(failed: &str) -> laravel::Result<()> {
        // Stored payloads: only the logged half of the context is ever read.
        db::table("workflow_runs")
            .filter(col("id").eq(failed.to_owned()))
            .update(db::values! {
                context: r#"{"logged":{"tenant":"acme"},"hidden":{"session":"do-not-show"}}"#,
            })
            .await?;
        let stored = ok(DbSource.payload(failed).await)?.expect("the run");
        assert!(stored.input.is_some() && !stored.purged);
        assert_eq!(stored.context.as_deref(), Some(r#"{"tenant":"acme"}"#));
        assert!(ok(DbSource.payload("missing").await)?.is_none());
        Ok(())
    }

    /// Every query the dashboard writes itself, against whichever database is under test.
    #[tokio::test]
    async fn listing_failures_paused_overdue_lease_and_audit_queries() -> laravel::Result<()> {
        let (builder, _guard) = test_db::builder().await;
        let app = builder.create();
        app.scope(async || test_db::fresh().await).await?;
        GATEWAY_UP.store(false, Ordering::SeqCst);
        let failed = app.workflow(Charge).await.id().to_string();
        let waiting = app.workflow(Approval { id: 7 }).await.id().to_string();

        app.scope(async || {
            let all = ok(DbSource
                .runs(RunQuery {
                    limit: 10,
                    ..RunQuery::default()
                })
                .await)?;
            assert_eq!(all.len(), 2);

            let failures = ok(DbSource.failures().await)?;
            assert_eq!(failures.failures.len(), 1);
            assert_eq!(failures.failures[0].step.as_deref(), Some("charge card"));

            let paused = ok(DbSource.paused().await)?;
            assert_eq!(paused.entries.len(), 1);
            assert_eq!(paused.entries[0].step.name, "approval.7");
            assert_eq!(ok(DbSource.run(&waiting).await)?.unwrap().1.len(), 1);
            assert_eq!(ok(DbSource.workflows().await)?.len(), 2);
            assert!(ok(DbSource.overdue().await)?.is_empty());

            // A worker that died: running, with a lease in the past.
            let past = Timestamp::now() - SignedDuration::from_secs(600);
            db::table("workflow_runs")
                .filter(col("id").eq(waiting.clone()))
                .update(db::values! { status: "running", leased_until: past })
                .await?;
            let asked = vec![failed.clone(), waiting.clone()];
            assert_eq!(
                ok(DbSource.lease_lost(asked).await)?,
                std::slice::from_ref(&waiting)
            );
            assert!(ok(DbSource.lease_lost(vec![]).await)?.is_empty());
            assert_eq!(ok(DbSource.overdue().await)?[0].id, waiting);

            // Without the audit table nothing is kept and nothing fails.
            let entry = AuditEntry {
                run_id: failed.clone(),
                action: "retry".into(),
                actor_ip: "::1".into(),
                actor: Some("ops@example.com".into()),
                detail: Some("step `charge card` had failed".into()),
            };
            ok(DbSource.audit(entry.clone()).await)?;
            assert!(ok(DbSource.audit_log(&failed).await)?.is_empty());
            let connection = db::default_connection()?;
            audit::migrate(&connection).await?;
            audit::migrate(&connection).await?;
            let entry_again = entry.clone();
            ok(DbSource.audit(entry).await)?;
            let log = ok(DbSource.audit_log(&failed).await)?;
            assert_eq!(log.len(), 1);
            assert_eq!(log[0].actor_ip.as_deref(), Some("::1"));
            assert_eq!(log[0].actor.as_deref(), Some("ops@example.com"));

            // A table from before the name column keeps working, then gains it on migrate.
            connection
                .schema()
                .alter("workflow_lens_audit", |table| {
                    table.drop_column("actor");
                })
                .await?;
            let log = ok(DbSource.audit_log(&failed).await)?;
            assert_eq!(log[0].actor, None);
            ok(DbSource
                .audit(AuditEntry {
                    action: "cancel".into(),
                    actor: Some("x".into()),
                    ..entry_again.clone()
                })
                .await)?;
            audit::migrate(&connection).await?;
            ok(DbSource.audit(entry_again.clone()).await)?;
            let log = ok(DbSource.audit_log(&failed).await)?;
            assert_eq!(log.len(), 3);
            assert_eq!(log[2].actor.as_deref(), Some("ops@example.com"));
            assert_eq!(ok(DbSource.last_recover().await)?, None);

            stored_payloads(&failed).await?;

            // Queue facts: the app's queue for unfinished runs, and a worker's heartbeat.
            let before = ok(DbSource.queues().await)?;
            assert_eq!(before.len(), 1, "{before:?}");
            assert_eq!(before[0].workers, None);
            workers::migrate(&connection).await?;
            let queues = vec!["default".to_owned(), "mail".to_owned()];
            let now = Timestamp::now();
            workers::record("w1", "database", &queues, now).await?;
            workers::record("w1", "database", &queues, now).await?;
            let after = ok(DbSource.queues().await)?;
            let mail = after
                .iter()
                .find(|q| q.queue == "mail")
                .expect("the worker's queue");
            assert_eq!(mail.workers.as_ref().map(Vec::len), Some(1));

            // Cancel goes through the framework.
            assert!(ok(DbSource.cancel(&waiting, "test").await)?);
            Ok(())
        })
        .await
    }

    /// A bulk action is a framework job batch: it acts on each run, audits it, and reports done.
    #[tokio::test]
    async fn a_bulk_retry_runs_as_a_job_batch() -> laravel::Result<()> {
        let (builder, _guard) = test_db::builder().await;
        let app = builder.create();
        app.scope(async || {
            test_db::fresh().await?;
            test_db::queue_tables().await?;
            audit::migrate(&db::default_connection()?).await
        })
        .await?;
        GATEWAY_UP.store(false, Ordering::SeqCst);
        let first = app.workflow(Charge).await.id().to_string();
        let second = app.workflow(Charge).await.id().to_string();
        GATEWAY_UP.store(true, Ordering::SeqCst);

        app.scope(async || {
            let request = BulkRequest {
                action: "retry".into(),
                // An unknown run is skipped, not an error.
                ids: vec![
                    first.clone(),
                    second.clone(),
                    laravel::str::uuid7().to_string(),
                ],
                actor_ip: "::1".into(),
                actor: Some("ops@example.com".into()),
            };
            let id = ok(DbSource.bulk_start(request).await)?.expect("a batch");
            let progress = ok(DbSource.bulk_progress(&id).await)?.expect("our batch");
            assert_eq!(progress.title, "retry 3 runs");
            assert!(
                progress.finished && progress.failed_jobs == 0,
                "{progress:?}"
            );
            for run in [&first, &second] {
                let (run_row, _) = ok(DbSource.run(run).await)?.expect("the run");
                assert_eq!(run_row.status, "completed");
                let log = ok(DbSource.audit_log(run).await)?;
                assert_eq!(log.len(), 1);
                assert_eq!(log[0].actor.as_deref(), Some("ops@example.com"));
                let detail = log[0].detail.as_deref().unwrap_or_default();
                assert!(detail.starts_with("bulk: step `charge card`"), "{detail}");
            }
            // The app's own batches, and nonsense, are not ours to show or stop.
            assert!(ok(DbSource.bulk_progress("nonsense").await)?.is_none());
            assert!(!ok(DbSource
                .bulk_cancel(&laravel::str::uuid7().to_string())
                .await)?);
            Ok(())
        })
        .await
    }
}
