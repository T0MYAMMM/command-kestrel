//! Windows metrics for Command Kestrel.
//!
//! Used two ways:
//! - in-process by `kestrel.exe` when the dashboard runs natively on Windows
//!   ([`Session::call`]);
//! - as a long-lived helper for the Linux daemon in WSL (`kestrel.exe helper`,
//!   [`run_stdio`]): JSON-line requests on stdin, JSON-line responses on stdout.
//!
//! Request:  {"id": 1, "cmd": "fast" | "slow" | "battery" | "disk_health" | "scan" | "vdisk" | "run_script", "args": {...}}
//! Response: {"id": 1, "ok": true, "data": {...}, "ms": 3} or {"id": 1, "ok": false, "error": "..."}

#[cfg(windows)]
mod battery;
#[cfg(windows)]
mod disk;
#[cfg(windows)]
mod elevate;
#[cfg(windows)]
mod pdh;
#[cfg(windows)]
mod procs;
#[cfg(windows)]
mod scan;
#[cfg(windows)]
mod storage;
#[cfg(windows)]
mod util;

#[cfg(windows)]
pub use win::{run_stdio, Session};

/// Local wall-clock "HH:MM" for a unix-ms timestamp (Windows time zone rules).
#[cfg(windows)]
pub fn local_hhmm(ms: u64) -> String {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    // FILETIME counts 100 ns since 1601-01-01.
    let ft100 = ms.saturating_mul(10_000) + 116_444_736_000_000_000;
    let ft = FILETIME {
        dwLowDateTime: ft100 as u32,
        dwHighDateTime: (ft100 >> 32) as u32,
    };
    let mut utc: SYSTEMTIME = unsafe { std::mem::zeroed() };
    let mut local: SYSTEMTIME = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        FileTimeToSystemTime(&ft, &mut utc) != 0
            && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) != 0
    };
    if ok {
        format!("{:02}:{:02}", local.wHour, local.wMinute)
    } else {
        "--:--".into()
    }
}

#[cfg(windows)]
mod win {
    use std::io::{BufRead, Write};
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use serde_json::{json, Value};
    use windows_sys::Win32::System::ProcessStatus::{
        GetPerformanceInfo, K32GetProcessMemoryInfo, PERFORMANCE_INFORMATION,
        PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    use crate::pdh::Pdh;
    use crate::procs::{grouped, proc_json, round2, ProcTracker};
    use crate::util::now_ms;

    type Out = Arc<Mutex<std::io::Stdout>>;

    /// Long-lived state for repeated sampling (PDH query, process CPU deltas).
    pub struct Session {
        pdh: Mutex<Pdh>,
        tracker: Mutex<ProcTracker>,
    }

    impl Default for Session {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Session {
        /// Open PDH counters and take a first process snapshot.
        pub fn new() -> Self {
            let logical = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1);
            let mut tracker = ProcTracker::new(logical);
            let _ = tracker.snapshot();
            Self {
                pdh: Mutex::new(Pdh::open()),
                tracker: Mutex::new(tracker),
            }
        }

        /// PDH counters that could not be added.
        pub fn pdh_errors(&self) -> Vec<String> {
            self.pdh
                .lock()
                .map(|p| p.errors.clone())
                .unwrap_or_default()
        }

        /// Run one command synchronously. Safe to call from several threads.
        pub fn call(&self, cmd: &str, args: &Value) -> Result<Value, String> {
            match cmd {
                "fast" => {
                    let pdh = self.pdh.lock().map_err(|e| e.to_string())?;
                    let mut tr = self.tracker.lock().map_err(|e| e.to_string())?;
                    Ok(fast(&pdh, &mut tr))
                }
                "slow" => Ok(crate::storage::slow_snapshot()),
                "battery" => Ok(crate::battery::snapshot()),
                "ping" => Ok(json!({"pong": true})),
                "disk_health" => Ok(crate::disk::snapshot()),
                "scan" => {
                    let root = args["root"].as_str().unwrap_or("C:\\").to_string();
                    Ok(crate::scan::scan_drive(&root, &crate::storage::temp_dir()))
                }
                "vdisk" => match args["path"].as_str() {
                    Some(p) => Ok(crate::storage::vdisk_json(p)),
                    None => Err("missing path".to_string()),
                },
                "run_script" => match args["script"].as_str() {
                    Some(s) => Ok(crate::elevate::run_script(
                        s,
                        args["elevated"].as_bool().unwrap_or(false),
                    )),
                    None => Err("missing script".to_string()),
                },
                other => Err(format!("unknown cmd {other}")),
            }
        }
    }

    fn send(out: &Out, v: &Value) {
        let mut line = v.to_string();
        line.push('\n');
        if let Ok(mut o) = out.lock() {
            let _ = o.write_all(line.as_bytes());
            let _ = o.flush();
        }
    }

    /// Helper mode: answer JSON lines on stdin until it closes. Quick commands
    /// run inline, slow ones on worker threads.
    pub fn run_stdio() {
        let out: Out = Arc::new(Mutex::new(std::io::stdout()));
        let session = Arc::new(Session::new());
        send(
            &out,
            &json!({"id": 0, "ok": true, "data": {"ready": true, "pid": std::process::id(), "pdh_errors": session.pdh_errors()}}),
        );

        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            let req: Value = match serde_json::from_str(&line) {
                Ok(v) => v,
                Err(e) => {
                    send(
                        &out,
                        &json!({"id": null, "ok": false, "error": format!("bad json: {e}")}),
                    );
                    continue;
                }
            };
            let id = req["id"].clone();
            let cmd = req["cmd"].as_str().unwrap_or("").to_string();
            let args = req["args"].clone();
            let started = Instant::now();
            if matches!(cmd.as_str(), "fast" | "slow" | "battery" | "ping") {
                reply(&out, id, session.call(&cmd, &args), started);
                continue;
            }
            let out2 = out.clone();
            let s2 = session.clone();
            std::thread::Builder::new()
                .stack_size(16 * 1024 * 1024)
                .spawn(move || reply(&out2, id, s2.call(&cmd, &args), started))
                .ok();
        }
    }

