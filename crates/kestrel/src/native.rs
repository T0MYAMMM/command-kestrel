//! Host metrics for native Linux and macOS, in the same JSON shape the Windows
//! side (`kestrel-win`) produces, so analysis and the UI treat every host alike.
//!
//! - fast: CPU (total, per core), memory, swap, temperatures (`sysinfo`)
//! - slow: mounted volumes and swap files
//! - battery: `starship-battery` (sysfs on Linux, IOKit on macOS)
//! - disk_health: `smartctl -j` when smartmontools is installed
//!
//! Process lists come from the shared process tracker (`procs.rs`), not from here.

use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};
use sysinfo::{
    Components, CpuRefreshKind, DiskKind, Disks, MemoryRefreshKind, RefreshKind, System,
};

use crate::cmd::run;
use crate::util::now_ms;

/// File systems that are not user storage.
const SKIP_FS: [&str; 18] = [
    "tmpfs",
    "devtmpfs",
    "overlay",
    "squashfs",
    "proc",
    "sysfs",
    "cgroup",
    "cgroup2",
    "devfs",
    "autofs",
    "fuse.portal",
    "fuse.gvfsd-fuse",
    "efivarfs",
    "nsfs",
    "ramfs",
    "9p",
    "drvfs",
    "nullfs",
];

/// Long-lived samplers.
pub struct Native {
    sys: Mutex<System>,
    comps: Mutex<Option<Components>>,
}

impl Native {
    /// Create samplers and take a first CPU reading (usage needs two).
    pub fn new() -> Result<Self, String> {
        let kind = RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::nothing().with_usage())
            .with_memory(MemoryRefreshKind::everything());
        let sys = System::new_with_specifics(kind).map_err(|e| format!("sysinfo: {e}"))?;
        let comps = Components::new_with_refreshed_list().ok();
        Ok(Self {
            sys: Mutex::new(sys),
            comps: Mutex::new(comps),
        })
    }

    /// Dispatch one command (same names as the Windows helper).
    pub fn call(&self, cmd: &str, args: &Value) -> Result<Value, String> {
        match cmd {
            "fast" => self.fast(),
            "slow" => Ok(slow()),
            "battery" => battery(),
            "disk_health" => disk_health(),
            "ping" => Ok(json!({"pong": true})),
            "scan" => {
                let root = args["root"].as_str().unwrap_or("/");
                Ok(crate::scan_unix::scan(root))
            }
            other => Err(format!("unknown cmd {other}")),
        }
    }

    fn fast(&self) -> Result<Value, String> {
        let mut sys = self.sys.lock().map_err(|e| e.to_string())?;
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        let cores: Vec<f64> = sys
            .cpus()
            .iter()
            .map(|c| round2(c.usage() as f64))
            .collect();
        let total = sys.total_memory();
        let available = sys.available_memory();
        let temps = self
            .comps
            .lock()
            .ok()
            .and_then(|mut c| {
                c.as_mut().map(|c| {
                    c.refresh(false);
                    c.iter()
                        .filter_map(|x| {
                            x.temperature()
                                .filter(|t| t.is_finite() && *t > 0.0)
                                .map(|t| json!({"zone": x.label(), "celsius": round2(t as f64)}))
                        })
                        .take(16)
                        .collect::<Vec<_>>()
                })
            })
            .unwrap_or_default();
        let cached = cached_bytes();
        Ok(json!({
            "ts": now_ms(),
            "cpu": {
                "total": round2(sys.global_cpu_usage() as f64),
                "cores": cores,
                "temps_c": temps,
                "source": if cfg!(target_os = "macos") { "host_processor_info (sysinfo)" } else { "/proc/stat (sysinfo)" },
            },
            "memory": {
                "total": total,
                "available": available,
                "in_use": total.saturating_sub(available),
                "load_pct": if total > 0 { ((total - available) as f64 / total as f64 * 100.0).round() } else { 0.0 },
                "cached": cached,
                "swap_total": sys.total_swap(),
                "swap_used": sys.used_swap(),
                "commit_used": Value::Null,
                "commit_limit": Value::Null,
                "source": if cfg!(target_os = "macos") { "host_statistics64 (sysinfo); in_use = total − available" } else { "/proc/meminfo (sysinfo); in_use = total − MemAvailable" },
            },
            "pagefile_usage_pct": Value::Null,
        }))
    }
}

