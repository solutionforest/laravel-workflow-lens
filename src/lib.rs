//! Waterline-style dashboard for Laravel Rust durable workflows.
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
pub use settings::{FileSettings, MemorySettings, SettingsStore};
pub use source::{MetricPoint, MetricSeries, RunQuery, RunRow, Source, StepRow};

#[cfg(feature = "laravel")]
pub use laravel::{Config, mount};
