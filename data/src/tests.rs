//! Complete Rust port of `EarshotTests`, `HomeTests`, `SidebarTests`, `ScreensTests`,
//! `CorrectionTests`, `VoiceCommandsTests`, and `NotesMCPTests` (including end-to-end stdio
//! JSON-RPC tests over both `Pipe` and Unix `socketpair`).

pub(crate) use crate::agents_cli::{AgentSetup, AgentStatus, AppPlacement};
pub(crate) use crate::cfa_date::{parse_filter_date, CfDate, UpperUuid, CF_EPOCH_OFFSET};
pub(crate) use crate::macos_ffi::{
    effective_stream_description, measure_audio_samples, AudioStreamBasicDescription,
    SYSTEM_AUDIO_TAP_DEVICE_NAME,
};
pub(crate) use crate::model::{
    AXNode, ActionItemFilter, ActionItemGrouping, ActionItemQuery, AudioInputDevice, AudioInputs,
    AudioProcess, CallCaptions, CaptionBlock, CaptionTracker, CorrectionTracker,
    DictionarySuggestionsState, DictionaryText, FocusContext, HistoryEntry, HomeLogic, Hotkey,
    Line, Meeting, MeetingDetectorLogic, MeetingFilter, MeetingKind, MeetingPlatform, MeetingQuery,
    MeetingTitler, NotesItem, NotesOutline, NotesSectionKind, PillDock, Rect, Spacing, Speaker,
    SpeakerAttribution, SpeakerMarkers, SpeakerSample, TranscriptSegment, TranscriptUpdate,
    UsageStats, VocabCorrection, Vocabulary, TRANSPORT_AGGREGATE, TRANSPORT_BUILT_IN,
    TRANSPORT_CONTINUITY_WIRED, TRANSPORT_USB,
};
pub(crate) use crate::notes_index::{ChunkField, MeetingStatus, NotesLibrary, ToolArguments};
pub(crate) use crate::snapshot::{build_meeting_detail, build_snapshot};
pub(crate) use crate::store::EarshotStore;
pub(crate) use crate::voice_actions::{
    atomic_write, ActionEntry, ActionLibrary, ActionScope, ActionStep, ClaudeRouter, CommandMatch,
    CommandMatcher, KeyModifier, Keystroke, LearningCandidates, Lesson, MenuItem, Phrase,
    RouterCandidate, RouterChoice, VoiceAction, VoiceCommandsLogic,
};
pub(crate) use std::collections::{HashMap, HashSet};
pub(crate) use std::path::PathBuf;

pub(crate) fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "earshot-rs-{label}-{}",
        UpperUuid::new_v4().as_upper_string()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// ============================================================================
// 1. EarshotTests (FocusContext, Spacing, Hotkey, Platform, Echo, AudioInputs, PillDock)
// ============================================================================

