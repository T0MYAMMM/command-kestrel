//! The request gate in front of every route: Host, Origin and `X-Kestrel`.
//! Runs the real binary on a temp port with a temp config and database
//! (nothing touches the live dashboard on :8765).
//!
//! Why it matters: the dashboard can approve fixes, so a web page open in the
//! browser must never be able to reach it (DNS rebinding, cross-site POST).
#![cfg(unix)]

mod common;

use common::{raw_request, Server};

const POST_ROUTES: [&str; 4] = [
    "/api/actions/run",
    "/api/settings",
    "/api/runs/1/undo",
    "/api/jobs/scan_unix",
];

fn start() -> Server {
    // Mode override, so the daemon runs its native backend on this OS.
    Server::start(
        if cfg!(target_os = "macos") {
            "macos"
        } else {
            "linux"
        },
        "",
    )
}

#[test]
fn good_host_is_served_for_ip_and_localhost() {
    let s = start();
    for host in [
        format!("127.0.0.1:{}", s.port),
        format!("localhost:{}", s.port),
    ] {
        let r = raw_request(s.port, "GET", "/api/health", &[("Host", &host)], "").unwrap();
        assert_eq!(r.status, 200, "Host {host}: {}", r.body);
    }
}

#[test]
fn foreign_missing_or_wrong_port_host_is_refused_on_every_kind_of_route() {
    let s = start();
    let bad_hosts: Vec<Option<String>> = vec![
        Some(format!("evil.example:{}", s.port)),
        Some("evil.example".into()),
        Some("127.0.0.1:9".into()),
        // Host without the port: not what a browser sends for this server.
        Some("127.0.0.1".into()),
        Some(format!("127.0.0.1.evil.example:{}", s.port)),
        Some(format!("[::1]:{}", s.port)),
        None,
    ];
    // API read, API list, the UI page and a static asset: all behind the gate.
    for path in [
        "/api/health",
        "/api/state",
        "/api/actions",
        "/",
        "/js/app.js",
    ] {
        for host in &bad_hosts {
            let headers: Vec<(&str, &str)> = host.iter().map(|h| ("Host", h.as_str())).collect();
            let r = raw_request(s.port, "GET", path, &headers, "").unwrap();
            assert_eq!(r.status, 403, "GET {path} with Host {host:?}: {}", r.body);
            assert!(r.body.contains("host/origin not allowed"), "{}", r.body);
        }
    }
}

#[test]
fn foreign_origin_is_refused_even_with_a_good_host() {
    let s = start();
    let port = s.port;
    for origin in [
        "http://evil.example".to_string(),
        format!("http://evil.example:{port}"),
        format!("https://127.0.0.1:{port}"),
        format!("http://127.0.0.1:{}", port.wrapping_add(1)),
        format!("http://127.0.0.1.evil.example:{port}"),
        "null".to_string(),
        String::new(),
    ] {
        let r = s.send("GET", "/api/state?passive=1", &[("Origin", &origin)], "");
        assert_eq!(r.unwrap().status, 403, "GET with Origin {origin:?}");
        let r = s.send(
            "POST",
            "/api/settings",
            &[("Origin", &origin), ("X-Kestrel", "1")],
            r#"{"language":"en"}"#,
        );
        assert_eq!(r.unwrap().status, 403, "POST with Origin {origin:?}");
    }
}

#[test]
fn own_origin_and_no_origin_are_accepted() {
    let s = start();
    let port = s.port;
    for origin in [
        format!("http://127.0.0.1:{port}"),
        format!("http://localhost:{port}"),
    ] {
        let r = s.send("GET", "/api/health", &[("Origin", &origin)], "");
        assert_eq!(r.unwrap().status, 200, "Origin {origin}");
    }
    // Same-origin GETs and tools like curl send no Origin at all.
    assert_eq!(s.get("/api/health").unwrap().status, 200);
}

