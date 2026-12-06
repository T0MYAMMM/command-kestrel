//! Client for the long-lived Windows helper (`kestrel.exe helper`) started through
//! WSL interop. One process, JSON lines both ways; it is restarted with a
//! back-off if it dies, and killed (then restarted) when it stops answering:
//! [`HUNG_AFTER`] timeouts in a row with no reply in between.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::util::now_ms;

/// Calls waiting for a reply: request id → (helper generation, reply channel).
type Pending = Arc<Mutex<HashMap<u64, (u64, Sender<Value>)>>>;

/// Ends the Windows side of a helper by its Windows pid.
type WindowsKiller = Box<dyn Fn(u64) + Send + Sync>;

/// Timeouts in a row, with no reply in between, after which the helper
/// counts as hung. One slow call is not enough: a UAC prompt or a long scan
/// runs on its own thread on the Windows side while `fast` keeps answering.
const HUNG_AFTER: u32 = 3;

struct Proc {
    child: Child,
    stdin: ChildStdin,
}

/// Handle to the helper; cheap to share behind an Arc.
pub struct Helper {
    path: PathBuf,
    proc: Mutex<Option<Proc>>,
    pending: Pending,
    next_id: AtomicU64,
    status: Arc<Mutex<HelperStatus>>,
    /// Timeouts since the last reply.
    timeouts: AtomicU32,
    /// Counts helper processes; changed only under the `proc` lock.
    generation: AtomicU64,
    kill_windows: WindowsKiller,
}

/// What the UI shows about the helper.
#[derive(Debug, Clone, Default)]
pub struct HelperStatus {
    pub pid: Option<u32>,
    pub windows_pid: Option<u64>,
    pub started_ms: Option<u64>,
    pub restarts: u64,
    pub last_error: Option<String>,
    pub last_attempt: Option<Instant>,
    /// Helpers killed because they stopped answering.
    pub hung_kills: u64,
}

impl Helper {
    /// Create the client; the process starts lazily on the first call.
    pub fn new(path: PathBuf) -> Arc<Self> {
        Self::with_killer(path, Box::new(taskkill))
    }

    fn with_killer(path: PathBuf, kill_windows: WindowsKiller) -> Arc<Self> {
        Arc::new(Self {
            path,
            proc: Mutex::new(None),
            pending: Arc::new(Mutex::new(HashMap::new())),
            next_id: AtomicU64::new(1),
            status: Arc::new(Mutex::new(HelperStatus::default())),
            timeouts: AtomicU32::new(0),
            generation: AtomicU64::new(0),
            kill_windows,
        })
    }

    /// Current status snapshot.
    pub fn status(&self) -> HelperStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Status as JSON for the API.
    pub fn status_json(&self) -> Value {
        let s = self.status();
        json!({
            "path": self.path.display().to_string(),
            "running": s.pid.is_some(),
            "pid_interop": s.pid,
            "windows_pid": s.windows_pid,
            "started_ms": s.started_ms,
            "restarts": s.restarts,
            "hung_kills": s.hung_kills,
            "last_error": s.last_error,
        })
    }

