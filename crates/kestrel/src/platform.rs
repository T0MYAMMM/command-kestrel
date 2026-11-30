//! Which machine the collector is watching, decided once at start.
//!
//! - `Wsl`: Linux daemon inside WSL2; Windows metrics come from `kestrel.exe helper`.
//! - `Windows`: native Windows; Windows metrics are read in-process.
//! - `Linux`, `MacOs`: native; metrics come from `/proc`, `sysinfo` and the OS.
//!
//! `KESTREL_PLATFORM=linux|wsl|macos|windows` overrides detection (for testing).

use serde_json::{json, Value};

/// Runtime platform mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Wsl,
    Windows,
    Linux,
    MacOs,
}

impl Mode {
    /// Detect the mode from the build target and, on Linux, WSL markers.
    pub fn detect() -> Self {
        if let Ok(v) = std::env::var("KESTREL_PLATFORM") {
            if let Some(m) = Self::parse(&v) {
                return m;
            }
        }
        if cfg!(windows) {
            Mode::Windows
        } else if cfg!(target_os = "macos") {
            Mode::MacOs
        } else if is_wsl() {
            Mode::Wsl
        } else {
            Mode::Linux
        }
    }

    /// Parse a mode name.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "wsl" => Some(Mode::Wsl),
            "windows" => Some(Mode::Windows),
            "linux" => Some(Mode::Linux),
            "macos" | "mac" | "darwin" => Some(Mode::MacOs),
            _ => None,
        }
    }

    /// Stable id used by the API and the UI.
    pub fn id(self) -> &'static str {
        match self {
            Mode::Wsl => "wsl",
            Mode::Windows => "windows",
            Mode::Linux => "linux",
            Mode::MacOs => "macos",
        }
    }

    /// The host OS is Windows (metrics from `kestrel-win`).
    pub fn windows_host(self) -> bool {
        matches!(self, Mode::Wsl | Mode::Windows)
    }

    /// WSL distros and VHDX files exist on this host.
    pub fn has_wsl(self) -> bool {
        self.windows_host()
    }

    /// The collector runs inside a VM guest (WSL) and also reads the guest.
    pub fn in_guest(self) -> bool {
        self == Mode::Wsl
    }

    /// Name of the host OS for labels.
    /// Mode name for text: "WSL", "Windows", "Linux", "macOS".
    pub fn label(self) -> &'static str {
        match self {
            Mode::Wsl => "WSL",
            Mode::Windows => "Windows",
            Mode::Linux => "Linux",
            Mode::MacOs => "macOS",
        }
    }

    pub fn host_label(self) -> &'static str {
        match self {
            Mode::Wsl | Mode::Windows => "Windows",
            Mode::Linux => "Linux",
            Mode::MacOs => "macOS",
        }
    }

    /// Command used to reach Docker from the collector.
    pub fn default_docker_cli(self) -> &'static str {
        match self {
            Mode::Wsl => "docker.exe",
            _ => "docker",
        }
    }

    /// Descriptor sent to the UI so it can hide modules that do not apply.
    pub fn json(self) -> Value {
        json!({
            "mode": self.id(),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "host": self.host_label(),
            "guest": if self.in_guest() { Some("WSL") } else { None },
            "features": {
                "wsl": self.has_wsl(),
                "guest": self.in_guest(),
                "commit": self.windows_host(),
                "pagefile": self.windows_host(),
                "vmmem": self.has_wsl(),
                "scan_windows": self.windows_host(),
                "scan_unix": !matches!(self, Mode::Windows),
            },
        })
    }
}

/// True inside WSL (interop marker or the distro variable).
fn is_wsl() -> bool {
    std::env::var_os("WSL_DISTRO_NAME").is_some()
        || std::path::Path::new("/proc/sys/fs/binfmt_misc/WSLInterop").exists()
        || std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .map(|s| s.to_ascii_lowercase().contains("microsoft"))
            .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_names() {
        assert_eq!(Mode::parse("WSL"), Some(Mode::Wsl));
        assert_eq!(Mode::parse("darwin"), Some(Mode::MacOs));
        assert_eq!(Mode::parse("bsd"), None);
    }

    #[test]
    fn features_follow_mode() {
        assert!(Mode::Wsl.in_guest());
        assert!(!Mode::Windows.in_guest());
        assert!(Mode::Windows.has_wsl());
        assert!(!Mode::Linux.has_wsl());
        assert_eq!(Mode::MacOs.json()["features"]["commit"], false);
    }
}
