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

/// A stored tool or helper error in plain words (cause + action) in the
/// current language; the raw text is the row's `technical` value.
fn plain_error(v: &Value) -> String {
    crate::errors::explain(&s(v)).text()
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
        return tr_n!(
            files,
            "{} file in {} s",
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
            match a["mode"].as_str() {
                Some(m) => {
                    // Mode name in words ("WSL mode"), never the lowercase id.
                    let m = mode.map(|x| x.label()).unwrap_or(m);
                    tr!("Process {}, {m} mode.", "Proses {}, mode {m}.", a["pid"])
                }
                None => tr!("Process {}.", "Proses {}.", a["pid"]),
            },
        ),
        "helper.restarted" => (
            tr!(
                "Restarted the Windows helper",
                "Helper Windows dinyalakan ulang"
            ),
            tr!(
                "It stopped answering, so Kestrel ended it and started a new one.",
                "Helper berhenti merespons, jadi Kestrel menghentikannya dan menyalakan yang baru."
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
            plain_error(&a["error"]),
        ),
        "history.write_failed" => (
            tr!("Could not write history", "Riwayat tidak bisa ditulis"),
            plain_error(&a["error"]),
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
            tr_n!(
                n(&a["secs"]),
                "Starts in {} second; Cancel stops it.",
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
            tr!(
                "Restored from the backup kept when the fix ran.",
                "Dipulihkan dari cadangan yang disimpan saat perbaikan berjalan."
            ),
        ),
        "action.skipped" => (
            if a["title"].is_null() {
                tr!("Skipped a suggested fix", "Satu saran perbaikan dilewati")
            } else {
                tr!("Skipped: {}", "Dilewati: {}", s(&a["title"]))
            },
            tr!(
                "The fix no longer applied when it was due to run.",
                "Perbaikan tidak lagi berlaku saat akan dijalankan."
            ),
        ),
        "action.running" => (
            tr!("Running: {}", "Berjalan: {}", s(&a["title"])),
            tr!(
                "Started after the countdown.",
                "Dimulai setelah hitungan mundur."
            ),
        ),
        "action.done" => (
            tr!("Done: {}", "Selesai: {}", s(&a["title"])),
            crate::errors::plain_result(&s(&a["result"])).0,
        ),
        "action.external" => (
            tr!(
                "Handed to Windows: {}",
                "Diserahkan ke Windows: {}",
                s(&a["title"])
            ),
            crate::errors::plain_result(&s(&a["result"])).0,
        ),
        "action.failed" => (
            tr!("Failed: {}", "Gagal: {}", s(&a["title"])),
            plain_error(&a["error"]),
        ),
        "action.interrupted" => (
            tr!("Interrupted: {}", "Terputus: {}", s(&a["title"])),
            tr!(
                "Kestrel stopped while this fix was running (run {}). It may not have finished.",
                "Kestrel berhenti saat perbaikan ini berjalan (run {}). Mungkin belum selesai.",
                a["run"]
            ),
        ),
        "action.timed_out" => (
            tr!(
                "No result from Windows: {}",
                "Tidak ada hasil dari Windows: {}",
                s(&a["title"])
            ),
            tr!(
                "The script sent no result within {} hours (run {}). It may have been closed or failed.",
                "Skrip tidak mengirim hasil dalam {} jam (run {}). Mungkin ditutup atau gagal.",
                a["hours"],
                a["run"]
            ),
        ),
        "action.script_done" => (
            if a["ok"] == true {
                tr!("Windows script finished", "Skrip Windows selesai")
            } else {
                tr!("Windows script failed", "Skrip Windows gagal")
            },
            if a["ok"] == true {
                crate::errors::plain_result(&s(&a["message"])).0
            } else {
                plain_error(&a["message"])
            },
        ),
        _ => return None,
    })
}

/// The failure behind a row, for keys that carry tool or helper error text.
pub fn failure(key: &str, a: &Value) -> Option<crate::errors::Explained> {
    let raw = match key {
        "job.failed" | "action.failed" | "history.write_failed" => s(&a["error"]),
        "action.script_done" if a["ok"] != true => s(&a["message"]),
        _ => return None,
    };
    Some(crate::errors::explain(&raw))
}

