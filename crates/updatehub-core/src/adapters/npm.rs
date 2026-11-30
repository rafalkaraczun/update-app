use crate::adapter::{run_ok, PackageAdapter};
use crate::exec::{CommandOutput, CommandRunner, CommandSpec, UPGRADE_TIMEOUT};
use crate::model::{Outdated, Package};
use crate::versioning::classify;
use anyhow::{Context, Result};
use serde_json::Value;

pub struct NpmGlobal;
const ID: &str = "npm";

pub fn parse_outdated(stdout: &str) -> Result<Vec<Outdated>> {
    let s = stdout.trim();
    if s.is_empty() {
        return Ok(vec![]);
    }
    let v: Value = serde_json::from_str(s).context("npm outdated: invalid JSON")?;
    let mut out = vec![];
    if let Some(map) = v.as_object() {
        for (name, info) in map {
            let current = info["current"].as_str().unwrap_or("").to_string();
            let latest = info["latest"].as_str().unwrap_or("").to_string();
            if current.is_empty() || latest.is_empty() || current == latest {
                continue; // not installed / nothing to do
            }
            out.push(Outdated {
                adapter: ID.into(),
                id: name.clone(),
                name: name.clone(),
                change: classify(&current, &latest),
                current,
                available: latest,
                source: Some("npm registry".into()),
                kind: None,
                informational: false,
            });
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

pub fn parse_installed(stdout: &str) -> Result<Vec<Package>> {
    let v: Value = serde_json::from_str(stdout.trim()).context("npm ls: invalid JSON")?;
    let mut out = vec![];
    if let Some(deps) = v["dependencies"].as_object() {
        for (name, info) in deps {
            out.push(Package {
                adapter: ID.into(),
                id: name.clone(),
                name: name.clone(),
                version: info["version"].as_str().unwrap_or("").into(),
                source: Some("npm registry".into()),
            });
        }
    }
    Ok(out)
}

impl PackageAdapter for NpmGlobal {
    fn id(&self) -> &'static str {
        ID
    }
    fn display_name(&self) -> &'static str {
        "npm (global)"
    }
    fn is_available(&self, r: &dyn CommandRunner) -> bool {
        r.exists("npm")
    }

    fn list_installed(&self, r: &dyn CommandRunner) -> Result<Vec<Package>> {
        parse_installed(&run_ok(r, CommandSpec::new(ID, "npm", &["ls", "-g", "--depth=0", "--json"]))?)
    }

    fn list_outdated(&self, r: &dyn CommandRunner) -> Result<Vec<Outdated>> {
        // `npm outdated` exits 1 when something is outdated; stdout still holds the JSON.
        let out: CommandOutput = r.run(&CommandSpec::new(ID, "npm", &["outdated", "-g", "--json"]));
        if out.timed_out || !matches!(out.exit_code, Some(0) | Some(1)) {
            anyhow::bail!("npm outdated failed (exit {:?}): {}", out.exit_code, out.stderr.trim());
        }
        parse_outdated(&out.stdout)
    }

    fn upgrade_commands(&self, p: &Outdated) -> Vec<CommandSpec> {
        // Exact target version, so what runs is what the table showed.
        vec![CommandSpec::args_owned(
            ID,
            "npm",
            vec!["install".into(), "-g".into(), format!("{}@{}", p.id, p.available)],
        )
        .with_timeout(UPGRADE_TIMEOUT)]
    }

    fn snapshot(&self, r: &dyn CommandRunner) -> Result<String> {
        run_ok(r, CommandSpec::new(ID, "npm", &["ls", "-g", "--depth=0", "--json"]))
    }
    fn rollback_commands(&self, id: &str, version: &str) -> Option<Vec<CommandSpec>> {
        Some(vec![CommandSpec::args_owned(ID, "npm", vec!["install".into(), "-g".into(), format!("{id}@{version}")])
            .with_timeout(UPGRADE_TIMEOUT)])
    }
    fn rollback_support(&self) -> &'static str {
        "reinstall-version"
    }
}
