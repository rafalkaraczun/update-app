//! Version register: what is installed, in which version, and when it was seen.
//!
//! Every scan is compared with the previous one and kept in `history.db`. Old versions are never
//! deleted, so when a vulnerability is published later it can be answered whether an affected
//! version was ever present on this machine, and during which period.
//!
//! Read-only towards the system and purely local: nothing is sent anywhere.
//!
//! Limits: history starts with the first scan, and a version installed and removed between two
//! scans is not seen. A source that fails to scan keeps its entries untouched (a failed scan must
//! never look like "everything was removed").

use crate::engine::Engine;
use crate::exec::{CommandRunner, CommandSpec};
use crate::history::{csv_cell, History};
use crate::usage::{installed_script, mac_inventory, parse_installed_windows, run_script};
use anyhow::Result;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS software(
  id INTEGER PRIMARY KEY AUTOINCREMENT, source TEXT NOT NULL, item TEXT NOT NULL, name TEXT NOT NULL,
  version TEXT NOT NULL, publisher TEXT NOT NULL, first_seen TEXT NOT NULL, last_seen TEXT NOT NULL,
  removed_at TEXT);
CREATE INDEX IF NOT EXISTS software_open ON software(source, removed_at);
CREATE TABLE IF NOT EXISTS software_sources(
  source TEXT PRIMARY KEY, first_ok TEXT, last_ok TEXT, last_try TEXT NOT NULL, error TEXT);
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoftwareItem {
    /// Stable identifier inside the source (package id, or application name).
    pub item: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
}

