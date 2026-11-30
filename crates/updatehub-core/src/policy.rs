//! The only place that can authorize an upgrade. `Authorization` has a private
//! field, so code outside this module cannot forge one; the engine refuses to
//! run upgrade commands without it.

use crate::config::{Config, Mode};
use crate::model::{ChangeKind, Outdated};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// Scheduler, according to policy.
    Auto,
    /// The user clicked.
    Manual,
}

#[derive(Debug, Clone)]
pub struct Authorization {
    pub origin: Origin,
    pub key: String,
    pub to: String,
    _seal: (),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Decision {
    /// Automatic upgrade is allowed.
    Allow,
    /// Notify only; the user may still upgrade manually.
    NotifyOnly,
    /// Notify only because this is a major / unknown jump and `allow_major` is off.
    MajorBlocked,
    /// Held by `pin`.
    Held,
    Ignored,
    /// Information only (e.g. Microsoft Store).
    InfoOnly,
}

pub fn decide(cfg: &Config, p: &Outdated) -> Decision {
    if p.informational {
        return Decision::InfoOnly;
    }
    let rule = cfg.rule_for(&p.adapter, &p.id);
    match rule.mode {
        Mode::Ignore => Decision::Ignored,
        Mode::Pin => Decision::Held,
        Mode::Notify => Decision::NotifyOnly,
        Mode::Auto => {
            let big = matches!(p.change, ChangeKind::Major | ChangeKind::Unknown);
            if big && !rule.allow_major {
                Decision::MajorBlocked
            } else {
                Decision::Allow
            }
        }
    }
}

fn make(origin: Origin, p: &Outdated) -> Authorization {
    Authorization { origin, key: p.key(), to: p.available.clone(), _seal: () }
}

/// Scheduler path: only what the policy explicitly allows.
pub fn authorize_auto(cfg: &Config, p: &Outdated) -> Result<Authorization, Decision> {
    match decide(cfg, p) {
        Decision::Allow => Ok(make(Origin::Auto, p)),
        other => Err(other),
    }
}

/// A click on "Update". Refused for informational and pinned packages
/// (un-pin first); ignored/notify packages may be updated by an explicit click.
pub fn authorize_manual(cfg: &Config, p: &Outdated) -> Result<Authorization, String> {
    if p.informational {
        return Err("information only (not upgraded by UpdateHub)".into());
    }
    if cfg.rule_for(&p.adapter, &p.id).mode == Mode::Pin {
        return Err("pinned: change the policy first".into());
    }
    Ok(make(Origin::Manual, p))
}

/// "Update all safe": a click that excludes major / unknown-scheme jumps.
pub fn authorize_manual_safe(cfg: &Config, p: &Outdated) -> Result<Authorization, String> {
    if matches!(p.change, ChangeKind::Major | ChangeKind::Unknown) {
        return Err("major or unrecognised version jump: not part of 'safe'".into());
    }
    authorize_manual(cfg, p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Rule;

    fn pkg(change: ChangeKind) -> Outdated {
        Outdated {
            adapter: "npm".into(), id: "x".into(), name: "x".into(), current: "1.0.0".into(),
            available: "2.0.0".into(), source: None, change, kind: None, informational: false,
        }
    }

    #[test]
    fn default_is_notify_and_never_auto() {
        let cfg = Config::default();
        for c in [ChangeKind::Patch, ChangeKind::Minor, ChangeKind::Major, ChangeKind::Unknown] {
            assert!(authorize_auto(&cfg, &pkg(c)).is_err());
        }
    }

    #[test]
    fn auto_blocks_major_by_default() {
        let mut cfg = Config::default();
        cfg.adapters.insert("npm".into(), Rule { mode: Mode::Auto, ..Rule::default() });
        assert!(authorize_auto(&cfg, &pkg(ChangeKind::Minor)).is_ok());
        assert_eq!(authorize_auto(&cfg, &pkg(ChangeKind::Major)).unwrap_err(), Decision::MajorBlocked);
        assert_eq!(authorize_auto(&cfg, &pkg(ChangeKind::Unknown)).unwrap_err(), Decision::MajorBlocked);
        cfg.adapters.get_mut("npm").unwrap().allow_major = true;
        assert!(authorize_auto(&cfg, &pkg(ChangeKind::Major)).is_ok());
    }

    #[test]
    fn package_rule_overrides_adapter_rule() {
        let mut cfg = Config::default();
        cfg.adapters.insert("npm".into(), Rule { mode: Mode::Auto, ..Rule::default() });
        cfg.packages.insert("npm:x".into(), Rule { mode: Mode::Ignore, ..Rule::default() });
        assert_eq!(decide(&cfg, &pkg(ChangeKind::Patch)), Decision::Ignored);
    }

    #[test]
    fn manual_refuses_pinned_and_info() {
        let mut cfg = Config::default();
        cfg.packages.insert("npm:x".into(), Rule { mode: Mode::Pin, ..Rule::default() });
        assert!(authorize_manual(&cfg, &pkg(ChangeKind::Patch)).is_err());
        let mut p = pkg(ChangeKind::Patch);
        p.informational = true;
        assert!(authorize_manual(&Config::default(), &p).is_err());
    }

    #[test]
    fn safe_excludes_major() {
        let cfg = Config::default();
        assert!(authorize_manual_safe(&cfg, &pkg(ChangeKind::Minor)).is_ok());
        assert!(authorize_manual_safe(&cfg, &pkg(ChangeKind::Major)).is_err());
        assert!(authorize_manual_safe(&cfg, &pkg(ChangeKind::Unknown)).is_err());
    }
}
