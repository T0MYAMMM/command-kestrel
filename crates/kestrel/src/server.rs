//! HTTP API and static UI, bound to 127.0.0.1 only. Host/Origin checks block
//! DNS-rebinding and cross-site requests; POSTs also need an `X-Kestrel: 1` header.

use std::io::Read;
use std::path::{Component, Path};
use std::sync::Arc;

use serde_json::{json, Value};
use tiny_http::{Header, Method, Request, Response, Server};

use crate::actions;
use crate::collector::{current_analysis, scheduled_tasks, spawn_job};
use crate::ctx::Ctx;
use crate::util::now_ms;
use crate::wsl;

/// Bind and serve forever on `threads` worker threads.
pub fn serve(ctx: Arc<Ctx>, threads: usize) -> Result<(), String> {
    let addr = format!("127.0.0.1:{}", ctx.cfg.server.port);
    let server =
        Server::http(&addr).map_err(|e| format!("cannot bind {addr}: {e} (already running?)"))?;
    let server = Arc::new(server);
    let mut handles = Vec::new();
    for i in 0..threads.max(1) {
        let s = server.clone();
        let c = ctx.clone();
        handles.push(
            std::thread::Builder::new()
                .name(format!("http-{i}"))
                .spawn(move || {
                    while let Ok(req) = s.recv() {
                        handle(&c, req);
                    }
                }),
        );
    }
    for h in handles.into_iter().flatten() {
        let _ = h.join();
    }
    Ok(())
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("valid header")
}

fn json_response(status: u16, v: &Value) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_data(v.to_string().into_bytes())
        .with_status_code(status)
        .with_header(header("Content-Type", "application/json; charset=utf-8"))
        .with_header(header("Cache-Control", "no-store"))
}

fn get_header<'a>(req: &'a Request, name: &'static str) -> Option<&'a str> {
    req.headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str())
}

fn allowed_host(host: &str, port: u16) -> bool {
    host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}")
}

fn handle(ctx: &Arc<Ctx>, mut req: Request) {
    let port = ctx.cfg.server.port;
    let host_ok = get_header(&req, "Host").is_some_and(|h| allowed_host(h, port));
    let origin_ok = get_header(&req, "Origin").is_none_or(|o| {
        o == format!("http://127.0.0.1:{port}") || o == format!("http://localhost:{port}")
    });
    if !host_ok || !origin_ok {
        let _ = req.respond(json_response(
            403,
            &json!({"error": "host/origin not allowed"}),
        ));
        return;
    }
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((url.as_str(), ""));
    let path = path.to_string();
    let q = parse_query(query);
    let method = req.method().clone();
    if method == Method::Post && get_header(&req, "X-Kestrel") != Some("1") {
        let _ = req.respond(json_response(
            403,
            &json!({"error": "POST requires the X-Kestrel: 1 header"}),
        ));
        return;
    }
    let mut body = String::new();
    if method == Method::Post {
        let _ = req.as_reader().take(64 * 1024).read_to_string(&mut body);
    }
    let result: Result<Value, (u16, String)> = match (&method, path.as_str()) {
        (Method::Get, "/api/health") => Ok(json!({"ok": true, "ts": now_ms()})),
        (Method::Get, "/api/state") => Ok(state_json(
            ctx,
            q.get("passive").map(|v| v == "1").unwrap_or(false),
        )),
        (Method::Get, "/api/desk") => Ok(desk(ctx)),
        (Method::Get, "/api/processes") => processes(ctx, &q),
        (Method::Get, "/api/history") => history(ctx, &q),
        (Method::Get, "/api/history/keys") => ctx
            .db
            .keys()
            .map(|k| json!({"keys": k}))
            .map_err(|e| (500, e)),
        (Method::Get, "/api/events") => {
            let eq = event_query(&q);
            ctx.db
                .events_page(&eq)
                .map(|(e, total)| json!({"events": e, "total": total, "offset": eq.offset, "limit": eq.limit}))
                .map_err(|e| (500, e))
        }
        (Method::Get, "/api/actions") => Ok(actions_json(ctx)),
        (Method::Get, "/api/actions/script") => {
            let id = q.get("id").cloned().unwrap_or_default();
            let (an, ex) = current_analysis(ctx);
            let st = ctx.state.read().map(|s| s.clone()).unwrap_or_default();
            match actions::catalog(&st, &an, &ex, &ctx.cfg, ctx.mode)
                .into_iter()
                .find(|p| p.id == id)
            {
                Some(plan) => Ok(json!({"id": id, "script": actions::preview_script(ctx, &plan)})),
                None => Err((404, not_found_plan())),
            }
        }
        (Method::Post, "/api/actions/run") => run_action(ctx, &body),
        (Method::Post, "/api/settings") => set_settings(ctx, &body),
        (Method::Post, p) if p.starts_with("/api/runs/") && p.ends_with("/undo") => {
            let id = p
                .trim_start_matches("/api/runs/")
                .trim_end_matches("/undo")
                .parse::<i64>()
                .map_err(|_| (400, "id".to_string()));
            id.and_then(|id| {
                actions::undo(ctx, id)
                    .map(|m| json!({"ok": true, "message": m}))
                    .map_err(|e| (409, e))
            })
        }
        (Method::Post, p) if p.starts_with("/api/jobs/") => {
            let job = p.trim_start_matches("/api/jobs/");
            let known = [
                "scan_windows",
                "scan_unix",
                "disk_health",
                "cleaner_report",
                "docker_df",
            ];
            if known.contains(&job) {
                let started = spawn_job(ctx, job);
                Ok(json!({"ok": true, "started": started, "already_running": !started}))
            } else {
                Err((404, tr!("unknown job {job}", "job tidak dikenal {job}")))
            }
        }
        (Method::Get, _) if !path.starts_with("/api/") => {
            serve_static(ctx, req, &path);
            return;
        }
        _ => Err((404, "not found".into())),
    };
    let resp = match result {
        Ok(v) => json_response(200, &v),
        Err((code, msg)) => json_response(code, &json!({"error": msg})),
    };
    let _ = req.respond(resp);
}

