//! Literal loopback HTTP only. No DNS, proxy, auth, redirect or compression support.
use super::NarrationConfig;
use anyhow::{Result, ensure};
use serde_json::Value;
use std::{
    io::{Read, Write},
    net::TcpStream,
    time::{Duration, Instant},
};
const MAX: usize = 131072;
pub fn request(
    config: &NarrationConfig,
    method: &str,
    path: &str,
    body: Option<&Value>,
    allowed: &impl Fn() -> bool,
) -> Result<Value> {
    config.validate()?;
    ensure!(allowed(), "deferred");
    let endpoint = config.local_endpoint()?;
    let deadline = Instant::now() + Duration::from_secs(config.timeout_seconds);
    let mut stream = TcpStream::connect_timeout(&endpoint.address, Duration::from_secs(1))?;
    crate::analysis_control::checkpoint()?;
    ensure!(allowed(), "deferred");
    stream.set_read_timeout(Some(Duration::from_millis(100)))?;
    stream.set_write_timeout(Some(Duration::from_millis(200)))?;
    let body = body
        .map(serde_json::to_vec)
        .transpose()?
        .unwrap_or_default();
    ensure!(body.len() <= 16384, "request too large");
    let header = format!(
        "{method} {}{path} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nAccept: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        endpoint.base,
        endpoint.host,
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    ensure!(allowed(), "deferred");
    stream.write_all(&body)?;
    let mut bytes = Vec::new();
    let mut buf = [0; 4096];
    loop {
        crate::analysis_control::checkpoint()?;
        ensure!(allowed(), "deferred");
        ensure!(Instant::now() < deadline, "timeout");
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                ensure!(bytes.len() + n <= MAX, "response too large");
                bytes.extend_from_slice(&buf[..n]);
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                continue;
            }
            Err(e) => return Err(e.into()),
        }
    }
    decode(&bytes)
}
pub(super) fn decode(bytes: &[u8]) -> Result<Value> {
    let split = bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| anyhow::anyhow!("invalid HTTP"))?;
    ensure!(split <= 8192, "headers too large");
    let head = std::str::from_utf8(&bytes[..split])?;
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>();
    ensure!(
        status.len() >= 2 && matches!(status[0], "HTTP/1.0" | "HTTP/1.1") && status[1] == "200",
        "local service refused request; redirects are not followed"
    );
    let mut chunked = false;
    let mut length = None;
    for line in lines {
        let (k, v) = line
            .split_once(':')
            .ok_or_else(|| anyhow::anyhow!("invalid header"))?;
        match k.to_ascii_lowercase().as_str() {
            "content-encoding" => {
                ensure!(v.trim() == "identity", "compressed response unsupported")
            }
            "transfer-encoding" => {
                ensure!(
                    v.trim().eq_ignore_ascii_case("chunked"),
                    "unsupported transfer"
                );
                chunked = true
            }
            "content-length" => {
                ensure!(length.is_none(), "duplicate length");
                length = Some(v.trim().parse::<usize>()?);
            }
            _ => {}
        }
    }
    ensure!(!(chunked && length.is_some()), "ambiguous response framing");
    let body = &bytes[split + 4..];
    let decoded;
    let data = if chunked {
        let mut pos = 0;
        let mut output = Vec::new();
        loop {
            let end = body[pos..]
                .windows(2)
                .position(|v| v == b"\r\n")
                .ok_or_else(|| anyhow::anyhow!("invalid chunk"))?
                + pos;
            ensure!(end - pos <= 16, "invalid chunk size");
            let n = usize::from_str_radix(std::str::from_utf8(&body[pos..end])?, 16)?;
            pos = end + 2;
            if n == 0 {
                ensure!(body.get(pos..) == Some(b"\r\n"), "trailers unsupported");
                break;
            }
            ensure!(
                n <= MAX
                    && pos.checked_add(n + 2).is_some_and(|v| v <= body.len())
                    && output.len() + n <= MAX,
                "invalid chunk bounds"
            );
            output.extend_from_slice(&body[pos..pos + n]);
            ensure!(
                &body[pos + n..pos + n + 2] == b"\r\n",
                "invalid chunk ending"
            );
            pos += n + 2;
        }
        decoded = output;
        decoded.as_slice()
    } else {
        if let Some(n) = length {
            ensure!(n == body.len(), "incomplete response");
        }
        body
    };
    Ok(serde_json::from_slice(data)?)
}
