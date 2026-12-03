use updatehub_core::history::History;
use updatehub_core::ledger::*;

fn item(name: &str, version: &str) -> SoftwareItem {
    SoftwareItem { item: name.into(), name: name.into(), version: version.into(), publisher: String::new() }
}

fn ok(source: &str, items: Vec<SoftwareItem>) -> SourceScan {
    SourceScan { source: source.into(), result: Ok(items) }
}

fn failed(source: &str) -> SourceScan {
    SourceScan { source: source.into(), result: Err("boom".into()) }
}

fn query(text: &str) -> SoftwareQuery {
    SoftwareQuery { text: text.into(), ..Default::default() }
}

#[test]
fn old_versions_are_kept_with_their_period() {
    let h = History::in_memory().unwrap();
    h.record_software(&[ok("npm", vec![item("left-pad", "1.0.0")])], "2026-01-01T10:00:00+00:00").unwrap();
    h.record_software(&[ok("npm", vec![item("left-pad", "1.0.0")])], "2026-02-01T10:00:00+00:00").unwrap();
    let s = h.record_software(&[ok("npm", vec![item("left-pad", "1.3.0")])], "2026-03-01T10:00:00+00:00").unwrap();
    assert_eq!((s.added, s.removed, s.present), (1, 1, 1));

    let rows = h.search_software(&query("LEFT")).unwrap();
    assert_eq!(rows.len(), 2);
    let old = rows.iter().find(|r| r.version == "1.0.0").unwrap();
    assert_eq!(old.first_seen, "2026-01-01T10:00:00+00:00");
    assert_eq!(old.last_seen, "2026-02-01T10:00:00+00:00");
    assert_eq!(old.removed_at.as_deref(), Some("2026-03-01T10:00:00+00:00"));

    let now = h.search_software(&SoftwareQuery { present_only: true, ..Default::default() }).unwrap();
    assert_eq!(now.len(), 1);
    assert_eq!(now[0].version, "1.3.0");
}

#[test]
fn going_back_to_a_version_starts_a_new_period() {
    let h = History::in_memory().unwrap();
    for (v, ts) in [("1", "a"), ("2", "b"), ("1", "c")] {
        h.record_software(&[ok("npm", vec![item("x", v)])], ts).unwrap();
    }
    assert_eq!(h.search_software(&query("x")).unwrap().len(), 3);
}

#[test]
fn several_versions_side_by_side_are_separate_rows() {
    let h = History::in_memory().unwrap();
    let s = h.record_software(&[ok("gem", vec![item("rake", "12.0"), item("rake", "13.0"), item("rake", "13.0")])], "a").unwrap();
    assert_eq!(s.present, 2);
}

#[test]
fn a_failed_or_missing_source_never_marks_anything_removed() {
    let h = History::in_memory().unwrap();
    h.record_software(&[ok("npm", vec![item("x", "1")]), ok("apps", vec![item("y", "2")])], "a").unwrap();
    let s = h.record_software(&[failed("npm")], "b").unwrap();
    assert_eq!(s.removed, 0);
    assert_eq!(s.failed, vec!["npm".to_string()]);
    assert!(h.search_software(&query("")).unwrap().iter().all(|r| r.removed_at.is_none()));
    let npm = h.software_sources().unwrap().into_iter().find(|s| s.source == "npm").unwrap();
    assert_eq!(npm.last_ok.as_deref(), Some("a"));
    assert_eq!(npm.error.as_deref(), Some("boom"));
}

#[test]
fn a_successful_empty_scan_of_a_package_manager_marks_removal() {
    let h = History::in_memory().unwrap();
    h.record_software(&[ok("npm", vec![item("x", "1")])], "a").unwrap();
    assert_eq!(h.record_software(&[ok("npm", vec![])], "b").unwrap().removed, 1);
}

#[test]
fn version_comparison_prefers_unsure_over_hiding() {
    assert_eq!(is_below("1.9", "1.10"), Match::Yes);
    assert_eq!(is_below("1.10", "1.10"), Match::No);
    assert_eq!(is_below("1.10.0", "1.10"), Match::No);
    assert_eq!(is_below("2.0", "1.10"), Match::No);
    assert_eq!(is_below("v20.11.0", "20.12"), Match::Yes);
    assert_eq!(is_below("24.09 (x64)", "24.07"), Match::No);
    assert_eq!(is_below("24.05 (x64)", "24.07"), Match::Yes);
    assert_eq!(is_below("2.45.1.windows.1", "2.46"), Match::Yes);
    assert_eq!(is_below("2.45.1.windows.1", "2.45.1"), Match::Unsure);
    assert_eq!(is_below("1.1.1k", "1.1.1w"), Match::Unsure);
    assert_eq!(is_below("5.6.0-beta", "5.6.1"), Match::Yes);
    assert_eq!(is_below("", "1.0"), Match::Unsure);
    assert_eq!(is_below("Unknown", "1.0"), Match::Unsure);
}

#[test]
fn affected_range_search_finds_past_versions() {
    let h = History::in_memory().unwrap();
    h.record_software(&[ok("brew", vec![item("xz", "5.4.6"), item("xz-tools", "Unknown")])], "a").unwrap();
    h.record_software(&[ok("brew", vec![item("xz", "5.6.1")])], "b").unwrap();
    h.record_software(&[ok("brew", vec![item("xz", "5.6.2")])], "c").unwrap();
    let rows = h.search_software(&SoftwareQuery { text: "xz".into(), from: "5.6.0".into(), below: "5.6.2".into(), present_only: false }).unwrap();
    let hit: Vec<_> = rows.iter().map(|r| (r.version.as_str(), r.check_manually)).collect();
    assert_eq!(hit, vec![("5.6.1", false), ("Unknown", true)]);
}

#[test]
fn csv_has_one_line_per_period() {
    let h = History::in_memory().unwrap();
    h.record_software(&[ok("npm", vec![item("a,b", "1.0")])], "t").unwrap();
    let csv = h.software_csv(&query("")).unwrap();
    assert_eq!(csv.lines().count(), 2);
    assert!(csv.contains("\"a,b\",\"1.0\""), "{csv}");
}

#[test]
fn source_parsers() {
    let v = parse_vscode("rust-lang.rust-analyzer@0.3.2100\nnoise line\n\n");
    assert_eq!(v.len(), 1);
    assert_eq!((v[0].item.as_str(), v[0].version.as_str(), v[0].publisher.as_str()), ("rust-lang.rust-analyzer", "0.3.2100", "rust-lang"));

    let p = parse_pip(r#"[{"name":"Requests","version":"2.31.0"}]"#).unwrap();
    assert_eq!((p[0].item.as_str(), p[0].version.as_str()), ("requests", "2.31.0"));
    assert!(parse_pip("garbage").is_err());

    let m = parse_sw_vers("ProductName:\t\tmacOS\nProductVersion:\t\t15.2\nBuildVersion:\t\t24C101\n").unwrap();
    assert_eq!(m.version, "15.2 (24C101)");
    assert!(parse_sw_vers("").is_none());

    let w = parse_windows_os("10.0.22631.4602|23H2\r\n").unwrap();
    assert_eq!((w.name.as_str(), w.version.as_str()), ("Windows 11 23H2", "10.0.22631.4602"));
    assert!(parse_windows_os("error").is_none());
}