fn parse_query(q: &str) -> std::collections::HashMap<String, String> {
    q.split('&')
        .filter_map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            (!k.is_empty()).then(|| (k.to_string(), percent_decode(v)))
        })
        .collect()
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3])
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok());
                match hex {
                    Some(b) => {
                        out.push(b);
                        i += 3;
                    }
                    None => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Full dashboard state. Marks the client active unless `passive`.
pub fn state_json(ctx: &Ctx, passive: bool) -> Value {
    if !passive {
        if let Ok(mut st) = ctx.state.write() {
            st.last_client_ms = now_ms();
        }
    }
    let (an, ex) = current_analysis(ctx);
    let st = ctx.state.read().map(|s| s.clone()).unwrap_or_default();
    let plans = actions::catalog(&st, &an, &ex, &ctx.cfg, ctx.mode);
    let procs = ctx.procs.lock().map(|p| {
        let t = &ctx.cfg.thresholds;
        let growth = (t.proc_mem_growth_mib * 1024.0 * 1024.0) as u64;
        let table = p.table_json(growth, t.proc_cpu_high_minutes, 400);
        let flagged: Vec<Value> = table["rows"].as_array().map(|r| r.iter().filter(|x| x["flags"].as_array().is_some_and(|f| !f.is_empty())).cloned().collect()).unwrap_or_default();
        json!({"count": table["count"], "top": table["rows"].as_array().map(|r| r.iter().take(12).cloned().collect::<Vec<_>>()), "flagged": flagged, "groups": p.groups_json(12)})
    });
    let alerts_count = json!({
        "critical": an.alerts.iter().filter(|a| a.level == "critical").count(),
        "watch": an.alerts.iter().filter(|a| a.level == "watch").count(),
        "info": an.alerts.iter().filter(|a| a.level == "info").count(),
    });
    json!({
        "now": now_ms(),
        "version": env!("CARGO_PKG_VERSION"),
        "platform": ctx.mode.json(),
        "settings": {"language": crate::i18n::lang(), "grace_seconds": ctx.cfg.actions.grace_seconds,
            "cleaner_configured": !ctx.cfg.paths.cleaner_script.is_empty(), "storage_free_target": ctx.cfg.targets.storage_free_pct},
        "distro": st.distro_name,
        "collector": st.collector_self,
        "jobs": ctx.jobs(),
        "modules": {
            "host_fast": status_only(&st.host_fast), "host_storage": status_only(&st.host_storage),
            "linux_cpu": status_only(&st.linux_cpu), "linux_mem": status_only(&st.linux_mem),
            "root_fs": status_only(&st.root_fs), "distros": status_only(&st.distros),
            "docker_df": status_only(&st.docker_df), "battery": status_only(&st.battery),
            "disk_health": status_only(&st.disk_health), "scan_windows": status_only(&st.scan_windows),
            "scan_unix": status_only(&st.scan_unix), "cleaner": status_only(&st.cleaner),
        },
        "storage": an.storage,
        "memory": an.memory,
        "cpu": an.cpu,
        "host_procs": {"top_memory": st.host_fast.data["top_memory"], "top_cpu": st.host_fast.data["top_cpu"], "groups": st.host_fast.data["groups"], "count": st.host_fast.data["process_count"]},
        "procs": procs.unwrap_or(Value::Null),
        "battery": st.battery.json(),
        "disk_health": st.disk_health.json(),
        "alerts": an.alerts,
        "alerts_count": alerts_count,
        "health": an.health,
        "briefing": an.briefing,
        "extras": ex,
        "recommendations": plans,
        "reclaim_estimate": actions::total_estimate(&plans),
        "runs": runs_named(ctx, 10, &plans),
        "events": ctx.db.events(25).unwrap_or_default(),
        "maintenance": maintenance_json(ctx),
        "thresholds": {
            "targets": {"storage_free_pct": ctx.cfg.targets.storage_free_pct, "memory_available_pct": ctx.cfg.targets.memory_available_pct, "battery_health_pct": ctx.cfg.targets.battery_health_pct},
        },
    })
}

/// Compact payload for the desktop widget. Passive: never switches the
/// collector into fast mode.
fn desk(ctx: &Ctx) -> Value {
    let (an, ex) = current_analysis(ctx);
    let st = ctx.state.read().map(|s| s.clone()).unwrap_or_default();
    let plans = actions::catalog(&st, &an, &ex, &ctx.cfg, ctx.mode);
    crate::desk::desk_json(&st, &an, &ex, actions::total_estimate(&plans))
}

fn status_only(m: &crate::state::Module) -> Value {
    json!({"status": if m.ok { "ok" } else if m.ts == 0 { "pending" } else { "unavailable" }, "reason": m.reason, "ts": m.ts, "source": m.source})
}

fn maintenance_json(ctx: &Ctx) -> Value {
    let jobs = ctx.jobs();
    // Jobs that never ran start once the startup delay has passed.
    let first_run = ctx.state.read().map(|s| s.started_ms).unwrap_or(0)
        + ctx.cfg.schedule.startup_delay_min * 60_000;
    let mut rows: Vec<Value> = scheduled_tasks(ctx)
        .into_iter()
        .map(|(task, label, hours)| {
            let last = ctx.db.task(task);
            json!({
                "task": task, "label": label, "every_hours": hours,
                "last_run": last.as_ref().map(|l| l.0), "status": last.as_ref().map(|l| l.1.clone()),
                "duration_ms": last.as_ref().map(|l| l.2), "message": last.as_ref().map(|l| l.3.clone()),
                "next_run": if hours == 0 { None } else { Some(last.as_ref().map(|l| l.0 + hours * 3_600_000).unwrap_or(first_run)) },
                "running": jobs.iter().any(|j| j == task),
            })
        })
        .collect();
    let roll = ctx.db.task("rollup");
    rows.push(json!({"task": "rollup", "label": tr!("Tidy history (automatic)", "Merapikan riwayat (otomatis)"), "every_hours": 1, "automatic": true,
        "last_run": roll.as_ref().map(|l| l.0), "next_run": roll.as_ref().map(|l| l.0 + 3_600_000), "status": roll.as_ref().map(|l| l.1.clone()), "message": roll.as_ref().map(|l| l.3.clone()), "running": false}));
    json!(rows)
}

fn actions_json(ctx: &Ctx) -> Value {
    let (an, ex) = current_analysis(ctx);
    let st = ctx.state.read().map(|s| s.clone()).unwrap_or_default();
    let plans = actions::catalog(&st, &an, &ex, &ctx.cfg, ctx.mode);
    json!({"runs": runs_named(ctx, 30, &plans), "recommendations": plans})
}

/// Fix history with each fix named in the current language: the plan's title
/// when it is still in the catalog, else a known old title, else as stored.
fn runs_named(ctx: &Ctx, limit: u32, plans: &[actions::Plan]) -> Vec<Value> {
    let mut runs = ctx.db.runs(limit).unwrap_or_default();
    for r in &mut runs {
        let id = r["action_id"].as_str().unwrap_or("");
        let name = plans
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.title.clone())
            .or_else(|| crate::events::old_text(r["title"].as_str().unwrap_or("")));
        if let Some(n) = name {
            r["title"] = Value::String(n);
        }
    }
    runs
}

