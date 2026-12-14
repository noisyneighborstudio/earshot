//! Projects `EarshotStore` into `shapes::AppSnapshot`, `shapes::MeetingDetailView`, and `shapes::ActionReply`.

use crate::agents_cli::{current_app_and_helper, AgentKind, AgentSetup, AgentStatus};
use crate::cfa_date::{CfDate, UpperUuid};
use crate::macos_ffi;
use crate::model::{
    level_meter_bars, line_color_slot, participant_initials, speaker_color_slot, ActionItem,
    ActionItemFilter, ActionItemGroup, ActionItemGrouping, ActionItemQuery, HistoryEntry,
    HomeLogic, Meeting, MeetingQuery, NotesItem, NotesOutline, UsageStats,
};
use crate::shapes::{
    ActionItemGroupView, ActionItemView, ActionReply, AgentRowView, AppSnapshot,
    CombineCandidateView, DeletedBannerView, FolderRowView, HistoryItemView, InstalledAppView,
    InvalidActionFileView, LivePendingLineView, LocaleOptionView, MeetingDetailView,
    MeetingRowView, NotesEntryView, NotesSectionView, OverlayStateView, ParticipantChipView,
    PhraseItemView, PillStateView, StepItemView, SuggestionView, TranscriptLineView,
    VoiceCommandGroupView, VoiceCommandView,
};
use crate::store::{ActionReplyData, EarshotStore, OverlayPhase, RecorderState};
use crate::voice_actions::{ActionEntry, ActionLibrary, ActionStep};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub fn to_action_reply(r: ActionReplyData) -> ActionReply {
    ActionReply {
        ok: r.ok,
        error: r.error,
        id: r.id,
        text: r.text,
    }
}

