//! Recommendations and the approval flow. Each recommendation carries the
//! exact command, impact, risk and whether it can be undone. Nothing runs until
//! the user clicks "Approve & run"; it then waits `grace_seconds` (Undo
//! window) and runs. On Windows hosts, admin steps go through UAC, and steps
//! that need `wsl --shutdown` run from a PowerShell script (in WSL mode they
//! stop this dashboard, which the script starts again).

use std::path::PathBuf;
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};

use crate::analysis::{Analysis, Extras};
use crate::cmd;
use crate::config::Config;
use crate::ctx::Ctx;
use crate::db::Queued;
use crate::events::Msg;
use crate::platform::Mode;
use crate::state::State;
use crate::util::{fmt_bytes, js, ju, now_ms, win_to_wsl, GIB};

/// Below this, WSL holding cache back from Windows is noise (matches the UI note).
const HELD_MIN: u64 = 64 * 1024 * 1024;

/// What an action does when executed.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type")]
pub enum Kind {
    CompactVhdx {
        distro: String,
        path: String,
        docker: bool,
    },
    SparseVhd {
        distro: String,
    },
    DeleteStaleSwap {
        paths: Vec<String>,
    },
    DockerPrune,
    CleanerAuto,
    CacheClean {
        tools: Vec<String>,
    },
    WslconfigSet {
        key: String,
        value: String,
    },
    HiberfilOff,
    Manual,
}

/// One recommendation, ready for the Review dialog.
#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    pub summary: String,
    pub est_bytes: Option<u64>,
    pub est_label: String,
    pub command: String,
    pub impact: String,
    pub risk: &'static str,
    pub risk_detail: String,
    pub reversible: bool,
    pub undo: String,
    pub needs_admin: bool,
    pub needs_wsl_shutdown: bool,
    pub available: bool,
    pub unavailable_reason: Option<String>,
    /// Short warning shown on the card itself (e.g. why the risk is high).
    pub warning: Option<String>,
    pub manual: bool,
}

fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Package-manager caches that have a safe "clean" command:
/// (tool, label in the scan's cache list, command line).
const CACHE_TOOLS: [(&str, &str, &str); 7] = [
    ("npm", "npm", "npm cache clean --force"),
    ("pip", "pip", "pip cache purge"),
    ("uv", "uv", "uv cache clean"),
    ("yarn", "yarn", "yarn cache clean"),
    ("pnpm", "pnpm", "pnpm store prune"),
    ("go", "go build", "go clean -cache"),
    ("brew", "Homebrew", "brew cleanup -s"),
];

/// Estimate label for space returned to the system volume, e.g. "+4.0 GiB on C: (estimate)".
fn on_c(sys: &str, bytes: u64, estimate: bool) -> String {
    let b = fmt_bytes(bytes as f64);
    if estimate {
        tr!("+{b} on {sys} (estimate)", "+{b} di {sys} (perkiraan)")
    } else {
        tr!("+{b} on {sys}", "+{b} di {sys}")
    }
}

