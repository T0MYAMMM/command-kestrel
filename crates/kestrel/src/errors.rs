//! One place that turns error text from tools and helpers (docker.exe, wsl.exe,
//! smartctl, powershell.exe, the Windows helper, SQLite…) into a plain cause and
//! one action in the current language. The raw text is kept as `technical`; the
//! UI shows it only under a "Technical" disclosure, never as the visible line.
//!
//! Every error string the daemon writes itself is recognised here in both
//! languages, so a row stored in one language reads in the other one too.

use serde_json::{json, Value};

/// A failure in words.
#[derive(Debug, Clone, PartialEq)]
pub struct Explained {
    /// Stable id of the kind of failure ("docker_no_answer", "unknown"…).
    pub code: &'static str,
    /// What happened, in plain words.
    pub cause: String,
    /// The one thing to do (or "nothing to do" in words).
    pub action: String,
    /// A few words for status lines ("needs smartmontools").
    pub short: String,
    /// Event level: `info` for expected, optional or passing failures (shown
    /// neutral), `watch` for the rest.
    pub level: &'static str,
    /// The text exactly as the tool or helper wrote it.
    pub raw: String,
}

impl Explained {
    /// Cause and action as one line.
    pub fn text(&self) -> String {
        format!("{} {}", self.cause, self.action)
    }

    /// The API shape: `{code, cause, action, short, text, technical}`.
    pub fn json(&self) -> Value {
        json!({
            "code": self.code,
            "cause": self.cause,
            "action": self.action,
            "short": self.short,
            "text": self.text(),
            "technical": self.raw,
        })
    }
}

/// Program names in raw text, in words.
fn tool_name(low: &str) -> Option<&'static str> {
    [
        ("docker", "Docker"),
        ("wsl.exe", "WSL"),
        ("powershell", "PowerShell"),
        ("smartctl", "smartctl"),
        ("kestrel.exe", "the Windows helper"),
        ("helper", "the Windows helper"),
    ]
    .iter()
    .find(|(k, _)| low.contains(k))
    .map(|(_, v)| *v)
}

fn has(low: &str, words: &[&str]) -> bool {
    words.iter().any(|w| low.contains(w))
}

