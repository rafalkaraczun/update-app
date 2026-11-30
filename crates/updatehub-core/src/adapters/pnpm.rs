use crate::adapter::{run_ok, PackageAdapter};
use crate::exec::{CommandRunner, CommandSpec, UPGRADE_TIMEOUT};
use crate::model::{Outdated, Package};
use crate::versioning::{classify, is_newer};
use anyhow::{Context, Result};
use serde_json::Value;

pub struct PnpmGlobal;
const ID: &str = "pnpm";

/// `pnpm outdated -g --format json`: `{ "pkg": {"current","latest","wanted",...} }`.
pub fn parse_outdated(stdout: &str) -> Result<Vec<Outdated>> {
    let t = stdout.trim();
    if t.is_empty() {
        return Ok(vec![]);
    }
    let v: Value = serde_json::from_str(t).context("pnpm outdated: invalid JSON")?;
    let mut out = vec![];
    for (name, i) in v.as_object().into_iter().flatten() {
        let (cur, latest) = (i["current"].as_str().unwrap_or(""), i["latest"].as_str().unwrap_or(""));
        if cur.is_empty() || latest.is_empty() || !is_newer(cur, latest) {
            continue;
        }
        out.push(Outdated {
            adapter: ID.into(),
            change: classify(cur, latest),
            id: name.clone(),
            name: name.clone(),
            current: cur.into(),
            available: latest.into(),
            source: Some("npm registry".into()),
            kind: None,
            informational: false,
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// `pnpm list -g --json`: `[{"dependencies": {"name": {"version": ".."}}}]`.
pub fn parse_installed(stdout: &str) -> Result<Vec<Package>> {
    let v: Value = serde_json::from_str(stdout.trim()).context("pnpm list: invalid JSON")?;
    let mut out = vec![];
    for root in v.as_array().into_iter().flatten() {
        for (name, i) in root["dependencies"].as_object().into_iter().flatten() {
            out.push(Package {
                adapter: ID.into(),
                id: name.clone(),
                name: name.clone(),
                version: i["version"].as_str().unwrap_or("").into(),
                source: Some("npm registry".into()),
            });
        }
    }
    Ok(out)
}

impl PackageAdapter for PnpmGlobal {
    fn id(&self) -> &'static str { ID }
    fn display_name(&self) -> &'static str { "pnpm (global)" }
    fn is_available(&self, r: &dyn CommandRunner) -> bool { r.exists("pnpm") }

    fn list_installed(&self, r: &dyn CommandRunner) -> Result<Vec<Package>> {
        parse_installed(&run_ok(r, CommandSpec::new(ID, "pnpm", &["list", "-g", "--json"]))?)
    }

    fn list_outdated(&self, r: &dyn CommandRunner) -> Result<Vec<Outdated>> {
        // Exit code 1 means "something is outdated"; stdout still holds the JSON.
        let o = r.run(&CommandSpec::new(ID, "pnpm", &["outdated", "-g", "--format", "json"]));
        if o.timed_out || !matches!(o.exit_code, Some(0) | Some(1)) {
            anyhow::bail!("pnpm outdated failed (exit {:?}): {}", o.exit_code, o.stderr.trim());
        }
        parse_outdated(&o.stdout)
    }

    fn upgrade_commands(&self, p: &Outdated) -> Vec<CommandSpec> {
        vec![CommandSpec::args_owned(ID, "pnpm", vec!["add".into(), "-g".into(), format!("{}@{}", p.id, p.available)])
            .with_timeout(UPGRADE_TIMEOUT)]
    }

    fn rollback_commands(&self, id: &str, version: &str) -> Option<Vec<CommandSpec>> {
        Some(vec![CommandSpec::args_owned(ID, "pnpm", vec!["add".into(), "-g".into(), format!("{id}@{version}")]).with_timeout(UPGRADE_TIMEOUT)])
    }

    fn snapshot(&self, r: &dyn CommandRunner) -> Result<String> {
        run_ok(r, CommandSpec::new(ID, "pnpm", &["list", "-g", "--json"]))
    }
    fn rollback_support(&self) -> &'static str { "reinstall-version" }
}