fn run_action(ctx: &Ctx, body: &str) -> Result<Value, (u16, String)> {
    let v: Value = serde_json::from_str(body).map_err(|e| (400, e.to_string()))?;
    let id = v["id"]
        .as_str()
        .ok_or((400, "id is required".to_string()))?;
    let (an, ex) = current_analysis(ctx);
    let st = ctx.state.read().map(|s| s.clone()).unwrap_or_default();
    let plan = actions::catalog(&st, &an, &ex, &ctx.cfg, ctx.mode)
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| (404, not_found_plan()))?;
    let run = actions::approve(ctx, &plan).map_err(|e| (409, e))?;
    Ok(
        json!({"ok": true, "run_id": run, "grace_seconds": ctx.cfg.actions.grace_seconds, "title": plan.title}),
    )
}

fn not_found_plan() -> String {
    tr!("recommendation not found", "rekomendasi tidak ditemukan")
}

/// `POST /api/settings {"language": "en"|"id"}`: switch and remember the language.
fn set_settings(ctx: &Ctx, body: &str) -> Result<Value, (u16, String)> {
    let v: Value = serde_json::from_str(body).map_err(|e| (400, e.to_string()))?;
    if let Some(lang) = v["language"].as_str() {
        if !crate::i18n::set(lang) {
            return Err((
                400,
                format!("language must be one of {:?}", crate::i18n::LANGS),
            ));
        }
        ctx.db.set_setting("language", lang).map_err(|e| (500, e))?;
    }
    Ok(json!({"ok": true, "language": crate::i18n::lang()}))
}