    fn ensure_started(&self, guard: &mut Option<Proc>) -> Result<(), String> {
        if let Some(p) = guard.as_mut() {
            match p.child.try_wait() {
                Ok(None) => return Ok(()),
                _ => {
                    *guard = None;
                    self.set_dead(&tr!("helper exited", "helper berhenti"));
                }
            }
        }
        {
            let mut st = self.status.lock().map_err(|e| e.to_string())?;
            if let Some(t) = st.last_attempt {
                if t.elapsed() < Duration::from_secs(10) {
                    return Err(st.last_error.clone().unwrap_or_else(not_running));
                }
            }
            st.last_attempt = Some(Instant::now());
            // A new helper announces its own pid; never keep a dead one's,
            // or a later kill could hit a reused pid.
            st.windows_pid = None;
        }
        if !self.path.exists() {
            let msg = tr!(
                "Windows helper not found: {} (build it with `make windows`, or put kestrel.exe next to kestrel)",
                "Helper Windows tidak ditemukan: {} (build dengan `make windows`, atau taruh kestrel.exe di sebelah kestrel)",
                self.path.display()
            );
            self.set_dead(&msg);
            return Err(msg);
        }
        let mut child = Command::new(&self.path)
            .arg("helper")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                let msg = tr!(
                    "could not start helper: {e}",
                    "helper tidak bisa dijalankan: {e}"
                );
                self.set_dead(&msg);
                msg
            })?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let pending = self.pending.clone();
        let status = self.status.clone();
        let child_pid = child.id();
        std::thread::Builder::new()
            .name("helper-reader".into())
            .spawn(move || {
                let reader = BufReader::new(stdout);
                for line in reader.lines() {
                    let Ok(line) = line else { break };
                    let Ok(v) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    let id = v["id"].as_u64().unwrap_or(0);
                    if id == 0 {
                        if let Ok(mut s) = status.lock() {
                            s.windows_pid = v.pointer("/data/pid").and_then(|p| p.as_u64());
                        }
                        continue;
                    }
                    if let Some((_, tx)) = pending.lock().ok().and_then(|mut p| p.remove(&id)) {
                        let _ = tx.send(v);
                    }
                }
                // Only if this is still the current process: a killed helper's
                // reader may finish after its replacement has started.
                if let Ok(mut s) = status.lock() {
                    if s.pid == Some(child_pid) {
                        s.pid = None;
                        s.last_error = Some(tr!("helper stdout closed", "stdout helper tertutup"));
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        if let Ok(mut s) = self.status.lock() {
            if s.started_ms.is_some() {
                s.restarts += 1;
            }
            s.pid = Some(child.id());
            s.started_ms = Some(now_ms());
            s.last_error = None;
        }
        *guard = Some(Proc { child, stdin });
        Ok(())
    }

    fn set_dead(&self, msg: &str) {
        if let Ok(mut s) = self.status.lock() {
            s.pid = None;
            s.last_error = Some(msg.to_string());
        }
    }

    /// Send a command and wait for its reply (the `data` field).
    pub fn call(&self, cmd: &str, args: Value, timeout: Duration) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = channel();
        {
            let mut guard = self.proc.lock().map_err(|e| e.to_string())?;
            self.ensure_started(&mut guard)?;
            // Registered under the `proc` lock with the current generation, so
            // a kill drops exactly the calls sent to the killed process.
            let generation = self.generation.load(Ordering::Relaxed);
            self.pending
                .lock()
                .map_err(|e| e.to_string())?
                .insert(id, (generation, tx));
            let line = format!("{}\n", json!({"id": id, "cmd": cmd, "args": args}));
            let p = guard.as_mut().ok_or_else(not_running)?;
            if let Err(e) = p
                .stdin
                .write_all(line.as_bytes())
                .and_then(|_| p.stdin.flush())
            {
                let _ = p.child.kill();
                *guard = None;
                self.set_dead(&tr!("write failed: {e}", "gagal menulis: {e}"));
                self.pending.lock().ok().map(|mut p| p.remove(&id));
                return Err(tr!(
                    "helper write failed: {e}",
                    "gagal menulis ke helper: {e}"
                ));
            }
        }
        match rx.recv_timeout(timeout) {
            Ok(v) => {
                self.timeouts.store(0, Ordering::Relaxed);
                if v["ok"].as_bool() == Some(true) {
                    Ok(v["data"].clone())
                } else {
                    Err(v["error"]
                        .as_str()
                        .map(String::from)
                        .unwrap_or_else(|| tr!("helper error", "error helper")))
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                self.pending.lock().ok().map(|mut p| p.remove(&id));
                if self.timeouts.fetch_add(1, Ordering::Relaxed) + 1 >= HUNG_AFTER {
                    self.kill_hung();
                }
                Err(tr!("helper timeout ({cmd})", "helper timeout ({cmd})"))
            }
            // The helper was killed while this call waited.
            Err(RecvTimeoutError::Disconnected) => Err(not_running()),
        }
    }

    /// Kill a helper that stopped answering, on both sides of WSL interop; the
    /// next call starts a new one. Calls still waiting on it return at once
    /// instead of at their timeout.
    fn kill_hung(&self) {
        self.timeouts.store(0, Ordering::Relaxed);
        let old = match self.proc.lock() {
            Ok(mut guard) => {
                let gen = self.generation.fetch_add(1, Ordering::Relaxed);
                if let Ok(mut p) = self.pending.lock() {
                    drop_generation(&mut p, gen);
                }
                guard.take()
            }
            Err(_) => None,
        };
        let windows_pid = self.status.lock().ok().and_then(|mut s| {
            s.hung_kills += 1;
            // Restart on the next call, without the back-off for a helper that
            // failed to start: reaching HUNG_AFTER timeouts already took a while.
            s.last_attempt = None;
            s.windows_pid.take()
        });
        // Killing the WSL side only closes the interop stub; the Windows
        // process stuck in its call would stay. End it by its Windows pid.
        if let (Some(_), Some(pid)) = (&old, windows_pid) {
            (self.kill_windows)(pid);
        }
        if let Some(mut p) = old {
            let _ = p.child.kill();
            let _ = p.child.wait();
        }
        self.set_dead(&tr!(
            "helper stopped answering; restarting it",
            "helper berhenti merespons; dijalankan ulang"
        ));
    }
}

/// Forget the calls sent to helper generation `gen`; their callers see a
/// closed channel. Calls of a newer generation stay.
fn drop_generation(pending: &mut HashMap<u64, (u64, Sender<Value>)>, gen: u64) {
    pending.retain(|_, (g, _)| *g != gen);
}

/// End a Windows process through interop, in the background so the caller
/// (the collector's fast loop) does not wait for it. "Not found" is fine.
fn taskkill(pid: u64) {
    let _ = std::thread::Builder::new()
        .name("taskkill".into())
        .spawn(move || {
            let pid = pid.to_string();
            let _ = crate::cmd::run(
                "taskkill.exe",
                &["/F", "/PID", &pid],
                Duration::from_secs(15),
            );
        });
}

fn not_running() -> String {
    tr!("helper not running", "helper tidak berjalan")
}

#[cfg(test)]
mod generation_tests {
    use super::*;

    #[test]
    fn kill_drops_only_calls_of_the_killed_generation() {
        let mut p = HashMap::new();
        let (old_tx, old_rx) = channel();
        let (new_tx, new_rx) = channel::<Value>();
        p.insert(1, (0, old_tx));
        p.insert(2, (1, new_tx));
        drop_generation(&mut p, 0);
        assert!(p.contains_key(&2) && !p.contains_key(&1));
        assert_eq!(
            old_rx.recv_timeout(Duration::from_millis(10)),
            Err(RecvTimeoutError::Disconnected)
        );
        assert_eq!(
            new_rx.recv_timeout(Duration::from_millis(10)),
            Err(RecvTimeoutError::Timeout),
            "a call to the new helper keeps waiting"
        );
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A temp file removed when the test ends, also when it fails.
    struct TempFile(PathBuf);

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// A stand-in helper: reports Windows pid 4242, answers `ping`, never
    /// answers anything else. Only shell builtins, so it works with any PATH.
    fn fake_helper(name: &str) -> TempFile {
        let path =
            std::env::temp_dir().join(format!("kestrel-fake-helper-{}-{name}", std::process::id()));
        let script = r#"#!/bin/sh
printf '{"id":0,"data":{"pid":4242}}\n'
while read -r line; do
  case "$line" in
    *'"ping"'*)
      id=${line#*'"id":'}
      id=${id%%[!0-9]*}
      printf '{"id":%s,"ok":true,"data":"pong"}\n' "$id"
      ;;
  esac
done
"#;
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        TempFile(path)
    }

    fn alive(pid: u32) -> bool {
        // Signal 0 only checks that the process exists.
        unsafe { libc::kill(pid as i32, 0) == 0 }
    }

    #[test]
    fn hung_helper_is_killed_and_restarted() {
        let file = fake_helper("hung");
        let killed = Arc::new(Mutex::new(Vec::new()));
        let k = killed.clone();
        let h = Helper::with_killer(
            file.0.clone(),
            Box::new(move |pid| k.lock().unwrap().push(pid)),
        );
        let short = Duration::from_millis(150);
        let long = Duration::from_secs(5);
        assert_eq!(h.call("ping", json!({}), long).unwrap(), "pong");
        let st = h.status();
        let first = st.pid.expect("started");
        assert_eq!(st.windows_pid, Some(4242));

        // Timeouts below the threshold, then a reply: the count starts over.
        for _ in 0..HUNG_AFTER - 1 {
            assert!(h.call("fast", json!({}), short).is_err());
        }
        assert!(h.call("ping", json!({}), long).is_ok());
        for _ in 0..HUNG_AFTER - 1 {
            assert!(h.call("fast", json!({}), short).is_err());
        }
        assert_eq!(h.status().pid, Some(first), "not hung yet");

        // One more timeout in a row: both sides of the helper are killed.
        assert!(h.call("fast", json!({}), short).is_err());
        let st = h.status();
        assert_eq!(st.pid, None);
        assert_eq!(st.windows_pid, None);
        assert_eq!(st.hung_kills, 1);
        assert!(st.last_error.is_some());
        assert!(!alive(first), "old WSL-side process is gone");
        assert_eq!(
            *killed.lock().unwrap(),
            vec![4242],
            "Windows side ended by pid"
        );

        // The next call starts a new one, which answers.
        assert_eq!(h.call("ping", json!({}), long).unwrap(), "pong");
        let st = h.status();
        let second = st.pid.expect("restarted");
        assert_ne!(second, first);
        assert_eq!(st.restarts, 1);

        h.kill_hung();
        assert!(!alive(second));
    }
}
