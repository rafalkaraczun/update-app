use crate::adapter::{run_ok, PackageAdapter};
use crate::exec::{CommandRunner, CommandSpec, UPGRADE_TIMEOUT};
use crate::model::{Outdated, Package};
use crate::versioning::classify;
use anyhow::{Context, Result};
use serde_json::Value;

pub struct Brew;
const ID: &str = "brew";

fn version_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.last().and_then(|x| x.as_str()).unwrap_or("").to_string(),
        _ => String::new(),
    }
}

/// Parses `brew outdated --json=v2` (formulae + casks). Pinned formulae are skipped.
pub fn parse_outdated(stdout: &str) -> Result<Vec<Outdated>> {
    let v: Value = serde_json::from_str(stdout.trim()).context("brew outdated: invalid JSON")?;
    let mut out = vec![];
    for (section, kind) in [("formulae", "formula"), ("casks", "cask")] {
        for e in v[section].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
            if e["pinned"].as_bool().unwrap_or(false) {
                continue;
            }
            let name = e["name"].as_str().unwrap_or("").to_string();
            let current = version_of(&e["installed_versions"]);
            let available = version_of(&e["current_version"]);
            if name.is_empty() || available.is_empty() || current == available {
                continue;
            }
            out.push(Outdated {
                adapter: ID.into(),
                id: name.clone(),
                name,
                change: classify(&current, &available),
                current,
                available,
                source: Some(kind.into()),
                kind: Some(kind.into()),
                informational: false,
            });
        }
    }
    Ok(out)
}

/// Parses `brew list --versions`: "name v1 v2" per line.
pub fn parse_list(stdout: &str, kind: &str) -> Vec<Package> {
    stdout
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let name = it.next()?;
            let ver = it.last().unwrap_or("");
            Some(Package {
                adapter: ID.into(),
                id: name.into(),
                name: name.into(),
                version: ver.into(),
                source: Some(kind.into()),
            })
        })
        .collect()
}

impl PackageAdapter for Brew {
    fn id(&self) -> &'static str {
        ID
    }
    fn display_name(&self) -> &'static str {
        "Homebrew"
    }
    fn supported_on_this_os(&self) -> bool {
        !cfg!(windows)
    }
    fn checks_running_apps(&self) -> bool {
        true
    }
    fn is_available(&self, r: &dyn CommandRunner) -> bool {
        self.supported_on_this_os() && r.exists("brew")
    }

    fn list_installed(&self, r: &dyn CommandRunner) -> Result<Vec<Package>> {
        let mut v = parse_list(
            &run_ok(r, CommandSpec::new(ID, "brew", &["list", "--versions", "--formula"]))?,
            "formula",
        );
        v.extend(parse_list(
            &run_ok(r, CommandSpec::new(ID, "brew", &["list", "--versions", "--cask"]))?,
            "cask",
        ));
        Ok(v)
    }

    fn list_outdated(&self, r: &dyn CommandRunner) -> Result<Vec<Outdated>> {
        // Refresh formula metadata first (does not upgrade any package); failure is non-fatal.
        let _ = r.run(&CommandSpec::new(ID, "brew", &["update", "--quiet"]));
        parse_outdated(&run_ok(r, CommandSpec::new(ID, "brew", &["outdated", "--json=v2"]))?)
    }

    fn upgrade_commands(&self, p: &Outdated) -> Vec<CommandSpec> {
        let flag = if p.kind.as_deref() == Some("cask") { "--cask" } else { "--formula" };
        // Without a ready-made bottle (Intel Macs) Homebrew compiles from source, which takes long;
        // killing it halfway is worse than waiting.
        vec![CommandSpec::new(ID, "brew", &["upgrade", flag, &p.id]).with_timeout(UPGRADE_TIMEOUT * 4)]
    }

    fn snapshot(&self, r: &dyn CommandRunner) -> Result<String> {
        let tmp = std::env::temp_dir().join(format!("updatehub-brewfile-{}", std::process::id()));
        let path = tmp.to_string_lossy().to_string();
        let file_arg = format!("--file={path}");
        run_ok(r, CommandSpec::new(ID, "brew", &["bundle", "dump", "--force", &file_arg]))?;
        let s = std::fs::read_to_string(&tmp).context("reading Brewfile snapshot")?;
        let _ = std::fs::remove_file(&tmp);
        Ok(s)
    }
    fn rollback_support(&self) -> &'static str {
        "record-only"
    }
}