pub fn build_snapshot(store: &EarshotStore, now_ms: f64) -> AppSnapshot {
    let now = if now_ms > 0.0 {
        CfDate::from_unix_ms(now_ms)
    } else {
        CfDate::now()
    };

    let microphone = store.settings.microphone.as_ref();
    let unavailable = microphone.filter(|mic| !store.audio_inputs.iter().any(|d| d.uid == mic.uid));
    let mut microphone_options: Vec<_> = store
        .audio_inputs
        .iter()
        .map(|input| crate::shapes::MicrophoneOptionView {
            uid: input.uid.clone(),
            name: input.name.clone(),
        })
        .collect();
    if let Some(mic) = unavailable {
        microphone_options.push(crate::shapes::MicrophoneOptionView {
            uid: mic.uid.clone(),
            name: format!("{} (unavailable)", mic.name),
        });
    }
    let perms = store.permissions();
    let summary_cli = &store.settings.summary_cli;
    let summary_cli_found = std::env::var_os("EXACT_AGENT").is_some()
        || cfg!(target_arch = "wasm32")
        || crate::summary_cli::is_installed(summary_cli);
    let summary_name = match summary_cli.as_str() {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "gemini" => "Gemini CLI",
        "ollama" => "Ollama",
        _ => "Custom CLI",
    };
    let summary_status_text = if summary_cli_found {
        format!("{summary_name} found")
    } else {
        format!("{summary_name} not found")
    };

    let menu_bar_icon = if store.recorder.state == RecorderState::Recording {
        "MenuBarRecording"
    } else if store.overlay.phase != OverlayPhase::Idle {
        "MenuBarDictating"
    } else if !store.pending_update_version.is_empty() {
        "MenuBarUpdate"
    } else {
        "MenuBarIdle"
    }
    .to_string();

    let (tray_status_label, tray_status_kind) = if store.recorder.state == RecorderState::Recording
    {
        ("Recording".to_string(), "recording".to_string())
    } else {
        match store.overlay.phase {
            OverlayPhase::Idle => ("Ready".to_string(), "ready".to_string()),
            OverlayPhase::Listening | OverlayPhase::HandsFree => {
                ("Listening".to_string(), "active".to_string())
            }
            OverlayPhase::Processing => ("Writing".to_string(), "active".to_string()),
        }
    };

    let dot_kind = match store.recorder.state {
        RecorderState::Recording => "recording",
        RecorderState::Summarizing => "summarizing",
        RecorderState::Idle => {
            if store.recorder.detected_call.is_some() {
                "detected"
            } else {
                "idle"
            }
        }
    }
    .to_string();

    let recording_elapsed = store
        .recorder
        .current
        .as_ref()
        .map(|m| Meeting::timestamp(now.secs_since(m.started_at).max(0.0)))
        .unwrap_or_default();

    let (
        record_card_title,
        record_card_subtitle,
        record_button_title,
        record_button_symbol,
        show_computer_audio_toggle,
    ) = match store.recorder.state {
        RecorderState::Recording => (
            store
                .recorder
                .current
                .as_ref()
                .map(|m| m.title.clone())
                .unwrap_or_else(|| "Recording".to_string()),
            format!("Recording {recording_elapsed}"),
            "Stop & Write Notes".to_string(),
            "stop.fill".to_string(),
            false,
        ),
        RecorderState::Summarizing => (
            "Writing notes…".to_string(),
            "Reading the transcript…".to_string(),
            "Writing notes…".to_string(),
            "sparkles".to_string(),
            false,
        ),
        RecorderState::Idle => {
            if let Some(call) = &store.recorder.detected_call {
                (
                    format!("{} call detected", call.platform.name),
                    if call.title.is_empty() {
                        "Your mic and the call audio".to_string()
                    } else {
                        call.title.clone()
                    },
                    "Record Meeting".to_string(),
                    "record.circle".to_string(),
                    false,
                )
            } else {
                (
                    "Record a note".to_string(),
                    "Your thoughts, summarized".to_string(),
                    "Record Note".to_string(),
                    "mic.fill".to_string(),
                    true,
                )
            }
        }
    };

    // Merge live current recording with saved meetings for display lists
    let mut all_meetings = store.meetings.clone();
    if store.recorder.state == RecorderState::Recording {
        if let Some(curr) = &store.recorder.current {
            if let Some(pos) = all_meetings.iter().position(|m| m.id == curr.id) {
                all_meetings[pos] = curr.clone();
            } else {
                all_meetings.insert(0, curr.clone());
            }
        }
    }
    all_meetings.sort_by_key(|a| std::cmp::Reverse(a.started_at));

    let participants_by_meeting: HashMap<UpperUuid, Vec<String>> = all_meetings
        .iter()
        .map(|m| (m.id, m.participants.clone().unwrap_or_default()))
        .collect();
    let assignees_by_meeting: HashMap<UpperUuid, Vec<String>> =
        all_meetings.iter().map(|m| (m.id, m.assignees())).collect();

    let stats = UsageStats::compute(&store.history, &all_meetings, now);
    let words_dictated_today = format!("{} words", stats.words_dictated_today);
    let typing_saved_detail = format!(
        "About {} min of typing saved",
        stats.typing_minutes_saved_today
    );
    let meetings_today_value = if stats.meeting_minutes_today == 0 {
        format!("{}", stats.meetings_today)
    } else {
        format!(
            "{} · {}",
            stats.meetings_today,
            format_narrow_minutes(stats.meeting_minutes_today)
        )
    };
    let meetings_today_detail = if stats.meetings_needing_notes > 0 {
        format!("{} waiting for notes", stats.meetings_needing_notes)
    } else if stats.meetings_today == 0 {
        "No meetings yet".to_string()
    } else {
        "None waiting for notes".to_string()
    };

    let meeting_rows: Vec<MeetingRowView> = all_meetings
        .iter()
        .map(|m| to_meeting_row(m, store, now))
        .collect();
    let starred_meetings: Vec<MeetingRowView> = meeting_rows
        .iter()
        .filter(|r| r.is_starred)
        .cloned()
        .collect();
    let home_recent_meetings: Vec<MeetingRowView> = all_meetings
        .iter()
        .filter(|m| !m.needs_notes())
        .take(3)
        .map(|m| to_meeting_row_home(m, store, now))
        .collect();

    let needs_notes_meeting = all_meetings
        .iter()
        .find(|m| m.needs_notes() && !m.lines.is_empty());
    let needs_notes_id = needs_notes_meeting
        .map(|m| m.id.as_upper_string())
        .unwrap_or_default();
    let needs_notes_title = needs_notes_meeting
        .map(|m| m.title.clone())
        .unwrap_or_default();
    let needs_notes_error = needs_notes_meeting
        .and_then(|m| m.summary_error.clone())
        .unwrap_or_default();

    let home_action_items: Vec<ActionItemView> = HomeLogic::open_action_items(&all_meetings, 4)
        .iter()
        .map(|item| to_action_item_view(item, &participants_by_meeting, &assignees_by_meeting, now))
        .collect();

    let folders: Vec<FolderRowView> = store
        .folders()
        .into_iter()
        .map(|name| {
            let count = MeetingQuery::count_in_folder(&all_meetings, &name) as f64;
            FolderRowView { name, count }
        })
        .collect();

    let history_views: Vec<HistoryItemView> = store
        .history
        .iter()
        .map(|e| to_history_view(e, now))
        .collect();
    let last_dictation = history_views.first().cloned();

    let suggestions: Vec<SuggestionView> = store
        .suggestions
        .ready()
        .into_iter()
        .map(|s| SuggestionView {
            id: s.id(),
            word: s.word,
            count: s.count as f64,
        })
        .collect();

    // Action item groups across all 3 filters x 2 groupings
    let items_mine = ActionItemQuery::items(&all_meetings, ActionItemFilter::Mine);
    let items_everyone = ActionItemQuery::items(&all_meetings, ActionItemFilter::Everyone);
    let items_done = ActionItemQuery::items(&all_meetings, ActionItemFilter::Done);

    let map_groups = |groups: Vec<ActionItemGroup>| -> Vec<ActionItemGroupView> {
        groups
            .into_iter()
            .map(|g| to_action_group_view(g, &participants_by_meeting, &assignees_by_meeting, now))
            .collect()
    };

    let groups_mine_by_meeting = map_groups(ActionItemQuery::groups(
        &items_mine,
        ActionItemGrouping::Meeting,
        &all_meetings,
    ));
    let groups_mine_by_owner = map_groups(ActionItemQuery::groups(
        &items_mine,
        ActionItemGrouping::Owner,
        &all_meetings,
    ));
    let groups_everyone_by_meeting = map_groups(ActionItemQuery::groups(
        &items_everyone,
        ActionItemGrouping::Meeting,
        &all_meetings,
    ));
    let groups_everyone_by_owner = map_groups(ActionItemQuery::groups(
        &items_everyone,
        ActionItemGrouping::Owner,
        &all_meetings,
    ));
    let groups_done_by_meeting = map_groups(ActionItemQuery::groups(
        &items_done,
        ActionItemGrouping::Meeting,
        &all_meetings,
    ));
    let groups_done_by_owner = map_groups(ActionItemQuery::groups(
        &items_done,
        ActionItemGrouping::Owner,
        &all_meetings,
    ));

    // Voice commands, proposals & installed apps
    let installed_apps = build_installed_apps();
    let app_names_by_bundle: HashMap<String, String> = installed_apps
        .iter()
        .map(|a| (a.bundle_id.to_lowercase(), a.name.clone()))
        .collect();

    let proposals: Vec<VoiceCommandView> = store
        .proposals
        .iter()
        .map(|e| {
            let collisions = ActionLibrary::collisions(&e.action, &store.actions);
            to_voice_command_view(e, true, collisions, &app_names_by_bundle, now)
        })
        .collect();

    let command_groups = build_command_groups(&store.actions, &app_names_by_bundle, now);

    let invalid_action_files: Vec<InvalidActionFileView> = store
        .invalid_actions
        .iter()
        .map(|inv| InvalidActionFileView {
            file_name: inv
                .file
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("invalid.json")
                .to_string(),
            problem: inv.problem.clone(),
        })
        .collect();

    let unseen_learned_count = store
        .actions
        .iter()
        .filter(|e| !e.action.learned.is_empty() && e.modified > store.settings.learned_seen)
        .count() as f64;

    // Agents
    let (_, helper, placement) = current_app_and_helper();
    let agents: Vec<AgentRowView> = AgentKind::ALL
        .into_iter()
        .map(|kind| {
            let st = store
                .agent_statuses
                .get(&kind)
                .copied()
                .unwrap_or(AgentStatus::NotConnected);
            let can_remove = kind.can_remove()
                && matches!(st, AgentStatus::Connected | AgentStatus::ConnectedElsewhere);
            let can_install = !matches!(
                st,
                AgentStatus::Missing | AgentStatus::Updating | AgentStatus::Plugin
            );
            let install_label = if st == AgentStatus::NotConnected {
                "Install"
            } else {
                "Reinstall"
            }
            .to_string();
            AgentRowView {
                id: kind.id().to_string(),
                name: kind.name().to_string(),
                status: st.as_str().to_string(),
                status_label: st.label().to_string(),
                can_remove,
                can_install,
                install_label,
            }
        })
        .collect();

    let overlay = build_overlay_view(store);
    let pill = build_pill_view(store, &recording_elapsed);
    let remote_status = crate::mcp_remote::current_app_server_status(store.root_dir.as_deref());
    let remote_port = if store.settings.remote_mcp_port == 0 {
        crate::mcp_remote::DEFAULT_REMOTE_MCP_PORT
    } else {
        store.settings.remote_mcp_port
    };
    let remote_endpoint = if !store.settings.remote_mcp_use_custom_url {
        if !remote_status.tunnel_url.trim().is_empty() {
            crate::mcp_remote::mcp_endpoint_url(&remote_status.tunnel_url)
        } else if !store.settings.remote_mcp_tunnel_slug.trim().is_empty() {
            crate::mcp_remote::mcp_endpoint_url(&crate::mcp_tunnel::tunnel_public_origin(
                &store.settings.remote_mcp_tunnel_slug,
            ))
        } else {
            String::new()
        }
    } else if !store.settings.remote_mcp_public_url.trim().is_empty() {
        crate::mcp_remote::mcp_endpoint_url(&store.settings.remote_mcp_public_url)
    } else {
        format!("http://127.0.0.1:{remote_port}/mcp")
    };
    let remote_tunnel_state = if (cfg!(target_arch = "wasm32")
        || std::env::var_os("EXACT_AGENT").is_some())
        && store.settings.remote_mcp_enabled
        && !store.settings.remote_mcp_use_custom_url
    {
        "connected".to_string()
    } else if store.remote_mcp_claiming {
        "claiming".to_string()
    } else if !store.settings.remote_mcp_enabled || remote_status.tunnel_state.is_empty() {
        "stopped".to_string()
    } else {
        remote_status.tunnel_state
    };
    let remote_error = if !store.remote_mcp_error.is_empty() {
        store.remote_mcp_error.clone()
    } else {
        remote_status.error
    };

    AppSnapshot {
        menu_bar_icon,
        tray_status_label,
        tray_status_kind,
        greeting: HomeLogic::greeting(now).to_string(),
        today_label: now.format_today_label(),
        speech_ready: store.speech_ready,
        speech_status_text: store.speech_status_text.clone(),
        summary_cli_found,
        summary_status_text,
        summary_cli: summary_cli.clone(),
        summary_model: store.settings.summary_model.clone(),
        summary_args: store.settings.summary_args.clone(),
        summary_prompt: store.settings.summary_prompt.clone(),
        summary_providers: store.summary_providers.clone(),
        mic_granted: perms.microphone,
        ax_granted: perms.accessibility,
        input_granted: perms.input_monitoring,
        all_permissions_granted: perms.all_granted(),
        is_first_run: HomeLogic::is_first_run(&store.history, &all_meetings),
        pending_update_version: store.pending_update_version.clone(),
        hotkey: store.settings.hotkey.as_str().to_string(),
        fn_emoji_picker: match store
            .fn_emoji_override
            .or_else(crate::macos_ffi::fn_emoji_picker)
        {
            Some(true) => "on",
            Some(false) => "off",
            None => "other",
        }
        .into(),
        hotkey_short: store.settings.hotkey.short_label().to_string(),
        hotkey_label: store.settings.hotkey.label().to_string(),
        microphone_uid: microphone.map(|m| m.uid.clone()).unwrap_or_default(),
        microphone_options,
        microphone_unavailable: unavailable.is_some(),
        system_microphone: store
            .audio_inputs
            .iter()
            .find(|d| d.is_default)
            .map(|d| d.name.clone())
            .unwrap_or_default(),
        locale_identifier: store.settings.locale_identifier.clone(),
        locales: build_locale_options(&store.settings.locale_identifier),
        play_sounds: store.settings.play_sounds,
        meeting_mode: store.settings.meeting_mode.as_str().to_string(),
        note_includes_computer_audio: store.settings.note_includes_computer_audio,
        auto_captions: store.settings.auto_captions,
        pill_dock: store.settings.pill_dock.as_str().to_string(),
        version: crate::macos_updater::app_version(),
        updater_enabled: crate::macos_updater::is_enabled(),
        unseen_learned_count,
        dictionary_text: store.settings.dictionary_text.clone(),
        dictionary_terms: DictionaryText_terms(&store.settings.dictionary_text),
        recorder_state: store.recorder.state.as_str().to_string(),
        current_recording_id: store
            .recorder
            .current
            .as_ref()
            .map(|m| m.id.as_upper_string())
            .unwrap_or_default(),
        recorder_last_error: store.recorder.last_error.clone(),
        dot_kind,
        record_card_title,
        record_card_subtitle,
        record_button_title,
        record_button_symbol,
        show_computer_audio_toggle,
        recording_elapsed,
        meetings_count: all_meetings.len() as f64,
        open_actions_count: stats.open_action_items as f64,
        folders,
        deleted_banner: store.deleted_meeting.as_ref().map(|m| DeletedBannerView {
            id: m.id.as_upper_string(),
            title: m.title.clone(),
        }),
        words_dictated_today,
        typing_saved_detail,
        meetings_today_value,
        meetings_today_detail,
        open_action_items_value: format!("{}", stats.open_action_items),
        my_open_action_items_detail: format!("{} assigned to you", stats.my_open_action_items),
        home_action_items,
        home_recent_meetings,
        needs_notes_id,
        needs_notes_title,
        needs_notes_error,
        last_dictation,
        suggestions,
        meetings: meeting_rows,
        starred_meetings,
        history: history_views,
        groups_mine_by_meeting,
        groups_mine_by_owner,
        groups_everyone_by_meeting,
        groups_everyone_by_owner,
        groups_done_by_meeting,
        groups_done_by_owner,
        proposals,
        command_groups,
        invalid_action_files,
        installed_apps,
        shortcuts: store.system_shortcuts(),
        edit_request_file: store.edit_request_file.clone(),
        agent_placement: placement.as_str().to_string(),
        agents,
        agent_json_config: AgentSetup::json_config(&helper),
        agent_cli_command: AgentSetup::command(&helper),
        agent_error: store.agent_error.clone(),
        agent_feedback: store.agent_feedback.clone(),
        agent_busy: store.agent_busy,
        cloud_setup: store.cloud_setup.clone(),
        remote_clients: remote_status
            .clients
            .into_iter()
            .map(|c| crate::shapes::RemoteClientView {
                id: c.id,
                name: c.name,
                claude_web: c.claude_web,
            })
            .collect(),
        remote_mcp_enabled: store.settings.remote_mcp_enabled || store.remote_mcp_claiming,
        remote_mcp_running: remote_status.running,
        remote_mcp_port: remote_port.to_string(),
        remote_mcp_public_url: store.settings.remote_mcp_public_url.clone(),
        remote_mcp_endpoint_url: remote_endpoint,
        remote_mcp_access_code: store.settings.remote_mcp_access_code.clone(),
        remote_mcp_tunnel_slug: store.settings.remote_mcp_tunnel_slug.clone(),
        remote_mcp_tunnel_state: remote_tunnel_state,
        remote_mcp_use_custom_url: store.settings.remote_mcp_use_custom_url,
        remote_mcp_connected_count: remote_status.connected_clients as f64,
        remote_mcp_error: remote_error,
        overlay,
        pill,
        tray_dismiss_nonce: store.tray_dismiss_nonce as f64,
    }
}

