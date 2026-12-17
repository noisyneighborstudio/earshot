#[path = "command_assistant.rs"]
mod assistant;
#[path = "command_offline.rs"]
mod local;
#[path = "command_meeting.rs"]
mod meeting;
#[path = "command_scroll.rs"]
mod scroll;
#[path = "command_shortcuts.rs"]
mod shortcuts;
#[path = "command_vision.rs"]
mod vision;
use super::*;
use crate::{
    macos_ffi as ffi,
    store::{EarshotStore, OverlayPhase, RecorderState},
    voice_actions::{KeyModifier, VoiceCommandsLogic},
    EarshotData, LIVE_CHANGED, LIVE_STORE,
};
use std::{
    ffi::{c_char, c_void, CStr, CString},
    path::PathBuf,
    sync::{Arc, Weak},
    thread,
};

extern "C" {
    fn earshot_selected_field(target: *mut c_void, selection: *mut c_void, consume: bool) -> bool;
    fn earshot_expected_field(old: *mut c_void, new: *mut c_void, name: *const c_char) -> bool;
    fn earshot_screen_access() -> bool;
    fn earshot_capture_source(target: *mut c_void, session: u64, display: bool) -> *mut c_void;
    fn earshot_source_valid(source: *mut c_void) -> bool;
    fn earshot_screen(
        source: *mut c_void,
        session: u64,
        seconds: i32,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        clipboard: i64,
    ) -> bool;
    fn earshot_pointer(target: *mut c_void) -> *mut c_void;
    fn earshot_pointer_click(
        target: *mut c_void,
        selection: *mut c_void,
        session: u64,
        count: i32,
        secondary: bool,
    ) -> bool;
    fn earshot_scan(target: *mut c_void, session: u64, name: *const c_char) -> *mut c_void;
    fn earshot_mark(results: *mut c_void, numbers: bool, owner: u64);
    fn earshot_label(results: *mut c_void, index: u32) -> *mut c_char;
    fn earshot_press(target: *mut c_void, results: *mut c_void, index: u32, session: u64) -> bool;
    fn earshot_hide_marks(owner: u64);
    fn earshot_invocation() -> u64;
    fn earshot_capture_invocation(expected: u64) -> *mut c_void;
    fn earshot_capture() -> *mut c_void;
    fn earshot_matches(t: *mut c_void, path: *const c_char) -> bool;
    fn earshot_release(t: *mut c_void);
    fn earshot_pid(t: *mut c_void) -> i32;
    fn earshot_window_title(t: *mut c_void) -> *mut c_char;
    fn earshot_clipboard() -> i64;
    fn earshot_input(
        t: *mut c_void,
        id: u64,
        code: i32,
        flags: u64,
        literal: *const c_char,
        field: *mut c_void,
        x: i32,
        y: i32,
    ) -> bool;
    fn earshot_panel(mode: i32, message: *const c_char, guide: *const c_char, ticket: u64);
    fn earshot_status(mode: i32, key: *const c_char, guide: *const c_char, seconds: i32);
    fn earshot_group(group: i32) -> bool;
    fn earshot_language(setting: i32) -> i32;
    fn earshot_review_all() -> bool;
    fn earshot_drift() -> i64;
    fn earshot_bar_key() -> i32;
    fn earshot_setup_panel();
    fn earshot_next_review(ticket: u64);
    fn earshot_layout_key(ch: u32, lookup: extern "C" fn(u32) -> i32) -> i32;
}

fn language(setting: i32) -> i32 {
    if cfg!(test) {
        0
    } else {
        unsafe { earshot_language(setting) }
    }
}
pub(crate) fn speech_locale(default: &str) -> String {
    match language(1) {
        1 => "en-US",
        2 => "ko-KR",
        3 => "zh-CN",
        4 => "zh-TW",
        _ => default,
    }
    .into()
}
fn offline() -> bool {
    !cfg!(test) && unsafe { earshot_group(8) }
}

pub(crate) fn shortcut_label() -> &'static str {
    if cfg!(test) || std::env::var_os("EXACT_AGENT").is_some() {
        return "⌥⇧ Space";
    }
    match unsafe { earshot_bar_key() } {
        49 => "⌥⇧ Space",
        40 => "⌥⇧ K",
        _ => "",
    }
}

pub(crate) fn install() {
    unsafe { earshot_setup_panel() }
}

fn layout_key(ch: char) -> Option<u16> {
    extern "C" fn lookup(code: u32) -> i32 {
        char::from_u32(code)
            .and_then(ffi::key_code_for_char)
            .map_or(-1, i32::from)
    }
    u16::try_from(unsafe { earshot_layout_key(ch as u32, lookup) }).ok()
}

struct Target(*mut c_void);
// A retained immutable NSArray. No AppKit views cross threads.
unsafe impl Send for Target {}
unsafe impl Sync for Target {}
impl Drop for Target {
    fn drop(&mut self) {
        unsafe { earshot_release(self.0) }
    }
}
impl Target {
    fn capture() -> Option<Arc<Self>> {
        let ptr = unsafe { earshot_capture() };
        (!ptr.is_null()).then(|| Arc::new(Self(ptr)))
    }
    fn window_label(&self) -> String {
        let ptr = unsafe { earshot_window_title(self.0) };
        if ptr.is_null() {
            return "Untitled window".into();
        }
        let title = unsafe { CStr::from_ptr(ptr) }.to_string_lossy();
        let label = format!("{title:?}");
        unsafe { libc::free(ptr.cast()) };
        label
    }
    fn valid(&self) -> bool {
        unsafe { earshot_matches(self.0, std::ptr::null()) }
    }
}

