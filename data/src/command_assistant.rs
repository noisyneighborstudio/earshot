//! Explicit text requests only. This module has no desktop adapter, credentials,
//! summary configuration, notes, speech, or screen access.
use super::Session;
use serde_json::{json, Value};
use std::collections::VecDeque;
#[path = "command_provider.rs"]
mod provider;
pub(super) use provider::Probe;
use provider::Provider;

#[derive(Default)]
pub(super) struct Conversation {
    provider: Provider,
    model: String,
    turns: VecDeque<(String, String)>,
    choices: Vec<String>,
    suggest: bool,
}

#[derive(serde::Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Reply {
    Answer {
        answer: String,
    },
    Clarify {
        clarify: String,
        choices: Vec<String>,
    },
    Proposal {
        proposal: String,
    },
}

pub(super) enum Response {
    Text(String),
    Proposal(Proposal),
}

// Never send model output through the command matcher. Saved commands can
// shadow built-ins, and even a familiar name could invoke an arbitrary workflow.
pub(super) struct Proposal(&'static str);
const ACTIONS: [&str; 5] = ["find on page", "page up", "page down", "top", "bottom"];
impl Proposal {
    pub(super) fn name(&self) -> &'static str {
        self.0
    }
    pub(super) fn group(&self) -> i32 {
        if self.0 == "find on page" {
            4
        } else {
            3
        }
    }
    pub(super) fn step(&self, bundle: &str) -> Result<super::ActionStep, String> {
        let group = if self.group() == 4 {
            if !super::browser(bundle) {
                return Err("Switch to a supported browser.".into());
            }
            "browser"
        } else {
            "navigation"
        };
        let key = super::catalog()[group][self.0]
            .as_str()
            .ok_or("Unavailable command.")?;
        Ok(super::ActionStep::Keystroke(key.into()))
    }
}
pub(super) fn line(s: &str, max: usize) -> bool {
    !s.trim().is_empty()
        && s.len() <= max
        && !s.contains(char::is_control)
        && !s.contains([
            '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}', '\u{2066}', '\u{2067}',
            '\u{2068}', '\u{2069}',
        ])
}

impl Conversation {
    pub(super) fn start(&mut self, raw: &str) -> Result<String, String> {
        let suggest = raw.starts_with("/suggest ");
        let text = if let Some(args) = raw
            .strip_prefix("/ask ")
            .or_else(|| raw.strip_prefix("/suggest "))
        {
            let mut words = args.splitn(3, ' ');
            let provider = Provider::named(words.next().unwrap_or_default())?;
            let model = words
                .next()
                .filter(|s| provider.valid_model(s))
                .ok_or("Choose a valid model ID.")?;
            *self = Self {
                provider,
                model: model.into(),
                ..Default::default()
            };
            words.next().unwrap_or("")
        } else {
            if self.turns.is_empty() {
                return Err("Start a conversation with /ask first.".into());
            }
            if let Some(n) = raw.strip_prefix("/choose ") {
                n.parse::<usize>()
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .and_then(|i| self.choices.get(i))
                    .ok_or("Choose one of the listed numbers.")?
            } else {
                raw.strip_prefix("/follow ")
                    .ok_or("Add a follow-up question.")?
            }
        };
        self.suggest = suggest;
        if !line(text, 2048) {
            return Err("Use a question up to 2048 bytes on one line.".into());
        }
        Ok(text.into())
    }

    pub(super) fn review(&self, text: &str) -> String {
        let extra = if self.provider.instructions.is_empty() {
            String::new()
        } else {
            format!("\nInstructions · {:?}", self.provider.instructions)
        };
        format!(
            "{} · {}\nShare text and {} prior exchanges? Service may forward data.{}\n{text:?}",
            self.provider.base,
            self.model,
            self.turns.len(),
            extra
        )
    }

