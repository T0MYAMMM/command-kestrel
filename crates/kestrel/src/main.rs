//! Command Kestrel: lightweight local dashboard for one machine
//! (Windows, Windows + WSL2, Linux, macOS).
//!
//! Usage:
//!   kestrel [serve]          run collector + dashboard on http://127.0.0.1:<port>
//!   kestrel mcp              MCP server on stdio (read-only, talks to a running `serve`)
//!   kestrel check            print one collection round as JSON (for verification)
//!   kestrel autostart <install|remove|status>
//!   kestrel config           print the config file location and an example
//!   kestrel helper           (Windows) JSON-lines helper used by the WSL daemon
//!   kestrel version

#[macro_use]
pub mod i18n;
mod actions;
mod analysis;
mod autostart;
mod cmd;
mod collector;
mod config;
mod ctx;
mod db;
mod desk;
mod errors;
mod events;
mod helper;
mod host;
mod http;
#[cfg(target_os = "linux")]
mod linux;
mod mcp;
#[cfg(not(windows))]
mod native;
mod platform;
mod procs;
#[cfg(all(test, unix))]
mod qa_tests;
#[cfg(unix)]
mod scan_unix;
mod server;
mod state;
mod util;
mod wsl;

use std::collections::HashSet;
use std::sync::{Arc, Mutex, RwLock};

use crate::config::{find_home, Config};
use crate::ctx::Ctx;
use crate::db::Db;
use crate::host::Host;
use crate::platform::Mode;
use crate::procs::ProcTracker;
use crate::state::{Module, State};
use crate::util::now_ms;

const USAGE: &str =
    "usage: kestrel [serve|mcp|check|autostart install|remove|status|config|version]";

fn log(msg: &str) {
    eprintln!("[kestrel {}] {msg}", util::local_hhmm(now_ms()));
}

