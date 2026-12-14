#![allow(unused_imports)]
use crate::cfa_date::{CfDate, UpperUuid};
use crate::model::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;

// MARK: - FocusContext, Spacing, Hotkey, MeetingMode & PillDock

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FocusContext {
    pub app_name: String,
    pub bundle_id: String,
    pub before: String,
}

impl FocusContext {
    pub const MAX_BEFORE: usize = 1500;

    /// Extracts up to `MAX_BEFORE` UTF-16 code units before `(location, length)`.
    pub fn before(value: &str, selection_utf16: Option<(isize, isize)>) -> String {
        let units: Vec<u16> = value.encode_utf16().collect();
        let total = units.len() as isize;
        let cursor = match selection_utf16 {
            Some((loc, len)) if loc >= 0 && len >= 0 && loc + len <= total => loc as usize,
            _ => units.len(),
        };
        let start = cursor.saturating_sub(Self::MAX_BEFORE);
        String::from_utf16_lossy(&units[start..cursor])
    }
}

pub struct Spacing;

impl Spacing {
    pub fn join(before: &str, insert: &str) -> String {
        let (Some(last), Some(first)) = (before.chars().last(), insert.chars().next()) else {
            return insert.to_string();
        };
        const NO_SPACE_BEFORE: &str = ".,;:!?)]}…";
        const OPENERS: &str = "([{\"'“‘/-";
        if last.is_whitespace() || OPENERS.contains(last) {
            return insert.to_string();
        }
        if first.is_whitespace() || NO_SPACE_BEFORE.contains(first) {
            return insert.to_string();
        }
        format!(" {insert}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Hotkey {
    #[default]
    #[serde(rename = "fn")]
    Fn,
    #[serde(rename = "rightOption")]
    RightOption,
    #[serde(rename = "rightCommand")]
    RightCommand,
}

impl Hotkey {
    pub fn from_raw(s: &str) -> Option<Self> {
        match s {
            "fn" => Some(Self::Fn),
            "rightOption" => Some(Self::RightOption),
            "rightCommand" => Some(Self::RightCommand),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fn => "fn",
            Self::RightOption => "rightOption",
            Self::RightCommand => "rightCommand",
        }
    }

    pub fn key_code(self) -> i64 {
        match self {
            Self::Fn => 63,
            Self::RightOption => 61,
            Self::RightCommand => 54,
        }
    }

    pub fn device_flag(self) -> u64 {
        match self {
            Self::Fn => 0x80_0000,
            Self::RightOption => 0x40,
            Self::RightCommand => 0x10,
        }
    }

    pub fn short_label(self) -> &'static str {
        if cfg!(windows) {
            return match self {
                Self::Fn => "F8",
                Self::RightOption => "F9",
                Self::RightCommand => "F10",
            };
        }
        match self {
            Self::Fn => "fn",
            Self::RightOption => "⌥",
            Self::RightCommand => "⌘",
        }
    }

    pub fn label(self) -> &'static str {
        if cfg!(windows) {
            return self.short_label();
        }
        match self {
            Self::Fn => "fn (Globe)",
            Self::RightOption => "Right Option",
            Self::RightCommand => "Right Command",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum MeetingMode {
    Off,
    #[default]
    Ask,
    Automatic,
}

impl MeetingMode {
    pub fn from_raw(s: &str) -> Option<Self> {
        match s {
            "off" => Some(Self::Off),
            "ask" => Some(Self::Ask),
            "automatic" => Some(Self::Automatic),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Ask => "ask",
            Self::Automatic => "automatic",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
    pub fn min_x(self) -> f64 {
        self.x
    }
    pub fn max_x(self) -> f64 {
        self.x + self.width
    }
    pub fn mid_x(self) -> f64 {
        self.x + self.width / 2.0
    }
    pub fn min_y(self) -> f64 {
        self.y
    }
    pub fn max_y(self) -> f64 {
        self.y + self.height
    }
    pub fn mid_y(self) -> f64 {
        self.y + self.height / 2.0
    }
    pub fn contains_rect(self, other: Rect) -> bool {
        other.min_x() >= self.min_x()
            && other.max_x() <= self.max_x()
            && other.min_y() >= self.min_y()
            && other.max_y() <= self.max_y()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PillDock {
    Top,
    #[default]
    Bottom,
    Left,
    Right,
}

impl PillDock {
    pub const ALL: [Self; 4] = [Self::Top, Self::Bottom, Self::Left, Self::Right];

    pub fn from_raw(s: &str) -> Option<Self> {
        match s {
            "top" => Some(Self::Top),
            "bottom" => Some(Self::Bottom),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Bottom => "bottom",
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    pub fn is_horizontal(self) -> bool {
        matches!(self, Self::Top | Self::Bottom)
    }

    pub fn panel_size(self) -> (f64, f64) {
        if self.is_horizontal() {
            (480.0, 64.0)
        } else {
            (256.0, 124.0)
        }
    }

    pub fn nearest(point: (f64, f64), visible_frame: Rect) -> Self {
        if visible_frame.width <= 0.0 || visible_frame.height <= 0.0 {
            return Self::Bottom;
        }
        let (px, py) = point;
        let distances = [
            (
                Self::Top,
                (visible_frame.max_y() - py) / visible_frame.height,
            ),
            (
                Self::Bottom,
                (py - visible_frame.min_y()) / visible_frame.height,
            ),
            (
                Self::Left,
                (px - visible_frame.min_x()) / visible_frame.width,
            ),
            (
                Self::Right,
                (visible_frame.max_x() - px) / visible_frame.width,
            ),
        ];
        distances
            .into_iter()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|d| d.0)
            .unwrap_or(Self::Bottom)
    }

    pub fn frame(self, visible_frame: Rect) -> Rect {
        let (w, h) = self.panel_size();
        let (x, y) = match self {
            Self::Top => (
                visible_frame.mid_x() - w / 2.0,
                visible_frame.max_y() - h - 12.0,
            ),
            Self::Bottom => (
                visible_frame.mid_x() - w / 2.0,
                visible_frame.min_y() + 24.0,
            ),
            Self::Left => (
                visible_frame.min_x() + 12.0,
                visible_frame.mid_y() - h / 2.0,
            ),
            Self::Right => (
                visible_frame.max_x() - w - 12.0,
                visible_frame.mid_y() - h / 2.0,
            ),
        };
        Rect::new(x, y, w, h)
    }
}

// MARK: - MeetingPlatform, MeetingDetector, CallCaptions & SpeakerMarkers

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MeetingPlatform {
    pub id: String,
    pub name: String,
    pub is_browser: bool,
}

impl MeetingPlatform {
    pub const BROWSER_CALL_TITLES: [&'static str; 10] = [
        "Meet –",
        "Meet -",
        "meet.google.com",
        "Zoom Meeting",
        "Microsoft Teams",
        "Whereby",
        "Around",
        "Webex",
        "Jitsi Meet",
        "Huddle",
    ];

    pub fn for_bundle_id(bundle_id: &str) -> Option<Self> {
        let key = bundle_id.to_lowercase();
        let (id, name, is_browser) = match key.as_str() {
            "zoom.exe" => ("zoom", "Zoom", false),
            "teams.exe" | "ms-teams.exe" => ("teams", "Microsoft Teams", false),
            "slack.exe" => ("slack", "Slack", false),
            "discord.exe" => ("discord", "Discord", false),
            "webex.exe" | "webexmta.exe" => ("webex", "Webex", false),
            "whatsapp.exe" => ("whatsapp", "WhatsApp", false),
            "chrome.exe" => ("chrome", "Chrome", true),
            "msedge.exe" => ("edge", "Microsoft Edge", true),
            "firefox.exe" => ("firefox", "Firefox", true),
            "brave.exe" => ("brave", "Brave", true),
            "us.zoom.xos" => ("zoom", "Zoom", false),
            "com.microsoft.teams" | "com.microsoft.teams2" | "com.microsoft.teams2.modulehost" => {
                ("teams", "Microsoft Teams", false)
            }
            "com.apple.facetime" | "com.apple.avconferenced" => ("facetime", "FaceTime", false),
            "com.cisco.webexmeetingsapp" | "cisco-systems.spark" => ("webex", "Webex", false),
            "com.tinyspeck.slackmacgap" | "com.tinyspeck.slackmacgap.helper" => {
                ("slack", "Slack", false)
            }
            "com.hnc.discord" | "com.hnc.discord.helper.renderer" => ("discord", "Discord", false),
            "net.whatsapp.whatsapp" => ("whatsapp", "WhatsApp", false),
            "com.gather.gather" => ("gather", "Gather", false),
            "app.tuple.app" => ("tuple", "Tuple", false),
            "io.aircall.phone" => ("aircall", "Aircall", false),
            "com.electron.dialpad" => ("dialpad", "Dialpad", false),
            "com.google.chrome" | "com.google.chrome.helper" => ("chrome", "Chrome", true),
            "com.apple.safari" | "com.apple.webkit.gpu" => ("safari", "Safari", true),
            "company.thebrowser.browser" | "company.thebrowser.browser.helper" => {
                ("arc", "Arc", true)
            }
            "company.thebrowser.dia" => ("dia", "Dia", true),
            "com.brave.browser" | "com.brave.browser.helper" => ("brave", "Brave", true),
            "com.microsoft.edgemac" | "com.microsoft.edgemac.helper" => {
                ("edge", "Microsoft Edge", true)
            }
            "org.mozilla.firefox" => ("firefox", "Firefox", true),
            "com.vivaldi.vivaldi" => ("vivaldi", "Vivaldi", true),
            "app.zen-browser.zen" => ("zen", "Zen", true),
            _ => return None,
        };
        Some(Self {
            id: id.to_string(),
            name: name.to_string(),
            is_browser,
        })
    }

    pub fn looks_like_call(window_title: &str) -> bool {
        let low = window_title.to_lowercase();
        Self::BROWSER_CALL_TITLES
            .iter()
            .any(|pat| low.contains(&pat.to_lowercase()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioProcess {
    pub object_id: u32,
    pub pid: i32,
    pub bundle_id: String,
    pub is_running_input: bool,
    pub is_running_output: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedCall {
    pub platform: MeetingPlatform,
    pub title: String,
}

pub struct MeetingDetectorLogic;

impl MeetingDetectorLogic {
    pub const START_AFTER_POLLS: usize = 2;
    pub const END_AFTER_POLLS: usize = 4;

    pub fn resolve<F>(
        holders: &[AudioProcess],
        own_pid: i32,
        active_call: Option<&DetectedCall>,
        mut window_titles: F,
    ) -> Option<DetectedCall>
    where
        F: FnMut(&MeetingPlatform) -> Vec<String>,
    {
        let mut platforms: Vec<MeetingPlatform> = Vec::new();
        for p in holders {
            if p.is_running_input && p.pid != own_pid {
                if let Some(plat) = MeetingPlatform::for_bundle_id(&p.bundle_id) {
                    if !platforms.contains(&plat) {
                        platforms.push(plat);
                    }
                }
            }
        }
        if let Some(active) = active_call {
            if platforms.contains(&active.platform) {
                return Some(active.clone());
            }
        }
        platforms.sort_by_key(|p| p.is_browser);
        for platform in platforms {
            let titles = window_titles(&platform);
            if !platform.is_browser {
                return Some(DetectedCall {
                    platform,
                    title: titles.into_iter().next().unwrap_or_default(),
                });
            }
            if let Some(title) = titles
                .into_iter()
                .find(|t| MeetingPlatform::looks_like_call(t))
            {
                return Some(DetectedCall { platform, title });
            }
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AXNode {
    pub role: String,
    pub text: String,
    pub children: Vec<AXNode>,
}

impl AXNode {
    pub fn texts(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.role == "AXStaticText" && !self.text.trim().is_empty() {
            out.push(self.text.clone());
        }
        for child in &self.children {
            out.extend(child.texts());
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptionBlock {
    pub name: String,
    pub text: String,
}

pub struct CallCaptions;

impl CallCaptions {
    pub fn blocks(region: &AXNode) -> Option<Vec<CaptionBlock>> {
        let mut container = region;
        while container.children.len() == 1 {
            container = &container.children[0];
        }
        let groups: Vec<Vec<String>> = container
            .children
            .iter()
            .map(AXNode::texts)
            .filter(|t| !t.is_empty())
            .collect();
        let turns: Vec<Vec<String>> = if !groups.is_empty() && groups.iter().all(|g| g.len() == 1) {
            // Safari Meet: name and words are flat siblings in pairs (commit #27).
            (0..groups.len().saturating_sub(1))
                .step_by(2)
                .map(|i| vec![groups[i][0].clone(), groups[i + 1][0].clone()])
                .collect()
        } else {
            groups
        };
        let blocks: Vec<CaptionBlock> = turns
            .into_iter()
            .filter_map(|texts| {
                if texts.len() < 2 {
                    return None;
                }
                let name = SpeakerMarkers::clean(&texts[0])?;
                if name.split_whitespace().count() > 5 {
                    return None;
                }
                Some(CaptionBlock {
                    name,
                    text: texts[1..].join(" "),
                })
            })
            .collect();
        if blocks.is_empty() {
            None
        } else {
            Some(blocks)
        }
    }

    pub fn is_captions_toggle(node: &AXNode, description: &str) -> bool {
        const ICONS: [&str; 3] = ["closed_caption", "closed_caption_off", "translate_cc"];
        description.to_lowercase().contains("caption")
            || node.texts().iter().any(|t| ICONS.contains(&t.as_str()))
    }
}

#[derive(Debug, Clone, Default)]
pub struct CaptionTracker {
    last: Vec<CaptionBlock>,
}

impl CaptionTracker {
    pub fn talking(&mut self, blocks: &[CaptionBlock]) -> Vec<String> {
        let start = blocks.len().saturating_sub(2);
        let changed: Vec<String> = blocks[start..]
            .iter()
            .filter(|b| !self.last.contains(b))
            .map(|b| b.name.clone())
            .collect();
        self.last = blocks.to_vec();
        let mut seen = HashSet::new();
        changed
            .into_iter()
            .filter(|name| name != "You" && seen.insert(name.clone()))
            .collect()
    }
}

#[derive(Debug, Clone)]
pub struct SpeakerMarkers {
    pub templates: Vec<String>,
}

impl SpeakerMarkers {
    const GENERIC_SUFFIXES: [&'static str; 4] =
        [" is speaking", ", speaking", " (speaking)", " is talking"];

    pub fn new(templates: Vec<String>) -> Self {
        Self { templates }
    }

    pub fn name(&self, label: &str) -> Option<String> {
        let label = label.trim();
        for template in &self.templates {
            let parts: Vec<&str> = template.split("%@").collect();
            if parts.len() != 2 {
                continue;
            }
            let (prefix, suffix) = (parts[0], parts[1]);
            if label.len() > prefix.len() + suffix.len()
                && label.starts_with(prefix)
                && label.ends_with(suffix)
            {
                let inner = &label[prefix.len()..label.len() - suffix.len()];
                return Self::clean(inner);
            }
        }
        let low = label.to_lowercase();
        for suffix in Self::GENERIC_SUFFIXES {
            if low.ends_with(suffix) {
                let inner = &label[..label.len() - suffix.len()];
                return Self::clean(inner);
            }
        }
        None
    }

    pub fn clean(raw: &str) -> Option<String> {
        let mut s = raw.trim();
        // Strip trailing parenthetical ` (You)`, ` (Host)`, etc.
        if let Some(close) = s.strip_suffix(')') {
            if let Some(open_idx) = close.rfind('(') {
                if !close[open_idx + 1..].contains('(') {
                    s = close[..open_idx].trim();
                }
            }
        }
        if s.is_empty() || s.chars().count() > 60 || Self::is_count_label(s) {
            return None;
        }
        Some(s.to_string())
    }

    fn is_count_label(s: &str) -> bool {
        let low = s.to_lowercase();
        let rest = low.strip_prefix('+').unwrap_or(&low);
        let digits_len = rest.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits_len == 0 {
            return false;
        }
        let tail = rest[digits_len..].trim_start();
        matches!(
            tail,
            "more" | "other" | "others" | "participant" | "participants"
        )
    }
}

pub struct SpeakerAttribution;

impl SpeakerAttribution {
    pub fn speaker(
        segment: &TranscriptSegment,
        timeline: &[SpeakerSample],
        slack: f64,
    ) -> Option<String> {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for sample in timeline {
            if sample.time >= segment.start - slack && sample.time <= segment.end + slack {
                for name in &sample.names {
                    *counts.entry(name.as_str()).or_insert(0) += 1;
                }
            }
        }
        counts
            .into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(a.0)))
            .map(|(k, _)| k.to_string())
    }
}

// MARK: - AudioInputDevice & AudioInputs

pub const TRANSPORT_BUILT_IN: u32 = u32::from_be_bytes(*b"bltn");
pub const TRANSPORT_AGGREGATE: u32 = u32::from_be_bytes(*b"grup");
pub const TRANSPORT_USB: u32 = u32::from_be_bytes(*b"usb ");
pub const TRANSPORT_CONTINUITY_WIRED: u32 = u32::from_be_bytes(*b"ccwd");
pub const TRANSPORT_CONTINUITY_WIRELESS: u32 = u32::from_be_bytes(*b"ccwl");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioInputDevice {
    pub id: u32,
    pub uid: String,
    pub name: String,
    pub transport: u32,
    pub is_running_somewhere: bool,
    pub is_default: bool,
}

impl AudioInputDevice {
    pub fn is_built_in(&self) -> bool {
        self.transport == TRANSPORT_BUILT_IN
    }
    pub fn is_aggregate(&self) -> bool {
        self.transport == TRANSPORT_AGGREGATE
    }
    pub fn is_continuity(&self) -> bool {
        self.transport == TRANSPORT_CONTINUITY_WIRED
            || self.transport == TRANSPORT_CONTINUITY_WIRELESS
    }
}

pub struct AudioInputs;

impl AudioInputs {
    pub fn preferred<'a>(
        devices: &'a [AudioInputDevice],
        prefer_running: bool,
        clamshell_closed: bool,
        current_device_id: Option<u32>,
        current_is_silent: bool,
        known_running: &HashSet<u32>,
    ) -> Option<&'a AudioInputDevice> {
        let is_hw_muted = |d: &AudioInputDevice| clamshell_closed && d.is_built_in();
        let best = |candidates: &[&'a AudioInputDevice]| -> Option<&'a AudioInputDevice> {
            candidates
                .iter()
                .copied()
                .find(|d| d.is_default)
                .or_else(|| {
                    candidates
                        .iter()
                        .copied()
                        .find(|d| !d.is_built_in() && !d.is_continuity())
                })
                .or_else(|| candidates.iter().copied().find(|d| !d.is_built_in()))
                .or_else(|| candidates.first().copied())
        };

        if let Some(curr_id) = current_device_id {
            if let Some(current) = devices.iter().find(|d| d.id == curr_id) {
                let other_active: Vec<&AudioInputDevice> = devices
                    .iter()
                    .filter(|d| {
                        d.is_running_somewhere
                            && d.id != current.id
                            && !is_hw_muted(d)
                            && !d.is_aggregate()
                    })
                    .collect();
                if is_hw_muted(current) {
                    if prefer_running {
                        if let Some(picked) = best(&other_active) {
                            return Some(picked);
                        }
                    }
                    if let Some(ext) = devices
                        .iter()
                        .find(|d| !d.is_built_in() && !d.is_continuity() && !d.is_aggregate())
                    {
                        return Some(ext);
                    }
                    return Some(current);
                }
                if current_is_silent {
                    if let Some(picked) = best(&other_active) {
                        return Some(picked);
                    }
                }
                if prefer_running {
                    let newly_active: Vec<&AudioInputDevice> = other_active
                        .into_iter()
                        .filter(|d| !known_running.contains(&d.id))
                        .collect();
                    if let Some(picked) = best(&newly_active) {
                        return Some(picked);
                    }
                }
                return Some(current);
            }
        }

        if prefer_running {
            let active: Vec<&AudioInputDevice> = devices
                .iter()
                .filter(|d| d.is_running_somewhere && !is_hw_muted(d) && !d.is_aggregate())
                .collect();
            if let Some(picked) = best(&active) {
                return Some(picked);
            }
        }
        let default_dev = devices.iter().find(|d| d.is_default);
        if let Some(def) = default_dev {
            if !is_hw_muted(def) {
                return Some(def);
            }
        }
        if let Some(ext) = devices
            .iter()
            .find(|d| !d.is_built_in() && !d.is_continuity() && !d.is_aggregate())
        {
            return Some(ext);
        }
        default_dev
            .or_else(|| {
                devices
                    .iter()
                    .find(|d| !d.is_continuity() && !d.is_aggregate())
            })
            .or_else(|| devices.first())
    }
}

// MARK: - MeetingTitler & MeetingSummarizer Prompts

pub struct MeetingTitler;

impl MeetingTitler {
    pub const THRESHOLDS: [usize; 2] = [120, 600];

    pub const SYSTEM: &'static str = "\
Write a short, specific title for a meeting from its transcript so far: three to six words, \
naming the main topic (for example \"Q3 launch timeline\" or \"Onboarding design review\"). \
Use the meeting's language. Output only the title: no quotes, no trailing punctuation.";

    pub fn from_notes(notes: &str) -> Option<String> {
        notes
            .split('\n')
            .find(|l| l.starts_with("# "))
            .and_then(|l| Self::clean(&l[2..]))
    }

    pub fn placeholder(platform: &str, _started_at: CfDate) -> String {
        if platform.is_empty() {
            "Untitled meeting".to_string()
        } else {
            format!("{platform} call")
        }
    }

    pub fn clean(raw: &str) -> Option<String> {
        let line = raw
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or_default();
        let trimmed = line
            .trim()
            .trim_matches(|c: char| "\"'“”‘’#*`".contains(c))
            .trim_matches(|c: char| ".!?".contains(c) || c.is_whitespace());
        if trimmed.is_empty() {
            return None;
        }
        let chars: Vec<char> = trimmed.chars().collect();
        if chars.len() > 80 {
            let prefix: String = chars[..80].iter().collect();
            Some(format!("{}…", prefix.trim_end()))
        } else {
            Some(trimmed.to_string())
        }
    }
}

pub struct MeetingSummarizer;

impl MeetingSummarizer {
    pub const SYSTEM: &'static str = "\
You write meeting notes from a machine-generated transcript.

Speakers: \"Me\" is the user, recorded from their microphone. Other lines are labeled with the \
participant the call app showed as talking, or \"Others\" when that wasn't available (which may \
be several people). Speaker labels can occasionally be wrong at turn boundaries.

The transcript can contain recognition errors. Infer the intended words when context makes \
them obvious, but never invent facts, decisions, or commitments that weren't said. When a \
Vocabulary line is given, it is the user's spelling of names and terms: use it for words that \
sound like one of them.

Write Markdown, in the language the meeting was held in:
# <a short, specific title for the meeting>
## Summary
Two to four sentences.
## Key points
## Decisions
## Action items
Use \"- [ ] Owner: task\", where Owner is \"Me\", a participant, or \"Unassigned\". When a \
Participants list is given, use those names exactly as spelled there; match a person \
mentioned in the transcript to the closest listed name. Use a name that isn't listed only \
when the transcript clearly names someone else.
## Open questions

Leave out any section that would be empty. Output only the notes.";

    pub const NOTE_SYSTEM: &'static str = "\
You turn a voice note into clean written notes. The transcript is machine-generated; it is \
one person (\"Me\") thinking aloud. Infer intended words when context makes them obvious, but \
never invent ideas, decisions, or commitments that weren't said. When a Vocabulary line is \
given, it is the user's spelling of names and terms: use it for words that sound like one of them.

Write Markdown, in the language of the note:
# <a short, specific title>
## Summary
Two to four sentences capturing the point.
## Key points
## Action items
Use \"- [ ] Me: task\" for things the speaker said they'd do.
## Open questions

Leave out any section that would be empty. Output only the notes.";

    pub fn input(meeting: &Meeting, vocabulary: &Vocabulary) -> String {
        let platform_suffix = if meeting.platform.is_empty() {
            String::new()
        } else {
            format!(" ({})", meeting.platform)
        };
        let participants_line = meeting
            .participants
            .as_ref()
            .filter(|p| !p.is_empty())
            .map(|p| format!("\nParticipants: {}", p.join(", ")))
            .unwrap_or_default();
        let vocab_line = vocabulary
            .prompt_line()
            .map(|l| format!("\n{l}"))
            .unwrap_or_default();
        format!(
            "Meeting: {}{}\nStarted: {}{}{}\n<transcript>\n{}\n</transcript>",
            meeting.title,
            platform_suffix,
            meeting.started_at.format_iso8601_utc(),
            participants_line,
            vocab_line,
            meeting.transcript_text()
        )
    }
}

// MARK: - Speaker Color Slots & Audio Level Bars

pub fn speaker_color_slot(name: &str, participants: &[String]) -> &'static str {
    const SLOTS: [&str; 5] = ["c0", "c1", "c2", "c3", "c4"];
    if name == "Me" {
        return "me";
    }
    if name.is_empty() || name == "Unassigned" || name == "Others" {
        return "unknown";
    }
    let idx = participants
        .iter()
        .position(|p| p == name)
        .unwrap_or_else(|| {
            // Deterministic string hash so unassigned participant names stay stable across runs.
            let mut h: usize = 5381;
            for b in name.bytes() {
                h = h.wrapping_mul(33).wrapping_add(b as usize);
            }
            h
        });
    SLOTS[idx % SLOTS.len()]
}

pub fn line_color_slot(line: &Line, participants: &[String]) -> &'static str {
    if line.speaker == Speaker::Me {
        return "me";
    }
    match &line.name {
        Some(name) => speaker_color_slot(name, participants),
        None => "unknown",
    }
}

pub fn participant_initials(name: &str) -> String {
    if name == "Me" {
        return "Me".to_string();
    }
    name.split_whitespace()
        .take(2)
        .filter_map(|w| w.chars().next())
        .collect::<String>()
        .to_uppercase()
}

/// Computes the 5 level-meter bar heights (in points, `4.0 ..= 20.0`) matching Swift `LevelMeter`.
pub fn level_meter_bars(level: f64) -> [f64; 5] {
    let clamped = level.clamp(0.0, 1.0);
    const WEIGHTS: [f64; 5] = [0.4, 0.7, 1.0, 0.65, 0.35];
    WEIGHTS.map(|w| 4.0 + 16.0 * clamped * w)
}
