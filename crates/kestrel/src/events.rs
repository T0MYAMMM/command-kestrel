//! Activity-log messages. New events are stored as a message key plus values
//! and turned into text when they are read, so the log follows the language
//! switch. Values that are already text (alert and plan titles) are stored in
//! both languages (`{"en", "id"}`); error output from tools stays as it came.
//! Rows written before keys existed have no key and are shown as stored.

use serde_json::{json, Value};

use crate::i18n::pick;
use crate::platform::Mode;
use crate::util::{fmt_bytes, fmt_num};

/// One log message: a key from [`render`] and its values.
#[derive(Debug, Clone)]
pub struct Msg {
    pub key: &'static str,
    pub args: Value,
}

impl Msg {
    pub fn new(key: &'static str, args: Value) -> Self {
        Self { key, args }
    }
}

fn s(v: &Value) -> String {
    pick(v)
}

fn n(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

/// Name of a background job for the log ("WSL folder scan", "SSD health check").
pub fn job_label(job: &str, mode: Option<Mode>) -> String {
    match job {
        "scan_windows" => tr!("Windows folder scan", "pemindaian folder Windows"),
        "scan_unix" => match mode {
            Some(Mode::Wsl) => tr!("WSL folder scan", "pemindaian folder WSL"),
            Some(Mode::MacOs) => tr!("home folder scan", "pemindaian folder home"),
            _ => tr!("folder scan", "pemindaian folder"),
        },
        "disk_health" => tr!("SSD health check", "cek kesehatan SSD"),
        "cleaner_report" => tr!("Storage Cleaner report", "laporan Storage Cleaner"),
        "docker_df" => tr!("Docker usage check", "cek pemakaian Docker"),
        other => other.to_string(),
    }
}

/// Text for what a finished job found (`{"files", "ms"}`, `{"auto_bytes"}` or `{}`).
pub fn job_result(result: &Value) -> String {
    if let Some(files) = result["files"].as_f64() {
        return tr!(
            "{} files in {} s",
            "{} file dalam {} dtk",
            fmt_num(files, 0),
            fmt_num(n(&result["ms"]) / 1000.0, 0)
        );
    }
    if let Some(b) = result["auto_bytes"].as_f64() {
        return tr!(
            "auto rules would free about {}",
            "aturan otomatis membebaskan sekitar {}",
            fmt_bytes(b)
        );
    }
    tr!("Finished.", "Selesai.")
}

/// Title and detail for a stored message in the current language; `None` for
/// an unknown key (the stored text is used then).
pub fn render(key: &str, a: &Value) -> Option<(String, String)> {
    let mode = a["mode"].as_str().and_then(Mode::parse);
    Some(match key {
        "collector.started" => (
            tr!("Kestrel started", "Kestrel dimulai"),
            tr!(
                "Process {}, {} mode.",
                "Proses {}, mode {}.",
                a["pid"],
                a["mode"].as_str().unwrap_or("?")
            ),
        ),
        "job.done" => (
            tr!(
                "Done: {}",
                "Selesai: {}",
                job_label(a["job"].as_str().unwrap_or(""), mode)
            ),
            job_result(&a["result"]),
        ),
        "job.failed" => (
            tr!(
                "Failed: {}",
                "Gagal: {}",
                job_label(a["job"].as_str().unwrap_or(""), mode)
            ),
            s(&a["error"]),
        ),
        "history.write_failed" => (
            tr!("Could not write history", "Riwayat tidak bisa ditulis"),
            s(&a["error"]),
        ),
        "alert.raised" => (s(&a["title"]), s(&a["detail"])),
        "alert.resolved" => {
            let id = a["id"].as_str().unwrap_or("");
            let was = match a["was"].as_str().unwrap_or("") {
                "critical" => tr!("Was critical.", "Sebelumnya kritis."),
                "watch" => tr!("Was a warning.", "Sebelumnya perlu dicek."),
                _ => tr!("Was info.", "Sebelumnya info."),
            };
            (
                tr!(
                    "Resolved: {}",
                    "Teratasi: {}",
                    crate::analysis::resolved_subject(id)
                ),
                was,
            )
        }
        "action.approved" => (
            tr!("Approved: {}", "Disetujui: {}", s(&a["title"])),
            tr!(
                "Starts in {} seconds; Cancel stops it.",
                "Mulai dalam {} detik; Batalkan menghentikannya.",
                a["secs"]
            ),
        ),
        "action.cancelled" => (
            tr!("Cancelled before it ran", "Dibatalkan sebelum berjalan"),
            tr!("Run {}.", "Run {}.", a["run"]),
        ),
        "action.restored" => (
            tr!(
                "Undone: .wslconfig restored",
                "Dikembalikan: .wslconfig dipulihkan"
            ),
            s(&a["backup"]),
        ),
        "action.skipped" => (
            tr!(
                "Skipped: {}",
                "Dilewati: {}",
                a["action_id"].as_str().unwrap_or("")
            ),
            tr!(
                "The fix no longer applied when it was due to run.",
                "Perbaikan tidak lagi berlaku saat akan dijalankan."
            ),
        ),
        "action.running" => (
            tr!("Running: {}", "Berjalan: {}", s(&a["title"])),
            s(&a["command"]),
        ),
        "action.done" => (
            tr!("Done: {}", "Selesai: {}", s(&a["title"])),
            s(&a["result"]),
        ),
        "action.external" => (
            tr!(
                "Handed to Windows: {}",
                "Diserahkan ke Windows: {}",
                s(&a["title"])
            ),
            s(&a["result"]),
        ),
        "action.failed" => (
            tr!("Failed: {}", "Gagal: {}", s(&a["title"])),
            s(&a["error"]),
        ),
        "action.script_done" => (
            if a["ok"] == true {
                tr!("Windows script finished", "Skrip Windows selesai")
            } else {
                tr!("Windows script failed", "Skrip Windows gagal")
            },
            s(&a["message"]),
        ),
        _ => return None,
    })
}

/// Message for a job that finished.
pub fn job_done(job: &str, mode: Mode, result: Value) -> Msg {
    Msg::new(
        "job.done",
        json!({"job": job, "mode": mode.id(), "result": result}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_render_in_both_languages() {
        let m = job_done(
            "scan_unix",
            Mode::Wsl,
            json!({"files": 3032267, "ms": 81000}),
        );
        crate::i18n::set("en");
        let (t, d) = render(m.key, &m.args).unwrap();
        assert_eq!(t, "Done: WSL folder scan");
        assert_eq!(d, "3,032,267 files in 81 s");
        crate::i18n::set("id");
        let (t, d) = render(m.key, &m.args).unwrap();
        assert_eq!(t, "Selesai: pemindaian folder WSL");
        assert_eq!(d, "3.032.267 file dalam 81 dtk");
        crate::i18n::set("en");
    }

    #[test]
    fn scan_label_follows_platform() {
        crate::i18n::set("en");
        assert_eq!(job_label("scan_unix", Some(Mode::Linux)), "folder scan");
        assert_eq!(
            job_label("scan_unix", Some(Mode::MacOs)),
            "home folder scan"
        );
    }

    #[test]
    fn bilingual_values_and_unknown_keys() {
        let args = json!({"title": crate::i18n::both(|| tr!("Shrink the disk", "Perkecil disk")), "secs": 6});
        crate::i18n::set("id");
        let (t, d) = render("action.approved", &args).unwrap();
        assert_eq!(t, "Disetujui: Perkecil disk");
        assert!(d.contains("6 detik"), "{d}");
        crate::i18n::set("en");
        let (t, _) = render("action.approved", &args).unwrap();
        assert_eq!(t, "Approved: Shrink the disk");
        assert!(render("no.such.key", &args).is_none());
    }

    #[test]
    fn resolved_alert_text() {
        crate::i18n::set("en");
        let (t, d) = render("alert.resolved", &json!({"id": "vm-cache", "was": "watch"})).unwrap();
        assert_eq!(t, "Resolved: WSL cache back under threshold");
        assert_eq!(d, "Was a warning.");
    }
}
