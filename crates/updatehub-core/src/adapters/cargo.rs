//! Binaries installed with `cargo install`, via the `cargo-update` subcommand
//! (`cargo install-update -l`). Greyed out when `cargo-update` is not installed.

use crate::adapter::{run_ok, PackageAdapter};
use crate::exec::{CommandRunner, CommandSpec, UPGRADE_TIMEOUT};
use crate::model::{Outdated, Package};
use crate::versioning::classify;
use anyhow::Result;

pub struct CargoInstalled;
const ID: &str = "cargo";

struct Row {
    name: String,
    installed: String,
    latest: String,
    needs_update: bool,
}

/// Rows: `ripgrep  v13.0.0  v14.1.0  Yes`. Header and log lines don't end in Yes/No.
fn rows(stdout: &str) -> Vec<Row> {
    stdout
        .lines()
        .filter_map(|l| {
            let t: Vec<&str> = l.split_whitespace().collect();
            if t.len() != 4 || !(t[3] == "Yes" || t[3] == "No") {
                return None;
            }
            Some(Row {
                name: t[0].into(),
                installed: t[1].trim_start_matches('v').into(),
                latest: t[2].trim_start_matches('v').into(),
                needs_update: t[3] == "Yes",
            })
        })
        .collect()
}

pub fn parse_outdated(stdout: &str) -> Vec<Outdated> {
    rows(stdout)
        .into_iter()
        .filter(|r| r.needs_update && r.latest != r.installed && r.latest.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .map(|r| Outdated {
            adapter: ID.into(),
            change: classify(&r.installed, &r.latest),
            id: r.name.clone(),
            name: r.name,
            current: r.installed,
            available: r.latest,
            source: Some("crates.io".into()),
            kind: None,
            informational: false,
        })
        .collect()
}

pub fn parse_installed(stdout: &str) -> Vec<Package> {
    rows(stdout)
        .into_iter()
        .map(|r| Package { adapter: ID.into(), id: r.name.clone(), name: r.name, version: r.installed, source: Some("crates.io".into()) })
        .collect()
}

fn list_cmd() -> CommandSpec {
    CommandSpec::new(ID, "cargo", &["install-update", "-l"])
}

impl PackageAdapter for CargoInstalled {
    fn id(&self) -> &'static str { ID }
    fn display_name(&self) -> &'static str { "cargo install" }
    fn is_available(&self, r: &dyn CommandRunner) -> bool {
        r.exists("cargo") && r.run(&CommandSpec::new(ID, "cargo", &["install-update", "--version"])).success()
    }

    fn list_installed(&self, r: &dyn CommandRunner) -> Result<Vec<Package>> {
        Ok(parse_installed(&run_ok(r, list_cmd())?))
    }

    fn list_outdated(&self, r: &dyn CommandRunner) -> Result<Vec<Outdated>> {
        Ok(parse_outdated(&run_ok(r, list_cmd().with_timeout(std::time::Duration::from_secs(300)))?))
    }

    fn upgrade_commands(&self, p: &Outdated) -> Vec<CommandSpec> {
        // Compiles from crates.io; can take long.
        vec![CommandSpec::new(ID, "cargo", &["install-update", &p.id]).with_timeout(UPGRADE_TIMEOUT)]
    }

    fn snapshot(&self, r: &dyn CommandRunner) -> Result<String> {
        run_ok(r, list_cmd())
    }
    fn rollback_commands(&self, id: &str, version: &str) -> Option<Vec<CommandSpec>> {
        Some(vec![CommandSpec::new(ID, "cargo", &["install", id, "--version", version, "--force"]).with_timeout(UPGRADE_TIMEOUT)])
    }
    fn rollback_support(&self) -> &'static str { "reinstall-version" }
}
