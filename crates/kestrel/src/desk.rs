//! Compact, pre-formatted summary for the desktop widget (`kestrel-desk.exe`).
//! The widget only draws what this returns, so every string and fraction is
//! computed here (language, number formatting, status levels, bar segments).

use serde_json::{json, Value};

use crate::analysis::{Analysis, Extras};
use crate::state::State;
use crate::util::{fmt_bytes, fmt_num, jf, ju, local_hhmm, now_ms, GIB};

/// One bar segment: share of the row total and a palette tone the widget knows
/// (`s1`/`s2`/`s3` neutral series, `critical`/`watch`/`healthy` status).
fn seg(frac: f64, tone: &str) -> Value {
    json!({"frac": frac.clamp(0.0, 1.0), "tone": tone})
}

fn row(label: &str, value: String, sub: String, level: &str, segments: Vec<Value>) -> Value {
    json!({"label": label, "value": value, "sub": sub, "level": level, "segments": segments})
}

fn missing(label: &str) -> Value {
    row(
        label,
        tr!("n/a", "t/a"),
        tr!("unavailable", "tidak tersedia"),
        "",
        vec![],
    )
}

/// Worst alert level among alerts whose id starts with one of `ids`, so a row
/// badge always matches the "Needs attention" list.
fn alert_level(an: &Analysis, ids: &[&str]) -> String {
    let rank = |l: &str| match l {
        "critical" => 2,
        "watch" => 1,
        _ => 0,
    };
    an.alerts
        .iter()
        .filter(|a| ids.iter().any(|p| a.id.starts_with(p)))
        .map(|a| a.level)
        .filter(|l| rank(l) > 0)
        .max_by_key(|l| rank(l))
        .unwrap_or("")
        .to_string()
}

fn disk_row(an: &Analysis, ex: &Extras, reclaim: u64) -> Value {
    let (Some(free), Some(total)) = (ju(&an.storage, "/c/free"), ju(&an.storage, "/c/total"))
    else {
        return missing("Disk C:");
    };
    if total == 0 {
        return missing("Disk C:");
    }
    let sys_alert = format!(
        "disk-free-{}",
        an.storage
            .get("c")
            .map(crate::analysis::volume_key)
            .unwrap_or_default()
    );
    let level = alert_level(an, &[sys_alert.as_str(), "disk-full-soon"]);
    let mut sub = tr!(
        "{}% of {}",
        "{}% dari {}",
        fmt_num(free as f64 / total as f64 * 100.0, 1),
        fmt_bytes(total as f64)
    );
    if reclaim > 0 {
        sub.push_str(&tr!(
            " · ~{} can be freed",
            " · ~{} bisa dibebaskan",
            fmt_bytes(reclaim as f64)
        ));
    }
    if let Some(d) = ex.disk_full_days {
        sub.push_str(&tr_n!(
            d.max(0.0),
            " · full in about {} day",
            " · full in about {} days",
            " · penuh dalam sekitar {} hari",
            fmt_num(d.max(0.0), 0)
        ));
    }
    let used = total.saturating_sub(free) as f64 / total as f64;
    let tone = if level.is_empty() {
        "s1"
    } else {
        level.as_str()
    };
    row(
        "Disk C:",
        tr!("{} free", "{} bebas", fmt_bytes(free as f64)),
        sub,
        &level,
        vec![seg(used, tone)],
    )
}

fn memory_row(an: &Analysis) -> Value {
    let m = &an.memory;
    let label = tr!("Memory", "Memori");
    let (Some(total), Some(avail)) = (ju(m, "/host/total"), ju(m, "/host/available")) else {
        return missing(&label);
    };
    if total == 0 {
        return missing(&label);
    }
    let t = total as f64;
    let vm = ju(m, "/derived/vm_claimed").unwrap_or(0) as f64;
    let wsl_used = ju(m, "/derived/wsl_real_used")
        .map(|u| u as f64)
        .unwrap_or(vm)
        .min(vm);
    let cache = (vm - wsl_used).max(0.0);
    let in_use = (t - avail as f64).max(0.0);
    let win_only = (in_use - vm).max(0.0);
    let sub = if vm > 0.0 {
        format!(
            "Windows {} · WSL {} + cache {} GiB",
            fmt_num(win_only / GIB, 1),
            fmt_num(wsl_used / GIB, 1),
            fmt_num(cache / GIB, 1)
        )
    } else {
        tr!(
            "Windows {} GiB · WSL not running",
            "Windows {} GiB · WSL tidak aktif",
            fmt_num(win_only / GIB, 1)
        )
    };
    row(
        &label,
        tr!("{} available", "{} tersedia", fmt_bytes(avail as f64)),
        sub,
        &alert_level(an, &["mem-low", "commit-high"]),
        vec![
            seg(win_only / t, "s1"),
            seg(wsl_used / t, "s2"),
            seg(cache / t, "s3"),
        ],
    )
}