/// Raw text behind a row (tool output, error, command, path) for the UI's
/// "Technical" disclosure; never part of the visible detail.
pub fn technical(key: &str, a: &Value) -> Option<String> {
    let t = match key {
        "job.failed" | "action.failed" | "history.write_failed" => s(&a["error"]),
        "action.script_done" if a["ok"] != true => s(&a["message"]),
        "action.script_done" => crate::errors::plain_result(&s(&a["message"])).1?,
        "action.done" | "action.external" => crate::errors::plain_result(&s(&a["result"])).1?,
        "action.running" => s(&a["command"]),
        "action.restored" => s(&a["backup"]),
        "alert.raised" => s(&a["technical"]),
        _ => return None,
    };
    (!t.trim().is_empty()).then_some(t)
}

/// How an activity-log row from before message keys is shown again.
#[derive(Debug, Clone)]
pub enum Legacy {
    /// The old text maps to a message key (rendered in the current language).
    Keyed(Msg),
    /// The old text matches a known sentence: (title, detail) in the current language.
    Text(String, String),
}

/// Old fixed sentences, by language, with `{}` for the values in them. The
/// output drops raw ids and file names the old texts had.
struct OldText {
    en_in: &'static [&'static str],
    id_in: &'static [&'static str],
    en: &'static str,
    id: &'static str,
    /// Every value must start with a digit (keeps short generic templates exact).
    numeric: bool,
}

