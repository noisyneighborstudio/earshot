//! Unified `EarshotStore` (disk-backed on live macOS / `--storage`, in-memory on `wasm32` & clean
//! `EXACT_AGENT` tests), persistence compatible with Swift Earshot, and all `dispatchAction` mutations.

use crate::agents_cli::{current_app_and_helper, probe_all_agents, AgentKind, AgentStatus};
use crate::cfa_date::{CfDate, UpperUuid};
use crate::macos_ffi::{self, PermissionState};
use crate::model::{
    DetectedCall, DictionarySuggestionsState, DictionaryText, HistoryEntry, Hotkey, Line, Meeting,
    MeetingKind, MeetingMode, MeetingTitler, PillDock, Speaker, StoredSuggestions, Vocabulary,
};
use crate::voice_actions::{
    atomic_write, ActionEntry, ActionLibrary, InvalidActionFile, Learned, Lesson, RouterQuestion,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettingsState {
    #[serde(default)]
    pub meeting_mode: MeetingMode,
    #[serde(default = "default_summary_cli")]
    pub summary_cli: String,
    #[serde(default)]
    pub summary_model: String,
    #[serde(default)]
    pub summary_args: String,
    #[serde(default)]
    pub summary_prompt: String,
    #[serde(default)]
    pub hotkey: Hotkey,
    #[serde(default = "default_locale")]
    pub locale_identifier: String,
    #[serde(default = "default_true")]
    pub play_sounds: bool,
    #[serde(default = "default_true")]
    pub whisper_dictation: bool,
    #[serde(default)]
    pub note_includes_computer_audio: bool,
    #[serde(default = "default_true")]
    pub auto_captions: bool,
    #[serde(default)]
    pub dictionary_text: String,
    #[serde(default)]
    pub pill_dock: PillDock,
    #[serde(default = "distant_past")]
    pub learned_seen: CfDate,
    #[serde(default)]
    pub remote_mcp_enabled: bool,
    #[serde(default = "default_remote_mcp_port")]
    pub remote_mcp_port: u16,
    #[serde(default)]
    pub remote_mcp_public_url: String,
    #[serde(default)]
    pub remote_mcp_access_code: String,
    #[serde(default)]
    pub remote_mcp_tunnel_slug: String,
    #[serde(default)]
    pub remote_mcp_tunnel_secret: String,
    #[serde(default)]
    pub remote_mcp_use_custom_url: bool,
}

fn default_summary_cli() -> String {
    "claude".to_string()
}
fn default_locale() -> String {
    "en_US".to_string()
}
fn default_true() -> bool {
    true
}
fn default_remote_mcp_port() -> u16 {
    crate::mcp_remote::DEFAULT_REMOTE_MCP_PORT
}
fn distant_past() -> CfDate {
    CfDate::DISTANT_PAST
}

impl Default for AppSettingsState {
    fn default() -> Self {
        Self {
            meeting_mode: MeetingMode::Ask,
            summary_cli: default_summary_cli(),
            summary_model: String::new(),
            summary_args: String::new(),
            summary_prompt: String::new(),
            hotkey: Hotkey::Fn,
            locale_identifier: "en_US".to_string(),
            play_sounds: true,
            whisper_dictation: true,
            note_includes_computer_audio: false,
            auto_captions: true,
            dictionary_text: String::new(),
            pill_dock: PillDock::Bottom,
            learned_seen: CfDate::DISTANT_PAST,
            remote_mcp_enabled: false,
            remote_mcp_port: crate::mcp_remote::DEFAULT_REMOTE_MCP_PORT,
            remote_mcp_public_url: String::new(),
            remote_mcp_access_code: String::new(),
            remote_mcp_tunnel_slug: String::new(),
            remote_mcp_tunnel_secret: String::new(),
            remote_mcp_use_custom_url: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecorderState {
    Idle,
    Recording,
    Summarizing,
}

impl RecorderState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Recording => "recording",
            Self::Summarizing => "summarizing",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RecorderRuntime {
    pub state: RecorderState,
    pub current: Option<Meeting>,
    pub last_error: String,
    pub speaking_now: Vec<String>,
    pub pending_me: Option<String>,
    pub pending_others: Option<String>,
    pub mic_level: f64,
    pub detected_call: Option<DetectedCall>,
    pub call_prompt: Option<DetectedCall>,
}

impl Default for RecorderRuntime {
    fn default() -> Self {
        Self {
            state: RecorderState::Idle,
            current: None,
            last_error: String::new(),
            speaking_now: Vec::new(),
            pending_me: None,
            pending_others: None,
            mic_level: 0.0,
            detected_call: None,
            call_prompt: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayPhase {
    Idle,
    Listening,
    HandsFree,
    Processing,
}

impl OverlayPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Listening => "listening",
            Self::HandsFree => "handsfree",
            Self::Processing => "processing",
        }
    }
}

#[derive(Debug, Clone)]
pub struct OverlayNotice {
    pub kind: String,
    pub text: String,
    pub offer: Option<Lesson>,
    pub learned: Option<Learned>,
    pub edit_file: Option<String>,
    pub options: Vec<String>,
}

impl OverlayNotice {
    pub fn is_interactive(&self) -> bool {
        self.offer.is_some()
            || self.learned.is_some()
            || self.edit_file.is_some()
            || !self.options.is_empty()
    }
}

#[derive(Debug, Clone)]
pub enum SpeechCommand {
    StartDictation {
        #[cfg(windows)]
        whisper: bool,
        locale: String,
        vocab: Vec<String>,
    },
    FinishDictation,
    CancelDictation,
    StartRecording {
        #[cfg(windows)]
        whisper: bool,
        locale: String,
        vocab: Vec<String>,
        computer_audio: bool,
    },
    StopRecording,
}

#[derive(Debug)]
#[cfg_attr(not(windows), derive(Clone))]
pub struct SummarizeJob {
    #[cfg(windows)]
    pub(crate) note: Option<crate::windows_bridge::PendingNote>,
    pub meeting: Meeting,
    pub vocab: Vocabulary,
    pub cli: String,
    pub model: String,
    pub args: String,
    pub prompt: String,
}

#[derive(Debug, Clone)]
pub struct OverlayRuntime {
    pub phase: OverlayPhase,
    pub is_greeting: bool,
    pub is_command: bool,
    pub asking_claude: bool,
    pub level: f64,
    pub partial: String,
    pub notice: Option<OverlayNotice>,
    pub pending_question: Option<(RouterQuestion, String, String)>,
    pub hovering: bool,
    pub pressed_at_ms: Option<f64>,
    pub last_quick_tap_ms: Option<f64>,
    pub captured_focus: Option<crate::model::FocusContext>,
}

impl Default for OverlayRuntime {
    fn default() -> Self {
        Self {
            phase: OverlayPhase::Idle,
            is_greeting: true,
            is_command: false,
            asking_claude: false,
            level: 0.0,
            partial: String::new(),
            notice: None,
            pending_question: None,
            hovering: false,
            pressed_at_ms: None,
            last_quick_tap_ms: None,
            captured_focus: None,
        }
    }
}

pub struct ActionReplyData {
    pub ok: bool,
    pub error: String,
    pub id: String,
    pub text: String,
}

impl ActionReplyData {
    pub fn ok() -> Self {
        Self {
            ok: true,
            error: String::new(),
            id: String::new(),
            text: String::new(),
        }
    }
    pub fn ok_id(id: impl Into<String>) -> Self {
        Self {
            ok: true,
            error: String::new(),
            id: id.into(),
            text: String::new(),
        }
    }
    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: msg.into(),
            id: String::new(),
            text: String::new(),
        }
    }
}

pub struct EarshotStore {
    pub root_dir: Option<PathBuf>,
    pub settings: AppSettingsState,
    pub meetings: Vec<Meeting>,
    pub saved_folders: Vec<String>,
    pub history: Vec<HistoryEntry>,
    pub suggestions: DictionarySuggestionsState,
    pub actions: Vec<ActionEntry>,
    pub proposals: Vec<ActionEntry>,
    pub invalid_actions: Vec<InvalidActionFile>,
    pub recorder: RecorderRuntime,
    pub overlay: OverlayRuntime,
    pub deleted_meeting: Option<Meeting>,
    pub edit_request_file: String,
    pub permissions_override: Option<PermissionState>,
    pub fn_emoji_override: Option<bool>,
    pub speech_ready: bool,
    pub speech_status_text: String,
    pub pending_update_version: String,
    pub preview_dock: String,
    pub agent_statuses: HashMap<AgentKind, AgentStatus>,
    pub agent_error: String,
    pub agent_feedback: String,
    pub agent_busy: bool,
    pub cloud_setup: String,
    pub remote_mcp_error: String,
    pub remote_mcp_claiming: bool,
    pub pending_speech_cmd: Option<SpeechCommand>,
    pub pending_summarize: Option<SummarizeJob>,
    pub(crate) summary_providers: Vec<crate::shapes::SummaryProviderView>,
    pub tray_dismiss_nonce: u64,
    pub(crate) next_mem_action_id: usize,
}

impl Default for EarshotStore {
    fn default() -> Self {
        Self::new_in_memory()
    }
}

impl EarshotStore {
    pub const HISTORY_LIMIT: usize = 200;

    pub fn new_in_memory() -> Self {
        let mut agent_statuses = HashMap::new();
        for kind in AgentKind::ALL {
            agent_statuses.insert(kind, AgentStatus::NotConnected);
        }
        Self {
            root_dir: None,
            settings: AppSettingsState::default(),
            meetings: Vec::new(),
            saved_folders: Vec::new(),
            history: Vec::new(),
            suggestions: DictionarySuggestionsState::default(),
            actions: Vec::new(),
            proposals: Vec::new(),
            invalid_actions: Vec::new(),
            recorder: RecorderRuntime::default(),
            overlay: OverlayRuntime::default(),
            deleted_meeting: None,
            edit_request_file: String::new(),
            fn_emoji_override: (cfg!(any(test, target_arch = "wasm32"))
                || std::env::var_os("EXACT_AGENT").is_some())
            .then_some(true),
            permissions_override: if std::env::var_os("EXACT_AGENT").is_some()
                || cfg!(target_arch = "wasm32")
            {
                Some(PermissionState {
                    microphone: true,
                    accessibility: true,
                    input_monitoring: true,
                })
            } else {
                None
            },
            speech_ready: true,
            speech_status_text: "Speech model ready".to_string(),
            pending_update_version: String::new(),
            preview_dock: String::new(),
            agent_statuses,
            agent_error: String::new(),
            agent_feedback: String::new(),
            agent_busy: false,
            cloud_setup: String::new(),
            remote_mcp_error: String::new(),
            remote_mcp_claiming: false,
            pending_speech_cmd: None,
            pending_summarize: None,
            summary_providers: crate::summary_models::initial_providers(),
            tray_dismiss_nonce: 0,
            next_mem_action_id: 1,
        }
    }

    #[cfg(windows)]
    pub(crate) fn refresh_windows_speech(&mut self) {
        if cfg!(test) || std::env::var_os("EXACT_AGENT").is_some() {
            return;
        }
        self.apply_windows_languages(crate::windows_bridge::request(serde_json::json!([
            "languages"
        ])));
    }

    #[cfg(windows)]
    pub(crate) fn apply_windows_languages(&mut self, state: Result<serde_json::Value, String>) {
        let locale = self.settings.locale_identifier.replace('_', "-");
        self.speech_ready = state
            .as_ref()
            .ok()
            .and_then(|value| value.as_array())
            .is_some_and(|list| {
                list.iter().any(|value| {
                    value
                        .as_str()
                        .is_some_and(|id| id.eq_ignore_ascii_case(&locale))
                })
            });
        self.speech_status_text = if self.speech_ready {
            "Windows speech ready".into()
        } else if state.is_err() {
            "Windows speech unavailable. Check the desktop companion.".into()
        } else {
            format!("Install Windows speech for {locale} or change the language in Settings.")
        };
    }

    pub fn load_from_disk(root: PathBuf) -> Self {
        let mut store = Self::new_in_memory();
        store.root_dir = Some(root.clone());

        // Settings
        let settings_path = root.join("settings.json");
        if let Ok(bytes) = std::fs::read(&settings_path) {
            if let Ok(s) = serde_json::from_slice::<AppSettingsState>(&bytes) {
                store.settings = s;
            }
        }

        #[cfg(windows)]
        store.refresh_windows_speech();

        // Meetings & folders
        let meetings_dir = root.join("Meetings");
        if let Ok(rd) = std::fs::read_dir(&meetings_dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if !name.ends_with(".json") || name == "folders.json" || name.starts_with('.') {
                    continue;
                }
                if let Ok(bytes) = std::fs::read(&p) {
                    if let Ok(m) = serde_json::from_slice::<Meeting>(&bytes) {
                        store.meetings.push(m);
                    }
                }
            }
        }
        store
            .meetings
            .sort_by_key(|a| std::cmp::Reverse(a.started_at));

        if let Ok(bytes) = std::fs::read(meetings_dir.join("folders.json")) {
            if let Ok(f) = serde_json::from_slice::<Vec<String>>(&bytes) {
                store.saved_folders = f;
            }
        }

        // Recover interrupted & clean discardable meetings matching Swift MeetingStore.init
        let mut dirty_ids = Vec::new();
        for m in &mut store.meetings {
            if m.ended_at.is_none() {
                let tail = m.lines.last().map(|l| l.start + 5.0).unwrap_or(0.0);
                m.ended_at = Some(m.started_at.add_secs(tail));
                m.summary_error = Some(
                    "Recording was interrupted. The transcript up to that point was saved."
                        .to_string(),
                );
                dirty_ids.push(m.id);
            }
        }
        for id in dirty_ids {
            if let Some(m) = store.meetings.iter().find(|m| m.id == id).cloned() {
                store.persist_meeting(&m);
            }
        }
        let discard_ids: Vec<UpperUuid> = store
            .meetings
            .iter()
            .filter(|m| m.is_discardable())
            .map(|m| m.id)
            .collect();
        for id in discard_ids {
            store.delete_meeting_internal(id);
        }

        // History (move corrupt aside to history.json.corrupt)
        let history_path = root.join("history.json");
        if history_path.exists() {
            match std::fs::read(&history_path)
                .ok()
                .and_then(|b| serde_json::from_slice::<Vec<HistoryEntry>>(&b).ok())
            {
                Some(entries) => store.history = entries,
                None => {
                    let _ = std::fs::rename(&history_path, root.join("history.json.corrupt"));
                }
            }
        }

        // Suggestions
        let suggestions_path = root.join("suggestions.json");
        if let Ok(bytes) = std::fs::read(&suggestions_path) {
            if let Ok(stored) = serde_json::from_slice::<StoredSuggestions>(&bytes) {
                store.suggestions = DictionarySuggestionsState::from_stored(stored);
            }
        }

        // Voice Actions & Agents
        store.reload_actions();
        store.refresh_agents();
        store
    }

    pub fn reload_actions(&mut self) {
        let Some(root) = &self.root_dir else {
            return;
        };
        let lib = ActionLibrary::new(root.join("Actions"));
        let (approved, mut inv_a) = lib.load(false);
        let (proposed, inv_p) = lib.load(true);
        inv_a.extend(inv_p);
        self.actions = approved;
        self.proposals = proposed;
        self.invalid_actions = inv_a;
    }

    pub fn refresh_agents(&mut self) {
        let (_, helper, _) = current_app_and_helper();
        for (kind, st) in probe_all_agents(&helper) {
            self.agent_statuses.insert(kind, st);
        }
    }

    pub fn permissions(&self) -> PermissionState {
        if let Some(ov) = self.permissions_override {
            ov
        } else {
            macos_ffi::check_permissions()
        }
    }

    pub fn folders(&self) -> Vec<String> {
        let mut set: Vec<String> = self.saved_folders.clone();
        for m in &self.meetings {
            if let Some(f) = &m.folder {
                if !f.is_empty() && !set.contains(f) {
                    set.push(f.clone());
                }
            }
        }
        set.sort_by(|a, b| {
            a.to_lowercase()
                .cmp(&b.to_lowercase())
                .then_with(|| a.cmp(b))
        });
        set
    }

    pub fn vocabulary(&self) -> Vocabulary {
        Vocabulary::parse(&self.settings.dictionary_text)
    }

    // MARK: Persistence Helpers

    pub(crate) fn persist_settings(&self) {
        let Some(root) = &self.root_dir else {
            return;
        };
        if let Ok(bytes) = serde_json::to_vec_pretty(&self.settings) {
            let path = root.join("settings.json");
            if atomic_write(&path, &bytes).is_ok() {
                #[cfg(unix)]
                if !self.settings.remote_mcp_tunnel_secret.is_empty()
                    || !self.settings.remote_mcp_access_code.is_empty()
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
                }
            }
        }
    }

    pub fn persist_meeting(&self, meeting: &Meeting) {
        let Some(root) = &self.root_dir else {
            return;
        };
        let path = root
            .join("Meetings")
            .join(format!("{}.json", meeting.id.as_upper_string()));
        if let Ok(bytes) = serde_json::to_vec(meeting) {
            let _ = atomic_write(&path, &bytes);
        }
    }

    pub(crate) fn persist_folders(&self) {
        let Some(root) = &self.root_dir else {
            return;
        };
        if let Ok(bytes) = serde_json::to_vec(&self.saved_folders) {
            let _ = atomic_write(&root.join("Meetings/folders.json"), &bytes);
        }
    }

    pub(crate) fn persist_history(&self) {
        let Some(root) = &self.root_dir else {
            return;
        };
        if let Ok(bytes) = serde_json::to_vec(&self.history) {
            let _ = atomic_write(&root.join("history.json"), &bytes);
        }
    }

    pub(crate) fn persist_suggestions(&self) {
        let Some(root) = &self.root_dir else {
            return;
        };
        if let Ok(bytes) = serde_json::to_vec(&self.suggestions.to_stored()) {
            let _ = atomic_write(&root.join("suggestions.json"), &bytes);
        }
    }

    pub(crate) fn save_meeting_in_list(&mut self, meeting: Meeting) {
        self.persist_meeting(&meeting);
        if let Some(pos) = self.meetings.iter().position(|m| m.id == meeting.id) {
            self.meetings[pos] = meeting;
        } else {
            self.meetings.insert(0, meeting);
        }
        self.meetings
            .sort_by_key(|a| std::cmp::Reverse(a.started_at));
    }

    pub(crate) fn delete_meeting_internal(&mut self, id: UpperUuid) -> Option<Meeting> {
        let pos = self.meetings.iter().position(|m| m.id == id)?;
        let removed = self.meetings.remove(pos);
        if let Some(root) = &self.root_dir {
            let path = root
                .join("Meetings")
                .join(format!("{}.json", id.as_upper_string()));
            let _ = std::fs::remove_file(path);
        }
        Some(removed)
    }

    // MARK: - dispatchAction Router

    pub fn dispatch_action(
        &mut self,
        op: &str,
        a: &str,
        b: &str,
        c: &str,
        now_ms: f64,
    ) -> ActionReplyData {
        let now = if now_ms > 0.0 {
            CfDate::from_unix_ms(now_ms)
        } else {
            CfDate::now()
        };

        match op {
            "noop" => ActionReplyData::ok(),
            "quit_app" => {
                if self.recorder.state == RecorderState::Recording {
                    if let Some(mut curr) = self.recorder.current.clone() {
                        if curr.ended_at.is_none() {
                            curr.ended_at = Some(now);
                        }
                        self.save_meeting_in_list(curr);
                    }
                }
                #[cfg(not(target_arch = "wasm32"))]
                if std::env::var_os("EXACT_AGENT").is_none() {
                    std::process::exit(0);
                }
                ActionReplyData::ok()
            }
            "splash_done" => {
                self.overlay.is_greeting = false;
                self.sync_native_panels();
                ActionReplyData::ok()
            }
            "tray_open_state" => {
                crate::macos_hud::set_tray_popover_open(matches!(a, "true" | "1" | "open"));
                ActionReplyData::ok()
            }
            "tray_dismiss" => {
                self.tray_dismiss_nonce = self.tray_dismiss_nonce.wrapping_add(1);
                ActionReplyData::ok()
            }
            "settings_tab_changed" => {
                crate::macos_hud::refresh_settings_scrollers();
                ActionReplyData::ok()
            }
            "refresh_summary_models" => {
                if a.is_empty() || self.summary_providers.iter().any(|p| p.id == a) {
                    ActionReplyData::ok()
                } else {
                    ActionReplyData::err("Unknown summary provider.")
                }
            }
            "seed_scenario" => self.seed_scenario(a, now),

            // Recording & Call Prompt
            "record_start" => self.op_record_start(a, now),
            "record_stop" => self.op_record_stop(now),
            "resummarize" => self.op_resummarize(a),
            "dismiss_call_prompt" => {
                self.recorder.call_prompt = None;
                self.sync_native_panels();
                ActionReplyData::ok()
            }
            "transcript_chunk" => self.op_transcript_chunk(a, b, c),
            "dictation_level" => {
                let lvl = a.parse::<f64>().unwrap_or(0.0).clamp(0.0, 1.0);
                self.overlay.level = lvl;
                self.recorder.mic_level = lvl;
                ActionReplyData::ok()
            }

            // Overlay & Hotkey Dictation / Commands
            "hotkey_event" => self.op_hotkey_event(a, b, now_ms, now),
            "overlay_hover" => {
                self.overlay.hovering = matches!(a, "true" | "1" | "enter" | "in");
                ActionReplyData::ok()
            }
            "overlay_remember" => self.op_overlay_remember(now),
            "overlay_edit" => {
                if let Some(file) = self
                    .overlay
                    .notice
                    .as_ref()
                    .and_then(|n| n.edit_file.clone())
                {
                    self.edit_request_file = file.clone();
                    self.overlay.notice = None;
                    self.sync_native_panels();
                    return ActionReplyData::ok_id(file);
                }
                ActionReplyData::ok()
            }
            "overlay_undo_learned" => self.op_overlay_undo_learned(),
            "overlay_choose" => self.op_overlay_choose(a, now),
            "overlay_dismiss_question" => {
                self.overlay.pending_question = None;
                self.overlay.notice = None;
                self.sync_native_panels();
                ActionReplyData::ok()
            }

            // Meetings & Notes CRUD
            "toggle_star" => {
                if let Some(id) = self.resolve_meeting_uuid(a) {
                    if let Some(m) = self.meetings.iter_mut().find(|m| m.id == id) {
                        m.starred = Some(!m.is_starred());
                        let cloned = m.clone();
                        self.persist_meeting(&cloned);
                        return ActionReplyData::ok_id(id.as_upper_string());
                    }
                }
                ActionReplyData::err("Meeting not found.")
            }
            "delete_meeting" => {
                if let Some(id) = self.resolve_meeting_uuid(a) {
                    if self.recorder.current.as_ref().map(|m| m.id) == Some(id) {
                        return ActionReplyData::err("Cannot delete an active recording.");
                    }
                    if let Some(removed) = self.delete_meeting_internal(id) {
                        self.deleted_meeting = Some(removed);
                        return ActionReplyData::ok_id(id.as_upper_string());
                    }
                }
                ActionReplyData::err("Meeting not found.")
            }
            "undo_delete" => {
                if let Some(restored) = self.deleted_meeting.take() {
                    let id_str = restored.id.as_upper_string();
                    self.save_meeting_in_list(restored);
                    return ActionReplyData::ok_id(id_str);
                }
                ActionReplyData::ok()
            }
            "clear_deleted_banner" => {
                self.deleted_meeting = None;
                ActionReplyData::ok()
            }
            "rename_meeting" => {
                let title = b.trim();
                if title.is_empty() {
                    return ActionReplyData::err("Title cannot be empty.");
                }
                if let Some(id) = self.resolve_meeting_uuid(a) {
                    if let Some(m) = self.meetings.iter_mut().find(|m| m.id == id) {
                        m.title = title.to_string();
                        let cloned = m.clone();
                        self.persist_meeting(&cloned);
                        return ActionReplyData::ok_id(id.as_upper_string());
                    }
                }
                ActionReplyData::err("Meeting not found.")
            }
            "combine_meetings" => self.op_combine_meetings(a, b),
            "move_to_folder" => {
                if let Some(id) = self.resolve_meeting_uuid(a) {
                    let folder = b.trim();
                    if !folder.is_empty() {
                        self.create_folder_internal(folder);
                    }
                    if let Some(m) = self.meetings.iter_mut().find(|m| m.id == id) {
                        m.folder = (!folder.is_empty()).then(|| folder.to_string());
                        let cloned = m.clone();
                        self.persist_meeting(&cloned);
                        return ActionReplyData::ok_id(id.as_upper_string());
                    }
                }
                ActionReplyData::err("Meeting not found.")
            }
            "create_folder" => {
                let name = a.trim();
                if name.is_empty() {
                    return ActionReplyData::err("Folder name cannot be empty.");
                }
                self.create_folder_internal(name);
                if !b.trim().is_empty() {
                    if let Some(id) = self.resolve_meeting_uuid(b) {
                        if let Some(m) = self.meetings.iter_mut().find(|m| m.id == id) {
                            m.folder = Some(name.to_string());
                            let cloned = m.clone();
                            self.persist_meeting(&cloned);
                        }
                    }
                }
                ActionReplyData::ok_id(name)
            }
            "rename_folder" => {
                let old = a.trim();
                let new = b.trim();
                if old.is_empty() || new.is_empty() {
                    return ActionReplyData::err("Folder name cannot be empty.");
                }
                for f in &mut self.saved_folders {
                    if f == old {
                        *f = new.to_string();
                    }
                }
                self.saved_folders.dedup();
                self.persist_folders();
                let mut updated = Vec::new();
                for m in &mut self.meetings {
                    if m.folder.as_deref() == Some(old) {
                        m.folder = Some(new.to_string());
                        updated.push(m.clone());
                    }
                }
                for m in updated {
                    self.persist_meeting(&m);
                }
                ActionReplyData::ok_id(new)
            }
            "delete_folder" => {
                let name = a.trim();
                self.saved_folders.retain(|f| f != name);
                self.persist_folders();
                let mut updated = Vec::new();
                for m in &mut self.meetings {
                    if m.folder.as_deref() == Some(name) {
                        m.folder = None;
                        updated.push(m.clone());
                    }
                }
                for m in updated {
                    self.persist_meeting(&m);
                }
                ActionReplyData::ok()
            }
            "export_markdown" | "copy_notes" => {
                if let Some(id) = self.resolve_meeting_uuid(a) {
                    if let Some(m) = self.find_meeting(id) {
                        let md = m.markdown();
                        let fname = crate::model::MeetingQuery::export_file_name(&m);
                        macos_ffi::copy_to_pasteboard(&md);
                        if op == "export_markdown" && !b.trim().is_empty() {
                            let _ = atomic_write(Path::new(b.trim()), md.as_bytes());
                        }
                        return ActionReplyData {
                            ok: true,
                            error: String::new(),
                            id: fname,
                            text: md,
                        };
                    }
                }
                ActionReplyData::err("Meeting not found.")
            }
            "copy_text" => {
                macos_ffi::copy_to_pasteboard(a);
                ActionReplyData {
                    ok: true,
                    error: String::new(),
                    id: String::new(),
                    text: a.to_string(),
                }
            }
            "show_in_finder" => {
                if let (Some(root), Some(id)) = (&self.root_dir, self.resolve_meeting_uuid(a)) {
                    let file = root
                        .join("Meetings")
                        .join(format!("{}.json", id.as_upper_string()));
                    macos_ffi::reveal_in_finder(&file);
                }
                ActionReplyData::ok()
            }
            "toggle_task" => self.op_toggle_task(a, b),
            "assign_task" => self.op_assign_task(a, b, c),
            "add_participant" => {
                if let Some(id) = self.resolve_meeting_uuid(a) {
                    if let Some(m) = self.meetings.iter_mut().find(|m| m.id == id) {
                        m.add_participant(b);
                        let cloned = m.clone();
                        self.persist_meeting(&cloned);
                        return ActionReplyData::ok();
                    }
                }
                ActionReplyData::err("Meeting not found.")
            }
            "remove_participant" => {
                if let Some(id) = self.resolve_meeting_uuid(a) {
                    if let Some(m) = self.meetings.iter_mut().find(|m| m.id == id) {
                        m.remove_participant(b);
                        let cloned = m.clone();
                        self.persist_meeting(&cloned);
                        return ActionReplyData::ok();
                    }
                }
                ActionReplyData::err("Meeting not found.")
            }
            "rename_participant" => {
                if let Some(id) = self.resolve_meeting_uuid(a) {
                    if let Some(m) = self.meetings.iter_mut().find(|m| m.id == id) {
                        m.rename_participant(b, c);
                        let cloned = m.clone();
                        self.persist_meeting(&cloned);
                        return ActionReplyData::ok();
                    }
                }
                ActionReplyData::err("Meeting not found.")
            }
            "set_speaker_turn" => {
                if let Some(id) = self.resolve_meeting_uuid(a) {
                    let (idx, speaker) = if let Ok(i) = b.trim().parse::<usize>() {
                        (i, c)
                    } else if let Ok(i) = c.trim().parse::<usize>() {
                        (i, b)
                    } else {
                        return ActionReplyData::err("Invalid transcript line index.");
                    };
                    if let Some(m) = self.meetings.iter_mut().find(|m| m.id == id) {
                        m.set_speaker(speaker, idx);
                        let cloned = m.clone();
                        self.persist_meeting(&cloned);
                        return ActionReplyData::ok();
                    }
                }
                ActionReplyData::err("Meeting not found.")
            }
            "name_unknown_speakers" => {
                if let Some(id) = self.resolve_meeting_uuid(a) {
                    if let Some(m) = self.meetings.iter_mut().find(|m| m.id == id) {
                        m.name_unknown_speakers(b);
                        let cloned = m.clone();
                        self.persist_meeting(&cloned);
                        return ActionReplyData::ok();
                    }
                }
                ActionReplyData::err("Meeting not found.")
            }

            // Dictations & Dictionary
            "delete_dictation" => {
                if let Some(id) = UpperUuid::parse(a) {
                    self.history.retain(|e| e.id != id);
                } else {
                    self.history.retain(|e| e.id.as_upper_string() != a);
                }
                self.persist_history();
                ActionReplyData::ok()
            }
            "clear_dictations" => {
                self.history.clear();
                self.persist_history();
                ActionReplyData::ok()
            }
            "add_dictionary_term" => {
                self.settings.dictionary_text =
                    DictionaryText::adding(a, &self.settings.dictionary_text);
                self.persist_settings();
                ActionReplyData::ok()
            }
            "remove_dictionary_term" => {
                self.settings.dictionary_text =
                    DictionaryText::removing(a, &self.settings.dictionary_text);
                self.persist_settings();
                ActionReplyData::ok()
            }
            "set_dictionary_text" => {
                self.settings.dictionary_text = a.to_string();
                self.persist_settings();
                ActionReplyData::ok()
            }
            "accept_suggestion" => {
                self.suggestions
                    .accept(a, &mut self.settings.dictionary_text);
                self.persist_settings();
                self.persist_suggestions();
                ActionReplyData::ok()
            }
            "dismiss_suggestion" => {
                self.suggestions.dismiss(a);
                self.persist_suggestions();
                ActionReplyData::ok()
            }

            // Settings & Permissions
            "set_setting" => self.op_set_setting(a, b),
            "fn_emoji_picker" => {
                if self.settings.hotkey != Hotkey::Fn || !matches!(a, "true" | "false") {
                    return ActionReplyData::err("Select fn as the hotkey first.");
                }
                let show = a == "true";
                if let Some(value) = self.fn_emoji_override.as_mut() {
                    *value = show;
                } else if !macos_ffi::set_fn_emoji_picker(show) {
                    let _ = macos_ffi::open_url_str(
                        "x-apple.systempreferences:com.apple.Keyboard-Settings.extension",
                    );
                    return ActionReplyData::err(
                        "Choose the Globe key action in Keyboard settings.",
                    );
                }
                ActionReplyData::ok()
            }
            "request_permission" => {
                if let Some(perm) = &mut self.permissions_override {
                    match a {
                        "microphone" | "mic" => perm.microphone = true,
                        "accessibility" | "ax" => perm.accessibility = true,
                        "input" | "input_monitoring" | "inputMonitoring" => {
                            perm.input_monitoring = true
                        }
                        _ => {}
                    }
                } else {
                    macos_ffi::request_permission(a);
                }
                ActionReplyData::ok()
            }
            "check_updates" => {
                self.pending_update_version.clear();
                crate::macos_updater::check_for_updates();
                ActionReplyData::ok()
            }

            // Voice Commands & Agents
            "mark_learned_seen" => {
                self.settings.learned_seen = now;
                self.persist_settings();
                ActionReplyData::ok()
            }
            "clear_edit_request" => {
                self.edit_request_file.clear();
                ActionReplyData::ok()
            }
            "approve_proposal" => self.op_approve_proposal(a, now),
            "delete_command" => self.op_delete_command(a),
            "save_command" => self.op_save_command(a, b, now),
            "open_command_json" => {
                if let Some(entry) = self.find_action_entry(a) {
                    let _ = macos_ffi::open_file_or_app(&entry.file);
                }
                ActionReplyData::ok()
            }
            "reveal_command_file" => {
                if let Some(entry) = self.find_action_entry(a) {
                    macos_ffi::reveal_in_finder(&entry.file);
                }
                ActionReplyData::ok()
            }
            "open_actions_folder" => {
                if let Some(root) = &self.root_dir {
                    let dir = root.join("Actions");
                    let _ = std::fs::create_dir_all(dir.join("Proposed"));
                    macos_ffi::reveal_in_finder(&dir);
                }
                ActionReplyData::ok()
            }
            "refresh_agents" => {
                self.agent_error.clear();
                self.refresh_agents();
                ActionReplyData::ok()
            }
            "install_agent" => self.op_install_agent(a),
            "remove_agent" => self.op_remove_agent(a),
            "regenerate_remote_mcp_code" => {
                self.settings.remote_mcp_access_code = crate::mcp_remote::generate_access_code();
                self.persist_settings();
                self.sync_remote_mcp();
                ActionReplyData::ok()
            }
            "revoke_remote_mcp_tokens" => {
                crate::mcp_remote::revoke_all_tokens(self.root_dir.as_deref());
                ActionReplyData::ok()
            }
            "claim_remote_mcp_subdomain" => self.op_claim_remote_mcp_subdomain(a),

            other => ActionReplyData::err(format!("Unknown action '{other}'.")),
        }
    }

    pub fn sync_remote_mcp(&self) {
        crate::mcp_remote::sync_app_server(
            self.root_dir.as_deref(),
            self.settings.remote_mcp_enabled,
            self.settings.remote_mcp_port,
            &self.settings.remote_mcp_public_url,
            &self.settings.remote_mcp_access_code,
            &self.settings.remote_mcp_tunnel_slug,
            &self.settings.remote_mcp_tunnel_secret,
            self.settings.remote_mcp_use_custom_url,
        );
    }

    // MARK: - Specific Op Implementations

    pub(crate) fn find_meeting(&self, id: UpperUuid) -> Option<Meeting> {
        if let Some(curr) = &self.recorder.current {
            if curr.id == id {
                return Some(curr.clone());
            }
        }
        self.meetings.iter().find(|m| m.id == id).cloned()
    }

    pub fn resolve_meeting_uuid(&self, raw: &str) -> Option<UpperUuid> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(u) = UpperUuid::parse(trimmed) {
            return Some(u);
        }
        let upper = trimmed.to_uppercase();
        if let Some(curr) = &self.recorder.current {
            if curr.id.as_upper_string().starts_with(&upper) {
                return Some(curr.id);
            }
        }
        self.meetings
            .iter()
            .find(|m| m.id.as_upper_string().starts_with(&upper))
            .map(|m| m.id)
    }

    pub(crate) fn create_folder_internal(&mut self, name: &str) {
        let name = name.trim();
        if !name.is_empty() && !self.saved_folders.iter().any(|f| f == name) {
            self.saved_folders.push(name.to_string());
            self.persist_folders();
        }
    }

    pub(crate) fn op_record_start(&mut self, arg: &str, now: CfDate) -> ActionReplyData {
        if self.recorder.state != RecorderState::Idle {
            return ActionReplyData::err("Already recording.");
        }
        let call = self
            .recorder
            .call_prompt
            .take()
            .or_else(|| self.recorder.detected_call.clone());
        let computer_audio = call.is_some()
            || (!arg.is_empty() && arg != "note")
            || self.settings.note_includes_computer_audio;
        let platform = call
            .as_ref()
            .map(|c| c.platform.name.clone())
            .or_else(|| {
                (!arg.is_empty() && arg != "note" && arg != "call").then(|| arg.to_string())
            })
            .unwrap_or_default();
        let title = if computer_audio {
            MeetingTitler::placeholder(&platform, now)
        } else {
            "Voice note".to_string()
        };
        let mut meeting = Meeting::new(title, platform, now);
        meeting.kind = Some(if computer_audio {
            MeetingKind::Meeting
        } else {
            MeetingKind::Note
        });
        let id_str = meeting.id.as_upper_string();
        self.save_meeting_in_list(meeting.clone());
        self.recorder.current = Some(meeting);
        self.recorder.state = RecorderState::Recording;
        self.recorder.last_error.clear();
        self.recorder.pending_me = None;
        self.recorder.pending_others = None;
        self.recorder.speaking_now.clear();
        self.recorder.mic_level = 0.45;
        if std::env::var_os("EXACT_AGENT").is_none() && !cfg!(test) {
            self.pending_speech_cmd = Some(SpeechCommand::StartRecording {
                #[cfg(windows)]
                whisper: self.settings.whisper_dictation
                    && !computer_audio
                    && self.settings.locale_identifier.starts_with("en"),
                computer_audio,
                locale: self.settings.locale_identifier.clone(),
                vocab: self.vocabulary().terms,
            });
        }
        self.sync_native_panels();
        ActionReplyData::ok_id(id_str)
    }

    pub(crate) fn op_record_stop(&mut self, now: CfDate) -> ActionReplyData {
        if self.recorder.state != RecorderState::Recording {
            return ActionReplyData::ok();
        }
        if std::env::var_os("EXACT_AGENT").is_none() && !cfg!(test) {
            self.pending_speech_cmd = Some(SpeechCommand::StopRecording);
        }
        let Some(mut meeting) = self.recorder.current.take() else {
            self.recorder.state = RecorderState::Idle;
            return ActionReplyData::ok();
        };
        // Flush any pending volatile text into lines so short test recordings retain spoken chunks.
        let elapsed = now.secs_since(meeting.started_at).max(1.0);
        if let Some(p_me) = self.recorder.pending_me.take() {
            if !p_me.trim().is_empty() {
                meeting
                    .lines
                    .push(Line::new(Speaker::Me, elapsed, p_me, None));
            }
        }
        if let Some(p_oth) = self.recorder.pending_others.take() {
            if !p_oth.trim().is_empty() {
                let spk = self.recorder.speaking_now.first().cloned();
                meeting
                    .lines
                    .push(Line::new(Speaker::Others, elapsed, p_oth, spk));
            }
        }
        meeting.ended_at = Some(now);
        self.recorder.speaking_now.clear();
        self.recorder.mic_level = 0.0;

        if meeting.is_discardable() {
            self.delete_meeting_internal(meeting.id);
            self.recorder.state = RecorderState::Idle;
            self.sync_native_panels();
            return ActionReplyData::ok();
        }

        let id = meeting.id;
        self.start_or_run_summarize(meeting);
        // Only a live stop has audio. Regeneration always uses the saved transcript.
        #[cfg(windows)]
        if let Some(job) = self
            .pending_summarize
            .as_mut()
            .filter(|job| job.meeting.is_note())
        {
            job.note = crate::windows_bridge::finish_note();
            if job.note.is_some() {
                self.pending_speech_cmd = None;
            }
        }
        ActionReplyData::ok_id(id.as_upper_string())
    }

    pub(crate) fn op_resummarize(&mut self, id_raw: &str) -> ActionReplyData {
        if self.recorder.state == RecorderState::Recording {
            return ActionReplyData::err("Finish recording first.");
        }
        if self.recorder.state == RecorderState::Summarizing {
            let active = self
                .recorder
                .current
                .as_ref()
                .map(|m| m.id.as_upper_string())
                .unwrap_or_default();
            return ActionReplyData::ok_id(active);
        }
        let target_id = if !id_raw.trim().is_empty() {
            self.resolve_meeting_uuid(id_raw)
        } else {
            self.meetings
                .iter()
                .find(|m| m.needs_notes() && !m.lines.is_empty())
                .map(|m| m.id)
        };
        let Some(id) = target_id else {
            return ActionReplyData::err("Meeting not found.");
        };
        let Some(mut meeting) = self.meetings.iter().find(|m| m.id == id).cloned() else {
            return ActionReplyData::err("Meeting not found.");
        };
        let vocab = self.vocabulary();
        for line in &mut meeting.lines {
            line.text = vocab.apply(&line.text);
        }
        self.start_or_run_summarize(meeting);
        ActionReplyData::ok_id(id.as_upper_string())
    }

    /// Starts asynchronous summarization in live mode so the UI thread and store lock
    /// never block, or synthesizes deterministic local notes immediately in test / Wasm builds.
    pub(crate) fn start_or_run_summarize(&mut self, mut meeting: Meeting) {
        meeting.summary_error = None;
        if meeting.lines.is_empty() {
            meeting.summary_error = Some("Nothing was transcribed.".to_string());
            self.save_meeting_in_list(meeting);
            self.recorder.state = RecorderState::Idle;
            self.recorder.current = None;
            self.sync_native_panels();
            return;
        }

        if cfg!(target_arch = "wasm32") || cfg!(test) || std::env::var_os("EXACT_AGENT").is_some() {
            let first_line = meeting
                .lines
                .first()
                .map(|l| l.text.as_str())
                .unwrap_or("Discussion captured.");
            let notes = format!(
                "# {}\n\n## Summary\n{}\n\n## Key points\n- Reviewed transcript highlights ({} lines).\n\n## Action items\n- [ ] Me: Follow up on {}",
                meeting.title,
                first_line,
                meeting.lines.len(),
                meeting.title
            );
            meeting.summary = Some(notes);
            meeting.adopt_action_item_owners();
            self.save_meeting_in_list(meeting);
            self.recorder.state = RecorderState::Idle;
            self.recorder.current = None;
            self.sync_native_panels();
            return;
        }

        let vocab = self.vocabulary();
        self.save_meeting_in_list(meeting.clone());
        self.recorder.state = RecorderState::Summarizing;
        self.recorder.current = Some(meeting.clone());
        // Snapshot the selected CLI and prompt together before releasing the store lock.
        self.pending_summarize = Some(SummarizeJob {
            #[cfg(windows)]
            note: None,
            meeting,
            vocab,
            cli: self.settings.summary_cli.clone(),
            model: self.settings.summary_model.clone(),
            args: self.settings.summary_args.clone(),
            prompt: self.settings.summary_prompt.clone(),
        });
        self.sync_native_panels();
    }

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn apply_summary_result(
        meeting: &mut Meeting,
        original_title: &str,
        result: Result<String, String>,
    ) {
        match result {
            Ok(notes) => {
                meeting.summary_error = None;
                if meeting.title == original_title {
                    if let Some(title) = MeetingTitler::from_notes(&notes) {
                        meeting.title = title;
                    }
                }
                meeting.summary = Some(notes);
                meeting.adopt_action_item_owners();
            }
            Err(err) => {
                meeting.summary_error = Some(err);
            }
        }
    }

    pub(crate) fn op_transcript_chunk(
        &mut self,
        speaker_arg: &str,
        text: &str,
        mode: &str,
    ) -> ActionReplyData {
        let cleaned = self.vocabulary().apply(text);
        if self.overlay.phase == OverlayPhase::Listening
            || self.overlay.phase == OverlayPhase::HandsFree
        {
            self.overlay.partial = cleaned.clone();
        }
        if self.recorder.state == RecorderState::Recording {
            let (speaker, named) = match speaker_arg {
                "" | "me" | "Me" => (Speaker::Me, None),
                "others" | "Others" => {
                    (Speaker::Others, self.recorder.speaking_now.first().cloned())
                }
                person => (Speaker::Others, Some(person.to_string())),
            };
            if mode == "partial" || mode == "volatile" {
                match speaker {
                    Speaker::Me => self.recorder.pending_me = Some(cleaned),
                    Speaker::Others => {
                        if let Some(n) = named {
                            self.recorder.speaking_now = vec![n];
                        }
                        self.recorder.pending_others = Some(cleaned);
                    }
                }
            } else if let Some(curr) = &mut self.recorder.current {
                match speaker {
                    Speaker::Me => self.recorder.pending_me = None,
                    Speaker::Others => self.recorder.pending_others = None,
                }
                let next_start = curr.lines.last().map(|l| l.start + 4.0).unwrap_or(0.0);
                if let Some(n) = &named {
                    curr.add_participant(n);
                }
                curr.lines
                    .push(Line::new(speaker, next_start, cleaned, named));
                let snapshot = curr.clone();
                self.save_meeting_in_list(snapshot);
            }
        }
        ActionReplyData::ok()
    }

    pub(crate) fn op_hotkey_event(
        &mut self,
        event: &str,
        spoken_override: &str,
        now_ms: f64,
        now: CfDate,
    ) -> ActionReplyData {
        let live_speech = std::env::var_os("EXACT_AGENT").is_none()
            && !cfg!(test)
            && spoken_override.trim().is_empty();
        match (event, self.overlay.phase) {
            ("press", OverlayPhase::Idle) => {
                self.overlay.is_greeting = false;
                self.overlay.notice = None;
                self.overlay.partial.clear();
                self.overlay.level = 0.35;
                self.overlay.is_command = false;
                self.overlay.pressed_at_ms = Some(now_ms);
                self.overlay.phase = OverlayPhase::Listening;
                if live_speech {
                    self.overlay.captured_focus = Some(macos_ffi::capture_focus_context());
                    self.pending_speech_cmd = Some(SpeechCommand::StartDictation {
                        #[cfg(windows)]
                        whisper: self.settings.whisper_dictation,
                        locale: self.settings.locale_identifier.clone(),
                        vocab: self.vocabulary().terms,
                    });
                }
                if self.settings.play_sounds {
                    macos_ffi::play_sound("Tink");
                }
                macos_ffi::update_hotkey_monitor(self.settings.hotkey, true);
            }
            ("press", OverlayPhase::HandsFree) | ("finish", _) => {
                if live_speech {
                    self.overlay.phase = OverlayPhase::Processing;
                    self.overlay.level = 0.0;
                    if self.settings.play_sounds {
                        macos_ffi::play_sound("Pop");
                    }
                    macos_ffi::update_hotkey_monitor(self.settings.hotkey, false);
                    self.pending_speech_cmd = Some(SpeechCommand::FinishDictation);
                } else {
                    self.finish_overlay_session(spoken_override, now);
                }
            }
            ("release", OverlayPhase::Listening) => {
                let held_ms = self
                    .overlay
                    .pressed_at_ms
                    .map(|p| (now_ms - p).max(0.0))
                    .unwrap_or(400.0);
                if held_ms >= 300.0 || !spoken_override.trim().is_empty() {
                    if live_speech {
                        self.overlay.phase = OverlayPhase::Processing;
                        self.overlay.level = 0.0;
                        if self.settings.play_sounds {
                            macos_ffi::play_sound("Pop");
                        }
                        macos_ffi::update_hotkey_monitor(self.settings.hotkey, false);
                        self.pending_speech_cmd = Some(SpeechCommand::FinishDictation);
                    } else {
                        self.finish_overlay_session(spoken_override, now);
                    }
                } else if self
                    .overlay
                    .last_quick_tap_ms
                    .is_some_and(|last| (now_ms - last).abs() < 500.0)
                {
                    self.overlay.last_quick_tap_ms = None;
                    self.overlay.phase = OverlayPhase::HandsFree;
                } else {
                    self.overlay.last_quick_tap_ms = Some(now_ms);
                    self.overlay.phase = OverlayPhase::Idle;
                    self.overlay.captured_focus = None;
                    if live_speech {
                        self.pending_speech_cmd = Some(SpeechCommand::CancelDictation);
                    }
                    macos_ffi::update_hotkey_monitor(self.settings.hotkey, false);
                }
            }
            ("command", OverlayPhase::Listening | OverlayPhase::HandsFree) => {
                self.overlay.is_command = true;
            }
            ("chord", OverlayPhase::Listening)
            | (
                "escape",
                OverlayPhase::Listening | OverlayPhase::HandsFree | OverlayPhase::Processing,
            ) => {
                self.overlay.phase = OverlayPhase::Idle;
                self.overlay.partial.clear();
                self.overlay.is_command = false;
                self.overlay.captured_focus = None;
                if live_speech {
                    self.pending_speech_cmd = Some(SpeechCommand::CancelDictation);
                }
                macos_ffi::update_hotkey_monitor(self.settings.hotkey, false);
            }
            _ => {}
        }
        self.sync_native_panels();
        ActionReplyData::ok()
    }

    pub fn complete_live_dictation(&mut self, final_text: &str, err: Option<&str>, now: CfDate) {
        if self.overlay.phase == OverlayPhase::Idle {
            return;
        }
        if let Some(err_msg) = err {
            self.overlay.phase = OverlayPhase::Idle;
            self.overlay.partial.clear();
            self.overlay.is_command = false;
            self.overlay.level = 0.0;
            self.overlay.captured_focus = None;
            macos_ffi::update_hotkey_monitor(self.settings.hotkey, false);
            self.overlay.notice = Some(OverlayNotice {
                kind: "error".to_string(),
                text: err_msg.to_string(),
                offer: None,
                learned: None,
                edit_file: None,
                options: Vec::new(),
            });
            self.sync_native_panels();
            return;
        }
        self.finish_overlay_session(final_text, now);
        self.sync_native_panels();
    }
}
