//! Private, newline-delimited JSON over the Windows companion's inherited pipes.
//! Replies are routed independently of callbacks: a callback can itself request
//! focus, insertion, or menu activation while holding the store lock.
use crate::macos_ffi::NativeHotkeyEvent;
use crate::macos_hud::{HudActionFn, HudOverlayState, HudPillState};
use crate::macos_speech::SpeechCallbacks;
use crate::model::Hotkey;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::Duration;

type Reply = Result<Value, String>;
type KeyHandler = Arc<dyn Fn(NativeHotkeyEvent) + Send + Sync>;
static KEY: OnceLock<KeyHandler> = OnceLock::new();
static ACTION: OnceLock<HudActionFn> = OnceLock::new();
static BRIDGE: OnceLock<Result<Bridge, String>> = OnceLock::new();
static NEXT: AtomicU64 = AtomicU64::new(1);
static DICTATION: Mutex<Option<Session>> = Mutex::new(None);
static RECORDING: Mutex<Option<Session>> = Mutex::new(None);

struct Session {
    id: u64,
    callbacks: Arc<SpeechCallbacks>,
}

struct Bridge {
    requests: mpsc::Sender<Value>,
    replies: Arc<Mutex<HashMap<u64, mpsc::Sender<Reply>>>>,
}

