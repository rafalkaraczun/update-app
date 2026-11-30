//! pnpm and Composer parsers. Fixtures are synthetic (neither tool is installed on the dev machine).

use updatehub_core::adapter::PackageAdapter;
use updatehub_core::adapters::{composer, pnpm};
use updatehub_core::model::ChangeKind;

#[test]
fn pnpm_outdated_and_installed() {
    let o = pnpm::parse_outdated(r#"{"typescript":{"current":"5.8.2","latest":"7.0.2","wanted":"5.8.2"},"eslint":{"current":"9.1.0","latest":"9.1.0"},"x":{"latest":"1.0.0"}}"#).unwrap();
    assert_eq!(o.len(), 1, "unchanged and uninstalled entries are dropped");
    assert_eq!((o[0].id.as_str(), o[0].change), ("typescript", ChangeKind::Major));
    assert!(pnpm::parse_outdated("").unwrap().is_empty());
    let l = pnpm::parse_installed(r#"[{"path":"x","dependencies":{"typescript":{"version":"5.8.2"},"eslint":{"version":"9.1.0"}}}]"#).unwrap();
    assert_eq!(l.len(), 2);
    assert_eq!(pnpm::PnpmGlobal.upgrade_commands(&o[0])[0].display(), "pnpm add -g typescript@7.0.2");
    assert_eq!(pnpm::PnpmGlobal.rollback_commands("typescript", "5.8.2").unwrap()[0].display(), "pnpm add -g typescript@5.8.2");
}

#[test]
fn composer_outdated_installed_and_noise() {
    let j = r#"Deprecation notice: something
{"installed":[{"name":"laravel/installer","version":"v5.1.0","latest":"v5.3.0","latest-status":"semver-safe-update"},{"name":"phpunit/phpunit","version":"10.5.0","latest":"10.5.0"},{"name":"squizlabs/php_codesniffer","version":"3.9.0","latest":"4.0.0"}]}"#;
    let o = composer::parse_outdated(j).unwrap();
    let ids: Vec<&str> = o.iter().map(|x| x.id.as_str()).collect();
    assert_eq!(ids, vec!["laravel/installer", "squizlabs/php_codesniffer"]);
    assert_eq!((o[0].current.as_str(), o[0].available.as_str()), ("5.1.0", "5.3.0"), "leading v stripped");
    assert_eq!(o[1].change, ChangeKind::Major);
    assert_eq!(composer::parse_installed(r#"{"installed":[{"name":"a/b","version":"v1.2.3"}]}"#).unwrap()[0].version, "1.2.3");
    assert_eq!(composer::ComposerGlobal.upgrade_commands(&o[0])[0].display(), "composer global require laravel/installer:5.3.0 --no-interaction");
}
