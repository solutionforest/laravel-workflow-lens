//! Waterline-style dashboard for [Laravel Rust](https://github.com/laravel/rust) durable
//! workflows: run history, step timelines, sleeping and waiting runs, failure recovery, trends
//! and alerts, served from your app at `/workflows` with no frontend build.
//!
//! # Installation
//!
//! Register the service provider. It adds the dashboard's routes, migrations, history listeners
//! and scheduled tasks, so this is the whole install:
//!
//! ```no_run
//! # #[cfg(feature = "laravel")]
//! # mod app {
//! use laravel::Application;
//! use workflow_lens::WorkflowLens;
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
//! See `WorkflowLens` (with the `laravel` feature) for its options, such as `.path("/ops/workflows")`.
//!
//! # Wiring it yourself
//!
//! The provider is a shortcut for these calls. Use them directly to take only some parts, or to
//! change one; this is also how the dashboard is set up behind a proxy:
//!
//! ```no_run
//! # #[cfg(feature = "laravel")]
//! # mod app {
//! use laravel::Application;
//!
//! pub fn main() -> std::process::ExitCode {
//!     Application::configure()
//!         // Summarize finished runs, so history survives `workflow:prune`.
//!         .with_events(|events, _| workflow_lens::history::listen(events))
//!         .with_schedule(|schedule, _| {
//!             schedule
//!                 .command("workflow:recover")
//!                 .every_minute()
//!                 .on_success(workflow_lens::audit::record_recover);
//!             schedule.call(workflow_lens::alerts::tick).every_five_minutes();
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
//! The tables then come from your own migrations, calling `history::migrate`, `audit::migrate`
//! and `metrics::migrate` (all with the `laravel` feature). Each is optional: without it, the
//! dashboard keeps less.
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
#[cfg(feature = "laravel")]
pub mod provider;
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
#[cfg(feature = "laravel")]
pub use provider::WorkflowLens;
