#![allow(unused_imports)]
use crate::macos_ffi::imp::*;
use crate::macos_ffi::*;
use crate::model::{
    AXNode, AudioProcess, CallCaptions, CaptionBlock, Hotkey, MeetingPlatform, PillDock, Rect,
    SpeakerMarkers,
};
use crate::voice_actions::Phrase;
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::{Arc, Mutex, OnceLock};

// MARK: - CoreAudio Processes, Clamshell, Call Captions, Zoom Templates & SystemAudioTap

const AUDIO_SYSTEM_OBJECT: u32 = 1;
const SCOPE_GLOBAL: u32 = u32::from_be_bytes(*b"glob");
const ELEMENT_MAIN: u32 = 0;

fn ca_addr(selector: &[u8; 4]) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        m_selector: u32::from_be_bytes(*selector),
        m_scope: SCOPE_GLOBAL,
        m_element: ELEMENT_MAIN,
    }
}

unsafe fn ca_scalar<T: Copy + Default>(obj: u32, selector: &[u8; 4]) -> Option<T> {
    let addr = ca_addr(selector);
    let mut size = std::mem::size_of::<T>() as u32;
    let mut val = T::default();
    let status = AudioObjectGetPropertyData(
        obj,
        &addr,
        0,
        ptr::null(),
        &mut size,
        (&mut val as *mut T).cast(),
    );
    (status == 0).then_some(val)
}

unsafe fn ca_string(obj: u32, selector: &[u8; 4]) -> Option<String> {
    let addr = ca_addr(selector);
    let mut size = std::mem::size_of::<CFStringRef>() as u32;
    let mut cf: CFStringRef = ptr::null();
    let status = AudioObjectGetPropertyData(
        obj,
        &addr,
        0,
        ptr::null(),
        &mut size,
        (&mut cf as *mut CFStringRef).cast(),
    );
    if status != 0 || cf.is_null() {
        return None;
    }
    let s = from_nsstring(cf as Id);
    CFRelease(cf);
    s
}

unsafe fn ca_u32_array(obj: u32, selector: &[u8; 4]) -> Vec<u32> {
    let addr = ca_addr(selector);
    let mut size: u32 = 0;
    if AudioObjectGetPropertyDataSize(obj, &addr, 0, ptr::null(), &mut size) != 0 || size == 0 {
        return Vec::new();
    }
    let count = (size as usize) / std::mem::size_of::<u32>();
    let mut buf = vec![0u32; count];
    if AudioObjectGetPropertyData(
        obj,
        &addr,
        0,
        ptr::null(),
        &mut size,
        buf.as_mut_ptr().cast(),
    ) != 0
    {
        return Vec::new();
    }
    buf
}

pub fn list_audio_inputs() -> Vec<crate::model::AudioInputDevice> {
    let _pool = AutoreleasePool::new();
    unsafe {
        let default = ca_scalar::<u32>(AUDIO_SYSTEM_OBJECT, b"dIn ");
        let streams = AudioObjectPropertyAddress {
            m_scope: u32::from_be_bytes(*b"inpt"),
            ..ca_addr(b"stm#")
        };
        ca_u32_array(AUDIO_SYSTEM_OBJECT, b"dev#")
            .into_iter()
            .filter_map(|id| {
                // Output-only devices have no streams in the input scope.
                let mut size = 0;
                if AudioObjectGetPropertyDataSize(id, &streams, 0, ptr::null(), &mut size) != 0
                    || size == 0
                    || ca_scalar::<u32>(id, b"livn") == Some(0)
                    || ca_scalar::<u32>(id, b"hidn") == Some(1)
                {
                    return None;
                }
                let name = ca_string(id, b"lnam")?;
                let uid = ca_string(id, b"uid ")?;
                if name == SYSTEM_AUDIO_TAP_DEVICE_NAME || uid.is_empty() {
                    return None;
                }
                Some(crate::model::AudioInputDevice {
                    id,
                    uid,
                    name,
                    transport: ca_scalar(id, b"tran").unwrap_or_default(),
                    is_running_somewhere: ca_scalar::<u32>(id, b"gone") == Some(1),
                    is_default: default == Some(id),
                })
            })
            .collect()
    }
}

