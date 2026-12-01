//! Security regression tests: untrusted input (UI rows, installed-app data) must never turn into
//! options, extra commands or spreadsheet formulas. Payloads below are harmless markers.

use std::sync::Arc;
use updatehub_core::adapters;
use updatehub_core::config::Config;
use updatehub_core::engine::{safe_token, Engine, UpgradeKind, UpgradeOpts};
use updatehub_core::exec::{CommandOutput, MockRunner};
use updatehub_core::history::History;
use updatehub_core::model::{ChangeKind, Outdated};
use updatehub_core::usage::{hint_winget, plain_name, script_path};

fn engine(mock: MockRunner) -> (Engine, Arc<MockRunner>) {
    let dir = std::env::temp_dir().join(format!("updatehub-sec-{}", std::process::id()));
    let mock = Arc::new(mock);
    (Engine::with_parts(adapters::all(), mock.clone(), Arc::new(History::in_memory().unwrap()), Config::default(), dir), mock)
}

fn row(adapter: &str, id: &str, available: &str) -> Outdated {
    Outdated {
        adapter: adapter.into(), id: id.into(), name: id.into(), current: "1.0.0".into(), available: available.into(),
        source: None, change: ChangeKind::Minor, kind: None, informational: false,
    }
}

#[test]
fn option_injection_through_ui_rows_is_refused_and_nothing_runs() {
    let (e, mock) = engine(MockRunner::new().on("npm ls -g --depth=0 --json", CommandOutput::ok("{}")));
    for (id, ver) in [
        ("--registry=http://other.invalid", "1.0.1"),
        ("left-pad", "--registry=http://other.invalid"),
        ("left-pad", "1.0.1\n--ignore-scripts=false"),
        ("", "1.0.1"),
        ("left-pad", ""),
        (" left-pad", "1.0.1"),
    ] {
        let res = e.upgrade(&[row("npm", id, ver)], UpgradeKind::Selected, UpgradeOpts::default());
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].status, "refused", "{id:?} {ver:?}");
        assert!(res[0].commands.is_empty());
    }
    assert!(mock.called().is_empty(), "no command may run for rejected rows: {:?}", mock.called());
}

#[test]
fn good_rows_still_work_next_to_bad_ones() {
    let (e, mock) = engine(
        MockRunner::new()
            .on("npm ls -g --depth=0 --json", CommandOutput::ok("{\"dependencies\":{\"typescript\":{\"version\":\"5.9.0\"}}}"))
            .on("npm install -g typescript@5.9.0", CommandOutput::ok("ok")),
    );
    let res = e.upgrade(
        &[row("npm", "--bad-option", "1.0.0"), row("npm", "typescript", "5.9.0")],
        UpgradeKind::Selected,
        UpgradeOpts::default(),
    );
    assert_eq!(res.len(), 2);
    assert!(res.iter().any(|r| r.package == "--bad-option" && r.status == "refused"));
    assert!(res.iter().any(|r| r.package == "typescript" && matches!(r.status.as_str(), "success" | "unverified")));
    assert!(mock.called().iter().all(|c| !c.contains("--bad-option")));
}

#[test]
fn real_world_ids_are_accepted() {
    for ok in ["typescript", "@types/node", "Microsoft.VisualStudioCode", "7zip.7zip", "git", "scope/pkg", "1.2.3-beta.1+build", "9NBLGGH4NNS1", "ARP\\Machine\\X64\\{ABC}"] {
        assert!(safe_token(ok), "{ok}");
    }
    for bad in ["-x", "--y", "a\nb", "a\0b", " a", "a ", &"x".repeat(301)] {
        assert!(!safe_token(bad), "{bad:?}");
    }
}

#[test]
fn powershell_module_names_cannot_break_out_of_quotes() {
    let (e, mock) = engine(MockRunner::new());
    let res = e.upgrade(&[row("psgallery", "x'; Write-Output MARKER; '", "1.0")], UpgradeKind::Selected, UpgradeOpts { dry_run: false, ignore_running: true });
    assert_ne!(res[0].status, "success");
    assert!(!mock.called().iter().any(|c| c.contains("MARKER;")), "{:?}", mock.called());
}

#[test]
fn uninstall_hint_never_contains_shell_metacharacters_from_app_data() {
    assert_eq!(hint_winget("Git.Git"), "winget uninstall --id Git.Git");
    for evil in ["x\" & MARKER & \"", "x; MARKER", "x`MARKER`", "$(MARKER)", "a|b", "a>b", "--all", "a\nb", "%PATH%", "a^b", "a'b"] {
        let h = hint_winget(evil);
        assert!(!h.contains(evil), "{evil:?} leaked into {h:?}");
        assert!(!h.contains("MARKER"), "{h}");
    }
    assert!(!plain_name("two words; here"));
    assert!(plain_name("visual-studio-code"));
}

#[test]
fn csv_cells_cannot_become_formulas() {
    let h = History::in_memory().unwrap();
    h.log_operation("npm", "=SUM(1,1)", "1", "2", "manual", "failed", "+SUM(1,1)", &[]);
    h.log_operation("npm", "@x", "1", "2", "manual", "failed", "-2+3", &[]);
    let csv = h.operations_csv(10).unwrap();
    for cell in ["\"=", "\"+", "\"-", "\"@"] {
        assert!(!csv.contains(cell), "unguarded cell starting with {cell}: {csv}");
    }
    assert!(csv.contains("\"'=SUM"));
}

#[test]
fn temp_script_names_are_unpredictable() {
    let a = script_path("t");
    std::thread::sleep(std::time::Duration::from_millis(2));
    let b = script_path("t");
    assert_ne!(a, b);
}
