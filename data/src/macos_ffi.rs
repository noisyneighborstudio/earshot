//! Zero-Swift macOS C & Objective-C FFI bridge (`#[cfg(target_os = "macos")]`), with clean
//! portable fallbacks on `wasm32` and non-macOS targets.
//!
//! Covers:
//! - `NaturalLanguage` (`NLLanguageRecognizer`, `NLEmbedding` sentence embeddings)
//! - Permissions (Microphone `AVCaptureDevice`, Accessibility `AXIsProcessTrusted`, Input Monitoring `CGPreflightListenEventAccess`)
//! - Global Hotkey Monitor (`CGEventTapCreate` on dedicated `CFRunLoop` thread, auto-disabled under `EXACT_AGENT`)
//! - Accessibility `FocusReader`, `CommandContext` menu bar walk + press, and `SpeakerPoller` / `CallCaptions`
//! - `KeySender` (`TISCopyCurrentKeyboardLayoutInputSource` + `UCKeyTranslate` + `CGEventPost`) & `TextInserter` (`NSPasteboard` transient promise/restore)
//! - CoreAudio `AudioProcesses`, `AudioInputs::is_clamshell_closed`, and `SystemAudioTap` (`CATapDescription` + aggregate device)
//! - `NSSound`, `NSWorkspace`, and borderless floating capsule `NSPanel` (`RoutePanel`) stylist.

#[cfg(not(target_os = "macos"))]
use crate::model::{AudioProcess, CaptionBlock, MeetingPlatform, PillDock, SpeakerMarkers};
use crate::model::{FocusContext, Hotkey};
#[cfg(target_os = "macos")]
use crate::voice_actions::{KeyModifier, Phrase};
use crate::voice_actions::{Keystroke, MenuItem};
#[cfg(not(target_os = "macos"))]
use std::collections::HashMap;
#[cfg(target_os = "macos")]
use std::path::Path;
#[cfg(not(target_os = "macos"))]
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PermissionState {
    pub microphone: bool,
    pub accessibility: bool,
    pub input_monitoring: bool,
}

