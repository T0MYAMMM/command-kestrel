//! Calls to Windows CLIs that have no cheaper source: `wsl.exe -l -v` for distro
//! state, `df` inside other running distros, and `docker system df`.

use std::time::Duration;

use serde_json::{json, Value};

use crate::cmd::{decode, run};
use crate::util::parse_docker_size;

/// Distro name, state and WSL version from `wsl.exe -l -v`.
pub fn distro_states() -> Result<Vec<(String, String, u32, bool)>, String> {
    let raw = run("wsl.exe", &["-l", "-v"], Duration::from_secs(10))?;
    Ok(parse_list(&decode(&raw)))
}

/// Parse the `wsl -l -v` table.
pub fn parse_list(text: &str) -> Vec<(String, String, u32, bool)> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let l = l.replace('\0', "");
            let default = l.trim_start().starts_with('*');
            let f: Vec<&str> = l
                .trim_start_matches([' ', '*'])
                .split_whitespace()
                .collect();
            if f.len() < 3 {
                return None;
            }
            Some((
                f[0].to_string(),
                f[1].to_string(),
                f[2].parse().unwrap_or(0),
                default,
            ))
        })
        .collect()
}

/// `df` of `path` inside another running distro (only called when it is Running).
pub fn df_in(distro: &str, path: &str) -> Result<(u64, u64), String> {
    // Plain `df -B1` works with both GNU coreutils and busybox (docker-desktop).
    let raw = run(
        "wsl.exe",
        &["-d", distro, "--cd", "/", "--exec", "df", "-B1", path],
        Duration::from_secs(15),
    )?;
    parse_df(&decode(&raw))
}

/// Parse `df -B1 <path>` output into (size, used).
pub fn parse_df(text: &str) -> Result<(u64, u64), String> {
    let line = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .nth(1)
        .ok_or_else(|| tr!("df: no output", "df: tidak ada output"))?;
    let f: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|x| x.parse().ok())
        .collect();
    if f.len() < 2 {
        return Err(tr!(
            "df: unexpected '{line}'",
            "df: output tak terduga '{line}'"
        ));
    }
    Ok((f[0], f[1]))
}

/// `ps` snapshot inside another running distro.
pub fn ps_in(distro: &str) -> Result<Value, String> {
    let raw = run(
        "wsl.exe",
        &[
            "-d",
            distro,
            "--cd",
            "/",
            "--exec",
            "ps",
            "-eo",
            "pid=,user=,pcpu=,pmem=,rss=,etimes=,stat=,comm=,args=",
        ],
        Duration::from_secs(15),
    )?;
    let rows: Vec<Value> = decode(&raw)
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 8 {
                return None;
            }
            Some(json!({
                "pid": f[0].parse::<u32>().ok()?, "user": f[1],
                "cpu": f[2].parse::<f64>().unwrap_or(0.0), "mem_pct": f[3].parse::<f64>().unwrap_or(0.0),
                "rss": f[4].parse::<u64>().unwrap_or(0) * 1024, "uptime_s": f[5].parse::<u64>().unwrap_or(0),
                "state": &f[6][..1], "name": f[7], "cmd": f[8..].join(" "),
            }))
        })
        .collect();
    Ok(
        json!({"count": rows.len(), "rows": rows, "source": format!("wsl.exe -d {distro} --exec ps -eo ...")}),
    )
}

/// `docker system df` as structured rows.
pub fn docker_df(cli: &str) -> Result<Value, String> {
    let raw = run(
        cli,
        &["system", "df", "--format", "{{json .}}"],
        Duration::from_secs(60),
    )?;
    let mut rows = Vec::new();
    let mut total = 0u64;
    let mut reclaimable = 0u64;
    for line in decode(&raw).lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let size = v["Size"].as_str().and_then(parse_docker_size).unwrap_or(0);
        let rec = v["Reclaimable"]
            .as_str()
            .and_then(parse_docker_size)
            .unwrap_or(0);
        total += size;
        reclaimable += rec;
        rows.push(json!({
            "type": v["Type"], "total_count": v["TotalCount"], "active": v["Active"],
            "bytes": size, "reclaimable": rec, "raw_size": v["Size"], "raw_reclaimable": v["Reclaimable"],
        }));
    }
    Ok(
        json!({"rows": rows, "total": total, "reclaimable": reclaimable, "source": format!("{cli} system df")}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_parse() {
        let t = "  NAME              STATE           VERSION\n* Ubuntu-24.04      Running         2\n  RockyLinux-10     Stopped         2\n";
        let v = parse_list(t);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0], ("Ubuntu-24.04".into(), "Running".into(), 2, true));
        assert_eq!(v[1].1, "Stopped");
        assert!(!v[1].3);
    }

    #[test]
    fn df_parse() {
        let t = "Filesystem           1B-blocks       Used Available Use% Mounted on\n/dev/sdf             1081101176832 82650591232 943458230272   8% /mnt/docker-desktop-disk\n";
        assert_eq!(parse_df(t).unwrap(), (1081101176832, 82650591232));
    }

    #[test]
    fn utf16_decode() {
        let words: Vec<u8> = "NAME STATE"
            .encode_utf16()
            .flat_map(|w| w.to_le_bytes())
            .collect();
        assert_eq!(decode(&words), "NAME STATE");
        assert_eq!(decode(b"plain"), "plain");
    }
}
