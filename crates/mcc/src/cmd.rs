//! Running external commands with a timeout, without flashing a console
//! window on Windows.

use std::process::{Command, Stdio};
use std::time::Duration;

/// A `Command` that never opens a console window on Windows.
pub fn command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// Run a command with a timeout; returns stdout bytes on success.
pub fn run(cmd: &str, args: &[&str], timeout: Duration) -> Result<Vec<u8>, String> {
    let mut child = command(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{cmd}: {e}"))?;
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(tr!(
                    "{cmd}: timeout after {}s",
                    "{cmd}: timeout setelah {} dtk",
                    timeout.as_secs()
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.to_string()),
        }
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        let err = decode(&out.stderr);
        let msg = if err.trim().is_empty() {
            decode(&out.stdout)
        } else {
            err
        };
        Err(format!(
            "{cmd} exit {}: {}",
            out.status.code().unwrap_or(-1),
            msg.trim()
        ))
    }
}

/// Decode output that may be UTF-16LE (wsl.exe) or UTF-8.
pub fn decode(raw: &[u8]) -> String {
    let looks_utf16 = raw.len() >= 4 && raw.iter().skip(1).step_by(2).take(16).all(|&b| b == 0);
    if looks_utf16 {
        let words: Vec<u16> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&words)
            .trim_start_matches('\u{feff}')
            .to_string()
    } else {
        String::from_utf8_lossy(raw).to_string()
    }
}
