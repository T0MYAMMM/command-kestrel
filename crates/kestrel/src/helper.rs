//! Client for the long-lived Windows helper (`kestrel.exe helper`) started through
//! WSL interop. One process, JSON lines both ways; it is restarted with a
//! back-off if it dies.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::util::now_ms;

type Pending = Arc<Mutex<HashMap<u64, Sender<Value>>>>;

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
}

impl Helper {
    /// Create the client; the process starts lazily on the first call.
    pub fn new(path: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            path,
            proc: Mutex::new(None),
            pending: Arc::new(Mutex::new(HashMap::new())),
            next_id: AtomicU64::new(1),
            status: Arc::new(Mutex::new(HelperStatus::default())),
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
                    if let Some(tx) = pending.lock().ok().and_then(|mut p| p.remove(&id)) {
                        let _ = tx.send(v);
                    }
                }
                if let Ok(mut s) = status.lock() {
                    s.pid = None;
                    s.last_error = Some(tr!("helper stdout closed", "stdout helper tertutup"));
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
        self.pending
            .lock()
            .map_err(|e| e.to_string())?
            .insert(id, tx);
        {
            let mut guard = self.proc.lock().map_err(|e| e.to_string())?;
            if let Err(e) = self.ensure_started(&mut guard) {
                self.pending.lock().ok().map(|mut p| p.remove(&id));
                return Err(e);
            }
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
                if v["ok"].as_bool() == Some(true) {
                    Ok(v["data"].clone())
                } else {
                    Err(v["error"]
                        .as_str()
                        .map(String::from)
                        .unwrap_or_else(|| tr!("helper error", "error helper")))
                }
            }
            Err(_) => {
                self.pending.lock().ok().map(|mut p| p.remove(&id));
                Err(tr!("helper timeout ({cmd})", "helper timeout ({cmd})"))
            }
        }
    }
}

fn not_running() -> String {
    tr!("helper not running", "helper tidak berjalan")
}
