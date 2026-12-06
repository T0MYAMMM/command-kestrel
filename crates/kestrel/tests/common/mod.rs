//! Helpers for the black-box tests: run the real `kestrel` binary against a
//! throw-away config, database and HOME, and talk to it over raw TCP.
//! Nothing here touches the user's real settings, database or dashboard.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A fresh empty folder under the system temp dir, removed on drop.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("kestrel-qa-{}-{tag}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A free loopback port (bind to 0, read it, release it).
pub fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind")
        .local_addr()
        .expect("addr")
        .port()
}

/// Write a config with this port, a temp database and quiet schedules.
pub fn write_config(dir: &Path, port: u16, extra: &str) -> PathBuf {
    let db = dir.join("test.db");
    let cfg = format!(
        "[server]\nport = {port}\n[paths]\ndb = \"{}\"\n[schedule]\nstartup_delay_min = 600\n{extra}\n",
        db.display()
    );
    let file = dir.join("config.toml");
    std::fs::write(&file, cfg).expect("write config");
    file
}

/// Base command for the binary with every path pointed at the temp folder.
pub fn kestrel_command(dir: &Path, config: &Path, platform: &str) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_kestrel"));
    c.env("KESTREL_CONFIG", config)
        .env("KESTREL_PLATFORM", platform)
        .env(
            "KESTREL_HOME",
            concat!(env!("CARGO_MANIFEST_DIR"), "/../.."),
        )
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir.join("xdg-config"))
        .env("XDG_DATA_HOME", dir.join("xdg-data"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    c
}

/// A running `kestrel serve` on a temp port. Killed on drop.
pub struct Server {
    pub child: Child,
    pub port: u16,
    pub dir: TempDir,
}

impl Server {
    pub fn start(platform: &str, extra_config: &str) -> Self {
        let dir = TempDir::new("serve");
        let port = free_port();
        let config = write_config(dir.path(), port, extra_config);
        let child = kestrel_command(dir.path(), &config, platform)
            .arg("serve")
            .spawn()
            .expect("start kestrel serve");
        let mut s = Self { child, port, dir };
        s.wait_ready();
        s
    }

    fn wait_ready(&mut self) {
        let t0 = Instant::now();
        loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                panic!("kestrel exited early: {status}");
            }
            if let Ok(r) = self.get("/api/health") {
                if r.status == 200 {
                    return;
                }
            }
            assert!(
                t0.elapsed() < Duration::from_secs(30),
                "server did not start"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// GET with the correct Host header.
    pub fn get(&self, path: &str) -> std::io::Result<Reply> {
        self.send("GET", path, &[], "")
    }

    /// POST with every required header.
    pub fn post(&self, path: &str, body: &str) -> std::io::Result<Reply> {
        self.send("POST", path, &[("X-Kestrel", "1")], body)
    }

    /// Request with the default Host header plus these extra headers.
    pub fn send(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> std::io::Result<Reply> {
        let host = format!("127.0.0.1:{}", self.port);
        let mut all = vec![("Host", host.as_str())];
        all.extend_from_slice(headers);
        raw_request(self.port, method, path, &all, body)
    }

    /// JSON body of a successful GET.
    pub fn json(&self, path: &str) -> Value {
        let r = self.get(path).expect("GET");
        assert_eq!(r.status, 200, "GET {path}: {}", r.body);
        serde_json::from_str(&r.body).expect("json")
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Status line and body of one response.
pub struct Reply {
    pub status: u16,
    pub body: String,
}

/// Send one request exactly as given (no implicit Host) and read to EOF.
pub fn raw_request(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> std::io::Result<Reply> {
    let mut s = TcpStream::connect(("127.0.0.1", port))?;
    s.set_read_timeout(Some(Duration::from_secs(15)))?;
    let mut req = format!("{method} {path} HTTP/1.1\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if method == "POST" {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("Connection: close\r\n\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes())?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw)?;
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((text.as_str(), ""));
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    Ok(Reply {
        status,
        body: body.to_string(),
    })
}
