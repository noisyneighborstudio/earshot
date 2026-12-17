#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;

use crate::voice_actions::{ActionStep, CommandMatch, CommandMatcher, Keystroke, Phrase};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
#[path = "command_mac.rs"]
pub(crate) mod mac;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(PartialEq, Eq)]
enum Phase {
    Reading,
    Armed,
    Accepted,
}

struct Review {
    ticket: u64,
    deadline: Instant,
    phase: Phase,
}

pub(crate) struct Session {
    id: u64,
    deadline: Instant,
    cancelled: AtomicBool,
    review: Mutex<Option<Review>>,
    changed: Condvar,
}

impl Session {
    fn new() -> Self {
        Self {
            id: NEXT_ID.fetch_add(1, SeqCst),
            deadline: Instant::now() + Duration::from_secs(60),
            cancelled: false.into(),
            review: Mutex::new(None),
            changed: Condvar::new(),
        }
    }
    fn active(&self) -> bool {
        !self.cancelled.load(SeqCst) && Instant::now() < self.deadline
    }
    pub(crate) fn stop(&self) {
        self.cancelled.store(true, SeqCst);
        if let Ok(mut slot) = self.review.lock() {
            *slot = None;
        }
        self.changed.notify_all();
    }

    fn pending_ticket(&self, require_armed: bool) -> Option<u64> {
        let slot = self.review.lock().ok()?;
        let review = slot.as_ref()?;
        (self.active()
            && Instant::now() < review.deadline
            && review.phase != Phase::Accepted
            && (!require_armed || review.phase == Phase::Armed))
            .then_some(review.ticket)
    }

    fn advance(&self, ticket: u64, from: Phase, to: Phase) -> bool {
        let Ok(mut slot) = self.review.lock() else {
            return false;
        };
        let Some(review) = slot.as_mut() else {
            return false;
        };
        if review.ticket != ticket
            || review.phase != from
            || !self.active()
            || Instant::now() >= review.deadline
        {
            return false;
        }
        review.phase = to;
        self.changed.notify_one();
        true
    }

    fn arm(&self, ticket: u64) -> bool {
        self.advance(ticket, Phase::Reading, Phase::Armed)
    }

    fn approve(&self, ticket: u64) -> bool {
        self.advance(ticket, Phase::Armed, Phase::Accepted)
    }

    // Only the worker consumes an approval. UI and input callbacks can advance
    // its phase, but never hold this lock across a store, AppKit or AX call.
    fn request_approval(
        &self,
        show: impl FnOnce(u64),
        check: impl Fn() -> Result<(), String>,
    ) -> Result<(), String> {
        let ticket = NEXT_ID.fetch_add(1, SeqCst);
        let deadline = self.deadline.min(Instant::now() + Duration::from_secs(20));
        let lock = || self.review.lock().map_err(|_| "Approval unavailable.");
        {
            let mut slot = lock()?;
            if slot.is_some() || !self.active() {
                return Err("Cannot start review.".into());
            }
            *slot = Some(Review {
                ticket,
                deadline,
                phase: Phase::Reading,
            });
        }
        show(ticket);
        let mut slot = lock()?;
        let result = loop {
            let Some(review) = slot.as_ref() else {
                break Err("Stopped.".into());
            };
            if !self.active() || Instant::now() >= review.deadline {
                break Err("Approval expired.".into());
            }
            // If acceptance races a slow check, run one fresh check after it.
            let accepted = review.phase == Phase::Accepted;
            drop(slot);
            let checked = check();
            slot = lock()?;
            let Some(review) = slot.as_ref() else {
                break Err("Stopped.".into());
            };
            if !self.active() {
                break Err("Stopped.".into());
            }
            if Instant::now() >= review.deadline {
                break Err("Approval expired.".into());
            }
            if checked.is_err() || accepted {
                break checked;
            }
            let wait = review
                .deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(60));
            (slot, _) = self
                .changed
                .wait_timeout_while(slot, wait, |r| {
                    r.as_ref().is_some_and(|v| v.phase != Phase::Accepted)
                })
                .map_err(|_| "Approval unavailable.")?;
        };
        *slot = None;
        result
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Completed,
    Dispatched,
    Unverified(String),
    Cancelled,
    Blocked(String),
    Failed(String),
}
fn summarize(report: &[Outcome]) -> String {
    report
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let status = match r {
                Outcome::Completed => "Completed".into(),
                Outcome::Dispatched => "Sent · unverified".into(),
                Outcome::Unverified(reason) => format!("Sent · unverified — {reason}"),
                Outcome::Cancelled => "Stopped".into(),
                Outcome::Blocked(reason) => format!("Blocked — {reason}"),
                Outcome::Failed(reason) => format!("Failed — {reason}"),
            };
            format!("{}. {status}", i + 1)
        })
        .collect::<Vec<_>>()
        .join("   ")
}

