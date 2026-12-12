#![allow(unused_imports)]
use crate::cfa_date::{CfDate, UpperUuid};
use crate::model::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;

// MARK: - HistoryEntry & UsageStats

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry {
    #[serde(default)]
    pub id: UpperUuid,
    pub date: CfDate,
    pub app: String,
    pub raw: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl HistoryEntry {
    pub fn new(
        date: CfDate,
        app: impl Into<String>,
        raw: impl Into<String>,
        text: Option<String>,
        error: Option<String>,
    ) -> Self {
        Self {
            id: UpperUuid::new_v4(),
            date,
            app: app.into(),
            raw: raw.into(),
            text,
            error,
        }
    }

    pub fn filter(entries: &[HistoryEntry], query: &str) -> Vec<HistoryEntry> {
        let q = query.trim();
        if q.is_empty() {
            return entries.to_vec();
        }
        let q_low = q.to_lowercase();
        entries
            .iter()
            .filter(|entry| {
                [
                    entry.text.as_deref().unwrap_or(""),
                    entry.raw.as_str(),
                    entry.app.as_str(),
                ]
                .iter()
                .any(|s| s.to_lowercase().contains(&q_low))
            })
            .cloned()
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UsageStats {
    pub words_dictated_today: usize,
    pub typing_minutes_saved_today: usize,
    pub meetings_today: usize,
    pub meeting_minutes_today: usize,
    pub meetings_needing_notes: usize,
    pub open_action_items: usize,
    pub my_open_action_items: usize,
}

impl UsageStats {
    pub const TYPING_WORDS_PER_MINUTE: f64 = 40.0;

    pub fn compute(history: &[HistoryEntry], meetings: &[Meeting], now: CfDate) -> Self {
        let mut stats = Self::default();
        for entry in history {
            if entry.error.is_none() && entry.date.is_same_local_day(now) {
                let text = entry.text.as_deref().unwrap_or(&entry.raw);
                stats.words_dictated_today += text.split_whitespace().count();
            }
        }
        stats.typing_minutes_saved_today =
            ((stats.words_dictated_today as f64) / Self::TYPING_WORDS_PER_MINUTE).round() as usize;
        for meeting in meetings {
            if meeting.started_at.is_same_local_day(now) {
                stats.meetings_today += 1;
                stats.meeting_minutes_today +=
                    (meeting.duration().unwrap_or(0.0) / 60.0).round().max(0.0) as usize;
            }
            if meeting.needs_notes() && !meeting.lines.is_empty() {
                stats.meetings_needing_notes += 1;
            }
            for item in meeting.action_items() {
                if !item.done {
                    stats.open_action_items += 1;
                    if item.is_mine() {
                        stats.my_open_action_items += 1;
                    }
                }
            }
        }
        stats
    }
}

// MARK: - DictionaryText, Vocabulary, DictionarySuggestions & CorrectionTracker

pub struct DictionaryText;

impl DictionaryText {
    pub fn terms(text: &str) -> Vec<String> {
        text.lines()
            .map(|l| l.trim_matches(|c: char| c == ' ' || c == '\t'))
            .filter(|l| !l.is_empty())
            .map(ToString::to_string)
            .collect()
    }

    pub fn adding(term: &str, text: &str) -> String {
        let term = term.trim();
        let mut existing = Self::terms(text);
        if term.is_empty()
            || existing
                .iter()
                .any(|e| e.eq_ignore_ascii_case(term) || e.to_lowercase() == term.to_lowercase())
        {
            return text.to_string();
        }
        existing.push(term.to_string());
        existing.join("\n")
    }

    pub fn removing(term: &str, text: &str) -> String {
        Self::terms(text)
            .into_iter()
            .filter(|e| e != term)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VocabCorrection {
    pub heard: String,
    pub meant: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Vocabulary {
    pub terms: Vec<String>,
    pub corrections: Vec<VocabCorrection>,
}

impl Vocabulary {
    pub fn parse(text: &str) -> Self {
        let mut vocab = Self::default();
        for line in DictionaryText::terms(text) {
            if let Some((arrow_pos, arrow_len)) = line
                .find("->")
                .map(|p| (p, 2))
                .or_else(|| line.find('→').map(|p| (p, '→'.len_utf8())))
            {
                let heard = line[..arrow_pos].trim();
                let meant = line[arrow_pos + arrow_len..].trim();
                if heard.is_empty() || meant.is_empty() {
                    continue;
                }
                vocab.corrections.push(VocabCorrection {
                    heard: heard.to_string(),
                    meant: meant.to_string(),
                });
                vocab.add_term(meant);
            } else {
                vocab.add_term(&line);
            }
        }
        vocab
    }

    fn add_term(&mut self, term: &str) {
        let low = term.to_lowercase();
        if !self.terms.iter().any(|t| t.to_lowercase() == low) {
            self.terms.push(term.to_string());
        }
    }

    pub fn apply(&self, text: &str) -> String {
        self.corrections.iter().fold(text.to_string(), |acc, corr| {
            replace_whole_word_case_insensitive(&acc, &corr.heard, &corr.meant)
        })
    }

    pub fn prompt_line(&self) -> Option<String> {
        if self.terms.is_empty() {
            return None;
        }
        let mut out = format!("Vocabulary: {}", self.terms.join(", "));
        if !self.corrections.is_empty() {
            let heard = self
                .corrections
                .iter()
                .map(|c| format!("\"{}\" → {}", c.heard, c.meant))
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str(&format!(" (often misheard: {heard})"));
        }
        Some(out)
    }
}

fn replace_whole_word_case_insensitive(text: &str, needle: &str, replacement: &str) -> String {
    let needle_chars: Vec<char> = needle.chars().collect();
    if needle_chars.is_empty() {
        return text.to_string();
    }
    let text_chars: Vec<(usize, char)> = text.char_indices().collect();
    let n = needle_chars.len();
    if text_chars.len() < n {
        return text.to_string();
    }
    let mut result = String::with_capacity(text.len());
    let mut i = 0;
    while i < text_chars.len() {
        let prev_ok = i == 0 || !text_chars[i - 1].1.is_alphanumeric();
        if prev_ok && i + n <= text_chars.len() {
            let next_ok = i + n == text_chars.len() || !text_chars[i + n].1.is_alphanumeric();
            if next_ok
                && (0..n).all(|k| {
                    text_chars[i + k]
                        .1
                        .to_lowercase()
                        .eq(needle_chars[k].to_lowercase())
                })
            {
                result.push_str(replacement);
                i += n;
                continue;
            }
        }
        result.push(text_chars[i].1);
        i += 1;
    }
    result
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    pub word: String,
    pub count: usize,
    #[serde(rename = "lastSeen")]
    pub last_seen: CfDate,
}

impl Suggestion {
    pub fn id(&self) -> String {
        self.word.to_lowercase()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StoredSuggestions {
    pub suggestions: Vec<Suggestion>,
    pub dismissed: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct DictionarySuggestionsState {
    pub all: Vec<Suggestion>,
    pub dismissed: HashSet<String>,
}

impl DictionarySuggestionsState {
    pub const THRESHOLD: usize = 2;

    pub fn from_stored(stored: StoredSuggestions) -> Self {
        Self {
            all: stored.suggestions,
            dismissed: stored.dismissed.into_iter().collect(),
        }
    }

    pub fn to_stored(&self) -> StoredSuggestions {
        let mut dismissed: Vec<String> = self.dismissed.iter().cloned().collect();
        dismissed.sort();
        StoredSuggestions {
            suggestions: self.all.clone(),
            dismissed,
        }
    }

    pub fn ready(&self) -> Vec<Suggestion> {
        let mut list: Vec<Suggestion> = self
            .all
            .iter()
            .filter(|s| s.count >= Self::THRESHOLD)
            .cloned()
            .collect();
        list.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| b.last_seen.cmp(&a.last_seen))
        });
        list
    }

    pub fn record(&mut self, words: &[String], dictionary: &[String], now: CfDate) {
        let known: HashSet<String> = dictionary.iter().map(|w| w.to_lowercase()).collect();
        for word in words {
            let key = word.to_lowercase();
            if known.contains(&key) || self.dismissed.contains(&key) {
                continue;
            }
            if let Some(existing) = self.all.iter_mut().find(|s| s.id() == key) {
                existing.count += 1;
                existing.last_seen = now;
            } else {
                self.all.push(Suggestion {
                    word: word.clone(),
                    count: 1,
                    last_seen: now,
                });
            }
        }
    }

    pub fn accept(&mut self, id_or_word: &str, dictionary_text: &mut String) {
        let key = id_or_word.to_lowercase();
        let word = self
            .all
            .iter()
            .find(|s| s.id() == key)
            .map(|s| s.word.clone())
            .unwrap_or_else(|| id_or_word.to_string());
        *dictionary_text = DictionaryText::adding(&word, dictionary_text);
        self.all.retain(|s| s.id() != key);
    }

    pub fn dismiss(&mut self, id_or_word: &str) {
        let key = id_or_word.to_lowercase();
        self.dismissed.insert(key.clone());
        self.all.retain(|s| s.id() != key);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorrectionToken {
    pub word: String,
    pub key: String,
    pub ends_sentence: bool,
}

pub struct CorrectionTracker;

impl CorrectionTracker {
    pub fn tokens(text: &str) -> Vec<CorrectionToken> {
        text.split_whitespace()
            .filter_map(|raw| {
                let word = raw.trim_matches(|c: char| !c.is_alphanumeric());
                if word.is_empty() {
                    return None;
                }
                let ends_sentence = raw
                    .chars()
                    .last()
                    .is_some_and(|c| matches!(c, '.' | '!' | '?'));
                Some(CorrectionToken {
                    word: word.to_string(),
                    key: word.to_lowercase(),
                    ends_sentence,
                })
            })
            .collect()
    }

    pub fn anchor(before: &str) -> String {
        let chars: Vec<char> = before.chars().collect();
        let start = chars.len().saturating_sub(60);
        chars[start..].iter().collect()
    }

    pub fn ends_sentence(anchor: &str) -> bool {
        let trimmed = anchor.trim_matches(|c: char| c == ' ' || c == '\t');
        match trimmed.chars().last() {
            None => true,
            Some(last) => matches!(last, '.' | '!' | '?' | '\n'),
        }
    }

    pub fn region(field: &str, anchor: &str, pasted_word_count: usize) -> Option<String> {
        let limit = pasted_word_count * 2 + 5;
        let trimmed_anchor = anchor.trim();
        if trimmed_anchor.is_empty() {
            return Some(
                field
                    .split_whitespace()
                    .take(limit.max(400))
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
        let anchor_chars: Vec<char> = trimmed_anchor.chars().collect();
        let mut lengths = Vec::new();
        for l in [60usize, 30, 15] {
            let clamped = l.min(anchor_chars.len());
            if !lengths.contains(&clamped) {
                lengths.push(clamped);
            }
        }
        for len in lengths {
            let suffix: String = anchor_chars[anchor_chars.len() - len..].iter().collect();
            if let Some(pos) = field.rfind(&suffix) {
                let after = &field[pos + suffix.len()..];
                return Some(
                    after
                        .split_whitespace()
                        .take(limit)
                        .collect::<Vec<_>>()
                        .join(" "),
                );
            }
        }
        None
    }

    pub fn corrections(pasted: &str, current: &str, starts_sentence: bool) -> Vec<String> {
        let old = Self::tokens(pasted);
        let new = Self::tokens(current);
        if old.is_empty() || new.is_empty() {
            return Vec::new();
        }
        let old_keys: Vec<String> = old.iter().map(|t| t.key.clone()).collect();
        let new_keys: Vec<String> = new.iter().map(|t| t.key.clone()).collect();
        let pairs = Self::lcs(&old_keys, &new_keys);
        if old.len() > 3 && (pairs.len() as f64) / (old.len() as f64) < 0.5 {
            return Vec::new();
        }
        let mut found: Vec<(usize, String)> = Vec::new();
        let mut oi = 0usize;
        let mut ni = 0usize;
        let mut walk = pairs;
        walk.push((old.len(), new.len()));
        for (mo, mn) in walk {
            let removed = &old[oi..mo];
            let typed = &new[ni..mn];
            if !removed.is_empty() && !typed.is_empty() {
                found.extend(Self::fixes(removed, typed, ni, &new, starts_sentence));
            }
            if mo < old.len()
                && mn < new.len()
                && old[mo].word != new[mn].word
                && Self::is_casing_term(&new[mn].word)
            {
                found.push((mn, new[mn].word.clone()));
            }
            oi = mo + 1;
            ni = mn + 1;
        }
        found.sort_by_key(|(idx, _)| *idx);
        let mut seen = HashSet::new();
        found
            .into_iter()
            .map(|(_, w)| w)
            .filter(|w| seen.insert(w.to_lowercase()))
            .collect()
    }

    fn fixes(
        removed: &[CorrectionToken],
        typed: &[CorrectionToken],
        typed_start: usize,
        new_all: &[CorrectionToken],
        starts_sentence: bool,
    ) -> Vec<(usize, String)> {
        let mut results = Vec::new();
        let mut next = 0usize;
        let mut r = 0usize;
        while r < removed.len() {
            let single = &removed[r].key;
            let joined = if r + 1 < removed.len() {
                Some(format!("{}{}", single, removed[r + 1].key))
            } else {
                None
            };
            let mut matched = false;
            for (t_offset, candidate) in typed.iter().enumerate().skip(next) {
                let index = typed_start + t_offset;
                let at_sentence_start = if index == 0 {
                    starts_sentence
                } else {
                    new_all[index - 1].ends_sentence
                };
                if let Some(j) = &joined {
                    if &candidate.key.replace('-', "") == j
                        && Self::is_term(&candidate.word, at_sentence_start)
                    {
                        results.push((index, candidate.word.clone()));
                        next = t_offset + 1;
                        r += 2;
                        matched = true;
                        break;
                    }
                }
                if &candidate.key != single
                    && Self::similar(single, &candidate.key)
                    && Self::is_term(&candidate.word, at_sentence_start)
                {
                    results.push((index, candidate.word.clone()));
                    next = t_offset + 1;
                    r += 1;
                    matched = true;
                    break;
                }
            }
            if !matched {
                r += 1;
            }
        }
        results
    }

    pub fn is_term(word: &str, at_sentence_start: bool) -> bool {
        if !word.chars().any(char::is_alphabetic) {
            return false;
        }
        if word.chars().any(char::is_numeric) {
            return true;
        }
        if word.chars().skip(1).any(char::is_uppercase) {
            return true;
        }
        !at_sentence_start && word.chars().next().is_some_and(char::is_uppercase)
    }

    pub fn is_casing_term(word: &str) -> bool {
        word.chars().any(char::is_alphabetic)
            && (word.chars().skip(1).any(char::is_uppercase) || word.chars().any(char::is_numeric))
    }

    pub fn similar(a: &str, b: &str) -> bool {
        let distance = Self::levenshtein(a, b);
        let longest = a.chars().count().max(b.chars().count());
        longest > 0 && distance <= 2.max(longest / 2) && distance < longest
    }

    pub fn levenshtein(a: &str, b: &str) -> usize {
        let ac: Vec<char> = a.chars().collect();
        let bc: Vec<char> = b.chars().collect();
        if ac.is_empty() {
            return bc.len();
        }
        if bc.is_empty() {
            return ac.len();
        }
        let mut prev: Vec<usize> = (0..=bc.len()).collect();
        for i in 1..=ac.len() {
            let mut row = vec![0usize; bc.len() + 1];
            row[0] = i;
            for j in 1..=bc.len() {
                let cost = usize::from(ac[i - 1] != bc[j - 1]);
                row[j] = (prev[j] + 1).min(row[j - 1] + 1).min(prev[j - 1] + cost);
            }
            prev = row;
        }
        prev[bc.len()]
    }

    pub fn lcs(a: &[String], b: &[String]) -> Vec<(usize, usize)> {
        if a.is_empty() || b.is_empty() {
            return Vec::new();
        }
        let mut table = vec![vec![0usize; b.len() + 1]; a.len() + 1];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                table[i][j] = if a[i] == b[j] {
                    table[i + 1][j + 1] + 1
                } else {
                    table[i + 1][j].max(table[i][j + 1])
                };
            }
        }
        let mut pairs = Vec::new();
        let (mut i, mut j) = (0usize, 0usize);
        while i < a.len() && j < b.len() {
            if a[i] == b[j] {
                pairs.push((i, j));
                i += 1;
                j += 1;
            } else if table[i + 1][j] >= table[i][j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
        pairs
    }
}
