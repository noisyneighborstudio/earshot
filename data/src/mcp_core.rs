//! Core JSON-RPC 2.0 MCP handler shared by `earshot-mcp` (stdio) and the Remote Streamable HTTP
//! transport (`mcp_remote`).

use crate::notes_index::{NotesLibrary, ToolArguments};
use crate::voice_actions::{describe_action_json_error, ActionLibrary, VoiceAction};
use serde::Serialize;
use serde_json::{json, Value};

pub const INSTRUCTIONS: &str = "\
Earshot (NN Earshot) records the user's calls and voice notes on their Mac, transcribes them, and \
writes markdown notes with action items (\"- [ ] Owner: task\"). Start with search_notes or \
list_meetings; then get_meeting for full notes, and its transcript only when you need exact wording \
(page it with transcript_offset). Dates are the user's local time. A meeting with status \"recording\" \
is still being recorded (or was interrupted): its transcript is partial and it has no notes yet.";

/// Handles one newline-delimited JSON-RPC 2.0 message string. Returns `None` for notifications.
pub fn handle_line(
    raw: &str,
    library: &mut NotesLibrary,
    actions: &ActionLibrary,
) -> Option<Value> {
    let msg: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(e) => {
            return Some(rpc_error(Value::Null, -32700, &format!("Parse error: {e}")));
        }
    };
    handle_json_value(&msg, library, actions)
}

/// Handles a parsed JSON-RPC 2.0 request object or batch array.
/// Returns `None` if every message in the payload is a notification.
pub fn handle_json_value(
    msg: &Value,
    library: &mut NotesLibrary,
    actions: &ActionLibrary,
) -> Option<Value> {
    if let Some(arr) = msg.as_array() {
        if arr.is_empty() {
            return Some(rpc_error(
                Value::Null,
                -32600,
                "Invalid Request: empty batch",
            ));
        }
        let mut replies = Vec::new();
        for item in arr {
            if let Some(r) = handle_single(item, library, actions) {
                replies.push(r);
            }
        }
        if replies.is_empty() {
            None
        } else {
            Some(Value::Array(replies))
        }
    } else {
        handle_single(msg, library, actions)
    }
}

fn handle_single(
    msg: &Value,
    library: &mut NotesLibrary,
    actions: &ActionLibrary,
) -> Option<Value> {
    let id = msg.get("id").cloned();
    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        return id.map(|req_id| rpc_error(req_id, -32600, "Invalid Request: missing method"));
    };

    // JSON-RPC notifications carry no `id` and expect no response.
    if id.is_none() || method.starts_with("notifications/") {
        return None;
    }
    let req_id = id.unwrap();
    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

    match dispatch_method(method, &params, library, actions) {
        Ok(result) => Some(json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": result,
        })),
        Err((code, message)) => Some(rpc_error(req_id, code, &message)),
    }
}

pub fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        }
    })
}

