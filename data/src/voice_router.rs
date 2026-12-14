#![allow(unused_imports)]
use crate::cfa_date::CfDate;
use crate::voice_actions::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

// MARK: - ClaudeRouter & VoiceCommands Pure Helpers

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouterCandidate {
    Action(VoiceAction),
    Menu(MenuItem),
    App { name: String, path: PathBuf },
    Website,
}

impl RouterCandidate {
    pub fn line(&self) -> String {
        match self {
            Self::Website => "Open website".to_string(),
            Self::Action(action) => format!(
                "Action: {} (says: {})",
                action.name,
                action.phrases().join(" / ")
            ),
            Self::Menu(item) => format!("Menu: {}", item.display()),
            Self::App { name, .. } => format!("Open app: {name}"),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Action(action) => action.name.clone(),
            Self::Menu(item) => item.display(),
            Self::App { name, .. } => name.clone(),
            Self::Website => "Website".to_string(),
        }
    }

    pub fn short_line(&self) -> String {
        match self {
            Self::Action(action) => format!("Action: {}", action.name),
            other => other.line(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RouterChoice {
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub parameters: Option<Vec<String>>,
    #[serde(default)]
    pub question: Option<String>,
    #[serde(default)]
    pub options: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouterQuestion {
    pub text: String,
    pub options: Vec<(String, CommandMatch)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouterRoute {
    Match(CommandMatch),
    Ask(RouterQuestion),
}

pub struct ClaudeRouter;

impl ClaudeRouter {
    pub const SYSTEM: &'static str = "\
You route a spoken command to one line from a list of what's available on the user's Mac right now. \
The words come from speech recognition and may be misheard, especially names: match by meaning and by \
sound (\"open high term\" means \"Open app: iTerm\"). Choose a line only if it clearly does what was asked; \
otherwise choose none. Never pick something merely related.
Reply with ONLY JSON: {\"command\": \"<the chosen line, copied exactly, without the leading dash>\", \
\"parameters\": [\"…\"]}, or {\"command\": null} for none. parameters: for an Action whose phrases have \
{placeholders}, their values in order, from what the user said; otherwise [].
\"Open website\" opens any site: its one parameter is the site's full https URL, if you know it.
If it could mean two to four lines and you can't tell which, ask instead: {\"question\": \"<short question>\", \
\"options\": [\"<line>\", \"<line>\"], \"parameters\": [...]}. Only ask when it's genuinely ambiguous.";

    pub fn input(utterance: &str, candidates: &[RouterCandidate], app_name: &str) -> String {
        let list = candidates
            .iter()
            .map(|c| format!("- {}", c.line()))
            .collect::<Vec<_>>()
            .join("\n");
        format!("Frontmost app: {app_name}\nCommands:\n{list}\n\nThe user said: \"{utterance}\"")
    }

    pub fn decode(reply: &str) -> Result<RouterChoice, String> {
        let (Some(start), Some(end)) = (reply.find('{'), reply.rfind('}')) else {
            return Err("Claude's answer wasn't a command choice.".to_string());
        };
        if start > end {
            return Err("Claude's answer wasn't a command choice.".to_string());
        }
        serde_json::from_str::<RouterChoice>(&reply[start..=end])
            .map_err(|_| "Claude's answer wasn't a command choice.".to_string())
    }

    pub fn match_choice(
        choice: &RouterChoice,
        candidates: &[RouterCandidate],
    ) -> Option<CommandMatch> {
        let line = choice.command.as_deref()?;
        let cand = Self::find_candidate(line, candidates)?;
        Self::resolve(cand, choice.parameters.as_deref())
    }

    pub fn question(
        choice: &RouterChoice,
        candidates: &[RouterCandidate],
    ) -> Option<RouterQuestion> {
        let text = choice.question.as_deref()?.trim();
        if text.is_empty() {
            return None;
        }
        let options: Vec<(String, CommandMatch)> = choice
            .options
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .filter_map(|line| {
                let cand = Self::find_candidate(line, candidates)?;
                let m = Self::resolve(cand, choice.parameters.as_deref())?;
                Some((cand.label(), m))
            })
            .collect();
        if options.len() >= 2 {
            Some(RouterQuestion {
                text: text.to_string(),
                options: options.into_iter().take(4).collect(),
            })
        } else {
            None
        }
    }

    fn find_candidate<'a>(
        line: &str,
        candidates: &'a [RouterCandidate],
    ) -> Option<&'a RouterCandidate> {
        let norm = Phrase::normalize(line);
        if norm.is_empty() {
            return None;
        }
        candidates
            .iter()
            .find(|c| Phrase::normalize(&c.line()) == norm)
            .or_else(|| {
                candidates
                    .iter()
                    .find(|c| Phrase::normalize(&c.short_line()) == norm)
            })
    }

    fn resolve(candidate: &RouterCandidate, parameters: Option<&[String]>) -> Option<CommandMatch> {
        match candidate {
            RouterCandidate::Menu(item) => Some(CommandMatch::Menu(item.clone())),
            RouterCandidate::App { name, path } => Some(CommandMatch::OpenApp {
                name: name.clone(),
                path: path.clone(),
            }),
            RouterCandidate::Website => {
                let params = parameters?;
                if params.len() != 1 {
                    return None;
                }
                let val = params[0].trim();
                let lower = val.to_lowercase();
                let rest = lower
                    .strip_prefix("https://")
                    .or_else(|| lower.strip_prefix("http://"))?;
                let host = rest.split('/').next().unwrap_or("");
                if host.is_empty() || host.contains(' ') || !host.contains('.') {
                    return None;
                }
                Some(CommandMatch::OpenUrl {
                    url: val.to_string(),
                    browser: None,
                })
            }
            RouterCandidate::Action(action) => {
                let names = action
                    .phrases()
                    .into_iter()
                    .map(|p| Phrase::parse(&p).parameters())
                    .find(|p| !p.is_empty())
                    .unwrap_or_default();
                let values = parameters.unwrap_or(&[]);
                if names.len() != values.len() {
                    return None;
                }
                let map: HashMap<String, String> =
                    names.into_iter().zip(values.iter().cloned()).collect();
                Some(CommandMatch::Action(action.clone(), map))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lesson {
    pub phrase: String,
    pub target: String,
    pub action: VoiceAction,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Learned {
    pub phrase: String,
    pub target: String,
    pub file: PathBuf,
    pub previous: Option<Vec<u8>>,
    pub saved: Option<Vec<u8>>,
}

pub struct VoiceCommandsLogic;

impl VoiceCommandsLogic {
    pub const DRAFTING_PROMPT: &'static str = "\
You write voice-command actions for NN Earshot, a Mac app. The user describes an action; reply with \
ONLY one JSON object, no prose or code fences:

{\"name\": \"Short title\", \"say\": [\"phrase\", \"another phrase with {param}\"], \"when\": {\"app\": \"bundle.id\", \"url\": \"*://host/*\"}, \"steps\": [ ... ]}

- say: 1-4 short spoken phrases, lowercase, no punctuation. {name} captures words as a parameter, \
e.g. \"search github for {query}\".
- when (optional): limit to an app (bundle id) and/or a URL glob. Use the frontmost app only when the \
user implies it (\"in Safari\", \"here\", \"on this site\"); omit \"when\" for a global action.
- steps, in order, each an object with exactly one key:
  {\"open_app\": \"App Name\"}  {\"open_url\": \"https://…{param}…\"}  {\"keystroke\": \"cmd+shift+d\"}
  {\"menu\": [\"Menu\", \"Item\"]}  {\"shortcut\": \"Shortcuts app shortcut name\"}
  open_url may use {param}s from say, plus {url} (the frontmost page) and {app}; values are URL-encoded.
  keystroke: modifiers cmd/shift/opt/ctrl joined with + and one key (a character, return, tab, space, \
escape, delete, arrows, f1-f12). menu: exact titles from the app's menu items listed below.
- Prefer menu items over keystrokes when one fits. Use only what the user asked for.";

    /// Match whole words at the start only. A question *about* making a
    /// command ("how do I create ...") must never become a write.
    pub fn action_request(utterance: &str) -> Option<String> {
        let text = Phrase::normalize(utterance);
        let words: Vec<_> = text.split_whitespace().collect();
        let body = Self::creation_body(&words)?;

        // Consume the same number of words in the transcript, keeping
        // punctuation in addresses (earshot.tv) for the URL safety check.
        let mut request = utterance;
        for _ in 0..words.len() - body.len() {
            request = request
                .trim_start_matches(|c: char| !c.is_alphanumeric())
                .trim_start_matches(char::is_alphanumeric);
        }
        Some(
            request
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_owned(),
        )
    }

    fn creation_body<'a>(mut rest: &'a [&'a str]) -> Option<&'a [&'a str]> {
        if let ["hey" | "ok" | "okay", tail @ ..] = rest {
            rest = tail;
        }
        rest = rest.strip_prefix(&["earshot"]).unwrap_or(rest);
        rest = rest.strip_prefix(&["please"]).unwrap_or(rest);
        let (rest, requested) = match rest {
            ["can" | "could" | "would" | "will", "you", tail @ ..] | ["let", "s", tail @ ..] => {
                (tail, true)
            }
            ["i", "want" | "need", tail @ ..] | ["i", "d" | "would", "like", tail @ ..] => (
                tail.strip_prefix(&["you", "to"])
                    .or_else(|| tail.strip_prefix(&["to"]))
                    .unwrap_or(tail),
                true,
            ),
            _ => (rest, false),
        };
        let rest = rest.strip_prefix(&["please"]).unwrap_or(rest);

        if let Some(body) = Self::explicit_command(rest, requested) {
            return Some(body);
        }

        // A conditional instruction can teach an alias without naming the feature.
        let (instruction, requested) = match rest {
            ["make" | "set", "it", "so", tail @ ..] | ["remember", tail @ ..] => {
                (tail.strip_prefix(&["that"]).unwrap_or(tail), true)
            }
            _ => (rest, requested),
        };
        let condition = instruction
            .windows(3)
            .position(|words| matches!(words, ["when" | "whenever" | "if", "i", "say"]))?;
        let opening = CommandMatcher::OPEN_VERBS.iter().any(|verb| {
            instruction
                .iter()
                .copied()
                .take(verb.split_whitespace().count())
                .eq(verb.split_whitespace())
        });
        (condition == 0 || requested || opening).then_some(instruction)
    }

    fn explicit_command<'a>(rest: &'a [&'a str], requested: bool) -> Option<&'a [&'a str]> {
        let mut noun = match rest {
            ["make" | "create" | "add" | "build" | "define" | "save" | "register", tail @ ..]
            | ["set", "up", tail @ ..] => tail.strip_prefix(&["me"]).unwrap_or(tail),
            ["new", ..] => rest,
            ["a" | "an", ..] if requested => rest,
            _ => return None,
        };
        if let ["a" | "an", tail @ ..] = noun {
            noun = tail;
        }
        noun = noun.strip_prefix(&["new"]).unwrap_or(noun);
        noun = noun.strip_prefix(&["custom"]).unwrap_or(noun);
        noun = noun.strip_prefix(&["voice"]).unwrap_or(noun);
        let ["command" | "action", tail @ ..] = noun else {
            return None;
        };
        Some(tail.strip_prefix(&["for", "me"]).unwrap_or(tail))
    }

    fn lesson_target(text: &str) -> String {
        let text = text.strip_suffix(" please").unwrap_or(text);
        let text = ["that ", "which ", "to ", "for "]
            .iter()
            .find_map(|prefix| text.strip_prefix(prefix))
            .unwrap_or(text);
        let text = [
            "you ",
            "i want you to ",
            "i d like you to ",
            "can you ",
            "could you ",
            "will ",
            "should ",
            "then ",
        ]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .unwrap_or(text);
        let text = text.strip_prefix("please ").unwrap_or(text);
        let (verb, object) = text.split_once(' ').unwrap_or((text, ""));
        let base = match verb {
            "opens" | "opening" => "open",
            "launches" | "launching" => "launch",
            "starts" | "starting" => "start",
            "switches" | "switching" => "switch",
            "goes" | "going" => "go",
            "visits" | "visiting" => "visit",
            "shows" | "showing" => "show",
            "navigates" | "navigating" => "navigate",
            "saves" | "saving" => "save",
            _ => return text.to_owned(),
        };
        format!("{base} {object}").trim_end().to_owned()
    }

    /// Resolve a spoken alias locally. Creating it must never execute the target.
    pub fn spoken_lesson(request: &str, matcher: &CommandMatcher) -> Result<Lesson, String> {
        let request = match request.rsplit_once(',') {
            Some((body, ending)) if Phrase::normalize(ending) == "please" => body,
            _ => request,
        };
        let normalized = Phrase::normalize(request);
        let text = ["for ", "to ", "where ", "that ", "so that ", "so "]
            .iter()
            .find_map(|prefix| normalized.strip_prefix(prefix))
            .unwrap_or(&normalized);
        let example = "Try “Add a command to open Notes when I say I have an idea”.";
        let conditions = ["when i say", "whenever i say", "if i say"];
        let trigger = conditions
            .iter()
            .find_map(|condition| text.strip_prefix(condition)?.strip_prefix(' '));
        let name = text
            .strip_prefix("called ")
            .or_else(|| text.strip_prefix("named "));
        let (target, phrase) = if let Some(rest) = trigger.or(name) {
            // Respect an explicit boundary ("thank you, open Notes").
            // Without punctuation, try the longest instruction first.
            let boundary = request.rsplit_once([',', '”', '"']).and_then(|(_, after)| {
                let after = Phrase::normalize(after);
                rest.strip_suffix(&after)?.strip_suffix(' ').map(str::len)
            });
            let mut split = rest
                .match_indices(' ')
                .map(|(i, _)| i)
                .filter(|&i| boundary.is_none_or(|end| end == i));
            let (target, phrase) = split
                .find_map(|i| {
                    let phrase = &rest[..i];
                    let suffix = &rest[i + 1..];
                    if name.is_some()
                        && !["to ", "that ", "which "]
                            .iter()
                            .any(|link| suffix.starts_with(link))
                    {
                        return None;
                    }
                    let target = Self::lesson_target(suffix);
                    matcher.match_utterance(&target)?;
                    Some((target, phrase))
                })
                .ok_or(example)?;
            if phrase == "to"
                || [" don t", " do not", " not", " never"]
                    .iter()
                    .any(|end| phrase.ends_with(end))
            {
                return Err(example.into());
            }
            (target, Some(phrase))
        } else {
            let parts = conditions
                .iter()
                .find_map(|condition| text.rsplit_once(&format!(" {condition} ")))
                .or_else(|| text.rsplit_once(" and call it "))
                .or_else(|| text.rsplit_once(" called "))
                .or_else(|| text.rsplit_once(" named "));
            match parts {
                Some((instruction, phrase)) => (Self::lesson_target(instruction), Some(phrase)),
                None => (Self::lesson_target(text), None),
            }
        };
        let phrase = phrase.unwrap_or(&target);
        if target.is_empty()
            || phrase.is_empty()
            || conditions
                .iter()
                .any(|condition| target.ends_with(condition))
        {
            return Err(example.into());
        }
        let matched = matcher.match_utterance(&target).ok_or(example)?;
        if let CommandMatch::OpenUrl { url, .. } = &matched {
            // The ordinary matcher guesses domains from words. Never persist
            // "open a missing app" as a command to visit a.missing.app.
            let host = url.trim_start_matches("https://");
            if !target.contains(" dot ") && !request.to_lowercase().contains(host) {
                return Err(
                    "Say the website address, including “dot”, or name an installed app.".into(),
                );
            }
        }
        // Without a custom phrase, save the spoken built-in as an editable command.
        // Never shadow an existing action, a menu item, or another app shortcut.
        let direct = phrase == target
            && matches!(
                matched,
                CommandMatch::OpenApp { .. } | CommandMatch::OpenUrl { .. }
            );
        if Self::action_request(phrase).is_some()
            || (!direct && matcher.match_utterance(phrase).is_some())
        {
            return Err(format!("“{phrase}” is already in use. Try another phrase."));
        }
        Self::lesson(phrase, &matched, &matcher.bundle_id)
            .ok_or_else(|| "Set up this command in Settings → Voice Commands.".into())
    }

    pub fn decode_draft(reply: &str) -> Result<VoiceAction, String> {
        let (Some(start), Some(end)) = (reply.find('{'), reply.rfind('}')) else {
            return Err("Claude didn't return an action.".to_string());
        };
        if start > end {
            return Err("Claude didn't return an action.".to_string());
        }
        serde_json::from_str::<VoiceAction>(&reply[start..=end]).map_err(|e| {
            format!(
                "Claude's action was malformed: {}",
                describe_action_json_error(&e)
            )
        })
    }

    pub fn answer_to_question(utterance: &str, question: &RouterQuestion) -> Option<usize> {
        let words: HashSet<String> = Phrase::normalize(utterance)
            .split(' ')
            .filter(|w| !w.is_empty())
            .map(ToString::to_string)
            .collect();
        let ordinals: [&[&str]; 4] = [
            &["first", "one", "1"],
            &["second", "two", "2"],
            &["third", "three", "3"],
            &["fourth", "four", "4"],
        ];
        let by_ordinal: Vec<usize> = ordinals
            .iter()
            .take(question.options.len())
            .enumerate()
            .filter(|(_, ord)| ord.iter().any(|o| words.contains(*o)))
            .map(|(i, _)| i)
            .collect();
        if by_ordinal.len() == 1 {
            return Some(by_ordinal[0]);
        }
        let labels: Vec<HashSet<String>> = question
            .options
            .iter()
            .map(|(label, _)| {
                Phrase::normalize(label)
                    .split(' ')
                    .filter(|w| !w.is_empty())
                    .map(ToString::to_string)
                    .collect()
            })
            .collect();
        let hits: Vec<usize> = (0..labels.len())
            .filter(|&i| {
                let mut others = HashSet::new();
                for (j, set) in labels.iter().enumerate() {
                    if j != i {
                        others.extend(set.iter().cloned());
                    }
                }
                labels[i]
                    .difference(&others)
                    .any(|distinct| words.contains(distinct))
            })
            .collect();
        (hits.len() == 1).then(|| hits[0])
    }

    pub fn lesson(utterance: &str, matched: &CommandMatch, bundle_id: &str) -> Option<Lesson> {
        let phrase = Phrase::normalize(utterance);
        if phrase.is_empty() {
            return None;
        }
        let (target, action) = match matched {
            CommandMatch::OpenApp { path, .. } => {
                let target = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("App")
                    .to_string();
                let act = VoiceAction::new(
                    format!("Open {target}"),
                    Vec::new(),
                    Vec::new(),
                    None,
                    vec![ActionStep::OpenApp(target.clone())],
                );
                (target, act)
            }
            CommandMatch::Menu(item) => {
                let target = item.display();
                let act = VoiceAction::new(
                    item.title().to_string(),
                    Vec::new(),
                    Vec::new(),
                    Some(ActionScope {
                        app: Some(bundle_id.to_string()),
                        url: None,
                    }),
                    vec![ActionStep::Menu(item.path.clone())],
                );
                (target, act)
            }
            CommandMatch::Action(chosen, params) if params.is_empty() => {
                (chosen.name.clone(), chosen.clone())
            }
            CommandMatch::OpenUrl { url, browser: None } => {
                let host = url
                    .split("://")
                    .nth(1)
                    .and_then(|r| r.split('/').next())
                    .filter(|h| !h.is_empty())
                    .unwrap_or(url.as_str())
                    .to_string();
                let act = VoiceAction::new(
                    format!("Open {host}"),
                    Vec::new(),
                    Vec::new(),
                    None,
                    vec![ActionStep::OpenUrl(url.clone())],
                );
                (host, act)
            }
            CommandMatch::Action(_, _) | CommandMatch::OpenUrl { .. } => return None,
        };
        Some(Lesson {
            phrase,
            target,
            action,
        })
    }

    pub fn remember_in_library(
        library: &ActionLibrary,
        candidates: Option<&LearningCandidates>,
        lesson: &Lesson,
    ) -> Result<Option<Learned>, String> {
        if let Some(c) = candidates {
            c.remove(lesson, CfDate::now());
        }
        let (approved, _) = library.load(false);
        if let Some(existing) = approved
            .into_iter()
            .find(|e| e.action.steps == lesson.action.steps && e.action.when == lesson.action.when)
        {
            if existing.action.match_utterance(&lesson.phrase).is_some() {
                return Ok(None);
            }
            let previous = std::fs::read(&existing.file).map_err(|e| e.to_string())?;
            let mut updated = existing.action;
            updated.learned.push(lesson.phrase.clone());
            library.save(&updated, &existing.file)?;
            return Ok(Some(Learned {
                phrase: lesson.phrase.clone(),
                target: lesson.target.clone(),
                file: existing.file,
                previous: Some(previous),
                saved: Some(ActionLibrary::encode_pretty(&updated)?.into_bytes()),
            }));
        }
        let mut new_action = lesson.action.clone();
        new_action.say.clear();
        new_action.learned = vec![lesson.phrase.clone()];
        let file = library.add(&new_action)?;
        Ok(Some(Learned {
            phrase: lesson.phrase.clone(),
            target: lesson.target.clone(),
            file,
            previous: None,
            saved: Some(ActionLibrary::encode_pretty(&new_action)?.into_bytes()),
        }))
    }

    pub fn forget_learned(learned: &Learned) -> Result<(), String> {
        // A Settings edit or a manual JSON change since creation takes precedence.
        let current = std::fs::read(&learned.file).map_err(|e| e.to_string())?;
        if learned.saved.as_ref() != Some(&current) {
            return Err("Command changed. Review it in Settings → Voice Commands.".into());
        }
        if let Some(prev) = &learned.previous {
            atomic_write(&learned.file, prev)
        } else if learned.file.exists() {
            std::fs::remove_file(&learned.file).map_err(|e| e.to_string())
        } else {
            Ok(())
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredCandidate {
    lesson: Lesson,
    date: CfDate,
}

#[derive(Debug, Clone)]
pub struct LearningCandidates {
    pub file: PathBuf,
}

impl LearningCandidates {
    pub const LIFETIME_SECS: f64 = 30.0 * 24.0 * 3600.0;

    pub fn new(file: impl Into<PathBuf>) -> Self {
        Self { file: file.into() }
    }

    pub fn record_repeat(&self, lesson: &Lesson, now: CfDate) -> bool {
        let mut list = self.load(now);
        if list.iter().any(|c| Self::same(&c.lesson, lesson)) {
            list.retain(|c| !Self::same(&c.lesson, lesson));
            self.write(&list);
            return true;
        }
        list.push(StoredCandidate {
            lesson: lesson.clone(),
            date: now,
        });
        self.write(&list);
        false
    }

    pub fn remove(&self, lesson: &Lesson, now: CfDate) {
        let mut list = self.load(now);
        let len_before = list.len();
        list.retain(|c| !Self::same(&c.lesson, lesson));
        if list.len() != len_before {
            self.write(&list);
        }
    }

    fn same(a: &Lesson, b: &Lesson) -> bool {
        a.phrase == b.phrase && a.action.steps == b.action.steps && a.action.when == b.action.when
    }

    fn load(&self, now: CfDate) -> Vec<StoredCandidate> {
        let Ok(bytes) = std::fs::read(&self.file) else {
            return Vec::new();
        };
        let Ok(list) = serde_json::from_slice::<Vec<StoredCandidate>>(&bytes) else {
            return Vec::new();
        };
        list.into_iter()
            .filter(|c| now.secs_since(c.date) < Self::LIFETIME_SECS)
            .collect()
    }

    fn write(&self, list: &[StoredCandidate]) {
        if let Ok(bytes) = serde_json::to_vec(list) {
            let _ = atomic_write(&self.file, &bytes);
        }
    }
}
