//! Minimal, opt-in loopback health endpoint for the Rune preview.
//!
//! This is deliberately NOT the released build's Local API (`cli/api/`). Only `GET /health` is
//! implemented, using `std::net::TcpListener` with a hand-written HTTP/1.1 response — no HTTP
//! server crate is introduced. It is enabled solely by `CLIPBOARD_RUNE_API_HEALTH=1` and runs
//! before any GUI/tray/shortcut side effect.
//!
//! Security scope (subset of the released contract in `dsh/rune-cli-contract.md:37-41`):
//! - binds loopback only (`127.0.0.1`, dynamic port);
//! - rejects requests whose `Host` is not `127.0.0.1:<port>` / `localhost:<port>` (403);
//! - rejects any request carrying `Origin` (403).
//!   Bearer token, the other nine endpoints, POST/DELETE, 4 MiB body cap, connection/timeout
//!   limits and constant-time token comparison are intentionally out of scope; they require the
//!   full security-surface port described in the contract (§2, §6 item 6).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

const HEALTH_BODY: &str = "{\"status\":\"ok\"}";

/// A parsed, minimal request line: method and raw target.
#[derive(Debug, PartialEq, Eq)]
struct RequestLine {
    method: String,
    target: String,
}

/// Parse the first line of an HTTP request (`METHOD SP target SP HTTP/1.1`).
/// Returns `None` for an empty line, a missing target or a wrong version token.
fn parse_request_line(line: &str) -> Option<RequestLine> {
    let mut parts = line.trim_end().split(' ');
    let method = parts.next()?;
    let target = parts.next()?;
    let version = parts.next()?;
    if parts.next().is_some() || method.is_empty() || target.is_empty() || version != "HTTP/1.1" {
        return None;
    }
    Some(RequestLine {
        method: method.to_owned(),
        target: target.to_owned(),
    })
}

/// Return true when `host` is exactly `127.0.0.1:<port>` or `localhost:<port>`.
fn host_is_loopback(host: &str, port: u16) -> bool {
    host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}")
}

/// Serve `GET /health` on `127.0.0.1:0`, print the bound port once, then block forever.
/// Called from `main()` when `CLIPBOARD_RUNE_API_HEALTH=1` is present.
pub fn serve_health() -> ! {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind loopback health listener");
    let port = listener.local_addr().expect("health listener addr").port();
    println!("clipboard-rune health API listening on 127.0.0.1:{port}");
    let _ = std::io::stdout().flush();

    loop {
        match listener.accept() {
            Ok((stream, _peer)) => handle_connection(stream, port),
            Err(_) => continue,
        }
    }
}

/// Handle one connection with `Connection: close`: read one request line + headers, then answer.
fn handle_connection(stream: TcpStream, port: u16) {
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(clone) => clone,
        Err(_) => return,
    });
    let mut response = String::new();

    let mut line = String::new();
    let parsed = match reader.read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => parse_request_line(&line),
    };

    match parsed {
        Some(RequestLine { method, target }) => {
            // Reject browser-style cross-origin requests before any route handling.
            let mut origin = false;
            let mut host = String::new();
            loop {
                let mut header = String::new();
                match reader.read_line(&mut header) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                if header == "\r\n" || header == "\n" {
                    break;
                }
                if let Some((name, value)) = header.split_once(':') {
                    if name.eq_ignore_ascii_case("origin") {
                        origin = true;
                    } else if name.eq_ignore_ascii_case("host") {
                        host = value.trim().to_owned();
                    }
                }
            }

            if origin || !host_is_loopback(&host, port) {
                response.push_str(&response_head(403, "Forbidden", 0));
            } else if method == "GET" && target == "/health" {
                response.push_str(&response_head(200, "OK", HEALTH_BODY.len()));
                response.push_str(HEALTH_BODY);
            } else {
                response.push_str(&response_head(404, "Not Found", 0));
            }
        }
        None => response.push_str(&response_head(400, "Bad Request", 0)),
    }

    let mut stream = stream;
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
    // Drain any unread body so a peer writing a small POST does not see a reset mid-send.
    let mut sink = [0u8; 4096];
    while reader.read(&mut sink).unwrap_or(0) > 0 {}
}

fn response_head(status: u16, reason: &str, content_length: usize) -> String {
    format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Length: {content_length}\r\nConnection: close\r\n\r\n"
    )
}

#[cfg(test)]
mod tests {
    use super::{HEALTH_BODY, RequestLine, host_is_loopback, parse_request_line};

    #[test]
    fn parses_get_health_request_line() {
        assert_eq!(
            parse_request_line("GET /health HTTP/1.1\r\n"),
            Some(RequestLine {
                method: "GET".into(),
                target: "/health".into(),
            })
        );
    }

    #[test]
    fn rejects_malformed_request_lines() {
        assert_eq!(parse_request_line(""), None);
        assert_eq!(parse_request_line("GET /health"), None);
        assert_eq!(parse_request_line("GET /health HTTP/1.0\r\n"), None);
        assert_eq!(parse_request_line("GET  /health HTTP/1.1\r\n"), None);
    }

    #[test]
    fn host_check_accepts_only_loopback_authority() {
        assert!(host_is_loopback("127.0.0.1:8080", 8080));
        assert!(host_is_loopback("localhost:8080", 8080));
        assert!(!host_is_loopback("example.com:8080", 8080));
        assert!(!host_is_loopback("127.0.0.1:9090", 8080));
        assert!(!host_is_loopback("", 8080));
    }

    #[test]
    fn health_body_matches_contract() {
        assert_eq!(HEALTH_BODY, "{\"status\":\"ok\"}");
    }
}
