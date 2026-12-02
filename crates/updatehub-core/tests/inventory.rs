//! Inventory of installed apps: classification and the exact-name version hint.

use chrono::{TimeZone, Utc};
use std::sync::Arc;
use updatehub_core::adapters;
use updatehub_core::config::Config;
use updatehub_core::engine::Engine;
use updatehub_core::exec::{CommandOutput, MockRunner};
use updatehub_core::history::History;
use updatehub_core::inventory::{classify_app, is_registry_only, pick_hint};
use updatehub_core::usage::{Evidence, InstalledApp};

fn now() -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap()
}

fn app(name: &str, install_date: Option<&str>) -> InstalledApp {
    InstalledApp {
        name: name.into(), version: "1.0".into(), publisher: "Acme".into(), install_date: install_date.map(String::from),
        install_location: format!("C:\\Program Files\\{name}"), ..Default::default()
    }
}

fn ev(path: &str, last: &str) -> Evidence {
    Evidence { path: path.into(), count: 3, last: Some(Utc.from_utc_datetime(&chrono::NaiveDateTime::parse_from_str(last, "%Y-%m-%d %H:%M:%S").unwrap())) }
}

fn classify(a: &InstalledApp, e: &[Evidence], keep: &[String]) -> updatehub_core::inventory::InventoryApp {
    classify_app(a, e, now(), 365, keep, None, "remove it".into())
}

#[test]
fn status_follows_the_evidence() {
    let a = app("Paint Studio Pro", Some("2019-01-01"));
    let old = [ev("C:\\Program Files\\Paint Studio Pro\\paint.exe", "2024-01-05 10:00:00")];
    let recent = [ev("C:\\Program Files\\Paint Studio Pro\\paint.exe", "2026-11-20 10:00:00")];
    assert_eq!(classify(&a, &old, &[]).status, "unused");
    assert_eq!(classify(&a, &recent, &[]).status, "recent");
    assert_eq!(classify(&a, &[], &[]).status, "no_data");
    assert_eq!(classify(&a, &old, &[]).days_unused.map(|d| d > 365), Some(true));
}

#[test]
fn new_installs_and_terminal_tools_are_not_flagged_as_unused() {
    assert_eq!(classify(&app("Fresh App Suite", Some("2026-10-01")), &[], &[]).status, "new");
    assert_eq!(classify(&app("Python 3.12.1", Some("2019-01-01")), &[], &[]).status, "cli");
}

#[test]
fn kept_apps_are_marked_and_components_detected() {
    let a = app("Paint Studio Pro", None);
    assert!(classify(&a, &[], &["paintstudiopro".into()]).kept);
    assert!(!classify(&a, &[], &[]).kept);
    assert!(classify(&app("Microsoft Visual C++ 2015-2022 Redistributable", None), &[], &[]).component);
    assert!(!classify(&a, &[], &[]).component);
}

#[test]
fn managed_by_is_carried_through() {
    let a = app("Git", None);
    let r = classify_app(&a, &[], now(), 365, &[], Some(("winget".into(), "Git.Git".into())), "winget uninstall --id Git.Git".into());
    assert_eq!(r.managed_by.as_deref(), Some("winget"));
    assert_eq!(r.package_id.as_deref(), Some("Git.Git"));
}

#[test]
fn registry_only_ids_are_not_package_ids() {
    assert!(is_registry_only("ARP\\Machine\\X86\\qBittorrent"));
    assert!(is_registry_only("MSIX\\Foo_1.0_x64__abc"));
    assert!(!is_registry_only("Git.Git"));
}

// What `winget search --name qBittorrent --exact` returns: the exact-name package only.
const SEARCH_ONE: &str = "\
Name        Id                      Version Source
--------------------------------------------------
qBittorrent qBittorrent.qBittorrent 5.3.1   winget
";

const SEARCH_AMBIGUOUS: &str = "\
Name        Id                      Version Source
--------------------------------------------------
qBittorrent qBittorrent.qBittorrent 5.3.1   winget
qBittorrent other.qBittorrent       9.9.9   winget
";