pub fn dispatch_method(
    method: &str,
    params: &Value,
    library: &mut NotesLibrary,
    actions: &ActionLibrary,
) -> Result<Value, (i32, String)> {
    match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2025-03-26");
            let negotiated = match requested {
                "2024-11-05" => "2024-11-05",
                "2025-06-18" => "2025-06-18",
                _ => "2025-03-26",
            };
            Ok(json!({
                "protocolVersion": negotiated,
                "capabilities": {
                    "prompts": { "listChanged": false },
                    "resources": { "subscribe": false, "listChanged": false },
                    "tools": { "listChanged": false }
                },
                "serverInfo": {
                    "name": "earshot",
                    "title": "NN Earshot",
                    "version": "0.1.0"
                },
                "instructions": INSTRUCTIONS
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": all_tools_schema() })),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "Missing tool `name`.".to_string()))?;
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            Ok(call_tool(name, arguments, library, actions))
        }
        "resources/list" => {
            let cursor = params.get("cursor").and_then(Value::as_str);
            let all = library.summaries().map_err(|e| (-32602, e))?;
            let start = cursor
                .and_then(|c| c.parse::<usize>().ok())
                .unwrap_or(0)
                .min(all.len());
            let end = (start + 100).min(all.len());
            let resources: Vec<Value> = all[start..end]
                .iter()
                .map(|s| {
                    json!({
                        "name": s.title,
                        "uri": format!("earshot://meeting/{}", s.id),
                        "description": format!("{} · {} · {}", s.date, s.kind.as_str(), s.status.as_str()),
                        "mimeType": "text/markdown"
                    })
                })
                .collect();
            let mut out = json!({ "resources": resources });
            if end < all.len() {
                out["nextCursor"] = Value::String(end.to_string());
            }
            Ok(out)
        }
        "resources/templates/list" => Ok(json!({
            "resourceTemplates": [{
                "uriTemplate": "earshot://meeting/{id}",
                "name": "Meeting",
                "description": "A meeting's notes and full transcript, as markdown.",
                "mimeType": "text/markdown"
            }]
        })),
        "resources/read" => {
            let uri = params
                .get("uri")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "`uri` is required.".to_string()))?;
            if !uri.starts_with("earshot://meeting/") {
                return Err((-32602, format!("Unknown resource {uri}")));
            }
            let md = library.markdown(uri).map_err(|e| (-32602, e))?;
            Ok(json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "text/markdown",
                    "text": md
                }]
            }))
        }
        "prompts/list" => Ok(json!({
            "prompts": [{
                "name": "meeting_brief",
                "description": "Brief me before a meeting with someone, from past Earshot notes.",
                "arguments": [
                    { "name": "person", "description": "Who the meeting is with.", "required": true },
                    { "name": "topic", "description": "What it's about (optional)." }
                ]
            }]
        })),
        "prompts/get" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if name != "meeting_brief" {
                return Err((-32602, format!("Unknown prompt {name}")));
            }
            let args_obj = params.get("arguments");
            let person = args_obj
                .and_then(|a| a.get("person"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .ok_or_else(|| (-32602, "`person` is required.".to_string()))?;
            let topic = args_obj
                .and_then(|a| a.get("topic"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty());
            let text = library.brief(person, topic).map_err(|e| (-32602, e))?;
            Ok(json!({
                "description": format!("Brief for a meeting with {person}"),
                "messages": [{
                    "role": "user",
                    "content": {
                        "type": "text",
                        "text": text
                    }
                }]
            }))
        }
        _ => Err((-32601, format!("Method not found: {method}"))),
    }
}

#[derive(Serialize)]
struct ActionListOutput {
    actions: Vec<VoiceAction>,
    proposed: Vec<VoiceAction>,
    invalid: Vec<String>,
}

pub fn call_tool(
    name: &str,
    arguments: Value,
    library: &mut NotesLibrary,
    actions: &ActionLibrary,
) -> Value {
    let outcome: Result<String, String> = (|| match name {
        "list_actions" => {
            let (approved, inv_a) = actions.load(false);
            let (proposed, inv_p) = actions.load(true);
            let list = ActionListOutput {
                actions: approved.into_iter().map(|e| e.action).collect(),
                proposed: proposed.into_iter().map(|e| e.action).collect(),
                invalid: inv_a
                    .into_iter()
                    .chain(inv_p)
                    .map(|inv| {
                        let fname = inv
                            .file
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("invalid.json");
                        format!("{fname}: {}", inv.problem)
                    })
                    .collect(),
            };
            NotesLibrary::output_json(&list)
        }
        "propose_action" => {
            let action: VoiceAction = serde_json::from_value(arguments)
                .map_err(|e| format!("Invalid action: {}", describe_action_json_error(&e)))?;
            if let Some(problem) = action.problems().into_iter().next() {
                return Err(format!("Invalid action: {problem}"));
            }
            actions
                .propose(&action)
                .map_err(|e| format!("Invalid action: {e}"))?;
            let mut text = format!(
                "Proposed \"{}\". The user approves it in NN Earshot › Settings › Voice Commands before it can run.",
                action.name
            );
            let clashes = ActionLibrary::collisions(&action, &actions.load(false).0);
            if !clashes.is_empty() {
                text.push_str(&format!(
                    " Note: these phrases are already used at the same scope: {}.",
                    clashes.join(", ")
                ));
            }
            Ok(text)
        }
        _ => {
            let parsed_args: ToolArguments = serde_json::from_value(arguments).map_err(|e| {
                format!(
                    "Invalid arguments: {}.",
                    NotesLibrary::describe_json_error(&e)
                )
            })?;
            match name {
                "search_notes" => NotesLibrary::output_json(&library.search(&parsed_args)?),
                "list_meetings" => NotesLibrary::output_json(&library.list(&parsed_args)?),
                "get_meeting" => NotesLibrary::output_json(&library.meeting(&parsed_args)?),
                "list_action_items" => {
                    NotesLibrary::output_json(&library.action_items(&parsed_args)?)
                }
                "search_dictations" => {
                    NotesLibrary::output_json(&library.dictations(&parsed_args)?)
                }
                other => Err(format!("Unknown tool '{other}'.")),
            }
        }
    })();

    match outcome {
        Ok(text) => json!({
            "content": [{ "type": "text", "text": text }],
            "isError": false
        }),
        Err(err) => json!({
            "content": [{ "type": "text", "text": err }],
            "isError": true
        }),
    }
}

