//! Parsers for the Stage 3 adapters. Fixtures named `*_real*` were captured from real tools on
//! the development machine; `*_synthetic*` follow the documented output format of tools that
//! were not installed there and still need a pass against a real install.

use updatehub_core::adapter::PackageAdapter;
use updatehub_core::adapters::{cargo, choco, conda, dotnet, gems, mas, psgallery, rustup, scoop};
use updatehub_core::model::ChangeKind;

fn fx(path: &str) -> String {
    let p = format!("{}/tests/fixtures/{}", env!("CARGO_MANIFEST_DIR"), path);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

// ---- Chocolatey (real) -------------------------------------------------------------------

#[test]
fn choco_outdated_real() {
    let out = choco::parse_outdated(&fx("choco/outdated_real.txt"));
    assert!(out.len() >= 3);
    let c = out.iter().find(|o| o.id == "chocolatey").unwrap();
    assert_eq!((c.current.as_str(), c.available.as_str()), ("2.4.2", "2.7.5"));
    assert_eq!(c.change, ChangeKind::Minor);
    assert!(out.iter().all(|o| o.current != o.available));
}

#[test]
fn choco_list_real_and_pinned_skipped() {
    let l = choco::parse_list(&fx("choco/list_real.txt"));
    assert!(l.iter().any(|p| p.id == "chocolatey" && p.version == "2.4.2"));
    let pinned = choco::parse_outdated("foo|1.0|2.0|true\nbar|1.0|1.1|false\n");
    assert_eq!(pinned.len(), 1);
    assert_eq!(pinned[0].id, "bar");
}

#[test]
fn choco_upgrade_is_exact_and_never_skips_checksums() {
    let p = choco::parse_outdated("bar|1.0|1.1|false\n").remove(0);
    let cmd = choco::Chocolatey.upgrade_commands(&p)[0].display();
    assert_eq!(cmd, "choco upgrade bar --version 1.1 -y --no-progress");
    assert!(!cmd.contains("ignore-checksums"));
    assert!(choco::Chocolatey.requires_elevation(&p));
}

// ---- rustup (real) -----------------------------------------------------------------------

#[test]
fn rustup_check_real_up_to_date() {
    let e = rustup::parse_check(&fx("rustup/check_real.txt"));
    assert_eq!(e.len(), 2);
    assert!(e.iter().all(|x| x.new.is_none()));
    assert_eq!(e[1].name, "rustup");
    assert_eq!(e[1].current, "1.29.3");
    assert_eq!(e[0].current, "1.100.1");
}

#[test]
fn rustup_check_update_available() {
    let s = "stable-x86_64-pc-windows-msvc - Update available : 1.100.0 (abc 2026-01-01) -> 1.101.0 (def 2026-02-12)\n\
             nightly-x86_64-pc-windows-msvc - up to date: 1.99.0-nightly (111 2026-01-01)\n\
             rustup - Update available : 1.29.3 -> 1.30.0\n";
    let e = rustup::parse_check(s);
    assert_eq!(e.len(), 3);
    assert_eq!(e[0].new.as_deref(), Some("1.101.0"));
    assert_eq!(e[0].current, "1.100.0");
    assert_eq!(e[2].new.as_deref(), Some("1.30.0"));
    assert!(rustup::Rustup.never_auto(&updatehub_core::model::Outdated {
        adapter: "rustup".into(), id: "x".into(), name: "x".into(), current: "1".into(), available: "2".into(),
        source: None, change: ChangeKind::Minor, kind: None, informational: false,
    }));
}

// ---- Scoop -------------------------------------------------------------------------------

#[test]
fn scoop_status_skips_held_and_broken() {
    let o = scoop::parse_status(&fx("scoop/status_synthetic.txt"));
    let ids: Vec<&str> = o.iter().map(|x| x.id.as_str()).collect();
    assert_eq!(ids, vec!["7zip", "ripgrep"], "held and manifest-removed rows are skipped");
    assert_eq!(o[1].change, ChangeKind::Major);
}

#[test]
fn scoop_export() {
    let p = scoop::parse_export(&fx("scoop/export_synthetic.json")).unwrap();
    assert_eq!(p.len(), 2);
    assert_eq!(p[0].id, "7zip");
    assert_eq!(p[1].source.as_deref(), Some("extras"));
}

// ---- mas ---------------------------------------------------------------------------------

#[test]
fn mas_outdated_and_list() {
    let o = mas::parse_outdated(&fx("mas/outdated_synthetic.txt"));
    assert_eq!(o.len(), 3);
    assert_eq!(o[1].id, "1295203466");
    assert_eq!(o[1].name, "Microsoft Remote Desktop");
    assert_eq!((o[1].current.as_str(), o[1].available.as_str()), ("10.9.0", "10.9.1"));
    assert_eq!(o[2].change, ChangeKind::Major);
    let l = mas::parse_list(&fx("mas/list_synthetic.txt"));
    assert_eq!(l.len(), 2);
    assert_eq!(l[0].version, "14.2");
    assert!(mas::parse_outdated("mas: not signed in\n").is_empty());
}

// ---- PowerShell Gallery ------------------------------------------------------------------

#[test]
fn psgallery_outdated_ignores_older_stable_and_tracks_scope() {
    let o = psgallery::outdated(&fx("psgallery/installed_synthetic.json"), &fx("psgallery/latest_synthetic.json")).unwrap();
    assert_eq!(o.len(), 1, "posh-git is current; PSReadLine is newer than the stable release");
    assert_eq!(o[0].id, "Pester");
    assert_eq!(o[0].kind.as_deref(), Some("AllUsers"));
    assert!(psgallery::PsGallery.requires_elevation(&o[0]));
}

#[test]
fn psgallery_single_object_json_and_empty() {
    assert_eq!(psgallery::parse_installed(&fx("psgallery/single_synthetic.json")).unwrap().len(), 1);
    assert!(psgallery::parse_installed("").unwrap().is_empty());
}

#[test]
fn psgallery_refuses_unsafe_names() {
    let mut p = psgallery::outdated(&fx("psgallery/installed_synthetic.json"), &fx("psgallery/latest_synthetic.json")).unwrap().remove(0);
    p.id = "Pester'; Remove-Item C:\\ -Recurse; '".into();
    let cmd = psgallery::PsGallery.upgrade_commands(&p)[0].display();
    assert!(cmd.contains("refused"), "{cmd}");
    assert!(!cmd.contains("Update-Module"));
}

// ---- cargo install-update ----------------------------------------------------------------

#[test]
fn cargo_install_update() {
    let o = cargo::parse_outdated(&fx("cargo/install_update_l_synthetic.txt"));
    let ids: Vec<&str> = o.iter().map(|x| x.id.as_str()).collect();
    assert_eq!(ids, vec!["ripgrep", "fd-find"]);
    assert_eq!(o[0].current, "13.0.0");
    assert_eq!(o[0].change, ChangeKind::Major);
    assert_eq!(cargo::parse_installed(&fx("cargo/install_update_l_synthetic.txt")).len(), 4);
}

#[test]
fn cargo_unavailable_without_cargo_update() {
    use updatehub_core::exec::MockRunner;
    // `cargo install-update --version` has no response -> fails -> adapter greyed out.
    let r = MockRunner::new();
    assert!(!cargo::CargoInstalled.is_available(&r));
}

// ---- conda -------------------------------------------------------------------------------

#[test]
fn conda_dry_run_pairs_only_forward_moves() {
    let o = conda::parse_dry_run(&fx("conda/dry_run_synthetic.json"), "conda").unwrap();
    let ids: Vec<&str> = o.iter().map(|x| x.id.as_str()).collect();
    assert_eq!(ids, vec!["numpy", "python"], "new deps (newdep) and downgrades (zlib) are ignored");
    let py = o.iter().find(|x| x.id == "python").unwrap();
    assert_eq!(py.change, ChangeKind::Minor);
    assert!(conda::Conda.never_auto(py), "python in base is never automatic");
    assert!(!conda::Conda.never_auto(o.iter().find(|x| x.id == "numpy").unwrap()));
}

#[test]
fn conda_nothing_to_do_and_list_and_mamba() {
    assert!(conda::parse_dry_run(&fx("conda/dry_run_nothing_synthetic.json"), "conda").unwrap().is_empty());
    assert_eq!(conda::parse_installed(&fx("conda/list_synthetic.json")).unwrap().len(), 2);
    let mut o = conda::parse_dry_run(&fx("conda/dry_run_synthetic.json"), "mamba").unwrap().remove(0);
    assert_eq!(conda::Conda.upgrade_commands(&o)[0].display(), "mamba update -n base -y numpy==1.26.4");
    o.kind = Some("conda".into());
    assert!(conda::Conda.upgrade_commands(&o)[0].display().starts_with("conda update -n base"));
}

// ---- .NET tools --------------------------------------------------------------------------

#[test]
fn dotnet_tools() {
    let l = dotnet::parse_list(&fx("dotnet/tool_list_synthetic.txt"));
    assert_eq!(l.len(), 2);
    assert_eq!(l[0].id, "dotnet-ef");
    assert_eq!(l[0].version, "8.0.0");
    let latest = dotnet::parse_search_latest(&fx("dotnet/tool_search_synthetic.txt"), "dotnet-ef");
    assert_eq!(latest.as_deref(), Some("9.0.1"));
    assert!(dotnet::parse_search_latest(&fx("dotnet/tool_search_synthetic.txt"), "other").is_none());
}

// ---- gems --------------------------------------------------------------------------------

#[test]
fn gems_parsers() {
    let o = gems::parse_outdated(&fx("gem/outdated_synthetic.txt"));
    assert_eq!(o.len(), 2);
    assert_eq!((o[0].id.as_str(), o[0].current.as_str(), o[0].available.as_str()), ("rake", "13.0.6", "13.2.1"));
    assert_eq!(o[1].current, "1.15.0", "newest of several installed versions");
    let l = gems::parse_list(&fx("gem/list_synthetic.txt"));
    assert_eq!(l.len(), 2);
    assert_eq!(l[0].version, "3.1.3", "default gem prefix stripped");
}

#[test]
fn gems_skip_os_managed_ruby() {
    assert!(gems::is_system_ruby("/Library/Ruby/Gems/2.6.0\n"));
    assert!(gems::is_system_ruby("/System/Library/Frameworks/Ruby.framework/Versions/2.6/usr/lib/ruby/gems/2.6.0"));
    assert!(!gems::is_system_ruby("/Users/me/.rbenv/versions/3.3.0/lib/ruby/gems/3.3.0"));
    assert!(!gems::is_system_ruby("C:/Ruby33-x64/lib/ruby/gems/3.3.0"));
}
