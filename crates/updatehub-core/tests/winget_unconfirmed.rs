//! `winget list` can show an "Available" version that `winget upgrade` does not offer
//! (observed with qBittorrent: several catalogue packages share one product code).
//! Such rows must be shown as info-only and never be upgradable.

use std::sync::Arc;
use updatehub_core::adapter::PackageAdapter;
use updatehub_core::adapters::winget::{self, Winget, UNCONFIRMED};
use updatehub_core::config::Config;
use updatehub_core::engine::{Engine, UpgradeKind, UpgradeOpts};
use updatehub_core::exec::{CommandOutput, MockRunner};
use updatehub_core::history::History;

// Shape and values taken from a real `winget list` / `winget upgrade` on the dev machine.
const LIST: &str = "\
Name        Id                                   Version Available Source
-------------------------------------------------------------------------
qBittorrent c0re100.qBittorrent-Enhanced-Edition 5.0.4   5.3.1.10  winget
Git         Git.Git                              2.54.0  2.56.1    winget
Notepad     Local.Notepad                        1.0
";

const UPGRADE: &str = "\
Name Id      Version Available Source
-------------------------------------
Git  Git.Git 2.54.0  2.56.1    winget
1 upgrades available.
";

#[test]
fn list_only_rows_become_unconfirmed_info_rows() {
    let confirmed = winget::parse_outdated(UPGRADE);
    assert_eq!(confirmed.len(), 1);
    let extra = winget::unconfirmed(LIST, &confirmed);
    assert_eq!(extra.len(), 1, "{extra:?}");
    assert_eq!(extra[0].id, "c0re100.qBittorrent-Enhanced-Edition");
    assert!(extra[0].informational);
    assert_eq!(extra[0].kind.as_deref(), Some(UNCONFIRMED));
}

#[test]
fn confirmed_rows_are_not_duplicated() {
    let confirmed = winget::parse_outdated(UPGRADE);
    assert!(winget::unconfirmed(UPGRADE, &confirmed).is_empty());
}

#[test]
fn list_outdated_merges_both_sources() {
    let mock = MockRunner::new()
        .on("winget upgrade --accept-source-agreements --disable-interactivity", CommandOutput::ok(UPGRADE))
        .on("winget list --accept-source-agreements --disable-interactivity", CommandOutput::ok(LIST));
    let out = Winget.list_outdated(&mock).unwrap();
    assert_eq!(out.len(), 2);
    assert!(out.iter().any(|o| o.id == "Git.Git" && !o.informational));
    assert!(out.iter().any(|o| o.id.starts_with("c0re100") && o.informational));
}

#[test]
fn a_failing_list_call_changes_nothing() {
    let mock = MockRunner::new().on("winget upgrade --accept-source-agreements --disable-interactivity", CommandOutput::ok(UPGRADE));
    let out = Winget.list_outdated(&mock).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].id, "Git.Git");
}

#[test]
fn unconfirmed_rows_can_never_be_upgraded() {
    let mock = Arc::new(
        MockRunner::new()
            .on("winget upgrade --accept-source-agreements --disable-interactivity", CommandOutput::ok(UPGRADE))
            .on("winget list --accept-source-agreements --disable-interactivity", CommandOutput::ok(LIST)),
    );
    let dir = std::env::temp_dir().join(format!("updatehub-unconf-{}", std::process::id()));
    let e = Engine::with_parts(vec![Box::new(Winget)], mock.clone(), Arc::new(History::in_memory().unwrap()), Config::default(), dir);
    let row = winget::unconfirmed(LIST, &winget::parse_outdated(UPGRADE)).remove(0);
    let res = e.upgrade(&[row], UpgradeKind::Selected, UpgradeOpts::default());
    assert_eq!(res[0].status, "refused");
    assert!(res[0].commands.is_empty());
    let calls = mock.called();
    assert!(calls.iter().all(|c| !c.starts_with("winget upgrade") && !c.starts_with("winget export")), "{calls:?}");
}