    fn payload(&self, text: &str) -> Value {
        let mut schema = String::from(
            r#"Reply in JSON only. Return {"answer":"text"} or {"clarify":"question","choices":["one","two"]} with 2 to 4 distinct short choices. You cannot observe the desktop. Never claim to have acted."#,
        );
        if self.suggest {
            schema.push_str(&format!(r#" You may instead propose exactly one command with {{"proposal":"name"}}. Allowed names are {}."#, ACTIONS.join(", ")));
        }
        if !self.provider.instructions.is_empty() {
            schema.push_str("\nUser preferences for your reply · ");
            schema.push_str(&self.provider.instructions);
        }
        let mut messages = vec![json!({"role":"system","content":schema})];
        for (q, a) in &self.turns {
            messages.push(json!({"role":"user","content":q}));
            messages.push(json!({"role":"assistant","content":a}));
        }
        messages.push(json!({"role":"user","content":text}));
        json!({"model":self.model,"messages":messages,"stream":false,"response_format":{"type":"json_object"}})
    }

    pub(super) fn ask(&mut self, s: &Session, question: String) -> Result<Response, String> {
        if !s.active() {
            return Err("Stopped.".into());
        }
        let raw = self.provider.request(s, Some(self.payload(&question)))?;
        let response: Value = serde_json::from_str(&raw).map_err(|_| "Invalid model response.")?;
        if !s.active() {
            return Err("Stopped.".into());
        }
        let content = response["choices"][0]["message"]["content"]
            .as_str()
            .ok_or("Missing answer.")?;
        self.accept(question, content)
    }

    fn accept(&mut self, question: String, content: &str) -> Result<Response, String> {
        if content.len() > 16384 {
            return Err("Reply too long.".into());
        }
        let reply: Reply =
            serde_json::from_str(content).map_err(|_| "Expected a structured JSON reply.")?;
        let mut options = vec![];
        let result = match reply {
            Reply::Answer { answer }
                if !answer.trim().is_empty() && answer.len() <= 8192 && !answer.contains('\0') =>
            {
                Response::Text(answer)
            }
            Reply::Clarify { clarify, choices }
                if line(&clarify, 256)
                    && (2..=4).contains(&choices.len())
                    && choices
                        .iter()
                        .enumerate()
                        .all(|(i, c)| line(c, 100) && !choices[..i].contains(c)) =>
            {
                let mut text = format!("{clarify} · Reply with /choose N");
                for (i, c) in choices.iter().enumerate() {
                    text.push_str(&format!("\n{}. {c}", i + 1));
                }
                options = choices;
                Response::Text(text)
            }
            Reply::Proposal { proposal } if self.suggest => {
                let name = ACTIONS
                    .into_iter()
                    .find(|&n| n == proposal)
                    .ok_or("Unsupported proposal.")?;
                Response::Proposal(Proposal(name))
            }
            _ => return Err("Unexpected or unauthorized model response.".into()),
        };
        self.suggest = false;
        self.choices = options;
        if self.turns.len() == 4 {
            self.turns.pop_front();
        }
        self.turns.push_back((question, content.to_owned()));
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::Ipv4Addr,
        time::Duration,
    };
    #[test]
    fn strict_reply_variants_and_scoped_choices() {
        let mut chat = Conversation::default();
        let q = chat.start("/ask ollama demo help").unwrap();
        for invalid in [
            r#"{"proposal":"find on page"}"#,
            r#"{"answer":"ok","proposal":"page down"}"#,
            r#"{"clarify":"Choose","choices":["only"]}"#,
            r#"{"clarify":"Choose","choices":["A","A"]}"#,
            r#"{"answer":" "}"#,
        ] {
            assert!(chat.accept(q.clone(), invalid).is_err());
        }
        let text = chat
            .accept(q, r#"{"clarify":"Which?","choices":["click Send","Stop"]}"#)
            .unwrap();
        assert!(matches!(text, Response::Text(t) if t.contains("1. click Send")));
        assert!(chat.start("/choose 0").is_err());
        assert!(chat.start("/choose 3").is_err());
        let follow = chat.start("/choose 1").unwrap();
        assert_eq!(follow, "click Send");
        chat.accept(follow, r#"{"answer":"ok"}"#).unwrap();
        assert!(chat.start("/choose 1").is_err());
        for _ in 0..5 {
            chat.accept("next".into(), r#"{"answer":"ok"}"#).unwrap();
        }
        assert_eq!(chat.turns.len(), 4);
    }

    #[test]
    fn only_explicit_suggestions_can_propose_one_trusted_command() {
        let mut chat = Conversation::default();
        let q = chat.start("/suggest ollama demo search").unwrap();
        for invalid in [
            "click Send",
            "type secret",
            "cmd+f",
            "find on page then type",
            "copy",
            "new tab",
        ] {
            assert!(chat
                .accept(q.clone(), &json!({"proposal":invalid}).to_string())
                .is_err());
        }
        let valid = r#"{"proposal":"find on page"}"#;
        let Response::Proposal(p) = chat.accept(q, valid).unwrap() else {
            panic!()
        };
        assert!(p.step("com.apple.TextEdit").is_err());
        assert!(
            matches!(p.step("com.apple.Safari").unwrap(), super::super::ActionStep::Keystroke(k) if k == "cmd+f")
        );
        let q = chat.start("/follow do that again").unwrap();
        assert!(chat.accept(q, valid).is_err());
    }

    #[test]
    fn local_server_follow_up_contains_only_text_and_never_runs_it() {
        let server = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        let fixture = std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut bytes = vec![];
            while !bytes.ends_with(b"\r\n\r\n") {
                let mut c = [0];
                stream.read_exact(&mut c).unwrap();
                bytes.push(c[0]);
            }
            let len = std::str::from_utf8(&bytes)
                .unwrap()
                .lines()
                .find_map(|l| l.strip_prefix("Content-Length: "))
                .unwrap()
                .parse::<usize>()
                .unwrap();
            let mut data = vec![0; len];
            stream.read_exact(&mut data).unwrap();
            assert!(!String::from_utf8(data).unwrap().contains("image_url"));
            let answer = json!({"choices":[{"message":{"content":json!({"answer":"click Send"}).to_string()}}]});
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{answer}"
            )
            .unwrap();
        });
        let mut c = Conversation::default();
        let q = c.start("/ask ollama demo hello").unwrap();
        c.provider.base = format!("http://127.0.0.1:{port}/v1");
        assert!(
            matches!(c.ask(&Session::new(), q).unwrap(), Response::Text(t) if t == "click Send")
        );
        fixture.join().unwrap();
        let next = c.start("/follow what did I ask?").unwrap();
        assert_eq!(c.payload(&next)["messages"][1]["content"], "hello");
        c.start("/ask lmstudio other hello").unwrap();
        assert!(c.turns.is_empty());
        assert!(c.start("/ask example.org other hello").is_err());
        assert!(c.start("/ask ollama demo:cloud hello").is_err());
    }
}
