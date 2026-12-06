//! Tiered sampling loops and scheduled maintenance.
//!
//! - fast (3 s while a tab is visible, 30 s otherwise): CPU, memory, processes
//! - storage (60 s): volumes, VHDX sizes, df, distro states (WSL hosts)
//! - battery (5 min), docker df (30 min, only while Docker runs)
//! - history row every 30 s; hourly rollup; daily scans

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::analysis::{analyze, Analysis, Extras};
use crate::ctx::Ctx;
use crate::procs::ProcInfo;
use crate::state::Module;
use crate::util::{jf, ju, now_ms, GIB};
use crate::{cmd, wsl};

const HOUR_MS: u64 = 3_600_000;

/// Compute the analysis from the current state.
pub fn current_analysis(ctx: &Ctx) -> (Analysis, Extras) {
    let mut ex = ctx.extras.read().map(|e| e.clone()).unwrap_or_default();
    // Open alerts keep their hysteresis band (see analysis::hold_ms).
    ex.open_alerts = ctx
        .open_alerts
        .read()
        .map(|o| o.clone())
        .unwrap_or_default();
    let st = ctx.state.read().map(|s| s.clone()).unwrap_or_default();
    (analyze(&st, &ctx.cfg, &ex, ctx.mode), ex)
}

/// Start every collector thread.
pub fn start(ctx: Arc<Ctx>) {
    let c = ctx.clone();
    std::thread::Builder::new()
        .name("fast".into())
        .spawn(move || fast_loop(c))
        .ok();
    let c = ctx.clone();
    std::thread::Builder::new()
        .name("slow".into())
        .spawn(move || slow_loop(c))
        .ok();
}

fn fast_loop(ctx: Arc<Ctx>) {
    let mut guest = GuestCpu::default();
    let mut prev_self: Option<(Instant, f64)> = None;
    let mut hung_kills_seen = 0u64;
    let ncpu = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1) as f64;
    loop {
        let started = Instant::now();
        let in_guest = ctx.mode.in_guest();
        let (guest_cpu, guest_mem) = if in_guest {
            guest.sample()
        } else {
            (None, None)
        };
        let host = ctx.host.call("fast", json!({}), Duration::from_secs(10));
        let mem_total = guest_mem
            .as_ref()
            .and_then(|m| ju(m, "/total"))
            .or_else(|| host.as_ref().ok().and_then(|h| ju(h, "/memory/total")))
            .unwrap_or(0);
        let mut own: Option<(u64, f64)> = None;
        let host = match ctx.procs.lock() {
            Ok(mut p) => {
                p.sample(mem_total, ctx.cfg.thresholds.proc_cpu_pct_high);
                let me = std::process::id();
                own = p
                    .latest
                    .iter()
                    .find(|x| x.pid == me)
                    .map(|x| (x.rss, x.cpu));
                host.map(|mut v| {
                    if v.get("top_memory").is_none() {
                        add_process_lists(&mut v, &p.latest, ncpu);
                    }
                    v
                })
            }
            Err(_) => host,
        };
        let (rss, self_cpu) = self_usage(&mut prev_self, own);
        let active;
        {
            let Ok(mut st) = ctx.state.write() else {
                return;
            };
            if in_guest {
                st.linux_cpu = Module::ok(
                    json!({"total": guest_cpu.map(|v| (v * 10.0).round() / 10.0), "ncpu": ncpu}),
                    "/proc/stat",
                );
                st.linux_mem = match guest_mem {
                    Some(m) => Module::ok(m, "/proc/meminfo"),
                    None => Module::failed(
                        &st.linux_mem,
                        tr!("/proc/meminfo unreadable", "/proc/meminfo tidak terbaca"),
                        "/proc/meminfo",
                    ),
                };
            }
            let src = format!("{} fast", ctx.host.label());
            st.host_fast = match host {
                Ok(v) => Module::ok(v, &src),
                Err(e) => Module::failed(&st.host_fast, e, &src),
            };
            st.collector_self = json!({
                "pid": std::process::id(),
                "rss": rss,
                "cpu": self_cpu.map(|v| (v * 100.0).round() / 100.0),
                "helper": ctx.host.status_json(),
                "helper_self": if ctx.host.is_helper() { st.host_fast.data["self"].clone() } else { Value::Null },
                "uptime_s": (now_ms() - st.started_ms) / 1000,
                "sampling": if st.is_active(ctx.cfg.intervals.active_window) { "active" } else { "saver" },
            });
            active = st.is_active(ctx.cfg.intervals.active_window);
        }
        let helper = ctx.host.status_json();
        if let Some(n) = helper["hung_kills"]
            .as_u64()
            .filter(|n| *n > hung_kills_seen)
        {
            hung_kills_seen = n;
            ctx.db.event_msg(
                "watch",
                "system",
                &crate::events::Msg::new("helper.restarted", json!({"count": n})),
            );
        }
        let interval = if active {
            ctx.cfg.intervals.fast_active
        } else {
            ctx.cfg.intervals.fast_idle
        };
        let target = Duration::from_secs(interval);
        // Sleep in small steps so a newly opened tab speeds sampling up quickly.
        while started.elapsed() < target {
            std::thread::sleep(Duration::from_millis(500));
            if !active
                && ctx
                    .state
                    .read()
                    .map(|s| s.is_active(ctx.cfg.intervals.active_window))
                    .unwrap_or(false)
            {
                break;
            }
        }
    }
}

