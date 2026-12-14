use crate::macos_ffi::PermissionState;
use crate::model::{AudioProcess, FocusContext, MeetingPlatform};
use crate::voice_actions::{KeyModifier, Keystroke, MenuItem, Phrase};
use crate::windows_bridge::{post, request};
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

pub use crate::windows_bridge::{start_hotkey_monitor, update_hotkey_monitor};

pub fn check_permissions() -> PermissionState {
    let state = request(json!(["permissions"])).unwrap_or_default();
    PermissionState {
        microphone: state[0] == true,
        accessibility: true,
        input_monitoring: state[1] == true,
    }
}
pub fn request_permission(kind: &str) {
    match kind {
        "speech" => post(json!(["open", "ms-settings:regionlanguage"])),
        "microphone" | "mic" => post(json!(["open", "ms-settings:privacy-microphone"])),
        _ => (),
    }
}
pub fn fn_emoji_picker() -> Option<bool> {
    None
}
pub fn set_fn_emoji_picker(_: bool) -> bool {
    false
}

pub fn capture_focus_context() -> FocusContext {
    let ctx = request(json!(["focus", false])).unwrap_or_default();
    let name = ctx["name"].as_str().unwrap_or_default().to_string();
    FocusContext {
        app_name: name.clone(),
        bundle_id: name.to_lowercase(),
        before: ctx["before"].as_str().unwrap_or_default().into(),
    }
}
pub struct NativeCommandContext {
    pub pid: i32,
    pub app_name: String,
    pub bundle_id: String,
    pub url: Option<String>,
    pub menu: Vec<MenuItem>,
}
pub fn capture_command_context() -> NativeCommandContext {
    let ctx = request(json!(["focus", true])).unwrap_or_default();
    let name = ctx["name"].as_str().unwrap_or_default().to_string();
    NativeCommandContext {
        pid: ctx["pid"].as_i64().unwrap_or(-1) as i32,
        bundle_id: name.to_lowercase(),
        app_name: name,
        url: ctx["url"].as_str().map(str::to_owned),
        menu: serde_json::from_value::<Vec<Vec<String>>>(ctx["menu"].clone())
            .unwrap_or_default()
            .into_iter()
            .map(|path| MenuItem::new(path, true))
            .collect(),
    }
}
fn run(cmd: serde_json::Value) -> Result<(), String> {
    if request(cmd)? == true {
        Ok(())
    } else {
        Err("Windows could not perform this action.".into())
    }
}
pub fn press_menu_item(pid: i32, _: &str, path: &[String]) -> Result<(), String> {
    run(json!(["menu", pid, path]))
}
pub fn press_keystroke(key: &Keystroke) -> Result<(), String> {
    let mut modifiers: Vec<i32> = key
        .modifiers
        .iter()
        .map(|m| match m {
            KeyModifier::Control | KeyModifier::Command => 17,
            KeyModifier::Option => 18,
            KeyModifier::Shift => 16,
        })
        .collect();
    modifiers.sort_unstable();
    modifiers.dedup();
    run(json!(["key", key.key, modifiers]))
}
pub fn copy_to_pasteboard(text: &str) {
    post(json!(["copy", text]));
}
pub fn insert_text_via_pasteboard(text: &str) -> bool {
    cfg!(test) || std::env::var_os("EXACT_AGENT").is_some() || run(json!(["insert", text])).is_ok()
}

#[derive(serde::Deserialize)]
struct Call {
    pid: i32,
    name: String,
    title: String,
}
static CALLS: Mutex<Vec<Call>> = Mutex::new(Vec::new());
pub fn list_audio_processes() -> Vec<AudioProcess> {
    let Ok(value) = request(json!(["calls"])) else {
        return Vec::new();
    };
    let mut calls = CALLS.lock().unwrap();
    *calls = serde_json::from_value(value).unwrap_or_default();
    calls
        .iter()
        .map(|c| AudioProcess {
            pid: c.pid,
            object_id: c.pid as u32,
            bundle_id: format!("{}.exe", c.name),
            is_running_input: true,
            is_running_output: false,
        })
        .collect()
}
pub fn window_titles_for_platform(platform: &MeetingPlatform) -> Vec<String> {
    CALLS
        .lock()
        .unwrap()
        .iter()
        .filter(|c| {
            MeetingPlatform::for_bundle_id(&format!("{}.exe", c.name)).as_ref() == Some(platform)
        })
        .map(|c| c.title.clone())
        .collect()
}
pub fn play_sound(name: &str) {
    post(json!(["sound", name]));
}
pub fn reveal_in_finder(path: &Path) {
    post(json!(["reveal", path]));
}
pub fn open_file_or_app(path: &Path) -> Result<(), String> {
    run(json!(["open", path]))
}
pub fn open_url_str(url: &str) -> Result<(), String> {
    if !matches!(
        url.split_once(':').map(|p| p.0),
        Some("https" | "http" | "mailto" | "cursor" | "vscode")
    ) {
        return Err("Unsupported URL scheme.".into());
    }
    run(json!(["open", url]))
}
pub fn has_app_for_url_scheme(url: &str) -> bool {
    run(json!(["scheme", url.split(':').next()])).is_ok()
}
pub fn current_app_bundle_path() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_owned)
}

