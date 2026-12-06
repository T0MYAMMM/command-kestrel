//! Windows process list via NtQuerySystemInformation(SystemProcessInformation).
//!
//! One system call returns every process with its working set, private working
//! set and CPU times, without opening any process handle (so no admin needed).

use std::collections::HashMap;
use std::time::Instant;

use serde_json::{json, Value};
use windows_sys::Wdk::System::SystemInformation::NtQuerySystemInformation;

const SYSTEM_PROCESS_INFORMATION_CLASS: i32 = 5;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *const u16,
}

/// Full (undocumented-but-stable) SYSTEM_PROCESS_INFORMATION layout.
#[repr(C)]
struct SpInfo {
    next_entry_offset: u32,
    number_of_threads: u32,
    working_set_private_size: i64,
    hard_fault_count: u32,
    number_of_threads_high_watermark: u32,
    cycle_time: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    image_name: UnicodeString,
    base_priority: i32,
    unique_process_id: usize,
    inherited_from_unique_process_id: usize,
    handle_count: u32,
    session_id: u32,
    unique_process_key: usize,
    peak_virtual_size: usize,
    virtual_size: usize,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
    private_page_count: usize,
}

/// One process as seen in a snapshot.
#[derive(Clone, Debug)]
pub struct Proc {
    pub pid: u32,
    pub name: String,
    pub ws: u64,
    pub private_ws: u64,
    pub private_bytes: u64,
    pub threads: u32,
    pub cpu_time_100ns: i64,
    pub create_time: i64,
    pub cpu_pct: f64,
}

/// Keeps the previous snapshot so CPU % can be derived from deltas.
pub struct ProcTracker {
    prev: HashMap<(u32, i64), i64>,
    prev_at: Option<Instant>,
    logical_cpus: f64,
    buf: Vec<u64>,
}

impl ProcTracker {
    /// Create a tracker for a machine with `logical_cpus` logical processors.
    pub fn new(logical_cpus: usize) -> Self {
        Self {
            prev: HashMap::new(),
            prev_at: None,
            logical_cpus: logical_cpus.max(1) as f64,
            buf: vec![0u64; 64 * 1024],
        }
    }

    /// Take a snapshot of all processes and compute CPU % since the last call.
    pub fn snapshot(&mut self) -> Result<Vec<Proc>, String> {
        let raw = self.query()?;
        let now = Instant::now();
        let elapsed_100ns = self
            .prev_at
            .map(|t| now.duration_since(t).as_nanos() as f64 / 100.0)
            .unwrap_or(0.0);
        let mut next = HashMap::with_capacity(raw.len());
        let mut out = Vec::with_capacity(raw.len());
        for mut p in raw {
            let key = (p.pid, p.create_time);
            if elapsed_100ns > 0.0 {
                if let Some(prev) = self.prev.get(&key) {
                    let delta = (p.cpu_time_100ns - prev).max(0) as f64;
                    p.cpu_pct = (delta / (elapsed_100ns * self.logical_cpus) * 100.0).min(100.0);
                }
            }
            next.insert(key, p.cpu_time_100ns);
            out.push(p);
        }
        self.prev = next;
        self.prev_at = Some(now);
        Ok(out)
    }

    fn query(&mut self) -> Result<Vec<Proc>, String> {
        loop {
            let mut needed: u32 = 0;
            let bytes = (self.buf.len() * 8) as u32;
            let status = unsafe {
                NtQuerySystemInformation(
                    SYSTEM_PROCESS_INFORMATION_CLASS,
                    self.buf.as_mut_ptr().cast(),
                    bytes,
                    &mut needed,
                )
            };
            if status == STATUS_INFO_LENGTH_MISMATCH {
                let words = (needed as usize / 8) + 8 * 1024;
                self.buf.resize(words, 0);
                continue;
            }
            if status < 0 {
                return Err(format!(
                    "NtQuerySystemInformation status 0x{:08X}",
                    status as u32
                ));
            }
            break;
        }
        let base = self.buf.as_ptr() as *const u8;
        let mut offset = 0usize;
        let mut out = Vec::with_capacity(400);
        loop {
            // SAFETY: the kernel filled the buffer with a chain of SpInfo records.
            let info = unsafe { &*(base.add(offset) as *const SpInfo) };
            let pid = info.unique_process_id as u32;
            if pid != 0 {
                let name = if info.image_name.buffer.is_null() {
                    "System".to_string()
                } else {
                    let len = info.image_name.length as usize / 2;
                    let slice = unsafe { std::slice::from_raw_parts(info.image_name.buffer, len) };
                    String::from_utf16_lossy(slice)
                };
                out.push(Proc {
                    pid,
                    name,
                    ws: info.working_set_size as u64,
                    private_ws: info.working_set_private_size.max(0) as u64,
                    private_bytes: info.private_page_count as u64,
                    threads: info.number_of_threads,
                    cpu_time_100ns: info.user_time + info.kernel_time,
                    create_time: info.create_time,
                    cpu_pct: 0.0,
                });
            }
            if info.next_entry_offset == 0 {
                break;
            }
            offset += info.next_entry_offset as usize;
        }
        Ok(out)
    }
}

/// JSON for one process.
pub fn proc_json(p: &Proc) -> Value {
    json!({
        "pid": p.pid,
        "name": app_name(&p.name),
        "ws": p.ws,
        "private_ws": p.private_ws,
        "private_bytes": p.private_bytes,
        "threads": p.threads,
        "cpu": round2(p.cpu_pct),
    })
}

