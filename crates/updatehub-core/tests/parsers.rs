use updatehub_core::adapters::{brew, npm, pipx, uv, winget};
use updatehub_core::model::ChangeKind;

fn fx(path: &str) -> String {
    let p = format!("{}/tests/fixtures/{}", env!("CARGO_MANIFEST_DIR"), path);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

#[test]
fn winget_upgrade_real_output() {
    let out = winget::parse_outdated(&fx("winget/upgrade_real.txt"));
    assert!(out.len() >= 20, "got {}", out.len());
    let git = out.iter().find(|o| o.id == "Git.Git").expect("Git.Git");
    assert_eq!(git.name, "Git");
    assert_eq!((git.current.as_str(), git.available.as_str()), ("2.54.0", "2.56.1"));
    assert_eq!(git.change, ChangeKind::Minor);
    assert_eq!(git.source.as_deref(), Some("winget"));
    assert!(!git.informational);

    // Name filling the whole column must not bleed into the Id column.
    let vc = out.iter().find(|o| o.id == "Microsoft.VCRedist.2015+.x64").expect("VCRedist");
    assert!(vc.name.starts_with("Microsoft Visual C++ v14 Redistributable (x64)"));
    assert_eq!(vc.available, "14.52.37029.0");

    // Microsoft Store apps are information only.
    let store = out.iter().find(|o| o.id == "XP8K4RGX25G3GM").expect("msstore app");
    assert!(store.informational);
}

#[test]
fn winget_upgrade_commands_never_disable_verification() {
    use updatehub_core::adapter::PackageAdapter;
    let out = winget::parse_outdated(&fx("winget/upgrade_real.txt"));
    let git = out.iter().find(|o| o.id == "Git.Git").unwrap();
    let cmd = winget::Winget.upgrade_commands(git)[0].display();
    assert!(cmd.contains("--id Git.Git --exact --version 2.56.1 --source winget"));
    assert!(!cmd.contains("ignore-security-hash"));
}

#[test]
fn winget_footer_and_empty_are_ignored() {
    assert!(winget::parse_table("No installed package found matching input criteria.").is_empty());
    let with_footer = "Name   Id        Version  Available  Source\n\
                       -----------------------------------------\n\
                       Foo    Foo.Foo   1.0.0    1.0.1      winget\n\
                       \n\
                       1 upgrades available.\n";
    let rows = winget::parse_table(with_footer);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "Foo.Foo");
}

#[test]
fn winget_spinner_prefix_and_localized_header() {
    let s = "   -\r   \\\r   |\r\
             Nazwa  Identyfikator  Wersja  Dostępne  Źródło\n\
             ---------------------------------------------\n\
             Foo    Foo.Foo        1.0.0   2.0.0     winget\n";
    let out = winget::parse_outdated(s);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].change, ChangeKind::Major);
}

#[test]
fn npm_outdated_real_output() {
    let out = npm::parse_outdated(&fx("npm/outdated_real.json")).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].id, "typescript");
    assert_eq!(out[0].change, ChangeKind::Major);
    assert_eq!(npm::parse_outdated("").unwrap().len(), 0);
}

#[test]
fn npm_installed_real_output() {
    let v = npm::parse_installed(&fx("npm/ls_real.json")).unwrap();
    assert_eq!(v.len(), 3);
    assert!(v.iter().any(|p| p.id == "yarn" && p.version == "1.22.22"));
}

#[test]
fn brew_outdated_formulae_and_casks_skip_pinned() {
    let out = brew::parse_outdated(&fx("brew/outdated.json")).unwrap();
    assert_eq!(out.len(), 4);
    assert!(!out.iter().any(|o| o.id == "wget"), "pinned must be skipped");
    let node = out.iter().find(|o| o.id == "node").unwrap();
    assert_eq!(node.change, ChangeKind::Major);
    let cask = out.iter().find(|o| o.id == "iterm2").unwrap();
    assert_eq!(cask.kind.as_deref(), Some("cask"));
    assert_eq!(cask.current, "3.4.23");
}

#[test]
fn brew_upgrade_commands_distinguish_cask() {
    use updatehub_core::adapter::PackageAdapter;
    let out = brew::parse_outdated(&fx("brew/outdated.json")).unwrap();
    let cask = out.iter().find(|o| o.id == "iterm2").unwrap();
    assert_eq!(brew::Brew.upgrade_commands(cask)[0].display(), "brew upgrade --cask iterm2");
    let f = out.iter().find(|o| o.id == "git").unwrap();
    assert_eq!(brew::Brew.upgrade_commands(f)[0].display(), "brew upgrade --formula git");
}

#[test]
fn pipx_parsers() {
    let v = pipx::parse_installed(&fx("pipx/list.json")).unwrap();
    assert_eq!(v.len(), 2);
    let o = pipx::parse_pip_outdated("pipx", "black", "23.12.1", &fx("pipx/runpip_black_outdated.json"))
        .unwrap().expect("black outdated");
    assert_eq!(o.available, "24.1.0");
    assert_eq!(o.change, ChangeKind::Major);
    // Dependencies (click) inside the venv are not reported as separate tools.
    assert!(pipx::parse_pip_outdated("pipx", "httpie", "3.2.2", &fx("pipx/runpip_httpie_outdated.json"))
        .unwrap().is_none());
}

#[test]
fn uv_tool_list() {
    let v = uv::parse_list(&fx("uv/tool_list.txt"));
    assert_eq!(v.len(), 2);
    assert_eq!(v[0].id, "ruff");
    assert_eq!(v[0].version, "0.1.9");
}