fn shortcuts(dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            shortcuts(&path, out);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        {
            if let Some(name) = path.file_stem().and_then(|s| s.to_str()) {
                out.push((name.to_owned(), path));
            }
        }
    }
}
type Apps = Vec<(String, PathBuf)>;
fn installed() -> Apps {
    static CACHE: LazyLock<Mutex<Option<(Instant, Apps)>>> = LazyLock::new(Default::default);
    let mut cache = CACHE.lock().unwrap();
    if let Some((at, apps)) = cache.as_ref() {
        if at.elapsed() < Duration::from_secs(60) {
            return apps.clone();
        }
    }
    let mut apps = Vec::new();
    for root in ["ProgramData", "APPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
    {
        shortcuts(
            &PathBuf::from(root).join("Microsoft/Windows/Start Menu/Programs"),
            &mut apps,
        );
    }
    apps.sort();
    *cache = Some((Instant::now(), apps.clone()));
    apps
}
pub fn installed_apps_map() -> HashMap<String, PathBuf> {
    installed()
        .into_iter()
        .map(|(name, p)| (Phrase::normalize(&name), p))
        .collect()
}
pub fn installed_apps_with_bundle_ids() -> Vec<(String, String)> {
    installed()
        .into_iter()
        .map(|(name, _)| (name.to_lowercase(), name))
        .collect()
}
pub fn url_for_app_bundle_id(id: &str) -> Option<PathBuf> {
    let name = if id == "com.anthropic.claudefordesktop" {
        "Claude"
    } else {
        id
    };
    installed_apps_map().remove(&Phrase::normalize(name))
}

/// Track only the active recording. Never hold the store lock across a call
/// into a browser. The user can stop or switch calls before it replies.
#[derive(Default)]
pub(crate) struct CaptionPoller {
    meeting: Option<crate::cfa_date::UpperUuid>,
    tracker: crate::model::CaptionTracker,
}

impl CaptionPoller {
    pub(crate) fn poll(&mut self, store: &Mutex<Option<crate::store::EarshotStore>>) -> bool {
        use crate::model::{CaptionBlock, SpeakerMarkers};
        use crate::store::RecorderState;
        let active = store.lock().ok().and_then(|g| {
            let s = g.as_ref()?;
            let call = s.recorder.detected_call.as_ref()?;
            if s.recorder.state != RecorderState::Recording
                || !call.platform.is_browser
                || !MeetingPlatform::looks_like_call(&call.title)
            {
                return None;
            }
            Some((
                s.recorder.current.as_ref()?.id,
                call.title.clone(),
                s.settings.auto_captions,
            ))
        });
        let Some((id, title, enable)) = active else {
            return false;
        };
        if self.meeting != Some(id) {
            self.meeting = Some(id);
            self.tracker = Default::default();
        }
        let captions = request(json!(["captions", id.as_upper_string(), title, enable]))
            .ok()
            .and_then(|data| serde_json::from_value::<Vec<[String; 2]>>(data).ok())
            .unwrap_or_default();
        let blocks: Vec<_> = captions
            .into_iter()
            .filter_map(|[name, text]| {
                let name = SpeakerMarkers::clean(&name)?;
                (name.split_whitespace().count() <= 5).then_some(CaptionBlock { name, text })
            })
            .collect();
        let names = self.tracker.talking(&blocks);
        let mut g = store.lock().unwrap();
        let Some(s) = g.as_mut() else { return false };
        if s.recorder.state != RecorderState::Recording
            || s.recorder.current.as_ref().map(|m| m.id) != Some(id)
            || s.recorder.speaking_now == names
        {
            return false;
        }
        s.recorder.speaking_now = names;
        s.sync_native_panels();
        true
    }
}