// The retained native selection is consumed once. No coordinates are persisted.
struct Choices {
    target: Arc<Target>,
    items: *mut c_void,
    expires: Instant,
    revision: u64,
    index: u32,
    label: String,
}
unsafe impl Send for Choices {}
impl Drop for Choices {
    fn drop(&mut self) {
        unsafe { earshot_release(self.items) }
    }
}
static INPUT_REVISION: AtomicU64 = AtomicU64::new(0);
static REVISION: AtomicU64 = AtomicU64::new(0);
impl Choices {
    fn scan(target: &Arc<Target>, session: &Session, name: &str) -> Result<Self, String> {
        let revision = REVISION.load(SeqCst);
        let name = CString::new(name).map_err(|_| "Invalid control name.")?;
        let items = unsafe {
            earshot_scan(
                target.0,
                session.id,
                if name.as_bytes().is_empty() {
                    std::ptr::null()
                } else {
                    name.as_ptr()
                },
            )
        };
        if items.is_null() {
            return Err(
                "No unique visible control. Try Show numbers or choose it manually.".into(),
            );
        }
        Ok(Self {
            items,
            target: target.clone(),
            expires: Instant::now() + Duration::from_secs(20),
            revision,
            index: 0,
            label: String::new(),
        })
    }
    fn select(&mut self, index: u32) -> Result<(), String> {
        self.index = index;
        let ptr = unsafe { earshot_label(self.items, index) };
        if ptr.is_null() {
            return Err("Number unavailable.".into());
        }
        self.label = unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned();
        unsafe { libc::free(ptr.cast()) };
        self.check()
    }
    fn check(&self) -> Result<(), String> {
        if self.revision != REVISION.load(SeqCst)
            || Instant::now() >= self.expires
            || !self.target.valid()
        {
            return Err("Choice expired. Show numbers again.".into());
        }
        Ok(())
    }
}

struct ScrollFollowUp {
    at: Instant,
    target: Arc<Target>,
    direction: String,
    revision: u64,
}

#[derive(Default)]
pub(crate) struct Control {
    pub session: Option<Arc<Session>>,
    target: Option<Arc<Target>>,
    more: Option<ScrollFollowUp>,
    pub running: bool,
    completed: String,
    practice_mic: bool,
    conversation: assistant::Conversation,
    image_model: Option<(String, String)>,
    choices: Option<Choices>,
}

static DX: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
static DY: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
static TOLERANCE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(8);
pub(crate) fn running() -> bool {
    RUNNING.load(SeqCst)
}
pub(crate) fn motion(dx: i64, dy: i64, source: i64) {
    if LIVE_STREAMING.load(SeqCst) || !running() || source == std::process::id() as i64 {
        return;
    }
    let x = DX.fetch_add(dx, SeqCst).saturating_add(dx);
    let y = DY.fetch_add(dy, SeqCst).saturating_add(dy);
    if x.saturating_abs().max(y.saturating_abs()) > TOLERANCE.load(SeqCst) {
        if let Some(s) = current() {
            s.stop()
        }
    }
}

static CURRENT: Mutex<Weak<Session>> = Mutex::new(Weak::new());
// A reservation survives Stop until native teardown finishes. No other
// command microphone or meeting can start in that interval.
static MIC_RESERVED: AtomicBool = AtomicBool::new(false);
static LIVE_STREAMING: AtomicBool = AtomicBool::new(false);
pub(crate) fn mic_reserved() -> bool {
    MIC_RESERVED.load(SeqCst)
}
#[no_mangle]
extern "C" fn earshot_live_remaining(id: u64) -> f64 {
    current()
        .filter(|s| s.id == id && s.active())
        .map_or(0.0, |s| {
            s.deadline
                .saturating_duration_since(Instant::now())
                .as_secs_f64()
        })
}
#[no_mangle]
extern "C" fn earshot_live_ended(id: u64) {
    if let Some(session) = current().filter(|s| s.id == id) {
        session.stop();
    }
}
struct MicReservation;
impl Drop for MicReservation {
    fn drop(&mut self) {
        LIVE_STREAMING.store(false, SeqCst);
        MIC_RESERVED.store(false, SeqCst);
    }
}
static VISIBLE: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);
fn current() -> Option<Arc<Session>> {
    CURRENT.lock().ok()?.upgrade()
}
#[no_mangle]
extern "C" fn earshot_active(id: u64) -> bool {
    current().is_some_and(|s| s.id == id && s.active())
}

fn update(f: impl FnOnce(&mut EarshotStore)) {
    let (Some(store), Some(changed)) = (LIVE_STORE.get(), LIVE_CHANGED.get()) else {
        return;
    };
    if let Ok(mut guard) = store.lock() {
        if let Some(st) = guard.as_mut() {
            f(st)
        }
    }
    EarshotData::notify_changed(changed);
}

fn owned(id: u64, f: impl FnOnce(&mut EarshotStore)) {
    update(|st| {
        if st.control.session.as_ref().is_some_and(|s| s.id == id) {
            f(st)
        }
    })
}
#[no_mangle]
extern "C" fn earshot_prompt_visible(ticket: u64) {
    if let Some(s) = current() {
        s.arm(ticket);
    }
}
#[no_mangle]
extern "C" fn earshot_countdown(id: u64, seconds: i32) {
    owned(id, |_| unsafe {
        earshot_status(3, c"".as_ptr(), prepare_panel(3).as_ptr(), seconds);
    });
}

fn prepare_panel(mode: i32) -> &'static CStr {
    static GUIDES: [OnceLock<CString>; 5] = [const { OnceLock::new() }; 5];
    let selected = language(2);
    VISIBLE.store(mode != 0, SeqCst);
    GUIDES[selected as usize].get_or_init(|| CString::new(guide_for(selected).join("\n")).unwrap())
}

fn status(mode: i32, key: &'static str) {
    let key = CString::new(key).unwrap();
    unsafe { earshot_status(mode, key.as_ptr(), prepare_panel(mode).as_ptr(), 0) }
}

