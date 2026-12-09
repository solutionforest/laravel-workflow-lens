//! The dashboard as a framework-agnostic request handler. Adapters turn their request into
//! [`Req`] and send back the [`Resp`].

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::net::IpAddr;
use std::sync::{Arc, RwLock};

use jiff::{Timestamp, civil::Date};
use minijinja::{Environment, context};

use crate::actions::{self, Done};
use crate::export;
use crate::failures;
use crate::flow;
use crate::metrics;
use crate::paused;
use crate::payload;
use crate::query;
use crate::queues;
use crate::rules::{
    Access, Action, Actor, AlertSettings, Role, Rule, SavedView, Settings, parse_cidr,
};
use crate::settings::SettingsStore;
use crate::source::{
    BulkRequest, HistoryQuery, PAUSED_LIMIT, RunQuery, RunRow, STATUSES, Source, WORKFLOW_SAMPLE,
};
use crate::thresholds;
use crate::timeline;
use crate::trace;

/// `MiniJinja` 3 converts template contexts only through `Into<Value>` and no longer
/// serializes serde values implicitly, so structs and row collections go through
/// [`minijinja::value::Serde`].
fn v<T: serde::Serialize>(value: T) -> minijinja::Value {
    minijinja::Value::from(minijinja::value::Serde(value))
}

const SAMPLE: usize = 1000;
const PAGE: usize = 50;
/// Most runs one bulk or group action touches.
const BULK: usize = 200;
const MAX_VIEWS: usize = 30;
/// Most runs one "all matching" action touches.
const MATCHING: usize = 10_000;

struct Filter {
    query: HistoryQuery,
    status: Option<String>,
    workflow: Option<String>,
    from: Option<Date>,
    through: Option<Date>,
    search: String,
    number: usize,
}

struct Matching {
    action: String,
    ids: Vec<String>,
    capped: bool,
    fields: BTreeMap<&'static str, String>,
    filter: String,
}
/// Three missed five-minute schedules.
const STALE_RECOVER_MS: i64 = 15 * 60 * 1000;

/// One request, as the panel sees it: independent of any web framework.
#[derive(Debug, Clone)]
pub struct Req {
    /// `GET`, `HEAD` or `POST`.
    pub method: String,
    /// Path below the mount point, starting with `/` (`/` for the dashboard).
    pub path: String,
    /// Query-string parameters.
    pub query: BTreeMap<String, String>,
    /// Form fields of a `POST`.
    pub form: BTreeMap<String, String>,
    /// The client's IP, which the access rules check. Behind a proxy, configure trusted proxies.
    pub ip: IpAddr,
    /// True when the request carries `HX-Request` (a custom header a cross-site form can't set).
    pub htmx: bool,
    /// Who is asking, as the adapter's authorization gate decided.
    pub actor: Actor,
}

/// The panel's answer, for the adapter to turn into an HTTP response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resp {
    /// HTTP status code.
    pub status: u16,
    /// `Content-Type` header value.
    pub content_type: &'static str,
    /// Response body.
    pub body: String,
}

impl Resp {
    fn html(status: u16, body: String) -> Self {
        Self {
            status,
            content_type: "text/html; charset=utf-8",
            body,
        }
    }
    fn text(status: u16, body: &str) -> Self {
        Self {
            status,
            content_type: "text/plain; charset=utf-8",
            body: body.into(),
        }
    }
}

/// The dashboard: routing, templates, settings and access rules over a [`Source`].
pub struct Panel {
    base: String,
    runs_table: String,
    steps_table: String,
    source: Arc<dyn Source>,
    store: Box<dyn SettingsStore>,
    settings: RwLock<Settings>,
    env: Environment<'static>,
    ip_rules: bool,
}

impl std::fmt::Debug for Panel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Panel")
            .field("base", &self.base)
            .field("runs_table", &self.runs_table)
            .field("steps_table", &self.steps_table)
            .finish_non_exhaustive()
    }
}

impl Panel {
    /// `base` is the mount prefix, e.g. `/workflows` (no trailing slash; `""` for root).
    ///
    /// # Panics
    ///
    /// Only if an embedded template fails to compile, which the test suite rules out.
    pub fn new(
        base: &str,
        runs_table: &str,
        steps_table: &str,
        source: Arc<dyn Source>,
        store: Box<dyn SettingsStore>,
    ) -> Self {
        let mut env = Environment::new();
        // A misspelled or missing variable is an error, not silent blank output.
        env.set_undefined_behavior(minijinja::UndefinedBehavior::Strict);
        for (name, text) in [
            ("base.html", include_str!("../templates/base.html")),
            (
                "dashboard.html",
                include_str!("../templates/dashboard.html"),
            ),
            ("stats.html", include_str!("../templates/stats.html")),
            ("overdue.html", include_str!("../templates/overdue.html")),
            ("recover.html", include_str!("../templates/recover.html")),
            ("failures.html", include_str!("../templates/failures.html")),
            ("paused.html", include_str!("../templates/paused.html")),
            ("queues.html", include_str!("../templates/queues.html")),
            ("rows.html", include_str!("../templates/rows.html")),
            (
                "workflows.html",
                include_str!("../templates/workflows.html"),
            ),
            ("runs.html", include_str!("../templates/runs.html")),
            ("bulk.html", include_str!("../templates/bulk.html")),
            ("run.html", include_str!("../templates/run.html")),
            ("metrics.html", include_str!("../templates/metrics.html")),
            ("settings.html", include_str!("../templates/settings.html")),
        ] {
            env.add_template(name, text)
                .expect("embedded template compiles");
        }
        let settings = RwLock::new(store.load());
        Self {
            base: base.trim_end_matches('/').to_owned(),
            runs_table: runs_table.to_owned(),
            steps_table: steps_table.to_owned(),
            source,
            store,
            settings,
            env,
            ip_rules: true,
        }
    }

    /// Skip the IP rules. Only for an app whose authorization gate decides who gets in.
    #[must_use]
    pub fn without_ip_rules(mut self) -> Self {
        self.ip_rules = false;
        self
    }

