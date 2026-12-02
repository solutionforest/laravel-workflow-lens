//! Where the panel's settings are kept: a JSON file in production, memory in tests.

use crate::rules::Settings;
use std::path::PathBuf;
use std::sync::Mutex;

/// Where the panel's settings live between restarts.
pub trait SettingsStore: Send + Sync + 'static {
    /// The saved settings, or defaults when there are none.
    fn load(&self) -> Settings;
    /// Persist `settings`.
    ///
    /// # Errors
    ///
    /// A message for the settings page when they couldn't be saved.
    fn save(&self, settings: &Settings) -> Result<(), String>;
}

/// JSON file, e.g. `storage/app/workflow-lens.json`. A missing or broken file loads defaults.
#[derive(Debug, Clone)]
pub struct FileSettings(pub PathBuf);

impl SettingsStore for FileSettings {
    fn load(&self) -> Settings {
        std::fs::read_to_string(&self.0)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }
    fn save(&self, settings: &Settings) -> Result<(), String> {
        if let Some(dir) = self.0.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let tmp = self.0.with_extension("tmp");
        std::fs::write(
            &tmp,
            serde_json::to_vec_pretty(settings).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &self.0).map_err(|e| e.to_string())
    }
}

/// For tests and apps that keep settings in code.
#[derive(Debug, Default)]
pub struct MemorySettings(pub Mutex<Option<Settings>>);

impl SettingsStore for MemorySettings {
    fn load(&self) -> Settings {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .unwrap_or_default()
    }
    fn save(&self, s: &Settings) -> Result<(), String> {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(s.clone());
        Ok(())
    }
}

/// Immutable settings for public demos or config-as-code deployments: every save is refused.
#[derive(Debug, Clone)]
pub struct ReadOnlySettings(pub Settings);

impl SettingsStore for ReadOnlySettings {
    fn load(&self) -> Settings {
        self.0.clone()
    }

    fn save(&self, _: &Settings) -> Result<(), String> {
        Err("settings are locked in this deployment".into())
    }
}