/// Image name without its ".exe" (any case): "ONENOTE.EXE" → "ONENOTE", like "chrome".
pub fn app_name(name: &str) -> &str {
    let n = name.len();
    if n > 4 && name.is_char_boundary(n - 4) && name[n - 4..].eq_ignore_ascii_case(".exe") {
        &name[..n - 4]
    } else {
        name
    }
}

/// Group processes by image name (like Task Manager's app groups).
pub fn grouped(procs: &[Proc], limit: usize) -> Value {
    let mut groups: HashMap<String, (u32, u64, u64, f64)> = HashMap::new();
    for p in procs {
        let name = app_name(&p.name).to_string();
        let e = groups.entry(name).or_insert((0, 0, 0, 0.0));
        e.0 += 1;
        e.1 += p.private_ws;
        e.2 += p.ws;
        e.3 += p.cpu_pct;
    }
    let mut v: Vec<_> = groups.into_iter().collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.1 .1));
    let by_mem: Vec<Value> = v
        .iter()
        .take(limit)
        .map(|(n, (c, pws, ws, cpu))| {
            json!({"name": n, "count": c, "private_ws": pws, "ws": ws, "cpu": round2(*cpu)})
        })
        .collect();
    v.sort_by(|a, b| {
        b.1 .3
            .partial_cmp(&a.1 .3)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let by_cpu: Vec<Value> = v
        .iter()
        .take(limit)
        .map(|(n, (c, pws, ws, cpu))| {
            json!({"name": n, "count": c, "private_ws": pws, "ws": ws, "cpu": round2(*cpu)})
        })
        .collect();
    json!({"by_memory": by_mem, "by_cpu": by_cpu})
}

/// Round to two decimals.
pub fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(name: &str, private_ws: u64, ws: u64, cpu: f64) -> Proc {
        Proc {
            pid: 1,
            name: name.into(),
            ws,
            private_ws,
            private_bytes: 0,
            threads: 1,
            cpu_time_100ns: 0,
            create_time: 0,
            cpu_pct: cpu,
        }
    }

    #[test]
    fn app_name_drops_exe_in_any_case_and_nothing_else() {
        assert_eq!(app_name("chrome.exe"), "chrome");
        assert_eq!(app_name("ONENOTE.EXE"), "ONENOTE");
        assert_eq!(app_name("Code.Exe"), "Code");
        assert_eq!(app_name("System"), "System");
        assert_eq!(app_name("Registry"), "Registry");
        assert_eq!(app_name("a.exe"), "a");
        // Nothing left of the name: keep it.
        assert_eq!(app_name(".exe"), ".exe");
        assert_eq!(app_name("setup.exe.bak"), "setup.exe.bak");
        // Multi-byte names must not split a character.
        assert_eq!(app_name("名前.exe"), "名前");
        assert_eq!(app_name("名前名前"), "名前名前");
        assert_eq!(app_name(""), "");
    }

    #[test]
    fn round2_keeps_two_decimals() {
        assert_eq!(round2(12.3456), 12.35);
        assert_eq!(round2(0.0), 0.0);
        assert_eq!(round2(99.999), 100.0);
    }

    #[test]
    fn proc_json_names_the_app_without_exe_and_rounds_cpu() {
        let v = proc_json(&proc("chrome.exe", 10, 20, 12.3456));
        assert_eq!(v["name"], "chrome");
        assert_eq!(v["private_ws"], 10);
        assert_eq!(v["ws"], 20);
        assert_eq!(v["cpu"], 12.35);
        assert_eq!(v["pid"], 1);
    }

    #[test]
    fn grouped_sums_per_app_and_ranks_by_memory_and_by_cpu() {
        let procs = [
            proc("chrome.exe", 300, 400, 1.0),
            proc("chrome.exe", 200, 250, 2.0),
            proc("code.exe", 450, 500, 30.0),
            proc("idle", 10, 10, 0.5),
        ];
        let v = grouped(&procs, 10);
        let mem = v["by_memory"].as_array().unwrap();
        assert_eq!(mem.len(), 3);
        // chrome: 300 + 200 = 500 private bytes beats code's 450.
        assert_eq!(mem[0]["name"], "chrome");
        assert_eq!(mem[0]["count"], 2);
        assert_eq!(mem[0]["private_ws"], 500);
        assert_eq!(mem[0]["ws"], 650);
        assert_eq!(mem[0]["cpu"], 3.0);
        assert_eq!(mem[1]["name"], "code");
        let cpu = v["by_cpu"].as_array().unwrap();
        assert_eq!(cpu[0]["name"], "code");
        assert_eq!(cpu[1]["name"], "chrome");
        assert_eq!(cpu[2]["name"], "idle");
    }

    #[test]
    fn grouped_respects_the_limit_and_handles_no_processes() {
        let procs = [
            proc("a.exe", 3, 3, 0.0),
            proc("b.exe", 2, 2, 0.0),
            proc("c.exe", 1, 1, 0.0),
        ];
        let v = grouped(&procs, 2);
        assert_eq!(v["by_memory"].as_array().unwrap().len(), 2);
        assert_eq!(v["by_cpu"].as_array().unwrap().len(), 2);
        let v = grouped(&[], 5);
        assert!(v["by_memory"].as_array().unwrap().is_empty());
        assert!(v["by_cpu"].as_array().unwrap().is_empty());
        assert!(grouped(&procs, 0)["by_memory"]
            .as_array()
            .unwrap()
            .is_empty());
    }
}
