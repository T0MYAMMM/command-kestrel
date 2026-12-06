//! Approve → grace period → executor → undo, on the daemon's real `Ctx`.
//!
//! Safety: the executor really starts the fix's command. The only fix these
//! tests offer is the npm cache clean, and `PathGuard` puts a fake `npm` (it
//! records its arguments in a file) first on `PATH`, so no real package
//! manager, Docker or system file is touched. `ctx_with_cache_fix` asserts
//! that the offered fix calls nothing but `npm`. Every test that starts an
//! executor holds `PathGuard`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::json;

use super::{ctx, Tmp};
use crate::actions::{self, Plan};
use crate::ctx::Ctx;
use crate::db::Queued;
use crate::platform::Mode;
use crate::state::Module;
use crate::util::{now_ms, GIB};

/// `PATH` is process-wide: one test at a time may change it.
static PATH_LOCK: Mutex<()> = Mutex::new(());

/// Puts a folder with a fake `npm` first on `PATH`; restores `PATH` on drop.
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
        // The fake folder goes first; the rest of PATH stays, because other
        // tests start programs by name while this one runs. Safety comes from
        // `ctx_with_cache_fix`, which checks the fix only calls `npm`.
        let old = std::env::var_os("PATH");
        let mut dirs = vec![bin];
        dirs.extend(std::env::split_paths(&old.clone().unwrap_or_default()));
        std::env::set_var("PATH", std::env::join_paths(dirs).unwrap());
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
    // The fix must call nothing but the faked tool.
    match plan(&c, "cache-clean").kind {
        actions::Kind::CacheClean { tools } => assert_eq!(tools, ["npm"]),
        other => panic!("unexpected fix kind {other:?}"),
    }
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
    let Queued::New(run) =
        c.db.create_run("no-such-fix", "Gone", now_ms(), "rm -rf /", None)
            .unwrap()
    else {
        panic!("a new action id must queue");
    };
    wait_for("run to be failed", 20, || status(&c, run) == "failed");
    assert!(guard.calls().is_empty());
    // Only catalog plans run: the stored command text is never executed itself.
    assert!(c.db.runs(1).unwrap()[0]["result"].is_string());
}

/// Config with the folder that holds the Windows scripts, inside the temp dir.
fn ctx_with_scripts_dir(tmp: &Tmp) -> (Arc<Ctx>, PathBuf) {
    let dir = tmp.0.join("actions");
    std::fs::create_dir_all(&dir).unwrap();
    let c = ctx_with_cache_fix_in(
        tmp,
        &format!(
            "windows_actions_dir = \"{}\"\n[actions]\ngrace_seconds = 600\n",
            dir.display()
        ),
    );
    (c, dir)
}

/// Like `ctx_with_cache_fix`, with extra config. `ctx` opens `[paths]` for the
/// database, so keys of that table come first in `config`.
fn ctx_with_cache_fix_in(tmp: &Tmp, config: &str) -> Arc<Ctx> {
    let c = ctx(tmp, Mode::Linux, config);
    c.state.write().unwrap().scan_unix = Module::ok(
        json!({"caches": [{"label": "npm", "bytes": (2.0 * GIB) as u64}]}),
        "test scan",
    );
    c
}

fn fail_run(c: &Ctx, action: &str) -> i64 {
    let Queued::New(id) =
        c.db.create_run(action, "Cache", now_ms(), "cmd", None)
            .unwrap()
    else {
        panic!("must queue");
    };
    c.db.update_run(id, "failed", Some("timed out"), None)
        .unwrap();
    id
}

