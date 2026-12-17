// Only invoked for an explicitly requested sequence of scroll proposals.
// The scroll position is local evidence. It never enters model history.
use super::*;

extern "C" {
    fn earshot_scrollbar(target: *mut c_void) -> *mut c_void;
    fn earshot_scroll_position(target: *mut c_void, bar: *mut c_void) -> f64;
}

struct Scrollbar(*mut c_void);
impl Drop for Scrollbar {
    fn drop(&mut self) {
        unsafe { earshot_release(self.0) }
    }
}

pub(super) fn execute(
    s: &Session,
    target: Arc<Target>,
    commands: &[assistant::Proposal],
) -> Result<String, String> {
    if !unsafe { earshot_group(3) } {
        return Err("Navigation is disabled.".into());
    }
    let names = commands
        .iter()
        .map(assistant::Proposal::name)
        .collect::<Vec<_>>();
    let mut mac = Mac::bound(
        target.clone(),
        &format!("Model proposal · {}", names.join(" → ")),
    )?;
    let steps = commands
        .iter()
        .map(|p| p.step(&mac.bundle))
        .collect::<Result<Vec<_>, _>>()?;
    for step in &steps {
        validate(step)?;
        direction(step)?;
    }
    let bar = Scrollbar(unsafe { earshot_scrollbar(target.0) });
    if bar.0.is_null() {
        return Err("Cannot verify scrolling in this window.".into());
    }
    let mut desktop = CheckedScroll::new(&mut mac, || unsafe {
        earshot_scroll_position(target.0, bar.0)
    });
    let report = run(s, &mut desktop, &steps, true, |r| show_progress(s.id, r));
    Ok(summarize(&report))
}

fn direction(step: &ActionStep) -> Result<(bool, bool), String> {
    if let ActionStep::Keystroke(key) = step {
        match key.as_str() {
            "pageup" => return Ok((false, false)),
            "pagedown" => return Ok((true, false)),
            "home" => return Ok((false, true)),
            "end" => return Ok((true, true)),
            _ => {}
        }
    }
    Err("Unexpected scroll action.".into())
}

struct CheckedScroll<'a, D, P> {
    inner: &'a mut D,
    probe: P,
    position: Option<f64>,
    down: bool,
    to_edge: bool,
}
impl<'a, D: Desktop, P: Fn() -> f64> CheckedScroll<'a, D, P> {
    fn new(inner: &'a mut D, probe: P) -> Self {
        Self {
            inner,
            probe,
            position: None,
            down: false,
            to_edge: false,
        }
    }

    fn sample(&self) -> Result<f64, String> {
        self.inner.check()?;
        let value = (self.probe)();
        if !(0.0..=1.0).contains(&value) {
            return Err("Scroll control changed or unavailable.".into());
        }
        Ok(value)
    }

    fn at_edge(&self, value: f64) -> bool {
        value == if self.down { 1.0 } else { 0.0 }
    }

    fn verify(&mut self, session: &Session) -> Result<(), String> {
        let start = self.position.ok_or("Missing scroll position.")?;
        let mut previous = start;
        let mut stable = 0;
        let deadline = Instant::now() + Duration::from_millis(1500);
        for _ in 0..30 {
            self.inner.wait(session, 50);
            if !session.active() {
                return Err("Stopped.".into());
            }
            let value = self.sample()?;
            if !session.active() || Instant::now() >= deadline {
                break;
            }
            if (self.down && value < previous) || (!self.down && value > previous) {
                return Err("Unexpected scroll direction.".into());
            }
            if value != start && value == previous && (!self.to_edge || self.at_edge(value)) {
                stable += 1;
                if stable == 3 {
                    self.position = Some(value);
                    return Ok(());
                }
            } else {
                stable = 0;
            }
            previous = value;
        }
        Err("Could not confirm scrolling. Sequence ended.".into())
    }
}

