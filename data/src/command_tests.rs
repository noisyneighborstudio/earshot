use super::*;

#[derive(Default)]
struct FakeDesktop {
    sent: Vec<ActionStep>,
    fail: bool,
    uncertain: bool,
    changed: bool,
    switch_at_review: bool,
    cancel_at_review: bool,
    interrupt: bool,
    reviews: usize,
}
impl Desktop for FakeDesktop {
    fn check(&self) -> Result<(), String> {
        if self.changed {
            Err("Window changed".into())
        } else {
            Ok(())
        }
    }
    fn dispatch(&mut self, step: &ActionStep, _: &Session) -> Result<Outcome, String> {
        self.sent.push(step.clone());
        if self.fail {
            Err("Denied".into())
        } else if self.uncertain {
            Ok(Outcome::Unverified("Check manually.".into()))
        } else {
            Ok(Outcome::Dispatched)
        }
    }
    fn review(&mut self, _: &ActionStep, s: &Session, _: usize) -> Result<(), String> {
        self.reviews += 1;
        if self.switch_at_review {
            self.changed = true;
        }
        if self.cancel_at_review {
            s.stop();
        }
        Ok(())
    }
    fn wait(&mut self, session: &Session, _: u64) {
        if self.interrupt {
            session.stop();
        }
    }
}
fn key() -> ActionStep {
    ActionStep::Keystroke("cmd+f".into())
}
#[test]
fn failing_first_step_prevents_second() {
    let mut desktop = FakeDesktop {
        fail: true,
        ..Default::default()
    };
    let report = run(&Session::new(), &mut desktop, &[key(), key()], true, |_| {});
    assert_eq!(desktop.sent, [key()]);
    assert_eq!(report, [Outcome::Failed("Denied".into())]);
}
#[test]
fn shortcuts_require_review_and_an_uncertain_launch_stops_the_workflow() {
    let shortcut = ActionStep::Shortcut("Synthetic".into());
    let mut desktop = FakeDesktop {
        uncertain: true,
        ..Default::default()
    };
    let report = run(
        &Session::new(),
        &mut desktop,
        &[shortcut.clone(), key()],
        false,
        |_| {},
    );
    assert_eq!(desktop.reviews, 1);
    assert_eq!(desktop.sent, [shortcut]);
    assert!(matches!(&report[..], [Outcome::Unverified(_)]));
}

#[test]
fn escape_during_wait_prevents_later_input() {
    let mut desktop = FakeDesktop {
        interrupt: true,
        ..Default::default()
    };
    let report = run(
        &Session::new(),
        &mut desktop,
        &[key(), ActionStep::Wait(500), key()],
        true,
        |_| {},
    );
    assert_eq!(desktop.sent, [key()]);
    assert_eq!(report, [Outcome::Dispatched, Outcome::Cancelled]);
}

fn safari() -> CommandMatcher {
    CommandMatcher {
        actions: vec![],
        menu: vec![],
        apps: Default::default(),
        bundle_id: "com.apple.Safari".into(),
        url: None,
    }
}

#[test]
fn catalog_is_executable_and_browser_chords_are_scoped() {
    let mut matcher = safari();
    for group in ["navigation", "editing", "browser"] {
        for name in catalog()[group].as_object().unwrap().keys() {
            let p = plan(&matcher, name).unwrap();
            assert_eq!(p.steps.len(), 1);
            validate(&p.steps[0]).unwrap();
            assert!(guide_for(0).contains(name));
        }
    }
    assert_eq!(plan(&matcher, "Find on page!").unwrap().steps, [key()]);
    matcher.bundle_id = "com.apple.TextEdit".into();
    assert!(plan(&matcher, "find on page").is_err());
    assert!(plan(&matcher, "tab 3").is_err());
    assert!(plan(&matcher, "scroll down").unwrap().navigation);
}

