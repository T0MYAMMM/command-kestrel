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
    let briefing = briefing(&storage, &memory, &alerts, signals);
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
                state_row
                    .and_then(|s| s["df_error"].as_str())
                    .map(String::from),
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
                json!({"key": "swap", "label": "swap.vhdx WSL", "bytes": swap_sum, "kind": "wsl"}),
            );
        }
        let sys_files = if mode.windows_host() {
            pagefile + hiberfil + swapfile
        } else {
            sys.iter().filter_map(|s| ju(s, "/bytes")).sum()
        };
        if sys_files > 0 {
            let label = if mode.windows_host() {
                "pagefile/hiberfil/swapfile".to_string()
            } else {
                tr!("swap / sleep image", "swap / image sleep")
            };
            v.push(json!({"key": "system", "label": label, "bytes": sys_files, "kind": "system"}));
        }
        if recycle > 0 {
            v.push(json!({"key": "recycle", "label": "Recycle Bin", "bytes": recycle, "kind": "system"}));
        }
        let known: u64 = v.iter().filter_map(|x| ju(x, "/bytes")).sum();
        v.push(json!({"key": "windows", "label": tr!("{}, apps & user files", "{}, aplikasi & file pengguna", mode.host_label()), "bytes": c_used.saturating_sub(known), "kind": "windows"}));
        v
    };
    json!({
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
    })
}

