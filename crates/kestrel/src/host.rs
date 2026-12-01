//! The machine whose storage, memory and battery the dashboard shows.
//!
//! All backends answer the same commands (`fast`, `slow`, `battery`,
//! `disk_health`, `scan`, ...) with the same JSON shapes, so the collector and
//! the analysis do not care which OS they run on.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::helper::Helper;
use crate::platform::Mode;

/// Backend for the host OS.
pub enum Host {
    /// WSL: `kestrel.exe helper` on Windows, reached through interop.
    Helper(Arc<Helper>),
    /// Native Windows: the same code, in-process.
    #[cfg(windows)]
    Windows(Box<kestrel_win::Session>),
    /// Native Linux or macOS.
    #[cfg(not(windows))]
    Native(Box<crate::native::Native>),
    /// A backend that could not start; every call fails with the reason.
    Broken(String),
}

impl Host {
    /// Pick the backend for `mode`.
    pub fn new(mode: Mode, helper_path: std::path::PathBuf) -> Self {
        match mode {
            Mode::Wsl => Host::Helper(Helper::new(helper_path)),
            #[cfg(windows)]
            Mode::Windows => Host::Windows(Box::new(kestrel_win::Session::new())),
            #[cfg(not(windows))]
            Mode::Linux | Mode::MacOs => match crate::native::Native::new() {
                Ok(n) => Host::Native(Box::new(n)),
                Err(e) => Host::Broken(e),
            },
            #[allow(unreachable_patterns)]
            other => Host::Broken(tr!(
                "mode {} is not supported by this build ({})",
                "mode {} tidak didukung build ini ({})",
                other.id(),
                std::env::consts::OS
            )),
        }
    }

    /// Run one command; `timeout` only applies to the WSL helper.
    pub fn call(&self, cmd: &str, args: Value, timeout: Duration) -> Result<Value, String> {
        match self {
            Host::Helper(h) => h.call(cmd, args, timeout),
            #[cfg(windows)]
            Host::Windows(s) => s.call(cmd, &args),
            #[cfg(not(windows))]
            Host::Native(n) => n.call(cmd, &args),
            Host::Broken(e) => Err(e.clone()),
        }
    }

    /// Short name for source tooltips.
    pub fn label(&self) -> &'static str {
        match self {
            Host::Helper(_) => "kestrel.exe helper",
            #[cfg(windows)]
            Host::Windows(_) => "kestrel-win",
            #[cfg(not(windows))]
            Host::Native(_) => "sysinfo",
            Host::Broken(_) => "unavailable",
        }
    }

    /// Status for the footer.
    pub fn status_json(&self) -> Value {
        let mut v = match self {
            Host::Helper(h) => h.status_json(),
            Host::Broken(e) => json!({"running": false, "last_error": e, "in_process": true}),
            #[allow(unreachable_patterns)]
            _ => json!({"running": true, "in_process": true}),
        };
        // The helper's own words stay in `last_error`; the UI shows these.
        if let Some(e) = v["last_error"].as_str().map(crate::errors::explain) {
            v["last_error_text"] = json!(e.text());
            v["last_error_short"] = json!(e.short);
        }
        v
    }

    /// True when the host has its own helper process (WSL).
    pub fn is_helper(&self) -> bool {
        matches!(self, Host::Helper(_))
    }
}
