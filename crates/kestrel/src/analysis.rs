//! Rule-based analysis (no LLM): storage map, memory split, alerts, health
//! bars and the operations briefing, all derived from `State` + thresholds.

use serde::Serialize;
use serde_json::{json, Value};

use crate::config::Config;
use crate::platform::Mode;
use crate::state::State;
use crate::util::{fmt_bytes, fmt_num, jf, js, ju, local_hhmm, now_ms, GIB, MIB};

/// Values derived from history (filled by the collector from SQLite).
#[derive(Debug, Clone, Default, Serialize)]
pub struct Extras {
    pub history_hours: f64,
    pub c_free_slope_per_day: Option<f64>,
    pub disk_full_days: Option<f64>,
    pub wsl_used_p95: Option<f64>,
    pub battery_health_trend: Option<f64>,
    /// Ids of alerts that are open in the alert log (for hysteresis bands).
    #[serde(skip)]
    pub open_alerts: Vec<String>,
}

/// Alerts with hysteresis: temperature and memory/cache alerts resolve only
/// after their condition has been clear for `alert_resolve_minutes`.
const HELD_ALERTS: [&str; 5] = ["cpu-temp", "mem-low", "commit-high", "vm-cache", "wsl-swap"];

/// Temperature at or above which the CPU alert is raised (`open` = already raised).
fn cpu_temp_floor(t: &crate::config::Thresholds, open: bool) -> f64 {
    if open {
        t.cpu_temp_c_watch - t.cpu_temp_resolve_margin_c.max(0.0)
    } else {
        t.cpu_temp_c_watch
    }
}

/// After a start, sources such as the WSL helper need a moment. A module that
/// has not worked once yet is not reported as unavailable during this window,
/// so a restart does not log "unavailable" followed by "available again".
pub const STARTUP_GRACE_MS: u64 = 90_000;

/// True while a failing module is still inside the startup grace window:
/// the daemon started less than `STARTUP_GRACE_MS` ago and the module has not
/// had one good reading since.
fn in_startup_grace(st: &State, m: &crate::state::Module) -> bool {
    !m.ok_once && now_ms().saturating_sub(st.started_ms) < STARTUP_GRACE_MS
}

/// Hold window (ms) of an alert id before it may resolve; 0 = at once.
pub fn hold_ms(id: &str, cfg: &Config) -> u64 {
    if HELD_ALERTS.contains(&id) {
        (cfg.thresholds.alert_resolve_minutes.max(0.0) * 60_000.0) as u64
    } else {
        0
    }
}

/// One "Needs attention" item.
#[derive(Debug, Clone, Serialize)]
pub struct Alert {
    pub id: String,
    pub level: &'static str,
    pub module: &'static str,
    pub title: String,
    pub detail: String,
    pub source: String,
    /// Raw tool or helper text behind a failure (the UI's "Technical" line).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub technical: Option<String>,
}

/// Everything the dashboard and the MCP tools read.
#[derive(Debug, Clone, Serialize)]
pub struct Analysis {
    pub storage: Value,
    pub memory: Value,
    pub cpu: Value,
    pub alerts: Vec<Alert>,
    pub health: Vec<Value>,
    pub briefing: Value,
    pub signals: usize,
}

/// Build the full analysis.
pub fn analyze(st: &State, cfg: &Config, ex: &Extras, mode: Mode) -> Analysis {
    let storage = storage_view(st, mode);
    let memory = memory_view(st);
    let cpu = cpu_view(st);
    let mut signals = 0usize;
    let alerts = alerts(st, cfg, ex, &storage, &memory, mode, &mut signals);
    let health = health(st, cfg, &storage, &memory);
    let briefing = briefing(&storage, &memory, &alerts, signals, cfg, mode);
    Analysis {
        storage,
        memory,
        cpu,
        alerts,
        health,
        briefing,
        signals,
    }
}

/// Parse the [wsl2] / [experimental] keys we care about from .wslconfig.
pub fn parse_wslconfig(text: &str) -> Value {
    let mut section = String::new();
    let mut out = serde_json::Map::new();
    for raw in text.lines() {
        let line = raw.split(['#', ';']).next().unwrap_or("").trim();
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_lowercase();
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        if section == "wsl2" || section == "experimental" {
            out.insert(key.to_string(), json!(v.trim()));
            out.insert(format!("{key}__section"), json!(section));
        }
    }
    Value::Object(out)
}

/// Parse WSL size strings like "8GB", "512MB".
pub fn parse_wsl_size(s: &str) -> Option<u64> {
    let s = s.trim().to_uppercase();
    let idx = s.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(s.len());
    let n: f64 = s[..idx].trim().parse().ok()?;
    let mult = match s[idx..].trim() {
        "" | "B" => 1.0,
        "KB" | "K" => 1024.0,
        "MB" | "M" => MIB,
        "GB" | "G" => GIB,
        "TB" | "T" => GIB * 1024.0,
        _ => return None,
    };
    Some((n * mult) as u64)
}

/// History key part for a volume: the drive letter on Windows, else a mount id.
pub fn volume_key(v: &Value) -> String {
    js(v, "/letter")
        .or_else(|| js(v, "/id"))
        .unwrap_or("?")
        .to_string()
}

/// Display name for a volume: "C:" or the mount point.
pub fn volume_name(v: &Value) -> String {
    match js(v, "/letter") {
        Some(l) => format!("{l}:"),
        None => js(v, "/mount").unwrap_or("?").to_string(),
    }
}

/// A volume named inside a sentence: "C:", "the system disk (/)", "/data".
pub fn disk_ref(name: &str) -> String {
    match name {
        "/" => tr!("the system disk (/)", "disk sistem (/)"),
        n => n.to_string(),
    }
}

/// A volume named at the start of a title: "Disk C:", "System disk (/)".
pub fn disk_title(name: &str) -> String {
    match name {
        "/" => tr!("System disk (/)", "Disk sistem (/)"),
        n => tr!("Disk {n}", "Disk {n}"),
    }
}

/// First letter in upper case.
fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

/// Fixed (non-removable, non-network) volume.
fn is_fixed(v: &Value) -> bool {
    matches!(js(v, "/kind"), Some("fixed" | "ssd" | "hdd"))
}