/// CPU and memory of the WSL guest, from /proc.
#[derive(Default)]
struct GuestCpu {
    prev: Option<(u64, u64)>,
}

impl GuestCpu {
    #[cfg(target_os = "linux")]
    fn sample(&mut self) -> (Option<f64>, Option<Value>) {
        let cpu = crate::linux::cpu_jiffies();
        let pct = match (self.prev, cpu) {
            (Some((t0, i0)), Some((t1, i1))) if t1 > t0 => {
                let busy = (t1 - t0).saturating_sub(i1.saturating_sub(i0)) as f64;
                Some(busy / (t1 - t0) as f64 * 100.0)
            }
            _ => None,
        };
        self.prev = cpu;
        let mem = crate::linux::meminfo().map(|m| crate::linux::memory_json(&m));
        (pct, mem)
    }

    #[cfg(not(target_os = "linux"))]
    fn sample(&mut self) -> (Option<f64>, Option<Value>) {
        let _ = self.prev;
        (None, None)
    }
}

/// This process: RSS bytes and CPU % of one core.
fn self_usage(
    prev: &mut Option<(Instant, f64)>,
    from_table: Option<(u64, f64)>,
) -> (u64, Option<f64>) {
    #[cfg(target_os = "linux")]
    {
        let _ = from_table;
        let (rss, ticks) = crate::linux::self_usage();
        let secs = ticks as f64 / crate::linux::clk_tck();
        let cpu = prev.map(|(t, s)| (secs - s).max(0.0) / t.elapsed().as_secs_f64() * 100.0);
        *prev = Some((Instant::now(), secs));
        (rss, cpu)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = prev;
        match from_table {
            Some((rss, cpu)) => (rss, Some(cpu)),
            None => (0, None),
        }
    }
}

/// Names that mean Docker's engine is running on this host.
const DOCKER_PROCS: [&str; 4] = [
    "dockerd",
    "com.docker.backend",
    "Docker Desktop",
    "com.docker.virtualization",
];