fn panel(st: &mut EarshotStore, mode: i32, text: &str) {
    display(st, mode, text, 0);
}
fn display(_st: &mut EarshotStore, mode: i32, text: &str, ticket: u64) {
    let guide = prepare_panel(mode);
    let msg = CString::new(text.replace('\0', "�")).unwrap();
    unsafe { earshot_panel(mode, msg.as_ptr(), guide.as_ptr(), ticket) }
}
pub(crate) fn finish(st: &mut EarshotStore, text: &str) {
    finish_mode(st, text, 4)
}
fn finish_mode(st: &mut EarshotStore, text: &str, mode: i32) {
    if st.control.practice_mic {
        st.practice.status = text.into();
    }
    if let Some(session) = st.control.session.take() {
        session.stop()
    }
    st.control.running = false;
    st.control.practice_mic = false;
    st.control.target = None;
    RUNNING.store(false, SeqCst);
    panel(st, mode, text);
}
pub(crate) fn stop(st: &mut EarshotStore, hide: bool) {
    st.control.more = None;
    st.control.conversation = Default::default();
    st.control.image_model = None;
    unsafe { vision::earshot_hide_preview(0) }
    st.control.choices = None;
    REVISION.fetch_add(1, SeqCst);
    unsafe { earshot_hide_marks(0) }
    let active = st.control.session.is_some();
    if st.overlay.is_command {
        st.op_hotkey_event("escape", "", 0.0, crate::cfa_date::CfDate::now());
    }
    if active {
        let text = format!(
            "{} Stopped. Inputs already sent cannot be undone.",
            st.control.completed
        );
        finish(st, text.trim());
    }
    if hide || !active {
        panel(st, 0, "")
    }
}

pub(crate) fn dismiss_for_dictation(st: &mut EarshotStore) {
    if VISIBLE.load(SeqCst) {
        if let Some(old) = st.control.session.take() {
            old.stop()
        }
        st.control.target = None;
        panel(st, 0, "");
    }
}

pub(crate) fn begin(st: &mut EarshotStore, voice: bool) {
    start(st, voice, false)
}
fn start(st: &mut EarshotStore, voice: bool, skip_capture: bool) {
    if st.control.practice_mic
        || mic_reserved()
        || st.control.running
        || (!voice && st.overlay.phase != OverlayPhase::Idle)
    {
        return;
    }
    let input_revision = INPUT_REVISION.load(SeqCst);
    let invocation = if skip_capture {
        0
    } else {
        unsafe { earshot_invocation() }
    };
    st.control.completed.clear();
    if let Some(old) = st.control.session.take() {
        old.stop()
    }
    let s = Arc::new(Session::new());
    *CURRENT.lock().unwrap() = Arc::downgrade(&s);
    st.control.session = Some(s.clone());
    let weak = Arc::downgrade(&s);
    thread::spawn(move || {
        while let Some(session) = weak.upgrade() {
            if session.cancelled.load(SeqCst) {
                break;
            }
            if !session.active() {
                owned(session.id, |st| {
                    stop(st, false);
                    status(4, "Command timed out. Reopen Ask Earshot to retry.");
                });
                if let (Some(store), Some(changed)) = (LIVE_STORE.get(), LIVE_CHANGED.get()) {
                    EarshotData::drain_recorder_work(store, changed);
                }
                break;
            }
            thread::sleep(Duration::from_millis(250));
        }
    });
    st.control.target = None;
    if skip_capture {
        return;
    }
    thread::spawn(move || {
        let ptr = unsafe { earshot_capture_invocation(invocation) };
        let target = (!ptr.is_null())
            .then(|| Arc::new(Target(ptr)))
            .filter(|_| ffi::check_permissions().input_monitoring);
        owned(s.id, |st| {
            // A click or key could have selected another window in the same app
            // while AX was resolving the invocation.
            st.control.target = target.filter(|_| INPUT_REVISION.load(SeqCst) == input_revision);
            if !voice && s.active() {
                let hint = if st.control.target.is_none() {
                    "No safe target. Check Accessibility and Input Monitoring, then reopen from a non-secure window."
                } else if st.recorder.state == RecorderState::Recording {
                    "Meeting audio is active. Type a command."
                } else {
                    "Try “find on page” or “scroll down”. Sensitive inputs require review. Esc stops."
                };
                status(1, hint);
            }
        });
    });
}

pub(crate) fn stop_practice(st: &mut EarshotStore) {
    if st.control.practice_mic {
        stop(st, true)
    }
}

pub(crate) fn practice_mic(st: &mut EarshotStore, now_ms: f64, now: crate::cfa_date::CfDate) {
    if mic_reserved()
        || st.control.session.is_some()
        || st.overlay.phase != OverlayPhase::Idle
        || st.recorder.state == RecorderState::Recording
    {
        st.practice.status = "Microphone busy. You can still practice by typing.".into();
        return;
    }
    start(st, true, true);
    st.control.practice_mic = true;
    st.practice.status = "Listening for practice only. Press Finish in the bar.".into();
    st.op_hotkey_event("ask_mic", "", now_ms, now);
    st.overlay.is_command = true;
    st.overlay.phase = OverlayPhase::HandsFree;
    status(2, "Practice only · Say a command and press Finish.");
}

pub(crate) fn partial(st: &mut EarshotStore, text: &str) {
    if st.control.session.is_some() && st.overlay.is_command {
        if is_stop(text) {
            stop(st, false);
            return;
        }
        panel(st, 2, text);
    }
}

#[no_mangle]
unsafe extern "C" fn earshot_bar_action(action: i32, text: *const c_char) {
    let raw = CStr::from_ptr(text).to_string_lossy().into_owned();
    update(|st| match action {
        7 if st.practice.shortcut_pressed() => (),
        0 | 7 => begin(st, false),
        6 if is_stop(&raw) => stop(st, false),
        6 if st.control.session.is_none() && st.overlay.phase == OverlayPhase::Idle => {
            // Replies are always text. Never fall through to desktop matching.
            start(st, false, true);
            if raw.starts_with("/choose ") || raw.starts_with("/follow ") {
                submit(st, &raw);
            } else {
                submit(st, &format!("/follow {raw}"));
            }
        }
        5 if !st.control.running => {
            manage(st, "command settings");
        }
        1 if !st.control.running && st.overlay.phase == OverlayPhase::Idle => submit(st, &raw),
        2 if !st.control.running && st.control.session.is_some() => {
            let now = crate::cfa_date::CfDate::now();
            let ms = chrono::Utc::now().timestamp_millis() as f64;
            if st.overlay.is_command {
                st.op_hotkey_event("finish", "", ms, now);
            } else if st.recorder.state == RecorderState::Recording {
                status(1, "Meeting audio is active. Type a command.");
            } else if st.overlay.phase == OverlayPhase::Idle {
                st.op_hotkey_event("ask_mic", "", ms, now);
                st.overlay.is_command = true;
                st.overlay.phase = OverlayPhase::HandsFree;
                status(2, "Listening… Press Finish to run.");
            }
        }
        3 | 4 => stop(st, action == 4),
        _ => {}
    });
    if let (Some(store), Some(changed)) = (LIVE_STORE.get(), LIVE_CHANGED.get()) {
        EarshotData::drain_recorder_work(store, changed);
    }
}