fn storage_view(st: &State, mode: Mode) -> Value {
    let ws = &st.host_storage.data;
    let volumes = ws["volumes"].as_array().cloned().unwrap_or_default();
    let states: Vec<Value> = st.distros.data["items"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let current = st.distro_name.clone().unwrap_or_default();
    let mut distros = Vec::new();
    let mut reclaim_total = 0u64;
    for d in ws
        .pointer("/distros/items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
    {
        let name = js(&d, "/name").unwrap_or("").to_string();
        let state_row = states.iter().find(|s| s["name"] == name.as_str());
        let state = state_row
            .and_then(|s| s["state"].as_str())
            .unwrap_or("Unknown")
            .to_string();
        let host = ju(&d, "/vhd/host_bytes");
        let mut virt = ju(&d, "/vhd/virtual_bytes");
        let mut virt_src = "header VHDX (Virtual Disk Size)".to_string();
        let (used, used_src, used_reason) = if name == current && st.root_fs.has() {
            if let Some(dev) = ju(&st.root_fs.data, "/device_bytes") {
                virt = Some(dev);
                virt_src = format!(
                    "/sys/block/{}/size × 512",
                    js(&st.root_fs.data, "/device").unwrap_or("?")
                );
            }
            (
                ju(&st.root_fs.data, "/used"),
                tr!(
                    "statvfs(\"/\") in this distro (same as df -B1 /)",
                    "statvfs(\"/\") di distro ini (sama dengan df -B1 /)"
                ),
                None,
            )
        } else if name == "docker-desktop" {
            (
                None,
                String::new(),
                Some(tr!(
                    "Docker Desktop system disk; its data lives in docker_data.vhdx (see Docker)",
                    "disk sistem Docker Desktop; datanya ada di docker_data.vhdx (lihat Docker)"
                )),
            )
        } else if let Some(u) = state_row.and_then(|s| ju(s, "/df_used")) {
            (Some(u), format!("wsl.exe -d {name} --exec df -B1 /"), None)
        } else if state != "Running" {
            (
                None,
                String::new(),
                Some(tr!(
                    "distro is not running; real usage is not read so it is not started",
                    "distro tidak berjalan; terpakai nyata tidak dibaca agar tidak menyalakannya"
                )),
            )
        } else {
            (
                None,
                String::new(),
                // wsl.exe's own words go through the one error mapper.
                state_row
                    .and_then(|s| s["df_error"].as_str())
                    .map(|e| crate::errors::explain(e).text()),
            )
        };
        let reclaimable = match (host, used) {
            (Some(h), Some(u)) => Some(h.saturating_sub(u)),
            _ => None,
        };
        if name != "docker-desktop" {
            reclaim_total += reclaimable.unwrap_or(0);
        }
        distros.push(json!({
            "name": name,
            "state": state,
            "is_default": d["is_default"],
            "is_current": name == current,
            "vhd_path": d.pointer("/vhd/path"),
            "host_bytes": host,
            "sparse": d.pointer("/vhd/sparse"),
            "used_bytes": used,
            "used_reason": used_reason,
            "virtual_bytes": virt,
            "reclaimable_bytes": reclaimable,
            "sources": {
                "host_bytes": format!("GetCompressedFileSizeW({})", js(&d, "/vhd/path").unwrap_or("?")),
                "used_bytes": used_src,
                "virtual_bytes": virt_src,
                "registry": d["source"],
                "reclaimable_bytes": tr!(
                    "size on host − real usage (estimate; ext4 metadata not included)",
                    "ukuran di host − terpakai nyata (perkiraan; metadata ext4 tidak ikut)"
                ),
            },
        }));
    }
    let docker_disks = ws["docker_disks"].as_array().cloned().unwrap_or_default();
    let docker_data = docker_disks
        .iter()
        .find(|d| js(d, "/path").is_some_and(|p| p.to_lowercase().contains("docker_data")));
    let docker_host = docker_data.and_then(|d| ju(d, "/host_bytes"));
    let docker_row = states.iter().find(|s| s["name"] == "docker-desktop");
    let docker_used = docker_row.and_then(|s| ju(s, "/df_used"));
    let docker_reclaim = match (docker_host, docker_used) {
        (Some(h), Some(u)) => Some(h.saturating_sub(u)),
        _ => None,
    };
    reclaim_total += docker_reclaim.unwrap_or(0);
    let swap: Vec<Value> = ws["swap_files"].as_array().cloned().unwrap_or_default();
    let stale_swap: u64 = swap
        .iter()
        .filter(|s| s["in_use"] == false)
        .filter_map(|s| ju(s, "/bytes"))
        .sum();
    let sys = ws["system_files"].as_array().cloned().unwrap_or_default();
    let sys_bytes = |n: &str| {
        sys.iter()
            .find(|s| s["name"] == n)
            .and_then(|s| ju(s, "/bytes"))
    };
    let wsl_host: u64 = distros
        .iter()
        .filter_map(|d| ju(d, "/host_bytes"))
        .sum::<u64>()
        + docker_host.unwrap_or(0)
        + swap.iter().filter_map(|s| ju(s, "/bytes")).sum::<u64>();
    // The system volume: C: on Windows, / on Linux, the Data volume on macOS.
    let c = volumes
        .iter()
        .find(|v| v["system"] == true)
        .or_else(|| volumes.iter().find(|v| v["letter"] == "C"))
        .or_else(|| volumes.first())
        .cloned();
    let c_used = c.as_ref().and_then(|v| ju(v, "/used")).unwrap_or(0);
    let pagefile = sys_bytes("pagefile.sys").unwrap_or(0);
    let hiberfil = sys_bytes("hiberfil.sys").unwrap_or(0);
    let swapfile = sys_bytes("swapfile.sys").unwrap_or(0);
    let recycle = ju(ws, "/recycle_bin/bytes").unwrap_or(0);
    let consumers = {
        let mut v = vec![];
        for d in &distros {
            if let Some(h) = ju(d, "/host_bytes").filter(|h| *h > 0) {
                v.push(json!({"key": format!("wsl:{}", d["name"].as_str().unwrap_or("")), "label": format!("WSL · {}", d["name"].as_str().unwrap_or("")), "bytes": h, "kind": "wsl"}));
            }
        }
        if let Some(h) = docker_host {
            v.push(json!({"key": "docker", "label": tr!("Docker data", "Data Docker"), "bytes": h, "kind": "docker"}));
        } else if let Some(total) = ju(&st.docker_df.data, "/total").filter(|t| {
            // Linux/macOS: Docker's own accounting (images, containers, volumes, cache).
            *t > 0 && st.docker_df.ok && !mode.windows_host()
        }) {
            v.push(json!({"key": "docker", "label": "Docker", "bytes": total, "kind": "docker"}));
        }
        let swap_sum: u64 = swap.iter().filter_map(|s| ju(s, "/bytes")).sum();
        if swap_sum > 0 {
            v.push(
                json!({"key": "swap", "label": tr!("WSL swap file", "File swap WSL"), "bytes": swap_sum, "kind": "wsl"}),
            );
        }
        let sys_files = if mode.windows_host() {
            pagefile + hiberfil + swapfile
        } else {
            sys.iter().filter_map(|s| ju(s, "/bytes")).sum()
        };
        if sys_files > 0 {
            let label = if mode.windows_host() {
                tr!(
                    "Windows system files (paging, hibernate)",
                    "File sistem Windows (paging, hibernasi)"
                )
            } else {
                tr!("swap / sleep image", "swap / image sleep")
            };
            v.push(json!({"key": "system", "label": label, "bytes": sys_files, "kind": "system"}));
        }
        if recycle > 0 {
            v.push(json!({"key": "recycle", "label": "Recycle Bin", "bytes": recycle, "kind": "system"}));
        }
        let known: u64 = v.iter().filter_map(|x| ju(x, "/bytes")).sum();
        let sys = c.as_ref().map(volume_name).unwrap_or_else(|| "C:".into());
        // Everything not listed above: the OS, apps and user files.
        v.push(json!({"key": "windows", "label": tr!("Everything else on {sys}", "Lainnya di {sys}"), "bytes": c_used.saturating_sub(known), "kind": "windows"}));
        v
    };
    let mut out = json!({
        "volumes": volumes,
        "c": c,
        "system_volume_name": c.as_ref().map(volume_name),
        "physical": st.disk_health.data.pointer("/disks/0/device").cloned(),
        "distros": distros,
        "docker": {
            "disks": docker_disks,
            "host_bytes": docker_host,
            "path": docker_data.and_then(|d| d["path"].as_str()),
            "used_bytes": docker_used,
            "used_reason": if docker_used.is_some() { None } else { Some(tr!("docker-desktop distro is not running", "distro docker-desktop tidak berjalan")) },
            "reclaimable_bytes": docker_reclaim,
            "virtual_bytes": docker_data.and_then(|d| ju(d, "/virtual_bytes")),
            "sources": {
                "host_bytes": "GetCompressedFileSizeW(docker_data.vhdx)",
                "used_bytes": "wsl.exe -d docker-desktop --exec df -B1 /mnt/docker-desktop-disk",
            },
            "running": st.host_fast.data["docker_running"],
            "df": st.docker_df.json(),
        },
        "swap_files": swap,
        "stale_swap_bytes": stale_swap,
        "system_files": sys,
        "recycle_bin": ws["recycle_bin"],
        "wsl_host_bytes": wsl_host,
        "reclaimable_bytes": reclaim_total,
        "consumers": consumers,
        "scan_windows": scan_windows_json(st),
        "scan_unix": st.scan_unix.json(),
        "cleaner": st.cleaner.json(),
        "ts": st.host_storage.ts,
    });
    // A folder scan says what was on the disk when it ran; when the disk moved a
    // lot since, the page says so next to the scan's numbers.
    for (field, kind) in [("scan_windows", "windows"), ("scan_unix", "unix")] {
        let now = scan_ref(kind, &out, mode).map(|r| r.1);
        if let Some(d) = scan_drift(&out[field]["data"], now) {
            out[field]["drift_bytes"] = json!(d);
        }
    }
    out
}

/// A folder scan is out of date once the volume it covers moved by more than this.
pub const SCAN_DRIFT_BYTES: f64 = 5.0 * GIB;

/// The figure a folder scan's sizes depend on, as (history key, current value):
/// free space on the system volume (Windows scan, Unix scan outside WSL) or the
/// current distro's real data (Unix scan inside WSL). `storage` is `storage_view`.
pub fn scan_ref(kind: &str, storage: &Value, mode: Mode) -> Option<(String, f64)> {
    if kind == "unix" && mode.in_guest() {
        let d = storage["distros"]
            .as_array()?
            .iter()
            .find(|d| d["is_current"] == true)?;
        return Some((
            format!("distro.{}.used", d["name"].as_str()?),
            jf(d, "/used_bytes")?,
        ));
    }
    Some(("sys.free".into(), jf(storage, "/c/free")?))
}

/// History key of `scan_ref` without a current reading (used at startup).
pub fn scan_ref_key(kind: &str, mode: Mode, distro: Option<&str>) -> Option<String> {
    if kind == "unix" && mode.in_guest() {
        return distro.map(|n| format!("distro.{n}.used"));
    }
    Some("sys.free".into())
}

/// How far the scanned volume moved since the scan (now − at scan), when that is
/// more than `SCAN_DRIFT_BYTES`; `scan` is the stored scan with its `at_scan` value.
pub fn scan_drift(scan: &Value, now: Option<f64>) -> Option<f64> {
    let then = jf(scan, "/at_scan/value")?;
    let d = now? - then;
    (d.abs() > SCAN_DRIFT_BYTES).then_some(d)
}

/// Windows folder scan envelope; the note is set here so it follows the
/// current language (the scan itself runs in the helper and is stored).
fn scan_windows_json(st: &State) -> Value {
    let mut v = st.scan_windows.json();
    if let Some(cats) = v["data"]["categories"].as_array_mut() {
        for c in cats {
            let key = c["key"]
                .as_str()
                .map(String::from)
                .or_else(|| c["name"].as_str().map(|n| scan_category_key(n).to_string()))
                .unwrap_or_default();
            c["key"] = json!(key);
            c["label"] = json!(scan_category_label(&key));
        }
    }
    if let Some(d) = v["data"].as_object_mut() {
        d.insert(
            "note".into(),
            json!(tr!(
                "Logical file sizes; hard links (e.g. WinSxS) can be counted more than once; folders without access are skipped.",
                "Ukuran logis file; hardlink (mis. WinSxS) bisa terhitung lebih dari sekali; folder tanpa izin dilewati."
            )),
        );
    }
    v
}

/// Key of a folder-scan category; also maps names stored by older helpers
/// (which wrote "Sistem (pagefile/hiberfil)" and "Lainnya").
pub fn scan_category_key(name: &str) -> &'static str {
    match name {
        "Windows" | "windows" => "windows",
        "Program Files" | "program_files" => "program_files",
        "ProgramData" | "programdata" => "programdata",
        "Users" | "users" => "users",
        "AppData" | "appdata" => "appdata",
        "Temp" | "temp" => "temp",
        "WSL & Docker" | "wsl_docker" => "wsl_docker",
        "Sistem (pagefile/hiberfil)" | "System (pagefile/hiberfil)" | "system_files" => {
            "system_files"
        }
        "Recycle Bin" | "recycle_bin" => "recycle_bin",
        _ => "other",
    }
}

/// Label of a folder-scan category in the current language.
pub fn scan_category_label(key: &str) -> String {
    match key {
        "windows" => tr!("Windows folder", "Folder Windows"),
        "program_files" => "Program Files".into(),
        "programdata" => "ProgramData".into(),
        "users" => tr!("Users (excluding AppData)", "Users (tanpa AppData)"),
        "appdata" => "AppData".into(),
        "temp" => tr!("Temp files", "File sementara (Temp)"),
        "wsl_docker" => tr!("WSL & Docker disk files", "File disk WSL & Docker"),
        "system_files" => tr!("Paging and hibernation files", "File paging dan hibernasi"),
        "recycle_bin" => "Recycle Bin".into(),
        _ => tr!("Other", "Lainnya"),
    }
}

/// WSL is installed on this host: always inside WSL; on Windows when a distro is
/// registered or the WSL VM runs. Before the first storage read it counts as installed.
pub fn wsl_installed(st: &State, mode: Mode) -> bool {
    match mode {
        Mode::Wsl => true,
        Mode::Windows => {
            st.host_fast.data["vmmem"]["present"] == true
                || st
                    .host_storage
                    .data
                    .pointer("/distros/items")
                    .and_then(|d| d.as_array())
                    .is_none_or(|d| !d.is_empty())
        }
        Mode::Linux | Mode::MacOs => false,
    }
}

fn memory_view(st: &State) -> Value {
    let f = &st.host_fast.data;
    let total = ju(f, "/memory/total");
    let in_use = ju(f, "/memory/in_use");
    let available = ju(f, "/memory/available");
    let vmmem_ws = ju(f, "/vmmem/ws");
    let lm = &st.linux_mem.data;
    let wsl_used = ju(lm, "/used");
    let wsl_total = ju(lm, "/total");
    let held_cache = match (vmmem_ws, wsl_used) {
        (Some(v), Some(u)) => Some(v.saturating_sub(u)),
        _ => None,
    };
    let windows_only = match (in_use, vmmem_ws) {
        (Some(i), Some(v)) => Some(i.saturating_sub(v)),
        _ => None,
    };
    let cfg_text = js(&st.host_storage.data, "/wslconfig/content").unwrap_or("");
    let wslcfg = parse_wslconfig(cfg_text);
    let pagefile_size = st.host_storage.data["system_files"]
        .as_array()
        .and_then(|a| a.iter().find(|s| s["name"] == "pagefile.sys"))
        .and_then(|s| ju(s, "/bytes"));
    let pagefile_used = match (pagefile_size, jf(f, "/pagefile_usage_pct")) {
        (Some(s), Some(p)) => Some((s as f64 * p / 100.0) as u64),
        _ => None,
    };
    json!({
        "host": {
            "total": total, "in_use": in_use, "available": available,
            "swap_total": f.pointer("/memory/swap_total"), "swap_used": f.pointer("/memory/swap_used"),
            "commit_used": f.pointer("/memory/commit_used"), "commit_limit": f.pointer("/memory/commit_limit"),
            "cached": f.pointer("/memory/cached"), "compressed": f.pointer("/memory/compressed"),
            "pagefile_bytes": pagefile_size, "pagefile_used": pagefile_used, "pagefile_usage_pct": f["pagefile_usage_pct"],
            "windows_only": windows_only,
            "source": f.pointer("/memory/source").cloned().unwrap_or(Value::Null),
        },
        "vmmem": f["vmmem"],
        "wsl": lm,
        "wsl_total_effective": wsl_total,
        "wsl_memory_configured": wslcfg.get("memory").and_then(|v| v.as_str()).and_then(parse_wsl_size),
        "derived": {
            "vm_claimed": vmmem_ws,
            "wsl_real_used": wsl_used,
            "vm_cache_held": held_cache,
            "source": tr!(
                "vm_cache_held = vmmemWSL working set − used in /proc/meminfo",
                "vm_cache_held = working set vmmemWSL − used di /proc/meminfo"
            ),
        },
        "wslconfig": {
            "path": st.host_storage.data.pointer("/wslconfig/path"),
            "exists": st.host_storage.data.pointer("/wslconfig/exists"),
            "content": cfg_text,
            "parsed": wslcfg,
        },
        "top_windows": f["groups"],
        "ts": st.host_fast.ts,
    })
}

fn cpu_view(st: &State) -> Value {
    let f = &st.host_fast.data;
    json!({
        "host_total": f.pointer("/cpu/total"),
        "cores": f.pointer("/cpu/cores"),
        "temps": f.pointer("/cpu/temps_c"),
        "wsl_share": f.pointer("/vmmem/cpu"),
        "linux_inside": st.linux_cpu.data.pointer("/total"),
        "linux_ncpu": st.linux_cpu.data.pointer("/ncpu"),
        "source": f.pointer("/cpu/source").cloned().unwrap_or(Value::Null),
        "ts": st.host_fast.ts,
    })
}

fn push(
    v: &mut Vec<Alert>,
    id: &str,
    level: &'static str,
    module: &'static str,
    title: String,
    detail: String,
    source: &str,
) {
    v.push(Alert {
        id: id.to_string(),
        level,
        module,
        title,
        detail,
        source: source.to_string(),
        technical: None,
    });
}

/// Charge state of the battery block: percent, whether it runs on battery,
/// and minutes left (capacity / rate while discharging, else the OS estimate).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BatteryCharge {
    pub percent: f64,
    pub discharging: bool,
    pub minutes_left: Option<f64>,
}

