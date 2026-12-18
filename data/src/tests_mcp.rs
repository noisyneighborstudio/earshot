use crate::tests::*;

// ============================================================================
// 5. VoiceCommandsTests
// ============================================================================

#[test]
fn voice_commands_phrase_matcher_router_and_learning() {
    assert_eq!(
        Phrase::normalize("  Save this, please! "),
        "save this please"
    );
    assert_eq!(
        Phrase::normalize("Café — Export as PDF…"),
        "cafe export as pdf"
    );

    let p = Phrase::parse("search {site} for {query}");
    let matched = p
        .match_normalized("search hacker news for rust async")
        .unwrap();
    assert_eq!(matched.get("site").map(String::as_str), Some("hacker news"));
    assert_eq!(matched.get("query").map(String::as_str), Some("rust async"));
    assert!(p.match_normalized("search for rust").is_none());
    assert!(Phrase::parse("standup")
        .match_normalized("standup now")
        .is_none());
    assert_eq!(
        Phrase::parse("search hacker news for {query}").sample(),
        "search hacker news for x"
    );

    let mut fill_vals = HashMap::new();
    fill_vals.insert("query".into(), "rust & go".into());
    fill_vals.insert("url".into(), "https://a.b/?c=d".into());
    assert_eq!(
        Phrase::fill("https://x.test/?q={query}&u={url}", &fill_vals),
        "https://x.test/?q=rust%20%26%20go&u=https://a.b/%3Fc%3Dd"
    );
    assert_eq!(Phrase::placeholders("{a}/b/{c_d}"), vec!["a", "c_d"]);

    // VoiceAction single-key step & validation
    let original: VoiceAction = serde_json::from_str(
        r#"{"name":"Mix","say":["go"],"when":{"app":"com.apple.Safari"},
            "steps":[{"open_app":"Notes"},{"open_url":"https://x.test"},{"keystroke":"cmd+d"},{"menu":["File","Save"]},{"shortcut":"S"}]}"#,
    )
    .unwrap();
    assert_eq!(original.steps.len(), 5);
    let reencoded = ActionLibrary::encode_pretty(&original).unwrap();
    assert!(!reencoded.contains("learned"));
    assert_eq!(
        serde_json::from_str::<VoiceAction>(&reencoded).unwrap(),
        original
    );
    assert!(serde_json::from_str::<VoiceAction>(
        r#"{"name":"x","say":["x"],"steps":[{"open_app":"A","keystroke":"a"}]}"#
    )
    .is_err());

    let bad_ks: VoiceAction =
        serde_json::from_str(r#"{"name":"x","say":["x"],"steps":[{"keystroke":"hyper+q"}]}"#)
            .unwrap();
    assert_eq!(
        bad_ks.problems(),
        vec![r#"Keystroke "hyper+q" isn't recognized."#]
    );
    assert_eq!(Keystroke::parse("cmd+shift+D"), Keystroke::parse("⌘+⇧+d"));
    assert!(Keystroke::parse("cmd+shift+d")
        .unwrap()
        .modifiers
        .contains(&KeyModifier::Command));
    assert_eq!(Keystroke::parse("enter").unwrap().key, "return");
    assert_eq!(
        Keystroke::parse("ctrl+opt+shift+cmd+return")
            .unwrap()
            .symbols(),
        "⌃⌥⇧⌘↩"
    );
    assert!(Keystroke::parse("cmd+").is_none());
    assert!(Keystroke::parse("cmd+ab").is_none());

    let hn: VoiceAction = serde_json::from_str(
        r#"{"name":"Readwise","say":["save this"],"when":{"app":"com.apple.Safari","url":"*://news.ycombinator.com/*"},"steps":[{"open_url":"https://readwise.io/save?url={url}"}]}"#,
    )
    .unwrap();
    assert_eq!(hn.specificity(), 2);
    assert!(hn.applies(
        "com.apple.Safari",
        Some("https://news.ycombinator.com/item?id=1")
    ));
    assert!(!hn.applies("com.apple.Safari", Some("https://example.com/")));
    assert!(!hn.applies("com.apple.Safari", None));
    assert!(!hn.applies("com.google.Chrome", Some("https://news.ycombinator.com/")));

    // CommandMatcher priority: scoped -> menu -> global -> built-in
    let global: VoiceAction = serde_json::from_str(
        r#"{"name":"Global","say":["save this"],"steps":[{"keystroke":"cmd+s"}]}"#,
    )
    .unwrap();
    let safari_act: VoiceAction = serde_json::from_str(
        r#"{"name":"Bookmark","say":["save this"],"when":{"app":"com.apple.Safari"},"steps":[{"keystroke":"cmd+d"}]}"#,
    )
    .unwrap();
    let safari_menu = vec![
        MenuItem::new(vec!["File".into(), "Save As…".into()], true),
        MenuItem::new(vec!["Bookmarks".into(), "Add Bookmark…".into()], true),
        MenuItem::new(vec!["File".into(), "Print…".into()], false),
    ];
    let mut apps = HashMap::new();
    apps.insert("safari".into(), PathBuf::from("/Applications/Safari.app"));

    let matcher_hn = CommandMatcher {
        actions: vec![global.clone(), safari_act.clone(), hn.clone()],
        menu: safari_menu.clone(),
        apps: apps.clone(),
        bundle_id: "com.apple.Safari".into(),
        url: Some("https://news.ycombinator.com/".into()),
    };
    assert_eq!(
        matcher_hn.match_utterance("save this"),
        Some(CommandMatch::Action(hn, HashMap::new()))
    );

    let pages_save = MenuItem::new(vec!["File".into(), "Save".into()], true);
    let matcher_pages = CommandMatcher {
        actions: vec![global.clone(), safari_act],
        menu: vec![pages_save.clone()],
        apps: apps.clone(),
        bundle_id: "com.apple.iWork.Pages".into(),
        url: None,
    };
    assert_eq!(
        matcher_pages.match_utterance("save this"),
        Some(CommandMatch::Menu(pages_save))
    );

    let matcher_builtin = CommandMatcher {
        actions: Vec::new(),
        menu: safari_menu.clone(),
        apps,
        bundle_id: "com.apple.Safari".into(),
        url: None,
    };
    assert_eq!(
        matcher_builtin.match_utterance("add bookmark this"),
        Some(CommandMatch::Menu(safari_menu[1].clone()))
    );
    assert_eq!(matcher_builtin.match_utterance("print"), None);
    assert_eq!(
        matcher_builtin.match_utterance("open Safari"),
        Some(CommandMatch::OpenApp {
            name: "safari".into(),
            path: PathBuf::from("/Applications/Safari.app")
        })
    );
    assert_eq!(
        matcher_builtin.match_utterance("go to example dot com"),
        Some(CommandMatch::OpenUrl {
            url: "https://example.com".into(),
            browser: None
        })
    );
    assert_eq!(
        matcher_builtin.match_utterance("open example.com in Safari"),
        Some(CommandMatch::OpenUrl {
            url: "https://example.com".into(),
            browser: Some(PathBuf::from("/Applications/Safari.app"))
        })
    );
    assert_eq!(
        matcher_builtin.match_utterance("open safari in the browser"),
        None
    );

    // ActionLibrary, collisions, learning & candidates
    let dir = temp_dir("actions");
    let lib = ActionLibrary::new(&dir);
    let standup: VoiceAction = serde_json::from_str(
        r#"{"name":"Stand Up!","say":["standup"],"steps":[{"open_app":"Zoom"}]}"#,
    )
    .unwrap();
    let f1 = lib.propose(&standup).unwrap();
    let f2 = lib.propose(&standup).unwrap();
    assert_eq!(f1.file_name().unwrap(), "stand-up.json");
    assert_eq!(f2.file_name().unwrap(), "stand-up-2.json");
    lib.approve(&f1).unwrap();
    assert_eq!(lib.load(false).0.len(), 1);
    assert_eq!(lib.load(true).0.len(), 1);

    // Collisions
    let existing = ActionEntry {
        file: dir.join("a.json"),
        action: serde_json::from_str(
            r#"{"name":"Search","say":["search for {query}"],"steps":[{"open_url":"https://x/{query}"}]}"#,
        )
        .unwrap(),
        modified: CfDate::from_cf_secs(0.0),
    };
    let same: VoiceAction = serde_json::from_str(
        r#"{"name":"Other","say":["search for {q}"],"steps":[{"open_url":"https://y/{q}"}]}"#,
    )
    .unwrap();
    assert_eq!(
        ActionLibrary::collisions(&same, &[existing]),
        vec![r#""search for {q}" (Search)"#]
    );

    // ClaudeRouter & Follow-up question spoken answers
    let beta = PathBuf::from("/Applications/T3 Code (Beta).app");
    let nightly = PathBuf::from("/Applications/T3 Code (Nightly).app");
    let candidates = vec![
        RouterCandidate::App {
            name: "T3 Code (Beta)".into(),
            path: beta,
        },
        RouterCandidate::App {
            name: "T3 Code (Nightly)".into(),
            path: nightly.clone(),
        },
    ];
    let choice = ClaudeRouter::decode(
        r#"{"question": "Which T3 Code?", "options": ["Open app: T3 Code (Beta)", "Open app: T3 Code (Nightly)"], "parameters": []}"#,
    )
    .unwrap();
    let q = ClaudeRouter::question(&choice, &candidates).unwrap();
    assert_eq!(
        VoiceCommandsLogic::answer_to_question("the beta one", &q),
        Some(0)
    );
    assert_eq!(
        VoiceCommandsLogic::answer_to_question("Nightly.", &q),
        Some(1)
    );
    assert_eq!(
        VoiceCommandsLogic::answer_to_question("second", &q),
        Some(1)
    );
    assert_eq!(VoiceCommandsLogic::answer_to_question("T3 code", &q), None);

    assert_eq!(
        ClaudeRouter::match_choice(
            &RouterChoice {
                command: Some("Open website".into()),
                parameters: Some(vec!["https://news.ycombinator.com".into()]),
                question: None,
                options: None,
            },
            &[RouterCandidate::Website]
        ),
        Some(CommandMatch::OpenUrl {
            url: "https://news.ycombinator.com".into(),
            browser: None
        })
    );
    assert!(ClaudeRouter::match_choice(
        &RouterChoice {
            command: Some("Open website".into()),
            parameters: Some(vec!["file:///etc/passwd".into()]),
            question: None,
            options: None,
        },
        &[RouterCandidate::Website]
    )
    .is_none());

    // LearningCandidates 30-day repeat window
    let cands = LearningCandidates::new(dir.join(".candidates.json"));
    let lesson = Lesson {
        phrase: "vertically".into(),
        target: "Split".into(),
        action: VoiceAction::new(
            "Split",
            Vec::new(),
            Vec::new(),
            Some(ActionScope::default()),
            vec![ActionStep::Menu(vec!["Shell".into(), "Split".into()])],
        ),
    };
    let start = CfDate::from_cf_secs(1_000_000.0);
    assert!(!cands.record_repeat(&lesson, start));
    assert!(cands.record_repeat(&lesson, start.add_secs(60.0)));
    assert!(!cands.record_repeat(&lesson, start.add_secs(120.0)));
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================================
// 6. NotesMCPTests (NotesLibrary, BM25 + NLEmbedding Semantic Search, AgentSetup, Stdio & Socketpair)
// ============================================================================

#[test]
fn new_mcp_library_is_empty_until_the_first_recording() {
    let root = temp_dir("new-library");
    let mut lib = NotesLibrary::new(&root);
    let args = ToolArguments::default();
    assert!(lib.list(&args).unwrap().items.is_empty());
    assert!(lib.action_items(&args).unwrap().items.is_empty());
    assert!(lib.dictations(&args).unwrap().items.is_empty());
    let query = ToolArguments {
        query: Some("Design".into()),
        ..Default::default()
    };
    assert!(lib.search(&query).unwrap().items.is_empty());
    let dir = root.join("Meetings");
    assert!(!dir.exists());
    std::fs::create_dir(&dir).unwrap();
    let meeting = Meeting::new("Design review", "Zoom", CfDate::DISTANT_PAST);
    atomic_write(
        &dir.join(format!("{}.json", meeting.id.as_upper_string())),
        &serde_json::to_vec(&meeting).unwrap(),
    )
    .unwrap();
    assert_eq!(lib.list(&args).unwrap().items.len(), 1);
    std::fs::rename(&dir, root.join("archived")).unwrap();
    assert!(lib.list(&args).unwrap().items.is_empty());
    std::fs::write(&dir, b"unexpected file").unwrap();
    assert!(lib.list(&args).is_err());
    std::fs::write(root.join("history.json"), b"bad json").unwrap();
    assert!(lib.dictations(&args).is_err());
}

#[test]
fn notes_library_search_filters_and_brief() {
    assert_eq!(
        crate::notes_index::Terms::of("Meetings with José's TEAM"),
        vec!["meeting", "with", "jose", "team"]
    );
    assert_eq!(crate::notes_index::Terms::of("class"), vec!["class"]);
    assert!(crate::notes_index::Terms::of("東京で会議").len() > 1);

    let root = temp_dir("notes");
    let meetings_dir = root.join("Meetings");
    std::fs::create_dir_all(&meetings_dir).unwrap();

    let day = |s: &str| parse_filter_date(s, "test", false).unwrap();
    let write_meeting = |m: &Meeting| {
        let p = meetings_dir.join(format!("{}.json", m.id.as_upper_string()));
        atomic_write(&p, &serde_json::to_vec(m).unwrap()).unwrap();
    };

    let mut m1 = Meeting::new("Hiring sync", "Zoom", day("2026-03-01"));
    m1.ended_at = Some(m1.started_at.add_secs(1800.0));
    m1.lines = vec![Line::new(
        Speaker::Me,
        0.0,
        "we might talk about the pricing later",
        None,
    )];
    write_meeting(&m1);

    let mut m2 = Meeting::new("Pricing review", "Zoom", day("2026-03-02"));
    m2.ended_at = Some(m2.started_at.add_secs(1800.0));
    m2.summary = Some(
        "## Summary\nNew pricing tiers launch Friday. We will raise subscription prices for the premium plan next quarter.\n- [ ] Dana: update copy"
            .into(),
    );
    m2.participants = Some(vec!["Dana".into(), "José Díaz".into()]);
    m2.starred = Some(true);
    m2.folder = Some("Design".into());
    m2.lines = vec![
        Line::new(Speaker::Me, 0.0, "hi", None),
        Line::new(Speaker::Others, 10.0, "hello", Some("Dana".into())),
        Line::new(Speaker::Me, 20.0, "the invoice is late", None),
    ];
    write_meeting(&m2);

    // Unreadable + non-meeting files
    std::fs::write(
        meetings_dir.join(format!("{}.json", UpperUuid::new_v4())),
        r#"{"id":"trunc"#,
    )
    .unwrap();
    std::fs::write(
        meetings_dir.join(format!("{}.json", UpperUuid::new_v4())),
        r#"{"title":5}"#,
    )
    .unwrap();
    std::fs::write(meetings_dir.join("folders.json"), r#"["Design"]"#).unwrap();

    let mut lib = NotesLibrary::new(&root);
    let listed = lib.list(&ToolArguments::default()).unwrap();
    assert_eq!(listed.total, 2);
    let unreadable = listed.unreadable_files.unwrap();
    assert_eq!(unreadable.len(), 2);
    assert!(unreadable
        .iter()
        .any(|u| u.ends_with("not valid JSON (truncated or corrupt)")));
    assert!(unreadable
        .iter()
        .any(|u| u.contains("missing") || u.contains("wrong type")));

    // Lexical ranking: title + coverage beats passing mention
    let lex_args: ToolArguments =
        serde_json::from_str(r#"{"query":"pricing tiers","mode":"lexical"}"#).unwrap();
    let lex_page = lib.search(&lex_args).unwrap();
    assert_eq!(lex_page.items[0].meeting.title, "Pricing review");
    assert_eq!(lex_page.semantic.as_deref(), Some("off"));

    // Transcript line snippet
    let inv_args: ToolArguments = serde_json::from_str(r#"{"query":"invoice"}"#).unwrap();
    let inv_page = lib.search(&inv_args).unwrap();
    let snip = &inv_page.items[0].snippets[0];
    assert_eq!(snip.field, ChunkField::Transcript);
    assert_eq!(snip.line, Some(2));
    assert_eq!(snip.at.as_deref(), Some("00:20"));
    assert_eq!(snip.text, "Me: the invoice is late");

    // macOS NaturalLanguage NLEmbedding semantic search test
    #[cfg(target_os = "macos")]
    {
        let sem_root = temp_dir("semantic");
        std::fs::create_dir_all(sem_root.join("Meetings")).unwrap();
        let mut sm = Meeting::new("Pricing review", "Zoom", day("2026-03-02"));
        sm.ended_at = Some(sm.started_at.add_secs(1800.0));
        sm.summary = Some(
            "## Summary\nWe will raise subscription prices for the premium plan next quarter."
                .into(),
        );
        atomic_write(
            &sem_root
                .join("Meetings")
                .join(format!("{}.json", sm.id.as_upper_string())),
            &serde_json::to_vec(&sm).unwrap(),
        )
        .unwrap();
        let mut sem_lib = NotesLibrary::new(&sem_root);
        let sem_args: ToolArguments =
            serde_json::from_str(r#"{"query":"how much do customers pay"}"#).unwrap();
        let sem_page = sem_lib.search(&sem_args).unwrap();
        if sem_page
            .semantic
            .as_deref()
            .is_some_and(|s| s.starts_with("on"))
        {
            assert_eq!(sem_page.items[0].match_kind, "semantic");
        }
        let _ = std::fs::remove_dir_all(&sem_root);
    }

    // Prefix lookup & paged transcript
    let prefix = m2.id.as_upper_string()[..8].to_lowercase();
    let detail_args: ToolArguments = serde_json::from_str(&format!(
        r#"{{"id":"{prefix}","include_transcript":true,"transcript_offset":1,"transcript_limit":2}}"#
    ))
    .unwrap();
    let detail = lib.meeting(&detail_args).unwrap();
    let tr = detail.transcript.unwrap();
    assert_eq!(
        tr.lines,
        vec!["[00:10] Dana: hello", "[00:20] Me: the invoice is late"]
    );
    assert_eq!(tr.total, 3);
    assert_eq!(tr.next_offset, None);

    // Action items JSON omits `line`
    let ai_page = lib.action_items(&ToolArguments::default()).unwrap();
    let ai_json = NotesLibrary::output_json(&ai_page).unwrap();
    assert!(ai_json.contains(r#""meeting_title":"Pricing review""#));
    assert!(!ai_json.contains(r#""line""#));

    // Brief
    let brief = lib.brief("dana", Some("pricing")).unwrap();
    assert!(brief.contains("about pricing") && brief.contains("update copy"));

    // Statuses
    let mut st_m = Meeting::new("S", "Zoom", day("2026-03-02"));
    assert_eq!(MeetingStatus::of(&st_m), MeetingStatus::Recording);
    st_m.ended_at = Some(day("2026-03-02").add_secs(60.0));
    assert_eq!(MeetingStatus::of(&st_m), MeetingStatus::NotesPending);
    st_m.summary_error = Some("err".into());
    assert_eq!(MeetingStatus::of(&st_m), MeetingStatus::NotesFailed);
    st_m.summary_error = None;
    st_m.summary = Some("ok".into());
    assert_eq!(MeetingStatus::of(&st_m), MeetingStatus::Ready);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn agent_setup_links_and_statuses() {
    let home = PathBuf::from("/Users/me");
    assert_eq!(
        AgentSetup::placement(&PathBuf::from("/Applications/NN Earshot.app"), &home),
        AppPlacement::Ok
    );
    assert_eq!(
        AgentSetup::placement(
            &PathBuf::from("/Users/me/Applications/NN Earshot.app"),
            &home
        ),
        AppPlacement::Ok
    );
    assert_eq!(
        AgentSetup::placement(
            &PathBuf::from("/private/var/folders/x/AppTranslocation/ABC/d/NN Earshot.app"),
            &home
        ),
        AppPlacement::Translocated
    );
    assert_eq!(
        AgentSetup::placement(&PathBuf::from("/Users/me/Downloads/NN Earshot.app"), &home),
        AppPlacement::OutsideApplications
    );

    let helper = PathBuf::from("/Applications/NN Earshot.app/Contents/MacOS/earshot-mcp");
    assert_eq!(
        AgentSetup::command(&helper),
        r#""/Applications/NN Earshot.app/Contents/MacOS/earshot-mcp""#
    );
    let cursor = AgentSetup::cursor_url(&helper);
    assert!(
        cursor.starts_with("cursor://anysphere.cursor-deeplink/mcp/install?name=earshot&config=")
    );
    let vscode = AgentSetup::vscode_url(&helper);
    assert!(vscode.starts_with("vscode:mcp/install?"));

    let cfg = AgentSetup::json_config(&helper);
    assert_eq!(
        AgentSetup::status_of_config(&cfg, &helper),
        AgentStatus::Connected
    );
    assert_eq!(
        AgentSetup::status_of_config(
            r#"{"command":"\/Applications\/NN Earshot.app\/Contents\/MacOS\/earshot-mcp"}"#,
            &helper
        ),
        AgentStatus::Connected
    );
    assert_eq!(
        AgentSetup::status_of_config(
            r#"{"command":"/Users/me/Downloads/NN Earshot.app/Contents/MacOS/earshot-mcp"}"#,
            &helper
        ),
        AgentStatus::ConnectedElsewhere
    );
    assert_eq!(
        AgentSetup::status_of_config("{}", &helper),
        AgentStatus::NotConnected
    );
    assert_eq!(
        AgentSetup::mcpb_status(br#"{"extensions":{"local.mcpb.noisy-neighbor.earshot":{}}}"#),
        AgentStatus::Connected
    );
    assert_eq!(
        AgentSetup::mcpb_status(br#"{"extensions":{"local.mcpb.x.earshotter":{}}}"#),
        AgentStatus::NotConnected
    );
}

#[test]
fn update_reminder_waits_for_idle_and_leaves_the_badge_until_review() {
    use crate::store::{OverlayPhase, RecorderState};

    let mut store = EarshotStore::new_in_memory();
    let now = 1_765_400_000_000.0;
    store.set_pending_update("1.2.3".into());
    assert!(!store.show_queued_update()); // Startup greeting
    store.overlay.is_greeting = false;
    store.recorder.state = RecorderState::Recording;
    assert_eq!(
        build_snapshot(&store, now).menu_bar_icon,
        "MenuBarRecording"
    );
    assert!(!store.show_queued_update());
    store.recorder.state = RecorderState::Idle;
    store.overlay.phase = OverlayPhase::Listening;
    assert_eq!(
        build_snapshot(&store, now).menu_bar_icon,
        "MenuBarDictating"
    );
    assert!(!store.show_queued_update());

    store.overlay.phase = OverlayPhase::Idle;
    assert!(store.show_queued_update());
    let snap = build_snapshot(&store, now);
    assert!(snap.overlay.interactive);
    assert_eq!(snap.overlay.notice_kind, "update");
    store.dispatch_action("dismiss_update", "", "", "", now);
    store.set_pending_update("1.2.3".into());
    assert!(!store.show_queued_update());
    assert_eq!(build_snapshot(&store, now).menu_bar_icon, "MenuBarUpdate");

    store.set_pending_update("1.2.4".into());
    assert!(store.show_queued_update());
    store.set_pending_update(String::new()); // Sparkle finished the session.
    let snap = build_snapshot(&store, now);
    assert!(!snap.overlay.visible);
    assert_eq!(snap.menu_bar_icon, "MenuBarIdle");
}

#[test]
fn update_callbacks_leave_other_notices_alone() {
    let mut store = EarshotStore::new_in_memory();
    let now = 1_765_400_000_000.0;
    store.dispatch_action("seed_scenario", "overlay_notice", "", "", now);
    let notice = build_snapshot(&store, now).overlay.notice_text;
    store.set_pending_update("1.2.3".into());
    assert!(!store.show_queued_update());
    store.set_pending_update(String::new());
    assert_eq!(build_snapshot(&store, now).overlay.notice_text, notice);
    store.overlay.notice = None;
    assert!(!store.show_queued_update());
}

#[test]
fn earshot_store_scenarios_and_snapshots() {
    let mut store = EarshotStore::new_in_memory();
    let now_ms = 1_765_400_000_000.0;
    // Initial launch has isGreeting = true (SplashPill!)
    let boot_snap = build_snapshot(&store, now_ms);
    assert!(boot_snap.overlay.is_greeting);
    assert!(boot_snap.overlay.visible);

    store.dispatch_action("splash_done", "", "", "", now_ms);
    assert!(!build_snapshot(&store, now_ms).overlay.is_greeting);

    for scenario in [
        "empty",
        "firstrun",
        "populated",
        "live",
        "call_prompt",
        "overlay_listening",
        "overlay_handsfree",
        "overlay_command",
        "overlay_notice",
        "splash",
    ] {
        let rep = store.dispatch_action("seed_scenario", scenario, "", "", now_ms);
        assert!(rep.ok, "scenario {scenario} failed: {}", rep.error);
        let snap = build_snapshot(&store, now_ms);
        assert_eq!(snap.overlay.is_greeting, scenario == "splash");
    }

    // Populated mutations end-to-end
    store.dispatch_action("seed_scenario", "populated", "", "", now_ms);
    let snap = build_snapshot(&store, now_ms);
    assert_eq!(snap.meetings.len(), 3);
    assert_eq!(snap.proposals.len(), 1);
    assert_eq!(snap.suggestions.len(), 1);
    assert_eq!(snap.suggestions[0].word, "Kubernetes");

    let kestrel_id = snap.meetings[0].id.clone();
    let detail = build_meeting_detail(&store, &kestrel_id, now_ms);
    assert!(detail.found && detail.has_notes);
    assert_eq!(detail.participants.len(), 3);

    // Standalone bold topics and mixed emphasis keep their styling without
    // rewriting the Markdown used for exports and line-based task edits.
    let points = &detail
        .sections
        .iter()
        .find(|s| s.kind == "keyPoints")
        .unwrap()
        .entries;
    assert_eq!(points[0].text, "Rollout plan");
    assert!(points[0].runs[0].bold);
    let canary = &points[1];
    assert_eq!(canary.level, 1.0);
    assert_eq!(canary.runs[0].text, "Canary:");
    assert!(canary.runs[0].bold);
    assert!(!canary.runs[1].bold);
    assert!(points[3]
        .runs
        .iter()
        .any(|r| r.bold && r.text == "1.4 seconds"));
    assert!(detail.markdown.contains("**Rollout plan**"));
    assert!(detail.markdown.contains("**Canary:** Starts"));

    // Toggle task & delete/undo meeting
    let first_task = &snap.home_action_items[0];
    store.dispatch_action(
        "toggle_task",
        &first_task.meeting_id,
        &format!("{}", first_task.line as usize),
        "",
        now_ms,
    );
    store.dispatch_action("delete_meeting", &kestrel_id, "", "", now_ms);
    assert!(build_snapshot(&store, now_ms).deleted_banner.is_some());
    store.dispatch_action("undo_delete", "", "", "", now_ms);
    assert_eq!(build_snapshot(&store, now_ms).meetings.len(), 3);
}

#[cfg(target_os = "macos")]
#[test]
fn earshot_mcp_binary_speaks_jsonrpc_over_pipe_and_socketpair() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::fd::FromRawFd;
    use std::process::{Command, Stdio};

    let current_exe = std::env::current_exe().unwrap();
    let mcp_bin = current_exe
        .ancestors()
        .find_map(|dir| {
            let p = dir.join("earshot-mcp");
            p.is_file().then_some(p)
        })
        .or_else(|| {
            let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/debug/earshot-mcp");
            p.is_file().then_some(p)
        })
        .or_else(|| {
            let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../bundle-macos/earshot-mcp");
            p.is_file().then_some(p)
        })
        .expect("earshot-mcp binary must be built before running MCP E2E test");

    let root = temp_dir("mcp-e2e");
    let meetings_dir = root.join("Meetings");
    std::fs::create_dir_all(&meetings_dir).unwrap();
    let day = parse_filter_date("2026-03-02", "test", false).unwrap();
    let mut m = Meeting::new("Pricing review", "Zoom", day);
    m.ended_at = Some(day.add_secs(1800.0));
    m.summary = Some("## Summary\nNew tiers.\n- [ ] Dana: update copy".into());
    m.participants = Some(vec!["Dana".into()]);
    m.lines = vec![Line::new(Speaker::Me, 0.0, "ship it friday", None)];
    atomic_write(
        &meetings_dir.join(format!("{}.json", m.id.as_upper_string())),
        &serde_json::to_vec(&m).unwrap(),
    )
    .unwrap();

    // 1. Standard Pipe stdio end-to-end
    let mut child = Command::new(&mcp_bin)
        .args(["--data-dir", root.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut child_in = child.stdin.take().unwrap();
    let mut child_out = BufReader::new(child.stdout.take().unwrap());

    fn rpc(
        child_in: &mut std::process::ChildStdin,
        child_out: &mut BufReader<std::process::ChildStdout>,
        id: i64,
        method: &str,
        params: &str,
    ) -> serde_json::Value {
        writeln!(
            child_in,
            r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{params}}}"#
        )
        .unwrap();
        child_in.flush().unwrap();
        let mut line = String::new();
        child_out.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    let init = rpc(
        &mut child_in,
        &mut child_out,
        1,
        "initialize",
        r#"{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}"#,
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "earshot");
    writeln!(
        child_in,
        r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
    )
    .unwrap();

    let tools = rpc(&mut child_in, &mut child_out, 2, "tools/list", "{}");
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 7);

    let search = rpc(
        &mut child_in,
        &mut child_out,
        3,
        "tools/call",
        r#"{"name":"search_notes","arguments":{"query":"tiers","mode":"lexical"}}"#,
    );
    assert_eq!(search["result"]["isError"], false);
    assert!(search["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains(&m.id.as_upper_string()));

    let res_read = rpc(
        &mut child_in,
        &mut child_out,
        4,
        "resources/read",
        &format!(r#"{{"uri":"earshot://meeting/{}"}}"#, m.id),
    );
    assert!(res_read["result"]["contents"][0]["text"]
        .as_str()
        .unwrap()
        .contains("ship it friday"));

    let prop = rpc(
        &mut child_in,
        &mut child_out,
        5,
        "tools/call",
        r#"{"name":"propose_action","arguments":{"name":"Search HN","say":["search hacker news for {query}"],"steps":[{"open_url":"https://hn.algolia.com/?q={query}"}]}}"#,
    );
    assert_eq!(prop["result"]["isError"], false);

    let bad_prop = rpc(
        &mut child_in,
        &mut child_out,
        6,
        "tools/call",
        r#"{"name":"propose_action","arguments":{"name":"Bad","say":["x"],"steps":[{"keystroke":"cmd+nope"}]}}"#,
    );
    assert_eq!(bad_prop["result"]["isError"], true);

    let brief = rpc(
        &mut child_in,
        &mut child_out,
        7,
        "prompts/get",
        r#"{"name":"meeting_brief","arguments":{"person":"Dana"}}"#,
    );
    assert_eq!(brief["result"]["messages"].as_array().unwrap().len(), 1);

    drop(child_in);
    let _ = child.wait();

    // 2. Unix socketpair stdio (Node / Claude Desktop transport where st_dev == -1)
    unsafe {
        let mut in_fds = [0i32; 2];
        let mut out_fds = [0i32; 2];
        assert_eq!(
            libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, in_fds.as_mut_ptr()),
            0
        );
        assert_eq!(
            libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, out_fds.as_mut_ptr()),
            0
        );
        libc::fcntl(in_fds[0], libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(out_fds[0], libc::F_SETFD, libc::FD_CLOEXEC);

        let mut sock_child = Command::new(&mcp_bin)
            .env("EARSHOT_DATA_DIR", &root)
            .stdin(Stdio::from_raw_fd(in_fds[1]))
            .stdout(Stdio::from_raw_fd(out_fds[1]))
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut our_in = std::fs::File::from_raw_fd(in_fds[0]);
        let mut our_out = std::fs::File::from_raw_fd(out_fds[0]);

        our_in
            .write_all(
                br#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"node","version":"1"}}}"#,
            )
            .unwrap();
        our_in.write_all(b"\n").unwrap();

        let mut reply = Vec::new();
        let mut byte = [0u8; 1];
        while our_out.read(&mut byte).unwrap_or(0) == 1 {
            reply.push(byte[0]);
            if byte[0] == b'\n' {
                break;
            }
        }
        let reply_str = String::from_utf8_lossy(&reply);
        assert!(reply_str.contains(r#""serverInfo""#), "got: {reply_str}");
        drop(our_in);
        let _ = sock_child.wait();
    }

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn remote_mcp_oauth21_streamable_http_and_tunnel_dispatch() {
    use crate::mcp_remote::{
        dispatch_tunnel_request, pkce_s256_challenge, sha256_hex, RemoteMcpServerHandle,
        TunnelDispatchRequest,
    };
    use crate::mcp_tunnel::{normalize_slug, validate_slug};
    use std::io::{Read, Write};
    use std::net::TcpStream;

    // 1. RFC 6234 SHA-256 vectors + PKCE S256 + slug rules
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    // RFC 7636 Appendix B PKCE test vector
    assert_eq!(
        pkce_s256_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
    assert_eq!(normalize_slug("  https://Seth.earshot.tv/mcp "), "seth");
    assert_eq!(validate_slug("seth-mac").unwrap(), "seth-mac");
    assert!(validate_slug("api").is_err());
    assert!(validate_slug("a").is_err());
    assert!(validate_slug("bad--slug").is_err());

    // 2. Start isolated RemoteMcpServerHandle with a sample meeting
    let root = temp_dir("remote-mcp-e2e");
    let meetings_dir = root.join("Meetings");
    std::fs::create_dir_all(&meetings_dir).unwrap();
    let day = parse_filter_date("2026-03-02", "test", false).unwrap();
    let mut m = Meeting::new("Cloudflare Tunnel Sync", "Zoom", day);
    m.ended_at = Some(day.add_secs(900.0));
    m.summary = Some("## Summary\nShip earshot.tv relay.\n- [ ] Seth: test Claude Duet".into());
    m.participants = Some(vec!["Seth".into()]);
    m.lines = vec![Line::new(Speaker::Me, 0.0, "earshot tv is live", None)];
    atomic_write(
        &meetings_dir.join(format!("{}.json", m.id.as_upper_string())),
        &serde_json::to_vec(&m).unwrap(),
    )
    .unwrap();

    let access_code = "EARSHOT-TEST-1234-5678";
    let origin = "https://seth.earshot.tv";
    let handle = RemoteMcpServerHandle::start(root.clone(), "127.0.0.1:0", origin, access_code)
        .expect("start remote MCP server");
    let addr = handle.bind_addr.clone();

    fn http_req(
        addr: &str,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> (u16, String, String) {
        let mut s = TcpStream::connect(addr).unwrap();
        let mut raw = format!(
            "{method} {path} HTTP/1.1\r\nHost: seth.earshot.tv\r\nContent-Length: {}\r\nConnection: close\r\n",
            body.len()
        );
        for (k, v) in headers {
            raw.push_str(&format!("{k}: {v}\r\n"));
        }
        raw.push_str("\r\n");
        s.write_all(raw.as_bytes()).unwrap();
        s.write_all(body.as_bytes()).unwrap();
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).unwrap();
        let text = String::from_utf8_lossy(&resp).into_owned();
        let (head, body_part) = text.split_once("\r\n\r\n").unwrap();
        let status: u16 = head
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        (status, head.to_string(), body_part.to_string())
    }

    // The worker must wait for the rest of a request across listener polls.
    let mut delayed = TcpStream::connect(&addr).unwrap();
    delayed.write_all(b"GET /health HTTP/1.1\r\n").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(100));
    delayed.write_all(b"Host: seth.earshot.tv\r\nConnection: close\r\n\r\n").unwrap();
    let mut response = String::new();
    delayed.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 200"));

    // Health check
    let (st, _, body) = http_req(&addr, "GET", "/health", &[], "");
    assert_eq!(st, 200);
    assert!(body.contains(r#""ok":true"#));

    // Unauthenticated POST /mcp -> 401 + WWW-Authenticate resource_metadata
    let (st, head, _) = http_req(
        &addr,
        "POST",
        "/mcp",
        &[("Content-Type", "application/json")],
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
    );
    assert_eq!(st, 401);
    assert!(head.contains(
        r#"resource_metadata="https://seth.earshot.tv/.well-known/oauth-protected-resource""#
    ));

    // Discovery metadata
    let (st, _, body) = http_req(
        &addr,
        "GET",
        "/.well-known/oauth-protected-resource",
        &[],
        "",
    );
    assert_eq!(st, 200);
    assert!(body.contains(r#""resource":"https://seth.earshot.tv/mcp""#));

    let (st, _, body) = http_req(
        &addr,
        "GET",
        "/.well-known/oauth-authorization-server",
        &[],
        "",
    );
    assert_eq!(st, 200);
    assert!(body.contains(r#""registration_endpoint":"https://seth.earshot.tv/oauth/register""#));
    assert!(body.contains(r#""code_challenge_methods_supported":["S256"]"#));

    // Dynamic Client Registration (RFC 7591)
    let (st, _, body) = http_req(
        &addr,
        "POST",
        "/oauth/register",
        &[("Content-Type", "application/json")],
        r#"{"client_name":"Claude Duet","redirect_uris":["https://claude.ai/api/mcp/auth_callback"],"token_endpoint_auth_method":"none"}"#,
    );
    assert_eq!(st, 201);
    let reg: serde_json::Value = serde_json::from_str(&body).unwrap();
    let client_id = reg["client_id"].as_str().unwrap().to_string();

    // PKCE challenge
    let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    let challenge = pkce_s256_challenge(verifier);
    let redirect_enc = "https%3A%2F%2Fclaude.ai%2Fapi%2Fmcp%2Fauth_callback";

    // GET /oauth/authorize renders approval UI
    let (st, _, body) = http_req(
        &addr,
        "GET",
        &format!(
            "/oauth/authorize?response_type=code&client_id={client_id}&redirect_uri={redirect_enc}&code_challenge={challenge}&code_challenge_method=S256&state=xyz123"
        ),
        &[],
        "",
    );
    assert_eq!(st, 200);
    assert!(body.contains("Authorize Claude Duet"));

    // POST /oauth/authorize with wrong access code -> 403
    let (st, _, _) = http_req(
        &addr,
        "POST",
        "/oauth/authorize",
        &[("Content-Type", "application/x-www-form-urlencoded")],
        &format!(
            "response_type=code&client_id={client_id}&redirect_uri={redirect_enc}&code_challenge={challenge}&code_challenge_method=S256&state=xyz123&decision=approve&access_code=WRONG-CODE"
        ),
    );
    assert_eq!(st, 403);

    // POST /oauth/authorize with valid access code -> 302 with code & state
    let (st, head, _) = http_req(
        &addr,
        "POST",
        "/oauth/authorize",
        &[("Content-Type", "application/x-www-form-urlencoded")],
        &format!(
            "response_type=code&client_id={client_id}&redirect_uri={redirect_enc}&code_challenge={challenge}&code_challenge_method=S256&state=xyz123&decision=approve&access_code={access_code}"
        ),
    );
    assert_eq!(st, 302);
    let location = head
        .lines()
        .find_map(|l| {
            l.strip_prefix("Location: ")
                .or_else(|| l.strip_prefix("location: "))
        })
        .expect("redirect Location header");
    assert!(location.contains("state=xyz123"));
    let auth_code = location
        .split("code=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap()
        .to_string();

    // Token exchange with wrong PKCE verifier -> 400
    let (st, _, _) = http_req(
        &addr,
        "POST",
        "/oauth/token",
        &[("Content-Type", "application/x-www-form-urlencoded")],
        &format!(
            "grant_type=authorization_code&code={auth_code}&redirect_uri={redirect_enc}&client_id={client_id}&code_verifier=wrong-verifier"
        ),
    );
    assert_eq!(st, 400);

    // Re-authorize because auth code is single-use, then exchange with correct PKCE verifier -> 200
    let (st, head, _) = http_req(
        &addr,
        "POST",
        "/oauth/authorize",
        &[("Content-Type", "application/x-www-form-urlencoded")],
        &format!(
            "response_type=code&client_id={client_id}&redirect_uri={redirect_enc}&code_challenge={challenge}&code_challenge_method=S256&state=ok&decision=approve&access_code={access_code}"
        ),
    );
    assert_eq!(st, 302);
    let auth_code2 = head
        .lines()
        .find_map(|l| {
            l.strip_prefix("Location: ")
                .or_else(|| l.strip_prefix("location: "))
        })
        .unwrap()
        .split("code=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap()
        .to_string();

    let (st, _, body) = http_req(
        &addr,
        "POST",
        "/oauth/token",
        &[("Content-Type", "application/x-www-form-urlencoded")],
        &format!(
            "grant_type=authorization_code&code={auth_code2}&redirect_uri={redirect_enc}&client_id={client_id}&code_verifier={verifier}"
        ),
    );
    assert_eq!(st, 200);
    let tok: serde_json::Value = serde_json::from_str(&body).unwrap();
    let access_token = tok["access_token"].as_str().unwrap().to_string();
    let refresh_token = tok["refresh_token"].as_str().unwrap().to_string();
    assert_eq!(handle.connected_clients(), 1);

    // Authorized MCP calls over HTTP
    let auth_hdr = format!("Bearer {access_token}");
    let (st, _, body) = http_req(
        &addr,
        "POST",
        "/mcp",
        &[
            ("Content-Type", "application/json"),
            ("Authorization", &auth_hdr),
        ],
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"claude","version":"1"}}}"#,
    );
    assert_eq!(st, 200);
    assert!(body.contains(r#""name":"earshot""#));

    let (st, _, _) = http_req(
        &addr,
        "POST",
        "/mcp",
        &[
            ("Content-Type", "application/json"),
            ("Authorization", &auth_hdr),
        ],
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
    );
    assert_eq!(st, 202);

    // Same request through in-process tunnel dispatch (used by *.earshot.tv WSS relay)
    let tsh = handle.tunnel_server_handle();
    let tunnel_res = dispatch_tunnel_request(
        &tsh,
        TunnelDispatchRequest {
            method: "POST".into(),
            path: "/mcp".into(),
            headers: vec![
                ("content-type".into(), "application/json".into()),
                ("authorization".into(), auth_hdr.clone()),
                ("x-forwarded-proto".into(), "https".into()),
                ("x-forwarded-host".into(), "seth.earshot.tv".into()),
            ],
            body: br#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"search_notes","arguments":{"query":"earshot.tv","mode":"lexical"}}}"#.to_vec(),
        },
    );
    assert_eq!(tunnel_res.status, 200);
    assert!(!tunnel_res.sse);
    let tunnel_body = String::from_utf8_lossy(&tunnel_res.body);
    assert!(
        tunnel_body.contains("Cloudflare Tunnel Sync"),
        "tunnel search reply: {tunnel_body}"
    );

    // Tunnel SSE negotiation returns sse=true cleanly without blocking
    let sse_res = dispatch_tunnel_request(
        &tsh,
        TunnelDispatchRequest {
            method: "GET".into(),
            path: "/mcp".into(),
            headers: vec![
                ("accept".into(), "text/event-stream".into()),
                ("authorization".into(), auth_hdr.clone()),
            ],
            body: Vec::new(),
        },
    );
    assert_eq!(sse_res.status, 200);
    assert!(sse_res.sse);

    // Refresh token rotation
    let (st, _, body) = http_req(
        &addr,
        "POST",
        "/oauth/token",
        &[("Content-Type", "application/x-www-form-urlencoded")],
        &format!("grant_type=refresh_token&refresh_token={refresh_token}&client_id={client_id}"),
    );
    assert_eq!(st, 200);
    let rotated: serde_json::Value = serde_json::from_str(&body).unwrap();
    let new_token = rotated["access_token"].as_str().unwrap().to_string();
    assert_ne!(new_token, access_token);

    // Revoke all -> old & rotated tokens immediately rejected with 401
    handle.revoke_all();
    assert_eq!(handle.connected_clients(), 0);
    let (st, _, _) = http_req(
        &addr,
        "POST",
        "/mcp",
        &[
            ("Content-Type", "application/json"),
            ("Authorization", &format!("Bearer {new_token}")),
        ],
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#,
    );
    assert_eq!(st, 401);

    handle.stop();
    let _ = std::fs::remove_dir_all(&root);
}

pub(crate) fn command_fixture(store: &EarshotStore) -> CommandMatcher {
    CommandMatcher {
        actions: store
            .actions
            .iter()
            .map(|entry| entry.action.clone())
            .collect(),
        menu: vec![
            MenuItem::new(vec!["File".into(), "Save".into()], true),
            MenuItem::new(vec!["File".into(), "Print".into()], false),
        ],
        apps: [
            "Notes",
            "Safari",
            "Calendar",
            "Calculator",
            "System Settings",
        ]
        .into_iter()
        .map(|name| {
            (
                Phrase::normalize(name),
                PathBuf::from(format!("/Applications/{name}.app")),
            )
        })
        .collect(),
        bundle_id: "com.apple.Safari".into(),
        url: None,
    }
}

#[test]
fn spoken_command_variants_and_targets() {
    let matcher = command_fixture(&EarshotStore::default());
    for prefix in [
        "Add a command",
        "Please add a command",
        "Create a new command",
        "Make a new command",
        "Could you please set up a new voice command",
        "Hey Earshot, can you make me a custom command",
        "I'd like to create a voice command",
        "I’d like a command",
        "I want you to add an action",
        "Let's make a new action",
        "Would you create a command for me",
        "New command",
        "Make a command",
        "Create a command",
        "Add an action",
        "Make an action",
        "Make a new action",
        "Create an action",
        "New action",
    ] {
        for body in [
            "to open Notes when I say I have an idea.",
            "when I say “I have an idea”, open Notes",
            "for when I say I have an idea to open Notes",
            "for when I say “I have an idea,” open Notes.",
            "when I say I have an idea to open Notes",
            "called I have an idea to open Notes",
            "named I have an idea to open Notes",
            "to open Notes called I have an idea",
            "to OPEN NOTES, WHEN I SAY: I HAVE AN IDEA!",
        ] {
            let input = format!("{prefix}: {body}");
            let request = VoiceCommandsLogic::action_request(&input).unwrap();
            let lesson = VoiceCommandsLogic::spoken_lesson(&request, &matcher).unwrap();
            assert_eq!(lesson.phrase, "i have an idea", "{input}");
            assert_eq!(lesson.action.steps, [ActionStep::OpenApp("Notes".into())]);
        }
    }
    for (request, phrase, step) in [
        (
            "when I say thank you, open Notes",
            "thank you",
            ActionStep::OpenApp("Notes".into()),
        ),
        (
            "for when I say time to write to switch to Notes",
            "time to write",
            ActionStep::OpenApp("Notes".into()),
        ),
        (
            "for when I say quick note to save",
            "quick note",
            ActionStep::Menu(vec!["File".into(), "Save".into()]),
        ),
        (
            "to open Calendar",
            "open calendar",
            ActionStep::OpenApp("Calendar".into()),
        ),
        (
            "to open System Settings when I say control panel",
            "control panel",
            ActionStep::OpenApp("System Settings".into()),
        ),
        (
            "to visit earshot dot tv when I say voice home",
            "voice home",
            ActionStep::OpenUrl("https://earshot.tv".into()),
        ),
        (
            "to open earshot.tv when I say voice home",
            "voice home",
            ActionStep::OpenUrl("https://earshot.tv".into()),
        ),
        (
            "to save when I say save my work",
            "save my work",
            ActionStep::Menu(vec!["File".into(), "Save".into()]),
        ),
    ] {
        let lesson = VoiceCommandsLogic::spoken_lesson(request, &matcher).unwrap();
        assert_eq!(lesson.phrase, phrase);
        if matches!(step, ActionStep::Menu(_)) {
            assert!(lesson.action.applies("com.apple.Safari", None));
            assert!(!lesson.action.applies("com.apple.Notes", None));
        }
        assert_eq!(lesson.action.steps, [step]);
    }
}

#[test]
fn conversational_command_requests_preserve_trigger_and_target() {
    let matcher = command_fixture(&EarshotStore::default());
    for input in [
        "Could you make a command that opens Notes whenever I say time to write?",
        "Please add a voice command called ‘time to write’ that launches Notes.",
        "I need a command named time to write to open Notes",
        "Create a command for opening Notes when I say time to write",
        "I’d like you to create a new command that will open Notes if I say time to write.",
        "New command—when I say time to write, please open Notes!",
        "Make me a command where when I say time to write, open Notes",
        "When I say time to write, I want you to open Notes.",
        "Could you open Notes whenever I say time to write?",
        "Open Notes when I say time to write, please.",
        "Switch to Notes when I say time to write",
        "I'd like you to open Notes when I say time to write",
        "Can you make it so you open Notes when I say time to write?",
        "Set up a command so that when I say time to write, launch Notes",
        "Create a command to open Notes and call it time to write",
        "Whenever I say time to write, open Notes please.",
        "Can you make it so that when I say time to write you open Notes?",
        "Remember that when I say time to write, switch to Notes",
    ] {
        let request = VoiceCommandsLogic::action_request(input).expect(input);
        let lesson = VoiceCommandsLogic::spoken_lesson(&request, &matcher).expect(input);
        assert_eq!(lesson.phrase, "time to write", "{input}");
        assert_eq!(
            lesson.action.steps,
            [ActionStep::OpenApp("Notes".into())],
            "{input}"
        );
    }
    let request = VoiceCommandsLogic::action_request(
        "I’d like a command that visits earshot.tv when I say voice home",
    )
    .unwrap();
    let lesson = VoiceCommandsLogic::spoken_lesson(&request, &matcher).unwrap();
    assert_eq!(lesson.phrase, "voice home");
    assert_eq!(
        lesson.action.steps,
        [ActionStep::OpenUrl("https://earshot.tv".into())]
    );
}

#[test]
fn invalid_spoken_commands_never_execute_or_mutate_the_library() {
    let mut store = EarshotStore::default();
    let matcher = command_fixture(&store);
    for request in [
        "",
        "to",
        "when I say",
        "when I say hello",
        "for when I say to open Notes",
        "for when I say I have an idea to",
        "for when I say open Safari to open Notes",
        "to open Notes when I say",
        "to open Notes called",
        "to print when I say paper",
        "when I say work time, don't open Notes",
        "when I say work time why don't you open Notes",
        "when I say work time, why do you open Notes",
        "to open Notes when I say please create a command",
        "that opens a missing app whenever I say launch",
        "to open a missing app when I say launch",
        "to open Notes when I say open Safari",
        "to open Notes when I say save",
        "to open Notes when I say add a command",
        "to open example.com in Safari when I say web",
    ] {
        let notice = store.add_spoken_command(request, &matcher, CfDate::now());
        assert_eq!(notice.kind, "error", "{request}");
        assert!(notice.learned.is_none());
        assert!(store.actions.is_empty());
    }
    for other in [
        "open Safari",
        "make an actionable list",
        "add a commandment",
        "how do I add a command to open Notes",
        "can you explain how to make a command",
        "don't create a command to open Notes",
        "I don't want a command to open Notes",
        "please open Notes",
        "please add a reminder",
        "when I sayhello open Notes",
        "save this file",
    ] {
        assert!(VoiceCommandsLogic::action_request(other).is_none());
    }
}

#[test]
fn spoken_alias_persists_blocks_conflicts_and_undo_restores_or_removes() {
    let dir = temp_dir("voice-library");
    let mut store = EarshotStore::new_in_memory();
    store.root_dir = Some(dir.clone());
    let now = CfDate::now();
    let add = |store: &mut EarshotStore, request: &str| {
        store.add_spoken_command(request, &command_fixture(store), now)
    };
    let request = VoiceCommandsLogic::action_request(
        "Could you set up a new voice command that opens Notes whenever I say I have an idea?",
    )
    .unwrap();
    let first = add(&mut store, &request);
    assert_eq!(first.text, "Added “Open Notes” · say “I have an idea”");
    let file = first.learned.as_ref().unwrap().file.clone();
    let original = std::fs::read(&file).unwrap();
    let mut restored = EarshotStore::new_in_memory();
    restored.root_dir = Some(dir.clone());
    restored.reload_actions();
    assert!(
        matches!(command_fixture(&restored).match_utterance("I have an idea!"),
        Some(CommandMatch::Action(a, _)) if a.steps == [ActionStep::OpenApp("Notes".into())])
    );
    for alias in ["open Notes", "open Safari"] {
        assert_eq!(
            add(
                &mut restored,
                &format!("to {alias} when I say I HAVE AN IDEA")
            )
            .kind,
            "error"
        );
    }
    assert_eq!(std::fs::read(&file).unwrap(), original);
    restored.overlay.notice = Some(add(&mut restored, "to open Notes when I say sketch pad"));
    assert_eq!(restored.actions.len(), 1);
    assert!(command_fixture(&restored)
        .match_utterance("sketch pad")
        .is_some());
    assert!(restored.op_overlay_undo_learned().ok);
    assert_eq!(std::fs::read(&file).unwrap(), original);
    restored.overlay.notice = Some(first);
    assert!(restored.op_overlay_undo_learned().ok);
    assert!(!file.exists());
    assert!(restored.actions.is_empty());
    let pending = add(&mut restored, "to open Calendar when I say schedule");
    let path = pending.learned.as_ref().unwrap().file.clone();
    restored.overlay.notice = Some(pending);
    let mut changed = restored.actions[0].action.clone();
    changed.name = "New title".into();
    ActionLibrary::new(dir.join("Actions"))
        .save(&changed, &path)
        .unwrap();
    assert!(!restored.op_overlay_undo_learned().ok);
    assert_eq!(restored.actions[0].action.name, "New title");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn legacy_mcp_command_is_connected_only_if_it_resolves_to_the_bundled_helper() {
    let root = temp_dir("legacy-helper");
    let contents = root.join("NN Earshot.app/Contents");
    let helper = contents.join("Helpers/mcp/earshot-mcp");
    let legacy = contents.join("MacOS/earshot-mcp");
    let config = AgentSetup::json_config(&legacy);
    std::fs::create_dir_all(helper.parent().unwrap()).unwrap();
    std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    std::fs::write(&helper, b"helper").unwrap();
    assert_eq!(
        AgentSetup::status_of_config(&config, &helper),
        AgentStatus::ConnectedElsewhere
    );
    std::os::unix::fs::symlink("../Helpers/mcp/earshot-mcp", &legacy).unwrap();
    assert_eq!(
        AgentSetup::status_of_config(&config, &helper),
        AgentStatus::Connected
    );
    std::fs::remove_dir_all(root).unwrap();
}
