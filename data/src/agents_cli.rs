//! Headless `ClaudeCLI` (`claude -p`) runner and `AgentConnections` / `AgentSetup` MCP installer.

use base64::Engine;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
#[cfg(not(target_arch = "wasm32"))]
use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const SERVER_NAME: &str = "earshot";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppPlacement {
    Ok,
    Translocated,
    OutsideApplications,
}

impl AppPlacement {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Translocated => "translocated",
            Self::OutsideApplications => "outsideApplications",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentStatus {
    Missing,
    NotConnected,
    Connected,
    ConnectedElsewhere,
    Plugin,
    Updating,
}

impl AgentStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Plugin => "plugin",
            Self::Updating => "updating",
            Self::Missing => "missing",
            Self::NotConnected => "notConnected",
            Self::Connected => "connected",
            Self::ConnectedElsewhere => "connectedElsewhere",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Plugin => "Plugin installed",
            Self::Updating => "Updating plugin…",
            Self::Missing => "Not installed on this Mac",
            Self::NotConnected => "Not connected",
            Self::Connected => "Connected",
            Self::ConnectedElsewhere => "Connected to another copy of Earshot",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentKind {
    ClaudeCode,
    Codex,
    Cursor,
    VsCode,
    ClaudeDesktop,
}

impl AgentKind {
    pub const ALL: [Self; 5] = [
        Self::ClaudeCode,
        Self::Codex,
        Self::Cursor,
        Self::VsCode,
        Self::ClaudeDesktop,
    ];

    pub fn from_id(s: &str) -> Option<Self> {
        match s {
            "claudeCode" => Some(Self::ClaudeCode),
            "codex" => Some(Self::Codex),
            "cursor" => Some(Self::Cursor),
            "vsCode" => Some(Self::VsCode),
            "claudeDesktop" => Some(Self::ClaudeDesktop),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claudeCode",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
            Self::VsCode => "vsCode",
            Self::ClaudeDesktop => "claudeDesktop",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Cursor => "Cursor",
            Self::VsCode => "VS Code",
            Self::ClaudeDesktop => "Claude Desktop",
        }
    }

    pub fn can_remove(self) -> bool {
        matches!(self, Self::ClaudeCode | Self::Codex)
    }
}

/// encodeURIComponent allowed punctuation: `- _ . ! ~ * ' ( )`
const VSCODE_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

pub struct AgentSetup;

impl AgentSetup {
    pub fn placement(app: &Path, home: &Path) -> AppPlacement {
        let path_str = app.to_string_lossy();
        if path_str.contains("/AppTranslocation/") {
            return AppPlacement::Translocated;
        }
        let home_apps = format!(
            "{}/Applications/",
            home.to_string_lossy().trim_end_matches('/')
        );
        if path_str.starts_with("/Applications/") || path_str.starts_with(&home_apps) {
            AppPlacement::Ok
        } else {
            AppPlacement::OutsideApplications
        }
    }

    /// Resolves the bundled `earshot-mcp` helper inside `app` (`Contents/Helpers/mcp/earshot-mcp`
    /// when packaged via Exact `host.macos.resources`, falling back to `Contents/MacOS/earshot-mcp`).
    pub fn helper(app: &Path) -> PathBuf {
        let exact_helper = app.join("Contents/Helpers/mcp/earshot-mcp");
        if exact_helper.exists() {
            return exact_helper;
        }
        app.join("Contents/MacOS/earshot-mcp")
    }

    pub fn claude_add(helper: &Path) -> Vec<String> {
        vec![
            "mcp".into(),
            "add".into(),
            "--scope".into(),
            "user".into(),
            SERVER_NAME.into(),
            "--".into(),
            helper.to_string_lossy().into_owned(),
        ]
    }

    pub fn claude_get() -> Vec<String> {
        vec!["mcp".into(), "get".into(), SERVER_NAME.into()]
    }

    pub fn claude_remove() -> Vec<String> {
        vec![
            "mcp".into(),
            "remove".into(),
            "--scope".into(),
            "user".into(),
            SERVER_NAME.into(),
        ]
    }

    pub fn codex_add(helper: &Path) -> Vec<String> {
        vec![
            "mcp".into(),
            "add".into(),
            SERVER_NAME.into(),
            "--".into(),
            helper.to_string_lossy().into_owned(),
        ]
    }

    pub fn codex_get() -> Vec<String> {
        vec!["mcp".into(), "get".into(), SERVER_NAME.into()]
    }