impl Bridge {
    fn launch() -> Result<Self, String> {
        let path = std::env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name("desktop")
            .join("Earshot.Desktop.exe");
        let mut child = Command::new(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Cannot start Earshot.Desktop.exe: {e}"))?;
        let mut input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let (requests, rx) = mpsc::channel();
        let (tx, events) = mpsc::channel();
        let bridge = Self {
            requests,
            replies: Default::default(),
        };
        let replies = bridge.replies.clone();
        std::thread::spawn(move || {
            for request in rx {
                if writeln!(input, "{request}").is_err() {
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            for line in output.lines().map_while(Result::ok) {
                let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if msg[0] == "reply" {
                    if let Some(sender) = replies
                        .lock()
                        .unwrap()
                        .remove(&msg[1].as_u64().unwrap_or_default())
                    {
                        let _ = sender.send(match msg[3].as_str() {
                            Some(err) => Err(err.into()),
                            None => Ok(msg[2].clone()),
                        });
                    }
                } else if tx.send(msg).is_err() {
                    break;
                }
            }
            replies.lock().unwrap().clear();
            let _ = child.wait();
        });
        std::thread::spawn(move || {
            for event in events {
                dispatch(event);
            }
            for slot in [&DICTATION, &RECORDING] {
                let session = slot.lock().unwrap().take();
                if let Some(s) = session {
                    (s.callbacks.on_final)(
                        String::new(),
                        Some("Windows speech service exited. Restart Earshot.".into()),
                    );
                }
            }
        });
        Ok(bridge)
    }
}

fn send(command: Value, wait: bool) -> Reply {
    if cfg!(test) || std::env::var_os("EXACT_AGENT").is_some() {
        return Err("Simulated desktop".into());
    }
    let bridge = BRIDGE
        .get_or_init(Bridge::launch)
        .as_ref()
        .map_err(Clone::clone)?;
    let unavailable = "Windows desktop service unavailable. Restart Earshot.";
    if !wait {
        bridge
            .requests
            .send(json!([0, command]))
            .map_err(|_| unavailable)?;
        return Ok(Value::Null);
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    bridge.replies.lock().unwrap().insert(id, tx);
    let result = bridge
        .requests
        .send(json!([id, command]))
        .map_err(|_| unavailable)
        .and_then(|_| {
            rx.recv_timeout(Duration::from_secs(3))
                .map_err(|_| unavailable)
        });
    bridge.replies.lock().unwrap().remove(&id);
    result?
}

pub(crate) fn request(command: Value) -> Reply {
    send(command, true)
}
pub(crate) fn post(command: Value) {
    let _ = send(command, false);
}

fn dispatch(msg: Value) {
    let string = |index: usize| msg[index].as_str().unwrap_or_default();
    match string(0) {
        "key" => {
            if let Some(callback) = KEY.get() {
                let at = msg[2].as_f64().unwrap_or_default();
                callback(match string(1) {
                    "press" => NativeHotkeyEvent::Press(at),
                    "release" => NativeHotkeyEvent::Release(at),
                    "escape" => NativeHotkeyEvent::Escape,
                    "chord" => NativeHotkeyEvent::Chord,
                    "command" => NativeHotkeyEvent::Command,
                    _ => return,
                });
            }
        }
        "action" => {
            if let Some(callback) = ACTION.get() {
                callback(string(1), string(2));
            }
        }
        "speech" => {
            let Some(id) = msg[1].as_u64() else { return };
            let kind = string(2);
            for slot in [&DICTATION, &RECORDING] {
                let mut lock = slot.lock().unwrap();
                let Some(s) = lock.as_ref().filter(|s| s.id == id) else {
                    continue;
                };
                let cb = s.callbacks.clone();
                if matches!(kind, "error" | "final") {
                    lock.take();
                }
                drop(lock);
                match kind {
                    "level" => (cb.on_level)(msg[3].as_f64().unwrap_or_default()),
                    "partial" => (cb.on_partial)(string(3).into()),
                    "otherPartial" | "otherFinal" => {
                        (cb.on_other)(string(3).into(), kind == "otherFinal")
                    }
                    "segment" | "final" => (cb.on_final)(string(3).into(), None),
                    "error" => (cb.on_final)(String::new(), Some(string(3).into())),
                    _ => (),
                }
                return;
            }
        }
        _ => (),
    }
}

pub fn set_action_handler(handler: HudActionFn) {
    let _ = ACTION.set(handler);
}
pub fn update_huds(overlay: HudOverlayState, pill: HudPillState) {
    post(json!(["hud", overlay, pill]));
}
pub fn start_hotkey_monitor(key: Hotkey, handler: KeyHandler) {
    let _ = KEY.set(handler);
    update_hotkey_monitor(key, false);
}
pub fn update_hotkey_monitor(key: Hotkey, escape: bool) {
    post(json!(["configure", key, escape]));
}

fn slot(recording: bool) -> &'static Mutex<Option<Session>> {
    if recording {
        &RECORDING
    } else {
        &DICTATION
    }
}
pub fn start_session(
    locale: &str,
    _vocab: &[String],
    recording: bool,
    callbacks: SpeechCallbacks,
) -> Result<(), String> {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut session = slot(recording).lock().unwrap();
    if let Some(old) = session.take() {
        post(json!(["cancel", old.id]));
    }
    send(
        json!([
            "start",
            id,
            locale,
            recording,
            callbacks.computer_audio,
            callbacks.whisper
        ]),
        false,
    )?;
    *session = Some(Session {
        id,
        callbacks: Arc::new(callbacks),
    });
    Ok(())
}
pub fn finish_session() {
    if let Some(session) = DICTATION.lock().unwrap().as_ref() {
        post(json!(["finish", session.id]));
    }
}
pub fn cancel_session() {
    cancel(false);
}
pub fn cancel(recording: bool) {
    if let Some(session) = slot(recording).lock().unwrap().take() {
        post(json!(["cancel", session.id]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_streams_ignore_late_events_and_keep_each_others_sessions_alive() {
        let received = Arc::new(Mutex::new(Vec::new()));
        for (id, recording) in [(41, false), (42, true)] {
            let finals = received.clone();
            let others = received.clone();
            *slot(recording).lock().unwrap() = Some(Session {
                id,
                callbacks: Arc::new(SpeechCallbacks {
                    computer_audio: recording,
                    whisper: false,
                    on_level: Arc::new(|_| {}),
                    on_partial: Arc::new(|_| {}),
                    on_final: Arc::new(move |text, _| finals.lock().unwrap().push((id, text))),
                    on_other: Arc::new(move |text, _| others.lock().unwrap().push((id, text))),
                }),
            });
        }
        dispatch(json!(["speech", 40, "final", "stale"]));
        dispatch(json!(["speech", 42, "segment", "local"]));
        dispatch(json!(["speech", 41, "final", "dictation"]));
        dispatch(json!(["speech", 41, "final", "duplicate"]));
        dispatch(json!(["speech", 42, "otherFinal", "remote"]));
        cancel(true);
        dispatch(json!(["speech", 42, "segment", "after cancel"]));
        assert_eq!(
            *received.lock().unwrap(),
            [
                (42, "local".into()),
                (41, "dictation".into()),
                (42, "remote".into())
            ]
        );
    }
}
