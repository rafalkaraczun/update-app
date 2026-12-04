//! Orchestration: parallel checks, sequential per-adapter upgrades, snapshots, audit log.

use crate::adapter::PackageAdapter;
use crate::config::{data_dir, Config, Mode};
use crate::exec::{CommandOutput, CommandRunner, LoggedRunner, RealRunner};
use crate::history::History;
use crate::model::Outdated;
use crate::policy::{self, Authorization, Decision};
use crate::running;
use anyhow::Result;
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

pub struct Engine {
    pub(crate) adapters: Vec<Box<dyn PackageAdapter>>,
    pub(crate) runner: Arc<dyn CommandRunner>,
    pub history: Arc<History>,
    config: RwLock<Config>,
    pub(crate) dir: PathBuf,
    elevated: std::sync::OnceLock<bool>,
    /// One lock per package manager, held while it changes anything.
    manager_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AdapterState {
    Ok,
    /// Tool not installed: adapter is greyed out, nothing fails.
    Unavailable,
    /// Not applicable on this OS.
    Unsupported,
    Error,
}

#[derive(Debug, Clone, Serialize)]
pub struct OutdatedRow {
    #[serde(flatten)]
    pub item: Outdated,
    pub mode: Mode,
    pub decision: Decision,
}

#[derive(Debug, Clone, Serialize)]
pub struct AdapterReport {
    pub id: String,
    pub name: String,
    pub state: AdapterState,
    pub error: Option<String>,
    pub installed: Option<usize>,
    pub outdated: Vec<OutdatedRow>,
    pub rollback: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct OpResult {
    pub key: String,
    pub adapter: String,
    pub package: String,
    pub from: String,
    pub to: String,
    /// success | unverified | failed | dry-run | refused | needs-elevation | skipped-running
    pub status: String,
    pub commands: Vec<String>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpgradeKind {
    /// Explicit click on selected rows.
    Selected,
    /// "Update all safe": patch/minor only.
    Safe,
    /// Scheduler, strictly according to policy (and never past a running app).
    Auto,
}

impl UpgradeKind {
    fn origin(self) -> &'static str {
        if self == UpgradeKind::Auto { "auto" } else { "manual" }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct UpgradeOpts {
    /// Execute nothing; return the exact commands.
    pub dry_run: bool,
    /// Manual override: upgrade even if the app looks to be running. Ignored for `Auto`.
    pub ignore_running: bool,
}

impl Engine {
    pub fn new() -> Result<Self> {
        // A GUI app does not inherit the shell's PATH on macOS: without this, brew/npm/cargo look missing.
        crate::pathenv::ensure_tool_path();
        let dir = data_dir();
        std::fs::create_dir_all(&dir)?;
        // Before this build touches the database. A failed copy must not stop the app.
        let (program, fingerprint) = crate::backup::build_fingerprint();
        if let Err(e) = crate::backup::backup_if_needed(&dir, &program, &fingerprint, chrono::Local::now()) {
            eprintln!("UpdateHub: data backup failed: {e:#}");
        }
        let history = Arc::new(History::open(&dir.join("history.db"))?);
        let config = Config::load(&dir.join("config.toml"))?;
        let runner: Arc<dyn CommandRunner> =
            Arc::new(LoggedRunner { inner: Arc::new(RealRunner), history: history.clone() });
        Ok(Self::with_parts(crate::adapters::all(), runner, history, config, dir))
    }

    pub fn with_parts(
        adapters: Vec<Box<dyn PackageAdapter>>, runner: Arc<dyn CommandRunner>,
        history: Arc<History>, config: Config, dir: PathBuf,
    ) -> Self {
        Self {
            adapters, runner, history, config: RwLock::new(config), dir,
            elevated: std::sync::OnceLock::new(), manager_locks: Mutex::default(),
        }
    }

    /// Managers do not cope with two changes at once (Homebrew fails with "already locked"), and a
    /// scheduled run can coincide with a click. Take this before changing anything.
    pub(crate) fn manager_lock(&self, id: &str) -> Arc<Mutex<()>> {
        self.manager_locks.lock().unwrap_or_else(|e| e.into_inner()).entry(id.to_string()).or_default().clone()
    }

    pub fn config(&self) -> Config {
        self.config.read().unwrap().clone()
    }

    pub fn set_config(&self, cfg: Config) -> Result<()> {
        cfg.save(&self.dir.join("config.toml"))?;
        *self.config.write().unwrap() = cfg;
        Ok(())
    }

    /// Is UpdateHub itself running with administrator / root rights? (Never requested by us:
    /// only true when the user started the app elevated.)
    pub fn is_elevated(&self) -> bool {
        *self.elevated.get_or_init(|| {
            let r = self.runner.as_ref();
            if cfg!(windows) {
                r.run(&crate::exec::CommandSpec::new("system", "net", &["session"])).success()
            } else {
                r.run(&crate::exec::CommandSpec::new("system", "id", &["-u"])).stdout.trim() == "0"
            }
        })
    }

    pub fn system_state(&self) -> crate::sysstate::SystemState {
        crate::sysstate::detect(self.runner.as_ref())
    }

    pub fn data_dir(&self) -> &PathBuf {
        &self.dir
    }

    pub(crate) fn adapter(&self, id: &str) -> Option<&dyn PackageAdapter> {
        self.adapters.iter().find(|a| a.id() == id).map(|b| b.as_ref())
    }

    fn check_one(&self, a: &dyn PackageAdapter, cfg: &Config) -> AdapterReport {
        let mut rep = AdapterReport {
            id: a.id().into(), name: a.display_name().into(), state: AdapterState::Ok,
            error: None, installed: None, outdated: vec![], rollback: a.rollback_support().into(),
        };
        if !a.supported_on_this_os() {
            rep.state = AdapterState::Unsupported;
            return rep;
        }
        let r = self.runner.as_ref();
        if !a.is_available(r) {
            rep.state = AdapterState::Unavailable;
            return rep;
        }
        rep.installed = a.list_installed(r).ok().map(|v| v.len());
        match a.list_outdated(r) {
            Ok(list) => {
                rep.outdated = list
                    .into_iter()
                    .map(|item| {
                        let mut decision = policy::decide(cfg, &item);
                        if decision == Decision::Allow && a.never_auto(&item) {
                            decision = Decision::NotifyOnly;
                        }
                        OutdatedRow { mode: cfg.rule_for(&item.adapter, &item.id).mode, decision, item }
                    })
                    .collect();
            }
            Err(e) => {
                rep.state = AdapterState::Error;
                rep.error = Some(format!("{e:#}"));
            }
        }
        rep
    }

    /// Lightweight check, adapters run in parallel. Never installs anything.
    pub fn check_all(&self) -> Vec<AdapterReport> {
        let cfg = self.config();
        std::thread::scope(|s| {
            let handles: Vec<_> = self
                .adapters
                .iter()
                .map(|a| {
                    let cfg = &cfg;
                    s.spawn(move || self.check_one(a.as_ref(), cfg))
                })
                .collect();
            handles.into_iter().map(|h| h.join().expect("adapter thread panicked")).collect()
        })
    }

    pub(crate) fn write_snapshot(&self, a: &dyn PackageAdapter) -> Result<PathBuf> {
        let content = a.snapshot(self.runner.as_ref())?;
        let dir = self.dir.join("snapshots");
        std::fs::create_dir_all(&dir)?;
        let name = format!("{}-{}.txt", chrono::Local::now().format("%Y%m%d-%H%M%S"), a.id());
        let path = dir.join(name);
        std::fs::write(&path, content)?;
        Ok(path)
    }

    pub(crate) fn result(p: &Outdated, status: &str, commands: Vec<String>, msg: &str) -> OpResult {
        OpResult {
            key: p.key(), adapter: p.adapter.clone(), package: p.id.clone(),
            from: p.current.clone(), to: p.available.clone(), status: status.into(),
            commands, message: msg.into(),
        }
    }

    fn upgrade_adapter(
        &self, a: &dyn PackageAdapter, items: &[&Outdated], kind: UpgradeKind, opts: UpgradeOpts,
        cfg: &Config, procs: &[running::Proc],
    ) -> Vec<OpResult> {
        let dry_run = opts.dry_run;
        let origin = kind.origin();
        let mut results = vec![];
        let r = self.runner.as_ref();
        let mut authorized: Vec<(&Outdated, Authorization)> = vec![];
        for p in items {
            let auth = match kind {
                UpgradeKind::Selected => policy::authorize_manual(cfg, p),
                UpgradeKind::Safe => policy::authorize_manual_safe(cfg, p),
                UpgradeKind::Auto => policy::authorize_auto(cfg, p).map_err(|d| format!("policy: {d:?}")),
            };
            let auth = match auth {
                Ok(_) if kind == UpgradeKind::Auto && a.never_auto(p) => {
                    let why = "runtime / sensitive package: manual upgrade only".to_string();
                    if !dry_run {
                        self.history.log_operation(&p.adapter, &p.id, &p.current, &p.available, origin, "refused", &why, &[]);
                    }
                    results.push(Self::result(p, "refused", vec![], &why));
                    continue;
                }
                Ok(auth) => auth,
                Err(why) => {
                    if !dry_run {
                        self.history.log_operation(&p.adapter, &p.id, &p.current, &p.available,
                            origin, "refused", &why, &[]);
                    }
                    results.push(Self::result(p, "refused", vec![], &why));
                    continue;
                }
            };
            // Running applications are skipped, never killed.
            let check_running = a.checks_running_apps() && !(opts.ignore_running && kind != UpgradeKind::Auto);
            if check_running {
                if let Some(proc_name) = running::running_match(p, procs) {
                    let msg = format!("application is running ({proc_name}): close it and retry");
                    if !dry_run {
                        self.history.log_operation(&p.adapter, &p.id, &p.current, &p.available,
                            origin, "skipped-running", &msg, &[]);
                    }
                    results.push(Self::result(p, "skipped-running", vec![], &msg));
                    continue;
                }
            }
            authorized.push((p, auth));
        }
        if authorized.is_empty() {
            return results;
        }
        // Wait for any other run of this manager inside this process to finish.
        let lock = self.manager_lock(a.id());
        let _turn = (!dry_run).then(|| lock.lock().unwrap_or_else(|e| e.into_inner()));
        // Snapshot before every series. If it fails, this adapter's upgrades are aborted.
        if !dry_run {
            match self.write_snapshot(a) {
                Ok(path) => self.history.log_operation(a.id(), "*", "", "", origin, "snapshot",
                    &path.to_string_lossy(), &[]),
                Err(e) => {
                    let msg = format!("snapshot failed, upgrades aborted: {e:#}");
                    for (p, _) in authorized {
                        self.history.log_operation(&p.adapter, &p.id, &p.current, &p.available,
                            origin, "failed", &msg, &[]);
                        results.push(Self::result(p, "failed", vec![], &msg));
                    }
                    return results;
                }
            }
        }
        // Sequential within one manager.
        for (p, auth) in authorized {
            debug_assert_eq!(auth.key, p.key());
            debug_assert_eq!(auth.to, p.available);
            let cmds = a.upgrade_commands(p);
            let lines: Vec<String> = cmds.iter().map(|c| c.display()).collect();
            if dry_run {
                results.push(Self::result(p, "dry-run", lines, ""));
                continue;
            }
            if a.requires_elevation(p) && !self.is_elevated() {
                let msg = "requires administrator rights (elevation flow is not enabled yet)";
                self.history.log_operation(&p.adapter, &p.id, &p.current, &p.available, origin,
                    "needs-elevation", msg, &lines);
                results.push(Self::result(p, "needs-elevation", lines, msg));
                continue;
            }
            let mut failure: Option<String> = None;
            for c in &cmds {
                let out = r.run(c);
                if !out.success() {
                    failure = Some(failure_text(&out));
                    break;
                }
            }
            let (status, to, msg) = match failure {
                Some(f) => ("failed", p.available.clone(), f),
                None => {
                    // Verify what is installed now.
                    match a.list_installed(r).ok().and_then(|l| l.into_iter().find(|x| x.id == p.id)) {
                        Some(now) if now.version == p.available => ("success", now.version, String::new()),
                        Some(now) => {
                            let m = format!("installed version is {}, expected {}", now.version, p.available);
                            ("unverified", now.version, m)
                        }
                        None => ("unverified", p.available.clone(), "could not re-read installed version".into()),
                    }
                }
            };
            self.history.log_operation(&p.adapter, &p.id, &p.current, &to, origin, status, &msg, &lines);
            let mut res = Self::result(p, status, lines, &msg);
            res.to = to;
            results.push(res);
        }
        results
    }

    /// Manual upgrade of the given rows (the user's click). With `dry_run` nothing is executed
    /// and the exact commands are returned.
    pub fn upgrade(&self, items: &[Outdated], kind: UpgradeKind, opts: UpgradeOpts) -> Vec<OpResult> {
        let cfg = self.config();
        let needs_procs = !(opts.ignore_running && kind != UpgradeKind::Auto)
            && items.iter().any(|p| self.adapter(&p.adapter).is_some_and(|a| a.checks_running_apps()));
        let procs = if needs_procs { running::list(self.runner.as_ref()) } else { vec![] };
        let mut by_adapter: Vec<(String, Vec<&Outdated>)> = vec![];
        let mut rejected: Vec<OpResult> = vec![];
        for p in items {
            // The rows come from the UI (IPC), so they are untrusted input: refuse anything that
            // could be read by a package manager as an option or that carries control characters.
            if let Err(why) = validate_item(p) {
                if !opts.dry_run {
                    self.history.log_operation(&p.adapter, &p.id, &p.current, &p.available, kind.origin(), "refused", &why, &[]);
                }
                rejected.push(Self::result(p, "refused", vec![], &why));
                continue;
            }
            match by_adapter.iter_mut().find(|(id, _)| *id == p.adapter) {
                Some((_, v)) => v.push(p),
                None => by_adapter.push((p.adapter.clone(), vec![p])),
            }
        }
        std::thread::scope(|s| {
            let handles: Vec<_> = by_adapter
                .iter()
                .map(|(id, list)| {
                    let (cfg, procs) = (&cfg, &procs);
                    s.spawn(move || match self.adapter(id) {
                        Some(a) => self.upgrade_adapter(a, list, kind, opts, cfg, procs),
                        None => list.iter().map(|p| Self::result(p, "refused", vec![], "unknown adapter")).collect(),
                    })
                })
                .collect();
            let mut out: Vec<OpResult> = handles.into_iter().flat_map(|h| h.join().expect("upgrade thread panicked")).collect();
            out.extend(rejected);
            out
        })
    }
}

/// Why a command failed, short enough to read in a table. Managers print pages of warnings before
/// the actual error, so start at the first "Error:" line; the command log keeps the full output.
pub fn failure_text(out: &CommandOutput) -> String {
    if out.timed_out {
        return "timeout".to_string();
    }
    let all = out.stderr.trim();
    let lines: Vec<&str> = all.lines().collect();
    let reason = match lines.iter().position(|l| l.starts_with("Error:")) {
        Some(i) => lines[i..].join("\n"),
        None => all.to_string(),
    };
    let hint = if reason.contains("process has already locked") {
        "another Homebrew process is still working. Wait for it to finish, then retry.\n"
    } else {
        ""
    };
    format!("exit {:?}: {hint}{reason}", out.exit_code)
}

/// A package id or version is passed to package managers as a separate argument (never through a
/// shell), but a leading `-` would still be parsed as an option (`--registry=...`), and control
/// characters have no place in either. Everything else is left alone: real ids use many characters.
pub fn safe_token(s: &str) -> bool {
    !s.is_empty() && s.len() <= 300 && !s.starts_with('-') && !s.chars().any(|c| c.is_control()) && s.trim() == s
}

pub fn validate_item(p: &Outdated) -> Result<(), String> {
    if !safe_token(&p.id) {
        return Err("refused: unsafe package id".into());
    }
    if !safe_token(&p.available) {
        return Err("refused: unsafe version string".into());
    }
    Ok(())
}