// The event tap may be disabled by macOS. We cannot tell whether Escape,
// a click, or a window switch happened in the gap. Re-enabling the tap must
// never resume the previous command or make old badges usable again.
fn invalidate_input(session: Option<Arc<Session>>) -> Option<u64> {
    INPUT_REVISION.fetch_add(1, SeqCst);
    REVISION.fetch_add(1, SeqCst);
    let s = session.filter(|s| s.active())?;
    s.stop();
    Some(s.id)
}

pub(crate) fn input_interrupted() {
    let Some(id) = invalidate_input(current()) else {
        return;
    };
    // Avoid blocking the tap on the store. A new session may already own it
    // when this cleanup runs, so only touch the interrupted session.
    thread::spawn(move || {
        owned(id, |st| stop(st, false));
        if let (Some(store), Some(changed)) = (LIVE_STORE.get(), LIVE_CHANGED.get()) {
            EarshotData::drain_recorder_work(store, changed);
        }
    });
}

// Called directly by the event tap. Stop is independent of the store lock.
pub(crate) fn intercept(
    held: bool,
    kind: u32,
    key: i64,
    flags: u64,
    repeat: bool,
    source: i64,
) -> bool {
    if source == std::process::id() as i64 {
        return false;
    }
    INPUT_REVISION.fetch_add(1, SeqCst);
    if kind == 22 {
        REVISION.fetch_add(1, SeqCst);
    }
    let down = kind == 10;
    let mods = flags & 0x1e0000;
    if down && key == 53 && (VISIBLE.load(SeqCst) || current().is_some_and(|s| s.active())) {
        if !repeat {
            if let Some(s) = current() {
                s.stop()
            }
            unsafe { earshot_bar_action(3, c"".as_ptr()) }
        }
        return true;
    }
    if LIVE_STREAMING.load(SeqCst) {
        return false;
    }
    if running() {
        if down && key == 125 && mods == 0x80000 && source == 0 {
            if let Some(ticket) = current().and_then(|s| s.pending_ticket(false)) {
                if !repeat {
                    unsafe { earshot_next_review(ticket) }
                }
                return true;
            }
        }
        if down && key == 36 && mods == 0x80000 {
            if source == 0 && !repeat {
                if let Some(s) = current() {
                    if let Some(ticket) = s.pending_ticket(true) {
                        s.approve(ticket);
                    }
                }
            }
            return true;
        }
        if let Some(s) = current() {
            s.stop()
        }
    } else if !held && down && mods == 0xa0000 && key == unsafe { earshot_bar_key() } as i64 {
        if !repeat {
            unsafe { earshot_bar_action(7, c"".as_ptr()) }
        }
        return true;
    }
    false
}

