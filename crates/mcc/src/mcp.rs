//! MCP server (stdio, JSON-RPC 2.0) so agents can read the machine's state.
//! Read-only: it proxies the local dashboard API and never runs actions —
//! approving an action stays a human click in the dashboard.

use std::io::{BufRead, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use serde_json::{json, Value};

use crate::config::Config;
use crate::util::{fmt_bytes, ju, GIB};

const PROTOCOL: &str = "2025-06-18";

/// Run the MCP server on stdin/stdout until stdin closes.
pub fn run(cfg: &Config) {
    let port = cfg.server.port;
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            write(
                &mut out,
                &json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}}),
            );
            continue;
        };
        if let Some(resp) = handle(port, &msg) {
            write(&mut out, &resp);
        }
    }
}

fn write(out: &mut std::io::Stdout, v: &Value) {
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

/// Handle one JSON-RPC message; None for notifications.
pub fn handle(port: u16, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg["method"].as_str().unwrap_or("");
    let id = id?;
    let result = match method {
        "initialize" => {
            let asked = msg
                .pointer("/params/protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or(PROTOCOL);
            Ok(json!({
                "protocolVersion": asked,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "machine-command-center", "version": env!("CARGO_PKG_VERSION")},
                "instructions": format!("State of this machine (storage, memory, processes, battery, SSD; WSL2 and Docker where present). Read-only. Start with machine_overview; use machine_check_space before large downloads or builds. Fixes can only be approved by a human in the dashboard at http://127.0.0.1:{port}."),
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => {
            let name = msg
                .pointer("/params/name")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let args = msg
                .pointer("/params/arguments")
                .cloned()
                .unwrap_or(json!({}));
            Ok(match call_tool(port, name, &args) {
                Ok(v) => {
                    json!({"content": [{"type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default()}], "structuredContent": v})
                }
                Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
            })
        }
        _ => Err(json!({"code": -32601, "message": format!("method not found: {method}")})),
    };
    Some(match result {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err(e) => json!({"jsonrpc": "2.0", "id": id, "error": e}),
    })
}

fn tool(name: &str, desc: &str, props: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": desc,
        "inputSchema": {"type": "object", "properties": props, "required": required, "additionalProperties": false},
        "annotations": {"readOnlyHint": true, "openWorldHint": false},
    })
}

fn tools() -> Vec<Value> {
    vec![
        tool("machine_overview", "Machine summary: briefing, health scores, active alerts, key storage/memory/CPU numbers and when they were last measured.", json!({}), &[]),
        tool("machine_storage", "Storage map: volumes, each WSL distro (size on host, real usage, virtual limit, reclaimable), Docker, swap.vhdx, pagefile, largest folders from the last scan.", json!({}), &[]),
        tool("machine_memory", "Host memory vs WSL: host total/in use/available, vmmemWSL working set, real usage inside WSL, cache held by the VM, .wslconfig contents, largest host apps.", json!({}), &[]),
        tool(
            "machine_processes",
            "Top processes in WSL / the collector's OS (scope wsl) or on the Windows host (scope windows), with flags for zombies, steadily growing memory and long high CPU.",
            json!({
                "scope": {"type": "string", "enum": ["wsl", "windows"], "default": "wsl"},
                "sort": {"type": "string", "enum": ["cpu", "memory"], "default": "cpu"},
                "limit": {"type": "integer", "minimum": 1, "maximum": 100, "default": 15},
                "filter": {"type": "string", "description": "substring of the name or command"}
            }),
            &[],
        ),
        tool("machine_hardware", "Battery (health, cycles, rate), SSD (NVMe SMART: wear, temperature, errors), CPU temperature, per-core CPU load.", json!({}), &[]),
        tool("machine_recommendations", "Efficiency recommendations with estimated gain, exact command, risk, and whether admin or wsl --shutdown is needed. Read-only; a human approves them in the dashboard.", json!({}), &[]),
        tool(
            "machine_check_space",
            "Check whether there is room to write N GiB on the host system volume (C:) or in WSL. Writes in WSL also use space on C: because ext4.vhdx grows.",
            json!({"gib": {"type": "number", "minimum": 0}, "target": {"type": "string", "enum": ["wsl", "windows"], "default": "wsl"}}),
            &["gib"],
        ),
        tool(
            "machine_history",
            "History of one or more metrics (comma-separated). Without metric: the list of available keys.",
            json!({"metric": {"type": "string"}, "range": {"type": "string", "enum": ["1h", "6h", "24h", "7d", "30d", "90d"], "default": "24h"}, "points": {"type": "integer", "default": 60}}),
            &[],
        ),
        tool("machine_activity", "Latest activity log (alerts, actions, scans) and action run status.", json!({"limit": {"type": "integer", "default": 20}}), &[]),
    ]
}

fn api(port: u16, path: &str) -> Result<Value, String> {
    let addr = format!("127.0.0.1:{port}");
    let mut s = TcpStream::connect_timeout(
        &addr.parse().map_err(|e| format!("{e}"))?,
        Duration::from_secs(2),
    )
    .map_err(|_| {
        format!("The dashboard is not running at http://{addr}. Start it with `mcc serve` (see README).")
    })?;
    s.set_read_timeout(Some(Duration::from_secs(60))).ok();
    write!(s, "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nAccept: application/json\r\n\r\n").map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text.split_once("\r\n\r\n").ok_or("invalid HTTP response")?;
    let body = if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        dechunk(body)
    } else {
        body.to_string()
    };
    let v: Value = serde_json::from_str(&body).map_err(|e| format!("JSON: {e}"))?;
    if let Some(err) = v.get("error").and_then(|e| e.as_str()) {
        return Err(err.to_string());
    }
    Ok(v)
}

fn dechunk(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    while let Some((size_line, after)) = rest.split_once("\r\n") {
        let size = usize::from_str_radix(size_line.trim(), 16).unwrap_or(0);
        if size == 0 || after.len() < size {
            break;
        }
        out.push_str(&after[..size]);
        rest = after[size..].trim_start_matches("\r\n");
    }
    out
}

fn call_tool(port: u16, name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "machine_history" => {
            let Some(metric) = args["metric"].as_str() else {
                return api(port, "/api/history/keys");
            };
            let range = args["range"].as_str().unwrap_or("24h");
            let points = args["points"].as_u64().unwrap_or(60);
            return api(
                port,
                &format!(
                    "/api/history?key={}&range={range}&points={points}",
                    metric.replace(',', "%2C")
                ),
            );
        }
        "machine_activity" => {
            let limit = args["limit"].as_u64().unwrap_or(20).min(200);
            let ev = api(port, &format!("/api/events?limit={limit}"))?;
            let ac = api(port, "/api/actions")?;
            return Ok(json!({"events": ev["events"], "runs": ac["runs"]}));
        }
        _ => {}
    }
    let s = api(port, "/api/state?passive=1")?;
    Ok(match name {
        "machine_overview" => json!({
            "measured_at_ms": s["now"],
            "briefing": s["briefing"],
            "health": s["health"],
            "alerts": s["alerts"],
            "key_numbers": {
                "c_free": s.pointer("/storage/c/free"), "c_total": s.pointer("/storage/c/total"),
                "wsl_reclaimable": s.pointer("/storage/reclaimable_bytes"),
                "windows_mem_available": s.pointer("/memory/host/available"),
                "vmmem_ws": s.pointer("/memory/derived/vm_claimed"), "wsl_real_used": s.pointer("/memory/derived/wsl_real_used"),
                "cpu_windows_pct": s.pointer("/cpu/host_total"), "cpu_wsl_share_pct": s.pointer("/cpu/wsl_share"),
            },
            "units": "bytes; percent 0-100",
            "dashboard": format!("http://127.0.0.1:{port}"),
        }),
        "machine_storage" => {
            let mut st = s["storage"].clone();
            for k in ["scan_windows", "scan_unix"] {
                if let Some(d) = st.pointer_mut(&format!("/{k}/data")) {
                    if let Some(tf) = d.get_mut("top_folders").and_then(|v| v.as_array_mut()) {
                        tf.truncate(15);
                    }
                }
            }
            st
        }
        "machine_memory" => {
            let mut m = s["memory"].clone();
            if let Some(g) = m.pointer_mut("/top_windows/by_cpu") {
                *g = Value::Null;
            }
            m
        }
        "machine_processes" => processes(&s, port, args)?,
        "machine_hardware" => {
            json!({"battery": s["battery"], "disk_health": s["disk_health"], "cpu": s["cpu"]})
        }
        "machine_recommendations" => json!({
            "note": "Read-only. An action runs only after a human clicks 'Approve & run' in the dashboard.",
            "recommendations": s["recommendations"],
        }),
        "machine_check_space" => check_space(&s, args),
        other => return Err(format!("unknown tool: {other}")),
    })
}

fn processes(s: &Value, port: u16, args: &Value) -> Result<Value, String> {
    let scope = args["scope"].as_str().unwrap_or("wsl");
    let sort = args["sort"].as_str().unwrap_or("cpu");
    let limit = args["limit"].as_u64().unwrap_or(15).min(100) as usize;
    let filter = args["filter"].as_str().map(|f| f.to_lowercase());
    let matches = |r: &Value| {
        filter.as_ref().is_none_or(|f| {
            r["name"].as_str().unwrap_or("").to_lowercase().contains(f)
                || r["cmd"].as_str().unwrap_or("").to_lowercase().contains(f)
        })
    };
    if scope == "windows" {
        let key = if sort == "memory" {
            "top_memory"
        } else {
            "top_cpu"
        };
        let rows: Vec<Value> = s["host_procs"][key]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|r| matches(r))
            .take(limit)
            .collect();
        return Ok(
            json!({"scope": "windows", "sort": sort, "rows": rows, "groups": s["host_procs"]["groups"], "note": "memory = private working set (as in Task Manager)"}),
        );
    }
    let t = api(port, "/api/processes?limit=2000")?;
    let mut rows: Vec<Value> = t["rows"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|r| matches(r))
        .collect();
    if sort == "memory" {
        rows.sort_by(|a, b| b["rss"].as_u64().cmp(&a["rss"].as_u64()));
    }
    let rows: Vec<Value> = rows
        .into_iter()
        .take(limit)
        .map(|mut r| {
            if let Some(o) = r.as_object_mut() {
                o.remove("spark_cpu");
                o.remove("spark_rss");
            }
            r
        })
        .collect();
    Ok(
        json!({"scope": "wsl", "distro": t["distro"], "sort": sort, "count": t["count"], "rows": rows, "groups": t["groups"]}),
    )
}

/// Room check for writing `gib` GiB.
pub fn check_space(s: &Value, args: &Value) -> Value {
    let need = (args["gib"].as_f64().unwrap_or(0.0) * GIB) as u64;
    let target = args["target"].as_str().unwrap_or("wsl");
    let c_free = ju(s, "/storage/c/free").unwrap_or(0);
    let current = s["distro"].as_str().unwrap_or("");
    let distro = s["storage"]["distros"]
        .as_array()
        .and_then(|a| a.iter().find(|d| d["name"] == current).cloned())
        .unwrap_or(Value::Null);
    let wsl_free = match (ju(&distro, "/virtual_bytes"), ju(&distro, "/used_bytes")) {
        (Some(v), Some(u)) => Some(v.saturating_sub(u)),
        _ => None,
    };
    // Writes inside WSL can grow ext4.vhdx on C:, so C: free space is the real limit.
    let effective = if target == "wsl" {
        wsl_free.map(|w| w.min(c_free)).unwrap_or(c_free)
    } else {
        c_free
    };
    let keep = c_free / 10 + 2 * GIB as u64;
    let ok = need + keep <= effective;
    json!({
        "target": target,
        "needed_bytes": need,
        "c_free_bytes": c_free,
        "wsl_virtual_free_bytes": wsl_free,
        "effective_free_bytes": effective,
        "ok": ok,
        "verdict": if ok {
            format!("Enough: {} needed, {} effectively available.", fmt_bytes(need as f64), fmt_bytes(effective as f64))
        } else {
            format!("Not safe: {} needed, only {} effectively available (keep about {} free on C:). See machine_recommendations.", fmt_bytes(need as f64), fmt_bytes(effective as f64), fmt_bytes(keep as f64))
        },
        "note": "For WSL the limit is free space on C:, because ext4.vhdx grows on C:, not free space as df reports it.",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_and_list() {
        let r = handle(1, &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}})).unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        let r = handle(
            1,
            &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        )
        .unwrap();
        assert!(r["result"]["tools"].as_array().unwrap().len() >= 8);
        assert!(handle(
            1,
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
        )
        .is_none());
        let r = handle(1, &json!({"jsonrpc": "2.0", "id": 3, "method": "nope"})).unwrap();
        assert_eq!(r["error"]["code"], -32601);
    }

    #[test]
    fn tool_call_without_daemon_is_error_not_panic() {
        let r = handle(1, &json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "machine_overview"}})).unwrap();
        assert_eq!(r["result"]["isError"], true);
    }

    #[test]
    fn space_check_uses_c_free_for_wsl() {
        let s = json!({"distro": "U", "storage": {"c": {"free": 4u64 * 1073741824}, "distros": [{"name": "U", "virtual_bytes": 1099511627776u64, "used_bytes": 100u64 * 1073741824}]}});
        let r = check_space(&s, &json!({"gib": 20, "target": "wsl"}));
        assert_eq!(r["ok"], false);
        assert_eq!(r["effective_free_bytes"], 4u64 * 1073741824);
    }

    #[test]
    fn chunked() {
        assert_eq!(dechunk("4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n"), "Wikipedia");
    }
}