impl PermissionState {
    pub fn all_granted(self) -> bool {
        self.microphone && self.accessibility && self.input_monitoring
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NativeHotkeyEvent {
    Press(f64),
    Release(f64),
    Chord,
    Command,
    Escape,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AudioStreamBasicDescription {
    pub m_sample_rate: f64,
    pub m_format_id: u32,
    pub m_format_flags: u32,
    pub m_bytes_per_packet: u32,
    pub m_frames_per_packet: u32,
    pub m_bytes_per_frame: u32,
    pub m_channels_per_frame: u32,
    pub m_bits_per_channel: u32,
    pub m_reserved: u32,
}

pub const SYSTEM_AUDIO_TAP_DEVICE_NAME: &str = "Earshot Call Capture";

/// Core Audio process taps report native format (typically 48 kHz) while the aggregate device
/// runs at its own `kAudioDevicePropertyNominalSampleRate` (e.g. 24 kHz on AirPods HFP).
pub fn effective_stream_description(
    mut tap_description: AudioStreamBasicDescription,
    nominal_sample_rate: f64,
) -> AudioStreamBasicDescription {
    if nominal_sample_rate > 0.0 {
        tap_description.m_sample_rate = nominal_sample_rate;
    }
    tap_description
}

/// Measures RMS-scaled 0..1 level and whether any non-zero digital signal is present.
pub fn measure_audio_samples(samples: &[f32]) -> (f32, bool) {
    if samples.is_empty() {
        return (0.0, false);
    }
    let mut sum_sq = 0.0f64;
    let mut has_signal = false;
    for &s in samples {
        if s != 0.0 {
            has_signal = true;
            let d = s as f64;
            sum_sq += d * d;
        }
    }
    if !has_signal {
        return (0.0, false);
    }
    let rms = (sum_sq / (samples.len() as f64)).sqrt();
    // Scale quiet speech up into a visible 0..1 meter range.
    let level = ((rms * 12.0).clamp(0.02, 1.0)) as f32;
    (level, true)
}

// ============================================================================
// macOS Native Implementation
// ============================================================================

#[cfg(target_os = "macos")]
pub(crate) mod imp {
    use super::*;
    use std::ffi::{c_char, c_void, CStr};
    use std::ptr;
    use std::sync::{Arc, Mutex, OnceLock};

    pub(crate) type Id = *mut c_void;
    pub(crate) type Sel = *mut c_void;
    pub(crate) type Class = *mut c_void;
    pub(crate) type CFTypeRef = *const c_void;
    pub(crate) type CFStringRef = *const c_void;
    pub(crate) type CFDictionaryRef = *const c_void;
    pub(crate) type CFArrayRef = *const c_void;
    pub(crate) type CFDataRef = *const c_void;
    pub(crate) type CFAllocatorRef = *const c_void;
    pub(crate) type CFMachPortRef = *mut c_void;
    pub(crate) type CFRunLoopSourceRef = *mut c_void;
    pub(crate) type CFRunLoopRef = *mut c_void;
    pub(crate) type AXUIElementRef = *const c_void;
    pub(crate) type CGEventRef = *mut c_void;
    pub(crate) type CGEventSourceRef = *mut c_void;
    pub(crate) type CGEventTapProxy = *mut c_void;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub(crate) struct CFRange {
        pub(crate) location: isize,
        pub(crate) length: isize,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub(crate) struct CGPoint {
        pub(crate) x: f64,
        pub(crate) y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub(crate) struct CGSize {
        pub(crate) width: f64,
        pub(crate) height: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub(crate) struct CGRect {
        pub(crate) origin: CGPoint,
        pub(crate) size: CGSize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub(crate) struct AudioObjectPropertyAddress {
        pub(crate) m_selector: u32,
        pub(crate) m_scope: u32,
        pub(crate) m_element: u32,
    }

    #[link(name = "objc")]
    extern "C" {
        pub(crate) fn objc_getClass(name: *const c_char) -> Class;
        pub(crate) fn sel_registerName(name: *const c_char) -> Sel;
        pub(crate) fn objc_msgSend();
        pub(crate) fn objc_autoreleasePoolPush() -> *mut c_void;
        pub(crate) fn objc_autoreleasePoolPop(pool: *mut c_void);
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        pub(crate) static kCFBooleanTrue: CFTypeRef;
        pub(crate) static kCFRunLoopCommonModes: CFStringRef;
        fn CFPreferencesGetAppIntegerValue(
            key: CFStringRef,
            app: CFStringRef,
            valid: *mut u8,
        ) -> isize;
        fn CFPreferencesAppValueIsForced(key: CFStringRef, app: CFStringRef) -> u8;
        fn CFPreferencesAppSynchronize(app: CFStringRef) -> u8;
        pub(crate) fn CFRelease(cf: CFTypeRef);
        pub(crate) fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
        pub(crate) fn CFGetTypeID(cf: CFTypeRef) -> usize;
        pub(crate) fn CFArrayGetCount(the_array: CFArrayRef) -> isize;
        pub(crate) fn CFArrayGetValueAtIndex(the_array: CFArrayRef, idx: isize) -> *const c_void;
        pub(crate) fn CFDataGetBytePtr(the_data: CFDataRef) -> *const u8;
        pub(crate) fn CFMachPortCreateRunLoopSource(
            allocator: CFAllocatorRef,
            port: CFMachPortRef,
            order: isize,
        ) -> CFRunLoopSourceRef;
        pub(crate) fn CFRunLoopGetCurrent() -> CFRunLoopRef;
        pub(crate) fn CFRunLoopAddSource(
            rl: CFRunLoopRef,
            source: CFRunLoopSourceRef,
            mode: CFStringRef,
        );
        pub(crate) fn CFRunLoopRun();
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        pub(crate) fn CGPreflightListenEventAccess() -> bool;
        pub(crate) fn CGRequestListenEventAccess() -> bool;
        pub(crate) fn CGEventSourceCreate(state_id: i32) -> CGEventSourceRef;
        pub(crate) fn CGEventCreateKeyboardEvent(
            source: CGEventSourceRef,
            virtual_key: u16,
            key_down: bool,
        ) -> CGEventRef;
        pub(crate) fn CGEventSetFlags(event: CGEventRef, flags: u64);
        pub(crate) fn CGEventGetFlags(event: CGEventRef) -> u64;
        pub(crate) fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
        pub(crate) fn CGEventPost(tap: u32, event: CGEventRef);
        pub(crate) fn CGEventTapCreate(
            tap: u32,
            place: u32,
            options: u32,
            events_of_interest: u64,
            callback: unsafe extern "C" fn(
                CGEventTapProxy,
                u32,
                CGEventRef,
                *mut c_void,
            ) -> CGEventRef,
            user_info: *mut c_void,
        ) -> CFMachPortRef;
        pub(crate) fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        pub(crate) fn AXIsProcessTrusted() -> bool;
        pub(crate) fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> bool;
        pub(crate) fn AXUIElementGetTypeID() -> usize;
        pub(crate) fn AXValueGetTypeID() -> usize;
        pub(crate) fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
        pub(crate) fn AXUIElementSetMessagingTimeout(
            element: AXUIElementRef,
            timeout_in_seconds: f32,
        ) -> i32;
        pub(crate) fn AXUIElementSetAttributeValue(
            element: AXUIElementRef,
            attribute: CFStringRef,
            value: CFTypeRef,
        ) -> i32;
        pub(crate) fn AXUIElementCopyAttributeValue(
            element: AXUIElementRef,
            attribute: CFStringRef,
            value: *mut CFTypeRef,
        ) -> i32;
        pub(crate) fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef)
            -> i32;
        pub(crate) fn AXValueGetValue(
            value: CFTypeRef,
            the_type: u32,
            value_ptr: *mut c_void,
        ) -> bool;
    }

    #[link(name = "CoreAudio", kind = "framework")]
    extern "C" {
        pub(crate) fn AudioObjectGetPropertyDataSize(
            in_object_id: u32,
            in_address: *const AudioObjectPropertyAddress,
            in_qualifier_data_size: u32,
            in_qualifier_data: *const c_void,
            out_data_size: *mut u32,
        ) -> i32;
        pub(crate) fn AudioObjectGetPropertyData(
            in_object_id: u32,
            in_address: *const AudioObjectPropertyAddress,
            in_qualifier_data_size: u32,
            in_qualifier_data: *const c_void,
            io_data_size: *mut u32,
            out_data: *mut c_void,
        ) -> i32;
        pub(crate) fn AudioHardwareCreateProcessTap(
            in_description: Id,
            out_tap_id: *mut u32,
        ) -> i32;
        pub(crate) fn AudioHardwareDestroyProcessTap(in_tap_id: u32) -> i32;
        pub(crate) fn AudioHardwareCreateAggregateDevice(
            in_description: CFDictionaryRef,
            out_device_id: *mut u32,
        ) -> i32;
        pub(crate) fn AudioHardwareDestroyAggregateDevice(in_device_id: u32) -> i32;
    }

    #[link(name = "AudioToolbox", kind = "framework")]
    extern "C" {}

    #[link(name = "Carbon", kind = "framework")]
    extern "C" {
        pub(crate) static kTISPropertyUnicodeKeyLayoutData: CFStringRef;
        pub(crate) fn TISCopyCurrentKeyboardLayoutInputSource() -> CFTypeRef;
        pub(crate) fn TISGetInputSourceProperty(
            source: CFTypeRef,
            property_key: CFStringRef,
        ) -> *const c_void;
        pub(crate) fn LMGetKbdType() -> u8;
        pub(crate) fn UCKeyTranslate(
            key_layout_ptr: *const c_void,
            virtual_key_code: u16,
            key_action: u16,
            modifier_key_state: u32,
            keyboard_type: u32,
            key_translate_options: u32,
            dead_key_state: *mut u32,
            max_string_length: usize,
            actual_string_length: *mut usize,
            unicode_string: *mut u16,
        ) -> i32;
    }

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        pub(crate) fn IOServiceMatching(name: *const c_char) -> CFDictionaryRef;
        pub(crate) fn IOServiceGetMatchingService(main_port: u32, matching: CFDictionaryRef)
            -> u32;
        pub(crate) fn IORegistryEntryCreateCFProperty(
            entry: u32,
            key: CFStringRef,
            allocator: CFAllocatorRef,
            options: u32,
        ) -> CFTypeRef;
        pub(crate) fn IOObjectRelease(object: u32) -> i32;
    }

    #[link(name = "Foundation", kind = "framework")]
    extern "C" {}

    #[link(name = "AppKit", kind = "framework")]
    extern "C" {}

    #[link(name = "AVFoundation", kind = "framework")]
    extern "C" {}

    #[link(name = "NaturalLanguage", kind = "framework")]
    extern "C" {}

    extern "C" {
        pub(crate) fn dispatch_async_f(
            queue: *const c_void,
            context: *mut c_void,
            work: unsafe extern "C" fn(*mut c_void),
        );
        pub(crate) static _dispatch_main_q: c_void;
    }

    pub(crate) struct AutoreleasePool(pub(crate) *mut c_void);
    impl AutoreleasePool {
        pub(crate) fn new() -> Self {
            Self(unsafe { objc_autoreleasePoolPush() })
        }
    }
    impl Drop for AutoreleasePool {
        fn drop(&mut self) {
            unsafe { objc_autoreleasePoolPop(self.0) }
        }
    }

    pub(crate) unsafe fn cls(name: &CStr) -> Class {
        objc_getClass(name.as_ptr())
    }

    pub(crate) unsafe fn sel(name: &CStr) -> Sel {
        sel_registerName(name.as_ptr())
    }

    pub(crate) unsafe fn msg0<R>(obj: Id, s: Sel) -> R {
        let f: unsafe extern "C" fn(Id, Sel) -> R = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s)
    }

    pub(crate) unsafe fn msg1<A, R>(obj: Id, s: Sel, a: A) -> R {
        let f: unsafe extern "C" fn(Id, Sel, A) -> R =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, a)
    }

    pub(crate) unsafe fn msg2<A, B, R>(obj: Id, s: Sel, a: A, b: B) -> R {
        let f: unsafe extern "C" fn(Id, Sel, A, B) -> R =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, a, b)
    }

    pub(crate) unsafe fn msg3<A, B, C, R>(obj: Id, s: Sel, a: A, b: B, c: C) -> R {
        let f: unsafe extern "C" fn(Id, Sel, A, B, C) -> R =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, a, b, c)
    }

    pub(crate) unsafe fn nsstring(s: &str) -> Id {
        let ns_cls = cls(c"NSString");
        let alloc: Id = msg0(ns_cls, sel(c"alloc"));
        let init_sel = sel(c"initWithBytes:length:encoding:");
        // NSUTF8StringEncoding = 4
        let obj: Id = msg3(
            alloc,
            init_sel,
            s.as_ptr() as *const c_void,
            s.len(),
            4usize,
        );
        msg0(obj, sel(c"autorelease"))
    }

    pub(crate) unsafe fn from_nsstring(ns: Id) -> Option<String> {
        if ns.is_null() {
            return None;
        }
        let ptr: *const c_char = msg0(ns, sel(c"UTF8String"));
        if ptr.is_null() {
            return None;
        }
        Some(CStr::from_ptr(ptr).to_string_lossy().into_owned())
    }

    pub(crate) unsafe fn nsurl_file(path: &Path) -> Id {
        let s = nsstring(&path.to_string_lossy());
        msg1(cls(c"NSURL"), sel(c"fileURLWithPath:"), s)
    }

    pub(crate) unsafe fn nsurl_str(url: &str) -> Id {
        let s = nsstring(url);
        msg1(cls(c"NSURL"), sel(c"URLWithString:"), s)
    }

    // MARK: - NaturalLanguage (NLLanguageRecognizer + NLEmbedding)

    pub fn nl_dominant_language(text: &str) -> Option<String> {
        if text.trim().is_empty() {
            return None;
        }
        let _pool = AutoreleasePool::new();
        unsafe {
            let rec_cls = cls(c"NLLanguageRecognizer");
            if rec_cls.is_null() {
                return None;
            }
            let ns = nsstring(text);
            let lang: Id = msg1(rec_cls, sel(c"dominantLanguageForString:"), ns);
            from_nsstring(lang)
        }
    }

    pub fn nl_dominant_language_with_hints(text: &str, hints: &[(String, f64)]) -> Option<String> {
        if text.trim().is_empty() {
            return None;
        }
        let _pool = AutoreleasePool::new();
        unsafe {
            let rec_cls = cls(c"NLLanguageRecognizer");
            if rec_cls.is_null() {
                return None;
            }
            let alloc: Id = msg0(rec_cls, sel(c"alloc"));
            let rec: Id = msg0(msg0(alloc, sel(c"init")), sel(c"autorelease"));
            if rec.is_null() {
                return None;
            }
            if !hints.is_empty() {
                let dict: Id = msg0(cls(c"NSMutableDictionary"), sel(c"dictionary"));
                for (lang, weight) in hints {
                    let k = nsstring(lang);
                    let num: Id = msg1(cls(c"NSNumber"), sel(c"numberWithDouble:"), *weight);
                    let _: () = msg2(dict, sel(c"setObject:forKey:"), num, k);
                }
                let _: () = msg1(rec, sel(c"setLanguageHints:"), dict);
            }
            let _: () = msg1(rec, sel(c"processString:"), nsstring(text));
            let lang: Id = msg0(rec, sel(c"dominantLanguage"));
            from_nsstring(lang)
        }
    }

    pub fn nl_has_sentence_embedding(language: &str) -> bool {
        let _pool = AutoreleasePool::new();
        unsafe {
            let emb_cls = cls(c"NLEmbedding");
            if emb_cls.is_null() {
                return false;
            }
            let model: Id = msg1(
                emb_cls,
                sel(c"sentenceEmbeddingForLanguage:"),
                nsstring(language),
            );
            !model.is_null()
        }
    }

    pub fn nl_sentence_embedding_vector(language: &str, text: &str) -> Option<Vec<f64>> {
        if text.trim().is_empty() {
            return None;
        }
        let _pool = AutoreleasePool::new();
        unsafe {
            let emb_cls = cls(c"NLEmbedding");
            if emb_cls.is_null() {
                return None;
            }
            let model: Id = msg1(
                emb_cls,
                sel(c"sentenceEmbeddingForLanguage:"),
                nsstring(language),
            );
            if model.is_null() {
                return None;
            }
            let arr: Id = msg1(model, sel(c"vectorForString:"), nsstring(text));
            if arr.is_null() {
                return None;
            }
            let count: usize = msg0(arr, sel(c"count"));
            if count == 0 {
                return None;
            }
            let obj_sel = sel(c"objectAtIndex:");
            let dbl_sel = sel(c"doubleValue");
            let mut vec = Vec::with_capacity(count);
            for i in 0..count {
                let num: Id = msg1(arr, obj_sel, i);
                let val: f64 = msg0(num, dbl_sel);
                vec.push(val);
            }
            Some(vec)
        }
    }

    // MARK: - Permissions

    pub fn check_permissions() -> PermissionState {
        let _pool = AutoreleasePool::new();
        unsafe {
            let av_cls = cls(c"AVCaptureDevice");
            let mic = if av_cls.is_null() {
                false
            } else {
                // AVMediaTypeAudio = @"soun", AVAuthorizationStatusAuthorized = 3
                let status: isize = msg1(
                    av_cls,
                    sel(c"authorizationStatusForMediaType:"),
                    nsstring("soun"),
                );
                status == 3
            };
            let ax = AXIsProcessTrusted();
            let input = CGPreflightListenEventAccess();
            PermissionState {
                microphone: mic,
                accessibility: ax,
                input_monitoring: input,
            }
        }
    }

    pub fn request_permission(kind: &str) {
        if std::env::var_os("EXACT_AGENT").is_some() {
            return;
        }
        let _pool = AutoreleasePool::new();
        unsafe {
            match kind {
                "microphone" | "mic" => {
                    let url = "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone";
                    let _ = open_url_str(url);
                }
                "accessibility" | "ax" => {
                    let dict: Id = msg0(cls(c"NSMutableDictionary"), sel(c"dictionary"));
                    let _: () = msg2(
                        dict,
                        sel(c"setObject:forKey:"),
                        kCFBooleanTrue as Id,
                        nsstring("AXTrustedCheckOptionPrompt"),
                    );
                    let _ = AXIsProcessTrustedWithOptions(dict as CFDictionaryRef);
                }
                "input" | "input_monitoring" if !CGRequestListenEventAccess() => {
                    let _ = open_url_str(
                        "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent",
                    );
                }
                _ => {}
            }
        }
    }

    // Keyboard Settings uses these undocumented HIToolbox functions. The getter
    // resolves the hardware/input-source default when AppleFnUsageType is absent.
    // The setter also broadcasts the change to running apps. Resolve at runtime
    // so a missing symbol can never prevent Earshot from launching.
    type GetFnUsage = unsafe extern "C" fn() -> i32;
    type UpdateFnUsage = unsafe extern "C" fn(i32);

    fn fn_usage_api() -> Option<(GetFnUsage, UpdateFnUsage)> {
        static API: OnceLock<Option<(GetFnUsage, UpdateFnUsage)>> = OnceLock::new();
        *API.get_or_init(|| unsafe {
            let get = libc::dlsym(libc::RTLD_DEFAULT, c"TISGetFnUsageType".as_ptr());
            let update = libc::dlsym(libc::RTLD_DEFAULT, c"TISUpdateFnUsageType".as_ptr());
            if get.is_null() || update.is_null() {
                return None;
            }
            Some((
                std::mem::transmute::<*mut c_void, GetFnUsage>(get),
                std::mem::transmute::<*mut c_void, UpdateFnUsage>(update),
            ))
        })
    }

    const FN_NOTHING: i32 = 0;
    const FN_EMOJI: i32 = 2;

    fn emoji_assignment(active: i32, saved: Option<isize>) -> Option<bool> {
        // Don't overwrite a newer assignment if HIToolbox still has a cached value.
        if saved.is_some_and(|value| value != active as isize) {
            return None;
        }
        match active {
            FN_EMOJI => Some(true),
            FN_NOTHING => Some(false),
            _ => None,
        }
    }

    #[test]
    fn snapshot_on_worker_does_not_wait_for_or_query_hitoolbox() {
        // The Rust test runner has no main run loop to populate the cache.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(fn_emoji_picker()).unwrap());
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(2)), Ok(None));
        assert!(FN_REFRESH_PENDING.load(std::sync::atomic::Ordering::Acquire));
    }

    // HIToolbox can assert on any other queue. Exact builds snapshots while
    // holding the store lock, so never wait synchronously for the main queue.
    static FN_EMOJI_CACHE: Mutex<Option<bool>> = Mutex::new(None);
    static FN_REFRESH_PENDING: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    static FN_CHANGED: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

    pub fn set_fn_emoji_notifier(notify: impl Fn() + Send + Sync + 'static) {
        let _ = FN_CHANGED.set(Box::new(notify));
    }

    pub fn fn_emoji_picker() -> Option<bool> {
        let cached = *FN_EMOJI_CACHE.lock().unwrap();
        if !FN_REFRESH_PENDING.swap(true, std::sync::atomic::Ordering::AcqRel) {
            unsafe {
                dispatch_async_f(
                    &raw const _dispatch_main_q,
                    ptr::null_mut(),
                    refresh_fn_emoji,
                )
            };
        }
        cached
    }

    unsafe extern "C" fn refresh_fn_emoji(_: *mut c_void) {
        FN_REFRESH_PENDING.store(false, std::sync::atomic::Ordering::Release);
        publish_fn_emoji();
    }

    fn publish_fn_emoji() {
        let value = read_fn_emoji_on_main();
        let old = std::mem::replace(&mut *FN_EMOJI_CACHE.lock().unwrap(), value);
        if old != value {
            if let Some(notify) = FN_CHANGED.get() {
                notify();
            }
        }
    }

    pub fn set_fn_emoji_picker(show: bool) -> bool {
        if cfg!(test) || std::env::var_os("EXACT_AGENT").is_some() {
            return false;
        }
        let context = Box::into_raw(Box::new(show)).cast();
        unsafe { dispatch_async_f(&raw const _dispatch_main_q, context, apply_fn_emoji) };
        true
    }

    unsafe extern "C" fn apply_fn_emoji(context: *mut c_void) {
        let show = *Box::from_raw(context.cast::<bool>());
        if !update_fn_emoji_on_main(show) {
            let _ = open_url_str("x-apple.systempreferences:com.apple.Keyboard-Settings.extension");
        }
        publish_fn_emoji();
    }

    fn read_fn_emoji_on_main() -> Option<bool> {
        let (get, _) = fn_usage_api()?;
        let _pool = AutoreleasePool::new();
        unsafe {
            let mut valid = 0;
            let value = CFPreferencesGetAppIntegerValue(
                nsstring("AppleFnUsageType"),
                nsstring("com.apple.HIToolbox"),
                &mut valid,
            );
            emoji_assignment(get(), (valid != 0).then_some(value))
        }
    }

    fn update_fn_emoji_on_main(show: bool) -> bool {
        let Some((_, update)) = fn_usage_api() else {
            return false;
        };
        let _pool = AutoreleasePool::new();
        unsafe {
            let app = nsstring("com.apple.HIToolbox");
            if CFPreferencesAppSynchronize(app) == 0
                || CFPreferencesAppValueIsForced(nsstring("AppleFnUsageType"), app) != 0
            {
                return false;
            }
            let Some(current) = read_fn_emoji_on_main() else {
                return false;
            };
            if current != show {
                update(if show { FN_EMOJI } else { FN_NOTHING });
            }
            CFPreferencesAppSynchronize(app) != 0 && read_fn_emoji_on_main() == Some(show)
        }
    }

    #[test]
    fn fn_emoji_uses_effective_default_and_protects_other_assignments() {
        assert_eq!(emoji_assignment(2, None), Some(true));
        assert_eq!(emoji_assignment(0, None), Some(false));
        assert_eq!(emoji_assignment(2, Some(2)), Some(true));
        assert_eq!(emoji_assignment(0, Some(0)), Some(false));
        for other in [1, 3, 4] {
            assert_eq!(emoji_assignment(other, None), None);
            assert_eq!(emoji_assignment(2, Some(other as isize)), None);
        }
        assert_eq!(emoji_assignment(3, Some(2)), None);
    }

    // MARK: - Global Hotkey Monitor (CGEventTap)

    pub(crate) struct TapShared {
        hotkey: Hotkey,
        swallow_escape: bool,
        callback: Option<Arc<dyn Fn(NativeHotkeyEvent) + Send + Sync>>,
    }

    pub(crate) struct TapState {
        shared: Arc<Mutex<TapShared>>,
        tap: CFMachPortRef,
        held: bool,
        command_sent: bool,
    }

    static GLOBAL_TAP: OnceLock<Arc<Mutex<TapShared>>> = OnceLock::new();

    pub fn start_hotkey_monitor(
        hotkey: Hotkey,
        on_event: Arc<dyn Fn(NativeHotkeyEvent) + Send + Sync>,
    ) {
        // Never hook the developer's physical keyboard during automated UI / verify drives.
        if std::env::var_os("EXACT_AGENT").is_some() {
            return;
        }
        if let Some(existing) = GLOBAL_TAP.get() {
            if let Ok(mut guard) = existing.lock() {
                guard.hotkey = hotkey;
                guard.callback = Some(on_event);
            }
            return;
        }
        let shared = Arc::new(Mutex::new(TapShared {
            hotkey,
            swallow_escape: false,
            callback: Some(on_event),
        }));
        if GLOBAL_TAP.set(Arc::clone(&shared)).is_err() {
            return;
        }
        std::thread::Builder::new()
            .name("studio.noisyneighbor.earshot.hotkey".into())
            .spawn(move || unsafe { run_event_tap_loop(shared) })
            .ok();
    }

    pub fn update_hotkey_monitor(hotkey: Hotkey, swallow_escape: bool) {
        if let Some(shared) = GLOBAL_TAP.get() {
            if let Ok(mut guard) = shared.lock() {
                guard.hotkey = hotkey;
                guard.swallow_escape = swallow_escape;
            }
        }
    }

    pub(crate) unsafe fn run_event_tap_loop(shared: Arc<Mutex<TapShared>>) {
        const CG_SESSION_EVENT_TAP: u32 = 1;
        const CG_HEAD_INSERT_EVENT_TAP: u32 = 0;
        const CG_EVENT_TAP_OPTION_DEFAULT: u32 = 0;
        const EVENT_KEY_DOWN: u32 = 10;
        const EVENT_FLAGS_CHANGED: u32 = 12;

        let mask = (1u64 << EVENT_KEY_DOWN)
            | (1u64 << EVENT_FLAGS_CHANGED)
            | (1 << 1)
            | (1 << 3)
            | (1 << 22)
            | (1 << 5)
            | (1 << 6)
            | (1 << 7)
            | (1 << 25)
            | (1 << 27);
        let state = Box::into_raw(Box::new(TapState {
            shared,
            tap: ptr::null_mut(),
            held: false,
            command_sent: false,
        }));

        let mut created: CFMachPortRef = ptr::null_mut();
        while created.is_null() {
            created = CGEventTapCreate(
                CG_SESSION_EVENT_TAP,
                CG_HEAD_INSERT_EVENT_TAP,
                CG_EVENT_TAP_OPTION_DEFAULT,
                mask,
                event_tap_callback,
                state as *mut c_void,
            );
            if created.is_null() {
                std::thread::sleep(std::time::Duration::from_secs(2));
            }
        }
        (*state).tap = created;
        let source = CFMachPortCreateRunLoopSource(ptr::null(), created, 0);
        CFRunLoopAddSource(CFRunLoopGetCurrent(), source, kCFRunLoopCommonModes);
        CGEventTapEnable(created, true);
        CFRunLoopRun();
    }

    unsafe extern "C" fn event_tap_callback(
        _proxy: CGEventTapProxy,
        event_type: u32,
        event: CGEventRef,
        user_info: *mut c_void,
    ) -> CGEventRef {
        if user_info.is_null() {
            return event;
        }
        let state = &mut *(user_info as *mut TapState);
        const TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
        const TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;
        const EVENT_KEY_DOWN: u32 = 10;
        const EVENT_FLAGS_CHANGED: u32 = 12;
        const KEYBOARD_EVENT_KEYCODE: u32 = 9;
        const MASK_CONTROL: u64 = 0x0004_0000;

        if matches!(event_type, 5 | 6 | 7 | 27) {
            crate::command::mac::motion(
                CGEventGetIntegerValueField(event, 4),
                CGEventGetIntegerValueField(event, 5),
                CGEventGetIntegerValueField(event, 41),
            );
            return event;
        }
        if matches!(event_type, 1 | 3 | 10 | 22 | 25)
            && crate::command::mac::intercept(
                state.held,
                event_type,
                CGEventGetIntegerValueField(event, KEYBOARD_EVENT_KEYCODE),
                CGEventGetFlags(event),
                CGEventGetIntegerValueField(event, 8) != 0,
                CGEventGetIntegerValueField(event, 41),
            )
        {
            return ptr::null_mut();
        }
        match event_type {
            TAP_DISABLED_BY_TIMEOUT | TAP_DISABLED_BY_USER_INPUT => {
                crate::command::mac::input_interrupted();
                if !state.tap.is_null() {
                    CGEventTapEnable(state.tap, true);
                }
            }
            EVENT_FLAGS_CHANGED => {
                let (hotkey, cb) = match state.shared.lock() {
                    Ok(g) => (g.hotkey, g.callback.clone()),
                    Err(_) => return event,
                };
                let keycode = CGEventGetIntegerValueField(event, KEYBOARD_EVENT_KEYCODE);
                let flags = CGEventGetFlags(event);
                if keycode == hotkey.key_code() {
                    if crate::command::mac::running() && !state.held {
                        return event;
                    }
                    let down = (flags & hotkey.device_flag()) != 0;
                    if down != state.held {
                        state.held = down;
                        state.command_sent = false;
                        if let Some(cb) = &cb {
                            let now_ms = chrono::Utc::now().timestamp_millis() as f64;
                            cb(if down {
                                NativeHotkeyEvent::Press(now_ms)
                            } else {
                                NativeHotkeyEvent::Release(now_ms)
                            });
                        }
                    }
                }
                if state.held && !state.command_sent && (flags & MASK_CONTROL) != 0 {
                    state.command_sent = true;
                    if let Some(cb) = &cb {
                        cb(NativeHotkeyEvent::Command);
                    }
                }
            }
            EVENT_KEY_DOWN => {
                let (swallow_escape, cb) = match state.shared.lock() {
                    Ok(g) => (g.swallow_escape, g.callback.clone()),
                    Err(_) => return event,
                };
                let keycode = CGEventGetIntegerValueField(event, KEYBOARD_EVENT_KEYCODE);
                if keycode == 53 && swallow_escape {
                    if let Some(cb) = &cb {
                        cb(NativeHotkeyEvent::Escape);
                    }
                    return ptr::null_mut();
                }
                if state.held {
                    if let Some(cb) = &cb {
                        cb(NativeHotkeyEvent::Chord);
                    }
                }
            }
            _ => {}
        }
        event
    }

    // MARK: - Accessibility Helpers, FocusReader & CommandContext

    pub(crate) unsafe fn ax_copy_attr(element: AXUIElementRef, attr: &str) -> Option<CFTypeRef> {
        let mut val: CFTypeRef = ptr::null();
        let attr_ns = nsstring(attr);
        let status = AXUIElementCopyAttributeValue(element, attr_ns as CFStringRef, &mut val);
        if status == 0 && !val.is_null() {
            Some(val)
        } else {
            None
        }
    }

    pub(crate) unsafe fn ax_string_attr(element: AXUIElementRef, attr: &str) -> Option<String> {
        let cf = ax_copy_attr(element, attr)?;
        // Check respondsToSelector:UTF8String so non-NSString CFTypeRefs don't crash.
        let responds: bool = msg1(cf as Id, sel(c"respondsToSelector:"), sel(c"UTF8String"));
        let res = if responds {
            from_nsstring(cf as Id)
        } else {
            None
        };
        CFRelease(cf);
        res
    }

    pub(crate) unsafe fn ax_bool_attr(element: AXUIElementRef, attr: &str) -> Option<bool> {
        let cf = ax_copy_attr(element, attr)?;
        let responds: bool = msg1(cf as Id, sel(c"respondsToSelector:"), sel(c"boolValue"));
        let res = if responds {
            Some(msg0::<bool>(cf as Id, sel(c"boolValue")))
        } else {
            None
        };
        CFRelease(cf);
        res
    }

    pub(crate) unsafe fn ax_int_attr(element: AXUIElementRef, attr: &str) -> Option<isize> {
        let cf = ax_copy_attr(element, attr)?;
        let responds: bool = msg1(cf as Id, sel(c"respondsToSelector:"), sel(c"integerValue"));
        let res = if responds {
            Some(msg0::<isize>(cf as Id, sel(c"integerValue")))
        } else {
            None
        };
        CFRelease(cf);
        res
    }

    pub(crate) unsafe fn ax_element_attr(
        element: AXUIElementRef,
        attr: &str,
    ) -> Option<AXUIElementRef> {
        let cf = ax_copy_attr(element, attr)?;
        if CFGetTypeID(cf) == AXUIElementGetTypeID() {
            Some(cf)
        } else {
            CFRelease(cf);
            None
        }
    }

    pub(crate) unsafe fn ax_children(element: AXUIElementRef, attr: &str) -> Vec<AXUIElementRef> {
        let Some(cf) = ax_copy_attr(element, attr) else {
            return Vec::new();
        };
        let count = CFArrayGetCount(cf as CFArrayRef);
        let mut out = Vec::with_capacity(count.max(0) as usize);
        for i in 0..count {
            let item = CFArrayGetValueAtIndex(cf as CFArrayRef, i);
            if !item.is_null() && CFGetTypeID(item) == AXUIElementGetTypeID() {
                CFRetain(item);
                out.push(item);
            }
        }
        CFRelease(cf);
        out
    }

    pub(crate) unsafe fn ax_range_attr(
        element: AXUIElementRef,
        attr: &str,
    ) -> Option<(isize, isize)> {
        let cf = ax_copy_attr(element, attr)?;
        let mut range = CFRange::default();
        // kAXValueCFRangeType = 4
        let ok = CFGetTypeID(cf) == AXValueGetTypeID()
            && AXValueGetValue(cf, 4, (&mut range as *mut CFRange).cast());
        CFRelease(cf);
        ok.then_some((range.location, range.length))
    }

    pub(crate) unsafe fn frontmost_app_info() -> Option<(i32, String, String)> {
        let ws: Id = msg0(cls(c"NSWorkspace"), sel(c"sharedWorkspace"));
        if ws.is_null() {
            return None;
        }
        let app: Id = msg0(ws, sel(c"frontmostApplication"));
        if app.is_null() {
            return None;
        }
        let pid: i32 = msg0(app, sel(c"processIdentifier"));
        let name = from_nsstring(msg0(app, sel(c"localizedName"))).unwrap_or_default();
        let bundle = from_nsstring(msg0(app, sel(c"bundleIdentifier"))).unwrap_or_default();
        Some((pid, name, bundle))
    }

    pub fn capture_focus_context() -> FocusContext {
        let _pool = AutoreleasePool::new();
        unsafe {
            let Some((pid, app_name, bundle_id)) = frontmost_app_info() else {
                return FocusContext::default();
            };
            let ax_app = AXUIElementCreateApplication(pid);
            if ax_app.is_null() {
                return FocusContext {
                    app_name,
                    bundle_id,
                    before: String::new(),
                };
            }
            AXUIElementSetMessagingTimeout(ax_app, 0.25);
            AXUIElementSetAttributeValue(
                ax_app,
                nsstring("AXManualAccessibility") as CFStringRef,
                kCFBooleanTrue,
            );
            let mut before = String::new();
            if let Some(field) = ax_element_attr(ax_app, "AXFocusedUIElement") {
                let subrole = ax_string_attr(field, "AXSubrole");
                if subrole.as_deref() != Some("AXSecureTextField") {
                    if let Some(value) = ax_string_attr(field, "AXValue") {
                        let sel = ax_range_attr(field, "AXSelectedTextRange");
                        before = FocusContext::before(&value, sel);
                    }
                }
                CFRelease(field);
            }
            CFRelease(ax_app);
            FocusContext {
                app_name,
                bundle_id,
                before,
            }
        }
    }

    pub fn read_focused_text() -> Option<(String, String)> {
        let _pool = AutoreleasePool::new();
        unsafe {
            let (pid, _, bundle_id) = frontmost_app_info()?;
            let ax_app = AXUIElementCreateApplication(pid);
            if ax_app.is_null() {
                return None;
            }
            AXUIElementSetMessagingTimeout(ax_app, 0.25);
            let mut text_out = None;
            if let Some(field) = ax_element_attr(ax_app, "AXFocusedUIElement") {
                if ax_string_attr(field, "AXSubrole").as_deref() != Some("AXSecureTextField") {
                    text_out = ax_string_attr(field, "AXValue");
                }
                CFRelease(field);
            }
            CFRelease(ax_app);
            text_out.map(|t| (bundle_id, t))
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
        let _pool = AutoreleasePool::new();
        unsafe {
            let Some((pid, app_name, bundle_id)) = frontmost_app_info() else {
                return NativeCommandContext {
                    pid: -1,
                    app_name: String::new(),
                    bundle_id: String::new(),
                    url: None,
                    menu: Vec::new(),
                };
            };
            let ax_app = AXUIElementCreateApplication(pid);
            if ax_app.is_null() {
                return NativeCommandContext {
                    pid,
                    app_name,
                    bundle_id,
                    url: None,
                    menu: Vec::new(),
                };
            }
            AXUIElementSetMessagingTimeout(ax_app, 0.25);
            let mut url = None;
            if let Some(win) = ax_element_attr(ax_app, "AXFocusedWindow") {
                if let Some(doc) = ax_string_attr(win, "AXDocument") {
                    if !doc.is_empty() {
                        url = Some(doc);
                    }
                }
                CFRelease(win);
            }
            let mut menu = Vec::new();
            if let Some(bar) = ax_element_attr(ax_app, "AXMenuBar") {
                let tops = ax_children(bar, "AXChildren");
                for (idx, top) in tops.into_iter().enumerate() {
                    if idx > 0 {
                        if let Some(title) =
                            ax_string_attr(top, "AXTitle").filter(|t| !t.trim().is_empty())
                        {
                            for sub in ax_children(top, "AXChildren") {
                                collect_menu_items(sub, std::slice::from_ref(&title), 1, &mut menu);
                                CFRelease(sub);
                            }
                        }
                    }
                    CFRelease(top);
                }
                CFRelease(bar);
            }
            CFRelease(ax_app);
            NativeCommandContext {
                pid,
                app_name,
                bundle_id,
                url,
                menu,
            }
        }
    }

    pub(crate) unsafe fn collect_menu_items(
        list: AXUIElementRef,
        path: &[String],
        depth: usize,
        out: &mut Vec<MenuItem>,
    ) {
        if ax_string_attr(list, "AXRole").as_deref() != Some("AXMenu") {
            return;
        }
        for item in ax_children(list, "AXChildren") {
            if out.len() < 1000 {
                if let Some(title) =
                    ax_string_attr(item, "AXTitle").filter(|t| !t.trim().is_empty())
                {
                    let mut next_path = path.to_vec();
                    next_path.push(title);
                    let submenus = ax_children(item, "AXChildren");
                    if submenus.is_empty() {
                        let enabled = ax_bool_attr(item, "AXEnabled").unwrap_or(false);
                        out.push(MenuItem::new(next_path, enabled));
                    } else if depth < 3 {
                        for sub in &submenus {
                            collect_menu_items(*sub, &next_path, depth + 1, out);
                        }
                    }
                    for sub in submenus {
                        CFRelease(sub);
                    }
                }
            }
            CFRelease(item);
        }
    }

    pub fn press_menu_item(pid: i32, app_name: &str, target_path: &[String]) -> Result<(), String> {
        press_menu_item_checked(pid, app_name, target_path, &|| true)
    }
    pub fn press_menu_item_checked(
        pid: i32,
        app_name: &str,
        target_path: &[String],
        allowed: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        if pid <= 0 {
            return Err("No frontmost application.".to_string());
        }
        let _pool = AutoreleasePool::new();
        let wanted: Vec<String> = target_path.iter().map(|p| Phrase::normalize(p)).collect();
        unsafe {
            let ax_app = AXUIElementCreateApplication(pid);
            if ax_app.is_null() {
                return Err(format!("Couldn't access {app_name}'s menus."));
            }
            AXUIElementSetMessagingTimeout(ax_app, 0.25);
            let mut attempted = false;
            let mut result = Err(format!(
                "{} isn't in {app_name}'s menus.",
                target_path.join(" › ")
            ));
            if let Some(bar) = ax_element_attr(ax_app, "AXMenuBar") {
                for (idx, top) in ax_children(bar, "AXChildren").into_iter().enumerate() {
                    if idx > 0 && !attempted {
                        if let Some(title) =
                            ax_string_attr(top, "AXTitle").filter(|t| !t.trim().is_empty())
                        {
                            for sub in ax_children(top, "AXChildren") {
                                if !attempted {
                                    if let Some(r) = find_and_press_menu(
                                        sub,
                                        &[Phrase::normalize(&title)],
                                        1,
                                        &wanted,
                                        target_path,
                                        allowed,
                                    ) {
                                        attempted = true;
                                        result = r;
                                    }
                                }
                                CFRelease(sub);
                            }
                        }
                    }
                    CFRelease(top);
                }
                CFRelease(bar);
            }
            CFRelease(ax_app);
            result
        }
    }

    pub(crate) unsafe fn find_and_press_menu(
        list: AXUIElementRef,
        path: &[String],
        depth: usize,
        wanted: &[String],
        display_path: &[String],
        allowed: &dyn Fn() -> bool,
    ) -> Option<Result<(), String>> {
        if ax_string_attr(list, "AXRole").as_deref() != Some("AXMenu") {
            return None;
        }
        let mut found = None;
        for item in ax_children(list, "AXChildren") {
            if found.is_none() {
                if let Some(title) =
                    ax_string_attr(item, "AXTitle").filter(|t| !t.trim().is_empty())
                {
                    let mut next = path.to_vec();
                    next.push(Phrase::normalize(&title));
                    let subs = ax_children(item, "AXChildren");
                    if subs.is_empty() && next == wanted {
                        let status = if allowed() {
                            AXUIElementPerformAction(item, nsstring("AXPress") as CFStringRef)
                        } else {
                            -1
                        };
                        found = Some(if status == 0 {
                            Ok(())
                        } else {
                            Err(format!(
                                "Couldn't choose {} ({status}).",
                                display_path.join(" › ")
                            ))
                        });
                    } else if !subs.is_empty() && depth < 3 && wanted.starts_with(&next) {
                        for sub in &subs {
                            if found.is_none() {
                                found = find_and_press_menu(
                                    *sub,
                                    &next,
                                    depth + 1,
                                    wanted,
                                    display_path,
                                    allowed,
                                );
                            }
                        }
                    }
                    for sub in subs {
                        CFRelease(sub);
                    }
                }
            }
            CFRelease(item);
        }
        found
    }

    // MARK: - KeySender & TextInserter

    pub fn key_code_for_char(ch: char) -> Option<u16> {
        unsafe {
            let source = TISCopyCurrentKeyboardLayoutInputSource();
            if source.is_null() {
                return None;
            }
            let raw = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
            if raw.is_null() {
                CFRelease(source);
                return None;
            }
            let bytes = CFDataGetBytePtr(raw as CFDataRef);
            if bytes.is_null() {
                CFRelease(source);
                return None;
            }
            let target = ch.to_lowercase().to_string();
            // Carbon cmdKey = 1 << 8 -> (cmdKey >> 8) & 0xFF = 1
            let command_state: u32 = 1;
            let kbd_type = LMGetKbdType() as u32;
            let mut found = None;
            for code in 0u16..128 {
                let mut dead_keys: u32 = 0;
                let mut length: usize = 0;
                let mut chars = [0u16; 4];
                // kUCKeyActionDisplay = 3, 1 << kUCKeyTranslateNoDeadKeysBit = 1
                let status = UCKeyTranslate(
                    bytes.cast(),
                    code,
                    3,
                    command_state,
                    kbd_type,
                    1,
                    &mut dead_keys,
                    chars.len(),
                    &mut length,
                    chars.as_mut_ptr(),
                );
                if status == 0 && length > 0 {
                    let s = String::from_utf16_lossy(&chars[..length]).to_lowercase();
                    if s == target {
                        found = Some(code);
                        break;
                    }
                }
            }
            CFRelease(source);
            found
        }
    }

    pub(crate) fn named_key_code(name: &str) -> Option<u16> {
        Some(match name {
            "home" => 115,
            "end" => 119,
            "pageup" => 116,
            "pagedown" => 121,
            "return" => 0x24,
            "tab" => 0x30,
            "space" => 0x31,
            "delete" => 0x33,
            "escape" => 0x35,
            "f1" => 0x7A,
            "f2" => 0x78,
            "f3" => 0x63,
            "f4" => 0x76,
            "f5" => 0x60,
            "f6" => 0x61,
            "f7" => 0x62,
            "f8" => 0x64,
            "f9" => 0x65,
            "f10" => 0x6D,
            "f11" => 0x67,
            "f12" => 0x6F,
            "left" => 0x7B,
            "right" => 0x7C,
            "down" => 0x7D,
            "up" => 0x7E,
            _ => return None,
        })
    }

    pub(crate) unsafe fn post_key(source: CGEventSourceRef, key: u16, down: bool, flags: u64) {
        let ev = CGEventCreateKeyboardEvent(source, key, down);
        if !ev.is_null() {
            CGEventSetFlags(ev, flags);
            // kCGHIDEventTap = 0
            CGEventPost(0, ev);
            CFRelease(ev.cast());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    pub fn send_paste_shortcut() {
        if std::env::var_os("EXACT_AGENT").is_some() {
            return;
        }
        unsafe {
            // kCGEventSourceStateHIDSystemState = 1
            let source = CGEventSourceCreate(1);
            let cmd: u16 = 0x37; // kVK_Command
            let v: u16 = key_code_for_char('v').unwrap_or(0x09); // kVK_ANSI_V
            const MASK_COMMAND: u64 = 0x0010_0000;
            post_key(source, cmd, true, MASK_COMMAND);
            post_key(source, v, true, MASK_COMMAND);
            post_key(source, v, false, MASK_COMMAND);
            post_key(source, cmd, false, 0);
            if !source.is_null() {
                CFRelease(source.cast());
            }
        }
    }

    pub fn press_keystroke(keystroke: &Keystroke) -> Result<(), String> {
        if std::env::var_os("EXACT_AGENT").is_some() {
            return Ok(());
        }
        let code = named_key_code(&keystroke.key)
            .or_else(|| keystroke.key.chars().next().and_then(key_code_for_char))
            .ok_or_else(|| format!("The key “{}” isn't on this keyboard layout.", keystroke.key))?;
        let mut flags = 0u64;
        for m in &keystroke.modifiers {
            flags |= match m {
                KeyModifier::Command => 0x0010_0000,
                KeyModifier::Shift => 0x0002_0000,
                KeyModifier::Option => 0x0008_0000,
                KeyModifier::Control => 0x0004_0000,
            };
        }
        unsafe {
            let source = CGEventSourceCreate(1);
            post_key(source, code, true, flags);
            post_key(source, code, false, flags);
            if !source.is_null() {
                CFRelease(source.cast());
            }
        }
        Ok(())
    }

    pub fn copy_to_pasteboard(text: &str) {
        if std::env::var_os("EXACT_AGENT").is_some() {
            return;
        }
        let _pool = AutoreleasePool::new();
        unsafe {
            let pb: Id = msg0(cls(c"NSPasteboard"), sel(c"generalPasteboard"));
            if pb.is_null() {
                return;
            }
            let _: isize = msg0(pb, sel(c"clearContents"));
            let _: bool = msg2(
                pb,
                sel(c"setString:forType:"),
                nsstring(text),
                nsstring("public.utf8-plain-text"),
            );
        }
    }

    /// Snapshots `NSPasteboard`, writes `text` marked `org.nspasteboard.TransientType`, posts `⌘V`,
    /// waits 300ms, and restores the user's previous pasteboard if untouched.
    pub fn insert_text_via_pasteboard(text: &str) -> bool {
        if std::env::var_os("EXACT_AGENT").is_some() {
            return true;
        }
        let _pool = AutoreleasePool::new();
        unsafe {
            let pb: Id = msg0(cls(c"NSPasteboard"), sel(c"generalPasteboard"));
            if pb.is_null() {
                return false;
            }
            let prev_str: Option<String> = from_nsstring(msg1(
                pb,
                sel(c"stringForType:"),
                nsstring("public.utf8-plain-text"),
            ));
            let _: isize = msg0(pb, sel(c"clearContents"));
            let item_alloc: Id = msg0(cls(c"NSPasteboardItem"), sel(c"alloc"));
            let item: Id = msg0(msg0(item_alloc, sel(c"init")), sel(c"autorelease"));
            let _: bool = msg2(
                item,
                sel(c"setString:forType:"),
                nsstring(text),
                nsstring("public.utf8-plain-text"),
            );
            let empty_data: Id = msg0(cls(c"NSData"), sel(c"data"));
            let _: bool = msg2(
                item,
                sel(c"setData:forType:"),
                empty_data,
                nsstring("org.nspasteboard.TransientType"),
            );
            let arr: Id = msg1(cls(c"NSArray"), sel(c"arrayWithObject:"), item);
            let _: bool = msg1(pb, sel(c"writeObjects:"), arr);
            let our_change: isize = msg0(pb, sel(c"changeCount"));

            let trusted = AXIsProcessTrusted();
            if !trusted {
                return false;
            }
            send_paste_shortcut();
            std::thread::sleep(std::time::Duration::from_millis(300));

            let current_change: isize = msg0(pb, sel(c"changeCount"));
            if current_change == our_change {
                let _: isize = msg0(pb, sel(c"clearContents"));
                if let Some(prev) = prev_str {
                    let _: bool = msg2(
                        pb,
                        sel(c"setString:forType:"),
                        nsstring(&prev),
                        nsstring("public.utf8-plain-text"),
                    );
                }
            }
            true
        }
    }
}

#[cfg(target_os = "macos")]
pub use crate::macos_audio_ui::*;
#[cfg(target_os = "macos")]
pub use imp::*;

// ============================================================================
// Non-macOS / Wasm Portable Fallbacks
// ============================================================================

#[cfg(not(target_os = "macos"))]
mod fallback {
    use super::*;

    pub struct NativeCommandContext {
        pub pid: i32,
        pub app_name: String,
        pub bundle_id: String,
        pub url: Option<String>,
        pub menu: Vec<MenuItem>,
    }

    pub fn check_permissions() -> PermissionState {
        PermissionState {
            microphone: true,
            accessibility: true,
            input_monitoring: true,
        }
    }

    pub fn request_permission(_kind: &str) {}
    pub fn fn_emoji_picker() -> Option<bool> {
        None
    }
    pub fn set_fn_emoji_picker(_show: bool) -> bool {
        false
    }

    pub fn start_hotkey_monitor(
        _hotkey: Hotkey,
        _on_event: std::sync::Arc<dyn Fn(NativeHotkeyEvent) + Send + Sync>,
    ) {
    }

    pub fn update_hotkey_monitor(_hotkey: Hotkey, _swallow_escape: bool) {}

    pub fn capture_focus_context() -> FocusContext {
        FocusContext::default()
    }

    pub fn read_focused_text() -> Option<(String, String)> {
        None
    }

    pub fn capture_command_context() -> NativeCommandContext {
        NativeCommandContext {
            pid: -1,
            app_name: String::new(),
            bundle_id: String::new(),
            url: None,
            menu: Vec::new(),
        }
    }

    pub fn press_menu_item(
        _pid: i32,
        _app_name: &str,
        _target_path: &[String],
    ) -> Result<(), String> {
        Ok(())
    }

    pub fn press_keystroke(_keystroke: &Keystroke) -> Result<(), String> {
        Ok(())
    }

    pub fn copy_to_pasteboard(_text: &str) {}

    pub fn insert_text_via_pasteboard(_text: &str) -> bool {
        true
    }

    pub fn list_audio_processes() -> Vec<AudioProcess> {
        Vec::new()
    }

    pub fn is_clamshell_closed() -> bool {
        false
    }

    pub fn speaker_markers_for_platform(platform: &MeetingPlatform) -> SpeakerMarkers {
        match platform.id.as_str() {
            "zoom" | "slack" => SpeakerMarkers::new(vec!["Talking: %@".to_string()]),
            _ => SpeakerMarkers::new(Vec::new()),
        }
    }

    pub fn running_pids_for_platform(_platform: &MeetingPlatform) -> Vec<i32> {
        Vec::new()
    }

    pub fn window_titles_for_platform(_platform: &MeetingPlatform) -> Vec<String> {
        Vec::new()
    }

    pub fn poll_call_speakers(
        _pids: &[i32],
        _is_browser: bool,
        _markers: &SpeakerMarkers,
        _auto_enable_captions: bool,
    ) -> (Vec<String>, Vec<CaptionBlock>) {
        (Vec::new(), Vec::new())
    }

    pub fn play_sound(_name: &str) {}
    pub fn reveal_in_finder(_path: &Path) {}
    pub fn open_file_or_app(_path: &Path) -> Result<(), String> {
        Ok(())
    }
    pub fn open_url_str(_url: &str) -> Result<(), String> {
        Ok(())
    }
    pub fn url_for_app_bundle_id(_bundle_id: &str) -> Option<PathBuf> {
        None
    }
    pub fn has_app_for_url_scheme(_url_str: &str) -> bool {
        false
    }
    pub fn current_app_bundle_path() -> Option<PathBuf> {
        None
    }
    pub fn installed_apps_map() -> HashMap<String, PathBuf> {
        HashMap::new()
    }
    pub fn installed_apps_with_bundle_ids() -> Vec<(String, String)> {
        Vec::new()
    }
    pub fn style_floating_panels(
        _overlay_visible: bool,
        _overlay_interactive: bool,
        _pill_visible: bool,
        _pill_dock: PillDock,
    ) {
    }
}

#[cfg(not(target_os = "macos"))]
pub use fallback::*;