    pub fn codex_remove() -> Vec<String> {
        vec!["mcp".into(), "remove".into(), SERVER_NAME.into()]
    }

    pub fn cursor_url(helper: &Path) -> String {
        let json = serde_json::json!({ "command": helper.to_string_lossy() }).to_string();
        let b64 = base64::engine::general_purpose::STANDARD.encode(json.as_bytes());
        let encoded = utf8_percent_encode(&b64, NON_ALPHANUMERIC).to_string();
        format!(
            "cursor://anysphere.cursor-deeplink/mcp/install?name={SERVER_NAME}&config={encoded}"
        )
    }

    pub fn vscode_url(helper: &Path) -> String {
        let val = serde_json::json!({
            "command": helper.to_string_lossy(),
            "name": SERVER_NAME,
        });
        let sorted = crate::voice_actions::sort_json_keys(val);
        let json = serde_json::to_string(&sorted).unwrap_or_default();
        let encoded = utf8_percent_encode(&json, VSCODE_ENCODE_SET).to_string();
        format!("vscode:mcp/install?{encoded}")
    }

    pub fn json_config(helper: &Path) -> String {
        let val = serde_json::json!({
            "mcpServers": {
                SERVER_NAME: {
                    "command": helper.to_string_lossy()
                }
            }
        });
        serde_json::to_string_pretty(&val).unwrap_or_default()
    }

    pub fn command(helper: &Path) -> String {
        format!("\"{}\"", helper.to_string_lossy())
    }

    pub fn mcpb_status(installations: &[u8]) -> AgentStatus {
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(installations) else {
            return AgentStatus::NotConnected;
        };
        let Some(ext) = val.get("extensions").and_then(|e| e.as_object()) else {
            return AgentStatus::NotConnected;
        };
        let suffix = format!(".{SERVER_NAME}");
        if ext
            .keys()
            .any(|id| id == SERVER_NAME || id.ends_with(&suffix))
        {
            AgentStatus::Connected
        } else {
            AgentStatus::NotConnected
        }
    }

    pub fn status_of_config(text: &str, helper: &Path) -> AgentStatus {
        let mentions = |path: &Path| {
            let p = path.to_string_lossy();
            text.contains(p.as_ref())
                || text.contains(&p.replace('\\', "\\\\"))
                || text.contains(&p.replace('/', "\\/"))
        };
        // Older client registrations point at the compatibility link in MacOS.
        // Count that path only when it actually resolves to this app's helper.
        let legacy = helper
            .ancestors()
            .nth(3)
            .map(|contents| contents.join("MacOS/earshot-mcp"));
        if mentions(helper)
            || legacy.is_some_and(|path| {
                mentions(&path)
                    && std::fs::canonicalize(path).is_ok_and(|target| {
                        std::fs::canonicalize(helper).is_ok_and(|current| target == current)
                    })
            })
        {
            AgentStatus::Connected
        } else if text.contains("earshot-mcp") {
            AgentStatus::ConnectedElsewhere
        } else {
            AgentStatus::NotConnected
        }
    }
}

// MARK: - ClaudeCLI

#[derive(Debug, Clone)]
pub struct ClaudeCLI {
    pub executable: PathBuf,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Deserialize)]
struct ClaudeJsonResult {
    #[serde(default)]
    is_error: bool,
    #[serde(default)]
    result: Option<String>,
}