#[test]
fn review_is_one_shot_and_stop_revokes_pending_tickets() {
    let s = Session::new();
    let mut previous = 0;
    s.request_approval(
        |ticket| {
            previous = ticket;
            assert_eq!(s.pending_ticket(false), Some(ticket));
            assert_eq!(s.pending_ticket(true), None);
            assert!(!s.approve(ticket)); // review has not reached its last page
            assert!(s.arm(ticket));
            assert!(s.approve(ticket));
            assert!(!s.approve(ticket));
            assert!(!s.arm(ticket));
        },
        || Ok(()),
    )
    .unwrap();
    assert!(s.pending_ticket(true).is_none());
    assert!(s
        .request_approval(
            |ticket| {
                assert!(!s.arm(previous));
                assert!(s.arm(ticket));
                assert!(!s.approve(previous));
                s.stop();
                assert!(!s.approve(ticket));
            },
            || Ok(())
        )
        .is_err());
    assert!(s.review.lock().unwrap().is_none());
}

#[test]
fn stop_during_final_target_check_revokes_an_already_accepted_review() {
    let s = Session::new();
    let result = s.request_approval(
        |ticket| {
            assert!(s.arm(ticket));
            assert!(s.approve(ticket));
        },
        || {
            s.stop();
            Ok(())
        },
    );
    assert!(result.is_err());
    assert!(s.review.lock().unwrap().is_none());
}

#[test]
fn rejected_target_check_retires_the_ticket_before_returning() {
    let s = Session::new();
    let mut old = 0;
    let result = s.request_approval(
        |ticket| {
            old = ticket;
            assert!(s.arm(ticket));
        },
        || Err("Changed".into()),
    );
    assert_eq!(result, Err("Changed".into()));
    assert!(!s.approve(old));
    assert!(s.review.lock().unwrap().is_none());
}

#[test]
fn approval_received_during_a_check_needs_a_fresh_check() {
    let s = Session::new();
    let result = s.request_approval(
        |ticket| assert!(s.arm(ticket)),
        || {
            if let Some(ticket) = s.pending_ticket(true) {
                assert!(s.approve(ticket));
                Ok(())
            } else {
                Err("Changed after approval".into())
            }
        },
    );
    assert_eq!(result, Err("Changed after approval".into()));
}

#[test]
fn expired_session_cannot_start_or_finish_review() {
    let mut s = Session::new();
    s.deadline = Instant::now();
    assert!(s
        .request_approval(|_| panic!("Late prompt"), || Ok(()))
        .is_err());
    let s = Session::new();
    let result = s.request_approval(
        |ticket| {
            assert!(s.arm(ticket));
            s.review.lock().unwrap().as_mut().unwrap().deadline = Instant::now();
            assert!(!s.approve(ticket));
        },
        || panic!("Expired prompt"),
    );
    assert!(result.is_err());
}

#[test]
fn stop_can_revoke_approval_while_a_worker_is_checking_focus() {
    use std::sync::mpsc::sync_channel;
    let s = Session::new();
    let (started, checking) = sync_channel(0);
    let (release, blocked) = sync_channel(0);
    std::thread::scope(|workers| {
        let session = &s;
        let worker = workers.spawn(move || {
            session.request_approval(
                |ticket| assert!(session.arm(ticket)),
                || {
                    started.send(()).unwrap();
                    blocked.recv_timeout(Duration::from_secs(2)).unwrap();
                    Ok(())
                },
            )
        });
        checking.recv_timeout(Duration::from_secs(2)).unwrap();
        let ticket = s.pending_ticket(true).unwrap();
        assert!(s.approve(ticket));
        s.stop();
        release.send(()).unwrap();
        assert!(worker.join().unwrap().is_err());
        assert!(s.review.lock().unwrap().is_none());
    });
}

#[test]
fn target_switch_or_stop_in_review_prevents_input() {
    for switch in [true, false] {
        let mut d = FakeDesktop {
            switch_at_review: switch,
            cancel_at_review: !switch,
            ..Default::default()
        };
        let report = run(&Session::new(), &mut d, &[key(), key()], true, |_| {});
        assert!(matches!(
            report.as_slice(),
            [Outcome::Blocked(_)] | [Outcome::Cancelled]
        ));
        assert_eq!(d.reviews, 1);
        assert!(d.sent.is_empty());
    }
}

