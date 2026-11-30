//! updatehub check [--json]
//! updatehub upgrade [--safe | <adapter:id>...] [--dry-run] [--json]
//! updatehub auto [--dry-run] [--json]
//! updatehub scan [path...] [--osv] [--no-audit] [--json]
//! updatehub history [--csv] [--limit N]

use anyhow::{bail, Result};
use updatehub_core::engine::{AdapterState, Engine, UpgradeKind, UpgradeOpts};
use updatehub_core::model::Outdated;

const HELP: &str = "UpdateHub CLI

USAGE:
  updatehub check [--json]
  updatehub upgrade --safe [--dry-run] [--json]        patch/minor only, never major
  updatehub upgrade <adapter:id>... [--dry-run] [--json]
  updatehub auto [--dry-run] [--json]                  one scheduler cycle (policies + service window)
  updatehub scan [path...] [--osv] [--no-audit] [--json]   read-only project report (never modifies projects)
  updatehub rollback <operation-id> [--dry-run]            put a package back to the version before that upgrade
  updatehub unused [--days N] [--json]                     apps not opened for N days (default 365); report only
  updatehub history [--csv] [--limit N]

Upgrades run only on explicit command. Use --dry-run to see the exact commands.";

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e:#}");
        std::process::exit(2);
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |f: &str| args.iter().any(|a| a == f);
    let json = flag("--json");
    let Some(cmd) = args.first().map(String::as_str) else {
        println!("{HELP}");
        return Ok(());
    };
    let engine = Engine::new()?;
    match cmd {
        "check" => {
            let reports = engine.check_all();
            if json {
                println!("{}", serde_json::to_string_pretty(&reports)?);
            } else {
                for r in &reports {
                    match r.state {
                        AdapterState::Unavailable => println!("{:<14} not installed", r.name),
                        AdapterState::Unsupported => {}
                        AdapterState::Error => println!("{:<14} ERROR: {}", r.name, r.error.as_deref().unwrap_or("")),
                        AdapterState::Ok => {
                            println!("{:<14} {} outdated", r.name, r.outdated.len());
                            for o in &r.outdated {
                                println!(
                                    "  {:<42} {:>16} -> {:<16} {:?}{}",
                                    format!("{} ({})", o.item.name, o.item.id),
                                    o.item.current,
                                    o.item.available,
                                    o.item.change,
                                    if o.item.informational { "  [info only]" } else { "" }
                                );
                            }
                        }
                    }
                }
            }
        }
        "upgrade" => {
            let dry = flag("--dry-run");
            let safe = flag("--safe");
            let wanted: Vec<&String> = args[1..].iter().filter(|a| !a.starts_with("--")).collect();
            if !safe && wanted.is_empty() {
                bail!("specify --safe or one or more <adapter:id> (nothing is upgraded implicitly)");
            }
            let all: Vec<Outdated> = engine
                .check_all()
                .into_iter()
                .flat_map(|r| r.outdated.into_iter().map(|o| o.item))
                .collect();
            let (items, kind): (Vec<Outdated>, _) = if safe {
                (all, UpgradeKind::Safe)
            } else {
                let sel: Vec<Outdated> =
                    all.into_iter().filter(|o| wanted.iter().any(|w| **w == o.key())).collect();
                if sel.len() != wanted.len() {
                    bail!("some requested packages are not outdated or not found");
                }
                (sel, UpgradeKind::Selected)
            };
            // In --safe mode, majors are filtered by the engine (reported as `refused`).
            let results = engine.upgrade(&items, kind, UpgradeOpts { dry_run: dry, ignore_running: flag("--ignore-running") });
            if json {
                println!("{}", serde_json::to_string_pretty(&results)?);
            } else {
                for r in &results {
                    println!("[{}] {} {} -> {} {}", r.status, r.key, r.from, r.to, r.message);
                    for c in &r.commands {
                        println!("    $ {c}");
                    }
                }
            }
            if results.iter().any(|r| r.status == "failed") {
                std::process::exit(1);
            }
        }
        "auto" => {
            // One scheduler cycle, for external schedulers (Task Scheduler / launchd / cron).
            // Honours the master switch, per-package policies, service window, battery, metered.
            let now = chrono::Local::now().time();
            let out = engine.run_cycle(now, true, flag("--dry-run"));
            if json {
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                println!("{} update(s) available, {} new", out.actionable, out.new_updates.len());
                if let Some(why) = &out.auto_skipped_reason {
                    println!("auto-upgrade skipped: {why}");
                }
                for r in &out.auto_results {
                    println!("[{}] {} {} -> {} {}", r.status, r.key, r.from, r.to, r.message);
                    for c in &r.commands {
                        println!("    $ {c}");
                    }
                }
            }
            if out.auto_results.iter().any(|r| r.status == "failed") {
                std::process::exit(1);
            }
        }
        "scan" => {
            // Read-only project report. Paths on the command line, or the configured folders.
            let paths: Vec<String> = args[1..].iter().filter(|a| !a.starts_with("--")).cloned().collect();
            let cfg = engine.config();
            if flag("--osv") && flag("--no-audit") {
                bail!("--osv and --no-audit contradict each other");
            }
            let mut audit = cfg.audit.clone();
            if flag("--osv") {
                audit.osv = true; // explicit for this run only; the setting is not changed
            }
            if flag("--no-audit") {
                audit.native = false;
                audit.osv = false;
            }
            let roots = if paths.is_empty() { cfg.projects.clone() } else { paths };
            if roots.is_empty() {
                bail!("no project folders: pass paths or add folders in the app");
            }
            let reports = engine.scan_paths(&roots, &audit);
            if json {
                println!("{}", serde_json::to_string_pretty(&reports)?);
            } else {
                for p in &reports {
                    println!("{}", p.path);
                    for e in &p.ecosystems {
                        println!("  [{}] {} deps, {} outdated, {} vulnerabilities", e.kind, e.deps_total, e.outdated.len(), e.vulns.len());
                        if let Some(err) = &e.error {
                            println!("    ERROR: {err}");
                        }
                        for d in &e.outdated {
                            println!("    outdated {:<28} {:>12} -> {:<12} {:?}{}", d.name, d.current, d.latest, d.change, if d.dev { " (dev)" } else { "" });
                        }
                        for v in &e.vulns {
                            println!("    VULN     {:<28} {:>12}  {} {} ({})", v.package, v.version, v.id, v.severity.as_deref().unwrap_or(""), v.source);
                        }
                        for n in &e.notes {
                            println!("    note: {n}");
                        }
                    }
                }
            }
        }
        "rollback" => {
            let id: i64 = args.get(1).and_then(|s| s.parse().ok()).ok_or_else(|| anyhow::anyhow!("usage: updatehub rollback <operation-id> [--dry-run]"))?;
            let r = engine.rollback(id, flag("--dry-run"));
            if json {
                println!("{}", serde_json::to_string_pretty(&r)?);
            } else {
                println!("[{}] {} {} -> {} {}", r.status, r.key, r.from, r.to, r.message);
                for c in &r.commands {
                    println!("    $ {c}");
                }
            }
            if matches!(r.status.as_str(), "failed" | "refused") {
                std::process::exit(1);
            }
        }
        "unused" => {
            // Read-only: lists apps not opened for a long time. Never uninstalls anything.
            let days = args
                .iter()
                .position(|a| a == "--days")
                .and_then(|i| args.get(i + 1))
                .and_then(|n| n.parse().ok())
                .unwrap_or(engine.config().unused.threshold_days);
            let rep = engine.unused_apps(days);
            if json {
                println!("{}", serde_json::to_string_pretty(&rep)?);
            } else {
                println!("Not opened for {} days or more: {} app(s)  (recent: {}, kept: {})", rep.threshold_days, rep.unused.len(), rep.recent, rep.kept);
                for a in &rep.unused {
                    println!("  {:<44} last used {}  ({} days{}){}", a.name, a.last_used.as_deref().unwrap_or("?"), a.days_unused.unwrap_or(0), if a.run_count > 0 { format!(", {} launches", a.run_count) } else { String::new() }, a.size_mb.map(|s| format!(", {s} MB")).unwrap_or_default());
                    println!("      remove with: {}", a.uninstall_hint);
                }
                println!("\nTerminal / developer tools (launch tracking cannot see their use): {} app(s)", rep.cli_like.len());
                for a in rep.cli_like.iter().take(40) {
                    println!("  {:<44}{}", a.name, a.size_mb.map(|s| format!("  {s} MB")).unwrap_or_default());
                }
                println!("\nNo launch evidence found (lower confidence): {} app(s)", rep.no_data.len());
                for a in rep.no_data.iter().take(40) {
                    println!("  {:<44}{}", a.name, a.size_mb.map(|s| format!("  {s} MB")).unwrap_or_default());
                }
                println!("\n{}", rep.note);
            }
        }
        "history" => {
            let limit = args
                .iter()
                .position(|a| a == "--limit")
                .and_then(|i| args.get(i + 1))
                .and_then(|n| n.parse().ok())
                .unwrap_or(100);
            if flag("--csv") {
                print!("{}", engine.history.operations_csv(limit)?);
            } else {
                println!("{}", serde_json::to_string_pretty(&engine.history.recent_operations(limit)?)?);
            }
        }
        _ => println!("{HELP}"),
    }
    Ok(())
}