trait Desktop {
    fn check(&self) -> Result<(), String>;
    fn prepare(&mut self, _: &ActionStep, _: &Session) -> Result<(), String> {
        self.check()
    }
    fn review(&mut self, step: &ActionStep, session: &Session, index: usize) -> Result<(), String>;
    fn dispatch(&mut self, step: &ActionStep, session: &Session) -> Result<(), String>;
    fn after_dispatch(&mut self, _: &Session) -> Outcome {
        Outcome::Dispatched
    }
    fn wait(&mut self, session: &Session, ms: u64) {
        let until = Instant::now() + Duration::from_millis(ms);
        while session.active() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn validate(step: &ActionStep) -> Result<(), String> {
    match step {
        ActionStep::Wait(1..=5000) | ActionStep::Mark(_) => Ok(()),
        ActionStep::Capture { seconds: 16.., .. } => Err("Clips must be 1–15 seconds.".into()),
        ActionStep::Wait(_) => Err("Wait must be 1–5000 ms.".into()),
        ActionStep::Keystroke(keys) if Keystroke::parse(keys).is_none() => {
            Err("Invalid key chord.".into())
        }
        ActionStep::OpenUrl(url)
            if !url
                .strip_prefix("https://")
                .or_else(|| url.strip_prefix("http://"))
                .is_some_and(|s| {
                    !s.starts_with(['/', '?', '#'])
                        && !s.is_empty()
                        && !s.contains(['\\', '@'])
                        && !s.contains(char::is_whitespace)
                }) =>
        {
            Err("Use an HTTP or HTTPS link.".into())
        }
        ActionStep::Type(text)
            if text.encode_utf16().count() > 1024 || text.contains(char::is_control) =>
        {
            Err("Use up to 1024 characters on one line.".into())
        }
        _ if step.raw_value_string().trim().is_empty()
            || step.raw_value_string().contains(char::is_control) =>
        {
            Err("Invalid command value.".into())
        }
        _ => Ok(()),
    }
}

fn run(
    session: &Session,
    desktop: &mut impl Desktop,
    steps: &[ActionStep],
    review_all: bool,
    mut progress: impl FnMut(&[Outcome]),
) -> Vec<Outcome> {
    let mut report = vec![];
    for (i, step) in steps.iter().enumerate() {
        let result = (|| {
            if !session.active() {
                return Outcome::Cancelled;
            }
            if let Err(e) = validate(step).and_then(|_| desktop.prepare(step, session)) {
                return Outcome::Blocked(e);
            }
            if let ActionStep::Wait(ms) = step {
                desktop.wait(session, *ms);
                return if session.active() {
                    Outcome::Completed
                } else {
                    Outcome::Cancelled
                };
            }
            if matches!(
                step,
                ActionStep::WaitForControl(_) | ActionStep::ExpectControl(_)
            ) {
                return if session.active() {
                    Outcome::Completed
                } else {
                    Outcome::Cancelled
                };
            }
            if review_all {
                if let Err(e) = desktop.review(step, session, i) {
                    return if session.active() {
                        Outcome::Blocked(e)
                    } else {
                        Outcome::Cancelled
                    };
                }
            }
            if let Err(e) = desktop.check() {
                return Outcome::Blocked(e);
            }
            if !session.active() {
                return Outcome::Cancelled;
            }
            match desktop.dispatch(step, session) {
                Ok(()) => desktop.after_dispatch(session),
                Err(e) => Outcome::Failed(e),
            }
        })();
        let ok = matches!(result, Outcome::Completed | Outcome::Dispatched);
        report.push(result);
        progress(&report);
        if !ok {
            break;
        }
    }
    report
}

fn catalog() -> &'static serde_json::Value {
    static DATA: OnceLock<serde_json::Value> = OnceLock::new();
    DATA.get_or_init(|| serde_json::from_str(include_str!("commands.en.json")).unwrap())
}

fn packs() -> &'static serde_json::Value {
    static PACKS: OnceLock<serde_json::Value> = OnceLock::new();
    PACKS.get_or_init(|| serde_json::from_str(include_str!("command_phrases.json")).unwrap())
}
// Match complete phrases only. Never rewrite a payload, saved name or target.
// A generated table keeps the speech forms aligned with the 48 badge limit.
fn badge_numbers() -> &'static std::collections::HashMap<String, u32> {
    static TABLE: OnceLock<std::collections::HashMap<String, u32>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = std::collections::HashMap::new();
        let small = [
            "zero",
            "one",
            "two",
            "three",
            "four",
            "five",
            "six",
            "seven",
            "eight",
            "nine",
            "ten",
            "eleven",
            "twelve",
            "thirteen",
            "fourteen",
            "fifteen",
            "sixteen",
            "seventeen",
            "eighteen",
            "nineteen",
        ];
        let tens = [
            "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
        ];
        let east_asian = |n: usize, digits: [&str; 10], ten: &str| {
            if n < 10 {
                return digits[n].to_string();
            }
            let first = if n < 20 { "" } else { digits[n / 10] };
            format!("{first}{ten}{}", digits[n % 10])
        };
        for n in 1usize..=99 {
            let english = if n < 20 {
                small[n].into()
            } else if n % 10 == 0 {
                tens[n / 10].into()
            } else {
                format!("{} {}", tens[n / 10], small[n % 10])
            };
            let korean = east_asian(
                n,
                ["", "일", "이", "삼", "사", "오", "육", "칠", "팔", "구"],
                "십",
            );
            let chinese = east_asian(
                n,
                ["", "一", "二", "三", "四", "五", "六", "七", "八", "九"],
                "十",
            );
            table.insert(format!("click {english}"), n as u32);
            for word in [korean, n.to_string()] {
                for gap in ["", " "] {
                    table.insert(format!("{word}{gap}번 클릭"), n as u32);
                }
            }
            for word in [chinese, n.to_string()] {
                for verb in ["点击", "點擊"] {
                    for gap in ["", " "] {
                        table.insert(format!("{verb}{gap}{word}"), n as u32);
                    }
                }
            }
        }
        table
    })
}

