//! Latest readings from every source. Each module carries its own status, so a
//! failing source shows "unavailable" with a reason while the rest keeps going.

use serde_json::{json, Value};

use crate::util::now_ms;

/// One data source's latest result.
#[derive(Debug, Clone, Default)]
pub struct Module {
    pub ok: bool,
    pub reason: Option<String>,
    pub ts: u64,
    pub data: Value,
    pub source: String,
    /// At least one reading of this module worked since the daemon started.
    pub ok_once: bool,
}

impl Module {
    /// A module with fresh data.
    pub fn ok(data: Value, source: &str) -> Self {
        Self {
            ok: true,
            reason: None,
            ts: now_ms(),
            data,
            source: source.to_string(),
            ok_once: true,
        }
    }

    /// A module whose source failed; keeps the previous data for context.
    pub fn failed(prev: &Module, reason: String, source: &str) -> Self {
        Self {
            ok: false,
            reason: Some(reason),
            ts: now_ms(),
            data: prev.data.clone(),
            source: source.to_string(),
            ok_once: prev.ok_once,
        }
    }

    /// True when data has been collected at least once and the last attempt worked.
    pub fn has(&self) -> bool {
        self.ok && !self.data.is_null()
    }

    /// JSON envelope used by the API.
    pub fn json(&self) -> Value {
        json!({
            "status": if self.ok { "ok" } else if self.ts == 0 { "pending" } else { "unavailable" },
            "reason": self.reason,
            "ts": self.ts,
            "source": self.source,
            "data": self.data,
        })
    }
}

/// Every source the collector keeps.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub started_ms: u64,
    pub last_client_ms: u64,
    pub distro_name: Option<String>,
    pub host_fast: Module,
    pub host_storage: Module,
    pub linux_cpu: Module,
    pub linux_mem: Module,
    pub root_fs: Module,
    pub distros: Module,
    pub docker_df: Module,
    pub battery: Module,
    pub disk_health: Module,
    pub scan_windows: Module,
    pub scan_unix: Module,
    pub cleaner: Module,
    pub collector_self: Value,
}

impl State {
    /// Whether a dashboard tab polled recently (fast sampling).
    pub fn is_active(&self, window_s: u64) -> bool {
        now_ms().saturating_sub(self.last_client_ms) < window_s * 1000
    }
}