fn main() {
    config::adopt_legacy_env();
    let args: Vec<String> = std::env::args().collect();
    let cmd = args.get(1).map(String::as_str).unwrap_or("serve");
    let mode = Mode::detect();
    match cmd {
        "--version" | "version" | "-V" => {
            println!("kestrel {} ({})", env!("CARGO_PKG_VERSION"), mode.id());
            return;
        }
        "--help" | "help" | "-h" => {
            println!("{USAGE}");
            return;
        }
        #[cfg(windows)]
        "helper" => {
            kestrel_win::run_stdio();
            return;
        }
        "autostart" => {
            let action = args.get(2).map(String::as_str).unwrap_or("status");
            std::process::exit(autostart::run(mode, action));
        }
        _ => {}
    }
    let home = find_home();
    let cfg = match Config::load(home.as_deref()) {
        Ok(c) => c,
        Err(e) => {
            log(&format!("config error: {e}"));
            std::process::exit(2);
        }
    };
    match cmd {
        "serve" => serve(cfg, mode),
        "mcp" => mcp::run(&cfg),
        "check" => check(cfg, mode),
        "config" => {
            match &cfg.file {
                Some(f) => println!("# using {}", f.display()),
                None => println!(
                    "# no config file; defaults in use. Create {} to change settings.",
                    config::user_config_file().display()
                ),
            }
            println!("# database: {}", cfg.db_path().display());
            println!("# platform: {}\n", mode.id());
            print!("{}", config::EXAMPLE);
        }
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
}

fn build_ctx(cfg: Config, mode: Mode) -> Result<Arc<Ctx>, String> {
    if cfg.paths.db.is_empty() {
        if let Some(note) = config::migrate_legacy_data() {
            log(&note);
        }
    }
    let db_path = cfg.db_path();
    if let Some(dir) = db_path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let db = Db::open(&db_path)?;
    let lang = db
        .setting("language")
        .unwrap_or_else(|| cfg.ui.language.clone());
    if !i18n::set(&lang) {
        i18n::set("en");
    }
    let host = Host::new(mode, cfg.helper_path());
    let mut st = State {
        started_ms: now_ms(),
        distro_name: if mode == Mode::Wsl {
            std::env::var("WSL_DISTRO_NAME").ok()
        } else {
            None
        },
        ..Default::default()
    };
    // Restore last scan results so the UI shows "last scanned" after a restart.
    for (kind, source) in [
        ("windows", "folder scan (Windows)"),
        ("unix", "folder scan"),
        ("disk_health", "disk health"),
        ("cleaner", "cleaner_script -Action Report"),
    ] {
        if let Some((ts, mut data)) = db.get_scan(kind) {
            if let Some(key) = analysis::scan_ref_key(kind, mode, st.distro_name.as_deref())
                .filter(|_| kind == "windows" || kind == "unix")
            {
                collector::backfill_scan_ref(&db, &key, ts, &mut data);
            }
            let m = Module {
                ok: true,
                reason: None,
                ts,
                data,
                source: source.into(),
                ok_once: false,
            };
            match kind {
                "windows" => st.scan_windows = m,
                "unix" => st.scan_unix = m,
                "disk_health" => st.disk_health = m,
                _ => st.cleaner = m,
            }
        }
    }
    // A disk health check that failed last time (smartctl missing…) shows that
    // failure after a restart, not "waiting for the first reading" until the
    // next daily run.
    if let Some((ts, status, _, message)) = db.task("disk_health") {
        if status != "ok" && !st.disk_health.has() {
            st.disk_health = Module {
                ok: false,
                reason: Some(message),
                ts,
                data: st.disk_health.data.clone(),
                source: "disk health".into(),
                ok_once: false,
            };
        }
    }
    let extras = collector::extras_from_db(&db, util::now_ms());
    let open_alerts = db.open_alerts();
    Ok(Arc::new(Ctx {
        cfg,
        db,
        mode,
        host,
        state: RwLock::new(st),
        procs: Mutex::new(ProcTracker::new()),
        // History length and projection from the stored readings, before the first page.
        extras: RwLock::new(extras),
        running_jobs: Mutex::new(HashSet::new()),
        open_alerts: RwLock::new(open_alerts),
    }))
}

fn serve(cfg: Config, mode: Mode) {
    let port = cfg.server.port;
    if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
        log(&format!(
            "port {port} is in use; the dashboard may already be running: http://127.0.0.1:{port}"
        ));
        std::process::exit(1);
    }
    let ctx = match build_ctx(cfg, mode) {
        Ok(c) => c,
        Err(e) => {
            log(&format!("startup error: {e}"));
            std::process::exit(2);
        }
    };
    if mode == Mode::Wsl
        && ctx
            .state
            .read()
            .map(|s| s.distro_name.is_none())
            .unwrap_or(true)
    {
        log("WSL_DISTRO_NAME is not set; this distro cannot be matched with the registry");
    }
    ctx.db.event_msg(
        "info",
        "system",
        &events::Msg::new(
            "collector.started",
            serde_json::json!({"pid": std::process::id(), "mode": mode.id()}),
        ),
    );
    let interrupted = actions::reconcile_interrupted(&ctx.db);
    if interrupted > 0 {
        log(&format!(
            "{interrupted} fix run(s) were interrupted by the last stop; marked failed"
        ));
    }
    collector::start(ctx.clone());
    let exec_ctx = ctx.clone();
    std::thread::Builder::new()
        .name("executor".into())
        .spawn(move || actions::executor(exec_ctx, collector::current_analysis))
        .ok();
    log(&format!(
        "dashboard: http://127.0.0.1:{port} ({})",
        mode.id()
    ));
    if let Err(e) = server::serve(ctx) {
        log(&e);
        std::process::exit(1);
    }
}

fn check(cfg: Config, mode: Mode) {
    let ctx = match build_ctx(cfg, mode) {
        Ok(c) => c,
        Err(e) => {
            log(&e);
            std::process::exit(2);
        }
    };
    collector::start(ctx.clone());
    std::thread::sleep(std::time::Duration::from_secs(8));
    let v = server::state_json(&ctx, true);
    println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
}
