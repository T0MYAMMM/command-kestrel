//! Keeps the dashboard running: when `/api/desk` stays unreachable (WSL was
//! restarted or shut down), start it again through the same Startup script
//! that `kestrel autostart install` writes. Never while an approved action is
//! running (compact needs WSL off) or while the user has paused it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// Failed polls in a row before starting the dashboard.
const FAILS_BEFORE_START: u32 = 2;
/// Minimum time between two start attempts.
const BACKOFF: Duration = Duration::from_secs(60);
/// An action script older than this without a `.done` file is treated as stale.
const ACTION_MAX_AGE: Duration = Duration::from_secs(3 * 3600);

/// Folder shared with the daemon's approval flow (its `actions` subfolder is
/// the daemon's default `paths.windows_actions_dir`): `KESTREL_DIR` when set,
/// else `%LOCALAPPDATA%\kestrel`.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn data_dir() -> PathBuf {
    resolve_data_dir(
        std::env::var_os("KESTREL_DIR"),
        std::env::var_os("LOCALAPPDATA"),
    )
}

/// `data_dir` from explicit values (an empty override counts as unset).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn resolve_data_dir(
    override_dir: Option<OsString>,
    local_appdata: Option<OsString>,
) -> PathBuf {
    match override_dir.filter(|d| !d.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => {
            PathBuf::from(local_appdata.unwrap_or_else(|| r"C:\ProgramData".into())).join("kestrel")
        }
    }
}

/// Decides when to start the dashboard.
#[derive(Debug, Default)]
pub struct Watchdog {
    fails: u32,
    last_start: Option<Instant>,
}

impl Watchdog {
    /// Feed one poll result; returns true when the dashboard should be started.
    pub fn observe(&mut self, online: bool, blocked: bool, now: Instant) -> bool {
        if online {
            self.fails = 0;
            return false;
        }
        self.fails += 1;
        if blocked || self.fails < FAILS_BEFORE_START {
            return false;
        }
        if self
            .last_start
            .is_some_and(|t| now.duration_since(t) < BACKOFF)
        {
            return false;
        }
        self.last_start = Some(now);
        true
    }
}

/// File whose presence pauses the watchdog (toggled from the widget menu).
pub fn pause_file(data_dir: &Path) -> PathBuf {
    data_dir.join("autostart.paused")
}

/// True while an approved action script runs (`run-<id>.ps1` without `.done`).
pub fn action_running(actions_dir: &Path, now: SystemTime) -> bool {
    let Ok(rd) = std::fs::read_dir(actions_dir) else {
        return false;
    };
    rd.flatten().any(|e| {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(id) = name
            .strip_prefix("run-")
            .and_then(|n| n.strip_suffix(".ps1"))
        else {
            return false;
        };
        if actions_dir.join(format!("run-{id}.done")).exists() {
            return false;
        }
        let age = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .unwrap_or(Duration::MAX);
        age < ACTION_MAX_AGE
    })
}

/// Why the watchdog must not start the dashboard right now, if anything.
pub fn blocked_reason(data_dir: &Path) -> Option<&'static str> {
    if pause_file(data_dir).exists() {
        Some(crate::lang::t("auto-start paused", "auto-start dijeda"))
    } else if action_running(&data_dir.join("actions"), SystemTime::now()) {
        Some(crate::lang::t(
            "an action is running",
            "tindakan sedang berjalan",
        ))
    } else {
        None
    }
}

/// The dashboard's Startup script, if auto-start is installed.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn startup_script(appdata: &str) -> Option<PathBuf> {
    let dir = Path::new(appdata).join(r"Microsoft\Windows\Start Menu\Programs\Startup");
    // The name before the rename (0.1.x) is still honoured.
    ["command-kestrel.vbs", "machine-command-center.vbs"]
        .iter()
        .map(|n| dir.join(n))
        .find(|p| p.exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_after_two_failures_with_backoff() {
        let mut w = Watchdog::default();
        let t0 = Instant::now();
        assert!(!w.observe(false, false, t0));
        assert!(w.observe(false, false, t0 + Duration::from_secs(10)));
        assert!(
            !w.observe(false, false, t0 + Duration::from_secs(20)),
            "backoff"
        );
        assert!(w.observe(false, false, t0 + Duration::from_secs(80)));
        assert!(!w.observe(true, false, t0 + Duration::from_secs(150)));
        assert!(
            !w.observe(false, false, t0 + Duration::from_secs(160)),
            "counter reset"
        );
    }

    #[test]
    fn blocked_never_starts() {
        let mut w = Watchdog::default();
        let t0 = Instant::now();
        for i in 0..5 {
            assert!(!w.observe(false, true, t0 + Duration::from_secs(i * 300)));
        }
    }

    #[test]
    fn running_action_detection() {
        let dir = std::env::temp_dir().join(format!("kestrel-wd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!action_running(&dir, SystemTime::now()));
        std::fs::write(dir.join("run-7.ps1"), "x").unwrap();
        assert!(action_running(&dir, SystemTime::now()));
        assert!(
            !action_running(&dir, SystemTime::now() + ACTION_MAX_AGE * 2),
            "stale"
        );
        std::fs::write(dir.join("run-7.done"), "{}").unwrap();
        assert!(!action_running(&dir, SystemTime::now()));
        std::fs::write(pause_file(&dir), "").unwrap();
        assert_eq!(blocked_reason(&dir), Some("auto-start paused"));
        crate::lang::update(&serde_json::json!({"lang": "id"}));
        assert_eq!(blocked_reason(&dir), Some("auto-start dijeda"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn mcc_dir_default_and_override() {
        assert_eq!(
            resolve_data_dir(None, Some("LAD".into())),
            PathBuf::from("LAD").join("kestrel")
        );
        assert_eq!(
            resolve_data_dir(Some("D:\\kestrel".into()), Some("LAD".into())),
            PathBuf::from("D:\\kestrel")
        );
        assert_eq!(
            resolve_data_dir(Some("".into()), Some("LAD".into())),
            PathBuf::from("LAD").join("kestrel")
        );
        assert_eq!(
            resolve_data_dir(None, None),
            PathBuf::from(r"C:\ProgramData").join("kestrel")
        );
    }
}