pub fn build_meeting_detail(store: &EarshotStore, id_raw: &str, now_ms: f64) -> MeetingDetailView {
    let now = if now_ms > 0.0 {
        CfDate::from_unix_ms(now_ms)
    } else {
        CfDate::now()
    };
    let Some(uuid) = store.resolve_meeting_uuid(id_raw) else {
        return MeetingDetailView {
            id: id_raw.to_string(),
            found: false,
            ..MeetingDetailView::default()
        };
    };
    let meeting_opt = if store.recorder.state == RecorderState::Recording {
        store
            .recorder
            .current
            .as_ref()
            .filter(|m| m.id == uuid)
            .cloned()
            .or_else(|| store.meetings.iter().find(|m| m.id == uuid).cloned())
    } else {
        store.meetings.iter().find(|m| m.id == uuid).cloned()
    };
    let Some(meeting) = meeting_opt else {
        return MeetingDetailView {
            id: uuid.as_upper_string(),
            found: false,
            ..MeetingDetailView::default()
        };
    };

    let busy_id = store.recorder.current.as_ref().map(|m| m.id);
    let is_busy = busy_id == Some(meeting.id);
    let is_recording = is_busy && store.recorder.state == RecorderState::Recording;
    let is_summarizing = is_busy && store.recorder.state == RecorderState::Summarizing;
    let recording_elapsed = if is_recording {
        Meeting::timestamp(now.secs_since(meeting.started_at).max(0.0))
    } else {
        String::new()
    };

    let mut when_parts = Vec::new();
    if !meeting.platform.is_empty() {
        when_parts.push(meeting.platform.clone());
    }
    when_parts.push(meeting.started_at.format_when_range(meeting.ended_at));
    let when_label = when_parts.join(" · ");

    let participants_names: Vec<String> = if is_recording {
        let mut set = BTreeSet::new();
        for p in meeting.participants.iter().flatten() {
            set.insert(p.clone());
        }
        for l in &meeting.lines {
            if let Some(n) = &l.name {
                set.insert(n.clone());
            }
        }
        for s in &store.recorder.speaking_now {
            set.insert(s.clone());
        }
        set.into_iter().collect()
    } else {
        meeting.participants.clone().unwrap_or_default()
    };

    let participants: Vec<ParticipantChipView> = participants_names
        .iter()
        .map(|name| ParticipantChipView {
            name: name.clone(),
            initials: participant_initials(name),
            color_slot: speaker_color_slot(name, &participants_names).to_string(),
            speaking: is_recording && store.recorder.speaking_now.contains(name),
        })
        .collect();

    let combine_candidates: Vec<CombineCandidateView> =
        MeetingQuery::combine_candidates(&meeting, &store.meetings, busy_id)
            .into_iter()
            .map(|other| CombineCandidateView {
                id: other.id.as_upper_string(),
                label: format!(
                    "{} · {}",
                    other.title,
                    other.started_at.format_month_day_time()
                ),
            })
            .collect();

    let sections: Vec<NotesSectionView> = if let Some(summary) = &meeting.summary {
        let (body, line_offset) = NotesOutline::body_and_offset(summary);
        NotesOutline::sections(&body)
            .into_iter()
            .enumerate()
            .map(|(sec_idx, sec)| {
                let (done_count, total_tasks) = sec.tasks();
                let entries = sec
                    .entries
                    .into_iter()
                    .map(|entry| {
                        let summary_line = entry.line + line_offset;
                        match entry.item {
                            NotesItem::Text(text) => NotesEntryView {
                                id: format!("line-{summary_line}"),
                                line: summary_line as f64,
                                entry_kind: "text".to_string(),
                                level: 0.0,
                                text,
                                done: false,
                                owner: String::new(),
                                owner_label: String::new(),
                                owner_color_slot: "unknown".to_string(),
                            },
                            NotesItem::Topic(text, level) => NotesEntryView {
                                id: format!("line-{summary_line}"),
                                line: summary_line as f64,
                                entry_kind: "topic".to_string(),
                                level: level as f64,
                                text,
                                done: false,
                                owner: String::new(),
                                owner_label: String::new(),
                                owner_color_slot: "unknown".to_string(),
                            },
                            NotesItem::Bullet(text, level) => NotesEntryView {
                                id: format!("line-{summary_line}"),
                                line: summary_line as f64,
                                entry_kind: "bullet".to_string(),
                                level: level as f64,
                                text,
                                done: false,
                                owner: String::new(),
                                owner_label: String::new(),
                                owner_color_slot: "unknown".to_string(),
                            },
                            NotesItem::Task { owner, text, done } => {
                                let owner_str = owner.clone().unwrap_or_default();
                                let owner_label =
                                    owner.clone().unwrap_or_else(|| "Assign".to_string());
                                let slot = if owner_str.is_empty() {
                                    "unknown"
                                } else {
                                    speaker_color_slot(&owner_str, &participants_names)
                                };
                                NotesEntryView {
                                    id: format!("line-{summary_line}"),
                                    line: summary_line as f64,
                                    entry_kind: "task".to_string(),
                                    level: 0.0,
                                    text,
                                    done,
                                    owner: owner_str,
                                    owner_label,
                                    owner_color_slot: slot.to_string(),
                                }
                            }
                        }
                    })
                    .collect();
                NotesSectionView {
                    id: format!("sec-{sec_idx}"),
                    title: sec.title.unwrap_or_default(),
                    kind: sec.kind.as_str().to_string(),
                    done_count: done_count as f64,
                    total_tasks: total_tasks as f64,
                    entries,
                }
            })
            .collect()
    } else {
        Vec::new()
    };

    let transcript_lines: Vec<TranscriptLineView> = meeting
        .lines
        .iter()
        .enumerate()
        .map(|(idx, line)| TranscriptLineView {
            index: idx as f64,
            speaker: line.speaker.as_str().to_string(),
            label: line.label().to_string(),
            is_unknown: line.speaker == crate::model::Speaker::Others && line.name.is_none(),
            color_slot: line_color_slot(line, &participants_names).to_string(),
            timestamp: Meeting::timestamp(line.start),
            text: line.text.clone(),
        })
        .collect();

    let source_desc = if meeting.is_note() {
        "Your mic, transcribed on this Mac"
    } else {
        "Your mic and call audio, transcribed on this Mac"
    };
    let live_subtitle = if meeting.platform.is_empty() {
        source_desc.to_string()
    } else {
        format!("{} · {source_desc}", meeting.platform)
    };

    let mut pending_lines = Vec::new();
    if is_recording {
        if let Some(mine) = &store.recorder.pending_me {
            let mut heard: Vec<&str> = Vec::new();
            if let Some(oth) = &store.recorder.pending_others {
                heard.push(oth.as_str());
            }
            for l in meeting
                .lines
                .iter()
                .rev()
                .filter(|l| l.speaker == crate::model::Speaker::Others)
                .take(3)
            {
                heard.push(l.text.as_str());
            }
            if !Meeting::is_echo(mine, &heard) {
                pending_lines.push(LivePendingLineView {
                    name: "Me".to_string(),
                    color_slot: "me".to_string(),
                    text: mine.clone(),
                });
            }
        }
        if let Some(theirs) = &store.recorder.pending_others {
            let spk = store.recorder.speaking_now.first().cloned();
            let (name, slot) = match spk {
                Some(n) => {
                    let s = speaker_color_slot(&n, &participants_names).to_string();
                    (n, s)
                }
                None => ("Others".to_string(), "unknown".to_string()),
            };
            pending_lines.push(LivePendingLineView {
                name,
                color_slot: slot,
                text: theirs.clone(),
            });
        }
    }

    MeetingDetailView {
        id: meeting.id.as_upper_string(),
        found: true,
        title: meeting.title.clone(),
        platform: meeting.platform.clone(),
        when_label,
        folder: meeting.folder.clone().unwrap_or_default(),
        is_starred: meeting.is_starred(),
        is_note: meeting.is_note(),
        is_busy,
        is_recording,
        is_summarizing,
        recording_elapsed,
        summary_error: meeting.summary_error.clone().unwrap_or_default(),
        markdown: meeting.markdown(),
        export_file_name: MeetingQuery::export_file_name(&meeting),
        has_notes: meeting.summary.is_some(),
        participants,
        assignees: meeting.assignees(),
        combine_candidates,
        sections,
        transcript_lines,
        live_subtitle,
        pending_lines,
    }
}

