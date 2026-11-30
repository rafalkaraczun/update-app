use crate::adapter::{run_ok, PackageAdapter};
use crate::exec::{CommandRunner, CommandSpec, UPGRADE_TIMEOUT};
use crate::model::{Outdated, Package};
use crate::versioning::classify;
use anyhow::Result;

pub struct Mas;
const ID: &str = "mas";

/// Splits `  497799835  Xcode  (14.2 -> 14.3)` into (id, name, inner-parens).
fn split_line(line: &str) -> Option<(String, String, String)> {
    let t = line.trim();
    let (id, rest) = t.split_once(char::is_whitespace)?;
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let open = rest.rfind('(')?;
    let close = rest.rfind(')')?;
    if close < open {
        return None;
    }
    Some((id.into(), rest[..open].trim().into(), rest[open + 1..close].trim().into()))
}

/// `mas outdated`: `<id>  <name>  (<current> -> <new>)`.
pub fn parse_outdated(stdout: &str) -> Vec<Outdated> {
    stdout
        .lines()
        .filter_map(|l| {
            let (id, name, inner) = split_line(l)?;
            let (cur, new) = inner.split_once("->")?;
            let (cur, new) = (cur.trim().to_string(), new.trim().to_string());
            Some(Outdated {
                adapter: ID.into(),
                id,
                name,
                change: classify(&cur, &new),
                current: cur,
                available: new,
                source: Some("Mac App Store".into()),
                kind: None,
                informational: false,
            })
        })
        .collect()
}

/// `mas list`: `<id>  <name>  (<version>)`.
pub fn parse_list(stdout: &str) -> Vec<Package> {
    stdout
        .lines()
        .filter_map(|l| {
            let (id, name, ver) = split_line(l)?;
            Some(Package { adapter: ID.into(), id, name, version: ver, source: Some("Mac App Store".into()) })
        })
        .collect()
}

impl PackageAdapter for Mas {
    fn id(&self) -> &'static str { ID }
    fn display_name(&self) -> &'static str { "Mac App Store (mas)" }
    fn supported_on_this_os(&self) -> bool { cfg!(target_os = "macos") }
    fn is_available(&self, r: &dyn CommandRunner) -> bool {
        self.supported_on_this_os() && r.exists("mas")
    }
    fn checks_running_apps(&self) -> bool { true }

    fn list_installed(&self, r: &dyn CommandRunner) -> Result<Vec<Package>> {
        Ok(parse_list(&run_ok(r, CommandSpec::new(ID, "mas", &["list"]))?))
    }

    fn list_outdated(&self, r: &dyn CommandRunner) -> Result<Vec<Outdated>> {
        Ok(parse_outdated(&run_ok(r, CommandSpec::new(ID, "mas", &["outdated"]))?))
    }

    fn upgrade_commands(&self, p: &Outdated) -> Vec<CommandSpec> {
        vec![CommandSpec::new(ID, "mas", &["upgrade", &p.id]).with_timeout(UPGRADE_TIMEOUT)]
    }

    fn snapshot(&self, r: &dyn CommandRunner) -> Result<String> {
        run_ok(r, CommandSpec::new(ID, "mas", &["list"]))
    }
}
