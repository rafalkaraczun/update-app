use anyhow::Result;
use chrono::NaiveTime;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use updatehub_core::adapter::PackageAdapter;
use updatehub_core::adapters;
use updatehub_core::config::{Config, Mode, Rule};
use updatehub_core::engine::{Engine, UpgradeKind, UpgradeOpts};
use updatehub_core::exec::{CommandOutput, CommandRunner, CommandSpec, MockRunner};
use updatehub_core::history::History;
use updatehub_core::model::{ChangeKind, Outdated, Package};
use updatehub_core::running;

static N: AtomicUsize = AtomicUsize::new(0);

fn engine_with(adapters: Vec<Box<dyn PackageAdapter>>, mock: MockRunner, cfg: Config) -> (Engine, Arc<MockRunner>, Arc<History>) {
    let dir = std::env::temp_dir().join(format!("updatehub-cycle-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    let mock = Arc::new(mock);
    let hist = Arc::new(History::in_memory().unwrap());
    (Engine::with_parts(adapters, mock.clone(), hist.clone(), cfg, dir), mock, hist)
}

fn npm_mock(installed_version: &str) -> MockRunner {
    MockRunner::new()
        .without("winget").without("brew").without("pipx").without("uv")
        .on("npm ls -g --depth=0 --json", CommandOutput::ok(&format!("{{\"dependencies\":{{\"typescript\":{{\"version\":\"{installed_version}\"}}}}}}")))
        .on("npm outdated -g --json", CommandOutput {
            exit_code: Some(1),
            stdout: "{\"typescript\":{\"current\":\"5.8.2\",\"latest\":\"5.9.0\"}}".into(),
            ..Default::default()
        })
        .on("npm install -g typescript@5.9.0", CommandOutput::ok("ok"))
}

fn auto_cfg() -> Config {
    let mut cfg = Config::default();
    cfg.adapters.insert("npm".into(), Rule { mode: Mode::Auto, ..Rule::default() });
    cfg.schedule.auto_upgrade = true;
    cfg.schedule.allow_on_battery = true;
    cfg.schedule.allow_metered = true;
    cfg
}

fn noon() -> NaiveTime {
    NaiveTime::from_hms_opt(12, 0, 0).unwrap()
}

fn installs(m: &MockRunner) -> usize {
    m.called().iter().filter(|c| c.starts_with("npm install")).count()
}

#[test]
fn master_switch_off_means_no_auto_upgrade_even_with_auto_policy() {
    let mut cfg = auto_cfg();
    cfg.schedule.auto_upgrade = false;
    let (e, mock, _) = engine_with(adapters::all(), npm_mock("5.9.0"), cfg);
    let out = e.run_cycle(noon(), true, false);
    assert_eq!(installs(&mock), 0);
    assert!(out.auto_skipped_reason.unwrap().contains("switched off"));
    assert_eq!(out.new_updates.len(), 1, "user is still notified");
}

#[test]
fn auto_policy_upgrades_when_allowed_and_logs_origin_auto() {
    let (e, mock, hist) = engine_with(adapters::all(), npm_mock("5.9.0"), auto_cfg());
    let out = e.run_cycle(noon(), true, false);
    assert_eq!(installs(&mock), 1);
    assert_eq!(out.auto_results[0].status, "success", "{:?}", out.auto_results);
    assert!(hist.recent_operations(10).unwrap().iter().any(|o| o.origin == "auto" && o.status == "success"));
}

#[test]
fn default_notify_policy_never_auto_upgrades() {
    let mut cfg = Config::default();
    cfg.schedule.auto_upgrade = true; // master on, but policy is the default `notify`
    let (e, mock, _) = engine_with(adapters::all(), npm_mock("5.9.0"), cfg);
    let out = e.run_cycle(noon(), true, false);
    assert_eq!(installs(&mock), 0);
    assert!(out.auto_results.is_empty());
}

#[test]
fn outside_service_window_blocks_auto() {
    let mut cfg = auto_cfg();
    cfg.schedule.window_enabled = true;
    cfg.schedule.window_start = "02:00".into();
    cfg.schedule.window_end = "05:00".into();
    let (e, mock, _) = engine_with(adapters::all(), npm_mock("5.9.0"), cfg);
    let out = e.run_cycle(noon(), true, false);
    assert_eq!(installs(&mock), 0);
    assert!(out.auto_skipped_reason.unwrap().contains("service window"));
    // Inside the window it runs.
    let (e, mock, _) = engine_with(adapters::all(), npm_mock("5.9.0"), {
        let mut c = auto_cfg();
        c.schedule.window_enabled = true;
        c.schedule.window_start = "02:00".into();
        c.schedule.window_end = "05:00".into();
        c
    });
    e.run_cycle(NaiveTime::from_hms_opt(3, 0, 0).unwrap(), true, false);
    assert_eq!(installs(&mock), 1);
}

#[test]
fn major_is_never_auto_with_default_settings() {
    let mock = npm_mock("7.0.2").on("npm outdated -g --json", CommandOutput {
        exit_code: Some(1),
        stdout: "{\"typescript\":{\"current\":\"5.8.2\",\"latest\":\"7.0.2\"}}".into(),
        ..Default::default()
    });
    let (e, mock, _) = engine_with(adapters::all(), mock, auto_cfg());
    let out = e.run_cycle(noon(), true, false);
    assert_eq!(installs(&mock), 0);
    assert!(out.auto_results.is_empty());
    assert_eq!(out.actionable, 1);
}

#[test]
fn auto_false_cycle_only_checks() {
    let (e, mock, _) = engine_with(adapters::all(), npm_mock("5.9.0"), auto_cfg());
    e.run_cycle(noon(), false, false);
    assert_eq!(installs(&mock), 0);
}

#[test]
fn dry_run_cycle_runs_nothing_but_describes() {
    let (e, mock, _) = engine_with(adapters::all(), npm_mock("5.9.0"), auto_cfg());
    let out = e.run_cycle(noon(), true, true);
    assert_eq!(installs(&mock), 0);
    assert_eq!(out.auto_results[0].status, "dry-run");
    assert_eq!(out.auto_results[0].commands, vec!["npm install -g typescript@5.9.0"]);
}

#[test]
fn notifications_are_not_repeated_until_a_newer_version_appears() {
    let (e, _, _) = engine_with(adapters::all(), npm_mock("5.9.0"), Config::default());
    assert_eq!(e.run_cycle(noon(), false, false).new_updates.len(), 1);
    assert_eq!(e.run_cycle(noon(), false, false).new_updates.len(), 0);
}

#[test]
fn ignored_and_pinned_do_not_count_or_notify() {
    let mut cfg = Config::default();
    cfg.packages.insert("npm:typescript".into(), Rule { mode: Mode::Ignore, ..Rule::default() });
    let (e, _, _) = engine_with(adapters::all(), npm_mock("5.9.0"), cfg);
    let out = e.run_cycle(noon(), false, false);
    assert_eq!(out.actionable, 0);
    assert!(out.new_updates.is_empty());
}

// --- running applications ---------------------------------------------------

struct FakeGuiAdapter;
impl PackageAdapter for FakeGuiAdapter {
    fn id(&self) -> &'static str { "fake" }
    fn display_name(&self) -> &'static str { "Fake" }
    fn is_available(&self, _: &dyn CommandRunner) -> bool { true }
    fn list_installed(&self, _: &dyn CommandRunner) -> Result<Vec<Package>> {
        Ok(vec![Package { adapter: "fake".into(), id: "Google.Chrome".into(), name: "Google Chrome".into(), version: "2".into(), source: None }])
    }
    fn list_outdated(&self, _: &dyn CommandRunner) -> Result<Vec<Outdated>> { Ok(vec![]) }
    fn upgrade_commands(&self, p: &Outdated) -> Vec<CommandSpec> {
        vec![CommandSpec::new("fake", "fake-upgrade", &[&p.id])]
    }
    fn snapshot(&self, _: &dyn CommandRunner) -> Result<String> { Ok("snap".into()) }
    fn checks_running_apps(&self) -> bool { true }
}

fn chrome() -> Outdated {
    Outdated {
        adapter: "fake".into(), id: "Google.Chrome".into(), name: "Google Chrome".into(), current: "1.0.0".into(),
        available: "1.0.1".into(), source: None, change: ChangeKind::Patch, kind: None, informational: false,
    }
}

fn running_mock() -> MockRunner {
    let procs = if cfg!(windows) {
        "[{\"n\":\"chrome\",\"d\":\"Google Chrome\"}]".to_string()
    } else {
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome\n".to_string()
    };
    MockRunner::new()
        .on(&running::list_command().display(), CommandOutput::ok(&procs))
        .on("fake-upgrade Google.Chrome", CommandOutput::ok("ok"))
}

#[test]
fn running_app_is_skipped_not_killed() {
    let (e, mock, hist) = engine_with(vec![Box::new(FakeGuiAdapter)], running_mock(), Config::default());
    let res = e.upgrade(&[chrome()], UpgradeKind::Selected, UpgradeOpts::default());
    assert_eq!(res[0].status, "skipped-running", "{:?}", res[0]);
    assert!(!mock.called().iter().any(|c| c.starts_with("fake-upgrade")));
    assert_eq!(hist.recent_operations(5).unwrap()[0].status, "skipped-running");
}

#[test]
fn manual_override_upgrades_running_app() {
    let (e, mock, _) = engine_with(vec![Box::new(FakeGuiAdapter)], running_mock(), Config::default());
    let res = e.upgrade(&[chrome()], UpgradeKind::Selected, UpgradeOpts { dry_run: false, ignore_running: true });
    assert_ne!(res[0].status, "skipped-running");
    assert!(mock.called().iter().any(|c| c.starts_with("fake-upgrade")));
}

#[test]
fn auto_never_overrides_running_check() {
    let mut cfg = Config::default();
    cfg.adapters.insert("fake".into(), Rule { mode: Mode::Auto, ..Rule::default() });
    let (e, mock, _) = engine_with(vec![Box::new(FakeGuiAdapter)], running_mock(), cfg);
    let res = e.upgrade(&[chrome()], UpgradeKind::Auto, UpgradeOpts { dry_run: false, ignore_running: true });
    assert_eq!(res[0].status, "skipped-running");
    assert!(!mock.called().iter().any(|c| c.starts_with("fake-upgrade")));
}

// --- Stage 3: runtimes and elevation -----------------------------------------------------

#[test]
fn rustup_toolchain_is_never_auto_even_with_auto_policy() {
    let mut cfg = Config::default();
    cfg.adapters.insert("rustup".into(), Rule { mode: Mode::Auto, allow_major: true, ..Rule::default() });
    cfg.schedule.auto_upgrade = true;
    cfg.schedule.allow_on_battery = true;
    cfg.schedule.allow_metered = true;
    let mock = MockRunner::new().on(
        "rustup check",
        CommandOutput::ok("stable-x86_64-pc-windows-msvc - Update available : 1.100.0 (a 2026-01-01) -> 1.100.1 (b 2026-02-01)\n"),
    );
    let (e, mock, _) = engine_with(adapters::all(), mock, cfg);
    let out = e.run_cycle(noon(), true, false);
    let row = out.reports.iter().find(|r| r.id == "rustup").unwrap().outdated.first().expect("outdated row");
    assert_eq!(format!("{:?}", row.decision), "NotifyOnly", "runtime must not be Allow");
    assert!(out.auto_results.iter().all(|r| r.adapter != "rustup"));
    assert!(!mock.called().iter().any(|c| c.starts_with("rustup update")));
    // Even a direct Auto upgrade request is refused.
    let res = e.upgrade(&[Outdated {
        adapter: "rustup".into(), id: "stable-x86_64-pc-windows-msvc".into(), name: "stable".into(), current: "1.100.0".into(),
        available: "1.100.1".into(), source: None, change: ChangeKind::Patch, kind: Some("toolchain".into()), informational: false,
    }], UpgradeKind::Auto, UpgradeOpts::default());
    assert_eq!(res[0].status, "refused");
    assert!(res[0].message.contains("manual"));
}

fn choco_pkg() -> Outdated {
    Outdated {
        adapter: "choco".into(), id: "git".into(), name: "git".into(), current: "2.40.0".into(), available: "2.41.0".into(),
        source: None, change: ChangeKind::Minor, kind: None, informational: false,
    }
}

#[test]
fn admin_required_package_is_not_run_without_elevation() {
    let mock = MockRunner::new().on("choco list -r", CommandOutput::ok("git|2.41.0\n"));
    let (e, mock, _) = engine_with(adapters::all(), mock, Config::default());
    let res = e.upgrade(&[choco_pkg()], UpgradeKind::Selected, UpgradeOpts::default());
    assert_eq!(res[0].status, "needs-elevation");
    assert!(!mock.called().iter().any(|c| c.starts_with("choco upgrade")));
}

#[test]
fn admin_required_package_runs_when_app_was_started_elevated() {
    let probe = if cfg!(windows) { "net session" } else { "id -u" };
    let out = if cfg!(windows) { CommandOutput::ok("") } else { CommandOutput::ok("0\n") };
    let mock = MockRunner::new()
        .on(probe, out)
        .on("choco list -r", CommandOutput::ok("git|2.41.0\n"))
        .on("choco upgrade git --version 2.41.0 -y --no-progress", CommandOutput::ok("ok"));
    let (e, mock, _) = engine_with(adapters::all(), mock, Config::default());
    let res = e.upgrade(&[choco_pkg()], UpgradeKind::Selected, UpgradeOpts::default());
    assert_eq!(res[0].status, "success", "{:?}", res[0]);
    assert!(mock.called().iter().any(|c| c.starts_with("choco upgrade")));
}
