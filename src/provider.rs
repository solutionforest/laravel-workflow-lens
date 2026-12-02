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
use laravel::foundation::ServiceProvider;

use crate::laravel::{Config, mount};
use crate::{alerts, audit, history};

/// The Workflow Lens service provider. Every option has a default, so `WorkflowLens::new()` is a
/// complete install.
#[derive(Debug, Clone)]
pub struct WorkflowLens {
    path: String,
    settings_path: PathBuf,
    schedule_recover: bool,
    schedule_alerts: bool,
}

impl Default for WorkflowLens {
    fn default() -> Self {
        let config = Config::default();
        Self {
            path: config.prefix,
            settings_path: config.settings_path,
            schedule_recover: true,
            schedule_alerts: true,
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

        app.migrations()
            .add(laravel::db::migrations!("database/migrations"));

        history::listen(app.events());

        if self.schedule_recover {
            app.schedule()
                .command("workflow:recover")
                .every_minute()
                .on_success(audit::record_recover);
        }
        if self.schedule_alerts {
            app.schedule().call(alerts::tick).every_five_minutes();
        }

        // `routes`, not `web`: the dashboard guards its own writes (IP rules, read-only mode and
        // an `HX-Request` header), so it needs no session or CSRF middleware.
        app.routing().routes(move |route| mount(route, config));
    }
}