fn filters_properties() -> serde_json::Map<String, Value> {
    let Value::Object(map) = json!({
        "kind": { "type": "string", "enum": ["meeting", "note"], "description": "meeting = a call; note = a voice note (just the user)." },
        "participant": { "type": "string", "description": "Name, or part of one, of someone who spoke." },
        "platform": { "type": "string", "description": "Call app, e.g. Zoom, Microsoft Teams, Chrome." },
        "folder": { "type": "string", "description": "Exact folder name." },
        "starred": { "type": "boolean" },
        "status": { "type": "string", "enum": ["recording", "notes_pending", "notes_failed", "ready"] },
        "after": { "type": "string", "description": "Started on or after: 2026-03-14 or ISO 8601 date-time." },
        "before": { "type": "string", "description": "Started before; a bare date includes that whole day." }
    }) else {
        unreachable!()
    };
    map
}

fn paging_properties(fallback: i64, upper: i64) -> serde_json::Map<String, Value> {
    let Value::Object(map) = json!({
        "limit": { "type": "integer", "minimum": 1, "maximum": upper, "description": format!("Default {fallback}.") },
        "offset": { "type": "integer", "minimum": 0, "description": "Skip this many; use next_offset from the last page." }
    }) else {
        unreachable!()
    };
    map
}

fn read_only_annotations() -> Value {
    json!({
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false
    })
}

