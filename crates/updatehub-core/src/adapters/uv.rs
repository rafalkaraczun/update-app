use super::pipx::parse_pip_outdated;
use crate::adapter::{run_ok, PackageAdapter};
use crate::exec::{CommandRunner, CommandSpec, UPGRADE_TIMEOUT};
use crate::model::{Outdated, Package};
use anyhow::Result;

pub struct UvTool;
const ID: &str = "uv-tool";

/// `uv tool list`: "name vX.Y.Z" lines, followed by "- executable" lines.
pub fn parse_list(stdout: &str) -> Vec<Package> {
    stdout
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('-') && !l.starts_with(' '))
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let name = it.next()?;
            let ver = it.next()?.trim_start_matches('v');
            Some(Package {
                adapter: ID.into(),
                id: name.into(),
                name: name.into(),
                version: ver.into(),
                source: Some("PyPI".into()),
            })
        })
        .collect()
}

fn tool_python(dir: &str, name: &str) -> String {
    let dir = dir.trim_end_matches(['/', '\\']);
    if cfg!(windows) {
        format!("{dir}\\{name}\\Scripts\\python.exe")
    } else {
        format!("{dir}/{name}/bin/python")
    }
}

impl PackageAdapter for UvTool {
    fn id(&self) -> &'static str {
        ID
    }
    fn display_name(&self) -> &'static str {
        "uv tool"
    }
    fn is_available(&self, r: &dyn CommandRunner) -> bool {
        r.exists("uv")
    }

    fn list_installed(&self, r: &dyn CommandRunner) -> Result<Vec<Package>> {
        Ok(parse_list(&run_ok(r, CommandSpec::new(ID, "uv", &["tool", "list"]))?))
    }

    fn list_outdated(&self, r: &dyn CommandRunner) -> Result<Vec<Outdated>> {
        let installed = self.list_installed(r)?;
        if installed.is_empty() {
            return Ok(vec![]);
        }
        let dir = run_ok(r, CommandSpec::new(ID, "uv", &["tool", "dir"]))?;
        let mut out = vec![];
        for p in installed {
            let py = tool_python(dir.trim(), &p.id);
            let o = r.run(&CommandSpec::new(
                ID,
                "uv",
                &["pip", "list", "--outdated", "--format=json", "--python", &py],
            ));
            if !o.success() {
                anyhow::bail!("uv pip list for {} failed: {}", p.id, o.stderr.trim());
            }
            if let Some(x) = parse_pip_outdated(ID, &p.id, &p.version, &o.stdout)? {
                out.push(x);
            }
        }
        Ok(out)
    }

    fn upgrade_commands(&self, p: &Outdated) -> Vec<CommandSpec> {
        vec![CommandSpec::new(ID, "uv", &["tool", "upgrade", &p.id]).with_timeout(UPGRADE_TIMEOUT)]
    }

    fn rollback_commands(&self, id: &str, version: &str) -> Option<Vec<CommandSpec>> {
        Some(vec![CommandSpec::args_owned(ID, "uv", vec!["tool".into(), "install".into(), "--force".into(), format!("{id}=={version}")])
            .with_timeout(UPGRADE_TIMEOUT)])
    }

    fn rollback_support(&self) -> &'static str {
        "reinstall-version"
    }

    fn snapshot(&self, r: &dyn CommandRunner) -> Result<String> {
        run_ok(r, CommandSpec::new(ID, "uv", &["tool", "list"]))
    }
}
