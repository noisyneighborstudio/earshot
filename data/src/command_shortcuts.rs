// The editor may use the cached names in agents_cli. Execution needs a fresh,
// unambiguous identity on each side of the physical approval.
use super::{offline, Outcome, Session};
use std::{
    io::Read,
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

const CLI: &str = "/usr/bin/shortcuts";
const MAX_LIST: u64 = 1024 * 1024;

pub(super) struct Shortcut {
    name: String,
    id: Uuid,
}

fn identify(list: &[u8], name: &str) -> Result<Uuid, String> {
    let invalid = "Cannot verify the Shortcuts list.";
    let mut found = None;
    for line in std::str::from_utf8(list).map_err(|_| invalid)?.lines() {
        let (title, id) = line
            .strip_suffix(')')
            .and_then(|s| s.rsplit_once(" ("))
            .ok_or(invalid)?;
        let id = Uuid::parse_str(id).map_err(|_| invalid)?;
        if title == name && found.replace(id).is_some() {
            return Err("Multiple Shortcuts have this name. Rename one before running.".into());
        }
    }
    found.ok_or_else(|| "Shortcut unavailable. Check the name.".into())
}

fn wait(mut child: Child, s: &Session, deadline: Instant) -> bool {
    while s.active() && Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(exit)) => return exit.success(),
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    false
}

