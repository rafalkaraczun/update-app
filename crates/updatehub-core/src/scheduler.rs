//! One scheduler cycle: lightweight check, notification bookkeeping, and
//! (only when every gate allows it) automatic upgrades under the policies.
//! The timer loop itself lives in the app; this module is pure logic + the cycle.

use crate::engine::{AdapterReport, Engine, OpResult, OutdatedRow, UpgradeKind, UpgradeOpts};
use crate::policy::Decision;
use crate::sysstate::{self};
use chrono::NaiveTime;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize)]
pub struct NewUpdate {
    pub key: String,
    pub name: String,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CycleOutcome {
    pub reports: Vec<AdapterReport>,
    /// Updates not announced before (to notify about).
    pub new_updates: Vec<NewUpdate>,
    pub auto_results: Vec<OpResult>,
    /// Why eligible auto-upgrades did not run (service window, battery, ...).
    pub auto_skipped_reason: Option<String>,
    /// Count shown on the tray icon: updates the user can act on.
    pub actionable: usize,
}

fn is_actionable(r: &OutdatedRow) -> bool {
    !matches!(r.decision, Decision::Ignored | Decision::Held | Decision::InfoOnly)
}

impl Engine {
    fn notified_path(&self) -> std::path::PathBuf {
        self.dir.join("notified.json")
    }

    fn load_notified(&self) -> BTreeMap<String, String> {
        std::fs::read_to_string(self.notified_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// Returns updates not announced yet, and remembers them. Entries for packages that
    /// are no longer outdated are pruned, so a later new version notifies again.
    fn take_new_updates(&self, reports: &[AdapterReport]) -> Vec<NewUpdate> {
        let old = self.load_notified();
        let mut now = BTreeMap::new();
        let mut fresh = vec![];
        for row in reports.iter().flat_map(|r| &r.outdated).filter(|r| is_actionable(r)) {
            let key = row.item.key();
            if old.get(&key) != Some(&row.item.available) {
                fresh.push(NewUpdate {
                    key: key.clone(),
                    name: row.item.name.clone(),
                    from: row.item.current.clone(),
                    to: row.item.available.clone(),
                });
            }
            now.insert(key, row.item.available.clone());
        }
        let _ = std::fs::create_dir_all(&self.dir);
        let _ = std::fs::write(self.notified_path(), serde_json::to_string(&now).unwrap_or_default());
        fresh
    }

    /// `auto`: allow policy-driven upgrades in this cycle (still needs the master switch and gates).
    /// With `dry_run` the upgrades are only described.
    pub fn run_cycle(&self, now: NaiveTime, auto: bool, dry_run: bool) -> CycleOutcome {
        let mut reports = self.check_all();
        let mut auto_results = vec![];
        let mut reason = None;

        let candidates: Vec<_> = reports
            .iter()
            .flat_map(|r| r.outdated.iter())
            .filter(|r| r.decision == Decision::Allow)
            .map(|r| r.item.clone())
            .collect();

        if auto && !candidates.is_empty() {
            let cfg = self.config();
            let state = if cfg.schedule.window_enabled || !cfg.schedule.allow_on_battery || !cfg.schedule.allow_metered {
                self.system_state()
            } else {
                Default::default()
            };
            match sysstate::auto_gate(&cfg.schedule, now, &state) {
                Ok(()) => {
                    auto_results = self.upgrade(
                        &candidates,
                        UpgradeKind::Auto,
                        UpgradeOpts { dry_run, ignore_running: false },
                    );
                    if !dry_run && auto_results.iter().any(|r| r.status == "success" || r.status == "unverified") {
                        reports = self.check_all(); // refresh what is still outdated
                    }
                }
                Err(why) => reason = Some(why),
            }
        }

        let new_updates = self.take_new_updates(&reports);
        let actionable = reports.iter().flat_map(|r| &r.outdated).filter(|r| is_actionable(r)).count();
        CycleOutcome { reports, new_updates, auto_results, auto_skipped_reason: reason, actionable }
    }
}
