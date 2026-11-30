use chrono::{DateTime, Utc};
use updatehub_core::usage::*;

fn now() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-11-30T12:00:00Z").unwrap().with_timezone(&Utc)
}

fn app(name: &str, loc: &str) -> InstalledApp {
    InstalledApp { name: name.into(), install_location: loc.into(), ..Default::default() }
}

fn ev(path: &str, last: Option<&str>, count: u32) -> Evidence {
    Evidence { path: path.into(), count, last: last.map(|l| DateTime::parse_from_rfc3339(l).unwrap().with_timezone(&Utc)) }
}

fn hint(a: &InstalledApp) -> String {
    format!("remove {}", a.name)
}

#[test]
fn installed_apps_json_filters_components_and_duplicates() {
    let j = r#"[
      {"n":"Google Chrome","v":"1.0","p":"Google","loc":"C:\\Program Files\\Google\\Chrome","icon":"","un":"x","sz":204800,"sys":0,"parent":"","date":"20240131"},
      {"n":"Hidden thing","sys":1},
      {"n":"KB123 patch","parent":"Microsoft Windows"},
      {"n":"Google Chrome","v":"1.0"},
      {"n":"Microsoft Visual C++ 2015 Redistributable (x64)","v":"14"}
    ]"#;
    let apps = parse_installed_windows(j);
    let names: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, vec!["Google Chrome", "Microsoft Visual C++ 2015 Redistributable (x64)"], "system components, updates and duplicates dropped");
    assert_eq!(apps[0].size_mb, Some(200), "EstimatedSize is in KB");
    assert_eq!(apps[0].install_date.as_deref(), Some("2024-01-31"));
    assert!(is_component(&apps[1]), "redistributables are not 'opened' apps");
    assert!(!is_component(&apps[0]));
    // A single object (PowerShell does not wrap one result in an array) and empty output.
    assert_eq!(parse_installed_windows(r#"{"n":"Solo"}"#).len(), 1);
    assert!(parse_installed_windows("").is_empty());
}

#[test]
fn userassist_ignores_empty_filetime() {
    let e = parse_userassist(r#"[{"p":"C:\\a.exe","c":3,"l":"2026-11-30T16:46:01.1234567Z"},{"p":"C:\\b.exe","c":0,"l":"1641-02-20T09:48:19.0000000Z"},{"p":"C:\\c.exe","c":1,"l":""}]"#);
    assert_eq!(e.len(), 3);
    assert!(e[0].last.is_some());
    assert!(e[1].last.is_none(), "year 1641 is an empty FILETIME, not a launch");
    assert!(e[2].last.is_none());
}

#[test]
fn evidence_is_matched_by_folder_icon_or_name() {
    let by_loc = app("Obscure Tool", r"C:\Program Files\Obscure\");
    let evs = [ev(r"C:\Program Files\Obscure\bin\run.exe", Some("2026-01-01T00:00:00Z"), 4), ev(r"C:\Other\x.exe", Some("2026-06-01T00:00:00Z"), 9)];
    let (last, count, found) = match_evidence(&by_loc, &evs);
    assert!(found && count == 4 && last.unwrap().format("%Y-%m-%d").to_string() == "2026-01-01");

    let mut by_icon = app("Zed", "");
    by_icon.icon_path = r#""C:\Tools\zed.exe",0"#.into();
    assert!(match_evidence(&by_icon, &[ev(r"c:\tools\ZED.EXE", Some("2026-02-02T00:00:00Z"), 1)]).2);

    let by_name = app("Google Chrome", "");
    assert!(match_evidence(&by_name, &[ev(r"C:\Anywhere\chrome.exe", Some("2026-03-03T00:00:00Z"), 1)]).2);
    // Shortcut names count too.
    assert!(match_evidence(&by_name, &[ev(r"C:\Users\x\Start Menu\Programs\Google Chrome.lnk", Some("2026-03-04T00:00:00Z"), 1)]).2);
}

#[test]
fn generic_and_short_names_do_not_cause_false_matches() {
    let a = app("Setup Wizard Suite", "");
    assert!(!match_evidence(&a, &[ev(r"C:\x\setup.exe", Some("2026-01-01T00:00:00Z"), 1)]).2, "generic file names are ignored");
    let b = app("Code Blocks Studio", "");
    assert!(!match_evidence(&b, &[ev(r"C:\x\code.exe", Some("2026-01-01T00:00:00Z"), 1)]).2, "names shorter than 5 characters are not used");
    assert!(!match_evidence(&app("Other", r"C:\a"), &[ev(r"C:\ab\run.exe", Some("2026-01-01T00:00:00Z"), 1)]).2, "folder match needs a path boundary");
}

#[test]
fn latest_launch_wins_and_counts_add_up() {
    let a = app("Obscure Tool", r"C:\Obscure");
    let (last, count, _) = match_evidence(&a, &[ev(r"C:\Obscure\a.exe", Some("2025-01-01T00:00:00Z"), 2), ev(r"C:\Obscure\b.exe", Some("2026-05-05T00:00:00Z"), 3)]);
    assert_eq!((last.unwrap().format("%Y-%m-%d").to_string(), count), ("2026-05-05".to_string(), 5));
}

#[test]
fn classification_groups() {
    let apps = vec![
        app("Old Editor", r"C:\Apps\Old"),
        app("Fresh Player", r"C:\Apps\Fresh"),
        app("Mystery Utility", r"C:\Apps\Mystery"),
        { let mut a = app("Brand New App", r"C:\Apps\New"); a.install_date = Some("2026-10-01".into()); a },
        app("Python 3.12.6 (64-bit)", r"C:\Python312"),
        app("Microsoft Visual C++ Redistributable", ""),
        app("Pinned Favourite", r"C:\Apps\Fav"),
    ];
    let evs = vec![
        ev(r"C:\Apps\Old\old.exe", Some("2024-01-01T00:00:00Z"), 7),
        ev(r"C:\Apps\Fresh\play.exe", Some("2026-11-01T00:00:00Z"), 20),
        ev(r"C:\Python312\python.exe", Some("2024-06-01T00:00:00Z"), 1),
        ev(r"C:\Apps\Fav\fav.exe", Some("2020-01-01T00:00:00Z"), 1),
    ];
    let r = classify(apps, &evs, now(), 365, &["pinnedfavourite".to_string()], &hint);
    assert_eq!(r.unused.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), vec!["Old Editor"]);
    assert_eq!(r.unused[0].last_used.as_deref(), Some("2024-01-01"));
    assert!(r.unused[0].days_unused.unwrap() > 900);
    assert_eq!(r.unused[0].uninstall_hint, "remove Old Editor");
    assert_eq!(r.no_data.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), vec!["Mystery Utility"], "no evidence -> lower-confidence group");
    assert_eq!(r.cli_like.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), vec!["Python 3.12.6 (64-bit)"], "terminal tools are not called unused");
    assert_eq!(r.recent, 2, "recently used + newly installed");
    assert_eq!(r.kept, 1, "the keep list hides an app entirely");
}