/// Build the list of recommendations that apply right now.
pub fn catalog(st: &State, an: &Analysis, ex: &Extras, cfg: &Config, mode: Mode) -> Vec<Plan> {
    let mut v = Vec::new();
    let cleaner_script = cfg.paths.cleaner_script.as_str();
    let docker_cli = cfg.docker_cli(mode);
    let current = st.distro_name.clone().unwrap_or_default();
    let sys = an.storage["system_volume_name"]
        .as_str()
        .unwrap_or("C:")
        .to_string();
    // Compact each distro VHDX with enough reclaimable space.
    for d in an.storage["distros"]
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        let name = d["name"].as_str().unwrap_or("").to_string();
        if name == "docker-desktop" {
            continue;
        }
        let Some(r) = ju(&d, "/reclaimable_bytes").filter(|r| *r as f64 >= GIB) else {
            continue;
        };
        let path = js(&d, "/vhd_path").unwrap_or("").to_string();
        v.push(Plan {
            id: format!("compact-vhdx:{name}"),
            kind: Kind::CompactVhdx { distro: name.clone(), path: path.clone(), docker: false },
            title: tr!(
                "Shrink {name}'s disk file (compact VHDX)",
                "Perkecil file disk {name} (padatkan VHDX)"
            ),
            summary: tr!(
                "Gives {sys} back the empty space inside {name}'s disk file.",
                "Mengembalikan ke {sys} ruang kosong di dalam file disk {name}."
            ),
            est_bytes: Some(r),
            est_label: on_c(&sys, r, true),
            command: format!(
                "wsl.exe -d {name} -u root -- fstrim -v /\nwsl.exe --shutdown\ndiskpart /s script:\n  select vdisk file=\"{path}\"\n  attach vdisk readonly\n  compact vdisk\n  detach vdisk"
            ),
            impact: tr!(
                "All WSL distros and Docker Desktop stop (including this dashboard, terminal sessions and agents in WSL). Shrinking a {} file can take 10–30 minutes. The dashboard starts again by itself afterwards.",
                "Semua distro WSL dan Docker Desktop berhenti (termasuk dasbor ini, sesi terminal dan agen di WSL). Memperkecil file {} bisa memakan 10–30 menit. Dasbor menyala lagi sendiri setelahnya.",
                fmt_bytes(ju(&d, "/host_bytes").unwrap_or(0) as f64)
            ),
            risk: "medium",
            risk_detail: tr!(
                "Disk contents are not changed; only empty blocks are returned. Main risk: unsaved work in WSL is lost when WSL stops.",
                "Isi disk tidak diubah; hanya blok kosong dikembalikan. Risiko utama: pekerjaan yang belum disimpan di WSL hilang saat WSL dimatikan."
            ),
            reversible: false,
            undo: tr!(
                "Cannot be undone, and nothing needs undoing: the file only shrinks. You can still cancel during the countdown.",
                "Tidak bisa dikembalikan, dan tidak perlu: file hanya mengecil. Masih bisa dibatalkan selama hitung mundur."
            ),
            needs_admin: true,
            needs_wsl_shutdown: true,
            available: !path.is_empty(),
            unavailable_reason: path
                .is_empty()
                .then(|| tr!(
                    "Kestrel has not found this disk file yet; it shows up after the next storage reading.",
                    "Kestrel belum menemukan file disk ini; muncul setelah pembacaan penyimpanan berikutnya."
                )),
            warning: None,
            manual: false,
        });
        if d["sparse"] == false && (name == current || mode == Mode::Windows) {
            v.push(Plan {
                id: format!("sparse-vhd:{name}"),
                kind: Kind::SparseVhd { distro: name.clone() },
                title: tr!(
                    "Let {name}'s disk shrink by itself (sparse VHD)",
                    "Biarkan disk {name} mengecil sendiri (sparse VHD)"
                ),
                summary: tr!(
                    "The disk file gets smaller on its own when you delete files, so you no longer need to shrink it by hand.",
                    "File disk mengecil sendiri saat file dihapus, jadi tidak perlu diperkecil manual lagi."
                ),
                est_bytes: None,
                est_label: tr!(
                    "keeps the disk file small from now on",
                    "file disk tetap kecil ke depannya"
                ),
                command: format!("wsl.exe --shutdown\nwsl.exe --manage {name} --set-sparse true"),
                impact: tr!(
                    "WSL and Docker Desktop stop briefly; the dashboard starts again by itself.",
                    "WSL dan Docker Desktop berhenti sebentar; dasbor menyala lagi sendiri."
                ),
                risk: "high",
                risk_detail: tr!(
                    "Microsoft once disabled sparse VHD over possible data corruption; WSL may refuse with an 'unsafe' message. This script does not use --allow-unsafe. Make a backup (wsl --export) first if you want to try.",
                    "Microsoft pernah menonaktifkan sparse VHD karena potensi korupsi data; WSL bisa menolak dengan pesan 'unsafe'. Skrip ini tidak memakai --allow-unsafe. Buat backup (wsl --export) dulu bila ingin mencoba."
                ),
                reversible: true,
                undo: tr!(
                    "wsl.exe --manage {name} --set-sparse false (after wsl --shutdown)",
                    "wsl.exe --manage {name} --set-sparse false (setelah wsl --shutdown)"
                ),
                needs_admin: false,
                needs_wsl_shutdown: true,
                available: true,
                unavailable_reason: None,
                warning: Some(tr!(
                    "High risk: Microsoft has flagged possible data corruption. Back up first (wsl --export).",
                    "Risiko tinggi: Microsoft pernah menandai potensi korupsi data. Buat cadangan dulu (wsl --export)."
                )),
            manual: false,
            });
        }
    }
    // Compact the Docker data disk.
    let dk = &an.storage["docker"];
    if let (Some(r), Some(path)) = (
        ju(dk, "/reclaimable_bytes").filter(|r| *r as f64 >= GIB),
        js(dk, "/path"),
    ) {
        v.push(Plan {
            id: "compact-vhdx:docker-data".into(),
            kind: Kind::CompactVhdx { distro: "docker-desktop".into(), path: path.to_string(), docker: true },
            title: tr!(
                "Shrink Docker's disk file (compact VHDX)",
                "Perkecil file disk Docker (padatkan VHDX)"
            ),
            summary: tr!(
                "Gives {sys} back the empty space in Docker's disk file.",
                "Mengembalikan ke {sys} ruang kosong di file disk Docker."
            ),
            est_bytes: Some(r),
            est_label: on_c(&sys, r, true),
            command: format!(
                "Stop-Process 'Docker Desktop','com.docker.backend','com.docker.build'\nwsl.exe -d docker-desktop -- fstrim -v /mnt/docker-desktop-disk\nwsl.exe --shutdown\ndiskpart /s script:\n  select vdisk file=\"{path}\"\n  attach vdisk readonly\n  compact vdisk\n  detach vdisk"
            ),
            impact: tr!(
                "Docker Desktop is closed and all WSL distros stop (including this dashboard). Running containers stop too. Docker Desktop is not started again by itself.",
                "Docker Desktop ditutup dan semua distro WSL berhenti (termasuk dasbor ini). Container yang berjalan ikut berhenti. Docker Desktop tidak dinyalakan ulang otomatis."
            ),
            risk: "medium",
            risk_detail: tr!(
                "Image/volume contents are not changed; only empty blocks are returned.",
                "Isi image/volume tidak diubah; hanya blok kosong dikembalikan."
            ),
            reversible: false,
            undo: tr!(
                "Cannot be undone, and nothing needs undoing. You can still cancel during the countdown.",
                "Tidak bisa dikembalikan, dan tidak perlu. Masih bisa dibatalkan selama hitung mundur."
            ),
            needs_admin: true,
            needs_wsl_shutdown: true,
            available: true,
            unavailable_reason: None,
            warning: None,
            manual: false,
        });
    }
    // Stale swap files
    let stale: Vec<(String, u64)> = an.storage["swap_files"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|s| s["in_use"] == false)
                .filter_map(|s| Some((s["path"].as_str()?.to_string(), ju(s, "/bytes")?)))
                .collect()
        })
        .unwrap_or_default();
    if !stale.is_empty() {
        let total: u64 = stale.iter().map(|(_, b)| b).sum();
        v.push(Plan {
            id: "delete-stale-swap".into(),
            kind: Kind::DeleteStaleSwap { paths: stale.iter().map(|(p, _)| p.clone()).collect() },
            title: tr!("Delete old WSL swap files", "Hapus file swap WSL lama"),
            summary: tr_n!(
                stale.len(),
                "{} swap file from an earlier WSL session, not in use.",
                "{} swap files from earlier WSL sessions, not in use.",
                "{} file swap dari sesi WSL sebelumnya, tidak sedang dipakai.",
                stale.len()
            ),
            est_bytes: Some(total),
            est_label: on_c(&sys, total, false),
            command: stale.iter().map(|(p, _)| format!("rm {}", win_to_wsl(p))).collect::<Vec<_>>().join("\n"),
            impact: tr!(
                "None; WSL creates a new swap file at start. The lock state is checked again just before deleting.",
                "Tidak ada; WSL membuat swap baru saat mulai. Status kunci dicek ulang sesaat sebelum menghapus."
            ),
            risk: "low",
            risk_detail: tr!(
                "Files in use are skipped.",
                "File yang sedang dipakai dilewati."
            ),
            reversible: false,
            undo: tr!(
                "Cannot be restored once deleted (it skips the Recycle Bin), but it is not needed.",
                "Tidak bisa dikembalikan setelah dihapus (tidak lewat Recycle Bin), tetapi tidak dibutuhkan."
            ),
            needs_admin: false,
            needs_wsl_shutdown: false,
            available: true,
            unavailable_reason: None,
            warning: None,
            manual: false,
        });
    }
    // Docker prune
    let docker_running = st.host_fast.data["docker_running"] == true;
    let docker_rec = st.docker_df.data["reclaimable"]
        .as_u64()
        .filter(|_| st.docker_df.ok);
    let est = st.docker_df.data["rows"].as_array().map(|rows| {
        rows.iter()
            .filter(|r| r["type"] == "Containers" || r["type"] == "Build Cache")
            .filter_map(|r| ju(r, "/reclaimable"))
            .sum::<u64>()
    });
    // Prune only removes stopped containers and build cache; with none of those
    // there is nothing to suggest (unused tagged images are not touched).
    if (docker_running || docker_rec.is_some()) && est != Some(0) {
        v.push(Plan {
            id: "docker-prune".into(),
            kind: Kind::DockerPrune,
            title: tr!(
                "Remove unused Docker data (docker system prune)",
                "Hapus data Docker tak terpakai (docker system prune)"
            ),
            summary: tr!(
                "Remove stopped containers, unused networks, dangling images and build cache.",
                "Hapus container berhenti, network tak terpakai, image dangling dan build cache."
            ),
            est_bytes: est,
            est_label: est
                .map(|e| {
                    tr!(
                        "+{} inside the Docker disk",
                        "+{} di dalam disk Docker",
                        fmt_bytes(e as f64)
                    )
                })
                .unwrap_or_else(|| {
                    tr!(
                        "check Docker usage first",
                        "cek pemakaian Docker dulu"
                    )
                }),
            command: format!("{docker_cli} system prune -f"),
            impact: if mode.windows_host() {
                tr!(
                    "Space returns inside Docker's disk file; to free {sys} as well, shrink Docker's disk file afterwards. Volumes and tagged images are not touched.",
                    "Ruang kembali di dalam file disk Docker; agar {sys} ikut lega, perkecil file disk Docker setelahnya. Volume dan image bertag tidak disentuh."
                )
            } else {
                tr!(
                    "Frees space in Docker's data folder or disk image. Volumes and tagged images are not touched.",
                    "Membebaskan ruang di folder data atau disk image Docker. Volume dan image bertag tidak disentuh."
                )
            },
            risk: "medium",
            risk_detail: tr!(
                "Stopped containers are removed along with the changes inside them.",
                "Container yang berhenti ikut terhapus beserta perubahan di dalamnya."
            ),
            reversible: false,
            undo: tr!(
                "Cannot be undone once it runs; images can be pulled or built again.",
                "Tidak bisa dikembalikan setelah berjalan; image bisa di-pull/build ulang."
            ),
            needs_admin: false,
            needs_wsl_shutdown: false,
            available: docker_running,
            unavailable_reason: (!docker_running).then(|| {
                tr!(
                    "Docker is not running (the dashboard does not start it)",
                    "Docker tidak berjalan (dashboard tidak menyalakannya)"
                )
            }),
            warning: None,
            manual: false,
        });
    }
    // Package-manager caches (inside WSL, Linux, macOS), sized by the folder scan.
    if mode != Mode::Windows {
        let caches = st.scan_unix.data["caches"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut tools = Vec::new();
        let mut lines = Vec::new();
        let mut est = 0u64;
        for (tool, label, line) in CACHE_TOOLS {
            let bytes = caches
                .iter()
                .find(|c| c["label"] == label)
                .and_then(|c| ju(c, "/bytes"))
                .unwrap_or(0);
            if bytes as f64 >= 0.25 * GIB {
                tools.push(tool.to_string());
                lines.push(line.to_string());
                est += bytes;
            }
        }
        if est as f64 >= GIB {
            v.push(Plan {
                id: "cache-clean".into(),
                kind: Kind::CacheClean { tools },
                title: tr!("Clean package-manager caches", "Bersihkan cache pengelola paket"),
                summary: tr!(
                    "Download caches that package managers rebuild on demand.",
                    "Cache unduhan yang dibuat ulang oleh pengelola paket saat dibutuhkan."
                ),
                est_bytes: Some(est),
                est_label: tr!(
                    "+{} (from the last folder scan)",
                    "+{} (dari pemindaian folder terakhir)",
                    fmt_bytes(est as f64)
                ),
                command: lines.join("\n"),
                impact: tr!(
                    "The next install of each package downloads it again. Projects and installed packages are not touched.",
                    "Instalasi berikutnya mengunduh paketnya lagi. Proyek dan paket yang terpasang tidak disentuh."
                ),
                risk: "low",
                risk_detail: tr!(
                    "Tools that are not installed are skipped.",
                    "Tool yang tidak terpasang dilewati."
                ),
                reversible: false,
                undo: tr!(
                    "Not needed; caches refill on the next install.",
                    "Tidak perlu; cache terisi lagi saat instalasi berikutnya."
                ),
                needs_admin: false,
                needs_wsl_shutdown: false,
                available: true,
                unavailable_reason: None,
                warning: None,
            manual: false,
            });
        }
    }
    if !mode.windows_host() {
        v.sort_by_key(|p| std::cmp::Reverse(p.est_bytes.unwrap_or(0)));
        return v;
    }
    // Cleanup script auto rules (optional, Windows hosts)
    let cleaner_est = ju(&st.cleaner.data, "/auto_bytes");
    if !cleaner_script.is_empty() {
        v.push(Plan {
        id: "cleaner-auto".into(),
        kind: Kind::CleanerAuto,
        title: tr!("Storage Cleaner: auto rules", "Storage Cleaner: aturan otomatis"),
        summary: tr!(
            "Old temp files, browser/app caches, Windows & WSL package caches, crash dumps, Downloads > 30 days (to the Recycle Bin).",
            "Temp lama, cache browser/app, cache paket Windows & WSL, crash dump, Downloads > 30 hari (ke Recycle Bin)."
        ),
        est_bytes: cleaner_est,
        est_label: cleaner_est
            .map(|e| tr!("+{} (cleaner report)", "+{} (laporan cleaner)", fmt_bytes(e as f64)))
            .unwrap_or_else(|| tr!("run the cleaner report first", "jalankan laporan cleaner dulu")),
        command: format!("powershell.exe -NoProfile -ExecutionPolicy Bypass -File {} -Action Clean", ps_quote(cleaner_script)),
        impact: tr!(
            "Caches are rebuilt when used. Deleted WSL caches free space inside the WSL disk file; {sys} itself gains it only after the file is shrunk.",
            "Cache dibuat ulang saat dipakai. Cache WSL yang dihapus membebaskan ruang di dalam file disk WSL; {sys} baru mendapatkannya setelah file itu diperkecil."
        ),
        risk: "low",
        risk_detail: tr!(
            "Approve rules (stale-deps, crossdevice-old, recycle-bin) do not run. Open browsers/apps are skipped.",
            "Aturan yang butuh persetujuan (stale-deps, crossdevice-old, recycle-bin) tidak dijalankan. Browser dan aplikasi yang terbuka dilewati."
        ),
        reversible: false,
        undo: tr!(
            "Old Downloads can be restored from the Recycle Bin; caches need no restore.",
            "Downloads lama bisa dipulihkan dari Recycle Bin; cache tidak perlu dipulihkan."
        ),
        needs_admin: false,
        needs_wsl_shutdown: false,
        available: true,
        unavailable_reason: None,
        warning: None,
        manual: false,
    });
    }
    // .wslconfig: autoMemoryReclaim
    let parsed = &an.memory["wslconfig"]["parsed"];
    if parsed.get("autoMemoryReclaim").is_none() && crate::analysis::wsl_installed(st, mode) {
        let held = ju(&an.memory, "/derived/vm_cache_held").unwrap_or(0);
        v.push(Plan {
            id: "wslconfig-autoreclaim".into(),
            kind: Kind::WslconfigSet { key: "autoMemoryReclaim".into(), value: "dropCache".into() },
            title: tr!(
                "Return idle WSL memory to Windows",
                "Kembalikan memori WSL yang menganggur ke Windows"
            ),
            summary: tr!(
                "Turns on automatic memory return in WSL's settings (.wslconfig), so WSL gives its cache back when it is idle.",
                "Menyalakan pengembalian memori otomatis di pengaturan WSL (.wslconfig), agar WSL mengembalikan cache-nya saat menganggur."
            ),
            est_bytes: Some(held),
            est_label: if held >= HELD_MIN {
                tr!(
                    "~{} RAM back to Windows",
                    "~{} RAM kembali ke Windows",
                    fmt_bytes(held as f64)
                )
            } else {
                tr!(
                    "nothing held right now; stops WSL keeping idle memory later",
                    "saat ini tidak ada yang ditahan; mencegah WSL menahan memori menganggur nanti"
                )
            },
            command: tr!(
                "[wsl2]\nautoMemoryReclaim=dropCache    # added to %USERPROFILE%\\.wslconfig",
                "[wsl2]\nautoMemoryReclaim=dropCache    # ditambahkan ke %USERPROFILE%\\.wslconfig"
            ),
            impact: tr!(
                "Takes effect after the next WSL restart (not forced now). Linux file cache is dropped when idle; the first file access afterwards is a little slower.",
                "Berlaku setelah WSL restart berikutnya (tidak dipaksa sekarang). Cache file Linux dibuang saat idle; akses file pertama setelahnya sedikit lebih lambat."
            ),
            risk: "low",
            risk_detail: tr!(
                "Changes only one config line; a backup is made first.",
                "Hanya mengubah satu baris konfigurasi; backup dibuat dulu."
            ),
            reversible: true,
            undo: tr!(
                "Undo restores WSL's settings (.wslconfig) from the backup.",
                "Kembalikan memulihkan pengaturan WSL (.wslconfig) dari cadangan."
            ),
            needs_admin: false,
            needs_wsl_shutdown: false,
            available: true,
            unavailable_reason: None,
            warning: None,
            manual: false,
        });
    }
    // .wslconfig: memory cap from history p95
    if parsed.get("memory").is_none() {
        let limit = ju(&an.memory, "/wsl_total_effective").unwrap_or(0);
        match ex.wsl_used_p95 {
            Some(p95) if ex.history_hours >= 24.0 && limit > 0 && p95 < limit as f64 * 0.7 => {
                let cap = ((p95 * 1.3) / GIB).ceil().max(4.0) as u64;
                v.push(Plan {
                    id: "wslconfig-memory".into(),
                    kind: Kind::WslconfigSet { key: "memory".into(), value: format!("{cap}GB") },
                    title: tr!(
                        "Cap WSL memory at {cap} GiB",
                        "Batasi memori WSL di {cap} GiB"
                    ),
                    summary: tr!(
                        "WSL's real use peaks around {} of its {} limit.",
                        "Pemakaian nyata WSL memuncak sekitar {} dari batas {}.",
                        fmt_bytes(p95),
                        fmt_bytes(limit as f64)
                    ),
                    est_bytes: Some(limit.saturating_sub(cap * GIB as u64)),
                    est_label: tr!(
                        "limit drops {}",
                        "batas turun {}",
                        fmt_bytes(limit.saturating_sub(cap * GIB as u64) as f64)
                    ),
                    command: tr!(
                        "[wsl2]\nmemory={cap}GB    # added to %USERPROFILE%\\.wslconfig",
                        "[wsl2]\nmemory={cap}GB    # ditambahkan ke %USERPROFILE%\\.wslconfig"
                    ),
                    impact: tr!(
                        "Takes effect after a WSL restart. Heavy loads (large builds, Docker) can hit OOM if they exceed the limit.",
                        "Berlaku setelah WSL dimulai ulang. Beban berat (build besar, Docker) bisa kehabisan memori (OOM) bila melebihi batas."
                    ),
                    risk: "medium",
                    risk_detail: tr!(
                        "Limit = P95 × 1.3, rounded up, at least 4 GiB.",
                        "Batas = P95 × 1,3, dibulatkan ke atas, minimal 4 GiB."
                    ),
                    reversible: true,
                    undo: tr!(
                        "Undo restores WSL's settings (.wslconfig) from the backup.",
                        "Kembalikan memulihkan pengaturan WSL (.wslconfig) dari cadangan."
                    ),
                    needs_admin: false,
                    needs_wsl_shutdown: false,
                    available: true,
                    unavailable_reason: None,
                    warning: None,
            manual: false,
                });
            }
            _ => {}
        }
    }
    // hiberfil
    let hiber = an.storage["system_files"]
        .as_array()
        .and_then(|a| a.iter().find(|s| s["name"] == "hiberfil.sys"))
        .and_then(|s| ju(s, "/bytes"))
        .unwrap_or(0);
    if hiber > 0 {
        v.push(Plan {
            id: "hiberfil-off".into(),
            kind: Kind::HiberfilOff,
            title: tr!("Turn off hibernation", "Matikan hibernasi"),
            // The size is on the meta line ("+12.6 GiB on C:"); the summary says the cost.
            summary: tr!(
                "Deletes the hibernation file. You lose Hibernate and Fast Startup.",
                "Menghapus file hibernasi. Hibernate dan Fast Startup tidak tersedia lagi."
            ),
            est_bytes: Some(hiber),
            est_label: on_c(&sys, hiber, false),
            command: "powercfg /h off".into(),
            impact: tr!(
                "Hibernate and Fast Startup are unavailable; a cold boot takes a little longer.",
                "Hibernate dan Fast Startup tidak tersedia; boot dingin sedikit lebih lama."
            ),
            risk: "low",
            risk_detail: tr!("Needs admin (UAC).", "Butuh admin (UAC)."),
            reversible: true,
            undo: "powercfg /h on (admin)".into(),
            needs_admin: true,
            needs_wsl_shutdown: false,
            available: true,
            unavailable_reason: None,
            warning: None,
            manual: false,
        });
    }
    // pagefile (manual only)
    let pf = ju(&an.memory, "/host/pagefile_bytes").unwrap_or(0);
    let pf_used = ju(&an.memory, "/host/pagefile_used").unwrap_or(0);
    let commit_used = ju(&an.memory, "/host/commit_used").unwrap_or(0);
    let commit_limit = ju(&an.memory, "/host/commit_limit").unwrap_or(0);
    if pf as f64 >= 8.0 * GIB && (pf_used as f64) < pf as f64 * 0.1 {
        let up_to = pagefile_shrink(pf, pf_used, commit_used, commit_limit);
        v.push(Plan {
            id: "pagefile-manual".into(),
            kind: Kind::Manual,
            title: tr!(
                "Shrink the Windows paging file (pagefile)",
                "Perkecil file paging Windows (pagefile)"
            ),
            summary: tr!(
                "The paging file is {} but only {} is used.",
                "File paging berukuran {} tetapi hanya {} yang terpakai.",
                fmt_bytes(pf as f64),
                fmt_bytes(pf_used as f64)
            ),
            est_bytes: None,
            est_label: match up_to {
                Some(b) => tr!(
                    "up to about {} on {sys}",
                    "hingga sekitar {} di {sys}",
                    fmt_bytes(b as f64)
                ),
                None => tr!("depends on the size you pick", "tergantung ukuran yang dipilih"),
            },
            command: tr!(
                "1. Press Win+R and run SystemPropertiesPerformance.exe\n2. Open the \"Advanced\" tab, then under \"Virtual memory\" press \"Change\"\n3. Untick \"Automatically manage paging file size\", select {sys}\n4. Choose \"Custom size\", enter a smaller maximum, press \"Set\", then \"OK\"\n5. Restart Windows",
                "1. Tekan Win+R lalu jalankan SystemPropertiesPerformance.exe\n2. Buka tab \"Advanced\" (label Windows), lalu di \"Virtual memory\" tekan \"Change\"\n3. Hilangkan centang \"Automatically manage paging file size\", pilih {sys}\n4. Pilih \"Custom size\", isi maksimum yang lebih kecil, tekan \"Set\", lalu \"OK\"\n5. Mulai ulang Windows\n(Teks dalam tanda kutip adalah label Windows apa adanya; di Windows berbahasa Indonesia namanya bisa berbeda.)"
            ),
            impact: tr!(
                "Needs admin and a Windows restart. A pagefile that is too small can make apps fail when memory runs short.",
                "Butuh admin dan Windows harus dimulai ulang. Pagefile yang terlalu kecil bisa membuat aplikasi gagal saat memori kurang."
            ),
            risk: "medium",
            risk_detail: tr!(
                "Promised to apps (commit): {} of {}. Shrinking the pagefile lowers that limit.",
                "Dijanjikan ke aplikasi (commit): {} dari {}. Memperkecil pagefile menurunkan batas itu.",
                fmt_bytes(commit_used as f64),
                fmt_bytes(commit_limit as f64)
            ),
            reversible: true,
            undo: tr!(
                "Set it back to \"System managed size\" (Windows' own label).",
                "Atur kembali ke \"System managed size\" (label Windows)."
            ),
            needs_admin: true,
            needs_wsl_shutdown: false,
            available: false,
            unavailable_reason: Some(tr!(
                "You do this yourself in Windows settings; Kestrel does not change the pagefile.",
                "Langkah ini Anda lakukan sendiri di pengaturan Windows; Kestrel tidak mengubah pagefile."
            )),
            warning: None,
            manual: true,
        });
    }
    v.sort_by(|a, b| {
        b.est_bytes
            .unwrap_or(0)
            .cmp(&a.est_bytes.unwrap_or(0))
            .then(a.manual.cmp(&b.manual))
    });
    v
}