impl<D: Desktop, P: Fn() -> f64> Desktop for CheckedScroll<'_, D, P> {
    fn check(&self) -> Result<(), String> {
        if Some(self.sample()?) != self.position {
            return Err("Scroll position changed during review.".into());
        }
        Ok(())
    }
    fn prepare(&mut self, step: &ActionStep, s: &Session) -> Result<(), String> {
        (self.down, self.to_edge) = direction(step)?;
        self.inner.prepare(step, s)?;
        let now = self.sample()?;
        if self.position.is_some_and(|last| last != now) || self.at_edge(now) {
            return Err("Scroll position changed or already at the requested edge.".into());
        }
        self.position = Some(now);
        Ok(())
    }
    fn review(&mut self, step: &ActionStep, s: &Session, index: usize) -> Result<(), String> {
        self.inner.review(step, s, index)
    }
    fn dispatch(&mut self, step: &ActionStep, s: &Session) -> Result<Outcome, String> {
        let result = self.inner.dispatch(step, s)?;
        if !matches!(result, Outcome::Dispatched | Outcome::Completed) {
            return Ok(result);
        }
        Ok(match self.verify(s) {
            Ok(()) => Outcome::Completed,
            Err(reason) => Outcome::Unverified(reason),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Fixture<'a> {
        pos: &'a Cell<f64>,
        changes: std::collections::VecDeque<f64>,
        reviews: Vec<usize>,
        sent: usize,
        change_during_review: bool,
        cancel: bool,
        change_focus: bool,
    }
    impl Desktop for Fixture<'_> {
        fn check(&self) -> Result<(), String> {
            if self.change_focus && self.sent > 0 {
                Err("Focus changed".into())
            } else {
                Ok(())
            }
        }
        fn review(&mut self, _: &ActionStep, _: &Session, i: usize) -> Result<(), String> {
            self.reviews.push(i);
            if self.change_during_review {
                self.pos.set(0.3);
            }
            Ok(())
        }
        fn dispatch(&mut self, _: &ActionStep, _: &Session) -> Result<Outcome, String> {
            self.sent += 1;
            Ok(Outcome::Dispatched)
        }
        fn wait(&mut self, s: &Session, _: u64) {
            if self.cancel {
                s.stop();
            }
            if let Some(next) = self.changes.pop_front() {
                self.pos.set(next);
            }
        }
    }
    fn exercise(
        samples: &[f64],
        setup: impl FnOnce(&mut Fixture),
        expected_reviews: &[usize],
        expected_inputs: usize,
    ) -> Vec<Outcome> {
        let pos = Cell::new(0.2);
        let mut fixture = Fixture {
            pos: &pos,
            changes: samples.iter().copied().collect(),
            reviews: vec![],
            sent: 0,
            change_during_review: false,
            cancel: false,
            change_focus: false,
        };
        setup(&mut fixture);
        let mut d = CheckedScroll::new(&mut fixture, || pos.get());
        let steps = ["pagedown", "home", "end"].map(|s| ActionStep::Keystroke(s.into()));
        let result = run(&Session::new(), &mut d, &steps, true, |_| {});
        assert_eq!(fixture.sent, expected_inputs);
        assert_eq!(fixture.reviews, expected_reviews);
        result
    }
    #[test]
    fn requires_stable_motion_and_new_approval_for_every_step() {
        let report = exercise(
            &[0.2, 0.3, 0.4, 0.4, 0.4, 0.4, 0.1, 0., 0., 0., 0., 1.],
            |_| {},
            &[0, 1, 2],
            3,
        );
        assert_eq!(
            report,
            [Outcome::Completed, Outcome::Completed, Outcome::Completed]
        );
        let report = exercise(&[0.4, 0.4, 0.4, 0.4, 0.1], |_| {}, &[0, 1], 2);
        assert!(matches!(
            &report[..],
            [Outcome::Completed, Outcome::Unverified(_)]
        ));
    }
    #[test]
    fn never_retries_an_uncertain_effect_or_advances_after_stop() {
        for samples in [&[][..], &[0.2], &[0.3, 0.25], &[0.1], &[f64::NAN], &[1.1]] {
            assert!(matches!(
                &exercise(samples, |_| {}, &[0], 1)[..],
                [Outcome::Unverified(_)]
            ));
        }
        for setup in [
            |f: &mut Fixture| f.cancel = true,
            |f: &mut Fixture| f.change_focus = true,
        ] {
            assert!(matches!(
                &exercise(&[0.5], setup, &[0], 1)[..],
                [Outcome::Unverified(_)]
            ));
        }
    }
    #[test]
    fn drift_and_boundaries_block_before_input() {
        assert!(matches!(
            &exercise(&[], |f| f.change_during_review = true, &[0], 0)[..],
            [Outcome::Blocked(_)]
        ));
        for initial in [1., f64::NAN, -0.1] {
            assert!(matches!(
                &exercise(&[], |f| f.pos.set(initial), &[], 0)[..],
                [Outcome::Blocked(_)]
            ));
        }
    }
}