/// Explain one raw error. Unknown text gets a general cause and keeps its raw
/// text for the Technical disclosure.
pub fn explain(raw: &str) -> Explained {
    let raw = raw.trim();
    let low = raw.to_lowercase();
    let mac = cfg!(target_os = "macos");
    let mk =
        |code: &'static str, level: &'static str, cause: String, action: String, short: String| {
            Explained {
                code,
                cause,
                action,
                short,
                level,
                raw: raw.to_string(),
            }
        };
    let missing = has(
        &low,
        &[
            "no such file",
            "not found",
            "is not recognized",
            "cannot find the file",
            "belum terpasang",
            "not installed",
        ],
    );
    let timeout = has(&low, &["timeout", "timed out", "time out"]);

    // smartctl / disk health
    if low.contains("smartctl") && missing {
        return mk(
            "smartctl_missing",
            "info",
            tr!(
                "Disk health needs smartmontools, which is not installed.",
                "Kesehatan disk butuh smartmontools, yang belum terpasang."
            ),
            if mac {
                tr!(
                    "Install it with: brew install smartmontools",
                    "Pasang dengan: brew install smartmontools"
                )
            } else {
                tr!(
                    "Install it with: sudo apt install smartmontools (or your distro's package manager)",
                    "Pasang dengan: sudo apt install smartmontools (atau pengelola paket distro Anda)"
                )
            },
            tr!("needs smartmontools", "butuh smartmontools"),
        );
    }
    if low.contains("smartctl")
        && has(
            &low,
            &[
                "permission denied",
                "operation not permitted",
                "access denied",
            ],
        )
    {
        return mk(
            "smartctl_denied",
            "info",
            tr!(
                "Reading disk health needs admin (root) rights.",
                "Membaca kesehatan disk butuh hak admin (root)."
            ),
            tr!(
                "Run kestrel with rights to read disks, or ignore this card.",
                "Jalankan kestrel dengan hak membaca disk, atau abaikan kartu ini."
            ),
            tr!("needs admin rights", "butuh hak admin"),
        );
    }

    // Docker
    if low.contains("docker") {
        if missing && !has(&low, &["daemon", "vsock", "accept4", "build cache"]) {
            return mk(
                "docker_missing",
                "info",
                tr!("Docker is not installed here.", "Docker belum terpasang di sini."),
                tr!(
                    "Install Docker Desktop if you use Docker; otherwise there is nothing to do.",
                    "Pasang Docker Desktop bila Anda memakai Docker; selain itu tidak ada yang perlu dilakukan."
                ),
                tr!("Docker not installed", "Docker belum terpasang"),
            );
        }
        if low.contains("build cache") {
            return mk(
                "docker_build_cache",
                "info",
                tr!(
                    "Docker Desktop could not count its build cache.",
                    "Docker Desktop tidak bisa menghitung cache build-nya."
                ),
                tr!(
                    "Restarting Docker Desktop usually clears this; the check runs again on its own.",
                    "Menyalakan ulang Docker Desktop biasanya membereskan ini; pengecekan berjalan lagi sendiri."
                ),
                tr!("Docker error", "error Docker"),
            );
        }
        if timeout
            || has(
                &low,
                &[
                    "vsock",
                    "accept4",
                    "cannot connect to the docker daemon",
                    "error during connect",
                    "docker_engine",
                    "is the docker daemon running",
                    "pipe/docker",
                    "docker desktop is",
                    "exit ",
                ],
            )
        {
            return mk(
                "docker_no_answer",
                "info",
                tr!("Docker Desktop did not answer.", "Docker Desktop tidak menjawab."),
                tr!(
                    "Start Docker Desktop (or wait until it has started), then press Check Docker usage.",
                    "Nyalakan Docker Desktop (atau tunggu sampai menyala), lalu tekan Cek pemakaian Docker."
                ),
                tr!("Docker did not answer", "Docker tidak menjawab"),
            );
        }
    }

    // The Windows helper
    if has(
        &low,
        &["windows helper not found", "helper windows tidak ditemukan"],
    ) {
        return mk(
            "helper_missing",
            "watch",
            tr!(
                "The Windows helper (kestrel.exe) is missing.",
                "Helper Windows (kestrel.exe) tidak ada."
            ),
            tr!(
                "Build it with make build in the checkout, then restart kestrel.",
                "Build dengan make build di folder sumber, lalu jalankan ulang kestrel."
            ),
            tr!("helper missing", "helper tidak ada"),
        );
    }
    if has(&low, &["helper timeout"]) {
        return mk(
            "helper_timeout",
            "info",
            tr!(
                "The Windows side did not answer in time.",
                "Sisi Windows tidak menjawab tepat waktu."
            ),
            tr!(
                "It usually recovers within a minute; nothing to do.",
                "Biasanya pulih dalam satu menit; tidak ada yang perlu dilakukan."
            ),
            tr!("Windows did not answer", "Windows tidak menjawab"),
        );
    }
    if has(
        &low,
        &[
            "helper not running",
            "helper tidak berjalan",
            "helper exited",
            "helper berhenti",
            "helper write failed",
            "gagal menulis ke helper",
            "helper stdout closed",
            "stdout helper tertutup",
            "helper stopped answering",
            "helper berhenti merespons",
            "could not start helper",
            "helper tidak bisa dijalankan",
            "helper error",
            "error helper",
            "helper starting",
        ],
    ) {
        return mk(
            "helper_down",
            "info",
            tr!("The Windows helper stopped.", "Helper Windows berhenti."),
            tr!(
                "Kestrel starts it again on its own within a minute.",
                "Kestrel menyalakannya lagi sendiri dalam satu menit."
            ),
            tr!("helper restarting", "helper dinyalakan ulang"),
        );
    }

    // UAC and rights
    if has(
        &low,
        &[
            "uac declined",
            "uac ditolak",
            "canceled by the user",
            "cancelled by the user",
            "1223",
        ],
    ) {
        return mk(
            "uac_declined",
            "info",
            tr!(
                "The Windows admin prompt (UAC) was declined, so nothing was run.",
                "Permintaan admin Windows (UAC) ditolak, jadi tidak ada yang dijalankan."
            ),
            tr!(
                "Press Review again and choose Yes when Windows asks.",
                "Tekan Tinjau lagi dan pilih Ya saat Windows bertanya."
            ),
            tr!("admin prompt declined", "permintaan admin ditolak"),
        );
    }
    if has(
        &low,
        &[
            "no space left",
            "disk is full",
            "not enough space",
            "os error 28",
            "os error 112",
        ],
    ) {
        return mk(
            "disk_full",
            "watch",
            tr!("The disk is full.", "Disk penuh."),
            tr!(
                "Free some space (Suggested fixes lists the biggest wins), then try again.",
                "Bebaskan sedikit ruang (Saran perbaikan memuat yang paling besar), lalu coba lagi."
            ),
            tr!("disk full", "disk penuh"),
        );
    }
    if has(&low, &["database is locked", "database is busy"]) {
        return mk(
            "db_busy",
            "info",
            tr!(
                "The history database was busy.",
                "Basis data riwayat sedang sibuk."
            ),
            tr!(
                "It is written again at the next round; nothing to do.",
                "Ditulis lagi pada putaran berikutnya; tidak ada yang perlu dilakukan."
            ),
            tr!("database busy", "basis data sibuk"),
        );
    }
    if has(
        &low,
        &[
            "being used by another process",
            "os error 32",
            "resource busy",
            "device or resource busy",
        ],
    ) {
        return mk(
            "in_use",
            "watch",
            tr!(
                "A file it needed is in use by another program.",
                "File yang dibutuhkan sedang dipakai program lain."
            ),
            tr!(
                "Close that program, then try again.",
                "Tutup program itu, lalu coba lagi."
            ),
            tr!("file in use", "file sedang dipakai"),
        );
    }
    if has(
        &low,
        &[
            "access is denied",
            "permission denied",
            "operation not permitted",
            "akses ditolak",
            "os error 5)",
            "os error 13",
            "os error 1)",
        ],
    ) {
        return mk(
            "access_denied",
            "watch",
            tr!(
                "Kestrel was not allowed to read or change a file.",
                "Kestrel tidak diizinkan membaca atau mengubah sebuah file."
            ),
            tr!(
                "Check that the file is not read-only or open elsewhere, then try again.",
                "Pastikan file itu tidak hanya-baca atau sedang dibuka di tempat lain, lalu coba lagi."
            ),
            tr!("access denied", "akses ditolak"),
        );
    }

    // WSL itself
    if has(
        &low,
        &[
            "vsock",
            "accept4",
            "wsl/service",
            "e_unexpected",
            "remote procedure call",
            "catastrophic failure",
        ],
    ) || (low.contains("wsl") && (timeout || low.contains("error:")))
    {
        return mk(
            "wsl_no_answer",
            "info",
            tr!("WSL did not answer.", "WSL tidak menjawab."),
            tr!(
                "It usually recovers within a minute; nothing to do.",
                "Biasanya pulih dalam satu menit; tidak ada yang perlu dilakukan."
            ),
            tr!("WSL did not answer", "WSL tidak menjawab"),
        );
    }

    // Messages the daemon writes itself
    if has(
        &low,
        &[
            "no cleaner_script configured",
            "cleaner_script belum diatur",
        ],
    ) {
        return mk(
            "cleaner_not_set",
            "info",
            tr!("No Storage Cleaner script is set up.", "Belum ada skrip Storage Cleaner yang diatur."),
            tr!(
                "Add its path to the config file (kestrel config shows where), or ignore this.",
                "Tambahkan path-nya ke file konfigurasi (kestrel config menunjukkan letaknya), atau abaikan ini."
            ),
            tr!("not set up", "belum diatur"),
        );
    }
    if has(
        &low,
        &[
            "unix folder scan is not available",
            "pindai folder unix tidak tersedia",
        ],
    ) {
        return mk(
            "scan_unsupported",
            "info",
            tr!(
                "The Linux folder scan does not run on Windows.",
                "Pemindaian folder Linux tidak berjalan di Windows."
            ),
            tr!("Nothing to do.", "Tidak ada yang perlu dilakukan."),
            tr!("not on this system", "tidak di sistem ini"),
        );
    }
    if has(&low, &["statvfs", "df: "]) {
        return mk(
            "disk_size_unreadable",
            "info",
            tr!(
                "The disk size could not be read.",
                "Ukuran disk tidak bisa dibaca."
            ),
            tr!(
                "It is read again at the next round; nothing to do.",
                "Dibaca lagi pada putaran berikutnya; tidak ada yang perlu dilakukan."
            ),
            tr!("not readable", "tidak terbaca"),
        );
    }
    if low.contains("/proc/meminfo") {
        return mk(
            "meminfo_unreadable",
            "info",
            tr!(
                "Linux memory could not be read.",
                "Memori Linux tidak bisa dibaca."
            ),
            tr!(
                "It is read again at the next round; nothing to do.",
                "Dibaca lagi pada putaran berikutnya; tidak ada yang perlu dilakukan."
            ),
            tr!("not readable", "tidak terbaca"),
        );
    }
    if has(&low, &["distro is not running", "distro tidak berjalan"]) {
        return mk(
            "distro_stopped",
            "info",
            tr!("This distro is not running.", "Distro ini tidak berjalan."),
            tr!(
                "Start it (open its terminal) to see its processes.",
                "Nyalakan (buka terminalnya) untuk melihat prosesnya."
            ),
            tr!("not running", "tidak berjalan"),
        );
    }
    if has(
        &low,
        &["is not supported by this build", "tidak didukung build ini"],
    ) {
        return mk(
            "unsupported_build",
            "watch",
            tr!(
                "This build cannot read this system.",
                "Build ini tidak bisa membaca sistem ini."
            ),
            tr!(
                "Use the release made for this platform.",
                "Pakai rilis yang dibuat untuk platform ini."
            ),
            tr!("not supported", "tidak didukung"),
        );
    }
    if has(
        &low,
        &[
            "stopped while this fix was running",
            "berhenti saat perbaikan ini berjalan",
        ],
    ) {
        return mk(
            "fix_interrupted",
            "watch",
            tr!(
                "Kestrel stopped while this fix was running, so it may not have finished.",
                "Kestrel berhenti saat perbaikan ini berjalan, jadi mungkin belum selesai."
            ),
            tr!(
                "Check the result, then run the fix again from Review if needed.",
                "Periksa hasilnya, lalu jalankan lagi dari Tinjau bila perlu."
            ),
            tr!("interrupted", "terputus"),
        );
    }
    if has(
        &low,
        &[
            "no result from windows within",
            "tidak ada hasil dari windows",
        ],
    ) {
        return mk(
            "windows_script_timed_out",
            "watch",
            tr!(
                "The Windows script sent no result in time; it may have been closed or failed.",
                "Skrip Windows tidak mengirim hasil tepat waktu; mungkin ditutup atau gagal."
            ),
            tr!(
                "Check Windows, then run the fix again from Review if needed.",
                "Periksa Windows, lalu jalankan lagi dari Tinjau bila perlu."
            ),
            tr!("no result from Windows", "tidak ada hasil dari Windows"),
        );
    }
    if has(&low, &["no longer applied", "tidak lagi berlaku"]) {
        return mk(
            "fix_no_longer_applies",
            "info",
            tr!(
                "The fix no longer applied when it was due to run.",
                "Perbaikan tidak lagi berlaku saat akan dijalankan."
            ),
            tr!("Nothing was changed.", "Tidak ada yang diubah."),
            tr!("skipped", "dilewati"),
        );
    }
    if low.contains("powershell")
        || has(
            &low,
            &["failed to run the script", "gagal menjalankan skrip"],
        )
    {
        return mk(
            "windows_script_failed",
            "watch",
            tr!(
                "The Windows script reported an error.",
                "Skrip Windows melaporkan error."
            ),
            tr!(
                "Technical shows its message; try again from Review once that is fixed.",
                "Bagian Teknis memuat pesannya; coba lagi dari Tinjau setelah itu dibereskan."
            ),
            tr!("script error", "error skrip"),
        );
    }

    // Any other timeout
    if timeout {
        let who = tool_name(&low).unwrap_or("A tool");
        return mk(
            "timeout",
            "info",
            if who == "A tool" {
                tr!(
                    "A tool took too long to answer.",
                    "Sebuah alat terlalu lama menjawab."
                )
            } else {
                tr!(
                    "{who} took too long to answer.",
                    "{who} terlalu lama menjawab."
                )
            },
            tr!(
                "It is tried again at the next check; nothing to do.",
                "Dicoba lagi pada pengecekan berikutnya; tidak ada yang perlu dilakukan."
            ),
            tr!("took too long", "terlalu lama"),
        );
    }

    mk(
        "unknown",
        "watch",
        tr!(
            "Something went wrong that Kestrel does not recognise.",
            "Terjadi kesalahan yang tidak dikenali Kestrel."
        ),
        tr!(
            "It is tried again at the next check; Technical shows the tool's own message.",
            "Dicoba lagi pada pengecekan berikutnya; bagian Teknis memuat pesan alat itu sendiri."
        ),
        tr!("failed", "gagal"),
    )
}

