//! Streamable HTTP MCP transport + OAuth 2.1 (PKCE S256, RFC 7591 Dynamic Client Registration,
//! RFC 9728 Protected Resource Metadata, RFC 8414 Authorization Server Metadata) for cloud agents
//! such as Claude Duet / Claude.ai behind a Cloudflare Tunnel or HTTPS reverse proxy.

use serde::{Deserialize, Serialize};
use std::path::Path;

pub const DEFAULT_REMOTE_MCP_PORT: u16 = 8787;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorizedClient {
    pub id: String,
    pub name: String,
    pub claude_web: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteMcpStatus {
    pub clients: Vec<AuthorizedClient>,
    pub running: bool,
    pub bind_addr: String,
    pub error: String,
    pub connected_clients: usize,
    pub tunnel_state: String,
    pub tunnel_url: String,
}

/// Normalizes a user-supplied public origin URL (`https://earshot-mcp.example.com`), stripping any
/// trailing `/mcp` suffix and trailing slashes.
pub fn normalize_public_origin(raw: &str) -> String {
    let mut s = raw.trim().trim_end_matches('/').to_string();
    if let Some(stripped) = s.strip_suffix("/mcp") {
        s = stripped.trim_end_matches('/').to_string();
    }
    s
}

/// Returns the full Streamable HTTP MCP endpoint URL (`<origin>/mcp`) for a public origin.
pub fn mcp_endpoint_url(public_origin: &str) -> String {
    let norm = normalize_public_origin(public_origin);
    if norm.is_empty() {
        String::new()
    } else {
        format!("{norm}/mcp")
    }
}

/// Generates a human-friendly cryptographically random OAuth approval code (`EARSHOT-XXXX-XXXX-XXXX`).
pub fn generate_access_code() -> String {
    const ALPHABET: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
    let bytes = random_bytes(12);
    let mut chars = String::with_capacity(12);
    for b in bytes {
        chars.push(ALPHABET[(b as usize) % ALPHABET.len()] as char);
    }
    format!(
        "EARSHOT-{}-{}-{}",
        &chars[0..4],
        &chars[4..8],
        &chars[8..12]
    )
}

/// RFC 6234 pure-Rust SHA-256 digest.
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 64];
    for chunk in msg.as_chunks::<64>().0 {
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub fn sha256_hex(data: &[u8]) -> String {
    let d = sha256_bytes(data);
    let mut s = String::with_capacity(64);
    for b in d {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Computes PKCE `S256` code challenge (`BASE64URL_NO_PAD(SHA256(verifier))`).
pub fn pkce_s256_challenge(verifier: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha256_bytes(verifier.as_bytes()))
}

pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub(crate) fn random_bytes(len: usize) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::io::Read;
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            let mut buf = vec![0u8; len];
            if f.read_exact(&mut buf).is_ok() {
                return buf;
            }
        }
    }
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        #[cfg(not(target_arch = "wasm32"))]
        let id = uuid::Uuid::new_v4();
        #[cfg(target_arch = "wasm32")]
        let id = uuid::Uuid::nil();
        out.extend_from_slice(id.as_bytes());
    }
    out.truncate(len);
    out
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
pub fn sync_app_server(
    data_dir: Option<&Path>,
    enabled: bool,
    port: u16,
    public_url: &str,
    access_code: &str,
    tunnel_slug: &str,
    tunnel_secret: &str,
    use_custom_url: bool,
) {
    native::sync_app_server(
        data_dir,
        enabled,
        port,
        public_url,
        access_code,
        tunnel_slug,
        tunnel_secret,
        use_custom_url,
    );
}

#[cfg(target_arch = "wasm32")]
#[allow(clippy::too_many_arguments)]
pub fn sync_app_server(
    _data_dir: Option<&Path>,
    _enabled: bool,
    _port: u16,
    _public_url: &str,
    _access_code: &str,
    _tunnel_slug: &str,
    _tunnel_secret: &str,
    _use_custom_url: bool,
) {
}

#[cfg(not(target_arch = "wasm32"))]
pub fn current_app_server_status(data_dir: Option<&Path>) -> RemoteMcpStatus {
    native::current_app_server_status(data_dir)
}

#[cfg(target_arch = "wasm32")]
pub fn current_app_server_status(_data_dir: Option<&Path>) -> RemoteMcpStatus {
    RemoteMcpStatus::default()
}

#[cfg(not(target_arch = "wasm32"))]
pub fn revoke_all_tokens(data_dir: Option<&Path>) {
    native::revoke_all_tokens(data_dir);
}

#[cfg(target_arch = "wasm32")]
pub fn revoke_all_tokens(_data_dir: Option<&Path>) {}

#[cfg(not(target_arch = "wasm32"))]
pub fn set_status_notifier(cb: std::sync::Arc<dyn Fn() + Send + Sync>) {
    native::set_status_notifier(cb);
}

#[cfg(target_arch = "wasm32")]
pub fn set_status_notifier(_cb: std::sync::Arc<dyn Fn() + Send + Sync>) {}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn notify_status_changed() {
    native::notify_status_changed();
}