// MARK: - Internal Mapping Helpers

#[allow(non_snake_case)]
fn DictionaryText_terms(text: &str) -> Vec<String> {
    crate::model::DictionaryText::terms(text)
}

fn format_narrow_minutes(minutes: usize) -> String {
    if minutes >= 60 {
        let h = minutes / 60;
        let m = minutes % 60;
        if m == 0 {
            format!("{h}h")
        } else {
            format!("{h}h {m}m")
        }
    } else {
        format!("{minutes}m")
    }
}

fn to_meeting_row(m: &Meeting, store: &EarshotStore, now: CfDate) -> MeetingRowView {
    let is_curr = store.recorder.current.as_ref().map(|c| c.id) == Some(m.id);
    let is_recording = is_curr && store.recorder.state == RecorderState::Recording;
    let is_summarizing = is_curr && store.recorder.state == RecorderState::Summarizing;
    let duration_text = if is_recording {
        Meeting::timestamp(now.secs_since(m.started_at).max(0.0))
    } else {
        m.duration()
            .filter(|&d| d >= 1.0)
            .map(MeetingQuery::minutes)
            .unwrap_or_default()
    };
    let flag = if is_recording || is_summarizing {
        String::new()
    } else {
        MeetingQuery::flag(m).unwrap_or("").to_string()
    };

    let meta = if is_recording {
        let elapsed = Meeting::timestamp(now.secs_since(m.started_at).max(0.0));
        if m.platform.is_empty() {
            format!("Recording {elapsed}")
        } else {
            format!("Recording · {} · {elapsed}", m.platform)
        }
    } else {
        let mut parts = vec![m.started_at.format_meeting_list_time(now)];
        if !m.platform.is_empty() {
            parts.push(m.platform.clone());
        }
        if !duration_text.is_empty() {
            parts.push(duration_text.clone());
        }
        if is_summarizing {
            parts.push("writing notes".to_string());
        }
        parts.join(" · ")
    };

    let search_blob = format!(
        "{} {} {} {} {}",
        m.title,
        m.platform,
        m.folder.as_deref().unwrap_or(""),
        m.summary.as_deref().unwrap_or(""),
        m.transcript_text()
    )
    .to_lowercase();

    MeetingRowView {
        id: m.id.as_upper_string(),
        title: m.title.clone(),
        platform: m.platform.clone(),
        folder: m.folder.clone().unwrap_or_default(),
        is_starred: m.is_starred(),
        is_recording,
        is_summarizing,
        needs_notes: m.needs_notes(),
        flag,
        meta,
        duration_text,
        started_ms: m.started_at.to_unix_ms(),
        search_blob,
        summary_line: HomeLogic::summary_line(m.summary.as_deref()).unwrap_or_default(),
        has_lines: !m.lines.is_empty(),
        is_ended: m.ended_at.is_some(),
    }
}

