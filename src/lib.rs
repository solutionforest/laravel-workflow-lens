//! Waterline-style dashboard for [Laravel Rust](https://github.com/laravel/rust) durable
//! workflows: run history, step timelines, sleeping and waiting runs, failure recovery, trends
//! and alerts, served from your app at `/workflows` with no frontend build.
//!
//! # Setup
//!
//! Mount the dashboard, keep summaries when runs are pruned, and schedule the recover heartbeat
//! and the metrics and alerts tick. This is the example from the documentation site, compiled by
//! `cargo test --doc` so it can't drift from the API:
//!
//! ```no_run
//! # #[cfg(feature = "laravel")]
//! # mod app {
//! use std::process::ExitCode;
//!
//! use laravel::Application;
//!
//! pub fn main() -> ExitCode {
//!     Application::configure()
//!         // Capture completed, failed and cancelled summaries before `workflow:prune` removes runs.
//!         .with_events(|events, _| workflow_lens::history::listen(events))
//!         .with_schedule(|schedule, _| {
//!             schedule
//!                 .command("workflow:recover")
//!                 .every_five_minutes()
//!                 .on_success(workflow_lens::audit::record_recover);
//!             schedule.call(workflow_lens::alerts::tick).every_five_minutes();
//!             schedule.command("workflow:prune").daily();
//!         })
//!         // Behind nginx, Caddy or a load balancer, trust it so the IP rules see real clients.
//!         .with_middleware(|middleware, _| {
//!             middleware.trust_proxies(["10.0.0.0/8"]);
//!         })
//!         // `routes`, not `web`: the dashboard guards its own writes.
//!         .with_routing(|routing, _| {
//!             routing.routes(|route| {
//!                 workflow_lens::mount(route, workflow_lens::Config::default());
//!             });
//!         })
//!         .run()
//! }
//! # }
//! # fn main() {}
//! ```
//!
//! Each optional table has a migration helper: `history::migrate`, `audit::migrate` and
//! `metrics::migrate` (all with the `laravel` feature). Without them the dashboard still works; it just keeps less.
//!
//! # Without Laravel
//!
//! With `default-features = false`, [`Panel`] is a framework-independent handler over any
//! [`source::Source`]: give it a [`Req`], get a [`Resp`].
pub mod alerts;
#[cfg(feature = "laravel")]
pub mod audit;
pub mod failures;
#[cfg(feature = "laravel")]
pub mod history;
#[cfg(feature = "laravel")]
pub mod laravel;
pub mod metrics;
pub mod panel;
pub mod paused;
pub mod rules;
pub mod settings;
pub mod source;
#[cfg(all(test, any(feature = "sqlite", feature = "mysql", feature = "postgres")))]
mod test_db;
pub mod timeline;

pub use panel::{Panel, Req, Resp};
pub use rules::{Action, AlertSettings, Rule, Settings};
pub use settings::{FileSettings, MemorySettings, ReadOnlySettings, SettingsStore};
pub use source::{MetricPoint, MetricSeries, RunQuery, RunRow, Source, StepRow};

#[cfg(feature = "laravel")]
pub use laravel::{Config, mount, mount_with_store};
