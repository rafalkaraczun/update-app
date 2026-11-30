//! Rust toolchains and rustup itself, via `rustup check`. These are runtimes:
//! they are never upgraded automatically, only by an explicit click.

use crate::adapter::{run_ok, PackageAdapter};
use crate::exec::{CommandRunner, CommandSpec, UPGRADE_TIMEOUT};
use crate::model::{Outdated, Package};
use crate::versioning::classify;
use anyhow::Result;

pub struct Rustup;
const ID: &str = "rustup";

#[derive(Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub current: String,
    pub new: Option<String>,
}

fn first_token(s: &str) -> String {
    s.split_whitespace().next().unwrap_or("").to_string()
}

/// Lines:
///   `stable-x86_64-pc-windows-msvc - up to date: 1.100.1 (hash date)`
///   `stable-... - Update available : 1.100.0 (hash date) -> 1.101.0 (hash date)`
///   `rustup - Update available : 1.29.3 -> 1.30.0`
pub fn parse_check(stdout: &str) -> Vec<Entry> {
    stdout
        .lines()
        .filter_map(|l| {
            let (name, rest) = l.trim().split_once(" - ")?;
            let lower = rest.to_lowercase();
            let after = rest.split_once(':')?.1.trim();
            if lower.starts_with("update available") {
                let (cur, new) = after.split_once("->")?;
                Some(Entry { name: name.trim().into(), current: first_token(cur), new: Some(first_token(new)) })
            } else if lower.starts_with("up to date") {
                Some(Entry { name: name.trim().into(), current: first_token(after), new: None })
            } else {
                None
            }
        })
        .collect()
}

impl PackageAdapter for Rustup {
    fn id(&self) -> &'static str { ID }
    fn display_name(&self) -> &'static str { "Rust (rustup)" }
    fn is_available(&self, r: &dyn CommandRunner) -> bool { r.exists("rustup") }

    fn list_installed(&self, r: &dyn CommandRunner) -> Result<Vec<Package>> {
        Ok(parse_check(&run_ok(r, CommandSpec::new(ID, "rustup", &["check"]))?)
            .into_iter()
            .map(|e| Package { adapter: ID.into(), id: e.name.clone(), name: e.name, version: e.current, source: Some("rustup".into()) })
            .collect())
    }

    fn list_outdated(&self, r: &dyn CommandRunner) -> Result<Vec<Outdated>> {
        Ok(parse_check(&run_ok(r, CommandSpec::new(ID, "rustup", &["check"]))?)
            .into_iter()
            .filter_map(|e| {
                let new = e.new?;
                Some(Outdated {
                    adapter: ID.into(),
                    kind: Some(if e.name == "rustup" { "self" } else { "toolchain" }.into()),
                    change: classify(&e.current, &new),
                    id: e.name.clone(),
                    name: e.name,
                    current: e.current,
                    available: new,
                    source: Some("rustup".into()),
                    informational: false,
                })
            })
            .collect())
    }

    fn upgrade_commands(&self, p: &Outdated) -> Vec<CommandSpec> {
        if p.kind.as_deref() == Some("self") {
            vec![CommandSpec::new(ID, "rustup", &["self", "update"]).with_timeout(UPGRADE_TIMEOUT)]
        } else {
            vec![CommandSpec::new(ID, "rustup", &["update", &p.id, "--no-self-update"]).with_timeout(UPGRADE_TIMEOUT)]
        }
    }

    /// Toolchains are runtimes: manual only.
    fn never_auto(&self, _p: &Outdated) -> bool { true }

    fn snapshot(&self, r: &dyn CommandRunner) -> Result<String> {
        run_ok(r, CommandSpec::new(ID, "rustup", &["toolchain", "list"]))
    }
}