fn to_meeting_row_home(m: &Meeting, store: &EarshotStore, now: CfDate) -> MeetingRowView {
    let mut row = to_meeting_row(m, store, now);
    if !row.is_recording {
        let mut parts = vec![m.started_at.format_meeting_list_time(now)];
        if !m.platform.is_empty() {
            parts.push(m.platform.clone());
        }
        if !row.duration_text.is_empty() {
            parts.push(row.duration_text.clone());
        }
        if let Some(people) = &m.participants {
            if !people.is_empty() {
                parts.push(format!("{} people", people.len() + 1));
            }
        }
        row.meta = parts.join(" · ");
    }
    row
}

fn to_action_item_view(
    item: &ActionItem,
    participants_by_meeting: &HashMap<UpperUuid, Vec<String>>,
    assignees_by_meeting: &HashMap<UpperUuid, Vec<String>>,
    now: CfDate,
) -> ActionItemView {
    let participants = participants_by_meeting
        .get(&item.meeting_id)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let assignees = assignees_by_meeting
        .get(&item.meeting_id)
        .cloned()
        .unwrap_or_else(|| vec!["Me".to_string(), "Unassigned".to_string()]);
    let owner = item.owner.clone().unwrap_or_default();
    let owner_label = item.owner.clone().unwrap_or_else(|| "Assign".to_string());
    let slot = if owner.is_empty() {
        "unknown"
    } else {
        speaker_color_slot(&owner, participants)
    };
    ActionItemView {
        id: item.id(),
        meeting_id: item.meeting_id.as_upper_string(),
        meeting_title: item.meeting_title.clone(),
        meeting_date_short: item.meeting_date.format_month_day_short(),
        meeting_date_relative: item.meeting_date.format_relative(now),
        line: item.line as f64,
        owner,
        owner_label,
        owner_color_slot: slot.to_string(),
        text: item.text.clone(),
        done: item.done,
        is_mine: item.is_mine(),
        assignees,
    }
}

