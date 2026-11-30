//! Process table with CPU % from cumulative CPU-time deltas, short history for
//! sparklines and automatic flags (zombie, memory rising, sustained high CPU).
//!
//! Source: `/proc` on Linux (WSL or native); `sysinfo` on macOS and Windows.

use std::collections::{HashMap, VecDeque};
use std::time::Instant;

use serde_json::{json, Value};

/// Samples kept per process (~5 minutes at 3 s).
pub const HISTORY_LEN: usize = 100;

/// One process at one sample.
#[derive(Debug, Clone)]
pub struct ProcInfo {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub user: String,
    pub cmd: String,
    pub state: char,
    pub rss: u64,
    pub cpu: f64,
    pub mem_pct: f64,
    pub uptime_s: f64,
    pub threads: u32,
}

struct Track {
    start: u64,
    last_cpu_s: f64,
    cpu: VecDeque<f32>,
    rss: VecDeque<u64>,
    high_cpu_since: Option<Instant>,
}

/// Keeps per-process state between samples.
pub struct ProcTracker {
    tracks: HashMap<u32, Track>,
    last_at: Option<Instant>,
    source: source::Source,
    pub latest: Vec<ProcInfo>,
}

/// One process as read from the OS, before CPU deltas.
pub struct Raw {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub user: String,
    pub cmd: String,
    pub state: char,
    pub rss: u64,
    /// Identifies this process instance (start time); a reused PID gets a new value.
    pub start: u64,
    /// Cumulative CPU time in seconds.
    pub cpu_s: f64,
    pub uptime_s: f64,
    pub threads: u32,
}

impl Default for ProcTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcTracker {
    /// New tracker (reads user names once).
    pub fn new() -> Self {
        Self {
            tracks: HashMap::new(),
            last_at: None,
            source: source::Source::new(),
            latest: Vec::new(),
        }
    }

    /// Read every process and update CPU deltas and histories.
    pub fn sample(&mut self, mem_total: u64, cpu_high_pct: f64) {
        let now = Instant::now();
        let dt = self
            .last_at
            .map(|t| now.duration_since(t).as_secs_f64())
            .unwrap_or(0.0);
        let raws = self.source.read();
        if raws.is_empty() {
            return;
        }
        let mut seen = HashMap::with_capacity(raws.len());
        let mut out = Vec::with_capacity(raws.len());
        for r in raws {
            let track = self.tracks.remove(&r.pid).filter(|t| t.start == r.start);
            let mut track = track.unwrap_or(Track {
                start: r.start,
                last_cpu_s: r.cpu_s,
                cpu: VecDeque::with_capacity(HISTORY_LEN),
                rss: VecDeque::with_capacity(HISTORY_LEN),
                high_cpu_since: None,
            });
            let cpu = if dt > 0.0 {
                ((r.cpu_s - track.last_cpu_s).max(0.0) / dt) * 100.0
            } else {
                0.0
            };
            track.last_cpu_s = r.cpu_s;
            push(&mut track.cpu, cpu as f32);
            push(&mut track.rss, r.rss);
            if cpu >= cpu_high_pct {
                track.high_cpu_since.get_or_insert(now);
            } else {
                track.high_cpu_since = None;
            }
            out.push(ProcInfo {
                pid: r.pid,
                ppid: r.ppid,
                name: r.name,
                user: r.user,
                cmd: r.cmd,
                state: r.state,
                rss: r.rss,
                cpu: (cpu * 10.0).round() / 10.0,
                mem_pct: if mem_total > 0 {
                    (r.rss as f64 / mem_total as f64 * 1000.0).round() / 10.0
                } else {
                    0.0
                },
                uptime_s: r.uptime_s.max(0.0),
                threads: r.threads,
            });
            seen.insert(r.pid, track);
        }
        self.tracks = seen;
        self.last_at = Some(now);
        out.sort_by(|a, b| {
            b.cpu
                .partial_cmp(&a.cpu)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(b.rss.cmp(&a.rss))
        });
        self.latest = out;
    }

