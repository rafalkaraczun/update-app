//! conda / mamba, **base environment only**. Outdated packages come from a solver
//! dry-run (`update --all --dry-run --json`); only name/version pairs that move forward
//! are reported (new dependencies and downgrades are ignored). Updating `python` in base
//! is never automatic.

use crate::adapter::{run_ok, PackageAdapter};
use crate::exec::{CommandRunner, CommandSpec, UPGRADE_TIMEOUT};
use crate::model::{Outdated, Package};
use crate::versioning::{classify, is_newer};
use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;

pub struct Conda;
const ID: &str = "conda";

fn program(r: &dyn CommandRunner) -> &'static str {
    if r.exists("conda") { "conda" } else { "mamba" }
}

/// conda sometimes prints warnings before the JSON document.
fn json(stdout: &str) -> Result<Value> {
    let start = stdout.find(['{', '[']).context("conda: no JSON in output")?;
    serde_json::from_str(&stdout[start..]).context("conda: invalid JSON")
}

pub fn parse_dry_run(stdout: &str, program: &str) -> Result<Vec<Outdated>> {
    let v = json(stdout)?;
    let map = |key: &str| -> BTreeMap<String, String> {
        v["actions"][key]
            .as_array()
            .map(|a| a.as_slice())
            .unwrap_or(&[])
            .iter()
            .filter_map(|e| Some((e["name"].as_str()?.to_string(), e["version"].as_str()?.to_string())))
            .collect()
    };
    let (link, unlink) = (map("LINK"), map("UNLINK"));
    let mut out = vec![];
    for (name, new) in link {
        if let Some(old) = unlink.get(&name) {
            if is_newer(old, &new) {
                out.push(Outdated {
                    adapter: ID.into(),
                    change: classify(old, &new),
                    id: name.clone(),
                    name,
                    current: old.clone(),
                    available: new,
                    source: Some("conda base".into()),
                    kind: Some(program.into()),
                    informational: false,
                });
            }
        }
    }
    Ok(out)
}

pub fn parse_installed(stdout: &str) -> Result<Vec<Package>> {
    Ok(json(stdout)?
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or(&[])
        .iter()
        .filter_map(|e| {
            let n = e["name"].as_str()?.to_string();
            Some(Package {
                adapter: ID.into(),
                id: n.clone(),
                name: n,
                version: e["version"].as_str().unwrap_or("").into(),
                source: e["channel"].as_str().map(String::from),
            })
        })
        .collect())
}

impl PackageAdapter for Conda {
    fn id(&self) -> &'static str { ID }
    fn display_name(&self) -> &'static str { "conda (base)" }
    fn is_available(&self, r: &dyn CommandRunner) -> bool { r.exists("conda") || r.exists("mamba") }

    fn list_installed(&self, r: &dyn CommandRunner) -> Result<Vec<Package>> {
        parse_installed(&run_ok(r, CommandSpec::new(ID, program(r), &["list", "-n", "base", "--json"]))?)
    }

    fn list_outdated(&self, r: &dyn CommandRunner) -> Result<Vec<Outdated>> {
        let prog = program(r);
        let spec = CommandSpec::new(ID, prog, &["update", "-n", "base", "--all", "--dry-run", "--json"])
            .with_timeout(Duration::from_secs(600));
        parse_dry_run(&run_ok(r, spec)?, prog)
    }

    fn upgrade_commands(&self, p: &Outdated) -> Vec<CommandSpec> {
        // Same program that produced the dry-run (conda, else mamba).
        let prog = if p.kind.as_deref() == Some("mamba") { "mamba" } else { "conda" };
        let spec = format!("{}=={}", p.id, p.available);
        vec![CommandSpec::new(ID, prog, &["update", "-n", "base", "-y", &spec]).with_timeout(UPGRADE_TIMEOUT)]
    }

    fn never_auto(&self, p: &Outdated) -> bool { p.id == "python" }

    fn snapshot(&self, r: &dyn CommandRunner) -> Result<String> {
        run_ok(r, CommandSpec::new(ID, program(r), &["list", "-n", "base", "--explicit"]))
    }
}