/// Windows folder scan envelope; the note is set here so it follows the
/// current language (the scan itself runs in the helper and is stored).
fn scan_windows_json(st: &State) -> Value {
    let mut v = st.scan_windows.json();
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
    });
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
    let sys_name = storage["system_volume_name"]
        .as_str()
        .unwrap_or("C:")
        .to_string();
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
        let vname = volume_name(&v);
        let detail = tr!(
            "{} free of {} ({}%).",
            "Bebas {} dari {} ({}%).",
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
                tr!("Disk {vname} is almost full", "Disk {vname} hampir penuh"),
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
                    "Disk {vname} has {}% left",
                    "Disk {vname} tersisa {}%",
                    fmt_num(pct, 0)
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
                tr!(
                    "{sys_name} full in ±{} days",
                    "{sys_name} penuh dalam ±{} hari",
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
                tr!(
                    "{sys_name} full in ±{} days",
                    "{sys_name} penuh dalam ±{} hari",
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
                "{} on host, {} really used. Compacting the VHDX returns the rest to C:.",
                "{} di host, {} terpakai nyata. Compact VHDX mengembalikannya ke C:.",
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
                        "{name}: {} can be reclaimed",
                        "{name}: {} bisa direklamasi",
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
                        "{name}: {} can be reclaimed",
                        "{name}: {} bisa direklamasi",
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
                        "{name} thinks it still has {} free",
                        "{name} mengira masih ada {} bebas",
                        fmt_bytes(headroom as f64)
                    ),
                    tr!(
                        "Virtual limit {} exceeds the space left on C: ({}). When C: is full, writes in WSL can fail.",
                        "Batas virtual {} melebihi sisa ruang C: ({}). Bila C: penuh, tulisan di WSL bisa gagal.",
                        fmt_bytes(virt as f64),
                        fmt_bytes(free as f64)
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
                "Old swap.vhdx {}",
                "swap.vhdx lama {}",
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
                    "According to docker system df (unused images/containers/volumes/build cache).",
                    "Menurut docker system df (images/containers/volumes/build cache tak terpakai)."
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
            "{} available of {}.",
            "Tersedia {} dari {}.",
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
                    "{host} memory down to {}%",
                    "Memory {host} tinggal {}%",
                    fmt_num(pct, 0)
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
                    "{host} memory down to {}%",
                    "Memory {host} tinggal {}%",
                    fmt_num(pct, 0)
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
                    "Commit at {}% of the limit",
                    "Commit {}% dari batas",
                    fmt_num(pct, 0)
                ),
                tr!(
                    "{} of {}.",
                    "{} dari {}.",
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
                    "WSL holds {} that is only cache",
                    "WSL menahan {} yang hanya cache",
                    fmt_bytes(held as f64)
                ),
                tr!(
                    "vmmemWSL is larger than real usage inside the VM; autoMemoryReclaim is not set in .wslconfig.",
                    "vmmemWSL lebih besar dari pemakaian nyata di dalam VM; autoMemoryReclaim belum diatur di .wslconfig."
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
                        "{} of {}.",
                        "{} dari {}.",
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
            let detail = tr!(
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
                    tr!("Battery health {}%", "Kesehatan baterai {}%", fmt_num(h, 0)),
                    detail,
                    st.battery.source.as_str(),
                );
            } else if h < t.battery_health_pct_watch {
                push(
                    &mut a,
                    "battery-health",
                    "watch",
                    "battery",
                    tr!("Battery health {}%", "Kesehatan baterai {}%", fmt_num(h, 0)),
                    detail,
                    st.battery.source.as_str(),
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
                    tr!(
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
    for tz in st
        .host_fast
        .data
        .pointer("/cpu/temps_c")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
    {
        if let Some(c) = jf(&tz, "/celsius") {
            *signals += 1;
            if c >= t.cpu_temp_c_watch {
                push(
                    &mut a,
                    "cpu-temp",
                    "watch",
                    "hardware",
                    tr!("Temperature {c:.0} °C", "Suhu {c:.0} °C"),
                    tr!(
                        "Thermal zone {}.",
                        "Zona termal {}.",
                        tz["zone"].as_str().unwrap_or("")
                    ),
                    st.host_fast
                        .data
                        .pointer("/cpu/source")
                        .and_then(|v| v.as_str())
                        .unwrap_or("temperature sensors"),
                );
            }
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
            tr!("Host storage", "Storage host"),
            &st.host_storage,
        ),
        ("Baterai", tr!("Battery", "Baterai"), &st.battery),
        ("Docker", "Docker".to_string(), &st.docker_df),
    ] {
        if !m.ok && m.ts > 0 {
            if key == "Docker" && st.host_fast.data["docker_running"] != true {
                continue;
            }
            push(
                &mut a,
                &format!("module-{key}"),
                "info",
                "system",
                tr!("{label} unavailable", "{label} tidak tersedia"),
                m.reason.clone().unwrap_or_default(),
                &m.source,
            );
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

fn bar(
    key: &str,
    label: &str,
    value: Option<f64>,
    target: f64,
    value_label: String,
    target_label: String,
    invert_good: bool,
) -> Value {
    let score = value.map(|v| {
        if invert_good {
            (target / v.max(0.01) * 100.0).min(100.0)
        } else {
            (v / target * 100.0).min(100.0)
        }
    });
    let level = match score {
        Some(s) if s >= 100.0 => "healthy",
        Some(s) if s >= 60.0 => "watch",
        Some(_) => "critical",
        None => "n/a",
    };
    json!({"key": key, "label": label, "value": value, "value_label": value_label, "target": target, "target_label": target_label, "score": score, "level": level})
}

fn health(st: &State, cfg: &Config, storage: &Value, memory: &Value) -> Vec<Value> {
    let tg = &cfg.targets;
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
            "Storage",
            c_pct,
            tg.storage_free_pct,
            c_pct
                .map(|p| tr!("{}% free", "{}% bebas", fmt_num(p, 1)))
                .unwrap_or_else(|| "—".into()),
            format!("target ≥{}%", fmt_num(tg.storage_free_pct, 0)),
            false,
        ),
        bar(
            "memory",
            "Memory",
            m_pct,
            tg.memory_available_pct,
            m_pct
                .map(|p| tr!("{}% available", "{}% tersedia", fmt_num(p, 1)))
                .unwrap_or_else(|| "—".into()),
            format!("target ≥{}%", fmt_num(tg.memory_available_pct, 0)),
            false,
        ),
    ];
    if st.battery.data["present"] != false {
        v.push(bar(
            "battery",
            &tr!("Battery", "Baterai"),
            b_pct,
            tg.battery_health_pct,
            b_pct
                .map(|p| tr!("{}% healthy", "{}% sehat", fmt_num(p, 1)))
                .unwrap_or_else(|| "—".into()),
            format!("target ≥{}%", fmt_num(tg.battery_health_pct, 0)),
            false,
        ));
    }
    v
}

fn briefing(storage: &Value, memory: &Value, alerts: &[Alert], signals: usize) -> Value {
    let mut lines = Vec::new();
    if let (Some(free), Some(total)) = (ju(storage, "/c/free"), ju(storage, "/c/total")) {
        let pct = free as f64 / total as f64 * 100.0;
        let mut s = tr!(
            "Disk {} has {} left ({}%).",
            "Disk {} tersisa {} ({}%).",
            storage["system_volume_name"].as_str().unwrap_or("C:"),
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
                    " WSL {} holds {} on the host but uses only {}; {} can be reclaimed.",
                    " WSL {} menahan {} di host tetapi hanya memakai {}; {} bisa direklamasi.",
                    d["name"].as_str().unwrap_or(""),
                    fmt_bytes(h as f64),
                    fmt_bytes(u as f64),
                    fmt_bytes(r as f64)
                ));
            }
        }
        lines.push(s);
    }
    if let (Some(vm), Some(used)) = (
        ju(memory, "/derived/vm_claimed"),
        ju(memory, "/derived/wsl_real_used"),
    ) {
        let cache = vm.saturating_sub(used);
        let avail = ju(memory, "/host/available").unwrap_or(0);
        lines.push(tr!(
            "WSL holds {} of Windows RAM, {} of it cache; Windows still has {} available.",
            "WSL memegang {} RAM Windows, {} di antaranya cache; Windows masih punya {} tersedia.",
            fmt_bytes(vm as f64),
            fmt_bytes(cache as f64),
            fmt_bytes(avail as f64)
        ));
    } else if let (Some(used), Some(total)) =
        (ju(memory, "/host/in_use"), ju(memory, "/host/total"))
    {
        lines.push(tr!(
            "Memory in use {} of {}; {} available.",
            "Memory terpakai {} dari {}; tersedia {}.",
            fmt_bytes(used as f64),
            fmt_bytes(total as f64),
            fmt_bytes(ju(memory, "/host/available").unwrap_or(0) as f64)
        ));
    }
    let k = alerts.iter().filter(|a| a.level == "critical").count();
    let p = alerts.iter().filter(|a| a.level == "watch").count();
    if k + p > 0 {
        let top = alerts.first().map(|a| a.title.clone()).unwrap_or_default();
        lines.push(tr!(
            "{k} critical and {p} to watch; top item: {top}.",
            "{k} kritis dan {p} perlu dipantau; yang utama: {top}."
        ));
    } else {
        lines.push(tr!(
            "Nothing critical today.",
            "Tidak ada yang kritis hari ini."
        ));
    }
    let ts = now_ms();
    json!({"lines": lines, "ts": ts, "time": local_hhmm(ts), "signals": signals})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Module;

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
            .contains("41,0 GiB bisa direklamasi"));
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
        assert!(first.starts_with("Disk C: has 4.0 GiB left"), "{first}");
        assert!(first.contains("41.0 GiB can be reclaimed"), "{first}");
        assert!(a
            .alerts
            .iter()
            .any(|x| x.id == "disk-free-C" && x.title == "Disk C: is almost full"));
        assert_eq!(a.health[0]["value_label"], "0.8% free");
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