fn to_action_group_view(
    group: ActionItemGroup,
    participants_by_meeting: &HashMap<UpperUuid, Vec<String>>,
    assignees_by_meeting: &HashMap<UpperUuid, Vec<String>>,
    now: CfDate,
) -> ActionItemGroupView {
    let color_slot = if group.meeting_id.is_some() {
        "unknown"
    } else if group.id == "owner-Me" {
        "me"
    } else if group.id == "owner-" {
        "unknown"
    } else {
        let first_participants = group
            .items
            .first()
            .and_then(|i| participants_by_meeting.get(&i.meeting_id))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        speaker_color_slot(&group.title, first_participants)
    }
    .to_string();

    let items = group
        .items
        .iter()
        .map(|i| to_action_item_view(i, participants_by_meeting, assignees_by_meeting, now))
        .collect();

    ActionItemGroupView {
        id: group.id,
        title: group.title,
        date_label: group
            .date
            .map(CfDate::format_month_day_time)
            .unwrap_or_default(),
        meeting_id: group
            .meeting_id
            .map(|id| id.as_upper_string())
            .unwrap_or_default(),
        color_slot,
        items,
    }
}

fn to_history_view(entry: &HistoryEntry, now: CfDate) -> HistoryItemView {
    let cleaned = entry.text.clone().unwrap_or_default();
    let display = entry.text.clone().unwrap_or_else(|| entry.raw.clone());
    let has_distinct_raw = entry.text.as_ref().is_some_and(|t| t != &entry.raw);
    let error = entry.error.clone().unwrap_or_default();
    let search_blob = format!("{} {} {}", cleaned, entry.raw, entry.app).to_lowercase();
    HistoryItemView {
        id: entry.id.as_upper_string(),
        raw: entry.raw.clone(),
        cleaned,
        display,
        has_distinct_raw,
        relative_time: entry.date.format_relative(now),
        app: entry.app.clone(),
        not_inserted: !error.is_empty(),
        error,
        search_blob,
    }
}

