//! Configuration. Every field has a default, so a partial file (or none) works.
//!
//! Lookup order: `$KESTREL_CONFIG`, the user config file
//! (`~/.config/kestrel/config.toml`, or `%APPDATA%\kestrel\config.toml` on Windows),
//! then `config/kestrel.toml` in a source checkout.

use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Whole configuration file.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub server: Server,
    pub intervals: Intervals,
    pub schedule: Schedule,
    pub thresholds: Thresholds,
    pub targets: Targets,
    pub paths: Paths,
    pub retention: Retention,
    pub actions: Actions,
    pub scan: Scan,
    pub ui: Ui,
    /// Source checkout, when running from one (set at load time).
    #[serde(skip)]
    pub home: Option<PathBuf>,
    /// File the settings were read from (set at load time).
    #[serde(skip)]
    pub file: Option<PathBuf>,
}

/// HTTP server settings.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Server {
    pub port: u16,
}

impl Default for Server {
    fn default() -> Self {
        Self { port: 8765 }
    }
}

/// Sampling intervals in seconds.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Intervals {
    pub fast_active: u64,
    pub fast_idle: u64,
    pub active_window: u64,
    pub storage: u64,
    pub battery: u64,
    pub history: u64,
    pub docker_df: u64,
}

impl Default for Intervals {
    fn default() -> Self {
        Self {
            fast_active: 3,
            fast_idle: 30,
            active_window: 20,
            storage: 60,
            battery: 300,
            history: 30,
            docker_df: 1800,
        }
    }
}

/// Hours between scheduled heavy jobs (0 = manual only).
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Schedule {
    pub scan_windows: u64,
    #[serde(alias = "scan_wsl")]
    pub scan_unix: u64,
    pub disk_health: u64,
    pub cleaner_report: u64,
    pub startup_delay_min: u64,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            scan_windows: 24,
            scan_unix: 24,
            disk_health: 24,
            cleaner_report: 24,
            startup_delay_min: 10,
        }
    }
}

/// Alert thresholds.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Thresholds {
    pub disk_free_pct_critical: f64,
    pub disk_free_pct_watch: f64,
    pub reclaimable_gib_watch: f64,
    pub reclaimable_gib_info: f64,
    pub mem_available_pct_critical: f64,
    pub mem_available_pct_watch: f64,
    pub vm_cache_gib_watch: f64,
    pub wsl_swap_used_pct_watch: f64,
    pub commit_pct_watch: f64,
    pub battery_health_pct_watch: f64,
    pub battery_health_pct_critical: f64,
    /// Charge level (%) below which a discharging battery is "watch".
    pub battery_charge_pct_watch: f64,
    /// Charge level (%) below which a discharging battery is "critical".
    pub battery_charge_pct_critical: f64,
    /// Minutes of runtime left below which a discharging battery is "critical".
    pub battery_minutes_left_critical: f64,
    pub ssd_used_pct_watch: f64,
    pub ssd_temp_c_watch: f64,
    pub cpu_temp_c_watch: f64,
    pub proc_cpu_pct_high: f64,
    pub proc_cpu_high_minutes: f64,
    pub proc_mem_growth_mib: f64,
    pub disk_full_days_critical: f64,
    pub disk_full_days_watch: f64,
    pub docker_reclaimable_gib_watch: f64,
    pub stale_swap_gib_info: f64,
    /// A CPU temperature alert stays open until the reading is this many °C
    /// below `cpu_temp_c_watch` (hysteresis, so 89/91 °C does not flap).
    pub cpu_temp_resolve_margin_c: f64,
    /// Temperature and memory/cache alerts resolve only after their condition
    /// has been clear for this many minutes.
    pub alert_resolve_minutes: f64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            disk_free_pct_critical: 5.0,
            disk_free_pct_watch: 15.0,
            reclaimable_gib_watch: 10.0,
            reclaimable_gib_info: 3.0,
            mem_available_pct_critical: 8.0,
            mem_available_pct_watch: 15.0,
            vm_cache_gib_watch: 3.0,
            wsl_swap_used_pct_watch: 50.0,
            commit_pct_watch: 90.0,
            battery_health_pct_watch: 80.0,
            battery_health_pct_critical: 60.0,
            battery_charge_pct_watch: 15.0,
            battery_charge_pct_critical: 8.0,
            battery_minutes_left_critical: 8.0,
            ssd_used_pct_watch: 80.0,
            ssd_temp_c_watch: 70.0,
            cpu_temp_c_watch: 90.0,
            proc_cpu_pct_high: 80.0,
            proc_cpu_high_minutes: 5.0,
            proc_mem_growth_mib: 200.0,
            disk_full_days_critical: 3.0,
            disk_full_days_watch: 14.0,
            docker_reclaimable_gib_watch: 5.0,
            stale_swap_gib_info: 1.0,
            cpu_temp_resolve_margin_c: 5.0,
            alert_resolve_minutes: 10.0,
        }
    }
}

