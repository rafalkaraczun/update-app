use crate::adapter::{run_ok, PackageAdapter};
use crate::exec::{CommandRunner, CommandSpec, UPGRADE_TIMEOUT};
use crate::model::{Outdated, Package};
use crate::versioning::{classify, is_newer};
use anyhow::{Context, Result};
use serde_json::Value;

pub struct ComposerGlobal;
const ID: &str = "composer";

fn start(s: &str) -> &str {
    s.find(['{', '[']).map(|i| &s[i..]).unwrap_or(s)
}

/// `composer global outdated --direct --format=json`: `{"installed":[{"name","version","latest",...}]}`.
pub fn parse_outdated(stdout: &str) -> Result<Vec<Outdated>> {
    let v: Value = serde_json::from_str(start(stdout.trim())).context("composer outdated: invalid JSON")?;
    let mut out = vec![];
    for p in v["installed"].as_array().into_iter().flatten() {
        let name = p["name"].as_str().unwrap_or("");
        let (cur, latest) = (p["version"].as_str().unwrap_or(""), p["latest"].as_str().unwrap_or(""));
        let (cur, latest) = (cur.trim_start_matches('v'), latest.trim_start_matches('v'));
        if name.is_empty() || !is_newer(cur, latest) {
            continue;
        }
        out.push(Outdated {
            adapter: ID.into(),
            change: classify(cur, latest),
            id: name.into(),
            name: name.into(),
            current: cur.into(),
            available: latest.into(),
            source: Some("packagist".into()),
            kind: None,
            informational: false,
        });
    }
    Ok(out)
}

/// `composer global show --format=json`.
pub fn parse_installed(stdout: &str) -> Result<Vec<Package>> {
    let v: Value = serde_json::from_str(start(stdout.trim())).context("composer show: invalid JSON")?;
    Ok(v["installed"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let n = p["name"].as_str()?;
            Some(Package {
                adapter: ID.into(),
                id: n.into(),
                name: n.into(),
                version: p["version"].as_str().unwrap_or("").trim_start_matches('v').into(),
                source: Some("packagist".into()),
            })
        })
        .collect())
}

impl PackageAdapter for ComposerGlobal {
    fn id(&self) -> &'static str { ID }
    fn display_name(&self) -> &'static str { "Composer (global)" }
    fn is_available(&self, r: &dyn CommandRunner) -> bool { r.exists("composer") }

    fn list_installed(&self, r: &dyn CommandRunner) -> Result<Vec<Package>> {
        parse_installed(&run_ok(r, CommandSpec::new(ID, "composer", &["global", "show", "--format=json", "--no-interaction"]))?)
    }

    fn list_outdated(&self, r: &dyn CommandRunner) -> Result<Vec<Outdated>> {
        parse_outdated(&run_ok(
            r,
            CommandSpec::new(ID, "composer", &["global", "outdated", "--direct", "--format=json", "--no-interaction"]),
        )?)
    }

    fn upgrade_commands(&self, p: &Outdated) -> Vec<CommandSpec> {
        vec![CommandSpec::args_owned(
            ID,
            "composer",
            vec!["global".into(), "require".into(), format!("{}:{}", p.id, p.available), "--no-interaction".into()],
        )
        .with_timeout(UPGRADE_TIMEOUT)]
    }

    fn rollback_commands(&self, id: &str, version: &str) -> Option<Vec<CommandSpec>> {
        Some(vec![CommandSpec::args_owned(
            ID,
            "composer",
            vec!["global".into(), "require".into(), format!("{id}:{version}"), "--no-interaction".into()],
        )
        .with_timeout(UPGRADE_TIMEOUT)])
    }

    fn snapshot(&self, r: &dyn CommandRunner) -> Result<String> {
        run_ok(r, CommandSpec::new(ID, "composer", &["global", "show", "--format=json", "--no-interaction"]))
    }
    fn rollback_support(&self) -> &'static str { "reinstall-version" }
}
