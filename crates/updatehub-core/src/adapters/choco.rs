use crate::adapter::{run_ok, PackageAdapter};
use crate::exec::{CommandOutput, CommandRunner, CommandSpec, UPGRADE_TIMEOUT};
use crate::model::{Outdated, Package};
use crate::versioning::classify;
use anyhow::Result;

pub struct Chocolatey;
const ID: &str = "choco";

fn fields(line: &str) -> Vec<&str> {
    line.trim().trim_start_matches('\u{feff}').split('|').collect()
}

/// `choco outdated -r`: `name|current|available|pinned`. Pinned packages are skipped.
pub fn parse_outdated(stdout: &str) -> Vec<Outdated> {
    stdout
        .lines()
        .filter_map(|l| {
            let f = fields(l);
            if f.len() != 4 || f[3].eq_ignore_ascii_case("true") || f[1] == f[2] || f[0].is_empty() {
                return None;
            }
            Some(Outdated {
                adapter: ID.into(),
                id: f[0].into(),
                name: f[0].into(),
                change: classify(f[1], f[2]),
                current: f[1].into(),
                available: f[2].into(),
                source: Some("chocolatey".into()),
                kind: None,
                informational: false,
            })
        })
        .collect()
}

/// `choco list -r`: `name|version`.
pub fn parse_list(stdout: &str) -> Vec<Package> {
    stdout
        .lines()
        .filter_map(|l| {
            let f = fields(l);
            (f.len() == 2 && !f[0].is_empty()).then(|| Package {
                adapter: ID.into(),
                id: f[0].into(),
                name: f[0].into(),
                version: f[1].into(),
                source: Some("chocolatey".into()),
            })
        })
        .collect()
}

impl PackageAdapter for Chocolatey {
    fn id(&self) -> &'static str { ID }
    fn display_name(&self) -> &'static str { "Chocolatey" }
    fn supported_on_this_os(&self) -> bool { cfg!(windows) }
    fn is_available(&self, r: &dyn CommandRunner) -> bool {
        self.supported_on_this_os() && r.exists("choco")
    }

    fn list_installed(&self, r: &dyn CommandRunner) -> Result<Vec<Package>> {
        Ok(parse_list(&run_ok(r, CommandSpec::new(ID, "choco", &["list", "-r"]))?))
    }

    fn list_outdated(&self, r: &dyn CommandRunner) -> Result<Vec<Outdated>> {
        let o: CommandOutput = r.run(&CommandSpec::new(ID, "choco", &["outdated", "-r"]));
        // Some Chocolatey versions use exit code 2 to signal "outdated packages exist".
        if o.timed_out || !matches!(o.exit_code, Some(0) | Some(2)) {
            anyhow::bail!("choco outdated failed (exit {:?}): {}", o.exit_code, o.stderr.trim());
        }
        Ok(parse_outdated(&o.stdout))
    }

    fn upgrade_commands(&self, p: &Outdated) -> Vec<CommandSpec> {
        // Checksums are never bypassed (no --ignore-checksums).
        vec![CommandSpec::args_owned(
            ID,
            "choco",
            ["upgrade", &p.id, "--version", &p.available, "-y", "--no-progress"].iter().map(|s| s.to_string()).collect(),
        )
        .with_timeout(UPGRADE_TIMEOUT)]
    }

    /// Chocolatey packages install machine-wide; this needs an elevated process.
    fn requires_elevation(&self, _p: &Outdated) -> bool { true }

    fn rollback_commands(&self, id: &str, version: &str) -> Option<Vec<CommandSpec>> {
        Some(vec![CommandSpec::new(ID, "choco", &["install", id, "--version", version, "--allow-downgrade", "-y", "--no-progress"])
            .with_timeout(UPGRADE_TIMEOUT)])
    }

    fn rollback_support(&self) -> &'static str {
        "reinstall-version"
    }

    fn snapshot(&self, r: &dyn CommandRunner) -> Result<String> {
        run_ok(r, CommandSpec::new(ID, "choco", &["list", "-r"]))
    }
}