/// How much the pagefile can shrink while keeping 4 GiB of commit headroom and
/// twice its current use; `None` when there is no safe room.
pub fn pagefile_shrink(pf: u64, pf_used: u64, commit_used: u64, commit_limit: u64) -> Option<u64> {
    let margin = 4 * GIB as u64;
    let by_use = pf.saturating_sub(pf_used.saturating_mul(2).max(GIB as u64));
    let by_commit = commit_limit
        .saturating_sub(commit_used)
        .saturating_sub(margin);
    let b = by_use.min(by_commit);
    (b as f64 >= GIB).then_some(b)
}

/// A plan's title in both languages, for the log (`{"en", "id"}`).
fn title_both(ctx: &Ctx, id: &str, fallback: &str) -> Value {
    let one = |code: &str| {
        crate::i18n::with_lang(code, || {
            let (an, ex) = crate::collector::current_analysis(ctx);
            let st = ctx.state.read().map(|s| s.clone()).unwrap_or_default();
            catalog(&st, &an, &ex, &ctx.cfg, ctx.mode)
                .into_iter()
                .find(|p| p.id == id)
                .map(|p| p.title)
                .unwrap_or_else(|| fallback.to_string())
        })
    };
    json!({"en": one("en"), "id": one("id")})
}

/// Queue an approved action; returns the run id.
pub fn approve(ctx: &Ctx, plan: &Plan) -> Result<i64, String> {
    if !plan.available || plan.manual {
        return Err(plan
            .unavailable_reason
            .clone()
            .unwrap_or_else(|| tr!("action not available", "tindakan tidak tersedia")));
    }
    // A run marked failed (interrupted, timed out) may still be running on
    // Windows; a second elevated script must not start next to it.
    let dir = PathBuf::from(host_path(ctx, &actions_dir(ctx)));
    let now = std::time::SystemTime::now();
    if let Some(run) = ctx
        .db
        .failed_runs_of(&plan.id, 3)
        .into_iter()
        .find(|run| script_may_be_running(&dir, *run, now))
    {
        return Err(script_still_running(run));
    }
    let at = now_ms() + ctx.cfg.actions.grace_seconds * 1000;
    let id = match ctx
        .db
        .create_run(&plan.id, &plan.title, at, &plan.command, plan.est_bytes)?
    {
        Queued::New(id) => id,
        Queued::Busy(run) => return Err(already_active(run)),
    };
    ctx.db.event_msg(
        "info",
        "action",
        &Msg::new(
            "action.approved",
            json!({"title": title_both(ctx, &plan.id, &plan.title), "secs": ctx.cfg.actions.grace_seconds}),
        ),
    );
    Ok(id)
}