/// Host process lists (top memory / CPU, groups) from the process table, in
/// the Windows helper's shape. CPU is % of the whole machine, like Task Manager.
pub fn add_process_lists(v: &mut Value, procs: &[ProcInfo], ncpu: f64) {
    let row = |p: &ProcInfo| {
        json!({"pid": p.pid, "name": p.name, "ws": p.rss, "private_ws": p.rss, "private_bytes": p.rss,
               "threads": p.threads, "cpu": ((p.cpu / ncpu) * 100.0).round() / 100.0})
    };
    let mut by_mem: Vec<&ProcInfo> = procs.iter().collect();
    by_mem.sort_by_key(|p| std::cmp::Reverse(p.rss));
    let mut by_cpu: Vec<&ProcInfo> = procs.iter().collect();
    by_cpu.sort_by(|a, b| {
        b.cpu
            .partial_cmp(&a.cpu)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut groups: std::collections::HashMap<&str, (u32, u64, f64)> =
        std::collections::HashMap::new();
    for p in procs {
        let e = groups.entry(p.name.as_str()).or_insert((0, 0, 0.0));
        e.0 += 1;
        e.1 += p.rss;
        e.2 += p.cpu / ncpu;
    }
    let mut g: Vec<_> = groups.into_iter().collect();
    let grow = |(n, (c, rss, cpu)): &(&str, (u32, u64, f64))| json!({"name": n, "count": c, "private_ws": rss, "ws": rss, "cpu": (cpu * 100.0).round() / 100.0});
    g.sort_by_key(|x| std::cmp::Reverse(x.1 .1));
    let g_mem: Vec<Value> = g.iter().take(15).map(grow).collect();
    g.sort_by(|a, b| {
        b.1 .2
            .partial_cmp(&a.1 .2)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let g_cpu: Vec<Value> = g.iter().take(15).map(grow).collect();
    v["process_count"] = json!(procs.len());
    v["top_memory"] = json!(by_mem.iter().take(15).map(|p| row(p)).collect::<Vec<_>>());
    v["top_cpu"] = json!(by_cpu.iter().take(15).map(|p| row(p)).collect::<Vec<_>>());
    v["groups"] = json!({"by_memory": g_mem, "by_cpu": g_cpu});
    v["docker_running"] = json!(procs
        .iter()
        .any(|p| DOCKER_PROCS.iter().any(|d| p.name.eq_ignore_ascii_case(d))));
    v["vmmem"] = json!({"present": false});
}

fn slow_loop(ctx: Arc<Ctx>) {
    let mut last_storage = 0u64;
    let mut last_battery = 0u64;
    let mut last_history = 0u64;
    let mut last_docker = 0u64;
    let mut last_rollup = 0u64;
    // First projection one minute after start, when a few history rows exist.
    let mut last_extras = now_ms().saturating_sub(240_000);
    let mut last_alerts = 0u64;
    std::thread::sleep(Duration::from_secs(2));
    loop {
        let now = now_ms();
        let iv = &ctx.cfg.intervals;
        if now - last_storage >= iv.storage * 1000 {
            collect_storage(&ctx);
            last_storage = now;
        }
        if now - last_battery >= iv.battery * 1000 {
            collect_battery(&ctx);
            last_battery = now;
        }
        let docker_running = ctx
            .state
            .read()
            .map(|s| s.host_fast.data["docker_running"] == true)
            .unwrap_or(false);
        if docker_running && now - last_docker >= iv.docker_df * 1000 {
            spawn_job(&ctx, "docker_df");
            last_docker = now;
        }
        if now - last_history >= iv.history * 1000 {
            write_history(&ctx);
            last_history = now;
        }
        if now - last_extras >= 300_000 {
            compute_extras(&ctx);
            last_extras = now;
        }
        if now - last_alerts >= 30_000 {
            sync_alerts(&ctx);
            last_alerts = now;
        }
        if now - last_rollup >= HOUR_MS {
            let t = Instant::now();
            match ctx.db.rollup(
                now,
                ctx.cfg.retention.raw_hours,
                ctx.cfg.retention.hourly_days,
            ) {
                Ok((raw, old)) => ctx.db.mark_task(
                    "rollup",
                    "ok",
                    t.elapsed().as_millis() as u64,
                    &tr!(
                        "{raw} raw rows, {old} hourly rows deleted",
                        "{raw} baris mentah, {old} baris jam dihapus"
                    ),
                ),
                Err(e) => ctx.db.mark_task("rollup", "failed", 0, &e),
            }
            last_rollup = now;
        }
        run_due_tasks(&ctx);
        std::thread::sleep(Duration::from_secs(5));
    }
}

/// Scheduled heavy jobs that apply to this platform: (task, label, interval hours).
pub fn scheduled_tasks(ctx: &Ctx) -> Vec<(&'static str, String, u64)> {
    let s = &ctx.cfg.schedule;
    let mut v = Vec::new();
    if ctx.mode.windows_host() {
        v.push((
            "scan_windows",
            tr!("Scan Windows folders", "Pindai folder Windows"),
            s.scan_windows,
        ));
    }
    if ctx.mode != crate::platform::Mode::Windows {
        v.push(("scan_unix", unix_scan_label(ctx.mode), s.scan_unix));
    }
    v.push((
        "disk_health",
        tr!("Check SMART / SSD health", "Cek kesehatan SMART / SSD"),
        s.disk_health,
    ));
    if ctx.mode.windows_host() && !ctx.cfg.paths.cleaner_script.is_empty() {
        v.push((
            "cleaner_report",
            tr!("Cleanup script report", "Laporan skrip pembersih"),
            s.cleaner_report,
        ));
    }
    v
}

fn unix_scan_label(mode: crate::platform::Mode) -> String {
    match mode {
        crate::platform::Mode::Wsl => tr!("Scan WSL folders", "Pindai folder WSL"),
        crate::platform::Mode::MacOs => tr!("Scan home folder", "Pindai folder home"),
        _ => tr!("Scan folders", "Pindai folder"),
    }
}

fn run_due_tasks(ctx: &Arc<Ctx>) {
    let started = ctx.state.read().map(|s| s.started_ms).unwrap_or(0);
    if now_ms() - started < ctx.cfg.schedule.startup_delay_min * 60_000 {
        // disk_health is cheap; allow it right away so the hardware card is filled.
        if ctx.db.task("disk_health").is_none() {
            spawn_job(ctx, "disk_health");
        }
        return;
    }
    for (task, _, hours) in scheduled_tasks(ctx) {
        if hours == 0 {
            continue;
        }
        let due = ctx
            .db
            .task(task)
            .map(|(last, ..)| now_ms() - last >= hours * HOUR_MS)
            .unwrap_or(true);
        if due {
            spawn_job(ctx, task);
        }
    }
}

/// Run a named job on its own thread (no-op if it is already running).
pub fn spawn_job(ctx: &Arc<Ctx>, job: &str) -> bool {
    if !ctx.try_start_job(job) {
        return false;
    }
    let ctx = ctx.clone();
    let job = job.to_string();
    std::thread::Builder::new()
        .name(format!("job-{job}"))
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let t = Instant::now();
            let res = run_job(&ctx, &job);
            let ms = t.elapsed().as_millis() as u64;
            match &res {
                Ok(result) => {
                    ctx.db
                        .mark_task(&job, "ok", ms, &crate::events::job_result(result));
                    if job.starts_with("scan") || job == "cleaner_report" {
                        ctx.db.event_msg(
                            "info",
                            "scan",
                            &crate::events::job_done(&job, ctx.mode, result.clone()),
                        );
                    }
                }
                Err(e) => {
                    ctx.db.mark_task(&job, "failed", ms, e);
                    // The disk health card shows the failure (cause + action)
                    // instead of waiting for a first reading forever.
                    if job == "disk_health" {
                        let prev = ctx
                            .state
                            .read()
                            .map(|s| s.disk_health.clone())
                            .unwrap_or_default();
                        let src = if ctx.mode.windows_host() {
                            "IOCTL_STORAGE_QUERY_PROPERTY (NVMe health log)"
                        } else {
                            "smartctl -j -a"
                        };
                        set_module(&ctx, "disk_health", Module::failed(&prev, e.clone(), src));
                    }
                    // A missing optional tool or a passing hiccup is info, not a warning.
                    let level = crate::errors::explain(e).level;
                    ctx.db.event_msg(
                        level,
                        "scan",
                        &crate::events::Msg::new(
                            "job.failed",
                            json!({"job": job, "mode": ctx.mode.id(), "error": e}),
                        ),
                    );
                }
            }
            ctx.finish_job(&job);
        })
        .is_ok()
}

/// What a scan found, as values for the log message (see `events::job_result`).
fn files_in(files: &Value, ms: u64) -> Value {
    json!({"files": files, "ms": ms})
}

/// Run one job; the result is the values its log message shows.
fn run_job(ctx: &Ctx, job: &str) -> Result<Value, String> {
    match job {
        "scan_windows" => {
            let root = ctx.cfg.windows_scan_root();
            let mut v = ctx
                .host
                .call("scan", json!({"root": root}), Duration::from_secs(3600))?;
            mark_scan_ref(ctx, "windows", &mut v);
            ctx.db.put_scan("windows", &v)?;
            let msg = files_in(&v["files"], ju(&v, "/duration_ms").unwrap_or(0));
            set_module(
                ctx,
                "scan_windows",
                Module::ok(
                    v,
                    &format!("{} scan {root} (FindFirstFileExW)", ctx.host.label()),
                ),
            );
            Ok(msg)
        }
        "scan_unix" => scan_unix_job(ctx),
        "disk_health" => {
            let v = ctx
                .host
                .call("disk_health", json!({}), Duration::from_secs(120))?;
            ctx.db.put_scan("disk_health", &v)?;
            if let Some(t) = jf(&v, "/disks/0/nvme_health/temperature_c") {
                let _ = ctx.db.insert_samples(
                    now_ms(),
                    &[
                        ("ssd.temp".into(), t),
                        (
                            "ssd.used_pct".into(),
                            jf(&v, "/disks/0/nvme_health/percentage_used").unwrap_or(0.0),
                        ),
                    ],
                );
            }
            let src = if ctx.mode.windows_host() {
                "IOCTL_STORAGE_QUERY_PROPERTY (NVMe health log)"
            } else {
                "smartctl -j -a"
            };
            set_module(ctx, "disk_health", Module::ok(v, src));
            Ok(json!({}))
        }
        "cleaner_report" => {
            if ctx.cfg.paths.cleaner_script.is_empty() {
                return Err(tr!(
                    "no cleaner_script configured",
                    "cleaner_script belum diatur"
                ));
            }
            let out = cmd::run(
                "powershell.exe",
                &[
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                    &ctx.cfg.paths.cleaner_script,
                    "-Action",
                    "Report",
                ],
                Duration::from_secs(900),
            )?;
            let v = parse_cleaner_report(&cmd::decode(&out));
            ctx.db.put_scan("cleaner", &v)?;
            let msg = json!({"auto_bytes": ju(&v, "/auto_bytes").unwrap_or(0)});
            set_module(
                ctx,
                "cleaner",
                Module::ok(v, "cleaner_script -Action Report"),
            );
            Ok(msg)
        }
        "docker_df" => {
            let cli = ctx.cfg.docker_cli(ctx.mode);
            let src = format!("{cli} system df");
            match wsl::docker_df(&cli) {
                Ok(v) => {
                    set_module(ctx, "docker_df", Module::ok(v, &src));
                    Ok(json!({}))
                }
                Err(e) => {
                    let prev = ctx
                        .state
                        .read()
                        .map(|s| s.docker_df.clone())
                        .unwrap_or_default();
                    set_module(ctx, "docker_df", Module::failed(&prev, e.clone(), &src));
                    Err(e)
                }
            }
        }
        other => Err(tr!("unknown job: {other}", "job tidak dikenal: {other}")),
    }
}

#[cfg(unix)]
fn scan_unix_job(ctx: &Ctx) -> Result<Value, String> {
    let root = ctx.cfg.unix_scan_root();
    let mut v = crate::scan_unix::scan(&root);
    mark_scan_ref(ctx, "unix", &mut v);
    ctx.db.put_scan("unix", &v)?;
    let msg = files_in(&v["files"], ju(&v, "/duration_ms").unwrap_or(0));
    set_module(
        ctx,
        "scan_unix",
        Module::ok(v, &format!("walk {root} (st_blocks, one device)")),
    );
    Ok(msg)
}

#[cfg(not(unix))]
fn scan_unix_job(_ctx: &Ctx) -> Result<Value, String> {
    Err(tr!(
        "Unix folder scan is not available on Windows",
        "Pindai folder Unix tidak tersedia di Windows"
    ))
}

/// Store the scanned volume's figure at scan time with the scan, so the page
/// can say when the disk has moved a lot since (`analysis::scan_drift`).
fn mark_scan_ref(ctx: &Ctx, kind: &str, scan: &mut Value) {
    let (an, _) = current_analysis(ctx);
    if let Some((key, value)) = crate::analysis::scan_ref(kind, &an.storage, ctx.mode) {
        scan["at_scan"] = json!({"key": key, "value": value});
    }
}

/// Scans stored before `at_scan` existed: take the figure from history, the
/// last reading at or before the scan (within six hours).
pub fn backfill_scan_ref(db: &crate::db::Db, key: &str, ts: u64, scan: &mut Value) {
    if !scan["at_scan"].is_null() || !scan.is_object() {
        return;
    }
    let from = ts.saturating_sub(6 * HOUR_MS);
    if let Some(p) = db.history(key, from, ts, 400).unwrap_or_default().last() {
        scan["at_scan"] = json!({"key": key, "value": p.avg});
    }
}

fn set_module(ctx: &Ctx, name: &str, m: Module) {
    if let Ok(mut st) = ctx.state.write() {
        match name {
            "scan_windows" => st.scan_windows = m,
            "scan_unix" => st.scan_unix = m,
            "disk_health" => st.disk_health = m,
            "cleaner" => st.cleaner = m,
            "docker_df" => st.docker_df = m,
            _ => {}
        }
    }
}

/// Parse the cleanup script's `-Action Report` output.
pub fn parse_cleaner_report(text: &str) -> Value {
    let mut rules = Vec::new();
    let mut auto = 0f64;
    let mut approve = 0f64;
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() >= 4 && (f[0] == "auto" || f[0] == "approve") {
            let Ok(gb) = f[2].parse::<f64>() else {
                continue;
            };
            if f[0] == "auto" {
                auto += gb;
            } else {
                approve += gb;
            }
            rules.push(json!({"mode": f[0], "id": f[1], "bytes": (gb * GIB) as u64, "count": f[3].parse::<u64>().unwrap_or(0), "note": f[4..].join(" ")}));
        }
    }
    json!({"rules": rules, "auto_bytes": (auto * GIB) as u64, "approve_bytes": (approve * GIB) as u64})
}

fn collect_storage(ctx: &Ctx) {
    let slow = ctx.host.call("slow", json!({}), Duration::from_secs(30));
    let root = guest_root(ctx);
    let has_distros = slow
        .as_ref()
        .ok()
        .and_then(|v| v.pointer("/distros/items"))
        .and_then(|v| v.as_array())
        .is_some_and(|a| !a.is_empty());
    let states = if ctx.mode.has_wsl() && has_distros {
        Some(wsl::distro_states())
    } else {
        None
    };
    let current = ctx.state.read().ok().and_then(|s| s.distro_name.clone());
    let items: Option<Vec<Value>> = states.as_ref().and_then(|s| s.as_ref().ok()).map(|list| {
        list.iter()
            .map(|(name, state, ver, default)| {
                let mut row =
                    json!({"name": name, "state": state, "version": ver, "default": default});
                let skip = Some(name) == current.as_ref();
                let path = if name == "docker-desktop" {
                    "/mnt/docker-desktop-disk"
                } else {
                    "/"
                };
                if state == "Running" && !skip {
                    match wsl::df_in(name, path) {
                        Ok((size, used)) => {
                            row["df_size"] = json!(size);
                            row["df_used"] = json!(used);
                            row["df_path"] = json!(path);
                        }
                        Err(e) => row["df_error"] = json!(e),
                    }
                }
                row
            })
            .collect()
    });
    let Ok(mut st) = ctx.state.write() else {
        return;
    };
    let src = format!("{} slow", ctx.host.label());
    st.host_storage = match slow {
        Ok(v) => Module::ok(v, &src),
        Err(e) => Module::failed(&st.host_storage, e, &src),
    };
    if let Some(root) = root {
        st.root_fs = root;
    }
    st.distros = match (states, items) {
        (None, _) => Module::default(),
        (Some(Ok(_)), Some(items)) => Module::ok(json!({"items": items}), "wsl.exe -l -v"),
        (Some(Err(e)), _) => Module::failed(&st.distros, e, "wsl.exe -l -v"),
        (Some(Ok(_)), None) => Module::failed(
            &st.distros,
            tr!(
                "wsl.exe -l -v returned nothing",
                "wsl.exe -l -v tidak mengembalikan apa pun"
            ),
            "wsl.exe -l -v",
        ),
    };
}

/// WSL only: usage of this distro's root filesystem and its virtual disk size.
#[cfg(target_os = "linux")]
fn guest_root(ctx: &Ctx) -> Option<Module> {
    if !ctx.mode.in_guest() {
        return None;
    }
    let dev = crate::linux::root_block_device();
    Some(match crate::linux::statvfs("/") {
        Some((total, used, avail)) => Module::ok(
            json!({"total": total, "used": used, "available": avail, "device": dev.as_ref().map(|d| d.0.clone()), "device_bytes": dev.as_ref().map(|d| d.1)}),
            "statvfs(\"/\") + /sys/block/<dev>/size",
        ),
        None => Module {
            ok: false,
            reason: Some(tr!("statvfs failed", "statvfs gagal")),
            ts: now_ms(),
            ..Default::default()
        },
    })
}

#[cfg(not(target_os = "linux"))]
fn guest_root(_ctx: &Ctx) -> Option<Module> {
    None
}

fn collect_battery(ctx: &Ctx) {
    let r = ctx.host.call("battery", json!({}), Duration::from_secs(60));
    if let Ok(mut st) = ctx.state.write() {
        let src = format!("{} battery", ctx.host.label());
        st.battery = match r {
            Ok(v) => {
                let s = v["source"].as_str().map(String::from).unwrap_or(src);
                Module::ok(v, &s)
            }
            Err(e) => Module::failed(&st.battery, e, &src),
        };
    }
}

fn write_history(ctx: &Ctx) {
    let (an, _) = current_analysis(ctx);
    let Ok(st) = ctx.state.read() else { return };
    let mut rows: Vec<(String, f64)> = Vec::new();
    let mut add = |k: &str, v: Option<f64>| {
        if let Some(v) = v {
            rows.push((k.to_string(), v));
        }
    };
    let f = &st.host_fast.data;
    if st.host_fast.ok {
        add("host.cpu", jf(f, "/cpu/total"));
        add("host.mem.in_use", jf(f, "/memory/in_use"));
        add("host.mem.available", jf(f, "/memory/available"));
        add("host.commit", jf(f, "/memory/commit_used"));
        add("host.swap.used", jf(f, "/memory/swap_used"));
        add("vmmem.ws", jf(f, "/vmmem/ws"));
        add("vmmem.cpu", jf(f, "/vmmem/cpu"));
        add(
            "cpu.temp",
            f.pointer("/cpu/temps_c")
                .and_then(|a| a.as_array())
                .and_then(|a| a.iter().filter_map(|t| jf(t, "/celsius")).reduce(f64::max)),
        );
        add("helper.private", jf(f, "/self/private"));
    }
    if ctx.mode.in_guest() {
        add("wsl.cpu", jf(&st.linux_cpu.data, "/total"));
        let lm = &st.linux_mem.data;
        add("wsl.mem.used", jf(lm, "/used"));
        add("wsl.mem.cache", jf(lm, "/buff_cache"));
        add("wsl.swap.used", jf(lm, "/swap_used"));
    }
    add("collector.rss", jf(&st.collector_self, "/rss"));
    add("collector.cpu", jf(&st.collector_self, "/cpu"));
    if st.host_storage.ok {
        for v in st.host_storage.data["volumes"]
            .as_array()
            .cloned()
            .unwrap_or_default()
        {
            let id = crate::analysis::volume_key(&v);
            add(&format!("vol.{id}.free"), jf(&v, "/free"));
            add(&format!("vol.{id}.used"), jf(&v, "/used"));
        }
    }
    if let Some(sys) = an.storage.get("c").filter(|v| !v.is_null()) {
        add("sys.free", jf(sys, "/free"));
        add("sys.used", jf(sys, "/used"));
    }
    for d in an.storage["distros"]
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        let n = d["name"].as_str().unwrap_or("?");
        add(&format!("distro.{n}.host"), jf(&d, "/host_bytes"));
        add(&format!("distro.{n}.used"), jf(&d, "/used_bytes"));
    }
    add("docker.host", jf(&an.storage, "/docker/host_bytes"));
    add("reclaimable.total", jf(&an.storage, "/reclaimable_bytes"));
    if let Some(b) = st.battery.data.pointer("/batteries/0") {
        add("battery.percent", jf(&st.battery.data, "/percent"));
        add("battery.full_mwh", jf(b, "/full_mwh"));
        if let (Some(fc), Some(d)) = (jf(b, "/full_mwh"), jf(b, "/design_mwh")) {
            add("battery.health", Some(fc / d * 100.0));
        }
        add("battery.rate_mw", jf(b, "/status/rate_mw"));
    }
    drop(st);
    if let Err(e) = ctx.db.insert_samples(now_ms(), &rows) {
        ctx.db.event_msg(
            "watch",
            "system",
            &crate::events::Msg::new("history.write_failed", json!({"error": e})),
        );
    }
}

