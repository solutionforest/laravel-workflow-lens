//! Horizon-style observability and recovery dashboard for
//! [Laravel Rust](https://github.com/laravel/rust) durable workflows: run history, step timelines,
//! sleeping and waiting runs, failure recovery, trends, and alerts — served from your app at
//! `/workflows` with zero frontend build.
//!
//! # Installation
//!
//! Register the `WorkflowLens` service provider. It registers the dashboard routes, migrations,
//! history listeners, and scheduled tasks in one line:
//!
//! ```no_run
//! # #[cfg(feature = "laravel")]
//! # mod app {
//! use laravel::Application;
//! use laravel_workflow_lens::WorkflowLens;
//!
//! pub fn main() -> std::process::ExitCode {
//!     Application::configure()
//!         .with_providers(|providers| {
//!             providers.add(WorkflowLens::new());
//!         })
//!         .run()
//! }
//! # }
//! # fn main() {}
//! ```
//!
//! See `WorkflowLens` (with the `laravel` feature) for configuration options such as
//! `.path("/ops/workflows")`.
//!
//! # Wiring It Yourself
//!
//! The service provider is a convenient shortcut for the calls below. Use them directly if you
//! only want specific pieces or prefer manual setup; this example also shows how to trust a
//! reverse proxy:
//!
//! ```no_run
//! # #[cfg(feature = "laravel")]
//! # mod app {
//! use laravel::Application;
//!
//! pub fn main() -> std::process::ExitCode {
//!     Application::configure()
//!         // Summarize finished runs so history survives `workflow:prune`.
//!         .with_events(|events, _| laravel_workflow_lens::history::listen(events))
//!         .with_schedule(|schedule, _| {
//!             schedule
//!                 .command("workflow:recover")
//!                 .every_minute()
//!                 .on_success(laravel_workflow_lens::audit::record_recover);
//!             schedule.call(laravel_workflow_lens::alerts::tick).every_five_minutes();
//!         })
//!         // Behind nginx, Caddy, or a load balancer, trust it so IP rules see real client IPs.
//!         .with_middleware(|middleware, _| {
//!             middleware.trust_proxies(["10.0.0.0/8"]);
//!         })
//!         // `routes`, not `web`: the dashboard guards its own writes.
//!         .with_routing(|routing, _| {
//!             routing.routes(|route| {
//!                 laravel_workflow_lens::mount(route, laravel_workflow_lens::Config::default());
//!             });
//!         })
//!         .run()
//! }
//! # }
//! # fn main() {}
//! ```
//!
//! When wiring manually, add your own migrations calling `history::migrate`, `audit::migrate`,
//! and `metrics::migrate` (all require the `laravel` feature). Each table is optional; without it,
//! the dashboard degrades gracefully.
//!
//! # Without Laravel
//!
//! With `default-features = false`, [`Panel`] is a framework-independent handler over any
//! [`source::Source`]: pass a [`Req`], receive a [`Resp`].
mod actions;
pub mod alerts;
#[cfg(feature = "laravel")]
pub mod audit;
#[cfg(feature = "laravel")]
mod bulk;
pub mod export;
pub mod failures;
pub mod flow;
#[cfg(feature = "laravel")]
pub mod history;
#[cfg(feature = "laravel")]
pub mod laravel;
pub mod metrics;
pub mod panel;
pub mod paused;
pub mod payload;
#[cfg(feature = "laravel")]
pub mod provider;
pub mod query;
pub mod queues;
pub mod rules;
pub mod settings;
pub mod source;
#[cfg(all(test, any(feature = "sqlite", feature = "mysql", feature = "postgres")))]
mod test_db;
pub mod thresholds;
pub mod timeline;
pub mod trace;
#[cfg(feature = "laravel")]
pub mod workers;

pub use panel::{Panel, Req, Resp};
pub use rules::{Action, Actor, AlertSettings, Role, Rule, SavedView, Settings};
pub use settings::{FileSettings, MemorySettings, ReadOnlySettings, SettingsStore};
pub use source::{MetricPoint, MetricSeries, RunQuery, RunRow, Source, StepRow};

#[cfg(feature = "laravel")]
pub use laravel::{Config, GateFuture, authorize, ignore_ip_rules, mount, mount_with_store};
#[cfg(feature = "laravel")]
pub use provider::WorkflowLens;
