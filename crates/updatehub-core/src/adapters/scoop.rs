use crate::adapter::{run_ok, PackageAdapter};
use crate::exec::{CommandRunner, CommandSpec, UPGRADE_TIMEOUT};
use crate::model::{Outdated, Package};
use crate::tableparse::parse_columns;
use crate::versioning::classify;
use anyhow::{Context, Result};
use serde_json::Value;

pub struct Scoop;
const ID: &str = "scoop";

/// `scoop status` (PowerShell table: Name, Installed Version, Latest Version,
/// Missing Dependencies, Info). Held packages and rows without a latest version are skipped.
pub fn parse_status(stdout: &str) -> Vec<Outdated> {
    parse_columns(stdout)
        .into_iter()
        .filter_map(|c| {
            let (name, cur, latest) = (c.first()?.clone(), c.get(1)?.clone(), c.get(2)?.clone());
            let info = c.get(4).cloned().unwrap_or_default().to_lowercase();
            if name.is_empty() || cur.is_empty() || latest.is_empty() || cur == latest || info.contains("held") {
                return None;
            }
            Some(Outdated {
                adapter: ID.into(),
                id: name.clone(),
                name,
                change: classify(&cur, &latest),
                current: cur,
                available: latest,
                source: Some("scoop".into()),
                kind: None,
                informational: false,
            })
        })
        .collect()
}

fn s<'a>(v: &'a Value, a: &str, b: &str) -> &'a str {
    v[a].as_str().or_else(|| v[b].as_str()).unwrap_or("")
}

/// `scoop export` JSON: `{"apps":[{"Name":..,"Version":..,"Source":..}], "buckets":[..]}`.
pub fn parse_export(stdout: &str) -> Result<Vec<Package>> {
    let start = stdout.find('{').unwrap_or(0);
    let v: Value = serde_json::from_str(&stdout[start..]).context("scoop export: invalid JSON")?;
    Ok(v["apps"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or(&[])
        .iter()
        .map(|e| Package {
            adapter: ID.into(),
            id: s(e, "Name", "name").into(),
            name: s(e, "Name", "name").into(),
            version: s(e, "Version", "version").into(),
            source: Some(s(e, "Source", "source").into()).filter(|x: &String| !x.is_empty()),
        })
        .filter(|p| !p.id.is_empty())
        .collect())
}

impl PackageAdapter for Scoop {
    fn id(&self) -> &'static str { ID }
    fn display_name(&self) -> &'static str { "Scoop" }
    fn supported_on_this_os(&self) -> bool { cfg!(windows) }
    fn is_available(&self, r: &dyn CommandRunner) -> bool {
        self.supported_on_this_os() && r.exists("scoop")
    }

    fn list_installed(&self, r: &dyn CommandRunner) -> Result<Vec<Package>> {
        parse_export(&run_ok(r, CommandSpec::new(ID, "scoop", &["export"]))?)
    }

    fn list_outdated(&self, r: &dyn CommandRunner) -> Result<Vec<Outdated>> {
        Ok(parse_status(&run_ok(r, CommandSpec::new(ID, "scoop", &["status"]))?))
    }

    fn upgrade_commands(&self, p: &Outdated) -> Vec<CommandSpec> {
        // Scoop verifies manifest hashes itself; `--skip` is never passed.
        vec![CommandSpec::new(ID, "scoop", &["update", &p.id]).with_timeout(UPGRADE_TIMEOUT)]
    }

    fn snapshot(&self, r: &dyn CommandRunner) -> Result<String> {
        run_ok(r, CommandSpec::new(ID, "scoop", &["export"]))
    }
}
