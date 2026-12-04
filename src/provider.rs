//! Workflow Lens as a Laravel Rust service provider: register it once and the dashboard is ready.
//!
//! ```no_run
//! use laravel::Application;
//! use laravel_workflow_lens::WorkflowLens;
//!
//! Application::configure()
//!     .with_providers(|providers| {
//!         providers.add(WorkflowLens::new());
//!     })
//!     .run();
//! ```
//!
//! Registering [`WorkflowLens`] automatically sets up everything the dashboard needs:
//!
//! - **Routes**: mounts the dashboard at `/workflows`.
//! - **Migrations**: registers the history, audit, metrics, and alerts tables for your app's `migrate`.
//! - **Listeners**: summarizes finished runs so their history survives `workflow:prune`.
//! - **Schedule**: runs `workflow:recover` every minute (reporting its heartbeat to the dashboard)
//!   and runs the metrics and alerts tick every five minutes.

use std::path::PathBuf;

use laravel::config::workflow::StoreConfig;
use laravel::container::Registrar;
use laravel::foundation::{Host, ServiceProvider};
use laravel::http::Request;
use laravel::time::ToSpan;
use std::sync::Arc;

use crate::laravel::{
    Config, Gate, GateFuture, ignore_ip_rules, mount, set_gate, use_settings_path, use_tables,
};
use crate::{alerts, audit, history, workers};

laravel::db::migrations!(fn workflow_lens_migrations = "database/migrations");

/// The Workflow Lens service provider. Every option has a default, so `WorkflowLens::new()` is a
/// complete install.
#[derive(Debug, Clone)]
pub struct WorkflowLens {
    path: String,
    settings_path: PathBuf,
    schedule_recover: bool,
    schedule_alerts: bool,
    gate: Option<GateHandle>,
    ignore_ip_rules: bool,
    version: Option<String>,
}

#[derive(Clone)]
struct GateHandle(Gate);

impl std::fmt::Debug for GateHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Gate")
    }
}

impl Default for WorkflowLens {
    fn default() -> Self {
        let config = Config::default();
        Self {
            path: config.prefix,
            settings_path: config.settings_path,
            schedule_recover: true,
            schedule_alerts: true,
            gate: None,
            ignore_ip_rules: false,
            version: None,
        }
    }
}

impl WorkflowLens {
    /// Serve the dashboard at `/workflows`, storing settings in `storage/app/workflow-lens.json`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Serve the dashboard at a custom path, such as `/ops/workflows`.
    #[must_use]
    pub fn path(mut self, path: impl Into<String>) -> Self {
        self.path = path.into();
        self
    }

    /// Store the settings panel's JSON file at a custom path.
    #[must_use]
    pub fn settings_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.settings_path = path.into();
        self
    }

    /// Skip scheduling `workflow:recover`. If you schedule it yourself, attach
    /// `.on_success(laravel_workflow_lens::audit::record_recover)` to keep the heartbeat check active.
    #[must_use]
    pub fn without_recover_schedule(mut self) -> Self {
        self.schedule_recover = false;
        self
    }

    /// Skip scheduling the five-minute metrics and alerts tick. The Trends page will aggregate
    /// recent runs on the fly and no alert notifications will be sent.
    #[must_use]
    pub fn without_alerts_schedule(mut self) -> Self {
        self.schedule_alerts = false;
        self
    }

    /// Decide who may open the dashboard with your app's own users, like Horizon's
    /// `viewHorizon` gate. Return an [`Actor::operator`](crate::Actor::operator), an
    /// [`Actor::viewer`](crate::Actor::viewer), or `None` to refuse with 403. The routes then run
    /// in the `web` group, so the session works.
    ///
    /// ```no_run
    /// # use laravel_workflow_lens::{Actor, WorkflowLens};
    /// let lens = WorkflowLens::new().authorize(|request| {
    ///     Box::pin(async move {
    ///         // Use your own user and policy here, for example `request.user::<User>()`.
    ///         let admin = request.header("x-admin-email");
    ///         Ok(admin.map(Actor::operator))
    ///     })
    /// });
    /// ```
    #[must_use]
    pub fn authorize<F>(mut self, gate: F) -> Self
    where
        F: for<'a> Fn(&'a Request) -> GateFuture<'a> + Send + Sync + 'static,
    {
        self.gate = Some(GateHandle(Arc::new(gate)));
        self
    }

    /// Let the gate alone decide who gets in, instead of the gate and the IP rules. Does nothing
    /// unless [`authorize`](Self::authorize) is also set.
    #[must_use]
    pub fn without_ip_rules(mut self) -> Self {
        self.ignore_ip_rules = true;
        self
    }

    /// Name the code you deploy, such as a git commit. Failures then show which versions they
    /// happened on. Without this, the `APP_VERSION` environment variable is used when set.
    #[must_use]
    pub fn version(mut self, name: impl Into<String>) -> Self {
        self.version = Some(name.into());
        self
    }

    /// The mount config: the path and settings file from this provider, and the table names from
    /// the app's workflow store, so a renamed table needs no extra setting.
    fn config(&self, app: &Registrar) -> Config {
        let mut config = Config {
            prefix: self.path.clone(),
            settings_path: self.settings_path.clone(),
            ..Config::default()
        };
        let workflow = &app.config().workflow;
        if let Some(StoreConfig::Database(store)) = workflow.stores.get(&workflow.default) {
            config.runs_table.clone_from(&store.runs_table);
            config.steps_table.clone_from(&store.steps_table);
            config.waits_table.clone_from(&store.waits_table);
        }
        config
    }
}

impl ServiceProvider for WorkflowLens {
    fn register(&self, app: &mut Registrar) {
        let config = self.config(app);
        use_tables(&config);
        use_settings_path(&config.settings_path);

        app.migrations().add(workflow_lens_migrations());

        if let Some(version) = self
            .version
            .clone()
            .or_else(|| std::env::var("APP_VERSION").ok())
        {
            history::version(version);
        }
        history::listen(app.events());

        // Ticks run inside each `queue:work`, so a worker that stops stops reporting.
        app.ticks()
            .every(15.seconds(), workers::beat)
            .immediately()
            .when(Host::is_worker);

        if self.schedule_recover {
            app.schedule()
                .command("workflow:recover")
                .every_minute()
                .on_success(audit::record_recover);
        }
        // Does nothing until a retention is set in Settings.
        app.schedule().call(history::prune_expired).daily();
        if self.schedule_alerts {
            app.schedule().call(alerts::tick).every_five_minutes();
        }

        if let Some(gate) = &self.gate {
            set_gate(Arc::clone(&gate.0));
            if self.ignore_ip_rules {
                ignore_ip_rules();
            }
            // `web`: the gate needs the session. The page sends the CSRF token with each write.
            app.routing().web(move |route| mount(route, config));
        } else {
            // `routes`, not `web`: the dashboard guards its own writes (IP rules, read-only mode
            // and an `HX-Request` header), so it needs no session or CSRF middleware.
            app.routing().routes(move |route| mount(route, config));
        }
    }
}