/// Page cache size, when the OS exposes it cheaply.
fn cached_bytes() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        crate::linux::meminfo().map(|m| {
            let g = |k: &str| m.get(k).copied().unwrap_or(0);
            g("Buffers") + g("Cached") + g("SReclaimable")
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Mounted volumes worth showing, swap files and the platform's paths.
pub fn slow() -> Value {
    let disks = Disks::new_with_refreshed_list().ok();
    let mut volumes = Vec::new();
    let mut seen = std::collections::HashSet::new();
    if let Some(disks) = &disks {
        for d in disks.iter() {
            let fs = d.file_system().to_string_lossy().to_string();
            let mount = d.mount_point().to_string_lossy().to_string();
            if !keep_volume(&fs, &mount, d.total_space()) {
                continue;
            }
            // Bind mounts and APFS siblings repeat the same device and size.
            let key = (d.name().to_string_lossy().to_string(), d.total_space());
            if !seen.insert(key) && mount != system_mount() {
                continue;
            }
            let total = d.total_space();
            let avail = d.available_space();
            volumes.push(json!({
                "id": volume_id(&mount),
                "letter": Value::Null,
                "mount": mount,
                "label": volume_label(&mount, &d.name().to_string_lossy()),
                "fs": fs,
                "kind": match (d.is_removable(), d.kind()) {
                    (true, _) => "removable",
                    (_, DiskKind::SSD) => "ssd",
                    (_, DiskKind::HDD) => "hdd",
                    _ => "fixed",
                },
                "total": total,
                "free": avail,
                "available": avail,
                "used": total.saturating_sub(avail),
                "system": mount == system_mount(),
            }));
        }
    }
    volumes.sort_by_key(|v| (v["system"] != true, v["mount"].as_str().unwrap_or("").len()));
    let home = std::env::var("HOME").unwrap_or_default();
    json!({
        "volumes": volumes,
        "distros": Value::Null,
        "docker_disks": [],
        "swap_files": [],
        "system_files": swap_files(),
        "recycle_bin": Value::Null,
        "paths": {"home": home},
        "source": "statvfs on each mount (sysinfo Disks)",
    })
}

/// Mount point that holds the OS and user data.
pub fn system_mount() -> &'static str {
    if cfg!(target_os = "macos") {
        "/System/Volumes/Data"
    } else {
        "/"
    }
}

fn keep_volume(fs: &str, mount: &str, total: u64) -> bool {
    if total == 0 || SKIP_FS.contains(&fs) {
        return false;
    }
    if mount.starts_with("/snap/")
        || mount.starts_with("/proc")
        || mount.starts_with("/sys")
        || mount.starts_with("/run")
        || mount.starts_with("/dev")
        || mount.starts_with("/boot/efi")
        || mount.starts_with("/mnt/wsl")
        || mount.starts_with("/usr/lib/wsl")
    {
        return false;
    }
    if cfg!(target_os = "macos") {
        // Sealed system snapshot and helper volumes share the Data volume's container.
        if mount == "/" {
            return false;
        }
        if mount.starts_with("/System/Volumes/") && mount != "/System/Volumes/Data" {
            return false;
        }
        if mount.starts_with("/Library/Developer/CoreSimulator") {
            return false;
        }
    }
    true
}

/// Short stable id for history keys: "root" for `/`, else the mount path.
pub fn volume_id(mount: &str) -> String {
    if mount == system_mount() {
        return "root".into();
    }
    let s: String = mount
        .trim_matches('/')
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if s.is_empty() {
        "root".into()
    } else {
        s
    }
}

fn volume_label(mount: &str, name: &str) -> String {
    if cfg!(target_os = "macos") && mount == "/System/Volumes/Data" {
        return "Macintosh HD".into();
    }
    if mount == "/" {
        return "/".into();
    }
    mount
        .rsplit('/')
        .find(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| name.to_string())
}

/// Swap files (not partitions) with their sizes.
fn swap_files() -> Vec<Value> {
    let mut out = Vec::new();
    #[cfg(target_os = "linux")]
    if let Ok(text) = std::fs::read_to_string("/proc/swaps") {
        for line in text.lines().skip(1) {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() >= 4 && f[1] == "file" {
                let bytes = f[2].parse::<u64>().unwrap_or(0) * 1024;
                out.push(json!({"name": f[0].rsplit('/').next().unwrap_or(f[0]), "path": f[0], "bytes": bytes, "kind": "swap"}));
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(rd) = std::fs::read_dir("/System/Volumes/VM") {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with("swapfile") {
                    let bytes = e.metadata().map(|m| m.len()).unwrap_or(0);
                    out.push(
                        json!({"name": name, "path": e.path(), "bytes": bytes, "kind": "swap"}),
                    );
                }
            }
        }
        if let Ok(m) = std::fs::metadata("/private/var/vm/sleepimage") {
            out.push(json!({"name": "sleepimage", "path": "/private/var/vm/sleepimage", "bytes": m.len(), "kind": "hibernate"}));
        }
    }
    out
}

/// Battery state in the Windows helper's shape (mWh, mW, seconds).
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn battery() -> Result<Value, String> {
    use starship_battery::units::electric_potential::volt;
    use starship_battery::units::energy::watt_hour;
    use starship_battery::units::power::watt;
    use starship_battery::units::ratio::percent;
    use starship_battery::units::thermodynamic_temperature::degree_celsius;
    use starship_battery::units::time::second;
    use starship_battery::State;

    let manager = starship_battery::Manager::new().map_err(|e| e.to_string())?;
    let mut items = Vec::new();
    let mut percent_sum = 0f64;
    let mut ac_online = true;
    let mut life = None;
    for b in manager.batteries().map_err(|e| e.to_string())?.flatten() {
        let charging = b.state() == State::Charging;
        let discharging = b.state() == State::Discharging;
        if discharging {
            ac_online = false;
        }
        let rate_w = b.energy_rate().get::<watt>() as f64;
        let rate_mw = (rate_w * 1000.0).round() as i64;
        let tte = b.time_to_empty().map(|t| t.get::<second>() as u64);
        if discharging {
            life = tte;
        }
        percent_sum += b.state_of_charge().get::<percent>() as f64;
        let design = (b.energy_full_design().get::<watt_hour>() as f64 * 1000.0).round() as u64;
        let full = (b.energy_full().get::<watt_hour>() as f64 * 1000.0).round() as u64;
        items.push(json!({
            "name": b.model().map(str::trim).filter(|s| !s.is_empty()).or(b.vendor()),
            "chemistry": format!("{:?}", b.technology()),
            "design_mwh": (design > 0).then_some(design),
            "design_source": "battery driver",
            "full_mwh": (full > 0).then_some(full),
            "cycle_count": b.cycle_count(),
            "estimated_time_s": tte,
            "temperature_c": b.temperature().map(|t| t.get::<degree_celsius>().round() as f64),
            "status": {
                "online": !discharging,
                "discharging": discharging,
                "charging": charging,
                "critical": false,
                "capacity_mwh": (b.energy().get::<watt_hour>() as f64 * 1000.0).round() as u64,
                "voltage_mv": (b.voltage().get::<volt>() as f64 * 1000.0).round() as u64,
                // Windows reports discharge as a negative rate; keep that convention.
                "rate_mw": if discharging { -rate_mw.abs() } else { rate_mw.abs() },
            },
        }));
    }
    let n = items.len();
    Ok(json!({
        "present": n > 0,
        "ac_online": if n > 0 { Some(ac_online) } else { None },
        "percent": (n > 0).then(|| (percent_sum / n as f64).round()),
        "life_time_s": life,
        "batteries": items,
        "source": if cfg!(target_os = "macos") { "IOKit AppleSmartBattery (starship-battery)" } else { "/sys/class/power_supply (starship-battery)" },
    }))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn battery() -> Result<Value, String> {
    Ok(json!({"present": false, "batteries": [], "source": "unsupported"}))
}

/// SMART / NVMe health through smartctl, in the Windows helper's shape.
pub fn disk_health() -> Result<Value, String> {
    let scan = run("smartctl", &["--scan", "-j"], Duration::from_secs(20)).map_err(|e| {
        if e.contains("No such file") || e.contains("not found") {
            tr!(
                "smartctl not installed (install smartmontools)",
                "smartctl belum terpasang (pasang smartmontools)"
            )
        } else {
            e
        }
    })?;
    let v: Value = serde_json::from_slice(&scan).map_err(|e| format!("smartctl --scan: {e}"))?;
    let mut disks = Vec::new();
    for (i, dev) in v["devices"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        let name = dev["name"].as_str().unwrap_or("");
        if name.is_empty() {
            continue;
        }
        // smartctl exits non-zero for warnings too; parse whatever JSON came back.
        let out = std::process::Command::new("smartctl")
            .args(["-j", "-a", name])
            .output()
            .map_err(|e| e.to_string())?;
        let d: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
        disks.push(smart_to_disk(i, name, &d));
    }
    Ok(json!({"disks": disks, "source": "smartctl -j -a"}))
}

/// Map one `smartctl -j -a` document to the disk shape used by the UI.
pub fn smart_to_disk(index: usize, name: &str, d: &Value) -> Value {
    let msgs: Vec<String> = d["smartctl"]["messages"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| m["string"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let denied = msgs
        .iter()
        .any(|m| m.contains("Permission denied") || m.contains("Operation not permitted"));
    let model = d["model_name"].as_str();
    let nv = &d["nvme_smart_health_information_log"];
    let temp = d["temperature"]["current"].as_f64();
    let nvme = if nv.is_object() {
        json!({
            "available": true,
            "critical_warning": nv["critical_warning"],
            "temperature_c": nv["temperature"],
            "available_spare_pct": nv["available_spare"],
            "spare_threshold_pct": nv["available_spare_threshold"],
            "percentage_used": nv["percentage_used"],
            "data_read_bytes": nv["data_units_read"].as_u64().map(|u| u.saturating_mul(512_000)),
            "data_written_bytes": nv["data_units_written"].as_u64().map(|u| u.saturating_mul(512_000)),
            "power_cycles": nv["power_cycles"],
            "power_on_hours": nv["power_on_hours"],
            "unsafe_shutdowns": nv["unsafe_shutdowns"],
            "media_errors": nv["media_errors"],
            "error_log_entries": nv["num_err_log_entries"],
        })
    } else {
        json!({"available": false, "needs_admin": denied, "error": msgs.first()})
    };
    json!({
        "index": index,
        "path": name,
        "device": if model.is_some() {
            json!({"available": true, "model": model, "vendor": Value::Null, "firmware": d["firmware_version"], "bus": d["device"]["protocol"]})
        } else {
            json!({"available": false, "needs_admin": denied})
        },
        "temperature": match temp {
            Some(c) => json!({"available": true, "celsius": c}),
            None => json!({"available": false, "needs_admin": denied}),
        },
        "nvme_health": nvme,
        "smart_passed": d["smart_status"]["passed"],
    })
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_ids() {
        assert_eq!(volume_id(system_mount()), "root");
        assert_eq!(volume_id("/mnt/data disk"), "mnt_data_disk");
    }

    #[test]
    fn skips_pseudo_filesystems() {
        assert!(!keep_volume("tmpfs", "/tmp", 100));
        assert!(!keep_volume("ext4", "/snap/core/1", 100));
        assert!(!keep_volume("ext4", "/data", 0));
        assert!(keep_volume("ext4", "/data", 100));
    }

    #[test]
    fn smart_nvme_mapping() {
        let d = serde_json::json!({
            "model_name": "Example NVMe 1TB",
            "temperature": {"current": 41},
            "nvme_smart_health_information_log": {"temperature": 41, "percentage_used": 3, "data_units_written": 2, "available_spare": 100},
            "smart_status": {"passed": true}
        });
        let v = smart_to_disk(0, "/dev/nvme0", &d);
        assert_eq!(v["nvme_health"]["percentage_used"], 3);
        assert_eq!(v["nvme_health"]["data_written_bytes"], 1_024_000);
        assert_eq!(v["temperature"]["celsius"], 41.0);
    }

    #[test]
    fn smart_permission_denied() {
        let d = serde_json::json!({"smartctl": {"messages": [{"string": "Smartctl open device: /dev/nvme0 failed: Permission denied"}]}});
        let v = smart_to_disk(0, "/dev/nvme0", &d);
        assert_eq!(v["nvme_health"]["needs_admin"], true);
    }
}
