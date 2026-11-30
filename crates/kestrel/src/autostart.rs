//! `kestrel autostart install|remove|status`: start the dashboard at login.
//!
//! - Linux: systemd user unit `~/.config/systemd/user/kestrel.service`
//! - macOS: LaunchAgent `~/Library/LaunchAgents/io.github.command-kestrel.plist`
//! - Windows and WSL: hidden `command-kestrel.vbs` in the Startup folder
//!   (in WSL it runs `wsl.exe -d <distro> --exec <kestrel> serve`, which keeps the
//!   WSL VM running while you are logged in).

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::cmd;
use crate::config::user_home;
use crate::platform::Mode;

const VBS_NAME: &str = "command-kestrel.vbs";
const UNIT_NAME: &str = "kestrel.service";
const AGENT_LABEL: &str = "io.github.command-kestrel";
/// Names used before the rename (0.1.x, "Machine Command Center"); install
/// removes them so the dashboard does not start twice.
const LEGACY_VBS: &str = "machine-command-center.vbs";
const LEGACY_UNIT: &str = "mcc.service";
const LEGACY_AGENT: &str = "io.github.mcc";

/// Run the subcommand; returns the process exit code.
pub fn run(mode: Mode, action: &str) -> i32 {
    let exe = match std::env::current_exe() {
        Ok(p) => launcher_for(&p),
        Err(e) => {
            eprintln!("cannot find this executable: {e}");
            return 1;
        }
    };
    let res = match (mode, action) {
        (Mode::Linux, "install") => systemd_install(&exe),
        (Mode::Linux, "remove") => systemd_remove(),
        (Mode::Linux, "status") => systemd_status(),
        (Mode::MacOs, "install") => launchd_install(&exe),
        (Mode::MacOs, "remove") => launchd_remove(),
        (Mode::MacOs, "status") => launchd_status(),
        (Mode::Wsl | Mode::Windows, "install") => vbs_install(mode, &exe),
        (Mode::Wsl | Mode::Windows, "remove") => vbs_remove(mode),
        (Mode::Wsl | Mode::Windows, "status") => vbs_status(mode),
        _ => Err("usage: kestrel autostart install|remove|status".into()),
    };
    match res {
        Ok(msg) => {
            println!("{msg}");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

/// Prefer the `./kestrel` launcher of a source checkout (it rebuilds when needed).
fn launcher_for(exe: &Path) -> PathBuf {
    if let Some(home) = crate::config::find_home() {
        let l = home.join("kestrel");
        if l.is_file() && cfg!(unix) {
            return l;
        }
    }
    exe.to_path_buf()
}

// ---------- Linux: systemd user unit ----------

fn unit_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| user_home().join(".config"))
        .join("systemd/user")
        .join(UNIT_NAME)
}

/// systemd unit text for `exe`.
pub fn unit_text(exe: &Path) -> String {
    format!(
        "[Unit]\nDescription=Command Kestrel dashboard (127.0.0.1)\n\n[Service]\nExecStart={} serve\nRestart=on-failure\nRestartSec=10\nNice=10\n\n[Install]\nWantedBy=default.target\n",
        systemd_quote(&exe.display().to_string())
    )
}

fn systemd_quote(s: &str) -> String {
    if s.contains(' ') {
        format!("\"{}\"", s.replace('"', "\\\""))
    } else {
        s.to_string()
    }
}

fn systemctl(args: &[&str]) -> Result<String, String> {
    let mut a = vec!["--user"];
    a.extend_from_slice(args);
    cmd::run("systemctl", &a, Duration::from_secs(30)).map(|o| cmd::decode(&o))
}

fn systemd_install(exe: &Path) -> Result<String, String> {
    let legacy = unit_path().with_file_name(LEGACY_UNIT);
    if legacy.exists() {
        let _ = systemctl(&["disable", "--now", LEGACY_UNIT]);
        let _ = std::fs::remove_file(&legacy);
    }
    let p = unit_path();
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(&p, unit_text(exe)).map_err(|e| format!("{}: {e}", p.display()))?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "--now", UNIT_NAME])?;
    Ok(format!(
        "installed and started: {}\nlogs: journalctl --user -u kestrel -f",
        p.display()
    ))
}