#[test]
fn no_shell_schemes_or_malformed_chords() {
    for step in [
        ActionStep::OpenUrl("file:///etc/hosts".into()),
        ActionStep::OpenUrl("javascript:alert(1)".into()),
        ActionStep::Keystroke("cmd+unknown".into()),
        ActionStep::Wait(5001),
    ] {
        let mut d = FakeDesktop::default();
        assert!(matches!(
            run(&Session::new(), &mut d, &[step, key()], true, |_| {}).as_slice(),
            [Outcome::Blocked(_)]
        ));
        assert!(d.sent.is_empty());
    }
    for raw in [
        r#"{"shell":"ls"}"#,
        r#"{"wait":1,"type":"oops"}"#,
        r#"{"scroll":"up"}"#,
    ] {
        assert!(serde_json::from_str::<ActionStep>(raw).is_err());
    }
}

#[test]
fn literal_input_is_not_a_second_command() {
    let mut matcher = safari();
    let action:crate::voice_actions::VoiceAction=serde_json::from_str(r#"{"name":"Search","say":["search for {query}"],"when":{"app":"com.apple.Safari"},"steps":[{"keystroke":"cmd+f"},{"wait":200},{"type":"{query}"}]}"#).unwrap();
    let encoded = serde_json::to_string(&action).unwrap();
    matcher
        .actions
        .push(serde_json::from_str(&encoded).unwrap());
    for text in ["delete everything", "Café, 世界! {app}", "STOP!"] {
        let literal = ActionStep::Type(text.into());
        assert_eq!(
            plan(&matcher, &format!("type {text}"))
                .unwrap()
                .steps
                .as_slice(),
            std::slice::from_ref(&literal)
        );
        let p = plan(&matcher, &format!("search for {text}")).unwrap();
        assert_eq!(p.steps, [key(), ActionStep::Wait(200), literal]);
        assert!(!p.navigation);
    }
    assert!(!encoded.contains("delete everything"));
}

#[test]
fn capture_is_explicit_reviewed_bounded_and_never_saved() {
    for text in [
        "copy window",
        "copy display",
        "copy region 10 10 80 100",
        "record window 1 second",
        "record display 15 seconds",
    ] {
        let p = plan(&safari(), text).unwrap();
        assert!(!p.navigation);
        assert!(matches!(p.steps.as_slice(), [ActionStep::Capture { .. }]));
        assert!(serde_json::to_string(&p.steps[0]).is_err());
        let mut d = FakeDesktop {
            cancel_at_review: true,
            ..Default::default()
        };
        run(&Session::new(), &mut d, &p.steps, true, |_| {});
        assert!(d.sent.is_empty());
    }
    for text in [
        "record display -1 seconds",
        "record window 16 seconds",
        "copy region 0 0 0 10",
        "copy region 1 2 3",
    ] {
        assert!(plan(&safari(), text).is_err())
    }
}

#[test]
fn pointing_does_not_click_and_badges_are_ephemeral() {
    assert_eq!(
        plan(&safari(), "point to Search").unwrap().steps,
        [ActionStep::Mark("search".into())]
    );
    let pick = plan(&safari(), "click two").unwrap();
    assert!(!pick.navigation);
    assert_eq!(pick.steps, [ActionStep::Choose(2)]);
    assert!(serde_json::to_string(&pick.steps[0]).is_err());
    assert!(plan(&safari(), "click 49").is_err());
    assert!(plan(&safari(), "click 0").is_err());
    for text in ["click", "double click", "secondary click", "click Search"] {
        assert!(!plan(&safari(), text).unwrap().navigation);
    }
}

#[test]
fn existing_command_fixture_runs_through_reviewed_adapter() {
    let matcher = crate::tests_mcp::command_fixture(&crate::store::EarshotStore::default());
    let mut d = FakeDesktop::default();
    for phrase in ["open Notes", "save", "go to example.com"] {
        let p = plan(&matcher, phrase).unwrap();
        assert!(!p.navigation);
        assert_eq!(
            run(&Session::new(), &mut d, &p.steps, true, |_| {}),
            [Outcome::Dispatched]
        );
    }
    assert_eq!(d.reviews, 3);
    assert!(matches!(
        d.sent.as_slice(),
        [
            ActionStep::OpenApp(_),
            ActionStep::Menu(_),
            ActionStep::OpenUrl(_)
        ]
    ));
    assert!(plan(&matcher, "print").is_err());
}

#[test]
fn multiple_literals_preserve_original_spelling() {
    let mut matcher = safari();
    matcher.actions.push(serde_json::from_str(r#"{"name":"Compose","say":["write {subject} for {name}"],"steps":[{"type":"{name} — {subject}"}]}"#).unwrap());
    let p = plan(&matcher, "Write C++ & Café! for 李, Taylor.").unwrap();
    assert_eq!(
        p.steps,
        [ActionStep::Type("李, Taylor. — C++ & Café!".into())]
    );
}

#[test]
fn missing_control_stops_before_typing() {
    struct Missing;
    impl Desktop for Missing {
        fn check(&self) -> Result<(), String> {
            Ok(())
        }
        fn prepare(&mut self, step: &ActionStep, _: &Session) -> Result<(), String> {
            if matches!(step, ActionStep::WaitForControl(_)) {
                Err("Missing".into())
            } else {
                Ok(())
            }
        }
        fn review(&mut self, _: &ActionStep, _: &Session, _: usize) -> Result<(), String> {
            Ok(())
        }
        fn dispatch(&mut self, step: &ActionStep, _: &Session) -> Result<Outcome, String> {
            assert_eq!(*step, key());
            Ok(Outcome::Dispatched)
        }
    }
    let report = run(
        &Session::new(),
        &mut Missing,
        &[
            key(),
            ActionStep::WaitForControl("Search".into()),
            ActionStep::Type("delete everything".into()),
        ],
        true,
        |_| {},
    );
    assert_eq!(
        report,
        [Outcome::Dispatched, Outcome::Blocked("Missing".into())]
    );
}

#[test]
fn stop_interrupts_real_wait_without_polling_the_store() {
    use std::sync::Arc;
    struct Waiting;
    impl Desktop for Waiting {
        fn check(&self) -> Result<(), String> {
            Ok(())
        }
        fn review(&mut self, _: &ActionStep, _: &Session, _: usize) -> Result<(), String> {
            panic!("unexpected review")
        }
        fn dispatch(&mut self, _: &ActionStep, _: &Session) -> Result<Outcome, String> {
            panic!("late input")
        }
    }
    let s = Arc::new(Session::new());
    let worker = s.clone();
    let handle = std::thread::spawn(move || {
        run(
            &worker,
            &mut Waiting,
            &[ActionStep::Wait(5000), key()],
            true,
            |_| {},
        )
    });
    std::thread::sleep(Duration::from_millis(30));
    let start = Instant::now();
    s.stop();
    assert_eq!(handle.join().unwrap(), [Outcome::Cancelled]);
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[test]
fn selecting_a_phrase_pack_does_not_disable_stop_or_english() {
    assert!(plan_for(&safari(), "새 탭", 2).is_ok());
    assert!(plan_for(&safari(), "새 탭", 3).is_err());
    assert!(plan_for(&safari(), "点击一", 4).is_err());
    assert!(plan_for(&safari(), "點擊一", 4).is_ok());
    assert!(plan_for(&safari(), "点击一", 1).is_err());
    assert!(guide_for(3).contains(&"新建标签页".to_owned()));
    assert!(!guide_for(3).contains(&"새 탭".to_owned()));
    assert!(is_stop("중지"));
    assert!(is_stop("停止"));
    assert!(plan_for(&safari(), "find on page", 4).is_ok());
}

#[test]
fn pilot_number_forms_only_select_reviewed_badges() {
    for phrase in [
        "click forty-eight",
        "사십팔 번 클릭",
        "48번 클릭",
        "点击四十八",
        "點擊四十八",
        "點擊 48",
    ] {
        let p = plan(&safari(), phrase).unwrap();
        assert_eq!(p.steps, [ActionStep::Choose(48)], "{phrase}");
        assert!(!p.navigation);
    }
    for phrase in [
        "click zero",
        "click forty-nine",
        "四十九",
        "点击四十九",
        "사십구 번 클릭",
    ] {
        assert!(plan(&safari(), phrase).is_err(), "{phrase}");
    }
    for n in 1..=48 {
        for phrase in [
            format!("点击{n}"),
            format!("{n}번 클릭"),
            format!("點擊{n}"),
            format!("click {n}"),
        ] {
            assert_eq!(
                plan(&safari(), &phrase).unwrap().steps,
                [ActionStep::Choose(n)]
            );
        }
    }
    assert_eq!(
        plan(&safari(), "type 點擊四十八").unwrap().steps,
        [ActionStep::Type("點擊四十八".into())]
    );
}

#[test]
fn pilot_phrases_fall_back_without_translating_literals() {
    for text in ["이 번 클릭", "点击二", "點擊二"] {
        let p = plan(&safari(), text).unwrap();
        assert_eq!(p.steps, [ActionStep::Choose(2)]);
        assert!(!p.navigation);
    }
    assert!(is_stop("停止。"));
    assert!(is_stop("중지"));
    assert_eq!(
        plan(&safari(), "type 停止").unwrap().steps,
        [ActionStep::Type("停止".into())]
    );
    assert!(plan(&safari(), "unsupported phrase").is_err());
}

// A reproducible adapter baseline. This measures planning and the cancellation
// check, excluding AX, UI rendering, and human approval time.
#[test]
fn synthetic_command_baseline() {
    let matcher = safari();
    let mut command = Vec::new();
    let mut stop = Vec::new();
    for i in 0..200 {
        let mut desktop = FakeDesktop {
            switch_at_review: i % 2 == 1,
            ..Default::default()
        };
        let s = Session::new();
        let start = Instant::now();
        let p = plan(&matcher, "find on page").unwrap();
        run(&s, &mut desktop, &p.steps, true, |_| {});
        command.push(start.elapsed().as_nanos());
        assert_eq!(desktop.sent.len(), usize::from(i % 2 == 0));
        let start = Instant::now();
        s.stop();
        assert!(!s.active());
        stop.push(start.elapsed().as_nanos());
    }
    command.sort_unstable();
    stop.sort_unstable();
    eprintln!("Synthetic command median/p95 {} / {} ns, token invalidation {} / {} ns, target decisions 200/200",command[99],command[189],stop[99],stop[189]);
}

#[test]
fn catalog_switches_apply_to_the_resolved_command_and_preserve_saved_precedence() {
    let mut matcher = safari();
    for (phrase, group) in [
        ("tab 7", KeyGroup::Browser),
        ("새 탭", KeyGroup::Browser),
        ("press cmd+d", KeyGroup::Editing),
        ("copy", KeyGroup::Editing),
        ("page down", KeyGroup::Navigation),
    ] {
        assert_eq!(plan(&matcher, phrase).unwrap().key_group, Some(group));
    }
    let p = plan_with_scroll(&matcher, "조금 더", 2, || Some("up".into())).unwrap();
    assert_eq!(p.steps, [ActionStep::Scroll("up".into())]);
    assert!(plan(&matcher, "a little more").is_err());
    matcher.actions.push(serde_json::from_str(r#"{"name":"Test","say":["a little more","page down"],"steps":[{"keystroke":"cmd+f"}]}"#).unwrap());
    for phrase in ["a little more", "page down"] {
        let p = plan_with_scroll(&matcher, phrase, 0, || panic!("shadowed follow-up")).unwrap();
        assert_eq!(p.steps, [key()]);
        assert!(!p.navigation && p.key_group.is_none());
    }
}

#[test]
fn shortcut_rehearsal_and_practice_approval_expire_and_are_consumed_once() {
    let mut p = Practice::default();
    p.rehearse("");
    assert!(!p.shortcut_pressed());
    p.rehearse("⌥⇧ K");
    assert!(p.shortcut_pressed());
    assert!(!p.shortcut_pressed());
    p.rehearse("⌥⇧ Space");
    p.shortcut_until = Some(Instant::now());
    assert!(!p.shortcut_pressed());
    p.simulate("type delete everything");
    p.approve("different");
    assert!(p.sample.is_empty());
    p.simulate("type delete everything");
    p.review_until = Some(Instant::now());
    p.approve("delete everything");
    assert!(p.sample.is_empty());
    p.simulate("type delete everything");
    p.approve("delete everything");
    assert_eq!(p.sample, "delete everything");
    p.sample.clear();
    p.approve("delete everything");
    assert!(p.sample.is_empty());
    p.simulate("type command");
    p.simulate("stop");
    p.approve("command");
    assert!(p.sample.is_empty());
}