#[test]
fn a_second_approval_is_refused_while_the_fix_is_active_and_allowed_after() {
    let tmp = Tmp::new("busy");
    let c = ctx_with_cache_fix(&tmp, 600);
    let p = plan(&c, "cache-clean");
    let first = actions::approve(&c, &p).unwrap();
    // Queued: a second click is refused in words and queues nothing.
    for lang in ["en", "id"] {
        let err = crate::i18n::with_lang(lang, || actions::approve(&c, &p)).unwrap_err();
        assert!(err.contains(&format!("(run {first})")), "{lang}: {err}");
    }
    assert!(actions::approve(&c, &p)
        .unwrap_err()
        .contains("already queued or running"));
    assert_eq!(c.db.runs(10).unwrap().len(), 1);
    // Running blocks as well.
    c.db.update_run(first, "running", None, None).unwrap();
    assert!(actions::approve(&c, &p).is_err());
    // Cancelling, finishing or failing frees the fix for a new approval.
    c.db.update_run(first, "pending", None, None).unwrap();
    assert!(actions::undo(&c, first).is_ok());
    let second = actions::approve(&c, &p).expect("approve after cancel");
    assert_ne!(second, first);
    c.db.update_run(second, "done", Some("ok"), None).unwrap();
    assert!(actions::approve(&c, &p).is_ok(), "approve after done");
}

#[test]
fn the_busy_check_is_per_fix_not_global() {
    let tmp = Tmp::new("busy-other");
    let c = ctx_with_cache_fix(&tmp, 600);
    let p = plan(&c, "cache-clean");
    actions::approve(&c, &p).unwrap();
    let mut other = p.clone();
    other.id = "another-fix".into();
    assert!(
        actions::approve(&c, &other).is_ok(),
        "a different fix is independent"
    );
}

#[test]
fn a_failed_run_whose_windows_script_has_no_result_blocks_a_new_approval() {
    let tmp = Tmp::new("script");
    let (c, dir) = ctx_with_scripts_dir(&tmp);
    let p = plan(&c, "cache-clean");
    // Marked failed (timed out), but run-<id>.ps1 has no .done: it may still run.
    let failed = fail_run(&c, "cache-clean");
    std::fs::write(dir.join(format!("run-{failed}.ps1")), "x").unwrap();
    let err = actions::approve(&c, &p).unwrap_err();
    assert!(err.contains("may still be running"), "{err}");
    assert!(err.contains(&format!("run {failed}")), "{err}");
    assert_eq!(c.db.runs(10).unwrap().len(), 1, "nothing queued");
    // A result file means it finished: approval is allowed again.
    std::fs::write(dir.join(format!("run-{failed}.done")), "{}").unwrap();
    let run = actions::approve(&c, &p).expect("approve once the script reported");
    assert!(actions::undo(&c, run).is_ok());
    // Same for the file Kestrel renames after reading the result.
    std::fs::rename(
        dir.join(format!("run-{failed}.done")),
        dir.join(format!("run-{failed}.done.read")),
    )
    .unwrap();
    let run = actions::approve(&c, &p).expect("approve after .done.read");
    assert!(actions::undo(&c, run).is_ok());
    // No result but older than three hours: counts as ended.
    std::fs::remove_file(dir.join(format!("run-{failed}.done.read"))).unwrap();
    let script = std::fs::File::options()
        .write(true)
        .open(dir.join(format!("run-{failed}.ps1")))
        .unwrap();
    script
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(3 * 3600 + 120))
        .unwrap();
    drop(script);
    assert!(
        actions::approve(&c, &p).is_ok(),
        "an old script no longer blocks"
    );
}

#[test]
fn a_failed_run_with_no_script_file_does_not_block() {
    let tmp = Tmp::new("noscript");
    let (c, _dir) = ctx_with_scripts_dir(&tmp);
    fail_run(&c, "cache-clean");
    assert!(actions::approve(&c, &plan(&c, "cache-clean")).is_ok());
}

#[test]
fn a_run_left_running_by_the_last_process_is_failed_at_startup_and_can_be_approved_again() {
    let tmp = Tmp::new("restart");
    let c = ctx_with_cache_fix(&tmp, 600);
    let p = plan(&c, "cache-clean");
    let run = actions::approve(&c, &p).unwrap();
    c.db.update_run(run, "running", None, None).unwrap();
    assert!(
        actions::approve(&c, &p).is_err(),
        "still active before the restart"
    );
    // What `serve` does at startup, before the executor starts.
    assert_eq!(actions::reconcile_interrupted(&c.db), 1);
    assert_eq!(status(&c, run), "failed");
    let r = &c.db.runs(1).unwrap()[0];
    assert!(
        r["result"].as_str().unwrap_or("").contains("stopped"),
        "{r}"
    );
    assert!(actions::approve(&c, &p).is_ok());
}
