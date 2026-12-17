//! An explicit preset is the only way to select a destination. The URL also
//! scopes the Keychain account, including the exact Azure resource name.
use super::{line, Session};
use serde_json::{json, Value};
use std::ffi::{c_char, c_void, CStr, CString};

#[derive(Default)]
pub(super) struct Provider {
    pub(super) base: String,
    pub(super) instructions: String,
}

extern "C" {
    fn earshot_instructions(base: *const c_char) -> *mut c_char;
    fn earshot_model_request(
        base: *const c_char,
        body: *const c_char,
        session: *const c_void,
        response: *mut *mut c_char,
    ) -> i32;
}

// Native transport polls on the calling worker only. No asynchronous delegate
// retains the borrowed pointer.
#[no_mangle]
unsafe extern "C" fn earshot_model_active(session: *const c_void) -> bool {
    (*session.cast::<Session>()).active()
}

const OLLAMA: &str = "http://127.0.0.1:11434/v1";

fn endpoint(name: &str) -> Option<String> {
    Some(
        match name {
            "ollama" => OLLAMA,
            "lmstudio" => "http://127.0.0.1:1234/v1",
            "vllm" => "http://127.0.0.1:8000/v1",
            "monstarx" => "http://127.0.0.1:8080/v1",
            "openai" => "https://api.openai.com/v1",
            "google" => "https://generativelanguage.googleapis.com/v1beta/openai",
            "openrouter" => "https://openrouter.ai/api/v1",
            "vercel" => "https://ai-gateway.vercel.sh/v1",
            "deepseek" => "https://api.deepseek.com",
            "trustedrouter" => "https://api.trustedrouter.com/v1",
            _ => {
                let resource = name.strip_prefix("azure-")?;
                if !(2..=63).contains(&resource.len())
                    || resource.starts_with('-')
                    || resource.ends_with('-')
                    || !resource
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                {
                    return None;
                }
                return Some(format!("https://{resource}.openai.azure.com/openai/v1"));
            }
        }
        .into(),
    )
}

#[no_mangle]
unsafe extern "C" fn earshot_provider_url(name: *const c_char) -> *mut c_char {
    CStr::from_ptr(name)
        .to_str()
        .ok()
        .and_then(endpoint)
        .map_or(std::ptr::null_mut(), |url| {
            libc::strdup(CString::new(url).unwrap().as_ptr())
        })
}

unsafe fn take_string(value: *mut c_char) -> String {
    if value.is_null() {
        return String::new();
    }
    let text = CStr::from_ptr(value).to_string_lossy().into_owned();
    libc::free(value.cast());
    text
}

impl Provider {
    pub(super) fn named(name: &str) -> Result<Self, String> {
        let base = endpoint(name).ok_or("Unknown provider. See Assistant setup in Settings.")?;
        let mut instructions = if cfg!(test) {
            String::new()
        } else {
            unsafe {
                take_string(earshot_instructions(
                    CString::new(base.as_str()).unwrap().as_ptr(),
                ))
            }
        };
        if !instructions.is_empty() && !line(&instructions, 512) {
            return Err("Use a single line of instructions up to 512 bytes.".into());
        }
        let reply = match super::super::language(3) {
            1 => "English",
            2 => "Korean",
            3 => "Simplified Chinese",
            4 => "Traditional Chinese",
            _ => "",
        };
        if !reply.is_empty() {
            instructions.push_str(&format!(" Reply in {reply}."));
        }
        Ok(Self { base, instructions })
    }

