//! kestrel-desk: a small native panel on the Windows desktop that shows the
//! Command Kestrel summary (`GET /api/desk`).
//!
//! The window is owned by the desktop (Progman) and kept at the bottom of the
//! z-order, so it sits on the wallpaper under every other window and survives
//! "Show desktop". Left click opens the dashboard; right click shows a menu.
//! It also restarts the dashboard when WSL was restarted (see `watchdog`).
//!
//! Options: --url http://127.0.0.1:8765  --monitor auto|primary|secondary
//!          --corner tr|tl|br|bl  --interval 30

#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
mod lang;
#[cfg(windows)]
mod draw;
// Used by the Windows window code; compiled everywhere so their tests run on Linux.
#[cfg_attr(not(windows), allow(dead_code))]
mod net;
#[cfg_attr(not(windows), allow(dead_code))]
mod watchdog;
#[cfg(windows)]
mod win;

/// Parsed command-line options.
#[derive(Debug, Clone, PartialEq)]
pub struct Opts {
    pub url: String,
    pub monitor: String,
    pub corner: String,
    pub interval_s: u64,
}

impl Default for Opts {
    fn default() -> Self {
        Self {
            url: "http://127.0.0.1:8765".into(),
            monitor: "auto".into(),
            corner: "tr".into(),
            interval_s: 30,
        }
    }
}

/// Parse `--key value` pairs; unknown keys are ignored.
pub fn parse_args(args: &[String]) -> Opts {
    let mut o = Opts::default();
    let mut it = args.iter();
    while let Some(k) = it.next() {
        let Some(v) = it.next() else { break };
        match k.as_str() {
            "--url" => o.url = v.trim_end_matches('/').to_string(),
            "--monitor" if matches!(v.as_str(), "auto" | "primary" | "secondary") => {
                o.monitor = v.clone()
            }
            "--corner" if matches!(v.as_str(), "tr" | "tl" | "br" | "bl") => o.corner = v.clone(),
            "--interval" => o.interval_s = v.parse().unwrap_or(30).clamp(5, 3600),
            _ => {}
        }
    }
    o
}

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    win::run(parse_args(&args));
}

#[cfg(not(windows))]
fn main() {
    eprintln!("kestrel-desk only runs on Windows (build: make desk)");
    std::process::exit(2);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn args() {
        assert_eq!(parse_args(&[]), Opts::default());
        let o = parse_args(&s(&[
            "--monitor",
            "primary",
            "--corner",
            "bl",
            "--interval",
            "2",
            "--url",
            "http://x:1/",
        ]));
        assert_eq!(o.monitor, "primary");
        assert_eq!(o.corner, "bl");
        assert_eq!(o.interval_s, 5);
        assert_eq!(o.url, "http://x:1");
        assert_eq!(parse_args(&s(&["--corner", "middle"])).corner, "tr");
    }
}