fn pack_enabled(selected: i32, pack: &str) -> bool {
    match selected {
        1 => false,
        2 => pack == "ko",
        3 => pack == "zh-Hans",
        4 => pack == "zh-Hant",
        _ => true,
    }
}
fn phrase_alias(raw: &str, selected: i32) -> Option<&'static str> {
    let normalized = Phrase::normalize(raw);
    packs()
        .as_object()?
        .iter()
        .filter(|(name, _)| pack_enabled(selected, name))
        .find_map(|(_, pack)| pack.get(&normalized)?.as_str())
}
fn is_stop(raw: &str) -> bool {
    matches!(Phrase::normalize(raw).as_str(), "stop" | "cancel")
        || phrase_alias(raw, 0) == Some("stop")
}

fn guide_for(selected: i32) -> Vec<String> {
    let mut list = vec![];
    for group in ["navigation", "browser", "editing"] {
        list.extend(catalog()[group].as_object().unwrap().keys().cloned());
    }
    list.extend(
        catalog()["examples"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap().to_owned()),
    );
    for (name, pack) in packs().as_object().unwrap() {
        if !pack_enabled(selected, name) {
            continue;
        }
        list.extend(pack.as_object().unwrap().keys().cloned());
    }
    list
}

fn browser(bundle: &str) -> bool {
    matches!(
        bundle,
        "com.apple.Safari"
            | "com.apple.SafariTechnologyPreview"
            | "com.google.Chrome"
            | "org.mozilla.firefox"
            | "com.microsoft.edgemac"
            | "com.brave.Browser"
            | "company.thebrowser.Browser"
    )
}

#[derive(Debug, PartialEq, Eq)]
#[repr(i32)]
enum KeyGroup {
    Navigation = 3,
    Browser = 4,
    Editing = 5,
}

struct Plan {
    // Only built-in keystrokes belong to the catalog. A saved command or
    // menu with the same phrase retains its own semantics and review policy.
    key_group: Option<KeyGroup>,
    steps: Vec<ActionStep>,
    navigation: bool,
}