const OLD_TEXTS: &[OldText] = &[
    OldText { en_in: &["Windows memory down to {}%"], id_in: &["Memory Windows tinggal {}%"], en: "Windows memory down to {}% free", id: "Memori Windows tinggal {}% bebas", numeric: false },
    OldText { en_in: &["{} available of {}."], id_in: &["Tersedia {} dari {}."], en: "{} free of {}.", id: "Bebas {} dari {}.", numeric: true },
    OldText { en_in: &["WSL holds {} that is only cache"], id_in: &["WSL menahan {} yang hanya cache"], en: "WSL is holding {} of RAM it does not need", id: "WSL menahan {} RAM yang tidak dibutuhkan", numeric: false },
    OldText {
        en_in: &["vmmemWSL is larger than the real use inside the VM; autoMemoryReclaim is not set in .wslconfig."],
        id_in: &["vmmemWSL lebih besar dari pemakaian nyata di dalam VM; autoMemoryReclaim belum diatur di .wslconfig."],
        en: "WSL holds more memory than Linux uses inside; automatic memory return is not set in WSL's settings (.wslconfig).",
        id: "WSL menahan memori lebih banyak dari yang dipakai Linux; pengembalian memori otomatis belum diatur di pengaturan WSL (.wslconfig).",
        numeric: false,
    },
    OldText { en_in: &["Commit at {}% of the limit"], id_in: &["Commit {}% dari batas"], en: "Apps were promised {}% of the memory limit", id: "Aplikasi dijanjikan {}% dari batas memori", numeric: false },
    OldText { en_in: &["{} free of {} ({}%)."], id_in: &["Bebas {} dari {} ({}%)."], en: "{} free of {} ({}%).", id: "Bebas {} dari {} ({}%).", numeric: true },
    OldText { en_in: &["{} of {}."], id_in: &["{} dari {}."], en: "{} of {}.", id: "{} dari {}.", numeric: true },
    OldText { en_in: &["Docker unavailable", "Docker is not available"], id_in: &["Docker tidak tersedia"], en: "Docker unavailable", id: "Docker tidak tersedia", numeric: false },
    OldText { en_in: &["Windows metrics unavailable"], id_in: &["Metrik Windows tidak tersedia"], en: "Host metrics unavailable", id: "Metrik host tidak tersedia", numeric: false },
    OldText { en_in: &["{} full in ±{} days", "{} full in about {} days"], id_in: &["{} penuh dalam ±{} hari"], en: "{} full in about {} days", id: "{} penuh dalam sekitar {} hari", numeric: false },
    OldText { en_in: &["{}-day trend: free space on {} falls {}/day."], id_in: &["Tren {} hari: ruang bebas {} turun {}/hari."], en: "{}-day trend: free space on {} falls {} a day.", id: "Tren {} hari: ruang bebas {} turun {} per hari.", numeric: false },
    OldText { en_in: &["Old swap.vhdx {}"], id_in: &["swap.vhdx lama {}"], en: "Old WSL swap files: {}", id: "File swap WSL lama: {}", numeric: false },
    OldText {
        en_in: &["Swap file from an earlier WSL session, not in use."],
        id_in: &["File swap dari sesi WSL sebelumnya, tidak sedang dipakai."],
        en: "Swap file from an earlier WSL session, not in use.",
        id: "File swap dari sesi WSL sebelumnya, tidak sedang dipakai.",
        numeric: false,
    },
    OldText { en_in: &["{}: {} can be reclaimed"], id_in: &["{}: {} bisa direklamasi"], en: "{} can give {} back", id: "{} bisa mengembalikan {}", numeric: false },
    OldText {
        en_in: &["{} on the host, {} really used. Compact VHDX gives it back to {}."],
        id_in: &["{} di host, {} terpakai nyata. Compact VHDX mengembalikannya ke {}."],
        en: "{} on the host, {} really used. Shrinking the disk file gives it back to {}.",
        id: "{} di host, {} terpakai nyata. Memperkecil file disk mengembalikannya ke {}.",
        numeric: false,
    },
    OldText { en_in: &["{} thinks it still has {} free"], id_in: &["{} mengira masih ada {} bebas"], en: "{} sees {} free", id: "{} melihat {} bebas", numeric: false },
    OldText {
        en_in: &["The virtual limit {} is larger than the space left on {} ({}). If {} fills up, writes inside WSL can fail."],
        id_in: &["Batas virtual {} melebihi sisa ruang {} ({}). Bila {} penuh, tulisan di WSL bisa gagal."],
        en: "WSL may grow to {}, more than the space left on {} ({}). If {} fills up, saving files inside WSL fails.",
        id: "WSL bisa tumbuh sampai {}, lebih dari sisa ruang {} ({}). Bila {} penuh, penyimpanan data di WSL gagal.",
        numeric: false,
    },
    OldText { en_in: &["Disk {} almost full"], id_in: &["Disk {} hampir penuh"], en: "Disk {} almost full", id: "Disk {} hampir penuh", numeric: false },
    OldText { en_in: &["Temperature {} °C"], id_in: &["Suhu {} °C"], en: "CPU area at {} °C", id: "Area CPU {} °C", numeric: false },
    OldText { en_in: &["Thermal zone {}."], id_in: &["Zona termal {}."], en: "Measured by the CPU area sensor.", id: "Diukur oleh sensor area CPU.", numeric: false },
    OldText { en_in: &["Approved: Set autoMemoryReclaim=dropCache"], id_in: &["Disetujui: Atur autoMemoryReclaim=dropCache"], en: "Approved: Return idle WSL memory to Windows", id: "Disetujui: Kembalikan memori WSL yang menganggur ke Windows", numeric: false },
    OldText {
        en_in: &["Set autoMemoryReclaim=dropCache"],
        id_in: &["Atur autoMemoryReclaim=dropCache"],
        en: "Return idle WSL memory to Windows",
        id: "Kembalikan memori WSL yang menganggur ke Windows",
        numeric: false,
    },
    OldText { en_in: &["starts in {} seconds; Undo cancels"], id_in: &["mulai dalam {} detik; Undo membatalkan"], en: "Starts in {} seconds; Cancel stops it.", id: "Mulai dalam {} detik; Batalkan menghentikannya.", numeric: false },
    OldText { en_in: &["Done: Storage Cleaner report"], id_in: &["Selesai: laporan Storage Cleaner"], en: "Done: Storage Cleaner report", id: "Selesai: laporan Storage Cleaner", numeric: false },
    OldText { en_in: &["auto rules ±{}"], id_in: &["aturan auto ±{}"], en: "auto rules would free about {}", id: "aturan otomatis membebaskan sekitar {}", numeric: false },
];

/// Values in `text` at the `{}` places of `tpl`, or `None` if it does not match.
fn match_tpl(tpl: &str, text: &str) -> Option<Vec<String>> {
    let parts: Vec<&str> = tpl.split("{}").collect();
    let mut rest = text.strip_prefix(parts[0])?;
    let mut caps = Vec::new();
    for (i, lit) in parts.iter().enumerate().skip(1) {
        let last = i == parts.len() - 1;
        let at = if last {
            if !rest.ends_with(lit) || rest.len() < lit.len() {
                return None;
            }
            rest.len() - lit.len()
        } else if lit.is_empty() {
            return None;
        } else {
            rest.find(lit)?
        };
        if at == 0 {
            return None;
        }
        caps.push(rest[..at].to_string());
        rest = &rest[at + lit.len()..];
    }
    (caps.len() + 1 == parts.len() && (parts.len() > 1 || rest.is_empty())).then_some(caps)
}

