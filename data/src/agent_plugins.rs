//! Claude Code and Codex share one local marketplace bundled in the signed Mac app.
use crate::agents_cli::{cli_environment, run_subprocess, AgentKind, AgentStatus};
use crate::{EarshotData, EarshotStore};
use std::path::Path;
use std::sync::Arc;

const PLUGIN: &str = "earshot@noisyneighbor-earshot";
const MARKET: &str = "noisyneighbor-earshot";

fn plugin_command(exe: &Path, home: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let args = args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
    let out = run_subprocess(
        exe,
        &args,
        Some(&cli_environment(exe, home)),
        Some(home),
        b"",
        20,
    )?;
    if out.status != 0 {
        return Err(out.message().chars().take(400).collect());
    }
    Ok(out.stdout)
}

fn installed(kind: AgentKind, output: &[u8]) -> bool {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(output) else {
        return false;
    };
    let entries = match kind {
        AgentKind::ClaudeCode => &value,
        AgentKind::Codex => &value["installed"],
        _ => return false,
    };
    entries.as_array().is_some_and(|rows| {
        rows.iter().any(|row| match kind {
            AgentKind::ClaudeCode => row["id"] == PLUGIN && row["scope"] == "user",
            AgentKind::Codex => row["pluginId"] == PLUGIN,
            _ => false,
        })
    })
}

pub(crate) fn has_plugin(kind: AgentKind, exe: &Path, home: &Path) -> bool {
    let mut args = vec!["plugin", "list", "--json"];
    if kind == AgentKind::Codex {
        args.extend(["--marketplace", MARKET]);
    }
    plugin_command(exe, home, &args).is_ok_and(|data| installed(kind, &data))
}

#[cfg(windows)]
fn windows_catalog(app: &Path) -> Result<std::path::PathBuf, String> {
    // Both clients cache plugins. Write a stable absolute command path without
    // modifying the extracted app or relying on client-specific substitutions.
    fn copy_catalog(from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            let dest = to.join(entry.file_name());
            let kind = entry.file_type()?;
            if kind.is_dir() {
                copy_catalog(&entry.path(), &dest)?;
            } else if kind.is_file() {
                std::fs::copy(entry.path(), dest)?;
            }
        }
        Ok(())
    }
    let helper = app.join("earshot-mcp.exe");
    if !helper.is_file() {
        return Err("The Earshot MCP helper is missing.".into());
    }
    let catalog = crate::notes_index::NotesLibrary::data_directory().join("agent-plugins");
    copy_catalog(&app.join("agent-plugins"), &catalog).map_err(|e| e.to_string())?;
    let config = crate::agents_cli::AgentSetup::json_config(&helper);
    std::fs::write(catalog.join("plugins/earshot/.mcp.json"), config).map_err(|e| e.to_string())?;
    Ok(catalog)
}

fn change_plugin(kind: AgentKind, install: bool, app: &Path) -> Result<(), String> {
    let name = match kind {
        AgentKind::ClaudeCode => "claude",
        AgentKind::Codex => "codex",
        _ => return Err("Unsupported plugin host.".into()),
    };
    let home = std::env::home_dir().ok_or("Home folder unavailable.")?;
    let home = Path::new(&home);
    let exe = crate::agents_cli::locate_cli(name, home)
        .ok_or("Update or install the agent CLI first.")?;
    let run = |args: &[&str]| plugin_command(&exe, home, args);
    if install {
        #[cfg(windows)]
        let catalog = windows_catalog(app)?;
        #[cfg(not(windows))]
        let catalog = app.join("Contents/Resources/mcpb/agent-plugins");
        if !catalog.join("plugins/earshot/.mcp.json").is_file() {
            return Err("This build is missing the Earshot plugin catalog.".into());
        }
        if !cfg!(windows)
            && !Path::new("/Applications/NN Earshot.app/Contents/Helpers/mcp/earshot-mcp").is_file()
        {
            return Err("Move NN Earshot to /Applications before installing the plugin.".into());
        }
        run(&[
            "plugin",
            "marketplace",
            "add",
            catalog.to_str().ok_or("Invalid app path.")?,
        ])?;
        let verb = if kind == AgentKind::Codex {
            "add"
        } else {
            "install"
        };
        run(&["plugin", verb, PLUGIN])?;
    } else if kind == AgentKind::ClaudeCode {
        run(&["plugin", "uninstall", PLUGIN, "--keep-data"])?;
    } else {
        run(&["plugin", "remove", PLUGIN])?;
    }
    Ok(())
}

impl EarshotData {
    pub(crate) fn change_agent_plugin(
        &self,
        store: &mut EarshotStore,
        kind: AgentKind,
        install: bool,
    ) {
        let old = store.agent_statuses[&kind];
        let (app, _, _) = crate::agents_cli::current_app_and_helper();
        let shared = Arc::clone(&self.store);
        let changed = Arc::clone(&self.changed);
        store.agent_error.clear();
        store.agent_statuses.insert(kind, AgentStatus::Updating);
        let started = std::thread::Builder::new()
            .name("earshot-plugin".into())
            .spawn(move || {
                let result = change_plugin(kind, install, &app);
                if let Ok(mut guard) = shared.lock() {
                    if let Some(store) = guard.as_mut() {
                        let status = match result {
                            Ok(()) if install => AgentStatus::Plugin,
                            Ok(()) => AgentStatus::NotConnected,
                            Err(e) => {
                                store.agent_error = format!("{}: {e}", kind.name());
                                old
                            }
                        };
                        store.agent_statuses.insert(kind, status);
                    }
                }
                Self::notify_changed(&changed);
            });
        if let Err(e) = started {
            store.agent_statuses.insert(kind, old);
            store.agent_error = e.to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_detects_our_installed_user_plugin() {
        assert!(installed(
            AgentKind::ClaudeCode,
            br#"[{"id":"earshot@noisyneighbor-earshot","scope":"user"}]"#
        ));
        assert!(!installed(
            AgentKind::ClaudeCode,
            br#"[{"id":"earshot@noisyneighbor-earshot","scope":"project"}]"#
        ));
        assert!(installed(
            AgentKind::Codex,
            br#"{"installed":[{"pluginId":"earshot@noisyneighbor-earshot"}]}"#
        ));
        assert!(!installed(
            AgentKind::Codex,
            br#"{"available":[{"pluginId":"earshot@noisyneighbor-earshot"}]}"#
        ));
        assert!(!installed(AgentKind::Codex, b"bad json"));
    }
}