#[derive(Debug, Clone)]
pub struct SourceScan {
    pub source: String,
    pub result: std::result::Result<Vec<SoftwareItem>, String>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct RecordSummary {
    pub sources_ok: usize,
    pub failed: Vec<String>,
    pub present: usize,
    /// Versions that appeared since the previous scan (all of them on the first scan of a source).
    pub added: usize,
    /// Versions that were there at the previous scan and are gone now.
    pub removed: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct SoftwareRow {
    pub source: String,
    pub item: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub first_seen: String,
    pub last_seen: String,
    /// `None`: present at the last successful scan of its source.
    pub removed_at: Option<String>,
    /// With a version filter: the version could not be compared reliably, check it yourself.
    pub check_manually: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceStatus {
    pub source: String,
    /// Since when this source has history.
    pub first_ok: Option<String>,
    pub last_ok: Option<String>,
    /// Set when the latest attempt failed.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SoftwareQuery {
    /// Part of the name or identifier; empty matches everything.
    #[serde(default)]
    pub text: String,
    /// Only versions greater than or equal to this one.
    #[serde(default)]
    pub from: String,
    /// Only versions lower than this one (usually the version that fixed a vulnerability).
    #[serde(default)]
    pub below: String,
    #[serde(default)]
    pub present_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Match {
    Yes,
    No,
    /// Cannot tell (suffixes, unknown scheme). Shown to the user instead of being hidden.
    Unsure,
}

/// Numeric segments of a version, and whether that describes the version completely.
fn segments(v: &str) -> (Vec<u64>, bool) {
    let v = v.trim().trim_start_matches(['v', 'V']);
    let mut out = vec![];
    let mut rest = v;
    loop {
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let Ok(n) = rest[..digits].parse::<u64>() else { return (out, false) };
        out.push(n);
        rest = &rest[digits..];
        if rest.is_empty() || rest.starts_with(" (") {
            return (out, true); // "24.09 (x64)": the bracket is an architecture note
        }
        match rest.strip_prefix(['.', '-', '_', '+']) {
            Some(r) if r.starts_with(|c: char| c.is_ascii_digit()) => rest = r,
            _ => return (out, false),
        }
    }
}

/// Is `version` lower than `limit`?
pub fn is_below(version: &str, limit: &str) -> Match {
    let (v, v_exact) = segments(version);
    let (l, _) = segments(limit);
    if v.is_empty() || l.is_empty() {
        return Match::Unsure;
    }
    for i in 0..v.len().max(l.len()) {
        if i >= v.len() && !v_exact {
            return Match::Unsure;
        }
        let (a, b) = (v.get(i).copied().unwrap_or(0), l.get(i).copied().unwrap_or(0));
        if a != b {
            return if a < b { Match::Yes } else { Match::No };
        }
    }
    if v_exact { Match::No } else { Match::Unsure }
}

fn in_range(version: &str, from: &str, below: &str) -> Match {
    let mut unsure = false;
    if !below.is_empty() {
        match is_below(version, below) {
            Match::No => return Match::No,
            Match::Unsure => unsure = true,
            Match::Yes => {}
        }
    }
    if !from.is_empty() {
        match is_below(version, from) {
            Match::Yes => return Match::No,
            Match::Unsure => unsure = true,
            Match::No => {}
        }
    }
    if unsure { Match::Unsure } else { Match::Yes }
}

impl History {
    /// Merges one scan taken at `ts` into the register.
    pub fn record_software(&self, scans: &[SourceScan], ts: &str) -> Result<RecordSummary> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let mut sum = RecordSummary::default();
        for s in scans {
            let items = match &s.result {
                Ok(i) => i,
                Err(e) => {
                    sum.failed.push(s.source.clone());
                    tx.execute(
                        "INSERT INTO software_sources(source,last_try,error) VALUES(?1,?2,?3)
                         ON CONFLICT(source) DO UPDATE SET last_try=?2, error=?3",
                        params![s.source, ts, e],
                    )?;
                    continue;
                }
            };
            sum.sources_ok += 1;
            tx.execute(
                "INSERT INTO software_sources(source,first_ok,last_ok,last_try) VALUES(?1,?2,?2,?2)
                 ON CONFLICT(source) DO UPDATE SET first_ok=COALESCE(first_ok,?2), last_ok=?2, last_try=?2, error=NULL",
                params![s.source, ts],
            )?;
            let mut open: HashMap<(String, String), i64> = {
                let mut st = tx.prepare("SELECT id,item,version FROM software WHERE source=? AND removed_at IS NULL")?;
                let rows = st.query_map([&s.source], |r| Ok(((r.get(1)?, r.get(2)?), r.get(0)?)))?;
                rows.collect::<std::result::Result<_, _>>()?
            };
            let mut seen = HashSet::new();
            for i in items {
                let key = (i.item.clone(), i.version.clone());
                if !seen.insert(key.clone()) {
                    continue;
                }
                sum.present += 1;
                match open.remove(&key) {
                    Some(id) => {
                        tx.execute("UPDATE software SET last_seen=?, name=?, publisher=? WHERE id=?", params![ts, i.name, i.publisher, id])?;
                    }
                    None => {
                        sum.added += 1;
                        tx.execute(
                            "INSERT INTO software(source,item,name,version,publisher,first_seen,last_seen) VALUES(?1,?2,?3,?4,?5,?6,?6)",
                            params![s.source, i.item, i.name, i.version, i.publisher, ts],
                        )?;
                    }
                }
            }
            for id in open.into_values() {
                sum.removed += 1;
                tx.execute("UPDATE software SET removed_at=? WHERE id=?", params![ts, id])?;
            }
        }
        tx.commit()?;
        Ok(sum)
    }

    pub fn search_software(&self, q: &SoftwareQuery) -> Result<Vec<SoftwareRow>> {
        let conn = self.conn.lock().unwrap();
        let mut st = conn.prepare(
            "SELECT source,item,name,version,publisher,first_seen,last_seen,removed_at FROM software
             ORDER BY name COLLATE NOCASE, source, first_seen DESC",
        )?;
        let rows = st.query_map([], |r| {
            Ok(SoftwareRow {
                source: r.get(0)?, item: r.get(1)?, name: r.get(2)?, version: r.get(3)?, publisher: r.get(4)?,
                first_seen: r.get(5)?, last_seen: r.get(6)?, removed_at: r.get(7)?, check_manually: false,
            })
        })?;
        let text = q.text.trim().to_lowercase();
        let (from, below) = (q.from.trim(), q.below.trim());
        let mut out = vec![];
        for row in rows {
            let mut row = row?;
            if q.present_only && row.removed_at.is_some() {
                continue;
            }
            if !text.is_empty() && !row.name.to_lowercase().contains(&text) && !row.item.to_lowercase().contains(&text) {
                continue;
            }
            match in_range(&row.version, from, below) {
                Match::No => continue,
                Match::Unsure => row.check_manually = true,
                Match::Yes => {}
            }
            out.push(row);
        }
        Ok(out)
    }

    pub fn software_sources(&self) -> Result<Vec<SourceStatus>> {
        let conn = self.conn.lock().unwrap();
        let mut st = conn.prepare("SELECT source,first_ok,last_ok,error FROM software_sources ORDER BY source")?;
        let rows = st.query_map([], |r| Ok(SourceStatus { source: r.get(0)?, first_ok: r.get(1)?, last_ok: r.get(2)?, error: r.get(3)? }))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn software_csv(&self, q: &SoftwareQuery) -> Result<String> {
        let mut out = String::from("source,id,name,version,publisher,first_seen,last_seen,removed_at,check_manually\n");
        for r in self.search_software(q)? {
            let check = if r.check_manually { "yes" } else { "" };
            let cells = [&r.source, &r.item, &r.name, &r.version, &r.publisher, &r.first_seen, &r.last_seen, r.removed_at.as_deref().unwrap_or(""), check];
            out.push_str(&cells.map(csv_cell).join(","));
            out.push('\n');
        }
        Ok(out)
    }
}

// ------------------------------------------------------------------ sources

fn item(id: &str, name: &str, version: &str, publisher: &str) -> SoftwareItem {
    SoftwareItem { item: id.into(), name: name.into(), version: version.into(), publisher: publisher.into() }
}

/// `publisher.extension@1.2.3` per line.
pub fn parse_vscode(out: &str) -> Vec<SoftwareItem> {
    out.lines()
        .filter_map(|l| l.trim().rsplit_once('@'))
        .filter(|(id, v)| id.contains('.') && !id.contains(' ') && !v.is_empty())
        .map(|(id, v)| item(id, id, v, id.split('.').next().unwrap_or("")))
        .collect()
}

/// `pip list --format=json`.
pub fn parse_pip(out: &str) -> std::result::Result<Vec<SoftwareItem>, String> {
    #[derive(Deserialize)]
    struct P {
        name: String,
        version: String,
    }
    let list: Vec<P> = serde_json::from_str(out.trim()).map_err(|e| format!("pip list: {e}"))?;
    Ok(list.into_iter().map(|p| item(&p.name.to_lowercase(), &p.name, &p.version, "")).collect())
}

/// `sw_vers` output.
pub fn parse_sw_vers(out: &str) -> Option<SoftwareItem> {
    let get = |k: &str| out.lines().find_map(|l| l.strip_prefix(k)).map(|v| v.trim_start_matches(':').trim().to_string());
    let version = get("ProductVersion")?;
    let build = get("BuildVersion").unwrap_or_default();
    let full = if build.is_empty() { version } else { format!("{version} ({build})") };
    Some(item("macos", "macOS", &full, "Apple"))
}

const WINDOWS_OS_SCRIPT: &str = "$k=Get-ItemProperty 'HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion'\n\
'{0}.{1}.{2}.{3}|{4}' -f $k.CurrentMajorVersionNumber,$k.CurrentMinorVersionNumber,$k.CurrentBuild,$k.UBR,$k.DisplayVersion";

pub fn parse_windows_os(out: &str) -> Option<SoftwareItem> {
    let (version, release) = out.trim().trim_start_matches('\u{feff}').split_once('|')?;
    if !version.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    // CurrentBuild >= 22000 is Windows 11 (the registry product name still says 10).
    let build: u32 = version.split('.').nth(2)?.parse().ok()?;
    let name = if build >= 22000 { "Windows 11" } else { "Windows 10" };
    Some(item("windows", &format!("{name} {release}").trim().to_string(), version, "Microsoft"))
}

fn os_source(r: &dyn CommandRunner) -> std::result::Result<Vec<SoftwareItem>, String> {
    let found = if cfg!(windows) {
        run_script(r, WINDOWS_OS_SCRIPT, "os").and_then(|o| parse_windows_os(&o))
    } else {
        parse_sw_vers(&r.run(&CommandSpec::new("ledger", "sw_vers", &[])).stdout)
    };
    found.map(|i| vec![i]).ok_or_else(|| "could not read the system version".into())
}

fn apps_source(r: &dyn CommandRunner) -> std::result::Result<Vec<SoftwareItem>, String> {
    let apps = if cfg!(windows) {
        run_script(r, installed_script(), "apps").map(|j| parse_installed_windows(&j)).ok_or("reading the installed programs failed")?
    } else {
        mac_inventory(r)
    };
    // An empty list is not believable: treat it as a failed scan.
    if apps.is_empty() {
        return Err("no applications returned".into());
    }
    Ok(apps.into_iter().map(|a| item(&a.name, &a.name, &a.version, &a.publisher)).collect())
}

impl Engine {
    /// Lists everything that can be listed, one entry per source. Sources whose tool is not
    /// installed are left out (their history stays as it was).
    pub fn scan_software(&self) -> Vec<SourceScan> {
        let r = self.runner.as_ref();
        let scan = |source: &str, result| SourceScan { source: source.into(), result };
        let mut out: Vec<SourceScan> = std::thread::scope(|s| {
            let handles: Vec<_> = self
                .adapters
                .iter()
                .map(|a| {
                    s.spawn(move || {
                        if !a.supported_on_this_os() || !a.is_available(r) {
                            return None;
                        }
                        let result = a.list_installed(r).map_err(|e| format!("{e:#}")).map(|list| {
                            list.into_iter()
                                // winget also repeats plain registry programs ("ARP\..."): those are in "apps".
                                .filter(|p| !(a.id() == "winget" && p.id.starts_with("ARP\\")))
                                .map(|p| item(&p.id, &p.name, &p.version, ""))
                                .collect()
                        });
                        Some(SourceScan { source: a.id().into(), result })
                    })
                })
                .collect();
            handles.into_iter().filter_map(|h| h.join().ok().flatten()).collect()
        });
        out.push(scan("apps", apps_source(r)));
        out.push(scan("system", os_source(r)));
        if r.exists("code") {
            let o = r.run(&CommandSpec::new("ledger", "code", &["--list-extensions", "--show-versions"]));
            let result = if o.success() { Ok(parse_vscode(&o.stdout)) } else { Err("code --list-extensions failed".to_string()) };
            out.push(scan("vscode", result));
        }
        let python = if cfg!(windows) { "python" } else { "python3" };
        if r.exists(python) {
            let o = r.run(&CommandSpec::new("ledger", python, &["-m", "pip", "list", "--format=json", "--disable-pip-version-check"]));
            let result = if o.success() { parse_pip(&o.stdout) } else { Err(format!("{python} -m pip list failed")) };
            out.push(scan("pip", result));
        }
        out
    }

    /// Scans and stores. One at a time, so an older scan can never overwrite a newer one.
    pub fn record_software(&self) -> Result<RecordSummary> {
        static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
        let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
        let scans = self.scan_software();
        self.history.record_software(&scans, &chrono::Local::now().to_rfc3339())
    }

    /// Is the register older than `hours` (or empty)?
    pub fn software_record_due(&self, hours: i64) -> bool {
        let latest = self
            .history
            .software_sources()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|s| s.last_ok)
            .filter_map(|t| chrono::DateTime::parse_from_rfc3339(&t).ok())
            .max();
        latest.is_none_or(|t| (chrono::Local::now() - t.with_timezone(&chrono::Local)).num_hours() >= hours)
    }
}