/// Put `vals` into the `{}` places of `tpl`.
fn fill(tpl: &str, vals: &[String]) -> String {
    let mut out = String::new();
    let mut it = vals.iter();
    for (i, part) in tpl.split("{}").enumerate() {
        if i > 0 {
            out.push_str(it.next().map(String::as_str).unwrap_or(""));
        }
        out.push_str(part);
    }
    out
}

/// "4,5 GiB" ↔ "4.5 GiB": swap the separators of a leading number when the
/// old text was written in the other language.
fn swap_number(v: &str) -> String {
    let (num, unit) = v.split_at(v.find(' ').unwrap_or(v.len()));
    if num.is_empty()
        || !num
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == ',')
    {
        return v.to_string();
    }
    let n: String = num
        .chars()
        .map(|c| match c {
            '.' => ',',
            ',' => '.',
            c => c,
        })
        .collect();
    format!("{n}{unit}")
}

/// One old sentence in the current language, or `None` if it is not known.
pub fn old_text(text: &str) -> Option<String> {
    let id_now = crate::i18n::is_id();
    for o in OLD_TEXTS {
        for (tpls, was_id) in [(o.en_in, false), (o.id_in, true)] {
            for tpl in tpls {
                if let Some(mut vals) = match_tpl(tpl, text) {
                    if o.numeric
                        && !vals
                            .iter()
                            .all(|v| v.starts_with(|c: char| c.is_ascii_digit()))
                    {
                        continue;
                    }
                    if was_id != id_now {
                        vals = vals.iter().map(|v| swap_number(v)).collect();
                    }
                    return Some(fill(if id_now { o.id } else { o.en }, &vals));
                }
            }
        }
    }
    None
}

/// Level word of an old row ("pantau", "watch", "kritis"…) as a level id.
fn old_level(word: &str) -> &'static str {
    match word {
        "critical" | "kritis" => "critical",
        "watch" | "pantau" | "on watch" | "dipantau" => "watch",
        _ => "info",
    }
}