    /// Flags for one process: zombie, memory rising, high CPU for N minutes.
    pub fn flags(&self, p: &ProcInfo, growth_bytes: u64, high_minutes: f64) -> Vec<&'static str> {
        let mut f = Vec::new();
        if p.state == 'Z' {
            f.push("zombie");
        }
        if let Some(t) = self.tracks.get(&p.pid) {
            if rising(&t.rss, growth_bytes) {
                f.push("mem_rising");
            }
            if t.high_cpu_since
                .is_some_and(|s| s.elapsed().as_secs_f64() >= high_minutes * 60.0)
            {
                f.push("cpu_high");
            }
        }
        f
    }

    /// Process table as JSON with sparklines and flags.
    pub fn table_json(&self, growth_bytes: u64, high_minutes: f64, limit: usize) -> Value {
        let rows: Vec<Value> = self
            .latest
            .iter()
            .take(limit)
            .map(|p| {
                let t = self.tracks.get(&p.pid);
                json!({
                    "pid": p.pid, "ppid": p.ppid, "name": p.name, "user": p.user,
                    "cmd": truncate(&p.cmd, 240), "state": p.state.to_string(),
                    "cpu": p.cpu, "mem_pct": p.mem_pct, "rss": p.rss,
                    "uptime_s": p.uptime_s.round(), "threads": p.threads,
                    "spark_cpu": t.map(|t| t.cpu.iter().map(|v| (*v * 10.0).round() / 10.0).collect::<Vec<_>>()),
                    "spark_rss": t.map(|t| t.rss.iter().copied().collect::<Vec<_>>()),
                    "flags": self.flags(p, growth_bytes, high_minutes),
                })
            })
            .collect();
        json!({"count": self.latest.len(), "rows": rows, "source": source::LABEL})
    }

    /// Group by process name (e.g. all `node`).
    pub fn groups_json(&self, limit: usize) -> Value {
        let mut g: HashMap<&str, (u32, u64, f64)> = HashMap::new();
        for p in &self.latest {
            let e = g.entry(p.name.as_str()).or_insert((0, 0, 0.0));
            e.0 += 1;
            e.1 += p.rss;
            e.2 += p.cpu;
        }
        let mut v: Vec<_> = g.into_iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1 .1));
        json!(v.into_iter().take(limit).map(|(n, (c, rss, cpu))| json!({"name": n, "count": c, "rss": rss, "cpu": (cpu * 10.0).round() / 10.0})).collect::<Vec<_>>())
    }
}

fn push<T>(q: &mut VecDeque<T>, v: T) {
    if q.len() == HISTORY_LEN {
        q.pop_front();
    }
    q.push_back(v);
}

/// True when RSS went up in most steps and grew by at least `growth` bytes.
pub fn rising(rss: &VecDeque<u64>, growth: u64) -> bool {
    if rss.len() < 20 {
        return false;
    }
    let first = *rss.front().unwrap_or(&0);
    let last = *rss.back().unwrap_or(&0);
    if last < first + growth {
        return false;
    }
    let ups = rss
        .iter()
        .zip(rss.iter().skip(1))
        .filter(|(a, b)| b >= a)
        .count();
    ups as f64 >= (rss.len() - 1) as f64 * 0.8
}

/// Executable basename from a command line ("/usr/bin/node x.js" -> "node").
pub fn exe_name(cmd: &str) -> String {
    let first = cmd.split_whitespace().next().unwrap_or("");
    let base = first
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(first)
        .trim_end_matches(':');
    base.chars().take(32).collect()
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n).collect::<String>() + "…"
    }
}

#[cfg(target_os = "linux")]
mod source {
    //! `/proc/<pid>/{stat,status,cmdline}`.
    use std::collections::HashMap;

    use super::{exe_name, Raw};
    use crate::linux::{clk_tck, uptime_secs};

    pub const LABEL: &str = "/proc/<pid>/{stat,status,cmdline}";

    pub struct Source {
        users: HashMap<u32, String>,
        tck: f64,
    }

    impl Source {
        pub fn new() -> Self {
            Self {
                users: read_users(),
                tck: clk_tck(),
            }
        }

