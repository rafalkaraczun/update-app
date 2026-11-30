use crate::exec::{CommandRunner, CommandSpec};
use crate::model::{Outdated, Package};
use anyhow::Result;

/// One package manager. Adding a new one = one file + one line in `adapters::all()`.
///
/// Upgrades are never executed by the adapter itself: it only *describes* the
/// commands (`upgrade_commands`). The engine runs them after the policy layer
/// has issued an `Authorization`, so dry-run shows exactly what would run.
pub trait PackageAdapter: Send + Sync {
    fn id(&self) -> &'static str;
    fn display_name(&self) -> &'static str;
    /// Does this adapter run on the current OS at all?
    fn supported_on_this_os(&self) -> bool {
        true
    }
    fn is_available(&self, r: &dyn CommandRunner) -> bool;
    fn list_installed(&self, r: &dyn CommandRunner) -> Result<Vec<Package>>;
    fn list_outdated(&self, r: &dyn CommandRunner) -> Result<Vec<Outdated>>;
    /// Exact commands that upgrading `pkg` would run.
    fn upgrade_commands(&self, pkg: &Outdated) -> Vec<CommandSpec>;
    fn requires_elevation(&self, _pkg: &Outdated) -> bool {
        false
    }
    /// Runtimes and similar: never upgraded automatically, only by an explicit click.
    fn never_auto(&self, _pkg: &Outdated) -> bool {
        false
    }
    /// GUI-app managers (winget, Homebrew) skip apps that are currently running.
    fn checks_running_apps(&self) -> bool {
        false
    }
    /// Export of the current state (taken before any upgrade series).
    fn snapshot(&self, r: &dyn CommandRunner) -> Result<String>;
    /// Commands that put `id` back to `version`, if this manager can do that reliably.
    /// `None` means the snapshot is a record only (no automatic rollback).
    fn rollback_commands(&self, _id: &str, _version: &str) -> Option<Vec<CommandSpec>> {
        None
    }
    /// Whether the snapshot allows a real rollback, or is a record only.
    fn rollback_support(&self) -> &'static str {
        "record-only"
    }
}

pub fn run_ok(r: &dyn CommandRunner, spec: CommandSpec) -> Result<String> {
    let out = r.run(&spec);
    if out.timed_out {
        anyhow::bail!("timeout: {}", spec.display());
    }
    if !out.success() {
        anyhow::bail!(
            "`{}` failed (exit {:?}): {}",
            spec.display(),
            out.exit_code,
            out.stderr.trim()
        );
    }
    Ok(out.stdout)
}
