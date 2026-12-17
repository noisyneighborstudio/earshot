//! macOS on-device speech recognition for microphone and process-tap audio
//! (`AVAudioEngine` + `SFSpeechRecognizer` + `SFSpeechAudioBufferRecognitionRequest`)
//! using Apple's Objective-C runtime and C Block ABI (`_NSConcreteStackBlock`).
//!
//! Accumulates committed segments across `SFSpeechRecognizer` utterance resets and
//! seamlessly rolls over recognition tasks on the live `AVAudioEngine` so arbitrarily
//! long dictations and meeting recordings never reset or lose words.

#[cfg(target_os = "macos")]
use crate::macos_ffi::measure_audio_samples;
use std::sync::Arc;

pub struct SpeechCallbacks {
    pub on_words: Arc<dyn Fn(Vec<crate::model::TranscriptSegment>) + Send + Sync>,
    pub on_level: Arc<dyn Fn(f64) + Send + Sync>,
    pub on_partial: Arc<dyn Fn(String) + Send + Sync>,
    pub on_final: Arc<dyn Fn(String, Option<String>) + Send + Sync>,
}

/// Joins two non-empty speech segments with a single space.
pub fn join_segments(prefix: &str, suffix: &str) -> String {
    let p = prefix.trim();
    let s = suffix.trim();
    if p.is_empty() {
        s.to_string()
    } else if s.is_empty() {
        p.to_string()
    } else {
        format!("{p} {s}")
    }
}

/// Merges a new `SFSpeechRecognizer` partial string into `(committed, current)` without losing
/// previously spoken words when Apple's on-device recognizer resets its utterance buffer after a
/// pause or long speech run.
pub fn merge_recognition_partial(
    committed: &mut String,
    current: &mut String,
    latest_raw: &str,
) -> String {
    let latest = latest_raw.trim();
    if latest.is_empty() {
        return join_segments(committed, current);
    }
    if !current.is_empty() {
        let cur_low = current.to_lowercase();
        let new_low = latest.to_lowercase();
        let cur_words: Vec<&str> = cur_low.split_whitespace().collect();
        let new_words: Vec<&str> = new_low.split_whitespace().collect();
        let shared_prefix = cur_low.starts_with(&new_low)
            || new_low.starts_with(&cur_low)
            || (!cur_words.is_empty() && cur_words.first() == new_words.first())
            || (cur_words.len() >= 2 && new_words.len() >= 2 && cur_words[..2] == new_words[..2]);
        // Detect an utterance buffer reset: Apple dropped the prior multi-word buffer and started fresh.
        let looks_like_reset = !shared_prefix
            && ((current.len() >= 10 && latest.len() + 4 < current.len())
                || (cur_words.len() >= 3 && latest.len() * 2 < current.len()));
        if looks_like_reset {
            *committed = join_segments(committed, current);
            *current = latest.to_string();
        } else {
            *current = latest.to_string();
        }
    } else {
        *current = latest.to_string();
    }
    join_segments(committed, current)
}

#[cfg(target_os = "macos")]
pub fn request_speech_authorization() {
    imp::request_speech_authorization();
}

#[cfg(not(target_os = "macos"))]
pub fn request_speech_authorization() {}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Dictation(Option<String>),
    LocalCommand(Option<String>),
    Microphone {
        uid: Option<String>,
        echo_cancellation: bool,
    },
    Computer(String),
}

impl Source {
    pub fn speaker(&self) -> &'static str {
        match self {
            Self::Computer(_) => "others",
            _ => "me",
        }
    }
}

pub fn recording_sources(
    input_uid: Option<String>,
    computer_audio: Option<String>,
) -> impl Iterator<Item = Source> {
    std::iter::once(Source::Microphone {
        uid: input_uid,
        echo_cancellation: computer_audio.is_some(),
    })
    .chain(computer_audio.map(Source::Computer))
}

#[cfg(any(test, target_os = "macos"))]
pub(crate) fn call_processes(
    platform: &str,
    processes: &[crate::model::AudioProcess],
) -> Result<Vec<u32>, String> {
    // Only an explicit computer-wide recording may use the global tap.
    if platform.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<_> = processes
        .iter()
        .filter(|p| {
            crate::model::MeetingPlatform::for_bundle_id(&p.bundle_id)
                .is_some_and(|app| app.id == platform)
        })
        .map(|p| p.object_id)
        .collect();
    if ids.is_empty() {
        return Err("Call app audio is unavailable. Check that the call is still active.".into());
    }
    Ok(ids)
}

#[cfg(target_os = "macos")]
pub use imp::{finish_recording, run_call_worker, start_session, stop_recording};

#[cfg(not(target_os = "macos"))]
pub fn finish_recording() {}

