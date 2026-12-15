//! Private, newline-delimited JSON over the Windows companion's inherited pipes.
//! Replies are routed independently of callbacks: a callback can itself request
//! focus, insertion, or menu activation while holding the store lock.
use crate::macos_ffi::NativeHotkeyEvent;
use crate::macos_hud::{HudActionFn, HudOverlayState, HudPillState};
use crate::macos_speech::SpeechCallbacks;
use crate::model::{Hotkey, Line, Speaker, Vocabulary};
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
    note: Option<mpsc::Sender<Value>>,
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
                if let Some(tx) = &s.note {
                    // Late hypotheses must not append to a stopped note. Only
                    // deliver the final replacement to its own summary worker.
                    if matches!(kind, "note" | "error" | "final") {
                        if kind == "note" {
                            let _ = tx.send(msg[3].clone());
                        }
                        lock.take();
                    }
                    return;
                }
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
        note: None,
        callbacks: Arc::new(callbacks),
    });
    Ok(())
}
#[derive(Debug)]
pub(crate) struct PendingNote {
    id: u64,
    rx: mpsc::Receiver<Value>,
}

pub(crate) fn finish_note() -> Option<PendingNote> {
    let mut guard = RECORDING.lock().unwrap();
    let session = guard.as_mut()?;
    if !session.callbacks.whisper || session.callbacks.computer_audio || session.note.is_some() {
        return None;
    }
    let (tx, rx) = mpsc::channel();
    session.note = Some(tx);
    post(json!(["finish", session.id]));
    Some(PendingNote { id: session.id, rx })
}

impl PendingNote {
    pub(crate) fn wait(self, vocab: &Vocabulary) -> Option<Vec<Line>> {
        // Allow the companion's bounded inference timeout plus capture drain.
        let data = self.rx.recv_timeout(Duration::from_secs(135)).ok()?;
        let mut lines = Vec::new();
        for segment in data.as_array()? {
            let start = segment["offsets"]["from"].as_u64()? as f64 / 1000.0;
            let text = segment["text"].as_str()?.trim();
            if !text.is_empty() {
                lines.push(Line::new(Speaker::Me, start, vocab.apply(text), None));
            }
        }
        (!lines.is_empty()).then_some(lines)
    }
}

impl Drop for PendingNote {
    fn drop(&mut self) {
        // A timeout or a failed thread spawn must not leak the capture session.
        let mut guard = RECORDING.lock().unwrap();
        if guard.as_ref().is_some_and(|s| s.id == self.id) {
            guard.take();
            post(json!(["cancel", self.id]));
        }
    }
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
    fn unusable_whisper_output_keeps_the_live_note() {
        for value in [
            json!([]),
            json!(null),
            json!([{"offsets":{"from":-1},"text":"invalid timestamp"}]),
            json!([{"text":"missing timestamp"}]),
            json!([{"offsets":{"from":0},"text":"  "}]),
        ] {
            let (tx, rx) = mpsc::channel();
            tx.send(value).unwrap();
            assert!(PendingNote { id: 901, rx }
                .wait(&Vocabulary::default())
                .is_none());
        }
    }

    #[test]
    fn audio_streams_ignore_late_events_and_keep_each_others_sessions_alive() {
        let received = Arc::new(Mutex::new(Vec::new()));
        for (id, recording) in [(41, false), (42, true)] {
            let finals = received.clone();
            let others = received.clone();
            *slot(recording).lock().unwrap() = Some(Session {
                id,
                note: None,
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
        // A meeting with computer audio cannot be replaced by a mic-only result.
        assert!(finish_note().is_none());
        {
            let mut guard = RECORDING.lock().unwrap();
            let session = guard.as_mut().unwrap();
            let cb = Arc::get_mut(&mut session.callbacks).unwrap();
            cb.whisper = true;
        }
        assert!(finish_note().is_none());
        {
            let mut guard = RECORDING.lock().unwrap();
            let session = guard.as_mut().unwrap();
            Arc::get_mut(&mut session.callbacks).unwrap().computer_audio = false;
        }
        let pending = finish_note().unwrap();
        dispatch(json!(["speech", 42, "segment", "late preview"]));
        dispatch(json!(["speech", 42, "note", [
            {"offsets":{"from":0},"text":" Review the weekly report"},
            {"offsets":{"from":2150},"text":"and send a copy to Maya."}
        ]]));
        let lines = pending.wait(&Vocabulary::default()).unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].speaker, Speaker::Me);
        assert_eq!(lines[0].text, "Review the weekly report");
        assert_eq!(lines[1].start, 2.15);
        assert!(RECORDING.lock().unwrap().is_none());
        dispatch(json!(["speech", 42, "segment", "after completion"]));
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
