//! Platform names come from data, never from literals (AGENTS.md rule).
//!
//! Builds a worst-case state (full disk, no memory, hot CPU, flat battery,
//! worn SSD, big caches, Docker) for every mode, renders everything the
//! daemon says in both languages, and checks that a Linux or macOS machine
//! never talks about WSL, Windows, `C:` or other Windows-only things, and
//! that Windows without WSL never talks about WSL. A sentinel volume label
//! proves the system-volume name really comes from the data.

use serde_json::{json, Value};

use super::{ctx, Tmp};
use crate::platform::Mode;
use crate::state::Module;
use crate::util::GIB;

const VOLUME_LABEL: &str = "Qa-System-Vol";

/// Words that only make sense on Windows or WSL.
const WINDOWS_WORDS: [&str; 11] = [
    "wsl",
    "windows",
    "powershell",
    "vhdx",
    "hiberfil",
    "pagefile",
    "docker desktop",
    "task manager",
    "wslconfig",
    "vmmem",
    "recycle bin",
];

/// Fields that are internal ids or technical source descriptors, not text the
/// dashboard shows as prose (`kind: "windows"`, `id: "wslconfig-..."`, the
/// `sources` of a Docker row). Their wording is not part of this check.
const NOT_PROSE: [&str; 8] = [
    "id",
    "key",
    "kind",
    "type",
    "fs",
    "source",
    "sources",
    "technical",
];

fn g(n: f64) -> u64 {
    (n * GIB) as u64
}

/// Every string in a JSON value with its path, without the `NOT_PROSE` fields.
fn strings(v: &Value, path: &str, out: &mut Vec<(String, String)>) {
    let last = path.rsplit(['.', '[']).next().unwrap_or("");
    if NOT_PROSE.contains(&last) {
        return;
    }
    match v {
        Value::String(s) => out.push((path.to_string(), s.clone())),
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                strings(x, &format!("{path}[{i}]"), out);
            }
        }
        Value::Object(m) => {
            for (k, x) in m {
                strings(x, &format!("{path}.{k}"), out);
            }
        }
        _ => {}
    }
}

/// `C:` as a drive, not the end of another word ("ssd0:").
fn mentions_drive_c(text: &str) -> bool {
    let low = text.to_lowercase();
    low.match_indices("c:").any(|(i, _)| {
        low[..i]
            .chars()
            .next_back()
            .is_none_or(|p| !p.is_alphanumeric())
    })
}

fn leaks(v: &Value, words: &[&str], drive_c: bool) -> Vec<String> {
    let mut all = Vec::new();
    strings(v, "$", &mut all);
    all.into_iter()
        .filter(|(_, s)| {
            let low = s.to_lowercase();
            words.iter().any(|w| low.contains(w)) || (drive_c && mentions_drive_c(s))
        })
        .map(|(p, s)| format!("{p}: {s}"))
        .collect()
}

