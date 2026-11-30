//! Shared context handed to the collector, the HTTP server and the executor.

use std::collections::HashSet;
use std::sync::{Mutex, RwLock};

use crate::analysis::Extras;
use crate::config::Config;
use crate::db::Db;
use crate::host::Host;
use crate::platform::Mode;
use crate::procs::ProcTracker;
use crate::state::State;

/// Everything long-lived in the daemon.
pub struct Ctx {
    pub cfg: Config,
    pub db: Db,
    pub mode: Mode,
    pub host: Host,
    pub state: RwLock<State>,
    pub procs: Mutex<ProcTracker>,
    pub extras: RwLock<Extras>,
    pub running_jobs: Mutex<HashSet<String>>,
    /// Ids of open alerts (raised and not yet resolved), for hysteresis.
    pub open_alerts: RwLock<Vec<String>>,
}

impl Ctx {
    /// Mark a job as running; false if it already is (prevents double scans).
    pub fn try_start_job(&self, name: &str) -> bool {
        self.running_jobs
            .lock()
            .map(|mut s| s.insert(name.to_string()))
            .unwrap_or(false)
    }

    /// Clear the running mark.
    pub fn finish_job(&self, name: &str) {
        if let Ok(mut s) = self.running_jobs.lock() {
            s.remove(name);
        }
    }

    /// Names of jobs in progress.
    pub fn jobs(&self) -> Vec<String> {
        self.running_jobs
            .lock()
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default()
    }
}
