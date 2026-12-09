// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Day or night for core, from the car's headlights.
//!
//! Shared source: `openp2000-keys` uses it as a module, and the framebuffer UI
//! (`livi-ui/examples/openp2000_simulator.rs`, `--core`) includes this same
//! file, because it reads the listener's FIFO in place of `openp2000-keys`.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

/// Core's telemetry port (`host:port`) by default.
pub const TELEMETRY: &str = "127.0.0.1:4000";

/// Tell core day or night the way `livi-core telemetry set nightMode=...`
/// does: one HTTP POST to its telemetry port.
pub fn push_night(addr: &str, night: bool) -> std::io::Result<()> {
    let to = addr
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| std::io::Error::other("no address"))?;
    let wait = Duration::from_secs(2);
    let mut s = TcpStream::connect_timeout(&to, wait)?;
    s.set_read_timeout(Some(wait))?;
    s.set_write_timeout(Some(wait))?;
    let body = serde_json::json!({ "nightMode": night }).to_string();
    write!(
        s,
        "POST /telemetry HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    let mut head = [0u8; 12];
    s.read_exact(&mut head)?;
    if head.starts_with(b"HTTP/1.") && head[9] == b'2' {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "core answered {:?}",
            String::from_utf8_lossy(&head)
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A telemetry port that takes one request and answers with `status`.
    fn port(status: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let served = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 512];
            // Head, blank line, then the JSON body (it ends with a brace).
            while !(got.windows(4).any(|w| w == b"\r\n\r\n") && got.ends_with(b"}")) {
                let n = s.read(&mut buf).unwrap();
                assert!(n > 0, "request ended early");
                got.extend_from_slice(&buf[..n]);
            }
            write!(s, "HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n").unwrap();
            String::from_utf8(got).unwrap()
        });
        (addr, served)
    }

    #[test]
    fn night_is_one_post_to_the_telemetry_port() {
        let (addr, served) = port("204 No Content");
        push_night(&addr, true).unwrap();
        let request = served.join().unwrap();
        assert!(
            request.starts_with("POST /telemetry HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(request.contains("Content-Length: 18\r\n"), "{request}");
        assert!(
            request.ends_with("\r\n\r\n{\"nightMode\":true}"),
            "{request}"
        );

        let (addr, served) = port("200 OK");
        push_night(&addr, false).unwrap();
        assert!(served.join().unwrap().ends_with("{\"nightMode\":false}"));
    }

    #[test]
    fn a_refusal_or_no_answer_is_an_error() {
        let (addr, served) = port("500 Internal Server Error");
        assert!(push_night(&addr, true).is_err());
        served.join().unwrap();
        // Something that takes the connection and closes it without a word.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let closed = std::thread::spawn(move || drop(listener.accept().unwrap()));
        assert!(push_night(&addr, true).is_err());
        closed.join().unwrap();
    }
}