/// Least-squares slope (units per ms) of (ts, value) points.
pub fn slope(points: &[(f64, f64)]) -> Option<f64> {
    if points.len() < 3 {
        return None;
    }
    let n = points.len() as f64;
    let mx = points.iter().map(|p| p.0).sum::<f64>() / n;
    let my = points.iter().map(|p| p.1).sum::<f64>() / n;
    let num: f64 = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let den: f64 = points.iter().map(|p| (p.0 - mx).powi(2)).sum();
    (den > 0.0).then(|| num / den)
}

fn compute_extras(ctx: &Ctx) {
    let ex = extras_from_db(&ctx.db, now_ms());
    if let Ok(mut e) = ctx.extras.write() {
        *e = ex;
    }
}

/// Values derived from stored history. Also run once at startup, so the first
/// page after a restart already knows how much history exists.
pub fn extras_from_db(db: &crate::db::Db, now: u64) -> Extras {
    let week = now.saturating_sub(7 * 24 * HOUR_MS);
    let free = db.history("sys.free", week, now, 300).unwrap_or_default();
    let mut ex = Extras {
        // From the oldest stored reading, not from the first one of this run.
        history_hours: db
            .oldest_reading()
            .map(|t| now.saturating_sub(t) as f64 / HOUR_MS as f64)
            .unwrap_or(0.0),
        ..Extras::default()
    };
    if let (Some(first), Some(last)) = (free.first(), free.last()) {
        let span = (last.ts - first.ts) as f64 / HOUR_MS as f64;
        if span >= 6.0 {
            let pts: Vec<(f64, f64)> = free.iter().map(|p| (p.ts as f64, p.avg)).collect();
            if let Some(s) = slope(&pts) {
                let per_day = s * 24.0 * HOUR_MS as f64;
                ex.c_free_slope_per_day = Some(per_day);
                if per_day < -(64.0 * 1024.0 * 1024.0) {
                    ex.disk_full_days = Some(last.avg / -per_day);
                }
            }
        }
    }
    let used = db
        .history("wsl.mem.used", week, now, 2000)
        .unwrap_or_default();
    if used.len() >= 20 {
        let mut v: Vec<f64> = used.iter().map(|p| p.max).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        ex.wsl_used_p95 = v.get(((v.len() as f64) * 0.95) as usize).copied();
    }
    ex
}

