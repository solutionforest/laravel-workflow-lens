//! Waterline-style dashboard for Laravel Rust durable workflows.
#[cfg(feature = "laravel")]
pub mod audit;
pub mod failures;
#[cfg(feature = "laravel")]
pub mod history;
#[cfg(feature = "laravel")]
pub mod laravel;
pub mod panel;
pub mod paused;
pub mod rules;
pub mod settings;
pub mod source;
pub mod timeline;

pub use panel::{Panel, Req, Resp};
pub use rules::{Action, Rule, Settings};
pub use settings::{FileSettings, MemorySettings, SettingsStore};
pub use source::{RunQuery, RunRow, Source, StepRow};

#[cfg(feature = "laravel")]
pub use laravel::{Config, mount};