fn systemd_remove() -> Result<String, String> {
    let p = unit_path();
    let _ = systemctl(&["disable", "--now", UNIT_NAME]);
    match std::fs::remove_file(&p) {
        Ok(_) => {
            let _ = systemctl(&["daemon-reload"]);
            Ok(format!("removed: {}", p.display()))
        }
        Err(_) => Ok("not installed".into()),
    }
}

fn systemd_status() -> Result<String, String> {
    let p = unit_path();
    if !p.exists() {
        return Ok("not installed".into());
    }
    let active = systemctl(&["is-active", UNIT_NAME]).unwrap_or_else(|e| e);
    Ok(format!(
        "installed: {}\nstate: {}",
        p.display(),
        active.trim()
    ))
}

// ---------- macOS: LaunchAgent ----------

fn agent_path() -> PathBuf {
    user_home()
        .join("Library/LaunchAgents")
        .join(format!("{AGENT_LABEL}.plist"))
}

/// LaunchAgent plist for `exe`.
pub fn plist_text(exe: &Path) -> String {
    let log = crate::config::data_dir().join("kestrel.log");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>{AGENT_LABEL}</string>\n  <key>ProgramArguments</key>\n  <array><string>{}</string><string>serve</string></array>\n  <key>RunAtLoad</key><true/>\n  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>\n  <key>ProcessType</key><string>Background</string>\n  <key>StandardErrorPath</key><string>{}</string>\n</dict>\n</plist>\n",
        xml_escape(&exe.display().to_string()),
        xml_escape(&log.display().to_string())
    )
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn launchd_domain() -> String {
    #[cfg(unix)]
    let uid = unsafe { libc::getuid() };
    #[cfg(not(unix))]
    let uid = 0;
    format!("gui/{uid}")
}

fn launchd_install(exe: &Path) -> Result<String, String> {
    let legacy = agent_path().with_file_name(format!("{LEGACY_AGENT}.plist"));
    if legacy.exists() {
        let path = legacy.display().to_string();
        let _ = cmd::run(
            "launchctl",
            &["bootout", &launchd_domain(), &path],
            Duration::from_secs(20),
        );
        let _ = std::fs::remove_file(&legacy);
    }
    let p = agent_path();
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let _ = std::fs::create_dir_all(crate::config::data_dir());
    std::fs::write(&p, plist_text(exe)).map_err(|e| format!("{}: {e}", p.display()))?;
    let path = p.display().to_string();
    let domain = launchd_domain();
    let _ = cmd::run(
        "launchctl",
        &["bootout", &domain, &path],
        Duration::from_secs(20),
    );
    cmd::run(
        "launchctl",
        &["bootstrap", &domain, &path],
        Duration::from_secs(20),
    )?;
    Ok(format!("installed and started: {path}"))
}

fn launchd_remove() -> Result<String, String> {
    let p = agent_path();
    if !p.exists() {
        return Ok("not installed".into());
    }
    let path = p.display().to_string();
    let _ = cmd::run(
        "launchctl",
        &["bootout", &launchd_domain(), &path],
        Duration::from_secs(20),
    );
    std::fs::remove_file(&p).map_err(|e| e.to_string())?;
    Ok(format!("removed: {path}"))
}

fn launchd_status() -> Result<String, String> {
    let p = agent_path();
    if !p.exists() {
        return Ok("not installed".into());
    }
    let target = format!("{}/{AGENT_LABEL}", launchd_domain());
    let loaded = cmd::run("launchctl", &["print", &target], Duration::from_secs(20)).is_ok();
    Ok(format!("installed: {}\nloaded: {loaded}", p.display()))
}

