//! .NET global tools. There is no `outdated` command, so each tool is looked up with
//! `dotnet tool search <id> --exact-match`.

use crate::adapter::{run_ok, PackageAdapter};
use crate::exec::{CommandRunner, CommandSpec, UPGRADE_TIMEOUT};
use crate::model::{Outdated, Package};
use crate::tableparse::parse_columns;
use crate::versioning::{classify, is_newer};
use anyhow::Result;

pub struct DotnetTools;
const ID: &str = "dotnet-tool";

/// `dotnet tool list -g`: Package Id, Version, Commands.
pub fn parse_list(stdout: &str) -> Vec<Package> {
    parse_columns(stdout)
        .into_iter()
        .filter(|c| c.len() >= 2 && !c[0].is_empty())
        .map(|c| Package { adapter: ID.into(), id: c[0].clone(), name: c[0].clone(), version: c[1].clone(), source: Some("NuGet".into()) })
        .collect()
}

/// `dotnet tool search`: first column is the package id, second the latest version.
pub fn parse_search_latest(stdout: &str, id: &str) -> Option<String> {
    parse_columns(stdout)
        .into_iter()
        .find(|c| c.len() >= 2 && c[0].eq_ignore_ascii_case(id))
        .map(|c| c[1].clone())
        .filter(|v| !v.is_empty())
}

fn safe(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
}

impl PackageAdapter for DotnetTools {
    fn id(&self) -> &'static str { ID }
    fn display_name(&self) -> &'static str { ".NET tools" }
    fn is_available(&self, r: &dyn CommandRunner) -> bool { r.exists("dotnet") }

    fn list_installed(&self, r: &dyn CommandRunner) -> Result<Vec<Package>> {
        Ok(parse_list(&run_ok(r, CommandSpec::new(ID, "dotnet", &["tool", "list", "-g"]))?))
    }

    fn list_outdated(&self, r: &dyn CommandRunner) -> Result<Vec<Outdated>> {
        let installed = self.list_installed(r)?;
        let (mut out, mut ok, mut failed) = (vec![], 0usize, vec![]);
        for p in &installed {
            if !safe(&p.id) {
                continue;
            }
            let o = r.run(&CommandSpec::new(ID, "dotnet", &["tool", "search", &p.id, "--exact-match", "--take", "1"]));
            if !o.success() {
                failed.push(p.id.clone());
                continue;
            }
            ok += 1;
            if let Some(latest) = parse_search_latest(&o.stdout, &p.id) {
                if is_newer(&p.version, &latest) {
                    out.push(Outdated {
                        adapter: ID.into(),
                        change: classify(&p.version, &latest),
                        id: p.id.clone(),
                        name: p.id.clone(),
                        current: p.version.clone(),
                        available: latest,
                        source: Some("NuGet".into()),
                        kind: None,
                        informational: false,
                    });
                }
            }
        }
        // A private / unlisted tool must not break the whole adapter, but total failure must show.
        if ok == 0 && !failed.is_empty() {
            anyhow::bail!("dotnet tool search failed for: {}", failed.join(", "));
        }
        Ok(out)
    }

    fn upgrade_commands(&self, p: &Outdated) -> Vec<CommandSpec> {
        vec![CommandSpec::new(ID, "dotnet", &["tool", "update", "-g", &p.id, "--version", &p.available]).with_timeout(UPGRADE_TIMEOUT)]
    }

    fn snapshot(&self, r: &dyn CommandRunner) -> Result<String> {
        run_ok(r, CommandSpec::new(ID, "dotnet", &["tool", "list", "-g"]))
    }
    fn rollback_support(&self) -> &'static str { "reinstall-version" }
}