impl ClaudeCLI {
    pub fn locate() -> Option<Self> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            // Under automated Exact test drives, avoid depending on developer's host CLI install state
            // unless `EARSHOT_INTEGRATION=1` is explicitly set.
            if std::env::var_os("EXACT_AGENT").is_some()
                && std::env::var("EARSHOT_INTEGRATION").as_deref() != Ok("1")
            {
                return None;
            }
            use std::sync::{Mutex, OnceLock};
            use std::time::{Duration, Instant};
            static CACHE: OnceLock<Mutex<(Instant, Option<PathBuf>)>> = OnceLock::new();
            let cell = CACHE.get_or_init(|| {
                Mutex::new((
                    Instant::now()
                        .checked_sub(Duration::from_secs(60))
                        .unwrap_or_else(Instant::now),
                    None,
                ))
            });
            if let Ok(mut g) = cell.lock() {
                if g.0.elapsed() < Duration::from_secs(30) {
                    return g.1.clone().map(|executable| Self { executable });
                }
                let home = std::env::var("HOME").unwrap_or_default();
                let candidates = [
                    PathBuf::from(format!("{home}/.local/bin/claude")),
                    PathBuf::from(format!("{home}/.claude/local/claude")),
                    PathBuf::from("/opt/homebrew/bin/claude"),
                    PathBuf::from("/usr/local/bin/claude"),
                ];
                let found = if cfg!(windows) {
                    locate_cli("claude", &std::env::home_dir().unwrap_or_default())
                } else {
                    candidates.into_iter().find(|p| is_executable(p))
                };
                *g = (Instant::now(), found.clone());
                return found.map(|executable| Self { executable });
            }
            None
        }
        #[cfg(target_arch = "wasm32")]
        {
            None
        }
    }

    pub fn arguments(model: &str, effort: &str, system: &str) -> Vec<String> {
        vec![
            "-p".into(),
            "--model".into(),
            model.into(),
            "--effort".into(),
            effort.into(),
            "--output-format".into(),
            "json".into(),
            "--system-prompt".into(),
            system.into(),
            "--tools".into(),
            "".into(),
            "--strict-mcp-config".into(),
            "--disable-slash-commands".into(),
            "--no-session-persistence".into(),
            "--settings".into(),
            r#"{"disableAllHooks":true}"#.into(),
        ]
    }

    pub fn run_sync(
        &self,
        model: &str,
        effort: &str,
        system: &str,
        input: &str,
        timeout_secs: u64,
    ) -> Result<String, String> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let cwd = safe_temp_dir();
            let mut envs = cli_environment(&self.executable, &cwd);
            envs.push(("CLAUDE_CODE_DISABLE_CLAUDE_MDS".into(), "1".into()));
            envs.push(("CLAUDE_CODE_DISABLE_AUTO_MEMORY".into(), "1".into()));
            let out = run_subprocess(
                &self.executable,
                &Self::arguments(model, effort, system),
                Some(&envs),
                Some(&cwd),
                input.as_bytes(),
                timeout_secs,
            )?;
            let parsed: ClaudeJsonResult = serde_json::from_slice(&out.stdout)
                .map_err(|_| format!("Claude: {}", out.message()))?;
            if parsed.is_error || out.status != 0 {
                return Err(format!(
                    "Claude: {}",
                    parsed
                        .result
                        .unwrap_or_else(|| format!("exit {}", out.status))
                ));
            }
            let text = parsed
                .result
                .ok_or_else(|| format!("Claude: exit {}", out.status))?;
            Ok(text.trim().to_string())
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (model, effort, system, input, timeout_secs);
            Err("Claude Code CLI is unavailable in web preview.".to_string())
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn safe_temp_dir() -> PathBuf {
    let env_tmp = std::env::temp_dir();
    if env_tmp.is_dir() {
        return env_tmp;
    }
    let fallback = PathBuf::from("/tmp");
    if fallback.is_dir() {
        return fallback;
    }
    PathBuf::from("/")
}

#[cfg(not(target_arch = "wasm32"))]
pub struct SubprocessOutput {
    pub status: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[cfg(not(target_arch = "wasm32"))]
impl SubprocessOutput {
    pub fn message(&self) -> String {
        let bytes = if self.stderr.is_empty() {
            &self.stdout
        } else {
            &self.stderr
        };
        let text = String::from_utf8_lossy(bytes).trim().to_string();
        if text.is_empty() {
            format!("exit {}", self.status)
        } else {
            text
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn run_subprocess(
    executable: &Path,
    args: &[String],
    envs: Option<&[(String, String)]>,
    cwd: Option<&Path>,
    input: &[u8],
    timeout_secs: u64,
) -> Result<SubprocessOutput, String> {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let mut cmd = Command::new(executable);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(env_list) = envs {
        cmd.env_clear();
        for (k, v) in env_list {
            cmd.env(k, v);
        }
    }
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }

    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let mut stdout_pipe = child.stdout.take().unwrap();
    let mut stderr_pipe = child.stderr.take().unwrap();

    // Drain stdout and stderr concurrently BEFORE writing stdin so large inputs (>64KB pipe
    // buffer) can never deadlock, and use bounded channels so an inherited grandchild FD can
    // never hang after the child exits.
    let (out_tx, out_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout_pipe.read_to_end(&mut buf);
        let _ = out_tx.send(buf);
    });
    let (err_tx, err_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr_pipe.read_to_end(&mut buf);
        let _ = err_tx.send(buf);
    });

