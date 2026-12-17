#![allow(unused_imports)]
use crate::agents_cli::{
    current_app_and_helper, install_agent, list_system_shortcuts, probe_all_agents, remove_agent,
    AgentKind, AgentStatus, ClaudeCLI,
};
use crate::cfa_date::{CfDate, UpperUuid};
use crate::macos_ffi::{self, PermissionState};
use crate::model::{
    DetectedCall, DictionarySuggestionsState, DictionaryText, HistoryEntry, Hotkey, Line, Meeting,
    MeetingKind, MeetingMode, MeetingPlatform, MeetingSummarizer, MeetingTitler, PillDock, Speaker,
    StoredSuggestions, Vocabulary,
};
use crate::store::*;
use crate::voice_actions::{
    atomic_write, ActionEntry, ActionLibrary, ActionScope, ActionStep, CommandMatch,
    CommandMatcher, InvalidActionFile, Keystroke, Learned, LearningCandidates, Lesson, Phrase,
    RouterQuestion, VoiceAction, VoiceCommandsLogic,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

impl EarshotStore {
    pub(crate) fn finish_overlay_session(&mut self, spoken_override: &str, now: CfDate) {
        if self.settings.play_sounds {
            macos_ffi::play_sound("Pop");
        }
        macos_ffi::update_hotkey_monitor(self.settings.hotkey, false);
        let raw_text = if !spoken_override.trim().is_empty() {
            spoken_override.trim().to_string()
        } else {
            self.overlay.partial.trim().to_string()
        };
        let cleaned = self.vocabulary().apply(&raw_text);
        let was_command = self.overlay.is_command;
        self.overlay.phase = OverlayPhase::Idle;
        self.overlay.partial.clear();
        self.overlay.is_command = false;
        self.overlay.level = 0.0;

        if cleaned.is_empty() {
            return;
        }
        if was_command {
            self.execute_voice_command(&cleaned, now);
        } else {
            let focus = self
                .overlay
                .captured_focus
                .take()
                .unwrap_or_else(macos_ffi::capture_focus_context);
            let app_name = if focus.app_name.is_empty() {
                "Notes".to_string()
            } else {
                focus.app_name.clone()
            };
            let joined = crate::model::Spacing::join(&focus.before, &cleaned);
            let pasted = macos_ffi::insert_text_via_pasteboard(&joined);
            let entry = HistoryEntry::new(
                now,
                app_name,
                raw_text,
                Some(cleaned),
                (!pasted).then(|| "Couldn't paste".to_string()),
            );
            self.history.insert(0, entry);
            if self.history.len() > Self::HISTORY_LIMIT {
                self.history.truncate(Self::HISTORY_LIMIT);
            }
            self.persist_history();
            if !pasted {
                self.overlay.notice = Some(OverlayNotice {
                    kind: "clipboard".to_string(),
                    text: "Couldn't paste. Text copied — press ⌘V.".to_string(),
                    offer: None,
                    learned: None,
                    edit_file: None,
                    options: Vec::new(),
                });
            }
        }
        self.overlay.captured_focus = None;
    }

    pub(crate) fn execute_voice_command(&mut self, utterance: &str, now: CfDate) {
        let ctx = macos_ffi::capture_command_context();
        let app_name = if ctx.app_name.is_empty() {
            "Finder".to_string()
        } else {
            ctx.app_name.clone()
        };
        let matcher = CommandMatcher {
            actions: self.actions.iter().map(|e| e.action.clone()).collect(),
            menu: ctx.menu.clone(),
            apps: macos_ffi::installed_apps_map(),
            bundle_id: ctx.bundle_id.clone(),
            url: ctx.url.clone(),
        };
        if let Some(request) = VoiceCommandsLogic::action_request(utterance) {
            self.overlay.notice = Some(self.add_spoken_command(&request, &matcher, now));
        } else if let Some(matched) = matcher.match_utterance(utterance) {
            let msg = self.perform_command_match(&matched, &ctx);
            self.overlay.notice = Some(OverlayNotice {
                kind: "done".to_string(),
                text: msg,
                offer: None,
                learned: None,
                edit_file: None,
                options: Vec::new(),
            });
        } else {
            self.overlay.notice = Some(OverlayNotice {
                kind: "error".to_string(),
                text: format!(
                    "No command for “{utterance}” in {app_name}. Say “make an action …” to add one."
                ),
                offer: None,
                learned: None,
                edit_file: None,
                options: Vec::new(),
            });
        }
    }

    pub(crate) fn perform_command_match(
        &self,
        matched: &CommandMatch,
        ctx: &macos_ffi::NativeCommandContext,
    ) -> String {
        match matched {
            CommandMatch::Menu(item) => {
                let _ = macos_ffi::press_menu_item(ctx.pid, &ctx.app_name, &item.path);
                item.display()
            }
            CommandMatch::OpenApp { path, .. } => {
                let _ = macos_ffi::open_file_or_app(path);
                let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("App");
                format!("Opened {name}")
            }
            CommandMatch::OpenUrl { url, .. } => {
                let _ = macos_ffi::open_url_str(url);
                let host = url
                    .split("://")
                    .nth(1)
                    .and_then(|r| r.split('/').next())
                    .unwrap_or(url.as_str());
                format!("Opened {host}")
            }
            CommandMatch::Action(action, params) => {
                let mut values = params.clone();
                values.insert("app".into(), ctx.bundle_id.clone());
                values.insert("url".into(), ctx.url.clone().unwrap_or_default());
                for step in &action.steps {
                    match step {
                        ActionStep::OpenApp(name) => {
                            let apps = macos_ffi::installed_apps_map();
                            if let Some(p) = apps
                                .get(&Phrase::normalize(name))
                                .cloned()
                                .or_else(|| macos_ffi::url_for_app_bundle_id(name))
                            {
                                let _ = macos_ffi::open_file_or_app(&p);
                            }
                        }
                        ActionStep::OpenUrl(tpl) => {
                            let filled = Phrase::fill(tpl, &values);
                            let _ = macos_ffi::open_url_str(&filled);
                        }
                        ActionStep::Keystroke(keys) => {
                            if let Some(ks) = Keystroke::parse(keys) {
                                let _ = macos_ffi::press_keystroke(&ks);
                            }
                        }
                        ActionStep::Menu(path) => {
                            let _ = macos_ffi::press_menu_item(ctx.pid, &ctx.app_name, path);
                        }
                        ActionStep::Shortcut(_name) => {}
                    }
                }
                action.name.clone()
            }
        }
    }

    pub(crate) fn add_spoken_command(
        &mut self,
        request: &str,
        matcher: &CommandMatcher,
        now: CfDate,
    ) -> OverlayNotice {
        let result = VoiceCommandsLogic::spoken_lesson(request, matcher).and_then(|lesson| {
            let name = lesson.action.name.clone();
            let learned = self
                .save_lesson(lesson, now)?
                .ok_or("Phrase already saved.")?;
            Ok((name, learned))
        });
        let (kind, text, learned) = match result {
            Ok((name, learned)) => {
                let display = learned
                    .phrase
                    .split_whitespace()
                    .map(|word| if word == "i" { "I" } else { word })
                    .collect::<Vec<_>>()
                    .join(" ");
                (
                    "done",
                    format!("Added “{name}” · say “{display}”"),
                    Some(learned),
                )
            }
            Err(error) => ("error", error, None),
        };
        OverlayNotice {
            kind: kind.into(),
            text,
            learned,
            offer: None,
            edit_file: None,
            options: Vec::new(),
        }
    }

    fn save_lesson(&mut self, lesson: Lesson, now: CfDate) -> Result<Option<Learned>, String> {
        if let Some(root) = &self.root_dir {
            let lib = ActionLibrary::new(root.join("Actions"));
            let cands = LearningCandidates::new(root.join("Actions/.candidates.json"));
            let learned = VoiceCommandsLogic::remember_in_library(&lib, Some(&cands), &lesson)?;
            self.reload_actions();
            return Ok(learned);
        }
        Ok(Some(Learned {
            file: self.remember_in_memory(&lesson, now),
            phrase: lesson.phrase,
            target: lesson.target,
            previous: None,
            saved: None,
        }))
    }

    pub(crate) fn op_overlay_remember(&mut self, now: CfDate) -> ActionReplyData {
        let Some(lesson) = self.overlay.notice.as_ref().and_then(|n| n.offer.clone()) else {
            return ActionReplyData::ok();
        };
        self.overlay.notice = match self.save_lesson(lesson, now) {
            Ok(learned) => learned.map(|learned| OverlayNotice {
                kind: "done".into(),
                text: format!("Remembered “{}” for {}", learned.phrase, learned.target),
                offer: None,
                learned: Some(learned),
                edit_file: None,
                options: Vec::new(),
            }),
            Err(err) => return ActionReplyData::err(err),
        };
        self.sync_native_panels();
        ActionReplyData::ok()
    }

    pub(crate) fn remember_in_memory(&mut self, lesson: &Lesson, now: CfDate) -> PathBuf {
        if let Some(existing) = self
            .actions
            .iter_mut()
            .find(|e| e.action.steps == lesson.action.steps && e.action.when == lesson.action.when)
        {
            if existing.action.match_utterance(&lesson.phrase).is_none() {
                existing.action.learned.push(lesson.phrase.clone());
                existing.modified = now;
            }
            return existing.file.clone();
        }
        let slug = ActionLibrary::slug_for_name(&lesson.action.name);
        let file = PathBuf::from(format!(
            "/mem/Actions/{slug}-{}.json",
            self.next_mem_action_id
        ));
        self.next_mem_action_id += 1;
        let mut act = lesson.action.clone();
        act.say.clear();
        act.learned = vec![lesson.phrase.clone()];
        self.actions.push(ActionEntry {
            file: file.clone(),
            action: act,
            modified: now,
        });
        file
    }

    pub(crate) fn op_overlay_undo_learned(&mut self) -> ActionReplyData {
        let Some(learned) = self.overlay.notice.as_ref().and_then(|n| n.learned.clone()) else {
            return ActionReplyData::ok();
        };
        if self.root_dir.is_some() {
            let result = VoiceCommandsLogic::forget_learned(&learned);
            self.reload_actions();
            if let Err(error) = result {
                self.overlay.notice = Some(OverlayNotice {
                    kind: "error".into(),
                    text: error.clone(),
                    offer: None,
                    learned: None,
                    edit_file: None,
                    options: Vec::new(),
                });
                self.sync_native_panels();
                return ActionReplyData::err(error);
            }
        } else {
            for entry in &mut self.actions {
                if entry.file == learned.file {
                    entry.action.learned.retain(|p| p != &learned.phrase);
                }
            }
            self.actions
                .retain(|e| !(e.action.say.is_empty() && e.action.learned.is_empty()));
        }
        self.overlay.notice = Some(OverlayNotice {
            kind: "done".to_string(),
            text: format!("Forgot “{}”", learned.phrase),
            offer: None,
            learned: None,
            edit_file: None,
            options: Vec::new(),
        });
        self.sync_native_panels();
        ActionReplyData::ok()
    }

    pub(crate) fn op_overlay_choose(&mut self, choice_arg: &str, now: CfDate) -> ActionReplyData {
        let Some((question, utterance, bundle_id)) = self.overlay.pending_question.take() else {
            return ActionReplyData::err("That question has expired.");
        };
        let idx = choice_arg
            .trim()
            .parse::<usize>()
            .ok()
            .or_else(|| {
                question
                    .options
                    .iter()
                    .position(|(lbl, _)| lbl == choice_arg)
            })
            .or_else(|| VoiceCommandsLogic::answer_to_question(choice_arg, &question));
        let Some(i) = idx.filter(|&i| i < question.options.len()) else {
            return ActionReplyData::err("Invalid option.");
        };
        let (label, matched) = &question.options[i];
        let learned = VoiceCommandsLogic::lesson(&utterance, matched, &bundle_id).map(|lesson| {
            let file = self.remember_in_memory(&lesson, now);
            Learned {
                phrase: lesson.phrase,
                target: lesson.target,
                file,
                previous: None,
                saved: None,
            }
        });
        let text = match &learned {
            Some(l) => format!("{label} · Remembered “{}”", l.phrase),
            None => label.clone(),
        };
        self.overlay.notice = Some(OverlayNotice {
            kind: "done".to_string(),
            text,
            offer: None,
            learned,
            edit_file: None,
            options: Vec::new(),
        });
        self.sync_native_panels();
        ActionReplyData::ok()
    }

    pub(crate) fn op_combine_meetings(&mut self, a: &str, b: &str) -> ActionReplyData {
        if self.recorder.state != RecorderState::Idle {
            return ActionReplyData::err("Cannot combine while recording or writing notes.");
        }
        let mut ids: Vec<UpperUuid> = a
            .split(',')
            .chain(std::iter::once(b))
            .filter_map(|part| self.resolve_meeting_uuid(part))
            .collect();
        ids.dedup();
        if ids.len() < 2 {
            return ActionReplyData::err("Select at least two meetings to combine.");
        }
        let mut parts: Vec<Meeting> = self
            .meetings
            .iter()
            .filter(|m| ids.contains(&m.id))
            .cloned()
            .collect();
        parts.sort_by_key(|x| x.started_at);
        if parts.len() < 2 {
            return ActionReplyData::err("Meetings not found.");
        }
        let mut merged = parts[0].clone();
        for later in &parts[1..] {
            merged = merged.combined(later);
        }
        for later in &parts[1..] {
            self.delete_meeting_internal(later.id);
        }
        let kept_id = merged.id;
        self.start_or_run_summarize(merged);
        ActionReplyData::ok_id(kept_id.as_upper_string())
    }

    pub(crate) fn parse_meeting_and_line(&self, a: &str, b: &str) -> Option<(UpperUuid, usize)> {
        if !b.trim().is_empty() {
            let id = self.resolve_meeting_uuid(a)?;
            let line = b.trim().parse::<usize>().ok()?;
            return Some((id, line));
        }
        // Support compound ActionItemView.id ("<UUID>-<line>") when `b` is omitted.
        let dash = a.rfind('-')?;
        let id = self.resolve_meeting_uuid(&a[..dash])?;
        let line = a[dash + 1..].trim().parse::<usize>().ok()?;
        Some((id, line))
    }

    pub(crate) fn op_toggle_task(&mut self, a: &str, b: &str) -> ActionReplyData {
        let Some((id, line)) = self.parse_meeting_and_line(a, b) else {
            return ActionReplyData::err("Invalid task reference.");
        };
        if let Some(m) = self.meetings.iter_mut().find(|m| m.id == id) {
            m.toggle_task(line);
            let cloned = m.clone();
            self.persist_meeting(&cloned);
            return ActionReplyData::ok_id(id.as_upper_string());
        }
        ActionReplyData::err("Meeting not found.")
    }

    pub(crate) fn op_assign_task(&mut self, a: &str, b: &str, c: &str) -> ActionReplyData {
        let (id, line, owner) = if !c.trim().is_empty() {
            let Some((id, line)) = self.parse_meeting_and_line(a, b) else {
                return ActionReplyData::err("Invalid task reference.");
            };
            (id, line, c.trim())
        } else {
            let Some((id, line)) = self.parse_meeting_and_line(a, "") else {
                return ActionReplyData::err("Invalid task reference.");
            };
            (id, line, b.trim())
        };
        if owner.is_empty() {
            return ActionReplyData::err("Owner cannot be empty.");
        }
        if let Some(m) = self.meetings.iter_mut().find(|m| m.id == id) {
            m.set_owner(line, owner);
            let cloned = m.clone();
            self.persist_meeting(&cloned);
            return ActionReplyData::ok_id(id.as_upper_string());
        }
        ActionReplyData::err("Meeting not found.")
    }

    pub(crate) fn op_set_setting(&mut self, key: &str, val: &str) -> ActionReplyData {
        let parse_bool = |s: &str| {
            matches!(
                s.trim().to_lowercase().as_str(),
                "true" | "1" | "on" | "yes"
            )
        };
        match key {
            "microphone" => {
                self.settings.microphone = if val.is_empty() {
                    None
                } else {
                    let Some(input) = self.audio_inputs.iter().find(|d| d.uid == val) else {
                        return ActionReplyData::err("Microphone is no longer available.");
                    };
                    Some(MicrophonePreference {
                        uid: input.uid.clone(),
                        name: input.name.clone(),
                    })
                };
            }
            "hotkey" => {
                let Some(hk) = Hotkey::from_raw(val.trim()) else {
                    return ActionReplyData::err(format!("Unknown hotkey '{val}'."));
                };
                self.settings.hotkey = hk;
                macos_ffi::update_hotkey_monitor(hk, self.overlay.phase != OverlayPhase::Idle);
            }
            "locale" | "localeIdentifier" => {
                if !val.trim().is_empty() {
                    self.settings.locale_identifier = val.trim().to_string();
                }
            }
            "playSounds" => {
                self.settings.play_sounds = if val.is_empty() {
                    !self.settings.play_sounds
                } else {
                    parse_bool(val)
                };
            }
            "meetingMode" => {
                let Some(mm) = MeetingMode::from_raw(val.trim()) else {
                    return ActionReplyData::err(format!("Unknown meetingMode '{val}'."));
                };
                self.settings.meeting_mode = mm;
            }
            // Commit the whole form together. A recording can finish while the user edits
            // these fields, and must never use the new executable with the old arguments.
            "summary" => {
                #[derive(Deserialize)]
                struct SummaryForm {
                    cli: String,
                    model: String,
                    args: String,
                    prompt: String,
                }
                let Ok(form) = serde_json::from_str::<SummaryForm>(val) else {
                    return ActionReplyData::err("Invalid summary settings.");
                };
                if form.cli.trim().is_empty() {
                    return ActionReplyData::err("Choose a summary CLI.");
                }
                self.settings.summary_cli = form.cli.trim().to_string();
                self.settings.summary_model = form.model.trim().to_string();
                self.settings.summary_args = form.args;
                self.settings.summary_prompt = form.prompt;
            }
            "noteIncludesComputerAudio" => {
                self.settings.note_includes_computer_audio = if val.is_empty() {
                    !self.settings.note_includes_computer_audio
                } else {
                    parse_bool(val)
                };
            }
            "autoCaptions" => {
                self.settings.auto_captions = if val.is_empty() {
                    !self.settings.auto_captions
                } else {
                    parse_bool(val)
                };
            }
            "pillDock" => {
                let Some(dock) = PillDock::from_raw(val.trim()) else {
                    return ActionReplyData::err(format!("Unknown pillDock '{val}'."));
                };
                self.settings.pill_dock = dock;
                self.sync_native_panels();
            }
            "previewDock" => {
                self.preview_dock = val.trim().to_string();
                return ActionReplyData::ok();
            }
            "dictionary" | "dictionaryText" => {
                self.settings.dictionary_text = val.to_string();
            }
            "remoteMcpEnabled" => {
                let on = if val.is_empty() {
                    !self.settings.remote_mcp_enabled
                } else {
                    parse_bool(val)
                };
                self.remote_mcp_error.clear();
                if on {
                    if !self.settings.remote_mcp_use_custom_url
                        && (self.settings.remote_mcp_tunnel_slug.trim().is_empty()
                            || self.settings.remote_mcp_tunnel_secret.trim().is_empty())
                    {
                        let desired = self.settings.remote_mcp_tunnel_slug.clone();
                        return self.op_claim_remote_mcp_subdomain(&desired);
                    }
                    if self.settings.remote_mcp_access_code.trim().is_empty() {
                        self.settings.remote_mcp_access_code =
                            crate::mcp_remote::generate_access_code();
                    }
                }
                if !on {
                    self.cloud_setup.clear();
                    self.agent_feedback.clear();
                }
                self.settings.remote_mcp_enabled = on;
                self.persist_settings();
                self.sync_remote_mcp();
                return ActionReplyData::ok();
            }
            "remoteMcpUseCustomUrl" => {
                let custom = if val.is_empty() {
                    !self.settings.remote_mcp_use_custom_url
                } else {
                    parse_bool(val)
                };
                self.remote_mcp_error.clear();
                self.settings.remote_mcp_use_custom_url = custom;
                if !custom
                    && self.settings.remote_mcp_enabled
                    && (self.settings.remote_mcp_tunnel_slug.trim().is_empty()
                        || self.settings.remote_mcp_tunnel_secret.trim().is_empty())
                {
                    let desired = self.settings.remote_mcp_tunnel_slug.clone();
                    return self.op_claim_remote_mcp_subdomain(&desired);
                }
                self.persist_settings();
                self.sync_remote_mcp();
                return ActionReplyData::ok();
            }
            "remoteMcpPort" => {
                let Ok(port) = val.trim().parse::<u16>() else {
                    return ActionReplyData::err("Port must be a number between 1024 and 65535.");
                };
                if port < 1024 {
                    return ActionReplyData::err("Port must be between 1024 and 65535.");
                }
                self.settings.remote_mcp_port = port;
                self.persist_settings();
                self.sync_remote_mcp();
                return ActionReplyData::ok();
            }
            "remoteMcpPublicUrl" => {
                self.settings.remote_mcp_public_url =
                    crate::mcp_remote::normalize_public_origin(val);
                self.persist_settings();
                self.sync_remote_mcp();
                return ActionReplyData::ok();
            }
            other => return ActionReplyData::err(format!("Unknown setting '{other}'.")),
        }
        self.persist_settings();
        ActionReplyData::ok()
    }

    pub(crate) fn op_claim_remote_mcp_subdomain(&mut self, desired_raw: &str) -> ActionReplyData {
        self.remote_mcp_error.clear();
        let desired = crate::mcp_tunnel::normalize_slug(desired_raw);
        if !desired.is_empty() {
            if let Err(err) = crate::mcp_tunnel::validate_slug(&desired) {
                self.remote_mcp_error = err.clone();
                return ActionReplyData::err(err);
            }
            if desired == self.settings.remote_mcp_tunnel_slug
                && !self.settings.remote_mcp_tunnel_secret.trim().is_empty()
            {
                if self.settings.remote_mcp_access_code.trim().is_empty() {
                    self.settings.remote_mcp_access_code =
                        crate::mcp_remote::generate_access_code();
                }
                self.settings.remote_mcp_use_custom_url = false;
                self.settings.remote_mcp_enabled = true;
                self.persist_settings();
                self.sync_remote_mcp();
                return ActionReplyData::ok();
            }
        }

        let is_test_env =
            std::env::var_os("EXACT_AGENT").is_some() || cfg!(any(test, target_arch = "wasm32"));
        let claimed = if is_test_env {
            let slug = if desired.is_empty() {
                "demo-earshot".to_string()
            } else {
                desired.clone()
            };
            crate::mcp_tunnel::ClaimedTunnel {
                url: crate::mcp_tunnel::tunnel_public_origin(&slug),
                mcp_url: format!("{}/mcp", crate::mcp_tunnel::tunnel_public_origin(&slug)),
                slug,
                tunnel_secret: "test_secret".into(),
            }
        } else {
            let relay = crate::mcp_tunnel::relay_base_url();
            let existing_secret = if desired == self.settings.remote_mcp_tunnel_slug {
                self.settings.remote_mcp_tunnel_secret.as_str()
            } else {
                ""
            };
            match crate::mcp_tunnel::claim_tunnel(&relay, &desired, existing_secret) {
                Ok(c) => c,
                Err(err) => {
                    self.remote_mcp_error = err.clone();
                    return ActionReplyData::err(err);
                }
            }
        };

        let old_slug = self.settings.remote_mcp_tunnel_slug.clone();
        let old_secret = self.settings.remote_mcp_tunnel_secret.clone();
        if !is_test_env
            && !old_slug.is_empty()
            && !old_secret.is_empty()
            && old_slug != claimed.slug
        {
            let relay = crate::mcp_tunnel::relay_base_url();
            let _ = std::thread::Builder::new()
                .name("earshot-tunnel-release".into())
                .spawn(move || {
                    let _ = crate::mcp_tunnel::release_tunnel(&relay, &old_slug, &old_secret);
                });
        }

        self.settings.remote_mcp_tunnel_slug = claimed.slug;
        self.settings.remote_mcp_tunnel_secret = claimed.tunnel_secret;
        self.settings.remote_mcp_use_custom_url = false;
        self.settings.remote_mcp_enabled = true;
        if self.settings.remote_mcp_access_code.trim().is_empty() {
            self.settings.remote_mcp_access_code = crate::mcp_remote::generate_access_code();
        }
        self.persist_settings();
        self.sync_remote_mcp();
        ActionReplyData::ok()
    }

    pub(crate) fn find_action_entry(&self, target: &str) -> Option<ActionEntry> {
        let t = target.trim();
        self.actions
            .iter()
            .chain(self.proposals.iter())
            .find(|e| {
                e.file.to_string_lossy() == t
                    || e.file.file_name().and_then(|n| n.to_str()) == Some(t)
                    || e.action.name == t
            })
            .cloned()
    }

    pub(crate) fn op_approve_proposal(&mut self, target: &str, now: CfDate) -> ActionReplyData {
        let t = target.trim();
        let Some(pos) = self.proposals.iter().position(|e| {
            e.file.to_string_lossy() == t
                || e.file.file_name().and_then(|n| n.to_str()) == Some(t)
                || e.action.name == t
        }) else {
            return ActionReplyData::err("Proposal not found.");
        };
        let entry = self.proposals[pos].clone();
        if let Some(root) = &self.root_dir {
            let lib = ActionLibrary::new(root.join("Actions"));
            match lib.approve(&entry.file) {
                Ok(new_path) => {
                    self.reload_actions();
                    ActionReplyData::ok_id(new_path.to_string_lossy().into_owned())
                }
                Err(e) => ActionReplyData::err(e),
            }
        } else {
            let mut moved = self.proposals.remove(pos);
            let fname = moved
                .file
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("approved.json")
                .to_string();
            moved.file = PathBuf::from(format!("/mem/Actions/{fname}"));
            moved.modified = now;
            let id = moved.file.to_string_lossy().into_owned();
            self.actions.push(moved);
            ActionReplyData::ok_id(id)
        }
    }

    pub(crate) fn op_delete_command(&mut self, target: &str) -> ActionReplyData {
        let t = target.trim();
        let matches = |e: &ActionEntry| {
            e.file.to_string_lossy() == t
                || e.file.file_name().and_then(|n| n.to_str()) == Some(t)
                || e.action.name == t
        };
        if let Some(root) = &self.root_dir {
            if let Some(entry) = self
                .actions
                .iter()
                .chain(self.proposals.iter())
                .find(|e| matches(e))
            {
                let _ = std::fs::remove_file(&entry.file);
                let _ = root;
                self.reload_actions();
                return ActionReplyData::ok();
            }
            return ActionReplyData::err("Command not found.");
        }
        let before = self.actions.len() + self.proposals.len();
        self.actions.retain(|e| !matches(e));
        self.proposals.retain(|e| !matches(e));
        if self.actions.len() + self.proposals.len() < before {
            ActionReplyData::ok()
        } else {
            ActionReplyData::err("Command not found.")
        }
    }

    pub(crate) fn op_save_command(
        &mut self,
        file_arg: &str,
        json_payload: &str,
        now: CfDate,
    ) -> ActionReplyData {
        let action: VoiceAction = match serde_json::from_str(json_payload) {
            Ok(a) => a,
            Err(e) => return ActionReplyData::err(format!("Invalid command JSON: {e}")),
        };
        if let Some(problem) = action.problems().into_iter().next() {
            return ActionReplyData::err(problem);
        }
        let target = file_arg.trim();
        if let Some(root) = &self.root_dir {
            let lib = ActionLibrary::new(root.join("Actions"));
            let result = if target.is_empty() {
                lib.add(&action)
            } else if let Some(existing) = self.find_action_entry(target) {
                lib.save(&action, &existing.file).map(|()| existing.file)
            } else {
                let p = PathBuf::from(target);
                lib.save(&action, &p).map(|()| p)
            };
            match result {
                Ok(saved_path) => {
                    self.reload_actions();
                    ActionReplyData::ok_id(saved_path.to_string_lossy().into_owned())
                }
                Err(e) => ActionReplyData::err(e),
            }
        } else {
            if !target.is_empty() {
                for entry in self.actions.iter_mut().chain(self.proposals.iter_mut()) {
                    if entry.file.to_string_lossy() == target
                        || entry.file.file_name().and_then(|n| n.to_str()) == Some(target)
                    {
                        entry.action = action;
                        entry.modified = now;
                        return ActionReplyData::ok_id(entry.file.to_string_lossy().into_owned());
                    }
                }
            }
            let slug = ActionLibrary::slug_for_name(&action.name);
            let file = PathBuf::from(format!(
                "/mem/Actions/{slug}-{}.json",
                self.next_mem_action_id
            ));
            self.next_mem_action_id += 1;
            let id = file.to_string_lossy().into_owned();
            self.actions.push(ActionEntry {
                file,
                action,
                modified: now,
            });
            ActionReplyData::ok_id(id)
        }
    }

    pub(crate) fn op_install_agent(&mut self, agent_id: &str) -> ActionReplyData {
        let Some(kind) = AgentKind::from_id(agent_id.trim()) else {
            return ActionReplyData::err(format!("Unknown agent '{agent_id}'."));
        };
        self.agent_error.clear();
        if std::env::var_os("EXACT_AGENT").is_some() || cfg!(target_arch = "wasm32") {
            self.agent_statuses.insert(kind, AgentStatus::Connected);
            return ActionReplyData::ok();
        }
        let (app, helper, _) = current_app_and_helper();
        let configured = matches!(
            self.agent_statuses.get(&kind),
            Some(AgentStatus::Connected | AgentStatus::ConnectedElsewhere)
        );
        match install_agent(kind, &app, &helper, configured) {
            Ok(()) => {
                // Editor and Desktop links only open an approval dialog. The
                // background observer waits for the host to save its config.
                if matches!(kind, AgentKind::ClaudeCode | AgentKind::Codex) {
                    self.refresh_agents();
                }
                ActionReplyData::ok()
            }
            Err(e) => {
                let msg = format!("{}: {e}", kind.name());
                self.agent_error = msg.clone();
                ActionReplyData::err(msg)
            }
        }
    }

    pub(crate) fn op_remove_agent(&mut self, agent_id: &str) -> ActionReplyData {
        let Some(kind) = AgentKind::from_id(agent_id.trim()) else {
            return ActionReplyData::err(format!("Unknown agent '{agent_id}'."));
        };
        self.agent_error.clear();
        if std::env::var_os("EXACT_AGENT").is_some() || cfg!(target_arch = "wasm32") {
            self.agent_statuses.insert(kind, AgentStatus::NotConnected);
            return ActionReplyData::ok();
        }
        match remove_agent(kind) {
            Ok(()) => {
                self.refresh_agents();
                ActionReplyData::ok()
            }
            Err(e) => {
                let msg = format!("{}: {e}", kind.name());
                self.agent_error = msg.clone();
                ActionReplyData::err(msg)
            }
        }
    }

    pub fn sync_native_panels(&self) {
        let overlay_vis = self.overlay.phase != OverlayPhase::Idle
            || self.overlay.notice.is_some()
            || self.overlay.is_greeting;
        let overlay_inter = self.overlay.phase == OverlayPhase::Idle
            && self
                .overlay
                .notice
                .as_ref()
                .is_some_and(OverlayNotice::is_interactive);
        let pill_vis =
            self.recorder.state != RecorderState::Idle || self.recorder.call_prompt.is_some();
        macos_ffi::style_floating_panels(
            overlay_vis,
            overlay_inter,
            pill_vis,
            self.settings.pill_dock,
        );

        let level = self.overlay.level.clamp(0.0, 1.0);
        let weights = [0.4, 0.7, 1.0, 0.65, 0.35];
        let ov_bars = [
            level * weights[0],
            level * weights[1],
            level * weights[2],
            level * weights[3],
            level * weights[4],
        ];
        let notice = self.overlay.notice.as_ref();
        let hud_ov = crate::macos_hud::HudOverlayState {
            visible: overlay_vis,
            is_greeting: self.overlay.is_greeting,
            phase: match self.overlay.phase {
                OverlayPhase::Idle => "idle".into(),
                OverlayPhase::Listening => "listening".into(),
                OverlayPhase::HandsFree => "handsFree".into(),
                OverlayPhase::Processing => "processing".into(),
            },
            is_command: self.overlay.is_command,
            asking_claude: self.overlay.asking_claude,
            partial: self.overlay.partial.clone(),
            hotkey_short: self.settings.hotkey.short_label().to_string(),
            bars: ov_bars,
            notice_kind: notice.map(|n| n.kind.clone()).unwrap_or_default(),
            notice_text: notice.map(|n| n.text.clone()).unwrap_or_default(),
            offer_phrase: notice
                .and_then(|n| n.offer.as_ref().map(|o| o.phrase.clone()))
                .unwrap_or_default(),
            has_edit: notice.is_some_and(|n| n.edit_file.is_some()),
            has_learned_undo: notice.is_some_and(|n| n.learned.is_some()),
            options: notice.map(|n| n.options.clone()).unwrap_or_default(),
            interactive: overlay_inter,
        };

        let mic_lvl = self.recorder.mic_level.clamp(0.0, 1.0);
        let pill_bars = [
            mic_lvl * weights[0],
            mic_lvl * weights[1],
            mic_lvl * weights[2],
            mic_lvl * weights[3],
            mic_lvl * weights[4],
        ];
        let (pill_mode, pill_title, pill_elapsed, pill_detail, is_note, call_platform) =
            if self.recorder.state == RecorderState::Summarizing {
                (
                    "summarizing".to_string(),
                    self.recorder
                        .current
                        .as_ref()
                        .map(|m| m.title.clone())
                        .unwrap_or_else(|| "Recording".to_string()),
                    String::new(),
                    "Writing notes…".to_string(),
                    false,
                    String::new(),
                )
            } else if self.recorder.state == RecorderState::Recording {
                let now = CfDate::now();
                let title = self
                    .recorder
                    .current
                    .as_ref()
                    .map(|m| m.title.clone())
                    .unwrap_or_else(|| "Recording".to_string());
                let elapsed = self
                    .recorder
                    .current
                    .as_ref()
                    .map(|m| {
                        let secs = now.secs_since(m.started_at).max(0.0) as u64;
                        format!("{:02}:{:02}", secs / 60, secs % 60)
                    })
                    .unwrap_or_else(|| "00:00".to_string());
                let is_note = self.recorder.current.as_ref().is_some_and(Meeting::is_note);
                let detail = if let Some(first) = self.recorder.speaking_now.first() {
                    format!("{first} speaking")
                } else if is_note {
                    "Mic only".to_string()
                } else {
                    "Your mic and the call audio".to_string()
                };
                (
                    "recording".to_string(),
                    title,
                    elapsed,
                    detail,
                    is_note,
                    String::new(),
                )
            } else if let Some(call) = &self.recorder.call_prompt {
                (
                    "callPrompt".to_string(),
                    call.title.clone(),
                    String::new(),
                    String::new(),
                    false,
                    call.platform.name.clone(),
                )
            } else {
                (
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    false,
                    String::new(),
                )
            };

        let hud_pill = crate::macos_hud::HudPillState {
            meeting_id: self
                .recorder
                .current
                .as_ref()
                .map(|m| m.id.as_upper_string())
                .unwrap_or_default(),
            visible: pill_vis,
            mode: pill_mode,
            is_note,
            title: pill_title,
            elapsed: pill_elapsed,
            detail: pill_detail,
            call_platform,
            dock: self.settings.pill_dock,
            bars: pill_bars,
        };
        crate::macos_hud::update_huds(hud_ov, hud_pill);
    }

    pub fn system_shortcuts(&self) -> Vec<String> {
        list_system_shortcuts()
    }

    // MARK: - Deterministic Scenarios (`seed_scenario`)

    pub fn seed_scenario(&mut self, name: &str, now: CfDate) -> ActionReplyData {
        // Safety guard: never wipe the user's real ~/Library/Application Support/Earshot!
        if let Some(root) = &self.root_dir {
            if std::env::var_os("EXACT_AGENT").is_none()
                && std::env::var_os("EARSHOT_DATA_DIR").is_none()
                && root
                    .to_string_lossy()
                    .contains("Library/Application Support/Earshot")
            {
                return ActionReplyData::err(
                    "Refusing to seed test scenario over live Application Support directory.",
                );
            }
            let _ = std::fs::remove_dir_all(root);
            let _ = std::fs::create_dir_all(root);
        }

        // Reset clean state
        self.fn_emoji_override = Some(true);
        self.set_pending_update(String::new());
        self.settings = AppSettingsState::default();
        self.audio_inputs = vec![crate::model::AudioInputDevice {
            id: 1,
            uid: "test-usb".into(),
            name: "USB Microphone".into(),
            transport: crate::model::TRANSPORT_USB,
            is_running_somewhere: false,
            is_default: true,
        }];
        self.meetings.clear();
        self.saved_folders.clear();
        self.history.clear();
        self.suggestions = DictionarySuggestionsState::default();
        self.actions.clear();
        self.proposals.clear();
        self.invalid_actions.clear();
        self.recorder = RecorderRuntime::default();
        self.overlay = OverlayRuntime {
            is_greeting: name == "splash",
            ..OverlayRuntime::default()
        };
        self.deleted_meeting = None;
        self.edit_request_file.clear();
        self.agent_error.clear();
        self.preview_dock.clear();
        self.permissions_override = Some(PermissionState {
            microphone: true,
            accessibility: true,
            input_monitoring: true,
        });
        for kind in AgentKind::ALL {
            self.agent_statuses.insert(kind, AgentStatus::NotConnected);
        }
        self.agent_statuses
            .insert(AgentKind::ClaudeCode, AgentStatus::Connected);

        match name {
            "empty" => {
                self.persist_all_seeded();
                return ActionReplyData::ok_id("empty");
            }
            "firstrun" => {
                self.permissions_override = Some(PermissionState {
                    microphone: true,
                    accessibility: false,
                    input_monitoring: false,
                });
                self.persist_all_seeded();
                return ActionReplyData::ok_id("firstrun");
            }
            _ => {}
        }

        // Base "populated" fixtures shared across populated, live, call_prompt, overlay_*, splash
        self.populate_rich_fixtures(now);

        match name {
            "populated" | "splash" => {}
            "update" => {
                self.set_pending_update("1.2.3".into());
                self.show_queued_update();
            }
            "live" => {
                let live_id = UpperUuid::parse("A1111111-2222-4333-8444-555555555555").unwrap();
                let mut live = Meeting {
                    id: live_id,
                    title: "Weekly Product Sync".to_string(),
                    platform: "Zoom".to_string(),
                    started_at: now.add_secs(-492.0),
                    ended_at: None,
                    lines: vec![
                        Line::new(
                            Speaker::Others,
                            4.0,
                            "Morning! Let's check telemetry on the Kestrel canary first.",
                            Some("Basia".into()),
                        ),
                        Line::new(
                            Speaker::Me,
                            18.0,
                            "Error rates stayed flat overnight and p95 latency dropped 14%.",
                            None,
                        ),
                        Line::new(
                            Speaker::Others,
                            35.0,
                            "Nice, then let's move customer rollout to 50% right after lunch.",
                            Some("Jonas".into()),
                        ),
                    ],
                    participants: Some(vec!["Basia".into(), "Jonas".into()]),
                    summary: None,
                    summary_error: None,
                    kind: Some(MeetingKind::Meeting),
                    starred: Some(false),
                    folder: Some("Product".into()),
                };
                live.adopt_action_item_owners();
                self.save_meeting_in_list(live.clone());
                self.recorder.state = RecorderState::Recording;
                self.recorder.current = Some(live);
                self.recorder.speaking_now = vec!["Basia".to_string()];
                self.recorder.pending_others =
                    Some("I'll post the rollout note in #release-kestrel".to_string());
                self.recorder.mic_level = 0.62;
            }
            "call_prompt" => {
                let zoom = MeetingPlatform::for_bundle_id("us.zoom.xos").unwrap();
                let call = DetectedCall {
                    platform: zoom,
                    title: "Kestrel Launch Standup".to_string(),
                };
                self.recorder.detected_call = Some(call.clone());
                self.recorder.call_prompt = Some(call);
            }
            "overlay_listening" => {
                self.overlay.phase = OverlayPhase::Listening;
                self.overlay.level = 0.68;
                self.overlay.partial = "Ship the Kestrel release on Friday afternoon".to_string();
            }
            "overlay_handsfree" => {
                self.overlay.phase = OverlayPhase::HandsFree;
                self.overlay.level = 0.54;
                self.overlay.partial = "Drafting release notes hands-free".to_string();
            }
            "overlay_command" => {
                self.overlay.phase = OverlayPhase::Listening;
                self.overlay.is_command = true;
                self.overlay.level = 0.76;
                self.overlay.partial = "export pdf".to_string();
            }
            "overlay_notice" => {
                let act = VoiceAction::new(
                    "Export as PDF…",
                    Vec::new(),
                    Vec::new(),
                    Some(ActionScope {
                        app: Some("com.apple.Safari".into()),
                        url: None,
                    }),
                    vec![ActionStep::Menu(vec![
                        "File".into(),
                        "Export as PDF…".into(),
                    ])],
                );
                self.overlay.phase = OverlayPhase::Idle;
                self.overlay.notice = Some(OverlayNotice {
                    kind: "done".to_string(),
                    text: "File › Export as PDF…".to_string(),
                    offer: Some(Lesson {
                        phrase: "save page as pdf".to_string(),
                        target: "File › Export as PDF…".to_string(),
                        action: act,
                    }),
                    learned: None,
                    edit_file: None,
                    options: Vec::new(),
                });
            }
            other => {
                return ActionReplyData::err(format!("Unknown scenario '{other}'."));
            }
        }

        self.persist_all_seeded();
        ActionReplyData::ok_id(name)
    }

    pub(crate) fn populate_rich_fixtures(&mut self, now: CfDate) {
        self.saved_folders = vec!["Hiring".to_string(), "Product".to_string()];
        self.settings.dictionary_text = "Kestrel\nBasha -> Basia\nPriya".to_string();

        let kestrel_id = UpperUuid::parse("F7982D60-2011-4EB4-B8F4-79B5077B4385").unwrap();
        let kestrel = Meeting {
            id: kestrel_id,
            title: "Kestrel Release Go-Ahead".to_string(),
            platform: "Zoom".to_string(),
            started_at: now.add_secs(-3600.0),
            ended_at: Some(now.add_secs(-1680.0)), // 32 min
            lines: vec![
                Line::new(
                    Speaker::Others,
                    5.0,
                    "QA signed off on the Kestrel release build twenty minutes ago.",
                    Some("Basia".into()),
                ),
                Line::new(
                    Speaker::Me,
                    19.0,
                    "Awesome. I'll finalize the changelog and cut the tag before 3 PM.",
                    None,
                ),
                Line::new(
                    Speaker::Others,
                    38.0,
                    "Migration benchmarks look clean on staging; zero lock contention.",
                    Some("Jonas".into()),
                ),
                Line::new(
                    Speaker::Others,
                    56.0,
                    "I'll brief support and publish the status page window for Friday morning.",
                    Some("Priya".into()),
                ),
            ],
            participants: Some(vec!["Basia".into(), "Jonas".into(), "Priya".into()]),
            summary: Some(
                "# Kestrel Release Go-Ahead\n## Summary\nThe team approved shipping the Kestrel release on Friday morning after QA sign-off and clean staging migration benchmarks. Rollout will ramp from 10% to 100% over two hours.\n## Key points\n**Rollout plan**\n  - **Canary:** Starts at 9:00 AM PT with automated error-budget rollback.\n  - Full availability targeted before noon.\n- Database migration completed in **1.4 seconds** on production-sized snapshot.\n## Decisions\n- Ship Kestrel v2.4 Friday at 9:00 AM PT.\n- Keep legacy webhook fallback active for 14 days.\n## Action items\n- [ ] Me: Finalize changelog and tag v2.4 release candidate\n- [ ] Priya: Brief customer support on new Kestrel settings\n- [ ] Jonas: Watch migration telemetry during **Friday** rollout\n- [x] Basia: Complete final QA regression sign-off\n## Open questions\n- Should enterprise workspaces get an opt-in banner a day early?"
                    .to_string(),
            ),
            summary_error: None,
            kind: Some(MeetingKind::Meeting),
            starred: Some(true),
            folder: Some("Product".to_string()),
        };

        let critique_id = UpperUuid::parse("B2222222-3333-4444-8555-666666666666").unwrap();
        let critique = Meeting {
            id: critique_id,
            title: "Design Critique".to_string(),
            platform: "Google Meet".to_string(),
            started_at: now.add_secs(-7200.0),
            ended_at: Some(now.add_secs(-5700.0)), // 25 min, saved without notes
            lines: vec![
                Line::new(
                    Speaker::Others,
                    8.0,
                    "Let's tighten the recording pill spacing when docked to the left edge.",
                    Some("Priya".into()),
                ),
                Line::new(
                    Speaker::Me,
                    24.0,
                    "Agreed, 240 points wide keeps two-button prompts crisp without wrapping.",
                    None,
                ),
            ],
            participants: Some(vec!["Basia".into(), "Priya".into()]),
            summary: None,
            summary_error: None,
            kind: Some(MeetingKind::Meeting),
            starred: Some(false),
            folder: None,
        };

        let hiring_id = UpperUuid::parse("C3333333-4444-4555-8666-777777777777").unwrap();
        let hiring = Meeting {
            id: hiring_id,
            title: "Systems Engineer Debrief".to_string(),
            platform: "Zoom".to_string(),
            started_at: now.add_secs(-90_000.0),
            ended_at: Some(now.add_secs(-88_200.0)),
            lines: vec![
                Line::new(
                    Speaker::Others,
                    12.0,
                    "Strong systems instincts on CoreAudio and real-time thread safety.",
                    Some("Jonas".into()),
                ),
                Line::new(
                    Speaker::Me,
                    31.0,
                    "Let's move forward to the architecture pairing session next Tuesday.",
                    None,
                ),
            ],
            participants: Some(vec!["Jonas".into()]),
            summary: Some(
                "# Systems Engineer Debrief\n\
## Summary\n\
Unanimous yes to advance the candidate to the final architecture pairing session.\n\
## Action items\n\
- [ ] Me: Send architecture pairing prompt to recruiting"
                    .to_string(),
            ),
            summary_error: None,
            kind: Some(MeetingKind::Meeting),
            starred: Some(false),
            folder: Some("Hiring".to_string()),
        };

        self.meetings = vec![kestrel, critique, hiring];

        let mut d1 = HistoryEntry::new(
            now.add_secs(-480.0),
            "Slack",
            "um ship the kestrel build friday afternoon",
            Some("Ship the Kestrel build Friday afternoon.".into()),
            None,
        );
        d1.id = UpperUuid::parse("D1111111-1111-4111-8111-111111111111").unwrap();
        let mut d2 = HistoryEntry::new(
            now.add_secs(-2400.0),
            "Mail",
            "Hi Basia, attached are the final rollout checklists for Kestrel.",
            Some("Hi Basia, attached are the final rollout checklists for Kestrel.".into()),
            None,
        );
        d2.id = UpperUuid::parse("D2222222-2222-4222-8222-222222222222").unwrap();
        self.history = vec![d1, d2];

        self.suggestions.all = vec![crate::model::Suggestion {
            word: "Kubernetes".to_string(),
            count: 3,
            last_seen: now.add_secs(-300.0),
        }];

        let act_standup = VoiceAction::new(
            "Join Standup",
            vec!["standup".into(), "join standup".into()],
            Vec::new(),
            None,
            vec![ActionStep::OpenApp("Zoom".into())],
        );
        let act_safari = VoiceAction::new(
            "Bookmark Page",
            vec!["save this".into(), "bookmark this".into()],
            vec!["stash page".into()],
            Some(ActionScope {
                app: Some("com.apple.Safari".into()),
                url: None,
            }),
            vec![ActionStep::Keystroke("cmd+d".into())],
        );
        let prop_hn = VoiceAction::new(
            "Search Hacker News",
            vec!["search hacker news for {query}".into()],
            Vec::new(),
            None,
            vec![ActionStep::OpenUrl(
                "https://hn.algolia.com/?q={query}".into(),
            )],
        );

        let base_dir = self
            .root_dir
            .clone()
            .unwrap_or_else(|| PathBuf::from("/mem"))
            .join("Actions");
        self.actions = vec![
            ActionEntry {
                file: base_dir.join("join-standup.json"),
                action: act_standup,
                modified: now.add_secs(-3600.0),
            },
            ActionEntry {
                file: base_dir.join("bookmark-page.json"),
                action: act_safari,
                modified: now.add_secs(-120.0),
            },
        ];
        self.proposals = vec![ActionEntry {
            file: base_dir.join("Proposed/search-hacker-news.json"),
            action: prop_hn,
            modified: now.add_secs(-60.0),
        }];
    }

    pub(crate) fn persist_all_seeded(&self) {
        if let Some(root) = &self.root_dir {
            self.persist_settings();
            self.persist_folders();
            for m in &self.meetings {
                self.persist_meeting(m);
            }
            self.persist_history();
            self.persist_suggestions();
            let lib = ActionLibrary::new(root.join("Actions"));
            for entry in &self.actions {
                let _ = lib.save(&entry.action, &entry.file);
            }
            for prop in &self.proposals {
                let _ = lib.save(&prop.action, &prop.file);
            }
        }
    }
}