#[test]
fn cfa_date_matches_swift_deferred_to_date() {
    let cf_zero = CfDate::from_unix_secs(CF_EPOCH_OFFSET);
    assert_eq!(cf_zero.cf_secs(), 0.0);
    assert_eq!(serde_json::to_string(&cf_zero).unwrap(), "0");

    let json = r#"{"id":"F7982D60-2011-4EB4-B8F4-79B5077B4385","title":"Old","platform":"","startedAt":700000000,"endedAt":700000600,"lines":[]}"#;
    let m: Meeting = serde_json::from_str(json).unwrap();
    assert_eq!(
        m.id.as_upper_string(),
        "F7982D60-2011-4EB4-B8F4-79B5077B4385"
    );
    assert_eq!(m.started_at.cf_secs(), 700_000_000.0);
    assert_eq!(m.duration(), Some(600.0));
    assert!(m.kind.is_none() && !m.is_note());
    let encoded = serde_json::to_string(&m).unwrap();
    assert!(encoded.contains(r#""startedAt":700000000"#));
    assert!(encoded.contains("F7982D60-2011-4EB4-B8F4-79B5077B4385"));
}

#[test]
fn focus_context_utf16_ranges() {
    assert_eq!(
        FocusContext::before("Hello brave world", Some((6, 5))),
        "Hello "
    );
    assert_eq!(FocusContext::before("abc", Some((10, 2))), "abc");
    let long = "a".repeat(5000);
    assert_eq!(
        FocusContext::before(&long, Some((2500, 0))).len(),
        FocusContext::MAX_BEFORE
    );
    // "👋" is two UTF-16 code units; AX ranges are UTF-16.
    assert_eq!(FocusContext::before("👋 hi", Some((3, 2))), "👋 ");
}

#[test]
fn spacing_join() {
    assert_eq!(Spacing::join("Hello", "world"), " world");
    assert_eq!(Spacing::join("Hello ", "world"), "world");
    assert_eq!(Spacing::join("Hello", ", world"), ", world");
    assert_eq!(Spacing::join("(", "aside"), "aside");
    assert_eq!(Spacing::join("", "Hi"), "Hi");
}

#[test]
fn fn_conflict_fix_rechecks_the_selected_hotkey() {
    let mut store = EarshotStore::new_in_memory();
    store.settings.hotkey = Hotkey::RightOption;
    let reply = store.dispatch_action("fn_emoji_picker", "false", "", "", 0.0);
    assert!(!reply.ok);
    assert_eq!(store.fn_emoji_override, Some(true));
}

#[test]
fn hotkey_codes_and_flags() {
    assert_ne!(
        Hotkey::RightOption.device_flag(),
        Hotkey::RightCommand.device_flag()
    );
    assert_eq!(Hotkey::Fn.key_code(), 63);
    assert_eq!(Hotkey::Fn.device_flag(), 0x80_0000);
    assert_eq!(Hotkey::RightOption.key_code(), 61);
    assert_eq!(Hotkey::RightCommand.key_code(), 54);
}

#[test]
fn meeting_platform_and_detector_stickiness() {
    assert_eq!(
        MeetingPlatform::for_bundle_id("us.zoom.xos").unwrap().id,
        "zoom"
    );
    assert_eq!(
        MeetingPlatform::for_bundle_id("com.tinyspeck.slackmacgap.helper")
            .unwrap()
            .name,
        "Slack"
    );
    assert!(
        MeetingPlatform::for_bundle_id("com.google.Chrome.helper")
            .unwrap()
            .is_browser
    );
    assert!(MeetingPlatform::for_bundle_id("com.apple.Music").is_none());
    assert!(MeetingPlatform::looks_like_call("Meet – abc-defg-hij"));
    assert!(!MeetingPlatform::looks_like_call("Inbox - Gmail"));

    let safari_mic = AudioProcess {
        object_id: 1,
        pid: 1563,
        bundle_id: "com.apple.WebKit.GPU".into(),
        is_running_input: true,
        is_running_output: true,
    };
    let safari_idle = AudioProcess {
        is_running_input: false,
        ..safari_mic.clone()
    };

    assert!(
        MeetingDetectorLogic::resolve(std::slice::from_ref(&safari_mic), 999, None, |_| vec![
            "Google Docs".into()
        ])
        .is_none()
    );

    let started =
        MeetingDetectorLogic::resolve(std::slice::from_ref(&safari_mic), 999, None, |_| {
            vec!["Meet - Seth / Basia".into()]
        })
        .unwrap();
    assert_eq!(started.platform.id, "safari");

    let switched_tab = MeetingDetectorLogic::resolve(
        std::slice::from_ref(&safari_mic),
        999,
        Some(&started),
        |_| vec!["Google Calendar".into()],
    );
    assert_eq!(switched_tab.as_ref(), Some(&started));

    let other_space = MeetingDetectorLogic::resolve(
        std::slice::from_ref(&safari_mic),
        999,
        Some(&started),
        |_| Vec::new(),
    );
    assert_eq!(other_space.as_ref(), Some(&started));

    let ended = MeetingDetectorLogic::resolve(&[safari_idle], 999, Some(&started), |_| {
        vec!["Meet - Seth / Basia".into()]
    });
    assert!(ended.is_none());
}

#[test]
fn meeting_lines_echo_timestamps_and_speaker_attribution() {
    let lines = Meeting::merge_lines(
        &[
            TranscriptSegment::new(5.0, 6.0, "second"),
            TranscriptSegment::new(20.0, 21.0, "fourth"),
        ],
        &[
            TranscriptSegment::new(1.0, 2.0, "first"),
            TranscriptSegment::new(10.0, 11.0, "third"),
        ],
        &[],
    );
    assert_eq!(
        lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
        vec!["first", "second", "third", "fourth"]
    );
    assert_eq!(
        lines.iter().map(|l| l.speaker).collect::<Vec<_>>(),
        vec![Speaker::Others, Speaker::Me, Speaker::Others, Speaker::Me]
    );
    assert_eq!(Meeting::timestamp(65.0), "01:05");
    assert_eq!(Meeting::timestamp(3725.0), "1:02:05");
    assert_eq!(
        TranscriptUpdate::new("Hello", "world").display(),
        "Hello world"
    );
    assert_eq!(TranscriptUpdate::new("Hello", "").display(), "Hello");

    // Echo detection
    let others = vec![TranscriptSegment::new(
        0.0,
        6.0,
        "The onboarding redesign tested well, ship it Tuesday.",
    )];
    let echo = TranscriptSegment::new(
        0.4,
        6.2,
        "the on boarding redesign tested well ship it Tuesday",
    );
    let reply = TranscriptSegment::new(7.0, 9.0, "Great, I'll update the changelog.");
    let short = TranscriptSegment::new(1.0, 1.5, "Yes.");
    assert!(Meeting::is_echo_segment(&echo, &others, 3.0));
    assert!(!Meeting::is_echo_segment(&reply, &others, 3.0));
    assert!(!Meeting::is_echo_segment(&short, &others, 3.0));

    let heard = ["in theory you should be able to find it in the app.halifax.gov but I have to go through. I have to figure out I"];
    assert!(Meeting::is_echo(
        "in theory you should be able to find it in the app.halifax.gov but I have to go through. I have to figure",
        &heard
    ));
    assert!(!Meeting::is_echo(
        "Sorry, which portal was that again?",
        &heard
    ));

    // Speaker markers & attribution
    let zoom = SpeakerMarkers::new(vec![
        "Talking: %@".into(),
        "Sprechen: %@".into(),
        "発言中: %@".into(),
    ]);
    assert_eq!(
        zoom.name("Talking: Priya Shah").as_deref(),
        Some("Priya Shah")
    );
    assert_eq!(zoom.name("Sprechen: Jonas").as_deref(), Some("Jonas"));
    assert_eq!(zoom.name("発言中: 田中").as_deref(), Some("田中"));
    assert_eq!(zoom.name("Talking: "), None);
    assert_eq!(zoom.name("Mute"), None);

    let generic = SpeakerMarkers::new(Vec::new());
    assert_eq!(
        generic.name("Alex Kim is speaking").as_deref(),
        Some("Alex Kim")
    );
    assert_eq!(generic.name("Sam (Host), speaking").as_deref(), Some("Sam"));
    assert_eq!(SpeakerMarkers::clean("+3 more"), None);
    assert_eq!(
        SpeakerMarkers::clean("Seth Webster (You)").as_deref(),
        Some("Seth Webster")
    );

    let timeline = vec![
        SpeakerSample {
            time: 1.0,
            names: vec!["Priya".into()],
        },
        SpeakerSample {
            time: 1.5,
            names: vec!["Priya".into()],
        },
        SpeakerSample {
            time: 2.0,
            names: vec!["Jonas".into()],
        },
        SpeakerSample {
            time: 9.0,
            names: vec!["Jonas".into()],
        },
    ];
    assert_eq!(
        SpeakerAttribution::speaker(&TranscriptSegment::new(0.8, 2.2, "a"), &timeline, 0.75)
            .as_deref(),
        Some("Priya")
    );
    assert_eq!(
        SpeakerAttribution::speaker(&TranscriptSegment::new(8.5, 9.5, "b"), &timeline, 0.75)
            .as_deref(),
        Some("Jonas")
    );
    assert_eq!(
        SpeakerAttribution::speaker(&TranscriptSegment::new(20.0, 21.0, "c"), &timeline, 0.75),
        None
    );
}

#[test]
fn titler_discardable_combine_and_participants() {
    assert_eq!(
        MeetingTitler::clean("\"Friday release go-ahead.\"\n").as_deref(),
        Some("Friday release go-ahead")
    );
    assert_eq!(
        MeetingTitler::clean("# Q3 launch timeline").as_deref(),
        Some("Q3 launch timeline")
    );
    assert_eq!(MeetingTitler::clean("   \n"), None);
    assert!(MeetingTitler::clean(&"word ".repeat(30))
        .unwrap()
        .ends_with('…'));
    assert_eq!(
        MeetingTitler::from_notes("# Onboarding design review\n## Summary\nText").as_deref(),
        Some("Onboarding design review")
    );
    assert_eq!(MeetingTitler::from_notes("## Summary\nNo title"), None);
    assert_eq!(MeetingQuery::minutes(9.0), "9 sec");
    assert_eq!(MeetingQuery::minutes(90.0), "2 min");

    // Discardable rules
    let mk = |seconds: f64, words: usize, note: bool, starred: bool| -> Meeting {
        let mut m = Meeting::new("Call", "Zoom", CfDate::from_cf_secs(0.0));
        m.ended_at = Some(CfDate::from_cf_secs(seconds));
        m.kind = Some(if note {
            MeetingKind::Note
        } else {
            MeetingKind::Meeting
        });
        m.starred = Some(starred);
        if words > 0 {
            m.lines = vec![Line::new(
                Speaker::Others,
                0.0,
                vec!["word"; words].join(" "),
                None,
            )];
        }
        m
    };
    assert!(mk(1800.0, 0, false, false).is_discardable());
    assert!(mk(20.0, 5, false, false).is_discardable());
    assert!(!mk(20.0, 40, false, false).is_discardable());
    assert!(!mk(300.0, 5, false, false).is_discardable());
    assert!(!mk(10.0, 3, true, false).is_discardable());
    assert!(!mk(1800.0, 0, false, true).is_discardable());

    // Combine
    let mut first = Meeting::new("Part 1", "Zoom", CfDate::from_cf_secs(1000.0));
    first.ended_at = Some(CfDate::from_cf_secs(1600.0));
    first.lines = vec![Line::new(Speaker::Me, 10.0, "first half", None)];
    first.summary = Some("old notes".into());
    first.participants = Some(vec!["Ana".into()]);

    let mut second = Meeting::new("Part 2", "Zoom", CfDate::from_cf_secs(1900.0));
    second.ended_at = Some(CfDate::from_cf_secs(2200.0));
    second.lines = vec![Line::new(Speaker::Others, 5.0, "second half", None)];
    second.participants = Some(vec!["Ben".into(), "Ana".into()]);
    second.starred = Some(true);

    let merged = first.combined(&second);
    assert_eq!(
        merged
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>(),
        vec!["first half", "second half"]
    );
    assert_eq!(
        merged.lines.iter().map(|l| l.start).collect::<Vec<_>>(),
        vec![10.0, 905.0]
    );
    assert_eq!(merged.ended_at, second.ended_at);
    assert_eq!(merged.participants, Some(vec!["Ana".into(), "Ben".into()]));
    assert!(merged.is_starred());
    assert!(merged.summary.is_none());

    // Participants & task reassign
    let mut m = Meeting::new("Sync", "Zoom", CfDate::from_cf_secs(0.0));
    m.participants = Some(vec!["Jon".into()]);
    m.lines = vec![Line::new(
        Speaker::Others,
        0.0,
        "I'll send it",
        Some("Jon".into()),
    )];
    m.summary = Some(
        "# Sync\n## Action items\n- [ ] Jon: send the deck\n- [x] Unassigned: book room\n  - [ ] Me: review"
            .into(),
    );
    m.rename_participant("Jon", "John Smith");
    assert_eq!(m.participants, Some(vec!["John Smith".into()]));
    assert_eq!(m.lines[0].name.as_deref(), Some("John Smith"));
    assert_eq!(
        m.action_items()
            .into_iter()
            .map(|i| i.owner)
            .collect::<Vec<_>>(),
        vec![
            Some("John Smith".into()),
            Some("Unassigned".into()),
            Some("Me".into())
        ]
    );
    m.add_participant("  Ana ");
    m.add_participant("Ana");
    m.add_participant("Me");
    assert_eq!(m.assignees(), vec!["Me", "John Smith", "Ana", "Unassigned"]);
    let items = m.action_items();
    m.set_owner(items[1].line, "Ana");
    m.set_owner(items[2].line, "John Smith");
    assert_eq!(
        m.summary.as_deref(),
        Some("# Sync\n## Action items\n- [ ] John Smith: send the deck\n- [x] Ana: book room\n  - [ ] John Smith: review")
    );
    m.summary = Some("- [ ] call the venue".into());
    m.set_owner(0, "Ana");
    assert_eq!(m.summary.as_deref(), Some("- [ ] Ana: call the venue"));
    m.remove_participant("Ana");
    m.remove_participant("John Smith");
    assert!(m.participants.is_none());
}

#[test]
fn microphone_preference_survives_disconnect_and_can_return_to_system_default() {
    let root = temp_dir("microphone-settings");
    let mut store = EarshotStore::new_in_memory();
    store.root_dir = Some(root.clone());
    store.settings = serde_json::from_str(r#"{"play_sounds":false}"#).unwrap();
    let select = |store: &mut EarshotStore, uid: &str| {
        store
            .dispatch_action("set_setting", "microphone", uid, "", 0.0)
            .ok
    };
    let read_settings =
        || serde_json::from_slice(&std::fs::read(root.join("settings.json")).unwrap()).unwrap();
    let input = AudioInputDevice {
        id: 42,
        uid: "usb:1".into(),
        name: "Studio Mic".into(),
        transport: TRANSPORT_USB,
        is_running_somewhere: false,
        is_default: false,
    };
    store.audio_inputs.push(input.clone());
    assert!(store.settings.microphone.is_none());
    assert!(select(&mut store, "usb:1"));
    store.settings = read_settings();
    assert!(!store.settings.play_sounds);
    store.audio_inputs.clear();
    assert!(!select(&mut store, "gone"));
    let snap = build_snapshot(&store, 0.0);
    assert_eq!(snap.microphone_uid, "usb:1");
    assert!(snap.microphone_unavailable);
    assert_eq!(snap.microphone_options[0].name, "Studio Mic (unavailable)");

    store
        .audio_inputs
        .push(AudioInputDevice { id: 99, ..input });
    let snap = build_snapshot(&store, 0.0);
    assert!(!snap.microphone_unavailable);
    assert_eq!(snap.microphone_options.len(), 1);
    assert_eq!(snap.microphone_options[0].uid, snap.microphone_uid);
    assert!(select(&mut store, ""));
    store.settings = read_settings();
    assert!(store.settings.microphone.is_none());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn audio_inputs_and_pill_dock() {
    let built_in = AudioInputDevice {
        id: 73,
        uid: "BuiltInMicrophoneDevice".into(),
        name: "MacBook Pro Microphone".into(),
        transport: TRANSPORT_BUILT_IN,
        is_running_somewhere: false,
        is_default: true,
    };
    let studio_display = AudioInputDevice {
        id: 87,
        uid: "StudioDisplay".into(),
        name: "Studio Display Microphone".into(),
        transport: TRANSPORT_USB,
        is_running_somewhere: false,
        is_default: false,
    };
    let iphone = AudioInputDevice {
        id: 85,
        uid: "iPhoneMic".into(),
        name: "iPhone Microphone".into(),
        transport: TRANSPORT_CONTINUITY_WIRED,
        is_running_somewhere: false,
        is_default: false,
    };
    let running = |d: &AudioInputDevice| AudioInputDevice {
        is_running_somewhere: true,
        ..d.clone()
    };

    let empty = HashSet::new();
    let devices_a = vec![iphone.clone(), running(&studio_display), built_in.clone()];
    assert_eq!(
        AudioInputs::preferred(&devices_a, true, false, None, false, &empty).map(|d| d.id),
        Some(87)
    );
    let devices_b = vec![iphone.clone(), studio_display.clone(), built_in.clone()];
    assert_eq!(
        AudioInputs::preferred(&devices_b, true, true, None, false, &empty).map(|d| d.id),
        Some(87)
    );
    let devices_c = vec![iphone.clone(), built_in.clone()];
    assert_eq!(
        AudioInputs::preferred(&devices_c, true, true, None, false, &empty).map(|d| d.id),
        Some(73)
    );
    assert_eq!(
        AudioInputs::preferred(&devices_b, true, false, None, false, &empty).map(|d| d.id),
        Some(73)
    );

    let known_builtin: HashSet<u32> = [73].into_iter().collect();
    let devices_both = vec![iphone.clone(), running(&studio_display), running(&built_in)];
    assert_eq!(
        AudioInputs::preferred(&devices_both, true, false, Some(73), false, &known_builtin)
            .map(|d| d.id),
        Some(87)
    );
    let known_both: HashSet<u32> = [73, 87].into_iter().collect();
    assert_eq!(
        AudioInputs::preferred(&devices_both, true, false, Some(87), false, &known_both)
            .map(|d| d.id),
        Some(87)
    );
    assert_eq!(
        AudioInputs::preferred(&devices_both, true, false, Some(73), true, &known_both)
            .map(|d| d.id),
        Some(87)
    );

    let tap_agg = AudioInputDevice {
        id: 148,
        uid: "tap-uuid".into(),
        name: SYSTEM_AUDIO_TAP_DEVICE_NAME.into(),
        transport: TRANSPORT_AGGREGATE,
        is_running_somewhere: true,
        is_default: false,
    };
    let devices_tap = vec![iphone, built_in, tap_agg];
    assert_eq!(
        AudioInputs::preferred(&devices_tap, true, true, None, false, &empty).map(|d| d.id),
        Some(73)
    );

    assert_eq!(measure_audio_samples(&[0.0; 128]), (0.0, false));
    let (lvl, has_sig) = measure_audio_samples(&[0.0001; 128]);
    assert!(has_sig && lvl > 0.0);

    let asbd = AudioStreamBasicDescription {
        m_sample_rate: 48_000.0,
        m_channels_per_frame: 2,
        ..Default::default()
    };
    assert_eq!(
        effective_stream_description(asbd, 24_000.0).m_sample_rate,
        24_000.0
    );
    assert_eq!(
        effective_stream_description(asbd, 0.0).m_sample_rate,
        48_000.0
    );

    // PillDock
    let screen = Rect::new(0.0, 0.0, 1600.0, 900.0);
    assert_eq!(PillDock::nearest((800.0, 850.0), screen), PillDock::Top);
    assert_eq!(PillDock::nearest((800.0, 50.0), screen), PillDock::Bottom);
    assert_eq!(PillDock::nearest((100.0, 450.0), screen), PillDock::Left);
    assert_eq!(PillDock::nearest((1500.0, 450.0), screen), PillDock::Right);
    assert_eq!(PillDock::nearest((400.0, 450.0), screen), PillDock::Left);
    assert_eq!(PillDock::nearest((1200.0, 450.0), screen), PillDock::Right);
    for edge in PillDock::ALL {
        assert!(screen.contains_rect(edge.frame(screen)));
    }
}

// ============================================================================
// 2. HomeTests (HomeLogic, NotesOutline, SpeakerNaming, CallCaptions, Vocabulary)
// ============================================================================

#[test]
fn home_logic_notes_outline_captions_and_vocabulary() {
    assert_eq!(HomeLogic::greeting_for_hour(8), "Good morning");
    assert_eq!(HomeLogic::greeting_for_hour(14), "Good afternoon");
    assert_eq!(HomeLogic::greeting_for_hour(21), "Good evening");
    assert_eq!(HomeLogic::greeting_for_hour(2), "Good evening");

    let notes =
        "# Release\n## Summary\nThe team agreed to ship Friday. QA is green.\n## Decisions\n- Ship";
    assert_eq!(
        HomeLogic::summary_line(Some(notes)).as_deref(),
        Some("The team agreed to ship Friday.")
    );
    assert_eq!(
        HomeLogic::summary_line(Some("# Title\nJust one line without a period")).as_deref(),
        Some("Just one line without a period")
    );
    assert_eq!(
        HomeLogic::summary_line(Some("Version 2.4 ships now! Great.")).as_deref(),
        Some("Version 2.4 ships now!")
    );
    assert_eq!(HomeLogic::summary_line(None), None);
    assert_eq!(HomeLogic::summary_line(Some("# Only a title")), None);

    let mut older = Meeting::new("Older", "", CfDate::from_cf_secs(0.0));
    older.summary = Some("## Action items\n- [ ] Priya: Old task\n- [ ] Me: My old task".into());
    let mut newer = Meeting::new("Newer", "", CfDate::from_cf_secs(1000.0));
    newer.summary = Some(
        "## Action items\n- [ ] Jonas: New task\n- [x] Me: Done task\n- [ ] Unassigned: Loose end"
            .into(),
    );
    let open = HomeLogic::open_action_items(&[older, newer], 10);
    assert_eq!(
        open.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(),
        vec!["My old task", "New task", "Loose end", "Old task"]
    );

    let md = "## Summary\nWe met.\n## Key points\n- **Repo:**\n  - Moved over.\n- Plain\n## Action items\n- [ ] Me: Ship it\n- [x] Done thing\n## Besprechung";
    let sections = NotesOutline::sections(md);
    assert_eq!(
        sections.iter().map(|s| s.kind).collect::<Vec<_>>(),
        vec![
            NotesSectionKind::Summary,
            NotesSectionKind::KeyPoints,
            NotesSectionKind::Actions
        ]
    );
    assert_eq!(
        sections[1]
            .entries
            .iter()
            .map(|e| e.item.clone())
            .collect::<Vec<_>>(),
        vec![
            NotesItem::Topic("Repo".into(), 0),
            NotesItem::Bullet("Moved over.".into(), 1),
            NotesItem::Bullet("Plain".into(), 0),
        ]
    );
    assert_eq!(sections[2].tasks(), (1, 2));

    let untitled = NotesOutline::sections("Intro\n- [ ] Call Bob");
    assert_eq!(untitled.len(), 1);
    assert_eq!(untitled[0].kind, NotesSectionKind::Actions);

    // Speaker naming
    let mut sm = Meeting::new("Sync", "Zoom", CfDate::from_cf_secs(0.0));
    sm.lines = vec![
        Line::new(Speaker::Others, 0.0, "a", None),
        Line::new(Speaker::Others, 1.0, "b", None),
        Line::new(Speaker::Me, 2.0, "c", None),
        Line::new(Speaker::Others, 3.0, "d", None),
        Line::new(Speaker::Others, 4.0, "e", Some("Basia".into())),
    ];
    assert_eq!(sm.turn(1), 0..2);
    sm.set_speaker("Johnny", 1);
    assert_eq!(
        sm.lines
            .iter()
            .map(|l| l.name.as_deref())
            .collect::<Vec<_>>(),
        vec![Some("Johnny"), Some("Johnny"), None, None, Some("Basia")]
    );
    sm.name_unknown_speakers("Dana");
    assert_eq!(sm.lines[3].name.as_deref(), Some("Dana"));

    // CallCaptions (Chrome nested AND commit #27 Safari flat siblings!)
    let txt = |s: &str| AXNode {
        role: "AXStaticText".into(),
        text: s.into(),
        children: Vec::new(),
    };
    let grp = |s: &str| AXNode {
        role: "AXGroup".into(),
        text: String::new(),
        children: vec![txt(s)],
    };
    let safari_region = AXNode {
        role: "AXGroup".into(),
        text: String::new(),
        children: vec![
            grp("Haider Albassam"),
            grp("nice to chat with you"),
            grp("You"),
            grp("fake it till you make it"),
            grp("Haider Albassam"),
        ],
    };
    assert_eq!(
        CallCaptions::blocks(&safari_region),
        Some(vec![
            CaptionBlock {
                name: "Haider Albassam".into(),
                text: "nice to chat with you".into()
            },
            CaptionBlock {
                name: "You".into(),
                text: "fake it till you make it".into()
            },
        ])
    );

    let mut tracker = CaptionTracker::default();
    let matt = CaptionBlock {
        name: "Matt".into(),
        text: "hello".into(),
    };
    assert_eq!(tracker.talking(std::slice::from_ref(&matt)), vec!["Matt"]);
    assert!(tracker.talking(std::slice::from_ref(&matt)).is_empty());
    let you = CaptionBlock {
        name: "You".into(),
        text: "hi".into(),
    };
    assert!(tracker.talking(&[matt.clone(), you.clone()]).is_empty());
    let basia = CaptionBlock {
        name: "Basia".into(),
        text: "so".into(),
    };
    assert_eq!(
        tracker.talking(&[matt, you.clone(), basia.clone()]),
        vec!["Basia"]
    );
    assert!(tracker
        .talking(&[
            CaptionBlock {
                name: "Matt".into(),
                text: "hello!".into()
            },
            you,
            basia
        ])
        .is_empty());

    assert!(CallCaptions::is_captions_toggle(
        &AXNode {
            role: "AXCheckBox".into(),
            ..Default::default()
        },
        "Turn on captions"
    ));
    let icon_node = AXNode {
        role: "AXCheckBox".into(),
        text: String::new(),
        children: vec![txt("closed_caption_off")],
    };
    assert!(CallCaptions::is_captions_toggle(
        &icon_node,
        "Untertitel aktivieren"
    ));

    // Vocabulary
    let vocab = Vocabulary::parse("React\nBasha -> Basia\nlift → Lyft\n -> Nothing\nBasia");
    assert_eq!(vocab.terms, vec!["React", "Basia", "Lyft"]);
    assert_eq!(
        vocab.corrections,
        vec![
            VocabCorrection {
                heard: "Basha".into(),
                meant: "Basia".into()
            },
            VocabCorrection {
                heard: "lift".into(),
                meant: "Lyft".into()
            },
        ]
    );
    assert_eq!(
        vocab.apply("Talk to basha about Basha's plan"),
        "Talk to Basia about Basia's plan"
    );
    assert_eq!(
        vocab.apply("Bashamel and uplift stay"),
        "Bashamel and uplift stay"
    );
    assert_eq!(
        vocab.prompt_line().as_deref(),
        Some("Vocabulary: React, Basia, Lyft (often misheard: \"Basha\" → Basia, \"lift\" → Lyft)")
    );
}

// ============================================================================
// 3. SidebarTests & ScreensTests (MeetingQuery, ActionItemQuery, DictionaryText, Suggestions)
// ============================================================================

#[test]
fn meeting_query_action_item_query_and_dictionary() {
    let mk = |title: &str,
              starred: bool,
              folder: Option<&str>,
              notes: Option<&str>,
              ended: bool,
              err: Option<&str>,
              text: &str| {
        let mut m = Meeting::new(title, "Zoom", CfDate::from_unix_secs(1_800_000_000.0));
        m.starred = Some(starred);
        m.folder = folder.map(ToString::to_string);
        m.summary = notes.map(ToString::to_string);
        m.summary_error = err.map(ToString::to_string);
        m.ended_at = ended.then(|| m.started_at.add_secs(600.0));
        if !text.is_empty() {
            m.lines = vec![Line::new(Speaker::Others, 0.0, text, None)];
        }
        m
    };

    let all = vec![
        mk("Starred one", true, None, Some("# T"), true, None, ""),
        mk(
            "In product",
            false,
            Some("Product"),
            Some("# T"),
            true,
            None,
            "",
        ),
        mk("No notes", false, None, None, true, None, ""),
        mk(
            "Failed",
            false,
            None,
            Some("# T"),
            true,
            Some("Claude: timed out"),
            "",
        ),
        mk("Live", false, None, None, false, None, ""),
    ];
    assert_eq!(
        MeetingQuery::apply(&all, &MeetingFilter::Starred, "")
            .iter()
            .map(|m| m.title.as_str())
            .collect::<Vec<_>>(),
        vec!["Starred one"]
    );
    assert_eq!(
        MeetingQuery::apply(&all, &MeetingFilter::NeedsNotes, "")
            .iter()
            .map(|m| m.title.as_str())
            .collect::<Vec<_>>(),
        vec!["No notes", "Failed"]
    );
    assert_eq!(MeetingQuery::breadcrumb(&all[1]), "Meetings › Product");
    assert_eq!(MeetingQuery::breadcrumb(&all[0]), "Meetings");
    let export = MeetingQuery::export_file_name(&mk(
        "Q3: plan/review",
        false,
        None,
        Some("# T"),
        true,
        None,
        "",
    ));
    assert!(export.ends_with(" Q3- plan-review.md"));
    assert_eq!(MeetingQuery::flag(&all[0]), None);
    assert_eq!(MeetingQuery::flag(&all[2]), Some("needs notes"));
    assert_eq!(
        MeetingQuery::flag(&mk(
            "x",
            false,
            None,
            None,
            true,
            Some("Recording was interrupted."),
            ""
        )),
        Some("interrupted")
    );

    // ActionItemQuery
    let mut m1 = Meeting::new("Older", "Zoom", CfDate::from_unix_secs(86_400.0));
    m1.ended_at = Some(m1.started_at.add_secs(600.0));
    m1.summary =
        Some("# Older\n## Action items\n- [ ] Priya: Book room\n- [x] Me: Send recap".into());
    let mut m2 = Meeting::new("Newer", "Zoom", CfDate::from_unix_secs(172_800.0));
    m2.ended_at = Some(m2.started_at.add_secs(600.0));
    m2.summary = Some(
        "# Newer\n## Action items\n- [ ] Me: Update changelog\n- [ ] Ship it\n- [ ] Jonas: Fix test"
            .into(),
    );
    let meetings = vec![m1, m2];
    assert_eq!(
        ActionItemQuery::items(&meetings, ActionItemFilter::Mine)
            .iter()
            .map(|i| i.text.as_str())
            .collect::<Vec<_>>(),
        vec!["Update changelog"]
    );
    let everyone = ActionItemQuery::items(&meetings, ActionItemFilter::Everyone);
    assert_eq!(everyone.len(), 4);
    let by_meeting = ActionItemQuery::groups(&everyone, ActionItemGrouping::Meeting, &meetings);
    assert_eq!(
        by_meeting
            .iter()
            .map(|g| g.title.as_str())
            .collect::<Vec<_>>(),
        vec!["Newer", "Older"]
    );
    let by_owner = ActionItemQuery::groups(&everyone, ActionItemGrouping::Owner, &meetings);
    assert_eq!(
        by_owner
            .iter()
            .map(|g| g.title.as_str())
            .collect::<Vec<_>>(),
        vec!["Me", "Jonas", "Priya", "Unassigned"]
    );

    // DictionaryText & Suggestions
    assert_eq!(
        DictionaryText::terms("Grafana\n  Lyft \n\n"),
        vec!["Grafana", "Lyft"]
    );
    assert_eq!(DictionaryText::adding("Lyft", "Grafana"), "Grafana\nLyft");
    assert_eq!(DictionaryText::adding("grafana", "Grafana"), "Grafana");
    assert_eq!(
        DictionaryText::removing("Lyft", "Grafana\nLyft\nKubernetes"),
        "Grafana\nKubernetes"
    );

    let mut sugg = DictionarySuggestionsState::default();
    let now = CfDate::from_cf_secs(1000.0);
    sugg.record(&["Lyft".into()], &[], now);
    assert!(sugg.ready().is_empty());
    sugg.record(
        &["lyft".into(), "Grafana".into()],
        &["grafana".into()],
        now.add_secs(10.0),
    );
    assert_eq!(
        sugg.ready()
            .iter()
            .map(|s| s.word.as_str())
            .collect::<Vec<_>>(),
        vec!["Lyft"]
    );
    sugg.dismiss("Lyft");
    sugg.record(&["Lyft".into(), "Lyft".into()], &[], now.add_secs(20.0));
    assert!(sugg.ready().is_empty());

    // UsageStats
    let history = vec![
        HistoryEntry::new(
            now,
            "Slack",
            "a b c",
            Some("One two three four".into()),
            None,
        ),
        HistoryEntry::new(now, "Mail", "x y", None, Some("failed".into())),
        HistoryEntry::new(
            now.add_secs(-86_400.0 * 2.0),
            "Notes",
            "old",
            Some("old words here".into()),
            None,
        ),
    ];
    let mut with_notes = Meeting::new("A", "Zoom", now);
    with_notes.ended_at = Some(now.add_secs(600.0));
    with_notes.lines = vec![Line::new(Speaker::Me, 0.0, "hi", None)];
    with_notes.summary = Some("# A\n- [ ] Me: one\n- [ ] Jonas: two\n- [x] Me: done".into());
    let mut needs_notes = Meeting::new("B", "Zoom", now);
    needs_notes.ended_at = Some(now.add_secs(600.0));
    needs_notes.lines = vec![Line::new(Speaker::Me, 0.0, "hi", None)];
    needs_notes.summary_error = Some("failed".into());
    let stats = UsageStats::compute(&history, &[with_notes, needs_notes], now);
    assert_eq!(stats.words_dictated_today, 4);
    assert_eq!(stats.meetings_today, 2);
    assert_eq!(stats.meeting_minutes_today, 20);
    assert_eq!(stats.meetings_needing_notes, 1);
    assert_eq!(stats.open_action_items, 2);
    assert_eq!(stats.my_open_action_items, 1);
}

// ============================================================================
// 4. CorrectionTests
// ============================================================================

#[test]
fn correction_tracker_extraction_and_region() {
    let fixes = |pasted: &str, current: &str, starts: bool| {
        CorrectionTracker::corrections(pasted, current, starts)
    };
    assert_eq!(
        fixes("I take a lift every day.", "I take a Lyft every day.", true),
        vec!["Lyft"]
    );
    assert!(fixes("sounds good to me.", "Sounds good to me.", true).is_empty());
    assert!(fixes("great. see you then", "great. See you then", true).is_empty());
    assert!(fixes("Let's ship on Friday.", "Let's ship on Friday.", true).is_empty());
    assert!(fixes(
        "please send the report over by tomorrow morning",
        "Actually Kubernetes migration notes are attached here instead",
        true
    )
    .is_empty());
    assert_eq!(
        fixes(
            "we deploy with get hub actions",
            "we deploy with GitHub actions and then we monitor in Datadog",
            true
        ),
        vec!["GitHub"]
    );
    assert_eq!(
        fixes(
            "ask pria about it",
            "ask Priya about it. Also loop in Jonas.",
            true
        ),
        vec!["Priya"]
    );
    assert!(fixes("ask priya about it", "ask Priya about it", true).is_empty());
    assert_eq!(
        fixes("it runs on ios and mac", "it runs on iOS and mac", true),
        vec!["iOS"]
    );
    assert_eq!(
        fixes("check the s3 bucket", "check the S3 bucket", true),
        vec!["S3"]
    );
    assert!(fixes(
        "their going to the store",
        "they're going to the store",
        true
    )
    .is_empty());
    assert!(fixes("talk to the vendor today", "talk to the Acme today", true).is_empty());
    assert_eq!(fixes("lift", "Lyft", false), vec!["Lyft"]);
    assert_eq!(
        fixes(
            "lift is great and lift is fast",
            "Lyft is great and Lyft is fast",
            true
        ),
        vec!["Lyft"]
    );
    assert!(fixes("ok so lets go", "Ok, so let's go!", true).is_empty());

    // Region & anchor
    let before = "Thanks for the demo, ";
    let pasted = "I'll share it with pria and the get hub team.";
    let field = format!("{before}I'll share it with Priya and the GitHub team. More later.");
    let region = CorrectionTracker::region(
        &field,
        &CorrectionTracker::anchor(before),
        CorrectionTracker::tokens(pasted).len(),
    )
    .unwrap();
    let found =
        CorrectionTracker::corrections(pasted, &region, CorrectionTracker::ends_sentence(before));
    assert_eq!(found, vec!["Priya", "GitHub"]);
    assert_eq!(CorrectionTracker::levenshtein("kitten", "sitting"), 3);
}

#[test]
fn speech_buffer_accumulates_across_utterance_resets_and_empty_updates() {
    use crate::macos_speech::merge_recognition_partial;
    let mut committed = String::new();
    let mut current = String::new();

    // Progressive extension of first sentence
    assert_eq!(
        merge_recognition_partial(&mut committed, &mut current, "Let's ship"),
        "Let's ship"
    );
    assert_eq!(
        merge_recognition_partial(
            &mut committed,
            &mut current,
            "Let's ship the Kestrel build on Friday morning."
        ),
        "Let's ship the Kestrel build on Friday morning."
    );
    // Transient empty update during pause must not blank the buffer
    assert_eq!(
        merge_recognition_partial(&mut committed, &mut current, ""),
        "Let's ship the Kestrel build on Friday morning."
    );
    // Apple recognizer resets internal buffer on next utterance -> prior sentence commits!
    assert_eq!(
        merge_recognition_partial(&mut committed, &mut current, "Also"),
        "Let's ship the Kestrel build on Friday morning. Also"
    );
    assert_eq!(
        merge_recognition_partial(
            &mut committed,
            &mut current,
            "Also ping support before noon."
        ),
        "Let's ship the Kestrel build on Friday morning. Also ping support before noon."
    );
    // Second reset keeps both prior sentences
    assert_eq!(
        merge_recognition_partial(&mut committed, &mut current, "Thanks."),
        "Let's ship the Kestrel build on Friday morning. Also ping support before noon. Thanks."
    );
}

#[test]
fn hud_animation_curves_match_splash_presence_bars_and_pulse() {
    use crate::hud_anim::{
        pulse_dot_opacity, smooth_bars, smooth_height, smooth_progress, smooth_width, PillPresence,
        SplashFrame,
    };

    // SplashPill 5-track keyframes
    let f0 = SplashFrame::evaluate(0.0);
    assert!((f0.size - 0.3).abs() < 0.01);
    assert_eq!(f0.stretch, 0.0);
    assert_eq!(f0.label, 0.0);
    assert_eq!(f0.opacity, 0.0);

    // Mid-stretch spring overshoots slightly and holds full at 1.0s
    let f_mid = SplashFrame::evaluate(1.0);
    assert!((f_mid.size - 1.0).abs() < 0.01);
    assert!((f_mid.stretch - 1.0).abs() < 0.01);
    assert!((f_mid.label - 1.0).abs() < 0.01);
    assert!((f_mid.opacity - 1.0).abs() < 0.01);
    assert!(f_mid.glow > 0.3 && f_mid.glow < 1.0);

    // Double-peak glow rises back to 1.0 at t=1.53s, then fades to 0 by t=2.4s
    let f_peak2 = SplashFrame::evaluate(1.53);
    assert!((f_peak2.glow - 1.0).abs() < 0.02);
    let f_end = SplashFrame::evaluate(2.4);
    assert!((f_end.size - 0.2).abs() < 0.01);
    assert_eq!(f_end.opacity, 0.0);

    // Dictation pill spring pop-in & smooth fade exit
    let p_in0 = PillPresence::entering(0.0);
    assert!(p_in0.scale < 0.9 && p_in0.offset_y > 5.0 && p_in0.opacity == 0.0);
    let p_in1 = PillPresence::entering(PillPresence::ENTER_SECS);
    assert!(
        (p_in1.scale - 1.0).abs() < 0.01 && p_in1.offset_y.abs() < 0.01 && p_in1.opacity == 1.0
    );
    let p_out = PillPresence::exiting(PillPresence::EXIT_SECS);
    assert!(p_out.finished_exit && p_out.opacity == 0.0);

    // 80ms smooth bars & width lerp
    let mut bars = [0.0; 5];
    let target = [0.4, 0.7, 1.0, 0.65, 0.35];
    for _ in 0..8 {
        smooth_bars(&mut bars, &target, 1.0 / 60.0);
    }
    assert!(bars[2] > 0.9 && bars[2] <= 1.0);
    let w = smooth_width(140.0, 320.0, 1.0 / 60.0);
    assert!(w > 140.0 && w < 320.0);

    // Sliding dictation drawer height & expansion progress converge smoothly
    let mut h = 44.0;
    let mut exp = 0.0;
    for _ in 0..30 {
        h = smooth_height(h, 160.0, 1.0 / 60.0);
        exp = smooth_progress(exp, 1.0, 1.0 / 60.0);
    }
    assert!(h > 158.0 && h <= 160.0);
    assert!(exp > 0.99 && exp <= 1.0);
    assert_eq!(smooth_height(159.8, 160.0, 1.0 / 60.0), 160.0);
    assert_eq!(smooth_progress(0.997, 1.0, 1.0 / 60.0), 1.0);

    // Cosine pulse dot starts at 1.0, hits 0.45 at 0.9s, returns to 1.0 at 1.8s
    assert!((pulse_dot_opacity(0.0) - 1.0).abs() < 0.001);
    assert!((pulse_dot_opacity(0.9) - 0.45).abs() < 0.001);
    assert!((pulse_dot_opacity(1.8) - 1.0).abs() < 0.001);
}

#[test]
fn apply_summary_result_preserves_manual_title_and_handles_errors() {
    let now = CfDate::from_unix_secs(1_770_000_000.0);
    let mut m = Meeting::new("Zoom call", "Zoom", now);
    m.ended_at = Some(now.add_secs(120.0));
    m.summary_error = Some("Recording was interrupted.".into());

    // Unrenamed meeting adopts Claude's generated heading title and clears summary_error.
    EarshotStore::apply_summary_result(
        &mut m,
        "Zoom call",
        Ok("# Q3 Launch Plan\n\n## Summary\nAligned on launch dates.\n\n## Action items\n- [ ] Maya: Ship notes".into()),
    );
    assert_eq!(m.title, "Q3 Launch Plan");
    assert!(m.summary_error.is_none());
    assert!(m
        .summary
        .as_deref()
        .unwrap_or("")
        .contains("Aligned on launch dates."));
    assert!(m
        .participants
        .as_ref()
        .is_some_and(|p| p.contains(&"Maya".to_string())));

    // Manually renamed meeting keeps the user's title when notes finish asynchronously.
    m.title = "Custom User Title".into();
    EarshotStore::apply_summary_result(
        &mut m,
        "Q3 Launch Plan",
        Ok("# Another Title\n\n## Summary\nUpdated.".into()),
    );
    assert_eq!(m.title, "Custom User Title");

    // Errors surface without clobbering existing title.
    EarshotStore::apply_summary_result(&mut m, "Custom User Title", Err("Claude timed out".into()));
    assert_eq!(m.summary_error.as_deref(), Some("Claude timed out"));
}

#[cfg(unix)]
#[test]
fn run_subprocess_handles_large_stdin_without_pipe_deadlock() {
    let payload = vec![b'a'; 256 * 1024]; // 256 KB > 64 KB macOS pipe buffer
    let out = crate::agents_cli::run_subprocess(
        std::path::Path::new("/bin/cat"),
        &[],
        None,
        Some(&crate::agents_cli::safe_temp_dir()),
        &payload,
        10,
    )
    .expect("cat should complete without deadlocking on 256KB pipe");
    assert_eq!(out.status, 0);
    assert_eq!(out.stdout.len(), payload.len());
    assert!(crate::agents_cli::safe_temp_dir().is_dir());
}

#[test]
fn summary_settings_preserve_existing_preferences_and_round_trip() {
    let root = temp_dir("summary-settings");
    let settings = root.join("settings.json");
    std::fs::write(&settings, r#"{"play_sounds":false}"#).unwrap();
    let mut store = EarshotStore::new_in_memory();
    store.root_dir = Some(root.clone());
    store.settings = serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
    assert_eq!(store.settings.summary_cli, "claude");
    assert!(store.settings.summary_prompt.is_empty());

    let save = |store: &mut EarshotStore, payload: &str| {
        store
            .dispatch_action("set_setting", "summary", payload, "", 0.0)
            .ok
    };
    let form = serde_json::json!({
        "cli": "/opt/My Tools/summarize",
        "model": "example:v2",
        "args": "generate\n--model\n{model}",
        "prompt": "Start with decisions.\nThen list \"risks\"."
    });
    assert!(save(&mut store, &form.to_string()));
    assert!(!save(&mut store, r#"{"cli":" "}"#));
    assert_eq!(store.settings.summary_cli, "/opt/My Tools/summarize");

    let mut restored = EarshotStore::new_in_memory();
    restored.settings = serde_json::from_slice(&std::fs::read(settings).unwrap()).unwrap();
    let snap = build_snapshot(&restored, 0.0);
    assert!(!snap.play_sounds);
    assert_eq!(snap.summary_cli, form["cli"]);
    assert_eq!(snap.summary_args, form["args"]);
    assert_eq!(snap.summary_model, form["model"]);
    assert_eq!(snap.summary_prompt, form["prompt"]);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn recording_finalizes_each_speaker_once_and_preserves_the_other_partial() {
    let mut store = EarshotStore::new_in_memory();
    let now = CfDate::now();
    store.op_record_start("call", now);
    store.op_transcript_chunk("me", "My first", "partial");
    store.op_transcript_chunk("others", "Their response", "partial");
    store.op_transcript_chunk("me", "My first turn", "final");
    assert!(store
        .recorder
        .current
        .as_ref()
        .unwrap()
        .lines
        .iter()
        .any(|line| line.text == "Their response"));
    store.op_transcript_chunk("others", "Their response", "final");
    store.op_transcript_chunk("me", "My last turn", "partial");
    store.op_record_stop(now.add_secs(100.0));
    let lines = &store.meetings[0].lines;
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0].text, "My first turn");
    assert_eq!(lines[1].speaker, Speaker::Others);
    assert_eq!(lines[2].text, "My last turn");
}

#[test]
fn safari_meeting_routes_both_speakers_and_never_falls_back_to_global_audio() {
    use crate::macos_speech::{call_processes, recording_sources, Source};
    let sources: Vec<_> = recording_sources(Some("usb".into()), Some("safari".into())).collect();
    assert_eq!(
        sources,
        [
            Source::Microphone {
                uid: Some("usb".into()),
                echo_cancellation: true
            },
            Source::Computer("safari".into())
        ]
    );
    assert_eq!(sources[0].speaker(), "me");
    assert_eq!(sources[1].speaker(), "others");
    assert_eq!(
        recording_sources(None, None).collect::<Vec<_>>(),
        [Source::Microphone {
            uid: None,
            echo_cancellation: false
        }]
    );
    let browser = AudioProcess {
        object_id: 84,
        pid: 100,
        bundle_id: "com.apple.WebKit.GPU".into(),
        is_running_input: true,
        is_running_output: true,
    };
    let music = AudioProcess {
        object_id: 85,
        bundle_id: "com.apple.Music".into(),
        ..browser.clone()
    };
    assert!(call_processes("safari", std::slice::from_ref(&music)).is_err());
    assert_eq!(call_processes("safari", &[browser, music]).unwrap(), [84]);
    assert!(call_processes("", &[]).unwrap().is_empty());
}

#[test]
fn speaker_bleed_keeps_the_replies_between_remote_phrases() {
    let mut store = EarshotStore::new_in_memory();
    let now = CfDate::now();
    store.op_record_start("call", now);
    store.op_transcript_chunk(
        "me",
        "Where would you like to go? Go to Baltimore. What will you pack? A notebook.",
        "partial",
    );
    store.op_transcript_chunk(
        "others",
        "Where would you like to go? What will you pack?",
        "partial",
    );
    let id = store
        .recorder
        .current
        .as_ref()
        .unwrap()
        .id
        .as_upper_string();
    let live = build_meeting_detail(&store, &id, 0.0);
    assert_eq!(
        live.transcript_lines[0].text,
        "Go to Baltimore. A notebook."
    );
    store.op_record_stop(now.add_secs(80.0));
    let lines = &store.meetings[0].lines;
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].speaker, Speaker::Me);
    assert_eq!(lines[0].text, "Go to Baltimore. A notebook.");
    assert_eq!(lines[1].speaker, Speaker::Others);
    assert_eq!(
        lines[1].text,
        "Where would you like to go? What will you pack?"
    );
}

#[test]
fn alternating_recording_keeps_the_last_answer_and_orders_by_speech_time() {
    let mut store = EarshotStore::new_in_memory();
    let start = CfDate::now();
    store.op_record_start("call", start);
    store.op_transcript_chunk("others", "Where should we go?", "partial");
    store.op_transcript_chunk("me", "Baltimore", "partial");
    store.op_transcript_chunk(
        "others",
        "Where should we go? What should we pack?",
        "partial",
    );
    store.op_transcript_chunk("me", "Baltimore. Pizza, definitely pizza.", "partial");
    store.op_record_stop(start.add_secs(75.0));
    let lines = &store.meetings[0].lines;
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0].speaker, Speaker::Others);
    assert_eq!(lines[1].text, "Baltimore.");
    assert_eq!(lines[2].text, "What should we pack?");
    assert_eq!(lines[3].text, "Pizza, definitely pizza.");
    assert!(lines[0].start < 1.0);
}

#[test]
fn timed_utterances_survive_a_repeated_final_and_delayed_echo() {
    let mut store = EarshotStore::new_in_memory();
    let start = CfDate::now();
    store.op_record_start("call", start);
    let phrase = |t: f64, text: &str| {
        text.split_whitespace()
            .enumerate()
            .map(|(i, word)| {
                let at = start.cf_secs() + t + i as f64 * 0.2;
                TranscriptSegment::new(at, at + 0.18, word)
            })
            .collect()
    };
    store.apply_timed_words("others", phrase(0.3, "What time works for you?"));
    store.apply_timed_words("me", phrase(0.4, "What time works for you?"));
    store.apply_timed_words("me", phrase(3.0, "What time works for you? I prefer noon."));
    store.apply_timed_words("others", phrase(7.0, "How about the train?"));
    store.apply_timed_words("others", phrase(7.0, "How about the train?"));
    store.recorder.state = crate::store::RecorderState::Summarizing;
    store.recorder.finishing = true;
    store.apply_timed_words("me", phrase(11.0, "Yes. Meet me at the station."));
    store.finish_recording(start.add_secs(15.0));
    let lines = &store.meetings[0].lines;
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[1].text, "What time works for you? I prefer noon.");
    assert_eq!(lines[3].text, "Yes. Meet me at the station.");
    assert_eq!(lines[3].start, 11.0);
}

#[test]
fn trailing_silence_in_word_duration_cannot_swallow_an_intervening_reply() {
    let mut transcript = crate::conversation::Conversation::default();
    transcript.finalize(
        Speaker::Others,
        vec![TranscriptSegment::new(0.4, 5.4, "Where?")],
    );
    transcript.finalize(
        Speaker::Me,
        vec![TranscriptSegment::new(1.5, 3.1, "Baltimore.")],
    );
    transcript.finalize(
        Speaker::Others,
        vec![TranscriptSegment::new(5.4, 6.7, "When?")],
    );
    let lines = transcript.lines(&Vocabulary::default(), None);
    assert_eq!(
        lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>(),
        ["Where?", "Baltimore.", "When?"]
    );
}