/// Read [`BatteryCharge`] from the battery module data; `None` without a battery or percent.
pub fn battery_charge(data: &Value) -> Option<BatteryCharge> {
    if data["present"] == false {
        return None;
    }
    let percent = jf(data, "/percent")?;
    let status = &data["batteries"][0]["status"];
    let discharging =
        status["discharging"] == true || (data["ac_online"] == false && status["charging"] != true);
    let rate = jf(status, "/rate_mw");
    let cap = jf(status, "/capacity_mwh");
    let minutes_left = match (discharging, rate, cap) {
        (true, Some(r), Some(c)) if r < 0.0 => Some(c / -r * 60.0),
        (true, _, _) => jf(data, "/life_time_s").map(|s| s / 60.0),
        _ => None,
    };
    Some(BatteryCharge {
        percent,
        discharging,
        minutes_left,
    })
}

fn alerts(
    st: &State,
    cfg: &Config,
    ex: &Extras,
    storage: &Value,
    memory: &Value,
    mode: Mode,
    signals: &mut usize,
) -> Vec<Alert> {
    let t = &cfg.thresholds;
    let host = mode.host_label();
    let sys_name = disk_ref(storage["system_volume_name"].as_str().unwrap_or("C:"));
    let mut a = Vec::new();
    // Volumes
    for v in storage["volumes"].as_array().cloned().unwrap_or_default() {
        if !is_fixed(&v) {
            continue;
        }
        let (Some(total), Some(free)) = (ju(&v, "/total"), ju(&v, "/free")) else {
            continue;
        };
        *signals += 1;
        let pct = free as f64 / total as f64 * 100.0;
        let letter = volume_key(&v);
        let vname = disk_title(&volume_name(&v));
        let detail = tr!(
            "{} free of {} ({}%). Storage shows what fills it.",
            "Bebas {} dari {} ({}%). Penyimpanan menunjukkan isinya.",
            fmt_bytes(free as f64),
            fmt_bytes(total as f64),
            fmt_num(pct, 1)
        );
        if pct < t.disk_free_pct_critical {
            push(
                &mut a,
                &format!("disk-free-{letter}"),
                "critical",
                "storage",
                tr!("{vname} is almost full", "{vname} hampir penuh"),
                detail,
                if mode.windows_host() {
                    "GetDiskFreeSpaceExW"
                } else {
                    "statvfs"
                },
            );
        } else if pct < t.disk_free_pct_watch {
            push(
                &mut a,
                &format!("disk-free-{letter}"),
                "watch",
                "storage",
                tr!(
                    "{vname} has {}% left",
                    "{vname} tersisa {}%",
                    fmt_num(pct, 1)
                ),
                detail,
                if mode.windows_host() {
                    "GetDiskFreeSpaceExW"
                } else {
                    "statvfs"
                },
            );
        }
    }
    // Projection
    if let Some(days) = ex.disk_full_days {
        *signals += 1;
        let detail = tr!(
            "7-day trend: free space on {sys_name} drops {}/day.",
            "Tren 7 hari: ruang bebas {sys_name} turun {}/hari.",
            fmt_bytes(ex.c_free_slope_per_day.unwrap_or(0.0).abs())
        );
        if days < t.disk_full_days_critical {
            push(
                &mut a,
                "disk-full-soon",
                "critical",
                "storage",
                tr_n!(
                    days,
                    "{} full in about {} day",
                    "{} full in about {} days",
                    "{} penuh dalam sekitar {} hari",
                    cap(&sys_name),
                    fmt_num(days, 0)
                ),
                detail,
                &tr!("SQLite history sys.free", "riwayat SQLite sys.free"),
            );
        } else if days < t.disk_full_days_watch {
            push(
                &mut a,
                "disk-full-soon",
                "watch",
                "storage",
                tr_n!(
                    days,
                    "{} full in about {} day",
                    "{} full in about {} days",
                    "{} penuh dalam sekitar {} hari",
                    cap(&sys_name),
                    fmt_num(days, 0)
                ),
                detail,
                &tr!("SQLite history sys.free", "riwayat SQLite sys.free"),
            );
        }
    }
    // WSL virtual headroom larger than host free space
    let c_free = storage.pointer("/c/free").and_then(|v| v.as_u64());
    for d in storage["distros"].as_array().cloned().unwrap_or_default() {
        let name = d["name"].as_str().unwrap_or("");
        if let Some(r) = ju(&d, "/reclaimable_bytes") {
            *signals += 1;
            let gib = r as f64 / GIB;
            let detail = tr!(
                "Its disk file takes {} on {sys_name}, but only {} is real data. Shrinking the file gives the rest back.",
                "File disknya memakan {} di {sys_name}, tetapi data nyatanya hanya {}. Memperkecil file mengembalikan sisanya.",
                fmt_bytes(ju(&d, "/host_bytes").unwrap_or(0) as f64),
                fmt_bytes(ju(&d, "/used_bytes").unwrap_or(0) as f64)
            );
            if gib >= t.reclaimable_gib_watch {
                push(
                    &mut a,
                    &format!("reclaim-{name}"),
                    "watch",
                    "storage",
                    tr!(
                        "{name} can give {} back to {sys_name}",
                        "{name} bisa mengembalikan {} ke {sys_name}",
                        fmt_bytes(r as f64)
                    ),
                    detail,
                    &tr!("VHDX size − df", "ukuran VHDX − df"),
                );
            } else if gib >= t.reclaimable_gib_info {
                push(
                    &mut a,
                    &format!("reclaim-{name}"),
                    "info",
                    "storage",
                    tr!(
                        "{name} can give {} back to {sys_name}",
                        "{name} bisa mengembalikan {} ke {sys_name}",
                        fmt_bytes(r as f64)
                    ),
                    detail,
                    &tr!("VHDX size − df", "ukuran VHDX − df"),
                );
            }
        }
        if let (Some(virt), Some(used), Some(free)) =
            (ju(&d, "/virtual_bytes"), ju(&d, "/used_bytes"), c_free)
        {
            *signals += 1;
            let headroom = virt.saturating_sub(used);
            if headroom > free.saturating_mul(4) && d["is_current"] == true {
                push(
                    &mut a,
                    &format!("virtual-headroom-{name}"),
                    "watch",
                    "storage",
                    tr!(
                        "{name} sees {} free, but {sys_name} has only {}",
                        "{name} melihat {} bebas, padahal {sys_name} tinggal {}",
                        fmt_bytes(headroom as f64),
                        fmt_bytes(free as f64)
                    ),
                    tr!(
                        "If {sys_name} fills up, saving files inside WSL fails. Keep at least {}% of {sys_name} free.",
                        "Bila {sys_name} penuh, penyimpanan data di WSL gagal. Sisakan minimal {}% {sys_name} kosong.",
                        fmt_num(cfg.targets.storage_free_pct, 0)
                    ),
                    "header VHDX vs GetDiskFreeSpaceExW",
                );
            }
        }
    }
    let stale = ju(storage, "/stale_swap_bytes").unwrap_or(0);
    if stale as f64 / GIB >= t.stale_swap_gib_info {
        *signals += 1;
        push(
            &mut a,
            "stale-swap",
            "info",
            "storage",
            tr!(
                "Old WSL swap files: {}",
                "File swap WSL lama: {}",
                fmt_bytes(stale as f64)
            ),
            tr!(
                "Swap file from an earlier WSL session, not in use.",
                "File swap dari sesi WSL sebelumnya, tidak sedang dipakai."
            ),
            &tr!(
                "%TEMP%\\<GUID>\\swap.vhdx, file lock check",
                "%TEMP%\\<GUID>\\swap.vhdx, cek kunci file"
            ),
        );
    }
    if let Some(rec) = st.docker_df.data["reclaimable"]
        .as_u64()
        .filter(|_| st.docker_df.ok)
    {
        *signals += 1;
        if rec as f64 / GIB >= t.docker_reclaimable_gib_watch {
            push(
                &mut a,
                "docker-reclaim",
                "watch",
                "storage",
                tr!(
                    "Docker: {} can be cleaned up",
                    "Docker: {} bisa dibersihkan",
                    fmt_bytes(rec as f64)
                ),
                tr!(
                    "Unused images, containers, volumes and build cache, as Docker reports them.",
                    "Image, container, volume dan build cache yang tak terpakai, menurut Docker."
                ),
                "docker system df",
            );
        }
    }
    // Memory
    let w = &memory["host"];
    if let (Some(total), Some(avail)) = (ju(w, "/total"), ju(w, "/available")) {
        *signals += 1;
        let pct = avail as f64 / total as f64 * 100.0;
        let detail = tr!(
            "{} free of {}. Close apps you are not using; Memory lists the biggest.",
            "Bebas {} dari {}. Tutup aplikasi yang tidak dipakai; Memori menampilkan yang terbesar.",
            fmt_bytes(avail as f64),
            fmt_bytes(total as f64)
        );
        if pct < t.mem_available_pct_critical {
            push(
                &mut a,
                "mem-low",
                "critical",
                "memory",
                tr!(
                    "{host} memory down to {}% free",
                    "Memori {host} tinggal {}% bebas",
                    fmt_num(pct, 1)
                ),
                detail,
                w["source"].as_str().unwrap_or("memory"),
            );
        } else if pct < t.mem_available_pct_watch {
            push(
                &mut a,
                "mem-low",
                "watch",
                "memory",
                tr!(
                    "{host} memory down to {}% free",
                    "Memori {host} tinggal {}% bebas",
                    fmt_num(pct, 1)
                ),
                detail,
                w["source"].as_str().unwrap_or("memory"),
            );
        }
    }
    if let (Some(cu), Some(cl)) = (ju(w, "/commit_used"), ju(w, "/commit_limit")) {
        *signals += 1;
        let pct = cu as f64 / cl as f64 * 100.0;
        if pct >= t.commit_pct_watch {
            push(
                &mut a,
                "commit-high",
                "watch",
                "memory",
                tr!(
                    "Apps were promised {}% of the memory limit",
                    "Aplikasi dijanjikan {}% dari batas memori",
                    fmt_num(pct, 0)
                ),
                tr!(
                    "{} of {} (RAM + pagefile). Problems start near the limit; close apps you are not using.",
                    "{} dari {} (RAM + pagefile). Masalah muncul mendekati batas; tutup aplikasi yang tidak dipakai.",
                    fmt_bytes(cu as f64),
                    fmt_bytes(cl as f64)
                ),
                "GlobalMemoryStatusEx (TotalPageFile)",
            );
        }
    }
    if let Some(held) = ju(memory, "/derived/vm_cache_held") {
        *signals += 1;
        let reclaim_set = memory
            .pointer("/wslconfig/parsed/autoMemoryReclaim")
            .is_some();
        if held as f64 / GIB >= t.vm_cache_gib_watch && !reclaim_set {
            push(
                &mut a,
                "vm-cache",
                "watch",
                "memory",
                tr!(
                    "WSL is holding {} of RAM it does not need",
                    "WSL menahan {} RAM yang tidak dibutuhkan",
                    fmt_bytes(held as f64)
                ),
                tr!(
                    "Windows can get it back: see 'Return idle WSL memory to Windows' in Suggested fixes.",
                    "Windows bisa mendapatkannya kembali: lihat 'Kembalikan memori WSL yang menganggur' di Saran perbaikan."
                ),
                "vmmemWSL working set − /proc/meminfo used",
            );
        }
    }
    let lm = &st.linux_mem.data;
    if let (Some(stot), Some(sused)) = (ju(lm, "/swap_total"), ju(lm, "/swap_used")) {
        if stot > 0 {
            *signals += 1;
            let pct = sused as f64 / stot as f64 * 100.0;
            if pct >= t.wsl_swap_used_pct_watch {
                push(
                    &mut a,
                    "wsl-swap",
                    "watch",
                    "memory",
                    tr!(
                        "WSL swap {}% used",
                        "Swap WSL terpakai {}%",
                        fmt_num(pct, 0)
                    ),
                    tr!(
                        "{} of {}. Linux is short on memory; Processes shows what uses it.",
                        "{} dari {}. Linux kekurangan memori; Proses menunjukkan pemakainya.",
                        fmt_bytes(sused as f64),
                        fmt_bytes(stot as f64)
                    ),
                    "/proc/meminfo",
                );
            }
        }
    }
    // Battery
    for b in st.battery.data["batteries"]
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        if let (Some(d), Some(fc)) = (ju(&b, "/design_mwh"), ju(&b, "/full_mwh")) {
            *signals += 1;
            let h = fc as f64 / d as f64 * 100.0;
            let detail = tr_n!(
                ju(&b, "/cycle_count").unwrap_or(0),
                "Full charge {} mWh of {} mWh design, {} cycle.",
                "Full charge {} mWh of {} mWh design, {} cycles.",
                "Kapasitas penuh {} mWh dari desain {} mWh, {} siklus.",
                fc,
                d,
                ju(&b, "/cycle_count").unwrap_or(0)
            );
            if h < t.battery_health_pct_critical {
                push(
                    &mut a,
                    "battery-health",
                    "critical",
                    "battery",
                    tr!("Battery health {}%", "Kesehatan baterai {}%", fmt_num(h, 1)),
                    detail,
                    st.battery.source.as_str(),
                );
            } else if h < t.battery_health_pct_watch {
                push(
                    &mut a,
                    "battery-health",
                    "watch",
                    "battery",
                    tr!("Battery health {}%", "Kesehatan baterai {}%", fmt_num(h, 1)),
                    detail,
                    st.battery.source.as_str(),
                );
            }
        }
    }
    // Battery charge (only while running on battery)
    if let Some(ch) = battery_charge(&st.battery.data) {
        *signals += 1;
        if ch.discharging {
            let level = if ch.percent < t.battery_charge_pct_critical
                || ch
                    .minutes_left
                    .is_some_and(|m| m < t.battery_minutes_left_critical)
            {
                Some("critical")
            } else if ch.percent < t.battery_charge_pct_watch {
                Some("watch")
            } else {
                None
            };
            if let Some(level) = level {
                let detail = match ch.minutes_left {
                    Some(m) => tr!(
                        "On battery, about {} min left. Plug in the charger.",
                        "Memakai baterai, sekitar {} menit lagi. Sambungkan pengisi daya.",
                        fmt_num(m, 0)
                    ),
                    None => tr!(
                        "On battery. Plug in the charger.",
                        "Memakai baterai. Sambungkan pengisi daya."
                    ),
                };
                push(
                    &mut a,
                    "battery-low",
                    level,
                    "battery",
                    tr!(
                        "Battery at {}%",
                        "Baterai tinggal {}%",
                        fmt_num(ch.percent, 0)
                    ),
                    detail,
                    if mode.windows_host() {
                        "GetSystemPowerStatus"
                    } else {
                        st.battery.source.as_str()
                    },
                );
            }
        }
    }
    // SSD
    for d in st.disk_health.data["disks"]
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        let model = js(&d, "/device/model").unwrap_or("disk").to_string();
        let h = &d["nvme_health"];
        if h["available"] == true {
            *signals += 3;
            if h["critical_warning"].as_u64().unwrap_or(0) != 0 {
                push(
                    &mut a,
                    "ssd-critical",
                    "critical",
                    "hardware",
                    tr!(
                        "{model}: SMART critical warning",
                        "{model}: critical warning SMART"
                    ),
                    format!("critical_warning = {}", h["critical_warning"]),
                    "NVMe health log",
                );
            }
            if let Some(u) = jf(h, "/percentage_used") {
                if u >= t.ssd_used_pct_watch {
                    push(
                        &mut a,
                        "ssd-wear",
                        "watch",
                        "hardware",
                        tr!("{model}: {u:.0}% worn", "{model}: aus {u:.0}%"),
                        tr!(
                            "Share of the SSD's write endurance already used.",
                            "Persentase umur tulis SSD yang sudah terpakai."
                        ),
                        "NVMe health log (Percentage Used)",
                    );
                }
            }
            if let Some(tc) = jf(h, "/temperature_c") {
                if tc >= t.ssd_temp_c_watch {
                    push(
                        &mut a,
                        "ssd-temp",
                        "watch",
                        "hardware",
                        format!("{model}: {tc:.0} °C"),
                        tr!(
                            "SSD temperature is above the threshold.",
                            "Suhu SSD di atas ambang."
                        ),
                        "NVMe health log",
                    );
                }
            }
            if h["media_errors"].as_u64().unwrap_or(0) > 0 {
                push(
                    &mut a,
                    "ssd-media",
                    "watch",
                    "hardware",
                    tr_n!(
                        h["media_errors"].as_f64().unwrap_or(0.0),
                        "{model}: {} media error",
                        "{model}: {} media errors",
                        "{model}: {} media error",
                        h["media_errors"]
                    ),
                    tr!("The SSD logged media errors.", "SSD mencatat error media."),
                    "NVMe health log",
                );
            }
        }
    }
    // CPU temperature: one alert for the hottest zone. Once open, it stays
    // until the CPU is `cpu_temp_resolve_margin_c` cooler (hysteresis).
    let temps: Vec<f64> = st
        .host_fast
        .data
        .pointer("/cpu/temps_c")
        .and_then(|v| v.as_array())
        .map(|z| z.iter().filter_map(|tz| jf(tz, "/celsius")).collect())
        .unwrap_or_default();
    *signals += temps.len();
    if let Some(c) = temps.iter().copied().reduce(f64::max) {
        let open = ex.open_alerts.iter().any(|x| x == "cpu-temp");
        if c >= cpu_temp_floor(t, open) {
            push(
                &mut a,
                "cpu-temp",
                "watch",
                "hardware",
                tr!("CPU area at {c:.0} °C", "Area CPU {c:.0} °C"),
                tr!(
                    "Hot. Laptops slow down around 95–100 °C; check that the vents are free.",
                    "Panas. Laptop melambat sekitar 95–100 °C; pastikan lubang udara tidak tertutup."
                ),
                st.host_fast
                    .data
                    .pointer("/cpu/source")
                    .and_then(|v| v.as_str())
                    .unwrap_or("temperature sensors"),
            );
        }
    }
    // Modules that failed. The first name is part of the alert id and stays fixed.
    for (key, label, m) in [
        (
            "Metrik host",
            tr!("Host metrics", "Metrik host"),
            &st.host_fast,
        ),
        (
            "Storage host",
            tr!("Host storage", "Penyimpanan host"),
            &st.host_storage,
        ),
        ("Baterai", tr!("Battery", "Baterai"), &st.battery),
        ("Docker", "Docker".to_string(), &st.docker_df),
    ] {
        if !m.ok && m.ts > 0 {
            if key == "Docker" && st.host_fast.data["docker_running"] != true {
                continue;
            }
            if in_startup_grace(st, m) {
                continue;
            }
            // Plain cause + action; the helper's own words go to Technical.
            let raw = m.reason.clone().unwrap_or_default();
            push(
                &mut a,
                &format!("module-{key}"),
                "info",
                "system",
                tr!("{label} unavailable", "{label} tidak tersedia"),
                crate::errors::explain(&raw).text(),
                &m.source,
            );
            if let Some(last) = a.last_mut() {
                last.technical = Some(raw);
            }
        }
    }
    let order = |l: &str| match l {
        "critical" => 0,
        "watch" => 1,
        _ => 2,
    };
    a.sort_by_key(|x| order(x.level));
    a
}