        pub fn read(&mut self) -> Vec<Raw> {
            let boot_uptime = uptime_secs();
            let Ok(rd) = std::fs::read_dir("/proc") else {
                return Vec::new();
            };
            let mut out = Vec::new();
            for entry in rd.flatten() {
                let Some(pid) = entry
                    .file_name()
                    .to_str()
                    .and_then(|s| s.parse::<u32>().ok())
                else {
                    continue;
                };
                let Some(stat) = read_stat(pid) else { continue };
                let (uid, threads) = read_status(pid);
                let cmdline = read_cmdline(pid);
                let name = cmdline
                    .as_deref()
                    .map(exe_name)
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| stat.comm.clone());
                let cmd = cmdline.unwrap_or_else(|| format!("[{}]", stat.comm));
                out.push(Raw {
                    pid,
                    ppid: stat.ppid,
                    name,
                    user: self
                        .users
                        .get(&uid)
                        .cloned()
                        .unwrap_or_else(|| uid.to_string()),
                    cmd,
                    state: stat.state,
                    rss: stat.rss,
                    start: stat.starttime,
                    cpu_s: (stat.utime + stat.stime) as f64 / self.tck,
                    uptime_s: boot_uptime - stat.starttime as f64 / self.tck,
                    threads,
                });
            }
            out
        }
    }

    pub(super) struct Stat {
        pub(super) comm: String,
        pub(super) state: char,
        pub(super) ppid: u32,
        pub(super) utime: u64,
        pub(super) stime: u64,
        pub(super) starttime: u64,
        pub(super) rss: u64,
    }

    fn read_stat(pid: u32) -> Option<Stat> {
        let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        parse_stat(&text)
    }

    /// Parse /proc/<pid>/stat (comm may contain spaces and parentheses).
    pub(super) fn parse_stat(text: &str) -> Option<Stat> {
        let open = text.find('(')?;
        let close = text.rfind(')')?;
        let comm = text[open + 1..close].to_string();
        let f: Vec<&str> = text[close + 2..].split_whitespace().collect();
        Some(Stat {
            comm,
            state: f.first()?.chars().next()?,
            ppid: f.get(1)?.parse().ok()?,
            utime: f.get(11)?.parse().ok()?,
            stime: f.get(12)?.parse().ok()?,
            starttime: f.get(19)?.parse().ok()?,
            rss: f.get(21)?.parse::<u64>().ok()? * 4096,
        })
    }

    fn read_status(pid: u32) -> (u32, u32) {
        let text = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
        let mut uid = 0;
        let mut threads = 0;
        for l in text.lines() {
            if let Some(r) = l.strip_prefix("Uid:") {
                uid = r
                    .split_whitespace()
                    .next()
                    .and_then(|x| x.parse().ok())
                    .unwrap_or(0);
            } else if let Some(r) = l.strip_prefix("Threads:") {
                threads = r.trim().parse().unwrap_or(0);
            }
        }
        (uid, threads)
    }

    fn read_cmdline(pid: u32) -> Option<String> {
        let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        if raw.is_empty() {
            return None;
        }
        let s: String = String::from_utf8_lossy(&raw[..raw.len().min(600)]).replace('\0', " ");
        Some(s.trim().to_string())
    }

    fn read_users() -> HashMap<u32, String> {
        std::fs::read_to_string("/etc/passwd")
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.split(':').collect();
                Some((f.get(2)?.parse().ok()?, f.first()?.to_string()))
            })
            .collect()
    }
}

#[cfg(not(target_os = "linux"))]
mod source {
    //! `sysinfo` process list (macOS: libproc, Windows: NtQuerySystemInformation).
    use std::collections::HashMap;

    use sysinfo::{
        ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind, Users,
    };

    use super::{exe_name, Raw};

    pub const LABEL: &str = "sysinfo process list";

    pub struct Source {
        sys: Option<System>,
        users: HashMap<String, String>,
    }

    impl Source {
        pub fn new() -> Self {
            let users = Users::new_with_refreshed_list()
                .map(|u| {
                    u.iter()
                        .map(|x| (x.id().to_string(), x.name().to_string()))
                        .collect()
                })
                .unwrap_or_default();
            Self {
                sys: System::new().ok(),
                users,
            }
        }

