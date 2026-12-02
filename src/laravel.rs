//! Laravel Rust adapter: mounts the dashboard on the app's router and reads runs through the
//! configured workflow `Store`, so any store works (database, memory, custom).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use jiff::{SignedDuration, Timestamp};
use laravel::db::{self, col};
use laravel::prelude::*;
use laravel::view::Html;
use laravel::workflow::{self, RunId};

use crate::history;
use crate::panel::{Panel, Req};
use crate::settings::FileSettings;
use crate::source::{
    BoxFuture, HistoryQuery, HistoryRow, RunQuery, RunRow, Source, SourceResult, StepRow,
    WorkflowSummary,
};

/// How the app mounts the dashboard.
#[derive(Debug, Clone)]
pub struct Config {
    /// URL prefix, `/workflows` by default.
    pub prefix: String,
    /// Where the settings panel saves changes.
    pub settings_path: PathBuf,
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
        }
    }
}

static PANEL: OnceLock<Panel> = OnceLock::new();

/// Register the dashboard. Call it from the app's routes, e.g. `workflow_lens::mount(route, Config::default())`.
///
/// # Panics
///
/// Panics if called twice: one app mounts one dashboard.
pub fn mount(route: &mut Router, config: Config) {
    let panel = Panel::new(
        &config.prefix,
        &config.runs_table,
        &config.steps_table,
        Arc::new(DbSource),
        Box::new(FileSettings(config.settings_path)),
    );
    assert!(
        PANEL.set(panel).is_ok(),
        "workflow_lens::mount was called twice"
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
    rules: Option<String>,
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
        ("rules", form.rules),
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
    let query = request
        .uri()
        .query()
        .map(|q| {
            q.split('&')
                .filter_map(|p| p.split_once('='))
                .map(|(k, v)| (decode(k), decode(v)))
                .collect()
        })
        .unwrap_or_default();
    let resp = panel
        .handle(Req {
            method: request.method().to_string(),
            path: if path.is_empty() {
                "/".into()
            } else {
                path.into()
            },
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

fn table() -> &'static str {
    PANEL.get().map_or("workflow_runs", |p| p.runs_table())
}

fn steps_table() -> &'static str {
    PANEL.get().map_or("workflow_steps", |p| p.steps_table())
}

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

fn text(value: &serde_json::Value, key: &str) -> Option<String> {
    match value.get(key)? {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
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
            let json = serde_json::to_value(&info).map_err(|e| e.to_string())?;
            let run = RunRow {
                id: id.to_string(),
                workflow: text(&json, "workflow").unwrap_or_default(),
                status: text(&json, "status").unwrap_or_default(),
                error: text(&json, "error"),
                wake_at: text(&json, "wake_at"),
                created_at: text(&json, "created_at").unwrap_or_default(),
                finished_at: text(&json, "finished_at"),
                waiting_for: info.waiting_for().map(str::to_owned).collect(),
            };
            let steps = json["steps"]
                .as_array()
                .map(|steps| {
                    steps
                        .iter()
                        .map(|s| StepRow {
                            kind: text(s, "kind").unwrap_or_default(),
                            name: text(s, "name").unwrap_or_default(),
                            status: text(s, "status").unwrap_or_default(),
                            tries: s["tries"].as_u64().unwrap_or(0) as u32,
                            output: text(s, "output"),
                            error: text(s, "error"),
                            wake_at: text(s, "wake_at"),
                            started_at: text(s, "started_at"),
                            finished_at: text(s, "finished_at"),
                            timed_out: s["timed_out"].as_bool().unwrap_or(false),
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(Some((run, steps)))
        })
    }

    fn overdue(&self) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        Box::pin(async move {
            // Waiting runs whose wake time passed more than a minute ago: the queue should have woken them.
            let cutoff = Timestamp::now() - SignedDuration::from_secs(60);
            let rows: Vec<RunTuple> = db::table(table())
                .select(COLUMNS)
                .filter(
                    col("status").is_in(["pending", "running", "waiting"])
                        & col("wake_at").le(cutoff),
                )
                .order_by(col("wake_at"))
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
    /// deleted. The queue job is not dispatched here (that is private too); the app's
    /// `workflow:recover` picks the run up as overdue, so schedule that command.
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