#[cfg(not(target_arch = "wasm32"))]
pub use native::{
    disconnect_client, dispatch_tunnel_request, run_http_server_blocking, RemoteMcpServerHandle,
    TunnelDispatchRequest, TunnelDispatchResponse, TunnelServerHandle,
};

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use crate::mcp_core::handle_json_value;
    use crate::notes_index::NotesLibrary;
    use crate::voice_actions::ActionLibrary;
    use base64::Engine;
    use percent_encoding::percent_decode_str;
    use serde_json::{json, Value};
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    const MAX_HEADER_BYTES: usize = 32 * 1024;
    const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
    const ACCESS_TOKEN_TTL_SECS: i64 = 30 * 86_400; // 30 days
    const REFRESH_TOKEN_TTL_SECS: i64 = 180 * 86_400; // 180 days
    const AUTH_CODE_TTL_SECS: i64 = 300; // 5 minutes

    #[derive(Clone, Debug, Serialize, Deserialize)]
    struct RegisteredClient {
        client_id: String,
        client_name: String,
        redirect_uris: Vec<String>,
        token_endpoint_auth_method: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_secret_sha256: Option<String>,
        created_at: i64,
    }

    #[derive(Clone, Debug, Serialize, Deserialize)]
    struct IssuedToken {
        access_token_sha256: String,
        refresh_token_sha256: String,
        client_id: String,
        client_name: String,
        scope: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resource: Option<String>,
        issued_at: i64,
        expires_at: i64,
        refresh_expires_at: i64,
    }

    #[derive(Clone, Debug)]
    struct PendingAuthCode {
        client_id: String,
        client_name: String,
        redirect_uri: String,
        code_challenge: String,
        scope: String,
        resource: Option<String>,
        expires_at: i64,
    }

    #[derive(Clone, Debug, Default, Serialize, Deserialize)]
    struct OAuthDiskState {
        #[serde(default)]
        clients: HashMap<String, RegisteredClient>,
        #[serde(default)]
        tokens: Vec<IssuedToken>,
    }

    impl OAuthDiskState {
        fn active_clients(&self, now: i64) -> Vec<AuthorizedClient> {
            // Client names are supplied by the connecting app. Only the Claude
            // callback can identify a Claude Web grant, never the display name.
            let mut clients = Vec::<AuthorizedClient>::new();
            for token in self.tokens.iter().filter(|t| t.refresh_expires_at > now) {
                if clients.iter().any(|c| c.id == token.client_id) {
                    continue;
                }
                let claude_web = self.clients.get(&token.client_id).is_some_and(|c| {
                    c.redirect_uris.len() == 1
                        && c.redirect_uris[0] == "https://claude.ai/api/mcp/auth_callback"
                });
                clients.push(AuthorizedClient {
                    id: token.client_id.clone(),
                    name: token
                        .client_name
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(48)
                        .collect(),
                    claude_web,
                });
            }
            clients
        }
    }

    struct ServerState {
        data_dir: PathBuf,
        public_origin: String,
        access_code: String,
        oauth: OAuthDiskState,
        codes: HashMap<String, PendingAuthCode>,
    }

    impl ServerState {
        fn oauth_path(&self) -> PathBuf {
            self.data_dir.join("remote_mcp_oauth.json")
        }

        fn load(data_dir: PathBuf, public_origin: String, access_code: String) -> Self {
            let oauth = std::fs::read(data_dir.join("remote_mcp_oauth.json"))
                .ok()
                .and_then(|b| serde_json::from_slice::<OAuthDiskState>(&b).ok())
                .unwrap_or_default();
            Self {
                data_dir,
                public_origin: normalize_public_origin(&public_origin),
                access_code,
                oauth,
                codes: HashMap::new(),
            }
        }

        fn persist_grants(&self) -> std::io::Result<()> {
            let path = self.oauth_path();
            std::fs::create_dir_all(&self.data_dir)?;
            let tmp = path.with_extension("json.tmp");
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&tmp)?;
            file.write_all(&serde_json::to_vec_pretty(&self.oauth)?)?;
            std::fs::rename(tmp, path)
        }

        fn save_oauth(&self) {
            let _ = self.persist_grants();
            notify_status_changed();
        }

        fn prune_expired(&mut self, now: i64) {
            self.codes.retain(|_, c| c.expires_at > now);
            let before = self.oauth.tokens.len();
            self.oauth.tokens.retain(|t| t.refresh_expires_at > now);
            if self.oauth.tokens.len() != before {
                self.save_oauth();
            }
        }

        fn disconnect_client(&mut self, id: &str) -> Result<(), String> {
            if !self.oauth.tokens.iter().any(|t| t.client_id == id) {
                return Err("This client is no longer connected.".into());
            }
            self.oauth.tokens.retain(|t| t.client_id != id);
            self.codes.retain(|_, c| c.client_id != id);
            let result = self.persist_grants();
            notify_status_changed();
            result.map_err(|e| {
                format!("Access stopped for this session, but the change could not be saved: {e}")
            })
        }

        fn active_token_count(&self, now: i64) -> usize {
            self.oauth
                .tokens
                .iter()
                .filter(|t| t.refresh_expires_at > now)
                .count()
        }
    }

    #[cfg(test)]
    #[test]
    fn cloud_clients_are_grouped_and_disconnected_individually() {
        let dir = crate::tests::temp_dir("cloud-grants");
        let mut state = ServerState::load(dir.clone(), String::new(), String::new());
        let now = now_unix();
        for (id, redirect) in [
            ("web", "https://claude.ai/api/mcp/auth_callback"),
            ("another", "https://example.org/return"),
        ] {
            state.oauth.clients.insert(
                id.into(),
                RegisteredClient {
                    client_id: id.into(),
                    client_name: "Claude Web".into(),
                    redirect_uris: vec![redirect.into()],
                    token_endpoint_auth_method: "none".into(),
                    client_secret_sha256: None,
                    created_at: now,
                },
            );
            for lifetime in [10, 20] {
                state.oauth.tokens.push(IssuedToken {
                    access_token_sha256: String::new(),
                    refresh_token_sha256: String::new(),
                    client_id: id.into(),
                    client_name: "Claude Web".into(),
                    scope: "mcp:read".into(),
                    resource: None,
                    issued_at: now,
                    expires_at: now + lifetime,
                    refresh_expires_at: now + lifetime,
                });
            }
        }
        let clients = state.oauth.active_clients(now);
        assert_eq!(clients.len(), 2);
        assert!(clients[0].claude_web);
        assert!(!clients[1].claude_web);
        assert!(state.oauth.active_clients(now + 21).is_empty());
        assert!(state.disconnect_client("missing").is_err());
        state.disconnect_client("web").unwrap();
        let after = ServerState::load(dir.clone(), String::new(), String::new());
        assert_eq!(after.oauth.tokens.len(), 2);
        assert_eq!(after.oauth.active_clients(now), clients[1..]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    pub struct RemoteMcpServerHandle {
        pub bind_addr: String,
        stop: Arc<AtomicBool>,
        state: Arc<Mutex<ServerState>>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl RemoteMcpServerHandle {
        pub fn start(
            data_dir: PathBuf,
            bind_addr: &str,
            public_url: &str,
            access_code: &str,
        ) -> Result<Self, String> {
            let listener = TcpListener::bind(bind_addr)
                .map_err(|e| format!("Failed to bind {bind_addr}: {e}"))?;
            let actual_addr = listener
                .local_addr()
                .map(|a| a.to_string())
                .unwrap_or_else(|_| bind_addr.to_string());
            listener
                .set_nonblocking(true)
                .map_err(|e| format!("Failed to configure listener: {e}"))?;

            let stop = Arc::new(AtomicBool::new(false));
            let state = Arc::new(Mutex::new(ServerState::load(
                data_dir,
                public_url.to_string(),
                access_code.to_string(),
            )));
            let stop_t = Arc::clone(&stop);
            let state_t = Arc::clone(&state);

            let thread = std::thread::Builder::new()
                .name("earshot.remote-mcp".into())
                .spawn(move || accept_loop(listener, stop_t, state_t))
                .map_err(|e| format!("Failed to spawn server thread: {e}"))?;

            Ok(Self {
                bind_addr: actual_addr,
                stop,
                state,
                thread: Some(thread),
            })
        }

        pub fn update_runtime_config(&self, public_url: &str, access_code: &str) {
            if let Ok(mut g) = self.state.lock() {
                g.public_origin = normalize_public_origin(public_url);
                g.access_code = access_code.to_string();
            }
        }

        pub fn revoke_all(&self) {
            if let Ok(mut g) = self.state.lock() {
                g.codes.clear();
                g.oauth.tokens.clear();
                g.save_oauth();
            }
        }

        pub fn connected_clients(&self) -> usize {
            self.state
                .lock()
                .ok()
                .map(|g| g.active_token_count(now_unix()))
                .unwrap_or(0)
        }

        pub fn tunnel_server_handle(&self) -> TunnelServerHandle {
            TunnelServerHandle(Arc::clone(&self.state))
        }

        pub fn stop(mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(th) = self.thread.take() {
                let _ = th.join();
            }
        }

        pub fn stop_nonblocking(mut self) {
            self.stop.store(true, Ordering::SeqCst);
            let _ = self.thread.take();
        }
    }

    impl Drop for RemoteMcpServerHandle {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
        }
    }

    /// Runs the Streamable HTTP + OAuth 2.1 MCP server in the foreground (used by `earshot-mcp --http`).
    pub fn run_http_server_blocking(
        data_dir: PathBuf,
        bind_addr: &str,
        public_url: &str,
        access_code: &str,
    ) -> Result<(), String> {
        let listener =
            TcpListener::bind(bind_addr).map_err(|e| format!("Failed to bind {bind_addr}: {e}"))?;
        let actual = listener
            .local_addr()
            .map(|a| a.to_string())
            .unwrap_or_else(|_| bind_addr.to_string());
        let origin = if public_url.trim().is_empty() {
            format!("http://{actual}")
        } else {
            normalize_public_origin(public_url)
        };
        let _ = writeln!(
            std::io::stderr(),
            "earshot-mcp Streamable HTTP listening on http://{actual}"
        );
        let _ = writeln!(std::io::stderr(), "MCP endpoint: {origin}/mcp");
        let _ = writeln!(std::io::stderr(), "OAuth Access Code: {access_code}");

        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new(ServerState::load(
            data_dir,
            public_url.to_string(),
            access_code.to_string(),
        )));
        accept_loop(listener, stop, state);
        Ok(())
    }

    #[derive(Clone)]
    pub struct TunnelServerHandle(Arc<Mutex<ServerState>>);

    pub struct TunnelDispatchRequest {
        pub method: String,
        pub path: String,
        pub headers: Vec<(String, String)>,
        pub body: Vec<u8>,
    }

    pub struct TunnelDispatchResponse {
        pub status: u16,
        pub headers: Vec<(String, String)>,
        pub body: Vec<u8>,
        pub sse: bool,
    }

    pub fn dispatch_tunnel_request(
        server: &TunnelServerHandle,
        req: TunnelDispatchRequest,
    ) -> TunnelDispatchResponse {
        let (path, query) = match req.path.split_once('?') {
            Some((p, q)) => (p.to_string(), q.to_string()),
            None => (req.path, String::new()),
        };
        let mut headers = HashMap::new();
        for (k, v) in req.headers {
            headers.insert(k.to_ascii_lowercase(), v);
        }
        let http_req = HttpRequest {
            method: req.method,
            path,
            query,
            headers,
            body: req.body,
        };
        let mut raw = Vec::new();
        let sse_session = dispatch_request(&mut raw, &http_req, &server.0, true);
        if let Some(session_id) = sse_session {
            return TunnelDispatchResponse {
                status: 200,
                headers: vec![
                    ("Content-Type".into(), "text/event-stream".into()),
                    ("Cache-Control".into(), "no-cache".into()),
                    ("Mcp-Session-Id".into(), session_id),
                    ("Access-Control-Allow-Origin".into(), "*".into()),
                ],
                body: Vec::new(),
                sse: true,
            };
        }
        parse_written_http_response(&raw)
    }

    fn parse_written_http_response(raw: &[u8]) -> TunnelDispatchResponse {
        let Some(sep) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
            return TunnelDispatchResponse {
                status: 500,
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: br#"{"error":"internal_error"}"#.to_vec(),
                sse: false,
            };
        };
        let head = String::from_utf8_lossy(&raw[..sep]);
        let mut lines = head.lines();
        let status = lines
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(200);
        let mut headers = Vec::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                let kl = k.trim().to_ascii_lowercase();
                if kl == "content-length" || kl == "connection" {
                    continue;
                }
                headers.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        TunnelDispatchResponse {
            status,
            headers,
            body: raw[sep + 4..].to_vec(),
            sse: false,
        }
    }

    struct AppRemoteManager {
        handle: Option<RemoteMcpServerHandle>,
        tunnel: Option<crate::mcp_tunnel::TunnelHandle>,
        standalone_state: Option<Arc<Mutex<ServerState>>>,
        last_port: u16,
        last_error: String,
    }

    type StatusNotifier = Arc<dyn Fn() + Send + Sync>;

    static APP_REMOTE: OnceLock<Mutex<AppRemoteManager>> = OnceLock::new();
    static STATUS_NOTIFIER: OnceLock<Mutex<Option<StatusNotifier>>> = OnceLock::new();

    pub fn set_status_notifier(cb: StatusNotifier) {
        let cell = STATUS_NOTIFIER.get_or_init(|| Mutex::new(None));
        if let Ok(mut g) = cell.lock() {
            *g = Some(cb);
        }
    }

    pub fn notify_status_changed() {
        let cb = STATUS_NOTIFIER
            .get()
            .and_then(|m| m.lock().ok())
            .and_then(|g| g.clone());
        if let Some(f) = cb {
            f();
        }
    }

    fn app_mgr() -> &'static Mutex<AppRemoteManager> {
        APP_REMOTE.get_or_init(|| {
            Mutex::new(AppRemoteManager {
                handle: None,
                tunnel: None,
                standalone_state: None,
                last_port: 0,
                last_error: String::new(),
            })
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sync_app_server(
        data_dir: Option<&Path>,
        enabled: bool,
        port: u16,
        public_url: &str,
        access_code: &str,
        tunnel_slug: &str,
        tunnel_secret: &str,
        use_custom_url: bool,
    ) {
        if std::env::var_os("EXACT_AGENT").is_some() {
            return;
        }
        let Ok(mut mgr) = app_mgr().lock() else {
            return;
        };
        if !enabled {
            if let Some(t) = mgr.tunnel.take() {
                t.stop_nonblocking();
            }
            if let Some(h) = mgr.handle.take() {
                h.stop_nonblocking();
            }
            mgr.standalone_state = None;
            mgr.last_port = 0;
            mgr.last_error.clear();
            drop(mgr);
            notify_status_changed();
            return;
        }

        let effective_public = if !use_custom_url && !tunnel_slug.trim().is_empty() {
            crate::mcp_tunnel::tunnel_public_origin(tunnel_slug)
        } else {
            normalize_public_origin(public_url)
        };

        let port = if port == 0 {
            DEFAULT_REMOTE_MCP_PORT
        } else {
            port
        };
        let dir = data_dir
            .map(PathBuf::from)
            .unwrap_or_else(NotesLibrary::data_directory);

        let need_start = mgr.handle.is_none() || mgr.last_port != port;
        if !need_start {
            if let Some(ref h) = mgr.handle {
                h.update_runtime_config(&effective_public, access_code);
            }
        } else {
            if let Some(t) = mgr.tunnel.take() {
                t.stop_nonblocking();
            }
            if let Some(h) = mgr.handle.take() {
                h.stop_nonblocking();
            }
            let bind = format!("127.0.0.1:{port}");
            match RemoteMcpServerHandle::start(dir.clone(), &bind, &effective_public, access_code) {
                Ok(h) => {
                    mgr.last_port = port;
                    mgr.last_error.clear();
                    mgr.standalone_state = None;
                    mgr.handle = Some(h);
                }
                Err(err) => {
                    mgr.last_port = 0;
                    mgr.last_error = err;
                    // Still keep an in-memory ServerState so the earshot.tv tunnel can work
                    // even if the local port is busy.
                    mgr.standalone_state = Some(Arc::new(Mutex::new(ServerState::load(
                        dir,
                        effective_public.clone(),
                        access_code.to_string(),
                    ))));
                }
            }
        }

        // Keep standalone_state updated if local HTTP bind failed
        if let Some(ref st) = mgr.standalone_state {
            if let Ok(mut g) = st.lock() {
                g.public_origin = normalize_public_origin(&effective_public);
                g.access_code = access_code.to_string();
            }
        }

        // Sync outbound *.earshot.tv tunnel when using built-in relay mode
        let want_tunnel =
            !use_custom_url && !tunnel_slug.trim().is_empty() && !tunnel_secret.trim().is_empty();
        if !want_tunnel {
            if let Some(t) = mgr.tunnel.take() {
                t.stop_nonblocking();
            }
            drop(mgr);
            notify_status_changed();
            return;
        }

        let relay_base = crate::mcp_tunnel::relay_base_url();
        let tunnel_matches = mgr.tunnel.as_ref().is_some_and(|t| {
            t.slug == tunnel_slug && t.secret == tunnel_secret && t.relay_base == relay_base
        });
        if !tunnel_matches {
            if let Some(t) = mgr.tunnel.take() {
                t.stop_nonblocking();
            }
            let server_handle = mgr
                .handle
                .as_ref()
                .map(RemoteMcpServerHandle::tunnel_server_handle)
                .or_else(|| {
                    mgr.standalone_state
                        .as_ref()
                        .map(|s| TunnelServerHandle(Arc::clone(s)))
                });
            if let Some(sh) = server_handle {
                mgr.tunnel = Some(crate::mcp_tunnel::TunnelHandle::start(
                    relay_base,
                    tunnel_slug.to_string(),
                    tunnel_secret.to_string(),
                    sh,
                ));
            }
        }
        drop(mgr);
        notify_status_changed();
    }

    fn current_state(mgr: &AppRemoteManager) -> Option<&Arc<Mutex<ServerState>>> {
        mgr.handle
            .as_ref()
            .map(|h| &h.state)
            .or(mgr.standalone_state.as_ref())
    }

    pub fn disconnect_client(id: &str, dir: Option<&Path>) -> Result<(), String> {
        let mgr = app_mgr()
            .lock()
            .map_err(|_| "Access settings unavailable.")?;
        if let Some(shared) = current_state(&mgr) {
            let mut state = shared.lock().map_err(|_| "Access settings unavailable.")?;
            return state.disconnect_client(id);
        }
        let root = dir.ok_or("Access settings unavailable.")?;
        ServerState::load(root.into(), String::new(), String::new()).disconnect_client(id)
    }

    pub fn current_app_server_status(data_dir: Option<&Path>) -> RemoteMcpStatus {
        let Ok(mgr) = app_mgr().lock() else {
            return RemoteMcpStatus::default();
        };
        let (tunnel_state, tunnel_url, tunnel_err) = mgr
            .tunnel
            .as_ref()
            .map(|t| {
                let s = t.status();
                (s.state, s.public_url, s.error)
            })
            .unwrap_or_else(|| ("stopped".into(), String::new(), String::new()));

        let clients = current_state(&mgr)
            .and_then(|s| s.lock().ok())
            .map(|g| g.oauth.active_clients(now_unix()))
            .unwrap_or_default();
        if let Some(ref h) = mgr.handle {
            RemoteMcpStatus {
                clients,
                running: true,
                bind_addr: h.bind_addr.clone(),
                error: tunnel_err,
                connected_clients: h.connected_clients(),
                tunnel_state,
                tunnel_url,
            }
        } else if let Some(ref st) = mgr.standalone_state {
            let connected_clients = st
                .lock()
                .ok()
                .map(|g| g.active_token_count(now_unix()))
                .unwrap_or(0);
            let running = tunnel_state == "connected" || tunnel_state == "connecting";
            let err = if !tunnel_err.is_empty() {
                tunnel_err
            } else {
                mgr.last_error.clone()
            };
            RemoteMcpStatus {
                clients,
                running,
                bind_addr: String::new(),
                error: err,
                connected_clients,
                tunnel_state,
                tunnel_url,
            }
        } else {
            let disk = data_dir
                .and_then(|d| std::fs::read(d.join("remote_mcp_oauth.json")).ok())
                .and_then(|b| serde_json::from_slice::<OAuthDiskState>(&b).ok())
                .unwrap_or_default();
            let now = now_unix();
            let clients = disk.active_clients(now);
            let connected_clients = disk
                .tokens
                .iter()
                .filter(|t| t.refresh_expires_at > now)
                .count();
            RemoteMcpStatus {
                clients,
                running: false,
                bind_addr: String::new(),
                error: mgr.last_error.clone(),
                connected_clients,
                tunnel_state,
                tunnel_url,
            }
        }
    }

    pub fn revoke_all_tokens(data_dir: Option<&Path>) {
        if let Ok(mgr) = app_mgr().lock() {
            if let Some(ref h) = mgr.handle {
                h.revoke_all();
                return;
            }
            if let Some(ref st) = mgr.standalone_state {
                if let Ok(mut g) = st.lock() {
                    g.codes.clear();
                    g.oauth.tokens.clear();
                    g.save_oauth();
                }
                return;
            }
        }
        if let Some(dir) = data_dir {
            let path = dir.join("remote_mcp_oauth.json");
            if let Ok(bytes) = std::fs::read(&path) {
                if let Ok(mut disk) = serde_json::from_slice::<OAuthDiskState>(&bytes) {
                    disk.tokens.clear();
                    if let Ok(out) = serde_json::to_vec_pretty(&disk) {
                        let _ = std::fs::write(&path, out);
                    }
                    notify_status_changed();
                }
            }
        }
    }

    fn accept_loop(listener: TcpListener, stop: Arc<AtomicBool>, state: Arc<Mutex<ServerState>>) {
        while !stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let st = Arc::clone(&state);
                    let stop_c = Arc::clone(&stop);
                    let _ = std::thread::Builder::new()
                        .name("earshot.mcp-conn".into())
                        .spawn(move || handle_connection(stream, st, stop_c));
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(40));
                }
                Err(_) => {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }
    }

    struct HttpRequest {
        method: String,
        path: String,
        query: String,
        headers: HashMap<String, String>,
        body: Vec<u8>,
    }

    impl HttpRequest {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .get(&name.to_ascii_lowercase())
                .map(String::as_str)
        }
    }

    fn read_http_request(stream: &TcpStream) -> Result<Option<HttpRequest>, String> {
        let mut reader = BufReader::new(stream);
        let mut req_line = String::new();
        let n = reader
            .read_line(&mut req_line)
            .map_err(|e| format!("read error: {e}"))?;
        if n == 0 {
            return Ok(None);
        }
        let mut parts = req_line
            .trim_end_matches(&['\r', '\n'][..])
            .split_whitespace();
        let method = parts.next().unwrap_or_default().to_ascii_uppercase();
        let raw_target = parts.next().unwrap_or("/");
        if method.is_empty() {
            return Ok(None);
        }
        let (path, query) = match raw_target.split_once('?') {
            Some((p, q)) => (p.to_string(), q.to_string()),
            None => (raw_target.to_string(), String::new()),
        };

        let mut headers = HashMap::new();
        let mut total_hdr = req_line.len();
        loop {
            let mut line = String::new();
            let k = reader
                .read_line(&mut line)
                .map_err(|e| format!("header read error: {e}"))?;
            if k == 0 {
                break;
            }
            total_hdr += k;
            if total_hdr > MAX_HEADER_BYTES {
                return Err("Headers too large".into());
            }
            let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
            if trimmed.is_empty() {
                break;
            }
            if let Some((name, val)) = trimmed.split_once(':') {
                headers.insert(name.trim().to_ascii_lowercase(), val.trim().to_string());
            }
        }

        let is_chunked = headers
            .get("transfer-encoding")
            .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));

        let mut body = Vec::new();
        if is_chunked {
            loop {
                let mut size_line = String::new();
                if reader
                    .read_line(&mut size_line)
                    .map_err(|e| e.to_string())?
                    == 0
                {
                    break;
                }
                let hex_str = size_line.trim().split(';').next().unwrap_or("").trim();
                let chunk_len = usize::from_str_radix(hex_str, 16)
                    .map_err(|_| "Invalid chunk size".to_string())?;
                if chunk_len == 0 {
                    // consume trailing CRLF
                    let mut end = String::new();
                    let _ = reader.read_line(&mut end);
                    break;
                }
                if body.len() + chunk_len > MAX_BODY_BYTES {
                    return Err("Body too large".into());
                }
                let start = body.len();
                body.resize(start + chunk_len, 0);
                reader
                    .read_exact(&mut body[start..])
                    .map_err(|e| format!("chunk body read: {e}"))?;
                let mut crlf = [0u8; 2];
                let _ = reader.read_exact(&mut crlf);
            }
        } else if let Some(cl) = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
        {
            if cl > MAX_BODY_BYTES {
                return Err("Body too large".into());
            }
            if cl > 0 {
                body.resize(cl, 0);
                reader
                    .read_exact(&mut body)
                    .map_err(|e| format!("body read error: {e}"))?;
            }
        }

        Ok(Some(HttpRequest {
            method,
            path,
            query,
            headers,
            body,
        }))
    }

    fn effective_origin(req: &HttpRequest, configured: &str) -> String {
        if !configured.is_empty() {
            return configured.to_string();
        }
        let proto = req
            .header("x-forwarded-proto")
            .map(|p| p.split(',').next().unwrap_or("https").trim())
            .filter(|p| !p.is_empty())
            .unwrap_or("http");
        let host = req
            .header("x-forwarded-host")
            .or_else(|| req.header("host"))
            .unwrap_or("127.0.0.1");
        format!("{proto}://{host}")
    }

    fn write_response<W: Write>(
        stream: &mut W,
        status: u16,
        reason: &str,
        content_type: &str,
        extra_headers: &[(&str, String)],
        body: &[u8],
    ) {
        let mut head = format!(
            "HTTP/1.1 {status} {reason}\r\n\
             Content-Length: {}\r\n\
             Connection: close\r\n\
             Access-Control-Allow-Origin: *\r\n\
             Access-Control-Allow-Methods: GET, POST, DELETE, OPTIONS\r\n\
             Access-Control-Allow-Headers: Authorization, Content-Type, Accept, Mcp-Session-Id, Mcp-Protocol-Version, Last-Event-ID\r\n\
             Access-Control-Expose-Headers: Mcp-Session-Id, WWW-Authenticate\r\n",
            body.len()
        );
        if !content_type.is_empty() {
            head.push_str(&format!("Content-Type: {content_type}\r\n"));
        }
        for (k, v) in extra_headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("\r\n");
        let _ = stream.write_all(head.as_bytes());
        if !body.is_empty() {
            let _ = stream.write_all(body);
        }
        let _ = stream.flush();
    }

    fn write_json<W: Write>(
        stream: &mut W,
        status: u16,
        reason: &str,
        extra_headers: &[(&str, String)],
        val: &Value,
    ) {
        let bytes = serde_json::to_vec(val).unwrap_or_else(|_| b"{}".to_vec());
        write_response(
            stream,
            status,
            reason,
            "application/json; charset=utf-8",
            extra_headers,
            &bytes,
        );
    }

    fn write_unauthorized<W: Write>(stream: &mut W, origin: &str, desc: &str) {
        let hdr = format!(
            "Bearer realm=\"earshot\", resource_metadata=\"{origin}/.well-known/oauth-protected-resource\", error=\"invalid_token\", error_description=\"{desc}\""
        );
        write_json(
            stream,
            401,
            "Unauthorized",
            &[("WWW-Authenticate", hdr)],
            &json!({ "error": "unauthorized", "error_description": desc }),
        );
    }

    fn parse_form_params(raw: &str) -> HashMap<String, String> {
        let mut map = HashMap::new();
        for pair in raw.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (k, v) = match pair.split_once('=') {
                Some((k, v)) => (k, v),
                None => (pair, ""),
            };
            let dk = percent_decode_str(&k.replace('+', " "))
                .decode_utf8_lossy()
                .into_owned();
            let dv = percent_decode_str(&v.replace('+', " "))
                .decode_utf8_lossy()
                .into_owned();
            map.insert(dk, dv);
        }
        map
    }

    fn random_token(byte_len: usize) -> String {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random_bytes(byte_len))
    }

    fn now_unix() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }

    fn valid_redirect_uri(uri: &str) -> bool {
        if uri.starts_with("https://")
            || uri.starts_with("http://localhost")
            || uri.starts_with("http://127.0.0.1")
            || uri.starts_with("http://[::1]")
        {
            return true;
        }
        // Allow native app custom URI schemes (e.g. claude://, cursor://) while rejecting unsafe schemes.
        if let Some((scheme, rest)) = uri.split_once("://") {
            let s = scheme.to_ascii_lowercase();
            let valid_chars = !s.is_empty()
                && s.as_bytes()[0].is_ascii_lowercase()
                && s.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.')
                });
            return valid_chars
                && !rest.is_empty()
                && !matches!(
                    s.as_str(),
                    "http" | "javascript" | "data" | "file" | "vbscript"
                );
        }
        false
    }

    fn html_escape(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&#39;")
    }

    #[allow(clippy::too_many_arguments)]
    fn render_authorize_html(
        client_name: &str,
        client_id: &str,
        redirect_uri: &str,
        code_challenge: &str,
        state_param: &str,
        scope: &str,
        resource: &str,
        error: Option<&str>,
    ) -> String {
        let err_block = match error {
            Some(msg) => format!("<div class=\"err\">{}</div>", html_escape(msg)),
            None => String::new(),
        };
        format!(
            r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Connect to NN Earshot</title>
<style>
  :root {{ color-scheme: dark; }}
  body {{
    margin: 0; min-height: 100vh; display: grid; place-items: center;
    font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", sans-serif;
    background: radial-gradient(circle at 25% 20%, #1d2b44 0%, #111318 65%);
    color: #f5f5f7;
  }}
  .card {{
    width: min(420px, 92vw); padding: 28px; border-radius: 20px;
    background: rgba(28, 28, 30, 0.9); border: 1px solid rgba(255,255,255,0.14);
    box-shadow: 0 24px 60px rgba(0,0,0,0.45);
  }}
  .badge {{
    display: inline-block; padding: 4px 10px; border-radius: 999px; font-size: 11px;
    font-weight: 600; background: rgba(89, 199, 250, 0.16); color: #59c7fa;
    margin-bottom: 12px;
  }}
  h1 {{ margin: 0 0 8px; font-size: 20px; font-weight: 650; }}
  p {{ margin: 0 0 18px; font-size: 13.5px; line-height: 1.5; color: rgba(255,255,255,0.72); }}
  label {{ display: block; font-size: 12px; font-weight: 600; margin-bottom: 6px; color: rgba(255,255,255,0.85); }}
  input[type=password], input[type=text] {{
    width: 100%; box-sizing: border-box; padding: 11px 12px; border-radius: 10px;
    border: 1px solid rgba(255,255,255,0.18); background: rgba(255,255,255,0.06);
    color: #fff; font-size: 14px; font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    outline: none;
  }}
  input:focus {{ border-color: #59c7fa; }}
  .err {{
    margin: 0 0 14px; padding: 10px 12px; border-radius: 10px; font-size: 13px;
    background: rgba(255, 69, 58, 0.16); border: 1px solid rgba(255, 69, 58, 0.35); color: #ff8a80;
  }}
  .actions {{ display: flex; gap: 10px; margin-top: 18px; }}
  button {{
    flex: 1; padding: 10px 14px; border-radius: 10px; border: 0; font-size: 14px;
    font-weight: 600; cursor: pointer;
  }}
  .approve {{ background: #0a84ff; color: #fff; }}
  .deny {{ background: rgba(255,255,255,0.10); color: rgba(255,255,255,0.85); }}
  .hint {{ margin-top: 14px; font-size: 11.5px; color: rgba(255,255,255,0.5); }}
</style>
</head>
<body>
  <div class="card">
    <div class="badge">NN Earshot · Remote MCP</div>
    <h1>Authorize {cn}</h1>
    <p><strong>{cn}</strong> is requesting access to search your Earshot meeting notes, transcripts, action items, and dictations, and to propose voice commands for your review.</p>
    {err_block}
    <form method="POST" action="/oauth/authorize">
      <input type="hidden" name="client_id" value="{cid}">
      <input type="hidden" name="redirect_uri" value="{ruri}">
      <input type="hidden" name="code_challenge" value="{cc}">
      <input type="hidden" name="code_challenge_method" value="S256">
      <input type="hidden" name="response_type" value="code">
      <input type="hidden" name="state" value="{st}">
      <input type="hidden" name="scope" value="{sc}">
      <input type="hidden" name="resource" value="{res}">
      <label for="access_code">Earshot Access Code</label>
      <input id="access_code" name="access_code" type="password" autocomplete="off" autofocus placeholder="EARSHOT-XXXX-XXXX-XXXX" required>
      <div class="actions">
        <button class="deny" type="submit" name="decision" value="deny" formnovalidate>Deny</button>
        <button class="approve" type="submit" name="decision" value="approve">Authorize</button>
      </div>
    </form>
    <div class="hint">Find this code in NN Earshot › Settings › Agents › Remote MCP.</div>
  </div>
</body>
</html>"#,
            cn = html_escape(client_name),
            cid = html_escape(client_id),
            ruri = html_escape(redirect_uri),
            cc = html_escape(code_challenge),
            st = html_escape(state_param),
            sc = html_escape(scope),
            res = html_escape(resource),
        )
    }

    fn verify_bearer(req: &HttpRequest, state: &Arc<Mutex<ServerState>>) -> Option<String> {
        let auth = req.header("authorization")?;
        let token = auth
            .strip_prefix("Bearer ")
            .or_else(|| auth.strip_prefix("bearer "))?
            .trim();
        if token.is_empty() {
            return None;
        }
        let digest = sha256_hex(token.as_bytes());
        let now = now_unix();
        let Ok(mut g) = state.lock() else {
            return None;
        };
        g.prune_expired(now);
        for t in &g.oauth.tokens {
            if t.expires_at > now && ct_eq(t.access_token_sha256.as_bytes(), digest.as_bytes()) {
                return Some(t.client_id.clone());
            }
        }
        None
    }

    fn handle_connection(
        mut stream: TcpStream,
        state: Arc<Mutex<ServerState>>,
        stop: Arc<AtomicBool>,
    ) {
        // macOS inherits O_NONBLOCK from the listener. The per-connection
        // worker needs blocking reads for the timeouts to cover partial requests.
        if stream.set_nonblocking(false).is_err() {
            return;
        }
        let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
        let req = match read_http_request(&stream) {
            Ok(Some(r)) => r,
            Ok(None) => return,
            Err(err) => {
                write_json(
                    &mut stream,
                    400,
                    "Bad Request",
                    &[],
                    &json!({ "error": "bad_request", "error_description": err }),
                );
                return;
            }
        };

        if let Some(session_id) = dispatch_request(&mut stream, &req, &state, false) {
            stream_sse(&mut stream, &session_id, &stop);
        }
    }

    fn dispatch_request<W: Write>(
        stream: &mut W,
        req: &HttpRequest,
        state: &Arc<Mutex<ServerState>>,
        is_tunnel: bool,
    ) -> Option<String> {
        if req.method == "OPTIONS" {
            write_response(stream, 204, "No Content", "", &[], &[]);
            return None;
        }

        let configured_origin = state
            .lock()
            .ok()
            .map(|g| g.public_origin.clone())
            .unwrap_or_default();
        let origin = effective_origin(req, &configured_origin);

        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/health") => {
                write_json(
                    stream,
                    200,
                    "OK",
                    &[],
                    &json!({ "ok": true, "server": "earshot", "version": "0.1.0" }),
                );
            }
            ("GET", p)
                if p == "/.well-known/oauth-protected-resource"
                    || p.starts_with("/.well-known/oauth-protected-resource/") =>
            {
                write_json(
                    stream,
                    200,
                    "OK",
                    &[("Cache-Control", "no-store".into())],
                    &json!({
                        "resource": format!("{origin}/mcp"),
                        "authorization_servers": [origin],
                        "bearer_methods_supported": ["header"],
                        "scopes_supported": ["mcp:read", "mcp:write"]
                    }),
                );
            }
            ("GET", p)
                if p == "/.well-known/oauth-authorization-server"
                    || p.starts_with("/.well-known/oauth-authorization-server/")
                    || p == "/.well-known/openid-configuration"
                    || p.starts_with("/.well-known/openid-configuration/") =>
            {
                write_json(
                    stream,
                    200,
                    "OK",
                    &[("Cache-Control", "no-store".into())],
                    &json!({
                        "issuer": origin,
                        "authorization_endpoint": format!("{origin}/oauth/authorize"),
                        "token_endpoint": format!("{origin}/oauth/token"),
                        "registration_endpoint": format!("{origin}/oauth/register"),
                        "response_types_supported": ["code"],
                        "grant_types_supported": ["authorization_code", "refresh_token"],
                        "token_endpoint_auth_methods_supported": ["none", "client_secret_post", "client_secret_basic"],
                        "code_challenge_methods_supported": ["S256"],
                        "scopes_supported": ["mcp:read", "mcp:write"]
                    }),
                );
            }
            ("POST", "/oauth/register") => handle_register(stream, req, state),
            ("GET", "/oauth/authorize") => handle_authorize_get(stream, req, state),
            ("POST", "/oauth/authorize") => handle_authorize_post(stream, req, state),
            ("POST", "/oauth/token") => handle_token(stream, req, state),
            ("POST", "/mcp") | ("POST", "/") => handle_mcp_post(stream, req, state, &origin),
            ("GET", "/mcp") | ("GET", "/") => {
                return handle_mcp_get(stream, req, state, &origin, is_tunnel);
            }
            ("DELETE", "/mcp") | ("DELETE", "/") => {
                if verify_bearer(req, state).is_none() {
                    write_unauthorized(stream, &origin, "Missing or invalid Bearer token");
                    return None;
                }
                write_response(stream, 204, "No Content", "", &[], &[]);
            }
            _ => {
                write_json(
                    stream,
                    404,
                    "Not Found",
                    &[],
                    &json!({ "error": "not_found" }),
                );
            }
        }
        None
    }

    fn handle_register<W: Write>(
        stream: &mut W,
        req: &HttpRequest,
        state: &Arc<Mutex<ServerState>>,
    ) {
        let Ok(body) = serde_json::from_slice::<Value>(&req.body) else {
            write_json(
                stream,
                400,
                "Bad Request",
                &[],
                &json!({ "error": "invalid_client_metadata", "error_description": "Invalid JSON body" }),
            );
            return;
        };
        let redirect_uris: Vec<String> = body
            .get("redirect_uris")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if redirect_uris.is_empty() || !redirect_uris.iter().all(|u| valid_redirect_uri(u)) {
            write_json(
                stream,
                400,
                "Bad Request",
                &[],
                &json!({
                    "error": "invalid_redirect_uri",
                    "error_description": "redirect_uris must contain valid https:// or localhost URLs"
                }),
            );
            return;
        }
        let client_name = body
            .get("client_name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("MCP Client")
            .to_string();
        let auth_method = body
            .get("token_endpoint_auth_method")
            .and_then(Value::as_str)
            .unwrap_or("none")
            .to_string();
        let client_id = format!("earshot_{}", random_token(16));
        let plain_secret = if auth_method == "none" {
            None
        } else {
            Some(random_token(24))
        };
        let now = now_unix();
        let rec = RegisteredClient {
            client_id: client_id.clone(),
            client_name: client_name.clone(),
            redirect_uris: redirect_uris.clone(),
            token_endpoint_auth_method: auth_method.clone(),
            client_secret_sha256: plain_secret.as_deref().map(|s| sha256_hex(s.as_bytes())),
            created_at: now,
        };
        if let Ok(mut g) = state.lock() {
            g.oauth.clients.insert(client_id.clone(), rec);
            g.save_oauth();
        }
        let mut resp = json!({
            "client_id": client_id,
            "client_name": client_name,
            "redirect_uris": redirect_uris,
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": auth_method,
            "client_id_issued_at": now,
        });
        if let Some(secret) = plain_secret {
            resp["client_secret"] = Value::String(secret);
            resp["client_secret_expires_at"] = json!(0);
        }
        write_json(stream, 201, "Created", &[], &resp);
    }

    #[allow(clippy::type_complexity)]
    fn validate_authorize_params(
        params: &HashMap<String, String>,
        state: &Arc<Mutex<ServerState>>,
    ) -> Result<(String, String, String, String, String, String, String), String> {
        let client_id = params.get("client_id").cloned().unwrap_or_default();
        let redirect_uri = params.get("redirect_uri").cloned().unwrap_or_default();
        let response_type = params.get("response_type").cloned().unwrap_or_default();
        let code_challenge = params.get("code_challenge").cloned().unwrap_or_default();
        let method = params
            .get("code_challenge_method")
            .cloned()
            .unwrap_or_else(|| "S256".into());
        let state_param = params.get("state").cloned().unwrap_or_default();
        let scope = params
            .get("scope")
            .cloned()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "mcp:read mcp:write".into());
        let resource = params.get("resource").cloned().unwrap_or_default();

        if response_type != "code" {
            return Err("Unsupported response_type (expected code).".into());
        }
        if code_challenge.is_empty() || method != "S256" {
            return Err("PKCE S256 code_challenge is required.".into());
        }
        let g = state
            .lock()
            .map_err(|_| "Internal lock error".to_string())?;
        let Some(client) = g.oauth.clients.get(&client_id) else {
            return Err("Unknown client_id. Re-register via /oauth/register.".into());
        };
        if !client.redirect_uris.iter().any(|u| u == &redirect_uri) {
            return Err("redirect_uri does not match registered client.".into());
        }
        Ok((
            client.client_name.clone(),
            client_id,
            redirect_uri,
            code_challenge,
            state_param,
            scope,
            resource,
        ))
    }

    fn handle_authorize_get<W: Write>(
        stream: &mut W,
        req: &HttpRequest,
        state: &Arc<Mutex<ServerState>>,
    ) {
        let params = parse_form_params(&req.query);
        match validate_authorize_params(&params, state) {
            Ok((cname, cid, ruri, cc, st, sc, res)) => {
                let html = render_authorize_html(&cname, &cid, &ruri, &cc, &st, &sc, &res, None);
                write_response(
                    stream,
                    200,
                    "OK",
                    "text/html; charset=utf-8",
                    &[("Cache-Control", "no-store".into())],
                    html.as_bytes(),
                );
            }
            Err(err) => {
                write_json(
                    stream,
                    400,
                    "Bad Request",
                    &[],
                    &json!({ "error": "invalid_request", "error_description": err }),
                );
            }
        }
    }

    fn append_query_param(url: &str, key: &str, val: &str) -> String {
        let sep = if url.contains('?') { '&' } else { '?' };
        let enc = percent_encoding::utf8_percent_encode(val, percent_encoding::NON_ALPHANUMERIC);
        format!("{url}{sep}{key}={enc}")
    }

    fn handle_authorize_post<W: Write>(
        stream: &mut W,
        req: &HttpRequest,
        state: &Arc<Mutex<ServerState>>,
    ) {
        let body_str = String::from_utf8_lossy(&req.body);
        let params = parse_form_params(&body_str);
        let (cname, cid, ruri, cc, st, sc, res) = match validate_authorize_params(&params, state) {
            Ok(v) => v,
            Err(err) => {
                write_json(
                    stream,
                    400,
                    "Bad Request",
                    &[],
                    &json!({ "error": "invalid_request", "error_description": err }),
                );
                return;
            }
        };

        let decision = params
            .get("decision")
            .map(String::as_str)
            .unwrap_or("approve");
        if decision == "deny" {
            let mut dest = append_query_param(&ruri, "error", "access_denied");
            if !st.is_empty() {
                dest = append_query_param(&dest, "state", &st);
            }
            write_response(stream, 302, "Found", "", &[("Location", dest)], &[]);
            return;
        }

        let submitted = params
            .get("access_code")
            .map(|s| s.trim())
            .unwrap_or_default();
        let expected_ok = state.lock().ok().is_some_and(|g| {
            !g.access_code.is_empty() && ct_eq(submitted.as_bytes(), g.access_code.as_bytes())
        });

        if !expected_ok {
            let html = render_authorize_html(
                &cname,
                &cid,
                &ruri,
                &cc,
                &st,
                &sc,
                &res,
                Some("Invalid Earshot Access Code. Check NN Earshot › Settings › Agents."),
            );
            write_response(
                stream,
                403,
                "Forbidden",
                "text/html; charset=utf-8",
                &[("Cache-Control", "no-store".into())],
                html.as_bytes(),
            );
            return;
        }

        let code = random_token(24);
        let now = now_unix();
        if let Ok(mut g) = state.lock() {
            g.prune_expired(now);
            g.codes.insert(
                code.clone(),
                PendingAuthCode {
                    client_id: cid,
                    client_name: cname,
                    redirect_uri: ruri.clone(),
                    code_challenge: cc,
                    scope: sc,
                    resource: (!res.is_empty()).then_some(res),
                    expires_at: now + AUTH_CODE_TTL_SECS,
                },
            );
        }

        let mut dest = append_query_param(&ruri, "code", &code);
        if !st.is_empty() {
            dest = append_query_param(&dest, "state", &st);
        }
        write_response(stream, 302, "Found", "", &[("Location", dest)], &[]);
    }

    fn parse_basic_auth(req: &HttpRequest) -> Option<(String, String)> {
        let auth = req.header("authorization")?;
        let b64 = auth
            .strip_prefix("Basic ")
            .or_else(|| auth.strip_prefix("basic "))?
            .trim();
        let decoded = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
        let s = String::from_utf8(decoded).ok()?;
        let (u, p) = s.split_once(':')?;
        Some((u.to_string(), p.to_string()))
    }

    fn handle_token<W: Write>(stream: &mut W, req: &HttpRequest, state: &Arc<Mutex<ServerState>>) {
        let params: HashMap<String, String> = if req
            .header("content-type")
            .is_some_and(|ct| ct.to_ascii_lowercase().contains("application/json"))
        {
            serde_json::from_slice::<Value>(&req.body)
                .ok()
                .and_then(|v| v.as_object().cloned())
                .map(|m| {
                    m.into_iter()
                        .filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string())))
                        .collect()
                })
                .unwrap_or_default()
        } else {
            parse_form_params(&String::from_utf8_lossy(&req.body))
        };

        let basic = parse_basic_auth(req);
        let client_id = params
            .get("client_id")
            .cloned()
            .or_else(|| basic.as_ref().map(|(u, _)| u.clone()))
            .unwrap_or_default();
        let client_secret = params
            .get("client_secret")
            .cloned()
            .or_else(|| basic.as_ref().map(|(_, p)| p.clone()));
        let grant_type = params.get("grant_type").map(String::as_str).unwrap_or("");
        let now = now_unix();

        let Ok(mut g) = state.lock() else {
            write_json(
                stream,
                500,
                "Internal Server Error",
                &[],
                &json!({ "error": "server_error" }),
            );
            return;
        };
        g.prune_expired(now);

        // Verify client secret if client registered with a secret auth method.
        if let Some(client) = g.oauth.clients.get(&client_id) {
            if let Some(ref expected_hash) = client.client_secret_sha256 {
                let supplied = client_secret.as_deref().unwrap_or("");
                let got_hash = sha256_hex(supplied.as_bytes());
                if !ct_eq(expected_hash.as_bytes(), got_hash.as_bytes()) {
                    write_json(
                        stream,
                        401,
                        "Unauthorized",
                        &[],
                        &json!({ "error": "invalid_client" }),
                    );
                    return;
                }
            }
        }

        match grant_type {
            "authorization_code" => {
                let code = params.get("code").cloned().unwrap_or_default();
                let redirect_uri = params.get("redirect_uri").cloned().unwrap_or_default();
                let code_verifier = params.get("code_verifier").cloned().unwrap_or_default();
                let Some(pending) = g.codes.remove(&code) else {
                    write_json(
                        stream,
                        400,
                        "Bad Request",
                        &[],
                        &json!({ "error": "invalid_grant", "error_description": "Invalid or expired authorization code" }),
                    );
                    return;
                };
                if pending.expires_at <= now
                    || (!client_id.is_empty() && pending.client_id != client_id)
                    || pending.redirect_uri != redirect_uri
                {
                    write_json(
                        stream,
                        400,
                        "Bad Request",
                        &[],
                        &json!({ "error": "invalid_grant", "error_description": "Client or redirect_uri mismatch" }),
                    );
                    return;
                }
                let computed = pkce_s256_challenge(&code_verifier);
                if code_verifier.is_empty()
                    || !ct_eq(computed.as_bytes(), pending.code_challenge.as_bytes())
                {
                    write_json(
                        stream,
                        400,
                        "Bad Request",
                        &[],
                        &json!({ "error": "invalid_grant", "error_description": "PKCE verification failed" }),
                    );
                    return;
                }

                let access = random_token(32);
                let refresh = random_token(32);
                g.oauth.tokens.push(IssuedToken {
                    access_token_sha256: sha256_hex(access.as_bytes()),
                    refresh_token_sha256: sha256_hex(refresh.as_bytes()),
                    client_id: pending.client_id,
                    client_name: pending.client_name,
                    scope: pending.scope.clone(),
                    resource: pending.resource,
                    issued_at: now,
                    expires_at: now + ACCESS_TOKEN_TTL_SECS,
                    refresh_expires_at: now + REFRESH_TOKEN_TTL_SECS,
                });
                g.save_oauth();

                write_json(
                    stream,
                    200,
                    "OK",
                    &[
                        ("Cache-Control", "no-store".into()),
                        ("Pragma", "no-cache".into()),
                    ],
                    &json!({
                        "access_token": access,
                        "token_type": "Bearer",
                        "expires_in": ACCESS_TOKEN_TTL_SECS,
                        "refresh_token": refresh,
                        "scope": pending.scope,
                    }),
                );
            }
            "refresh_token" => {
                let rt = params.get("refresh_token").cloned().unwrap_or_default();
                let rt_hash = sha256_hex(rt.as_bytes());
                let pos = g.oauth.tokens.iter().position(|t| {
                    t.refresh_expires_at > now
                        && ct_eq(t.refresh_token_sha256.as_bytes(), rt_hash.as_bytes())
                        && (client_id.is_empty() || t.client_id == client_id)
                });
                let Some(idx) = pos else {
                    write_json(
                        stream,
                        400,
                        "Bad Request",
                        &[],
                        &json!({ "error": "invalid_grant", "error_description": "Invalid or expired refresh token" }),
                    );
                    return;
                };
                let old = g.oauth.tokens.remove(idx);
                let access = random_token(32);
                let refresh = random_token(32);
                g.oauth.tokens.push(IssuedToken {
                    access_token_sha256: sha256_hex(access.as_bytes()),
                    refresh_token_sha256: sha256_hex(refresh.as_bytes()),
                    client_id: old.client_id,
                    client_name: old.client_name,
                    scope: old.scope.clone(),
                    resource: old.resource,
                    issued_at: now,
                    expires_at: now + ACCESS_TOKEN_TTL_SECS,
                    refresh_expires_at: now + REFRESH_TOKEN_TTL_SECS,
                });
                g.save_oauth();

                write_json(
                    stream,
                    200,
                    "OK",
                    &[
                        ("Cache-Control", "no-store".into()),
                        ("Pragma", "no-cache".into()),
                    ],
                    &json!({
                        "access_token": access,
                        "token_type": "Bearer",
                        "expires_in": ACCESS_TOKEN_TTL_SECS,
                        "refresh_token": refresh,
                        "scope": old.scope,
                    }),
                );
            }
            _ => {
                write_json(
                    stream,
                    400,
                    "Bad Request",
                    &[],
                    &json!({ "error": "unsupported_grant_type" }),
                );
            }
        }
    }

    fn handle_mcp_post<W: Write>(
        stream: &mut W,
        req: &HttpRequest,
        state: &Arc<Mutex<ServerState>>,
        origin: &str,
    ) {
        if verify_bearer(req, state).is_none() {
            write_unauthorized(stream, origin, "Bearer token required");
            return;
        }
        let msg: Value = match serde_json::from_slice(&req.body) {
            Ok(v) => v,
            Err(e) => {
                write_json(
                    stream,
                    400,
                    "Bad Request",
                    &[],
                    &crate::mcp_core::rpc_error(Value::Null, -32700, &format!("Parse error: {e}")),
                );
                return;
            }
        };

        let data_dir = state
            .lock()
            .ok()
            .map(|g| g.data_dir.clone())
            .unwrap_or_else(NotesLibrary::data_directory);
        let mut library = NotesLibrary::new(&data_dir);
        let actions = ActionLibrary::new(data_dir.join("Actions"));

        let session_id = req
            .header("mcp-session-id")
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

        match handle_json_value(&msg, &mut library, &actions) {
            Some(reply) => {
                write_json(
                    stream,
                    200,
                    "OK",
                    &[
                        ("Mcp-Session-Id", session_id),
                        ("Cache-Control", "no-store".into()),
                    ],
                    &reply,
                );
            }
            None => {
                write_response(
                    stream,
                    202,
                    "Accepted",
                    "",
                    &[("Mcp-Session-Id", session_id)],
                    &[],
                );
            }
        }
    }

    fn handle_mcp_get<W: Write>(
        stream: &mut W,
        req: &HttpRequest,
        state: &Arc<Mutex<ServerState>>,
        origin: &str,
        _is_tunnel: bool,
    ) -> Option<String> {
        if verify_bearer(req, state).is_none() {
            write_unauthorized(stream, origin, "Bearer token required");
            return None;
        }
        let wants_sse = req
            .header("accept")
            .is_some_and(|a| a.to_ascii_lowercase().contains("text/event-stream"));
        if !wants_sse {
            write_response(
                stream,
                405,
                "Method Not Allowed",
                "text/plain",
                &[("Allow", "POST, DELETE, OPTIONS".into())],
                b"Use POST /mcp for JSON-RPC requests or Accept: text/event-stream for SSE.",
            );
            return None;
        }

        let session_id = req
            .header("mcp-session-id")
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        Some(session_id)
    }

    fn stream_sse(stream: &mut TcpStream, session_id: &str, stop: &Arc<AtomicBool>) {
        let head = format!(
            "HTTP/1.1 200 OK\r\n\
             Content-Type: text/event-stream\r\n\
             Cache-Control: no-cache\r\n\
             Connection: keep-alive\r\n\
             Mcp-Session-Id: {session_id}\r\n\
             Access-Control-Allow-Origin: *\r\n\r\n\
             : earshot-mcp stream connected\n\n"
        );
        if stream.write_all(head.as_bytes()).is_err() || stream.flush().is_err() {
            return;
        }
        let mut ticks = 0u32;
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(250));
            ticks += 1;
            if ticks.is_multiple_of(80)
                && (stream.write_all(b": keepalive\n\n").is_err() || stream.flush().is_err())
            {
                break;
            }
        }
    }
}
