//! Approve → grace period → executor → undo, on the daemon's real `Ctx`.
//!
//! Safety: the executor really starts the fix's command. These tests run it
//! only with `PATH` pointing at a folder that holds a fake `npm` (it records
//! its arguments in a file), so no real package manager, Docker or system
//! file is ever touched. Every test that starts an executor holds `PathGuard`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::json;

use super::{ctx, Tmp};
use crate::actions::{self, Plan};
use crate::ctx::Ctx;
use crate::platform::Mode;
use crate::state::Module;
use crate::util::{now_ms, GIB};

/// `PATH` is process-wide: one test at a time may change it.
static PATH_LOCK: Mutex<()> = Mutex::new(());

/// Replaces `PATH` with a folder holding only a fake `npm`; restores it on drop.
struct PathGuard {
    _lock: MutexGuard<'static, ()>,
    old: Option<std::ffi::OsString>,
    marker: PathBuf,
}

impl PathGuard {
    fn new(tmp: &Tmp) -> Self {
        let lock = PATH_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let bin = tmp.0.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let marker = tmp.0.join("npm-calls.txt");
        let script = format!("#!/bin/sh\necho \"$@\" >> '{}'\n", marker.display());
        let npm = bin.join("npm");
        std::fs::write(&npm, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&npm, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let old = std::env::var_os("PATH");
        std::env::set_var("PATH", &bin);
        Self {
            _lock: lock,
            old,
            marker,
        }
    }

    /// Lines the fake `npm` was called with.
    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(&self.marker)
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }
}

impl Drop for PathGuard {
    fn drop(&mut self) {
        match &self.old {
            Some(p) => std::env::set_var("PATH", p),
            None => std::env::remove_var("PATH"),
        }
    }
}

/// A Linux ctx whose last folder scan found a 2 GiB npm cache, so the
/// "clean package-manager caches" fix is on offer.
fn ctx_with_cache_fix(tmp: &Tmp, grace_seconds: u64) -> Arc<Ctx> {
    let c = ctx(
        tmp,
        Mode::Linux,
        &format!("[actions]\ngrace_seconds = {grace_seconds}\n"),
    );
    c.state.write().unwrap().scan_unix = Module::ok(
        json!({"caches": [{"label": "npm", "bytes": (2.0 * GIB) as u64}]}),
        "test scan",
    );
    c
}

fn plan(c: &Ctx, id: &str) -> Plan {
    let (an, ex) = crate::collector::current_analysis(c);
    let st = c.state.read().unwrap().clone();
    actions::catalog(&st, &an, &ex, &c.cfg, c.mode)
        .into_iter()
        .find(|p| p.id == id)
        .unwrap_or_else(|| panic!("plan {id} is not on offer"))
}

/// Run the daemon's executor loop on this ctx (it lives until the test process ends).
fn start_executor(c: &Arc<Ctx>, _proof_of_fake_path: &PathGuard) {
    let c = c.clone();
    std::thread::spawn(move || actions::executor(c, crate::collector::current_analysis));
}

fn status(c: &Ctx, run: i64) -> String {
    c.db.run(run).map(|r| r.1).unwrap_or_default()
}

fn wait_for(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !f() {
        assert!(
            t0.elapsed() < Duration::from_secs(secs),
            "timed out: {what}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn event_keys(c: &Ctx) -> Vec<String> {
    c.db.events(200)
        .unwrap()
        .iter()
        .map(|e| e["title"].as_str().unwrap_or("").to_string())
        .collect()
}

#[test]
fn approve_queues_a_pending_run_that_is_due_only_after_the_grace_period() {
    let tmp = Tmp::new("approve");
    let c = ctx_with_cache_fix(&tmp, 600);
    let p = plan(&c, "cache-clean");
    assert!(p.available && !p.manual);
    let before = now_ms();
    let run = actions::approve(&c, &p).expect("approve");
    // One pending run, due `grace_seconds` from now, with the exact command.
    let runs = c.db.runs(10).unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0]["status"], "pending");
    assert_eq!(runs[0]["action_id"], "cache-clean");
    assert_eq!(runs[0]["command"], "npm cache clean --force");
    let due = runs[0]["execute_at"].as_u64().unwrap();
    assert!(
        (before + 600_000..=now_ms() + 600_000).contains(&due),
        "due {due}"
    );
    // Nothing is due during the grace period, and it is due right after.
    assert!(c.db.due_runs(now_ms()).is_empty());
    assert_eq!(c.db.due_runs(due + 1)[0].0, run);
    // The approval is in the activity log.
    assert!(!event_keys(&c).is_empty());
}