/// True when `text` reads like raw tool output rather than a sentence for
/// people: exit codes, `ERROR:`, `<3>`, errno names, timeouts with a tool name.
pub fn looks_raw(text: &str) -> bool {
    let low = text.to_lowercase();
    let pats = [
        " exit ",
        "error:",
        "accept4",
        "vsock",
        "helper timeout",
        "timeout after",
        "timeout setelah",
        "os error",
        "error response from daemon",
        "errno",
        "stack backtrace",
        ".exe:",
    ];
    if pats.iter().any(|p| low.contains(p)) {
        return true;
    }
    // "<3>WSL", "(fast)", "failed 110"
    let b = text.as_bytes();
    let angle = b
        .windows(3)
        .any(|w| w[0] == b'<' && w[1].is_ascii_digit() && w[2] == b'>');
    let failed_num = low
        .match_indices("failed ")
        .any(|(i, _)| low[i + 7..].starts_with(|c: char| c.is_ascii_digit()));
    angle || failed_num
}

/// Plain words for the result of a finished fix, plus the raw output when it
/// is tool output. Known result shapes (both languages) get their own words;
/// anything else is "Finished." with the output under Technical.
pub fn plain_result(raw: &str) -> (String, Option<String>) {
    let raw = raw.trim();
    if raw.is_empty() {
        return (tr!("Finished.", "Selesai."), None);
    }
    let low = raw.to_lowercase();
    let tech = Some(raw.to_string());
    if low.contains(" written to ") || low.contains(" ditulis ke ") {
        return (
            tr!(
                "Saved in WSL's settings (.wslconfig); takes effect after WSL restarts. A backup was kept, so Undo can restore it.",
                "Disimpan di pengaturan WSL (.wslconfig); berlaku setelah WSL dinyalakan ulang. Cadangan disimpan, jadi Kembalikan bisa memulihkannya."
            ),
            tech,
        );
    }
    if low.contains("is running on windows") || low.contains("berjalan di windows") {
        return (
            if low.contains("(admin)") {
                tr!(
                    "The script is running on Windows with admin rights; this row updates when it ends.",
                    "Skrip berjalan di Windows dengan hak admin; baris ini diperbarui saat selesai."
                )
            } else {
                tr!(
                    "The script is running on Windows; this row updates when it ends.",
                    "Skrip berjalan di Windows; baris ini diperbarui saat selesai."
                )
            },
            tech,
        );
    }
    if let Some(i) = low.find("total reclaimed space:") {
        let size = raw[i + "total reclaimed space:".len()..]
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        return (
            tr!(
                "Docker removed unused data and freed {size}.",
                "Docker menghapus data yang tidak dipakai dan membebaskan {size}."
            ),
            tech,
        );
    }
    if low.contains(" freed. ") || low.ends_with(" freed.") || low.contains(" dibebaskan.") {
        let size = raw.split(" freed.").next().unwrap_or("");
        let size = size.split(" dibebaskan.").next().unwrap_or(size).trim();
        return (
            tr!(
                "Freed {size} by deleting old WSL swap files.",
                "Membebaskan {size} dengan menghapus file swap WSL lama."
            ),
            tech,
        );
    }
    if raw.split("; ").all(|p| p.contains(": "))
        && (low.contains(": ok") || low.contains("skipped") || low.contains("dilewati"))
    {
        let names = |f: &dyn Fn(&str) -> bool| -> Vec<String> {
            raw.split("; ")
                .filter(|p| f(p))
                .filter_map(|p| p.split(": ").next().map(String::from))
                .collect()
        };
        let ok = names(&|p: &str| p.ends_with(": ok"));
        let skipped = names(&|p: &str| p.contains("skipped") || p.contains("dilewati"));
        let failed = names(&|p: &str| {
            !p.ends_with(": ok") && !p.contains("skipped") && !p.contains("dilewati")
        });
        let mut parts = Vec::new();
        if !ok.is_empty() {
            parts.push(tr!("Cleaned: {}.", "Dibersihkan: {}.", ok.join(", ")));
        }
        if !skipped.is_empty() {
            parts.push(tr!(
                "Not installed, skipped: {}.",
                "Tidak terpasang, dilewati: {}.",
                skipped.join(", ")
            ));
        }
        if !failed.is_empty() {
            parts.push(tr!(
                "Did not finish: {} (Technical shows why).",
                "Tidak selesai: {} (bagian Teknis menunjukkan sebabnya).",
                failed.join(", ")
            ));
        }
        return (parts.join(" "), if failed.is_empty() { None } else { tech });
    }
    if [
        "finished.",
        "selesai.",
        "cancelled",
        "dibatalkan",
        "restored from backup",
        "dipulihkan dari backup",
    ]
    .contains(&low.as_str())
    {
        return (
            match low.as_str() {
                "cancelled" | "dibatalkan" => tr!("Cancelled.", "Dibatalkan."),
                "restored from backup" | "dipulihkan dari backup" => {
                    tr!("Restored from the backup.", "Dipulihkan dari cadangan.")
                }
                _ => tr!("Finished.", "Selesai."),
            },
            None,
        );
    }
    (
        tr!(
            "Finished. Technical shows the tool's own output.",
            "Selesai. Bagian Teknis memuat keluaran alat itu sendiri."
        ),
        tech,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::with_lang;

    const VSOCK: &str =
        "docker.exe exit 1: <3>WSL (332 - ) ERROR: UtilAcceptVsock:271: accept4 failed 110";

    #[test]
    fn docker_vsock_failure_is_explained_in_both_languages() {
        let en = with_lang("en", || explain(VSOCK));
        assert_eq!(en.code, "docker_no_answer");
        assert_eq!(en.cause, "Docker Desktop did not answer.");
        assert!(en.action.contains("Check Docker usage"), "{}", en.action);
        assert_eq!(en.raw, VSOCK);
        assert!(!looks_raw(&en.text()), "{}", en.text());
        let id = with_lang("id", || explain(VSOCK));
        assert_eq!(id.cause, "Docker Desktop tidak menjawab.");
        assert!(id.action.contains("Cek pemakaian Docker"), "{}", id.action);
        assert_eq!(id.level, "info");
    }

    #[test]
    fn helper_timeout_reads_the_same_in_both_languages() {
        for raw in ["helper timeout (slow)", "helper timeout (fast)"] {
            let en = with_lang("en", || explain(raw));
            assert_eq!(en.code, "helper_timeout");
            assert_eq!(en.cause, "The Windows side did not answer in time.");
            let id = with_lang("id", || explain(raw));
            assert_eq!(id.cause, "Sisi Windows tidak menjawab tepat waktu.");
            assert!(!id.text().contains("helper timeout"));
        }
    }

    #[test]
    fn interrupted_and_timed_out_runs_are_explained_in_both_languages() {
        for (code, f) in [
            (
                "fix_interrupted",
                crate::actions::interrupted_text as fn() -> String,
            ),
            ("windows_script_timed_out", crate::actions::timed_out_text),
        ] {
            for stored in ["en", "id"] {
                let raw = with_lang(stored, f);
                for shown in ["en", "id"] {
                    let e = with_lang(shown, || explain(&raw));
                    assert_eq!(e.code, code, "{stored}->{shown}: {raw}");
                    assert_eq!(e.level, "watch");
                }
            }
        }
    }

    #[test]
    fn hung_helper_restart_reads_as_helper_down() {
        for raw in [
            "helper stopped answering; restarting it",
            "helper berhenti merespons; dijalankan ulang",
        ] {
            assert_eq!(
                with_lang("en", || explain(raw)).code,
                "helper_down",
                "{raw}"
            );
        }
    }

    #[test]
    fn missing_smartctl_is_info_with_a_platform_install_step() {
        for raw in [
            "smartctl not installed (install smartmontools)",
            "smartctl belum terpasang (pasang smartmontools)",
            "smartctl: No such file or directory (os error 2)",
        ] {
            let en = with_lang("en", || explain(raw));
            assert_eq!(en.code, "smartctl_missing", "{raw}");
            assert_eq!(en.level, "info");
            let want = if cfg!(target_os = "macos") {
                "brew install"
            } else {
                "apt install"
            };
            assert!(en.action.contains(want), "{}", en.action);
            let id = with_lang("id", || explain(raw));
            assert!(id.cause.starts_with("Kesehatan disk butuh smartmontools"));
            assert_eq!(id.short, "butuh smartmontools");
        }
    }

    #[test]
    fn unknown_errors_keep_their_raw_text_for_technical_only() {
        let raw = "frobnicator exit 3: ERROR: flux capacitor <7> failed 42";
        let en = with_lang("en", || explain(raw));
        assert_eq!(en.code, "unknown");
        assert_eq!(en.level, "watch");
        assert!(!en.text().contains("flux"), "{}", en.text());
        assert_eq!(en.json()["technical"], raw);
        let id = with_lang("id", || explain(raw));
        assert_eq!(id.cause, "Terjadi kesalahan yang tidak dikenali Kestrel.");
        assert!(!looks_raw(&id.text()));
    }

    #[test]
    fn other_known_errors() {
        let code = |r: &str| with_lang("en", || explain(r)).code;
        assert_eq!(
            code("docker.exe: No such file or directory (os error 2)"),
            "docker_missing"
        );
        assert_eq!(
            code(
                "docker.exe exit 1: Error response from daemon: error getting build cache usage: x"
            ),
            "docker_build_cache"
        );
        assert_eq!(code("wsl.exe: timeout after 15s"), "wsl_no_answer");
        assert_eq!(
            code("powershell.exe: timeout after 900s"),
            "windows_script_failed"
        );
        assert_eq!(code("smartctl: timeout after 20s"), "timeout");
        assert_eq!(code("UAC declined; nothing was run"), "uac_declined");
        assert_eq!(
            code("UAC ditolak; tidak ada yang dijalankan"),
            "uac_declined"
        );
        assert_eq!(code("database is locked"), "db_busy");
        assert_eq!(code("helper not running"), "helper_down");
        assert_eq!(code("statvfs gagal"), "disk_size_unreadable");
        assert_eq!(code("no cleaner_script configured"), "cleaner_not_set");
        assert_eq!(
            code("Windows helper not found: /x/kestrel.exe (build it with `make windows`, or put kestrel.exe next to kestrel)"),
            "helper_missing"
        );
    }

    #[test]
    fn raw_patterns() {
        assert!(looks_raw(VSOCK));
        assert!(looks_raw("helper timeout (slow)"));
        assert!(looks_raw(
            "smartctl: No such file or directory (os error 2)"
        ));
        assert!(!looks_raw("Docker Desktop did not answer. Start it."));
        assert!(!looks_raw("3,032,267 files in 81 s"));
    }

    #[test]
    fn fix_results_in_words() {
        let (t, tech) = with_lang("en", || {
            plain_result("autoMemoryReclaim=dropCache written to /mnt/c/Users/x/.wslconfig; takes effect after a WSL restart. Backup: /b")
        });
        assert!(t.starts_with("Saved in WSL's settings"), "{t}");
        assert!(!t.contains("autoMemoryReclaim"));
        assert!(tech.unwrap().contains("autoMemoryReclaim"));
        let (t, _) = with_lang("id", || {
            plain_result("Deleted Images:\nx\n\nTotal reclaimed space: 1.2GB")
        });
        assert_eq!(
            t,
            "Docker menghapus data yang tidak dipakai dan membebaskan 1.2GB."
        );
        let (t, tech) = with_lang("en", || {
            plain_result("npm: ok; pip: not installed, skipped")
        });
        assert_eq!(t, "Cleaned: npm. Not installed, skipped: pip.");
        assert!(tech.is_none());
    }
}
