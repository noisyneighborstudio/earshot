//! Core domain models, meeting/action-item queries, vocabulary & correction tracking,
//! call detection & caption parsing, and audio input selection. Portable across native & Wasm.

use crate::cfa_date::{CfDate, UpperUuid};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;

// MARK: - Meeting, Line & ActionItem

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Speaker {
    Me,
    Others,
}

impl Speaker {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Me => "me",
            Self::Others => "others",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub speaker: Speaker,
    pub start: f64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Line {
    pub fn new(
        speaker: Speaker,
        start: f64,
        text: impl Into<String>,
        name: Option<String>,
    ) -> Self {
        Self {
            speaker,
            start,
            text: text.into(),
            name,
        }
    }

    pub fn label(&self) -> &str {
        if let Some(name) = &self.name {
            name.as_str()
        } else if self.speaker == Speaker::Me {
            "Me"
        } else {
            "Others"
        }
    }

    pub fn formatted(&self) -> String {
        format!(
            "[{}] {}: {}",
            Meeting::timestamp(self.start),
            self.label(),
            self.text
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MeetingKind {
    Meeting,
    Note,
}

impl MeetingKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Meeting => "meeting",
            Self::Note => "note",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptSegment {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

impl TranscriptSegment {
    pub fn new(start: f64, end: f64, text: impl Into<String>) -> Self {
        Self {
            start,
            end,
            text: text.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptUpdate {
    pub finals: String,
    pub volatile: String,
}

impl TranscriptUpdate {
    pub fn new(finals: impl Into<String>, volatile: impl Into<String>) -> Self {
        Self {
            finals: finals.into(),
            volatile: volatile.into(),
        }
    }

    pub fn display(&self) -> String {
        format!(
            "{}{}",
            self.finals,
            Spacing::join(&self.finals, &self.volatile)
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpeakerSample {
    pub time: f64,
    pub names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meeting {
    #[serde(default)]
    pub id: UpperUuid,
    pub title: String,
    pub platform: String,
    #[serde(rename = "startedAt")]
    pub started_at: CfDate,
    #[serde(rename = "endedAt", default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<CfDate>,
    #[serde(default)]
    pub lines: Vec<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub participants: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(
        rename = "summaryError",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub summary_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<MeetingKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starred: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

impl Meeting {
    pub fn new(title: impl Into<String>, platform: impl Into<String>, started_at: CfDate) -> Self {
        Self {
            id: UpperUuid::new_v4(),
            title: title.into(),
            platform: platform.into(),
            started_at,
            ended_at: None,
            lines: Vec::new(),
            participants: None,
            summary: None,
            summary_error: None,
            kind: None,
            starred: None,
            folder: None,
        }
    }

    pub fn is_starred(&self) -> bool {
        self.starred == Some(true)
    }

    pub fn is_note(&self) -> bool {
        self.kind == Some(MeetingKind::Note)
    }

    pub fn needs_notes(&self) -> bool {
        self.ended_at.is_some() && (self.summary.is_none() || self.summary_error.is_some())
    }

    pub fn timestamp(seconds: f64) -> String {
        let total = if seconds.is_finite() && seconds > 0.0 {
            seconds as i64
        } else {
            0
        };
        if total >= 3600 {
            format!(
                "{}:{:02}:{:02}",
                total / 3600,
                (total / 60) % 60,
                total % 60
            )
        } else {
            format!("{:02}:{:02}", total / 60, total % 60)
        }
    }

    pub fn transcript_text(&self) -> String {
        self.lines
            .iter()
            .map(Line::formatted)
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn duration(&self) -> Option<f64> {
        self.ended_at.map(|end| end.secs_since(self.started_at))
    }

    pub fn word_count(&self) -> usize {
        self.lines
            .iter()
            .map(|l| l.text.split_whitespace().count())
            .sum()
    }

    pub fn split_owner(item: &str) -> (Option<String>, String) {
        if let Some(byte_idx) = item.find(": ") {
            let prefix = &item[..byte_idx];
            if prefix.chars().count() <= 32 {
                return (Some(prefix.to_string()), item[byte_idx + 2..].to_string());
            }
        }
        (None, item.to_string())
    }

    pub fn action_items(&self) -> Vec<ActionItem> {
        let Some(summary) = &self.summary else {
            return Vec::new();
        };
        summary
            .split('\n')
            .enumerate()
            .filter_map(|(index, raw)| {
                let line = raw.trim_matches(|c: char| c == ' ' || c == '\t');
                let open = line.starts_with("- [ ] ");
                if !open && !line.starts_with("- [x] ") && !line.starts_with("- [X] ") {
                    return None;
                }
                let (owner, text) = Self::split_owner(&line[6..]);
                Some(ActionItem {
                    meeting_id: self.id,
                    meeting_title: self.title.clone(),
                    meeting_date: self.started_at,
                    line: index,
                    owner,
                    text,
                    done: !open,
                })
            })
            .collect()
    }

    pub fn open_task_count(&self) -> usize {
        self.summary
            .as_deref()
            .unwrap_or("")
            .lines()
            .filter(|l| {
                l.trim_matches(|c: char| c == ' ' || c == '\t')
                    .starts_with("- [ ] ")
            })
            .count()
    }

    pub fn toggle_task(&mut self, index: usize) {
        let Some(summary) = &self.summary else {
            return;
        };
        let mut lines: Vec<String> = summary.split('\n').map(ToString::to_string).collect();
        if index >= lines.len() {
            return;
        }
        let line = &lines[index];
        if let Some(pos) = line.find("- [ ] ") {
            lines[index] = format!("{}- [x] {}", &line[..pos], &line[pos + 6..]);
        } else if let Some(pos) = line.find("- [x] ").or_else(|| line.find("- [X] ")) {
            lines[index] = format!("{}- [ ] {}", &line[..pos], &line[pos + 6..]);
        }
        self.summary = Some(lines.join("\n"));
    }

    pub fn assignees(&self) -> Vec<String> {
        let mut out = vec!["Me".to_string()];
        if let Some(p) = &self.participants {
            out.extend(p.iter().cloned());
        }
        out.push("Unassigned".to_string());
        out
    }

    pub fn set_owner(&mut self, index: usize, owner: &str) {
        let Some(summary) = &self.summary else {
            return;
        };
        let mut lines: Vec<String> = summary.split('\n').map(ToString::to_string).collect();
        if index >= lines.len() {
            return;
        }
        let line = &lines[index];
        let Some(pos) = line
            .find("- [ ] ")
            .or_else(|| line.find("- [x] "))
            .or_else(|| line.find("- [X] "))
        else {
            return;
        };
        let box_end = pos + 6;
        let (_, task) = Self::split_owner(&line[box_end..]);
        lines[index] = format!("{}{}: {}", &line[..box_end], owner, task);
        self.summary = Some(lines.join("\n"));
    }

    pub fn add_participant(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() || name == "Me" {
            return;
        }
        let list = self.participants.get_or_insert_with(Vec::new);
        if !list.iter().any(|p| p == name) {
            list.push(name.to_string());
        }
    }

    pub fn adopt_action_item_owners(&mut self) {
        let owners: Vec<String> = self
            .action_items()
            .into_iter()
            .filter_map(|i| i.owner)
            .filter(|o| o != "Unassigned")
            .collect();
        for owner in owners {
            self.add_participant(&owner);
        }
    }

    pub fn remove_participant(&mut self, name: &str) {
        if let Some(list) = &mut self.participants {
            list.retain(|p| p != name);
            if list.is_empty() {
                self.participants = None;
            }
        }
    }

    pub fn rename_participant(&mut self, old: &str, new: &str) {
        let new = new.trim();
        if new.is_empty() || new == old {
            return;
        }
        let mut people: Vec<String> = self
            .participants
            .clone()
            .unwrap_or_default()
            .into_iter()
            .map(|p| if p == old { new.to_string() } else { p })
            .collect();
        if !people.iter().any(|p| p == new) {
            people.push(new.to_string());
        }
        let mut deduped = Vec::new();
        for p in people {
            if !deduped.contains(&p) {
                deduped.push(p);
            }
        }
        self.participants = Some(deduped);
        for line in &mut self.lines {
            if line.name.as_deref() == Some(old) {
                line.name = Some(new.to_string());
            }
        }
        let matching_lines: Vec<usize> = self
            .action_items()
            .into_iter()
            .filter(|i| i.owner.as_deref() == Some(old))
            .map(|i| i.line)
            .collect();
        for line_idx in matching_lines {
            self.set_owner(line_idx, new);
        }
    }

    pub fn turn(&self, index: usize) -> Range<usize> {
        if index >= self.lines.len() || self.lines[index].speaker != Speaker::Others {
            return index..index;
        }
        let target_name = &self.lines[index].name;
        let same = |i: usize| {
            self.lines[i].speaker == Speaker::Others && &self.lines[i].name == target_name
        };
        let mut start = index;
        let mut end = index + 1;
        while start > 0 && same(start - 1) {
            start -= 1;
        }
        while end < self.lines.len() && same(end) {
            end += 1;
        }
        start..end
    }

    pub fn set_speaker(&mut self, name: &str, index: usize) {
        let name = name.trim();
        if name.is_empty() || name == "Me" {
            return;
        }
        let range = self.turn(index);
        for i in range {
            self.lines[i].name = Some(name.to_string());
        }
        self.add_participant(name);
    }

    pub fn name_unknown_speakers(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() || name == "Me" {
            return;
        }
        for line in &mut self.lines {
            if line.speaker == Speaker::Others && line.name.is_none() {
                line.name = Some(name.to_string());
            }
        }
        self.add_participant(name);
    }

    pub fn markdown(&self) -> String {
        let head = self
            .summary
            .clone()
            .unwrap_or_else(|| format!("# {}", self.title));
        format!("{}\n\n## Transcript\n\n{}", head, self.transcript_text())
    }

    pub fn merge_lines(
        me: &[TranscriptSegment],
        others: &[TranscriptSegment],
        speakers: &[SpeakerSample],
    ) -> Vec<Line> {
        let mut out: Vec<Line> = me
            .iter()
            .filter(|seg| !Self::is_echo_segment(seg, others, 3.0))
            .map(|seg| Line::new(Speaker::Me, seg.start, seg.text.clone(), None))
            .chain(others.iter().map(|seg| {
                Line::new(
                    Speaker::Others,
                    seg.start,
                    seg.text.clone(),
                    SpeakerAttribution::speaker(seg, speakers, 0.75),
                )
            }))
            .collect();
        out.sort_by(|a, b| a.start.total_cmp(&b.start));
        out
    }

    pub fn is_echo_segment(
        segment: &TranscriptSegment,
        others: &[TranscriptSegment],
        window: f64,
    ) -> bool {
        let heard: Vec<&str> = others
            .iter()
            .filter(|o| o.end >= segment.start - window && o.start <= segment.end + window)
            .map(|o| o.text.as_str())
            .collect();
        Self::is_echo(&segment.text, &heard)
    }

    pub fn is_echo(text: &str, heard: &[impl AsRef<str>]) -> bool {
        let mine = Self::echo_words(text);
        if mine.len() < 3 {
            return false;
        }
        let mut nearby = HashSet::new();
        for h in heard {
            for w in Self::echo_words(h.as_ref()) {
                nearby.insert(w);
            }
        }
        let shared = mine.iter().filter(|w| nearby.contains(w.as_str())).count();
        (shared as f64) / (mine.len() as f64) >= 0.7
    }

    fn echo_words(text: &str) -> Vec<String> {
        text.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect()
    }

    pub fn is_discardable(&self) -> bool {
        if self.is_starred() {
            return false;
        }
        let words = self.word_count();
        if words == 0 {
            return true;
        }
        !self.is_note() && self.duration().unwrap_or(0.0) < 60.0 && words < 20
    }

    pub fn combined(&self, later: &Meeting) -> Meeting {
        let mut merged = self.clone();
        let offset = later.started_at.secs_since(self.started_at);
        let mut all_lines = self.lines.clone();
        for line in &later.lines {
            let mut shifted = line.clone();
            shifted.start += offset;
            all_lines.push(shifted);
        }
        all_lines.sort_by(|a, b| a.start.total_cmp(&b.start));
        merged.lines = all_lines;
        merged.ended_at = match (self.ended_at, later.ended_at) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let mut people = BTreeSet::new();
        for p in self.participants.iter().flatten() {
            people.insert(p.clone());
        }
        for p in later.participants.iter().flatten() {
            people.insert(p.clone());
        }
        merged.participants = if people.is_empty() {
            None
        } else {
            Some(people.into_iter().collect())
        };
        if merged.platform.is_empty() {
            merged.platform = later.platform.clone();
        }
        if merged.kind != Some(MeetingKind::Meeting) && later.kind == Some(MeetingKind::Meeting) {
            merged.kind = Some(MeetingKind::Meeting);
        }
        if later.is_starred() {
            merged.starred = Some(true);
        }
        if merged.folder.is_none() {
            merged.folder = later.folder.clone();
        }
        merged.summary = None;
        merged.summary_error = None;
        merged
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionItem {
    pub meeting_id: UpperUuid,
    pub meeting_title: String,
    pub meeting_date: CfDate,
    pub line: usize,
    pub owner: Option<String>,
    pub text: String,
    pub done: bool,
}

impl ActionItem {
    pub fn id(&self) -> String {
        format!("{}-{}", self.meeting_id, self.line)
    }

    pub fn is_mine(&self) -> bool {
        self.owner.as_deref() == Some("Me")
    }
}

// MARK: - NotesOutline

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotesSectionKind {
    Summary,
    KeyPoints,
    Decisions,
    Actions,
    Questions,
    Other,
}

impl NotesSectionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Summary => "summary",
            Self::KeyPoints => "keyPoints",
            Self::Decisions => "decisions",
            Self::Actions => "actions",
            Self::Questions => "questions",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotesItem {
    Text(String),
    Topic(String, usize),
    Bullet(String, usize),
    Task {
        owner: Option<String>,
        text: String,
        done: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotesEntry {
    pub line: usize,
    pub item: NotesItem,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotesSection {
    pub title: Option<String>,
    pub kind: NotesSectionKind,
    pub entries: Vec<NotesEntry>,
}

impl NotesSection {
    pub fn tasks(&self) -> (usize, usize) {
        let mut done_count = 0;
        let mut total = 0;
        for entry in &self.entries {
            if let NotesItem::Task { done, .. } = entry.item {
                total += 1;
                if done {
                    done_count += 1;
                }
            }
        }
        (done_count, total)
    }
}

pub struct NotesOutline;

impl NotesOutline {
    /// Strips leading `# Title` line from `summary` and returns `(body_markdown, line_offset)` so task
    /// indices map back to `Meeting.summary` lines accurately.
    pub fn body_and_offset(summary: &str) -> (String, usize) {
        let lines: Vec<&str> = summary.split('\n').collect();
        if let Some(first_non_empty) = lines.iter().position(|l| !l.trim_matches(' ').is_empty()) {
            if lines[first_non_empty].starts_with("# ") {
                let mut body = lines.clone();
                body.remove(first_non_empty);
                return (body.join("\n"), first_non_empty + 1);
            }
        }
        (summary.to_string(), 0)
    }

    pub fn sections(markdown: &str) -> Vec<NotesSection> {
        let mut sections: Vec<NotesSection> = Vec::new();
        for (index, raw) in markdown.split('\n').enumerate() {
            let line = raw.trim_matches(|c: char| c == ' ' || c == '\t');
            let hashes = line.chars().take_while(|&c| c == '#').count();
            if hashes > 0 && line[hashes..].starts_with(' ') {
                let title = line[hashes..].trim_matches(|c: char| c == ' ' || c == '\t');
                sections.push(NotesSection {
                    title: Some(title.to_string()),
                    kind: Self::kind_for_title(title),
                    entries: Vec::new(),
                });
                continue;
            }
            let Some(item) = Self::parse_item(raw) else {
                continue;
            };
            if sections.is_empty() {
                sections.push(NotesSection {
                    title: None,
                    kind: NotesSectionKind::Other,
                    entries: Vec::new(),
                });
            }
            let last = sections.last_mut().unwrap();
            if matches!(item, NotesItem::Task { .. }) && last.kind == NotesSectionKind::Other {
                last.kind = NotesSectionKind::Actions;
            }
            last.entries.push(NotesEntry { line: index, item });
        }
        sections
            .into_iter()
            .filter(|s| !s.entries.is_empty())
            .collect()
    }

    fn kind_for_title(title: &str) -> NotesSectionKind {
        match title.to_lowercase().as_str() {
            "summary" => NotesSectionKind::Summary,
            "key points" => NotesSectionKind::KeyPoints,
            "decisions" => NotesSectionKind::Decisions,
            "action items" => NotesSectionKind::Actions,
            "open questions" => NotesSectionKind::Questions,
            _ => NotesSectionKind::Other,
        }
    }

    fn parse_item(raw: &str) -> Option<NotesItem> {
        let line = raw.trim_matches(|c: char| c == ' ' || c == '\t');
        if line.is_empty() {
            return None;
        }
        let indent_cols: usize = raw
            .chars()
            .take_while(|&c| c == ' ' || c == '\t')
            .map(|c| if c == '\t' { 4 } else { 1 })
            .sum();
        let level = indent_cols / 2;
        for (prefix, done) in [("- [ ] ", false), ("- [x] ", true), ("- [X] ", true)] {
            if let Some(rest) = line.strip_prefix(prefix) {
                let (owner, text) = Meeting::split_owner(rest);
                return Some(NotesItem::Task { owner, text, done });
            }
        }
        if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            if let Some(topic) = Self::parse_topic(rest) {
                return Some(NotesItem::Topic(topic, level));
            }
            return Some(NotesItem::Bullet(rest.to_string(), level));
        }
        Some(NotesItem::Text(line.to_string()))
    }

    fn parse_topic(text: &str) -> Option<String> {
        let t = text.strip_suffix(':').unwrap_or(text);
        if t.chars().count() <= 4 || !t.starts_with("**") || !t.ends_with("**") {
            return None;
        }
        let inner = &t[2..t.len() - 2];
        if inner.contains('*') {
            return None;
        }
        let inner = inner.strip_suffix(':').unwrap_or(inner);
        Some(inner.to_string())
    }
}

// MARK: - HomeLogic, MeetingQuery, ActionItemQuery

pub struct HomeLogic;

impl HomeLogic {
    pub fn greeting_for_hour(hour: u32) -> &'static str {
        match hour {
            5..=11 => "Good morning",
            12..=16 => "Good afternoon",
            _ => "Good evening",
        }
    }

    pub fn greeting(date: CfDate) -> &'static str {
        Self::greeting_for_hour(date.local_hour())
    }

    pub fn summary_line(notes: Option<&str>) -> Option<String> {
        let notes = notes?;
        let lines: Vec<&str> = notes
            .split('\n')
            .map(|l| l.trim_matches(|c: char| c == ' ' || c == '\t'))
            .collect();
        let start = lines
            .iter()
            .position(|l| l.to_lowercase().starts_with("## summary"))
            .map(|i| i + 1)
            .unwrap_or(0);
        let paragraph = lines[start..]
            .iter()
            .copied()
            .find(|l| !l.is_empty() && !l.starts_with('#'))?;
        let text = paragraph.strip_prefix("- ").unwrap_or(paragraph);
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        for idx in 0..chars.len() {
            let (byte_pos, ch) = chars[idx];
            if matches!(ch, '.' | '!' | '?') {
                let at_end = idx + 1 == chars.len();
                let followed_by_ws = !at_end && chars[idx + 1].1.is_whitespace();
                if at_end || followed_by_ws {
                    let end = byte_pos + ch.len_utf8();
                    return Some(text[..end].trim().to_string());
                }
            }
        }
        Some(text.to_string())
    }

    pub fn open_action_items(meetings: &[Meeting], limit: usize) -> Vec<ActionItem> {
        let mut items: Vec<ActionItem> = meetings
            .iter()
            .flat_map(Meeting::action_items)
            .filter(|i| !i.done)
            .collect();
        items.sort_by(|a, b| {
            b.is_mine()
                .cmp(&a.is_mine())
                .then_with(|| b.meeting_date.cmp(&a.meeting_date))
                .then_with(|| a.line.cmp(&b.line))
        });
        items.truncate(limit);
        items
    }

    pub fn is_first_run(history: &[HistoryEntry], meetings: &[Meeting]) -> bool {
        history.is_empty() && meetings.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MeetingFilter {
    All,
    Starred,
    NeedsNotes,
    Folder(String),
}

pub struct MeetingQuery;

impl MeetingQuery {
    pub fn matches(meeting: &Meeting, query: &str) -> bool {
        let q = query.trim();
        if q.is_empty() {
            return true;
        }
        let q_low = q.to_lowercase();
        [
            meeting.title.as_str(),
            meeting.platform.as_str(),
            meeting.folder.as_deref().unwrap_or(""),
            meeting.summary.as_deref().unwrap_or(""),
        ]
        .iter()
        .any(|s| s.to_lowercase().contains(&q_low))
            || meeting.transcript_text().to_lowercase().contains(&q_low)
    }

    pub fn passes(meeting: &Meeting, filter: &MeetingFilter) -> bool {
        match filter {
            MeetingFilter::All => true,
            MeetingFilter::Starred => meeting.is_starred(),
            MeetingFilter::NeedsNotes => meeting.needs_notes(),
            MeetingFilter::Folder(name) => meeting.folder.as_deref() == Some(name.as_str()),
        }
    }

    pub fn apply(meetings: &[Meeting], filter: &MeetingFilter, query: &str) -> Vec<Meeting> {
        meetings
            .iter()
            .filter(|m| Self::passes(m, filter) && Self::matches(m, query))
            .cloned()
            .collect()
    }

    pub fn open_action_items(meetings: &[Meeting]) -> usize {
        meetings
            .iter()
            .map(|m| m.action_items().into_iter().filter(|i| !i.done).count())
            .sum()
    }

    pub fn count_in_folder(meetings: &[Meeting], folder: &str) -> usize {
        meetings
            .iter()
            .filter(|m| m.folder.as_deref() == Some(folder))
            .count()
    }

    pub fn title(filter: &MeetingFilter) -> String {
        match filter {
            MeetingFilter::All => "All Meetings".to_string(),
            MeetingFilter::Starred => "Starred".to_string(),
            MeetingFilter::NeedsNotes => "Needs Notes".to_string(),
            MeetingFilter::Folder(name) => name.clone(),
        }
    }

    pub fn breadcrumb(meeting: &Meeting) -> String {
        match &meeting.folder {
            Some(folder) if !folder.is_empty() => format!("Meetings › {folder}"),
            _ => "Meetings".to_string(),
        }
    }

    pub fn export_file_name(meeting: &Meeting) -> String {
        let day = meeting.started_at.format_iso_day();
        let cleaned: String = meeting
            .title
            .chars()
            .map(|c| if "/\\:?%*|\"<>\n".contains(c) { '-' } else { c })
            .collect();
        let trimmed = cleaned.trim();
        let title = if trimmed.is_empty() {
            "Meeting"
        } else {
            trimmed
        };
        format!("{day} {title}.md")
    }

    pub fn flag(meeting: &Meeting) -> Option<&'static str> {
        if !meeting.needs_notes() {
            return None;
        }
        if let Some(err) = &meeting.summary_error {
            let low = err.to_lowercase();
            if low.contains("interrupted") || low.contains("quit while recording") {
                return Some("interrupted");
            }
        }
        Some("needs notes")
    }

    pub fn minutes(duration_secs: f64) -> String {
        if duration_secs < 59.5 {
            format!("{} sec", (duration_secs.round() as i64).max(1))
        } else {
            format!("{} min", (duration_secs / 60.0).round() as i64)
        }
    }

    pub fn combine_candidates(
        meeting: &Meeting,
        meetings: &[Meeting],
        busy: Option<UpperUuid>,
    ) -> Vec<Meeting> {
        let mut list: Vec<Meeting> = meetings
            .iter()
            .filter(|m| {
                m.id != meeting.id
                    && Some(m.id) != busy
                    && !m.lines.is_empty()
                    && m.ended_at.is_some()
            })
            .cloned()
            .collect();
        list.sort_by(|a, b| {
            let da = a.started_at.secs_since(meeting.started_at).abs();
            let db = b.started_at.secs_since(meeting.started_at).abs();
            da.total_cmp(&db)
        });
        list.truncate(8);
        list
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionItemFilter {
    Mine,
    Everyone,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionItemGrouping {
    Meeting,
    Owner,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionItemGroup {
    pub id: String,
    pub title: String,
    pub date: Option<CfDate>,
    pub meeting_id: Option<UpperUuid>,
    pub items: Vec<ActionItem>,
}

pub struct ActionItemQuery;

impl ActionItemQuery {
    pub fn items(meetings: &[Meeting], filter: ActionItemFilter) -> Vec<ActionItem> {
        meetings
            .iter()
            .flat_map(Meeting::action_items)
            .filter(|item| match filter {
                ActionItemFilter::Mine => !item.done && item.is_mine(),
                ActionItemFilter::Everyone => !item.done,
                ActionItemFilter::Done => item.done,
            })
            .collect()
    }

    pub fn groups(
        items: &[ActionItem],
        grouping: ActionItemGrouping,
        _meetings: &[Meeting],
    ) -> Vec<ActionItemGroup> {
        match grouping {
            ActionItemGrouping::Meeting => {
                let mut by_meeting: BTreeMap<UpperUuid, Vec<ActionItem>> = BTreeMap::new();
                for item in items {
                    by_meeting
                        .entry(item.meeting_id)
                        .or_default()
                        .push(item.clone());
                }
                let mut groups: Vec<ActionItemGroup> = by_meeting
                    .into_values()
                    .filter_map(|mut group_items| {
                        group_items.sort_by_key(|i| i.line);
                        let first = group_items.first()?.clone();
                        Some(ActionItemGroup {
                            id: first.meeting_id.as_upper_string(),
                            title: first.meeting_title,
                            date: Some(first.meeting_date),
                            meeting_id: Some(first.meeting_id),
                            items: group_items,
                        })
                    })
                    .collect();
                groups.sort_by(|a, b| {
                    b.date
                        .unwrap_or(CfDate::DISTANT_PAST)
                        .cmp(&a.date.unwrap_or(CfDate::DISTANT_PAST))
                });
                groups
            }
            ActionItemGrouping::Owner => {
                let mut by_owner: HashMap<String, Vec<ActionItem>> = HashMap::new();
                for item in items {
                    let key = item.owner.clone().unwrap_or_default();
                    by_owner.entry(key).or_default().push(item.clone());
                }
                let mut groups: Vec<ActionItemGroup> = by_owner
                    .into_iter()
                    .map(|(owner, mut group_items)| {
                        group_items.sort_by(|a, b| {
                            b.meeting_date
                                .cmp(&a.meeting_date)
                                .then_with(|| a.line.cmp(&b.line))
                        });
                        ActionItemGroup {
                            id: format!("owner-{owner}"),
                            title: if owner.is_empty() {
                                "Unassigned".to_string()
                            } else {
                                owner
                            },
                            date: None,
                            meeting_id: None,
                            items: group_items,
                        }
                    })
                    .collect();
                let rank = |g: &ActionItemGroup| -> u8 {
                    if g.id == "owner-Me" {
                        0
                    } else if g.id == "owner-" {
                        2
                    } else {
                        1
                    }
                };
                groups.sort_by(|a, b| {
                    rank(a)
                        .cmp(&rank(b))
                        .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
                        .then_with(|| a.title.cmp(&b.title))
                });
                groups
            }
        }
    }
}

pub use crate::model_audio::*;
pub use crate::model_dictation::*;