pub fn all_tools_schema() -> Vec<Value> {
    let mut search_props = filters_properties();
    search_props.extend(paging_properties(10, 50));
    search_props.insert(
        "query".into(),
        json!({ "type": "string", "description": "Words or a phrase to look for." }),
    );
    search_props.insert(
        "mode".into(),
        json!({ "type": "string", "enum": ["hybrid", "lexical"], "description": "lexical = keywords only. Default hybrid." }),
    );

    let mut list_props = filters_properties();
    list_props.extend(paging_properties(20, 100));

    let mut action_items_props = filters_properties();
    action_items_props.extend(paging_properties(50, 200));
    action_items_props.insert(
        "state".into(),
        json!({ "type": "string", "enum": ["open", "done", "all"], "description": "Default open." }),
    );
    action_items_props.insert(
        "owner".into(),
        json!({ "type": "string", "description": "Owner name, or part of one (\"Me\" = the user, \"Unassigned\")." }),
    );
    action_items_props.insert(
        "meeting_id".into(),
        json!({ "type": "string", "description": "Only this meeting's items." }),
    );

    let mut dictations_props = paging_properties(20, 200);
    dictations_props.insert(
        "query".into(),
        json!({ "type": "string", "description": "Text to look for. Omit to list recent dictations." }),
    );
    dictations_props.insert(
        "app".into(),
        json!({ "type": "string", "description": "App dictated into, or part of its name." }),
    );
    dictations_props.insert(
        "after".into(),
        json!({ "type": "string", "description": "On or after: 2026-03-14 or ISO 8601 date-time." }),
    );
    dictations_props.insert(
        "before".into(),
        json!({ "type": "string", "description": "Before; a bare date includes that whole day." }),
    );

    vec![
        json!({
            "name": "search_notes",
            "description": "Ranked search across meeting and voice-note titles, people, notes, action items, and transcripts. Hybrid by default: keyword ranking (BM25) fused with on-device semantic similarity, so paraphrases can match too (match = lexical, semantic, or both). Returns meetings with short snippets; transcript snippets include `line` for get_meeting's transcript_offset.",
            "inputSchema": {
                "type": "object",
                "properties": search_props,
                "required": ["query"]
            },
            "annotations": read_only_annotations()
        }),
        json!({
            "name": "list_meetings",
            "description": "Meetings and voice notes, newest first, with status, people, and open action-item counts. No notes text; use get_meeting.",
            "inputSchema": {
                "type": "object",
                "properties": list_props,
                "required": []
            },
            "annotations": read_only_annotations()
        }),
        json!({
            "name": "get_meeting",
            "description": "One meeting's metadata and markdown notes. Set include_transcript for the transcript, paged as \"[mm:ss] Speaker: text\" lines (Me = the user).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Meeting id (or its first 8+ characters)." },
                    "include_transcript": { "type": "boolean", "description": "Default false." },
                    "transcript_offset": { "type": "integer", "minimum": 0, "description": "First line to return. Default 0." },
                    "transcript_limit": { "type": "integer", "minimum": 1, "maximum": 1000, "description": "Default 200." }
                },
                "required": ["id"]
            },
            "annotations": read_only_annotations()
        }),
        json!({
            "name": "list_action_items",
            "description": "Action items from meeting notes, newest meeting first. Owner \"Me\" is the user.",
            "inputSchema": {
                "type": "object",
                "properties": action_items_props,
                "required": []
            },
            "annotations": read_only_annotations()
        }),
        json!({
            "name": "search_dictations",
            "description": "The user's recent dictations (text Earshot typed into apps), newest first.",
            "inputSchema": {
                "type": "object",
                "properties": dictations_props,
                "required": []
            },
            "annotations": read_only_annotations()
        }),
        json!({
            "name": "list_actions",
            "description": "The user's Earshot voice commands: approved actions and proposals awaiting approval. The user holds their dictation key + Control and speaks; any menu item of the frontmost app also works without an action.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "required": []
            },
            "annotations": read_only_annotations()
        }),
        json!({
            "name": "propose_action",
            "description": "Propose a new voice command for the user. It's saved as a proposal; the user approves it in NN Earshot › Settings › Voice Commands before it runs. Steps run in order; each has exactly one key. Prefer a menu step (exact menu titles) over a keystroke. Phrases are spoken, lowercase, no punctuation; {name} captures words as a parameter usable in open_url, which also gets {url} (frontmost page) and {app}.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "Short title, e.g. \"Search GitHub\"." },
                    "say": { "type": "array", "items": { "type": "string" }, "minItems": 1, "description": "1-4 phrases, e.g. [\"search github for {query}\"]." },
                    "when": {
                        "type": "object",
                        "description": "Omit for everywhere. Most specific match wins.",
                        "properties": {
                            "app": { "type": "string", "description": "Frontmost app's bundle id, e.g. com.apple.Safari." },
                            "url": { "type": "string", "description": "Glob on the frontmost window's URL, e.g. *://github.com/*." }
                        }
                    },
                    "steps": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "description": "One of: {\"open_app\": \"Notes\"}, {\"open_url\": \"https://…{query}\"}, {\"keystroke\": \"cmd+shift+d\"}, {\"menu\": [\"File\", \"Export as PDF…\"]}, {\"shortcut\": \"Shortcut name\"}.",
                            "properties": {
                                "open_app": { "type": "string" },
                                "open_url": { "type": "string" },
                                "keystroke": { "type": "string" },
                                "menu": { "type": "array", "items": { "type": "string" } },
                                "shortcut": { "type": "string" }
                            }
                        }
                    }
                },
                "required": ["name", "say", "steps"]
            },
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            }
        }),
    ]
}