fn plan(matcher: &CommandMatcher, raw: &str) -> Result<Plan, String> {
    plan_for(matcher, raw, 0)
}
fn plan_for(matcher: &CommandMatcher, raw: &str, selected: i32) -> Result<Plan, String> {
    plan_with_scroll(matcher, raw, selected, || None)
}
fn plan_with_scroll(
    matcher: &CommandMatcher,
    raw: &str,
    selected: i32,
    last_scroll: impl FnOnce() -> Option<String>,
) -> Result<Plan, String> {
    use ActionStep::*;
    let builtin_key = |keys: String, group, navigation| {
        Ok(Plan {
            key_group: Some(group),
            steps: vec![Keystroke(keys)],
            navigation,
        })
    };
    let text = Phrase::normalize(raw);
    let one = |step, navigation| {
        Ok(Plan {
            key_group: None,
            steps: vec![step],
            navigation,
        })
    };
    if is_stop(raw) || text == "approve" {
        return Err("Reserved command.".into());
    }
    if let Some(matched) = matcher.match_utterance(raw) {
        return match matched {
            CommandMatch::Menu(item) => one(Menu(item.path), false),
            CommandMatch::OpenApp { name, .. } => one(OpenApp(name), false),
            CommandMatch::OpenUrl { url, browser: None } => one(OpenUrl(url), false),
            CommandMatch::OpenUrl {
                browser: Some(_), ..
            } => Err("Open this link in the default browser instead.".into()),
            CommandMatch::Action(action, mut params) => {
                params.insert("app".into(), matcher.bundle_id.clone());
                params.insert("url".into(), matcher.url.clone().unwrap_or_default());
                let mut steps = action.steps;
                for step in &mut steps {
                    match step {
                        OpenUrl(t) => *t = Phrase::fill(t, &params),
                        Type(t) => {
                            // Substitute once. A supplied value is never reinterpreted as a template or a command.
                            let mut literal = String::new();
                            let mut rest = t.as_str();
                            while let Some((before, tail)) = rest.split_once('{') {
                                literal.push_str(before);
                                let (key, after) =
                                    tail.split_once('}').ok_or("Invalid text template.")?;
                                literal.push_str(params.get(key).ok_or("Missing literal input.")?);
                                rest = after;
                            }
                            literal.push_str(rest);
                            *t = literal;
                        }
                        _ => {}
                    }
                }
                Ok(Plan {
                    key_group: None,
                    steps,
                    navigation: false,
                })
            }
        };
    }
    // Localized aliases only enter the built-in library. They cannot
    // reinterpret a translated phrase as a saved command or menu item.
    let text = phrase_alias(raw, selected)
        .map(str::to_owned)
        .unwrap_or(text);
    let capture = |display, seconds, region| {
        one(
            Capture {
                display,
                seconds,
                region,
            },
            false,
        )
    };
    let lower = raw.trim().to_ascii_lowercase();
    let tokens = lower.split_whitespace().collect::<Vec<_>>();
    match tokens.as_slice() {
        ["copy", source @ ("window" | "display")] => return capture(*source == "display", 0, None),
        ["copy", "region", x, y, w, h] => {
            let [Ok(x), Ok(y), Ok(w), Ok(h)] = [x, y, w, h].map(|n| n.parse::<u16>()) else {
                return Err("Use x y width height in pixels.".into());
            };
            if w == 0 || h == 0 {
                return Err("Choose a nonempty region.".into());
            }
            return capture(false, 0, Some([x, y, w, h]));
        }
        ["record", source @ ("window" | "display"), n, "seconds" | "second"] => {
            let seconds = n
                .parse::<u8>()
                .ok()
                .filter(|s| (1..=15).contains(s))
                .ok_or("Clips must be 1–15 seconds.")?;
            return capture(*source == "display", seconds, None);
        }
        _ => {}
    }
    if matches!(
        text.as_str(),
        "click" | "double click" | "secondary click" | "right click"
    ) {
        return one(Pointer(text), false);
    }
    if text == "show numbers" {
        return one(Mark(String::new()), true);
    }
    if let Some(name) = text.strip_prefix("point to ") {
        return one(Mark(name.into()), true);
    }
    if let Some(&n) = badge_numbers().get(&text) {
        let allowed = if text.starts_with("click ") {
            true
        } else if text.starts_with("点击") {
            pack_enabled(selected, "zh-Hans")
        } else if text.starts_with("點擊") {
            pack_enabled(selected, "zh-Hant")
        } else {
            pack_enabled(selected, "ko")
        };
        if !allowed {
            return Err("This phrase pack is disabled.".into());
        }
        if n > 48 {
            return Err("Choose a visible number.".into());
        }
        return one(Choose(n), false);
    }
    if let Some(name) = text.strip_prefix("click ") {
        if name == "zero" {
            return Err("Choose a visible number.".into());
        }
        if let Ok(n) = name.parse::<u32>() {
            return if (1..=48).contains(&n) {
                one(Choose(n), false)
            } else {
                Err("Choose a visible number.".into())
            };
        }
        return one(ClickControl(name.into()), false);
    }
    if let Some((prefix, value)) = raw.split_once(' ') {
        if prefix.eq_ignore_ascii_case("type") {
            return one(Type(value.into()), false);
        }
        if prefix.eq_ignore_ascii_case("press") {
            return builtin_key(value.into(), KeyGroup::Editing, false);
        }
    }
    for (group, category) in [
        ("navigation", KeyGroup::Navigation),
        ("browser", KeyGroup::Browser),
        ("editing", KeyGroup::Editing),
    ] {
        if let Some(key) = catalog()[group][&text].as_str() {
            if group == "browser" && !browser(&matcher.bundle_id) {
                return Err("Switch to a supported browser.".into());
            }
            return builtin_key(
                key.into(),
                category,
                group == "navigation" || group == "browser" && key == "cmd+f",
            );
        }
    }
    if let Some(n) = text
        .strip_prefix("tab ")
        .and_then(|s| s.parse::<u8>().ok())
        .filter(|n| (1..=9).contains(n))
    {
        if browser(&matcher.bundle_id) {
            return builtin_key(format!("cmd+{n}"), KeyGroup::Browser, false);
        }
    }
    if text == "a little more" {
        return one(
            Scroll(last_scroll().ok_or("Scroll again to set a direction.")?),
            true,
        );
    }
    if let Some(dir @ ("up" | "down" | "left" | "right")) = text.strip_prefix("scroll ") {
        return one(Scroll(dir.into()), true);
    }
    if let Some(folder) = text.strip_prefix("open ") {
        for f in [
            "Desktop",
            "Documents",
            "Downloads",
            "Movies",
            "Music",
            "Pictures",
        ] {
            if folder.eq_ignore_ascii_case(f) {
                return one(Folder(f.into()), false);
            }
        }
    }
    Err("No local match. Check the guide or add a saved command.".into())
}