fn lookup(cli: &Path, name: &str, s: &Session) -> Result<Uuid, String> {
    if !s.active()
        || offline()
        || name.starts_with('-')
        || name.trim().is_empty()
        || name.contains(char::is_control)
    {
        return Err("Shortcut unavailable or stopped.".into());
    }
    let error = "Cannot read Shortcuts. Check access and try again.";
    let mut child = Command::new(cli)
        .args(["list", "--show-identifiers"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| error)?;
    let output = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut data = Vec::new();
        if output.take(MAX_LIST + 1).read_to_end(&mut data).is_ok()
            && data.len() <= MAX_LIST as usize
        {
            let _ = tx.send(data);
        }
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    if !wait(child, s, deadline) {
        return Err(error.into());
    }
    // Fail closed if the listing was truncated or a descendant held stdout.
    while s.active() && Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(data) => return identify(&data, name),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    Err(error.into())
}

impl Shortcut {
    pub(super) fn resolve(name: &str, s: &Session) -> Result<Self, String> {
        if cfg!(test) || std::env::var_os("EXACT_AGENT").is_some() {
            return Err("System Shortcuts are unavailable in automated sessions.".into());
        }
        Ok(Self {
            name: name.into(),
            id: lookup(Path::new(CLI), name, s)?,
        })
    }

    pub(super) fn description(&self) -> String {
        format!(
            "Run Shortcut {:?} once\n{}\nThe Shortcut controls its own actions and may send data.",
            self.name, self.id
        )
    }

    pub(super) fn run(
        self,
        name: &str,
        s: &Session,
        check: impl FnOnce() -> Result<(), String>,
    ) -> Result<Outcome, String> {
        self.run_with(Path::new(CLI), name, s, check)
    }

    fn run_with(
        self,
        cli: &Path,
        name: &str,
        s: &Session,
        check: impl FnOnce() -> Result<(), String>,
    ) -> Result<Outcome, String> {
        if self.name != name || lookup(cli, name, s)? != self.id {
            return Err("Shortcut changed during review. Nothing started.".into());
        }
        check()?;
        if !s.active() || offline() {
            return Err("Shortcut stopped before launch.".into());
        }
        let child = Command::new(cli)
            .args(["run", &self.id.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "Cannot start Shortcut.")?;
        Ok(if wait(child, s, s.deadline) {
            Outcome::Dispatched
        } else {
            Outcome::Unverified("Shortcut may have run. Check its result before retrying.".into())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

    const ID: &str = "4A53EA5F-58AF-414E-BC87-4D4EDE84A55C";
    const OTHER: &str = "57444703-031B-4C69-BFF9-F90706F57D8D";
    const NAME: &str = "Focus (work) · 집중";

    #[test]
    fn rejects_incomplete_malformed_and_ambiguous_shortcut_lists() {
        let entry = format!("{NAME} ({ID})");
        assert_eq!(
            identify(entry.as_bytes(), NAME).unwrap(),
            Uuid::parse_str(ID).unwrap()
        );
        for text in [
            String::new(),
            format!("Other ({ID})"),
            format!("{entry}\n{NAME} ({OTHER})"),
            format!("{entry}\nBroken line"),
            format!("{NAME} (not-an-id)"),
            format!("{NAME} ({ID}"),
        ] {
            assert!(identify(text.as_bytes(), NAME).is_err());
        }
        assert!(identify(&[0xff], NAME).is_err());
        assert!(Shortcut::resolve(NAME, &Session::new()).is_err());
    }

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    impl Fixture {
        fn new() -> Self {
            let f = Self(crate::tests::temp_dir("shortcut"));
            fs::write(
                f.cli(),
                r#"#!/bin/sh
set -eu
cd "${0%/*}"
case "$1" in
    list)
        test "$#" -eq 2 && test "$2" = --show-identifiers || exit 1
        if test -f stall-list; then touch listing; exec /bin/sleep 15; fi
        cat list
        if test -f fail-list; then exit 1; fi
        ;;
    run)
        test "$#" -eq 2 || exit 1
        echo "$2" >> runs
        if test -f stall-run; then exec /bin/sleep 15; fi
        if test -f fail-run; then exit 1; fi
        ;;
    *) exit 1 ;;
esac
"#,
            )
            .unwrap();
            fs::set_permissions(f.cli(), fs::Permissions::from_mode(0o700)).unwrap();
            f.list(ID);
            f
        }
        fn cli(&self) -> PathBuf {
            self.0.join("synthetic shortcuts")
        }
        fn list(&self, id: &str) {
            fs::write(self.0.join("list"), format!("{NAME} ({id})\n")).unwrap();
        }
        fn bind(&self, s: &Session) -> Shortcut {
            Shortcut {
                name: NAME.into(),
                id: lookup(&self.cli(), NAME, s).unwrap(),
            }
        }
        fn runs(&self) -> String {
            fs::read_to_string(self.0.join("runs")).unwrap_or_default()
        }
    }

    #[test]
    fn shortcut_rechecks_identity_target_and_stop_before_running_by_id() {
        let f = Fixture::new();
        let s = Session::new();
        let approved = f.bind(&s);
        f.list(OTHER);
        assert!(approved.run_with(&f.cli(), NAME, &s, || Ok(())).is_err());
        assert!(f
            .bind(&s)
            .run_with(&f.cli(), NAME, &s, || Err("Clipboard changed".into()))
            .is_err());
        let prepared = f.bind(&s);
        assert!(prepared
            .run_with(&f.cli(), NAME, &s, || {
                s.stop();
                Ok(())
            })
            .is_err());
        assert!(f.runs().is_empty());

        let s = Session::new();
        let approved = f.bind(&s);
        assert_eq!(
            approved.run_with(&f.cli(), NAME, &s, || Ok(())).unwrap(),
            Outcome::Dispatched
        );
        assert_eq!(f.runs(), format!("{}\n", OTHER.to_lowercase()));
        fs::write(f.0.join("fail-list"), "").unwrap();
        assert!(lookup(&f.cli(), NAME, &s).is_err());
    }

    #[test]
    fn stop_interrupts_both_discovery_and_an_already_started_shortcut() {
        for discovery in [true, false] {
            let f = Fixture::new();
            let s = Session::new();
            let bound = f.bind(&s);
            let (stall, marker) = if discovery {
                ("stall-list", "listing")
            } else {
                ("stall-run", "runs")
            };
            fs::write(f.0.join(stall), "").unwrap();
            thread::scope(|group| {
                let worker = group.spawn(|| bound.run_with(&f.cli(), NAME, &s, || Ok(())));
                let deadline = Instant::now() + Duration::from_secs(3);
                while !f.0.join(marker).exists() && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(10));
                }
                s.stop();
                let start = Instant::now();
                let result = worker.join().unwrap();
                assert!(start.elapsed() < Duration::from_secs(1));
                assert!(f.0.join(marker).exists());
                if discovery {
                    assert!(result.is_err() && f.runs().is_empty());
                } else {
                    assert!(matches!(result, Ok(Outcome::Unverified(_))));
                    assert_eq!(f.runs().lines().count(), 1);
                }
            });
        }
    }

    #[test]
    fn shortcut_exit_failure_has_an_uncertain_effect() {
        let f = Fixture::new();
        let s = Session::new();
        fs::write(f.0.join("fail-run"), "").unwrap();
        let result = f.bind(&s).run_with(&f.cli(), NAME, &s, || Ok(()));
        assert!(matches!(result, Ok(Outcome::Unverified(_))));
        assert_eq!(f.runs().lines().count(), 1);
    }
}