/// Level for a "lower is worse" metric, from the same thresholds as its alert.
fn level_below(value: Option<f64>, critical: f64, watch: f64) -> &'static str {
    match value {
        Some(v) if v < critical => "critical",
        Some(v) if v < watch => "watch",
        Some(_) => "healthy",
        None => "n/a",
    }
}

fn bar(
    key: &str,
    label: &str,
    value: Option<f64>,
    target: f64,
    level: &'static str,
    value_label: String,
) -> Value {
    let score = value.map(|v| (v / target * 100.0).min(100.0));
    let target_label = tr!("aim for {}%+", "target {}%+", fmt_num(target, 0));
    json!({"key": key, "label": label, "value": value, "value_label": value_label, "target": target, "target_label": target_label, "score": score, "level": level})
}

/// Health bars. Each bar's level comes from the alert thresholds of the same
/// metric, so the bar and its alert never disagree; the target is only a marker.
fn health(st: &State, cfg: &Config, storage: &Value, memory: &Value) -> Vec<Value> {
    let tg = &cfg.targets;
    let th = &cfg.thresholds;
    let na = || tr!("n/a", "t/a");
    let c_pct = match (ju(storage, "/c/free"), ju(storage, "/c/total")) {
        (Some(f), Some(t)) if t > 0 => Some(f as f64 / t as f64 * 100.0),
        _ => None,
    };
    let m_pct = match (ju(memory, "/host/available"), ju(memory, "/host/total")) {
        (Some(a), Some(t)) if t > 0 => Some(a as f64 / t as f64 * 100.0),
        _ => None,
    };
    let b = st
        .battery
        .data
        .pointer("/batteries/0")
        .cloned()
        .unwrap_or(Value::Null);
    let b_pct = match (ju(&b, "/full_mwh"), ju(&b, "/design_mwh")) {
        (Some(f), Some(d)) if d > 0 => Some(f as f64 / d as f64 * 100.0),
        _ => None,
    };
    let mut v = vec![
        bar(
            "storage",
            &tr!("Storage", "Penyimpanan"),
            c_pct,
            tg.storage_free_pct,
            level_below(c_pct, th.disk_free_pct_critical, th.disk_free_pct_watch),
            c_pct
                .map(|p| tr!("{}% free", "{}% bebas", fmt_num(p, 1)))
                .unwrap_or_else(na),
        ),
        bar(
            "memory",
            &tr!("Memory", "Memori"),
            m_pct,
            tg.memory_available_pct,
            level_below(
                m_pct,
                th.mem_available_pct_critical,
                th.mem_available_pct_watch,
            ),
            m_pct
                .map(|p| tr!("{}% free", "{}% bebas", fmt_num(p, 1)))
                .unwrap_or_else(na),
        ),
    ];
    if st.battery.data["present"] != false {
        v.push(bar(
            "battery",
            &tr!("Battery", "Baterai"),
            b_pct,
            tg.battery_health_pct,
            level_below(
                b_pct,
                th.battery_health_pct_critical,
                th.battery_health_pct_watch,
            ),
            b_pct
                .map(|p| tr!("{}% healthy", "{}% sehat", fmt_num(p, 1)))
                .unwrap_or_else(na),
        ));
    }
    v
}