fn processes(
    ctx: &Ctx,
    q: &std::collections::HashMap<String, String>,
) -> Result<Value, (u16, String)> {
    let current = ctx
        .state
        .read()
        .ok()
        .and_then(|s| s.distro_name.clone())
        .unwrap_or_default();
    let distro = q.get("distro").cloned().unwrap_or_else(|| current.clone());
    if distro != current && ctx.mode.has_wsl() {
        let running = ctx
            .state
            .read()
            .ok()
            .map(|s| {
                s.distros.data["items"].as_array().is_some_and(|a| {
                    a.iter()
                        .any(|d| d["name"] == distro.as_str() && d["state"] == "Running")
                })
            })
            .unwrap_or(false);
        if !running {
            return Ok(
                json!({"distro": distro, "available": false, "reason": tr!("distro is not running", "distro tidak berjalan")}),
            );
        }
        return wsl::ps_in(&distro)
            .map(|mut v| {
                v["distro"] = json!(distro);
                v["available"] = json!(true);
                v["snapshot"] = json!(true);
                v
            })
            .map_err(|e| (500, e));
    }
    let limit = q.get("limit").and_then(|v| v.parse().ok()).unwrap_or(500);
    let p = ctx.procs.lock().map_err(|e| (500, e.to_string()))?;
    let t = &ctx.cfg.thresholds;
    let mut v = p.table_json(
        (t.proc_mem_growth_mib * 1024.0 * 1024.0) as u64,
        t.proc_cpu_high_minutes,
        limit,
    );
    v["groups"] = p.groups_json(40);
    v["distro"] = json!(distro);
    v["available"] = json!(true);
    Ok(v)
}

/// `GET /api/events` parameters: `from`, `to` (unix ms), `kind`, `offset`,
/// `limit` (default 50, at most 1000). Unknown or empty values mean "no filter".
fn event_query(q: &std::collections::HashMap<String, String>) -> crate::db::EventQuery {
    let num = |k: &str| q.get(k).and_then(|v| v.parse::<u64>().ok());
    let kind = q
        .get("kind")
        .filter(|k| ["alert", "action", "scan", "system"].contains(&k.as_str()))
        .cloned();
    crate::db::EventQuery {
        from: num("from"),
        to: num("to"),
        kind,
        offset: num("offset").unwrap_or(0).min(u32::MAX as u64) as u32,
        limit: num("limit").unwrap_or(50).clamp(1, 1000) as u32,
    }
}