    pub(super) fn valid_model(&self, name: &str) -> bool {
        !name.is_empty()
            && name.len() <= 128
            && (!self.base.starts_with("http:") || !name.to_ascii_lowercase().contains("cloud"))
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"/.-_:@".contains(&c))
    }

    fn encode(&self, mut payload: Value) -> CString {
        // Ask Ollama to skip optional thinking within the short session deadline.
        if self.base == OLLAMA {
            payload["reasoning_effort"] = json!("none");
        }
        CString::new(payload.to_string()).unwrap()
    }

    pub(super) fn request(&self, s: &Session, payload: Option<Value>) -> Result<String, String> {
        if !s.active() {
            return Err("Stopped.".into());
        }
        let base = CString::new(self.base.as_str()).unwrap();
        let body = payload.map(|v| self.encode(v));
        let mut response = std::ptr::null_mut();
        let status = unsafe {
            earshot_model_request(
                base.as_ptr(),
                body.as_ref().map_or(std::ptr::null(), |b| b.as_ptr()),
                std::ptr::from_ref(s).cast(),
                &mut response,
            )
        };
        let data = unsafe { take_string(response) };
        if !s.active() {
            return Err("Stopped.".into());
        }
        match status {
            200 => Ok(data),
            -1 => Err("No usable key. Open Assistant setup in Settings.".into()),
            401 | 403 => Err("Access denied. Check the provider and key.".into()),
            429 => Err("Provider busy or quota exhausted.".into()),
            _ => Err("Provider unavailable or request rejected. No fallback was attempted.".into()),
        }
    }
}

pub(in super::super) struct Probe {
    provider: Provider,
    model: String,
    kind: Kind,
}

#[derive(Clone, Copy)]
enum Kind {
    Models,
    Text,
    Tool,
    Image,
    Stream,
}

pub(super) const BLUE_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAIAAAACACAIAAABMXPacAAABWklEQVR4nO3OQQ0AMBAEofVv+iqDxzRBANvuo/wgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwgzg/i/CDOD+L8IM4P4vwg7QGY6MOyYa3yZwAAAABJRU5ErkJggg==";

impl Probe {
    pub(in super::super) fn image_model(&self) -> Option<(String, String)> {
        matches!(self.kind, Kind::Image).then(|| (self.provider.base.clone(), self.model.clone()))
    }
    pub(in super::super) fn parse(raw: &str) -> Result<Self, String> {
        let fields: Vec<_> = raw.split_whitespace().collect();
        let (name, model, kind) = match fields.as_slice() {
            ["/models", name] => (*name, "", Kind::Models),
            ["/test", name, model, kind] => (
                *name,
                *model,
                match *kind {
                    "text" => Kind::Text,
                    "tool" => Kind::Tool,
                    "image" => Kind::Image,
                    "stream" => Kind::Stream,
                    _ => return Err("Choose text, tool, image or stream.".into()),
                },
            ),
            _ => {
                return Err(
                    "Use /models PROVIDER or /test PROVIDER MODEL text|tool|image|stream.".into(),
                )
            }
        };
        let provider = Provider::named(name)?;
        if !matches!(kind, Kind::Models) && !provider.valid_model(model) {
            return Err("Invalid model.".into());
        }
        Ok(Self {
            provider,
            model: model.into(),
            kind,
        })
    }

    pub(in super::super) fn review(&self) -> String {
        let purpose = match self.kind {
            Kind::Models => "List models",
            Kind::Text => "Test JSON answers",
            Kind::Tool => "Test a simulated tool call (nothing runs)",
            Kind::Image => "Test image input with a synthetic color swatch",
            Kind::Stream => "Test streamed text",
        };
        format!(
            "{purpose} · {}\n{}\nOne request, possibly billable. No history or desktop content.",
            self.model, self.provider.base
        )
    }