// ---------- Windows / WSL: Startup folder ----------

/// The Startup folder as this process sees it, plus its Windows form.
fn startup_dir(mode: Mode) -> Result<PathBuf, String> {
    if mode == Mode::Windows {
        let appdata = std::env::var("APPDATA").map_err(|_| "APPDATA is not set".to_string())?;
        return Ok(PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs\Startup"));
    }
    let out = cmd::run(
        "powershell.exe",
        &[
            "-NoProfile",
            "-Command",
            "[Environment]::GetFolderPath('Startup')",
        ],
        Duration::from_secs(30),
    )?;
    let win = cmd::decode(&out).trim().to_string();
    if win.is_empty() {
        return Err("could not read the Windows Startup folder".into());
    }
    Ok(PathBuf::from(crate::util::win_to_wsl(&win)))
}

/// VBScript that starts the dashboard without a window.
pub fn vbs_text(mode: Mode, exe: &Path, distro: Option<&str>) -> String {
    let run = match (mode, distro) {
        (Mode::Wsl, Some(d)) => format!("wsl.exe -d {d} --exec {} serve", exe.display()),
        _ => format!("\"\"{}\"\" serve", exe.display()),
    };
    format!(
        "' Command Kestrel: start the dashboard hidden at logon\r\nCreateObject(\"WScript.Shell\").Run \"{run}\", 0, False\r\n"
    )
}

fn vbs_install(mode: Mode, exe: &Path) -> Result<String, String> {
    let dir = startup_dir(mode)?;
    let distro = std::env::var("WSL_DISTRO_NAME").ok();
    if mode == Mode::Wsl && distro.is_none() {
        return Err("WSL_DISTRO_NAME is not set; run this from inside WSL".into());
    }
    let _ = std::fs::remove_file(dir.join(LEGACY_VBS));
    let p = dir.join(VBS_NAME);
    std::fs::write(&p, vbs_text(mode, exe, distro.as_deref()))
        .map_err(|e| format!("{}: {e}", p.display()))?;
    let mut msg = format!("installed: {}", p.display());
    if mode == Mode::Wsl {
        msg.push_str("\nnote: the hidden wsl.exe keeps the WSL VM running while you are logged in");
    }
    Ok(msg)
}

fn vbs_remove(mode: Mode) -> Result<String, String> {
    let p = startup_dir(mode)?.join(VBS_NAME);
    match std::fs::remove_file(&p) {
        Ok(_) => Ok(format!("removed: {}", p.display())),
        Err(_) => Ok("not installed".into()),
    }
}

fn vbs_status(mode: Mode) -> Result<String, String> {
    let p = startup_dir(mode)?.join(VBS_NAME);
    match std::fs::read_to_string(&p) {
        Ok(t) => Ok(format!("installed: {}\n{}", p.display(), t.trim())),
        Err(_) => Ok("not installed".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_quotes_paths_with_spaces() {
        let t = unit_text(Path::new("/opt/my apps/kestrel"));
        assert!(t.contains("ExecStart=\"/opt/my apps/kestrel\" serve"));
    }

    #[test]
    fn plist_has_label_and_args() {
        let t = plist_text(Path::new("/usr/local/bin/kestrel"));
        assert!(t.contains("<string>io.github.command-kestrel</string>"));
        assert!(t.contains("<string>/usr/local/bin/kestrel</string><string>serve</string>"));
    }

    #[test]
    fn vbs_for_wsl_and_windows() {
        let w = vbs_text(Mode::Wsl, Path::new("/home/u/kestrel"), Some("Ubuntu"));
        assert!(w.contains("wsl.exe -d Ubuntu --exec /home/u/kestrel serve"));
        let n = vbs_text(Mode::Windows, Path::new(r"C:\Tools\kestrel.exe"), None);
        assert!(n.contains(r#"""C:\Tools\kestrel.exe"" serve"#));
    }
}