#[test]
fn threshold_is_respected() {
    let apps = vec![app("Sometimes Used", r"C:\Apps\S")];
    let evs = vec![ev(r"C:\Apps\S\s.exe", Some("2026-08-01T00:00:00Z"), 1)]; // ~121 days before "now"
    assert_eq!(classify(apps.clone(), &evs, now(), 365, &[], &hint).unused.len(), 0);
    assert_eq!(classify(apps, &evs, now(), 90, &[], &hint).unused.len(), 1);
}

#[test]
fn unused_apps_are_sorted_oldest_first_and_no_data_by_size() {
    let mut a = app("Big", r"C:\Apps\Big");
    a.size_mb = Some(500);
    let mut b = app("Small", r"C:\Apps\Small");
    b.size_mb = Some(5);
    let apps = vec![app("Newer", r"C:\Apps\Newer"), app("Older", r"C:\Apps\Older"), b, a];
    let evs = vec![ev(r"C:\Apps\Newer\n.exe", Some("2025-01-01T00:00:00Z"), 1), ev(r"C:\Apps\Older\o.exe", Some("2022-01-01T00:00:00Z"), 1)];
    let r = classify(apps, &evs, now(), 365, &[], &hint);
    assert_eq!(r.unused.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), vec!["Older", "Newer"]);
    assert_eq!(r.no_data.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), vec!["Big", "Small"]);
}

#[test]
fn macos_spotlight_output() {
    let (last, count, size, ver) = parse_mdls("kMDItemFSSize         = 209715200\nkMDItemLastUsedDate   = 2024-03-01 10:00:00 +0000\nkMDItemUseCount       = 12\nkMDItemVersion        = \"1.2.3\"\n");
    assert_eq!(last.unwrap().format("%Y-%m-%d").to_string(), "2024-03-01");
    assert_eq!((count, size, ver.as_str()), (12, Some(200), "1.2.3"));
    let (last, count, _, _) = parse_mdls("kMDItemLastUsedDate = (null)\nkMDItemUseCount = (null)\n");
    assert!(last.is_none() && count == 0, "(null) means no data, not 'never used'");
}

#[test]
fn macos_apps_with_spotlight_dates_are_classified_without_userassist() {
    let mut a = app("Old Mac App", "/Applications/Old Mac App.app");
    a.last_used = DateTime::parse_from_rfc3339("2023-01-01T00:00:00Z").ok().map(|d| d.with_timezone(&Utc));
    a.has_evidence = true;
    let r = classify(vec![a], &[], now(), 365, &[], &hint);
    assert_eq!(r.unused.len(), 1);
}

#[test]
fn scripts_are_read_only() {
    for s in [installed_script(), userassist_script()] {
        for bad in ["Remove-", "Set-ItemProperty", "New-Item", "Uninstall-", "Start-Process", "msiexec", "Stop-"] {
            assert!(!s.contains(bad), "script must not contain {bad}");
        }
        assert!(s.contains("OutputEncoding"), "UTF-8 output so names with symbols survive");
    }
}
