use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use updatehub_core::adapters;
use updatehub_core::config::Config;
use updatehub_core::engine::{Engine, UpgradeKind, UpgradeOpts};
use updatehub_core::exec::{CommandOutput, MockRunner};
use updatehub_core::history::History;
use updatehub_core::model::{ChangeKind, Outdated};

static N: AtomicUsize = AtomicUsize::new(0);

fn engine(mock: MockRunner) -> (Engine, Arc<MockRunner>, Arc<History>) {
    let dir = std::env::temp_dir().join(format!("updatehub-rb-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    let mock = Arc::new(mock);
    let hist = Arc::new(History::in_memory().unwrap());
    (Engine::with_parts(adapters::all(), mock.clone(), hist.clone(), Config::default(), dir), mock, hist)
}

fn ts(change: ChangeKind) -> Outdated {
    Outdated {
        adapter: "npm".into(), id: "typescript".into(), name: "typescript".into(), current: "5.8.2".into(),
        available: "7.0.2".into(), source: None, change, kind: None, informational: false,
    }
}

/// `npm ls` reports `installed`, so an upgrade to 7.0.2 is recorded as "unverified"
/// (allowed to roll back) and a rollback to 5.8.2 verifies successfully.
fn npm_mock() -> MockRunner {
    MockRunner::new()
        .on("npm ls -g --depth=0 --json", CommandOutput::ok("{\"dependencies\":{\"typescript\":{\"version\":\"5.8.2\"}}}"))
        .on("npm install -g typescript@7.0.2", CommandOutput::ok("ok"))
        .on("npm install -g typescript@5.8.2", CommandOutput::ok("ok"))
}

fn do_upgrade(e: &Engine) -> i64 {
    let res = e.upgrade(&[ts(ChangeKind::Major)], UpgradeKind::Selected, UpgradeOpts::default());
    assert!(matches!(res[0].status.as_str(), "success" | "unverified"), "{:?}", res[0]);
    e.history.recent_operations(10).unwrap().into_iter().find(|o| o.status == "unverified" || o.status == "success").unwrap().id
}

#[test]
fn dry_run_shows_the_exact_command_and_runs_nothing() {
    let (e, mock, _) = engine(npm_mock());
    let id = do_upgrade(&e);
    let before = mock.called().len();
    let r = e.rollback(id, true);
    assert_eq!(r.status, "dry-run");
    assert_eq!(r.commands, vec!["npm install -g typescript@5.8.2"]);
    assert_eq!(mock.called().len(), before, "dry-run executes nothing");
}

#[test]
fn rollback_snapshots_installs_previous_version_and_verifies() {
    let (e, mock, hist) = engine(npm_mock());
    let id = do_upgrade(&e);
    let n = mock.called().len();
    let r = e.rollback(id, false);
    assert_eq!(r.status, "success", "{r:?}");
    let calls = mock.called()[n..].to_vec();
    assert_eq!(calls[0], "npm ls -g --depth=0 --json", "snapshot first");
    assert_eq!(calls[1], "npm install -g typescript@5.8.2");
    let ops = hist.recent_operations(10).unwrap();
    assert!(ops.iter().any(|o| o.origin == "rollback" && o.status == "success" && o.to_version == "5.8.2"));
}

#[test]
fn cannot_roll_back_twice() {
    let (e, _, _) = engine(npm_mock());
    let id = do_upgrade(&e);
    assert_eq!(e.rollback(id, false).status, "success");
    let again = e.rollback(id, false);
    assert_eq!(again.status, "refused");
    assert!(again.message.contains("already"));
}

#[test]
fn record_only_managers_are_refused_with_a_clear_reason() {
    let (e, mock, hist) = engine(MockRunner::new());
    hist.log_operation("winget", "Git.Git", "2.54.0", "2.56.1", "manual", "success", "", &[]);
    let id = hist.recent_operations(1).unwrap()[0].id;
    let r = e.rollback(id, false);
    assert_eq!(r.status, "refused");
    assert!(r.message.contains("record only"), "{}", r.message);
    assert!(mock.called().is_empty());
}

#[test]
fn only_completed_upgrades_and_not_rollbacks_themselves() {
    let (e, _, hist) = engine(npm_mock());
    hist.log_operation("npm", "typescript", "5.8.2", "7.0.2", "manual", "failed", "x", &[]);
    let failed = hist.recent_operations(1).unwrap()[0].id;
    assert!(e.rollback_check(failed).unwrap_err().contains("completed"));
    hist.log_operation("npm", "typescript", "7.0.2", "5.8.2", "rollback", "success", "", &[]);
    let rb = hist.recent_operations(1).unwrap()[0].id;
    assert!(e.rollback_check(rb).unwrap_err().contains("itself a rollback"));
    hist.log_operation("npm", "*", "", "", "manual", "snapshot", "path", &[]);
    let snap = hist.recent_operations(1).unwrap()[0].id;
    assert!(e.rollback_check(snap).is_err());
    assert!(e.rollback_check(99999).is_err());
}

#[test]
fn failed_snapshot_aborts_rollback() {
    // Snapshot command (npm ls) has no response -> fails -> nothing is installed.
    let (e, mock, hist) = engine(MockRunner::new());
    hist.log_operation("npm", "typescript", "5.8.2", "7.0.2", "manual", "success", "", &[]);
    let id = hist.recent_operations(1).unwrap()[0].id;
    let r = e.rollback(id, false);
    assert_eq!(r.status, "failed");
    assert!(r.message.contains("snapshot"));
    assert!(!mock.called().iter().any(|c| c.starts_with("npm install")));
}

#[test]
fn admin_only_rollback_is_not_run_without_elevation() {
    let (e, mock, hist) = engine(MockRunner::new());
    hist.log_operation("choco", "git", "2.40.0", "2.41.0", "manual", "success", "", &[]);
    let id = hist.recent_operations(1).unwrap()[0].id;
    let r = e.rollback(id, false);
    assert_eq!(r.status, "needs-elevation");
    assert!(!mock.called().iter().any(|c| c.starts_with("choco install")));
    assert_eq!(e.rollback(id, true).commands, vec!["choco install git --version 2.40.0 --allow-downgrade -y --no-progress"]);
}

#[test]
fn unsafe_powershell_module_names_are_never_rolled_back() {
    let (e, mock, hist) = engine(MockRunner::new());
    hist.log_operation("psgallery", "x'; Remove-Item C:\\ -Recurse; '", "1.0", "2.0", "manual", "success", "", &[]);
    let id = hist.recent_operations(1).unwrap()[0].id;
    assert_eq!(e.rollback(id, false).status, "refused");
    assert!(mock.called().is_empty());
}

#[test]
fn rollback_capability_matches_what_adapters_declare() {
    let by_id = |id: &str| adapters::all().into_iter().find(|a| a.id() == id).unwrap();
    for ok in ["npm", "pnpm", "pipx", "uv-tool", "cargo", "gem", "composer", "choco", "psgallery"] {
        let a = by_id(ok);
        assert!(a.rollback_commands("x", "1.0").is_some(), "{ok} should support rollback");
        assert_eq!(a.rollback_support(), "reinstall-version", "{ok}");
    }
    for no in ["winget", "brew", "scoop", "mas", "rustup", "conda", "dotnet-tool"] {
        let a = by_id(no);
        assert!(a.rollback_commands("x", "1.0").is_none(), "{no} is record-only");
        assert_eq!(a.rollback_support(), "record-only", "{no}");
    }
}