#[test]
fn hint_requires_exactly_one_exact_name_match_and_a_newer_version() {
    let p = "The qBittorrent project";
    let h = pick_hint("qBittorrent", "5.0.4", p, SEARCH_ONE).expect("hint");
    assert_eq!((h.0.as_str(), h.2.as_str()), ("qBittorrent.qBittorrent", "5.3.1"));
    assert!(pick_hint("QBITTORRENT", "5.0.4", p, SEARCH_ONE).is_some(), "case-insensitive name");
    assert!(pick_hint("qBittorrent", "5.3.1", p, SEARCH_ONE).is_none(), "same version: nothing to hint");
    assert!(pick_hint("qBittorrent", "6.0.0", p, SEARCH_ONE).is_none(), "installed is newer");
    assert!(pick_hint("qBittorrent", "5.0.4", p, SEARCH_AMBIGUOUS).is_none(), "two different packages: ambiguous");
    assert!(pick_hint("Something Else", "1.0", p, SEARCH_ONE).is_none(), "different name");
    assert!(pick_hint("qBittorrent", "", p, SEARCH_ONE).is_none(), "unknown installed version");
}

#[test]
fn a_different_publisher_with_the_same_name_gets_no_hint() {
    // Observed on a real machine: an app named like an unrelated catalogue product.
    let same_name = "\
Name      Id               Version Source
--------------------------------------
UpdateHub Nexova.UpdateHub  2.4.1   winget
";
    assert!(pick_hint("UpdateHub", "0.1.0", "Someone Else Ltd", same_name).is_none());
    assert!(pick_hint("UpdateHub", "0.1.0", "", same_name).is_none(), "no publisher: cannot verify");
    assert!(pick_hint("UpdateHub", "0.1.0", "Nexova Software", same_name).is_some());
}

#[test]
fn store_entries_without_a_real_version_get_no_hint() {
    let store = "\
Name                       Id             Version Source
--------------------------------------------------------
Bitdefender Total Security XP9K931FWBP5V5 Unknown msstore
";
    assert!(pick_hint("Bitdefender Total Security", "27.0.66.375", "Bitdefender", store).is_none());
}

#[test]
fn publisher_matching_rules() {
    use updatehub_core::inventory::publisher_matches;
    assert!(publisher_matches("The qBittorrent project", "qBittorrent.qBittorrent"));
    assert!(publisher_matches("Google LLC", "Google.AndroidStudio"));
    assert!(publisher_matches("JetBrains s.r.o.", "JetBrains.IntelliJIDEA.Community"));
    assert!(!publisher_matches("Acme", "Nexova.UpdateHub"));
    assert!(!publisher_matches("", "Google.AndroidStudio"));
}

#[test]
fn version_hints_query_by_exact_name_and_skip_unsafe_names() {
    if !cfg!(windows) {
        return; // the lookup is a winget feature
    }
    let mock = Arc::new(
        MockRunner::new().on(
            "winget search --name qBittorrent --exact --accept-source-agreements --disable-interactivity",
            CommandOutput::ok(SEARCH_ONE),
        ),
    );
    let dir = std::env::temp_dir().join(format!("updatehub-inv-{}", std::process::id()));
    let e = Engine::with_parts(adapters::all(), mock.clone(), Arc::new(History::in_memory().unwrap()), Config::default(), dir);
    let hints = e.version_hints(&[
        ("qBittorrent".into(), "5.0.4".into(), "The qBittorrent project".into()),
        ("--evil-flag".into(), "1.0".into(), "x".into()),
    ]);
    assert_eq!(hints.len(), 1, "{hints:?}");
    assert_eq!(hints[0].candidate_id, "qBittorrent.qBittorrent");
    assert!(mock.called().iter().all(|c| !c.contains("--evil-flag")), "{:?}", mock.called());
    assert!(mock.called().iter().all(|c| c.starts_with("winget search")), "hints must only search, never install");
}