pub fn list_audio_processes() -> Vec<AudioProcess> {
    let _pool = AutoreleasePool::new();
    unsafe {
        // 'prs#' = kAudioHardwarePropertyProcessObjectList
        let ids = ca_u32_array(AUDIO_SYSTEM_OBJECT, b"prs#");
        ids.into_iter()
            .map(|id| AudioProcess {
                object_id: id,
                pid: ca_scalar::<i32>(id, b"pid ").unwrap_or(-1),
                bundle_id: ca_string(id, b"pbid").unwrap_or_default(),
                is_running_input: ca_scalar::<u32>(id, b"piri").unwrap_or(0) != 0,
                is_running_output: ca_scalar::<u32>(id, b"piro").unwrap_or(0) != 0,
            })
            .collect()
    }
}

pub fn is_clamshell_closed() -> bool {
    let _pool = AutoreleasePool::new();
    unsafe {
        let matching = IOServiceMatching(c"IOPMrootDomain".as_ptr());
        if matching.is_null() {
            return false;
        }
        let service = IOServiceGetMatchingService(0, matching);
        if service == 0 {
            return false;
        }
        let prop = IORegistryEntryCreateCFProperty(
            service,
            nsstring("AppleClamshellState") as CFStringRef,
            ptr::null(),
            0,
        );
        IOObjectRelease(service);
        if prop.is_null() {
            return false;
        }
        let responds: bool = msg1(prop as Id, sel(c"respondsToSelector:"), sel(c"boolValue"));
        let closed = if responds {
            msg0::<bool>(prop as Id, sel(c"boolValue"))
        } else {
            false
        };
        CFRelease(prop);
        closed
    }
}

