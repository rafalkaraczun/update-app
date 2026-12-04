//! Failure messages, and one change at a time per package manager.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use updatehub_core::adapters;
use updatehub_core::config::Config;
use updatehub_core::engine::{failure_text, Engine, UpgradeKind, UpgradeOpts};
use updatehub_core::exec::{CommandOutput, CommandRunner, CommandSpec};
use updatehub_core::history::History;
use updatehub_core::model::{ChangeKind, Outdated};

fn failed(stderr: &str) -> CommandOutput {
    CommandOutput { exit_code: Some(1), stderr: stderr.into(), ..Default::default() }
}

#[test]
fn warnings_before_the_error_are_dropped() {
    let m = failure_text(&failed("Warning: unsupported platform\nWarning: taps not trusted\nError: meson: boom"));
    assert_eq!(m, "exit Some(1): Error: meson: boom");
}

#[test]
fn a_homebrew_lock_is_explained() {
    let m = failure_text(&failed(
        "Warning: x\nError: meson: A `brew upgrade --formula meson` process has already locked /usr/local/Cellar/ninja.",
    ));
    assert!(m.contains("another Homebrew process is still working"), "{m}");
    assert!(m.contains("/usr/local/Cellar/ninja"), "{m}");
    assert!(!m.contains("Warning"), "{m}");
}

#[test]
fn without_an_error_line_everything_is_kept() {
    assert_eq!(failure_text(&failed("npm ERR! one\ntwo\n")), "exit Some(1): npm ERR! one\ntwo");
    let t = CommandOutput { timed_out: true, ..Default::default() };
    assert_eq!(failure_text(&t), "timeout");
}

/// Counts how many upgrade commands run at the same moment.
#[derive(Default)]
struct Overlap {
    now: AtomicUsize,
    most: AtomicUsize,
}

impl CommandRunner for Overlap {
    fn exists(&self, _program: &str) -> bool {
        true
    }
    fn run(&self, spec: &CommandSpec) -> CommandOutput {
        if spec.args.first().map(String::as_str) == Some("install") {
            let n = self.now.fetch_add(1, Ordering::SeqCst) + 1;
            self.most.fetch_max(n, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(100));
            self.now.fetch_sub(1, Ordering::SeqCst);
        }
        CommandOutput::ok("{\"dependencies\":{}}")
    }
}

#[test]
fn two_runs_never_change_the_same_manager_at_once() {
    let runner = Arc::new(Overlap::default());
    let dir = std::env::temp_dir().join(format!("updatehub-test-overlap-{}", std::process::id()));
    let engine = Engine::with_parts(
        adapters::all(),
        runner.clone(),
        Arc::new(History::in_memory().unwrap()),
        Config::default(),
        dir.clone(),
    );
    let pkg = |id: &str| Outdated {
        adapter: "npm".into(), id: id.into(), name: id.into(), current: "1.0.0".into(),
        available: "1.0.1".into(), source: None, change: ChangeKind::Patch, kind: None, informational: false,
    };
    std::thread::scope(|s| {
        for id in ["one", "two", "three"] {
            let (engine, p) = (&engine, pkg(id));
            s.spawn(move || {
                let opts = UpgradeOpts { dry_run: false, ignore_running: true };
                engine.upgrade(&[p], UpgradeKind::Selected, opts)
            });
        }
    });
    assert_eq!(runner.most.load(Ordering::SeqCst), 1);
    let _ = std::fs::remove_dir_all(dir);
}