    fn reply(out: &Out, id: Value, data: Result<Value, String>, started: Instant) {
        let ms = started.elapsed().as_millis() as u64;
        let v = match data {
            Ok(d) => json!({"id": id, "ok": true, "data": d, "ms": ms}),
            Err(e) => json!({"id": id, "ok": false, "error": e, "ms": ms}),
        };
        send(out, &v);
    }

    fn fast(pdh: &Pdh, tracker: &mut ProcTracker) -> Value {
        pdh.collect();
        let mut ms: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        ms.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        let mem_ok = unsafe { GlobalMemoryStatusEx(&mut ms) } != 0;
        let mut pi: PERFORMANCE_INFORMATION = unsafe { std::mem::zeroed() };
        pi.cb = std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32;
        let pi_ok = unsafe { GetPerformanceInfo(&mut pi, pi.cb) } != 0;
        let page = pi.PageSize as u64;

        let (procs, procs_error) = match tracker.snapshot() {
            Ok(p) => (p, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        let me = std::process::id();
        let self_cpu = procs
            .iter()
            .find(|p| p.pid == me)
            .map(|p| p.cpu_pct)
            .unwrap_or(0.0);
        let vmmem: Vec<&crate::procs::Proc> = procs
            .iter()
            .filter(|p| {
                p.name.eq_ignore_ascii_case("vmmem") || p.name.eq_ignore_ascii_case("vmmemWSL")
            })
            .collect();
        let compression = procs
            .iter()
            .find(|p| p.name == "Memory Compression")
            .map(|p| p.ws);
        let docker_running = procs.iter().any(|p| {
            p.name.eq_ignore_ascii_case("com.docker.backend.exe")
                || p.name.eq_ignore_ascii_case("com.docker.backend")
        });

        let mut by_mem: Vec<&crate::procs::Proc> = procs.iter().collect();
        by_mem.sort_by_key(|p| std::cmp::Reverse(p.private_ws));
        let mut by_cpu: Vec<&crate::procs::Proc> = procs.iter().collect();
        by_cpu.sort_by(|a, b| {
            b.cpu_pct
                .partial_cmp(&a.cpu_pct)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        json!({
            "ts": now_ms(),
            "cpu": {
                "total": pdh.cpu_total().map(round2),
                "cores": pdh.cpu_cores().into_iter().map(round2).collect::<Vec<_>>(),
                "temps_c": pdh.temps_c().into_iter().map(|(n, c)| json!({"zone": n, "celsius": c})).collect::<Vec<_>>(),
                "source": r"PDH \Processor Information(*)\% Processor Utility",
            },
            "memory": mem_ok.then(|| json!({
                "total": ms.ullTotalPhys,
                "available": ms.ullAvailPhys,
                "in_use": ms.ullTotalPhys - ms.ullAvailPhys,
                "load_pct": ms.dwMemoryLoad,
                "commit_used": ms.ullTotalPageFile - ms.ullAvailPageFile,
                "commit_limit": ms.ullTotalPageFile,
                "cached": pi_ok.then_some(pi.SystemCache as u64 * page),
                "kernel_paged": pi_ok.then_some(pi.KernelPaged as u64 * page),
                "kernel_nonpaged": pi_ok.then_some(pi.KernelNonpaged as u64 * page),
                "compressed": compression,
                "source": "GlobalMemoryStatusEx + GetPerformanceInfo",
            })),
            "pagefile_usage_pct": pdh.pagefile_pct().map(round2),
            "vmmem": {
                "present": !vmmem.is_empty(),
                "ws": vmmem.iter().map(|p| p.ws).sum::<u64>(),
                "private_ws": vmmem.iter().map(|p| p.private_ws).sum::<u64>(),
                "private_bytes": vmmem.iter().map(|p| p.private_bytes).sum::<u64>(),
                "cpu": round2(vmmem.iter().map(|p| p.cpu_pct).sum::<f64>()),
                "names": vmmem.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
                "source": "NtQuerySystemInformation(SystemProcessInformation): vmmem/vmmemWSL",
            },
            "process_count": procs.len(),
            "top_memory": by_mem.iter().take(15).map(|p| proc_json(p)).collect::<Vec<_>>(),
            "top_cpu": by_cpu.iter().take(15).map(|p| proc_json(p)).collect::<Vec<_>>(),
            "groups": grouped(&procs, 15),
            "procs_error": procs_error,
            "docker_running": docker_running,
            "self": self_footprint(self_cpu),
        })
    }

    fn self_footprint(cpu: f64) -> Value {
        let mut pmc: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let ok = unsafe {
            K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                (&mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
                pmc.cb,
            )
        } != 0;
        json!({
            "pid": std::process::id(),
            "ws": ok.then_some(pmc.WorkingSetSize as u64),
            "private": ok.then_some(pmc.PrivateUsage as u64),
            "cpu": round2(cpu),
        })
    }
}