fn to_voice_command_view(
    entry: &ActionEntry,
    is_proposal: bool,
    collisions: Vec<String>,
    app_names_by_bundle: &HashMap<String, String>,
    now: CfDate,
) -> VoiceCommandView {
    let act = &entry.action;
    let app_bundle_id = act
        .when
        .as_ref()
        .and_then(|w| w.app.clone())
        .unwrap_or_default();
    let app_name = if app_bundle_id.is_empty() {
        "Everywhere".to_string()
    } else {
        app_names_by_bundle
            .get(&app_bundle_id.to_lowercase())
            .cloned()
            .unwrap_or_else(|| app_name_fallback(&app_bundle_id))
    };
    let url_glob = act
        .when
        .as_ref()
        .and_then(|w| w.url.clone())
        .unwrap_or_default();

    let all_phrases = act.phrases();
    let phrases_summary = all_phrases
        .iter()
        .map(|p| format!("“{p}”"))
        .collect::<Vec<_>>()
        .join(", ");
    let steps_summary = act
        .steps
        .iter()
        .map(ActionStep::describe)
        .collect::<Vec<_>>()
        .join(", then ");
    let caption = if !act.is_learned() {
        "Yours".to_string()
    } else if entry.modified.is_same_local_day(now) {
        "Learned today".to_string()
    } else {
        format!("Learned {}", entry.modified.format_month_day_short())
    };
    let built_in_phrase = if act.steps.len() == 1 {
        match &act.steps[0] {
            ActionStep::Menu(path) => path.last().cloned().unwrap_or_default(),
            _ => String::new(),
        }
    } else {
        String::new()
    };
    let phrases: Vec<PhraseItemView> = act
        .say
        .iter()
        .map(|t| PhraseItemView {
            text: t.clone(),
            learned: false,
        })
        .chain(act.learned.iter().map(|t| PhraseItemView {
            text: t.clone(),
            learned: true,
        }))
        .collect();
    let steps: Vec<StepItemView> = act
        .steps
        .iter()
        .map(|s| StepItemView {
            kind: s.kind_str().to_string(),
            value: s.raw_value_string(),
            display_value: s.describe(),
        })
        .collect();
    let search_blob = format!("{} {} {}", act.name, all_phrases.join(" "), app_name).to_lowercase();

    VoiceCommandView {
        file: entry.file.to_string_lossy().into_owned(),
        file_name: entry
            .file
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("action.json")
            .to_string(),
        name: act.name.clone(),
        app_bundle_id,
        app_name,
        url_glob,
        phrases_yours: act.say.clone(),
        phrases_learned: act.learned.clone(),
        phrases_summary,
        steps_summary,
        collisions,
        caption,
        is_proposal,
        built_in_phrase,
        phrases,
        steps,
        search_blob,
    }
}

fn build_command_groups(
    actions: &[ActionEntry],
    app_names_by_bundle: &HashMap<String, String>,
    now: CfDate,
) -> Vec<VoiceCommandGroupView> {
    let mut by_app: BTreeMap<String, Vec<&ActionEntry>> = BTreeMap::new();
    for entry in actions {
        let key = entry
            .action
            .when
            .as_ref()
            .and_then(|w| w.app.as_ref())
            .map(|s| s.to_lowercase())
            .unwrap_or_default();
        by_app.entry(key).or_default().push(entry);
    }
    let mut groups: Vec<VoiceCommandGroupView> = by_app
        .into_iter()
        .map(|(key, mut entries)| {
            entries.sort_by(|a, b| {
                a.action
                    .name
                    .to_lowercase()
                    .cmp(&b.action.name.to_lowercase())
            });
            let is_everywhere = key.is_empty();
            let app_bundle_id = if is_everywhere {
                String::new()
            } else {
                entries
                    .first()
                    .and_then(|e| e.action.when.as_ref())
                    .and_then(|w| w.app.clone())
                    .unwrap_or(key.clone())
            };
            let app_name = if is_everywhere {
                "Everywhere".to_string()
            } else {
                app_names_by_bundle
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| app_name_fallback(&app_bundle_id))
            };
            let views = entries
                .into_iter()
                .map(|e| to_voice_command_view(e, false, Vec::new(), app_names_by_bundle, now))
                .collect();
            VoiceCommandGroupView {
                app_bundle_id,
                app_name,
                is_everywhere,
                entries: views,
            }
        })
        .collect();
    groups.sort_by(|a, b| {
        b.is_everywhere
            .cmp(&a.is_everywhere)
            .then_with(|| a.app_name.to_lowercase().cmp(&b.app_name.to_lowercase()))
    });
    groups
}

fn app_name_fallback(bundle_id: &str) -> String {
    match bundle_id.to_lowercase().as_str() {
        "com.apple.safari" => "Safari".to_string(),
        "com.apple.finder" => "Finder".to_string(),
        "com.apple.notes" => "Notes".to_string(),
        "com.apple.mail" => "Mail".to_string(),
        "com.google.chrome" => "Chrome".to_string(),
        "us.zoom.xos" => "Zoom".to_string(),
        "com.tinyspeck.slackmacgap" => "Slack".to_string(),
        _ => bundle_id
            .rsplit('.')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(bundle_id)
            .to_string(),
    }
}

fn build_installed_apps() -> Vec<InstalledAppView> {
    if std::env::var_os("EXACT_AGENT").is_none() && !cfg!(target_arch = "wasm32") {
        let real = macos_ffi::installed_apps_with_bundle_ids();
        if !real.is_empty() {
            return real
                .into_iter()
                .map(|(bundle_id, name)| InstalledAppView { bundle_id, name })
                .collect();
        }
    }
    vec![
        InstalledAppView {
            bundle_id: "com.apple.finder".into(),
            name: "Finder".into(),
        },
        InstalledAppView {
            bundle_id: "com.apple.mail".into(),
            name: "Mail".into(),
        },
        InstalledAppView {
            bundle_id: "com.apple.Notes".into(),
            name: "Notes".into(),
        },
        InstalledAppView {
            bundle_id: "com.apple.Safari".into(),
            name: "Safari".into(),
        },
        InstalledAppView {
            bundle_id: "com.tinyspeck.slackmacgap".into(),
            name: "Slack".into(),
        },
        InstalledAppView {
            bundle_id: "us.zoom.xos".into(),
            name: "Zoom".into(),
        },
    ]
}

