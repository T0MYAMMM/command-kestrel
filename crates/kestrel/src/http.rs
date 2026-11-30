//! A small HTTP/1.1 server on the standard library, enough for the dashboard:
//! one request per connection (`Connection: close`), a thread per connection,
//! bounded header and body sizes, and read/write timeouts.
//!
//! It replaces tiny_http 0.12, which could leave one of several parallel
//! browser connections unread until another connection closed (a page that
//! never finished loading).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Largest request head (request line + headers) accepted.
const MAX_HEAD: usize = 16 * 1024;
/// Largest request body read; the API only takes small JSON.
const MAX_BODY: usize = 64 * 1024;
/// Connections handled at the same time; more get 503.
const MAX_CONNECTIONS: usize = 64;
const IO_TIMEOUT: Duration = Duration::from_secs(10);

/// Request method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Other,
}

/// One parsed request plus the connection to answer on.
pub struct Request {
    method: Method,
    url: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    stream: TcpStream,
}

impl Request {
    /// Request method.
    pub fn method(&self) -> Method {
        self.method
    }

    /// Request target, e.g. `/api/state?passive=1`.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// First header with this name (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Body as text (lossy UTF-8).
    pub fn body_str(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// Send the response and close the connection.
    pub fn respond(mut self, resp: Response) -> std::io::Result<()> {
        resp.write_to(&mut self.stream)?;
        self.stream.flush()?;
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
        Ok(())
    }
}

/// A complete response held in memory.
pub struct Response {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Response {
    /// 200 response with this body.
    pub fn from_data(body: Vec<u8>) -> Self {
        Self {
            status: 200,
            headers: Vec::new(),
            body,
        }
    }

    /// Set the status code.
    pub fn with_status_code(mut self, status: u16) -> Self {
        self.status = status;
        self
    }

    /// Add a header.
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    fn write_to(&self, w: &mut impl Write) -> std::io::Result<()> {
        let mut head = format!("HTTP/1.1 {} {}\r\n", self.status, reason(self.status));
        for (k, v) in &self.headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str(&format!(
            "Content-Length: {}\r\nConnection: close\r\n\r\n",
            self.body.len()
        ));
        w.write_all(head.as_bytes())?;
        w.write_all(&self.body)
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "OK",
    }
}

/// A parsed request without its connection: method, target, headers, body.
type Parsed = (Method, String, Vec<(String, String)>, Vec<u8>);

/// Parse a request head and body from `r`. Errors carry the status to answer with.
fn read_request(r: &mut impl BufRead) -> Result<Parsed, u16> {
    let mut line = String::new();
    let mut total = 0usize;
    let mut read_line = |r: &mut dyn BufRead, buf: &mut String| -> Result<usize, u16> {
        buf.clear();
        let n = r
            .take((MAX_HEAD - total.min(MAX_HEAD)) as u64 + 1)
            .read_line(buf)
            .map_err(|_| 400u16)?;
        total += n;
        if total > MAX_HEAD {
            return Err(413);
        }
        Ok(n)
    };
    if read_line(r, &mut line)? == 0 {
        return Err(400);
    }
    let mut parts = line.split_whitespace();
    let method = match parts.next() {
        Some("GET") | Some("HEAD") => Method::Get,
        Some("POST") => Method::Post,
        Some(_) => Method::Other,
        None => return Err(400),
    };
    let url = parts.next().ok_or(400u16)?.to_string();
    let mut headers = Vec::new();
    loop {
        if read_line(r, &mut line)? == 0 {
            return Err(400);
        }
        let l = line.trim_end_matches(['\r', '\n']);
        if l.is_empty() {
            break;
        }
        if let Some((k, v)) = l.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    let len = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("Content-Length"))
        .and_then(|(_, v)| v.parse::<usize>().ok())
        .unwrap_or(0);
    if len > MAX_BODY {
        return Err(413);
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).map_err(|_| 400u16)?;
    Ok((method, url, headers, body))
}

fn handle_connection(stream: TcpStream, handler: &(dyn Fn(Request) + Send + Sync)) {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_nodelay(true);
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_half);
    match read_request(&mut reader) {
        Ok((method, url, headers, body)) => handler(Request {
            method,
            url,
            headers,
            body,
            stream,
        }),
        Err(status) => {
            let mut s = stream;
            let _ = Response::from_data(Vec::new())
                .with_status_code(status)
                .write_to(&mut s);
        }
    }
}

/// Bind `addr` and serve forever, calling `handler` once per request.
pub fn serve(addr: &str, handler: Arc<dyn Fn(Request) + Send + Sync>) -> Result<(), String> {
    let listener = TcpListener::bind(addr)
        .map_err(|e| format!("cannot bind {addr}: {e} (already running?)"))?;
    let active = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        if active.load(Ordering::Relaxed) >= MAX_CONNECTIONS {
            let _ = Response::from_data(Vec::new())
                .with_status_code(503)
                .write_to(&mut stream);
            continue;
        }
        active.fetch_add(1, Ordering::Relaxed);
        let h = handler.clone();
        let a = active.clone();
        let spawned = std::thread::Builder::new()
            .name("http".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                handle_connection(stream, h.as_ref());
                a.fetch_sub(1, Ordering::Relaxed);
            });
        if spawned.is_err() {
            active.fetch_sub(1, Ordering::Relaxed);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_get_with_headers() {
        let raw = b"GET /api/state?x=1 HTTP/1.1\r\nHost: 127.0.0.1:8765\r\nX-Kestrel: 1\r\n\r\n";
        let (m, url, h, body) = read_request(&mut &raw[..]).unwrap();
        assert_eq!(m, Method::Get);
        assert_eq!(url, "/api/state?x=1");
        assert_eq!(h.len(), 2);
        assert!(body.is_empty());
    }

    #[test]
    fn reads_post_body_by_length() {
        let raw =
            b"POST /api/settings HTTP/1.1\r\nContent-Length: 17\r\n\r\n{\"language\":\"id\"}extra";
        let (m, _, _, body) = read_request(&mut &raw[..]).unwrap();
        assert_eq!(m, Method::Post);
        assert_eq!(body, b"{\"language\":\"id\"}");
    }

    #[test]
    fn rejects_huge_body_and_head() {
        let raw = format!(
            "POST / HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY + 1
        );
        assert_eq!(read_request(&mut raw.as_bytes()).err(), Some(413));
        let big = format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(MAX_HEAD));
        assert_eq!(read_request(&mut big.as_bytes()).err(), Some(413));
    }

    #[test]
    fn response_has_length_and_close() {
        let mut out = Vec::new();
        Response::from_data(b"hi".to_vec())
            .with_header("Content-Type", "text/plain")
            .write_to(&mut out)
            .unwrap();
        let s = String::from_utf8(out).unwrap();
        assert!(s.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(s.contains("Content-Length: 2\r\nConnection: close\r\n\r\nhi"));
    }
}
