//! NN Earshot's Exact Rust data source (`EarshotData`) and shared domain/FFI/MCP crate.

mod agent_connections;
#[cfg(not(target_arch = "wasm32"))]
mod agent_plugins;
pub mod agents_cli;
pub mod cfa_date;
mod conversation;
pub mod hud_anim;
#[cfg(target_os = "macos")]
mod macos_audio_ui;
#[cfg(target_os = "macos")]
mod macos_call_audio;
#[cfg(target_os = "macos")]
mod macos_call_worker;
pub mod macos_ffi;
pub mod macos_hud;
#[cfg(target_os = "macos")]
mod macos_hud_draw;
pub mod macos_speech;
pub mod macos_updater;
pub mod mcp_core;
pub mod mcp_remote;
pub mod mcp_tunnel;
pub mod model;
mod model_audio;
mod model_dictation;
pub mod notes_index;
pub mod snapshot;
pub mod store;
mod store_ops;
mod summary_cli;
mod summary_models;
pub mod voice_actions;
mod voice_router;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_mcp;

#[allow(dead_code, clippy::all)]
pub mod shapes {
    include!(concat!(env!("OUT_DIR"), "/shapes.rs"));
}

use exact_runner::{
    Answer, Changed, DataError, DataSource, HostWork, Outcome, Response, Store, Value,
};
use shapes::ContractValue;
use std::collections::HashSet;
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::OnceLock;
use std::sync::{Arc, Mutex};
use store::EarshotStore;

const TOPIC_EARSHOT: &str = "earshot";

#[cfg(not(target_arch = "wasm32"))]
static LIVE_STORE: OnceLock<Arc<Mutex<Option<EarshotStore>>>> = OnceLock::new();
#[cfg(not(target_arch = "wasm32"))]
static LIVE_CHANGED: OnceLock<Arc<Mutex<Vec<Changed>>>> = OnceLock::new();
#[cfg(not(target_arch = "wasm32"))]
static LIVE_BG_STARTED: AtomicBool = AtomicBool::new(false);
#[cfg(not(target_arch = "wasm32"))]
static AGENTS_PROBING: AtomicBool = AtomicBool::new(false);

pub struct EarshotData {
    configured_data_dir: Option<PathBuf>,
    store: Arc<Mutex<Option<EarshotStore>>>,
    changed: Arc<Mutex<Vec<Changed>>>,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    next_token: u64,
    inflight: HashSet<u64>,
}

impl Default for EarshotData {
    fn default() -> Self {
        #[cfg(target_arch = "wasm32")]
        let (store, changed) = (
            Arc::new(Mutex::new(Some(EarshotStore::new_in_memory()))),
            Arc::new(Mutex::new(Vec::new())),
        );
        #[cfg(not(target_arch = "wasm32"))]
        let (store, changed) = if std::env::var_os("EXACT_AGENT").is_none() && !cfg!(test) {
            (
                Arc::clone(LIVE_STORE.get_or_init(|| Arc::new(Mutex::new(None)))),
                Arc::clone(LIVE_CHANGED.get_or_init(|| Arc::new(Mutex::new(Vec::new())))),
            )
        } else {
            (Arc::new(Mutex::new(None)), Arc::new(Mutex::new(Vec::new())))
        };

        Self {
            configured_data_dir: None,
            store,
            changed,
            next_token: 0,
            inflight: HashSet::new(),
        }
    }
}

impl HostWork for EarshotData {}

