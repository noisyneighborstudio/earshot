//! `earshot-mcp`: Spec-compliant JSON-RPC 2.0 MCP server over NN Earshot's local meetings,
//! notes, transcripts, action items, dictations, and voice commands.
//!
//! Supports:
//! - Default stdio transport (`earshot-mcp [--data-dir <dir>]`)
//! - Remote Streamable HTTP + OAuth 2.1 transport (`earshot-mcp --http [127.0.0.1:8787] [--public-url https://...] [--access-code ...] [--data-dir <dir>]`)

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
use earshot_data::mcp_core::handle_line;
#[cfg(not(target_arch = "wasm32"))]
use earshot_data::mcp_remote::{
    generate_access_code, run_http_server_blocking, RemoteMcpServerHandle, DEFAULT_REMOTE_MCP_PORT,
};
#[cfg(not(target_arch = "wasm32"))]
use earshot_data::mcp_tunnel::{claim_tunnel, relay_base_url, TunnelHandle};
#[cfg(not(target_arch = "wasm32"))]
use earshot_data::notes_index::NotesLibrary;
#[cfg(not(target_arch = "wasm32"))]
use earshot_data::store::AppSettingsState;
#[cfg(not(target_arch = "wasm32"))]
use earshot_data::voice_actions::ActionLibrary;
#[cfg(not(target_arch = "wasm32"))]
use std::io::{self, BufRead, Write};
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(target_os = "macos")]
    if args == ["--call-speech"] {
        if let Err(error) = earshot_data::macos_speech::run_call_worker() {
            eprintln!("Call transcription failed: {error}");
            std::process::exit(1);
        }
        return;
    }
    let mut directory: Option<PathBuf> = None;
    let mut http_bind: Option<String> = None;
    let mut tunnel_slug: Option<String> = None;
    let mut public_url: Option<String> = None;
    let mut access_code: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--data-dir" => {
                if i + 1 >= args.len() {
                    usage_and_exit();
                }
                directory = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--http" => {
                if i + 1 < args.len() && !args[i + 1].starts_with("--") {
                    http_bind = Some(args[i + 1].clone());
                    i += 2;
                } else {
                    http_bind = Some(String::new());
                    i += 1;
                }
            }
            "--tunnel" => {
                if i + 1 < args.len() && !args[i + 1].starts_with("--") {
                    tunnel_slug = Some(args[i + 1].clone());
                    i += 2;
                } else {
                    tunnel_slug = Some(String::new());
                    i += 1;
                }
            }
            "--public-url" => {
                if i + 1 >= args.len() {
                    usage_and_exit();
                }
                public_url = Some(args[i + 1].clone());
                i += 2;
            }
            "--access-code" => {
                if i + 1 >= args.len() {
                    usage_and_exit();
                }
                access_code = Some(args[i + 1].clone());
                i += 2;
            }
            _ => usage_and_exit(),
        }
    }

    let dir = directory.unwrap_or_else(NotesLibrary::data_directory);

    if let Some(slug_arg) = tunnel_slug {
        let saved: AppSettingsState = std::fs::read(dir.join("settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let desired = if slug_arg.is_empty() {
            saved.remote_mcp_tunnel_slug.clone()
        } else {
            slug_arg
        };
        let relay = relay_base_url();
        let claimed = match claim_tunnel(&relay, &desired, &saved.remote_mcp_tunnel_secret) {
            Ok(c) => c,
            Err(err) => {
                let _ = writeln!(io::stderr(), "earshot-mcp: {err}");
                std::process::exit(1);
            }
        };
        let code = access_code
            .filter(|c| !c.trim().is_empty())
            .or_else(|| {
                (!saved.remote_mcp_access_code.trim().is_empty())
                    .then_some(saved.remote_mcp_access_code)
            })
            .unwrap_or_else(generate_access_code);
        let server = match RemoteMcpServerHandle::start(dir, "127.0.0.1:0", &claimed.url, &code) {
            Ok(h) => h,
            Err(err) => {
                let _ = writeln!(io::stderr(), "earshot-mcp: {err}");
                std::process::exit(1);
            }
        };
        let _tunnel = TunnelHandle::start(
            relay,
            claimed.slug.clone(),
            claimed.tunnel_secret.clone(),
            server.tunnel_server_handle(),
        );
        let _ = writeln!(io::stderr(), "earshot-mcp tunnel connected!");
        let _ = writeln!(io::stderr(), "MCP endpoint: {}", claimed.mcp_url);
        let _ = writeln!(io::stderr(), "OAuth Access Code: {code}");
        loop {
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
    }

    if let Some(bind_arg) = http_bind {
        let saved: AppSettingsState = std::fs::read(dir.join("settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let bind = if bind_arg.is_empty() {
            let port = if saved.remote_mcp_port == 0 {
                DEFAULT_REMOTE_MCP_PORT
            } else {
                saved.remote_mcp_port
            };
            format!("127.0.0.1:{port}")
        } else {
            bind_arg
        };
        let pub_url = public_url.unwrap_or(saved.remote_mcp_public_url);
        let code = access_code
            .filter(|c| !c.trim().is_empty())
            .or_else(|| {
                (!saved.remote_mcp_access_code.trim().is_empty())
                    .then_some(saved.remote_mcp_access_code)
            })
            .unwrap_or_else(generate_access_code);

        if let Err(err) = run_http_server_blocking(dir, &bind, &pub_url, &code) {
            let _ = writeln!(io::stderr(), "earshot-mcp: {err}");
            std::process::exit(1);
        }
        return;
    }

    let mut library = NotesLibrary::new(&dir);
    let actions = ActionLibrary::new(dir.join("Actions"));

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = io::BufReader::new(stdin.lock());
    let mut writer = stdout.lock();
    let mut line = String::new();

    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break, // EOF
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Some(reply) = handle_line(trimmed, &mut library, &actions) {
                    if let Ok(encoded) = serde_json::to_string(&reply) {
                        if writeln!(writer, "{encoded}").is_err() || writer.flush().is_err() {
                            break;
                        }
                    }
                }
            }
            Err(_) => break,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn usage_and_exit() -> ! {
    let _ = io::stderr().write_all(
        b"usage: earshot-mcp [--data-dir <dir>] [--http [127.0.0.1:8787] --public-url <https://...> --access-code <code>]\nA stdio or Streamable HTTP + OAuth 2.1 MCP server for NN Earshot.\n",
    );
    std::process::exit(64);
}