/// Runs a previous process left in `running` (it stopped mid-run): mark them
/// failed and log each one. Call once at startup, before the executor.
pub fn reconcile_interrupted(db: &crate::db::Db) -> usize {
    let runs = db.fail_interrupted(&interrupted_text());
    for (id, title) in &runs {
        db.event_msg(
            "watch",
            "action",
            &Msg::new("action.interrupted", json!({"run": id, "title": title})),
        );
    }
    runs.len()
}

pub(crate) fn interrupted_text() -> String {
    tr!(
        "Kestrel stopped while this fix was running, so it may not have finished. Check the result, then run it again if needed.",
        "Kestrel berhenti saat perbaikan ini berjalan, jadi mungkin belum selesai. Periksa hasilnya, lalu jalankan lagi bila perlu."
    )
}

/// A Windows script with no result after this long counts as ended (the
/// desk widget's watchdog uses the same rule).
const SCRIPT_MAX_AGE: Duration = Duration::from_secs(3 * 3600);

/// True while run `id`'s Windows script may still be running: `run-<id>.ps1`
/// is in `dir`, has no result file (`.done`, or `.done.read` once Kestrel read
/// it) and is younger than [`SCRIPT_MAX_AGE`].
fn script_may_be_running(dir: &std::path::Path, id: i64, now: std::time::SystemTime) -> bool {
    let script = dir.join(format!("run-{id}.ps1"));
    let Ok(modified) = std::fs::metadata(&script).and_then(|m| m.modified()) else {
        return false;
    };
    let finished = ["done", "done.read"]
        .iter()
        .any(|ext| dir.join(format!("run-{id}.{ext}")).exists());
    let young = now
        .duration_since(modified)
        .map(|age| age < SCRIPT_MAX_AGE)
        .unwrap_or(true);
    !finished && young
}

