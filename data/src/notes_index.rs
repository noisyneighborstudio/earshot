//! `NotesLibrary` & `NotesIndex`: read-only stamp-cached meeting/dictation reader,
//! Unicode/CJK term folding & plural stemming, weighted BM25 ranking, macOS `NaturalLanguage`
//! `NLEmbedding` semantic similarity, Reciprocal Rank Fusion, and `meeting_brief` prompt builder.

use crate::cfa_date::{parse_filter_date, CfDate, UpperUuid};
use crate::model::{ActionItem, HistoryEntry, Meeting, MeetingKind};
use crate::voice_actions::{fold_unicode, sort_json_keys};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::time::SystemTime;

// MARK: - Terms

pub struct Terms;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharScript {
    LatinOrDigit,
    Hiragana,
    Katakana,
    Han,
    Hangul,
    Other,
}

fn char_script(c: char) -> CharScript {
    let u = c as u32;
    if (0x3040..=0x309F).contains(&u) {
        CharScript::Hiragana
    } else if (0x30A0..=0x30FF).contains(&u) || (0x31F0..=0x31FF).contains(&u) {
        CharScript::Katakana
    } else if (0x4E00..=0x9FFF).contains(&u)
        || (0x3400..=0x4DBF).contains(&u)
        || (0xF900..=0xFAFF).contains(&u)
    {
        CharScript::Han
    } else if (0xAC00..=0xD7AF).contains(&u) {
        CharScript::Hangul
    } else if c.is_alphanumeric() {
        CharScript::LatinOrDigit
    } else {
        CharScript::Other
    }
}

impl Terms {
    pub fn fold(text: &str) -> String {
        fold_unicode(text)
    }

    pub fn of(text: &str) -> Vec<String> {
        let folded = Self::fold(text);
        let chars: Vec<char> = folded.chars().collect();
        let mut raw_words: Vec<String> = Vec::new();
        let mut i = 0usize;

        while i < chars.len() {
            let sc = char_script(chars[i]);
            if sc == CharScript::Other {
                i += 1;
                continue;
            }
            let mut word = String::new();
            word.push(chars[i]);
            i += 1;
            while i < chars.len() {
                let c = chars[i];
                let next_sc = char_script(c);
                let keep = next_sc == sc
                    || (sc == CharScript::LatinOrDigit
                        && matches!(c, '\'' | '’')
                        && i + 1 < chars.len()
                        && char_script(chars[i + 1]) == CharScript::LatinOrDigit);
                if keep {
                    word.push(c);
                    i += 1;
                } else {
                    break;
                }
            }
            if word.chars().any(char::is_alphanumeric) {
                raw_words.push(Self::stem(word));
            }
        }
        raw_words
    }

    fn stem(mut word: String) -> String {
        if let Some(stripped) = word.strip_suffix("'s").or_else(|| word.strip_suffix("’s")) {
            return stripped.to_string();
        }
        if word.chars().count() > 3 && word.ends_with('s') && !word.ends_with("ss") {
            word.pop();
        }
        word
    }

    pub fn query(text: &str) -> Vec<String> {
        let mut seen = HashSet::new();
        Self::of(text)
            .into_iter()
            .filter(|t| seen.insert(t.clone()))
            .collect()
    }

    pub fn excerpt(text: &str, around: &[String], width: usize) -> String {
        let chars: Vec<char> = text.chars().collect();
        if chars.len() <= width {
            return text.to_string();
        }
        let folded_per_char: Vec<String> =
            chars.iter().map(|c| Self::fold(&c.to_string())).collect();
        let mut folded_full = String::with_capacity(text.len());
        let mut byte_to_char: Vec<usize> = Vec::with_capacity(text.len() + 1);
        for (ci, piece) in folded_per_char.iter().enumerate() {
            for _ in 0..piece.len() {
                byte_to_char.push(ci);
            }
            folded_full.push_str(piece);
        }
        let hit = around
            .iter()
            .filter(|t| !t.is_empty())
            .filter_map(|term| {
                let folded_term = Self::fold(term);
                folded_full
                    .find(&folded_term)
                    .and_then(|b| byte_to_char.get(b).copied())
            })
            .min();
        let lower = hit.map(|h| h.saturating_sub(width / 3)).unwrap_or(0);
        let upper = (lower + width).min(chars.len());
        let slice: String = chars[lower..upper].iter().collect();
        format!(
            "{}{}{}",
            if lower > 0 { "…" } else { "" },
            slice,
            if upper < chars.len() { "…" } else { "" }
        )
    }
}

// MARK: - Chunks, NotesDocument & BM25 Ranker

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ChunkField {
    #[serde(rename = "title")]
    Title,
    #[serde(rename = "people")]
    People,
    #[serde(rename = "notes")]
    Notes,
    #[serde(rename = "action_item")]
    ActionItem,
    #[serde(rename = "transcript")]
    Transcript,
}

