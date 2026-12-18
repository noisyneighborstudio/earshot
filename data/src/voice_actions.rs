//! Voice commands (`VoiceAction`), phrase matching & URL template filling, keystrokes,
//! `ActionLibrary`, `CommandMatcher`, `ClaudeRouter`, and `LearningCandidates`.

use crate::cfa_date::CfDate;
use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

// MARK: - Unicode Folding (Case + Diacritic + Width)

/// Folds case, Latin/common diacritics, and fullwidth ASCII while preserving punctuation.
pub fn fold_unicode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        // Skip combining diacritical marks (NFD decomposed accents).
        if matches!(
            ch as u32,
            0x0300..=0x036F
                | 0x1AB0..=0x1AFF
                | 0x1DC0..=0x1DFF
                | 0x20D0..=0x20FF
                | 0xFE20..=0xFE2F
        ) {
            continue;
        }
        // Width folding: fullwidth ASCII `!`..`~` and ideographic space.
        let ch = match ch as u32 {
            0x3000 => ' ',
            code @ 0xFF01..=0xFF5E => char::from_u32(code - 0xFEE0).unwrap_or(ch),
            _ => ch,
        };
        for low in ch.to_lowercase() {
            match fold_precomposed_latin(low) {
                Some(ascii) => out.push_str(ascii),
                None => out.push(low),
            }
        }
    }
    out
}

fn fold_precomposed_latin(ch: char) -> Option<&'static str> {
    Some(match ch {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'ǎ' => "a",
        'æ' => "ae",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'ď' | 'đ' | 'ð' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' | 'ħ' => "h",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' | 'ǐ' => "i",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' | 'ǒ' => "o",
        'œ' => "oe",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
        'ß' => "ss",
        'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' | 'ǔ' => "u",
        'ŵ' => "w",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        _ => return None,
    })
}