fn sync_alerts(ctx: &Ctx) {
    let (an, _) = current_analysis(ctx);
    let current: Vec<(String, String)> = an
        .alerts
        .iter()
        .map(|a| (a.id.clone(), a.level.to_string()))
        .collect();
    let res = ctx
        .db
        .sync_alerts(&current, |id| crate::analysis::hold_ms(id, &ctx.cfg));
    if let Ok(mut o) = ctx.open_alerts.write() {
        *o = ctx.db.open_alerts();
    }
    if let Ok((new, gone)) = res {
        if !new.is_empty() {
            // Store each new alert's text in both languages (rare: only on change).
            let en = crate::i18n::with_lang("en", || current_analysis(ctx).0);
            let id = crate::i18n::with_lang("id", || current_analysis(ctx).0);
            let text = |an: &crate::analysis::Analysis, alert: &str| {
                an.alerts
                    .iter()
                    .find(|a| a.id == alert)
                    .map(|a| (a.title.clone(), a.detail.clone()))
                    .unwrap_or_default()
            };
            for alert in new {
                let Some(a) = an.alerts.iter().find(|a| a.id == alert) else {
                    continue;
                };
                let (te, de) = text(&en, &alert);
                let (ti, di) = text(&id, &alert);
                ctx.db.event_msg(
                    a.level,
                    "alert",
                    &crate::events::Msg::new(
                        "alert.raised",
                        json!({"id": alert, "title": {"en": te, "id": ti}, "detail": {"en": de, "id": di}, "technical": a.technical}),
                    ),
                );
            }
        }
        for (id, level) in gone {
            ctx.db.event_msg(
                "healthy",
                "alert",
                &crate::events::Msg::new("alert.resolved", json!({"id": id, "was": level})),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleaner_parse() {
        let t = "Mode    Id                   GB   Count Note\n----    --                   --   ----- ----\nauto    temp-old             4.80   377\nauto    chrome-cache         2.73    74 close chrome to clean\napprove stale-deps           0.00     0\n\nAuto rules would free about 9.45 GB.";
        let v = parse_cleaner_report(t);
        assert_eq!(v["rules"].as_array().unwrap().len(), 3);
        assert_eq!(v["rules"][1]["note"], "close chrome to clean");
        assert!((ju(&v, "/auto_bytes").unwrap() as f64 / GIB - 7.53).abs() < 0.01);
    }

    #[test]
    fn history_hours_come_from_the_oldest_reading_at_startup() {
        let db = crate::db::Db::memory();
        let now = 100 * HOUR_MS;
        assert_eq!(extras_from_db(&db, now).history_hours, 0.0);
        // 33 h old reading, nothing recent: the first page after a start says 33 h.
        db.insert_samples(now - 33 * HOUR_MS, &[("sys.free".into(), 5.0)])
            .unwrap();
        db.insert_samples(now - HOUR_MS, &[("host.cpu".into(), 1.0)])
            .unwrap();
        let ex = extras_from_db(&db, now);
        assert!((ex.history_hours - 33.0).abs() < 1e-9);
        assert!(
            ex.disk_full_days.is_none(),
            "one free-space point: no projection"
        );
    }

    #[test]
    fn slope_of_line() {
        let pts: Vec<(f64, f64)> = (0..10)
            .map(|i| (i as f64, 100.0 - 2.0 * i as f64))
            .collect();
        assert!((slope(&pts).unwrap() + 2.0).abs() < 1e-9);
    }
}
