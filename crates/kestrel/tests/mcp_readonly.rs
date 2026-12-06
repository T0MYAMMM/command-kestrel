//! The MCP server is read-only: it lists only read tools and, whatever a
//! client calls, it only ever sends GET requests for data to the dashboard.
//! It never reaches an endpoint that approves, runs, undoes or starts anything.
//!
//! A fake dashboard on a temp port records every request the real
//! `kestrel mcp` process makes. Nothing talks to the live dashboard.
#![cfg(unix)]

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use common::{free_port, kestrel_command, write_config, TempDir};
use serde_json::{json, Value};

/// (method, target) of each request the fake dashboard received.
type Seen = Arc<Mutex<Vec<(String, String)>>>;

/// Minimal dashboard stand-in: answers every GET with `{}` and records requests.
fn fake_dashboard(port: u16) -> Seen {
    let seen: Seen = Arc::default();
    let listener = TcpListener::bind(("127.0.0.1", port)).expect("bind fake dashboard");
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let mut line = String::new();
            let mut reader = BufReader::new(s.try_clone().expect("clone"));
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let mut parts = line.split_whitespace();
            let (m, t) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            log.lock().unwrap().push((m.to_string(), t.to_string()));
            // Drain the headers so the client can finish writing.
            let mut hdr = String::new();
            while reader.read_line(&mut hdr).map(|n| n > 2).unwrap_or(false) {
                hdr.clear();
            }
            let body = "{}";
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    seen
}

/// Send JSON-RPC lines to `kestrel mcp` and return one response per request.
fn mcp_session(dir: &TempDir, port: u16, requests: &[Value]) -> Vec<Value> {
    let config = write_config(dir.path(), port, "");
    let mut child = kestrel_command(dir.path(), &config, "linux")
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start kestrel mcp");
    {
        let stdin = child.stdin.as_mut().expect("stdin");
        for r in requests {
            writeln!(stdin, "{r}").expect("write request");
        }
    }
    drop(child.stdin.take()); // EOF: the server exits after the last line
    let mut out = String::new();
    child
        .stdout
        .take()
        .expect("stdout")
        .read_to_string(&mut out)
        .expect("read");
    let _ = child.wait();
    out.lines()
        .map(|l| serde_json::from_str(l).expect("JSON-RPC line"))
        .collect()
}

fn rpc(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

fn tool_list(dir: &TempDir, port: u16) -> Vec<Value> {
    let r = mcp_session(dir, port, &[rpc(1, "tools/list", json!({}))]);
    r[0]["result"]["tools"].as_array().expect("tools").clone()
}

#[test]
fn every_listed_tool_is_a_read_tool_marked_read_only() {
    let dir = TempDir::new("mcp-list");
    let tools = tool_list(&dir, free_port());
    assert!(
        tools.len() >= 9,
        "expected the machine_* tools, got {}",
        tools.len()
    );
    for t in &tools {
        let name = t["name"].as_str().expect("name");
        assert!(name.starts_with("machine_"), "unexpected tool {name}");
        for verb in [
            "approve", "run", "undo", "delete", "clean", "apply", "execute", "kill", "set",
            "start", "stop", "write", "prune", "compact", "shutdown",
        ] {
            assert!(
                !name.contains(verb),
                "tool {name} sounds like it changes state ({verb})"
            );
        }
        assert_eq!(
            t["annotations"]["readOnlyHint"], true,
            "{name} must carry readOnlyHint"
        );
        assert_ne!(t["annotations"]["destructiveHint"], true, "{name}");
        // The schema takes no action id: nothing to approve through it.
        assert!(
            t["inputSchema"]["properties"].get("action").is_none()
                && t["inputSchema"]["properties"].get("id").is_none(),
            "{name} takes an action or run id"
        );
    }
}

#[test]
fn calling_every_tool_only_sends_get_requests_for_data() {
    let dir = TempDir::new("mcp-calls");
    let port = free_port();
    let tools = tool_list(&dir, port);
    let seen = fake_dashboard(port);
    // Every tool, with the arguments a hostile client might add.
    let mut reqs: Vec<Value> = Vec::new();
    for (i, t) in tools.iter().enumerate() {
        let name = t["name"].as_str().unwrap();
        for args in [
            json!({}),
            json!({"gib": 1, "metric": "host.cpu", "limit": 5}),
            json!({"id": "cache-clean", "action": "run", "approve": true, "run_id": 1}),
        ] {
            reqs.push(rpc(
                (i as u64 + 1) * 10,
                "tools/call",
                json!({"name": name, "arguments": args}),
            ));
        }
    }
    let replies = mcp_session(&dir, port, &reqs);
    assert_eq!(replies.len(), reqs.len(), "one reply per call");
    let seen = seen.lock().unwrap().clone();
    assert!(!seen.is_empty(), "the tools should have read the dashboard");
    for (method, target) in &seen {
        assert_eq!(method, "GET", "MCP sent {method} {target}");
        assert!(
            target.starts_with("/api/state")
                || target.starts_with("/api/history")
                || target.starts_with("/api/events")
                || target.starts_with("/api/processes")
                || target == "/api/actions",
            "MCP read an unexpected endpoint: {target}"
        );
        for forbidden in ["/run", "/undo", "/jobs", "/settings", "/script"] {
            assert!(!target.contains(forbidden), "MCP reached {target}");
        }
    }
}

#[test]
fn action_like_tool_names_are_rejected_and_only_ever_cause_a_state_read() {
    let dir = TempDir::new("mcp-unknown");
    let port = free_port();
    let seen = fake_dashboard(port);
    let names = [
        "machine_approve",
        "machine_run_action",
        "run_action",
        "approve",
        "machine_undo",
        "machine_clean",
        "actions/run",
        "../api/actions/run",
        "",
    ];
    let reqs: Vec<Value> = names
        .iter()
        .enumerate()
        .map(|(i, n)| {
            rpc(
                i as u64 + 1,
                "tools/call",
                json!({"name": n, "arguments": {"id": "cache-clean"}}),
            )
        })
        .collect();
    let replies = mcp_session(&dir, port, &reqs);
    assert_eq!(replies.len(), names.len());
    for (n, r) in names.iter().zip(&replies) {
        assert_eq!(r["result"]["isError"], true, "{n:?} must be an error: {r}");
    }
    // Other methods a client could try are not implemented either.
    let replies = mcp_session(
        &dir,
        port,
        &[
            rpc(1, "actions/run", json!({"id": "cache-clean"})),
            rpc(2, "resources/list", json!({})),
            rpc(3, "prompts/list", json!({})),
        ],
    );
    for r in &replies {
        assert_eq!(r["error"]["code"], -32601, "{r}");
    }
    // Current behaviour: an unknown tool name still fetches the state once
    // (a harmless GET) before it is rejected. Nothing else is ever requested.
    let seen = seen.lock().unwrap().clone();
    for (method, target) in &seen {
        assert_eq!(
            (method.as_str(), target.as_str()),
            ("GET", "/api/state?passive=1")
        );
    }
}

#[test]
fn server_states_that_it_is_read_only() {
    let dir = TempDir::new("mcp-init");
    let r = mcp_session(&dir, free_port(), &[rpc(1, "initialize", json!({}))]);
    let text = r[0]["result"]["instructions"].as_str().unwrap_or("");
    assert!(text.contains("Read-only"), "{text}");
    assert!(text.contains("human"), "{text}");
    // Only the tools capability is offered.
    let caps = r[0]["result"]["capabilities"].as_object().unwrap();
    assert_eq!(caps.keys().collect::<Vec<_>>(), ["tools"]);
}