/// Why a new approval waits for an earlier run's Windows script.
fn script_still_running(run: i64) -> String {
    tr!(
        "An earlier run of this fix (run {run}) may still be running on Windows, even though it was marked failed. Wait until that window closes, or up to 3 hours after it started, then try again.",
        "Run sebelumnya dari perbaikan ini (run {run}) mungkin masih berjalan di Windows, walau sudah ditandai gagal. Tunggu sampai jendelanya tertutup, atau sampai 3 jam sejak dimulai, lalu coba lagi."
    )
}

/// Why a second approval of the same fix was refused.
fn already_active(run: i64) -> String {
    tr!(
        "This fix is already queued or running (run {run}). Wait for it to finish, or cancel it first.",
        "Perbaikan ini sudah dijadwalkan atau sedang berjalan (run {run}). Tunggu sampai selesai, atau batalkan dulu."
    )
}

/// Undo: cancel a pending run, or restore the backup of a finished reversible run.
pub fn undo(ctx: &Ctx, run_id: i64) -> Result<String, String> {
    if ctx.db.cancel_pending(run_id) {
        ctx.db.event_msg(
            "info",
            "action",
            &Msg::new("action.cancelled", json!({"run": run_id})),
        );
        return Ok(tr!("cancelled", "dibatalkan"));
    }
    let (action_id, status, backup) = ctx
        .db
        .run(run_id)
        .ok_or_else(|| tr!("run not found", "run tidak ditemukan"))?;
    if status == "done" && action_id.starts_with("wslconfig-") {
        let backup = backup.ok_or_else(|| tr!("no backup", "tidak ada backup"))?;
        let target = wslconfig_wsl_path(ctx).ok_or_else(wslconfig_unknown)?;
        if backup == "<none>" {
            std::fs::remove_file(&target).map_err(|e| e.to_string())?;
        } else {
            std::fs::copy(&backup, &target).map_err(|e| e.to_string())?;
        }
        ctx.db.update_run(
            run_id,
            "reverted",
            Some(&tr!("restored from backup", "dipulihkan dari backup")),
            None,
        )?;
        ctx.db.event_msg(
            "info",
            "action",
            &Msg::new("action.restored", json!({"backup": backup})),
        );
        return Ok(tr!(
            "WSL's settings (.wslconfig) are back as they were.",
            "Pengaturan WSL (.wslconfig) kembali seperti semula."
        ));
    }
    let _ = status;
    Err(tr!(
        "Only a fix that finished and kept a backup can be undone.",
        "Hanya perbaikan yang selesai dan menyimpan cadangan yang bisa dikembalikan."
    ))
}

fn wslconfig_unknown() -> String {
    tr!(
        "Location of WSL's settings (.wslconfig) unknown",
        "Lokasi pengaturan WSL (.wslconfig) tidak diketahui"
    )
}

fn wslconfig_wsl_path(ctx: &Ctx) -> Option<String> {
    let st = ctx.state.read().ok()?;
    js(&st.host_storage.data, "/wslconfig/path").map(|p| host_path(ctx, p))
}

/// A Windows path as this process can open it: `/mnt/c/...` in WSL, unchanged on Windows.
fn host_path(ctx: &Ctx, win: &str) -> String {
    if ctx.mode == Mode::Wsl {
        win_to_wsl(win)
    } else {
        win.to_string()
    }
}

/// Windows folder for approved scripts: configured, else `%LOCALAPPDATA%\kestrel\actions`.
fn actions_dir(ctx: &Ctx) -> String {
    if !ctx.cfg.paths.windows_actions_dir.is_empty() {
        return ctx.cfg.paths.windows_actions_dir.clone();
    }
    let local = ctx
        .state
        .read()
        .ok()
        .and_then(|s| js(&s.host_storage.data, "/paths/local_appdata").map(String::from))
        .or_else(|| std::env::var("LOCALAPPDATA").ok())
        .unwrap_or_else(|| r"C:\ProgramData".into());
    format!(r"{local}\kestrel\actions")
}