#[test]
fn every_post_route_needs_the_x_kestrel_header_with_value_1() {
    let s = start();
    let runs_before = s.json("/api/actions")["runs"].clone();
    for path in POST_ROUTES {
        // No header (what a cross-site HTML form can send).
        let r = s.send("POST", path, &[("Content-Type", "text/plain")], "{}");
        let r = r.unwrap();
        assert_eq!(r.status, 403, "POST {path} without header: {}", r.body);
        assert!(r.body.contains("X-Kestrel"), "{}", r.body);
        // Wrong values.
        for v in ["0", "true", "", "11", "yes"] {
            let r = s.send("POST", path, &[("X-Kestrel", v)], "{}").unwrap();
            assert_eq!(r.status, 403, "POST {path} with X-Kestrel: {v:?}");
        }
    }
    // Header name is case-insensitive, like any HTTP header.
    let r = s.send(
        "POST",
        "/api/settings",
        &[("x-kestrel", "1")],
        r#"{"language":"en"}"#,
    );
    assert_eq!(r.unwrap().status, 200);
    // Nothing happened behind the refusals.
    assert_eq!(s.json("/api/actions")["runs"], runs_before);
}

#[test]
fn good_header_with_bad_host_or_origin_is_still_refused() {
    let s = start();
    let port = s.port;
    for path in POST_ROUTES {
        let r = raw_request(
            port,
            "POST",
            path,
            &[("Host", "evil.example"), ("X-Kestrel", "1")],
            "{}",
        );
        assert_eq!(r.unwrap().status, 403, "POST {path} bad Host");
        let r = s.send(
            "POST",
            path,
            &[("Origin", "http://evil.example"), ("X-Kestrel", "1")],
            "{}",
        );
        assert_eq!(r.unwrap().status, 403, "POST {path} bad Origin");
    }
}

#[test]
fn a_post_that_passes_the_gate_never_runs_an_action_by_itself() {
    let s = start();
    // Unknown fix id: 404, and no run row appears.
    let r = s
        .post("/api/actions/run", r#"{"id":"no-such-fix"}"#)
        .unwrap();
    assert_eq!(r.status, 404, "{}", r.body);
    let r = s.post("/api/actions/run", "not json").unwrap();
    assert_eq!(r.status, 400, "{}", r.body);
    let r = s.post("/api/actions/run", "{}").unwrap();
    assert_eq!(r.status, 400, "{}", r.body);
    let r = s.post("/api/runs/999/undo", "").unwrap();
    assert_eq!(r.status, 409, "{}", r.body);
    let r = s.post("/api/runs/x/undo", "").unwrap();
    assert_eq!(r.status, 400, "{}", r.body);
    let r = s.post("/api/jobs/not_a_job", "").unwrap();
    assert_eq!(r.status, 404, "{}", r.body);
    let r = s.post("/api/settings", r#"{"language":"fr"}"#).unwrap();
    assert_eq!(r.status, 400, "{}", r.body);
    assert_eq!(
        s.json("/api/actions")["runs"].as_array().map(Vec::len),
        Some(0)
    );
}

#[test]
fn unknown_routes_and_methods_are_not_served() {
    let s = start();
    assert_eq!(s.get("/api/nope").unwrap().status, 404);
    // GET on a POST-only route is not the action.
    assert_eq!(s.get("/api/actions/run").unwrap().status, 404);
    assert_eq!(s.get("/api/settings").unwrap().status, 404);
    // Other methods with a good Host never reach a handler.
    for m in ["PUT", "DELETE", "PATCH"] {
        let r = s
            .send(m, "/api/actions/run", &[("X-Kestrel", "1")], "")
            .unwrap();
        assert!(
            r.status == 404 || r.status == 405 || r.status == 400,
            "{m}: {}",
            r.status
        );
    }
}

/// Bind rule: the dashboard listens on loopback only, never 0.0.0.0.
#[cfg(target_os = "linux")]
#[test]
fn listens_on_loopback_only() {
    let s = start();
    let want = format!(":{:04X}", s.port);
    let mut found = false;
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(text) = std::fs::read_to_string(table) else {
            continue;
        };
        for line in text.lines().skip(1) {
            let f: Vec<&str> = line.split_whitespace().collect();
            // f[1] local address, f[3] state 0A = LISTEN
            if f.len() > 3 && f[3] == "0A" && f[1].ends_with(&want) {
                found = true;
                let ip = f[1].trim_end_matches(&want);
                assert!(
                    ip == "0100007F" || ip == "00000000000000000000000001000000",
                    "listening on {ip} in {table}, expected loopback"
                );
            }
        }
    }
    assert!(found, "listening socket for port {} not found", s.port);
}
