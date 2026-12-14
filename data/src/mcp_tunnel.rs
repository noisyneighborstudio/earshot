//! Multi-tenant outbound WebSocket reverse tunnel client for `*.earshot.tv`.
//!
//! Claims a personal `<slug>.earshot.tv` subdomain from the Earshot relay Worker, persists
//! only the slug + secret locally, and maintains an outbound TLS WebSocket tunnel so cloud
//! agents (such as Claude Duet) can reach the user's local OAuth 2.1 + MCP server without
//! installing `cloudflared` or storing any meeting data in the cloud.

use serde::{Deserialize, Serialize};

pub const DEFAULT_RELAY_DOMAIN: &str = "earshot.tv";
pub const DEFAULT_RELAY_BASE_URL: &str = "https://earshot.tv";

const RESERVED_SLUGS: &[&str] = &[
    "www",
    "api",
    "relay",
    "mcp",
    "app",
    "auth",
    "oauth",
    "admin",
    "root",
    "mail",
    "smtp",
    "imap",
    "pop",
    "ftp",
    "ns1",
    "ns2",
    "dns",
    "cdn",
    "static",
    "assets",
    "docs",
    "help",
    "support",
    "status",
    "blog",
    "download",
    "downloads",
    "update",
    "updates",
    "release",
    "releases",
    "billing",
    "pay",
    "pricing",
    "login",
    "signup",
    "account",
    "accounts",
    "settings",
    "dashboard",
    "console",
    "dev",
    "staging",
    "prod",
    "test",
    "localhost",
    "earshot",
    "noisyneighbor",
    "security",
    "privacy",
    "terms",
    "legal",
    "about",
    "contact",
    "well-known",
    "claude",
    "anthropic",
    "openai",
    "cursor",
    "vscode",
    "windsurf",
    "chat",
    "ai",
    "agent",
    "agents",
];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimedTunnel {
    pub slug: String,
    pub url: String,
    pub mcp_url: String,
    pub tunnel_secret: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelRuntimeStatus {
    pub state: String, // "stopped" | "connecting" | "connected" | "reconnecting" | "error"
    pub slug: String,
    pub public_url: String,
    pub error: String,
}

/// Normalizes a user-typed subdomain handle (strips `.earshot.tv`, lowercases, trims).
pub fn normalize_slug(raw: &str) -> String {
    let mut s = raw.trim().to_ascii_lowercase();
    if let Some(stripped) = s.strip_prefix("https://") {
        s = stripped.to_string();
    } else if let Some(stripped) = s.strip_prefix("http://") {
        s = stripped.to_string();
    }
    if let Some((host, _)) = s.split_once('/') {
        s = host.to_string();
    }
    if let Some(stripped) = s.strip_suffix(&format!(".{DEFAULT_RELAY_DOMAIN}")) {
        s = stripped.to_string();
    }
    s.trim().to_string()
}

/// Validates a subdomain slug locally using the exact same rules as `relay/worker.js`.
pub fn validate_slug(raw: &str) -> Result<String, String> {
    let slug = normalize_slug(raw);
    if slug.is_empty() {
        return Err("Subdomain cannot be empty.".into());
    }
    if slug.len() < 3 || slug.len() > 40 {
        return Err("Subdomain must be 3 to 40 characters.".into());
    }
    let bytes = slug.as_bytes();
    if !bytes[0].is_ascii_alphanumeric() || !bytes[bytes.len() - 1].is_ascii_alphanumeric() {
        return Err("Subdomain must start and end with a letter or number.".into());
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        || slug.contains("--")
    {
        return Err("Use lowercase letters, numbers, and single hyphens only.".into());
    }
    if RESERVED_SLUGS.contains(&slug.as_str()) {
        return Err(format!("\"{slug}\" is reserved."));
    }
    Ok(slug)
}

pub fn relay_base_url() -> String {
    std::env::var("EARSHOT_RELAY_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_RELAY_BASE_URL.to_string())
}

pub fn tunnel_public_origin(slug: &str) -> String {
    let clean = normalize_slug(slug);
    if clean.is_empty() {
        String::new()
    } else {
        format!("https://{clean}.{DEFAULT_RELAY_DOMAIN}")
    }
}

#[cfg(target_arch = "wasm32")]
pub fn claim_tunnel(
    _relay_base: &str,
    _desired_slug: &str,
    _existing_secret: &str,
) -> Result<ClaimedTunnel, String> {
    Err("Remote MCP tunnel is only available in the native macOS app.".into())
}

#[cfg(target_arch = "wasm32")]
pub fn release_tunnel(_relay_base: &str, _slug: &str, _secret: &str) -> Result<(), String> {
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
pub use native::{claim_tunnel, release_tunnel, test_endpoint, TunnelHandle};

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use crate::mcp_remote::{
        dispatch_tunnel_request, random_bytes, TunnelDispatchRequest, TunnelServerHandle,
    };
    use base64::Engine;
    use rustls::pki_types::ServerName;
    use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
    use serde_json::{json, Value};
    use std::io::{self, Read, Write};
    use std::net::{TcpStream, ToSocketAddrs};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    const PING_INTERVAL: Duration = Duration::from_secs(20);
    const PONG_TIMEOUT: Duration = Duration::from_secs(8);
    const MAX_WS_PAYLOAD: usize = 8 * 1024 * 1024;

    struct ParsedUrl {
        tls: bool,
        host: String,
        port: u16,
        path: String,
    }

    fn parse_url(raw: &str) -> Result<ParsedUrl, String> {
        let (tls, rest) = if let Some(r) = raw.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = raw.strip_prefix("wss://") {
            (true, r)
        } else if let Some(r) = raw.strip_prefix("http://") {
            (false, r)
        } else if let Some(r) = raw.strip_prefix("ws://") {
            (false, r)
        } else {
            return Err(format!("Unsupported URL scheme: {raw}"));
        };
        let (authority, path) = match rest.find('/') {
            Some(idx) => (&rest[..idx], rest[idx..].to_string()),
            None => (rest, "/".to_string()),
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => {
                let port = p
                    .parse::<u16>()
                    .map_err(|_| format!("Invalid port in URL: {raw}"))?;
                (h.to_string(), port)
            }
            _ => (authority.to_string(), if tls { 443 } else { 80 }),
        };
        if host.is_empty() {
            return Err(format!("Missing host in URL: {raw}"));
        }
        Ok(ParsedUrl {
            tls,
            host,
            port,
            path,
        })
    }

    fn build_tls_config() -> Result<Arc<ClientConfig>, String> {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let cfg = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| format!("TLS protocol config error: {e}"))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(Arc::new(cfg))
    }

    enum TransportStream {
        Plain(TcpStream),
        Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
    }

    impl TransportStream {
        fn connect(host: &str, port: u16, tls: bool, timeout: Duration) -> Result<Self, String> {
            let addrs: Vec<_> = (host, port)
                .to_socket_addrs()
                .map_err(|e| format!("DNS lookup failed for {host}: {e}"))?
                .collect();
            if addrs.is_empty() {
                return Err(format!("No addresses resolved for {host}"));
            }
            let mut last_err = String::new();
            let mut tcp = None;
            for addr in addrs {
                match TcpStream::connect_timeout(&addr, timeout) {
                    Ok(s) => {
                        tcp = Some(s);
                        break;
                    }
                    Err(e) => last_err = e.to_string(),
                }
            }
            let tcp =
                tcp.ok_or_else(|| format!("Connection to {host}:{port} failed: {last_err}"))?;
            let _ = tcp.set_nodelay(true);
            let _ = tcp.set_read_timeout(Some(timeout));
            let _ = tcp.set_write_timeout(Some(timeout));

            if !tls {
                return Ok(Self::Plain(tcp));
            }
            let cfg = build_tls_config()?;
            let server_name = ServerName::try_from(host.to_string())
                .map_err(|_| format!("Invalid TLS hostname: {host}"))?;
            let conn = ClientConnection::new(cfg, server_name)
                .map_err(|e| format!("TLS setup failed: {e}"))?;
            Ok(Self::Tls(Box::new(StreamOwned::new(conn, tcp))))
        }

        fn set_read_timeout(&self, dur: Option<Duration>) {
            match self {
                Self::Plain(s) => {
                    let _ = s.set_read_timeout(dur);
                }
                Self::Tls(s) => {
                    let _ = s.get_ref().set_read_timeout(dur);
                }
            }
        }
    }

    impl Read for TransportStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            match self {
                Self::Plain(s) => s.read(buf),
                Self::Tls(s) => s.read(buf),
            }
        }
    }

    impl Write for TransportStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            match self {
                Self::Plain(s) => s.write(buf),
                Self::Tls(s) => s.write(buf),
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            match self {
                Self::Plain(s) => s.flush(),
                Self::Tls(s) => s.flush(),
            }
        }
    }

    struct PrefixedStream {
        prefix: Vec<u8>,
        pos: usize,
        inner: TransportStream,
    }

    impl Read for PrefixedStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.pos < self.prefix.len() {
                let avail = self.prefix.len() - self.pos;
                let n = avail.min(buf.len());
                buf[..n].copy_from_slice(&self.prefix[self.pos..self.pos + n]);
                self.pos += n;
                return Ok(n);
            }
            self.inner.read(buf)
        }
    }

    impl Write for PrefixedStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.inner.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.inner.flush()
        }
    }

    pub fn test_endpoint(origin: &str) -> Result<(), String> {
        let (status, metadata) = http_json_request(
            "GET",
            &format!("{origin}/.well-known/oauth-protected-resource"),
            &[],
            None,
        )?;
        if status == 200 && metadata["resource"] == format!("{origin}/mcp") {
            Ok(())
        } else {
            Err(format!(
                "Could not verify the Earshot endpoint (HTTP {status})."
            ))
        }
    }

    fn http_json_request(
        method: &str,
        url: &str,
        extra_headers: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<(u16, Value), String> {
        let parsed = parse_url(url)?;
        let mut stream = TransportStream::connect(
            &parsed.host,
            parsed.port,
            parsed.tls,
            Duration::from_secs(12),
        )?;
        let body_bytes = match body {
            Some(v) => serde_json::to_vec(v).map_err(|e| e.to_string())?,
            None => Vec::new(),
        };
        let host_hdr = if (parsed.tls && parsed.port == 443) || (!parsed.tls && parsed.port == 80) {
            parsed.host.clone()
        } else {
            format!("{}:{}", parsed.host, parsed.port)
        };
        let mut req = format!(
            "{method} {} HTTP/1.1\r\nHost: {host_hdr}\r\nUser-Agent: NN-Earshot/1.0\r\nAccept: application/json\r\nConnection: close\r\n",
            parsed.path
        );
        if body.is_some() {
            req.push_str("Content-Type: application/json\r\n");
            req.push_str(&format!("Content-Length: {}\r\n", body_bytes.len()));
        }
        for (k, v) in extra_headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        stream
            .write_all(req.as_bytes())
            .map_err(|e| format!("Failed sending relay request: {e}"))?;
        if !body_bytes.is_empty() {
            stream
                .write_all(&body_bytes)
                .map_err(|e| format!("Failed sending relay body: {e}"))?;
        }
        stream.flush().map_err(|e| format!("Flush failed: {e}"))?;

        let mut raw = Vec::new();
        let mut tmp = [0u8; 4096];
        loop {
            match stream.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => {
                    raw.extend_from_slice(&tmp[..n]);
                    if raw.len() > 2 * 1024 * 1024 {
                        break;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(format!("Failed reading relay response: {e}")),
            }
        }

        let Some(sep) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
            return Err("Malformed HTTP response from Earshot relay".into());
        };
        let head = String::from_utf8_lossy(&raw[..sep]);
        let status = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);

        let is_chunked = head.lines().any(|l| {
            l.to_ascii_lowercase().starts_with("transfer-encoding:")
                && l.to_ascii_lowercase().contains("chunked")
        });
        let body_slice = &raw[sep + 4..];
        let decoded = if is_chunked {
            decode_chunked(body_slice)
        } else {
            body_slice.to_vec()
        };
        let val = serde_json::from_slice::<Value>(&decoded)
            .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&decoded).to_string() }));
        Ok((status, val))
    }

    fn decode_chunked(mut data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        while let Some(pos) = data.windows(2).position(|w| w == b"\r\n") {
            let size_str = String::from_utf8_lossy(&data[..pos]);
            let hex = size_str.split(';').next().unwrap_or("").trim();
            let Ok(len) = usize::from_str_radix(hex, 16) else {
                break;
            };
            data = &data[pos + 2..];
            if len == 0 || data.len() < len {
                break;
            }
            out.extend_from_slice(&data[..len]);
            data = &data[len..];
            if data.starts_with(b"\r\n") {
                data = &data[2..];
            }
        }
        out
    }

    /// Claims a `<slug>.earshot.tv` subdomain (or auto-generates one when `desired_slug` is empty).
    pub fn claim_tunnel(
        relay_base: &str,
        desired_slug: &str,
        existing_secret: &str,
    ) -> Result<ClaimedTunnel, String> {
        let base = relay_base.trim().trim_end_matches('/');
        let slug = normalize_slug(desired_slug);
        if !slug.is_empty() {
            validate_slug(&slug)?;
        }
        let url = format!("{base}/api/tunnels/claim");
        let payload = json!({
            "slug": slug,
            "secret": existing_secret,
        });
        let (status, val) = http_json_request("POST", &url, &[], Some(&payload))?;
        if status == 200 || status == 201 {
            let claimed_slug = val["slug"].as_str().unwrap_or_default().to_string();
            let public_url = val["url"].as_str().unwrap_or_default().to_string();
            let mcp_url = val["mcp_url"].as_str().unwrap_or_default().to_string();
            let secret = val["tunnel_secret"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            if claimed_slug.is_empty() || secret.is_empty() {
                return Err("Relay returned an incomplete tunnel claim response.".into());
            }
            Ok(ClaimedTunnel {
                slug: claimed_slug,
                url: public_url,
                mcp_url,
                tunnel_secret: secret,
            })
        } else {
            let msg = val["message"]
                .as_str()
                .or_else(|| val["error"].as_str())
                .unwrap_or("Could not claim Earshot tunnel subdomain.");
            Err(msg.to_string())
        }
    }

    /// Releases a previously claimed `<slug>.earshot.tv` subdomain using its secret.
    pub fn release_tunnel(relay_base: &str, slug: &str, secret: &str) -> Result<(), String> {
        let clean = normalize_slug(slug);
        if clean.is_empty() || secret.trim().is_empty() {
            return Ok(());
        }
        let base = relay_base.trim().trim_end_matches('/');
        let url = format!("{base}/api/tunnels/{clean}");
        let auth = format!("Bearer {}", secret.trim());
        let (status, _) = http_json_request("DELETE", &url, &[("Authorization", &auth)], None)?;
        if (200..300).contains(&status) || status == 404 {
            Ok(())
        } else {
            Err(format!(
                "Failed releasing subdomain {clean} (HTTP {status})"
            ))
        }
    }

    // ---- Minimal RFC 6455 client WebSocket over TransportStream ----

    fn ws_connect(ws_url: &str, tunnel_secret: &str) -> Result<PrefixedStream, String> {
        let parsed = parse_url(ws_url)?;
        let mut stream = TransportStream::connect(
            &parsed.host,
            parsed.port,
            parsed.tls,
            Duration::from_secs(12),
        )?;
        let key = base64::engine::general_purpose::STANDARD.encode(random_bytes(16));
        let host_hdr = if (parsed.tls && parsed.port == 443) || (!parsed.tls && parsed.port == 80) {
            parsed.host.clone()
        } else {
            format!("{}:{}", parsed.host, parsed.port)
        };
        let req = format!(
            "GET {} HTTP/1.1\r\n\
             Host: {host_hdr}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: {key}\r\n\
             Sec-WebSocket-Version: 13\r\n\
             X-Earshot-Tunnel-Secret: {tunnel_secret}\r\n\
             User-Agent: NN-Earshot/1.0\r\n\r\n",
            parsed.path
        );
        stream
            .write_all(req.as_bytes())
            .map_err(|e| format!("WebSocket handshake write failed: {e}"))?;
        stream
            .flush()
            .map_err(|e| format!("WebSocket handshake flush failed: {e}"))?;

        let mut buf = Vec::with_capacity(1024);
        let mut tmp = [0u8; 1024];
        let sep = loop {
            let n = stream
                .read(&mut tmp)
                .map_err(|e| format!("WebSocket handshake read failed: {e}"))?;
            if n == 0 {
                return Err("Relay closed connection during WebSocket handshake".into());
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
            if buf.len() > 16 * 1024 {
                return Err("WebSocket handshake header too large".into());
            }
        };

        let head = String::from_utf8_lossy(&buf[..sep]);
        let status_line = head.lines().next().unwrap_or("");
        if !status_line.contains(" 101 ") {
            let status = status_line.split_whitespace().nth(1).unwrap_or("0");
            return Err(format!("Tunnel upgrade rejected (HTTP {status})"));
        }

        let leftover = buf[sep + 4..].to_vec();
        stream.set_read_timeout(Some(Duration::from_millis(400)));
        Ok(PrefixedStream {
            prefix: leftover,
            pos: 0,
            inner: stream,
        })
    }

    fn ws_write_frame(stream: &mut PrefixedStream, opcode: u8, payload: &[u8]) -> io::Result<()> {
        let mut header = Vec::with_capacity(14);
        header.push(0x80 | (opcode & 0x0f)); // FIN=1
        let len = payload.len();
        if len < 126 {
            header.push(0x80 | (len as u8)); // MASK=1
        } else if len <= 0xffff {
            header.push(0x80 | 126);
            header.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            header.push(0x80 | 127);
            header.extend_from_slice(&(len as u64).to_be_bytes());
        }
        let mask_vec = random_bytes(4);
        let mask = [mask_vec[0], mask_vec[1], mask_vec[2], mask_vec[3]];
        header.extend_from_slice(&mask);

        stream.write_all(&header)?;
        if !payload.is_empty() {
            let mut masked = payload.to_vec();
            for (i, b) in masked.iter_mut().enumerate() {
                *b ^= mask[i & 3];
            }
            stream.write_all(&masked)?;
        }
        stream.flush()
    }

    enum WsReadResult {
        Frame { opcode: u8, payload: Vec<u8> },
        Timeout,
        Closed,
    }

    fn read_exact_or_timeout(
        stream: &mut PrefixedStream,
        buf: &mut [u8],
        allow_initial_timeout: bool,
    ) -> Result<bool, io::Error> {
        let mut filled = 0;
        while filled < buf.len() {
            match stream.read(&mut buf[filled..]) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "WebSocket EOF",
                    ));
                }
                Ok(n) => filled += n,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    if filled == 0 && allow_initial_timeout {
                        return Ok(false);
                    }
                    // Mid-frame timeout: keep waiting briefly for remainder
                }
                Err(e) => return Err(e),
            }
        }
        Ok(true)
    }

    fn ws_read_message(stream: &mut PrefixedStream) -> Result<WsReadResult, String> {
        let mut assembled: Vec<u8> = Vec::new();
        let mut message_opcode: Option<u8> = None;

        loop {
            let mut hdr = [0u8; 2];
            let got = match read_exact_or_timeout(stream, &mut hdr, message_opcode.is_none()) {
                Ok(true) => true,
                Ok(false) => return Ok(WsReadResult::Timeout),
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                    return Ok(WsReadResult::Closed);
                }
                Err(e) => return Err(format!("WebSocket read error: {e}")),
            };
            if !got {
                return Ok(WsReadResult::Timeout);
            }

            let fin = (hdr[0] & 0x80) != 0;
            let opcode = hdr[0] & 0x0f;
            let masked = (hdr[1] & 0x80) != 0;
            let mut len = (hdr[1] & 0x7f) as usize;
            if len == 126 {
                let mut ext = [0u8; 2];
                read_exact_or_timeout(stream, &mut ext, false)
                    .map_err(|e| format!("WebSocket ext16 error: {e}"))?;
                len = u16::from_be_bytes(ext) as usize;
            } else if len == 127 {
                let mut ext = [0u8; 8];
                read_exact_or_timeout(stream, &mut ext, false)
                    .map_err(|e| format!("WebSocket ext64 error: {e}"))?;
                len = u64::from_be_bytes(ext) as usize;
            }
            if len > MAX_WS_PAYLOAD || assembled.len().saturating_add(len) > MAX_WS_PAYLOAD {
                return Err("WebSocket payload exceeded safety limit".into());
            }
            let mask = if masked {
                let mut m = [0u8; 4];
                read_exact_or_timeout(stream, &mut m, false)
                    .map_err(|e| format!("WebSocket mask read error: {e}"))?;
                Some(m)
            } else {
                None
            };
            let mut payload = vec![0u8; len];
            if len > 0 {
                read_exact_or_timeout(stream, &mut payload, false)
                    .map_err(|e| format!("WebSocket payload read error: {e}"))?;
            }
            if let Some(m) = mask {
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= m[i & 3];
                }
            }

            // Control frames may be interleaved inside fragmented messages
            if opcode >= 0x8 {
                if opcode == 0x8 {
                    let _ = ws_write_frame(stream, 0x8, &[]);
                    return Ok(WsReadResult::Closed);
                }
                if opcode == 0x9 {
                    let _ = ws_write_frame(stream, 0xA, &payload);
                    continue;
                }
                if opcode == 0xA {
                    continue;
                }
            }

            if opcode != 0 {
                message_opcode = Some(opcode);
            }
            assembled.extend_from_slice(&payload);
            if fin {
                return Ok(WsReadResult::Frame {
                    opcode: message_opcode.unwrap_or(1),
                    payload: assembled,
                });
            }
        }
    }

    fn ws_url_for_slug(relay_base: &str, slug: &str) -> Result<String, String> {
        let parsed = parse_url(relay_base)?;
        let scheme = if parsed.tls { "wss" } else { "ws" };
        // If relay_base is a localhost/IP test harness, connect directly with path query;
        // otherwise connect to `<slug>.<relay_host>/_earshot/tunnel`.
        let is_local = parsed.host == "127.0.0.1" || parsed.host == "localhost";
        let host = if is_local {
            parsed.host
        } else {
            format!("{slug}.{}", parsed.host)
        };
        let port_part = if (parsed.tls && parsed.port == 443) || (!parsed.tls && parsed.port == 80)
        {
            String::new()
        } else {
            format!(":{}", parsed.port)
        };
        Ok(format!("{scheme}://{host}{port_part}/_earshot/tunnel"))
    }

    pub struct TunnelHandle {
        pub slug: String,
        pub secret: String,
        pub relay_base: String,
        stop: Arc<AtomicBool>,
        status: Arc<Mutex<TunnelRuntimeStatus>>,
        join: Option<JoinHandle<()>>,
    }

    impl TunnelHandle {
        pub fn start(
            relay_base: String,
            slug: String,
            secret: String,
            mcp_server: TunnelServerHandle,
        ) -> Self {
            let public_url = tunnel_public_origin(&slug);
            let status = Arc::new(Mutex::new(TunnelRuntimeStatus {
                state: "connecting".into(),
                slug: slug.clone(),
                public_url,
                error: String::new(),
            }));
            let stop = Arc::new(AtomicBool::new(false));
            let stop_bg = Arc::clone(&stop);
            let status_bg = Arc::clone(&status);
            let relay_bg = relay_base.clone();
            let slug_bg = slug.clone();
            let secret_bg = secret.clone();

            let join = std::thread::Builder::new()
                .name(format!("earshot-tunnel-{slug}"))
                .spawn(move || {
                    run_tunnel_loop(relay_bg, slug_bg, secret_bg, mcp_server, stop_bg, status_bg);
                })
                .ok();

            Self {
                slug,
                secret,
                relay_base,
                stop,
                status,
                join,
            }
        }

        pub fn status(&self) -> TunnelRuntimeStatus {
            self.status.lock().map(|g| g.clone()).unwrap_or_default()
        }

        pub fn stop(mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
        }

        pub fn stop_nonblocking(mut self) {
            self.stop.store(true, Ordering::Relaxed);
            let _ = self.join.take();
        }
    }

    impl Drop for TunnelHandle {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    fn set_status(status: &Arc<Mutex<TunnelRuntimeStatus>>, state: &str, error: impl Into<String>) {
        let err = error.into();
        let mut changed = false;
        if let Ok(mut g) = status.lock() {
            if g.state != state || g.error != err {
                g.state = state.into();
                g.error = err;
                changed = true;
            }
        }
        if changed {
            crate::mcp_remote::notify_status_changed();
        }
    }

    fn wall_clock_secs() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }

    fn sleep_interruptible(dur: Duration, stop: &AtomicBool) {
        let deadline = Instant::now() + dur;
        while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn run_tunnel_loop(
        relay_base: String,
        slug: String,
        secret: String,
        mcp_server: TunnelServerHandle,
        stop: Arc<AtomicBool>,
        status: Arc<Mutex<TunnelRuntimeStatus>>,
    ) {
        let mut backoff_secs = 1u64;
        while !stop.load(Ordering::Relaxed) {
            let ws_url = match ws_url_for_slug(&relay_base, &slug) {
                Ok(u) => u,
                Err(e) => {
                    set_status(&status, "error", e);
                    return;
                }
            };

            let mut ws = match ws_connect(&ws_url, &secret) {
                Ok(s) => {
                    backoff_secs = 1;
                    set_status(&status, "connected", "");
                    s
                }
                Err(e) => {
                    let permanent = e.contains("HTTP 401") || e.contains("HTTP 404");
                    set_status(&status, if permanent { "error" } else { "reconnecting" }, e);
                    if permanent {
                        sleep_interruptible(Duration::from_secs(15), &stop);
                    } else {
                        sleep_interruptible(Duration::from_secs(backoff_secs), &stop);
                        backoff_secs = (backoff_secs * 2).min(15);
                    }
                    continue;
                }
            };

            let mut last_ping = Instant::now();
            let mut awaiting_pong_since: Option<Instant> = None;
            let mut last_wall = wall_clock_secs();
            while !stop.load(Ordering::Relaxed) {
                let now_wall = wall_clock_secs();
                let slept_or_jumped = (now_wall - last_wall).abs() > 25;
                last_wall = now_wall;

                if let Some(sent_at) = awaiting_pong_since {
                    if sent_at.elapsed() >= PONG_TIMEOUT {
                        set_status(
                            &status,
                            "reconnecting",
                            "Tunnel heartbeat timed out, reconnecting…",
                        );
                        break;
                    }
                } else if slept_or_jumped || last_ping.elapsed() >= PING_INTERVAL {
                    if ws_write_frame(&mut ws, 0x1, br#"{"type":"ping"}"#).is_err() {
                        set_status(&status, "reconnecting", "Keepalive failed, reconnecting…");
                        break;
                    }
                    let now_inst = Instant::now();
                    last_ping = now_inst;
                    awaiting_pong_since = Some(now_inst);
                }

                match ws_read_message(&mut ws) {
                    Ok(WsReadResult::Timeout) => continue,
                    Ok(WsReadResult::Closed) => {
                        if !stop.load(Ordering::Relaxed) {
                            set_status(
                                &status,
                                "reconnecting",
                                "Relay disconnected, reconnecting…",
                            );
                        }
                        break;
                    }
                    Err(e) => {
                        if !stop.load(Ordering::Relaxed) {
                            set_status(&status, "reconnecting", e);
                        }
                        break;
                    }
                    Ok(WsReadResult::Frame { opcode: 1, payload }) => {
                        let Ok(val) = serde_json::from_slice::<Value>(&payload) else {
                            continue;
                        };
                        awaiting_pong_since = None;
                        let kind = val["type"].as_str().unwrap_or("");
                        if kind == "ready" || kind == "pong" {
                            set_status(&status, "connected", "");
                            last_ping = Instant::now();
                            continue;
                        }
                        if kind == "req" {
                            let id = val["id"].as_str().unwrap_or("").to_string();
                            let method = val["method"].as_str().unwrap_or("GET").to_string();
                            let path = val["path"].as_str().unwrap_or("/").to_string();
                            let headers = val["headers"]
                                .as_array()
                                .map(|arr| {
                                    arr.iter()
                                        .filter_map(|p| {
                                            let a = p.as_array()?;
                                            Some((
                                                a.first()?.as_str()?.to_string(),
                                                a.get(1)?.as_str()?.to_string(),
                                            ))
                                        })
                                        .collect::<Vec<_>>()
                                })
                                .unwrap_or_default();
                            let body = val["body_b64"]
                                .as_str()
                                .and_then(|b| {
                                    base64::engine::general_purpose::STANDARD.decode(b).ok()
                                })
                                .unwrap_or_default();

                            let resp = dispatch_tunnel_request(
                                &mcp_server,
                                TunnelDispatchRequest {
                                    method,
                                    path,
                                    headers,
                                    body,
                                },
                            );
                            let reply = json!({
                                "type": "res",
                                "id": id,
                                "status": resp.status,
                                "headers": resp.headers,
                                "body_b64": base64::engine::general_purpose::STANDARD.encode(&resp.body),
                                "sse": resp.sse,
                            });
                            if let Ok(bytes) = serde_json::to_vec(&reply) {
                                if ws_write_frame(&mut ws, 0x1, &bytes).is_err() {
                                    set_status(
                                        &status,
                                        "reconnecting",
                                        "Failed sending response over tunnel",
                                    );
                                    break;
                                }
                            }
                            last_ping = Instant::now();
                        }
                    }
                    Ok(WsReadResult::Frame { .. }) => {}
                }
            }

            if stop.load(Ordering::Relaxed) {
                let _ = ws_write_frame(&mut ws, 0x8, &[]);
                break;
            }
            sleep_interruptible(Duration::from_secs(backoff_secs), &stop);
            backoff_secs = (backoff_secs * 2).min(15);
        }

        set_status(&status, "stopped", "");
    }
}