/// Case-insensitive fnmatch-style glob (`*` matches any sequence including `/`, `?` matches one char).
pub fn glob_match_case_insensitive(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

// MARK: - VoiceAction

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ActionScope {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionStep {
    OpenApp(String),
    OpenUrl(String),
    Keystroke(String),
    Menu(Vec<String>),
    Shortcut(String),
    Type(String),
    ClickControl(String),
    ExpectControl(String),
    WaitForControl(String),
    #[serde(skip)]
    Choose(u32),
    #[serde(skip)]
    Mark(String),
    #[serde(skip)]
    Pointer(String),
    #[serde(skip)]
    Capture {
        display: bool,
        seconds: u8,
        region: Option<[u16; 4]>,
    },
    Wait(#[serde(deserialize_with = "wait_millis")] u64),
    #[serde(skip)]
    Scroll(String),
    #[serde(skip)]
    Folder(String),
}

fn wait_millis<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Millis {
        Number(u64),
        Text(String),
    }
    match Millis::deserialize(d)? {
        Millis::Number(n) => Ok(n),
        Millis::Text(t) => t.parse().map_err(serde::de::Error::custom),
    }
}

impl ActionStep {
    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::OpenApp(_) => "open_app",
            Self::OpenUrl(_) => "open_url",
            Self::Keystroke(_) => "keystroke",
            Self::Menu(_) => "menu",
            Self::Shortcut(_) => "shortcut",
            Self::Type(_) => "type",
            Self::ClickControl(_) => "click_control",
            Self::WaitForControl(_) => "wait_for_control",
            Self::ExpectControl(_) => "expect_control",
            Self::Choose(_) => "choose",
            Self::Mark(_) => "mark",
            Self::Pointer(_) => "pointer",
            Self::Capture { .. } => "capture",
            Self::Wait(_) => "wait",
            Self::Scroll(_) => "scroll",
            Self::Folder(_) => "folder",
        }
    }

    pub fn raw_value_string(&self) -> String {
        match self {
            Self::OpenApp(v) | Self::OpenUrl(v) | Self::Keystroke(v) | Self::Shortcut(v) => {
                v.clone()
            }
            Self::Wait(ms) => ms.to_string(),
            Self::Choose(n) => n.to_string(),
            Self::Capture { .. } => self.describe(),
            Self::Pointer(name)
            | Self::Mark(name)
            | Self::ClickControl(name)
            | Self::WaitForControl(name)
            | Self::ExpectControl(name) => name.clone(),
            Self::Type(v) | Self::Scroll(v) | Self::Folder(v) => v.clone(),
            Self::Menu(path) => path.join(" › "),
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::OpenApp(app) => format!("Open {app}"),
            Self::OpenUrl(url) => format!("Open {url}"),
            Self::Keystroke(keys) => {
                let sym = Keystroke::parse(keys)
                    .map(|k| k.symbols())
                    .unwrap_or_else(|| keys.clone());
                format!("Press {sym}")
            }
            Self::Menu(path) => path.join(" › "),
            Self::Wait(ms) => format!("Wait {ms} ms"),
            Self::ClickControl(name) => format!("Click {name}"),
            Self::Choose(n) => format!("Click {n}"),
            Self::Capture {
                display,
                seconds,
                region,
            } => {
                let source = if *display {
                    "entire display containing the window"
                } else {
                    "focused window"
                };
                if let Some([x, y, w, h]) = region {
                    format!(
                        "Copy {w}×{h} pixels at ({x}, {y}) in the {source}. Replaces clipboard."
                    )
                } else if *seconds == 0 {
                    format!("Copy {source}. Replaces clipboard.")
                } else {
                    format!("Record {source} silently for {seconds} s. Save MP4 to Movies.")
                }
            }
            Self::Pointer(kind) => format!("{kind} at the pointer"),
            Self::Mark(name) => format!("Point to {name}"),
            Self::WaitForControl(name) => format!("Wait for {name}"),
            Self::ExpectControl(name) => format!("Expect {name}"),
            Self::Type(text) => format!("Type {text:?}"),
            Self::Scroll(direction) => format!("Scroll {direction}"),
            Self::Folder(name) => format!("Open {name}"),
            Self::Shortcut(name) => format!("Run shortcut “{name}”"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceAction {
    pub name: String,
    #[serde(default)]
    pub say: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub learned: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<ActionScope>,
    pub steps: Vec<ActionStep>,
}

impl VoiceAction {
    pub fn new(
        name: impl Into<String>,
        say: Vec<String>,
        learned: Vec<String>,
        when: Option<ActionScope>,
        steps: Vec<ActionStep>,
    ) -> Self {
        Self {
            name: name.into(),
            say,
            learned,
            when,
            steps,
        }
    }

    pub fn phrases(&self) -> Vec<String> {
        let mut all = self.say.clone();
        all.extend(self.learned.iter().cloned());
        all
    }

    pub fn is_learned(&self) -> bool {
        self.say.is_empty() && !self.learned.is_empty()
    }

    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if self.name.trim().is_empty() {
            problems.push("`name` is empty.".to_string());
        }
        let all_phrases = self.phrases();
        if all_phrases.is_empty() {
            problems.push("`say` needs at least one phrase.".to_string());
        }
        if self.steps.is_empty() {
            problems.push("`steps` needs at least one step.".to_string());
        }
        for phrase in &all_phrases {
            if Phrase::parse(phrase).literal().is_empty() {
                problems.push(format!("Phrase \"{phrase}\" has no words to match."));
            }
        }
        let mut params: HashSet<String> =
            ["url".to_string(), "app".to_string()].into_iter().collect();
        for phrase in &all_phrases {
            for p in Phrase::parse(phrase).parameters() {
                params.insert(p);
            }
        }
        for step in &self.steps {
            if step.raw_value_string().trim().is_empty() {
                problems.push("A step needs a value.".into());
            }
            match step {
                ActionStep::Wait(ms) if !(1..=5000).contains(ms) => {
                    problems.push("Wait must be 1–5000 ms.".into())
                }
                ActionStep::OpenUrl(template) | ActionStep::Type(template) => {
                    for placeholder in Phrase::placeholders(template) {
                        if !params.contains(&placeholder) {
                            problems.push(format!(
                                "{{{placeholder}}} in {template} isn't captured by any phrase."
                            ));
                        }
                    }
                }
                ActionStep::Keystroke(keys) if Keystroke::parse(keys).is_none() => {
                    problems.push(format!("Keystroke \"{keys}\" isn't recognized."));
                }
                _ => {}
            }
        }
        if let Some(when) = &self.when {
            if when.app.as_deref() == Some("") || when.url.as_deref() == Some("") {
                problems.push("`when` has an empty value.".to_string());
            }
        }
        problems
    }

    pub fn specificity(&self) -> usize {
        let app_s = usize::from(self.when.as_ref().and_then(|w| w.app.as_ref()).is_some());
        let url_s = usize::from(self.when.as_ref().and_then(|w| w.url.as_ref()).is_some());
        app_s + url_s
    }

    pub fn applies(&self, bundle_id: &str, url: Option<&str>) -> bool {
        if let Some(when) = &self.when {
            if let Some(app) = &when.app {
                if !app.eq_ignore_ascii_case(bundle_id)
                    && app.to_lowercase() != bundle_id.to_lowercase()
                {
                    return false;
                }
            }
            if let Some(pattern) = &when.url {
                let Some(u) = url else {
                    return false;
                };
                if !glob_match_case_insensitive(pattern, u) {
                    return false;
                }
            }
        }
        true
    }

    pub fn overlaps(&self, other: &VoiceAction) -> bool {
        if self.specificity() != other.specificity() {
            return false;
        }
        let self_app = self
            .when
            .as_ref()
            .and_then(|w| w.app.as_ref())
            .map(|s| s.to_lowercase());
        let other_app = other
            .when
            .as_ref()
            .and_then(|w| w.app.as_ref())
            .map(|s| s.to_lowercase());
        let self_url = self.when.as_ref().and_then(|w| w.url.as_ref());
        let other_url = other.when.as_ref().and_then(|w| w.url.as_ref());
        self_app == other_app && self_url == other_url
    }

    pub fn match_utterance(&self, utterance: &str) -> Option<HashMap<String, String>> {
        let normalized = Phrase::normalize(utterance);
        for phrase in self.phrases() {
            let pattern = Phrase::parse(&phrase);
            if let Some(mut params) = pattern.match_normalized(&normalized) {
                if self.steps.iter().any(|s| matches!(s, ActionStep::Type(_))) {
                    pattern.restore_literals(utterance, &mut params);
                }
                return Some(params);
            }
        }
        None
    }
}

// MARK: - Phrase

#[derive(Debug, Clone, PartialEq, Eq)]
enum PhraseToken {
    Word(String),
    Param(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phrase {
    tokens: Vec<PhraseToken>,
}

/// Foundation `CharacterSet.urlQueryAllowed` minus `&=+?#`:
/// Allowed unencoded: `A-Z a-z 0-9 - . _ ~ ! $ ' ( ) * , ; : @ /`.
const URL_QUERY_VALUE_ENCODE_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'&')
    .add(b'+')
    .add(b'<')
    .add(b'=')
    .add(b'>')
    .add(b'?')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

impl Phrase {
    pub fn parse(text: &str) -> Self {
        let mut tokens = Vec::new();
        for word in text.split(' ').filter(|w| !w.is_empty()) {
            if word.starts_with('{') && word.ends_with('}') && word.chars().count() > 2 {
                tokens.push(PhraseToken::Param(word[1..word.len() - 1].to_string()));
            } else {
                for norm in Self::normalize(word).split(' ').filter(|w| !w.is_empty()) {
                    tokens.push(PhraseToken::Word(norm.to_string()));
                }
            }
        }
        Self { tokens }
    }

    pub fn parameters(&self) -> Vec<String> {
        self.tokens
            .iter()
            .filter_map(|t| match t {
                PhraseToken::Param(name) => Some(name.clone()),
                PhraseToken::Word(_) => None,
            })
            .collect()
    }

    pub fn literal(&self) -> String {
        self.tokens
            .iter()
            .filter_map(|t| match t {
                PhraseToken::Word(w) => Some(w.as_str()),
                PhraseToken::Param(_) => None,
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn sample(&self) -> String {
        self.tokens
            .iter()
            .map(|t| match t {
                PhraseToken::Word(w) => w.as_str(),
                PhraseToken::Param(_) => "x",
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    // Only use normalization to find word boundaries. Never reconstruct
    // literal values from the folded words or substitute a second time.
    fn restore_literals(&self, raw: &str, params: &mut HashMap<String, String>) {
        let mut spans: Vec<(usize, usize)> = Vec::new();
        let mut inside = false;
        for (start, c) in raw.char_indices() {
            let folded = fold_unicode(&c.to_string());
            if folded.is_empty() {
                continue;
            }
            if folded.chars().any(char::is_alphanumeric) {
                if !inside {
                    spans.push((start, start))
                }
                spans.last_mut().unwrap().1 = start + c.len_utf8();
                inside = true;
            } else {
                inside = false
            }
        }
        let mut offset = 0;
        for token in &self.tokens {
            match token {
                PhraseToken::Word(_) => offset += 1,
                PhraseToken::Param(key) => {
                    let Some(value) = params.get(key) else {
                        continue;
                    };
                    let end = offset + value.split_whitespace().count();
                    let start = if offset == 0 {
                        0
                    } else {
                        spans.get(offset - 1).map_or(raw.len(), |p| p.1)
                    };
                    let stop = spans.get(end).map_or(raw.len(), |p| p.0);
                    if let Some(slice) = raw.get(start..stop) {
                        let literal = slice.trim();
                        if Self::normalize(literal) == *value {
                            params.insert(key.clone(), literal.into());
                        }
                    }
                    offset = end;
                }
            }
        }
    }

    pub fn match_normalized(&self, normalized: &str) -> Option<HashMap<String, String>> {
        let words: Vec<&str> = normalized.split(' ').filter(|w| !w.is_empty()).collect();
        Self::match_slice(&self.tokens, &words, HashMap::new())
    }

    fn match_slice(
        tokens: &[PhraseToken],
        words: &[&str],
        bound: HashMap<String, String>,
    ) -> Option<HashMap<String, String>> {
        let Some((first, rest_tokens)) = tokens.split_first() else {
            return words.is_empty().then_some(bound);
        };
        match first {
            PhraseToken::Word(word) => {
                let (first_word, rest_words) = words.split_first()?;
                if *first_word != word {
                    return None;
                }
                Self::match_slice(rest_tokens, rest_words, bound)
            }
            PhraseToken::Param(name) => {
                if words.is_empty() {
                    return None;
                }
                for end in 1..=words.len() {
                    let mut next = bound.clone();
                    next.insert(name.clone(), words[..end].join(" "));
                    if let Some(res) = Self::match_slice(rest_tokens, &words[end..], next) {
                        return Some(res);
                    }
                }
                None
            }
        }
    }

    pub fn normalize(text: &str) -> String {
        let folded = fold_unicode(text);
        folded
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { ' ' })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn placeholders(template: &str) -> Vec<String> {
        let mut out = Vec::new();
        let bytes = template.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'{' {
                if let Some(rel_end) = template[i + 1..].find('}') {
                    let inner = &template[i + 1..i + 1 + rel_end];
                    let mut chars = inner.chars();
                    if let Some(first) = chars.next() {
                        if (first.is_ascii_alphabetic() || first == '_')
                            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
                        {
                            out.push(inner.to_string());
                            i += rel_end + 2;
                            continue;
                        }
                    }
                }
            }
            i += 1;
        }
        out
    }

    pub fn fill(template: &str, values: &HashMap<String, String>) -> String {
        let mut result = template.to_string();
        for (name, value) in values {
            let encoded = utf8_percent_encode(value, URL_QUERY_VALUE_ENCODE_SET).to_string();
            result = result.replace(&format!("{{{name}}}"), &encoded);
        }
        result
    }
}

// MARK: - Keystroke

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum KeyModifier {
    Control,
    Option,
    Shift,
    Command,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keystroke {
    pub modifiers: HashSet<KeyModifier>,
    pub key: String,
}

impl Keystroke {
    pub fn is_named_key(key: &str) -> bool {
        matches!(
            key,
            "return"
                | "tab"
                | "space"
                | "escape"
                | "delete"
                | "pageup"
                | "pagedown"
                | "home"
                | "end"
                | "left"
                | "right"
                | "up"
                | "down"
                | "f1"
                | "f2"
                | "f3"
                | "f4"
                | "f5"
                | "f6"
                | "f7"
                | "f8"
                | "f9"
                | "f10"
                | "f11"
                | "f12"
        )
    }

    pub fn parse(text: &str) -> Option<Self> {
        if text.trim().ends_with('+') {
            return None;
        }
        let parts: Vec<String> = text
            .to_lowercase()
            .split('+')
            .map(|p| p.trim().to_string())
            .collect();
        let last = parts.last()?;
        if last.is_empty() {
            return None;
        }
        let mut modifiers = HashSet::new();
        for part in &parts[..parts.len() - 1] {
            match part.as_str() {
                "cmd" | "command" | "⌘" => {
                    modifiers.insert(KeyModifier::Command);
                }
                "shift" | "⇧" => {
                    modifiers.insert(KeyModifier::Shift);
                }
                "opt" | "option" | "alt" | "⌥" => {
                    modifiers.insert(KeyModifier::Option);
                }
                "ctrl" | "control" | "⌃" => {
                    modifiers.insert(KeyModifier::Control);
                }
                _ => return None,
            }
        }
        let key = match last.as_str() {
            "enter" => "return".to_string(),
            "esc" => "escape".to_string(),
            "backspace" => "delete".to_string(),
            other => other.to_string(),
        };
        if key.chars().count() != 1 && !Self::is_named_key(&key) {
            return None;
        }
        Some(Self { modifiers, key })
    }

    pub fn symbols(&self) -> String {
        let mut s = String::new();
        for (m, sym) in [
            (KeyModifier::Control, "⌃"),
            (KeyModifier::Option, "⌥"),
            (KeyModifier::Shift, "⇧"),
            (KeyModifier::Command, "⌘"),
        ] {
            if self.modifiers.contains(&m) {
                s.push_str(sym);
            }
        }
        let key_sym = match self.key.as_str() {
            "return" => "↩".to_string(),
            "tab" => "⇥".to_string(),
            "space" => "Space".to_string(),
            "escape" => "⎋".to_string(),
            "delete" => "⌫".to_string(),
            "left" => "←".to_string(),
            "right" => "→".to_string(),
            "up" => "↑".to_string(),
            "down" => "↓".to_string(),
            other => other.to_uppercase(),
        };
        s.push_str(&key_sym);
        s
    }
}

// MARK: - ActionLibrary

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionEntry {
    pub file: PathBuf,
    pub action: VoiceAction,
    pub modified: CfDate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidActionFile {
    pub file: PathBuf,
    pub problem: String,
}

#[derive(Debug, Clone)]
pub struct ActionLibrary {
    pub directory: PathBuf,
}

impl ActionLibrary {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
        }
    }

    pub fn proposed_dir(&self) -> PathBuf {
        self.directory.join("Proposed")
    }

    pub fn slug_for_name(name: &str) -> String {
        let norm = Phrase::normalize(name).replace(' ', "-");
        let slug: String = norm.chars().take(48).collect();
        if slug.is_empty() {
            "action".to_string()
        } else {
            slug
        }
    }

    pub fn encode_pretty(action: &VoiceAction) -> Result<String, String> {
        let val = serde_json::to_value(action).map_err(|e| e.to_string())?;
        let sorted = sort_json_keys(val);
        serde_json::to_string_pretty(&sorted).map_err(|e| e.to_string())
    }

    pub fn load(&self, proposals: bool) -> (Vec<ActionEntry>, Vec<InvalidActionFile>) {
        let folder = if proposals {
            self.proposed_dir()
        } else {
            self.directory.clone()
        };
        let Ok(read_dir) = std::fs::read_dir(&folder) else {
            return (Vec::new(), Vec::new());
        };
        let mut files: Vec<PathBuf> = read_dir
            .filter_map(|e| e.ok().map(|d| d.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| !n.starts_with('.') && n.ends_with(".json"))
            })
            .collect();
        files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));

        let mut actions = Vec::new();
        let mut invalid = Vec::new();
        for file in files {
            match std::fs::read(&file) {
                Ok(bytes) => match serde_json::from_slice::<VoiceAction>(&bytes) {
                    Ok(action) => {
                        if let Some(problem) = action.problems().into_iter().next() {
                            invalid.push(InvalidActionFile { file, problem });
                        } else {
                            let modified = file_modified_cf_date(&file);
                            actions.push(ActionEntry {
                                file,
                                action,
                                modified,
                            });
                        }
                    }
                    Err(err) => {
                        invalid.push(InvalidActionFile {
                            file,
                            problem: describe_action_json_error(&err),
                        });
                    }
                },
                Err(err) => {
                    invalid.push(InvalidActionFile {
                        file,
                        problem: err.to_string(),
                    });
                }
            }
        }
        (actions, invalid)
    }

    pub fn propose(&self, action: &VoiceAction) -> Result<PathBuf, String> {
        self.create_in(action, &self.proposed_dir())
    }

    pub fn add(&self, action: &VoiceAction) -> Result<PathBuf, String> {
        self.create_in(action, &self.directory)
    }

    pub fn save(&self, action: &VoiceAction, file: &Path) -> Result<(), String> {
        if let Some(problem) = action.problems().into_iter().next() {
            return Err(problem);
        }
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = Self::encode_pretty(action)?;
        atomic_write(file, json.as_bytes())
    }

    fn create_in(&self, action: &VoiceAction, folder: &Path) -> Result<PathBuf, String> {
        if let Some(problem) = action.problems().into_iter().next() {
            return Err(problem);
        }
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        let base = Self::slug_for_name(&action.name);
        let mut file = folder.join(format!("{base}.json"));
        let mut n = 2usize;
        while file.exists() {
            file = folder.join(format!("{base}-{n}.json"));
            n += 1;
        }
        let json = Self::encode_pretty(action)?;
        atomic_write(&file, json.as_bytes())?;
        Ok(file)
    }

    pub fn approve(&self, proposal: &Path) -> Result<PathBuf, String> {
        std::fs::create_dir_all(&self.directory).map_err(|e| e.to_string())?;
        let file_name = proposal
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| "Invalid proposal filename.".to_string())?;
        let stem = proposal
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("action");
        let mut target = self.directory.join(file_name);
        let mut n = 2usize;
        while target.exists() {
            target = self.directory.join(format!("{stem}-{n}.json"));
            n += 1;
        }
        std::fs::rename(proposal, &target).map_err(|e| e.to_string())?;
        Ok(target)
    }

    pub fn collisions(action: &VoiceAction, approved: &[ActionEntry]) -> Vec<String> {
        let mut out = Vec::new();
        for existing in approved {
            if !existing.action.overlaps(action) {
                continue;
            }
            for phrase in action.phrases() {
                let new_p = Phrase::parse(&phrase);
                let hits = existing.action.match_utterance(&new_p.sample()).is_some()
                    || existing.action.phrases().iter().any(|ep| {
                        new_p
                            .match_normalized(&Phrase::parse(ep).sample())
                            .is_some()
                    });
                if hits {
                    out.push(format!("\"{phrase}\" ({})", existing.action.name));
                }
            }
        }
        out
    }
}

pub fn sort_json_keys(val: serde_json::Value) -> serde_json::Value {
    match val {
        serde_json::Value::Object(map) => {
            let mut btree = BTreeMap::new();
            for (k, v) in map {
                btree.insert(k, sort_json_keys(v));
            }
            let mut out = serde_json::Map::new();
            for (k, v) in btree {
                out.insert(k, v);
            }
            serde_json::Value::Object(out)
        }
        serde_json::Value::Array(arr) => {
            serde_json::Value::Array(arr.into_iter().map(sort_json_keys).collect())
        }
        other => other,
    }
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

fn file_modified_cf_date(path: &Path) -> CfDate {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Ok(meta) = std::fs::metadata(path) {
            if let Ok(modified) = meta.modified() {
                if let Ok(dur) = modified.duration_since(std::time::UNIX_EPOCH) {
                    return CfDate::from_unix_secs(dur.as_secs_f64());
                }
            }
        }
    }
    let _ = path;
    CfDate::DISTANT_PAST
}

pub fn describe_action_json_error(err: &serde_json::Error) -> String {
    let msg = err.to_string();
    if let Some(idx) = msg.find("missing field `") {
        let rest = &msg[idx + "missing field `".len()..];
        if let Some(end) = rest.find('`') {
            return format!("Missing `{}`.", &rest[..end]);
        }
    }
    msg
}

// MARK: - MenuItem, CommandMatcher, ClaudeRouter & LearningCandidates

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub path: Vec<String>,
    pub enabled: bool,
}

impl MenuItem {
    pub fn new(path: Vec<String>, enabled: bool) -> Self {
        Self { path, enabled }
    }
    pub fn title(&self) -> &str {
        self.path.last().map(String::as_str).unwrap_or("")
    }
    pub fn display(&self) -> String {
        self.path.join(" › ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandMatch {
    Action(VoiceAction, HashMap<String, String>),
    Menu(MenuItem),
    OpenApp {
        name: String,
        path: PathBuf,
    },
    OpenUrl {
        url: String,
        browser: Option<PathBuf>,
    },
}

pub struct CommandMatcher {
    pub actions: Vec<VoiceAction>,
    pub menu: Vec<MenuItem>,
    pub apps: HashMap<String, PathBuf>,
    pub bundle_id: String,
    pub url: Option<String>,
}

impl CommandMatcher {
    const OBJECTS: [&'static str; 9] = [
        "this",
        "it",
        "that",
        "this page",
        "this file",
        "the page",
        "the file",
        "page",
        "file",
    ];
    pub(crate) const OPEN_VERBS: [&'static str; 9] = [
        "open",
        "launch",
        "start",
        "switch to",
        "go to",
        "show",
        "visit",
        "browse to",
        "navigate to",
    ];
    const SITE_WORDS: [&'static str; 6] = [
        "the website",
        "website",
        "the site",
        "site",
        "the page",
        "page",
    ];
    const BROWSER_WORDS: [&'static str; 6] = [
        "the browser",
        "a browser",
        "my browser",
        "browser",
        "a new tab",
        "new tab",
    ];
    const TLDS: [&'static str; 18] = [
        "com", "org", "net", "io", "dev", "app", "ai", "co", "edu", "gov", "me", "us", "uk", "ca",
        "de", "fr", "studio", "tv",
    ];

    pub fn match_utterance(&self, utterance: &str) -> Option<CommandMatch> {
        let text = Phrase::normalize(utterance);
        if text.is_empty() {
            return None;
        }
        let mut applicable: Vec<&VoiceAction> = self
            .actions
            .iter()
            .filter(|a| a.applies(&self.bundle_id, self.url.as_deref()))
            .collect();
        applicable.sort_by_key(|a| std::cmp::Reverse(a.specificity()));

        for action in applicable.iter().copied().filter(|a| a.specificity() > 0) {
            if let Some(params) = action.match_utterance(utterance) {
                return Some(CommandMatch::Action(action.clone(), params));
            }
        }
        if let Some(item) = self.match_menu_item(&text) {
            return Some(CommandMatch::Menu(item));
        }
        for action in applicable.into_iter().filter(|a| a.specificity() == 0) {
            if let Some(params) = action.match_utterance(utterance) {
                return Some(CommandMatch::Action(action.clone(), params));
            }
        }
        self.match_built_in(&text)
    }

    fn match_menu_item(&self, text: &str) -> Option<MenuItem> {
        let mut candidates = vec![text.to_string()];
        for obj in Self::OBJECTS {
            let suffix = format!(" {obj}");
            if let Some(stripped) = text.strip_suffix(&suffix) {
                candidates.push(stripped.to_string());
            }
        }
        let enabled: Vec<&MenuItem> = self.menu.iter().filter(|m| m.enabled).collect();
        for cand in &candidates {
            if let Some(item) = enabled
                .iter()
                .find(|m| Phrase::normalize(m.title()) == *cand)
            {
                return Some((*item).clone());
            }
        }
        enabled
            .into_iter()
            .find(|m| Phrase::normalize(&m.path.join(" ")) == text)
            .cloned()
    }

    fn match_built_in(&self, text: &str) -> Option<CommandMatch> {
        for verb in Self::OPEN_VERBS {
            let prefix = format!("{verb} ");
            let Some(rest) = text.strip_prefix(&prefix) else {
                continue;
            };
            let mut target = rest.to_string();
            let mut web = false;
            for sw in Self::SITE_WORDS {
                let sw_prefix = format!("{sw} ");
                if let Some(after) = target.strip_prefix(&sw_prefix) {
                    target = after.to_string();
                    web = true;
                    break;
                }
            }
            if let Some(in_idx) = target.rfind(" in ") {
                let site = target[..in_idx].to_string();
                let place = &target[in_idx + 4..];
                if Self::BROWSER_WORDS.contains(&place) {
                    target = site;
                    web = true;
                } else if let (Some(browser), Some(url)) = (self.apps.get(place), Self::site(&site))
                {
                    return Some(CommandMatch::OpenUrl {
                        url,
                        browser: Some(browser.clone()),
                    });
                }
            }
            if !web {
                if let Some(app_path) = self.apps.get(&target) {
                    return Some(CommandMatch::OpenApp {
                        name: target,
                        path: app_path.clone(),
                    });
                }
            }
            if let Some(url) = Self::site(&target) {
                return Some(CommandMatch::OpenUrl { url, browser: None });
            }
        }
        None
    }

    pub fn site(target: &str) -> Option<String> {
        let words: Vec<&str> = target
            .split(' ')
            .filter(|w| !w.is_empty() && *w != "dot")
            .collect();
        if words.len() < 2 {
            return None;
        }
        let tld = *words.last()?;
        if !Self::TLDS.contains(&tld) {
            return None;
        }
        let host = words.join(".").replace("www.", "");
        Some(format!("https://{host}"))
    }
}

pub use crate::voice_router::*;
