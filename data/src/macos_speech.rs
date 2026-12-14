//! Zero-Swift macOS background on-device speech recognition & microphone capture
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

#[cfg(target_os = "macos")]
pub fn start_session(
    locale_id: &str,
    contextual_strings: &[String],
    input_uid: Option<&str>,
    continuous_segments: bool,
    callbacks: SpeechCallbacks,
) -> Result<(), String> {
    imp::start_session(
        locale_id,
        contextual_strings,
        input_uid,
        continuous_segments,
        callbacks,
    )
}

#[cfg(not(target_os = "macos"))]
pub fn start_session(
    _locale_id: &str,
    _contextual_strings: &[String],
    _input_uid: Option<&str>,
    _continuous_segments: bool,
    _callbacks: SpeechCallbacks,
) -> Result<(), String> {
    Ok(())
}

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

    struct BufferState {
        committed: String,
        current: String,
        /// Retained `SFSpeechAudioBufferRecognitionRequest` pointer; swapped on seamless rollover.
        request: usize,
        /// Retained `SFSpeechRecognitionTask` pointer.
        task: usize,
        /// Generation of the active task so superseded callbacks are ignored.
        task_gen: u64,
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
    unsafe fn spawn_recognition_task(core: &Arc<SessionCore>) {
        let _pool = AutoreleasePool::new();
        if core.recognizer == 0
            || core.canceled.load(Ordering::SeqCst)
            || core.finishing.load(Ordering::SeqCst)
        {
            return;
        }
        let recognizer = core.recognizer as Id;
        let new_req = make_request(recognizer, &core.contextual_strings);
        if new_req.is_null() {
            return;
        }
        let (task_gen, old_req, old_task) = {
            let Ok(mut st) = core.state.lock() else {
                objc_release(new_req);
                return;
            };
            st.task_gen += 1;
            let gen = st.task_gen;
            let prev_req = st.request;
            let prev_task = st.task;
            st.request = new_req as usize;
            st.task = 0;
            (gen, prev_req, prev_task)
        };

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
                if st.task_gen == task_gen {
                    st.task = new_task as usize;
                } else {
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
        let core = &*b.payload;
        if core.stopped_audio.load(Ordering::Relaxed) || core.canceled.load(Ordering::Relaxed) {
            return;
        }
        // Append buffer to whichever SFSpeechAudioBufferRecognitionRequest is currently active.
        let req_ptr = core.state.lock().map(|st| st.request).unwrap_or(0);
        if req_ptr != 0 {
            let _: () = msg1(req_ptr as Id, sel(c"appendAudioPCMBuffer:"), buffer);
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
        let frame_len: u32 = msg0(buffer, sel(c"frameLength"));
        let ch_data: *const *const f32 = msg0(buffer, sel(c"floatChannelData"));
        if frame_len > 0 && !ch_data.is_null() {
            let ch0 = *ch_data;
            if !ch0.is_null() {
                let n = (frame_len as usize).min(2048);
                let slice = std::slice::from_raw_parts(ch0, n);
                let (lvl, _) = measure_audio_samples(slice);
                (core.callbacks.on_level)(lvl as f64);
            }
        }
        let _ = (core.session_id, &core.locale_id);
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
        if !result.is_null() {
            let best: Id = msg0(result, sel(c"bestTranscription"));
            if !best.is_null() {
                let s: Id = msg0(best, sel(c"formattedString"));
                if let Some(txt) = from_nsstring(s) {
                    latest = txt;
                }
            }
            is_final = msg0::<bool>(result, sel(c"isFinal"));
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
                let full = merge_recognition_partial(&mut st.committed, &mut st.current, &latest);
                let seg = if is_final || !error.is_null() {
                    let s = st.current.clone();
                    if !s.is_empty() {
                        st.committed = join_segments(&st.committed, &s);
                        st.current.clear();
                    }
                    s
                } else {
                    String::new()
                };
                (false, full, seg)
            }
        };
        if stale {
            return;
        }

        if !latest.trim().is_empty() && (!is_finishing || !is_final) {
            (core.callbacks.on_partial)(full_text.clone());
        }

        if is_final || !error.is_null() {
            if !is_finishing {
                // User is STILL holding fn / hands-free / recording a meeting!
                // Never end dictation early — commit this segment and seamlessly roll over to a new task.
                if core.continuous_segments && !committed_seg.is_empty() {
                    (core.callbacks.on_final)(committed_seg, None);
                }
                if !core.stopped_audio.load(Ordering::SeqCst) {
                    spawn_recognition_task(core);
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
        input_uid: Option<&str>,
        continuous_segments: bool,
        callbacks: SpeechCallbacks,
    ) -> Result<(), String> {
        if std::env::var_os("EXACT_AGENT").is_some() {
            return Ok(());
        }
        cancel_session();
        let session_id = NEXT_SESSION_ID.fetch_add(1, Ordering::SeqCst);
        unsafe {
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
                    "Enable Speech Recognition for NN Earshot Dev in System Settings › Privacy & Security."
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

            let engine: Id = msg0(msg0(eng_cls, sel(c"alloc")), sel(c"init"));
            let input_node: Id = msg0(engine, sel(c"inputNode"));
            if input_node.is_null() {
                objc_release(engine);
                objc_release(recognizer);
                return Err("No microphone input available.".to_string());
            }
            // CoreAudio object IDs change on reconnect. Resolve the saved UID at
            // capture time and leave a fresh engine on its default if absent.
            if let Some(uid) = input_uid {
                let devices = crate::macos_ffi::list_audio_inputs();
                if let Some(device) = devices.iter().find(|d| d.uid == uid) {
                    let unit: Id = msg0(input_node, sel(c"AUAudioUnit"));
                    let mut error: Id = ptr::null_mut();
                    let selected: bool = !unit.is_null()
                        && msg2(
                            unit,
                            sel(c"setDeviceID:error:"),
                            device.id,
                            &mut error as *mut Id,
                        );
                    if !selected {
                        objc_release(engine);
                        objc_release(recognizer);
                        return Err(format!("Could not select microphone “{}”.", device.name));
                    }
                }
            }
            objc_retain(input_node);

            let core = Arc::new(SessionCore {
                session_id,
                locale_id: norm_loc,
                contextual_strings: contextual_strings.to_vec(),
                continuous_segments,
                callbacks,
                recognizer: recognizer as usize,
                state: Mutex::new(BufferState {
                    committed: String::new(),
                    current: String::new(),
                    request: 0,
                    task: 0,
                    task_gen: 0,
                }),
                last_level_ms: Mutex::new(Instant::now() - Duration::from_secs(1)),
                stopped_audio: AtomicBool::new(false),
                finishing: AtomicBool::new(false),
                canceled: AtomicBool::new(false),
                delivered_final: AtomicBool::new(false),
            });

            // Start the initial recognition task before opening the audio tap.
            spawn_recognition_task(&core);

            let tap_raw = Arc::into_raw(Arc::clone(&core));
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
                        .unwrap_or_else(|| "Could not start microphone capture.".to_string())
                } else {
                    "Could not start microphone capture.".to_string()
                };
                core.canceled.store(true, Ordering::SeqCst);
                let _: () = msg1(input_node, sel(c"removeTapOnBus:"), 0usize);
                objc_release(input_node);
                objc_release(engine);
                return Err(err_msg);
            }

            // Proactive 45-second task rollover watcher so long continuous speech never hits
            // Apple's ~60s SFSpeechRecognizer timeout.
            let core_roll = Arc::clone(&core);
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
                    // Roll every 45s cleanly by committing current buffer and swapping task
                    static_rollover_check(&core_roll);
                })
                .ok();

            let sess = ActiveSession {
                engine: engine as usize,
                input_node: input_node as usize,
                core,
            };
            if let Ok(mut guard) = active_lock().lock() {
                *guard = Some(sess);
            }
            Ok(())
        }
    }

    fn static_rollover_check(core: &Arc<SessionCore>) {
        // Track per-task elapsed seconds inside a thread-local counter on the rollover thread.
        thread_local! {
            static SECS_ON_TASK: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
            static LAST_GEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
        }
        let gen = core.state.lock().map(|st| st.task_gen).unwrap_or(0);
        let should_roll = SECS_ON_TASK.with(|c| {
            LAST_GEN.with(|lg| {
                if lg.get() != gen {
                    lg.set(gen);
                    c.set(0);
                    false
                } else {
                    let next = c.get() + 1;
                    c.set(next);
                    next >= 45
                }
            })
        });
        if should_roll {
            if let Ok(mut st) = core.state.lock() {
                if !st.current.is_empty() {
                    let cur = std::mem::take(&mut st.current);
                    st.committed = join_segments(&st.committed, &cur);
                }
            }
            unsafe {
                spawn_recognition_task(core);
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
}