    if let Some(mut stdin) = child.stdin.take() {
        let payload = input.to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&payload);
            drop(stdin);
        });
    }

    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(st) => break st.code().unwrap_or(-1),
            None => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("The CLI took too long to respond.".to_string());
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    };

    let stdout = out_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default();
    let stderr = err_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default();
    Ok(SubprocessOutput {
        status,
        stdout,
        stderr,
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).is_ok_and(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

// MARK: - Live Agent Connection Operations

pub fn current_app_and_helper() -> (PathBuf, PathBuf, AppPlacement) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let home = std::env::home_dir().unwrap_or_default();
        let app = crate::macos_ffi::current_app_bundle_path()
            .unwrap_or_else(|| PathBuf::from("/Applications/NN Earshot.app"));
        #[cfg(windows)]
        let helper = app.join("earshot-mcp.exe");
        #[cfg(not(windows))]
        let helper = AgentSetup::helper(&app);
        let placement = if cfg!(windows) || std::env::var_os("EXACT_AGENT").is_some() {
            AppPlacement::Ok
        } else {
            AgentSetup::placement(&app, &home)
        };
        (app, helper, placement)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let app = PathBuf::from("/Applications/NN Earshot.app");
        let helper = app.join("Contents/MacOS/earshot-mcp");
        (app, helper, AppPlacement::Ok)
    }
}