fn backups_dir(ctx: &Ctx) -> PathBuf {
    ctx.cfg
        .db_path()
        .parent()
        .map(|p| p.join("backups"))
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

/// Executor loop: run due actions and finish external (Windows) ones.
pub fn executor(
    ctx: std::sync::Arc<Ctx>,
    analysis: impl Fn(&Ctx) -> (Analysis, Extras) + Send + 'static,
) {
    let mut tick: u64 = 0;
    loop {
        std::thread::sleep(Duration::from_secs(1));
        tick += 1;
        // Windows results are files under /mnt/c in WSL: look every few seconds.
        let poll_external = tick.is_multiple_of(EXTERNAL_POLL_SECS);
        for (id, action_id, status) in ctx.db.due_runs(now_ms()) {
            if status == "external" {
                if poll_external {
                    check_external(&ctx, id);
                }
                continue;
            }
            let (an, ex) = analysis(&ctx);
            let plan = {
                let st = match ctx.state.read() {
                    Ok(s) => s.clone(),
                    Err(_) => continue,
                };
                catalog(&st, &an, &ex, &ctx.cfg, ctx.mode)
                    .into_iter()
                    .find(|p| p.id == action_id)
            };
            // The log names the fix in words, not by its id.
            let skipped_title = plan
                .as_ref()
                .map(|p| title_both(&ctx, &p.id, &p.title))
                .unwrap_or(Value::Null);
            let Some(plan) = plan.filter(|p| p.available) else {
                let _ = ctx.db.update_run(
                    id,
                    "failed",
                    Some(&tr!(
                        "the recommendation no longer applied when it was due to run",
                        "rekomendasi tidak lagi berlaku saat akan dijalankan"
                    )),
                    None,
                );
                ctx.db.event_msg(
                    "watch",
                    "action",
                    &Msg::new(
                        "action.skipped",
                        json!({"action_id": action_id, "title": skipped_title}),
                    ),
                );
                continue;
            };
            let _ = ctx.db.update_run(id, "running", None, None);
            let title = title_both(&ctx, &plan.id, &plan.title);
            ctx.db.event_msg(
                "info",
                "action",
                &Msg::new(
                    "action.running",
                    json!({"title": title, "command": plan.command}),
                ),
            );
            let ctx2 = ctx.clone();
            std::thread::spawn(move || {
                let res = execute(&ctx2, id, &plan);
                match res {
                    Ok(Outcome::Done(msg, backup)) => {
                        let _ = ctx2
                            .db
                            .update_run(id, "done", Some(&msg), backup.as_deref());
                        ctx2.db.event_msg(
                            "info",
                            "action",
                            &Msg::new("action.done", json!({"title": title, "result": msg})),
                        );
                    }
                    Ok(Outcome::External(msg)) => {
                        let _ = ctx2.db.update_run(id, "external", Some(&msg), None);
                        ctx2.db.event_msg(
                            "info",
                            "action",
                            &Msg::new("action.external", json!({"title": title, "result": msg})),
                        );
                    }
                    Err(e) => {
                        let _ = ctx2.db.update_run(id, "failed", Some(&e), None);
                        ctx2.db.event_msg(
                            "critical",
                            "action",
                            &Msg::new("action.failed", json!({"title": title, "error": e})),
                        );
                    }
                }
            });
        }
        if poll_external {
            expire_external(&ctx.db, now_ms());
        }
    }
}

/// How often the executor looks for a Windows script's result file.
const EXTERNAL_POLL_SECS: u64 = 5;
/// How long a fix may wait on its Windows script before it counts as failed.
/// The slowest script, compacting a large virtual disk, can take tens of
/// minutes; two hours leaves room for that.
const EXTERNAL_DEADLINE_MS: u64 = 2 * 3600 * 1000;

/// Give up on Windows scripts that sent no result within the deadline: mark
/// the run failed, log it, and stop polling for its result file.
fn expire_external(db: &crate::db::Db, now: u64) -> usize {
    let runs = db.expire_external(now.saturating_sub(EXTERNAL_DEADLINE_MS), &timed_out_text());
    for (id, title) in &runs {
        db.event_msg(
            "watch",
            "action",
            &Msg::new(
                "action.timed_out",
                json!({"run": id, "title": title, "hours": EXTERNAL_DEADLINE_MS / 3_600_000}),
            ),
        );
    }
    runs.len()
}

pub(crate) fn timed_out_text() -> String {
    tr!(
        "No result from Windows within {} hours; the script may have been closed or failed. Check Windows, then run the fix again if needed.",
        "Tidak ada hasil dari Windows dalam {} jam; skrip mungkin ditutup atau gagal. Periksa Windows, lalu jalankan lagi bila perlu.",
        EXTERNAL_DEADLINE_MS / 3_600_000
    )
}

enum Outcome {
    Done(String, Option<String>),
    External(String),
}

fn execute(ctx: &Ctx, run_id: i64, plan: &Plan) -> Result<Outcome, String> {
    match &plan.kind {
        Kind::DeleteStaleSwap { paths } => {
            let fresh = ctx.host.call("slow", json!({}), Duration::from_secs(30))?;
            let mut freed = 0u64;
            let mut notes = Vec::new();
            for p in paths {
                let row = fresh["swap_files"]
                    .as_array()
                    .and_then(|a| a.iter().find(|s| s["path"] == p.as_str()).cloned());
                match row {
                    Some(r) if r["in_use"] == false => {
                        let wp = host_path(ctx, p);
                        match std::fs::remove_file(&wp) {
                            Ok(_) => {
                                freed += ju(&r, "/bytes").unwrap_or(0);
                                let _ = std::fs::remove_dir(
                                    std::path::Path::new(&wp)
                                        .parent()
                                        .unwrap_or(std::path::Path::new("/nonexistent")),
                                );
                                notes.push(tr!("deleted {p}", "dihapus {p}"));
                            }
                            Err(e) => notes.push(tr!("failed {p}: {e}", "gagal {p}: {e}")),
                        }
                    }
                    Some(_) => {
                        notes.push(tr!("skipped (in use) {p}", "dilewati (sedang dipakai) {p}"))
                    }
                    None => notes.push(tr!("already gone {p}", "sudah tidak ada {p}")),
                }
            }
            Ok(Outcome::Done(
                tr!(
                    "{} freed. {}",
                    "{} dibebaskan. {}",
                    fmt_bytes(freed as f64),
                    notes.join("; ")
                ),
                None,
            ))
        }
        Kind::DockerPrune => {
            let out = cmd::run(
                &ctx.cfg.docker_cli(ctx.mode),
                &["system", "prune", "-f"],
                Duration::from_secs(1800),
            )?;
            Ok(Outcome::Done(tail(&cmd::decode(&out), 600), None))
        }
        Kind::CacheClean { tools } => {
            let mut notes = Vec::new();
            for (tool, _, line) in CACHE_TOOLS
                .iter()
                .filter(|(t, ..)| tools.iter().any(|x| x == t))
            {
                let mut parts = line.split_whitespace();
                let prog = parts.next().unwrap_or(tool);
                let args: Vec<&str> = parts.collect();
                match cmd::run(prog, &args, Duration::from_secs(900)) {
                    Ok(_) => notes.push(format!("{tool}: ok")),
                    Err(e) if e.contains("No such file") || e.contains("not found") => {
                        notes.push(tr!(
                            "{tool}: not installed, skipped",
                            "{tool}: tidak terpasang, dilewati"
                        ))
                    }
                    Err(e) => notes.push(format!("{tool}: {}", tail(&e, 160))),
                }
            }
            Ok(Outcome::Done(notes.join("; "), None))
        }
        Kind::CleanerAuto => {
            let out = cmd::run(
                "powershell.exe",
                &[
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                    &ctx.cfg.paths.cleaner_script,
                    "-Action",
                    "Clean",
                ],
                Duration::from_secs(3600),
            )?;
            Ok(Outcome::Done(
                tail(&cmd::decode(&out).replace('\r', ""), 1200),
                None,
            ))
        }
        Kind::WslconfigSet { key, value } => {
            let path = wslconfig_wsl_path(ctx).ok_or_else(wslconfig_unknown)?;
            let old = std::fs::read_to_string(&path).ok();
            let dir = backups_dir(ctx);
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let backup = match &old {
                Some(text) => {
                    let b = dir.join(format!("wslconfig-{}.bak", now_ms()));
                    std::fs::write(&b, text).map_err(|e| e.to_string())?;
                    b.display().to_string()
                }
                None => "<none>".to_string(),
            };
            let new = set_ini_key(old.as_deref().unwrap_or(""), "wsl2", key, value);
            std::fs::write(&path, new).map_err(|e| e.to_string())?;
            Ok(Outcome::Done(
                tr!(
                    "{key}={value} written to {path}; takes effect after a WSL restart. Backup: {backup}",
                    "{key}={value} ditulis ke {path}; berlaku setelah WSL restart. Backup: {backup}"
                ),
                Some(backup),
            ))
        }
        Kind::CompactVhdx {
            distro,
            path,
            docker,
        } => {
            let script = compact_script(ctx, run_id, distro, path, *docker);
            launch_script(ctx, run_id, &script, true)
        }
        Kind::SparseVhd { distro } => {
            let body = format!(
                "wsl.exe --shutdown\nStart-Sleep -Seconds 8\n$out = (wsl.exe --manage {d} --set-sparse true 2>&1 | Out-String) -replace \"`0\",''\n$ok = $LASTEXITCODE -eq 0\n",
                d = ps_quote(distro)
            );
            let script = wrap_script(ctx, run_id, &body, "$ok", "$out");
            launch_script(ctx, run_id, &script, false)
        }
        Kind::HiberfilOff => {
            let body = "$out = (powercfg /h off 2>&1 | Out-String)\n$ok = $LASTEXITCODE -eq 0\n";
            let script =
                wrap_script(ctx, run_id, body, "$ok", "$out").replace(&restart_line(ctx), "");
            launch_script(ctx, run_id, &script, true)
        }
        Kind::Manual => Err(tr!("manual step", "langkah manual")),
    }
}

/// The exact Windows script an action would run (run id shown as 0), for Review.
pub fn preview_script(ctx: &Ctx, plan: &Plan) -> Option<String> {
    match &plan.kind {
        Kind::CompactVhdx { distro, path, docker } => Some(compact_script(ctx, 0, distro, path, *docker)),
        Kind::SparseVhd { distro } => Some(wrap_script(
            ctx,
            0,
            &format!("wsl.exe --shutdown\nStart-Sleep -Seconds 8\n$out = (wsl.exe --manage {} --set-sparse true 2>&1 | Out-String)\n$ok = $LASTEXITCODE -eq 0\n", ps_quote(distro)),
            "$ok",
            "$out",
        )),
        Kind::HiberfilOff => Some(tr!(
            "powercfg /h off   # runs through UAC (admin)",
            "powercfg /h off   # dijalankan lewat UAC (admin)"
        )),
        _ => None,
    }
}

/// WSL only: PowerShell line that starts this dashboard again after `wsl --shutdown`.
fn restart_line(ctx: &Ctx) -> String {
    if ctx.mode != Mode::Wsl {
        return String::new();
    }
    let distro = ctx
        .state
        .read()
        .ok()
        .and_then(|s| s.distro_name.clone())
        .unwrap_or_else(|| "Ubuntu".into());
    let launcher = match &ctx.cfg.home {
        Some(h) if h.join("kestrel").exists() => h.join("kestrel").display().to_string(),
        _ => std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "kestrel".into()),
    };
    format!(
        "Start-Process -WindowStyle Hidden -FilePath wsl.exe -ArgumentList @('-d', {}, '--exec', {}, 'serve')\n",
        ps_quote(&distro),
        ps_quote(&launcher)
    )
}

fn wrap_script(ctx: &Ctx, run_id: i64, body: &str, ok_expr: &str, msg_expr: &str) -> String {
    let dir = &actions_dir(ctx);
    let log = format!(r"{dir}\run-{run_id}.log");
    let done = format!(r"{dir}\run-{run_id}.done");
    format!(
        "# Command Kestrel run #{run_id} (approved in the dashboard)\n$ErrorActionPreference = 'Continue'\nStart-Transcript -Path {log} -Append | Out-Null\n{body}\n@{{ ok = [bool]({ok}); message = [string]({msg}); finished = (Get-Date).ToString('o') }} | ConvertTo-Json | Set-Content -Path {done} -Encoding UTF8\nStop-Transcript | Out-Null\n{restart}",
        log = ps_quote(&log),
        done = ps_quote(&done),
        ok = ok_expr,
        msg = msg_expr,
        restart = restart_line(ctx)
    )
}

