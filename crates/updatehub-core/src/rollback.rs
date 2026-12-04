//! Rollback of one recorded operation: put a package back to the version it had before the
//! upgrade, for managers where that is reliable (`PackageAdapter::rollback_commands`).
//! For the others the snapshot taken before the series stays as a record only.
//! A rollback is always an explicit user action and is logged like any other operation.

use crate::engine::{failure_text, Engine, OpResult};
use crate::model::{ChangeKind, Outdated};

impl Engine {
    fn rollback_result(adapter: &str, pkg: &str, from: &str, to: &str, status: &str, commands: Vec<String>, msg: &str) -> OpResult {
        OpResult {
            key: format!("{adapter}:{pkg}"),
            adapter: adapter.into(),
            package: pkg.into(),
            from: from.into(),
            to: to.into(),
            status: status.into(),
            commands,
            message: msg.into(),
        }
    }

    /// Can the operation `op_id` be rolled back? `Err` carries the reason.
    pub fn rollback_check(&self, op_id: i64) -> Result<(), String> {
        let op = self.history.get_operation(op_id).map_err(|e| format!("{e:#}"))?.ok_or("unknown operation")?;
        if !matches!(op.status.as_str(), "success" | "unverified") {
            return Err(format!("only completed upgrades can be rolled back (status: {})", op.status));
        }
        if op.origin == "rollback" {
            return Err("this entry is itself a rollback".into());
        }
        if op.from_version.is_empty() || op.package == "*" {
            return Err("no previous version is recorded".into());
        }
        let a = self.adapter(&op.adapter).ok_or("unknown adapter")?;
        if a.rollback_commands(&op.package, &op.from_version).is_none() {
            return Err(format!("{} cannot roll back automatically (the snapshot is a record only)", a.display_name()));
        }
        let later = self.history.recent_operations(5000).map_err(|e| format!("{e:#}"))?;
        if later.iter().any(|o| {
            o.id > op.id && o.origin == "rollback" && o.status == "success" && o.adapter == op.adapter && o.package == op.package
        }) {
            return Err("already rolled back".into());
        }
        Ok(())
    }

    /// Ids of recorded operations that can currently be rolled back (for the history view).
    pub fn rollbackable_ops(&self, limit: usize) -> Vec<i64> {
        let Ok(ops) = self.history.recent_operations(limit.max(5000)) else { return vec![] };
        ops.iter()
            .filter(|o| matches!(o.status.as_str(), "success" | "unverified") && o.origin != "rollback")
            .filter(|o| !o.from_version.is_empty() && o.package != "*")
            .filter(|o| self.adapter(&o.adapter).is_some_and(|a| a.rollback_commands(&o.package, &o.from_version).is_some()))
            .filter(|o| {
                !ops.iter().any(|r| {
                    r.id > o.id && r.origin == "rollback" && r.status == "success" && r.adapter == o.adapter && r.package == o.package
                })
            })
            .map(|o| o.id)
            .collect()
    }

    pub fn rollback(&self, op_id: i64, dry_run: bool) -> OpResult {
        let Ok(Some(op)) = self.history.get_operation(op_id) else {
            return Self::rollback_result("", "", "", "", "refused", vec![], "unknown operation");
        };
        let (ad, pkg, now_v, back_v) = (op.adapter.as_str(), op.package.as_str(), op.to_version.as_str(), op.from_version.as_str());
        if let Err(why) = self.rollback_check(op_id) {
            if !dry_run {
                self.history.log_operation(ad, pkg, now_v, back_v, "rollback", "refused", &why, &[]);
            }
            return Self::rollback_result(ad, pkg, now_v, back_v, "refused", vec![], &why);
        }
        let a = self.adapter(ad).expect("checked above");
        let cmds = a.rollback_commands(pkg, back_v).expect("checked above");
        let lines: Vec<String> = cmds.iter().map(|c| c.display()).collect();
        if dry_run {
            return Self::rollback_result(ad, pkg, now_v, back_v, "dry-run", lines, "");
        }
        // Same elevation rule as upgrades.
        let as_pkg = Outdated {
            adapter: ad.into(), id: pkg.into(), name: pkg.into(), current: now_v.into(), available: back_v.into(),
            source: None, change: ChangeKind::Unknown, kind: None, informational: false,
        };
        if a.requires_elevation(&as_pkg) && !self.is_elevated() {
            let msg = "requires administrator rights (start UpdateHub elevated to do this)";
            self.history.log_operation(ad, pkg, now_v, back_v, "rollback", "needs-elevation", msg, &lines);
            return Self::rollback_result(ad, pkg, now_v, back_v, "needs-elevation", lines, msg);
        }
        let lock = self.manager_lock(a.id());
        let _turn = lock.lock().unwrap_or_else(|e| e.into_inner());
        // Safety net: snapshot before changing anything, like for upgrades.
        if let Err(e) = self.write_snapshot(a) {
            let msg = format!("snapshot failed, rollback aborted: {e:#}");
            self.history.log_operation(ad, pkg, now_v, back_v, "rollback", "failed", &msg, &lines);
            return Self::rollback_result(ad, pkg, now_v, back_v, "failed", lines, &msg);
        }
        for c in &cmds {
            let out = self.runner.run(c);
            if !out.success() {
                let msg = failure_text(&out);
                self.history.log_operation(ad, pkg, now_v, back_v, "rollback", "failed", &msg, &lines);
                return Self::rollback_result(ad, pkg, now_v, back_v, "failed", lines, &msg);
            }
        }
        let (status, msg) = match a.list_installed(self.runner.as_ref()).ok().and_then(|l| l.into_iter().find(|x| x.id == pkg)) {
            Some(p) if p.version == back_v => ("success", String::new()),
            Some(p) => ("unverified", format!("installed version is {}, expected {}", p.version, back_v)),
            None => ("unverified", "could not re-read installed version".into()),
        };
        self.history.log_operation(ad, pkg, now_v, back_v, "rollback", status, &msg, &lines);
        Self::rollback_result(ad, pkg, now_v, back_v, status, lines, &msg)
    }
}
