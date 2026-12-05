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
//! - when `CLIPBOARD_RUNE_API_TOKEN` is set, non-`/health` endpoints require
//!   `Authorization: Bearer <token>` with a constant-time comparison (401/403);
//!   when it is unset, only `GET /health` is exposed (unchanged legacy behavior).
//!   The other nine endpoints, POST/DELETE, 4 MiB body cap and connection/socket timeouts are
//!   intentionally out of scope: they require the full security-surface port in the contract
//!   (§2, §6 item 6) and State/AppHandle injection for data access, which this standalone
//!   function does not have.

use std::env;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

const HEALTH_BODY: &str = "{\"status\":\"ok\"}";
const TOKEN_ENV: &str = "CLIPBOARD_RUNE_API_TOKEN";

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

/// Constant-time equality: accumulate XOR over all bytes (including the length delta) so a
/// mismatch never short-circuits on the first differing byte. Zero external dependency —
/// `subtle` is not in this crate's dependencies (`clipboard-app/Cargo.toml`), and adding one
/// is out of scope for this file-only change.
fn token_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    let n = a.len().min(b.len());
    for i in 0..n {
        diff |= (a[i] ^ b[i]) as usize;
    }
    diff == 0
}

/// Parse an `Authorization` header value: returns the token after a `Bearer ` prefix.
/// The scheme match is case-insensitive; exactly one ASCII space is required after it.
/// A blank credential is never a valid token, even if the configured secret is empty.
fn bearer_token(value: &str) -> Option<&str> {
    let value = value.trim();
    // `str::get` returns None on a non-char-boundary slice, so a malicious header can never
    // panic this parser; `eq_ignore_ascii_case` keeps the scheme check case-insensitive.
    match value.get(.."Bearer ".len()) {
        Some(head) if head.eq_ignore_ascii_case("Bearer ") => {
            let token = &value["Bearer ".len()..];
            // Reject empty explicitly instead of relying on `trim()` having eaten the space:
            // `token_eq(b"", b"")` would otherwise authorize a misconfigured empty secret.
            (!token.is_empty()).then_some(token)
        }
        _ => None,
    }
}

/// Serve `GET /health` on `127.0.0.1:0`, print the bound port once, then block forever.
/// Called from `main()` when `CLIPBOARD_RUNE_API_HEALTH=1` is present.
pub fn serve_health() -> ! {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind loopback health listener");
    let port = listener.local_addr().expect("health listener addr").port();
    let token = env::var_os(TOKEN_ENV).map(|v| v.to_string_lossy().into_owned().into_bytes());
    println!("clipboard-rune health API listening on 127.0.0.1:{port}");
    let _ = std::io::stdout().flush();

    loop {
        match listener.accept() {
            Ok((stream, _peer)) => handle_connection(stream, port, token.as_deref()),
            Err(_) => continue,
        }
    }
}

/// Handle one connection with `Connection: close`: read one request line + headers, then answer.
/// `token` is the configured Bearer secret; when `None`, only `/health` is served.
fn handle_connection(stream: TcpStream, port: u16, token: Option<&[u8]>) {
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
            let mut authorization: Option<String> = None;
            let mut auth_duplicate = false;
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
                    } else if name.eq_ignore_ascii_case("authorization") {
                        if authorization.is_some() {
                            auth_duplicate = true;
                        } else {
                            authorization = Some(value.trim().to_owned());
                        }
                    }
                }
            }

            if origin || !host_is_loopback(&host, port) {
                response.push_str(&response_head(403, "Forbidden", 0));
            } else if method == "GET" && target == "/health" {
                // `/health` stays token-exempt in both modes (zero regression).
                response.push_str(&response_head(200, "OK", HEALTH_BODY.len()));
                response.push_str(HEALTH_BODY);
            } else if let Some(expected) = token {
                // Token configured: every non-health endpoint requires a valid Bearer token.
                let authorized = !auth_duplicate
                    && authorization
                        .as_deref()
                        .and_then(bearer_token)
                        .is_some_and(|provided| token_eq(provided.as_bytes(), expected));
                if authorized {
                    // Route not implemented in this minimal subset; authentication passed.
                    response.push_str(&response_head(404, "Not Found", 0));
                } else {
                    response.push_str(&response_head(401, "Unauthorized", 0));
                }
            } else {
                // No token configured: only `/health` is exposed, as before.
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
    use super::{
        HEALTH_BODY, RequestLine, bearer_token, host_is_loopback, parse_request_line, token_eq,
    };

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

    #[test]
    fn token_eq_is_constant_time_and_length_aware() {
        assert!(token_eq(b"secret", b"secret"));
        assert!(!token_eq(b"secret", b"secreT"));
        assert!(!token_eq(b"secret", b"secret2"));
        assert!(!token_eq(b"", b"x"));
        assert!(token_eq(b"", b""));
        assert!(!token_eq(b"abcdef", b"abcdeg"));
    }

    #[test]
    fn bearer_token_parses_scheme_case_insensitively() {
        assert_eq!(bearer_token("Bearer abc123"), Some("abc123"));
        assert_eq!(bearer_token("bearer abc123"), Some("abc123"));
        assert_eq!(bearer_token("  Bearer abc123  "), Some("abc123"));
        assert_eq!(bearer_token("Basic abc123"), None);
        assert_eq!(bearer_token("Bearer"), None);
        assert_eq!(
            bearer_token("Bearer "),
            None,
            "blank token must be rejected"
        );
        assert_eq!(
            bearer_token("Bearer    "),
            None,
            "whitespace-only token is invalid"
        );
        assert_eq!(bearer_token("Bearer  abc"), Some(" abc"));
        // Malicious non-ASCII header must not panic on a mid-char slice.
        assert_eq!(bearer_token("Beareré abc"), None);
        assert_eq!(bearer_token("Beareréabc"), None);
    }
}