/// Targets shown on the health bars.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Targets {
    pub storage_free_pct: f64,
    pub memory_available_pct: f64,
    pub battery_health_pct: f64,
}

impl Default for Targets {
    fn default() -> Self {
        Self {
            storage_free_pct: 20.0,
            memory_available_pct: 25.0,
            battery_health_pct: 80.0,
        }
    }
}

/// File locations. Empty means "pick the default for this platform".
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Paths {
    /// WSL only: Windows `kestrel.exe` used as the helper.
    pub helper: String,
    pub db: String,
    /// Windows path where approved PowerShell scripts are written.
    pub windows_actions_dir: String,
    /// Optional cleanup script with `-Action Report|Clean` (see README).
    pub cleaner_script: String,
    pub docker_cli: String,
}

/// Folder scan roots. Empty means the platform default.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Scan {
    pub windows_root: String,
    pub unix_root: String,
}

/// Interface settings.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Ui {
    /// "en" or "id"; the dashboard can switch it at runtime.
    pub language: String,
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            language: "en".into(),
        }
    }
}

/// History retention.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Retention {
    pub raw_hours: u64,
    pub hourly_days: u64,
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            raw_hours: 24,
            hourly_days: 90,
        }
    }
}

/// Approval flow settings.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Actions {
    pub grace_seconds: u64,
}

impl Default for Actions {
    fn default() -> Self {
        Self { grace_seconds: 6 }
    }
}

/// The shipped example configuration (also printed by `kestrel config`).
pub const EXAMPLE: &str = include_str!("../../../config/kestrel.toml");

impl Config {
    /// Load the first configuration file found, else defaults.
    pub fn load(home: Option<&Path>) -> Result<Self, String> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(p) = std::env::var_os("KESTREL_CONFIG") {
            candidates.push(PathBuf::from(p));
        }
        candidates.push(user_config_file());
        // Before the rename to Command Kestrel (0.1.x) the folder was `mcc`.
        candidates.push(legacy(user_config_file(), "config.toml"));
        if let Some(h) = home {
            candidates.push(h.join("config").join("kestrel.toml"));
        }
        let mut cfg = Config::default();
        for file in candidates {
            if let Ok(text) = std::fs::read_to_string(&file) {
                cfg = toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
                cfg.file = Some(file);
                break;
            }
        }
        cfg.home = home.map(Path::to_path_buf);
        Ok(cfg)
    }

    /// Windows `kestrel.exe` for WSL mode: configured path, next to this binary,
    /// or the cross-compiled build in a checkout.
    pub fn helper_path(&self) -> PathBuf {
        if !self.paths.helper.is_empty() {
            return self.resolve(&self.paths.helper);
        }
        let mut candidates = Vec::new();
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf))
        {
            candidates.push(dir.join("kestrel.exe"));
        }
        if let Some(h) = &self.home {
            candidates.push(h.join("target/x86_64-pc-windows-gnu/release/kestrel.exe"));
        }
        candidates
            .iter()
            .find(|p| p.exists())
            .cloned()
            .or_else(|| candidates.into_iter().next())
            .unwrap_or_else(|| PathBuf::from("kestrel.exe"))
    }

    /// Path to the SQLite database.
    pub fn db_path(&self) -> PathBuf {
        if self.paths.db.is_empty() {
            data_dir().join("kestrel.db")
        } else {
            self.resolve(&self.paths.db)
        }
    }

    /// Folder with the web UI on disk (source checkout only); otherwise the
    /// embedded copy is served.
    pub fn web_dir(&self) -> Option<PathBuf> {
        if let Some(d) = std::env::var_os("KESTREL_WEB_DIR") {
            return Some(PathBuf::from(d));
        }
        self.home
            .as_ref()
            .map(|h| h.join("web"))
            .filter(|d| d.join("index.html").exists())
    }

    /// Docker CLI for this mode.
    pub fn docker_cli(&self, mode: crate::platform::Mode) -> String {
        if self.paths.docker_cli.is_empty() {
            mode.default_docker_cli().to_string()
        } else {
            self.paths.docker_cli.clone()
        }
    }

    /// Root of the Unix folder scan: `/` on Linux, the home folder on macOS.
    #[cfg_attr(windows, allow(dead_code))]
    pub fn unix_scan_root(&self) -> String {
        if !self.scan.unix_root.is_empty() {
            return self.resolve(&self.scan.unix_root).display().to_string();
        }
        if cfg!(target_os = "macos") {
            user_home().display().to_string()
        } else {
            "/".into()
        }
    }

    /// Root of the Windows folder scan.
    pub fn windows_scan_root(&self) -> String {
        if self.scan.windows_root.is_empty() {
            std::env::var("SystemDrive")
                .map(|d| format!("{d}\\"))
                .unwrap_or_else(|_| "C:\\".into())
        } else {
            self.scan.windows_root.clone()
        }
    }

    fn resolve(&self, p: &str) -> PathBuf {
        resolve(self.home.as_deref().unwrap_or(Path::new(".")), p)
    }
}