fn unix_state(mode: Mode) -> crate::state::State {
    let home = if mode == Mode::MacOs {
        "/Users/qa"
    } else {
        "/home/qa"
    };
    let mount = if mode == Mode::MacOs {
        "/System/Volumes/Data"
    } else {
        "/"
    };
    crate::state::State {
        started_ms: 1,
        host_storage: Module::ok(
            json!({
                "volumes": [{"id": "sys", "letter": null, "mount": mount, "label": VOLUME_LABEL, "fs": "ext4",
                    "kind": "ssd", "total": g(500.0), "free": g(2.0), "available": g(2.0), "used": g(498.0), "system": true}],
                "distros": null, "docker_disks": [], "swap_files": [],
                "system_files": [{"name": "swapfile", "path": "/swapfile", "bytes": g(4.0), "kind": "swap"}],
                "recycle_bin": null, "paths": {"home": home}
            }),
            "statvfs",
        ),
        host_fast: Module::ok(
            json!({
                "cpu": {"total": 99.0, "cores": [99.0, 98.0], "temps_c": [{"zone": "cpu", "celsius": 99.0}]},
                "memory": {"total": g(16.0), "available": g(0.2), "in_use": g(15.8), "load_pct": 99.0,
                    "cached": g(6.0), "swap_total": g(8.0), "swap_used": g(7.5)},
            }),
            "meminfo",
        ),
        battery: Module::ok(
            json!({"present": true, "percent": 4, "ac_online": false, "life_time_s": 300,
                "batteries": [{"design_mwh": 50000, "full_mwh": 20000, "cycle_count": 900,
                    "status": {"charging": false, "discharging": true, "rate_mw": -15000, "capacity_mwh": 2000}}]}),
            "battery",
        ),
        disk_health: Module::ok(
            json!({"disks": [{"device": {"model": "QA NVMe"},
                "nvme_health": {"available": true, "critical_warning": 1, "percentage_used": 95, "temperature_c": 85, "media_errors": 3}}]}),
            "smartctl",
        ),
        scan_unix: Module::ok(
            json!({
                "caches": [
                    {"label": "npm", "bytes": g(3.0)}, {"label": "pip", "bytes": g(2.0)},
                    {"label": "go build", "bytes": g(1.0)}, {"label": "~/.cache (total)", "bytes": g(9.0)}],
                "top_folders": [{"path": format!("{home}/big"), "bytes": g(100.0)}],
                "node_modules": {"count": 4, "bytes": g(5.0)},
            }),
            "folder scan",
        ),
        docker_df: Module::ok(
            json!({"total": g(30.0), "reclaimable": g(12.0), "images": g(20.0), "running": true}),
            "docker system df",
        ),
        ..Default::default()
    }
}

fn windows_state() -> crate::state::State {
    crate::state::State {
        started_ms: 1,
        host_storage: Module::ok(
            json!({
                "volumes": [{"letter": "C", "kind": "fixed", "label": VOLUME_LABEL, "total": g(500.0), "free": g(2.0),
                    "used": g(498.0), "system": true}],
                "distros": {"items": []}, "docker_disks": [], "swap_files": [], "system_files": [],
                "recycle_bin": {"bytes": 0}
            }),
            "volumes",
        ),
        host_fast: Module::ok(
            json!({
                "cpu": {"total": 99.0, "cores": [99.0], "temps_c": []},
                "memory": {"total": g(16.0), "available": g(0.2), "in_use": g(15.8), "load_pct": 99.0},
            }),
            "pdh",
        ),
        ..Default::default()
    }
}

/// Everything the daemon renders for this state: the dashboard JSON, the fix
/// list, and every activity-log message, in one language.
fn render_all(mode: Mode, lang: &str) -> Value {
    let tmp = Tmp::new("names");
    let c = ctx(&tmp, mode, "");
    let st = match mode {
        Mode::Windows => windows_state(),
        _ => unix_state(mode),
    };
    *c.state.write().unwrap() = st;
    crate::i18n::with_lang(lang, || {
        let state = crate::server::state_json(&c, true);
        let (an, ex) = crate::collector::current_analysis(&c);
        let st = c.state.read().unwrap().clone();
        let plans = crate::actions::catalog(&st, &an, &ex, &c.cfg, mode);
        let args = json!({
            "mode": mode.id(), "title": {"en": "Sample fix", "id": "Perbaikan contoh"},
            "job": "scan_unix", "result": {"files": 10, "ms": 1000}, "error": "boom", "pid": 1,
            "secs": 6, "run": 1, "id": "disk-low", "was": "critical", "command": "cmd",
            "backup": "b", "ok": true, "message": "m", "detail": "d"
        });
        let keys = [
            "collector.started",
            "job.done",
            "job.failed",
            "history.write_failed",
            "alert.raised",
            "alert.resolved",
            "action.approved",
            "action.cancelled",
            "action.skipped",
            "action.running",
            "action.done",
            "action.failed",
        ];
        let events: Vec<Value> = keys
            .iter()
            .map(|k| {
                let (t, d) = crate::events::render(k, &args).unwrap_or_default();
                json!({"key": k, "title": t, "detail": d})
            })
            .collect();
        json!({"state": state, "plans": plans, "events": events})
    })
}

