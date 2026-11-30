//! Readers for the Linux side of WSL: /proc/stat, /proc/meminfo, statvfs,
//! the root block device and this process's own footprint.

use std::collections::HashMap;
use std::ffi::CString;

use serde_json::{json, Value};

/// Aggregate CPU jiffies (total, idle) from /proc/stat.
pub fn cpu_jiffies() -> Option<(u64, u64)> {
    let text = std::fs::read_to_string("/proc/stat").ok()?;
    let line = text.lines().next()?;
    parse_cpu_line(line)
}

/// Parse one "cpu ..." line into (total, idle+iowait).
pub fn parse_cpu_line(line: &str) -> Option<(u64, u64)> {
    let nums: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|x| x.parse().ok())
        .collect();
    if nums.len() < 4 {
        return None;
    }
    // user nice system idle iowait irq softirq steal (guest is already in user)
    let total: u64 = nums.iter().take(8).sum();
    let idle = nums[3] + nums.get(4).copied().unwrap_or(0);
    Some((total, idle))
}

/// /proc/meminfo in bytes.
pub fn meminfo() -> Option<HashMap<String, u64>> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    Some(parse_meminfo(&text))
}

/// Parse meminfo text; values are kB in the file.
pub fn parse_meminfo(text: &str) -> HashMap<String, u64> {
    text.lines()
        .filter_map(|l| {
            let (k, rest) = l.split_once(':')?;
            let n: u64 = rest.split_whitespace().next()?.parse().ok()?;
            Some((k.to_string(), n * 1024))
        })
        .collect()
}

/// Memory view like `free` (procps 4: used = MemTotal − MemAvailable).
pub fn memory_json(m: &HashMap<String, u64>) -> Value {
    let g = |k: &str| m.get(k).copied().unwrap_or(0);
    let total = g("MemTotal");
    let available = g("MemAvailable");
    let buff_cache = g("Buffers") + g("Cached") + g("SReclaimable");
    json!({
        "total": total,
        "free": g("MemFree"),
        "used": total.saturating_sub(available),
        "buff_cache": buff_cache,
        "available": available,
        "shmem": g("Shmem"),
        "swap_total": g("SwapTotal"),
        "swap_used": g("SwapTotal").saturating_sub(g("SwapFree")),
        "source": tr!(
            "/proc/meminfo (used = MemTotal − MemAvailable, same as `free` procps 4)",
            "/proc/meminfo (used = MemTotal − MemAvailable, sama dengan `free` procps 4)"
        ),
    })
}

/// Filesystem usage like `df -B1`.
pub fn statvfs(path: &str) -> Option<(u64, u64, u64)> {
    let c = CString::new(path).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let f = s.f_frsize as u64;
    let total = s.f_blocks as u64 * f;
    let free = s.f_bfree as u64 * f;
    let avail = s.f_bavail as u64 * f;
    Some((total, total - free, avail))
}

/// Size in bytes of the block device that holds `/` (the distro's virtual disk limit).
pub fn root_block_device() -> Option<(String, u64)> {
    let text = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() > 4 && f[4] == "/" {
            let majmin = f[2];
            let dev = std::fs::read_link(format!("/sys/dev/block/{majmin}")).ok()?;
            let name = dev.file_name()?.to_string_lossy().to_string();
            let sectors: u64 = std::fs::read_to_string(format!("/sys/block/{name}/size"))
                .ok()?
                .trim()
                .parse()
                .ok()?;
            return Some((name, sectors * 512));
        }
    }
    None
}

/// Seconds since the WSL VM booted.
pub fn uptime_secs() -> f64 {
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|t| t.split_whitespace().next()?.parse().ok())
        .unwrap_or(0.0)
}

/// This process: RSS and total CPU ticks.
pub fn self_usage() -> (u64, u64) {
    let rss = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|t| {
            t.lines()
                .find(|l| l.starts_with("VmRSS:"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
        })
        .unwrap_or(0)
        * 1024;
    let ticks = std::fs::read_to_string("/proc/self/stat")
        .ok()
        .and_then(|t| {
            let after = t.rsplit_once(')')?.1;
            let f: Vec<&str> = after.split_whitespace().collect();
            Some(f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?)
        })
        .unwrap_or(0);
    (rss, ticks)
}

/// Kernel clock ticks per second.
pub fn clk_tck() -> f64 {
    let v = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if v > 0 {
        v as f64
    } else {
        100.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_line() {
        let (t, i) = parse_cpu_line("cpu  100 0 50 800 50 0 0 0 0 0").unwrap();
        assert_eq!(t, 1000);
        assert_eq!(i, 850);
    }

    #[test]
    fn meminfo_used_like_free() {
        let m = parse_meminfo("MemTotal: 1000 kB\nMemFree: 100 kB\nBuffers: 50 kB\nCached: 300 kB\nSReclaimable: 50 kB\nMemAvailable: 450 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n");
        let j = memory_json(&m);
        assert_eq!(j["used"].as_u64(), Some(550 * 1024));
        assert_eq!(j["buff_cache"].as_u64(), Some(400 * 1024));
    }
}
