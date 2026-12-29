use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub keep_display_awake: bool,
    pub dim_display_instead_of_sleep: bool,
    pub duration_secs: Option<u64>,
    pub battery_cutoff: Option<u8>,
    pub require_ac: bool,
    pub watch_apps: Vec<WatchEntryConfig>,
    pub watch_interfaces: Vec<WatchEntryConfig>,
    pub max_log_size_bytes: usize,
    pub thermal_protection: bool,
    pub scheduled_at_epoch: Option<u64>,
    pub schedule_duration_secs: u64,
    pub terms_version: u32,
    pub onboarding_version: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct WatchEntryConfig {
    pub name: String,
    pub enabled: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            keep_display_awake: true,
            dim_display_instead_of_sleep: false,
            duration_secs: None,
            battery_cutoff: None,
            require_ac: false,
            watch_apps: Vec::new(),
            watch_interfaces: Vec::new(),
            max_log_size_bytes: 1_048_576,
            thermal_protection: true,
            scheduled_at_epoch: None,
            schedule_duration_secs: 3600,
            terms_version: 0,
            onboarding_version: 0,
        }
    }
}

fn config_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".matcha/config.toml"))
}

pub fn load() -> Config {
    let Some(path) = config_path() else {
        return Config::default();
    };
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| toml::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn save(config: &Config) {
    let _ = save_checked(config);
}

pub fn save_checked(config: &Config) -> Result<(), String> {
    let Some(path) = config_path() else {
        return Err("HOME is not set; cannot locate ~/.matcha/config.toml".into());
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|error| format!("Could not create {}: {error}", dir.display()))?;
    }
    let text = toml::to_string_pretty(config)
        .map_err(|error| format!("Could not serialize Matcha settings: {error}"))?;
    std::fs::write(&path, text)
        .map_err(|error| format!("Could not write {}: {error}", path.display()))
}