#[test]
fn unavailable_and_manual_plans_cannot_be_approved() {
    let tmp = Tmp::new("refuse");
    let c = ctx_with_cache_fix(&tmp, 600);
    let mut p = plan(&c, "cache-clean");
    p.available = false;
    p.unavailable_reason = Some("held back for a test".into());
    assert_eq!(actions::approve(&c, &p), Err("held back for a test".into()));
    p.available = true;
    p.manual = true;
    p.unavailable_reason = None;
    assert!(actions::approve(&c, &p).is_err());
    assert!(c.db.runs(10).unwrap().is_empty(), "no run was queued");
}

#[test]
fn undo_during_the_grace_period_cancels_and_the_fix_never_runs() {
    let tmp = Tmp::new("undo");
    let guard = PathGuard::new(&tmp);
    let c = ctx_with_cache_fix(&tmp, 3);
    start_executor(&c, &guard);
    let run = actions::approve(&c, &plan(&c, "cache-clean")).unwrap();
    assert_eq!(status(&c, run), "pending");
    // Cancel (the Undo button during the grace period).
    assert!(actions::undo(&c, run).is_ok());
    assert_eq!(status(&c, run), "cancelled");
    assert!(c.db.runs(1).unwrap()[0]["finished_ts"].is_number());
    // Wait past the due time and a few executor ticks: it stays cancelled.
    std::thread::sleep(Duration::from_millis(5_000));
    assert_eq!(status(&c, run), "cancelled");
    assert!(
        guard.calls().is_empty(),
        "cancelled fix ran: {:?}",
        guard.calls()
    );
    // A second Undo, or one for a run that does not exist, is an error.
    assert!(actions::undo(&c, run).is_err());
    assert!(actions::undo(&c, 9999).is_err());
}

#[test]
fn executor_runs_an_approved_fix_once_after_the_grace_period_then_it_cannot_be_undone() {
    let tmp = Tmp::new("exec");
    let guard = PathGuard::new(&tmp);
    let c = ctx_with_cache_fix(&tmp, 2);
    start_executor(&c, &guard);
    let t0 = Instant::now();
    let run = actions::approve(&c, &plan(&c, "cache-clean")).unwrap();
    // Not before the grace period is over.
    std::thread::sleep(Duration::from_millis(1_000));
    assert_eq!(status(&c, run), "pending");
    assert!(guard.calls().is_empty());
    wait_for("run to finish", 20, || status(&c, run) == "done");
    assert!(
        t0.elapsed() >= Duration::from_secs(2),
        "ran inside the grace period"
    );
    // The fake npm got exactly the documented command line.
    assert_eq!(guard.calls(), vec!["cache clean --force"]);
    let r = &c.db.runs(1).unwrap()[0];
    assert!(
        r["result"].as_str().unwrap_or("").contains("npm: ok"),
        "{r}"
    );
    assert!(r["finished_ts"].is_number());
    // It does not run a second time.
    std::thread::sleep(Duration::from_millis(2_500));
    assert_eq!(guard.calls().len(), 1, "executed more than once");
    // A finished, non-reversible fix has no Undo.
    assert!(actions::undo(&c, run).is_err());
    assert_eq!(status(&c, run), "done");
    // Running and done are both in the activity log.
    assert!(event_keys(&c).len() >= 3, "{:?}", event_keys(&c));
}

#[test]
fn a_fix_that_no_longer_applies_when_due_is_failed_not_run() {
    let tmp = Tmp::new("stale");
    let guard = PathGuard::new(&tmp);
    let c = ctx_with_cache_fix(&tmp, 2);
    start_executor(&c, &guard);
    let run = actions::approve(&c, &plan(&c, "cache-clean")).unwrap();
    // During the grace period the cache is cleaned some other way.
    c.state.write().unwrap().scan_unix = Module::ok(json!({"caches": []}), "test scan");
    wait_for("run to be failed", 20, || status(&c, run) == "failed");
    let r = &c.db.runs(1).unwrap()[0];
    assert!(
        r["result"]
            .as_str()
            .unwrap_or("")
            .contains("no longer applied"),
        "{r}"
    );
    assert!(
        guard.calls().is_empty(),
        "stale fix ran: {:?}",
        guard.calls()
    );
}

#[test]
fn a_run_for_an_unknown_fix_is_failed_and_nothing_runs() {
    let tmp = Tmp::new("unknown");
    let guard = PathGuard::new(&tmp);
    let c = ctx_with_cache_fix(&tmp, 600);
    start_executor(&c, &guard);
    let run =
        c.db.create_run("no-such-fix", "Gone", now_ms(), "rm -rf /", None)
            .unwrap();
    wait_for("run to be failed", 20, || status(&c, run) == "failed");
    assert!(guard.calls().is_empty());
    // Only catalog plans run: the stored command text is never executed itself.
    assert!(c.db.runs(1).unwrap()[0]["result"].is_string());
}