    /// A copy of the settings in force.
    pub fn settings(&self) -> Settings {
        self.settings
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Answer one request. Access rules and the on/off switch are checked first.
    pub async fn handle(&self, req: Req) -> Resp {
        let mut settings = self.settings();
        if self.ip_rules && settings.check(req.ip) == Access::Blocked {
            return Resp::text(403, "Forbidden");
        }
        let is_settings = req.path == "/settings";
        if !settings.enabled && !is_settings && !req.path.starts_with("/assets/") {
            return Resp::text(404, "Not Found");
        }
        let segments: Vec<&str> = req
            .path
            .trim_matches('/')
            .split('/')
            .filter(|s| !s.is_empty())
            .collect();
        let viewer = req.actor.role == Role::Viewer;
        if viewer {
            // One check covers every write there is or will be. Settings also hold secrets, and an
            // export takes the data away.
            if !matches!(req.method.as_str(), "GET" | "HEAD")
                || req.path.starts_with("/settings")
                || req.path.starts_with("/export/")
            {
                return Resp::text(403, "Forbidden: your role can only view.");
            }
            settings.read_only = true;
        }
        let mut resp = self.route(&req, &settings, &segments).await;
        if viewer {
            // The stylesheet hides what a viewer can't open.
            resp.body = resp.body.replacen("<body>", "<body class=\"viewer\">", 1);
        }
        resp
    }

    async fn route(&self, req: &Req, settings: &Settings, segments: &[&str]) -> Resp {
        match (req.method.as_str(), segments) {
            ("GET" | "HEAD", []) => self.dashboard(None, settings).await,
            ("GET" | "HEAD", ["partials", "stats"]) => self.stats_partial(settings).await,
            ("GET" | "HEAD", ["catalog"]) => self.workflows().await,
            ("GET" | "HEAD", ["trends"]) => self.trends(req, settings).await,
            ("GET" | "HEAD", ["metrics"]) => self.prometheus(settings).await,
            ("GET" | "HEAD", ["paused"]) => self.paused(req, settings).await,
            ("GET" | "HEAD", ["queues"]) => self.queues().await,
            ("GET" | "HEAD", ["failures"]) => self.failures(req, None, settings).await,
            ("POST", ["failures", key, "retry"]) => self.retry_group(req, settings, key).await,
            ("POST", ["recover"]) => self.recover(req, settings).await,
            ("GET" | "HEAD", ["export", file]) => self.export(req, file).await,
            ("POST", ["matching"]) => self.matching_preview(req, settings, None).await,
            ("POST", ["matching", "start"]) => self.matching_start(req, settings).await,
            ("GET" | "HEAD", ["bulk", id]) => self.bulk_page(id, None, settings).await,
            ("POST", ["bulk", id, "cancel"]) => self.bulk_stop(req, id, settings).await,
            ("POST", ["views"]) => self.save_view(req, settings, false).await,
            ("POST", ["views", "delete"]) => self.save_view(req, settings, true).await,
            ("GET" | "HEAD", ["runs"]) => self.runs(req, false, None, settings).await,
            ("GET" | "HEAD", ["runs", "rows"]) => self.runs(req, true, None, settings).await,
            // `/live`: htmx refreshes a live run from the same page, taking its `#run`.
            ("GET" | "HEAD", ["runs", id] | ["runs", id, "live"]) => {
                self.run(id, req.actor.role, settings).await
            }
            ("GET" | "HEAD", ["settings"]) => self.settings_page(req, settings, None),
            ("GET" | "HEAD", ["settings", "expired"]) => self.expired(settings).await,
            ("POST", ["settings"]) => self.save_settings(req, settings),
            ("POST", ["runs", "bulk"]) => self.bulk(req, settings).await,
            ("POST", ["runs", id, action]) => self.act(req, settings, id, action).await,
            ("GET" | "HEAD", ["assets", "htmx.js"]) => Resp {
                status: 200,
                content_type: "text/javascript; charset=utf-8",
                body: include_str!("htmx.min.js").to_owned(),
            },
            ("GET" | "HEAD", ["assets", "lens.js"]) => Resp {
                status: 200,
                content_type: "text/javascript; charset=utf-8",
                body: include_str!("../assets/lens.js").to_owned(),
            },
            ("GET" | "HEAD", ["assets", "lens.css"]) => Resp {
                status: 200,
                content_type: "text/css; charset=utf-8",
                body: concat!(
                    include_str!("../assets/fonts.css"),
                    include_str!("../assets/lens.css")
                )
                .to_owned(),
            },
            _ => Resp::text(404, "Not Found"),
        }
    }

    fn render(&self, name: &str, ctx: minijinja::Value) -> Resp {
        match self.env.get_template(name).and_then(|t| t.render(ctx)) {
            Ok(body) => Resp::html(200, body),
            Err(e) => Resp::text(500, &format!("template error: {e}")),
        }
    }

    /// What the overdue banner and list need, on every page that shows them.
    async fn health(&self, settings: &Settings) -> Result<minijinja::Value, String> {
        let overdue = self.source.overdue().await?;
        let ids: Vec<String> = overdue
            .iter()
            .filter(|run| run.status == "running")
            .map(|run| run.id.clone())
            .collect();
        let lost = self.source.lease_lost(ids).await?;
        let heartbeat = self.source.last_recover().await?;
        let age = heartbeat
            .as_deref()
            .and_then(|at| at.parse::<Timestamp>().ok())
            .map(|at| timeline::millis(Timestamp::now() - at));
        // Only asked when something is overdue: it answers why.
        let stuck: Vec<String> = if overdue.is_empty() {
            Vec::new()
        } else {
            // A queue check that fails must not take the overdue banner down with it.
            self.queue_health()
                .await
                .unwrap_or_default()
                .into_iter()
                .filter_map(|q| match q.state {
                    queues::State::NoWorker => Some(format!("No worker is serving `{}`.", q.queue)),
                    queues::State::Backlog => Some(format!("`{}` is backed up.", q.queue)),
                    queues::State::Healthy | queues::State::Unknown => None,
                })
                .collect()
        };
        Ok(context! {
            stuck => stuck.join(" "),
            overdue => v(&overdue), lost, can_act => !settings.read_only,
            recover_age => age.map(timeline::human),
            recover_stale => age.is_some_and(|ms| ms > STALE_RECOVER_MS),
        })
    }

    async fn overview(&self, settings: &Settings) -> Result<minijinja::Value, String> {
        let runs = self
            .source
            .runs(RunQuery {
                limit: SAMPLE,
                ..RunQuery::default()
            })
            .await?;
        let stats: Vec<minijinja::Value> = STATUSES
            .iter()
            .map(|s| context! { name => *s, count => runs.iter().filter(|r| r.status == *s).count() })
            .collect();
        let failed: Vec<&RunRow> = runs
            .iter()
            .filter(|r| r.status == "failed")
            .take(5)
            .collect();
        let recent: Vec<&RunRow> = runs.iter().take(8).collect();
        let health = self.health(settings).await?;
        Ok(context! {
            base => self.base(), stats, failed => v(&failed), recent => v(&recent), sample => SAMPLE, read_only => true, ..health,
        })
    }

    async fn dashboard(&self, note: Option<String>, settings: &Settings) -> Resp {
        match self.overview(settings).await {
            Ok(overview) => self.render(
                "dashboard.html",
                context! { page => "dashboard", paused => !settings.enabled, note, ..overview },
            ),
            Err(e) => Resp::text(500, &e),
        }
    }

    async fn stats_partial(&self, settings: &Settings) -> Resp {
        match self.overview(settings).await {
            Ok(overview) => self.render("stats.html", overview),
            Err(e) => Resp::text(500, &e),
        }
    }

    async fn paused(&self, req: &Req, settings: &Settings) -> Resp {
        let (paused, health) = match (self.source.paused().await, self.health(settings).await) {
            (Ok(paused), Ok(health)) => (paused, health),
            (Err(e), _) | (_, Err(e)) => return Resp::text(500, &e),
        };
        let board = paused::board(paused.entries, Timestamp::now());
        let tab = match req.query.get("tab").map(String::as_str) {
            Some("waiting") => "waiting",
            Some("backoff") => "backoff",
            _ => "sleeping",
        };
        let tabs: Vec<minijinja::Value> = [
            ("sleeping", "Sleeping", board.sleeping.len()),
            ("waiting", "Waiting for token", board.waiting.len()),
            ("backoff", "Backoff", board.backoff.len()),
        ]
        .into_iter()
        .map(|(key, label, count)| context! { key, label, count })
        .collect();
        let rows = match tab {
            "waiting" => &board.waiting,
            "backoff" => &board.backoff,
            _ => &board.sleeping,
        };
        // The overdue table reuses rows.html without its selection checkboxes.
        self.render(
            "paused.html",
            context! {
                base => self.base(), page => "paused", tab, tabs, rows => v(rows),
                capped => paused.capped, limit => PAUSED_LIMIT,
                read_only => settings.read_only, ..health,
            },
        )
    }

    async fn failures(&self, req: &Req, note: Option<String>, settings: &Settings) -> Resp {
        let found = match self.source.failures().await {
            Ok(found) => found,
            Err(e) => return Resp::text(500, &e),
        };
        let mut groups = failures::group(found.failures);
        let ids = groups
            .iter()
            .flat_map(|g| g.runs.iter().map(|f| f.run.id.clone()))
            .collect();
        match self.source.versions(ids).await {
            Ok(versions) => failures::tally_versions(&mut groups, &versions),
            Err(e) => return Resp::text(500, &e),
        }
        let selected = req
            .query
            .get("group")
            .and_then(|key| groups.iter().find(|g| &g.key == key));
        let runs: Vec<&RunRow> = selected
            .iter()
            .flat_map(|g| g.runs.iter().take(BULK).map(|f| &f.run))
            .collect();
        self.render(
            "failures.html",
            context! {
                base => self.base(), page => "failures", note,
                selected => v(selected), runs => v(&runs), groups => v(&groups),
                capped => found.capped, sample => WORKFLOW_SAMPLE, limit => BULK,
                can_act => !settings.read_only, read_only => true,
            },
        )
    }

    /// Retry the runs of one failure group. The server picks them, so the browser sends no IDs.
    async fn retry_group(&self, req: &Req, settings: &Settings, key: &str) -> Resp {
        if let Some(refused) = Self::refuse(req, settings) {
            return refused;
        }
        let found = match self.source.failures().await {
            Ok(found) => found,
            Err(e) => return Resp::text(500, &e),
        };
        let Some(group) = failures::group(found.failures)
            .into_iter()
            .find(|g| g.key == key)
        else {
            return self
                .failures(
                    req,
                    Some("retry: that group has no failed runs now".into()),
                    settings,
                )
                .await;
        };
        let ids: Vec<&str> = group
            .runs
            .iter()
            .take(BULK)
            .map(|f| f.run.id.as_str())
            .collect();
        let note = self.apply_many("retry", &ids, req).await;
        self.failures(req, Some(note), settings).await
    }

    /// Queue an advance job for every overdue run.
    async fn recover(&self, req: &Req, settings: &Settings) -> Resp {
        if let Some(refused) = Self::refuse(req, settings) {
            return refused;
        }
        let overdue = match self.source.overdue().await {
            Ok(overdue) => overdue,
            Err(e) => return Resp::text(500, &e),
        };
        let (mut queued, mut left, mut problem) = (0, 0, None);
        for run in &overdue {
            match self.source.requeue(&run.id).await {
                Ok(true) => {
                    queued += 1;
                    let ip = req.ip.to_string();
                    let who = actions::Who {
                        ip: &ip,
                        name: req.actor.name.as_deref(),
                    };
                    problem =
                        problem.or(
                            actions::record(&*self.source, &run.id, "recover", None, &who)
                                .await
                                .err(),
                        );
                }
                Ok(false) => left += 1,
                Err(e) => {
                    left += 1;
                    problem = Some(e);
                }
            }
        }
        let mut note = format!("recover: {queued} queued for a worker");
        if left > 0 {
            let _ = write!(note, ", {left} need workflow:recover");
        }
        if let Some(problem) = problem {
            let _ = write!(note, " ({problem})");
        }
        self.dashboard(Some(note), settings).await
    }

    /// Run one action for the person making this request.
    async fn perform(&self, kind: &str, id: &str, req: &Req) -> Result<Done, String> {
        let field = |key| req.form.get(key).map_or("", String::as_str);
        let action = actions::Action {
            kind,
            run_id: id,
            token: field("token"),
            value: field("value"),
            context: None,
        };
        let who = actions::Who {
            ip: &req.ip.to_string(),
            name: req.actor.name.as_deref(),
        };
        actions::perform(&*self.source, action, &who).await
    }

    async fn apply_many(&self, action: &str, ids: &[&str], req: &Req) -> String {
        let (mut done, mut skipped, mut waiting, mut problem) = (0, 0, 0, None);
        for id in ids {
            match self.perform(action, id, req).await {
                Ok(result) if result.applied => {
                    done += 1;
                    waiting += usize::from(action == "retry" && !result.queued);
                    problem = problem.or(result.problem);
                }
                _ => skipped += 1,
            }
        }
        let mut note = format!("{action}: {done} done, {skipped} skipped");
        if waiting > 0 {
            let _ = write!(note, "; {waiting} wait for workflow:recover");
        }
        if let Some(problem) = problem {
            let _ = write!(note, " ({problem})");
        }
        note
    }

    /// Add, replace or delete a saved view. It changes no run, so read-only mode allows it; viewers
    /// are refused before this, like every write.
    async fn save_view(&self, req: &Req, settings: &Settings, delete: bool) -> Resp {
        if !req.htmx {
            return Resp::text(403, "Forbidden");
        }
        let field = |key| {
            req.form
                .get(key)
                .map_or("", String::as_str)
                .trim()
                .to_owned()
        };
        let name = field("name");
        if name.is_empty() || name.chars().count() > 60 {
            return Resp::text(400, "A view needs a name of up to 60 characters.");
        }
        let view = SavedView {
            name,
            status: field("status"),
            workflow: field("workflow"),
            from: field("from"),
            through: field("through"),
            search: field("search"),
        };
        if !delete && let Err(e) = query::parse(&view.search) {
            return Resp::text(400, &e);
        }
        let (note, current) = self.change_views(view, delete);
        let mut settings = settings.clone();
        settings.views = current;
        self.runs_with_note(req, Some(note), &settings).await
    }

    /// Edit the views under the lock, so two people saving at once both keep theirs.
    fn change_views(&self, view: SavedView, delete: bool) -> (String, Vec<SavedView>) {
        let mut live = self
            .settings
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut next = live.clone();
        next.views.retain(|v| v.name != view.name);
        let name = view.name.clone();
        let note = if delete {
            format!("Deleted view {name}.")
        } else if next.views.len() >= MAX_VIEWS {
            return (
                format!("Not saved: {MAX_VIEWS} views is the limit."),
                live.views.clone(),
            );
        } else {
            next.views.push(view);
            next.views.sort_by(|a, b| a.name.cmp(&b.name));
            format!("Saved view {name}.")
        };
        match self.store.save(&next) {
            Ok(()) => {
                *live = next;
                (note, live.views.clone())
            }
            Err(e) => (format!("Could not save: {e}"), live.views.clone()),
        }
    }

    /// The runs a filter selects that `action` could change, newest first, and whether there were
    /// more than [`MATCHING`]. Archived runs are summaries only, so they are never selected.
    async fn matching(&self, req: &Req) -> Result<Matching, Resp> {
        let field = |key| req.form.get(key).map_or("", String::as_str).trim();
        let action = field("action");
        let eligible: &[&str] = match action {
            "retry" => &["failed"],
            "cancel" => &["pending", "running", "waiting"],
            _ => return Err(Resp::text(400, "bulk supports cancel and retry")),
        };
        let typed = query::parse(field("search")).map_err(|e| Resp::text(400, &e))?;
        let date = |key| match field(key) {
            "" => Ok(None),
            value => value
                .parse::<Date>()
                .map(Some)
                .map_err(|_| Resp::text(400, "Dates must use YYYY-MM-DD.")),
        };
        let (from, through) = (
            typed.from.or(date("from")?),
            typed.through.or(date("through")?),
        );
        let workflow = typed
            .workflow
            .clone()
            .or_else(|| Some(field("workflow").to_owned()).filter(|w| !w.is_empty()));
        // Without a filter this would mean every run there is.
        if workflow.is_none()
            && from.is_none()
            && through.is_none()
            && typed.text.is_empty()
            && typed.attributes.is_empty()
        {
            return Err(Resp::text(
                400,
                "Narrow the runs first: by workflow, date, attribute or search.",
            ));
        }
        let wanted = typed
            .status
            .clone()
            .or_else(|| Some(field("status").to_owned()).filter(|s| !s.is_empty()));
        let mut ids = Vec::new();
        for status in eligible {
            if wanted.as_deref().is_some_and(|wanted| wanted != *status) {
                continue;
            }
            let rows = self
                .source
                .history(HistoryQuery {
                    runs: RunQuery {
                        status: Some((*status).to_owned()),
                        workflow: workflow.clone(),
                        limit: MATCHING + 1,
                    },
                    from,
                    through,
                    search: typed.text.clone(),
                    attributes: typed.attributes.clone(),
                    offset: 0,
                })
                .await
                .map_err(|e| Resp::text(500, &e))?;
            ids.extend(
                rows.into_iter()
                    .filter(|row| row.archived_steps.is_none())
                    .map(|row| row.run.id),
            );
        }
        let capped = ids.len() > MATCHING;
        ids.truncate(MATCHING);
        let fields: BTreeMap<&str, String> = ["status", "workflow", "from", "through", "search"]
            .into_iter()
            .map(|key| (key, field(key).to_owned()))
            .collect();
        let filter = fields
            .iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, v)| {
                if *k == "search" {
                    v.clone()
                } else {
                    format!("{k}:{v}")
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        Ok(Matching {
            action: action.to_owned(),
            ids,
            capped,
            fields,
            filter,
        })
    }

    async fn matching_preview(&self, req: &Req, settings: &Settings, note: Option<&str>) -> Resp {
        if let Some(refused) = Self::refuse(req, settings) {
            return refused;
        }
        let found = match self.matching(req).await {
            Ok(found) => found,
            Err(resp) => return resp,
        };
        let what = if found.action == "retry" {
            "failed"
        } else {
            "unfinished"
        };
        self.render(
            "bulk.html",
            context! {
                base => self.base(), page => "runs", note, progress => (),
                title => format!("{} matching runs", if found.action == "retry" { "Retry" } else { "Cancel" }),
                preview => context! {
                    action => found.action, what, count => found.ids.len(), capped => found.capped,
                    filter => found.filter, fields => found.fields,
                },
            },
        )
    }

    async fn matching_start(&self, req: &Req, settings: &Settings) -> Resp {
        if let Some(refused) = Self::refuse(req, settings) {
            return refused;
        }
        let found = match self.matching(req).await {
            Ok(found) => found,
            Err(resp) => return resp,
        };
        let expected: usize = req
            .form
            .get("expected")
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        // Never change more runs than the number the operator agreed to.
        if found.ids.is_empty() || found.ids.len() > expected {
            return self
                .matching_preview(
                    req,
                    settings,
                    Some("The matching runs changed. Check the number and confirm again."),
                )
                .await;
        }
        let request = BulkRequest {
            action: found.action,
            ids: found.ids,
            actor_ip: req.ip.to_string(),
            actor: req.actor.name.clone(),
        };
        match self.source.bulk_start(request).await {
            Ok(Some(id)) => self.bulk_page(&id, Some("Started."), settings).await,
            Ok(None) => Resp::text(501, "Bulk actions need a queue this source doesn't have."),
            Err(e) => Resp::text(500, &format!("could not start: {e}")),
        }
    }

    async fn bulk_page(&self, id: &str, note: Option<&str>, settings: &Settings) -> Resp {
        match self.source.bulk_progress(id).await {
            Ok(Some(progress)) => self.render(
                "bulk.html",
                context! {
                    base => self.base(), page => "runs", note, preview => (), id,
                    title => format!("Bulk: {}", progress.title), progress => v(&progress),
                    read_only => settings.read_only,
                },
            ),
            Ok(None) => Resp::text(404, "Not Found"),
            Err(e) => Resp::text(500, &e),
        }
    }

    async fn bulk_stop(&self, req: &Req, id: &str, settings: &Settings) -> Resp {
        if let Some(refused) = Self::refuse(req, settings) {
            return refused;
        }
        match self.source.bulk_cancel(id).await {
            Ok(true) => self.bulk_page(id, Some("Stopping."), settings).await,
            Ok(false) => Resp::text(404, "Not Found"),
            Err(e) => Resp::text(500, &e),
        }
    }

    /// What the Runs page's fields and search box ask for.
    fn filter(req: &Req) -> Result<Filter, Resp> {
        let status = req
            .query
            .get("status")
            .filter(|s| STATUSES.contains(&s.as_str()))
            .cloned();
        let workflow = req.query.get("workflow").filter(|s| !s.is_empty()).cloned();
        let parameter = |key| req.query.get(key).map_or("", String::as_str);
        let date = |key| {
            let value = parameter(key);
            if value.is_empty() {
                Ok(None)
            } else {
                value.parse::<Date>().map(Some)
            }
        };
        let (Ok(from), Ok(through)) = (date("from"), date("through")) else {
            return Err(Resp::text(400, "Dates must use YYYY-MM-DD."));
        };
        if from
            .zip(through)
            .is_some_and(|(from, through)| from > through)
        {
            return Err(Resp::text(
                400,
                "The start date must be on or before the end date.",
            ));
        }
        let number = parameter("page")
            .parse::<usize>()
            .unwrap_or(1)
            .clamp(1, usize::MAX / PAGE);
        let search = parameter("search").trim();
        let typed = match query::parse(search) {
            Ok(typed) => typed,
            Err(e) => return Err(Resp::text(400, &e)),
        };
        // A term typed in the search box wins over the tab or field for the same thing.
        let query = HistoryQuery {
            runs: RunQuery {
                status: typed.status.or_else(|| status.clone()),
                workflow: typed.workflow.or_else(|| workflow.clone()),
                limit: PAGE + 1,
            },
            from: typed.from.or(from),
            through: typed.through.or(through),
            search: typed.text,
            attributes: typed.attributes,
            offset: (number - 1) * PAGE,
        };
        Ok(Filter {
            query,
            status,
            workflow,
            from,
            through,
            search: search.to_owned(),
            number,
        })
    }

    /// What the saved retention is about to delete, loaded into the settings page.
    async fn expired(&self, settings: &Settings) -> Resp {
        let days = settings.history_retention_days;
        if days == 0 {
            return Resp::html(200, "Retention is off: nothing is deleted.".into());
        }
        match self.source.expired_history(days).await {
            Ok(Some(count)) => Resp::html(
                200,
                format!(
                    "{count} summaries are older than {days} days. The next daily run deletes them."
                ),
            ),
            Ok(None) => Resp::html(200, "There is no history table yet.".into()),
            Err(_) => Resp::html(200, "Could not count old summaries.".into()),
        }
    }

    async fn export(&self, req: &Req, file: &str) -> Resp {
        if !["runs.csv", "runs.json"].contains(&file) {
            return Resp::text(404, "Not Found");
        }
        let mut query = match Self::filter(req) {
            Ok(filter) => filter.query,
            Err(resp) => return resp,
        };
        (query.offset, query.runs.limit) = (0, export::LIMIT + 1);
        let mut rows = match self.source.history(query).await {
            Ok(rows) => rows,
            Err(e) => return Resp::text(500, &e),
        };
        let truncated = rows.len() > export::LIMIT;
        rows.truncate(export::LIMIT);
        let (content_type, body) = if file == "runs.csv" {
            ("text/csv; charset=utf-8", export::csv(&rows))
        } else {
            ("application/json", export::json(&rows, truncated))
        };
        Resp {
            status: 200,
            content_type,
            body,
        }
    }

    async fn runs_with_note(&self, req: &Req, note: Option<String>, settings: &Settings) -> Resp {
        let mut req = req.clone();
        req.query = req
            .form
            .iter()
            .filter(|(k, _)| {
                ["status", "workflow", "from", "through", "search", "page"].contains(&k.as_str())
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        self.runs(&req, false, note, settings).await
    }

    async fn runs(
        &self,
        req: &Req,
        rows_only: bool,
        note: Option<String>,
        settings: &Settings,
    ) -> Resp {
        let Filter {
            query,
            status,
            workflow,
            from,
            through,
            search,
            number,
        } = match Self::filter(req) {
            Ok(filter) => filter,
            Err(resp) => return resp,
        };
        let search = search.as_str();
        match self.source.history(query).await {
            Ok(mut runs) => {
                let next = runs.len() > PAGE;
                runs.truncate(PAGE);
                let ctx = context! {
                    base => self.base(), page => "runs", runs => v(runs), statuses => STATUSES,
                    status => status.unwrap_or_default(), workflow => workflow.unwrap_or_default(),
                    from => from.map_or_default(|d| d.to_string()),
                    through => through.map_or_default(|d| d.to_string()),
                    search, number, next, note, read_only => settings.read_only,
                    views => v(&settings.views), viewer => req.actor.role == Role::Viewer,
                };
                self.render(if rows_only { "rows.html" } else { "runs.html" }, ctx)
            }
            Err(e) => Resp::text(500, &e),
        }
    }

    async fn queue_health(&self) -> Result<Vec<queues::QueueHealth>, String> {
        Ok(queues::judge(self.source.queues().await?, Timestamp::now()))
    }

    async fn queues(&self) -> Resp {
        match self.queue_health().await {
            Ok(rows) => self.render(
                "queues.html",
                context! { base => self.base(), page => "queues", queues => v(rows) },
            ),
            Err(e) => Resp::text(500, &e),
        }
    }

    async fn workflows(&self) -> Resp {
        match self.source.workflows().await {
            Ok(workflows) => self.render(
                "workflows.html",
                context! {
                    base => self.base(), page => "workflows", workflows => v(workflows), sample => WORKFLOW_SAMPLE,
                },
            ),
            Err(e) => Resp::text(500, &e),
        }
    }

    async fn trends(&self, req: &Req, settings: &Settings) -> Resp {
        let hours: u32 = match req.query.get("window").map(String::as_str) {
            Some("1h") => 1,
            Some("6h") => 6,
            Some("7d") => 168,
            _ => 24,
        };
        let window = match hours {
            1 => "1h",
            6 => "6h",
            168 => "7d",
            _ => "24h",
        };
        let workflow = req
            .query
            .get("workflow")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let series = match self.source.metrics(workflow.clone(), hours).await {
            Ok(series) => series,
            Err(e) => return Resp::text(500, &e),
        };
        let charts = metrics::build_charts(&series.points, hours, Timestamp::now());
        let windows = [
            ("1h", "1 hour"),
            ("6h", "6 hours"),
            ("24h", "24 hours"),
            ("7d", "7 days"),
        ]
        .into_iter()
        .map(|(key, label)| context! { key, label })
        .collect::<Vec<_>>();
        self.render(
            "metrics.html",
            context! {
                base => self.base(),
                page => "metrics",
                window,
                windows,
                workflow => workflow.unwrap_or_default(),
                workflows => series.workflows,
                from_snapshots => series.from_snapshots,
                charts => v(charts),
                prometheus => settings.prometheus,
            },
        )
    }

    async fn prometheus(&self, settings: &Settings) -> Resp {
        if !settings.prometheus {
            return Resp::text(404, "Not Found");
        }
        let runs = match self
            .source
            .runs(RunQuery {
                limit: SAMPLE,
                ..RunQuery::default()
            })
            .await
        {
            Ok(runs) => runs,
            Err(e) => return Resp::text(500, &e),
        };
        let overdue = match self.source.overdue().await {
            Ok(overdue) => overdue,
            Err(e) => return Resp::text(500, &e),
        };
        let running_ids: Vec<String> = overdue
            .iter()
            .filter(|r| r.status == "running")
            .map(|r| r.id.clone())
            .collect();
        let lost = match self.source.lease_lost(running_ids).await {
            Ok(lost) => lost.len(),
            Err(e) => return Resp::text(500, &e),
        };
        let heartbeat_age = match self.source.last_recover().await {
            Ok(Some(ts)) => ts
                .parse::<Timestamp>()
                .ok()
                .map(|at| (Timestamp::now() - at).as_secs().max(0)),
            Ok(None) => None,
            Err(e) => return Resp::text(500, &e),
        };
        let workflows = match self.source.workflows().await {
            Ok(w) => w,
            Err(e) => return Resp::text(500, &e),
        };
        let counts: Vec<(&str, usize)> = STATUSES
            .iter()
            .map(|s| (*s, runs.iter().filter(|r| r.status == *s).count()))
            .collect();
        Resp {
            status: 200,
            content_type: "text/plain; version=0.0.4; charset=utf-8",
            body: metrics::prometheus(&counts, overdue.len(), lost, heartbeat_age, &workflows),
        }
    }

    async fn run(&self, id: &str, role: Role, settings: &Settings) -> Resp {
        self.run_page(id, None, role, settings).await
    }

    /// `None`: this person may not see payloads.
    async fn payload_blocks(
        &self,
        id: &str,
        role: Role,
        settings: &Settings,
    ) -> Result<Option<minijinja::Value>, String> {
        if !settings.show_payloads || role != Role::Operator {
            return Ok(None);
        }
        let payload = self.source.payload(id).await?.unwrap_or_default();
        Ok(Some(context! {
            purged => payload.purged,
            blocks => v(payload::blocks(&payload, &settings.mask)),
        }))
    }

    async fn run_page(
        &self,
        id: &str,
        note: Option<String>,
        role: Role,
        settings: &Settings,
    ) -> Resp {
        let payload = match self.payload_blocks(id, role, settings).await {
            Ok(payload) => payload,
            Err(e) => return Resp::text(500, &e),
        };
        // A source may carry step output in the timeline: the same rule covers it.
        let visible = payload.is_some();
        match self.source.run(id).await {
            Ok(Some((run, mut steps))) => {
                let mut patterns = payload::ALWAYS_MASKED.map(String::from).to_vec();
                patterns.extend(settings.mask.iter().map(|p| p.to_lowercase()));
                for step in &mut steps {
                    step.output = step
                        .output
                        .take()
                        .filter(|_| visible)
                        .map(|text| payload::show(&text, &patterns));
                }
                // A completed run is its own path, so it is not compared with another.
                let reference = if run.status == "completed" {
                    None
                } else {
                    match self.source.reference(&run.workflow, &run.id).await {
                        Ok(reference) => reference,
                        Err(e) => return Resp::text(500, &e),
                    }
                };
                let timeline = timeline::build(&run, steps, reference.as_deref(), Timestamp::now());
                let trace = trace::link(&settings.trace_url, &run, Timestamp::now());
                let flow = flow::build(&timeline, &run.status);
                let version = match self.source.versions(vec![run.id.clone()]).await {
                    Ok(mut versions) => versions.remove(&run.id),
                    Err(e) => return Resp::text(500, &e),
                };
                let lost_query = if run.status == "running" {
                    vec![run.id.clone()]
                } else {
                    Vec::new()
                };
                let (log, lost) = match (
                    self.source.audit_log(&run.id).await,
                    self.source.lease_lost(lost_query).await,
                ) {
                    (Ok(log), Ok(lost)) => (log, lost.contains(&run.id)),
                    (Err(e), _) | (_, Err(e)) => return Resp::text(500, &e),
                };
                self.render(
                    "run.html",
                    context! { base => self.base(), page => "runs", run => v(&run), timeline => v(&timeline), flow => v(&flow), note, log => v(&log), lost, payload, trace, version, read_only => settings.read_only },
                )
            }
            Ok(None) => match self.source.archived_run(id).await {
                Ok(Some(row)) => self.render(
                    "run.html",
                    context! {
                        log => v(self.source.audit_log(id).await.unwrap_or_default()),
                        base => self.base(), page => "runs", run => v(&row.run),
                        archived_steps => row.archived_steps, note, read_only => true, lost => false,
                        payload => (),
                        version => self.source.versions(vec![id.to_owned()]).await.unwrap_or_default().remove(id),
                        trace => trace::link(&settings.trace_url, &row.run, Timestamp::now()),
                    },
                ),
                Ok(None) => Resp::text(404, "Not Found"),
                Err(e) => Resp::text(500, &e),
            },
            Err(e) => Resp::text(500, &e),
        }
    }

    /// Why an action is refused, if it is: read-only mode, or no `HX-Request` header (CSRF).
    fn refuse(req: &Req, settings: &Settings) -> Option<Resp> {
        if !req.htmx {
            return Some(Resp::text(403, "Forbidden"));
        }
        settings.read_only.then(|| {
            Resp::text(
                403,
                "Read-only mode: turn it off in Settings to run actions.",
            )
        })
    }

    async fn act(&self, req: &Req, settings: &Settings, id: &str, action: &str) -> Resp {
        if let Some(refused) = Self::refuse(req, settings) {
            return refused;
        }
        let note = match self.perform(action, id, req).await {
            Ok(done) if done.applied => {
                let mut note = match action {
                    "retry" if done.queued => "retry: done. Queued for a worker now.",
                    "retry" => {
                        "retry: done. It continues when workflow:recover and a queue worker run."
                    }
                    "resume" => {
                        "resume: done. The status updates once a queue worker runs the run."
                    }
                    "cancel" => "cancel: done",
                    _ => "done",
                }
                .to_owned();
                if let Some(problem) = done.problem {
                    let _ = write!(note, " ({problem})");
                }
                note
            }
            Ok(_) => format!("{action}: not applicable to this run"),
            Err(e) => format!("{action}: {e}"),
        };
        self.run_page(id, Some(note), req.actor.role, settings)
            .await
    }

    async fn bulk(&self, req: &Req, settings: &Settings) -> Resp {
        if let Some(refused) = Self::refuse(req, settings) {
            return refused;
        }
        let action = req.form.get("action").map_or_default(String::as_str);
        if !["cancel", "retry"].contains(&action) {
            return Resp::text(400, "bulk supports cancel and retry");
        }
        let ids: Vec<&str> = req
            .form
            .get("ids")
            .map_or_default(String::as_str)
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .take(BULK)
            .collect();
        let note = self.apply_many(action, &ids, req).await;
        self.runs_with_note(req, Some(note), settings).await
    }

    fn settings_page(&self, req: &Req, settings: &Settings, message: Option<(&str, bool)>) -> Resp {
        let rules_text = settings
            .rules
            .iter()
            .map(|r| {
                format!(
                    "{} {}",
                    match r.action {
                        Action::Allow => "allow",
                        Action::Deny => "deny",
                    },
                    r.cidr
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        self.render("settings.html", context! {
            base => self.base(), page => "settings", settings => v(settings), rules_text, ip => req.ip.to_string(),
            message => message.map(|m| m.0), is_error => message.is_some_and(|m| m.1),
        })
    }

    fn save_settings(&self, req: &Req, current: &Settings) -> Resp {
        if !req.htmx {
            return Resp::text(403, "Forbidden");
        }
        let rules = match parse_rules(req.form.get("rules").map_or("", String::as_str)) {
            Ok(rules) => rules,
            Err(e) => return self.settings_page(req, current, Some((&e, true))),
        };
        let alerts = match parse_alerts(&req.form, &current.alerts) {
            Ok(alerts) => alerts,
            Err(e) => return self.settings_page(req, current, Some((&e, true))),
        };
        // Like the alert fields: a post without the field keeps the saved value.
        let trace_url = req
            .form
            .get("trace_url")
            .map_or_else(|| current.trace_url.clone(), |url| url.trim().to_owned());
        if let Err(e) = trace::check(&trace_url) {
            return self.settings_page(req, current, Some((&e, true)));
        }
        let history_retention_days = match req.form.get("history_retention_days").map(|v| v.trim())
        {
            // Like the other later fields: not sent keeps the saved value.
            None => current.history_retention_days,
            Some("" | "0") => 0,
            Some(days) => match days.parse::<u32>() {
                Ok(days) if (7..=3650).contains(&days) => days,
                _ => {
                    return self.settings_page(
                        req,
                        current,
                        Some(("Keep history for 7 to 3650 days, or 0 for forever.", true)),
                    );
                }
            },
        };
        let next = Settings {
            history_retention_days,
            trace_url,
            enabled: req.form.contains_key("enabled"),
            read_only: req.form.contains_key("read_only"),
            prometheus: req.form.contains_key("prometheus"),
            show_payloads: req.form.contains_key("show_payloads"),
            views: current.views.clone(),
            mask: req
                .form
                .get("mask")
                .map_or_default(String::as_str)
                .split(['\n', ','])
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .take(100)
                .map(str::to_owned)
                .collect(),
            alerts,
            rules,
        };
        if self.ip_rules && next.check(req.ip) == Access::Blocked {
            return self.settings_page(
                req,
                current,
                Some(("Refused: these rules would block your own IP.", true)),
            );
        }
        if let Err(e) = self.store.save(&next) {
            return self.settings_page(req, current, Some((&format!("Could not save: {e}"), true)));
        }
        *self
            .settings
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = next.clone();
        self.settings_page(req, &next, Some(("Saved.", false)))
    }
}

/// Parse the settings page's rule text: one `allow <ip or cidr>` or `deny <ip or cidr>` per line.
///
/// # Errors
///
/// Names the first line that isn't a valid rule.
pub fn parse_rules(text: &str) -> Result<Vec<Rule>, String> {
    let mut rules = Vec::new();
    for (n, line) in text
        .lines()
        .enumerate()
        .map(|(i, l)| (i + 1, l.trim()))
        .filter(|(_, l)| !l.is_empty())
    {
        let (word, cidr) = line
            .split_once(char::is_whitespace)
            .ok_or(format!("line {n}: expected `allow <ip>` or `deny <ip>`"))?;
        let action = match word.to_ascii_lowercase().as_str() {
            "allow" => Action::Allow,
            "deny" => Action::Deny,
            _ => return Err(format!("line {n}: `{word}` is not allow or deny")),
        };
        let cidr = cidr.trim();
        if parse_cidr(cidr).is_none() {
            return Err(format!("line {n}: `{cidr}` is not an IP or CIDR"));
        }
        rules.push(Rule {
            action,
            cidr: cidr.to_owned(),
        });
    }
    Ok(rules)
}

/// A plain `name@host.tld` address: no spaces, display names or header-breaking characters.
fn valid_email(address: &str) -> bool {
    let Some((local, domain)) = address.split_once('@') else {
        return false;
    };
    let forbidden = |c: char| c.is_whitespace() || c.is_control() || "@<>,;\"()[]\\".contains(c);
    !local.is_empty()
        && !local.chars().any(forbidden)
        && !domain.chars().any(forbidden)
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
}

/// The webhook, `PagerDuty` key and workflow rules; a field the form didn't send keeps its value.
fn parse_channels(
    form: &BTreeMap<String, String>,
    current: &AlertSettings,
) -> Result<(String, String, String), String> {
    let field = |key: &str, saved: &str| {
        form.get(key)
            .map_or_else(|| saved.to_owned(), |v| v.trim().to_owned())
    };
    let webhook = field("webhook_url", &current.webhook_url);
    if !webhook.is_empty()
        && (!webhook.starts_with("https://") || webhook.chars().any(char::is_whitespace))
    {
        return Err("Webhook must be an https:// URL.".into());
    }
    let key = field("pagerduty_key", &current.pagerduty_key);
    if !key.is_empty() && (key.len() != 32 || !key.chars().all(|c| c.is_ascii_alphanumeric())) {
        return Err("A PagerDuty routing key is 32 letters and digits.".into());
    }
    let rules = field("workflow_rules", &current.workflow_rules);
    thresholds::parse(&rules)?;
    Ok((webhook, key, rules))
}

fn parse_alerts(
    form: &BTreeMap<String, String>,
    current: &AlertSettings,
) -> Result<AlertSettings, String> {
    // Only overwrite alert fields when the form submits them, so minimal posts keep defaults.
    let submitted = form.contains_key("alerts_enabled")
        || form.contains_key("slack_webhook")
        || form.contains_key("mail_to")
        || form.contains_key("webhook_url")
        || form.contains_key("pagerduty_key")
        || form.contains_key("workflow_rules")
        || form.contains_key("failure_rate_percent");
    if !submitted {
        return Ok(current.clone());
    }
    let slack_webhook = form
        .get("slack_webhook")
        .map_or_default(|s| s.trim().to_owned());
    // HTTPS only: the server posts to this URL, so plain HTTP would leak alert text in transit
    // and make the dashboard an easy way to reach internal HTTP services.
    if !slack_webhook.is_empty()
        && (!slack_webhook.starts_with("https://")
            || slack_webhook.chars().any(char::is_whitespace))
    {
        return Err("Slack webhook must be an https:// URL.".into());
    }
    let mail_to = form.get("mail_to").map_or_default(|s| s.trim().to_owned());
    if let Some(bad) = mail_to
        .split(',')
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .find(|r| !valid_email(r))
    {
        return Err(format!("`{bad}` is not an email address."));
    }
    let parse_u32 = |key: &str, default: u32, max: u32| -> Result<u32, String> {
        match form.get(key).map(|s| s.trim()).filter(|s| !s.is_empty()) {
            Some(v) => v
                .parse::<u32>()
                .ok()
                .filter(|&n| n <= max)
                .ok_or_else(|| format!("`{key}` must be a whole number up to {max}.")),
            None => Ok(default),
        }
    };
    let failure_rate_percent = u8::try_from(parse_u32(
        "failure_rate_percent",
        u32::from(current.failure_rate_percent),
        100,
    )?)
    .map_err(|_| "`failure_rate_percent` must be at most 100.".to_owned())?;
    let min_runs = parse_u32("min_runs", current.min_runs, 100_000)?;
    let overdue_threshold = parse_u32("overdue_threshold", current.overdue_threshold, 100_000)?;
    let heartbeat_max_age_minutes = parse_u32(
        "heartbeat_max_age_minutes",
        current.heartbeat_max_age_minutes,
        10_080,
    )?;
    let cooldown_minutes = parse_u32("cooldown_minutes", current.cooldown_minutes, 10_080)?;
    let (webhook_url, pagerduty_key, workflow_rules) = parse_channels(form, current)?;
    Ok(AlertSettings {
        webhook_url,
        pagerduty_key,
        workflow_rules,
        enabled: form.contains_key("alerts_enabled"),
        slack_webhook,
        mail_to,
        failure_rate_percent,
        min_runs,
        overdue_threshold,
        heartbeat_max_age_minutes,
        cooldown_minutes,
    })
}

impl Panel {
    /// The steps table the dashboard reads.
    #[must_use]
    pub fn steps_table(&self) -> &str {
        &self.steps_table
    }

    /// The runs table the dashboard reads.
    pub fn runs_table(&self) -> &str {
        &self.runs_table
    }

    /// The mount prefix, e.g. `/workflows`.
    pub fn base_path(&self) -> &str {
        &self.base
    }

    /// The mount prefix as template-safe text. It comes from developer config, never from a request.
    fn base(&self) -> minijinja::Value {
        minijinja::Value::from_safe_string(self.base.clone())
    }
}
