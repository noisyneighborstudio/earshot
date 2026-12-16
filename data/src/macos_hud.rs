//! Zero-Swift 60fps native borderless transparent floating `NSPanel` HUDs for live macOS runs
//! (auto-disabled under `EXACT_AGENT`):
//! - `OverlayHudPanel`: 5-track spring-keyframed launch `SplashPill` ("Earshot is on"), spring
//!   pop-in/out dictation/command/hands-free capsule with 80ms smoothed `LevelMeter`, smooth width
//!   lerp, rotating white spinner, cursor-screen placement, hover tracking, and interactive toasts.
//! - `RecordingHudPanel` + `DockPreviewPanel`: Draggable 4-edge-docked recording / call-prompt
//!   pill with translucent dashed drop-zone preview ghost (`0.14s easeOut`), `0.22s easeOut` snap
//!   animation, `NSCursor.closedHand`, 250ms post-drag click suppression, and right-click dock menu.

use crate::model::PillDock;
#[cfg(target_os = "macos")]
use crate::model::Rect;
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HudOverlayState {
    pub visible: bool,
    pub is_greeting: bool,
    pub phase: String, // "idle" | "listening" | "handsFree" | "processing"
    pub is_command: bool,
    pub asking_claude: bool,
    pub partial: String,
    pub hotkey_short: String,
    pub bars: [f64; 5],
    pub notice_kind: String, // "" | "done" | "clipboard" | "error" | "question" | "update"
    pub notice_text: String,
    pub offer_phrase: String,
    pub has_edit: bool,
    pub has_learned_undo: bool,
    pub options: Vec<String>,
    pub interactive: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HudPillState {
    pub meeting_id: String,
    pub visible: bool,
    pub mode: String, // "recording" | "summarizing" | "callPrompt"
    pub is_note: bool,
    pub title: String,
    pub elapsed: String,
    pub detail: String,
    pub call_platform: String,
    pub dock: PillDock,
    pub bars: [f64; 5],
}

#[cfg(target_os = "macos")]
pub(crate) const OPEN_PILL_MEETING: &str = "open_pill_meeting";

#[cfg(target_os = "macos")]
#[derive(Clone)]
pub(crate) struct HitRegion {
    pub rect: crate::macos_ffi::imp::CGRect,
    pub op: String,
    pub arg: String,
}

#[cfg(target_os = "macos")]
impl HudPillState {
    pub(crate) fn body_hit(&self, rect: crate::macos_ffi::imp::CGRect) -> Option<HitRegion> {
        if !matches!(self.mode.as_str(), "recording" | "summarizing") || self.meeting_id.is_empty()
        {
            return None;
        }
        Some(HitRegion {
            rect,
            op: OPEN_PILL_MEETING.into(),
            arg: self.meeting_id.clone(),
        })
    }
}

pub type HudActionFn = Arc<dyn Fn(&str, &str) + Send + Sync>;

#[cfg(target_os = "macos")]
pub fn set_action_handler(handler: HudActionFn) {
    imp::set_action_handler(handler);
}

#[cfg(not(target_os = "macos"))]
pub fn set_action_handler(_handler: HudActionFn) {}

#[cfg(target_os = "macos")]
pub fn update_huds(overlay: HudOverlayState, pill: HudPillState) {
    imp::update_huds(overlay, pill);
}

#[cfg(not(target_os = "macos"))]
pub fn update_huds(_overlay: HudOverlayState, _pill: HudPillState) {}

#[cfg(target_os = "macos")]
pub fn set_tray_popover_open(open: bool) {
    imp::set_tray_popover_open(open);
}

#[cfg(not(target_os = "macos"))]
pub fn set_tray_popover_open(_open: bool) {}

#[cfg(target_os = "macos")]
pub fn refresh_settings_scrollers() {
    imp::refresh_settings_scrollers();
}

#[cfg(not(target_os = "macos"))]
pub fn refresh_settings_scrollers() {}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use crate::hud_anim::{
        smooth_bars, smooth_height, smooth_progress, smooth_width, PillPresence, SplashFrame,
    };
    use crate::macos_ffi::imp::{
        cls, msg0, msg1, msg2, nsstring, sel, AutoreleasePool, CGPoint, CGRect, CGSize, Class, Id,
        Sel,
    };
    use crate::macos_hud_draw::{
        draw_dock_preview, draw_overlay_pill, draw_recording_pill, draw_splash,
    };
    use std::ffi::{c_char, c_void, CStr};
    use std::ptr;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    #[link(name = "AppKit", kind = "framework")]
    extern "C" {}

    #[link(name = "QuartzCore", kind = "framework")]
    extern "C" {}

    const DISPATCH_TIME_NOW: u64 = 0;

    extern "C" {
        static _dispatch_main_q: c_void;
        fn dispatch_async_f(
            queue: *const c_void,
            context: *mut c_void,
            work: unsafe extern "C" fn(*mut c_void),
        );
        fn dispatch_time(when: u64, delta: i64) -> u64;
        fn dispatch_after_f(
            when: u64,
            queue: *const c_void,
            context: *mut c_void,
            work: unsafe extern "C" fn(*mut c_void),
        );
        fn objc_msgSend();
        fn objc_allocateClassPair(
            superclass: Class,
            name: *const c_char,
            extra_bytes: usize,
        ) -> Class;
        fn objc_registerClassPair(cls: Class);
        fn class_addMethod(cls: Class, name: Sel, imp: *const c_void, types: *const c_char)
            -> bool;
        fn class_getClassMethod(cls: Class, name: Sel) -> *mut c_void;
        fn method_setImplementation(method: *mut c_void, imp: *const c_void) -> *const c_void;
        fn objc_retain(obj: Id) -> Id;
        fn objc_release(obj: Id);
        fn object_getClassName(obj: Id) -> *const c_char;
        static _NSConcreteGlobalBlock: [usize; 32];
    }

    const OVERLAY_W: f64 = 560.0;
    const OVERLAY_H_COMPACT: f64 = 88.0; // Interactive notice: tight click region + shadow margin
    const OVERLAY_H_EXPANDABLE: f64 = 264.0; // Click-through dictation headroom for upward drawer
    const PILL_SHADOW_PAD: f64 = 18.0;

    fn overlay_panel_height(ov: &HudOverlayState) -> f64 {
        if ov.interactive {
            OVERLAY_H_COMPACT
        } else {
            OVERLAY_H_EXPANDABLE
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum PresencePhase {
        Hidden,
        Entering,
        Shown,
        Exiting,
    }

    struct HudRuntime {
        overlay: HudOverlayState,
        last_drawn_overlay: HudOverlayState,
        pill: HudPillState,
        last_drawn_pill: HudPillState,

        overlay_panel: usize,
        overlay_view: usize,
        overlay_panel_h: f64,
        overlay_lift: f64,
        pill_panel: usize,
        pill_view: usize,
        preview_panel: usize,
        preview_view: usize,
        preview_visible: bool,
        preview_dock: PillDock,

        overlay_hits: Vec<HitRegion>,
        pill_hits: Vec<HitRegion>,
        pressed_overlay_hit: Option<usize>,

        // 60fps animation clocks & interpolated values
        last_tick: Instant,
        splash_started: Option<Instant>,
        ov_phase: PresencePhase,
        ov_phase_at: Instant,
        ov_bars: [f64; 5],
        ov_width: f64,
        ov_target_width: f64,
        ov_height: f64,
        ov_target_height: f64,
        ov_expand: f64,
        ov_target_expand: f64,

        pill_phase: PresencePhase,
        pill_phase_at: Instant,
        pill_bars: [f64; 5],
        pulse_started: Instant,
        timer_running: bool,

        // Drag-to-dock state
        mouse_down_screen: Option<(f64, f64)>,
        drag_start_origin: Option<(f64, f64)>,
        dragging_pill: bool,
        pressed_meeting: Option<String>,
        last_drag_ended_at: Option<Instant>,

        // Manual tray popover light-dismiss monitors
        tray_global_monitor: usize,
        tray_local_monitor: usize,
        tray_key_observer: usize,
    }

    impl Default for HudRuntime {
        fn default() -> Self {
            let now = Instant::now();
            Self {
                overlay: HudOverlayState::default(),
                last_drawn_overlay: HudOverlayState::default(),
                pill: HudPillState::default(),
                last_drawn_pill: HudPillState::default(),
                overlay_panel: 0,
                overlay_view: 0,
                overlay_panel_h: OVERLAY_H_EXPANDABLE,
                overlay_lift: 0.0,
                pill_panel: 0,
                pill_view: 0,
                preview_panel: 0,
                preview_view: 0,
                preview_visible: false,
                preview_dock: PillDock::Bottom,
                overlay_hits: Vec::new(),
                pill_hits: Vec::new(),
                pressed_overlay_hit: None,
                last_tick: now,
                splash_started: None,
                ov_phase: PresencePhase::Hidden,
                ov_phase_at: now,
                ov_bars: [0.0; 5],
                ov_width: 0.0,
                ov_target_width: 0.0,
                ov_height: 44.0,
                ov_target_height: 44.0,
                ov_expand: 0.0,
                ov_target_expand: 0.0,
                pill_phase: PresencePhase::Hidden,
                pill_phase_at: now,
                pill_bars: [0.0; 5],
                pulse_started: now,
                timer_running: false,
                mouse_down_screen: None,
                drag_start_origin: None,
                dragging_pill: false,
                pressed_meeting: None,
                last_drag_ended_at: None,
                tray_global_monitor: 0,
                tray_local_monitor: 0,
                tray_key_observer: 0,
            }
        }
    }

    static HUD_STATE: OnceLock<Mutex<HudRuntime>> = OnceLock::new();
    static HUD_ACTION: OnceLock<Mutex<Option<HudActionFn>>> = OnceLock::new();
    static OVERLAY_VIEW_CLS: OnceLock<usize> = OnceLock::new();
    static PILL_VIEW_CLS: OnceLock<usize> = OnceLock::new();
    static PREVIEW_VIEW_CLS: OnceLock<usize> = OnceLock::new();
    static TICK_TARGET_CLS: OnceLock<usize> = OnceLock::new();
    static TRAY_GLOBAL_BLOCK: OnceLock<usize> = OnceLock::new();
    static TRAY_LOCAL_BLOCK: OnceLock<usize> = OnceLock::new();
    static TRAY_KEY_BLOCK: OnceLock<usize> = OnceLock::new();
    static WINDOW_HOOKS_INSTALLED: OnceLock<()> = OnceLock::new();
    static WINDOW_BECAME_KEY_BLOCK: OnceLock<usize> = OnceLock::new();
    static WINDOW_RESIGN_BLOCK: OnceLock<usize> = OnceLock::new();
    static WINDOW_CLOSE_BLOCK: OnceLock<usize> = OnceLock::new();
    static SCROLLER_STYLE_BLOCK: OnceLock<usize> = OnceLock::new();
    static SIZED_SETTINGS_WINDOWS: OnceLock<Mutex<std::collections::HashSet<usize>>> =
        OnceLock::new();

    const SETTINGS_DEFAULT_W: f64 = 540.0;
    const SETTINGS_DEFAULT_H: f64 = 560.0;
    const SETTINGS_MIN_W: f64 = 540.0;
    const SETTINGS_MIN_H: f64 = 520.0;

    const BLOCK_IS_GLOBAL: i32 = 1 << 28;

    #[repr(C)]
    struct GlobalBlockDescriptor {
        reserved: usize,
        size: usize,
    }

    #[repr(C)]
    struct GlobalVoidBlock {
        isa: *const c_void,
        flags: i32,
        reserved: i32,
        invoke: unsafe extern "C" fn(*mut c_void, Id),
        descriptor: *const GlobalBlockDescriptor,
    }

    #[repr(C)]
    struct GlobalLocalBlock {
        isa: *const c_void,
        flags: i32,
        reserved: i32,
        invoke: unsafe extern "C" fn(*mut c_void, Id) -> Id,
        descriptor: *const GlobalBlockDescriptor,
    }

    static TRAY_VOID_DESC: GlobalBlockDescriptor = GlobalBlockDescriptor {
        reserved: 0,
        size: std::mem::size_of::<GlobalVoidBlock>(),
    };

    static TRAY_LOCAL_DESC: GlobalBlockDescriptor = GlobalBlockDescriptor {
        reserved: 0,
        size: std::mem::size_of::<GlobalLocalBlock>(),
    };

    unsafe fn mouse_in_status_or_popover_window() -> bool {
        let mouse: CGPoint = msg0(cls(c"NSEvent"), sel(c"mouseLocation"));
        let app: Id = msg0(cls(c"NSApplication"), sel(c"sharedApplication"));
        let wins: Id = msg0(app, sel(c"windows"));
        if wins.is_null() {
            return false;
        }
        let count: usize = msg0(wins, sel(c"count"));
        for i in 0..count {
            let w: Id = msg1(wins, sel(c"objectAtIndex:"), i);
            if w.is_null() {
                continue;
            }
            let vis: bool = msg0(w, sel(c"isVisible"));
            if !vis {
                continue;
            }
            let cname_ptr = object_getClassName(w);
            if cname_ptr.is_null() {
                continue;
            }
            let cname = CStr::from_ptr(cname_ptr).to_string_lossy();
            if cname.contains("StatusBar") || cname.contains("Popover") {
                let fr: CGRect = msg0(w, sel(c"frame"));
                if pt_in_rect(mouse, fr) {
                    return true;
                }
            }
        }
        false
    }

    unsafe fn remove_tray_monitors_main() {
        let (gm, lm, ko) = hud_lock()
            .lock()
            .ok()
            .map(|mut g| {
                let gm = std::mem::take(&mut g.tray_global_monitor);
                let lm = std::mem::take(&mut g.tray_local_monitor);
                let ko = std::mem::take(&mut g.tray_key_observer);
                (gm, lm, ko)
            })
            .unwrap_or((0, 0, 0));
        if gm != 0 {
            let _: () = msg1(cls(c"NSEvent"), sel(c"removeMonitor:"), gm as Id);
            objc_release(gm as Id);
        }
        if lm != 0 {
            let _: () = msg1(cls(c"NSEvent"), sel(c"removeMonitor:"), lm as Id);
            objc_release(lm as Id);
        }
        if ko != 0 {
            let nc: Id = msg0(cls(c"NSNotificationCenter"), sel(c"defaultCenter"));
            if !nc.is_null() {
                let _: () = msg1(nc, sel(c"removeObserver:"), ko as Id);
            }
            objc_release(ko as Id);
        }
    }

    unsafe fn is_exact_document_window(win: Id) -> bool {
        if win.is_null() {
            return false;
        }
        let cname_ptr = object_getClassName(win);
        if !cname_ptr.is_null() {
            let cname = CStr::from_ptr(cname_ptr).to_string_lossy();
            if cname.contains("Popover")
                || cname.contains("StatusBar")
                || cname.contains("EarshotHudPanel")
                || cname.contains("SheetWindow")
                || cname.contains("RoutePanel")
                || cname.contains("MenuWindow")
                || cname.contains("Panel")
            {
                return false;
            }
        }
        let style_mask: usize = msg0(win, sel(c"styleMask"));
        let titled = (style_mask & 1) != 0;
        let closable = (style_mask & 2) != 0;
        titled && closable
    }

    unsafe fn is_exact_settings_window(win: Id) -> bool {
        if !is_exact_document_window(win) {
            return false;
        }
        // ExactMac configures only `named == "settings"` with titled + closable, NO miniaturizable
        // bit (1<<2), and tabbingMode == NSWindowTabbingModeDisallowed (2).
        let style_mask: usize = msg0(win, sel(c"styleMask"));
        let miniaturizable = (style_mask & 4) != 0;
        if miniaturizable {
            return false;
        }
        let tabbing_mode: isize = msg0(win, sel(c"tabbingMode"));
        tabbing_mode == 2
    }

    /// Keeps NN Earshot as a `.regular` macOS app whenever Main or Settings is open so windows
    /// never vanish behind other apps or disappear from Cmd+Tab/Dock when focus is lost, and
    /// returns to `.accessory` (menu-bar-only) once all document windows are closed/hidden.
    unsafe fn sync_activation_policy_now(focus_win: Id) {
        if std::env::var_os("EXACT_AGENT").is_some() {
            return;
        }
        let app: Id = msg0(cls(c"NSApplication"), sel(c"sharedApplication"));
        if app.is_null() {
            return;
        }
        let is_hidden: bool = msg0(app, sel(c"isHidden"));
        let mut any_open = is_hidden;
        let wins: Id = msg0(app, sel(c"windows"));
        if !wins.is_null() {
            let count: usize = msg0(wins, sel(c"count"));
            for i in 0..count {
                let w: Id = msg1(wins, sel(c"objectAtIndex:"), i);
                if !is_exact_document_window(w) {
                    continue;
                }
                let _: () = msg1(w, sel(c"setHidesOnDeactivate:"), false);
                let visible: bool = msg0(w, sel(c"isVisible"));
                let mini: bool = msg0(w, sel(c"isMiniaturized"));
                if visible || mini {
                    any_open = true;
                }
            }
        }
        let cur_policy: isize = msg0(app, sel(c"activationPolicy"));
        let want_policy: isize = if any_open { 0 } else { 1 }; // 0 = Regular, 1 = Accessory
        if cur_policy != want_policy {
            let _: bool = msg1(app, sel(c"setActivationPolicy:"), want_policy);
            if want_policy == 0 {
                let _: () = msg1(app, sel(c"activateIgnoringOtherApps:"), true);
                if !focus_win.is_null() {
                    let _: () = msg1(
                        focus_win,
                        sel(c"makeKeyAndOrderFront:"),
                        ptr::null_mut::<c_void>(),
                    );
                }
            }
        }
    }

    unsafe extern "C" fn sync_activation_policy_async(_ctx: *mut c_void) {
        let _pool = AutoreleasePool::new();
        sync_activation_policy_now(ptr::null_mut());
    }

    unsafe fn size_settings_window_if_needed(win: Id) {
        if !is_exact_settings_window(win) {
            return;
        }
        // Override the main window's minSize (820x540) so Settings matches Swift's compact 540x560.
        let set_min: unsafe extern "C" fn(Id, Sel, CGSize) =
            std::mem::transmute(objc_msgSend as *const ());
        set_min(
            win,
            sel(c"setContentMinSize:"),
            CGSize {
                width: SETTINGS_MIN_W,
                height: SETTINGS_MIN_H,
            },
        );
        let first_time = SIZED_SETTINGS_WINDOWS
            .get_or_init(|| Mutex::new(std::collections::HashSet::new()))
            .lock()
            .map(|mut set| set.insert(win as usize))
            .unwrap_or(false);
        if !first_time {
            return;
        }
        let cur: CGRect = msg0(win, sel(c"frame"));
        // Resize on initial open (Exact inherits the main window's 1140x720 default and may have
        // autosaved that wide frame in earlier versions), while preserving smaller user resizes.
        if cur.size.width >= 800.0 {
            let f_rect: unsafe extern "C" fn(Id, Sel, CGRect) -> CGRect =
                std::mem::transmute(objc_msgSend as *const ());
            let target_content = CGRect {
                origin: CGPoint { x: 0.0, y: 0.0 },
                size: CGSize {
                    width: SETTINGS_DEFAULT_W,
                    height: SETTINGS_DEFAULT_H,
                },
            };
            let sized = f_rect(win, sel(c"frameRectForContentRect:"), target_content);
            let screen: Id = msg0(win, sel(c"screen"));
            let vis: CGRect = if !screen.is_null() {
                msg0(screen, sel(c"visibleFrame"))
            } else {
                let r = cursor_screen_rect();
                CGRect {
                    origin: CGPoint { x: r.x, y: r.y },
                    size: CGSize {
                        width: r.width,
                        height: r.height,
                    },
                }
            };
            let x = (vis.origin.x + (vis.size.width - sized.size.width) * 0.5).round();
            let y = (vis.origin.y + (vis.size.height - sized.size.height) * 0.56).round();
            set_panel_frame_immediate(
                win,
                CGRect {
                    origin: CGPoint { x, y },
                    size: sized.size,
                },
                true,
            );
        }
    }

    unsafe extern "C" fn always_overlay_scroller_style(_self: Id, _cmd: Sel) -> isize {
        1 // NSScrollerStyleOverlay
    }

    /// Forces `+[NSScroller preferredScrollerStyle]` to return `.overlay` (1) for this process
    /// so every `NSScrollView`, `PageScrollView`, and `ChainingScrollView` created anywhere in
    /// the app only reveals scrollbars while actively scrolling (even with an external mouse).
    unsafe fn install_overlay_scroller_preference() {
        let scroller_cls = cls(c"NSScroller");
        if scroller_cls.is_null() {
            return;
        }
        let m = class_getClassMethod(scroller_cls, sel(c"preferredScrollerStyle"));
        if !m.is_null() {
            method_setImplementation(m, always_overlay_scroller_style as *const c_void);
        }
    }

    /// Forces macOS overlay scrollbars (`NSScrollerStyleOverlay = 1`) on every `NSScrollView`
    /// inside any app document window (Main and Settings) so scrollbars only appear while
    /// actively scrolling (even when an external mouse switches system style to `.legacy`).
    unsafe fn apply_overlay_scrollers_in_view(view: Id, scroll_view_cls: Class) {
        if view.is_null() {
            return;
        }
        let is_sv: bool = msg1(view, sel(c"isKindOfClass:"), scroll_view_cls as Id);
        if is_sv {
            let cur_style: isize = msg0(view, sel(c"scrollerStyle"));
            if cur_style != 1 {
                let _: () = msg1(view, sel(c"setScrollerStyle:"), 1isize);
                let _: () = msg1(view, sel(c"setAutohidesScrollers:"), true);
                let _: () = msg0(view, sel(c"tile"));
            } else {
                let _: () = msg1(view, sel(c"setAutohidesScrollers:"), true);
            }
        }
        let subviews: Id = msg0(view, sel(c"subviews"));
        if subviews.is_null() {
            return;
        }
        let count: usize = msg0(subviews, sel(c"count"));
        for i in 0..count {
            let sub: Id = msg1(subviews, sel(c"objectAtIndex:"), i);
            apply_overlay_scrollers_in_view(sub, scroll_view_cls);
        }
    }

    unsafe fn apply_overlay_scrollers_in_window(win: Id) {
        if !is_exact_document_window(win) {
            return;
        }
        let sv_cls = cls(c"NSScrollView");
        if sv_cls.is_null() {
            return;
        }
        let content: Id = msg0(win, sel(c"contentView"));
        apply_overlay_scrollers_in_view(content, sv_cls);
    }

    unsafe extern "C" fn apply_settings_overlay_scrollers_main(_ctx: *mut c_void) {
        let _pool = AutoreleasePool::new();
        let app: Id = msg0(cls(c"NSApplication"), sel(c"sharedApplication"));
        if app.is_null() {
            return;
        }
        let wins: Id = msg0(app, sel(c"windows"));
        if wins.is_null() {
            return;
        }
        let count: usize = msg0(wins, sel(c"count"));
        for i in 0..count {
            let w: Id = msg1(wins, sel(c"objectAtIndex:"), i);
            apply_overlay_scrollers_in_window(w);
        }
    }

    unsafe fn schedule_settings_overlay_scrollers() {
        dispatch_async_f(
            &raw const _dispatch_main_q,
            ptr::null_mut(),
            apply_settings_overlay_scrollers_main,
        );
        let when = dispatch_time(DISPATCH_TIME_NOW, 80_000_000);
        dispatch_after_f(
            when,
            &raw const _dispatch_main_q,
            ptr::null_mut(),
            apply_settings_overlay_scrollers_main,
        );
    }

    pub fn refresh_settings_scrollers() {
        if std::env::var_os("EXACT_AGENT").is_some() {
            return;
        }
        unsafe {
            schedule_settings_overlay_scrollers();
        }
    }

    unsafe extern "C" fn on_preferred_scroller_style_changed(_blk: *mut c_void, _notif: Id) {
        let _pool = AutoreleasePool::new();
        // Run right after PageScrollView/ChainingScrollView's own style observer finishes.
        dispatch_async_f(
            &raw const _dispatch_main_q,
            ptr::null_mut(),
            apply_settings_overlay_scrollers_main,
        );
    }

    unsafe extern "C" fn on_window_became_key(_blk: *mut c_void, notif: Id) {
        let _pool = AutoreleasePool::new();
        if notif.is_null() {
            return;
        }
        let win: Id = msg0(notif, sel(c"object"));
        if win.is_null() {
            return;
        }
        let visible: bool = msg0(win, sel(c"isVisible"));
        if visible {
            size_settings_window_if_needed(win);
            if is_exact_document_window(win) {
                apply_overlay_scrollers_in_window(win);
                schedule_settings_overlay_scrollers();
            }
        }
        if is_exact_document_window(win) {
            let _: () = msg1(win, sel(c"setHidesOnDeactivate:"), false);
            sync_activation_policy_now(if visible { win } else { ptr::null_mut() });
        }
    }

    unsafe extern "C" fn on_window_resigned(_blk: *mut c_void, notif: Id) {
        let _pool = AutoreleasePool::new();
        if notif.is_null() {
            return;
        }
        let win: Id = msg0(notif, sel(c"object"));
        if is_exact_document_window(win) {
            // Defer one main-queue turn so `orderOut` from hidesOnClose completes before checking.
            dispatch_async_f(
                &raw const _dispatch_main_q,
                ptr::null_mut(),
                sync_activation_policy_async,
            );
        }
    }

    unsafe extern "C" fn on_window_will_close(_blk: *mut c_void, notif: Id) {
        let _pool = AutoreleasePool::new();
        if notif.is_null() {
            return;
        }
        let win: Id = msg0(notif, sel(c"object"));
        if !win.is_null() {
            if let Some(m) = SIZED_SETTINGS_WINDOWS.get() {
                if let Ok(mut set) = m.lock() {
                    set.remove(&(win as usize));
                }
            }
            if is_exact_document_window(win) {
                dispatch_async_f(
                    &raw const _dispatch_main_q,
                    ptr::null_mut(),
                    sync_activation_policy_async,
                );
            }
        }
    }

    unsafe fn ensure_window_lifecycle_hooks() {
        WINDOW_HOOKS_INSTALLED.get_or_init(|| {
            install_overlay_scroller_preference();
            let nc: Id = msg0(cls(c"NSNotificationCenter"), sel(c"defaultCenter"));
            if nc.is_null() {
                return;
            }
            let kblk = *WINDOW_BECAME_KEY_BLOCK.get_or_init(|| {
                Box::into_raw(Box::new(GlobalVoidBlock {
                    isa: (&raw const _NSConcreteGlobalBlock).cast(),
                    flags: BLOCK_IS_GLOBAL,
                    reserved: 0,
                    invoke: on_window_became_key,
                    descriptor: &TRAY_VOID_DESC,
                })) as usize
            });
            let rblk = *WINDOW_RESIGN_BLOCK.get_or_init(|| {
                Box::into_raw(Box::new(GlobalVoidBlock {
                    isa: (&raw const _NSConcreteGlobalBlock).cast(),
                    flags: BLOCK_IS_GLOBAL,
                    reserved: 0,
                    invoke: on_window_resigned,
                    descriptor: &TRAY_VOID_DESC,
                })) as usize
            });
            let cblk = *WINDOW_CLOSE_BLOCK.get_or_init(|| {
                Box::into_raw(Box::new(GlobalVoidBlock {
                    isa: (&raw const _NSConcreteGlobalBlock).cast(),
                    flags: BLOCK_IS_GLOBAL,
                    reserved: 0,
                    invoke: on_window_will_close,
                    descriptor: &TRAY_VOID_DESC,
                })) as usize
            });
            let sblk = *SCROLLER_STYLE_BLOCK.get_or_init(|| {
                Box::into_raw(Box::new(GlobalVoidBlock {
                    isa: (&raw const _NSConcreteGlobalBlock).cast(),
                    flags: BLOCK_IS_GLOBAL,
                    reserved: 0,
                    invoke: on_preferred_scroller_style_changed,
                    descriptor: &TRAY_VOID_DESC,
                })) as usize
            });
            let add_obs: unsafe extern "C" fn(Id, Sel, Id, Id, Id, Id) -> Id =
                std::mem::transmute(objc_msgSend as *const ());
            for (name, blk) in [
                ("NSWindowDidBecomeKeyNotification", kblk),
                ("NSWindowDidChangeOcclusionStateNotification", kblk),
                ("NSWindowDidResignKeyNotification", rblk),
                ("NSWindowDidResignMainNotification", rblk),
                ("NSWindowWillCloseNotification", cblk),
                ("NSPreferredScrollerStyleDidChangeNotification", sblk),
            ] {
                let obs = add_obs(
                    nc,
                    sel(c"addObserverForName:object:queue:usingBlock:"),
                    nsstring(name),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    blk as Id,
                );
                if !obs.is_null() {
                    objc_retain(obs);
                }
            }
            // Catch any Settings or document window already open before HUD initialization ran.
            let app: Id = msg0(cls(c"NSApplication"), sel(c"sharedApplication"));
            let wins: Id = msg0(app, sel(c"windows"));
            if !wins.is_null() {
                let count: usize = msg0(wins, sel(c"count"));
                for i in 0..count {
                    let w: Id = msg1(wins, sel(c"objectAtIndex:"), i);
                    size_settings_window_if_needed(w);
                    apply_overlay_scrollers_in_window(w);
                }
            }
            sync_activation_policy_now(ptr::null_mut());
        });
    }

    unsafe extern "C" fn on_tray_window_became_key(_blk: *mut c_void, notif: Id) {
        let _pool = AutoreleasePool::new();
        if notif.is_null() {
            return;
        }
        let win: Id = msg0(notif, sel(c"object"));
        if win.is_null() {
            return;
        }
        let cname_ptr = object_getClassName(win);
        if !cname_ptr.is_null() {
            let cname = CStr::from_ptr(cname_ptr).to_string_lossy();
            if cname.contains("Popover")
                || cname.contains("StatusBar")
                || cname.contains("EarshotHudPanel")
            {
                return;
            }
        }
        remove_tray_monitors_main();
        emit_action("tray_dismiss", "");
    }

    unsafe extern "C" fn on_tray_global_event(_blk: *mut c_void, _ev: Id) {
        let _pool = AutoreleasePool::new();
        if !mouse_in_status_or_popover_window() {
            remove_tray_monitors_main();
            emit_action("tray_dismiss", "");
        }
    }

    unsafe extern "C" fn on_tray_local_event(_blk: *mut c_void, ev: Id) -> Id {
        let _pool = AutoreleasePool::new();
        if ev.is_null() {
            return ev;
        }
        let ev_type: u64 = msg0(ev, sel(c"type"));
        if ev_type == 10 {
            // NSEventTypeKeyDown: Escape (53) closes tray popover
            let key_code: u16 = msg0(ev, sel(c"keyCode"));
            if key_code == 53 {
                remove_tray_monitors_main();
                emit_action("tray_dismiss", "");
                return ptr::null_mut();
            }
            return ev;
        }
        if !mouse_in_status_or_popover_window() {
            remove_tray_monitors_main();
            emit_action("tray_dismiss", "");
        }
        ev
    }

    unsafe extern "C" fn apply_tray_monitor_state(ctx: *mut c_void) {
        let open = !ctx.is_null();
        let _pool = AutoreleasePool::new();
        if !open {
            remove_tray_monitors_main();
            return;
        }
        let already = hud_lock()
            .lock()
            .ok()
            .is_some_and(|g| g.tray_global_monitor != 0 || g.tray_local_monitor != 0);
        if already {
            return;
        }

        let gblk = *TRAY_GLOBAL_BLOCK.get_or_init(|| {
            Box::into_raw(Box::new(GlobalVoidBlock {
                isa: (&raw const _NSConcreteGlobalBlock).cast(),
                flags: BLOCK_IS_GLOBAL,
                reserved: 0,
                invoke: on_tray_global_event,
                descriptor: &TRAY_VOID_DESC,
            })) as usize
        });
        let lblk = *TRAY_LOCAL_BLOCK.get_or_init(|| {
            Box::into_raw(Box::new(GlobalLocalBlock {
                isa: (&raw const _NSConcreteGlobalBlock).cast(),
                flags: BLOCK_IS_GLOBAL,
                reserved: 0,
                invoke: on_tray_local_event,
                descriptor: &TRAY_LOCAL_DESC,
            })) as usize
        });

        // LeftMouseDown (1<<1) | RightMouseDown (1<<3)
        let global_mask: u64 = (1u64 << 1) | (1u64 << 3);
        // LeftMouseDown | RightMouseDown | KeyDown (1<<10)
        let local_mask: u64 = global_mask | (1u64 << 10);

        let add_mon: unsafe extern "C" fn(Id, Sel, u64, Id) -> Id =
            std::mem::transmute(objc_msgSend as *const ());
        let gm = add_mon(
            cls(c"NSEvent"),
            sel(c"addGlobalMonitorForEventsMatchingMask:handler:"),
            global_mask,
            gblk as Id,
        );
        let lm = add_mon(
            cls(c"NSEvent"),
            sel(c"addLocalMonitorForEventsMatchingMask:handler:"),
            local_mask,
            lblk as Id,
        );
        if !gm.is_null() {
            objc_retain(gm);
        }
        if !lm.is_null() {
            objc_retain(lm);
        }
        let kblk = *TRAY_KEY_BLOCK.get_or_init(|| {
            Box::into_raw(Box::new(GlobalVoidBlock {
                isa: (&raw const _NSConcreteGlobalBlock).cast(),
                flags: BLOCK_IS_GLOBAL,
                reserved: 0,
                invoke: on_tray_window_became_key,
                descriptor: &TRAY_VOID_DESC,
            })) as usize
        });

        let nc: Id = msg0(cls(c"NSNotificationCenter"), sel(c"defaultCenter"));
        let ko = if !nc.is_null() {
            let add_obs: unsafe extern "C" fn(Id, Sel, Id, Id, Id, Id) -> Id =
                std::mem::transmute(objc_msgSend as *const ());
            let obs = add_obs(
                nc,
                sel(c"addObserverForName:object:queue:usingBlock:"),
                nsstring("NSWindowDidBecomeKeyNotification"),
                ptr::null_mut(),
                ptr::null_mut(),
                kblk as Id,
            );
            if !obs.is_null() {
                objc_retain(obs);
            }
            obs
        } else {
            ptr::null_mut()
        };

        if let Ok(mut g) = hud_lock().lock() {
            g.tray_global_monitor = gm as usize;
            g.tray_local_monitor = lm as usize;
            g.tray_key_observer = ko as usize;
        }
    }

    pub fn set_tray_popover_open(open: bool) {
        if std::env::var_os("EXACT_AGENT").is_some() {
            return;
        }
        unsafe {
            dispatch_async_f(
                &_dispatch_main_q as *const c_void,
                if open {
                    ptr::dangling_mut()
                } else {
                    ptr::null_mut()
                },
                apply_tray_monitor_state,
            );
        }
    }

    fn hud_lock() -> &'static Mutex<HudRuntime> {
        HUD_STATE.get_or_init(|| Mutex::new(HudRuntime::default()))
    }

    pub fn set_action_handler(handler: HudActionFn) {
        let cell = HUD_ACTION.get_or_init(|| Mutex::new(None));
        if let Ok(mut g) = cell.lock() {
            *g = Some(handler);
        }
    }

    fn emit_action(op: &str, arg: &str) {
        let cb = HUD_ACTION
            .get()
            .and_then(|m| m.lock().ok())
            .and_then(|g| g.clone());
        if let Some(f) = cb {
            let op_s = op.to_string();
            let arg_s = arg.to_string();
            std::thread::spawn(move || f(&op_s, &arg_s));
        }
    }

    pub fn update_huds(overlay: HudOverlayState, pill: HudPillState) {
        if std::env::var_os("EXACT_AGENT").is_some() {
            return;
        }
        let boxed = Box::into_raw(Box::new((overlay, pill)));
        unsafe {
            dispatch_async_f(
                &_dispatch_main_q as *const c_void,
                boxed.cast(),
                apply_hud_update,
            );
        }
    }

    fn is_splash_state(ov: &HudOverlayState) -> bool {
        ov.visible
            && ov.is_greeting
            && (ov.phase == "idle" || ov.phase.is_empty())
            && ov.notice_kind.is_empty()
    }

    /// Returns the `visibleFrame` of the screen containing `pt`, else `NSScreen.mainScreen`.
    /// Matches `OverlayPanel.swift:40` and `RecordingPill.swift:123-125`.
    unsafe fn screen_visible_for_point(pt: CGPoint) -> Rect {
        let screens: Id = msg0(cls(c"NSScreen"), sel(c"screens"));
        if !screens.is_null() {
            let count: usize = msg0(screens, sel(c"count"));
            for i in 0..count {
                let sc: Id = msg1(screens, sel(c"objectAtIndex:"), i);
                let fr: CGRect = msg0(sc, sel(c"frame"));
                if pt.x >= fr.origin.x
                    && pt.x <= fr.origin.x + fr.size.width
                    && pt.y >= fr.origin.y
                    && pt.y <= fr.origin.y + fr.size.height
                {
                    let vis: CGRect = msg0(sc, sel(c"visibleFrame"));
                    return Rect::new(vis.origin.x, vis.origin.y, vis.size.width, vis.size.height);
                }
            }
        }
        let main: Id = msg0(cls(c"NSScreen"), sel(c"mainScreen"));
        if !main.is_null() {
            let vis: CGRect = msg0(main, sel(c"visibleFrame"));
            return Rect::new(vis.origin.x, vis.origin.y, vis.size.width, vis.size.height);
        }
        Rect::new(0.0, 0.0, 1440.0, 900.0)
    }

    unsafe fn cursor_screen_rect() -> Rect {
        let mouse: CGPoint = msg0(cls(c"NSEvent"), sel(c"mouseLocation"));
        screen_visible_for_point(mouse)
    }

    fn padded_pill_frame(dock: PillDock, vis: Rect) -> CGRect {
        let r = dock.frame(vis);
        CGRect {
            origin: CGPoint {
                x: r.x - PILL_SHADOW_PAD,
                y: r.y - PILL_SHADOW_PAD,
            },
            size: CGSize {
                width: r.width + PILL_SHADOW_PAD * 2.0,
                height: r.height + PILL_SHADOW_PAD * 2.0,
            },
        }
    }

    unsafe fn set_panel_frame_animated(panel: Id, target: CGRect, duration: f64) {
        let ctx_cls = cls(c"NSAnimationContext");
        let _: () = msg0(ctx_cls, sel(c"beginGrouping"));
        let cur: Id = msg0(ctx_cls, sel(c"currentContext"));
        let _: () = msg1(cur, sel(c"setDuration:"), duration);
        let tf: Id = msg1(
            cls(c"CAMediaTimingFunction"),
            sel(c"functionWithName:"),
            nsstring("easeOut"),
        );
        if !tf.is_null() {
            let _: () = msg1(cur, sel(c"setTimingFunction:"), tf);
        }
        let animator: Id = msg0(panel, sel(c"animator"));
        let f_set: unsafe extern "C" fn(Id, Sel, CGRect, bool) =
            std::mem::transmute(objc_msgSend as *const ());
        f_set(animator, sel(c"setFrame:display:"), target, true);
        let _: () = msg0(ctx_cls, sel(c"endGrouping"));
    }

    unsafe fn set_panel_frame_immediate(panel: Id, target: CGRect, display: bool) {
        let f_set: unsafe extern "C" fn(Id, Sel, CGRect, bool) =
            std::mem::transmute(objc_msgSend as *const ());
        f_set(panel, sel(c"setFrame:display:"), target, display);
    }

    unsafe fn create_panel(frame: CGRect, view_cls: Class, track_hover: bool) -> (usize, usize) {
        let alloc_p: Id = msg0(cls(c"NSPanel"), sel(c"alloc"));
        let init_fn: unsafe extern "C" fn(Id, Sel, CGRect, usize, usize, bool) -> Id =
            std::mem::transmute(objc_msgSend as *const ());
        // Borderless + NonactivatingPanel = 128; NSBackingStoreBuffered = 2
        let panel = init_fn(
            alloc_p,
            sel(c"initWithContentRect:styleMask:backing:defer:"),
            frame,
            128usize,
            2usize,
            false,
        );
        let clear: Id = msg0(cls(c"NSColor"), sel(c"clearColor"));
        let _: () = msg1(panel, sel(c"setOpaque:"), false);
        let _: () = msg1(panel, sel(c"setBackgroundColor:"), clear);
        // Critical: panel.hasShadow = false so WindowServer never recomputes laggy window shadows during 60fps animation.
        let _: () = msg1(panel, sel(c"setHasShadow:"), false);
        let _: () = msg1(panel, sel(c"setLevel:"), 25isize); // NSStatusWindowLevel
        let _: () = msg1(panel, sel(c"setBecomesKeyOnlyIfNeeded:"), true);
        let _: () = msg1(panel, sel(c"setHidesOnDeactivate:"), false);
        let _: () = msg1(panel, sel(c"setReleasedWhenClosed:"), false);
        // CanJoinAllSpaces (1) | Stationary (16) | FullScreenAuxiliary (256)
        let _: () = msg1(panel, sel(c"setCollectionBehavior:"), 273usize);

        let view_rect = CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: frame.size,
        };
        let alloc_v: Id = msg0(view_cls, sel(c"alloc"));
        let init_v: unsafe extern "C" fn(Id, Sel, CGRect) -> Id =
            std::mem::transmute(objc_msgSend as *const ());
        let view = init_v(alloc_v, sel(c"initWithFrame:"), view_rect);
        let _: () = msg1(view, sel(c"setWantsLayer:"), true);
        // NSViewWidthSizable (2) | NSViewHeightSizable (16)
        let _: () = msg1(view, sel(c"setAutoresizingMask:"), 18usize);
        if track_hover {
            // NSTrackingMouseEnteredAndExited (1) | NSTrackingActiveAlways (128) | NSTrackingInVisibleRect (512)
            let alloc_ta: Id = msg0(cls(c"NSTrackingArea"), sel(c"alloc"));
            let init_ta: unsafe extern "C" fn(Id, Sel, CGRect, usize, Id, Id) -> Id =
                std::mem::transmute(objc_msgSend as *const ());
            let ta = init_ta(
                alloc_ta,
                sel(c"initWithRect:options:owner:userInfo:"),
                view_rect,
                1 | 128 | 512,
                view,
                ptr::null_mut(),
            );
            if !ta.is_null() {
                let _: () = msg1(view, sel(c"addTrackingArea:"), ta);
            }
        }
        let _: () = msg1(panel, sel(c"setContentView:"), view);
        objc_retain(panel);
        objc_retain(view);
        (panel as usize, view as usize)
    }

    unsafe extern "C" fn is_flipped(_self: Id, _cmd: Sel) -> bool {
        true
    }

    unsafe extern "C" fn accepts_first_mouse(_self: Id, _cmd: Sel, _event: Id) -> bool {
        true
    }

    unsafe extern "C" fn overlay_mouse_entered(_self: Id, _cmd: Sel, _event: Id) {
        emit_action("overlay_hover", "true");
    }

    unsafe extern "C" fn overlay_mouse_exited(_self: Id, _cmd: Sel, _event: Id) {
        emit_action("overlay_hover", "false");
    }

    unsafe extern "C" fn draw_overlay_view(this: Id, _cmd: Sel, _dirty: CGRect) {
        let _pool = AutoreleasePool::new();
        let bounds: CGRect = msg0(this, sel(c"bounds"));
        let (
            ov,
            splash_t,
            bars,
            presence,
            cur_w,
            cur_h,
            cur_expand,
            drawer_open,
            spinner_t,
            pressed_idx,
        ) = {
            let Ok(g) = hud_lock().lock() else { return };
            let use_ov = if g.overlay.visible {
                g.overlay.clone()
            } else {
                g.last_drawn_overlay.clone()
            };
            let pres = match g.ov_phase {
                PresencePhase::Hidden => return,
                PresencePhase::Entering => {
                    PillPresence::entering(g.ov_phase_at.elapsed().as_secs_f64())
                }
                PresencePhase::Shown => PillPresence::resting(),
                PresencePhase::Exiting => {
                    PillPresence::exiting(g.ov_phase_at.elapsed().as_secs_f64())
                }
            };
            (
                use_ov,
                g.splash_started.map(|s| s.elapsed().as_secs_f64()),
                g.ov_bars,
                pres,
                g.ov_width,
                g.ov_height,
                g.ov_expand,
                g.ov_target_expand == 1.0,
                g.pulse_started.elapsed().as_secs_f64(),
                g.pressed_overlay_hit,
            )
        };

        if is_splash_state(&ov) {
            draw_splash(bounds, splash_t.unwrap_or(0.0));
            if let Ok(mut g) = hud_lock().lock() {
                g.overlay_hits.clear();
            }
            return;
        }

        let layout = draw_overlay_pill(
            bounds,
            &ov,
            &bars,
            presence,
            cur_w,
            cur_h,
            cur_expand,
            drawer_open,
            spinner_t,
            pressed_idx,
        );
        if let Ok(mut g) = hud_lock().lock() {
            g.ov_target_width = layout.target_w;
            if g.ov_width <= 1.0 {
                g.ov_width = layout.target_w;
            }
            g.ov_target_height = layout.target_h;
            if g.ov_height <= 1.0 {
                g.ov_height = layout.target_h;
            }
            g.ov_target_expand = layout.target_expand;
            g.overlay_hits = layout.hits;
        }
    }

    unsafe extern "C" fn draw_pill_view(this: Id, _cmd: Sel, _dirty: CGRect) {
        let _pool = AutoreleasePool::new();
        let bounds: CGRect = msg0(this, sel(c"bounds"));
        let (pill, bars, presence, pulse_t) = {
            let Ok(g) = hud_lock().lock() else { return };
            let use_pill = if g.pill.visible {
                g.pill.clone()
            } else {
                g.last_drawn_pill.clone()
            };
            let pres = match g.pill_phase {
                PresencePhase::Hidden => return,
                PresencePhase::Entering => {
                    PillPresence::entering(g.pill_phase_at.elapsed().as_secs_f64())
                }
                PresencePhase::Shown => PillPresence::resting(),
                PresencePhase::Exiting => {
                    PillPresence::exiting(g.pill_phase_at.elapsed().as_secs_f64())
                }
            };
            (
                use_pill,
                g.pill_bars,
                pres,
                g.pulse_started.elapsed().as_secs_f64(),
            )
        };
        let hits = draw_recording_pill(bounds, &pill, &bars, presence, pulse_t);
        if let Ok(mut g) = hud_lock().lock() {
            g.pill_hits = hits;
        }
    }

    unsafe extern "C" fn draw_preview_view(this: Id, _cmd: Sel, _dirty: CGRect) {
        let _pool = AutoreleasePool::new();
        let bounds: CGRect = msg0(this, sel(c"bounds"));
        let dock = hud_lock()
            .lock()
            .ok()
            .map(|g| g.preview_dock)
            .unwrap_or(PillDock::Bottom);
        draw_dock_preview(bounds, dock);
    }

    fn pt_in_rect(p: CGPoint, r: CGRect) -> bool {
        p.x >= r.origin.x
            && p.x <= r.origin.x + r.size.width
            && p.y >= r.origin.y
            && p.y <= r.origin.y + r.size.height
    }

    unsafe fn event_local_point(view: Id, event: Id) -> CGPoint {
        let win_pt: CGPoint = msg0(event, sel(c"locationInWindow"));
        let f: unsafe extern "C" fn(Id, Sel, CGPoint, Id) -> CGPoint =
            std::mem::transmute(objc_msgSend as *const ());
        f(
            view,
            sel(c"convertPoint:fromView:"),
            win_pt,
            ptr::null_mut(),
        )
    }

    unsafe extern "C" fn overlay_mouse_down(this: Id, _cmd: Sel, event: Id) {
        let pt = event_local_point(this, event);
        if let Ok(mut g) = hud_lock().lock() {
            g.pressed_overlay_hit = g.overlay_hits.iter().position(|h| pt_in_rect(pt, h.rect));
        }
        let _: () = msg1(this, sel(c"setNeedsDisplay:"), true);
    }

    unsafe extern "C" fn overlay_mouse_up(this: Id, _cmd: Sel, event: Id) {
        let pt = event_local_point(this, event);
        let fire = if let Ok(mut g) = hud_lock().lock() {
            let prev = g.pressed_overlay_hit.take();
            prev.and_then(|idx| g.overlay_hits.get(idx))
                .filter(|h| pt_in_rect(pt, h.rect))
                .cloned()
        } else {
            None
        };
        let _: () = msg1(this, sel(c"setNeedsDisplay:"), true);
        if let Some(h) = fire {
            emit_action(&h.op, &h.arg);
        }
    }

    unsafe fn show_dock_preview(dock: PillDock, vis: Rect, owner_panel: Id) {
        let (_, _, prev_cls, _) = ensure_classes();
        let target = padded_pill_frame(dock, vis);
        let (p_panel, p_view, was_vis, changed) = {
            let Ok(mut g) = hud_lock().lock() else { return };
            if g.preview_panel == 0 {
                let (p, v) = create_panel(target, prev_cls, false);
                let _: () = msg1(p as Id, sel(c"setIgnoresMouseEvents:"), true);
                g.preview_panel = p;
                g.preview_view = v;
            }
            let was = g.preview_visible;
            let ch = g.preview_dock != dock;
            g.preview_dock = dock;
            g.preview_visible = true;
            (g.preview_panel, g.preview_view, was, ch)
        };
        let p = p_panel as Id;
        let owner_num: isize = msg0(owner_panel, sel(c"windowNumber"));
        if !was_vis {
            set_panel_frame_immediate(p, target, true);
            // NSWindowBelow = -1
            let order: unsafe extern "C" fn(Id, Sel, isize, isize) =
                std::mem::transmute(objc_msgSend as *const ());
            order(p, sel(c"orderWindow:relativeTo:"), -1isize, owner_num);
        } else if changed {
            set_panel_frame_animated(p, target, 0.14);
        }
        let _: () = msg1(p_view as Id, sel(c"setNeedsDisplay:"), true);
    }

    unsafe fn hide_dock_preview() {
        let p_panel = hud_lock()
            .lock()
            .ok()
            .map(|mut g| {
                g.preview_visible = false;
                g.preview_panel
            })
            .unwrap_or(0);
        if p_panel != 0 {
            let _: () = msg1(p_panel as Id, sel(c"orderOut:"), ptr::null_mut() as Id);
        }
    }

    impl HudRuntime {
        fn pill_hit(&self, pt: CGPoint) -> Option<&HitRegion> {
            self.pill_hits.iter().find(|h| pt_in_rect(pt, h.rect))
        }

        // Button actions fire on press. A body press can still turn into a
        // dock drag, so defer navigation until the matching mouse-up.
        fn begin_pill_press(&mut self, pt: CGPoint) -> Option<HitRegion> {
            self.pressed_meeting = None;
            let hit = self.pill_hit(pt)?.clone();
            if self
                .last_drag_ended_at
                .is_some_and(|t| t.elapsed() < Duration::from_millis(250))
            {
                return None;
            }
            if hit.op == OPEN_PILL_MEETING {
                self.pressed_meeting = Some(hit.arg);
                None
            } else {
                Some(hit)
            }
        }

        fn end_pill_press(&mut self, pt: CGPoint) -> (bool, Option<String>) {
            let dragged = std::mem::take(&mut self.dragging_pill);
            self.mouse_down_screen = None;
            self.drag_start_origin = None;
            let pressed = self.pressed_meeting.take();
            if dragged {
                self.last_drag_ended_at = Some(Instant::now());
                return (true, None);
            }
            let meeting = pressed.filter(|id| {
                self.pill.visible
                    && self.pill.meeting_id == *id
                    && self
                        .pill_hit(pt)
                        .is_some_and(|h| h.op == OPEN_PILL_MEETING && h.arg == *id)
            });
            (false, meeting)
        }
    }

    unsafe extern "C" fn pill_mouse_down(this: Id, _cmd: Sel, event: Id) {
        let pt = event_local_point(this, event);
        let hit = hud_lock()
            .lock()
            .ok()
            .and_then(|mut g| g.begin_pill_press(pt));
        if let Some(h) = hit {
            emit_action(&h.op, &h.arg);
            return;
        }
        let win: Id = msg0(this, sel(c"window"));
        if win.is_null() {
            return;
        }
        let mouse: CGPoint = msg0(cls(c"NSEvent"), sel(c"mouseLocation"));
        let frame: CGRect = msg0(win, sel(c"frame"));
        if let Ok(mut g) = hud_lock().lock() {
            g.mouse_down_screen = Some((mouse.x, mouse.y));
            g.drag_start_origin = Some((frame.origin.x, frame.origin.y));
            g.dragging_pill = false;
        }
    }

    unsafe extern "C" fn pill_mouse_dragged(this: Id, _cmd: Sel, _event: Id) {
        let mouse: CGPoint = msg0(cls(c"NSEvent"), sel(c"mouseLocation"));
        let (start_m, start_o, began_now) = {
            let Ok(mut g) = hud_lock().lock() else { return };
            let (Some(sm), Some(so)) = (g.mouse_down_screen, g.drag_start_origin) else {
                return;
            };
            let dist = ((mouse.x - sm.0).powi(2) + (mouse.y - sm.1).powi(2)).sqrt();
            if !g.dragging_pill {
                if dist < 6.0 {
                    return;
                }
                g.dragging_pill = true;
                (sm, so, true)
            } else {
                (sm, so, false)
            }
        };
        if began_now {
            let closed: Id = msg0(cls(c"NSCursor"), sel(c"closedHandCursor"));
            if !closed.is_null() {
                let _: () = msg0(closed, sel(c"push"));
            }
        }
        let win: Id = msg0(this, sel(c"window"));
        if win.is_null() {
            return;
        }
        let origin = CGPoint {
            x: start_o.0 + (mouse.x - start_m.0),
            y: start_o.1 + (mouse.y - start_m.1),
        };
        let f_orig: unsafe extern "C" fn(Id, Sel, CGPoint) =
            std::mem::transmute(objc_msgSend as *const ());
        f_orig(win, sel(c"setFrameOrigin:"), origin);

        let vis = screen_visible_for_point(mouse);
        let dock = PillDock::nearest((mouse.x, mouse.y), vis);
        show_dock_preview(dock, vis, win);
    }

    unsafe extern "C" fn pill_mouse_up(this: Id, _cmd: Sel, event: Id) {
        let pt = event_local_point(this, event);
        let (was_dragging, meeting) = hud_lock()
            .lock()
            .ok()
            .map(|mut g| g.end_pill_press(pt))
            .unwrap_or_default();
        if let Some(id) = meeting {
            emit_action(OPEN_PILL_MEETING, &id);
        }
        if !was_dragging {
            return;
        }
        let _: () = msg0(cls(c"NSCursor"), sel(c"pop"));
        hide_dock_preview();

        let win: Id = msg0(this, sel(c"window"));
        if win.is_null() {
            return;
        }
        let mouse: CGPoint = msg0(cls(c"NSEvent"), sel(c"mouseLocation"));
        let vis = screen_visible_for_point(mouse);
        let target_dock = PillDock::nearest((mouse.x, mouse.y), vis);
        let target_frame = padded_pill_frame(target_dock, vis);
        if let Ok(mut g) = hud_lock().lock() {
            g.pill.dock = target_dock;
            g.last_drawn_pill.dock = target_dock;
        }
        set_panel_frame_animated(win, target_frame, 0.22);
        let _: () = msg1(this, sel(c"setNeedsDisplay:"), true);
        emit_action("set_pill_dock", target_dock.as_str());
    }

    unsafe extern "C" fn pill_right_mouse_down(this: Id, _cmd: Sel, event: Id) {
        let _pool = AutoreleasePool::new();
        let (_, _, _, tick_cls) = ensure_classes();
        let current_dock = hud_lock()
            .lock()
            .ok()
            .map(|g| g.pill.dock)
            .unwrap_or(PillDock::Bottom);
        let menu: Id = msg1(
            msg0(cls(c"NSMenu"), sel(c"alloc")),
            sel(c"initWithTitle:"),
            nsstring("Dock Edge"),
        );
        let target: Id = msg0(msg0(tick_cls, sel(c"alloc")), sel(c"init"));
        let edges = [
            (PillDock::Top, "Dock Top", 0isize),
            (PillDock::Bottom, "Dock Bottom", 1isize),
            (PillDock::Left, "Dock Left", 2isize),
            (PillDock::Right, "Dock Right", 3isize),
        ];
        let init_item: unsafe extern "C" fn(Id, Sel, Id, Sel, Id) -> Id =
            std::mem::transmute(objc_msgSend as *const ());
        for (edge, title, tag) in edges {
            let item = init_item(
                msg0(cls(c"NSMenuItem"), sel(c"alloc")),
                sel(c"initWithTitle:action:keyEquivalent:"),
                nsstring(title),
                sel(c"chooseDock:"),
                nsstring(""),
            );
            let _: () = msg1(item, sel(c"setTarget:"), target);
            let _: () = msg1(item, sel(c"setTag:"), tag);
            let _: () = msg1(
                item,
                sel(c"setState:"),
                if edge == current_dock { 1isize } else { 0isize },
            );
            let _: () = msg1(menu, sel(c"addItem:"), item);
        }
        let pop: unsafe extern "C" fn(Id, Sel, Id, Id, Id) =
            std::mem::transmute(objc_msgSend as *const ());
        pop(
            cls(c"NSMenu"),
            sel(c"popUpContextMenu:withEvent:forView:"),
            menu,
            event,
            this,
        );
    }

    unsafe extern "C" fn choose_dock_menu(_this: Id, _cmd: Sel, sender: Id) {
        let tag: isize = msg0(sender, sel(c"tag"));
        let dock = match tag {
            0 => PillDock::Top,
            2 => PillDock::Left,
            3 => PillDock::Right,
            _ => PillDock::Bottom,
        };
        let (panel, view) = hud_lock()
            .lock()
            .ok()
            .map(|mut g| {
                g.pill.dock = dock;
                g.last_drawn_pill.dock = dock;
                (g.pill_panel, g.pill_view)
            })
            .unwrap_or((0, 0));
        if panel != 0 {
            let vis = cursor_screen_rect();
            set_panel_frame_animated(panel as Id, padded_pill_frame(dock, vis), 0.22);
            let _: () = msg1(view as Id, sel(c"setNeedsDisplay:"), true);
        }
        emit_action("set_pill_dock", dock.as_str());
    }

    /// 60fps animation heartbeat running in `NSRunLoopCommonModes`.
    unsafe extern "C" fn tick_hud(_this: Id, _cmd: Sel, timer: Id) {
        let _pool = AutoreleasePool::new();
        let now = Instant::now();
        let (
            redraw_ov,
            ov_view,
            hide_ov_panel,
            redraw_pill,
            pill_view,
            hide_pill_panel,
            finish_splash,
            keep_ticking,
        ) = {
            let Ok(mut g) = hud_lock().lock() else { return };
            let dt = now
                .duration_since(g.last_tick)
                .as_secs_f64()
                .clamp(0.001, 0.05);
            g.last_tick = now;

            // Advance 80ms smoothed LevelMeter bars, pill width lerp, and sliding drawer height/expand
            let ov_target_bars = if g.overlay.visible {
                g.overlay.bars
            } else {
                [0.0; 5]
            };
            smooth_bars(&mut g.ov_bars, &ov_target_bars, dt);
            if g.ov_target_width > 1.0 {
                g.ov_width = smooth_width(g.ov_width, g.ov_target_width, dt);
            }
            if g.ov_target_height > 1.0 {
                g.ov_height = smooth_height(g.ov_height, g.ov_target_height, dt);
            }
            g.ov_expand = smooth_progress(g.ov_expand, g.ov_target_expand, dt);

            let pill_target_bars = if g.pill.visible {
                g.pill.bars
            } else {
                [0.0; 5]
            };
            smooth_bars(&mut g.pill_bars, &pill_target_bars, dt);

            // Advance overlay entrance/exit phases
            let mut hide_ov = 0usize;
            if g.ov_phase == PresencePhase::Entering
                && g.ov_phase_at.elapsed().as_secs_f64() >= PillPresence::ENTER_SECS
            {
                g.ov_phase = PresencePhase::Shown;
            } else if g.ov_phase == PresencePhase::Exiting
                && g.ov_phase_at.elapsed().as_secs_f64() >= PillPresence::EXIT_SECS
            {
                g.ov_phase = PresencePhase::Hidden;
                hide_ov = g.overlay_panel;
            }

            // Advance recording pill entrance/exit phases
            let mut hide_pill = 0usize;
            if g.pill_phase == PresencePhase::Entering
                && g.pill_phase_at.elapsed().as_secs_f64() >= PillPresence::ENTER_SECS
            {
                g.pill_phase = PresencePhase::Shown;
            } else if g.pill_phase == PresencePhase::Exiting
                && g.pill_phase_at.elapsed().as_secs_f64() >= PillPresence::EXIT_SECS
            {
                g.pill_phase = PresencePhase::Hidden;
                hide_pill = g.pill_panel;
            }

            let splash_active = is_splash_state(&g.overlay);
            let finish_splash = splash_active
                && g.splash_started
                    .map(|s| s.elapsed().as_secs_f64() >= SplashFrame::DURATION_SECS)
                    .unwrap_or(false);

            let ov_animating = g.ov_phase != PresencePhase::Hidden
                && (splash_active
                    || g.ov_phase == PresencePhase::Entering
                    || g.ov_phase == PresencePhase::Exiting
                    || g.overlay.phase == "listening"
                    || g.overlay.phase == "handsFree"
                    || g.overlay.phase == "processing"
                    || (g.ov_width - g.ov_target_width).abs() > 0.5
                    || (g.ov_height - g.ov_target_height).abs() > 0.35
                    || (g.ov_expand - g.ov_target_expand).abs() > 0.005);
            let pill_animating = g.pill_phase != PresencePhase::Hidden
                && (g.pill_phase == PresencePhase::Entering
                    || g.pill_phase == PresencePhase::Exiting
                    || g.pill.mode == "recording"
                    || g.pill.mode == "summarizing");

            let keep = (ov_animating && !finish_splash) || pill_animating;
            if !keep {
                g.timer_running = false;
            }
            (
                ov_animating,
                g.overlay_view,
                hide_ov,
                pill_animating,
                g.pill_view,
                hide_pill,
                finish_splash,
                keep,
            )
        };

        if redraw_ov && ov_view != 0 {
            let _: () = msg1(ov_view as Id, sel(c"setNeedsDisplay:"), true);
        }
        if hide_ov_panel != 0 {
            let _: () = msg1(
                hide_ov_panel as Id,
                sel(c"orderOut:"),
                ptr::null_mut() as Id,
            );
        }
        if redraw_pill && pill_view != 0 {
            let _: () = msg1(pill_view as Id, sel(c"setNeedsDisplay:"), true);
        }
        if hide_pill_panel != 0 {
            let _: () = msg1(
                hide_pill_panel as Id,
                sel(c"orderOut:"),
                ptr::null_mut() as Id,
            );
        }
        if finish_splash {
            emit_action("splash_done", "");
        }
        if !keep_ticking && !timer.is_null() {
            let _: () = msg0(timer, sel(c"invalidate"));
        }
    }

    unsafe fn ensure_classes() -> (Class, Class, Class, Class) {
        let ov_cls = *OVERLAY_VIEW_CLS.get_or_init(|| {
            let c = objc_allocateClassPair(cls(c"NSView"), c"EarshotOverlayHudView".as_ptr(), 0);
            class_addMethod(
                c,
                sel(c"isFlipped"),
                is_flipped as *const c_void,
                c"B@:".as_ptr(),
            );
            class_addMethod(
                c,
                sel(c"acceptsFirstMouse:"),
                accepts_first_mouse as *const c_void,
                c"B@:@".as_ptr(),
            );
            class_addMethod(
                c,
                sel(c"drawRect:"),
                draw_overlay_view as *const c_void,
                c"v@:{CGRect={CGPoint=dd}{CGSize=dd}}".as_ptr(),
            );
            class_addMethod(
                c,
                sel(c"mouseDown:"),
                overlay_mouse_down as *const c_void,
                c"v@:@".as_ptr(),
            );
            class_addMethod(
                c,
                sel(c"mouseUp:"),
                overlay_mouse_up as *const c_void,
                c"v@:@".as_ptr(),
            );
            class_addMethod(
                c,
                sel(c"mouseEntered:"),
                overlay_mouse_entered as *const c_void,
                c"v@:@".as_ptr(),
            );
            class_addMethod(
                c,
                sel(c"mouseExited:"),
                overlay_mouse_exited as *const c_void,
                c"v@:@".as_ptr(),
            );
            objc_registerClassPair(c);
            c as usize
        }) as Class;

        let pill_cls = *PILL_VIEW_CLS.get_or_init(|| {
            let c = objc_allocateClassPair(cls(c"NSView"), c"EarshotPillHudView".as_ptr(), 0);
            class_addMethod(
                c,
                sel(c"isFlipped"),
                is_flipped as *const c_void,
                c"B@:".as_ptr(),
            );
            class_addMethod(
                c,
                sel(c"acceptsFirstMouse:"),
                accepts_first_mouse as *const c_void,
                c"B@:@".as_ptr(),
            );
            class_addMethod(
                c,
                sel(c"drawRect:"),
                draw_pill_view as *const c_void,
                c"v@:{CGRect={CGPoint=dd}{CGSize=dd}}".as_ptr(),
            );
            class_addMethod(
                c,
                sel(c"mouseDown:"),
                pill_mouse_down as *const c_void,
                c"v@:@".as_ptr(),
            );
            class_addMethod(
                c,
                sel(c"mouseDragged:"),
                pill_mouse_dragged as *const c_void,
                c"v@:@".as_ptr(),
            );
            class_addMethod(
                c,
                sel(c"mouseUp:"),
                pill_mouse_up as *const c_void,
                c"v@:@".as_ptr(),
            );
            class_addMethod(
                c,
                sel(c"rightMouseDown:"),
                pill_right_mouse_down as *const c_void,
                c"v@:@".as_ptr(),
            );
            objc_registerClassPair(c);
            c as usize
        }) as Class;

        let prev_cls = *PREVIEW_VIEW_CLS.get_or_init(|| {
            let c = objc_allocateClassPair(cls(c"NSView"), c"EarshotDockPreviewView".as_ptr(), 0);
            class_addMethod(
                c,
                sel(c"isFlipped"),
                is_flipped as *const c_void,
                c"B@:".as_ptr(),
            );
            class_addMethod(
                c,
                sel(c"drawRect:"),
                draw_preview_view as *const c_void,
                c"v@:{CGRect={CGPoint=dd}{CGSize=dd}}".as_ptr(),
            );
            objc_registerClassPair(c);
            c as usize
        }) as Class;

        let tick_cls = *TICK_TARGET_CLS.get_or_init(|| {
            let c = objc_allocateClassPair(cls(c"NSObject"), c"EarshotHudTimerTarget".as_ptr(), 0);
            class_addMethod(
                c,
                sel(c"tick:"),
                tick_hud as *const c_void,
                c"v@:@".as_ptr(),
            );
            class_addMethod(
                c,
                sel(c"chooseDock:"),
                choose_dock_menu as *const c_void,
                c"v@:@".as_ptr(),
            );
            objc_registerClassPair(c);
            c as usize
        }) as Class;

        (ov_cls, pill_cls, prev_cls, tick_cls)
    }

    unsafe extern "C" fn apply_hud_update(ctx: *mut c_void) {
        let (ov, pill) = *Box::from_raw(ctx as *mut (HudOverlayState, HudPillState));
        let _pool = AutoreleasePool::new();
        ensure_window_lifecycle_hooks();
        let (ov_cls, pill_cls, _, tick_cls) = ensure_classes();
        let vis = cursor_screen_rect();
        let now = Instant::now();

        let (
            ov_panel,
            ov_view,
            ov_order_front,
            ov_reframe,
            ov_desired_h,
            ov_order_out_now,
            pill_panel,
            pill_view,
            pill_order_front,
            pill_order_out_now,
            pill_dock_changed,
            need_timer,
            dragging,
        ) = {
            let Ok(mut g) = hud_lock().lock() else { return };
            let was_ov_vis = g.overlay.visible;
            let was_splash = is_splash_state(&g.overlay);
            let now_splash = is_splash_state(&ov);

            if now_splash && !was_splash {
                g.splash_started = Some(now);
            } else if !now_splash {
                g.splash_started = None;
            }

            let mut ov_front = false;
            let mut ov_out_now = false;
            if ov.visible {
                g.last_drawn_overlay = ov.clone();
                if !was_ov_vis
                    || g.ov_phase == PresencePhase::Hidden
                    || g.ov_phase == PresencePhase::Exiting
                {
                    g.ov_phase = if now_splash {
                        PresencePhase::Shown
                    } else {
                        PresencePhase::Entering
                    };
                    g.ov_phase_at = now;
                    g.ov_width = 0.0;
                    g.ov_target_width = 0.0;
                    g.ov_height = 44.0;
                    g.ov_target_height = 44.0;
                    g.ov_expand = 0.0;
                    g.ov_target_expand = 0.0;
                    ov_front = true;
                }
            } else if was_ov_vis {
                if was_splash {
                    // SplashPill already faded to opacity=0 over its 2.4s curve
                    g.ov_phase = PresencePhase::Hidden;
                    ov_out_now = true;
                } else {
                    // Smooth animated exit for dictation / notice pill!
                    g.ov_phase = PresencePhase::Exiting;
                    g.ov_phase_at = now;
                }
            }

            let was_pill_vis = g.pill.visible;
            let dock_changed =
                was_pill_vis && pill.visible && g.pill.dock != pill.dock && !g.dragging_pill;
            let mut pill_front = false;
            let mut pill_out_now = false;
            if pill.visible {
                g.last_drawn_pill = pill.clone();
                if !was_pill_vis
                    || g.pill_phase == PresencePhase::Hidden
                    || g.pill_phase == PresencePhase::Exiting
                {
                    g.pill_phase = PresencePhase::Entering;
                    g.pill_phase_at = now;
                    g.pulse_started = now;
                    pill_front = true;
                }
            } else if was_pill_vis {
                g.pill_phase = PresencePhase::Exiting;
                g.pill_phase_at = now;
                if g.dragging_pill {
                    g.dragging_pill = false;
                    pill_out_now = true;
                    g.pill_phase = PresencePhase::Hidden;
                }
            }

            g.overlay = ov.clone();
            g.pill = pill.clone();

            let lift = if pill.visible && pill.dock == PillDock::Bottom {
                64.0
            } else {
                0.0
            };
            let desired_h = overlay_panel_height(&ov);
            let mut reframe = ov_front
                || (g.overlay_panel_h - desired_h).abs() > 0.5
                || (g.overlay_lift - lift).abs() > 0.5;
            if ov.visible {
                g.overlay_panel_h = desired_h;
                g.overlay_lift = lift;
            }

            if ov.visible && g.overlay_panel == 0 {
                let r = CGRect {
                    origin: CGPoint {
                        x: vis.mid_x() - OVERLAY_W * 0.5,
                        y: vis.min_y() + 32.0 + lift,
                    },
                    size: CGSize {
                        width: OVERLAY_W,
                        height: desired_h,
                    },
                };
                let (p, v) = create_panel(r, ov_cls, true);
                g.overlay_panel = p;
                g.overlay_view = v;
                ov_front = true;
                reframe = true;
            }
            if pill.visible && g.pill_panel == 0 {
                let r = padded_pill_frame(pill.dock, vis);
                let (p, v) = create_panel(r, pill_cls, false);
                g.pill_panel = p;
                g.pill_view = v;
                pill_front = true;
            }

            let want_timer = (g.ov_phase != PresencePhase::Hidden
                || g.pill_phase != PresencePhase::Hidden)
                && !g.timer_running;
            if want_timer {
                g.timer_running = true;
                g.last_tick = now;
            }
            (
                g.overlay_panel,
                g.overlay_view,
                ov_front,
                reframe,
                desired_h,
                ov_out_now,
                g.pill_panel,
                g.pill_view,
                pill_front,
                pill_out_now,
                dock_changed,
                want_timer,
                g.dragging_pill,
            )
        };

        if ov_panel != 0 {
            let p = ov_panel as Id;
            if ov_order_out_now {
                let _: () = msg1(p, sel(c"orderOut:"), ptr::null_mut() as Id);
            } else if ov.visible {
                let lift = if pill.visible && pill.dock == PillDock::Bottom {
                    64.0
                } else {
                    0.0
                };
                let frame = CGRect {
                    origin: CGPoint {
                        x: vis.mid_x() - OVERLAY_W * 0.5,
                        y: vis.min_y() + 32.0 + lift,
                    },
                    size: CGSize {
                        width: OVERLAY_W,
                        height: ov_desired_h,
                    },
                };
                if ov_reframe {
                    set_panel_frame_immediate(p, frame, false);
                }
                let _: () = msg1(p, sel(c"setIgnoresMouseEvents:"), !ov.interactive);
                if ov_order_front {
                    let _: () = msg0(p, sel(c"orderFrontRegardless"));
                }
                let _: () = msg1(ov_view as Id, sel(c"setNeedsDisplay:"), true);
            }
        }

        if pill_panel != 0 {
            let p = pill_panel as Id;
            if pill_order_out_now {
                hide_dock_preview();
                let _: () = msg1(p, sel(c"orderOut:"), ptr::null_mut() as Id);
            } else if pill.visible {
                if !dragging {
                    let frame = padded_pill_frame(pill.dock, vis);
                    if pill_dock_changed {
                        set_panel_frame_animated(p, frame, 0.22);
                    } else if pill_order_front {
                        set_panel_frame_immediate(p, frame, false);
                    }
                }
                let _: () = msg1(p, sel(c"setIgnoresMouseEvents:"), false);
                if pill_order_front {
                    let _: () = msg0(p, sel(c"orderFrontRegardless"));
                }
                let _: () = msg1(pill_view as Id, sel(c"setNeedsDisplay:"), true);
            }
        }

        if need_timer {
            let target: Id = msg0(msg0(tick_cls, sel(c"alloc")), sel(c"init"));
            let make_timer: unsafe extern "C" fn(Id, Sel, f64, Id, Sel, Id, bool) -> Id =
                std::mem::transmute(objc_msgSend as *const ());
            let timer = make_timer(
                cls(c"NSTimer"),
                sel(c"timerWithTimeInterval:target:selector:userInfo:repeats:"),
                1.0 / 60.0,
                target,
                sel(c"tick:"),
                ptr::null_mut(),
                true,
            );
            let rl: Id = msg0(cls(c"NSRunLoop"), sel(c"mainRunLoop"));
            // NSRunLoopCommonModes keeps 60fps animation smooth even while menus/popovers track!
            let _: () = msg2(
                rl,
                sel(c"addTimer:forMode:"),
                timer,
                crate::macos_ffi::imp::kCFRunLoopCommonModes as Id,
            );
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::store::{EarshotStore, RecorderState};

        fn pill(mode: &str, id: &str) -> HudRuntime {
            let mut hud = HudRuntime {
                pill: HudPillState {
                    visible: true,
                    mode: mode.into(),
                    meeting_id: id.into(),
                    ..Default::default()
                },
                ..Default::default()
            };
            let body = CGRect {
                origin: CGPoint::default(),
                size: CGSize {
                    width: 460.0,
                    height: 48.0,
                },
            };
            if mode == "recording" {
                hud.pill_hits.push(HitRegion {
                    rect: CGRect {
                        origin: CGPoint { x: 380.0, y: 10.0 },
                        size: CGSize {
                            width: 68.0,
                            height: 28.0,
                        },
                    },
                    op: "record_stop".into(),
                    arg: String::new(),
                });
            }
            hud.pill_hits.extend(hud.pill.body_hit(body));
            hud
        }

        #[test]
        fn pill_click_requests_the_same_meeting_again_during_summary() {
            let mut st = EarshotStore::new_in_memory();
            st.op_record_start("call", crate::cfa_date::CfDate::now());
            let id = st.recorder.current.as_ref().unwrap().id.as_upper_string();
            let store = Arc::new(Mutex::new(Some(st)));
            let handler = crate::EarshotData::hud_action_handler(&store, &Arc::default());
            let pt = CGPoint { x: 100.0, y: 22.0 };
            for (mode, state, nonce) in [
                ("recording", RecorderState::Recording, 1.0),
                ("summarizing", RecorderState::Summarizing, 2.0),
            ] {
                store.lock().unwrap().as_mut().unwrap().recorder.state = state;
                let mut hud = pill(mode, &id);
                assert!(hud.begin_pill_press(pt).is_none());
                let (dragged, clicked) = hud.end_pill_press(pt);
                assert!(!dragged);
                handler(OPEN_PILL_MEETING, &clicked.unwrap());
                let guard = store.lock().unwrap();
                let st = guard.as_ref().unwrap();
                let snap = crate::snapshot::build_snapshot(st, 0.0);
                assert_eq!(snap.pill_open_nonce, nonce);
                assert_eq!(snap.pill_open_id, id);
                assert_eq!(st.recorder.state, state);
            }
        }

        #[test]
        fn pill_stop_drag_prompt_and_cancel_do_not_open_a_meeting() {
            let body = CGPoint { x: 100.0, y: 22.0 };
            let stop = CGPoint { x: 400.0, y: 22.0 };
            let mut hud = pill("recording", "id");
            assert_eq!(hud.begin_pill_press(stop).unwrap().op, "record_stop");
            assert_eq!(hud.end_pill_press(body), (false, None));
            hud.begin_pill_press(body);
            assert_eq!(hud.end_pill_press(stop), (false, None));
            hud.begin_pill_press(body);
            hud.dragging_pill = true;
            assert_eq!(hud.end_pill_press(body), (true, None));
            hud.begin_pill_press(body);
            assert_eq!(hud.end_pill_press(body), (false, None));
            let mut prompt = pill("callPrompt", "id");
            prompt.begin_pill_press(body);
            assert_eq!(prompt.end_pill_press(body), (false, None));
        }
    }
}