#[cfg(not(target_os = "macos"))]
pub fn start_session(
    _locale_id: &str,
    _contextual_strings: &[String],
    _source: Source,
    _callbacks: SpeechCallbacks,
    _still_active: impl Fn() -> bool,
) -> Result<(), String> {
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn stop_recording() {}

#[cfg(target_os = "macos")]
pub fn finish_session() {
    imp::finish_session();
}

#[cfg(not(target_os = "macos"))]
pub fn finish_session() {}

#[cfg(target_os = "macos")]
pub fn cancel_session() {
    imp::cancel_session();
}

#[cfg(not(target_os = "macos"))]
pub fn cancel_session() {}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use crate::macos_ffi::imp::{
        cls, from_nsstring, msg0, msg1, msg2, nsstring, sel, AutoreleasePool, Id, Sel,
    };
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    #[link(name = "AVFoundation", kind = "framework")]
    extern "C" {}

    #[link(name = "Speech", kind = "framework")]
    extern "C" {}

    extern "C" {
        static _NSConcreteStackBlock: [usize; 32];
        fn objc_msgSend();
        fn objc_retain(obj: Id) -> Id;
        fn objc_release(obj: Id);
    }

    fn stack_block_isa() -> *const c_void {
        (&raw const _NSConcreteStackBlock).cast::<c_void>()
    }

    const BLOCK_HAS_COPY_DISPOSE: i32 = 1 << 25;

    #[repr(C)]
    struct BlockDescriptor {
        reserved: usize,
        size: usize,
        copy_helper: unsafe extern "C" fn(*mut c_void, *const c_void),
        dispose_helper: unsafe extern "C" fn(*mut c_void),
    }

    #[repr(C)]
    struct ArcBlock<T> {
        isa: *const c_void,
        flags: i32,
        reserved: i32,
        invoke: *const c_void,
        descriptor: *const BlockDescriptor,
        payload: *const T,
    }

    unsafe extern "C" fn arc_block_copy<T>(dst: *mut c_void, src: *const c_void) {
        let src_b = &*(src as *const ArcBlock<T>);
        let dst_b = &mut *(dst as *mut ArcBlock<T>);
        if !src_b.payload.is_null() {
            Arc::increment_strong_count(src_b.payload);
        }
        dst_b.payload = src_b.payload;
    }

    unsafe extern "C" fn arc_block_dispose<T>(block: *mut c_void) {
        let b = &mut *(block as *mut ArcBlock<T>);
        if !b.payload.is_null() {
            Arc::decrement_strong_count(b.payload);
            b.payload = ptr::null();
        }
    }

    #[derive(Default)]
    struct BufferState {
        committed: String,
        current: String,
        /// Request-relative end of the last timed dictation hypothesis.
        timed_end: Option<f64>,
        /// Retained `SFSpeechAudioBufferRecognitionRequest` pointer; swapped on seamless rollover.
        request: usize,
        /// Retained `SFSpeechRecognitionTask` pointer.
        task: usize,
        /// Generation of the active task so superseded callbacks are ignored.
        task_gen: u64,
        started: f64,
        queued: Option<f64>,
    }

    impl BufferState {
        fn dictation_update(&mut self, latest: &str, timing: Option<(f64, f64)>) -> String {
            let latest = latest.trim();
            if latest.is_empty() {
                return join_segments(&self.committed, &self.current);
            }
            // A pause gives us a timed hypothesis even before isFinal. The next
            // untimed hypothesis starts fresh, even if it repeats the same words.
            // endAudio can replay or revise the same timed audio as a final.
            if let Some(end) = self.timed_end {
                if timing.is_none_or(|(start, _)| start >= end) {
                    self.commit(false);
                }
            }
            if let Some((_, end)) = timing {
                self.timed_end = Some(end);
                self.current = latest.to_owned();
                join_segments(&self.committed, &self.current)
            } else {
                merge_recognition_partial(&mut self.committed, &mut self.current, latest)
            }
        }

        fn commit(&mut self, recording: bool) -> String {
            self.timed_end = None;
            let text = join_segments(&self.committed, &self.current);
            self.current.clear();
            if recording {
                self.committed.clear();
                text
            } else {
                self.committed = text;
                String::new()
            }
        }
    }

    #[derive(Debug, Default, PartialEq)]
    enum InputHealth {
        #[default]
        Healthy,
        Restarting,
        Silent,
    }

    impl InputHealth {
        fn next(&self, silent_for: Duration) -> Self {
            if silent_for < Duration::from_secs(3) {
                Self::Healthy
            } else if *self == Self::Healthy || silent_for < Duration::from_secs(6) {
                Self::Restarting
            } else {
                Self::Silent
            }
        }
    }

    #[derive(Default)]
    struct RetryBudget {
        previous: Option<Instant>,
        rapid: u8,
    }

    impl RetryBudget {
        fn allow(&mut self, now: Instant) -> bool {
            if self
                .previous
                .is_some_and(|last| now.duration_since(last) < Duration::from_secs(3))
            {
                self.rapid = self.rapid.saturating_add(1);
            } else {
                self.rapid = 0;
            }
            self.previous = Some(now);
            self.rapid < 3
        }
    }

    struct SessionCore {
        session_id: u64,
        locale_id: String,
        contextual_strings: Vec<String>,
        continuous_segments: bool,
        callbacks: SpeechCallbacks,
        recognizer: usize, // retained SFSpeechRecognizer
        state: Mutex<BufferState>,
        last_level_ms: Mutex<Instant>,
        last_signal: Mutex<Instant>,
        meeting_mic: AtomicBool,
        last_voice: Mutex<Instant>,
        retries: Mutex<RetryBudget>,
        stopped_audio: AtomicBool,
        finishing: AtomicBool,
        canceled: AtomicBool,
        delivered_final: AtomicBool,
    }

    impl Drop for SessionCore {
        fn drop(&mut self) {
            if let Ok(mut st) = self.state.lock() {
                if st.task != 0 {
                    unsafe { objc_release(st.task as Id) };
                    st.task = 0;
                }
                if st.request != 0 {
                    unsafe { objc_release(st.request as Id) };
                    st.request = 0;
                }
            }
            if self.recognizer != 0 {
                unsafe { objc_release(self.recognizer as Id) };
                self.recognizer = 0;
            }
        }
    }

    struct RecogTaskPayload {
        core: Arc<SessionCore>,
        task_gen: u64,
    }

    struct AuthPayload;

    static TAP_DESC: BlockDescriptor = BlockDescriptor {
        reserved: 0,
        size: std::mem::size_of::<ArcBlock<SessionCore>>(),
        copy_helper: arc_block_copy::<SessionCore>,
        dispose_helper: arc_block_dispose::<SessionCore>,
    };

    static RECOG_DESC: BlockDescriptor = BlockDescriptor {
        reserved: 0,
        size: std::mem::size_of::<ArcBlock<RecogTaskPayload>>(),
        copy_helper: arc_block_copy::<RecogTaskPayload>,
        dispose_helper: arc_block_dispose::<RecogTaskPayload>,
    };

    static AUTH_DESC: BlockDescriptor = BlockDescriptor {
        reserved: 0,
        size: std::mem::size_of::<ArcBlock<AuthPayload>>(),
        copy_helper: arc_block_copy::<AuthPayload>,
        dispose_helper: arc_block_dispose::<AuthPayload>,
    };

    struct ActiveSession {
        engine: usize,
        input_node: usize,
        core: Arc<SessionCore>,
    }

    static CALL_WORKER: Mutex<Option<crate::macos_call_worker::CallWorker>> = Mutex::new(None);
    static RECORDING: Mutex<Vec<ActiveSession>> = Mutex::new(Vec::new());
    static ACTIVE: OnceLock<Mutex<Option<ActiveSession>>> = OnceLock::new();
    static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);

    fn active_lock() -> &'static Mutex<Option<ActiveSession>> {
        ACTIVE.get_or_init(|| Mutex::new(None))
    }

    unsafe extern "C" fn auth_invoke(_block: *mut c_void, _status: isize) {}

    pub fn request_speech_authorization() {
        if std::env::var_os("EXACT_AGENT").is_some() {
            return;
        }
        unsafe {
            let _pool = AutoreleasePool::new();
            let sf_cls = cls(c"SFSpeechRecognizer");
            if sf_cls.is_null() {
                return;
            }
            let status: isize = msg0(sf_cls, sel(c"authorizationStatus"));
            if status == 0 {
                let payload = Arc::into_raw(Arc::new(AuthPayload));
                let mut block = ArcBlock {
                    isa: stack_block_isa(),
                    flags: BLOCK_HAS_COPY_DISPOSE,
                    reserved: 0,
                    invoke: auth_invoke as *const c_void,
                    descriptor: &AUTH_DESC,
                    payload,
                };
                let _: () = msg1(
                    sf_cls,
                    sel(c"requestAuthorization:"),
                    (&mut block as *mut ArcBlock<AuthPayload>) as Id,
                );
                Arc::decrement_strong_count(payload);
            }
        }
    }

    unsafe fn make_request(recognizer: Id, contextual_strings: &[String]) -> Id {
        let req_cls = cls(c"SFSpeechAudioBufferRecognitionRequest");
        let request: Id = msg0(msg0(req_cls, sel(c"alloc")), sel(c"init"));
        let _: () = msg1(request, sel(c"setShouldReportPartialResults:"), true);
        let supports_local: bool = msg0(recognizer, sel(c"supportsOnDeviceRecognition"));
        if supports_local {
            let _: () = msg1(request, sel(c"setRequiresOnDeviceRecognition:"), true);
        }
        let responds_punct: bool = msg1(
            request,
            sel(c"respondsToSelector:"),
            sel(c"setAddsPunctuation:"),
        );
        if responds_punct {
            let _: () = msg1(request, sel(c"setAddsPunctuation:"), true);
        }
        if !contextual_strings.is_empty() {
            let arr: Id = msg0(cls(c"NSMutableArray"), sel(c"array"));
            for s in contextual_strings.iter().take(128) {
                let _: () = msg1(arr, sel(c"addObject:"), nsstring(s));
            }
            let _: () = msg1(request, sel(c"setContextualStrings:"), arr);
        }
        request
    }

    /// Starts (or seamlessly rolls over to) a fresh `SFSpeechAudioBufferRecognitionRequest` +
    /// `SFSpeechRecognitionTask` on `core`'s live `AVAudioEngine`.
    unsafe fn spawn_recognition_task(core: &Arc<SessionCore>, expected_gen: u64) {
        let _pool = AutoreleasePool::new();
        if core.recognizer == 0
            || core.canceled.load(Ordering::SeqCst)
            || core.finishing.load(Ordering::SeqCst)
            || core.stopped_audio.load(Ordering::SeqCst)
        {
            return;
        }
        let recognizer = core.recognizer as Id;
        let mut new_req = make_request(recognizer, &core.contextual_strings);
        if new_req.is_null() {
            return;
        }
        let (task_gen, old_req, old_task, segment) = {
            let Ok(mut st) = core.state.lock() else {
                objc_release(new_req);
                return;
            };
            if st.task_gen != expected_gen || core.stopped_audio.load(Ordering::SeqCst) {
                objc_release(new_req);
                return;
            }
            // Drain the previous segment and invalidate its callbacks atomically.
            let segment = st.commit(core.continuous_segments);
            st.task_gen += 1;
            let gen = st.task_gen;
            let prev_req = if let Some(started) = st.queued.take() {
                // Samples arriving while the old request finalized are already here.
                objc_release(new_req);
                new_req = st.request as Id;
                st.started = started;
                0
            } else {
                st.started = crate::cfa_date::CfDate::now().cf_secs();
                std::mem::replace(&mut st.request, new_req as usize)
            };
            let prev_task = st.task;
            st.task = 0;
            (gen, prev_req, prev_task, segment)
        };
        if !segment.is_empty() {
            (core.callbacks.on_final)(segment, None);
        }

        let payload = Arc::new(RecogTaskPayload {
            core: Arc::clone(core),
            task_gen,
        });
        let raw = Arc::into_raw(payload);
        let mut recog_block = ArcBlock {
            isa: stack_block_isa(),
            flags: BLOCK_HAS_COPY_DISPOSE,
            reserved: 0,
            invoke: recog_invoke as *const c_void,
            descriptor: &RECOG_DESC,
            payload: raw,
        };
        let new_task: Id = msg2(
            recognizer,
            sel(c"recognitionTaskWithRequest:resultHandler:"),
            new_req,
            (&mut recog_block as *mut ArcBlock<RecogTaskPayload>) as Id,
        );
        Arc::decrement_strong_count(raw);
        if !new_task.is_null() {
            objc_retain(new_task);
            if let Ok(mut st) = core.state.lock() {
                if st.task_gen == task_gen && !core.canceled.load(Ordering::SeqCst) {
                    st.task = new_task as usize;
                } else {
                    drop(st);
                    let _: () = msg0(new_task, sel(c"cancel"));
                    objc_release(new_task);
                }
            }
        }

        if old_req != 0 {
            let _: () = msg0(old_req as Id, sel(c"endAudio"));
            objc_release(old_req as Id);
        }
        if old_task != 0 {
            let _: () = msg0(old_task as Id, sel(c"finish"));
            objc_release(old_task as Id);
        }
    }

    unsafe extern "C" fn tap_invoke(block: *mut c_void, buffer: Id, _when: Id) {
        if block.is_null() || buffer.is_null() {
            return;
        }
        let b = &*(block as *const ArcBlock<SessionCore>);
        if b.payload.is_null() {
            return;
        }
        append_pcm(&*b.payload, buffer);
    }

    unsafe fn append_pcm(core: &SessionCore, buffer: Id) {
        if core.stopped_audio.load(Ordering::Relaxed) || core.canceled.load(Ordering::Relaxed) {
            return;
        }
        // Append buffer to whichever SFSpeechAudioBufferRecognitionRequest is currently active.
        // Keep the request alive if the rollover thread replaces it during append.
        let req_ptr = core
            .state
            .lock()
            .map(|st| {
                if st.request != 0 {
                    objc_retain(st.request as Id);
                }
                st.request
            })
            .unwrap_or(0);
        let (level, channel) = input_level(buffer, core.meeting_mic.load(Ordering::Relaxed));
        if req_ptr != 0 {
            // Keep call audio on the tap and the local voice on the mic.
            // The loudest plane can be speaker playback during double talk.
            let mono = if core.continuous_segments {
                mono_array_input(buffer, channel)
            } else {
                None
            };
            let _: () = msg1(
                req_ptr as Id,
                sel(c"appendAudioPCMBuffer:"),
                mono.unwrap_or(buffer),
            );
            if let Some(owned) = mono {
                objc_release(owned);
            }
            objc_release(req_ptr as Id);
        }
        let should_emit = core
            .last_level_ms
            .lock()
            .map(|mut t| {
                if t.elapsed() >= Duration::from_millis(32) {
                    *t = Instant::now();
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if !should_emit {
            return;
        }
        if level > 0.02 {
            if let Ok(mut last) = core.last_voice.lock() {
                *last = Instant::now();
            }
        }
        if level > 0.0 {
            if let Ok(mut last) = core.last_signal.lock() {
                *last = Instant::now();
            }
        }
        (core.callbacks.on_level)(level as f64);
        let _ = (core.session_id, &core.locale_id);
    }

    unsafe fn input_level(buffer: Id, primary_only: bool) -> (f32, usize) {
        let frame_len: u32 = msg0(buffer, sel(c"frameLength"));
        let ch_data: *const *const f32 = msg0(buffer, sel(c"floatChannelData"));
        if frame_len > 0 && !ch_data.is_null() {
            let format: Id = msg0(buffer, sel(c"format"));
            let channels: u32 = msg0(format, sel(c"channelCount"));
            let interleaved: bool = msg0(format, sel(c"isInterleaved"));
            let planes = if interleaved || primary_only {
                1
            } else {
                channels as usize
            };
            let mut level = 0.0f32;
            let mut strongest = 0;
            for (index, &channel) in std::slice::from_raw_parts(ch_data, planes)
                .iter()
                .enumerate()
            {
                if !channel.is_null() {
                    let samples = std::slice::from_raw_parts(channel, frame_len as usize);
                    let measured = measure_audio_samples(samples).0;
                    if measured > level {
                        strongest = index;
                        level = measured;
                    }
                }
            }
            return (level, strongest);
        }
        (0.0, 0)
    }

    unsafe fn mono_array_input(buffer: Id, channel: usize) -> Option<Id> {
        let format: Id = msg0(buffer, sel(c"format"));
        let channels: u32 = msg0(format, sel(c"channelCount"));
        if channels <= 2
            || channel >= channels as usize
            || msg0::<bool>(format, sel(c"isInterleaved"))
        {
            return None;
        }
        let src: *const *const f32 = msg0(buffer, sel(c"floatChannelData"));
        let frames: u32 = msg0(buffer, sel(c"frameLength"));
        if src.is_null() || (*src.add(channel)).is_null() || frames == 0 {
            return None;
        }
        let rate: f64 = msg0(format, sel(c"sampleRate"));
        mono_pcm(
            rate,
            std::slice::from_raw_parts(*src.add(channel), frames as usize),
        )
    }

    unsafe fn mono_pcm(rate: f64, samples: &[f32]) -> Option<Id> {
        let frames = samples.len() as u32;
        let mono: Id = msg2(
            msg0(cls(c"AVAudioFormat"), sel(c"alloc")),
            sel(c"initStandardFormatWithSampleRate:channels:"),
            rate,
            1u32,
        );
        if mono.is_null() {
            return None;
        }
        let output: Id = msg2(
            msg0(cls(c"AVAudioPCMBuffer"), sel(c"alloc")),
            sel(c"initWithPCMFormat:frameCapacity:"),
            mono,
            frames,
        );
        objc_release(mono);
        if output.is_null() {
            return None;
        }
        let _: () = msg1(output, sel(c"setFrameLength:"), frames);
        let dst: *const *mut f32 = msg0(output, sel(c"floatChannelData"));
        ptr::copy_nonoverlapping(samples.as_ptr(), *dst, samples.len());
        Some(output)
    }

    unsafe extern "C" fn recog_invoke(block: *mut c_void, result: Id, error: Id) {
        if block.is_null() {
            return;
        }
        let b = &*(block as *const ArcBlock<RecogTaskPayload>);
        if b.payload.is_null() {
            return;
        }
        let tp = &*b.payload;
        let core = &tp.core;
        if core.canceled.load(Ordering::SeqCst) {
            return;
        }
        let _pool = AutoreleasePool::new();
        let mut is_final = false;
        let mut latest = String::new();
        let mut words = Vec::new();
        let mut timing = None;
        if !result.is_null() {
            let best: Id = msg0(result, sel(c"bestTranscription"));
            if !best.is_null() {
                let s: Id = msg0(best, sel(c"formattedString"));
                if let Some(txt) = from_nsstring(s) {
                    latest = txt;
                }
            }
            is_final = msg0::<bool>(result, sel(c"isFinal"));
            // Apple can emit a timestamped utterance at each pause with
            // isFinal == false, then start a new untimed hypothesis.
            if !best.is_null() {
                let segments: Id = msg0(best, sel(c"segments"));
                let count: usize = msg0(segments, sel(c"count"));
                for index in 0..count {
                    let part: Id = msg1(segments, sel(c"objectAtIndex:"), index);
                    let start: f64 = msg0(part, sel(c"timestamp"));
                    let duration: f64 = msg0(part, sel(c"duration"));
                    if !core.continuous_segments {
                        if duration > 0.0 {
                            let range = timing.get_or_insert((start, start + duration));
                            range.1 = start + duration;
                        }
                        continue;
                    }
                    if let Some(text) = from_nsstring(msg0(part, sel(c"substring"))) {
                        words.push(crate::model::TranscriptSegment::new(
                            start,
                            start + duration,
                            text,
                        ));
                    }
                }
            }
        }

        let err_text = if !error.is_null() {
            from_nsstring(msg0(error, sel(c"localizedDescription")))
        } else {
            None
        };

        let is_finishing = core.finishing.load(Ordering::SeqCst);
        let (stale, full_text, committed_seg) = {
            let Ok(mut st_guard) = core.state.lock() else {
                return;
            };
            let st = &mut *st_guard;
            if st.task_gen != tp.task_gen {
                (true, String::new(), String::new())
            } else {
                for word in &mut words {
                    word.start += st.started;
                    word.end += st.started;
                }
                let full = if core.continuous_segments {
                    merge_recognition_partial(&mut st.committed, &mut st.current, &latest)
                } else {
                    st.dictation_update(&latest, timing)
                };
                let seg = if is_final || !error.is_null() || words.iter().any(|w| w.end > w.start) {
                    st.commit(core.continuous_segments)
                } else {
                    String::new()
                };
                (false, full, seg)
            }
        };
        if stale {
            return;
        }

        let timed = !words.is_empty() && words.iter().any(|w| w.end > w.start);
        if timed {
            (core.callbacks.on_words)(words);
        }
        if core.continuous_segments && is_finishing && (is_final || !error.is_null()) {
            if !timed && !committed_seg.is_empty() {
                (core.callbacks.on_final)(committed_seg, None);
            }
            core.delivered_final.store(true, Ordering::Release);
            return;
        }
        if !timed
            && !latest.trim().is_empty()
            && (!is_finishing || !is_final)
            && committed_seg.is_empty()
        {
            (core.callbacks.on_partial)(full_text.clone());
        }

        if is_final || !error.is_null() {
            if !is_finishing {
                // User is STILL holding fn / hands-free / recording a meeting!
                // Never end dictation early — commit this segment and seamlessly roll over to a new task.
                let committed_seg_empty = committed_seg.is_empty() && latest.is_empty();
                if core.continuous_segments {
                    let failure = err_text.filter(|e| {
                        let low = e.to_lowercase();
                        !low.contains("cancel") && !low.contains("no speech")
                    });
                    if !timed && (!committed_seg.is_empty() || failure.is_some()) {
                        (core.callbacks.on_final)(committed_seg, failure);
                    }
                }
                if !core.stopped_audio.load(Ordering::SeqCst) {
                    if committed_seg_empty && !core.retries.lock().unwrap().allow(Instant::now()) {
                        core.stopped_audio.store(true, Ordering::SeqCst);
                        (core.callbacks.on_final)(
                            String::new(),
                            Some(
                                "Speech recognition repeatedly stopped. Restart the recording."
                                    .into(),
                            ),
                        );
                    } else {
                        spawn_recognition_task(core, tp.task_gen);
                    }
                }
                return;
            }

            if !core.delivered_final.swap(true, Ordering::SeqCst) {
                let final_text = core
                    .state
                    .lock()
                    .map(|st| join_segments(&st.committed, &st.current))
                    .unwrap_or(full_text);
                let reportable_err = if final_text.is_empty() {
                    err_text.filter(|e| {
                        let low = e.to_lowercase();
                        !low.contains("cancel") && !low.contains("no speech")
                    })
                } else {
                    None
                };
                (core.callbacks.on_final)(final_text, reportable_err);
            }
        }
    }

    unsafe fn teardown_engine_and_task(sess: &ActiveSession, cancel_task: bool) {
        sess.core.stopped_audio.store(true, Ordering::SeqCst);
        if sess.input_node != 0 {
            let _: () = msg1(sess.input_node as Id, sel(c"removeTapOnBus:"), 0usize);
        }
        if sess.engine != 0 {
            let _: () = msg0(sess.engine as Id, sel(c"stop"));
        }
        let (req_ptr, task_ptr) = sess
            .core
            .state
            .lock()
            .map(|st| (st.request, st.task))
            .unwrap_or((0, 0));
        if req_ptr != 0 {
            let _: () = msg0(req_ptr as Id, sel(c"endAudio"));
        }
        if cancel_task && task_ptr != 0 {
            let _: () = msg0(task_ptr as Id, sel(c"cancel"));
        }
    }

    unsafe fn release_engine(sess: &ActiveSession) {
        if sess.input_node != 0 {
            objc_release(sess.input_node as Id);
        }
        if sess.engine != 0 {
            objc_release(sess.engine as Id);
        }
    }

    pub fn start_session(
        locale_id: &str,
        contextual_strings: &[String],
        source: Source,
        callbacks: SpeechCallbacks,
        still_active: impl Fn() -> bool,
    ) -> Result<(), String> {
        if std::env::var_os("EXACT_AGENT").is_some() || !still_active() {
            return Ok(());
        }
        if let Source::Computer(platform) = &source {
            let ids = call_processes(platform, &crate::macos_ffi::list_audio_processes())?;
            let app =
                crate::macos_ffi::current_app_bundle_path().ok_or("Could not locate Earshot.")?;
            let worker = crate::macos_call_worker::CallWorker::start(
                &crate::agents_cli::AgentSetup::helper(&app),
                &ids,
                locale_id,
                contextual_strings,
                callbacks,
            )?;
            let mut active = CALL_WORKER.lock().unwrap();
            if still_active() {
                *active = Some(worker);
            }
            return Ok(());
        }
        let continuous_segments = !matches!(source, Source::Dictation(_) | Source::LocalCommand(_));
        if !continuous_segments {
            cancel_session();
        }
        unsafe {
            let core = recognition_core(
                locale_id,
                contextual_strings,
                continuous_segments,
                callbacks,
            )?;
            if continuous_segments {
                background_queue(&core);
            }
            if matches!(source, Source::LocalCommand(_))
                && !msg0::<bool>(core.recognizer as Id, sel(c"supportsOnDeviceRecognition"))
            {
                return Err("On-device recognition is unavailable for this language. Type a command instead.".into());
            }
            let sess = open_engine(&core, &source)?;
            *core.last_signal.lock().unwrap() = Instant::now();
            if continuous_segments {
                // Stop can arrive while macOS is asking for capture permission.
                // Register under the same lock used by stop, or close immediately.
                let mut sessions = RECORDING.lock().unwrap();
                if !still_active() {
                    drop(sessions);
                    teardown_engine_and_task(&sess, true);
                    release_engine(&sess);
                    return Ok(());
                }
                sessions.push(sess);
            } else {
                let mut active = active_lock().lock().unwrap();
                if !still_active() {
                    drop(active);
                    teardown_engine_and_task(&sess, true);
                    release_engine(&sess);
                    return Ok(());
                }
                *active = Some(sess);
            }
            spawn_recognition_task(&core, 0);

            // Rotate long recognition tasks before the speech service timeout.
            let core_roll = Arc::clone(&core);
            let mut health = InputHealth::Healthy;
            std::thread::Builder::new()
                .name("studio.noisyneighbor.earshot.speech-rollover".into())
                .spawn(move || loop {
                    std::thread::sleep(Duration::from_secs(1));
                    if core_roll.stopped_audio.load(Ordering::SeqCst)
                        || core_roll.finishing.load(Ordering::SeqCst)
                        || core_roll.canceled.load(Ordering::SeqCst)
                    {
                        break;
                    }
                    if matches!(source, Source::Microphone { .. }) {
                        check_microphone(&core_roll, &source, &mut health);
                    }
                    static_rollover_check(&core_roll);
                })
                .ok();

            Ok(())
        }
    }

    unsafe fn recognition_core(
        locale_id: &str,
        contextual_strings: &[String],
        continuous_segments: bool,
        callbacks: SpeechCallbacks,
    ) -> Result<Arc<SessionCore>, String> {
        let session_id = NEXT_SESSION_ID.fetch_add(1, Ordering::SeqCst);
        let _pool = AutoreleasePool::new();
        let sf_cls = cls(c"SFSpeechRecognizer");
        let req_cls = cls(c"SFSpeechAudioBufferRecognitionRequest");
        let eng_cls = cls(c"AVAudioEngine");
        let loc_cls = cls(c"NSLocale");
        if sf_cls.is_null() || req_cls.is_null() || eng_cls.is_null() || loc_cls.is_null() {
            return Err("Speech or AVFoundation framework unavailable.".to_string());
        }

        let auth: isize = msg0(sf_cls, sel(c"authorizationStatus"));
        if auth == 0 {
            request_speech_authorization();
        } else if auth == 1 || auth == 2 {
            return Err(
                "Enable Speech Recognition for NN Earshot in System Settings › Privacy & Security."
                    .to_string(),
            );
        }

        let norm_loc = if locale_id.trim().is_empty() {
            "en-US".to_string()
        } else {
            locale_id.replace('_', "-")
        };
        let ns_loc: Id = msg1(
            loc_cls,
            sel(c"localeWithLocaleIdentifier:"),
            nsstring(&norm_loc),
        );
        let alloc_sf: Id = msg0(sf_cls, sel(c"alloc"));
        let recognizer: Id = if !ns_loc.is_null() {
            msg1(alloc_sf, sel(c"initWithLocale:"), ns_loc)
        } else {
            msg0(alloc_sf, sel(c"init"))
        };
        if recognizer.is_null() {
            return Err("Could not initialize speech recognizer for this locale.".to_string());
        }

        Ok(Arc::new(SessionCore {
            session_id,
            locale_id: norm_loc,
            contextual_strings: contextual_strings.to_vec(),
            continuous_segments,
            callbacks,
            recognizer: recognizer as usize,
            state: Mutex::new(BufferState::default()),
            last_signal: Mutex::new(Instant::now()),
            meeting_mic: AtomicBool::new(false),
            last_voice: Mutex::new(Instant::now()),
            retries: Mutex::new(RetryBudget::default()),
            last_level_ms: Mutex::new(Instant::now() - Duration::from_secs(1)),
            stopped_audio: AtomicBool::new(false),
            finishing: AtomicBool::new(false),
            canceled: AtomicBool::new(false),
            delivered_final: AtomicBool::new(false),
        }))
    }

    // The helper has no AppKit event loop, so recognition callbacks need
    // their own serial queue rather than SFSpeechRecognizer's main queue.
    unsafe fn background_queue(core: &SessionCore) {
        let queue: Id = msg0(cls(c"NSOperationQueue"), sel(c"new"));
        let _: () = msg1(queue, sel(c"setMaxConcurrentOperationCount:"), 1isize);
        let _: () = msg1(core.recognizer as Id, sel(c"setQueue:"), queue);
        objc_release(queue);
    }

    pub fn run_call_worker() -> Result<(), String> {
        use crate::macos_call_worker::{read_pcm, write_reply, Reply};
        use std::io::BufRead;
        let mut input = std::io::stdin().lock();
        let mut config = String::new();
        input.read_line(&mut config).map_err(|e| e.to_string())?;
        let (locale, vocab): (String, Vec<String>) =
            serde_json::from_str(&config).map_err(|e| e.to_string())?;
        let callbacks = SpeechCallbacks {
            on_words: Arc::new(|words| write_reply(Reply::Words(words))),
            on_level: Arc::new(|_| {}),
            on_partial: Arc::new(|text| write_reply(Reply::Partial(text))),
            on_final: Arc::new(|text, error| write_reply(Reply::Final(text, error))),
        };
        let core = unsafe {
            let core = recognition_core(&locale, &vocab, true, callbacks)?;
            background_queue(&core);
            spawn_recognition_task(&core, 0);
            core
        };
        let mut tick = Instant::now();
        read_pcm(&mut input, |rate, samples| unsafe {
            let _pool = AutoreleasePool::new();
            if tick.elapsed() >= Duration::from_secs(1) {
                static_rollover_check(&core);
                tick = Instant::now();
            }
            if let Some(buffer) = mono_pcm(rate, samples) {
                append_pcm(&core, buffer);
                objc_release(buffer);
            }
        })
        .map_err(|e| e.to_string())?;
        finish_task(&core);
        write_reply(Reply::Done);
        Ok(())
    }

    #[repr(C)]
    struct DuckingConfiguration {
        advanced: bool,
        level: isize,
    }

    unsafe fn enable_call_processing(input: Id) -> bool {
        let mut error: Id = ptr::null_mut();
        let enabled: bool = msg2(
            input,
            sel(c"setVoiceProcessingEnabled:error:"),
            true,
            &mut error as *mut Id,
        );
        if enabled {
            // AVAudioVoiceProcessingOtherAudioDuckingLevelMin. Keep the
            // system's echo reference without turning down the other side.
            let _: () = msg1(
                input,
                sel(c"setVoiceProcessingOtherAudioDuckingConfiguration:"),
                DuckingConfiguration {
                    advanced: false,
                    level: 10,
                },
            );
        }
        enabled
    }

    unsafe fn open_engine(
        core: &Arc<SessionCore>,
        source: &Source,
    ) -> Result<ActiveSession, String> {
        use crate::macos_ffi::{is_clamshell_closed, list_audio_inputs};
        let _pool = AutoreleasePool::new();
        let selected = match source {
            Source::Computer(_) => unreachable!("The process tap uses the call worker"),
            Source::Microphone { uid, .. } | Source::Dictation(uid) | Source::LocalCommand(uid) => {
                let devices = list_audio_inputs();
                let preferred = devices
                    .iter()
                    .find(|d| Some(&d.uid) == uid.as_ref())
                    .or_else(|| {
                        if matches!(source, Source::Microphone { .. }) {
                            crate::model::AudioInputs::preferred(
                                &devices,
                                true,
                                is_clamshell_closed(),
                                None,
                                false,
                                &Default::default(),
                            )
                        } else {
                            None
                        }
                    });
                preferred
                    .filter(|d| !d.is_default)
                    .map(|d| (d.id, d.name.clone()))
            }
        };
        let engine: Id = msg0(msg0(cls(c"AVAudioEngine"), sel(c"alloc")), sel(c"init"));
        let input_node: Id = msg0(engine, sel(c"inputNode"));
        if input_node.is_null() {
            objc_release(engine);
            return Err("Audio input is unavailable.".into());
        }
        let meeting_mic = matches!(
            source,
            Source::Microphone {
                echo_cancellation: true,
                ..
            }
        );
        core.meeting_mic.store(meeting_mic, Ordering::Relaxed);
        // Voice processing couples the default input and output. Never
        // override an explicitly selected non-default device to enable it.
        let processed = meeting_mic && selected.is_none() && enable_call_processing(input_node);
        if let Some((device, name)) = selected {
            let unit: Id = msg0(input_node, sel(c"AUAudioUnit"));
            let mut error: Id = ptr::null_mut();
            let ok: bool = !unit.is_null()
                && msg2(
                    unit,
                    sel(c"setDeviceID:error:"),
                    device,
                    &mut error as *mut Id,
                );
            if !ok || msg0::<u32>(unit, sel(c"deviceID")) != device {
                objc_release(engine);
                return Err(format!("Could not select {name}."));
            }
        }
        let format: Id = msg1(input_node, sel(c"outputFormatForBus:"), 0usize);
        if format.is_null()
            || msg0::<u32>(format, sel(c"channelCount")) == 0
            || msg0::<f64>(format, sel(c"sampleRate")) <= 0.0
        {
            objc_release(engine);
            return Err("Audio input has no active channels.".into());
        }
        objc_retain(input_node);
        let tap_raw = Arc::into_raw(Arc::clone(core));
        let mut tap_block = ArcBlock {
            isa: stack_block_isa(),
            flags: BLOCK_HAS_COPY_DISPOSE,
            reserved: 0,
            invoke: tap_invoke as *const c_void,
            descriptor: &TAP_DESC,
            payload: tap_raw,
        };

        let install_fn: unsafe extern "C" fn(Id, Sel, usize, u32, Id, Id) =
            std::mem::transmute(objc_msgSend as *const ());
        install_fn(
            input_node,
            sel(c"installTapOnBus:bufferSize:format:block:"),
            0usize,
            1024u32,
            ptr::null_mut(),
            (&mut tap_block as *mut ArcBlock<SessionCore>) as Id,
        );
        Arc::decrement_strong_count(tap_raw);

        let _: () = msg0(engine, sel(c"prepare"));
        let mut err: Id = ptr::null_mut();
        let started: bool = msg1(
            engine,
            sel(c"startAndReturnError:"),
            (&mut err as *mut Id) as Id,
        );
        if !started {
            let err_msg = if !err.is_null() {
                from_nsstring(msg0(err, sel(c"localizedDescription")))
                    .unwrap_or_else(|| "Could not start audio capture.".to_string())
            } else {
                "Could not start audio capture.".to_string()
            };
            let _: () = msg1(input_node, sel(c"removeTapOnBus:"), 0usize);
            objc_release(input_node);
            objc_release(engine);
            if processed {
                // Some device combinations reject VoiceProcessingIO on start.
                return open_engine(
                    core,
                    &Source::Microphone {
                        uid: None,
                        echo_cancellation: false,
                    },
                );
            }
            return Err(err_msg);
        }

        Ok(ActiveSession {
            engine: engine as usize,
            input_node: input_node as usize,
            core: Arc::clone(core),
        })
    }

    // Safari can enable voice processing after the input engine starts. The engine
    // may still report itself running while supplying no buffers or only zeros.
    fn check_microphone(core: &Arc<SessionCore>, source: &Source, health: &mut InputHealth) {
        let silent_for = core.last_signal.lock().unwrap().elapsed();
        let next = health.next(silent_for);
        if *health == next {
            return;
        }
        *health = next;
        let error = match health {
            InputHealth::Healthy => String::new(),
            InputHealth::Silent => {
                "No microphone signal. Check the input and mute settings.".into()
            }
            InputHealth::Restarting => {
                let mut sessions = RECORDING.lock().unwrap();
                let Some(sess) = sessions.iter_mut().find(|s| Arc::ptr_eq(&s.core, core)) else {
                    return;
                };
                unsafe {
                    let _: () = msg1(sess.input_node as Id, sel(c"removeTapOnBus:"), 0usize);
                    let _: () = msg0(sess.engine as Id, sel(c"stop"));
                    release_engine(sess);
                    sess.input_node = 0;
                    sess.engine = 0;
                    match open_engine(core, source) {
                        Ok(replacement) => {
                            *sess = replacement;
                            return;
                        }
                        Err(err) => err,
                    }
                }
            }
        };
        (core.callbacks.on_final)(String::new(), Some(error));
    }

    fn finish_task(core: &Arc<SessionCore>) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while core.state.lock().unwrap().queued.is_some() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        core.finishing.store(true, Ordering::SeqCst);
        core.stopped_audio.store(true, Ordering::SeqCst);
        let request = core.state.lock().unwrap().request;
        if request != 0 {
            unsafe {
                let _: () = msg0(request as Id, sel(c"endAudio"));
            }
            while !core.delivered_final.load(Ordering::Acquire) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        core.canceled.store(true, Ordering::SeqCst);
    }

    pub fn finish_recording() {
        let worker = CALL_WORKER.lock().unwrap().take();
        let sessions = std::mem::take(&mut *RECORDING.lock().unwrap());
        let call = worker.map(|w| std::thread::spawn(move || w.finish()));
        for sess in sessions {
            unsafe {
                let _pool = AutoreleasePool::new();
                let _: () = msg1(sess.input_node as Id, sel(c"removeTapOnBus:"), 0usize);
                let _: () = msg0(sess.engine as Id, sel(c"stop"));
                finish_task(&sess.core);
                release_engine(&sess);
            }
        }
        if let Some(handle) = call {
            let _ = handle.join();
        }
    }

    pub fn stop_recording() {
        let worker = CALL_WORKER.lock().unwrap().take();
        drop(worker);
        let sessions = std::mem::take(&mut *RECORDING.lock().unwrap());
        for sess in sessions {
            sess.core.canceled.store(true, Ordering::SeqCst);
            unsafe {
                teardown_engine_and_task(&sess, true);
                release_engine(&sess);
            }
        }
    }

    fn static_rollover_check(core: &Arc<SessionCore>) {
        // Start looking for a pause before the recognition limit. Even
        // when the next request buffers audio, splitting a word can lose it.
        let now = crate::cfa_date::CfDate::now().cf_secs();
        let gen = {
            let st = core.state.lock().unwrap();
            let elapsed = now - st.started;
            let due = if core.continuous_segments {
                st.queued.is_some()
                    || elapsed >= 52.0
                    || (elapsed >= 38.0
                        && st.current.is_empty()
                        && core.last_voice.lock().unwrap().elapsed() >= Duration::from_millis(400))
            } else {
                elapsed >= 45.0
            };
            if !due {
                return;
            }
            st.task_gen
        };
        unsafe {
            if !core.continuous_segments {
                spawn_recognition_task(core, gen);
                return;
            }
            let _pool = AutoreleasePool::new();
            let old = {
                let mut st = core.state.lock().unwrap();
                if st.task_gen != gen
                    || core.stopped_audio.load(Ordering::SeqCst)
                    || core.finishing.load(Ordering::SeqCst)
                {
                    return;
                }
                if let Some(queued) = st.queued {
                    drop(st);
                    if now - queued > 2.0 {
                        spawn_recognition_task(core, gen);
                    }
                    return;
                }
                let next = make_request(core.recognizer as Id, &core.contextual_strings);
                if next.is_null() {
                    return;
                }
                st.queued = Some(now);
                std::mem::replace(&mut st.request, next as usize)
            };
            if old != 0 {
                let _: () = msg0(old as Id, sel(c"endAudio"));
                objc_release(old as Id);
            }
        }
    }

    pub fn finish_session() {
        let taken = active_lock().lock().ok().and_then(|mut g| g.take());
        let Some(sess) = taken else {
            return;
        };
        sess.core.finishing.store(true, Ordering::SeqCst);
        unsafe {
            teardown_engine_and_task(&sess, false);
        }
        let core = Arc::clone(&sess.core);
        std::thread::Builder::new()
            .name("studio.noisyneighbor.earshot.speech-finish".into())
            .spawn(move || {
                let deadline = Instant::now() + Duration::from_millis(800);
                while Instant::now() < deadline {
                    if core.delivered_final.load(Ordering::SeqCst)
                        || core.canceled.load(Ordering::SeqCst)
                    {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                if !core.canceled.load(Ordering::SeqCst)
                    && !core.delivered_final.swap(true, Ordering::SeqCst)
                {
                    let text = core
                        .state
                        .lock()
                        .map(|st| join_segments(&st.committed, &st.current))
                        .unwrap_or_default();
                    (core.callbacks.on_final)(text, None);
                }
                unsafe {
                    if let Ok(st) = core.state.lock() {
                        if st.task != 0 {
                            let _: () = msg0(st.task as Id, sel(c"finish"));
                        }
                    }
                    release_engine(&sess);
                }
            })
            .ok();
    }

    pub fn cancel_session() {
        let taken = active_lock().lock().ok().and_then(|mut g| g.take());
        let Some(sess) = taken else {
            return;
        };
        sess.core.canceled.store(true, Ordering::SeqCst);
        unsafe {
            teardown_engine_and_task(&sess, true);
            release_engine(&sess);
        }
    }

    #[test]
    fn microphone_recovers_once_per_loss_of_signal() {
        let mut health = InputHealth::Healthy;
        for (seconds, expected) in [
            (2, InputHealth::Healthy),
            (3, InputHealth::Restarting),
            (4, InputHealth::Restarting),
            (6, InputHealth::Silent),
            (30, InputHealth::Silent),
            (0, InputHealth::Healthy),
            (3, InputHealth::Restarting),
        ] {
            health = health.next(Duration::from_secs(seconds));
            assert_eq!(health, expected);
        }
    }

    #[test]
    fn dictation_keeps_same_prefix_after_pauses_and_revises_final_once() {
        let mut st = BufferState::default();
        let first = "I should pick up some orange juice for breakfast";
        assert_eq!(st.dictation_update(first, None), first);
        assert_eq!(st.dictation_update(first, Some((0.0, 2.5))), first);
        assert_eq!(st.dictation_update("", None), first);
        assert_eq!(st.dictation_update("I", None), format!("{first} I"));
        st.dictation_update("I should buy some fruit", None);
        let second = "I should buy some food";
        let both = format!("{first} {second}");
        assert_eq!(st.dictation_update(second, Some((5.0, 7.0))), both);
        assert_eq!(st.dictation_update(second, Some((5.0, 7.0))), both);
        assert_eq!(
            st.dictation_update(second, Some((9.0, 11.0))),
            format!("{both} {second}")
        );
        st.commit(false);
        assert_eq!(
            st.dictation_update("Thanks", Some((0.0, 0.8))),
            format!("{both} {second} Thanks")
        );
    }

    #[test]
    fn recording_rollover_drains_all_words_and_dictation_accumulates() {
        let mut st = BufferState {
            committed: "First phrase".into(),
            current: "second phrase".into(),
            ..Default::default()
        };
        assert_eq!(st.commit(true), "First phrase second phrase");
        assert_eq!(st.commit(true), "");
        st.current = "Next".into();
        assert_eq!(st.commit(false), "");
        assert_eq!(st.committed, "Next");
    }

    #[test]
    fn three_channel_mic_detects_signal_outside_the_first_channel() {
        unsafe {
            let _pool = AutoreleasePool::new();
            // AVAudioFormat requires an explicit layout above stereo.
            let layout: Id = msg1(
                msg0(cls(c"AVAudioChannelLayout"), sel(c"alloc")),
                sel(c"initWithLayoutTag:"),
                (147u32 << 16) | 3,
            ); // DiscreteInOrder
            let format: Id = msg2(
                msg0(cls(c"AVAudioFormat"), sel(c"alloc")),
                sel(c"initStandardFormatWithSampleRate:channelLayout:"),
                48000.0f64,
                layout,
            );
            objc_release(layout);
            assert!(!format.is_null());
            let buffer: Id = msg2(
                msg0(cls(c"AVAudioPCMBuffer"), sel(c"alloc")),
                sel(c"initWithPCMFormat:frameCapacity:"),
                format,
                128u32,
            );
            assert!(!buffer.is_null());
            let _: () = msg1(buffer, sel(c"setFrameLength:"), 128u32);
            let data: *const *mut f32 = msg0(buffer, sel(c"floatChannelData"));
            for channel in 0..3 {
                ptr::write_bytes(*data.add(channel), 0, 128);
            }
            assert_eq!(input_level(buffer, false), (0.0, 0));
            **data.add(2) = 0.2;
            let (level, index) = input_level(buffer, false);
            assert!(level > 0.0);
            assert_eq!(index, 2);
            // A simultaneous louder playback reference must not displace
            // the quieter primary microphone on an active call.
            **data = 0.02;
            let (local_level, local_channel) = input_level(buffer, true);
            assert_eq!(local_channel, 0);
            assert!(local_level > 0.0 && local_level < level);
            let local = mono_array_input(buffer, local_channel).unwrap();
            assert_eq!(input_level(local, false), (local_level, 0));
            objc_release(local);
            let speech = mono_array_input(buffer, index).unwrap();
            assert_eq!(input_level(speech, false), (level, 0));
            assert!(mono_array_input(speech, 0).is_none());
            objc_release(speech);
            objc_release(buffer);
            objc_release(format);
        }
    }

    #[test]
    fn empty_recognition_restarts_are_bounded() {
        let mut budget = RetryBudget::default();
        let now = Instant::now();
        for _ in 0..3 {
            assert!(budget.allow(now));
        }
        assert!(!budget.allow(now));
        assert!(budget.allow(now + Duration::from_secs(4)));
    }

    #[test]
    #[ignore = "requires two local WAV fixtures, the built helper and macOS speech and audio permission"]
    fn transcribes_two_voices() {
        let path = std::env::var("EARSHOT_TEST_AUDIO").unwrap();
        let wav = std::fs::read(std::env::var("EARSHOT_TEST_MIC").unwrap()).unwrap();
        let offset = wav.windows(4).position(|w| w == b"data").unwrap() + 8;
        let samples: Vec<f32> = wav[offset..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b) as f32 / 32768.0)
            .collect();
        let mut store = crate::store::EarshotStore::new_in_memory();
        let start = crate::cfa_date::CfDate::now();
        store.op_record_start("call", start);
        let store = Arc::new(Mutex::new(store));
        let timed = Arc::new(AtomicU64::new(0));
        let callbacks = |speaker: &'static str| {
            let partial = store.clone();
            let finalized = store.clone();
            let words_store = store.clone();
            let timed = timed.clone();
            SpeechCallbacks {
                on_words: Arc::new(move |words| {
                    timed.fetch_or(if speaker == "me" { 1 } else { 2 }, Ordering::SeqCst);
                    words_store
                        .lock()
                        .unwrap()
                        .apply_timed_words(speaker, words);
                }),
                on_level: Arc::new(|_| {}),
                on_partial: Arc::new(move |text| {
                    partial
                        .lock()
                        .unwrap()
                        .op_transcript_chunk(speaker, &text, "partial");
                }),
                on_final: Arc::new(move |text, error| {
                    if let Some(e) = error {
                        eprintln!("{speaker} error: {e}");
                    }
                    if !text.is_empty() {
                        finalized
                            .lock()
                            .unwrap()
                            .op_transcript_chunk(speaker, &text, "final");
                    }
                }),
            }
        };
        let core = unsafe {
            let _pool = AutoreleasePool::new();
            let core = recognition_core("en-US", &[], true, callbacks("me")).unwrap();
            assert!(msg0::<bool>(
                core.recognizer as Id,
                sel(c"supportsOnDeviceRecognition")
            ));
            background_queue(&core);
            spawn_recognition_task(&core, 0);
            core
        };
        let mut player = std::process::Command::new("/usr/bin/afplay")
            .args(["-v", "0.04", &path])
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let process = loop {
            if let Some(p) = crate::macos_ffi::list_audio_processes()
                .into_iter()
                .find(|p| p.pid == player.id() as i32 && p.is_running_output)
            {
                break p;
            }
            assert!(Instant::now() < deadline, "fixture player not found");
            std::thread::sleep(Duration::from_millis(30));
        };
        let helper = std::env::var_os("EARSHOT_TEST_HELPER")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../bundle-macos/earshot-mcp")
            });
        let worker = crate::macos_call_worker::CallWorker::start(
            &helper,
            &[process.object_id],
            "en-US",
            &[],
            callbacks("others"),
        )
        .unwrap();
        // Feed the mic path in real time while the process tap receives Sam.
        let playback = Instant::now();
        for (index, part) in samples.chunks(441).enumerate() {
            if index % 50 == 49 {
                static_rollover_check(&core);
            }
            unsafe {
                let _pool = AutoreleasePool::new();
                let buffer = mono_pcm(22050.0, part).unwrap();
                append_pcm(&core, buffer);
                objc_release(buffer);
            }
            std::thread::sleep(
                Duration::from_millis((index as u64 + 1) * 20).saturating_sub(playback.elapsed()),
            );
        }
        let stop = crate::cfa_date::CfDate::now();
        let call = std::thread::spawn(move || worker.finish());
        finish_task(&core);
        call.join().unwrap();
        let _ = player.kill();
        let _ = player.wait();
        let mut store = store.lock().unwrap();
        store.op_record_stop(stop);
        assert_eq!(
            timed.load(Ordering::SeqCst),
            3,
            "both final timelines must arrive"
        );
        let lines = &store
            .meetings
            .first()
            .expect("conversation was discarded")
            .lines;
        for line in lines {
            eprintln!("{:.2} {:?} {}", line.start, line.speaker, line.text);
        }
        assert_eq!(
            core.state.lock().unwrap().task_gen,
            1 + (samples.len() / (22050 * 46)) as u64,
            "unexpected microphone restart count"
        );
        if std::env::var_os("EARSHOT_TEST_TURNS").is_some() {
            use crate::model::Speaker::{Me, Others};
            let expected = [
                (Others, "trip"),
                (Me, "baltimore"),
                (Others, "backpack"),
                (Me, "pizza"),
                (Others, "meet at the station"),
                (Me, "tower"),
            ];
            let cycles = std::env::var("EARSHOT_TEST_TURNS")
                .unwrap()
                .parse::<usize>()
                .unwrap();
            assert_eq!(lines.len(), expected.len() * cycles);
            for (line, (speaker, word)) in lines.iter().zip(expected.into_iter().cycle()) {
                assert_eq!(line.speaker, speaker);
                assert!(line.text.to_lowercase().contains(word));
            }
            assert!(lines.windows(2).all(|p| p[0].start < p[1].start));
        } else {
            assert!(
                lines
                    .iter()
                    .any(|l| l.speaker.as_str() == "me"
                        && l.text.to_lowercase().contains("baltimore"))
            );
            assert!(
                lines
                    .iter()
                    .any(|l| l.speaker.as_str() == "others"
                        && l.text.to_lowercase().contains("count"))
            );
        }
    }
}