fn manage(st: &mut EarshotStore, raw: &str) -> bool {
    let text = Phrase::normalize(raw);
    if text == "list commands" {
        let names = st
            .actions
            .iter()
            .map(|e| e.action.name.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        finish(
            st,
            if names.is_empty() {
                "No saved commands."
            } else {
                &names
            },
        );
        return true;
    }
    if text == "command settings" {
        st.edit_request_file = "settings".into();
        stop(st, true);
        return true;
    }
    for op in ["preview", "edit", "duplicate", "delete"] {
        let Some(name) = text.strip_prefix(&format!("{op} command ")) else {
            continue;
        };
        let mut matches = st
            .actions
            .iter()
            .filter(|e| Phrase::normalize(&e.action.name) == name);
        let Some(entry) = matches.next() else {
            finish(st, "Command not found. Try “list commands”.");
            return true;
        };
        if matches.next().is_some() {
            finish(st, "More than one match. Choose the command in Settings.");
            return true;
        }
        if op == "preview" {
            let message = format!(
                "{}\n{}\n{}",
                entry.action.name,
                entry.action.phrases().join(" · "),
                entry
                    .action
                    .steps
                    .iter()
                    .map(ActionStep::describe)
                    .collect::<Vec<_>>()
                    .join(" → ")
            );
            finish(st, &message);
        } else {
            // A duplicate is an unsaved draft. Deletion requires an explicit
            // confirmation in the editor, never an utterance alone.
            st.edit_request_file = format!("{op}:{}", entry.file.display());
            stop(st, true);
        }
        return true;
    }
    false
}

pub(crate) fn submit(st: &mut EarshotStore, raw: &str) {
    if st.control.running {
        return;
    }
    let Some(session) = st.control.session.clone() else {
        return;
    };
    if st.control.practice_mic {
        let result = st.practice.simulate(raw);
        finish(st, &result);
        return;
    }
    if is_stop(raw) {
        stop(st, false);
        return;
    }
    if !session.active() {
        finish(st, "Session expired.");
        return;
    }
    if manage(st, raw) {
        st.control.more = None;
        st.control.choices = None;
        unsafe { earshot_hide_marks(0) }
        return;
    }
    let more = st.control.more.take();
    let choices = st.control.choices.take();
    unsafe { earshot_hide_marks(0) }
    let target = st.control.target.take();
    let draft = if raw == "/meetings" || raw.starts_with("/meetings ") || raw.starts_with("/draft ")
    {
        if !unsafe { earshot_group(6) } {
            finish(
                st,
                "Enable Meeting drafts in the bar’s Settings menu first.",
            );
            return;
        }
        if let Some(filter) = raw.strip_prefix("/meetings") {
            let names = meeting::list(&st.meetings, filter);
            finish(st, &names);
            return;
        }
        Some(meeting::draft(&st.meetings, raw["/draft ".len()..].trim()))
    } else {
        None
    };
    let mic = if raw == "/whisper" || raw == "/live" || raw.starts_with("/live ") {
        if raw != "/whisper"
            && (!matches!(raw, "/live openai" | "/live openai window")
                || !unsafe { earshot_group(9) }
                || offline())
        {
            finish(st,"Enable Live conversation, turn off Offline commands and use /live openai or /live openai window.");
            return;
        }
        if st.recorder.state != RecorderState::Idle
            || st.recorder.finishing
            || st.recorder.detected_call.is_some()
            || MIC_RESERVED.swap(true, SeqCst)
        {
            finish(st, "End the call or recording before using the microphone.");
            return;
        }
        st.control.conversation = Default::default();
        Some(MicReservation)
    } else {
        None
    };
    let image_model = st.control.image_model.clone();
    let mut conversation = [
        "/explain ",
        "/locate ",
        "/ask ",
        "/suggest ",
        "/follow ",
        "/choose ",
        "/models ",
        "/test ",
    ]
    .iter()
    .any(|prefix| raw.starts_with(prefix))
    .then(|| std::mem::take(&mut st.control.conversation));
    let actions = st.actions.iter().map(|a| a.action.clone()).collect();
    let raw = raw.to_string();
    st.control.running = true;
    st.control.completed.clear();
    DX.store(0, SeqCst);
    DY.store(0, SeqCst);
    TOLERANCE.store(unsafe { earshot_drift() }, SeqCst);
    RUNNING.store(true, SeqCst);
    status(3, "Checking target…");
    thread::spawn(move || {
        let id = session.id;
        let work = || -> Result<(), String> {
            if raw == "/describe window" {
                let text = local::execute(&session, local::Model::Vision, target.as_ref())?;
                owned(id, |st| {
                    finish(st, if session.active() { &text } else { "Stopped." })
                });
                return Ok(());
            }
            if let Some(guard) = mic {
                if raw == "/whisper" {
                    let text = local::execute(&session, local::Model::Speech, target.as_ref())?;
                    drop(guard);
                    owned(id, |st| {
                        if !session.active() || is_stop(&text) {
                            stop(st, false);
                            return;
                        }
                        st.control.target = target;
                        st.control.running = false;
                        RUNNING.store(false, SeqCst);
                        panel(st, 7, &text);
                    });
                    return Ok(());
                }
                let result = vision::live(&session, target, raw.ends_with(" window"));
                drop(guard);
                owned(id, |st| finish(st, &result.unwrap_or_else(|e| e)));
                return Ok(());
            }
            if let Some(mut chat) = conversation.take() {
                if offline() {
                    return Err("Offline commands are on. No model requests are allowed.".into());
                }
                if !unsafe { earshot_group(2) } {
                    return Err("Enable Text assistant in the bar’s Settings menu first.".into());
                }
                if raw.starts_with("/models ") || raw.starts_with("/test ") {
                    let probe = assistant::Probe::parse(&raw)?;
                    let message = probe.review();
                    approve_once(&session, &message, || Ok(()))?;
                    owned(id, |_| status(3, "Checking provider…"));
                    if probe.image_model().is_some() {
                        owned(id, |st| st.control.image_model = None);
                    }
                    let result = probe.run(&session)?;
                    if let Some(model) = probe.image_model() {
                        owned(id, |st| {
                            if session.active() {
                                st.control.image_model = Some(model)
                            }
                        });
                    }
                    owned(id, |st| {
                        finish(
                            st,
                            if session.active() {
                                &result
                            } else {
                                "Stopped."
                            },
                        )
                    });
                    return Ok(());
                }
                let answer = if raw.starts_with("/locate ") || raw.starts_with("/explain ") {
                    vision::observe(
                        &mut chat,
                        &raw,
                        &session,
                        target.as_ref().ok_or("No safe window.")?,
                        image_model.as_ref(),
                    )?
                } else {
                    let question = chat.start(&raw)?;
                    let suggest = raw.starts_with("/suggest ");
                    let check = || {
                        if suggest && !target.as_ref().is_some_and(|t| t.valid()) {
                            return Err("A suggestion requires a safe, unchanged target.".into());
                        }
                        Ok(())
                    };
                    check()?;
                    let message = chat.review(&question);
                    approve_once(&session, &message, check)?;
                    check()?;
                    owned(id, |_| status(3, "Waiting for the model…"));
                    match chat.ask(&session, question, assistant::Attachment::None)? {
                        assistant::Response::Point(_) => return Err("Unexpected point.".into()),
                        assistant::Response::Text(text) => format!("Model reply · {text}"),
                        assistant::Response::Sequence(commands) => {
                            scroll::execute(&session, target.ok_or("Missing target.")?, &commands)?
                        }
                        assistant::Response::Proposal(p) => {
                            let target = target.ok_or("Missing target.")?;
                            if !unsafe { earshot_group(p.group()) } {
                                return Err("Command group disabled.".into());
                            }
                            let mut desktop =
                                Mac::bound(target, &format!("Model proposal · {}", p.name()))?;
                            let step = p.step(&desktop.bundle)?;
                            let report = run(&session, &mut desktop, &[step], true, |_| {});
                            summarize(&report)
                        }
                    }
                };
                owned(id, |st| {
                    if session.active() {
                        st.control.conversation = chat;
                        finish_mode(st, &answer, 5);
                    } else {
                        finish(st, "Stopped.")
                    }
                });
                return Ok(());
            }
            let target = target.ok_or("No safe target. Check Accessibility and retry.")?;
            if !session.active() || !target.valid() {
                return Err("Target changed or session expired.".into());
            }
            if raw == "/read window" {
                let text = vision::read_local(&session, target)?;
                owned(id, |st| {
                    finish(st, if session.active() { &text } else { "Stopped." })
                });
                return Ok(());
            }
            if let Some(draft) = draft {
                let step = draft?;
                if !unsafe { earshot_group(5) } {
                    return Err("Enable Editing to insert a draft.".into());
                }
                let mut editor = Mac::bound(
                    target,
                    "Insert draft into the focused field · No send command",
                )?;
                let report = run(&session, &mut editor, &[step], true, |_| {});
                owned(id, |st| finish(st, &summarize(&report)));
                return Ok(());
            }
            let ctx = ffi::capture_command_context();
            if ctx.pid != unsafe { earshot_pid(target.0) } || !target.valid() || !session.active() {
                return Err("Target changed or stopped.".into());
            }
            let mut apps = ffi::installed_apps_map();
            for (alias, name) in [
                ("chrome", "google chrome"),
                ("text edit", "textedit"),
                ("code", "visual studio code"),
            ] {
                if let Some(path) = apps.get(name).cloned() {
                    apps.entry(alias.into()).or_insert(path);
                }
            }
            let matcher = CommandMatcher {
                actions,
                menu: ctx.menu,
                apps,
                bundle_id: ctx.bundle_id,
                url: ctx.url,
            };
            if let Some(request) = VoiceCommandsLogic::action_request(&raw) {
                owned(id, |st| {
                    if !session.active() {
                        finish(st, "Stopped.");
                        return;
                    }
                    let notice =
                        st.add_spoken_command(&request, &matcher, crate::cfa_date::CfDate::now());
                    finish(st, &notice.text);
                    st.overlay.notice = Some(notice);
                    st.sync_native_panels();
                });
                return Ok(());
            }
            let selected = language(2);
            let plan = plan_with_scroll(&matcher, &raw, selected, || {
                more.filter(|last| {
                    last.revision == REVISION.load(SeqCst)
                        && last.at.elapsed() < Duration::from_secs(15)
                        && last.target.valid()
                })
                .map(|last| last.direction)
            })?;
            if plan
                .key_group
                .is_some_and(|group| !unsafe { earshot_group(group as i32) })
            {
                return Err("This command group is off in Ask Earshot settings.".into());
            }
            for step in &plan.steps {
                use ActionStep::*;
                if offline() && matches!(step, OpenUrl(_) | Shortcut(_)) {
                    return Err("Offline commands block URL launches and Shortcuts.".into());
                }
                let group = match step {
                    Mark(_) | Choose(_) | Pointer(_) | ClickControl(_) | ExpectControl(_)
                    | WaitForControl(_) => Some(0),
                    Capture { .. } => Some(1),
                    Scroll(_) | Folder(_) => Some(3),
                    Type(_) => Some(5),
                    _ => None,
                };
                if group.is_some_and(|g| !unsafe { earshot_group(g) }) {
                    return Err(
                        "Enable this command group in the bar’s Settings menu first.".into(),
                    );
                }
            }
            if let [ActionStep::Mark(name)] = &plan.steps[..] {
                let found = Choices::scan(&target, &session, name)?;
                let numbers = name.is_empty();
                let expires = found.expires;
                let revision = found.revision;
                owned(id, |st| {
                    if !session.active() {
                        finish(st, "Stopped.");
                        return;
                    }
                    unsafe { earshot_mark(found.items, numbers, id) }
                    if numbers {
                        st.control.choices = Some(found)
                    }
                    finish(
                        st,
                        if numbers {
                            "Say or type “click two” within 20 seconds."
                        } else {
                            "Control highlighted."
                        },
                    );
                });
                while Instant::now() < expires
                    && REVISION.load(SeqCst) == revision
                    && target.valid()
                {
                    thread::sleep(Duration::from_millis(150));
                }
                unsafe { earshot_hide_marks(id) }
                update(|st| {
                    if st
                        .control
                        .choices
                        .as_ref()
                        .is_some_and(|c| c.expires == expires)
                    {
                        st.control.choices = None;
                    }
                });
                return Ok(());
            }
            let mut desktop = Mac {
                target,
                app: ctx.app_name,
                bundle: matcher.bundle_id,
                apps: matcher.apps,
                prior: String::new(),
                choices,
                expected_field: None,
                shortcut: None,
                clipboard: None,
                capture: None,
            };
            let review = unsafe { earshot_review_all() } || !plan.navigation;
            let report = run(&session, &mut desktop, &plan.steps, review, |r| {
                show_progress(id, r)
            });
            owned(id, |st| {
                if session.active() && report == [Outcome::Dispatched] {
                    if let [ActionStep::Scroll(dir)] = &plan.steps[..] {
                        st.control.more = Some(ScrollFollowUp {
                            at: Instant::now(),
                            target: desktop.target.clone(),
                            direction: dir.clone(),
                            revision: REVISION.load(SeqCst),
                        });
                    }
                }
                finish(st, &summarize(&report))
            });
            Ok(())
        };
        if let Err(e) = work() {
            owned(id, |st| finish(st, &e))
        }
    });
}

fn show_progress(id: u64, report: &[Outcome]) {
    owned(id, |st| {
        let summary = summarize(report);
        st.control.completed = summary.clone();
        panel(st, 3, &summary)
    });
}

struct CaptureSource(*mut c_void);
impl CaptureSource {
    fn bind(target: &Target, session: &Session, display: bool) -> Result<Self, String> {
        let ptr = unsafe { earshot_capture_source(target.0, session.id, display) };
        if ptr.is_null() {
            return Err(
                "Cannot identify a unique capture source. Check focus and screen access.".into(),
            );
        }
        Ok(Self(ptr))
    }
    fn check(&self) -> Result<(), String> {
        if unsafe { earshot_source_valid(self.0) } {
            Ok(())
        } else {
            Err("The approved window or display changed.".into())
        }
    }
}
impl Drop for CaptureSource {
    fn drop(&mut self) {
        unsafe { earshot_release(self.0) }
    }
}

struct Mac {
    capture: Option<CaptureSource>,
    target: Arc<Target>,
    app: String,
    bundle: String,
    apps: std::collections::HashMap<String, PathBuf>,
    prior: String,
    expected_field: Option<Choices>,
    shortcut: Option<shortcuts::Shortcut>,
    clipboard: Option<i64>,
    choices: Option<Choices>,
}

impl Mac {
    fn bound(target: Arc<Target>, prior: &str) -> Result<Self, String> {
        let (pid, app, bundle) = unsafe { ffi::frontmost_app_info() }.ok_or("Missing app.")?;
        if pid != unsafe { earshot_pid(target.0) } || !target.valid() {
            return Err("Target changed.".into());
        }
        Ok(Self {
            target,
            app,
            bundle,
            apps: Default::default(),
            prior: prior.into(),
            choices: None,
            expected_field: None,
            shortcut: None,
            clipboard: None,
            capture: None,
        })
    }

    fn confirm(&mut self, description: String, s: &Session, index: usize) -> Result<(), String> {
        let clipboard = unsafe { earshot_clipboard() };
        self.clipboard = Some(clipboard);
        let effect = if let Some(c) = &self.choices {
            c.check()?;
            if !unsafe { vision::earshot_outline(self.target.0, c.items, c.index, s.id) } {
                return Err("Control changed or obscured. Choose it manually.".into());
            }
            format!("{} · {:?}", description, c.label)
        } else {
            description
        };
        let mut message = format!(
            "{} · {} · Step {}\n",
            self.app,
            self.target.window_label(),
            index + 1,
        );
        if !self.prior.is_empty() {
            message.push_str(&self.prior);
            message.push_str(" · ");
        }
        message.push_str(&effect);
        let result = approve_once(s, &message, || {
            self.check()?;
            if let Some(choice) = &self.choices {
                choice.check()?;
            }
            if unsafe { earshot_clipboard() } != clipboard {
                return Err("Clipboard changed.".into());
            }
            Ok(())
        });
        if self.choices.is_some() {
            unsafe { earshot_hide_marks(s.id) }
        }
        result
    }
}

fn approve_once(
    s: &Session,
    message: &str,
    check: impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    s.request_approval(
        |ticket| owned(s.id, |st| display(st, 3, message, ticket)),
        check,
    )
}
impl Desktop for Mac {
    fn check(&self) -> Result<(), String> {
        if let Some(source) = &self.capture {
            return source.check();
        }
        if self.target.valid() {
            Ok(())
        } else {
            Err("Focus changed or access was denied.".into())
        }
    }
    fn prepare(&mut self, step: &ActionStep, s: &Session) -> Result<(), String> {
        // A delay has no desktop effect. Carry the retained control across it,
        // and bind any following literal edit to that exact AX identity.
        if matches!(step, ActionStep::Wait(_)) {
            return self.check();
        }
        let expected = self.expected_field.take();
        match step {
            ActionStep::Type(_) => {
                self.choices = expected;
                if let Some(field) = &self.choices {
                    field.check()?;
                    if !unsafe { earshot_selected_field(self.target.0, field.items, false) } {
                        return Err("Expected field changed or is not focused.".into());
                    }
                }
            }
            ActionStep::Capture { .. } if !unsafe { earshot_screen_access() } => return Err(
                "Screen Recording is off. Enable it for Earshot in System Settings to use capture."
                    .into(),
            ),
            ActionStep::Capture { display, .. } => {
                self.capture = Some(CaptureSource::bind(&self.target, s, *display)?);
            }
            ActionStep::Pointer(_) => {
                self.check()?;
                let items = unsafe { earshot_pointer(self.target.0) };
                if items.is_null() {
                    return Err("Place the pointer over a named, accessible control.".into());
                }
                let mut found = Choices {
                    target: self.target.clone(),
                    items,
                    index: 0,
                    label: String::new(),
                    expires: Instant::now() + Duration::from_secs(20),
                    revision: REVISION.load(SeqCst),
                };
                found.select(0)?;
                self.choices = Some(found);
            }
            ActionStep::Choose(n) => {
                let choices = self.choices.as_mut().ok_or("Show numbers first.")?;
                choices.select(n - 1)?;
            }
            ActionStep::ClickControl(name)
            | ActionStep::ExpectControl(name)
            | ActionStep::WaitForControl(name) => {
                let wait = matches!(step, ActionStep::WaitForControl(_));
                let start = Instant::now();
                loop {
                    if !s.active() {
                        return Err("Stopped.".into());
                    }
                    if !self.target.valid() {
                        if !wait {
                            return Err("Target changed.".into());
                        }
                        // Only an explicitly expected field may replace the old
                        // focus, within the same application, document and window.
                        let fresh = Target::capture().ok_or("Cannot verify focus.")?;
                        if !unsafe {
                            earshot_expected_field(
                                self.target.0,
                                fresh.0,
                                CString::new(name.as_str())
                                    .map_err(|_| "Invalid name.")?
                                    .as_ptr(),
                            )
                        } {
                            return Err("Expected field not focused.".into());
                        }
                        self.target = fresh;
                    }
                    match Choices::scan(&self.target, s, name) {
                        Ok(mut found) => {
                            found.select(0)?;
                            if matches!(step, ActionStep::ClickControl(_)) {
                                self.choices = Some(found)
                            } else {
                                self.expected_field = Some(found)
                            }
                            return Ok(());
                        }
                        Err(_) if wait && start.elapsed() < Duration::from_secs(3) => {
                            thread::sleep(Duration::from_millis(80))
                        }
                        Err(e) => return Err(e),
                    }
                }
            }
            _ => self.choices = None,
        }
        self.check()
    }
    fn review(&mut self, step: &ActionStep, s: &Session, index: usize) -> Result<(), String> {
        if let ActionStep::Shortcut(name) = step {
            let shortcut = shortcuts::Shortcut::resolve(name, s)?;
            self.confirm(shortcut.description(), s, index)?;
            self.shortcut = Some(shortcut);
            Ok(())
        } else {
            self.confirm(step.describe(), s, index)
        }
    }
    fn dispatch(&mut self, step: &ActionStep, s: &Session) -> Result<Outcome, String> {
        use ActionStep::*;
        let stamp = self.clipboard.take();
        if stamp.is_some_and(|stamp| stamp != unsafe { earshot_clipboard() }) {
            return Err("Clipboard changed.".into());
        }
        let send = |code, flags, text: *const c_char, x, y| {
            let field = if text.is_null() {
                std::ptr::null_mut()
            } else if let Some(choice) = &self.choices {
                choice.check()?;
                choice.items
            } else {
                std::ptr::null_mut()
            };
            if unsafe { earshot_input(self.target.0, s.id, code, flags, text, field, x, y) } {
                Ok(())
            } else {
                Err("Input could not be sent.".to_string())
            }
        };
        let nil = std::ptr::null();
        match step {
            Keystroke(keys) => {
                let k = crate::voice_actions::Keystroke::parse(keys).ok_or("Invalid chord.")?;
                let code = ffi::named_key_code(&k.key)
                    .or_else(|| k.key.chars().next().and_then(layout_key))
                    .ok_or("Key unavailable on this keyboard.")?;
                let flags = k.modifiers.iter().fold(0, |v, m| {
                    v | match m {
                        KeyModifier::Command => 0x100000,
                        KeyModifier::Option => 0x80000,
                        KeyModifier::Control => 0x40000,
                        KeyModifier::Shift => 0x20000,
                    }
                });
                send(code as i32, flags, nil, 0, 0)?;
            }
            Type(text) => {
                let value = CString::new(text.as_str()).map_err(|_| "Invalid text.")?;
                send(0, 0, value.as_ptr(), 0, 0)?;
            }
            Scroll(dir) => {
                let (x, y) = match dir.as_str() {
                    "up" => (0, 5),
                    "down" => (0, -5),
                    "left" => (5, 0),
                    "right" => (-5, 0),
                    _ => return Err("Invalid direction.".into()),
                };
                send(0, 0, nil, x, y)?;
            }
            Menu(path) => ffi::press_menu_item_checked(
                unsafe { earshot_pid(self.target.0) },
                &self.app,
                path,
                &|| self.target.valid() && s.active(),
            )?,
            OpenUrl(url) => ffi::open_url_str(url)?,
            Folder(name) => ffi::open_file_or_app(
                &PathBuf::from(std::env::var_os("HOME").ok_or("Home unavailable.")?).join(name),
            )?,
            OpenApp(name) => {
                let path = self
                    .apps
                    .get(&Phrase::normalize(name))
                    .cloned()
                    .or_else(|| ffi::url_for_app_bundle_id(name))
                    .ok_or("App not installed.")?;
                let expected = CString::new(path.as_os_str().as_encoded_bytes())
                    .map_err(|_| "Invalid app.")?;
                self.check()?;
                if !s.active() {
                    return Err("Stopped.".into());
                }
                ffi::open_file_or_app(&path)?;
                let start = Instant::now();
                loop {
                    if !s.active() || start.elapsed() > Duration::from_secs(4) {
                        return Ok(Outcome::Unverified("Launch target unverified.".into()));
                    }
                    if let Some(t) = Target::capture() {
                        if unsafe { earshot_matches(t.0, expected.as_ptr()) } {
                            self.target = t;
                            self.app = name.clone();
                            break;
                        }
                        if !self.target.valid() {
                            return Ok(Outcome::Unverified(
                                "Unexpected focus change after launch.".into(),
                            ));
                        }
                    }
                    thread::sleep(Duration::from_millis(50));
                }
            }
            Shortcut(name) => {
                let shortcut = self.shortcut.take().ok_or("Shortcut review required.")?;
                let clipboard = stamp.ok_or("Shortcut review required.")?;
                let outcome = shortcut.run(name, s, || {
                    self.check()?;
                    if offline() || unsafe { earshot_clipboard() } != clipboard {
                        return Err("Settings or clipboard changed.".into());
                    }
                    Ok(())
                })?;
                if outcome != Outcome::Dispatched {
                    return Ok(outcome);
                }
            }
            Capture {
                seconds, region, ..
            } => {
                let source = self.capture.take().ok_or("Missing capture source.")?;
                source.check()?;
                let [x, y, w, h] = region.unwrap_or_default().map(u32::from);
                let clipboard = stamp.ok_or("Approval required.")?;
                if !unsafe {
                    earshot_screen(source.0, s.id, *seconds as i32, x, y, w, h, clipboard)
                } {
                    return Err("Capture stopped or failed. Check the source, Screen Recording access and Movies folder. Clips need macOS 15.".into());
                }
            }
            Pointer(kind) => {
                let selection = self.choices.take().ok_or("No pointer target.")?;
                selection.check()?;
                let count = if kind == "double click" { 2 } else { 1 };
                let secondary = matches!(kind.as_str(), "right click" | "secondary click");
                if !unsafe {
                    earshot_pointer_click(self.target.0, selection.items, s.id, count, secondary)
                } {
                    return Err("Pointer or control changed. Check before retrying.".into());
                }
            }
            Choose(_) | ClickControl(_) => {
                let choice = self.choices.take().ok_or("Control unavailable.")?;
                choice.check()?;
                if !unsafe { earshot_press(self.target.0, choice.items, choice.index, s.id) } {
                    return Err("Control changed or press not confirmed. Check manually.".into());
                }
            }
            Mark(_) | WaitForControl(_) | ExpectControl(_) | Wait(_) => unreachable!(),
        }
        if !self.prior.is_empty() {
            self.prior.push_str(" · ");
        }
        self.prior.push_str("Sent");
        Ok(Outcome::Dispatched)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_input_revokes_review_and_invalidates_scans_even_between_sessions() {
        let s = Arc::new(Session::new());
        let revision = REVISION.load(SeqCst);
        let invocation = INPUT_REVISION.load(SeqCst);
        let result = s.request_approval(
            |ticket| {
                assert!(s.arm(ticket));
                assert_eq!(invalidate_input(Some(s.clone())), Some(s.id));
                assert!(!s.approve(ticket));
            },
            || panic!("resumed after interruption"),
        );
        assert!(result.is_err() && !s.active());
        assert_ne!(INPUT_REVISION.load(SeqCst), invocation);
        assert_ne!(REVISION.load(SeqCst), revision);
        let revision = REVISION.load(SeqCst);
        assert_eq!(invalidate_input(None), None);
        assert_ne!(REVISION.load(SeqCst), revision);
    }
}
