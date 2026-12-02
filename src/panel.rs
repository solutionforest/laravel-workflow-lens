//! The dashboard as a framework-agnostic request handler. Adapters turn their request into
//! [`Req`] and send back the [`Resp`].

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::{Arc, RwLock};

use minijinja::{Environment, context};

use crate::rules::{Access, Action, Rule, Settings, parse_cidr};
use crate::settings::SettingsStore;
use crate::source::{RunQuery, RunRow, STATUSES, Source};

const SAMPLE: usize = 1000;
const PAGE: usize = 50;

#[derive(Debug, Clone)]
pub struct Req {
    pub method: String,
    /// Path below the mount point, starting with `/` (`/` for the dashboard).
    pub path: String,
    pub query: BTreeMap<String, String>,
    pub form: BTreeMap<String, String>,
    pub ip: IpAddr,
    /// True when the request carries `HX-Request` (a custom header a cross-site form can't set).
    pub htmx: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resp {
    pub status: u16,
    pub content_type: &'static str,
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

pub struct Panel {
    base: String,
    runs_table: String,
    source: Arc<dyn Source>,
    store: Box<dyn SettingsStore>,
    settings: RwLock<Settings>,
    env: Environment<'static>,
}

impl Panel {
    /// `base` is the mount prefix, e.g. `/workflows` (no trailing slash; `""` for root).
    pub fn new(
        base: &str,
        runs_table: &str,
        source: Arc<dyn Source>,
        store: Box<dyn SettingsStore>,
    ) -> Self {
        let mut env = Environment::new();
        for (name, text) in [
            ("base.html", include_str!("../templates/base.html")),
            (
                "dashboard.html",
                include_str!("../templates/dashboard.html"),
            ),
            ("stats.html", include_str!("../templates/stats.html")),
            ("rows.html", include_str!("../templates/rows.html")),
            ("runs.html", include_str!("../templates/runs.html")),
            ("run.html", include_str!("../templates/run.html")),
            ("settings.html", include_str!("../templates/settings.html")),
        ] {
            env.add_template(name, text)
                .expect("embedded template compiles");
        }
        let settings = RwLock::new(store.load());
        Self {
            base: base.trim_end_matches('/').to_owned(),
            runs_table: runs_table.to_owned(),
            source,
            store,
            settings,
            env,
        }
    }

    pub fn settings(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }

    pub async fn handle(&self, req: Req) -> Resp {
        let settings = self.settings();
        if settings.check(req.ip) == Access::Blocked {
            return Resp::text(403, "Forbidden");
        }
        let is_settings = req.path == "/settings";
        if !settings.enabled && !is_settings && req.path != "/assets/htmx.js" {
            return Resp::text(404, "Not Found");
        }
        let segments: Vec<&str> = req
            .path
            .trim_matches('/')
            .split('/')
            .filter(|s| !s.is_empty())
            .collect();
        match (req.method.as_str(), segments.as_slice()) {
            ("GET" | "HEAD", []) => self.dashboard(&settings).await,
            ("GET" | "HEAD", ["partials", "stats"]) => self.stats_partial().await,
            ("GET" | "HEAD", ["runs"]) => self.runs(&req, false).await,
            ("GET" | "HEAD", ["runs", "rows"]) => self.runs(&req, true).await,
            ("GET" | "HEAD", ["runs", id]) => self.run(id).await,
            ("GET" | "HEAD", ["settings"]) => self.settings_page(&req, &settings, None),
            ("POST", ["settings"]) => self.save_settings(&req, &settings),
            ("GET" | "HEAD", ["assets", "htmx.js"]) => Resp {
                status: 200,
                content_type: "text/javascript; charset=utf-8",
                body: include_str!("htmx.min.js").to_owned(),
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

    async fn counts(&self) -> Result<(Vec<minijinja::Value>, Vec<RunRow>), String> {
        let runs = self
            .source
            .runs(RunQuery {
                limit: SAMPLE,
                ..RunQuery::default()
            })
            .await?;
        let stats = STATUSES
            .iter()
            .map(|s| context! { name => *s, count => runs.iter().filter(|r| r.status == *s).count() })
            .collect();
        Ok((stats, self.source.overdue().await?))
    }

    async fn dashboard(&self, settings: &Settings) -> Resp {
        match self.counts().await {
            Ok((stats, overdue)) => self.render("dashboard.html", context! {
                base => self.base(), page => "dashboard", stats, overdue, sample => SAMPLE, paused => !settings.enabled,
            }),
            Err(e) => Resp::text(500, &e),
        }
    }

    async fn stats_partial(&self) -> Resp {
        match self.counts().await {
            Ok((stats, overdue)) => self.render(
                "stats.html",
                context! { base => self.base(), stats, overdue, sample => SAMPLE },
            ),
            Err(e) => Resp::text(500, &e),
        }
    }

    async fn runs(&self, req: &Req, rows_only: bool) -> Resp {
        let status = req
            .query
            .get("status")
            .filter(|s| STATUSES.contains(&s.as_str()))
            .cloned();
        let workflow = req.query.get("workflow").filter(|s| !s.is_empty()).cloned();
        let query = RunQuery {
            status: status.clone(),
            workflow: workflow.clone(),
            limit: PAGE,
        };
        match self.source.runs(query).await {
            Ok(runs) => {
                let ctx = context! {
                    base => self.base(), page => "runs", runs, statuses => STATUSES,
                    status => status.unwrap_or_default(), workflow => workflow.unwrap_or_default(),
                };
                self.render(if rows_only { "rows.html" } else { "runs.html" }, ctx)
            }
            Err(e) => Resp::text(500, &e),
        }
    }

    async fn run(&self, id: &str) -> Resp {
        match self.source.run(id).await {
            Ok(Some((run, steps))) => self.render(
                "run.html",
                context! { base => self.base(), page => "runs", run, steps },
            ),
            Ok(None) => Resp::text(404, "Not Found"),
            Err(e) => Resp::text(500, &e),
        }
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
            base => self.base(), page => "settings", settings, rules_text, ip => req.ip.to_string(),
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
        let next = Settings {
            enabled: req.form.contains_key("enabled"),
            read_only: req.form.contains_key("read_only"),
            rules,
        };
        if next.check(req.ip) == Access::Blocked {
            return self.settings_page(
                req,
                current,
                Some(("Refused: these rules would block your own IP.", true)),
            );
        }
        if let Err(e) = self.store.save(&next) {
            return self.settings_page(req, current, Some((&format!("Could not save: {e}"), true)));
        }
        *self.settings.write().unwrap() = next.clone();
        self.settings_page(req, &next, Some(("Saved.", false)))
    }
}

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

impl Panel {
    /// The mount prefix as template-safe text. It comes from developer config, never from a request.
    pub fn runs_table(&self) -> &str {
        &self.runs_table
    }

    pub fn base_path(&self) -> &str {
        &self.base
    }

    fn base(&self) -> minijinja::Value {
        minijinja::Value::from_safe_string(self.base.clone())
    }
}