fn cpu_row(an: &Analysis) -> Value {
    let c = &an.cpu;
    let Some(total) = jf(c, "/host_total") else {
        return missing("CPU");
    };
    let wsl = jf(c, "/wsl_share").unwrap_or(0.0).min(total);
    let mut sub = format!("WSL {}%", fmt_num(wsl, 0));
    let temp = c["temps"].as_array().and_then(|t| {
        t.iter()
            .filter_map(|x| x["celsius"].as_f64())
            .reduce(f64::max)
    });
    if let Some(t) = temp {
        sub.push_str(&format!(" · {} °C", fmt_num(t, 0)));
    }
    row(
        "CPU",
        format!("{}%", fmt_num(total, 0)),
        sub,
        &alert_level(an, &["cpu-temp"]),
        vec![seg((total - wsl) / 100.0, "s1"), seg(wsl / 100.0, "s2")],
    )
}

fn battery_row(st: &State, an: &Analysis) -> Option<Value> {
    let b = &st.battery.data;
    if b["present"] != true {
        return None;
    }
    let label = tr!("Battery", "Baterai");
    let Some(pct) = jf(b, "/percent") else {
        return Some(missing(&label));
    };
    let status = &b["batteries"][0]["status"];
    let mut sub = if status["charging"] == true {
        tr!("charging", "mengisi")
    } else if status["discharging"] == true || b["ac_online"] == false {
        tr!("on battery", "pakai baterai")
    } else {
        tr!("AC connected", "AC terhubung")
    };
    if let (Some(f), Some(d)) = (
        ju(b, "/batteries/0/full_mwh"),
        ju(b, "/batteries/0/design_mwh"),
    ) {
        if d > 0 {
            sub.push_str(&tr!(
                " · health {}%",
                " · kesehatan {}%",
                fmt_num(f as f64 / d as f64 * 100.0, 1)
            ));
        }
    }
    let level = alert_level(an, &["battery-health"]);
    Some(row(
        &label,
        format!("{}%", fmt_num(pct, 0)),
        sub,
        &level,
        vec![seg(pct / 100.0, "s2")],
    ))
}