/// Words for an alert that cleared, for the "Resolved: …" event.
pub fn resolved_subject(id: &str) -> String {
    if let Some(v) = id.strip_prefix("disk-free-") {
        let name = if v.len() == 1 {
            format!("{v}:")
        } else {
            v.to_string()
        };
        return tr!(
            "free space on {name} back above its threshold",
            "ruang bebas {name} kembali di atas ambang"
        );
    }
    if let Some(n) = id.strip_prefix("reclaim-") {
        return tr!(
            "space to free in WSL {n} back under its threshold",
            "ruang yang bisa dibebaskan di WSL {n} kembali di bawah ambang"
        );
    }
    if let Some(n) = id.strip_prefix("virtual-headroom-") {
        return tr!(
            "WSL {n} can no longer outgrow the free space",
            "WSL {n} tidak lagi bisa melebihi ruang bebas"
        );
    }
    if let Some(m) = id.strip_prefix("module-") {
        // The id keeps the module's first (fixed) name; say it in the current language.
        let m = match m {
            "Metrik host" | "Metrik Windows" => tr!("Host metrics", "Metrik host"),
            "Storage host" => tr!("Host storage", "Penyimpanan host"),
            "Baterai" => tr!("Battery", "Baterai"),
            "Docker" => "Docker".to_string(),
            _ => tr!("A data source", "Sumber data"),
        };
        return tr!("{m} available again", "{m} tersedia lagi");
    }
    match id {
        "disk-full-soon" => tr!(
            "the disk is no longer projected to fill soon",
            "disk tidak lagi diperkirakan cepat penuh"
        ),
        "stale-swap" => tr!(
            "no unused swap files left",
            "tidak ada lagi file swap tak terpakai"
        ),
        "docker-reclaim" => tr!(
            "Docker space to free back under its threshold",
            "ruang Docker yang bisa dibebaskan kembali di bawah ambang"
        ),
        "mem-low" => tr!(
            "available memory back above its threshold",
            "memori tersedia kembali di atas ambang"
        ),
        "commit-high" => tr!(
            "commit charge back under its threshold",
            "commit kembali di bawah ambang"
        ),
        "vm-cache" => tr!(
            "WSL cache back under threshold",
            "cache WSL kembali di bawah ambang"
        ),
        "wsl-swap" => tr!(
            "WSL swap use back under its threshold",
            "pemakaian swap WSL kembali di bawah ambang"
        ),
        "battery-low" => tr!(
            "battery charging or above its threshold",
            "baterai sedang diisi atau di atas ambang"
        ),
        "battery-health" => tr!(
            "battery health back above its threshold",
            "kesehatan baterai kembali di atas ambang"
        ),
        "ssd-critical" => tr!("SSD warning cleared", "peringatan SSD hilang"),
        "ssd-wear" => tr!(
            "SSD wear back under its threshold",
            "keausan SSD kembali di bawah ambang"
        ),
        "ssd-temp" => tr!("SSD temperature back to normal", "suhu SSD kembali normal"),
        "ssd-media" => tr!("no SSD media errors", "tidak ada error media SSD"),
        "cpu-temp" => tr!("temperature back to normal", "suhu kembali normal"),
        _ => tr!("the alert cleared", "sinyal sudah hilang"),
    }
}

