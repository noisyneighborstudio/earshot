//! Sparkle 2.x auto-updater bridge over Objective-C runtime FFI (macOS).
//!
//! 1:1 port of the original `Earshot/App/Updater.swift`:
//! - Only activates when `SUFeedURL` is configured in `Info.plist` AND the bundle is not a `.dev`
//!   variant (unless `EARSHOT_ENABLE_DEV_UPDATES=1` is set), so local dev builds never prompt to
//!   overwrite themselves with a release build.
//! - Uses Sparkle's gentle scheduled update reminders (`SPUStandardUserDriverDelegate`) so a
//!   menu-bar accessory app surfaces background updates in the tray popover instead of popping an
//!   alert behind other windows.

use std::sync::Arc;

pub type PendingUpdateCallback = Arc<dyn Fn(String) + Send + Sync>;

#[cfg(target_os = "macos")]
pub use macos_impl::{app_version, check_for_updates, is_enabled, start};

#[cfg(not(target_os = "macos"))]
pub fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[cfg(not(target_os = "macos"))]
pub fn is_enabled() -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
pub fn start(_on_pending_version: PendingUpdateCallback) {}

#[cfg(not(target_os = "macos"))]
pub fn check_for_updates() {}

#[cfg(target_os = "macos")]
mod macos_impl {
    use super::PendingUpdateCallback;
    use crate::macos_ffi::imp::{
        cls, from_nsstring, msg0, msg1, nsstring, sel, AutoreleasePool, Class, Id, Sel,
    };
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Mutex, OnceLock};

    extern "C" {
        static _dispatch_main_q: c_void;
        fn dispatch_async_f(
            queue: *const c_void,
            context: *mut c_void,
            work: unsafe extern "C" fn(*mut c_void),
        );
        fn objc_getClass(name: *const c_char) -> Class;
        fn objc_allocateClassPair(superclass: Class, name: *const c_char, extra: usize) -> Class;
        fn objc_registerClassPair(cls: Class);
        fn objc_retain(obj: Id) -> Id;
        fn objc_msgSend();
        fn class_addMethod(cls: Class, name: Sel, imp: *const c_void, types: *const c_char)
            -> bool;
        fn class_addProtocol(cls: Class, protocol: Id) -> bool;
        fn objc_getProtocol(name: *const c_char) -> Id;
    }

    static UPDATER_STARTED: AtomicBool = AtomicBool::new(false);
    static UPDATER_ENABLED: AtomicBool = AtomicBool::new(false);
    static UPDATER_CONTROLLER: AtomicUsize = AtomicUsize::new(0);
    static UPDATER_DELEGATE: AtomicUsize = AtomicUsize::new(0);
    static DELEGATE_CLS: OnceLock<usize> = OnceLock::new();
    static PENDING_CB: OnceLock<Mutex<Option<PendingUpdateCallback>>> = OnceLock::new();

    fn emit_pending_version(version: String) {
        let cb = PENDING_CB
            .get()
            .and_then(|m| m.lock().ok())
            .and_then(|g| g.clone());
        if let Some(f) = cb {
            std::thread::spawn(move || f(version));
        }
    }

    unsafe fn info_plist_string(key: &str) -> Option<String> {
        let bundle: Id = msg0(cls(c"NSBundle"), sel(c"mainBundle"));
        if bundle.is_null() {
            return None;
        }
        let val: Id = msg1(bundle, sel(c"objectForInfoDictionaryKey:"), nsstring(key));
        from_nsstring(val).filter(|s| !s.trim().is_empty())
    }

    pub fn app_version() -> String {
        if std::env::var_os("EXACT_AGENT").is_some() || cfg!(test) {
            return env!("CARGO_PKG_VERSION").to_string();
        }
        unsafe {
            let _pool = AutoreleasePool::new();
            info_plist_string("CFBundleShortVersionString")
                .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())
        }
    }

    pub fn is_enabled() -> bool {
        UPDATER_ENABLED.load(Ordering::Acquire)
    }

    unsafe fn activate_app() {
        let app: Id = msg0(cls(c"NSApplication"), sel(c"sharedApplication"));
        if app.is_null() {
            return;
        }
        let responds: bool = msg1(app, sel(c"respondsToSelector:"), sel(c"activate"));
        if responds {
            let _: () = msg0(app, sel(c"activate"));
        } else {
            let _: () = msg1(app, sel(c"activateIgnoringOtherApps:"), true);
        }
    }

    // ---- SPUStandardUserDriverDelegate callbacks ----

    unsafe extern "C" fn imp_supports_gentle(_this: Id, _cmd: Sel) -> bool {
        true
    }

    unsafe extern "C" fn imp_should_handle_scheduled(
        _this: Id,
        _cmd: Sel,
        _update: Id,
        immediate_focus: bool,
    ) -> bool {
        immediate_focus
    }

    unsafe extern "C" fn imp_will_handle_showing(
        _this: Id,
        _cmd: Sel,
        handle_showing: bool,
        update: Id,
        state: Id,
    ) {
        let _pool = AutoreleasePool::new();
        if handle_showing {
            activate_app();
        }
        let user_initiated: bool = if !state.is_null() {
            msg0(state, sel(c"userInitiated"))
        } else {
            false
        };
        // Immediate-focus updates already have Sparkle's own foreground dialog.
        if !handle_showing && !user_initiated && !update.is_null() {
            let ver_ns: Id = msg0(update, sel(c"displayVersionString"));
            if let Some(ver) = from_nsstring(ver_ns) {
                if !ver.trim().is_empty() {
                    emit_pending_version(ver);
                }
            }
        }
    }

    unsafe extern "C" fn imp_did_receive_attention(_this: Id, _cmd: Sel, _update: Id) {
        emit_pending_version(String::new());
    }

    unsafe extern "C" fn imp_will_finish_session(_this: Id, _cmd: Sel) {
        emit_pending_version(String::new());
    }

    unsafe fn delegate_class() -> Id {
        *DELEGATE_CLS.get_or_init(|| {
            let name = c"EarshotSparkleUserDriverDelegate";
            let existing = objc_getClass(name.as_ptr());
            if !existing.is_null() {
                return existing as usize;
            }
            let c = objc_allocateClassPair(cls(c"NSObject"), name.as_ptr(), 0);
            if c.is_null() {
                return 0;
            }
            let proto = objc_getProtocol(c"SPUStandardUserDriverDelegate".as_ptr());
            if !proto.is_null() {
                class_addProtocol(c, proto);
            }
            class_addMethod(
                c,
                sel(c"supportsGentleScheduledUpdateReminders"),
                imp_supports_gentle as *const c_void,
                c"B@:".as_ptr(),
            );
            class_addMethod(
                c,
                sel(c"standardUserDriverShouldHandleShowingScheduledUpdate:andInImmediateFocus:"),
                imp_should_handle_scheduled as *const c_void,
                c"B@:@B".as_ptr(),
            );
            class_addMethod(
                c,
                sel(c"standardUserDriverWillHandleShowingUpdate:forUpdate:state:"),
                imp_will_handle_showing as *const c_void,
                c"v@:B@@".as_ptr(),
            );
            class_addMethod(
                c,
                sel(c"standardUserDriverDidReceiveUserAttentionForUpdate:"),
                imp_did_receive_attention as *const c_void,
                c"v@:@".as_ptr(),
            );
            class_addMethod(
                c,
                sel(c"standardUserDriverWillFinishUpdateSession"),
                imp_will_finish_session as *const c_void,
                c"v@:".as_ptr(),
            );
            objc_registerClassPair(c);
            c as usize
        }) as Id
    }

    unsafe fn load_sparkle_framework() -> Id {
        let existing = objc_getClass(c"SPUStandardUpdaterController".as_ptr());
        if !existing.is_null() {
            return existing;
        }
        let bundle: Id = msg0(cls(c"NSBundle"), sel(c"mainBundle"));
        let mut candidates = Vec::new();
        if !bundle.is_null() {
            if let Some(fw_dir) = from_nsstring(msg0(bundle, sel(c"privateFrameworksPath"))) {
                candidates.push(format!("{fw_dir}/Sparkle.framework/Sparkle"));
            }
        }
        candidates.push("@executable_path/../Frameworks/Sparkle.framework/Sparkle".to_string());
        for path in candidates {
            if let Ok(cstr) = CString::new(path) {
                let handle = libc::dlopen(cstr.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL);
                if !handle.is_null() {
                    let c = objc_getClass(c"SPUStandardUpdaterController".as_ptr());
                    if !c.is_null() {
                        return c;
                    }
                }
            }
        }
        ptr::null_mut()
    }

    unsafe extern "C" fn init_updater_on_main(_ctx: *mut c_void) {
        let _pool = AutoreleasePool::new();
        let Some(feed) = info_plist_string("SUFeedURL") else {
            return;
        };
        if feed.trim().is_empty() {
            return;
        }
        let bundle_id = info_plist_string("CFBundleIdentifier").unwrap_or_default();
        let allow_dev = std::env::var("EARSHOT_ENABLE_DEV_UPDATES").as_deref() == Ok("1");
        if bundle_id.ends_with(".dev") && !allow_dev {
            return;
        }

        let spu_cls = load_sparkle_framework();
        if spu_cls.is_null() {
            return;
        }
        let del_cls = delegate_class();
        if del_cls.is_null() {
            return;
        }
        let del_alloc: Id = msg0(del_cls, sel(c"alloc"));
        let delegate: Id = msg0(del_alloc, sel(c"init"));
        if delegate.is_null() {
            return;
        }

        let ctrl_alloc: Id = msg0(spu_cls, sel(c"alloc"));
        let init_fn: unsafe extern "C" fn(Id, Sel, bool, Id, Id) -> Id =
            std::mem::transmute(objc_msgSend as *const ());
        let controller = init_fn(
            ctrl_alloc,
            sel(c"initWithStartingUpdater:updaterDelegate:userDriverDelegate:"),
            true,
            ptr::null_mut(),
            delegate,
        );
        if controller.is_null() {
            return;
        }
        objc_retain(delegate);
        objc_retain(controller);
        UPDATER_DELEGATE.store(delegate as usize, Ordering::Release);
        UPDATER_CONTROLLER.store(controller as usize, Ordering::Release);
        UPDATER_ENABLED.store(true, Ordering::Release);
        // Trigger UI snapshot refresh so Settings -> General shows "Check for Updates…"
        emit_pending_version(String::new());
    }

    unsafe extern "C" fn check_updates_on_main(_ctx: *mut c_void) {
        let _pool = AutoreleasePool::new();
        let controller = UPDATER_CONTROLLER.load(Ordering::Acquire) as Id;
        if controller.is_null() {
            return;
        }
        activate_app();
        let _: () = msg1(
            controller,
            sel(c"checkForUpdates:"),
            ptr::null_mut::<c_void>(),
        );
    }

    pub fn start(on_pending_version: PendingUpdateCallback) {
        if std::env::var_os("EXACT_AGENT").is_some() || cfg!(test) {
            return;
        }
        let cell = PENDING_CB.get_or_init(|| Mutex::new(None));
        if let Ok(mut g) = cell.lock() {
            *g = Some(on_pending_version);
        }
        if UPDATER_STARTED.swap(true, Ordering::SeqCst) {
            return;
        }
        unsafe {
            dispatch_async_f(
                &_dispatch_main_q as *const c_void,
                ptr::null_mut(),
                init_updater_on_main,
            );
        }
    }

    pub fn check_for_updates() {
        if std::env::var_os("EXACT_AGENT").is_some() || cfg!(test) {
            return;
        }
        if !is_enabled() {
            return;
        }
        unsafe {
            dispatch_async_f(
                &_dispatch_main_q as *const c_void,
                ptr::null_mut(),
                check_updates_on_main,
            );
        }
    }

    // Keep unused CStr import clean if needed
    #[allow(dead_code)]
    fn _cstr_marker(_: &CStr) {}
}