// This entry point deliberately has no Desktop. It is safe to use in setup
// without permissions, and cannot send practice text to the frontmost app.
#[derive(Default)]
pub(crate) struct Practice {
    pub status: String,
    pub sample: String,
    pub preview: String,
    review_until: Option<Instant>,
    shortcut_until: Option<Instant>,
}
impl Practice {
    pub fn cancel(&mut self) {
        self.preview.clear();
        self.review_until = None;
        self.shortcut_until = None;
    }
    pub fn rehearse(&mut self, shortcut: &str) {
        self.cancel();
        if shortcut.is_empty() {
            self.status = "Shortcut conflict. Choose a different shortcut in Ask Earshot.".into();
            return;
        }
        self.shortcut_until = Some(Instant::now() + Duration::from_secs(15));
        self.status = format!("Press {shortcut} within 15 seconds to test it here.");
    }
    pub fn shortcut_pressed(&mut self) -> bool {
        if self
            .shortcut_until
            .take()
            .is_some_and(|until| Instant::now() < until)
        {
            self.status = "Shortcut detected. No command started.".into();
            return true;
        }
        false
    }
    pub fn approve(&mut self, expected: &str) {
        let fresh = self
            .review_until
            .take()
            .is_some_and(|until| Instant::now() < until);
        if fresh && !expected.is_empty() && self.preview == expected {
            self.sample = std::mem::take(&mut self.preview);
            self.status = "Updated the practice field only.".into();
        } else {
            self.cancel();
            self.status = "Review expired. Try the practice command again.".into();
        }
    }
    pub fn simulate(&mut self, text: &str) -> String {
        self.cancel();
        if text.is_empty() {
            return "Try “find on page”, “point to Search”, then “type Hello” and Stop.".into();
        }
        if is_stop(text) {
            return "Stopped. The practice field is unchanged.".into();
        }
        let matcher = CommandMatcher {
            actions: vec![],
            menu: vec![],
            apps: Default::default(),
            bundle_id: "com.apple.Safari".into(),
            url: None,
        };
        match plan(&matcher, text) {
            Ok(p) => match p.steps.as_slice() {
                [ActionStep::Mark(name)] if name == "search" => "Search highlighted".into(),
                [step @ ActionStep::Type(literal)] => {
                    if let Err(error) = validate(step) {
                        return error;
                    }
                    self.preview = literal.clone();
                    self.review_until = Some(Instant::now() + Duration::from_secs(20));
                    "Review the simulated edit. Press Stop to cancel.".into()
                }
                [step] => match validate(step) {
                    Ok(()) => format!("Practice · {}", step.describe()),
                    Err(e) => e,
                },
                _ => "Choose a single command.".into(),
            },
            Err(e) => e,
        }
    }
}