fn build_locale_options(current: &str) -> Vec<LocaleOptionView> {
    let mut options = vec![
        LocaleOptionView {
            id: "en_US".into(),
            label: "English (United States)".into(),
        },
        LocaleOptionView {
            id: "en_GB".into(),
            label: "English (United Kingdom)".into(),
        },
        LocaleOptionView {
            id: "de_DE".into(),
            label: "German (Germany)".into(),
        },
        LocaleOptionView {
            id: "es_ES".into(),
            label: "Spanish (Spain)".into(),
        },
        LocaleOptionView {
            id: "fr_FR".into(),
            label: "French (France)".into(),
        },
        LocaleOptionView {
            id: "ja_JP".into(),
            label: "Japanese (Japan)".into(),
        },
    ];
    if !current.is_empty() && !options.iter().any(|o| o.id == current) {
        options.insert(
            0,
            LocaleOptionView {
                id: current.to_string(),
                label: current.to_string(),
            },
        );
    }
    options
}

fn build_overlay_view(store: &EarshotStore) -> OverlayStateView {
    let ov = &store.overlay;
    let visible = ov.phase != OverlayPhase::Idle || ov.notice.is_some() || ov.is_greeting;
    let interactive =
        ov.phase == OverlayPhase::Idle && ov.notice.as_ref().is_some_and(|n| n.is_interactive());
    let bars = level_meter_bars(ov.level);
    let (notice_kind, notice_text, offer_phrase, has_edit, has_learned_undo, options) =
        if let Some(n) = &ov.notice {
            (
                n.kind.clone(),
                n.text.clone(),
                n.offer
                    .as_ref()
                    .map(|o| o.phrase.clone())
                    .unwrap_or_default(),
                n.edit_file.is_some(),
                n.learned.is_some(),
                n.options.clone(),
            )
        } else {
            (
                String::new(),
                String::new(),
                String::new(),
                false,
                false,
                Vec::new(),
            )
        };

    OverlayStateView {
        visible,
        interactive,
        is_greeting: ov.is_greeting && ov.phase == OverlayPhase::Idle && ov.notice.is_none(),
        phase: ov.phase.as_str().to_string(),
        is_command: ov.is_command,
        asking_claude: ov.asking_claude,
        bar0: bars[0],
        bar1: bars[1],
        bar2: bars[2],
        bar3: bars[3],
        bar4: bars[4],
        partial: ov.partial.clone(),
        hotkey_short: store.settings.hotkey.short_label().to_string(),
        notice_kind,
        notice_text,
        offer_phrase,
        has_edit,
        has_learned_undo,
        options,
    }
}

fn build_pill_view(store: &EarshotStore, recording_elapsed: &str) -> PillStateView {
    let rec = &store.recorder;
    let dock = store.settings.pill_dock;
    let bars = level_meter_bars(rec.mic_level);

    if rec.state == RecorderState::Idle {
        if let Some(call) = &rec.call_prompt {
            return PillStateView {
                visible: true,
                meeting_id: String::new(),
                dock: dock.as_str().to_string(),
                is_horizontal: dock.is_horizontal(),
                mode: "call_prompt".to_string(),
                call_platform: call.platform.name.clone(),
                title: format!("{} call detected", call.platform.name),
                elapsed: String::new(),
                detail_text: if dock.is_horizontal() {
                    "Record and summarize it? Let others know you're transcribing.".to_string()
                } else {
                    "Record and summarize it?".to_string()
                },
                is_note: false,
                bar0: bars[0],
                bar1: bars[1],
                bar2: bars[2],
                bar3: bars[3],
                bar4: bars[4],
                preview_dock: store.preview_dock.clone(),
            };
        }
        return PillStateView {
            visible: false,
            meeting_id: String::new(),
            dock: dock.as_str().to_string(),
            is_horizontal: dock.is_horizontal(),
            mode: String::new(),
            call_platform: String::new(),
            title: String::new(),
            elapsed: String::new(),
            detail_text: String::new(),
            is_note: false,
            bar0: bars[0],
            bar1: bars[1],
            bar2: bars[2],
            bar3: bars[3],
            bar4: bars[4],
            preview_dock: store.preview_dock.clone(),
        };
    }

    let curr = rec.current.as_ref();
    let is_note = curr.is_some_and(Meeting::is_note);
    let detail_text = match rec.state {
        RecorderState::Recording => {
            let status_part = if let Some(speaker) = rec.speaking_now.first() {
                format!("{speaker} speaking")
            } else if is_note {
                "Mic only".to_string()
            } else {
                "Your mic and the call audio".to_string()
            };
            status_part.to_string()
        }
        RecorderState::Summarizing => "Writing notes…".to_string(),
        RecorderState::Idle => String::new(),
    };

    PillStateView {
        visible: true,
        meeting_id: curr.map(|m| m.id.as_upper_string()).unwrap_or_default(),
        dock: dock.as_str().to_string(),
        is_horizontal: dock.is_horizontal(),
        mode: rec.state.as_str().to_string(),
        call_platform: curr.map(|m| m.platform.clone()).unwrap_or_default(),
        title: curr.map(|m| m.title.clone()).unwrap_or_default(),
        elapsed: recording_elapsed.to_string(),
        detail_text,
        is_note,
        bar0: bars[0],
        bar1: bars[1],
        bar2: bars[2],
        bar3: bars[3],
        bar4: bars[4],
        preview_dock: store.preview_dock.clone(),
    }
}