        pub fn read(&mut self) -> Vec<Raw> {
            let Some(sys) = self.sys.as_mut() else {
                return Vec::new();
            };
            sys.refresh_processes_specifics(
                ProcessesToUpdate::All,
                true,
                ProcessRefreshKind::nothing()
                    .with_cpu()
                    .with_memory()
                    .with_user(UpdateKind::OnlyIfNotSet)
                    .with_cmd(UpdateKind::OnlyIfNotSet)
                    .with_exe(UpdateKind::OnlyIfNotSet),
            );
            sys.processes()
                .values()
                .filter(|p| p.thread_kind().is_none())
                .map(|p| {
                    let cmd: Vec<String> = p
                        .cmd()
                        .iter()
                        .map(|c| c.to_string_lossy().to_string())
                        .collect();
                    let cmd = if cmd.is_empty() {
                        p.exe()
                            .map(|e| e.display().to_string())
                            .unwrap_or_else(|| format!("[{}]", p.name().to_string_lossy()))
                    } else {
                        cmd.join(" ")
                    };
                    let name = p.name().to_string_lossy().to_string();
                    let name = if name.is_empty() {
                        exe_name(&cmd)
                    } else {
                        name
                    };
                    Raw {
                        pid: p.pid().as_u32(),
                        ppid: p.parent().map(|x| x.as_u32()).unwrap_or(0),
                        user: p
                            .user_id()
                            .map(|u| {
                                let id = u.to_string();
                                self.users.get(&id).cloned().unwrap_or(id)
                            })
                            .unwrap_or_default(),
                        name: super::strip_exe(&name).to_string(),
                        cmd,
                        state: match p.status() {
                            ProcessStatus::Zombie => 'Z',
                            ProcessStatus::Run => 'R',
                            ProcessStatus::Stop => 'T',
                            _ => 'S',
                        },
                        rss: p.memory(),
                        start: p.start_time(),
                        cpu_s: p.accumulated_cpu_time() as f64 / 1000.0,
                        uptime_s: p.run_time() as f64,
                        threads: p.tasks().map(|t| t.len() as u32).unwrap_or(0),
                    }
                })
                .collect()
        }
    }
}

/// Process name without its ".exe" (any case), so "ONENOTE.EXE" reads like "chrome".
#[cfg(any(not(target_os = "linux"), test))]
pub fn strip_exe(name: &str) -> &str {
    let n = name.len();
    if n > 4 && name.is_char_boundary(n - 4) && name[n - 4..].eq_ignore_ascii_case(".exe") {
        &name[..n - 4]
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exe_is_stripped_in_any_case() {
        assert_eq!(strip_exe("ONENOTE.EXE"), "ONENOTE");
        assert_eq!(strip_exe("chrome.exe"), "chrome");
        assert_eq!(strip_exe("Taskmgr"), "Taskmgr");
        assert_eq!(strip_exe(".exe"), ".exe");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn stat_with_spaces_in_comm() {
        use super::source::parse_stat;
        let s = "123 (my (weird) proc) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22";
        let st = parse_stat(s).unwrap();
        assert_eq!(st.comm, "my (weird) proc");
        assert_eq!(st.state, 'S');
        assert_eq!(st.ppid, 1);
        assert_eq!(st.utime, 11);
        assert_eq!(st.stime, 12);
        assert_eq!(st.starttime, 19);
        assert_eq!(st.rss, 21 * 4096);
    }

    #[test]
    fn exe_names() {
        assert_eq!(
            exe_name("/home/u/.nvm/versions/node/v22/bin/node server.js"),
            "node"
        );
        assert_eq!(exe_name("sshd: user@pts/0"), "sshd");
        assert_eq!(exe_name(""), "");
    }

    #[test]
    fn rising_detection() {
        let up: VecDeque<u64> = (0..30).map(|i| 1000 + i * 10_000_000).collect();
        assert!(rising(&up, 200_000_000));
        let flat: VecDeque<u64> = (0..30).map(|_| 1000).collect();
        assert!(!rising(&flat, 1));
        let short: VecDeque<u64> = (0..5).map(|i| i * 1_000_000_000).collect();
        assert!(!rising(&short, 1));
    }
}