fn history(
    ctx: &Ctx,
    q: &std::collections::HashMap<String, String>,
) -> Result<Value, (u16, String)> {
    let key = q.get("key").ok_or((400, "key is required".to_string()))?;
    let range = q.get("range").map(|s| s.as_str()).unwrap_or("24h");
    let span_ms: u64 = match range {
        "1h" => 3_600_000,
        "6h" => 6 * 3_600_000,
        "24h" => 24 * 3_600_000,
        "7d" => 7 * 24 * 3_600_000,
        "30d" => 30 * 24 * 3_600_000,
        "90d" => 90 * 24 * 3_600_000,
        _ => return Err((400, "range: 1h|6h|24h|7d|30d|90d".into())),
    };
    let points = q
        .get("points")
        .and_then(|v| v.parse().ok())
        .unwrap_or(200u64)
        .clamp(10, 2000);
    let now = now_ms();
    let mut out = json!({"key": key, "range": range});
    for k in key.split(',').take(6) {
        let h = ctx
            .db
            .history(k, now - span_ms, now, points)
            .map_err(|e| (500, e))?;
        out["series"][k] = json!(h
            .iter()
            .map(|p| json!([p.ts, p.avg, p.min, p.max]))
            .collect::<Vec<_>>());
    }
    Ok(out)
}

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/web_assets.rs"));
}

fn content_type(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "svg" => "image/svg+xml",
        "woff2" => "font/woff2",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

/// Serve the UI from `web/` in a source checkout, else from the embedded copy.
fn serve_static(ctx: &Ctx, req: Request, path: &str) {
    let rel = if path == "/" {
        "index.html"
    } else {
        path.trim_start_matches('/')
    };
    let rel_path = Path::new(rel);
    if rel_path
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        let _ = req.respond(json_response(400, &json!({"error": "path"})));
        return;
    }
    let data = match ctx.cfg.web_dir() {
        Some(dir) => std::fs::read(dir.join(rel_path)).ok(),
        None => embedded::ASSETS
            .iter()
            .find(|(n, _)| *n == rel)
            .map(|(_, b)| b.to_vec()),
    };
    match data {
        Some(data) => {
            let resp = Response::from_data(data)
                .with_header(header("Content-Type", content_type(rel)))
                .with_header(header("Cache-Control", "no-cache"))
                .with_header(header("X-Content-Type-Options", "nosniff"))
                .with_header(header("Content-Security-Policy", "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; connect-src 'self'"));
            let _ = req.respond(resp);
        }
        None => {
            let _ = req.respond(json_response(404, &json!({"error": "not found"})));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_check() {
        assert!(allowed_host("127.0.0.1:8765", 8765));
        assert!(allowed_host("localhost:8765", 8765));
        assert!(!allowed_host("evil.example:8765", 8765));
        assert!(!allowed_host("127.0.0.1:9999", 8765));
    }

    #[test]
    fn query_decoding() {
        let q = parse_query("key=vol.C.free%2Chost.cpu&range=7d&x");
        assert_eq!(q["key"], "vol.C.free,host.cpu");
        assert_eq!(q["range"], "7d");
        assert!(q.contains_key("x"));
    }

    #[test]
    fn event_query_params() {
        let q = event_query(&parse_query(
            "from=100&to=200&kind=alert&offset=50&limit=5000",
        ));
        assert_eq!(q.from, Some(100));
        assert_eq!(q.to, Some(200));
        assert_eq!(q.kind.as_deref(), Some("alert"));
        assert_eq!((q.offset, q.limit), (50, 1000), "limit is capped");
        let q = event_query(&parse_query("kind=bogus&limit=x"));
        assert_eq!(
            q,
            crate::db::EventQuery::default(),
            "bad values fall back to no filter"
        );
    }

    #[test]
    fn ui_is_embedded() {
        assert!(embedded::ASSETS.iter().any(|(n, _)| *n == "index.html"));
        assert!(embedded::ASSETS.iter().any(|(n, _)| n.starts_with("js/")));
    }
}