/// The one thing to do first for an alert, in plain words.
pub fn next_step(a: &Alert, storage: &Value, memory: &Value, cfg: &Config) -> String {
    let sys = disk_ref(storage["system_volume_name"].as_str().unwrap_or("C:"));
    if let Some(name) = a.id.strip_prefix("reclaim-") {
        let r = storage["distros"]
            .as_array()
            .and_then(|ds| ds.iter().find(|d| d["name"] == name))
            .and_then(|d| ju(d, "/reclaimable_bytes"))
            .unwrap_or(0);
        return tr!(
            "Do first: shrink {name}'s disk file (Suggested fixes). It gives about {} back to {sys} and stops WSL for 10–30 min.",
            "Lakukan dulu: perkecil file disk {name} (Saran perbaikan). Sekitar {} kembali ke {sys}, dan WSL berhenti 10–30 menit.",
            fmt_bytes(r as f64)
        );
    }
    if a.id.starts_with("virtual-headroom-") {
        return tr!(
            "Do first: keep at least {}% of {sys} free; Storage shows what fills it.",
            "Lakukan dulu: sisakan minimal {}% {sys} kosong; Penyimpanan menunjukkan isinya.",
            fmt_num(cfg.targets.storage_free_pct, 0)
        );
    }
    if a.id.starts_with("disk-free-") || a.id == "disk-full-soon" {
        return tr!(
            "Do first: free space on {sys}; Storage shows what fills it and Suggested fixes what can go.",
            "Lakukan dulu: kosongkan ruang di {sys}; Penyimpanan menunjukkan isinya dan Saran perbaikan apa yang bisa dihapus."
        );
    }
    match a.id.as_str() {
        "mem-low" | "commit-high" => tr!(
            "Do first: close apps you are not using; Memory lists the biggest.",
            "Lakukan dulu: tutup aplikasi yang tidak dipakai; Memori menampilkan yang terbesar."
        ),
        "vm-cache" => tr!(
            "Do first: return idle WSL memory to Windows (Suggested fixes). About {} comes back.",
            "Lakukan dulu: kembalikan memori WSL yang menganggur ke Windows (Saran perbaikan). Sekitar {} kembali.",
            fmt_bytes(ju(memory, "/derived/vm_cache_held").unwrap_or(0) as f64)
        ),
        "wsl-swap" => tr!(
            "Do first: close heavy programs inside WSL; Processes lists them.",
            "Lakukan dulu: tutup program berat di dalam WSL; Proses menampilkannya."
        ),
        "battery-low" => tr!("Do first: plug in the charger.", "Lakukan dulu: sambungkan pengisi daya."),
        "battery-health" => tr!(
            "The battery holds less charge than it used to; plan a replacement.",
            "Baterai menyimpan daya lebih sedikit dari dulu; rencanakan penggantian."
        ),
        "ssd-critical" | "ssd-media" | "ssd-wear" => tr!(
            "Do first: back up your files; the SSD reports a problem (Hardware).",
            "Lakukan dulu: cadangkan file Anda; SSD melaporkan masalah (Perangkat keras)."
        ),
        "ssd-temp" | "cpu-temp" => tr!(
            "Do first: let the machine cool down and keep the vents free.",
            "Lakukan dulu: biarkan mesin mendingin dan jangan tutup lubang udaranya."
        ),
        "stale-swap" | "docker-reclaim" => tr!(
            "When you have time: see Suggested fixes; it frees space with one review.",
            "Bila sempat: lihat Saran perbaikan; ruang bisa dibebaskan dengan satu tinjauan."
        ),
        _ => tr!(
            "One data source is unavailable; the Log says why.",
            "Satu sumber data tidak tersedia; Catatan menjelaskan sebabnya."
        ),
    }
}

fn briefing(
    storage: &Value,
    memory: &Value,
    alerts: &[Alert],
    signals: usize,
    cfg: &Config,
    mode: Mode,
) -> Value {
    let mut lines = Vec::new();
    let sys_raw = storage["system_volume_name"].as_str().unwrap_or("C:");
    let sys = disk_ref(sys_raw);
    let sys_title = disk_title(sys_raw);
    if let (Some(free), Some(total)) = (ju(storage, "/c/free"), ju(storage, "/c/total")) {
        let pct = free as f64 / total as f64 * 100.0;
        let mut s = tr!(
            "{sys_title} has {} free ({}%).",
            "{sys_title} masih bebas {} ({}%).",
            fmt_bytes(free as f64),
            fmt_num(pct, 1)
        );
        let best = storage["distros"].as_array().and_then(|ds| {
            ds.iter()
                .filter(|d| d["name"] != "docker-desktop")
                .max_by_key(|d| ju(d, "/reclaimable_bytes").unwrap_or(0))
                .cloned()
        });
        if let Some(d) = best {
            if let (Some(h), Some(u), Some(r)) = (
                ju(&d, "/host_bytes"),
                ju(&d, "/used_bytes"),
                ju(&d, "/reclaimable_bytes"),
            ) {
                s.push_str(&tr!(
                    " {}'s disk file takes {} on {sys}, but only {} is real data; shrinking it can give about {} back.",
                    " File disk {} memakan {} di {sys}, tetapi data nyatanya hanya {}; memperkecilnya bisa mengembalikan sekitar {}.",
                    d["name"].as_str().unwrap_or(""),
                    fmt_bytes(h as f64),
                    fmt_bytes(u as f64),
                    fmt_bytes(r as f64)
                ));
            }
        }
        lines.push(s);
    }
    let host = mode.host_label();
    if let (Some(vm), Some(used)) = (
        ju(memory, "/derived/vm_claimed"),
        ju(memory, "/derived/wsl_real_used"),
    ) {
        let cache = vm.saturating_sub(used);
        let avail = ju(memory, "/host/available").unwrap_or(0);
        lines.push(tr!(
            "WSL uses {} of RAM, {} of it cache it does not need. {host} has {} free.",
            "WSL memakai {} RAM, {} di antaranya cache yang tidak dibutuhkan. {host} masih bebas {}.",
            fmt_bytes(vm as f64),
            fmt_bytes(cache as f64),
            fmt_bytes(avail as f64)
        ));
    } else if let (Some(used), Some(total)) =
        (ju(memory, "/host/in_use"), ju(memory, "/host/total"))
    {
        lines.push(tr!(
            "Memory: {} in use of {}; {} free.",
            "Memori: terpakai {} dari {}; bebas {}.",
            fmt_bytes(used as f64),
            fmt_bytes(total as f64),
            fmt_bytes(ju(memory, "/host/available").unwrap_or(0) as f64)
        ));
    }
    let urgent = alerts
        .iter()
        .find(|a| a.level == "critical" || a.level == "watch");
    let next = match (urgent, alerts.first()) {
        (Some(a), _) => Some((a, next_step(a, storage, memory, cfg))),
        (None, Some(a)) => Some((
            a,
            tr!(
                "Nothing urgent. When you have time: {}",
                "Tidak ada yang mendesak. Bila sempat: {}",
                lower_first(&next_step(a, storage, memory, cfg))
            ),
        )),
        _ => None,
    };
    match &next {
        Some((_, text)) => lines.push(text.clone()),
        None => lines.push(tr!(
            "Nothing needs action today.",
            "Tidak ada yang perlu ditindak hari ini."
        )),
    }
    let ts = now_ms();
    json!({
        "lines": lines, "ts": ts, "time": local_hhmm(ts), "signals": signals,
        "next": next.map(|(a, text)| json!({"text": text, "alert": a.id, "module": a.module, "level": a.level})),
    })
}