fn compact_script(ctx: &Ctx, run_id: i64, distro: &str, path: &str, docker: bool) -> String {
    let dir = &actions_dir(ctx);
    let dp = format!(r"{dir}\run-{run_id}-diskpart.txt");
    let trim = if docker {
        "wsl.exe -d docker-desktop -- fstrim -v /mnt/docker-desktop-disk\nGet-Process 'Docker Desktop','com.docker.backend','com.docker.build' -ErrorAction SilentlyContinue | Stop-Process -Force".to_string()
    } else {
        format!("wsl.exe -d {} -u root -- fstrim -v /", ps_quote(distro))
    };
    let body = format!(
        "$vhd = {vhd}\n$before = (Get-Item -LiteralPath $vhd).Length\n{trim}\nwsl.exe --shutdown\nStart-Sleep -Seconds 10\n\"select vdisk file=`\"$vhd`\"`r`nattach vdisk readonly`r`ncompact vdisk`r`ndetach vdisk`r`n\" | Set-Content -Path {dp} -Encoding ASCII\ndiskpart /s {dp}\n$code = $LASTEXITCODE\nRemove-Item -LiteralPath {dp} -Force\n$after = (Get-Item -LiteralPath $vhd).Length\n$ok = $code -eq 0\n$out = \"VHDX $([math]::Round($before/1GB,1)) GB -> $([math]::Round($after/1GB,1)) GB (diskpart exit $code)\"\n",
        vhd = ps_quote(path),
        trim = trim,
        dp = ps_quote(&dp)
    );
    wrap_script(ctx, run_id, &body, "$ok", "$out")
}

fn launch_script(ctx: &Ctx, run_id: i64, script: &str, elevated: bool) -> Result<Outcome, String> {
    let dir_win = actions_dir(ctx);
    let dir_wsl = host_path(ctx, &dir_win);
    std::fs::create_dir_all(&dir_wsl).map_err(|e| format!("{dir_wsl}: {e}"))?;
    let name = format!("run-{run_id}.ps1");
    // UTF-8 with BOM so PowerShell 5.1 reads non-ASCII paths correctly.
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(script.replace('\n', "\r\n").as_bytes());
    std::fs::write(std::path::Path::new(&dir_wsl).join(&name), bytes).map_err(|e| e.to_string())?;
    let win_path = format!(r"{dir_win}\{name}");
    let r = ctx.host.call(
        "run_script",
        json!({"script": win_path, "elevated": elevated}),
        Duration::from_secs(120),
    )?;
    if r["launched"] == true {
        Ok(Outcome::External(tr!(
            "script {win_path} is running on Windows{}",
            "skrip {win_path} berjalan di Windows{}",
            if elevated { " (admin)" } else { "" }
        )))
    } else if r["cancelled"] == true {
        Err(tr!(
            "UAC declined; nothing was run",
            "UAC ditolak; tidak ada yang dijalankan"
        ))
    } else {
        Err(tr!(
            "failed to run the script: {r}",
            "gagal menjalankan skrip: {r}"
        ))
    }
}

fn check_external(ctx: &Ctx, run_id: i64) {
    let done = std::path::Path::new(&host_path(ctx, &actions_dir(ctx)))
        .join(format!("run-{run_id}.done"))
        .display()
        .to_string();
    let Ok(raw) = std::fs::read(&done) else {
        return;
    };
    let text =
        String::from_utf8_lossy(raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&raw)).to_string();
    let v: Value = serde_json::from_str(&text).unwrap_or(json!({"ok": false, "message": text}));
    let ok = v["ok"] == true;
    let msg = v["message"].as_str().unwrap_or("").trim().to_string();
    let _ = ctx
        .db
        .update_run(run_id, if ok { "done" } else { "failed" }, Some(&msg), None);
    ctx.db.event_msg(
        if ok { "info" } else { "critical" },
        "action",
        &Msg::new("action.script_done", json!({"ok": ok, "message": msg})),
    );
    let _ = std::fs::rename(&done, format!("{done}.read"));
}

fn tail(s: &str, n: usize) -> String {
    let chars: Vec<char> = s.trim().chars().collect();
    if chars.len() <= n {
        chars.into_iter().collect()
    } else {
        format!("…{}", chars[chars.len() - n..].iter().collect::<String>())
    }
}

/// Set `key=value` inside `[section]`, replacing an existing key or adding it.
pub fn set_ini_key(text: &str, section: &str, key: &str, value: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut in_section = false;
    let mut found_section = false;
    let mut done = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            if in_section && !done {
                out.push(format!("{key}={value}"));
                done = true;
            }
            in_section = t[1..t.len() - 1].trim().eq_ignore_ascii_case(section);
            found_section |= in_section;
        } else if in_section && !done {
            if let Some((k, _)) = t.split_once('=') {
                if k.trim().eq_ignore_ascii_case(key) {
                    out.push(format!("{key}={value}"));
                    done = true;
                    continue;
                }
            }
        }
        out.push(line.to_string());
    }
    if !done {
        if !found_section {
            if !out.is_empty() && !out.last().is_some_and(|l| l.trim().is_empty()) {
                out.push(String::new());
            }
            out.push(format!("[{section}]"));
        }
        out.push(format!("{key}={value}"));
    }
    out.join("\r\n") + "\r\n"
}

/// Total bytes that available plans return to C: (labels made by `on_c`).
/// The one count of suggested fixes every part of the UI uses (tab badge,
/// Command center line, its "N more" link): `ready` can be reviewed and run,
/// `manual` are steps you do by hand, `held` cannot run right now; `total` is
/// what the tab badge shows (ready + manual).
pub fn fix_counts(plans: &[Plan]) -> serde_json::Value {
    let ready = plans.iter().filter(|p| p.available && !p.manual).count();
    let manual = plans.iter().filter(|p| p.manual).count();
    let held = plans.iter().filter(|p| !p.available && !p.manual).count();
    serde_json::json!({"ready": ready, "manual": manual, "held": held, "total": ready + manual})
}