/// Build the widget payload.
pub fn desk_json(st: &State, an: &Analysis, ex: &Extras, reclaim: u64) -> Value {
    let critical = an.alerts.iter().filter(|a| a.level == "critical").count();
    let watch = an.alerts.iter().filter(|a| a.level == "watch").count();
    let loading = st.host_fast.ts == 0 && st.host_storage.ts == 0;
    let (level, label) = if loading {
        ("", tr!("Loading", "Memuat"))
    } else if critical > 0 {
        ("critical", tr!("Critical", "Kritis"))
    } else if watch > 0 {
        ("watch", tr!("Watch", "Pantau"))
    } else {
        ("healthy", tr!("Healthy", "Sehat"))
    };
    let counts = match (critical, watch) {
        (0, 0) => tr!("nothing needs action", "tidak ada yang perlu ditangani"),
        (k, 0) => tr!("{k} critical", "{k} kritis"),
        (0, p) => tr!("{p} to watch", "{p} perlu dipantau"),
        (k, p) => tr!("{k} critical · {p} watch", "{k} kritis · {p} pantau"),
    };
    let attention: Vec<&crate::analysis::Alert> =
        an.alerts.iter().filter(|a| a.level != "info").collect();
    let headline = match attention.first() {
        Some(a) => a.title.clone(),
        None if loading => tr!("Collecting the first data…", "Mengumpulkan data pertama…"),
        None => tr!("All healthy", "Semua sehat"),
    };
    let alerts: Vec<Value> = attention
        .iter()
        .skip(1)
        .take(3)
        .map(|a| json!({"level": a.level, "title": a.title}))
        .collect();
    let more = attention.len().saturating_sub(4);
    let mut rows = vec![disk_row(an, ex, reclaim), memory_row(an), cpu_row(an)];
    if let Some(b) = battery_row(st, an) {
        rows.push(b);
    }
    let ts = now_ms();
    json!({
        "lang": crate::i18n::lang(),
        "ts": ts,
        "time": local_hhmm(ts),
        "distro": st.distro_name,
        "status": {"level": level, "label": label, "counts": counts},
        "headline": headline,
        "rows": rows,
        "alerts": alerts,
        "more": more,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze;
    use crate::config::Config;
    use crate::state::Module;

    #[test]
    fn empty_state_still_renders() {
        crate::i18n::set("id");
        let st = State::default();
        let an = analyze(
            &st,
            &Config::default(),
            &Extras::default(),
            crate::platform::Mode::Wsl,
        );
        let d = desk_json(&st, &an, &Extras::default(), 0);
        assert_eq!(d["status"]["label"], "Memuat");
        assert_eq!(d["headline"], "Mengumpulkan data pertama…");
        assert_eq!(d["rows"][0]["value"], "t/a");
        assert_eq!(d["rows"].as_array().unwrap().len(), 3, "no battery row");
        assert_eq!(d["lang"], "id");
    }

    #[test]
    fn english_rows() {
        crate::i18n::set("en");
        let st = State {
            host_storage: Module::ok(
                json!({"volumes": [{"letter": "C", "kind": "fixed", "total": 500u64 << 30, "free": 100u64 << 30, "used": 400u64 << 30}]}),
                "test",
            ),
            host_fast: Module::ok(
                json!({"memory": {"total": 32u64 << 30, "available": 16u64 << 30, "in_use": 16u64 << 30}}),
                "test",
            ),
            ..Default::default()
        };
        let an = analyze(
            &st,
            &Config::default(),
            &Extras::default(),
            crate::platform::Mode::Windows,
        );
        let d = desk_json(&st, &an, &Extras::default(), 0);
        assert_eq!(d["lang"], "en");
        assert_eq!(d["status"]["label"], "Healthy");
        assert_eq!(d["status"]["counts"], "nothing needs action");
        assert_eq!(d["headline"], "All healthy");
        assert_eq!(d["rows"][0]["value"], "100 GiB free");
        assert_eq!(d["rows"][0]["sub"], "20.0% of 500 GiB");
        assert_eq!(d["rows"][1]["label"], "Memory");
        assert_eq!(d["rows"][1]["value"], "16.0 GiB available");
        assert_eq!(d["rows"][1]["sub"], "Windows 16.0 GiB · WSL not running");
    }

    #[test]
    fn critical_disk_and_memory_split() {
        crate::i18n::set("id");
        let mut st = State {
            host_storage: Module::ok(
                json!({"volumes": [{"letter": "C", "kind": "fixed", "total": 500u64 << 30, "free": 4u64 << 30, "used": 496u64 << 30}]}),
                "test",
            ),
            ..Default::default()
        };
        st.host_fast = Module::ok(
            json!({"memory": {"total": 32u64 << 30, "available": 4u64 << 30, "in_use": 28u64 << 30}, "vmmem": {"ws": 12u64 << 30}}),
            "test",
        );
        st.linux_mem = Module::ok(
            json!({"used": 5u64 << 30, "total": 16u64 << 30, "swap_total": 0, "swap_used": 0}),
            "test",
        );
        st.battery = Module::ok(
            json!({"present": true, "percent": 77, "ac_online": true, "batteries": [{"full_mwh": 51750, "design_mwh": 57000, "status": {"charging": false, "discharging": false}}]}),
            "test",
        );
        let an = analyze(
            &st,
            &Config::default(),
            &Extras::default(),
            crate::platform::Mode::Wsl,
        );
        let d = desk_json(&st, &an, &Extras::default(), 53u64 << 30);
        assert_eq!(d["status"]["level"], "critical");
        let disk = &d["rows"][0];
        assert_eq!(disk["value"], "4,0 GiB bebas");
        assert_eq!(disk["level"], "critical");
        assert!(disk["sub"]
            .as_str()
            .unwrap()
            .contains("~53,0 GiB bisa dibebaskan"));
        let mem = &d["rows"][1];
        assert_eq!(mem["sub"], "Windows 16,0 · WSL 5,0 + cache 7,0 GiB");
        let bat = &d["rows"][3];
        assert_eq!(bat["value"], "77%");
        assert_eq!(bat["sub"], "AC terhubung · kesehatan 90,8%");
    }
}