#[test]
fn the_test_state_really_produces_alerts_and_fixes() {
    // Guard against a vacuous pass: the checks below only mean something
    // when the daemon has plenty to say.
    let v = render_all(Mode::Linux, "en");
    let alerts = v["state"]["alerts"].as_array().map(Vec::len).unwrap_or(0);
    assert!(alerts >= 4, "only {alerts} alerts; state shape drifted?");
    let plans = v["plans"].as_array().map(Vec::len).unwrap_or(0);
    assert!(plans >= 2, "only {plans} fixes");
    let mut s = Vec::new();
    strings(&v, "$", &mut s);
    assert!(s.len() > 100, "only {} strings", s.len());
}

#[test]
fn linux_and_macos_never_mention_windows_or_wsl_in_either_language() {
    let mut bad = Vec::new();
    for mode in [Mode::Linux, Mode::MacOs] {
        for lang in ["en", "id"] {
            let v = render_all(mode, lang);
            for l in leaks(&v, &WINDOWS_WORDS, true) {
                bad.push(format!("[{} {lang}] {l}", mode.id()));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "Windows/WSL words in non-Windows output:\n{}",
        bad.join("\n")
    );
}

#[test]
fn windows_without_wsl_never_mentions_wsl() {
    let mut bad = Vec::new();
    for lang in ["en", "id"] {
        let v = render_all(Mode::Windows, lang);
        for l in leaks(&v, &["wsl", "ubuntu"], false) {
            bad.push(format!("[windows {lang}] {l}"));
        }
    }
    assert!(
        bad.is_empty(),
        "WSL words on Windows without WSL:\n{}",
        bad.join("\n")
    );
}

#[test]
fn the_system_volume_name_comes_from_the_data() {
    for mode in [Mode::Linux, Mode::MacOs, Mode::Windows] {
        let v = render_all(mode, "en");
        let mut all = Vec::new();
        strings(&v, "$", &mut all);
        assert!(
            all.iter().any(|(_, s)| s.contains(VOLUME_LABEL)),
            "[{}] no text names the system volume from the data ({VOLUME_LABEL})",
            mode.id()
        );
    }
}

#[test]
fn both_languages_say_the_same_things_without_empty_text() {
    for mode in [Mode::Linux, Mode::MacOs, Mode::Windows] {
        let en = render_all(mode, "en");
        let id = render_all(mode, "id");
        // Same alerts and fixes, same ids and levels (API ids stay English).
        let ids = |v: &Value, k: &str| -> Vec<String> {
            v.pointer(k)
                .and_then(|a| a.as_array())
                .map(|a| {
                    a.iter()
                        .map(|x| format!("{}/{}", x["id"], x["level"]))
                        .collect()
                })
                .unwrap_or_default()
        };
        assert_eq!(
            ids(&en, "/state/alerts"),
            ids(&id, "/state/alerts"),
            "{}",
            mode.id()
        );
        assert_eq!(
            en["plans"].as_array().map(Vec::len),
            id["plans"].as_array().map(Vec::len)
        );
        for p in en["plans"].as_array().unwrap() {
            for k in ["title", "summary", "impact", "undo"] {
                assert!(!p[k].as_str().unwrap_or("").is_empty(), "{} {k}", p["id"]);
            }
            assert!(["low", "medium", "high"].contains(&p["risk"].as_str().unwrap_or("")));
        }
        for a in en["state"]["alerts"].as_array().unwrap() {
            assert!(["critical", "watch", "info", "healthy"]
                .contains(&a["level"].as_str().unwrap_or("")));
        }
        // The Indonesian text differs from English for the log messages.
        for (e, i) in en["events"]
            .as_array()
            .unwrap()
            .iter()
            .zip(id["events"].as_array().unwrap())
        {
            if e["key"] != "alert.raised" {
                assert_ne!(e["title"], i["title"], "{} is not translated", e["key"]);
            }
            assert!(!i["title"].as_str().unwrap_or("").is_empty());
        }
    }
}
