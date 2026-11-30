use std::sync::Arc;
use updatehub_core::adapters;
use updatehub_core::config::{Config, Mode, Rule};
use updatehub_core::engine::{AdapterState, Engine, UpgradeKind, UpgradeOpts};
use updatehub_core::exec::{CommandOutput, MockRunner};
use updatehub_core::history::History;
use updatehub_core::model::{ChangeKind, Outdated};

fn engine(mock: MockRunner, cfg: Config) -> (Engine, Arc<MockRunner>, Arc<History>) {
    let mock = Arc::new(mock);
    let history = Arc::new(History::in_memory().unwrap());
    let dir = std::env::temp_dir().join(format!("updatehub-test-{}-{:?}", std::process::id(), std::thread::current().id()));
    let e = Engine::with_parts(adapters::all(), mock.clone(), history.clone(), cfg, dir);
    (e, mock, history)
}

fn npm_pkg(change: ChangeKind) -> Outdated {
    Outdated {
        adapter: "npm".into(), id: "typescript".into(), name: "typescript".into(),
        current: "5.8.2".into(), available: "7.0.2".into(), source: None, change,
        kind: None, informational: false,
    }
}

#[test]
fn missing_tools_are_greyed_out_not_errors() {
    let mut mock = MockRunner::new();
    for p in ["winget", "brew", "npm", "pipx", "uv", "choco", "scoop", "powershell.exe", "mas", "rustup", "cargo", "conda", "mamba", "dotnet", "gem", "pnpm", "composer"] {
        mock = mock.without(p);
    }
    let (e, _, _) = engine(mock, Config::default());
    let reports = e.check_all();
    assert_eq!(reports.len(), updatehub_core::adapters::all().len());
    for r in reports {
        assert!(matches!(r.state, AdapterState::Unavailable | AdapterState::Unsupported), "{}", r.id);
        assert!(r.error.is_none());
    }
}

#[test]
fn check_reports_npm_outdated_with_policy() {
    let mock = MockRunner::new()
        .without("winget").without("brew").without("pipx").without("uv")
        .on("npm ls -g --depth=0 --json", CommandOutput::ok("{\"dependencies\":{\"typescript\":{\"version\":\"5.8.2\"}}}"))
        .on("npm outdated -g --json", CommandOutput {
            exit_code: Some(1),
            stdout: "{\"typescript\":{\"current\":\"5.8.2\",\"latest\":\"7.0.2\"}}".into(),
            ..Default::default()
        });
    let (e, _, _) = engine(mock, Config::default());
    let reports = e.check_all();
    let npm = reports.iter().find(|r| r.id == "npm").unwrap();
    assert!(matches!(npm.state, AdapterState::Ok));
    assert_eq!(npm.outdated.len(), 1);
    assert_eq!(npm.installed, Some(1));
    assert_eq!(npm.outdated[0].mode, Mode::Notify, "default policy is notify");
}

#[test]
fn dry_run_runs_nothing_and_shows_exact_command() {
    let (e, mock, _) = engine(MockRunner::new(), Config::default());
    let res = e.upgrade(&[npm_pkg(ChangeKind::Major)], UpgradeKind::Selected, dry());
    assert_eq!(res[0].status, "dry-run");
    assert_eq!(res[0].commands, vec!["npm install -g typescript@7.0.2"]);
    assert!(mock.called().is_empty(), "dry-run must not execute any command");
}

#[test]
fn safe_upgrade_refuses_major_without_running_anything() {
    let (e, mock, hist) = engine(MockRunner::new(), Config::default());
    let res = e.upgrade(&[npm_pkg(ChangeKind::Major)], UpgradeKind::Safe, live());
    assert_eq!(res[0].status, "refused");
    assert!(mock.called().is_empty());
    assert_eq!(hist.recent_operations(10).unwrap()[0].status, "refused");
}

#[test]
fn pinned_package_is_not_upgraded_even_manually() {
    let mut cfg = Config::default();
    cfg.packages.insert("npm:typescript".into(), Rule { mode: Mode::Pin, ..Rule::default() });
    let (e, mock, _) = engine(MockRunner::new(), cfg);
    let res = e.upgrade(&[npm_pkg(ChangeKind::Patch)], UpgradeKind::Selected, live());
    assert_eq!(res[0].status, "refused");
    assert!(mock.called().is_empty());
}

#[test]
fn failed_snapshot_aborts_upgrade() {
    // No response registered for the snapshot command -> mock fails it.
    let (e, mock, _) = engine(MockRunner::new(), Config::default());
    let res = e.upgrade(&[npm_pkg(ChangeKind::Minor)], UpgradeKind::Selected, live());
    assert_eq!(res[0].status, "failed");
    assert!(res[0].message.contains("snapshot"));
    assert!(!mock.called().iter().any(|c| c.starts_with("npm install")));
}

#[test]
fn successful_upgrade_snapshots_then_installs_then_verifies() {
    let mock = MockRunner::new()
        .on("npm ls -g --depth=0 --json", CommandOutput::ok("{\"dependencies\":{\"typescript\":{\"version\":\"7.0.2\"}}}"))
        .on("npm install -g typescript@7.0.2", CommandOutput::ok("added 1 package"));
    let (e, mock, hist) = engine(mock, Config::default());
    let res = e.upgrade(&[npm_pkg(ChangeKind::Major)], UpgradeKind::Selected, live());
    assert_eq!(res[0].status, "success", "{:?}", res[0]);
    let calls = mock.called();
    assert_eq!(calls[0], "npm ls -g --depth=0 --json"); // snapshot first
    assert_eq!(calls[1], "npm install -g typescript@7.0.2");
    let ops = hist.recent_operations(10).unwrap();
    assert!(ops.iter().any(|o| o.status == "success" && o.to_version == "7.0.2"));
}

#[test]
fn csv_export_escapes_quotes() {
    let h = History::in_memory().unwrap();
    h.log_operation("npm", "x", "1", "2", "manual", "failed", "said \"no\"", &[]);
    let csv = h.operations_csv(10).unwrap();
    assert!(csv.contains("\"said \"\"no\"\"\""));
}

fn dry() -> UpgradeOpts {
    UpgradeOpts { dry_run: true, ignore_running: false }
}
fn live() -> UpgradeOpts {
    UpgradeOpts::default()
}