impl EarshotData {
    fn notify_changed(changed_arc: &Arc<Mutex<Vec<Changed>>>) {
        if let Ok(g) = changed_arc.lock() {
            for ch in g.iter() {
                ch.topic(TOPIC_EARSHOT);
            }
        }
    }
    fn resolve_storage_dir(configured: Option<PathBuf>) -> Option<PathBuf> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = configured;
            None
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Ok(custom) = std::env::var("EARSHOT_DATA_DIR") {
                let trimmed = custom.trim();
                if !trimmed.is_empty() {
                    return Some(PathBuf::from(trimmed));
                }
            }
            if std::env::var_os("EXACT_AGENT").is_some() {
                return configured.map(|d| d.join("Earshot"));
            }
            let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
            Some(
                PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join("Earshot"),
            )
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn schedule_notice_dismissal(
        st: &EarshotStore,
        store: &Arc<Mutex<Option<EarshotStore>>>,
        changed: &Arc<Mutex<Vec<Changed>>>,
    ) {
        let Some(notice) = &st.overlay.notice else {
            return;
        };
        let seconds = if notice.learned.is_some() || notice.kind == "update" {
            8 // Leave time to act on the notice, then keep the HUD out of the way.
        } else if notice.is_interactive() {
            return;
        } else {
            4
        };
        let started = st.overlay.pressed_at_ms;
        let text = notice.text.clone();
        let store = Arc::clone(store);
        let changed = Arc::clone(changed);
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(seconds));
            {
                let Ok(mut guard) = store.lock() else { return };
                let Some(st) = guard.as_mut() else { return };
                if st.overlay.phase != store::OverlayPhase::Idle
                    || st.overlay.hovering
                    || st.overlay.pressed_at_ms != started
                    || !st.overlay.notice.as_ref().is_some_and(|n| n.text == text)
                {
                    return;
                }
                st.overlay.notice = None;
                st.sync_native_panels();
            }
            Self::notify_changed(&changed);
        });
    }

    // A single stop action can queue both speech cancellation and note generation.
    // Drain both after releasing the store lock, regardless of the action source.
    #[cfg(not(target_arch = "wasm32"))]
    fn drain_recorder_work(
        store: &Arc<Mutex<Option<EarshotStore>>>,
        changed: &Arc<Mutex<Vec<Changed>>>,
    ) {
        Self::drain_speech_cmd(store, changed);
        Self::drain_summarize_job(store, changed);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn drain_speech_cmd(
        store_arc: &Arc<Mutex<Option<EarshotStore>>>,
        changed_arc: &Arc<Mutex<Vec<Changed>>>,
    ) {
        let cmd = store_arc.lock().ok().and_then(|mut g| {
            let st = g.as_mut()?;
            let cmd = st.pending_speech_cmd.take()?;
            let uid = st.settings.microphone.as_ref().map(|mic| mic.uid.clone());
            Some((cmd, uid))
        });
        let Some((cmd, input_uid)) = cmd else {
            return;
        };
        match cmd {
            store::SpeechCommand::StartDictation { locale, vocab } => {
                let s_lvl = Arc::clone(store_arc);
                let s_part = Arc::clone(store_arc);
                let s_fin = Arc::clone(store_arc);
                let c_part = Arc::clone(changed_arc);
                let c_fin = Arc::clone(changed_arc);
                let cbs = macos_speech::SpeechCallbacks {
                    on_words: Arc::new(|_| {}),
                    on_level: Arc::new(move |lvl| {
                        if let Ok(mut g) = s_lvl.lock() {
                            if let Some(st) = g.as_mut() {
                                st.overlay.level = lvl;
                                st.sync_native_panels();
                            }
                        }
                    }),
                    on_partial: Arc::new(move |text| {
                        if let Ok(mut g) = s_part.lock() {
                            if let Some(st) = g.as_mut() {
                                if st.overlay.phase == store::OverlayPhase::Listening
                                    || st.overlay.phase == store::OverlayPhase::HandsFree
                                {
                                    let cleaned = st.vocabulary().apply(&text);
                                    st.overlay.partial = cleaned;
                                    st.sync_native_panels();
                                }
                            }
                        }
                        Self::notify_changed(&c_part);
                    }),
                    on_final: Arc::new(move |text, err| {
                        let now = cfa_date::CfDate::now();
                        if let Ok(mut g) = s_fin.lock() {
                            if let Some(st) = g.as_mut() {
                                st.complete_live_dictation(&text, err.as_deref(), now);
                                Self::schedule_notice_dismissal(st, &s_fin, &c_fin);
                            }
                        }
                        Self::notify_changed(&c_fin);
                    }),
                };
                if let Err(err) = macos_speech::start_session(
                    &locale,
                    &vocab,
                    macos_speech::Source::Dictation(input_uid),
                    cbs,
                    || true,
                ) {
                    let now = cfa_date::CfDate::now();
                    if let Ok(mut g) = store_arc.lock() {
                        if let Some(st) = g.as_mut() {
                            st.complete_live_dictation("", Some(&err), now);
                        }
                    }
                    Self::notify_changed(changed_arc);
                }
            }
            store::SpeechCommand::FinishDictation => {
                macos_speech::finish_session();
            }
            store::SpeechCommand::CancelDictation => {
                macos_speech::cancel_session();
            }
            store::SpeechCommand::StartRecording {
                id,
                locale,
                vocab,
                computer_audio,
            } => {
                let still_recording = || {
                    store_arc.lock().ok().is_some_and(|guard| {
                        guard.as_ref().is_some_and(|st| {
                            st.recorder.state == store::RecorderState::Recording
                                && st.recorder.current.as_ref().map(|m| m.id) == Some(id)
                        })
                    })
                };
                if !still_recording() {
                    return;
                }
                macos_speech::stop_recording();
                for source in macos_speech::recording_sources(input_uid, computer_audio) {
                    let speaker = source.speaker();
                    let store = Arc::clone(store_arc);
                    let changed = Arc::clone(changed_arc);
                    let update = move |text: String, mode: &str, error: Option<String>| {
                        if let Ok(mut guard) = store.lock() {
                            let Some(st) = guard.as_mut() else { return };
                            if st.recorder.current.as_ref().map(|m| m.id) != Some(id) {
                                return;
                            }
                            let issue = if speaker == "me" {
                                &mut st.recorder.mic_error
                            } else {
                                &mut st.recorder.call_error
                            };
                            if let Some(err) = error {
                                *issue = err;
                            } else if !text.trim().is_empty() {
                                issue.clear();
                            }
                            if !text.trim().is_empty() {
                                st.op_transcript_chunk(speaker, &text, mode);
                            }
                        }
                        Self::notify_changed(&changed);
                    };
                    let partial = update.clone();
                    let finalized = update.clone();
                    let levels = Arc::clone(store_arc);
                    let timed_store = Arc::clone(store_arc);
                    let timed_changed = Arc::clone(changed_arc);
                    let cbs = macos_speech::SpeechCallbacks {
                        on_words: Arc::new(move |words| {
                            if let Ok(mut guard) = timed_store.lock() {
                                if let Some(st) = guard.as_mut().filter(|s| {
                                    s.recorder.current.as_ref().map(|m| m.id) == Some(id)
                                }) {
                                    st.apply_timed_words(speaker, words);
                                }
                            }
                            Self::notify_changed(&timed_changed);
                        }),
                        on_level: Arc::new(move |lvl| {
                            if speaker == "me" {
                                if let Ok(mut guard) = levels.try_lock() {
                                    if let Some(st) = guard.as_mut().filter(|s| {
                                        s.recorder.current.as_ref().map(|m| m.id) == Some(id)
                                    }) {
                                        st.recorder.mic_level = lvl;
                                        st.sync_native_panels();
                                    }
                                }
                            }
                        }),
                        on_partial: Arc::new(move |text| partial(text, "partial", None)),
                        on_final: Arc::new(move |text, err| finalized(text, "final", err)),
                    };
                    if let Err(err) =
                        macos_speech::start_session(&locale, &vocab, source, cbs, still_recording)
                    {
                        update(String::new(), "final", Some(err));
                    }
                }
            }
            store::SpeechCommand::StopRecording { id, now } => {
                let store = Arc::clone(store_arc);
                let changed = Arc::clone(changed_arc);
                std::thread::spawn(move || {
                    macos_speech::finish_recording();
                    if let Ok(mut guard) = store.lock() {
                        if let Some(st) = guard
                            .as_mut()
                            .filter(|s| s.recorder.current.as_ref().map(|m| m.id) == Some(id))
                        {
                            st.finish_recording(now);
                        }
                    }
                    Self::drain_summarize_job(&store, &changed);
                    Self::notify_changed(&changed);
                });
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn drain_summarize_job(
        store_arc: &Arc<Mutex<Option<EarshotStore>>>,
        changed_arc: &Arc<Mutex<Vec<Changed>>>,
    ) {
        let job = store_arc
            .lock()
            .ok()
            .and_then(|mut g| g.as_mut()?.pending_summarize.take());
        let Some(job) = job else {
            return;
        };
        let job_id = job.meeting.id;
        let original_title = job.meeting.title.clone();
        let store_bg = Arc::clone(store_arc);
        let changed_bg = Arc::clone(changed_arc);
        let spawned = std::thread::Builder::new()
            .name("studio.noisyneighbor.earshot.summarize".into())
            .spawn(move || {
                let result = job.run();
                if let Ok(mut g) = store_bg.lock() {
                    if let Some(st) = g.as_mut() {
                        if let Some(mut latest) =
                            st.meetings.iter().find(|m| m.id == job_id).cloned()
                        {
                            EarshotStore::apply_summary_result(
                                &mut latest,
                                &original_title,
                                result,
                            );
                            st.save_meeting_in_list(latest);
                        }
                        if st.recorder.state == store::RecorderState::Summarizing
                            && st.recorder.current.as_ref().map(|m| m.id) == Some(job_id)
                        {
                            st.recorder.state = store::RecorderState::Idle;
                            st.recorder.current = None;
                        }
                        st.sync_native_panels();
                    }
                }
                Self::notify_changed(&changed_bg);
            });
        if let Err(err) = spawned {
            if let Ok(mut g) = store_arc.lock() {
                if let Some(st) = g.as_mut() {
                    if let Some(mut latest) = st.meetings.iter().find(|m| m.id == job_id).cloned() {
                        latest.summary_error =
                            Some(format!("Could not start note generation: {err}"));
                        st.save_meeting_in_list(latest);
                    }
                    if st.recorder.state == store::RecorderState::Summarizing
                        && st.recorder.current.as_ref().map(|m| m.id) == Some(job_id)
                    {
                        st.recorder.state = store::RecorderState::Idle;
                        st.recorder.current = None;
                    }
                    st.sync_native_panels();
                }
            }
            Self::notify_changed(changed_arc);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn spawn_refresh_agents(
        store_arc: Arc<Mutex<Option<EarshotStore>>>,
        changed_arc: Arc<Mutex<Vec<Changed>>>,
    ) {
        if std::env::var_os("EXACT_AGENT").is_some()
            || cfg!(test)
            || AGENTS_PROBING.swap(true, Ordering::SeqCst)
        {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("earshot-probe-agents".into())
            .spawn(move || {
                let (_, helper, _) = agents_cli::current_app_and_helper();
                let probed = agents_cli::probe_all_agents(&helper);
                if let Ok(mut g) = store_arc.lock() {
                    if let Some(st) = g.as_mut() {
                        for (kind, status) in probed {
                            if st.agent_statuses.get(&kind)
                                != Some(&agents_cli::AgentStatus::Updating)
                            {
                                st.agent_statuses.insert(kind, status);
                            }
                        }
                    }
                }
                AGENTS_PROBING.store(false, Ordering::SeqCst);
                Self::notify_changed(&changed_arc);
            });
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn spawn_claim_remote_mcp(
        store_arc: Arc<Mutex<Option<EarshotStore>>>,
        changed_arc: Arc<Mutex<Vec<Changed>>>,
        desired_raw: String,
    ) {
        let _ = std::thread::Builder::new()
            .name("earshot-claim-tunnel".into())
            .spawn(move || {
                let (old_slug, old_secret) = store_arc
                    .lock()
                    .ok()
                    .and_then(|g| {
                        let s = g.as_ref()?;
                        Some((
                            s.settings.remote_mcp_tunnel_slug.clone(),
                            s.settings.remote_mcp_tunnel_secret.clone(),
                        ))
                    })
                    .unwrap_or_default();
                let desired = mcp_tunnel::normalize_slug(&desired_raw);
                let existing_secret = if desired == old_slug {
                    old_secret.as_str()
                } else {
                    ""
                };
                let relay = mcp_tunnel::relay_base_url();
                match mcp_tunnel::claim_tunnel(&relay, &desired, existing_secret) {
                    Ok(claimed) => {
                        if !old_slug.is_empty()
                            && !old_secret.is_empty()
                            && old_slug != claimed.slug
                        {
                            let _ = mcp_tunnel::release_tunnel(&relay, &old_slug, &old_secret);
                        }
                        if let Ok(mut g) = store_arc.lock() {
                            if let Some(st) = g.as_mut() {
                                st.remote_mcp_claiming = false;
                                st.remote_mcp_error.clear();
                                st.settings.remote_mcp_tunnel_slug = claimed.slug;
                                st.settings.remote_mcp_tunnel_secret = claimed.tunnel_secret;
                                st.settings.remote_mcp_use_custom_url = false;
                                st.settings.remote_mcp_enabled = true;
                                if st.settings.remote_mcp_access_code.trim().is_empty() {
                                    st.settings.remote_mcp_access_code =
                                        mcp_remote::generate_access_code();
                                }
                                st.persist_settings();
                                st.sync_remote_mcp();
                            }
                        }
                    }
                    Err(err) => {
                        if let Ok(mut g) = store_arc.lock() {
                            if let Some(st) = g.as_mut() {
                                st.remote_mcp_claiming = false;
                                st.remote_mcp_error = err;
                            }
                        }
                    }
                }
                Self::notify_changed(&changed_arc);
            });
    }

    #[cfg(target_os = "macos")]
    fn refresh_audio_inputs(store: &Mutex<Option<EarshotStore>>) -> bool {
        let inputs = macos_ffi::list_audio_inputs();
        let Ok(mut guard) = store.lock() else {
            return false;
        };
        let Some(st) = guard.as_mut() else {
            return false;
        };
        if inputs == st.audio_inputs {
            return false;
        }
        st.audio_inputs = inputs;
        true
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn hud_action_handler(
        store_arc: &Arc<Mutex<Option<EarshotStore>>>,
        changed_arc: &Arc<Mutex<Vec<Changed>>>,
    ) -> macos_hud::HudActionFn {
        let store_hud = Arc::clone(store_arc);
        let changed_hud = Arc::clone(changed_arc);
        Arc::new(move |op, arg| {
            let now_ms = chrono::Utc::now().timestamp_millis() as f64;
            if let Ok(mut guard) = store_hud.lock() {
                if let Some(st) = guard.as_mut() {
                    if op == "set_pill_dock" {
                        st.dispatch_action("set_setting", "pillDock", arg, "", now_ms);
                    } else {
                        st.dispatch_action(op, arg, "", "", now_ms);
                        if op == "overlay_undo_learned"
                            || (op == "overlay_hover" && !st.overlay.hovering)
                        {
                            Self::schedule_notice_dismissal(st, &store_hud, &changed_hud);
                        }
                    }
                }
            }
            Self::drain_recorder_work(&store_hud, &changed_hud);
            Self::notify_changed(&changed_hud);
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start_live_background_services(
        store_arc: Arc<Mutex<Option<EarshotStore>>>,
        changed_arc: Arc<Mutex<Vec<Changed>>>,
    ) {
        if std::env::var_os("EXACT_AGENT").is_some() || LIVE_BG_STARTED.swap(true, Ordering::SeqCst)
        {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            let changed_fn = Arc::clone(&changed_arc);
            macos_ffi::set_fn_emoji_notifier(move || Self::notify_changed(&changed_fn));
            Self::refresh_audio_inputs(&store_arc);
        }
        macos_speech::request_speech_authorization();

        macos_hud::set_action_handler(Self::hud_action_handler(&store_arc, &changed_arc));

        // Start Sparkle auto-updater (release builds with SUFeedURL; gentle tray reminders).
        let store_upd = Arc::clone(&store_arc);
        let changed_upd = Arc::clone(&changed_arc);
        macos_updater::start(Arc::new(move |pending_version| {
            if let Ok(mut g) = store_upd.lock() {
                if let Some(st) = g.as_mut() {
                    st.set_pending_update(pending_version);
                }
            }
            Self::notify_changed(&changed_upd);
        }));

        // Push live Remote MCP server / tunnel / OAuth changes immediately to every open window.
        let changed_remote = Arc::clone(&changed_arc);
        mcp_remote::set_status_notifier(Arc::new(move || {
            Self::notify_changed(&changed_remote);
        }));

        // Show startup SplashPill ("Earshot is on") and start Remote MCP server if enabled.
        if let Ok(g) = store_arc.lock() {
            if let Some(st) = g.as_ref() {
                st.sync_native_panels();
                st.sync_remote_mcp();
            }
        }
        Self::spawn_refresh_agents(Arc::clone(&store_arc), Arc::clone(&changed_arc));

        let initial_hotkey = store_arc
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|s| s.settings.hotkey))
            .unwrap_or_default();

        // Global hotkey tap -> updates EarshotStore, drives speech engine, and announces topic wake.
        let store_hk = Arc::clone(&store_arc);
        let changed_hk = Arc::clone(&changed_arc);
        macos_ffi::start_hotkey_monitor(
            initial_hotkey,
            Arc::new(move |ev| {
                if let Ok(mut guard) = store_hk.lock() {
                    if let Some(st) = guard.as_mut() {
                        let now_ms = chrono::Utc::now().timestamp_millis() as f64;
                        match ev {
                            macos_ffi::NativeHotkeyEvent::Press(at) => {
                                st.dispatch_action("hotkey_event", "press", "", "", at);
                            }
                            macos_ffi::NativeHotkeyEvent::Release(at) => {
                                st.dispatch_action("hotkey_event", "release", "", "", at);
                            }
                            macos_ffi::NativeHotkeyEvent::Chord => {
                                st.dispatch_action("hotkey_event", "chord", "", "", now_ms);
                            }
                            macos_ffi::NativeHotkeyEvent::Command => {
                                st.dispatch_action("hotkey_event", "command", "", "", now_ms);
                            }
                            macos_ffi::NativeHotkeyEvent::Escape => {
                                st.dispatch_action("hotkey_event", "escape", "", "", now_ms);
                            }
                        }
                    }
                }
                Self::drain_recorder_work(&store_hk, &changed_hk);
                Self::notify_changed(&changed_hk);
            }),
        );

        // Background 1-second loop: recording HUD timer tick + 2-second permissions & call detector poll.
        let store_det = Arc::clone(&store_arc);
        let changed_det = Arc::clone(&changed_arc);
        std::thread::Builder::new()
            .name("studio.noisyneighbor.earshot.detector".into())
            .spawn(move || {
                let own_pid = std::process::id() as i32;
                let mut seen_streak = 0usize;
                let mut missing_streak = 0usize;
                let mut last_remote_status = mcp_remote::RemoteMcpStatus::default();
                let mut last_perms = macos_ffi::check_permissions();
                let mut ticks = 0u64;
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    ticks += 1;
                    let mut woke = false;

                    // Keep live recording pill elapsed timer ticking smoothly.
                    if let Ok(mut g) = store_det.lock() {
                        if let Some(s) = g.as_mut() {
                            if s.show_queued_update() {
                                Self::schedule_notice_dismissal(s, &store_det, &changed_det);
                                woke = true;
                            } else if s.recorder.state == store::RecorderState::Recording {
                                s.sync_native_panels();
                            }
                        }
                    }
                    // Watch Remote MCP server / tunnel status & authorized token count every second.
                    let root_for_remote = store_det
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().and_then(|s| s.root_dir.clone()));
                    let remote_now =
                        mcp_remote::current_app_server_status(root_for_remote.as_deref());
                    if remote_now != last_remote_status {
                        last_remote_status = remote_now;
                        woke = true;
                    }

                    if !ticks.is_multiple_of(2) {
                        if woke {
                            Self::notify_changed(&changed_det);
                        }
                        continue;
                    }

                    #[cfg(target_os = "macos")]
                    {
                        woke |= Self::refresh_audio_inputs(&store_det);
                    }

                    // Watch macOS TCC permission changes so checklist/popover updates immediately.
                    let perms_now = macos_ffi::check_permissions();
                    if perms_now != last_perms {
                        last_perms = perms_now;
                        if perms_now.microphone {
                            macos_speech::request_speech_authorization();
                        }
                        woke = true;
                    }

                    let mode_and_active = store_det.lock().ok().and_then(|g| {
                        let s = g.as_ref()?;
                        Some((s.settings.meeting_mode, s.recorder.detected_call.clone()))
                    });
                    let Some((mode, active)) = mode_and_active else {
                        if woke {
                            Self::notify_changed(&changed_det);
                        }
                        continue;
                    };
                    if mode == model::MeetingMode::Off {
                        seen_streak = 0;
                        missing_streak = 0;
                        if woke {
                            Self::notify_changed(&changed_det);
                        }
                        continue;
                    }
                    let holders = macos_ffi::list_audio_processes();
                    let found = model::MeetingDetectorLogic::resolve(
                        &holders,
                        own_pid,
                        active.as_ref(),
                        macos_ffi::window_titles_for_platform,
                    );
                    if let Some(call) = found {
                        missing_streak = 0;
                        seen_streak += 1;
                        if active.is_none()
                            && seen_streak >= model::MeetingDetectorLogic::START_AFTER_POLLS
                        {
                            if let Ok(mut g) = store_det.lock() {
                                if let Some(s) = g.as_mut() {
                                    s.dismiss_update_notice();
                                    s.recorder.detected_call = Some(call.clone());
                                    match s.settings.meeting_mode {
                                        model::MeetingMode::Ask => {
                                            s.recorder.call_prompt = Some(call);
                                            s.sync_native_panels();
                                        }
                                        model::MeetingMode::Automatic => {
                                            let now_ms =
                                                chrono::Utc::now().timestamp_millis() as f64;
                                            s.dispatch_action(
                                                "record_start",
                                                &call.platform.name,
                                                "",
                                                "",
                                                now_ms,
                                            );
                                        }
                                        model::MeetingMode::Off => {}
                                    }
                                    woke = true;
                                }
                            }
                            Self::drain_recorder_work(&store_det, &changed_det);
                        }
                    } else {
                        seen_streak = 0;
                        missing_streak += 1;
                        if active.is_some()
                            && missing_streak >= model::MeetingDetectorLogic::END_AFTER_POLLS
                        {
                            if let Ok(mut g) = store_det.lock() {
                                if let Some(s) = g.as_mut() {
                                    s.recorder.detected_call = None;
                                    s.recorder.call_prompt = None;
                                    if s.recorder.state == store::RecorderState::Recording {
                                        let now_ms = chrono::Utc::now().timestamp_millis() as f64;
                                        s.dispatch_action("record_stop", "", "", "", now_ms);
                                    } else {
                                        s.sync_native_panels();
                                    }
                                    woke = true;
                                }
                            }
                            Self::drain_recorder_work(&store_det, &changed_det);
                        }
                    }
                    if woke {
                        Self::notify_changed(&changed_det);
                    }
                }
            })
            .ok();
    }

    fn evaluate_now(&self, source: &str, args: &[Value]) -> Result<Value, DataError> {
        let mut guard = self
            .store
            .lock()
            .map_err(|_| DataError::Unavailable("store lock poisoned".into()))?;
        let st = guard
            .as_mut()
            .ok_or_else(|| DataError::Unavailable("store not initialized".into()))?;

        match source {
            "loadSnapshot" => {
                let now_ms = args.first().and_then(Value::as_number).unwrap_or(0.0);
                Ok(snapshot::build_snapshot(st, now_ms).to_value())
            }
            "loadMeetingDetail" => {
                let id = args.first().and_then(Value::as_str).unwrap_or("");
                let now_ms = args.get(1).and_then(Value::as_number).unwrap_or(0.0);
                Ok(snapshot::build_meeting_detail(st, id, now_ms).to_value())
            }
            "dispatchAction" => {
                let op = args.first().and_then(Value::as_str).unwrap_or("");
                let a = args.get(1).and_then(Value::as_str).unwrap_or("");
                let b = args.get(2).and_then(Value::as_str).unwrap_or("");
                let c = args.get(3).and_then(Value::as_str).unwrap_or("");
                let now_ms = args.get(4).and_then(Value::as_number).unwrap_or(0.0);

                // Run slow CLI/network probes off the UI thread in live mode so Settings -> Agents
                // switches and clicks stay instant.
                #[cfg(not(target_arch = "wasm32"))]
                if std::env::var_os("EXACT_AGENT").is_none() && !cfg!(test) {
                    if op == "refresh_agents" {
                        st.agent_feedback.clear();
                        st.agent_error.clear();
                        drop(guard);
                        Self::spawn_refresh_agents(
                            Arc::clone(&self.store),
                            Arc::clone(&self.changed),
                        );
                        return Ok(
                            snapshot::to_action_reply(store::ActionReplyData::ok()).to_value()
                        );
                    }
                    if op == "set_setting"
                        && a == "remoteMcpEnabled"
                        && matches!(
                            b.trim().to_lowercase().as_str(),
                            "true" | "1" | "on" | "yes"
                        )
                        && !st.settings.remote_mcp_use_custom_url
                        && (st.settings.remote_mcp_tunnel_slug.trim().is_empty()
                            || st.settings.remote_mcp_tunnel_secret.trim().is_empty())
                    {
                        let desired = st.settings.remote_mcp_tunnel_slug.clone();
                        st.remote_mcp_error.clear();
                        st.remote_mcp_claiming = true;
                        drop(guard);
                        Self::notify_changed(&self.changed);
                        Self::spawn_claim_remote_mcp(
                            Arc::clone(&self.store),
                            Arc::clone(&self.changed),
                            desired,
                        );
                        return Ok(
                            snapshot::to_action_reply(store::ActionReplyData::ok()).to_value()
                        );
                    }
                    if op == "claim_remote_mcp_subdomain" {
                        let desired = mcp_tunnel::normalize_slug(a);
                        if !desired.is_empty() {
                            if let Err(err) = mcp_tunnel::validate_slug(&desired) {
                                st.remote_mcp_error = err.clone();
                                drop(guard);
                                Self::notify_changed(&self.changed);
                                return Ok(snapshot::to_action_reply(store::ActionReplyData::err(
                                    err,
                                ))
                                .to_value());
                            }
                            let cur_status =
                                mcp_remote::current_app_server_status(st.root_dir.as_deref());
                            if desired == st.settings.remote_mcp_tunnel_slug
                                && !st.settings.remote_mcp_tunnel_secret.trim().is_empty()
                                && cur_status.tunnel_state == "connected"
                            {
                                st.remote_mcp_error.clear();
                                st.settings.remote_mcp_use_custom_url = false;
                                st.settings.remote_mcp_enabled = true;
                                if st.settings.remote_mcp_access_code.trim().is_empty() {
                                    st.settings.remote_mcp_access_code =
                                        mcp_remote::generate_access_code();
                                }
                                st.persist_settings();
                                st.sync_remote_mcp();
                                drop(guard);
                                Self::notify_changed(&self.changed);
                                return Ok(snapshot::to_action_reply(store::ActionReplyData::ok())
                                    .to_value());
                            }
                        }
                        st.remote_mcp_error.clear();
                        st.remote_mcp_claiming = true;
                        drop(guard);
                        Self::notify_changed(&self.changed);
                        Self::spawn_claim_remote_mcp(
                            Arc::clone(&self.store),
                            Arc::clone(&self.changed),
                            desired,
                        );
                        return Ok(
                            snapshot::to_action_reply(store::ActionReplyData::ok()).to_value()
                        );
                    }
                }

                if op == "agent_connection" {
                    self.agent_connection(st, a, b);
                    drop(guard);
                    Self::notify_changed(&self.changed);
                    return Ok(snapshot::to_action_reply(store::ActionReplyData::ok()).to_value());
                }
                if matches!(
                    op,
                    "install_plugin"
                        | "remove_plugin"
                        | "install_agent"
                        | "remove_agent"
                        | "refresh_agents"
                ) {
                    st.agent_feedback.clear();
                }
                if op == "install_plugin" || op == "remove_plugin" {
                    use agents_cli::{AgentKind, AgentStatus};
                    let install = op == "install_plugin";
                    let reply = match AgentKind::from_id(a) {
                        Some(kind @ (AgentKind::ClaudeCode | AgentKind::Codex))
                            if st.agent_statuses.get(&kind)
                                == Some(if install {
                                    &AgentStatus::NotConnected
                                } else {
                                    &AgentStatus::Plugin
                                }) =>
                        {
                            if cfg!(any(test, target_arch = "wasm32"))
                                || std::env::var_os("EXACT_AGENT").is_some()
                            {
                                st.agent_statuses.insert(
                                    kind,
                                    if install {
                                        AgentStatus::Plugin
                                    } else {
                                        AgentStatus::NotConnected
                                    },
                                );
                            } else {
                                #[cfg(not(target_arch = "wasm32"))]
                                self.change_agent_plugin(st, kind, install);
                            }
                            store::ActionReplyData::ok()
                        }
                        _ => store::ActionReplyData::err(
                            "Refresh agent connections before changing the plugin.",
                        ),
                    };
                    drop(guard);
                    Self::notify_changed(&self.changed);
                    return Ok(snapshot::to_action_reply(reply).to_value());
                }
                let reply = st.dispatch_action(op, a, b, c, now_ms);
                #[cfg(not(target_arch = "wasm32"))]
                if reply.ok
                    && op == "install_agent"
                    && std::env::var_os("EXACT_AGENT").is_none()
                    && !cfg!(test)
                {
                    if let Some(kind) = agents_cli::AgentKind::from_id(a) {
                        self.observe_local_install(kind);
                    }
                }
                #[cfg(not(target_arch = "wasm32"))]
                if reply.ok
                    && ((op == "settings_tab_changed" && a == "summaries")
                        || op == "refresh_summary_models")
                {
                    let provider = if op == "refresh_summary_models" {
                        a
                    } else {
                        ""
                    };
                    self.refresh_summary_models(st, provider);
                }
                drop(guard);
                #[cfg(not(target_arch = "wasm32"))]
                {
                    Self::drain_recorder_work(&self.store, &self.changed);
                }
                Self::notify_changed(&self.changed);
                Ok(snapshot::to_action_reply(reply).to_value())
            }
            _ => Err(DataError::UnknownSource(source.into())),
        }
    }
}

impl DataSource for EarshotData {
    fn query(&mut self, source: &str, args: &[Value]) -> Result<Value, DataError> {
        match source {
            "loadSnapshot" | "loadMeetingDetail" | "dispatchAction" => {
                #[cfg(target_arch = "wasm32")]
                {
                    self.evaluate_now(source, args)
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let is_ready = self.store.lock().map(|g| g.is_some()).unwrap_or(false);
                    if is_ready {
                        self.evaluate_now(source, args)
                    } else {
                        Err(DataError::Unavailable(source.into()))
                    }
                }
            }
            _ => Err(DataError::UnknownSource(source.into())),
        }
    }

    fn answer(
        &mut self,
        runner_store: &mut Store,
        source: &str,
        args: &[Value],
    ) -> Result<Answer, DataError> {
        if !matches!(
            source,
            "loadSnapshot" | "loadMeetingDetail" | "dispatchAction"
        ) {
            return Err(DataError::UnknownSource(source.into()));
        }
        if matches!(source, "loadSnapshot" | "loadMeetingDetail") {
            runner_store.observe_topic(TOPIC_EARSHOT);
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            let is_initialized = self.store.lock().map(|g| g.is_some()).unwrap_or(false);
            if !is_initialized {
                self.next_token += 1;
                let token = self.next_token;
                self.inflight.insert(token);
                return Ok(Answer::Later(exact_runner::Request::continuation::<Self>(
                    token,
                )));
            }
        }

        self.evaluate_now(source, args).map(Answer::Now)
    }

    fn continuation(&mut self, token: u64) -> Option<Box<dyn FnOnce() -> Outcome + Send>> {
        if !self.inflight.remove(&token) {
            return None;
        }
        let configured = self.configured_data_dir.clone();
        let store_arc = Arc::clone(&self.store);
        let changed_arc = Arc::clone(&self.changed);
        Some(Box::new(move || {
            let mut started_fresh = false;
            if let Ok(mut guard) = store_arc.lock() {
                if guard.is_none() {
                    let loaded = match Self::resolve_storage_dir(configured) {
                        Some(dir) => EarshotStore::load_from_disk(dir),
                        None => EarshotStore::new_in_memory(),
                    };
                    loaded.sync_native_panels();
                    *guard = Some(loaded);
                    started_fresh = true;
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            if started_fresh {
                Self::start_live_background_services(store_arc, changed_arc);
            }
            #[cfg(target_arch = "wasm32")]
            let _ = (started_fresh, changed_arc);

            Outcome::Response(Response {
                status: 200,
                headers: Vec::new(),
                body: Vec::new(),
            })
        }))
    }

    fn parse(
        &mut self,
        runner_store: &mut Store,
        source: &str,
        args: &[Value],
        _outcome: Outcome,
    ) -> Result<Answer, DataError> {
        if matches!(source, "loadSnapshot" | "loadMeetingDetail") {
            runner_store.observe_topic(TOPIC_EARSHOT);
        }
        self.evaluate_now(source, args).map(Answer::Now)
    }

    fn discard(&mut self, token: u64) {
        self.inflight.remove(&token);
    }

    fn configure_storage(
        &mut self,
        data: PathBuf,
        _cache: PathBuf,
        _temporary: PathBuf,
    ) -> Result<(), DataError> {
        self.configured_data_dir = Some(data);
        Ok(())
    }

    fn changes(&mut self, changed: Changed) {
        if let Ok(mut g) = self.changed.lock() {
            g.push(changed);
        }
    }

    fn grants(&self) -> &str {
        "device.microphone purpose.microphone\ndevice.system-audio-recording purpose.systemAudio\ndevice.speech-recognition purpose.speechRecognition\ndevice.notifications purpose.notifications\ndevice.global-shortcuts\ndevice.accessibility\ndevice.window-management\nclipboard.read\nclipboard.probe"
    }

    fn app_id(&self) -> &str {
        "studio.noisyneighbor.earshot"
    }
}