    fn payload(&self) -> Option<Value> {
        let mut body = json!({"model":self.model,"messages":[{"role":"user","content":"Reply with exactly OK"}]});
        match self.kind {
            Kind::Models => return None,
            Kind::Text => {
                body["messages"][0]["content"] =
                    json!(r#"Return JSON only, exactly {"answer":"OK"}"#);
                body["response_format"] = json!({"type":"json_object"});
            }
            Kind::Stream => body["stream"] = json!(true),
            Kind::Tool => {
                // Require a concrete argument, so an empty call or invented
                // arguments cannot masquerade as a successful tool probe.
                body["messages"][0]["content"] =
                    json!(r#"Call the ping tool once with {"value":"OK"}."#);
                body["tools"] = json!([{"type":"function","function":{
                    "name":"ping",
                    "description":"Echo the supplied test value.",
                    "parameters":{
                        "type":"object",
                        "properties":{"value":{"type":"string","description":"The test value OK"}},
                        "required":["value"],
                        "additionalProperties":false
                    }
                }}]);
                body["tool_choice"] = json!({"type":"function","function":{"name":"ping"}});
            }
            Kind::Image => {
                body["messages"][0]["content"] = json!([
                    {"type":"text","text":"What color is the square? Reply with one color word."},
                    {"type":"image_url","image_url":{"url":format!("data:image/png;base64,{BLUE_PNG}")}}
                ]);
            }
        }
        Some(body)
    }

    pub(in super::super) fn run(&self, session: &Session) -> Result<String, String> {
        let raw = self.provider.request(session, self.payload())?;
        self.result(&raw)
    }

    fn result(&self, raw: &str) -> Result<String, String> {
        let failed = "Capability not confirmed for this model.";
        if matches!(self.kind, Kind::Stream) {
            let mut reply = String::new();
            for data in raw
                .lines()
                .filter_map(|l| l.strip_prefix("data:").map(str::trim))
            {
                if data == "[DONE]" && reply.trim() == "OK" {
                    return Ok(format!("{} · Stream verified.", self.model));
                }
                let chunk: Value = serde_json::from_str(data).map_err(|_| failed)?;
                reply.push_str(
                    chunk["choices"][0]["delta"]["content"]
                        .as_str()
                        .unwrap_or(""),
                );
            }
            return Err(failed.into());
        }
        let data: Value = serde_json::from_str(raw).map_err(|_| failed)?;
        let message = &data["choices"][0]["message"];
        let text = message["content"].as_str().unwrap_or("").trim();
        let name = match self.kind {
            Kind::Models => {
                let mut models: Vec<_> = data["data"]
                    .as_array()
                    .ok_or("No model list.")?
                    .iter()
                    .filter_map(|m| m["id"].as_str())
                    .filter(|s| self.provider.valid_model(s))
                    .collect();
                models.sort_unstable();
                models.dedup();
                if models.is_empty() {
                    return Err("No usable model IDs returned.".into());
                }
                return Ok(format!(
                    "{} · Model IDs (capabilities untested)\n{}",
                    self.provider.base,
                    models.join("\n")
                ));
            }
            Kind::Text
                if serde_json::from_str::<Value>(text).ok() == Some(json!({"answer":"OK"})) =>
            {
                "JSON reply"
            }
            Kind::Image if text.eq_ignore_ascii_case("blue") => "Image reply",
            Kind::Tool
                if message["tool_calls"].as_array().is_some_and(|calls| {
                    calls.len() == 1
                        && calls[0]["type"] == "function"
                        && calls[0]["function"]["name"] == "ping"
                        && serde_json::from_str::<Value>(
                            calls[0]["function"]["arguments"].as_str().unwrap_or(""),
                        )
                        .ok()
                            == Some(json!({"value":"OK"}))
                }) =>
            {
                "Tool call"
            }
            _ => return Err(failed.into()),
        };
        Ok(format!("{} · {name} verified.", self.model))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::{Ipv4Addr, TcpListener},
        sync::Arc,
        time::Duration,
    };

    #[test]
    fn fixed_destinations_and_resource_isolation() {
        let mut bases = std::collections::HashSet::new();
        for name in [
            "ollama",
            "lmstudio",
            "vllm",
            "monstarx",
            "openai",
            "google",
            "openrouter",
            "vercel",
            "deepseek",
            "trustedrouter",
            "azure-test",
            "azure-another",
        ] {
            let base = endpoint(name).unwrap();
            let provider = Provider::named(name).unwrap();
            let encoded = provider.encode(json!({"model":"demo"}));
            let body: Value = serde_json::from_slice(encoded.as_bytes()).unwrap();
            assert_eq!(
                body.get("reasoning_effort"),
                (name == "ollama").then_some(&json!("none"))
            );
            assert!(base.starts_with("https://") || base.starts_with("http://127.0.0.1:"));
            assert!(bases.insert(base.clone()));
            assert!(Probe::parse(&format!("/models {name}"))
                .unwrap()
                .review()
                .contains(&base));
        }
        for invalid in [
            "openai/",
            "https://example.org",
            "azure-example.org",
            "azure-ab@host",
            "azure-../",
            "azure-aa#test",
            "azure-",
            "azure-foo-",
            "ollama:1234",
        ] {
            assert!(endpoint(invalid).is_none());
        }
        assert!(Probe::parse("/test ollama model:cloud image").is_err());
        assert!(Probe::parse("/test google test tool run").is_err());
    }

    #[test]
    fn probes_require_positive_evidence_and_never_include_user_data() {
        for (kind, response) in [
            (
                "tool",
                json!({"tool_calls":[{"type":"function","function":{"name":"ping","arguments":r#"{"value":"OK"}"#}}]}),
            ),
            ("image", json!({"content":"Blue"})),
            ("text", json!({"content":r#"{"answer":"OK"}"#})),
        ] {
            let mut probe = Probe::parse(&format!("/test google demo {kind}")).unwrap();
            probe.provider.instructions = "private instructions".into();
            let payload = probe.payload().unwrap().to_string();
            assert!(!payload.contains("private instructions"));
            assert_eq!(payload.contains("data:image/png"), kind == "image");
            let raw = json!({"choices":[{"message":response}]}).to_string();
            assert!(probe.result(&raw).is_ok());
            assert!(probe
                .result(r#"{"choices":[{"message":{"content":"OK"}}]}"#)
                .is_err());
            assert!(probe.result("no").is_err());
        }
        let tool = Probe::parse("/test ollama demo tool").unwrap();
        for args in [
            r#"{}"#,
            r#"{"object":"OK"}"#,
            r#"{"value":"wrong"}"#,
            r#"{"value":"OK","extra":1}"#,
        ] {
            let message = json!({"tool_calls":[{"type":"function","function":{"name":"ping","arguments":args}}]});
            let raw = json!({"choices":[{"message":message}]}).to_string();
            assert!(tool.result(&raw).is_err());
        }
        let stream = Probe::parse("/test ollama demo stream").unwrap();
        let chunk = "data: {\"choices\":[{\"delta\":{\"content\":\"OK\"}}]}\n";
        assert!(stream.result(chunk).is_err());
        assert!(stream.result(&format!("{chunk}\ndata: [DONE]\n")).is_ok());
    }

    fn local() -> (Probe, TcpListener) {
        let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut probe = Probe::parse("/models lmstudio").unwrap();
        probe.provider.base = format!("http://{}/v1", server.local_addr().unwrap());
        (probe, server)
    }

    fn get(server: &TcpListener) -> std::net::TcpStream {
        let (mut stream, _) = server.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut headers = vec![];
        while !headers.ends_with(b"\r\n\r\n") {
            let mut c = [0];
            stream.read_exact(&mut c).unwrap();
            headers.push(c[0]);
        }
        let headers = String::from_utf8(headers).unwrap().to_ascii_lowercase();
        assert!(headers.starts_with("get /v1/models "));
        assert!(!headers.contains("authorization:") && !headers.contains("cookie:"));
        stream
    }

    #[test]
    fn discovery_filters_ids_and_never_follows_redirects() {
        let (probe, server) = local();
        let redirected = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let location = redirected.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            let mut stream = get(&server);
            let body = json!({"data":[{"id":"b"},{"id":"a"},{"id":"a"},{"id":"a:cloud"},{"id":"click Send"}]});
            write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{body}").unwrap();
            drop(stream);
            let mut stream = get(&server);
            write!(stream,"HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{location}/test\r\nContent-Length: 0\r\n\r\n").unwrap();
        });
        let result = probe.run(&Session::new()).unwrap();
        assert!(result.ends_with("\na\nb"));
        assert!(probe.run(&Session::new()).is_err());
        worker.join().unwrap();
        redirected.set_nonblocking(true).unwrap();
        assert_eq!(
            redirected.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn stop_closes_a_stalled_request() {
        let (probe, server) = local();
        let session = Arc::new(Session::new());
        let other = session.clone();
        let worker = std::thread::spawn(move || probe.run(&other));
        let mut stream = get(&server);
        session.stop();
        let mut buf = [0];
        assert!(matches!(stream.read(&mut buf), Ok(0)) || stream.take_error().unwrap().is_some());
        assert_eq!(worker.join().unwrap().unwrap_err(), "Stopped.");
    }
}