/// "Do first: x" → "do first: x" when it follows other words.
fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().chain(c).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Module;

    #[test]
    fn wsl_installed_follows_distros_and_vm() {
        let mut st = State::default();
        assert!(
            wsl_installed(&st, Mode::Windows),
            "unknown before the first read"
        );
        assert!(wsl_installed(&st, Mode::Wsl));
        assert!(!wsl_installed(&st, Mode::Linux));
        st.host_storage = Module::ok(json!({"distros": {"items": []}}), "test");
        st.host_fast = Module::ok(json!({"vmmem": {"present": false, "ws": 0u64}}), "test");
        assert!(!wsl_installed(&st, Mode::Windows), "no distro, no VM");
        st.host_fast = Module::ok(json!({"vmmem": {"present": true, "ws": 1u64}}), "test");
        assert!(wsl_installed(&st, Mode::Windows), "VM running");
        st.host_fast = Module::ok(json!({}), "test");
        st.host_storage = Module::ok(json!({"distros": {"items": [{"name": "Ubuntu"}]}}), "test");
        assert!(wsl_installed(&st, Mode::Windows), "distro registered");
    }

    fn sample_state() -> State {
        let mut st = State {
            distro_name: Some("Ubuntu".into()),
            ..Default::default()
        };
        st.host_storage = Module::ok(
            json!({
                "volumes": [{"letter": "C", "kind": "fixed", "total": 500u64 * 1073741824, "free": 4u64 * 1073741824, "used": 496u64 * 1073741824}],
                "distros": {"items": [{"name": "Ubuntu", "is_default": true, "vhd": {"path": "C:\\WSL\\Ubuntu\\ext4.vhdx", "host_bytes": 214u64 * 1073741824, "virtual_bytes": 1099511627776u64}}]},
                "docker_disks": [], "swap_files": [{"bytes": 3u64 * 1073741824, "in_use": false}], "system_files": [],
                "recycle_bin": {"bytes": 0}, "wslconfig": {"content": "[wsl2]\nmaxCrashDumpCount=1\n"}
            }),
            "test",
        );
        st.root_fs = Module::ok(
            json!({"used": 173u64 * 1073741824, "device_bytes": 1099511627776u64, "device": "sdd"}),
            "test",
        );
        st.distros = Module::ok(
            json!({"items": [{"name": "Ubuntu", "state": "Running"}]}),
            "test",
        );
        st.host_fast = Module::ok(
            json!({"memory": {"total": 32u64 * 1073741824, "available": 10u64 * 1073741824, "in_use": 22u64 * 1073741824}, "vmmem": {"ws": 13u64 * 1073741824}}),
            "test",
        );
        st.linux_mem = Module::ok(
            json!({"used": 8u64 * 1073741824, "total": 15u64 * 1073741824, "swap_total": 0, "swap_used": 0}),
            "test",
        );
        st
    }

    #[test]
    fn cpu_temp_has_a_hysteresis_band() {
        let mut st = sample_state();
        let mut cfg = Config::default();
        cfg.thresholds.cpu_temp_c_watch = 90.0;
        cfg.thresholds.cpu_temp_resolve_margin_c = 5.0;
        let temp = |st: &mut State, c: f64| {
            st.host_fast.data["cpu"] =
                json!({"temps_c": [{"zone": "a", "celsius": 60.0}, {"zone": "b", "celsius": c}]});
        };
        let raised = |st: &State, open: bool| {
            let ex = Extras {
                open_alerts: if open {
                    vec!["cpu-temp".into()]
                } else {
                    vec![]
                },
                ..Extras::default()
            };
            analyze(st, &cfg, &ex, crate::platform::Mode::Wsl)
                .alerts
                .iter()
                .filter(|a| a.id == "cpu-temp")
                .count()
        };
        temp(&mut st, 91.0);
        assert_eq!(raised(&st, false), 1, "one alert for the hottest zone");
        temp(&mut st, 88.0);
        assert_eq!(
            raised(&st, false),
            0,
            "not open: 88 °C is under the threshold"
        );
        assert_eq!(raised(&st, true), 1, "open: stays inside the 5 °C band");
        temp(&mut st, 84.9);
        assert_eq!(raised(&st, true), 0, "below threshold − margin: clear");
        assert_eq!(hold_ms("cpu-temp", &cfg), 600_000);
        assert_eq!(hold_ms("mem-low", &cfg), 600_000);
        assert_eq!(hold_ms("disk-free-C", &cfg), 0);
    }

    #[test]
    fn oscillating_cpu_temp_raises_once_and_resolves_once() {
        // Readings swing around the 91 °C threshold every minute. With the
        // 5 °C band and the 10 min hold the Log gets one raise and one resolve.
        let db = crate::db::Db::memory();
        let mut st = sample_state();
        let mut cfg = Config::default();
        cfg.thresholds.cpu_temp_c_watch = 91.0;
        cfg.thresholds.cpu_temp_resolve_margin_c = 5.0;
        cfg.thresholds.alert_resolve_minutes = 10.0;
        let mut counts = (0usize, 0usize);
        let minute = |counts: &mut (usize, usize), st: &mut State, m: u64, c: f64| {
            st.host_fast.data["cpu"] = json!({"temps_c": [{"zone": "a", "celsius": c}]});
            let ex = Extras {
                open_alerts: db.open_alerts(),
                ..Extras::default()
            };
            let cur: Vec<(String, String)> = analyze(st, &cfg, &ex, crate::platform::Mode::Wsl)
                .alerts
                .iter()
                .filter(|a| a.id == "cpu-temp")
                .map(|a| (a.id.clone(), a.level.to_string()))
                .collect();
            let (new, gone) = db
                .sync_alerts_at(1_000_000 + m * 60_000, &cur, |id| hold_ms(id, &cfg))
                .unwrap();
            counts.0 += new.len();
            counts.1 += gone.len();
        };
        let swing = [89.0, 91.0, 88.0, 92.0, 87.0, 91.0, 86.5, 93.0, 90.0, 89.0];
        for (m, c) in swing.iter().cycle().take(40).enumerate() {
            minute(&mut counts, &mut st, m as u64, *c);
        }
        // A short dip below the band, then hot again inside the hold window.
        for m in 40..43 {
            minute(&mut counts, &mut st, m, 84.0);
        }
        minute(&mut counts, &mut st, 43, 91.0);
        assert_eq!(counts, (1, 0), "flapping readings: one open alert");
        // Cool for good: resolves once, only after 10 minutes below 86 °C.
        for m in 44..53 {
            minute(&mut counts, &mut st, m, 80.0);
        }
        assert_eq!(counts.1, 0, "still inside the 10 min hold");
        for m in 53..70 {
            minute(&mut counts, &mut st, m, 80.0);
        }
        assert_eq!(counts, (1, 1));
    }

    #[test]
    fn no_module_unavailable_alert_during_startup_grace() {
        let mut st = sample_state();
        let cfg = Config::default();
        let failing = |prev: &crate::state::Module| {
            crate::state::Module::failed(prev, "helper starting".into(), "helper")
        };
        let module_alerts = |st: &State| {
            analyze(st, &cfg, &Extras::default(), crate::platform::Mode::Wsl)
                .alerts
                .iter()
                .filter(|a| a.id.starts_with("module-"))
                .count()
        };
        // Just started, the helper has not answered once yet: no alert.
        st.started_ms = now_ms();
        st.battery = failing(&crate::state::Module::default());
        assert_eq!(module_alerts(&st), 0, "before the first reading");
        // It worked once and then failed: a real outage, reported at once.
        st.battery = failing(&crate::state::Module::ok(json!({}), "helper"));
        assert_eq!(module_alerts(&st), 1, "failed after a good reading");
        // Still failing after the grace window: reported.
        st.started_ms = now_ms() - STARTUP_GRACE_MS - 1;
        st.battery = failing(&crate::state::Module::default());
        assert_eq!(module_alerts(&st), 1, "after the grace window");
    }

    #[test]
    fn stale_scan_reports_how_far_the_volume_moved() {
        let mut st = sample_state();
        let cfg = Config::default();
        // Scanned when C: had 4 GiB free; it has 4 GiB now: not stale.
        st.scan_windows = crate::state::Module::ok(
            json!({"categories": [], "top_folders": [], "at_scan": {"key": "sys.free", "value": 4.0 * GIB}}),
            "scan",
        );
        let drift = |st: &State| {
            analyze(st, &cfg, &Extras::default(), crate::platform::Mode::Wsl).storage
                ["scan_windows"]["drift_bytes"]
                .as_f64()
        };
        assert_eq!(drift(&st), None);
        // 79 GiB free at scan time, 4 GiB now: 75 GiB less free since the scan.
        st.scan_windows.data["at_scan"]["value"] = json!(79.0 * GIB);
        assert_eq!(drift(&st).map(|d| (d / GIB).round()), Some(-75.0));
        // Small moves stay quiet; scans without a reference value too.
        assert_eq!(
            scan_drift(&json!({"at_scan": {"value": 0.0}}), Some(4.0 * GIB)),
            None
        );
        assert_eq!(scan_drift(&json!({}), Some(100.0 * GIB)), None);
        // Inside WSL the Unix scan follows the current distro's real data.
        let storage = analyze(&st, &cfg, &Extras::default(), crate::platform::Mode::Wsl).storage;
        assert_eq!(
            scan_ref_key("unix", crate::platform::Mode::Wsl, Some("Ubuntu")).as_deref(),
            Some("distro.Ubuntu.used")
        );
        assert_eq!(
            scan_ref("windows", &storage, crate::platform::Mode::Wsl)
                .map(|r| r.0)
                .as_deref(),
            Some("sys.free")
        );
    }

    #[test]
    fn reclaimable_and_critical_disk() {
        crate::i18n::set("id");
        let st = sample_state();
        let cfg = Config::default();
        let a = analyze(&st, &cfg, &Extras::default(), crate::platform::Mode::Wsl);
        let d = &a.storage["distros"][0];
        assert_eq!(ju(d, "/reclaimable_bytes"), Some(41 * 1073741824));
        assert_eq!(a.alerts[0].level, "critical");
        assert!(a
            .alerts
            .iter()
            .any(|x| x.id == "reclaim-Ubuntu" && x.level == "watch"));
        assert!(a.alerts.iter().any(|x| x.id == "virtual-headroom-Ubuntu"));
        assert!(a.alerts.iter().any(|x| x.id == "stale-swap"));
        assert!(
            a.alerts.iter().any(|x| x.id == "vm-cache"),
            "13 GiB vmmem vs 8 GiB used, no autoMemoryReclaim"
        );
        assert!(a.briefing["lines"][0]
            .as_str()
            .unwrap()
            .contains("mengembalikan sekitar 41,0 GiB"));
    }

    #[test]
    fn english_briefing_and_alerts() {
        crate::i18n::set("en");
        let a = analyze(
            &sample_state(),
            &Config::default(),
            &Extras::default(),
            crate::platform::Mode::Wsl,
        );
        let first = a.briefing["lines"][0].as_str().unwrap();
        assert!(first.starts_with("Disk C: has 4.0 GiB free"), "{first}");
        assert!(first.contains("give about 41.0 GiB back"), "{first}");
        assert!(a
            .alerts
            .iter()
            .any(|x| x.id == "disk-free-C" && x.title == "Disk C: is almost full"));
        assert_eq!(a.health[0]["value_label"], "0.8% free");
    }

    #[test]
    fn briefing_says_what_to_do_first() {
        crate::i18n::set("en");
        let a = analyze(
            &sample_state(),
            &Config::default(),
            &Extras::default(),
            crate::platform::Mode::Wsl,
        );
        // The worst alert is the critical disk: the last line says what to do about it.
        assert_eq!(a.alerts[0].id, "disk-free-C");
        let last = a.briefing["lines"][2].as_str().unwrap();
        assert!(last.starts_with("Do first: free space on C:"), "{last}");
        assert_eq!(a.briefing["next"]["alert"], "disk-free-C");
        assert_eq!(a.briefing["next"]["module"], "storage");
        // Each alert has its own step; the reclaim one names the distro and the size.
        let r = a.alerts.iter().find(|x| x.id == "reclaim-Ubuntu").unwrap();
        let step = next_step(r, &a.storage, &a.memory, &Config::default());
        assert!(
            step.contains("shrink Ubuntu's disk file") && step.contains("41.0 GiB"),
            "{step}"
        );
        crate::i18n::set("id");
        let a = analyze(
            &sample_state(),
            &Config::default(),
            &Extras::default(),
            crate::platform::Mode::Wsl,
        );
        assert!(a.briefing["lines"][2]
            .as_str()
            .unwrap()
            .starts_with("Lakukan dulu: kosongkan ruang di C:"));
        crate::i18n::set("en");
    }

    #[test]
    fn briefing_without_alerts() {
        crate::i18n::set("en");
        let a = analyze(
            &State::default(),
            &Config::default(),
            &Extras::default(),
            crate::platform::Mode::Linux,
        );
        assert_eq!(a.briefing["lines"][0], "Nothing needs action today.");
        assert!(a.briefing["next"].is_null());
    }

    #[test]
    fn scan_categories_are_keys_with_labels() {
        assert_eq!(
            scan_category_key("Sistem (pagefile/hiberfil)"),
            "system_files"
        );
        assert_eq!(scan_category_key("Lainnya"), "other");
        assert_eq!(scan_category_key("users"), "users");
        let st = State {
            scan_windows: crate::state::Module::ok(
                json!({"categories": [{"name": "Lainnya", "bytes": 5}, {"key": "windows", "name": "Windows", "bytes": 9}]}),
                "test",
            ),
            ..Default::default()
        };
        crate::i18n::set("en");
        let v = scan_windows_json(&st);
        assert_eq!(v["data"]["categories"][0]["key"], "other");
        assert_eq!(v["data"]["categories"][0]["label"], "Other");
        assert_eq!(v["data"]["categories"][1]["label"], "Windows folder");
        crate::i18n::set("id");
        let v = scan_windows_json(&st);
        assert_eq!(v["data"]["categories"][0]["label"], "Lainnya");
        assert_eq!(v["data"]["categories"][1]["label"], "Folder Windows");
        crate::i18n::set("en");
    }

    #[test]
    fn autoreclaim_set_silences_vm_cache() {
        let mut st = sample_state();
        st.host_storage.data["wslconfig"]["content"] =
            json!("[wsl2]\nautoMemoryReclaim=dropCache\n");
        let a = analyze(
            &st,
            &Config::default(),
            &Extras::default(),
            crate::platform::Mode::Wsl,
        );
        assert!(!a.alerts.iter().any(|x| x.id == "vm-cache"));
    }

    #[test]
    fn wslconfig_and_sizes() {
        let p = parse_wslconfig("[wsl2]\nmemory=8GB # comment\n[experimental]\nsparseVhd=true\n");
        assert_eq!(p["memory"], "8GB");
        assert_eq!(p["sparseVhd__section"], "experimental");
        assert_eq!(parse_wsl_size("8GB"), Some(8 * 1073741824));
        assert_eq!(parse_wsl_size("512MB"), Some(512 * 1048576));
    }

    fn battery_state(percent: u64, discharging: bool, rate_mw: i64, cap_mwh: u64) -> State {
        let battery = Module::ok(
            json!({"present": true, "percent": percent, "ac_online": !discharging,
                "batteries": [{"design_mwh": 50000, "full_mwh": 45000,
                    "status": {"charging": false, "discharging": discharging, "rate_mw": rate_mw, "capacity_mwh": cap_mwh}}]}),
            "test",
        );
        State {
            battery,
            ..Default::default()
        }
    }

    fn battery_low(st: &State) -> Option<&'static str> {
        let a = analyze(
            st,
            &Config::default(),
            &Extras::default(),
            crate::platform::Mode::Linux,
        );
        a.alerts
            .iter()
            .find(|x| x.id == "battery-low")
            .map(|x| x.level)
    }

    #[test]
    fn battery_charge_alerts() {
        crate::i18n::set("en");
        // 7 % while discharging: critical.
        assert_eq!(
            battery_low(&battery_state(7, true, -20000, 3500)),
            Some("critical")
        );
        // 12 % with ~60 min left: watch.
        assert_eq!(
            battery_low(&battery_state(12, true, -6000, 6000)),
            Some("watch")
        );
        // 40 % but only ~5 min left at a high drain: critical.
        assert_eq!(
            battery_low(&battery_state(40, true, -240000, 20000)),
            Some("critical")
        );
        // Low but charging / on AC: no alert.
        assert_eq!(battery_low(&battery_state(7, false, 15000, 3500)), None);
        // Plenty left: no alert.
        assert_eq!(battery_low(&battery_state(80, true, -8000, 40000)), None);
        let ch = battery_charge(&battery_state(12, true, -6000, 6000).battery.data).unwrap();
        assert_eq!(ch.minutes_left, Some(60.0));
    }

    #[test]
    fn health_levels_match_alert_levels() {
        // 12 % available memory: mem-low is "watch", so the bar must be "watch" too
        // (it used to be "critical" because it scored against the 25 % target).
        let mut st = sample_state();
        st.host_fast.data["memory"]["available"] = json!(32u64 * 1073741824 * 12 / 100);
        let a = analyze(
            &st,
            &Config::default(),
            &Extras::default(),
            crate::platform::Mode::Wsl,
        );
        let alert = a.alerts.iter().find(|x| x.id == "mem-low").unwrap();
        let bar = a.health.iter().find(|h| h["key"] == "memory").unwrap();
        assert_eq!(alert.level, "watch");
        assert_eq!(bar["level"], "watch");
        let disk = a.health.iter().find(|h| h["key"] == "storage").unwrap();
        assert_eq!(disk["level"], "critical", "0.8 % free < 5 %");
    }

    #[test]
    fn resolved_text_is_readable() {
        crate::i18n::set("en");
        assert_eq!(
            resolved_subject("vm-cache"),
            "WSL cache back under threshold"
        );
        assert_eq!(
            resolved_subject("disk-free-C"),
            "free space on C: back above its threshold"
        );
        crate::i18n::set("id");
        assert_eq!(
            resolved_subject("vm-cache"),
            "cache WSL kembali di bawah ambang"
        );
        assert_eq!(
            resolved_subject("something-new"),
            "sinyal sudah hilang",
            "unknown ids are not shown raw"
        );
        assert_eq!(resolved_subject("module-Baterai"), "Baterai tersedia lagi");
        crate::i18n::set("en");
    }

    #[test]
    fn missing_sources_do_not_panic() {
        let a = analyze(
            &State::default(),
            &Config::default(),
            &Extras::default(),
            crate::platform::Mode::Wsl,
        );
        assert!(a.alerts.is_empty());
        assert_eq!(a.health.len(), 3);
    }
}