/// First number in `s` without separators ("1.234 file" → 1234).
fn first_number(s: &str) -> Option<f64> {
    let digits: String = s
        .split_whitespace()
        .find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit()))?
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// Read a row stored before message keys existed: map it to a key when the
/// old wording is known, else translate a known sentence; `None` keeps it as stored.
pub fn legacy(title: &str, detail: &str) -> Option<Legacy> {
    // "Resolved" rows: the old detail held the alert id and level.
    let resolved = ["Teratasi", "Resolved"]
        .iter()
        .any(|w| title == *w || title.starts_with(&format!("{w}:")));
    if resolved {
        // "mem-low (pantau)" or "Was on watch. (mem-low)" / "Sebelumnya dipantau. (vm-cache)".
        let open = detail.rfind('(')?;
        let inner = detail[open + 1..].trim_end_matches(['.', ')']);
        let head = detail[..open].trim().trim_end_matches('.');
        let (id, was) = if head.contains(' ') || head.is_empty() {
            let lvl = head.rsplit(' ').next().unwrap_or("");
            (inner, old_level(lvl))
        } else {
            (head, old_level(inner))
        };
        return Some(Legacy::Keyed(Msg::new(
            "alert.resolved",
            json!({"id": id, "was": was}),
        )));
    }
    if [
        "Collector dimulai",
        "Pengumpul dimulai",
        "Collector started",
    ]
    .contains(&title)
    {
        let pid = first_number(detail)?;
        let mode = detail.split(" · ").nth(1);
        return Some(Legacy::Keyed(Msg::new(
            "collector.started",
            json!({"pid": pid as u64, "mode": mode}),
        )));
    }
    if ["Dibatalkan sebelum berjalan", "Cancelled before it ran"].contains(&title) {
        let run = first_number(detail.trim_start_matches(|c: char| !c.is_ascii_digit()))?;
        return Some(Legacy::Keyed(Msg::new(
            "action.cancelled",
            json!({"run": run as u64}),
        )));
    }
    if ["Gagal: docker system df", "Failed: docker system df"].contains(&title) {
        return Some(Legacy::Keyed(Msg::new(
            "job.failed",
            json!({"job": "docker_df", "error": detail}),
        )));
    }
    let scan = match title {
        "Selesai: pindai folder Windows" | "Done: Windows folder scan" => {
            Some(("scan_windows", Some("wsl")))
        }
        "Selesai: pindai folder WSL" | "Done: WSL folder scan" => Some(("scan_unix", Some("wsl"))),
        "Selesai: scan folder" | "Done: folder scan" => Some(("scan_unix", None)),
        _ => None,
    };
    if let Some((job, mode)) = scan {
        // "1.234 file dalam 81 detik": files, then seconds.
        let files = detail.split(" dalam ").next().and_then(first_number);
        let secs = detail
            .rsplit_once(' ')
            .and_then(|(a, _)| a.rsplit(' ').next())
            .and_then(first_number);
        let result = match (files, secs) {
            (Some(f), Some(s)) => json!({"files": f, "ms": s * 1000.0}),
            _ => json!({}),
        };
        return Some(Legacy::Keyed(Msg::new(
            "job.done",
            json!({"job": job, "mode": mode, "result": result}),
        )));
    }
    let t = old_text(title);
    let d = old_text(detail);
    if t.is_none() && d.is_none() {
        return None;
    }
    Some(Legacy::Text(
        t.unwrap_or_else(|| title.to_string()),
        d.unwrap_or_else(|| detail.to_string()),
    ))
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
    fn job_errors_are_plain_in_both_languages_with_raw_in_technical() {
        let v = json!({"job": "disk_health", "mode": "linux", "error": "smartctl not installed (install smartmontools)"});
        let d = crate::i18n::with_lang("id", || render("job.failed", &v).unwrap().1);
        assert!(d.starts_with("Kesehatan disk butuh smartmontools"), "{d}");
        let raw =
            "docker.exe exit 1: <3>WSL (332 - ) ERROR: UtilAcceptVsock:271: accept4 failed 110";
        let v = json!({"job": "docker_df", "error": raw});
        let d = crate::i18n::with_lang("en", || render("job.failed", &v).unwrap().1);
        assert!(d.starts_with("Docker Desktop did not answer."), "{d}");
        assert_eq!(technical("job.failed", &v).as_deref(), Some(raw));
        let d = crate::i18n::with_lang("en", || {
            render("job.failed", &json!({"job": "x", "error": "boom"}))
                .unwrap()
                .1
        });
        assert!(
            d.starts_with("Something went wrong"),
            "unknown errors get a plain cause: {d}"
        );
        assert_eq!(
            failure("job.failed", &json!({"error": "boom"}))
                .unwrap()
                .level,
            "watch"
        );
    }

    #[test]
    fn fix_rows_keep_commands_and_paths_out_of_the_detail() {
        let run = json!({"title": "x", "command": "wsl.exe --manage Ubuntu --set-sparse true"});
        let d = crate::i18n::with_lang("en", || render("action.running", &run).unwrap().1);
        assert_eq!(d, "Started after the countdown.");
        assert_eq!(technical("action.running", &run).unwrap(), run["command"]);
    }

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
    fn interrupted_run_text() {
        let a = json!({"run": 12, "title": "Shrink the disk"});
        let (t, d) = crate::i18n::with_lang("en", || render("action.interrupted", &a).unwrap());
        assert_eq!(t, "Interrupted: Shrink the disk");
        assert!(d.contains("(run 12)"), "{d}");
        let (t, _) = crate::i18n::with_lang("id", || render("action.interrupted", &a).unwrap());
        assert_eq!(t, "Terputus: Shrink the disk");
    }

    #[test]
    fn timed_out_run_text() {
        let a = json!({"run": 4, "title": "Compact", "hours": 2});
        let (t, d) = crate::i18n::with_lang("en", || render("action.timed_out", &a).unwrap());
        assert_eq!(t, "No result from Windows: Compact");
        assert!(d.contains("within 2 hours (run 4)"), "{d}");
        let (_, d) = crate::i18n::with_lang("id", || render("action.timed_out", &a).unwrap());
        assert!(d.contains("dalam 2 jam (run 4)"), "{d}");
    }

    #[test]
    fn helper_restart_text() {
        let a = json!({"count": 1});
        let (t, _) = crate::i18n::with_lang("en", || render("helper.restarted", &a).unwrap());
        assert_eq!(t, "Restarted the Windows helper");
        let (t, _) = crate::i18n::with_lang("id", || render("helper.restarted", &a).unwrap());
        assert_eq!(t, "Helper Windows dinyalakan ulang");
    }

    #[test]
    fn resolved_alert_text() {
        crate::i18n::set("en");
        let (t, d) = render("alert.resolved", &json!({"id": "vm-cache", "was": "watch"})).unwrap();
        assert_eq!(t, "Resolved: WSL cache back under threshold");
        assert_eq!(d, "Was a warning.");
    }
}
