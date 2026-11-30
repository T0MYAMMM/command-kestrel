//! Minimal HTTP/1.0 GET against the local dashboard (no TLS, no deps).
//! HTTP/1.0 keeps the server from using chunked encoding.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use serde_json::Value;

/// `http://host:port` split into its parts.
pub struct Base {
    pub host: String,
    pub port: u16,
}

/// Parse `http://127.0.0.1:8765` (path ignored). Only plain http is supported.
pub fn parse_base(url: &str) -> Result<Base, String> {
    let rest = url.strip_prefix("http://").ok_or_else(|| {
        tr!(
            "only http:// is supported: {url}",
            "hanya http:// yang didukung: {url}"
        )
    })?;
    let authority = rest.split('/').next().unwrap_or("");
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (
            h,
            p.parse::<u16>()
                .map_err(|_| tr!("invalid port: {p}", "port tidak valid: {p}"))?,
        ),
        None => (authority, 80),
    };
    if host.is_empty() {
        return Err(tr!("empty host: {url}", "host kosong: {url}"));
    }
    Ok(Base {
        host: host.to_string(),
        port,
    })
}

/// Split a raw HTTP response into (status, body).
pub fn parse_response(raw: &[u8]) -> Result<(u16, &[u8]), String> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| tr!("response without headers", "respons tanpa header"))?;
    let head = std::str::from_utf8(&raw[..split])
        .map_err(|_| tr!("headers are not UTF-8", "header bukan UTF-8"))?;
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| tr!("invalid status line", "status line tidak valid"))?;
    Ok((status, &raw[split + 4..]))
}

/// GET `path` and parse the JSON body.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn get_json(base: &Base, path: &str) -> Result<Value, String> {
    let addr = (base.host.as_str(), base.port)
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .next()
        .ok_or_else(|| tr!("address not found", "alamat tidak ditemukan"))?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).map_err(|e| {
        tr!(
            "cannot reach the dashboard: {e}",
            "dashboard tidak bisa dihubungi: {e}"
        )
    })?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok();
    s.set_write_timeout(Some(Duration::from_secs(2))).ok();
    let req = format!(
        "GET {path} HTTP/1.0\r\nHost: {}:{}\r\nAccept: application/json\r\nConnection: close\r\n\r\n",
        base.host, base.port
    );
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut raw = Vec::with_capacity(4096);
    s.take(1 << 20)
        .read_to_end(&mut raw)
        .map_err(|e| e.to_string())?;
    let (status, body) = parse_response(&raw)?;
    if status != 200 {
        return Err(format!("HTTP {status}"));
    }
    serde_json::from_slice(body).map_err(|e| tr!("invalid JSON: {e}", "JSON tidak valid: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_url() {
        let b = parse_base("http://127.0.0.1:8765").unwrap();
        assert_eq!((b.host.as_str(), b.port), ("127.0.0.1", 8765));
        let b = parse_base("http://localhost/x").unwrap();
        assert_eq!((b.host.as_str(), b.port), ("localhost", 80));
        assert!(parse_base("https://x").is_err());
        assert!(parse_base("http://:1").is_err());
    }

    #[test]
    fn response_split() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"a\":1}";
        let (st, body) = parse_response(raw).unwrap();
        assert_eq!(st, 200);
        assert_eq!(body, b"{\"a\":1}");
        assert!(parse_response(b"garbage").is_err());
    }
}