/// The user's home folder.
pub fn user_home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Per-user config file location.
pub fn user_config_file() -> PathBuf {
    if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(user_home)
            .join("kestrel")
            .join("config.toml")
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| user_home().join(".config"))
            .join("kestrel")
            .join("config.toml")
    }
}

/// The same file in the pre-rename `mcc` folder.
fn legacy(path: PathBuf, file: &str) -> PathBuf {
    path.parent()
        .and_then(Path::parent)
        .map(|p| p.join("mcc").join(file))
        .unwrap_or(path)
}

/// Copy `MCC_*` environment variables (names before the rename) to their
/// `KESTREL_*` names when those are not set.
pub fn adopt_legacy_env() {
    for (k, v) in std::env::vars_os() {
        let Some(name) = k.to_str().and_then(|k| k.strip_prefix("MCC_")) else {
            continue;
        };
        let new = format!("KESTREL_{name}");
        if std::env::var_os(&new).is_none() {
            std::env::set_var(new, v);
        }
    }
}

/// Move the database from the pre-rename data folder (`mcc/mcc.db`) to the
/// new one (`kestrel/kestrel.db`) once. Returns a note for the log when it moved.
pub fn migrate_legacy_data() -> Option<String> {
    let new_dir = data_dir();
    let old_dir = new_dir.parent()?.join("mcc");
    if new_dir.join("kestrel.db").exists() || !old_dir.join("mcc.db").exists() {
        return None;
    }
    std::fs::create_dir_all(&new_dir).ok()?;
    for ext in ["", "-wal", "-shm"] {
        let from = old_dir.join(format!("mcc.db{ext}"));
        if from.exists() {
            std::fs::rename(&from, new_dir.join(format!("kestrel.db{ext}"))).ok()?;
        }
    }
    let backups = old_dir.join("backups");
    if backups.is_dir() && !new_dir.join("backups").exists() {
        let _ = std::fs::rename(&backups, new_dir.join("backups"));
    }
    Some(format!(
        "moved the database from {} to {}",
        old_dir.display(),
        new_dir.display()
    ))
}

/// Per-user data folder (database).
pub fn data_dir() -> PathBuf {
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(user_home)
            .join("kestrel")
    } else if cfg!(target_os = "macos") {
        user_home().join("Library/Application Support/kestrel")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| user_home().join(".local/share"))
            .join("kestrel")
    }
}

/// Expand `~` and make relative paths relative to `base`.
pub fn resolve(base: &Path, p: &str) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/") {
        return user_home().join(rest);
    }
    let path = PathBuf::from(p);
    if path.is_absolute() {
        path
    } else {
        base.join(path)
    }
}

/// Find a source checkout: $KESTREL_HOME, else the nearest ancestor of the
/// executable that has `config/kestrel.toml` and `web/`. None for an installed binary.
pub fn find_home() -> Option<PathBuf> {
    if let Some(h) = std::env::var_os("KESTREL_HOME") {
        return Some(PathBuf::from(h));
    }
    let exe = std::env::current_exe().ok()?;
    exe.ancestors()
        .skip(1)
        .find(|dir| dir.join("config/kestrel.toml").is_file() && dir.join("web").is_dir())
        .map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_file_keeps_defaults() {
        let cfg: Config = toml::from_str("[server]\nport = 9999\n").unwrap();
        assert_eq!(cfg.server.port, 9999);
        assert_eq!(cfg.intervals.fast_active, 3);
        assert_eq!(cfg.thresholds.disk_free_pct_critical, 5.0);
    }

    #[test]
    fn shipped_config_parses() {
        let cfg: Config = toml::from_str(EXAMPLE).unwrap();
        assert_eq!(cfg.server.port, 8765);
        assert_eq!(cfg.ui.language, "en");
    }

    #[test]
    fn resolve_relative_and_home() {
        let home = Path::new("/proj");
        assert_eq!(resolve(home, "a/b"), PathBuf::from("/proj/a/b"));
        #[cfg(unix)]
        assert_eq!(resolve(home, "/abs"), PathBuf::from("/abs"));
        #[cfg(windows)]
        assert_eq!(resolve(home, r"C:\abs"), PathBuf::from(r"C:\abs"));
        assert!(resolve(home, "~/x").ends_with("x"));
    }

    #[test]
    fn legacy_config_path_uses_mcc_folder() {
        let p = legacy(
            PathBuf::from("/h/.config/kestrel/config.toml"),
            "config.toml",
        );
        assert_eq!(p, PathBuf::from("/h/.config/mcc/config.toml"));
    }

    #[test]
    fn empty_paths_use_platform_defaults() {
        let cfg = Config::default();
        assert!(
            cfg.db_path().ends_with("kestrel/kestrel.db")
                || cfg.db_path().ends_with("kestrel\\kestrel.db")
        );
        assert_eq!(cfg.docker_cli(crate::platform::Mode::Wsl), "docker.exe");
        assert_eq!(cfg.docker_cli(crate::platform::Mode::Linux), "docker");
    }
}
