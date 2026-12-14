//! User-initiated agent setup. Transport readiness, client authorization and
//! helper health are separate signals. No access code is passed to a client.
#[cfg(not(target_arch = "wasm32"))]
use crate::agents_cli::AgentKind;
use crate::{EarshotData, EarshotStore};

impl EarshotData {
    pub(crate) fn agent_connection(&self, store: &mut EarshotStore, action: &str, target: &str) {
        if store.agent_busy {
            return;
        }
        store.agent_error.clear();
        store.agent_feedback.clear();
        if action == "close" {
            store.cloud_setup.clear();
            return;
        }
        let simulated =
            cfg!(any(test, target_arch = "wasm32")) || std::env::var_os("EXACT_AGENT").is_some();
        if simulated {
            match action {
                "connect" => {
                    store.cloud_setup = if matches!(target, "claude" | "manual") {
                        "manual"
                    } else {
                        "other"
                    }
                    .into()
                }
                "disconnect" => store.cloud_setup.clear(),
                "test" => store.agent_feedback = "Connection verified.".into(),
                _ => {}
            }
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.run_connection(store, action, target);
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use crate::agents_cli::{self, cli_environment, run_subprocess, AgentStatus};
    use crate::{macos_ffi, mcp_remote, mcp_tunnel};
    use std::path::Path;
    use std::sync::Arc;

    const CLAUDE_SETUP: &str = "https://claude.ai/customize/connectors";

    fn register_claude(endpoint: &str) -> bool {
        let Some(home) = std::env::home_dir() else {
            return false;
        };
        let home = Path::new(&home);
        let Some(cli) = agents_cli::locate_cli("claude", home) else {
            return false;
        };
        let args = ["mcp", "add", "--web", "Earshot", endpoint].map(String::from);
        run_subprocess(
            &cli,
            &args,
            Some(&cli_environment(&cli, home)),
            Some(home),
            b"",
            25,
        )
        .is_ok_and(|out| out.status == 0)
    }

    fn test_local(kind: AgentKind, helper: &Path) -> Result<(AgentStatus, String), String> {
        let home = std::env::home_dir().ok_or("Missing home directory.")?;
        let status = agents_cli::probe_single_agent(kind, helper, Path::new(&home));
        if !matches!(status, AgentStatus::Connected | AgentStatus::Plugin) {
            return Ok((
                status,
                format!(
                    "{}: {}. Finish setup in the client, then test again.",
                    kind.name(),
                    status.label()
                ),
            ));
        }
        let executable = if !cfg!(windows) && status == AgentStatus::Plugin {
            Path::new("/Applications/NN Earshot.app/Contents/Helpers/mcp/earshot-mcp")
        } else {
            helper
        };
        let request = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\",\"params\":{}}\n";
        let result = run_subprocess(executable, &[], None, None, request, 5)?;
        let response: serde_json::Value =
            serde_json::from_slice(&result.stdout).unwrap_or_default();
        if result.status != 0
            || !response["result"]["tools"]
                .as_array()
                .is_some_and(|tools| tools.iter().any(|t| t["name"] == "search_notes"))
        {
            return Err(
                "Earshot’s helper did not respond. Reinstall the app and reconnect.".into(),
            );
        }
        Ok((
            status,
            format!("{} is configured. Earshot’s helper responded.", kind.name()),
        ))
    }

    impl EarshotData {
        // Inspect only the selected client's local registration while the
        // user approves its native install sheet. Never run CLI probes here.
        pub(crate) fn observe_local_install(&self, kind: AgentKind) {
            if !matches!(
                kind,
                AgentKind::ClaudeDesktop | AgentKind::Cursor | AgentKind::VsCode
            ) {
                return;
            }
            let Some(home) = std::env::home_dir() else {
                return;
            };
            let (_, helper, _) = agents_cli::current_app_and_helper();
            let shared = Arc::clone(&self.store);
            let changed = Arc::clone(&self.changed);
            let _ = std::thread::Builder::new()
                .name("earshot-client-approval".into())
                .spawn(move || {
                    for _ in 0..30 {
                        std::thread::sleep(std::time::Duration::from_secs(1));
                        if agents_cli::probe_single_agent(kind, &helper, Path::new(&home))
                            == AgentStatus::Connected
                        {
                            if let Ok(mut guard) = shared.lock() {
                                if let Some(st) = guard.as_mut() {
                                    st.agent_statuses.insert(kind, AgentStatus::Connected);
                                }
                            }
                            Self::notify_changed(&changed);
                            break;
                        }
                    }
                });
        }

        pub(super) fn run_connection(&self, store: &mut EarshotStore, action: &str, target: &str) {
            if action == "disconnect" {
                match mcp_remote::disconnect_client(target, store.root_dir.as_deref()) {
                    Ok(()) => {
                        store.cloud_setup.clear();
                        store.agent_feedback =
                            "Access revoked. Remove the connector in the client too.".into();
                    }
                    Err(e) => store.agent_error = e,
                }
                return;
            }
            let local = AgentKind::from_id(target);
            if !(matches!(
                (action, target),
                ("connect", "claude" | "manual" | "other") | ("test", "remote")
            ) || action == "test" && local.is_some())
            {
                store.agent_error = "Unknown agent.".into();
                return;
            }
            let setup = action == "connect";
            let endpoint = if store.settings.remote_mcp_use_custom_url {
                mcp_remote::normalize_public_origin(&store.settings.remote_mcp_public_url)
            } else {
                mcp_tunnel::tunnel_public_origin(&store.settings.remote_mcp_tunnel_slug)
            };
            if local.is_none()
                && (!store.settings.remote_mcp_enabled
                    || !endpoint.starts_with("https://")
                    || endpoint.chars().any(char::is_whitespace))
            {
                store.agent_error =
                    "Check the public HTTPS address in Advanced or use the built-in connection."
                        .into();
                return;
            }
            let shared = Arc::clone(&self.store);
            let changed = Arc::clone(&self.changed);
            let (_, helper, _) = agents_cli::current_app_and_helper();
            let target = target.to_owned();
            store.agent_busy = true;
            if setup {
                store.cloud_setup = "opening".into();
            }
            let result = std::thread::Builder::new()
                .name("earshot-connect".into())
                .spawn(move || {
                    let mut stage = None;
                    let mut detected = None;
                    let outcome = if let Some(kind) = local {
                        test_local(kind, &helper).map(|(status, text)| {
                            detected = Some((kind, status));
                            text
                        })
                    } else if setup {
                        let url = mcp_remote::mcp_endpoint_url(&endpoint);
                        let registered = target == "claude" && register_claude(&url);
                        if !registered {
                            macos_ffi::copy_to_pasteboard(&url);
                        }
                        stage = Some(if registered {
                            "registered"
                        } else if target == "other" {
                            "other"
                        } else {
                            "manual"
                        });
                        if target == "other" {
                            Ok(String::new())
                        } else {
                            macos_ffi::open_url_str(CLAUDE_SETUP).map(|_| String::new())
                        }
                    } else {
                        mcp_tunnel::test_endpoint(&endpoint).map(|_| {
                            "Earshot is reachable through the cloud connection.".to_string()
                        })
                    };
                    if let Ok(mut guard) = shared.lock() {
                        if let Some(st) = guard.as_mut() {
                            st.agent_busy = false;
                            if let Some((kind, status)) = detected {
                                st.agent_statuses.insert(kind, status);
                            }
                            if let Some(stage) = stage {
                                st.cloud_setup = stage.into();
                            }
                            match outcome {
                                Ok(text) => st.agent_feedback = text,
                                Err(e) => st.agent_error = e,
                            }
                        }
                    }
                    Self::notify_changed(&changed);
                });
            if let Err(e) = result {
                store.agent_busy = false;
                store.cloud_setup.clear();
                store.agent_error = e.to_string();
            }
        }
    }
}
