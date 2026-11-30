use crate::adapter::{run_ok, PackageAdapter};
use crate::exec::{CommandRunner, CommandSpec, UPGRADE_TIMEOUT};
use crate::model::{Outdated, Package};
use crate::versioning::classify;
use anyhow::{Context, Result};
use serde_json::Value;

pub struct Pipx;
const ID: &str = "pipx";

pub fn parse_installed(stdout: &str) -> Result<Vec<Package>> {
    let v: Value = serde_json::from_str(stdout.trim()).context("pipx list: invalid JSON")?;
    let mut out = vec![];
    if let Some(venvs) = v["venvs"].as_object() {
        for (name, info) in venvs {
            let main = &info["metadata"]["main_package"];
            out.push(Package {
                adapter: ID.into(),
                id: name.clone(),
                name: name.clone(),
                version: main["package_version"].as_str().unwrap_or("").into(),
                source: Some("PyPI".into()),
            });
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

fn norm(s: &str) -> String {
    s.to_lowercase().replace(['_', '.'], "-")
}

/// Parses `pip list --outdated --format=json`, picking the main package of a tool venv.
pub fn parse_pip_outdated(
    adapter: &str,
    venv: &str,
    current_hint: &str,
    stdout: &str,
) -> Result<Option<Outdated>> {
    let s = stdout.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let v: Value = serde_json::from_str(s).context("pip list --outdated: invalid JSON")?;
    for e in v.as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        if norm(e["name"].as_str().unwrap_or("")) == norm(venv) {
            let cur = e["version"].as_str().unwrap_or(current_hint).to_string();
            let latest = e["latest_version"].as_str().unwrap_or("").to_string();
            if latest.is_empty() || latest == cur {
                return Ok(None);
            }
            return Ok(Some(Outdated {
                adapter: adapter.into(),
                id: venv.into(),
                name: venv.into(),
                change: classify(&cur, &latest),
                current: cur,
                available: latest,
                source: Some("PyPI".into()),
                kind: None,
                informational: false,
            }));
        }
    }
    Ok(None)
}

impl PackageAdapter for Pipx {
    fn id(&self) -> &'static str {
        ID
    }
    fn display_name(&self) -> &'static str {
        "pipx"
    }
    fn is_available(&self, r: &dyn CommandRunner) -> bool {
        r.exists("pipx")
    }

    fn list_installed(&self, r: &dyn CommandRunner) -> Result<Vec<Package>> {
        parse_installed(&run_ok(r, CommandSpec::new(ID, "pipx", &["list", "--json"]))?)
    }

    fn list_outdated(&self, r: &dyn CommandRunner) -> Result<Vec<Outdated>> {
        let mut out = vec![];
        for p in self.list_installed(r)? {
            // Runs pip inside the tool's own venv: never touches system Python (PEP 668).
            let o = r.run(&CommandSpec::new(
                ID,
                "pipx",
                &["runpip", &p.id, "list", "--outdated", "--format=json"],
            ));
            if !o.success() {
                anyhow::bail!("pipx runpip {} failed: {}", p.id, o.stderr.trim());
            }
            if let Some(x) = parse_pip_outdated(ID, &p.id, &p.version, &o.stdout)? {
                out.push(x);
            }
        }
        Ok(out)
    }

    fn upgrade_commands(&self, p: &Outdated) -> Vec<CommandSpec> {
        vec![CommandSpec::new(ID, "pipx", &["upgrade", &p.id]).with_timeout(UPGRADE_TIMEOUT)]
    }

    fn snapshot(&self, r: &dyn CommandRunner) -> Result<String> {
        run_ok(r, CommandSpec::new(ID, "pipx", &["list", "--json"]))
    }
    fn rollback_commands(&self, id: &str, version: &str) -> Option<Vec<CommandSpec>> {
        Some(vec![CommandSpec::args_owned(ID, "pipx", vec!["install".into(), "--force".into(), format!("{id}=={version}")])
            .with_timeout(UPGRADE_TIMEOUT)])
    }
    fn rollback_support(&self) -> &'static str {
        "reinstall-version"
    }
}