impl ChunkField {
    pub fn weight(self) -> f64 {
        match self {
            Self::Title => 3.0,
            Self::People => 2.0,
            Self::Notes | Self::ActionItem => 1.5,
            Self::Transcript => 1.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Chunk {
    pub field: ChunkField,
    pub text: String,
    pub lines: Range<usize>,
    pub terms: HashMap<String, usize>,
    pub length: usize,
}

impl Chunk {
    pub fn new(field: ChunkField, text: String, lines: Range<usize>) -> Self {
        let all = Terms::of(&text);
        let length = all.len();
        let mut terms = HashMap::new();
        for t in all {
            *terms.entry(t).or_insert(0) += 1;
        }
        Self {
            field,
            text,
            lines,
            terms,
            length,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Snippet {
    pub field: ChunkField,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NotesDocument {
    pub meeting: Meeting,
    pub chunks: Vec<Chunk>,
    pub people: Vec<String>,
    pub gist: String,
}

impl NotesDocument {
    pub fn new(meeting: Meeting) -> Self {
        let mut people_set = BTreeSet::new();
        for p in meeting.participants.iter().flatten() {
            people_set.insert(p.clone());
        }
        for line in &meeting.lines {
            if let Some(name) = &line.name {
                people_set.insert(name.clone());
            }
        }
        let people: Vec<String> = people_set.into_iter().collect();
        let mut chunks = vec![Chunk::new(ChunkField::Title, meeting.title.clone(), 0..0)];
        if !people.is_empty() {
            chunks.push(Chunk::new(ChunkField::People, people.join(", "), 0..0));
        }
        let mut prose: Vec<String> = Vec::new();
        for raw in meeting.summary.as_deref().unwrap_or("").split('\n') {
            let line = raw.trim_matches(|c: char| c == ' ' || c == '\t');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let is_task = line.starts_with("- [ ] ")
                || line.starts_with("- [x] ")
                || line.starts_with("- [X] ");
            chunks.push(Chunk::new(
                if is_task {
                    ChunkField::ActionItem
                } else {
                    ChunkField::Notes
                },
                line.to_string(),
                0..0,
            ));
            let trimmed_prose = line.trim_matches(|c: char| "-*[]xX ".contains(c));
            prose.push(trimmed_prose.to_string());
        }
        let mut start = 0usize;
        let mut size = 0usize;
        for (index, line) in meeting.lines.iter().enumerate() {
            size += line.text.chars().count();
            if size >= 400 || index + 1 == meeting.lines.len() {
                let joined = meeting.lines[start..=index]
                    .iter()
                    .map(|l| l.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                chunks.push(Chunk::new(ChunkField::Transcript, joined, start..index + 1));
                start = index + 1;
                size = 0;
            }
        }
        let body: Vec<String> = if prose.is_empty() {
            meeting.lines.iter().map(|l| l.text.clone()).collect()
        } else {
            prose
        };
        let full_gist = format!("{}. {}", meeting.title, body.join(" "));
        let gist: String = full_gist.chars().take(600).collect();
        Self {
            meeting,
            chunks,
            people,
            gist,
        }
    }

    pub fn snippet(&self, chunk: &Chunk, terms: &[String]) -> Snippet {
        if chunk.field != ChunkField::Transcript {
            return Snippet {
                field: chunk.field,
                text: Terms::excerpt(&chunk.text, terms, 220),
                line: None,
                at: None,
            };
        }
        let index = chunk
            .lines
            .clone()
            .find(|&idx| {
                let folded = Terms::fold(&self.meeting.lines[idx].text);
                terms.iter().any(|t| folded.contains(&Terms::fold(t)))
            })
            .unwrap_or(chunk.lines.start);
        let line = &self.meeting.lines[index];
        Snippet {
            field: ChunkField::Transcript,
            text: format!(
                "{}: {}",
                line.label(),
                Terms::excerpt(&line.text, terms, 220)
            ),
            line: Some(index),
            at: Some(Meeting::timestamp(line.start)),
        }
    }
}

pub struct RankHit {
    pub document: NotesDocument,
    pub score: f64,
    pub chunks: Vec<Chunk>,
}

pub struct Ranker;

impl Ranker {
    pub fn rank(documents: &[NotesDocument], terms: &[String], phrase: &str) -> Vec<RankHit> {
        let k1 = 1.2f64;
        let b = 0.75f64;
        let mut count = 0usize;
        let mut total = 0usize;
        let mut frequency: HashMap<String, usize> = HashMap::new();
        for doc in documents {
            for chunk in &doc.chunks {
                count += 1;
                total += chunk.length;
                for term in terms {
                    if chunk.terms.contains_key(term) {
                        *frequency.entry(term.clone()).or_insert(0) += 1;
                    }
                }
            }
        }
        if count == 0 {
            return Vec::new();
        }
        let average = (total as f64 / count as f64).max(1.0);
        let idf: HashMap<String, f64> = frequency
            .into_iter()
            .map(|(k, df)| {
                let val = (1.0 + ((count as f64) - (df as f64) + 0.5) / ((df as f64) + 0.5)).ln();
                (k, val)
            })
            .collect();
        let folded_phrase = (terms.len() > 1).then(|| Terms::fold(phrase.trim()));

        let mut hits: Vec<RankHit> = documents
            .iter()
            .filter_map(|doc| {
                let mut matched = HashSet::new();
                let mut scored: Vec<(Chunk, f64)> = doc
                    .chunks
                    .iter()
                    .filter_map(|chunk| {
                        let mut score = 0.0f64;
                        for term in terms {
                            let (Some(&tf_u), Some(&term_idf)) =
                                (chunk.terms.get(term), idf.get(term))
                            else {
                                continue;
                            };
                            let tf = tf_u as f64;
                            matched.insert(term.clone());
                            score += term_idf * tf * (k1 + 1.0)
                                / (tf + k1 * (1.0 - b + b * (chunk.length as f64) / average));
                        }
                        if score <= 0.0 {
                            return None;
                        }
                        if let Some(p) = &folded_phrase {
                            if Terms::fold(&chunk.text).contains(p) {
                                score *= 1.5;
                            }
                        }
                        Some((chunk.clone(), score * chunk.field.weight()))
                    })
                    .collect();
                if scored.is_empty() {
                    return None;
                }
                scored.sort_by(|a, b| b.1.total_cmp(&a.1));
                let base: f64 = scored
                    .iter()
                    .take(3)
                    .enumerate()
                    .map(|(idx, (_, s))| s / 2f64.powi(idx as i32))
                    .sum();
                let coverage = (matched.len() as f64) / (terms.len().max(1) as f64);
                Some(RankHit {
                    document: doc.clone(),
                    score: base * (0.5 + 0.5 * coverage),
                    chunks: scored.into_iter().map(|(c, _)| c).collect(),
                })
            })
            .collect();
        hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        hits
    }
}

// MARK: - SemanticIndex

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Default)]
pub struct SemanticIndex {
    entries: HashMap<UpperUuid, SemanticEntry>,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct SemanticEntry {
    gist: String,
    language: Option<String>,
    vector: Option<Vec<f64>>,
}

impl SemanticIndex {
    pub fn nearest(
        &mut self,
        query: &str,
        documents: &[NotesDocument],
        limit: usize,
    ) -> (Vec<UpperUuid>, String) {
        #[cfg(target_os = "macos")]
        {
            let mut lang_counts: HashMap<String, f64> = HashMap::new();
            for doc in documents {
                let id = doc.meeting.id;
                let needs_refresh = self.entries.get(&id).is_none_or(|e| e.gist != doc.gist);
                if needs_refresh {
                    let lang = crate::macos_ffi::nl_dominant_language(&doc.gist);
                    self.entries.insert(
                        id,
                        SemanticEntry {
                            gist: doc.gist.clone(),
                            language: lang,
                            vector: None,
                        },
                    );
                }
                if let Some(lang) = self.entries.get(&id).and_then(|e| e.language.as_ref()) {
                    *lang_counts.entry(lang.clone()).or_insert(0.0) += 1.0;
                }
            }
            let denom = documents.len().max(1) as f64;
            let hints: Vec<(String, f64)> = lang_counts
                .into_iter()
                .map(|(k, v)| (k, v / denom))
                .collect();
            let Some(language) = crate::macos_ffi::nl_dominant_language_with_hints(query, &hints)
            else {
                return (
                    Vec::new(),
                    "off: couldn't tell the query's language".to_string(),
                );
            };
            if !crate::macos_ffi::nl_has_sentence_embedding(&language) {
                return (
                    Vec::new(),
                    format!("unavailable: no on-device sentence embedding for '{language}'"),
                );
            }
            let Some(target) = crate::macos_ffi::nl_sentence_embedding_vector(&language, query)
            else {
                return (Vec::new(), "off: nothing in the query to embed".to_string());
            };
            let mut scored: Vec<(UpperUuid, f64)> = Vec::new();
            for doc in documents {
                let id = doc.meeting.id;
                let Some(entry) = self.entries.get_mut(&id) else {
                    continue;
                };
                if entry.language.as_deref() != Some(language.as_str()) {
                    continue;
                }
                if entry.vector.is_none() {
                    entry.vector =
                        crate::macos_ffi::nl_sentence_embedding_vector(&language, &doc.gist);
                }
                if let Some(vec) = &entry.vector {
                    scored.push((id, Self::cosine(&target, vec)));
                }
            }
            scored.sort_by(|a, b| b.1.total_cmp(&a.1));
            let ids = scored.into_iter().take(limit).map(|(id, _)| id).collect();
            (ids, format!("on ({language})"))
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (query, documents, limit);
            (
                Vec::new(),
                "unavailable: no on-device sentence embedding".to_string(),
            )
        }
    }

    pub fn retain(&mut self, ids: &HashSet<UpperUuid>) {
        self.entries.retain(|k, _| ids.contains(k));
    }

    pub fn cosine(a: &[f64], b: &[f64]) -> f64 {
        let mut dot = 0.0f64;
        let mut na = 0.0f64;
        let mut nb = 0.0f64;
        for (x, y) in a.iter().zip(b.iter()) {
            dot += x * y;
            na += x * x;
            nb += y * y;
        }
        if na == 0.0 || nb == 0.0 {
            0.0
        } else {
            dot / (na.sqrt() * nb.sqrt())
        }
    }
}

// MARK: - NotesLibrary & MCP Tool Models

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchMode {
    Hybrid,
    Lexical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActionItemState {
    Open,
    Done,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeetingStatus {
    #[serde(rename = "recording")]
    Recording,
    #[serde(rename = "notes_pending")]
    NotesPending,
    #[serde(rename = "notes_failed")]
    NotesFailed,
    #[serde(rename = "ready")]
    Ready,
}

impl MeetingStatus {
    pub fn of(meeting: &Meeting) -> Self {
        if meeting.ended_at.is_none() {
            Self::Recording
        } else if meeting.summary_error.is_some() {
            Self::NotesFailed
        } else if meeting.summary.is_none() {
            Self::NotesPending
        } else {
            Self::Ready
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Recording => "recording",
            Self::NotesPending => "notes_pending",
            Self::NotesFailed => "notes_failed",
            Self::Ready => "ready",
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ToolArguments {
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub kind: Option<MeetingKind>,
    #[serde(default)]
    pub status: Option<MeetingStatus>,
    #[serde(default)]
    pub participant: Option<String>,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub starred: Option<bool>,
    #[serde(default)]
    pub after: Option<String>,
    #[serde(default)]
    pub before: Option<String>,
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: Option<i64>,
    #[serde(default)]
    pub mode: Option<SearchMode>,
    #[serde(default)]
    pub include_transcript: Option<bool>,
    #[serde(default)]
    pub transcript_offset: Option<i64>,
    #[serde(default)]
    pub transcript_limit: Option<i64>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub state: Option<ActionItemState>,
    #[serde(default)]
    pub meeting_id: Option<String>,
    #[serde(default)]
    pub app: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Page<T: Serialize> {
    pub items: Vec<T>,
    pub total: usize,
    pub offset: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub semantic: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unreadable_files: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MeetingSummary {
    pub id: UpperUuid,
    pub title: String,
    pub date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_minutes: Option<i64>,
    pub kind: MeetingKind,
    pub status: MeetingStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub starred: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub participants: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_action_items: Option<usize>,
    pub transcript_lines: usize,
    #[serde(skip)]
    pub raw_date: CfDate,
}

impl MeetingSummary {
    pub fn from_doc(doc: &NotesDocument) -> Self {
        let m = &doc.meeting;
        let open = m.open_task_count();
        Self {
            id: m.id,
            title: m.title.clone(),
            date: m.started_at.format_iso8601_local(),
            duration_minutes: m.duration().map(|d| (d / 60.0).round() as i64),
            kind: m.kind.unwrap_or(MeetingKind::Meeting),
            status: MeetingStatus::of(m),
            platform: (!m.platform.is_empty()).then(|| m.platform.clone()),
            folder: m.folder.clone(),
            starred: m.is_starred().then_some(true),
            participants: (!doc.people.is_empty()).then(|| doc.people.clone()),
            open_action_items: (open > 0).then_some(open),
            transcript_lines: m.lines.len(),
            raw_date: m.started_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub meeting: MeetingSummary,
    #[serde(rename = "match")]
    pub match_kind: String,
    pub snippets: Vec<Snippet>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TranscriptPage {
    pub lines: Vec<String>,
    pub offset: usize,
    pub total: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MeetingDetail {
    pub meeting: MeetingSummary,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transcript: Option<TranscriptPage>,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpActionItem {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub done: bool,
    pub meeting_id: UpperUuid,
    pub meeting_title: String,
    pub meeting_date: String,
}

impl From<&ActionItem> for McpActionItem {
    fn from(item: &ActionItem) -> Self {
        Self {
            text: item.text.clone(),
            owner: item.owner.clone(),
            done: item.done,
            meeting_id: item.meeting_id,
            meeting_title: item.meeting_title.clone(),
            meeting_date: item.meeting_date.format_iso8601_local(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct McpDictation {
    pub date: String,
    pub app: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl From<&HistoryEntry> for McpDictation {
    fn from(entry: &HistoryEntry) -> Self {
        Self {
            date: entry.date.format_iso8601_local(),
            app: entry.app.clone(),
            text: entry.text.clone().unwrap_or_else(|| entry.raw.clone()),
            error: entry.error.clone(),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    size: u64,
}

pub struct NotesLibrary {
    meetings_dir: PathBuf,
    history_url: PathBuf,
    documents: HashMap<String, (FileStamp, NotesDocument)>,
    failures: HashMap<String, (FileStamp, String)>,
    history: Option<(FileStamp, Vec<HistoryEntry>)>,
    semantic: SemanticIndex,
}

impl NotesLibrary {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        let dir = directory.into();
        Self {
            meetings_dir: dir.join("Meetings"),
            history_url: dir.join("history.json"),
            documents: HashMap::new(),
            failures: HashMap::new(),
            history: None,
            semantic: SemanticIndex::default(),
        }
    }

    pub fn search(&mut self, args: &ToolArguments) -> Result<Page<SearchHit>, String> {
        let query = args
            .query
            .as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .ok_or_else(|| "`query` is required.".to_string())?;
        let terms = Terms::query(query);
        if terms.is_empty() {
            return Err("`query` has no searchable words.".to_string());
        }
        let candidates = self.filtered(args)?;
        let (offset, limit) = Self::paging(args, 10, 50);
        let lexical = Ranker::rank(&candidates, &terms, query);

        let mut semantic_ids: Vec<UpperUuid> = Vec::new();
        let mut status = "off".to_string();
        if args.mode.unwrap_or(SearchMode::Hybrid) == SearchMode::Hybrid {
            let (ids, st) = self.semantic.nearest(query, &candidates, 5);
            semantic_ids = ids;
            status = st;
        }

        let mut fused: HashMap<UpperUuid, f64> = HashMap::new();
        for (rank, hit) in lexical.iter().enumerate() {
            *fused.entry(hit.document.meeting.id).or_insert(0.0) += 1.0 / ((61 + rank) as f64);
        }
        for (rank, id) in semantic_ids.iter().enumerate() {
            *fused.entry(*id).or_insert(0.0) += 0.5 / ((61 + rank) as f64);
        }

        let mut hits_by_id: HashMap<UpperUuid, &RankHit> = HashMap::new();
        for hit in &lexical {
            hits_by_id.entry(hit.document.meeting.id).or_insert(hit);
        }
        let mut docs_by_id: HashMap<UpperUuid, &NotesDocument> = HashMap::new();
        for doc in &candidates {
            docs_by_id.entry(doc.meeting.id).or_insert(doc);
        }
        let semantic_set: HashSet<UpperUuid> = semantic_ids.into_iter().collect();

        let mut ranked: Vec<(UpperUuid, f64)> = fused.into_iter().collect();
        ranked.sort_by(|a, b| {
            b.1.total_cmp(&a.1)
                .then_with(|| a.0.as_upper_string().cmp(&b.0.as_upper_string()))
        });

        let results: Vec<SearchHit> = ranked
            .into_iter()
            .filter_map(|(id, _)| {
                let doc = docs_by_id.get(&id)?;
                let snippets = match hits_by_id.get(&id) {
                    Some(hit) => hit
                        .chunks
                        .iter()
                        .take(3)
                        .map(|c| doc.snippet(c, &terms))
                        .collect(),
                    None => vec![Snippet {
                        field: ChunkField::Notes,
                        text: Terms::excerpt(&doc.gist, &[], 220),
                        line: None,
                        at: None,
                    }],
                };
                let match_kind = if !hits_by_id.contains_key(&id) {
                    "semantic"
                } else if semantic_set.contains(&id) {
                    "both"
                } else {
                    "lexical"
                };
                Some(SearchHit {
                    meeting: MeetingSummary::from_doc(doc),
                    match_kind: match_kind.to_string(),
                    snippets,
                })
            })
            .collect();

        let mut page = self.paginate(results, offset, limit);
        page.semantic = Some(status);
        Ok(page)
    }

    pub fn list(&mut self, args: &ToolArguments) -> Result<Page<MeetingSummary>, String> {
        let (offset, limit) = Self::paging(args, 20, 100);
        let items: Vec<MeetingSummary> = self
            .filtered(args)?
            .iter()
            .map(MeetingSummary::from_doc)
            .collect();
        Ok(self.paginate(items, offset, limit))
    }

    pub fn meeting(&mut self, args: &ToolArguments) -> Result<MeetingDetail, String> {
        let doc = self.document(args.id.as_deref())?;
        let m = &doc.meeting;
        let transcript = if args.include_transcript == Some(true) {
            let offset = args
                .transcript_offset
                .unwrap_or(0)
                .max(0)
                .min(m.lines.len() as i64) as usize;
            let limit = args.transcript_limit.unwrap_or(200).clamp(1, 1000) as usize;
            let end = (offset + limit).min(m.lines.len());
            Some(TranscriptPage {
                lines: m.lines[offset..end].iter().map(|l| l.formatted()).collect(),
                offset,
                total: m.lines.len(),
                next_offset: (end < m.lines.len()).then_some(end),
            })
        } else {
            None
        };
        Ok(MeetingDetail {
            meeting: MeetingSummary::from_doc(&doc),
            ended_at: m.ended_at.map(|d| d.format_iso8601_local()),
            notes: m.summary.clone(),
            notes_error: m.summary_error.clone(),
            transcript,
        })
    }

    pub fn action_items(&mut self, args: &ToolArguments) -> Result<Page<McpActionItem>, String> {
        let candidates = if let Some(id) = &args.meeting_id {
            vec![self.document(Some(id))?]
        } else {
            self.filtered(args)?
        };
        let owner_filter = args.owner.as_deref().map(Terms::fold);
        let state = args.state.unwrap_or(ActionItemState::Open);
        let items: Vec<McpActionItem> = candidates
            .iter()
            .flat_map(|d| d.meeting.action_items())
            .filter(|item| {
                match state {
                    ActionItemState::Open => {
                        if item.done {
                            return false;
                        }
                    }
                    ActionItemState::Done => {
                        if !item.done {
                            return false;
                        }
                    }
                    ActionItemState::All => {}
                }
                if let Some(owner) = &owner_filter {
                    let item_owner = Terms::fold(item.owner.as_deref().unwrap_or("Unassigned"));
                    if !item_owner.contains(owner) {
                        return false;
                    }
                }
                true
            })
            .map(|i| McpActionItem::from(&i))
            .collect();
        let (offset, limit) = Self::paging(args, 50, 200);
        Ok(self.paginate(items, offset, limit))
    }

    pub fn dictations(&mut self, args: &ToolArguments) -> Result<Page<McpDictation>, String> {
        let (after, before) = Self::date_range(args)?;
        let app_filter = args.app.as_deref().map(Terms::fold);
        let all = self.history_entries()?;
        let mut entries: Vec<HistoryEntry> =
            HistoryEntry::filter(&all, args.query.as_deref().unwrap_or(""))
                .into_iter()
                .filter(|entry| {
                    if let Some(a) = after {
                        if entry.date < a {
                            return false;
                        }
                    }
                    if let Some(b) = before {
                        if entry.date >= b {
                            return false;
                        }
                    }
                    if let Some(app) = &app_filter {
                        if !Terms::fold(&entry.app).contains(app) {
                            return false;
                        }
                    }
                    true
                })
                .collect();
        entries.sort_by_key(|a| std::cmp::Reverse(a.date));
        let (offset, limit) = Self::paging(args, 20, 200);
        let mapped: Vec<McpDictation> = entries.iter().map(McpDictation::from).collect();
        let mut page = self.paginate(mapped, offset, limit);
        page.unreadable_files = None;
        Ok(page)
    }

    pub fn summaries(&mut self) -> Result<Vec<MeetingSummary>, String> {
        Ok(self
            .filtered(&ToolArguments::default())?
            .iter()
            .map(MeetingSummary::from_doc)
            .collect())
    }

    pub fn markdown(&mut self, reference: &str) -> Result<String, String> {
        Ok(self.document(Some(reference))?.meeting.markdown())
    }

    pub fn brief(&mut self, person: &str, topic: Option<&str>) -> Result<String, String> {
        let name = Terms::fold(person);
        let all = self.filtered(&ToolArguments::default())?;
        let with_them: Vec<&NotesDocument> = all
            .iter()
            .filter(|doc| {
                doc.people.iter().any(|p| Terms::fold(p).contains(&name))
                    || Terms::fold(&doc.meeting.title).contains(&name)
            })
            .collect();
        let recent: Vec<&NotesDocument> = with_them.iter().copied().take(5).collect();
        let open_iter = with_them
            .iter()
            .flat_map(|d| d.meeting.action_items())
            .filter(|i| !i.done)
            .chain(
                all.iter()
                    .flat_map(|d| d.meeting.action_items())
                    .filter(|i| {
                        !i.done && Terms::fold(i.owner.as_deref().unwrap_or("")).contains(&name)
                    }),
            );
        let mut seen = HashSet::new();
        let items: Vec<ActionItem> = open_iter.filter(|i| seen.insert(i.id())).take(20).collect();

        let topic_part = topic
            .filter(|t| !t.is_empty())
            .map(|t| format!(" about {t}"))
            .unwrap_or_default();
        let mut text = format!(
            "I have a meeting with {person} coming up{topic_part}. \
Brief me: who they are to me, what we discussed recently, decisions made, what I owe them and \
they owe me, open questions, and what to raise. Cite meetings by title and date. \
Use the Earshot tools (search_notes, get_meeting) if you need more detail.\n\n"
        );
        if recent.is_empty() {
            text.push_str(&format!(
                "Earshot has no meetings with {person} by name. Try search_notes with other spellings or topics."
            ));
            return Ok(text);
        }
        text.push_str(&format!(
            "## Recent meetings with {person} ({} total)\n\n",
            with_them.len()
        ));
        for doc in recent {
            let m = &doc.meeting;
            text.push_str(&format!(
                "### {} — {} (id {})\n\n",
                m.title,
                m.started_at.format_iso8601_local(),
                m.id
            ));
            match &m.summary {
                Some(s) => {
                    let truncated: String = s.chars().take(2500).collect();
                    text.push_str(&truncated);
                }
                None => text.push_str("(no notes yet; see the transcript via get_meeting)"),
            }
            text.push_str("\n\n");
        }
        if !items.is_empty() {
            text.push_str("## Open action items\n\n");
            let lines: Vec<String> = items
                .iter()
                .map(|i| {
                    format!(
                        "- {}: {} ({}, {})",
                        i.owner.as_deref().unwrap_or("Unassigned"),
                        i.text,
                        i.meeting_title,
                        i.meeting_date.format_iso8601_local()
                    )
                })
                .collect();
            text.push_str(&lines.join("\n"));
        }
        Ok(text)
    }

    // MARK: Loading & Helpers

    fn refresh(&mut self) -> Result<Vec<NotesDocument>, String> {
        // Earshot creates this directory on the first recording. A new install
        // and a cleared library both have zero results, even in a long-lived server.
        let read_dir = match std::fs::read_dir(&self.meetings_dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.documents.clear();
                self.failures.clear();
                self.semantic.retain(&HashSet::new());
                return Ok(Vec::new());
            }
            Err(e) => return Err(format!("Earshot meetings are unreadable: {e}")),
        };

        let mut present = HashSet::new();
        for entry in read_dir.flatten() {
            let path = entry.path();
            let Some(name) = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(ToString::to_string)
            else {
                continue;
            };
            if name.starts_with('.') || !name.ends_with(".json") {
                continue;
            }
            let stem = &name[..name.len() - 5];
            if UpperUuid::parse(stem).is_none() {
                continue;
            }
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            let stamp = FileStamp {
                modified: meta.modified().ok(),
                size: meta.len(),
            };
            present.insert(name.clone());
            if self.documents.get(&name).is_some_and(|(s, _)| s == &stamp)
                || self.failures.get(&name).is_some_and(|(s, _)| s == &stamp)
            {
                continue;
            }
            match std::fs::read(&path) {
                Ok(bytes) => match serde_json::from_slice::<Meeting>(&bytes) {
                    Ok(meeting) => {
                        self.documents
                            .insert(name.clone(), (stamp, NotesDocument::new(meeting)));
                        self.failures.remove(&name);
                    }
                    Err(err) => {
                        self.documents.remove(&name);
                        self.failures
                            .insert(name, (stamp, Self::describe_json_error(&err)));
                    }
                },
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    present.remove(&name);
                }
                Err(err) => {
                    self.documents.remove(&name);
                    self.failures.insert(name, (stamp, err.to_string()));
                }
            }
        }
        self.documents.retain(|k, _| present.contains(k));
        self.failures.retain(|k, _| present.contains(k));
        let live_ids: HashSet<UpperUuid> =
            self.documents.values().map(|(_, d)| d.meeting.id).collect();
        self.semantic.retain(&live_ids);

        let mut docs: Vec<NotesDocument> =
            self.documents.values().map(|(_, d)| d.clone()).collect();
        docs.sort_by(|a, b| {
            b.meeting
                .started_at
                .cmp(&a.meeting.started_at)
                .then_with(|| {
                    a.meeting
                        .id
                        .as_upper_string()
                        .cmp(&b.meeting.id.as_upper_string())
                })
        });
        Ok(docs)
    }

    fn filtered(&mut self, args: &ToolArguments) -> Result<Vec<NotesDocument>, String> {
        let (after, before) = Self::date_range(args)?;
        let participant = args.participant.as_deref().map(Terms::fold);
        let platform = args.platform.as_deref().map(Terms::fold);
        let folder = args.folder.as_deref().map(Terms::fold);
        Ok(self
            .refresh()?
            .into_iter()
            .filter(|doc| {
                let m = &doc.meeting;
                if let Some(kind) = args.kind {
                    if m.kind.unwrap_or(MeetingKind::Meeting) != kind {
                        return false;
                    }
                }
                if let Some(status) = args.status {
                    if MeetingStatus::of(m) != status {
                        return false;
                    }
                }
                if let Some(starred) = args.starred {
                    if m.is_starred() != starred {
                        return false;
                    }
                }
                if let Some(a) = after {
                    if m.started_at < a {
                        return false;
                    }
                }
                if let Some(b) = before {
                    if m.started_at >= b {
                        return false;
                    }
                }
                if let Some(plat) = &platform {
                    if !Terms::fold(&m.platform).contains(plat) {
                        return false;
                    }
                }
                if let Some(f) = &folder {
                    if &Terms::fold(m.folder.as_deref().unwrap_or("")) != f {
                        return false;
                    }
                }
                if let Some(part) = &participant {
                    if !doc.people.iter().any(|p| Terms::fold(p).contains(part)) {
                        return false;
                    }
                }
                true
            })
            .collect())
    }

    pub fn document(&mut self, reference: Option<&str>) -> Result<NotesDocument, String> {
        let reference = reference
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .ok_or_else(|| "`id` is required.".to_string())?;
        let prefix = reference.replace("earshot://meeting/", "").to_uppercase();
        if prefix.chars().count() < 8 {
            return Err(format!(
                "Meeting id '{reference}' is too short; use at least 8 characters."
            ));
        }
        let matches: Vec<NotesDocument> = self
            .refresh()?
            .into_iter()
            .filter(|d| d.meeting.id.as_upper_string().starts_with(&prefix))
            .collect();
        if matches.len() > 1 {
            return Err(format!(
                "Meeting id '{reference}' is ambiguous; use the full id."
            ));
        }
        if let Some(found) = matches.into_iter().next() {
            return Ok(found);
        }
        if let Some((key, (_, err))) = self
            .failures
            .iter()
            .find(|(k, _)| k.to_uppercase().starts_with(&prefix))
        {
            return Err(format!("Meeting file {key} is unreadable: {err}"));
        }
        Err(format!(
            "No meeting with id '{reference}'. Find ids with search_notes or list_meetings."
        ))
    }

    fn history_entries(&mut self) -> Result<Vec<HistoryEntry>, String> {
        let meta = match std::fs::metadata(&self.history_url) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.history = None;
                return Ok(Vec::new());
            }
            Err(e) => return Err(format!("Dictation history is unreadable: {e}")),
        };
        let stamp = FileStamp {
            modified: meta.modified().ok(),
            size: meta.len(),
        };
        if let Some((cached_stamp, entries)) = &self.history {
            if cached_stamp == &stamp {
                return Ok(entries.clone());
            }
        }
        let bytes = std::fs::read(&self.history_url)
            .map_err(|e| format!("Dictation history is unreadable: {e}"))?;
        let entries: Vec<HistoryEntry> = serde_json::from_slice(&bytes).map_err(|e| {
            format!(
                "Dictation history is unreadable: {}",
                Self::describe_json_error(&e)
            )
        })?;
        self.history = Some((stamp, entries.clone()));
        Ok(entries)
    }

    fn paginate<T: Serialize>(&self, items: Vec<T>, offset: usize, limit: usize) -> Page<T> {
        let total = items.len();
        let start = offset.min(total);
        let end = (start + limit).min(total);
        let slice: Vec<T> = items.into_iter().skip(start).take(end - start).collect();

        let mut failed: Vec<(&String, &String)> =
            self.failures.iter().map(|(k, (_, e))| (k, e)).collect();
        failed.sort_by_key(|(k, _)| *k);
        let unreadable_files = if failed.is_empty() {
            None
        } else {
            let mut list: Vec<String> = failed
                .iter()
                .take(5)
                .map(|(k, e)| format!("{k}: {e}"))
                .collect();
            if failed.len() > 5 {
                list.push(format!("…and {} more", failed.len() - 5));
            }
            Some(list)
        };
        Page {
            items: slice,
            total,
            offset: start,
            next_offset: (end < total).then_some(end),
            semantic: None,
            unreadable_files,
        }
    }

    fn paging(args: &ToolArguments, fallback: i64, upper: i64) -> (usize, usize) {
        let offset = args.offset.unwrap_or(0).max(0) as usize;
        let limit = args.limit.unwrap_or(fallback).clamp(1, upper) as usize;
        (offset, limit)
    }

    pub fn date_range(args: &ToolArguments) -> Result<(Option<CfDate>, Option<CfDate>), String> {
        let after = args
            .after
            .as_deref()
            .map(|s| parse_filter_date(s, "after", false))
            .transpose()?;
        let before = args
            .before
            .as_deref()
            .map(|s| parse_filter_date(s, "before", true))
            .transpose()?;
        Ok((after, before))
    }

    pub fn describe_json_error(err: &serde_json::Error) -> String {
        if err.is_syntax() || err.is_eof() {
            return "not valid JSON (truncated or corrupt)".to_string();
        }
        let msg = err.to_string();
        if let Some(idx) = msg.find("missing field `") {
            let rest = &msg[idx + "missing field `".len()..];
            if let Some(end) = rest.find('`') {
                return format!("missing {}", &rest[..end]);
            }
        }
        if msg.contains("invalid type") {
            return format!("wrong type ({msg})");
        }
        msg
    }

    pub fn output_json<T: Serialize>(value: &T) -> Result<String, String> {
        let val = serde_json::to_value(value).map_err(|e| e.to_string())?;
        let sorted = sort_json_keys(val);
        serde_json::to_string(&sorted).map_err(|e| e.to_string())
    }

    pub fn data_directory() -> PathBuf {
        if let Ok(custom) = std::env::var("EARSHOT_DATA_DIR") {
            if !custom.trim().is_empty() {
                return PathBuf::from(custom.trim());
            }
        }
        #[cfg(windows)]
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|h| h.join("AppData/Local")))
            .expect("Windows user profile missing");
        #[cfg(not(windows))]
        let base = std::env::home_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("Library/Application Support");
        base.join("Earshot")
    }
}
