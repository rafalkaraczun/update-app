//! Full inventory of installed applications, whether or not any package manager can update them.
//! Read-only. For every app: version, publisher, size, who manages it (winget / Homebrew cask /
//! nobody), when it was last opened, and the command the user can run to remove it. Nothing is
//! installed or removed here.
//!
//! Apps that no package manager knows ("unmanaged", e.g. winget only sees an `ARP\...` registry
//! entry) cannot be update-checked. For those, `version_hints` can look the exact name up in the
//! winget catalogue and suggest a newer version, as a hint only, never as an upgrade.

use crate::adapters::winget;
use crate::engine::{safe_token, Engine};
use crate::exec::CommandSpec;
use crate::usage::{
    hint_winget, installed_script, is_component, looks_cli, match_evidence, mac_inventory, norm, parse_installed_windows,
    parse_userassist, plain_name, run_script, userassist_script, Evidence, InstalledApp,
};
use crate::versioning::is_newer;
use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct InventoryApp {
    pub key: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub size_mb: Option<u64>,
    pub install_date: Option<String>,
    pub last_used: Option<String>,
    pub days_unused: Option<i64>,
    /// 0 = unknown (Windows often records 0).
    pub run_count: u32,
    /// "winget" / "brew cask" when a package manager owns the app, `None` when nobody does.
    pub managed_by: Option<String>,
    pub package_id: Option<String>,
    /// Runtime, redistributable, driver, SDK...: installed but not "opened" by a person.
    pub component: bool,
    /// recent | unused | no_data | cli | new
    pub status: String,
    pub kept: bool,
    pub uninstall_hint: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Inventory {
    pub threshold_days: u32,
    pub apps: Vec<InventoryApp>,
    pub managed: usize,
    pub unmanaged: usize,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct VersionHint {
    pub key: String,
    pub name: String,
    pub installed: String,
    pub candidate_id: String,
    pub candidate_name: String,
    pub candidate_version: String,
}

/// winget ids that are only a registry entry: winget knows the app exists but not what it is.
pub fn is_registry_only(id: &str) -> bool {
    id.starts_with("ARP\\") || id.starts_with("MSIX\\")
}

/// Pure classification of one app, so it can be tested without a system.
pub fn classify_app(
    a: &InstalledApp,
    ev: &[Evidence],
    now: DateTime<Utc>,
    threshold_days: u32,
    keep: &[String],
    managed: Option<(String, String)>,
    hint: String,
) -> InventoryApp {
    let (last, count, found) = if a.has_evidence || a.last_used.is_some() {
        (a.last_used, a.run_count, a.last_used.is_some())
    } else {
        match_evidence(a, ev)
    };
    let days = last.map(|l| (now - l).num_days());
    let new_install = a
        .install_date
        .as_deref()
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        .is_some_and(|d| (now.date_naive() - d).num_days() < i64::from(threshold_days));
    let status = match days {
        Some(d) if d >= i64::from(threshold_days) => if looks_cli(&a.name) { "cli" } else { "unused" },
        Some(_) => "recent",
        None if new_install => "new",
        None if looks_cli(&a.name) => "cli",
        None => "no_data",
    };
    let key = norm(&a.name);
    InventoryApp {
        kept: keep.iter().any(|k| *k == key),
        key,
        name: a.name.clone(),
        version: a.version.clone(),
        publisher: a.publisher.clone(),
        size_mb: a.size_mb,
        install_date: a.install_date.clone(),
        last_used: last.map(|l| l.format("%Y-%m-%d").to_string()),
        days_unused: days,
        run_count: if found { count.max(a.run_count) } else { 0 },
        managed_by: managed.as_ref().map(|(m, _)| m.clone()),
        package_id: managed.map(|(_, id)| id),
        component: is_component(a),
        status: status.into(),
        uninstall_hint: hint,
    }
}

/// Picks the single catalogue entry whose name equals the installed app's name exactly and whose
/// version is newer. Several different matches mean the name is ambiguous: no hint is given.
pub fn pick_hint(app_name: &str, installed: &str, publisher: &str, search_stdout: &str) -> Option<(String, String, String)> {
    let rows: Vec<_> = winget::parse_table(search_stdout)
        .into_iter()
        .filter(|r| r.name.eq_ignore_ascii_case(app_name.trim()) && !is_registry_only(&r.id))
        .collect();
    let mut ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    ids.sort();
    ids.dedup();
    if ids.len() != 1 {
        return None;
    }
    let r = &rows[0];
    // A name alone does not identify a program (another product may share it): the publisher has
    // to agree with the catalogue id's publisher segment ("Google.AndroidStudio" -> "google").
    if !publisher_matches(publisher, &r.id) {
        return None;
    }
    // Store entries show "Unknown" instead of a version.
    let real_version = r.version.chars().next().is_some_and(|c| c.is_ascii_digit());
    (!installed.is_empty() && real_version && is_newer(installed, &r.version)).then(|| (r.id.clone(), r.name.clone(), r.version.clone()))
}

/// Does the installed app's publisher agree with the publisher segment of a winget id?
pub fn publisher_matches(publisher: &str, id: &str) -> bool {
    let seg = norm(id.split('.').next().unwrap_or(""));
    let publ = norm(publisher);
    if seg.len() < 3 || publ.len() < 3 {
        return false; // cannot verify: no hint rather than a wrong one
    }
    let first = norm(publisher.split_whitespace().next().unwrap_or(""));
    publ.contains(&seg) || (first.len() >= 4 && seg.contains(&first))
}

impl Engine {
    /// Everything installed, read-only. `threshold_days` only decides the "unused" status.
    pub fn inventory(&self, threshold_days: u32) -> Inventory {
        let r = self.runner.as_ref();
        let cfg = self.config();
        let (apps, ev): (Vec<InstalledApp>, Vec<Evidence>) = if cfg!(windows) {
            (
                run_script(r, installed_script(), "apps").map(|j| parse_installed_windows(&j)).unwrap_or_default(),
                run_script(r, userassist_script(), "ua").map(|j| parse_userassist(&j)).unwrap_or_default(),
            )
        } else {
            (mac_inventory(r), vec![])
        };
        let winget_pkgs = if cfg!(windows) {
            self.adapter("winget").and_then(|a| a.list_installed(r).ok()).unwrap_or_default()
        } else {
            vec![]
        };
        let casks: Vec<String> = if cfg!(target_os = "macos") {
            r.run(&CommandSpec::new("inventory", "brew", &["list", "--cask"])).stdout.lines().map(|l| l.trim().to_string()).collect()
        } else {
            vec![]
        };
        let now = Utc::now();
        let mut out: Vec<InventoryApp> = apps
            .iter()
            .map(|a| {
                let n = norm(&a.name);
                let managed = if cfg!(windows) {
                    winget_pkgs
                        .iter()
                        .find(|p| norm(&p.name) == n && !is_registry_only(&p.id))
                        .map(|p| ("winget".to_string(), p.id.clone()))
                } else {
                    casks.iter().find(|c| norm(c) == n && plain_name(c)).map(|c| ("brew cask".to_string(), c.clone()))
                };
                let hint = match (&managed, cfg!(windows)) {
                    (Some((_, id)), true) => hint_winget(id),
                    (Some((_, id)), false) => format!("brew uninstall --cask {id}"),
                    (None, true) => a.uninstall.clone(),
                    (None, false) => format!("Move to Trash: {}", a.install_location),
                };
                classify_app(a, &ev, now, threshold_days, &cfg.unused.keep, managed, hint)
            })
            .collect();
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        let managed = out.iter().filter(|a| a.managed_by.is_some()).count();
        Inventory {
            threshold_days,
            unmanaged: out.len() - managed,
            managed,
            apps: out,
            note: if cfg!(windows) {
                "Apps not managed by winget cannot be update-checked here. Last-opened data comes from Windows launch records (Explorer, Start, shortcuts); other ways of starting an app are not seen.".into()
            } else {
                "Last-opened dates come from Spotlight and need indexing to be on.".into()
            },
        }
    }

    /// Looks up each unmanaged app by exact name in the winget catalogue (one query per app, at
    /// most 4 at a time). The result is a hint for the user, never an upgrade.
    pub fn version_hints(&self, apps: &[(String, String, String)]) -> Vec<VersionHint> {
        if !cfg!(windows) || !self.adapter("winget").is_some_and(|a| a.is_available(self.runner.as_ref())) {
            return vec![];
        }
        let work: Vec<&(String, String, String)> = apps.iter().filter(|(n, _, _)| safe_token(n)).take(120).collect();
        let mut out = vec![];
        for chunk in work.chunks(4) {
            let found: Vec<Option<VersionHint>> = std::thread::scope(|s| {
                let hs: Vec<_> = chunk
                    .iter()
                    .map(|(name, version, publisher)| {
                        s.spawn(move || {
                            let o = self.runner.run(&CommandSpec::args_owned(
                                "inventory",
                                "winget",
                                vec![
                                    "search".into(), "--name".into(), name.clone(), "--exact".into(),
                                    "--accept-source-agreements".into(), "--disable-interactivity".into(),
                                ],
                            ));
                            if !o.success() || o.timed_out {
                                return None;
                            }
                            let (id, cname, cver) = pick_hint(name, version, publisher, &o.stdout)?;
                            Some(VersionHint {
                                key: norm(name),
                                name: name.clone(),
                                installed: version.clone(),
                                candidate_id: id,
                                candidate_name: cname,
                                candidate_version: cver,
                            })
                        })
                    })
                    .collect();
                hs.into_iter().map(|h| h.join().unwrap_or(None)).collect()
            });
            out.extend(found.into_iter().flatten());
        }
        out
    }
}