pub fn probe_all_agents(helper: &Path) -> Vec<(AgentKind, AgentStatus)> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if std::env::var_os("EXACT_AGENT").is_some() {
            return AgentKind::ALL
                .into_iter()
                .map(|a| (a, AgentStatus::NotConnected))
                .collect();
        }
        let home = std::env::home_dir().unwrap_or_default();
        std::thread::scope(|scope| {
            let handles: Vec<_> = AgentKind::ALL
                .into_iter()
                .map(|agent| {
                    let h_ref = helper;
                    let home_ref = &home;
                    scope.spawn(move || (agent, probe_single_agent(agent, h_ref, home_ref)))
                })
                .collect();
            handles
                .into_iter()
                .map(|jh| {
                    jh.join()
                        .unwrap_or((AgentKind::ClaudeCode, AgentStatus::Missing))
                })
                .collect()
        })
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = helper;
        AgentKind::ALL
            .into_iter()
            .map(|a| (a, AgentStatus::NotConnected))
            .collect()
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn probe_single_agent(agent: AgentKind, helper: &Path, home: &Path) -> AgentStatus {
    match agent {
        AgentKind::ClaudeCode => {
            let Some(cli) = ClaudeCLI::locate() else {
                return AgentStatus::Missing;
            };
            if crate::agent_plugins::has_plugin(agent, &cli.executable, home) {
                return AgentStatus::Plugin;
            }
            match run_subprocess(
                &cli.executable,
                &AgentSetup::claude_get(),
                None,
                Some(home),
                b"",
                15,
            ) {
                Ok(out) if out.status == 0 => {
                    AgentSetup::status_of_config(&String::from_utf8_lossy(&out.stdout), helper)
                }
                _ => AgentStatus::NotConnected,
            }
        }
        AgentKind::Codex => {
            let Some(codex) = locate_codex(home) else {
                return AgentStatus::Missing;
            };
            if crate::agent_plugins::has_plugin(agent, &codex, home) {
                return AgentStatus::Plugin;
            }
            match run_subprocess(&codex, &AgentSetup::codex_get(), None, Some(home), b"", 15) {
                Ok(out) if out.status == 0 => {
                    AgentSetup::status_of_config(&String::from_utf8_lossy(&out.stdout), helper)
                }
                _ => AgentStatus::NotConnected,
            }
        }
        AgentKind::Cursor => {
            if !crate::macos_ffi::has_app_for_url_scheme("cursor://") {
                return AgentStatus::Missing;
            }
            let cfg = home.join(".cursor/mcp.json");
            match std::fs::read_to_string(cfg) {
                Ok(text) => AgentSetup::status_of_config(&text, helper),
                Err(_) => AgentStatus::NotConnected,
            }
        }
        AgentKind::VsCode => {
            if !crate::macos_ffi::has_app_for_url_scheme("vscode:") {
                return AgentStatus::Missing;
            }
            let cfg = client_data(home).join("Code/User/mcp.json");
            match std::fs::read_to_string(cfg) {
                Ok(text) => AgentSetup::status_of_config(&text, helper),
                Err(_) => AgentStatus::NotConnected,
            }
        }
        AgentKind::ClaudeDesktop => {
            if crate::macos_ffi::url_for_app_bundle_id("com.anthropic.claudefordesktop").is_none() {
                return AgentStatus::Missing;
            }
            let inst = client_data(home).join("Claude/extensions-installations.json");
            match std::fs::read(inst) {
                Ok(bytes) => AgentSetup::mcpb_status(&bytes),
                Err(_) => AgentStatus::NotConnected,
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn client_data(home: &Path) -> PathBuf {
    if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Roaming"))
    } else {
        home.join("Library/Application Support")
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn locate_codex(home: &Path) -> Option<PathBuf> {
    locate_cli("codex", home)
}

// Finder gives apps a minimal PATH. Use the same directories for lookup and
// launch so that scripts with e.g. #!/usr/bin/env node can find their runtime.
#[cfg(not(target_arch = "wasm32"))]
fn cli_dirs(home: &Path) -> Vec<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin:/usr/sbin:/sbin".into());
    let mut dirs: Vec<_> = std::env::split_paths(&path)
        .filter(|p| p.is_absolute())
        .collect();
    if home.is_absolute() {
        dirs.extend([
            home.join(".local/bin"),
            home.join(".local/share/mise/shims"),
            home.join(".claude/local"),
            home.join(".bun/bin"),
            home.join(".cargo/bin"),
            home.join(".npm-global/bin"),
        ]);
    }
    if cfg!(windows) {
        dirs.push(client_data(home).join("npm"));
        dirs.push(home.join("AppData/Local/Programs/Ollama"));
        return dirs;
    }
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    dirs
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn locate_cli(name: &str, home: &Path) -> Option<PathBuf> {
    if name.contains('/') || (cfg!(windows) && name.contains('\\')) {
        let path = match name.strip_prefix("~/") {
            Some(rest) => home.join(rest),
            None => PathBuf::from(name),
        };
        return (path.is_absolute() && is_executable(&path)).then_some(path);
    }
    cli_dirs(home).into_iter().find_map(|d| {
        let path = d.join(name);
        if cfg!(windows) && path.extension().is_none() {
            // Prefer native binaries. npm's extensionless wrapper is a Unix shell script.
            return ["exe", "cmd"]
                .into_iter()
                .map(|ext| path.with_extension(ext))
                .find(|p| is_executable(p));
        }
        is_executable(&path).then_some(path)
    })
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn cli_environment(executable: &Path, cwd: &Path) -> Vec<(String, String)> {
    let home = std::env::home_dir().unwrap_or_default();
    let mut dirs = cli_dirs(&home);
    if let Some(parent) = executable.parent() {
        dirs.push(parent.to_owned());
    }
    let mut envs: Vec<_> = std::env::vars().collect();
    if let Ok(path) = std::env::join_paths(dirs) {
        envs.push(("PATH".into(), path.to_string_lossy().into_owned()));
    }
    if !std::env::temp_dir().is_dir() {
        envs.push(("TMPDIR".into(), cwd.to_string_lossy().into_owned()));
    }
    envs
}

pub fn install_agent(
    agent: AgentKind,
    app: &Path,
    helper: &Path,
    already_configured: bool,
) -> Result<(), String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if std::env::var_os("EXACT_AGENT").is_some() {
            return Ok(());
        }
        let home = std::env::home_dir().unwrap_or_default();
        match agent {
            AgentKind::ClaudeCode => {
                let cli = ClaudeCLI::locate().ok_or_else(|| {
                    "Claude Code CLI not found. Install it, or turn off Claude features in Settings."
                        .to_string()
                })?;
                if already_configured {
                    let _ = run_subprocess(
                        &cli.executable,
                        &AgentSetup::claude_remove(),
                        None,
                        Some(&home),
                        b"",
                        30,
                    );
                }
                let out = run_subprocess(
                    &cli.executable,
                    &AgentSetup::claude_add(helper),
                    None,
                    Some(&home),
                    b"",
                    30,
                )?;
                if out.status != 0 {
                    return Err(out.message());
                }
                Ok(())
            }
            AgentKind::Codex => {
                let codex =
                    locate_codex(&home).ok_or_else(|| "Codex CLI not found.".to_string())?;
                if already_configured {
                    let _ = run_subprocess(
                        &codex,
                        &AgentSetup::codex_remove(),
                        None,
                        Some(&home),
                        b"",
                        30,
                    );
                }
                let out = run_subprocess(
                    &codex,
                    &AgentSetup::codex_add(helper),
                    None,
                    Some(&home),
                    b"",
                    30,
                )?;
                if out.status != 0 {
                    return Err(out.message());
                }
                Ok(())
            }
            AgentKind::Cursor => crate::macos_ffi::open_url_str(&AgentSetup::cursor_url(helper)),
            AgentKind::VsCode => crate::macos_ffi::open_url_str(&AgentSetup::vscode_url(helper)),
            AgentKind::ClaudeDesktop => {
                let candidates = [
                    app.join("NN Earshot.mcpb"),
                    app.join("Contents/Resources/mcpb/NN Earshot.mcpb"),
                    app.join("Contents/Resources/NN Earshot.mcpb"),
                    PathBuf::from("bundle-resources/NN Earshot.mcpb"),
                ];
                let bundle = candidates.into_iter().find(|p| p.exists()).ok_or_else(|| {
                    "This copy of Earshot is missing its Claude Desktop extension.".to_string()
                })?;
                crate::macos_ffi::open_file_or_app(&bundle)
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (agent, app, helper, already_configured);
        Ok(())
    }
}

pub fn remove_agent(agent: AgentKind) -> Result<(), String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if std::env::var_os("EXACT_AGENT").is_some() {
            return Ok(());
        }
        let home = std::env::home_dir().unwrap_or_default();
        match agent {
            AgentKind::ClaudeCode => {
                let cli =
                    ClaudeCLI::locate().ok_or_else(|| "Claude Code CLI not found.".to_string())?;
                let out = run_subprocess(
                    &cli.executable,
                    &AgentSetup::claude_remove(),
                    None,
                    Some(&home),
                    b"",
                    30,
                )?;
                if out.status != 0 {
                    return Err(out.message());
                }
                Ok(())
            }
            AgentKind::Codex => {
                let codex =
                    locate_codex(&home).ok_or_else(|| "Codex CLI not found.".to_string())?;
                let out = run_subprocess(
                    &codex,
                    &AgentSetup::codex_remove(),
                    None,
                    Some(&home),
                    b"",
                    30,
                )?;
                if out.status != 0 {
                    return Err(out.message());
                }
                Ok(())
            }
            AgentKind::Cursor | AgentKind::VsCode | AgentKind::ClaudeDesktop => Ok(()),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = agent;
        Ok(())
    }
}

pub fn list_system_shortcuts() -> Vec<String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if std::env::var_os("EXACT_AGENT").is_some() || cfg!(test) {
            return vec!["Morning Standup".into(), "Focus Mode".into()];
        }
        if cfg!(windows) {
            return crate::macos_ffi::installed_apps_with_bundle_ids()
                .into_iter()
                .map(|(_, name)| name)
                .collect();
        }
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Mutex, OnceLock};
        use std::time::{Duration, Instant};

        static CACHE: OnceLock<Mutex<(Option<Instant>, Vec<String>)>> = OnceLock::new();
        static REFRESHING: AtomicBool = AtomicBool::new(false);

        let cell = CACHE.get_or_init(|| Mutex::new((None, Vec::new())));
        let (stale, cached) = cell
            .lock()
            .map(|g| {
                let stale = g.0.is_none_or(|t| t.elapsed() >= Duration::from_secs(120));
                (stale, g.1.clone())
            })
            .unwrap_or((false, Vec::new()));

        if stale && !REFRESHING.swap(true, Ordering::SeqCst) {
            let _ = std::thread::Builder::new()
                .name("earshot-shortcuts-list".into())
                .spawn(move || {
                    let shortcuts = Path::new("/usr/bin/shortcuts");
                    let list = if shortcuts.exists() {
                        match run_subprocess(shortcuts, &["list".into()], None, None, b"", 5) {
                            Ok(out) if out.status == 0 => {
                                let mut v: Vec<String> = String::from_utf8_lossy(&out.stdout)
                                    .lines()
                                    .map(|l| l.trim().to_string())
                                    .filter(|l| !l.is_empty())
                                    .collect();
                                v.sort();
                                v
                            }
                            _ => Vec::new(),
                        }
                    } else {
                        Vec::new()
                    };
                    if let Ok(mut g) = cell.lock() {
                        *g = (Some(Instant::now()), list);
                    }
                    REFRESHING.store(false, Ordering::SeqCst);
                });
        }
        cached
    }
    #[cfg(target_arch = "wasm32")]
    {
        vec!["Morning Standup".into(), "Focus Mode".into()]
    }
}