pub fn zoom_speaker_templates() -> Vec<String> {
    let _pool = AutoreleasePool::new();
    let mut templates = Vec::new();
    unsafe {
        let ws: Id = msg0(cls(c"NSWorkspace"), sel(c"sharedWorkspace"));
        if !ws.is_null() {
            let url: Id = msg1(
                ws,
                sel(c"URLForApplicationWithBundleIdentifier:"),
                nsstring("us.zoom.xos"),
            );
            if !url.is_null() {
                let bundle: Id = msg1(cls(c"NSBundle"), sel(c"bundleWithURL:"), url);
                if !bundle.is_null() {
                    let path: Id = msg2(
                        bundle,
                        sel(c"pathForResource:ofType:"),
                        nsstring("Localizable"),
                        nsstring("strings"),
                    );
                    if !path.is_null() {
                        let dict: Id = msg1(
                            cls(c"NSDictionary"),
                            sel(c"dictionaryWithContentsOfFile:"),
                            path,
                        );
                        if !dict.is_null() {
                            let keys: Id = msg0(dict, sel(c"allKeys"));
                            let count: usize = msg0(keys, sel(c"count"));
                            for i in 0..count {
                                let k: Id = msg1(keys, sel(c"objectAtIndex:"), i);
                                if let Some(ks) = from_nsstring(k) {
                                    if ks.starts_with("LN_Accessibility_Active_Speaker_Name") {
                                        let v: Id = msg1(dict, sel(c"objectForKey:"), k);
                                        if let Some(vs) = from_nsstring(v) {
                                            templates.push(vs);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if !templates.iter().any(|t| t == "Talking: %@") {
        templates.push("Talking: %@".to_string());
    }
    templates
}

pub fn speaker_markers_for_platform(platform: &MeetingPlatform) -> SpeakerMarkers {
    match platform.id.as_str() {
        "zoom" => SpeakerMarkers::new(zoom_speaker_templates()),
        "slack" => SpeakerMarkers::new(vec!["Talking: %@".to_string()]),
        _ => SpeakerMarkers::new(Vec::new()),
    }
}

pub fn running_pids_for_platform(platform: &MeetingPlatform) -> Vec<i32> {
    let _pool = AutoreleasePool::new();
    let mut out = Vec::new();
    unsafe {
        let ws: Id = msg0(cls(c"NSWorkspace"), sel(c"sharedWorkspace"));
        if ws.is_null() {
            return out;
        }
        let apps: Id = msg0(ws, sel(c"runningApplications"));
        if apps.is_null() {
            return out;
        }
        let count: usize = msg0(apps, sel(c"count"));
        for i in 0..count {
            let app: Id = msg1(apps, sel(c"objectAtIndex:"), i);
            if let Some(bid) = from_nsstring(msg0(app, sel(c"bundleIdentifier"))) {
                if MeetingPlatform::for_bundle_id(&bid).is_some_and(|p| p.id == platform.id) {
                    let pid: i32 = msg0(app, sel(c"processIdentifier"));
                    out.push(pid);
                }
            }
        }
    }
    out
}

pub fn window_titles_for_platform(platform: &MeetingPlatform) -> Vec<String> {
    let _pool = AutoreleasePool::new();
    let mut titles = Vec::new();
    unsafe {
        for pid in running_pids_for_platform(platform) {
            let ax_app = AXUIElementCreateApplication(pid);
            if ax_app.is_null() {
                continue;
            }
            AXUIElementSetMessagingTimeout(ax_app, 0.2);
            for win in ax_children(ax_app, "AXWindows") {
                if let Some(t) = ax_string_attr(win, "AXTitle").filter(|t| !t.is_empty()) {
                    titles.push(t);
                }
                CFRelease(win);
            }
            CFRelease(ax_app);
        }
    }
    titles
}

pub fn poll_call_speakers(
    pids: &[i32],
    is_browser: bool,
    markers: &SpeakerMarkers,
    auto_enable_captions: bool,
) -> (Vec<String>, Vec<CaptionBlock>) {
    let _pool = AutoreleasePool::new();
    let mut labels = Vec::new();
    let mut captions = Vec::new();
    unsafe {
        for &pid in pids {
            let app = AXUIElementCreateApplication(pid);
            if app.is_null() {
                continue;
            }
            AXUIElementSetMessagingTimeout(app, 0.2);
            AXUIElementSetAttributeValue(
                app,
                nsstring("AXManualAccessibility") as CFStringRef,
                kCFBooleanTrue,
            );
            if is_browser {
                AXUIElementSetAttributeValue(
                    app,
                    nsstring("AXEnhancedUserInterface") as CFStringRef,
                    kCFBooleanTrue,
                );
            }
            for win in ax_children(app, "AXWindows") {
                let keep = if is_browser {
                    ax_string_attr(win, "AXTitle")
                        .is_some_and(|t| MeetingPlatform::looks_like_call(&t))
                } else {
                    true
                };
                if keep {
                    let (w_labels, w_captions) =
                        walk_call_window(win, markers, is_browser, auto_enable_captions);
                    labels.extend(w_labels);
                    if captions.is_empty() && !w_captions.is_empty() {
                        captions = w_captions;
                    }
                }
                CFRelease(win);
            }
            CFRelease(app);
        }
    }
    (labels, captions)
}

unsafe fn walk_call_window(
    root: AXUIElementRef,
    markers: &SpeakerMarkers,
    find_regions: bool,
    auto_enable_captions: bool,
) -> (Vec<String>, Vec<CaptionBlock>) {
    CFRetain(root);
    let mut queue: Vec<(AXUIElementRef, usize)> = vec![(root, 0)];
    let mut idx = 0usize;
    let mut labels = Vec::new();
    let mut regions = Vec::new();
    let mut toggles = Vec::new();

    while idx < queue.len() && idx < 4000 {
        let (el, depth) = queue[idx];
        idx += 1;
        for attr in ["AXDescription", "AXTitle", "AXValue"] {
            if let Some(s) = ax_string_attr(el, attr) {
                if let Some(name) = markers.name(&s) {
                    labels.push(name);
                }
            }
        }
        if find_regions {
            match ax_string_attr(el, "AXSubrole").as_deref() {
                Some("AXLandmarkRegion") => {
                    CFRetain(el);
                    regions.push(el);
                }
                Some("AXToggle") => {
                    CFRetain(el);
                    toggles.push(el);
                }
                _ => {}
            }
        }
        if depth < 40 && queue.len() < 4000 {
            for child in ax_children(el, "AXChildren") {
                queue.push((child, depth + 1));
            }
        }
    }

    let mut captions = Vec::new();
    for &region in &regions {
        let mut budget = 600isize;
        let snap = snapshot_ax_node(region, 10, &mut budget);
        if let Some(blocks) = CallCaptions::blocks(&snap) {
            captions = blocks;
            break;
        }
    }

    if captions.is_empty() && auto_enable_captions {
        for &toggle in &toggles {
            let mut budget = 20isize;
            let desc = ax_string_attr(toggle, "AXDescription").unwrap_or_default();
            let snap = snapshot_ax_node(toggle, 3, &mut budget);
            if CallCaptions::is_captions_toggle(&snap, &desc) {
                if ax_int_attr(toggle, "AXValue") == Some(0) {
                    let _ = AXUIElementPerformAction(toggle, nsstring("AXPress") as CFStringRef);
                }
                break;
            }
        }
    }

    for el in regions {
        CFRelease(el);
    }
    for el in toggles {
        CFRelease(el);
    }
    for (el, _) in queue {
        CFRelease(el);
    }
    (labels, captions)
}

unsafe fn snapshot_ax_node(element: AXUIElementRef, depth: usize, budget: &mut isize) -> AXNode {
    *budget -= 1;
    let role = ax_string_attr(element, "AXRole").unwrap_or_default();
    let text = ax_string_attr(element, "AXValue")
        .or_else(|| ax_string_attr(element, "AXTitle"))
        .unwrap_or_default();
    let mut node = AXNode {
        role,
        text,
        children: Vec::new(),
    };
    if depth == 0 {
        return node;
    }
    for child in ax_children(element, "AXChildren") {
        if *budget > 0 {
            node.children
                .push(snapshot_ax_node(child, depth - 1, budget));
        }
        CFRelease(child);
    }
    node
}

/// Handle for a live CoreAudio `CATapDescription` + aggregate device `"Earshot Call Capture"`.
pub struct SystemAudioTapHandle {
    pub tap_id: u32,
    pub device_id: u32,
    pub effective_format: AudioStreamBasicDescription,
}

impl SystemAudioTapHandle {
    pub fn create(processes: &[u32]) -> Result<Self, String> {
        let _pool = AutoreleasePool::new();
        unsafe {
            let tap_cls = cls(c"CATapDescription");
            if tap_cls.is_null() {
                return Err("System audio tap requires macOS 14.2+.".to_string());
            }
            let alloc: Id = msg0(tap_cls, sel(c"alloc"));
            let proc_arr: Id = msg0(cls(c"NSMutableArray"), sel(c"array"));
            let desc: Id = if processes.is_empty() {
                // Exclude own process if CoreAudio knows it.
                let mut pid = std::process::id() as i32;
                let mut own_obj: u32 = 0;
                let mut sz = std::mem::size_of::<u32>() as u32;
                let addr = ca_addr(b"id2p");
                if AudioObjectGetPropertyData(
                    AUDIO_SYSTEM_OBJECT,
                    &addr,
                    std::mem::size_of::<i32>() as u32,
                    (&mut pid as *mut i32).cast(),
                    &mut sz,
                    (&mut own_obj as *mut u32).cast(),
                ) == 0
                    && own_obj != 0
                {
                    let num: Id = msg1(cls(c"NSNumber"), sel(c"numberWithUnsignedInt:"), own_obj);
                    let _: () = msg1(proc_arr, sel(c"addObject:"), num);
                }
                msg1(
                    alloc,
                    sel(c"initStereoGlobalTapButExcludeProcesses:"),
                    proc_arr,
                )
            } else {
                for &obj in processes {
                    let num: Id = msg1(cls(c"NSNumber"), sel(c"numberWithUnsignedInt:"), obj);
                    let _: () = msg1(proc_arr, sel(c"addObject:"), num);
                }
                msg1(alloc, sel(c"initStereoMixdownOfProcesses:"), proc_arr)
            };
            if desc.is_null() {
                return Err("Couldn't initialize CATapDescription.".to_string());
            }
            let desc: Id = msg0(desc, sel(c"autorelease"));
            let tap_uuid: Id = msg0(cls(c"NSUUID"), sel(c"UUID"));
            let _: () = msg1(desc, sel(c"setUUID:"), tap_uuid);
            let _: () = msg1(desc, sel(c"setPrivate:"), true);
            let _: () = msg1(desc, sel(c"setMuteBehavior:"), 0isize);

            let mut tap_id: u32 = 0;
            let st = AudioHardwareCreateProcessTap(desc, &mut tap_id);
            if st != 0 {
                return Err(format!("Couldn't capture call audio (create tap: {st})."));
            }

            let mut asbd = AudioStreamBasicDescription::default();
            let mut asbd_sz = std::mem::size_of::<AudioStreamBasicDescription>() as u32;
            let fmt_addr = ca_addr(b"tfmt");
            if AudioObjectGetPropertyData(
                tap_id,
                &fmt_addr,
                0,
                ptr::null(),
                &mut asbd_sz,
                (&mut asbd as *mut AudioStreamBasicDescription).cast(),
            ) != 0
            {
                let _ = AudioHardwareDestroyProcessTap(tap_id);
                return Err("Couldn't read call audio tap format.".to_string());
            }

            let out_dev = ca_scalar::<u32>(AUDIO_SYSTEM_OBJECT, b"dOut")
                .filter(|&d| d != 0)
                .or_else(|| ca_scalar::<u32>(AUDIO_SYSTEM_OBJECT, b"sOut"))
                .unwrap_or(0);
            let Some(out_uid) = ca_string(out_dev, b"uid ") else {
                let _ = AudioHardwareDestroyProcessTap(tap_id);
                return Err("Couldn't find default output device.".to_string());
            };
            let tap_uid_str = from_nsstring(msg0(tap_uuid, sel(c"UUIDString"))).unwrap_or_default();
            let agg_uid_str = crate::cfa_date::UpperUuid::new_v4().as_upper_string();

            let agg: Id = msg0(cls(c"NSMutableDictionary"), sel(c"dictionary"));
            let _: () = msg2(
                agg,
                sel(c"setObject:forKey:"),
                nsstring(SYSTEM_AUDIO_TAP_DEVICE_NAME),
                nsstring("name"),
            );
            let _: () = msg2(
                agg,
                sel(c"setObject:forKey:"),
                nsstring(&agg_uid_str),
                nsstring("uid"),
            );
            let _: () = msg2(
                agg,
                sel(c"setObject:forKey:"),
                nsstring(&out_uid),
                nsstring("master"),
            );
            let _: () = msg2(
                agg,
                sel(c"setObject:forKey:"),
                kCFBooleanTrue as Id,
                nsstring("private"),
            );
            let sub_dev: Id = msg0(cls(c"NSMutableDictionary"), sel(c"dictionary"));
            let _: () = msg2(
                sub_dev,
                sel(c"setObject:forKey:"),
                nsstring(&out_uid),
                nsstring("uid"),
            );
            let sub_list: Id = msg1(cls(c"NSArray"), sel(c"arrayWithObject:"), sub_dev);
            let _: () = msg2(
                agg,
                sel(c"setObject:forKey:"),
                sub_list,
                nsstring("subdevices"),
            );
            let sub_tap: Id = msg0(cls(c"NSMutableDictionary"), sel(c"dictionary"));
            let _: () = msg2(
                sub_tap,
                sel(c"setObject:forKey:"),
                nsstring(&tap_uid_str),
                nsstring("uid"),
            );
            let _: () = msg2(
                sub_tap,
                sel(c"setObject:forKey:"),
                kCFBooleanTrue as Id,
                nsstring("drift"),
            );
            let tap_list: Id = msg1(cls(c"NSArray"), sel(c"arrayWithObject:"), sub_tap);
            let _: () = msg2(agg, sel(c"setObject:forKey:"), tap_list, nsstring("taps"));

            let mut device_id: u32 = 0;
            let st2 = AudioHardwareCreateAggregateDevice(agg as CFDictionaryRef, &mut device_id);
            if st2 != 0 {
                let _ = AudioHardwareDestroyProcessTap(tap_id);
                return Err(format!(
                    "Couldn't capture call audio (create aggregate device: {st2})."
                ));
            }
            let nominal = ca_scalar::<f64>(device_id, b"nsrt").unwrap_or(0.0);
            Ok(Self {
                tap_id,
                device_id,
                effective_format: effective_stream_description(asbd, nominal),
            })
        }
    }
}

impl Drop for SystemAudioTapHandle {
    fn drop(&mut self) {
        unsafe {
            if self.device_id != 0 {
                let _ = AudioHardwareDestroyAggregateDevice(self.device_id);
            }
            if self.tap_id != 0 {
                let _ = AudioHardwareDestroyProcessTap(self.tap_id);
            }
        }
    }
}

// MARK: - Sounds, NSWorkspace, Installed Apps, Shortcuts & Floating NSPanel Stylist

pub fn play_sound(name: &str) {
    if std::env::var_os("EXACT_AGENT").is_some() {
        return;
    }
    let _pool = AutoreleasePool::new();
    unsafe {
        let sound: Id = msg1(cls(c"NSSound"), sel(c"soundNamed:"), nsstring(name));
        if !sound.is_null() {
            let _: bool = msg0(sound, sel(c"play"));
        }
    }
}

pub fn reveal_in_finder(path: &Path) {
    if std::env::var_os("EXACT_AGENT").is_some() {
        return;
    }
    let _pool = AutoreleasePool::new();
    unsafe {
        let ws: Id = msg0(cls(c"NSWorkspace"), sel(c"sharedWorkspace"));
        if ws.is_null() {
            return;
        }
        let url = nsurl_file(path);
        let arr: Id = msg1(cls(c"NSArray"), sel(c"arrayWithObject:"), url);
        let _: () = msg1(ws, sel(c"activateFileViewerSelectingURLs:"), arr);
    }
}

pub fn open_file_or_app(path: &Path) -> Result<(), String> {
    if std::env::var_os("EXACT_AGENT").is_some() {
        return Ok(());
    }
    let _pool = AutoreleasePool::new();
    unsafe {
        let ws: Id = msg0(cls(c"NSWorkspace"), sel(c"sharedWorkspace"));
        if ws.is_null() {
            return Err("NSWorkspace unavailable.".to_string());
        }
        let ok: bool = msg1(ws, sel(c"openURL:"), nsurl_file(path));
        if ok {
            Ok(())
        } else {
            Err(format!("Couldn't open {}.", path.display()))
        }
    }
}

pub fn open_url_str(url: &str) -> Result<(), String> {
    if std::env::var_os("EXACT_AGENT").is_some() {
        return Ok(());
    }
    let _pool = AutoreleasePool::new();
    unsafe {
        let ws: Id = msg0(cls(c"NSWorkspace"), sel(c"sharedWorkspace"));
        if ws.is_null() {
            return Err("NSWorkspace unavailable.".to_string());
        }
        let ns_url = nsurl_str(url);
        if ns_url.is_null() {
            return Err(format!("Not a valid URL: {url}"));
        }
        let ok: bool = msg1(ws, sel(c"openURL:"), ns_url);
        if ok {
            Ok(())
        } else {
            Err(format!("Couldn't open {url}."))
        }
    }
}

pub fn url_for_app_bundle_id(bundle_id: &str) -> Option<PathBuf> {
    if bundle_id.is_empty() {
        return None;
    }
    let _pool = AutoreleasePool::new();
    unsafe {
        let ws: Id = msg0(cls(c"NSWorkspace"), sel(c"sharedWorkspace"));
        if ws.is_null() {
            return None;
        }
        let url: Id = msg1(
            ws,
            sel(c"URLForApplicationWithBundleIdentifier:"),
            nsstring(bundle_id),
        );
        if url.is_null() {
            return None;
        }
        from_nsstring(msg0(url, sel(c"path"))).map(PathBuf::from)
    }
}

pub fn has_app_for_url_scheme(url_str: &str) -> bool {
    let _pool = AutoreleasePool::new();
    unsafe {
        let ws: Id = msg0(cls(c"NSWorkspace"), sel(c"sharedWorkspace"));
        if ws.is_null() {
            return false;
        }
        let ns_url = nsurl_str(url_str);
        if ns_url.is_null() {
            return false;
        }
        let app_url: Id = msg1(ws, sel(c"URLForApplicationToOpenURL:"), ns_url);
        !app_url.is_null()
    }
}

pub fn current_app_bundle_path() -> Option<PathBuf> {
    let _pool = AutoreleasePool::new();
    unsafe {
        let main_bundle: Id = msg0(cls(c"NSBundle"), sel(c"mainBundle"));
        if main_bundle.is_null() {
            return None;
        }
        let path = from_nsstring(msg0(main_bundle, sel(c"bundlePath")))?;
        if path.ends_with(".app") {
            Some(PathBuf::from(path))
        } else {
            None
        }
    }
}

pub fn installed_apps_map() -> HashMap<String, PathBuf> {
    static CACHE: OnceLock<HashMap<String, PathBuf>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let home = std::env::var("HOME").unwrap_or_default();
            let folders = [
                "/Applications".to_string(),
                "/Applications/Utilities".to_string(),
                "/System/Applications".to_string(),
                "/System/Applications/Utilities".to_string(),
                format!("{home}/Applications"),
            ];
            let mut map = HashMap::new();
            for folder in folders {
                if let Ok(rd) = std::fs::read_dir(&folder) {
                    for entry in rd.flatten() {
                        let path = entry.path();
                        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                            if let Some(stem) = name.strip_suffix(".app") {
                                let key = Phrase::normalize(stem);
                                if !key.is_empty() {
                                    map.entry(key).or_insert(path);
                                }
                            }
                        }
                    }
                }
            }
            map
        })
        .clone()
}

pub fn installed_apps_with_bundle_ids() -> Vec<(String, String)> {
    static CACHE: OnceLock<Vec<(String, String)>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let _pool = AutoreleasePool::new();
            let mut list = Vec::new();
            for path in installed_apps_map().values() {
                let Some(name) = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(ToString::to_string)
                else {
                    continue;
                };
                unsafe {
                    let bundle: Id =
                        msg1(cls(c"NSBundle"), sel(c"bundleWithURL:"), nsurl_file(path));
                    if !bundle.is_null() {
                        if let Some(bid) = from_nsstring(msg0(bundle, sel(c"bundleIdentifier"))) {
                            if !bid.is_empty() {
                                list.push((bid, name));
                            }
                        }
                    }
                }
            }
            list.sort_by(|a, b| {
                a.1.to_lowercase()
                    .cmp(&b.1.to_lowercase())
                    .then_with(|| a.0.cmp(&b.0))
            });
            list.dedup_by(|a, b| a.0 == b.0);
            list
        })
        .clone()
}

#[derive(Clone, Copy)]
struct PanelStyleParams {
    overlay_visible: bool,
    overlay_interactive: bool,
    pill_visible: bool,
    pill_dock: PillDock,
}

/// Styles any Exact secondary `RoutePanel` (`NSPanel`) into Earshot's borderless, transparent,
/// floating status-bar-level capsule panel when running live outside `EXACT_AGENT`.
pub fn style_floating_panels(
    overlay_visible: bool,
    overlay_interactive: bool,
    pill_visible: bool,
    pill_dock: PillDock,
) {
    if std::env::var_os("EXACT_AGENT").is_some() {
        return;
    }
    let boxed = Box::into_raw(Box::new(PanelStyleParams {
        overlay_visible,
        overlay_interactive,
        pill_visible,
        pill_dock,
    }));
    unsafe {
        dispatch_async_f(
            &_dispatch_main_q as *const c_void,
            boxed.cast(),
            apply_floating_panel_styles,
        );
    }
}

unsafe extern "C" fn apply_floating_panel_styles(ctx: *mut c_void) {
    let params = *Box::from_raw(ctx as *mut PanelStyleParams);
    let _pool = AutoreleasePool::new();
    let ns_app_cls = cls(c"NSApplication");
    let panel_cls = cls(c"NSPanel");
    if ns_app_cls.is_null() || panel_cls.is_null() {
        return;
    }
    let app: Id = msg0(ns_app_cls, sel(c"sharedApplication"));
    if app.is_null() {
        return;
    }
    let windows: Id = msg0(app, sel(c"windows"));
    if windows.is_null() {
        return;
    }
    let screen: Id = msg0(cls(c"NSScreen"), sel(c"mainScreen"));
    let vis: CGRect = if !screen.is_null() {
        msg0(screen, sel(c"visibleFrame"))
    } else {
        CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize {
                width: 1440.0,
                height: 900.0,
            },
        }
    };
    let visible_rect = Rect::new(vis.origin.x, vis.origin.y, vis.size.width, vis.size.height);
    let clear: Id = msg0(cls(c"NSColor"), sel(c"clearColor"));

    let count: usize = msg0(windows, sel(c"count"));
    for i in 0..count {
        let win: Id = msg1(windows, sel(c"objectAtIndex:"), i);
        let is_panel: bool = msg1(win, sel(c"isKindOfClass:"), panel_cls);
        if !is_panel {
            continue;
        }
        let cls_name = from_nsstring(msg0(win, sel(c"className"))).unwrap_or_default();
        if !cls_name.contains("RoutePanel") {
            continue;
        }
        let title = from_nsstring(msg0(win, sel(c"title")))
            .unwrap_or_default()
            .to_lowercase();
        let is_pill = title.contains("pill") || (!params.overlay_visible && params.pill_visible);

        // Borderless + nonactivating style mask (0 | (1 << 7))
        let _: () = msg1(win, sel(c"setStyleMask:"), 128usize);
        let _: () = msg1(win, sel(c"setOpaque:"), false);
        let _: () = msg1(win, sel(c"setBackgroundColor:"), clear);
        let _: () = msg1(win, sel(c"setHasShadow:"), false);
        // NSStatusWindowLevel = 25
        let _: () = msg1(win, sel(c"setLevel:"), 25isize);
        let _: () = msg1(win, sel(c"setBecomesKeyOnlyIfNeeded:"), true);
        // CanJoinAllSpaces (1) | Stationary (16) | FullScreenAuxiliary (256)
        let _: () = msg1(win, sel(c"setCollectionBehavior:"), 273usize);

        if is_pill {
            let _: () = msg1(win, sel(c"setIgnoresMouseEvents:"), false);
            let r = params.pill_dock.frame(visible_rect);
            let frame = CGRect {
                origin: CGPoint { x: r.x, y: r.y },
                size: CGSize {
                    width: r.width,
                    height: r.height,
                },
            };
            let _: () = msg2(win, sel(c"setFrame:display:"), frame, true);
        } else {
            let _: () = msg1(
                win,
                sel(c"setIgnoresMouseEvents:"),
                !params.overlay_interactive,
            );
            let lift = if params.pill_visible && params.pill_dock == PillDock::Bottom {
                64.0
            } else {
                0.0
            };
            let frame = CGRect {
                origin: CGPoint {
                    x: visible_rect.mid_x() - 280.0,
                    y: visible_rect.min_y() + 40.0 + lift,
                },
                size: CGSize {
                    width: 560.0,
                    height: 72.0,
                },
            };
            let _: () = msg2(win, sel(c"setFrame:display:"), frame, true);
        }
    }
}
