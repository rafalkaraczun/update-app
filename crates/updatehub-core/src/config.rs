use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Auto,
    Notify,
    Ignore,
    Pin,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    pub mode: Mode,
    /// Auto mode may also apply major (and unknown-scheme) jumps. Off by default.
    pub allow_major: bool,
    /// Informational for `pin` mode: the version the package is held at.
    pub pin_version: Option<String>,
}

impl Default for Rule {
    fn default() -> Self {
        Self { mode: Mode::Notify, allow_major: false, pin_version: None }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    /// Periodic background checks (every `check_interval_hours`).
    pub enabled: bool,
    pub check_on_start: bool,
    /// Launch UpdateHub at login (minimised to tray).
    pub autostart: bool,
    pub notifications: bool,
    /// Master switch: without it nothing is ever upgraded automatically,
    /// whatever the per-source / per-package policies say.
    pub auto_upgrade: bool,
    /// Restrict auto-upgrade to `window_start`..`window_end` (local time, "HH:MM", may cross midnight).
    pub window_enabled: bool,
    pub window_start: String,
    pub window_end: String,
    pub allow_on_battery: bool,
    pub allow_metered: bool,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            enabled: true,
            check_on_start: true,
            autostart: false,
            notifications: true,
            auto_upgrade: false,
            window_enabled: false,
            window_start: "02:00".into(),
            window_end: "06:00".into(),
            allow_on_battery: false,
            allow_metered: false,
        }
    }
}

/// "Unused applications" report. Read-only: nothing is ever uninstalled by UpdateHub.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Unused {
    /// Apps not opened for at least this many days are listed.
    pub threshold_days: u32,
    /// Normalised names the user chose to always keep (hidden from the report).
    pub keep: Vec<String>,
}

impl Default for Unused {
    fn default() -> Self {
        Self { threshold_days: 365, keep: Vec::new() }
    }
}

/// Self-update of UpdateHub. Off until an endpoint is configured; installs only on a click,
/// and only packages signed with the key embedded in the app.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SelfUpdate {
    pub enabled: bool,
    /// HTTPS URL of the update manifest (`latest.json`).
    pub endpoint: String,
}

/// Vulnerability audit of project dependencies. Outdated detection is always on;
/// auditing talks to external services, so each source is a separate switch.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Audit {
    /// Official CLIs: `npm audit`, `pip-audit` (when installed).
    pub native: bool,
    /// OSV.dev: sends package name, version and ecosystem (nothing else) to api.osv.dev. Off by default.
    pub osv: bool,
}

impl Default for Audit {
    fn default() -> Self {
        Self { native: true, osv: false }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub language: String,
    pub theme: String,
    pub check_interval_hours: u32,
    pub schedule: Schedule,
    /// Project folders to scan (read-only report).
    pub projects: Vec<String>,
    pub audit: Audit,
    pub updater: SelfUpdate,
    pub unused: Unused,
    pub default_rule: Rule,
    /// Per adapter id, e.g. `[adapters.npm]`.
    pub adapters: BTreeMap<String, Rule>,
    /// Per package, key `"adapter:id"`, e.g. `[packages."winget:Git.Git"]`.
    pub packages: BTreeMap<String, Rule>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: "pl".into(),
            theme: "system".into(),
            check_interval_hours: 6,
            schedule: Schedule::default(),
            projects: Vec::new(),
            audit: Audit::default(),
            updater: SelfUpdate::default(),
            unused: Unused::default(),
            default_rule: Rule::default(),
            adapters: BTreeMap::new(),
            packages: BTreeMap::new(),
        }
    }
}

impl Config {
    /// Package rule > adapter rule > default rule.
    pub fn rule_for(&self, adapter: &str, pkg_id: &str) -> &Rule {
        self.packages
            .get(&format!("{adapter}:{pkg_id}"))
            .or_else(|| self.adapters.get(adapter))
            .unwrap_or(&self.default_rule)
    }

    pub fn load(path: &Path) -> Result<Config> {
        if !path.exists() {
            return Ok(Config::default());
        }
        let s = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        toml::from_str(&s).with_context(|| format!("parsing {}", path.display()))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        // Write beside the file, then swap: a crash must not leave half a settings file.
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, toml::to_string_pretty(self)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

/// %APPDATA%\UpdateHub on Windows, ~/Library/Application Support/UpdateHub on macOS.
pub fn data_dir() -> PathBuf {
    // Explicit override (testing / portable use). Note that setting APPDATA alone does not work
    // on Windows, because the OS folder API ignores that variable.
    if let Some(d) = std::env::var_os("UPDATEHUB_DATA_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("UpdateHub")
}