pub fn total_estimate(plans: &[Plan]) -> u64 {
    plans
        .iter()
        .filter(|p| {
            p.available && (p.est_label.contains(" on C:") || p.est_label.contains(" di C:"))
        })
        .filter_map(|p| p.est_bytes)
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_reconcile_logs_each_interrupted_run() {
        let db = crate::db::Db::memory();
        let crate::db::Queued::New(id) =
            db.create_run("x", "Shrink", now_ms(), "cmd", None).unwrap()
        else {
            panic!("must queue");
        };
        db.update_run(id, "running", None, None).unwrap();
        assert_eq!(reconcile_interrupted(&db), 1);
        assert_eq!(db.run(id).unwrap().1, "failed");
        let ev = db.events(5).unwrap();
        assert!(
            ev.iter()
                .any(|e| e["title"].as_str().unwrap_or("").contains("Shrink")),
            "{ev:?}"
        );
        assert_eq!(reconcile_interrupted(&db), 0, "nothing left to reconcile");
    }

    #[test]
    fn windows_scripts_time_out_after_the_deadline() {
        let db = crate::db::Db::memory();
        let crate::db::Queued::New(id) = db.create_run("x", "Compact", 1_000, "cmd", None).unwrap()
        else {
            panic!("must queue");
        };
        db.update_run(id, "external", None, None).unwrap();
        assert_eq!(expire_external(&db, 1_000 + EXTERNAL_DEADLINE_MS - 1), 0);
        assert_eq!(db.run(id).unwrap().1, "external");
        assert_eq!(expire_external(&db, 1_000 + EXTERNAL_DEADLINE_MS + 1), 1);
        assert_eq!(db.run(id).unwrap().1, "failed");
        assert!(db.due_runs(u64::MAX / 2).is_empty(), "no more polling");
        let ev = db.events(5).unwrap();
        assert!(
            ev.iter()
                .any(|e| e["title"].as_str().unwrap_or("").contains("Compact")),
            "{ev:?}"
        );
    }

    #[test]
    fn refusal_reads_as_a_sentence_in_both_languages() {
        for lang in ["en", "id"] {
            for msg in [
                crate::i18n::with_lang(lang, || already_active(7)),
                crate::i18n::with_lang(lang, || script_still_running(7)),
            ] {
                assert!(msg.contains("(run 7)"), "{msg}");
                // Shown to people as is, not run through the tool-error mapper.
                assert!(!crate::errors::looks_raw(&msg), "{lang}: {msg}");
            }
        }
    }

    /// A temp folder removed when the test ends, also when it fails.
    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_windows_script_without_a_result_blocks_for_three_hours() {
        let dir = TempDir(
            std::env::temp_dir().join(format!("kestrel-actions-test-{}", std::process::id())),
        );
        std::fs::create_dir_all(&dir.0).unwrap();
        let now = std::time::SystemTime::now();
        assert!(!script_may_be_running(&dir.0, 5, now), "no script");
        std::fs::write(dir.0.join("run-5.ps1"), "x").unwrap();
        assert!(script_may_be_running(&dir.0, 5, now));
        assert!(!script_may_be_running(&dir.0, 6, now), "other run");
        // Older than the limit: counts as ended.
        let later = now + SCRIPT_MAX_AGE + Duration::from_secs(60);
        assert!(!script_may_be_running(&dir.0, 5, later));
        // A result file, read or not, means it finished.
        std::fs::write(dir.0.join("run-5.done.read"), "{}").unwrap();
        assert!(!script_may_be_running(&dir.0, 5, now));
        std::fs::remove_file(dir.0.join("run-5.done.read")).unwrap();
        std::fs::write(dir.0.join("run-5.done"), "{}").unwrap();
        assert!(!script_may_be_running(&dir.0, 5, now));
    }

    #[test]
    fn failed_runs_of_one_action_newest_first() {
        let db = crate::db::Db::memory();
        let mut ids = Vec::new();
        for a in ["x", "y", "x"] {
            let crate::db::Queued::New(id) = db.create_run(a, "T", 1, "c", None).unwrap() else {
                panic!("must queue");
            };
            db.update_run(id, "failed", None, None).unwrap();
            ids.push(id);
        }
        assert_eq!(db.failed_runs_of("x", 3), vec![ids[2], ids[0]]);
        assert!(db.failed_runs_of("z", 3).is_empty());
    }

    #[test]
    fn one_shared_fix_count() {
        let plan = |id: &str, available: bool, manual: bool| Plan {
            id: id.into(),
            kind: Kind::Manual,
            title: String::new(),
            summary: String::new(),
            est_bytes: None,
            est_label: String::new(),
            command: String::new(),
            impact: String::new(),
            risk: "low",
            risk_detail: String::new(),
            reversible: true,
            undo: String::new(),
            needs_admin: false,
            needs_wsl_shutdown: false,
            available,
            unavailable_reason: None,
            warning: None,
            manual,
        };
        // Six that can run, one by hand (pagefile), one held: the badge says 7.
        let mut plans: Vec<Plan> = (0..6)
            .map(|i| plan(&format!("p{i}"), true, false))
            .collect();
        plans.push(plan("pagefile", false, true));
        plans.push(plan("held", false, false));
        let c = fix_counts(&plans);
        assert_eq!(c["ready"], 6);
        assert_eq!(c["manual"], 1);
        assert_eq!(c["held"], 1);
        assert_eq!(c["total"], 7, "badge = ready + by hand");
    }

    #[test]
    fn ini_add_to_existing_section() {
        let out = set_ini_key(
            "[wsl2]\nmaxCrashDumpCount=1\n",
            "wsl2",
            "autoMemoryReclaim",
            "dropCache",
        );
        assert_eq!(
            out,
            "[wsl2]\r\nmaxCrashDumpCount=1\r\nautoMemoryReclaim=dropCache\r\n"
        );
    }

    #[test]
    fn ini_replace_and_new_section() {
        let out = set_ini_key(
            "[wsl2]\nmemory=4GB\n[experimental]\nx=1\n",
            "wsl2",
            "memory",
            "8GB",
        );
        assert!(out.contains("memory=8GB") && !out.contains("memory=4GB"));
        assert!(out.find("memory=8GB").unwrap() < out.find("[experimental]").unwrap());
        let out = set_ini_key("", "wsl2", "memory", "8GB");
        assert_eq!(out, "[wsl2]\r\nmemory=8GB\r\n");
    }

    fn sample_plans() -> Vec<Plan> {
        use crate::analysis::analyze;
        use crate::state::Module;
        let st = State {
            host_storage: Module::ok(
                json!({
                    "volumes": [{"letter": "C", "kind": "fixed", "total": 500u64 * 1073741824, "free": 40u64 * 1073741824, "used": 460u64 * 1073741824}],
                    "swap_files": [{"path": "C:\\Temp\\x\\swap.vhdx", "bytes": 3u64 * 1073741824, "in_use": false}],
                    "system_files": [{"name": "hiberfil.sys", "bytes": 6u64 * 1073741824}],
                    "wslconfig": {"content": "[wsl2]\nautoMemoryReclaim=dropCache\n"}
                }),
                "test",
            ),
            ..Default::default()
        };
        let cfg = Config::default();
        let ex = Extras::default();
        let an = analyze(&st, &cfg, &ex, Mode::Windows);
        catalog(&st, &an, &ex, &cfg, Mode::Windows)
    }

    #[test]
    fn plans_follow_language() {
        crate::i18n::set("en");
        let plans = sample_plans();
        let swap = plans.iter().find(|p| p.id == "delete-stale-swap").unwrap();
        assert_eq!(swap.title, "Delete old WSL swap files");
        assert_eq!(swap.est_label, "+3.0 GiB on C:");
        assert_eq!(total_estimate(&plans), 9 * 1073741824);
        crate::i18n::set("id");
        let plans = sample_plans();
        let swap = plans.iter().find(|p| p.id == "delete-stale-swap").unwrap();
        assert_eq!(swap.title, "Hapus file swap WSL lama");
        assert_eq!(swap.est_label, "+3,0 GiB di C:");
        assert_eq!(total_estimate(&plans), 9 * 1073741824);
    }

    fn plans_for(st: &State, mode: Mode) -> Vec<Plan> {
        let cfg = Config::default();
        let ex = Extras::default();
        let an = crate::analysis::analyze(st, &cfg, &ex, mode);
        catalog(st, &an, &ex, &cfg, mode)
    }

    #[test]
    fn docker_prune_needs_something_to_remove() {
        use crate::state::Module;
        let df = |containers: u64, cache: u64| {
            json!({"reclaimable": 3_676_000_000u64, "rows": [
                {"type": "Images", "reclaimable": 3_676_000_000u64},
                {"type": "Containers", "reclaimable": containers},
                {"type": "Build Cache", "reclaimable": cache}]})
        };
        let mut st = State {
            host_fast: Module::ok(json!({"docker_running": true}), "test"),
            docker_df: Module::ok(df(0, 0), "test"),
            ..Default::default()
        };
        let has = |st: &State| {
            plans_for(st, Mode::Linux)
                .iter()
                .any(|p| p.id == "docker-prune")
        };
        assert!(!has(&st), "only unused tagged images: prune frees nothing");
        st.docker_df = Module::ok(df(0, 500_000_000), "test");
        assert!(has(&st));
        st.docker_df = Module::default();
        assert!(has(&st), "not measured yet: suggest checking first");
    }

    #[test]
    fn wsl_reclaim_only_with_wsl() {
        use crate::state::Module;
        let mut st = State {
            host_storage: Module::ok(
                json!({"distros": {"items": []}, "wslconfig": {"content": ""}}),
                "test",
            ),
            host_fast: Module::ok(
                json!({"memory": {"total": 16u64 << 30, "in_use": 3u64 << 30}}),
                "test",
            ),
            ..Default::default()
        };
        let reclaim = |st: &State| {
            plans_for(st, Mode::Windows)
                .into_iter()
                .find(|p| p.id == "wslconfig-autoreclaim")
        };
        assert!(reclaim(&st).is_none(), "Windows without WSL");
        st.host_storage = Module::ok(
            json!({"distros": {"items": [{"name": "Ubuntu"}]}, "wslconfig": {"content": ""}}),
            "test",
        );
        let p = reclaim(&st).expect("WSL installed");
        assert!(
            !p.est_label.contains("0 B"),
            "no zero estimate: {}",
            p.est_label
        );
    }

    #[test]
    fn pagefile_room_keeps_commit_headroom() {
        let g = 1073741824u64;
        // 24 GiB pagefile, 0.5 GiB used, commit 35 of 55 GiB: 16 GiB (commit room − 4 GiB).
        assert_eq!(pagefile_shrink(24 * g, g / 2, 35 * g, 55 * g), Some(16 * g));
        // Commit close to the limit: no safe room.
        assert_eq!(pagefile_shrink(24 * g, g / 2, 53 * g, 55 * g), None);
    }

    #[test]
    fn quoting() {
        assert_eq!(ps_quote("C:\\Users\\O'Brien"), "'C:\\Users\\O''Brien'");
    }
}
