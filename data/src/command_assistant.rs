//! Explicit text requests only. This module has no desktop adapter, credentials,
//! summary configuration, notes, speech, or screen access.
use super::Session;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, TcpStream},
    time::Duration,
};

#[derive(Default)]
pub(super) struct Conversation {
    port: u16,
    model: String,
    turns: VecDeque<(String, String)>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    answer: String,
}

impl Conversation {
    pub(super) fn start(&mut self, raw: &str) -> Result<String, String> {
        let text = if let Some(args) = raw.strip_prefix("/ask ") {
            let mut words = args.splitn(3, ' ');
            let port = match words.next() {
                Some("ollama") => 11434,
                Some("lmstudio") => 1234,
                _ => {
                    return Err(
                        "Use /ask ollama MODEL QUESTION or /ask lmstudio MODEL QUESTION.".into(),
                    )
                }
            };
            let model = words
                .next()
                .filter(|m| {
                    !m.is_empty()
                        && m.len() <= 128
                        && !m.to_lowercase().contains("cloud")
                        && m.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"/.-_:".contains(&c))
                })
                .ok_or("Choose an installed local model.")?;
            *self = Self {
                port,
                model: model.into(),
                turns: Default::default(),
            };
            words.next().unwrap_or("")
        } else {
            if self.turns.is_empty() {
                return Err("Start a conversation with /ask first.".into());
            }
            raw.strip_prefix("/follow ")
                .ok_or("Add a follow-up question.")?
        };
        if text.trim().is_empty() || text.len() > 2048 || text.contains(char::is_control) {
            return Err("Use a question up to 2048 bytes on one line.".into());
        }
        Ok(text.into())
    }

    pub(super) fn review(&self, text: &str) -> String {
        format!("Share text with {} at 127.0.0.1:{} and include {} previous exchanges? The local server may forward text.\n{text:?}",self.model,self.port,self.turns.len())
    }

    fn payload(&self, text: &str) -> Value {
        let mut messages = vec![
            json!({"role":"system","content":"Answer the user's question in a JSON object with one string field named answer. You cannot observe or act on the desktop. Do not claim to have taken any action."}),
        ];
        for (q, a) in &self.turns {
            messages.push(json!({"role":"user","content":q}));
            messages.push(json!({"role":"assistant","content":json!({"answer":a}).to_string()}));
        }
        messages.push(json!({"role":"user","content":text}));
        json!({"model":self.model,"messages":messages,"stream":false,"response_format":{"type":"json_object"}})
    }

    pub(super) fn ask(&mut self, s: &Session, question: String) -> Result<String, String> {
        if !s.active() {
            return Err("Stopped.".into());
        }
        let body = self.payload(&question).to_string();
        let response = post(s, self.port, &body)?;
        let reply: Reply = serde_json::from_str(
            response["choices"][0]["message"]["content"]
                .as_str()
                .ok_or("Missing answer.")?,
        )
        .map_err(|_| "Unexpected response. This model must support JSON answers.")?;
        if !s.active()
            || reply.answer.trim().is_empty()
            || reply.answer.len() > 8192
            || reply.answer.contains('\0')
        {
            return Err("No usable answer.".into());
        }
        if self.turns.len() == 4 {
            self.turns.pop_front();
        }
        self.turns.push_back((question, reply.answer.clone()));
        Ok(reply.answer)
    }
}

// No proxies, name resolution, redirects, retries or credential inheritance.
// Request a close-delimited HTTP/1.0 response and reject other encodings.
fn post(s: &Session, port: u16, body: &str) -> Result<Value, String> {
    let mut socket = TcpStream::connect_timeout(
        &(Ipv4Addr::LOCALHOST, port).into(),
        Duration::from_millis(300),
    )
    .map_err(|_| "Local model server unavailable.")?;
    socket
        .set_read_timeout(Some(Duration::from_millis(100)))
        .map_err(|_| "Could not set timeout.")?;
    socket
        .set_write_timeout(Some(Duration::from_millis(300)))
        .map_err(|_| "Could not set timeout.")?;
    if !s.active() {
        return Err("Stopped.".into());
    }
    write!(socket,"POST /v1/chat/completions HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).map_err(|_|"Could not send request.")?;
    let mut bytes = Vec::new();
    let mut buf = [0; 4096];
    loop {
        if !s.active() {
            return Err("Stopped.".into());
        }
        match socket.read(&mut buf) {
            Ok(0) => break,
            Ok(n) if bytes.len() + n <= 131072 => bytes.extend_from_slice(&buf[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => continue,
            _ => return Err("Incomplete or oversized model response.".into()),
        }
    }
    let raw = std::str::from_utf8(&bytes).map_err(|_| "Invalid response.")?;
    let (headers, json) = raw.split_once("\r\n\r\n").ok_or("Incomplete response.")?;
    if headers
        .lines()
        .next()
        .and_then(|h| h.split_whitespace().nth(1))
        != Some("200")
    {
        return Err("The local server rejected the request. Check the model name.".into());
    }
    serde_json::from_str(json).map_err(|_| "Invalid local model response.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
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
            write!(stream, "HTTP/1.0 200 OK\r\n\r\n{answer}").unwrap();
        });
        let mut c = Conversation::default();
        let q = c.start("/ask ollama demo hello").unwrap();
        c.port = port;
        assert_eq!(c.ask(&Session::new(), q).unwrap(), "click Send");
        fixture.join().unwrap();
        let next = c.start("/follow what did I ask?").unwrap();
        assert_eq!(c.payload(&next)["messages"][1]["content"], "hello");
        c.start("/ask lmstudio other hello").unwrap();
        assert!(c.turns.is_empty());
        assert!(c.start("/ask example.org other hello").is_err());
        assert!(c.start("/ask ollama demo:cloud hello").is_err());
    }
}
