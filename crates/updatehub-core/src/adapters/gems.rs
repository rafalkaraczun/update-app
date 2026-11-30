//! RubyGems. Greyed out when the Ruby in use is OS-managed (e.g. macOS system Ruby):
//! upgrading its gems needs sudo and touches the system, which UpdateHub never does.

use crate::adapter::{run_ok, PackageAdapter};
use crate::exec::{CommandRunner, CommandSpec, UPGRADE_TIMEOUT};
use crate::model::{Outdated, Package};
use crate::versioning::classify;
use anyhow::Result;

pub struct Gems;
const ID: &str = "gem";

pub fn is_system_ruby(gemdir: &str) -> bool {
    let g = gemdir.trim();
    ["/System/", "/Library/Ruby", "/usr/lib/ruby", "/usr/share/rubygems"].iter().any(|p| g.starts_with(p))
}

/// `gem outdated`: `rake (13.0.6 < 13.1.0)`.
pub fn parse_outdated(stdout: &str) -> Vec<Outdated> {
    stdout
        .lines()
        .filter_map(|l| {
            let (name, rest) = l.trim().split_once(" (")?;
            let inner = rest.strip_suffix(')')?;
            let (cur, new) = inner.split_once(" < ")?;
            // Several installed versions: "1.0, 0.9 < 2.0" -> the newest installed is listed first.
            let cur = cur.split(',').next()?.trim().to_string();
            let new = new.trim().to_string();
            Some(Outdated {
                adapter: ID.into(),
                change: classify(&cur, &new),
                id: name.trim().into(),
                name: name.trim().into(),
                current: cur,
                available: new,
                source: Some("rubygems.org".into()),
                kind: None,
                informational: false,
            })
        })
        .collect()
}

/// `gem list --local`: `rake (13.0.6, 12.3.3)` / `bigdecimal (default: 3.1.3)`.
pub fn parse_list(stdout: &str) -> Vec<Package> {
    stdout
        .lines()
        .filter_map(|l| {
            let (name, rest) = l.trim().split_once(" (")?;
            let inner = rest.strip_suffix(')')?;
            let ver = inner.split(',').next()?.trim().trim_start_matches("default:").trim().to_string();
            Some(Package { adapter: ID.into(), id: name.into(), name: name.into(), version: ver, source: Some("rubygems.org".into()) })
        })
        .collect()
}

impl PackageAdapter for Gems {
    fn id(&self) -> &'static str { ID }
    fn display_name(&self) -> &'static str { "Ruby gems" }
    fn is_available(&self, r: &dyn CommandRunner) -> bool {
        if !r.exists("gem") {
            return false;
        }
        let o = r.run(&CommandSpec::new(ID, "gem", &["env", "gemdir"]));
        o.success() && !is_system_ruby(&o.stdout)
    }

    fn list_installed(&self, r: &dyn CommandRunner) -> Result<Vec<Package>> {
        Ok(parse_list(&run_ok(r, CommandSpec::new(ID, "gem", &["list", "--local"]))?))
    }

    fn list_outdated(&self, r: &dyn CommandRunner) -> Result<Vec<Outdated>> {
        Ok(parse_outdated(&run_ok(r, CommandSpec::new(ID, "gem", &["outdated"]))?))
    }

    fn upgrade_commands(&self, p: &Outdated) -> Vec<CommandSpec> {
        vec![CommandSpec::new(ID, "gem", &["update", &p.id]).with_timeout(UPGRADE_TIMEOUT)]
    }

    fn snapshot(&self, r: &dyn CommandRunner) -> Result<String> {
        run_ok(r, CommandSpec::new(ID, "gem", &["list", "--local"]))
    }
    fn rollback_commands(&self, id: &str, version: &str) -> Option<Vec<CommandSpec>> {
        Some(vec![CommandSpec::new(ID, "gem", &["install", id, "-v", version]).with_timeout(UPGRADE_TIMEOUT)])
    }
    fn rollback_support(&self) -> &'static str { "reinstall-version" }
}
