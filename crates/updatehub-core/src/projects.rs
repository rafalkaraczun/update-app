//! Project scanner: outdated dependencies and known vulnerabilities, **read-only**.
//!
//! Nothing in this module writes to a project: manifests and lockfiles are only read, and the
//! commands used are read-only queries (`npm outdated`, `npm audit`, `pip index versions`,
//! `cargo search`, `pip-audit`, and optionally an OSV.dev lookup). There is deliberately no
//! upgrade function here.

use crate::config::Audit;
use crate::engine::Engine;
use crate::exec::{CommandRunner, CommandSpec};
use crate::model::ChangeKind;
use crate::versioning::{classify, is_newer};
use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

const SKIP_DIRS: &[&str] =
    &["node_modules", "target", "venv", "env", "__pycache__", "dist", "build", "vendor", "site-packages", "out"];
const MAX_DEPTH: usize = 4;
const MAX_PROJECTS: usize = 200;
const MAX_LOOKUPS: usize = 60;
const LOOKUP_THREADS: usize = 6;
const OSV_CHUNK: usize = 500;
const OSV_URL: &str = "https://api.osv.dev/v1/querybatch";

#[derive(Debug, Clone, Serialize)]
pub struct DepOutdated {
    pub name: String,
    pub current: String,
    pub latest: String,
    pub change: ChangeKind,
    pub dev: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Vuln {
    pub package: String,
    pub version: String,
    pub id: String,
    pub severity: Option<String>,
    pub summary: Option<String>,
    pub fix: Option<String>,
    /// "npm audit" | "pip-audit" | "osv"
    pub source: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct EcoReport {
    /// "npm" | "python" | "cargo"
    pub kind: String,
    pub manifest: String,
    pub deps_total: usize,
    pub outdated: Vec<DepOutdated>,
    pub vulns: Vec<Vuln>,
    pub notes: Vec<String>,
    pub error: Option<String>,
}

impl EcoReport {
    fn new(kind: &str, manifest: &str) -> Self {
        Self { kind: kind.into(), manifest: manifest.into(), deps_total: 0, outdated: vec![], vulns: vec![], notes: vec![], error: None }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectReport {
    pub path: String,
    pub ecosystems: Vec<EcoReport>,
}

// ------------------------------------------------------------------------ discovery

fn requirement_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("requirements") && n.ends_with(".txt"))
        })
        .collect();
    v.sort();
    v
}

fn has_manifest(dir: &Path) -> bool {
    dir.join("package.json").is_file()
        || dir.join("Cargo.toml").is_file()
        || dir.join("pyproject.toml").is_file()
        || !requirement_files(dir).is_empty()
}

/// Directories under `root` (inclusive) holding a manifest. Skips dependency/build/hidden folders.
pub fn discover(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        if out.len() >= MAX_PROJECTS {
            return;
        }
        if has_manifest(dir) {
            out.push(dir.to_path_buf());
        }
        if depth >= MAX_DEPTH {
            return;
        }
        let mut subs: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_dir()
                    && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| !n.starts_with('.') && !SKIP_DIRS.contains(&n))
            })
            .collect();
        subs.sort();
        for s in subs {
            walk(&s, depth + 1, out);
        }
    }
    let mut out = vec![];
    walk(root, 0, &mut out);
    out
}

// ------------------------------------------------------------------------ parsers

fn parse_pep508(line: &str) -> Option<(String, Option<String>)> {
    let l = line.split('#').next()?.split(';').next()?.trim();
    if l.is_empty() || l.starts_with('-') {
        return None;
    }
    let tok = l.split_whitespace().next()?;
    let name_end = tok.find(['=', '<', '>', '!', '~', '[', ' ']).unwrap_or(tok.len());
    let name = tok[..name_end].trim().to_string();
    if name.is_empty() {
        return None;
    }
    let version = tok.find("==").and_then(|i| {
        let v = tok[i + 2..].split(',').next()?.trim().trim_end_matches('\\').to_string();
        (v.chars().next().is_some_and(|c| c.is_ascii_digit()) && !v.contains('*')).then_some(v)
    });
    Some((name, version))
}

/// requirements.txt: exact pins `name==ver` and the number of unpinned entries.
pub fn parse_requirements(text: &str) -> (Vec<(String, String)>, usize) {
    let (mut pins, mut unpinned) = (vec![], 0);
    for line in text.lines() {
        match parse_pep508(line) {
            Some((n, Some(v))) => pins.push((n, v)),
            Some((_, None)) => unpinned += 1,
            None => {}
        }
    }
    (pins, unpinned)
}

/// PEP 621 `[project] dependencies` and `optional-dependencies` (exact pins only).
pub fn parse_pyproject(text: &str) -> Result<(Vec<(String, String)>, usize)> {
    let v: toml::Value = toml::from_str(text).context("pyproject.toml: invalid TOML")?;
    let mut lines: Vec<String> = vec![];
    if let Some(a) = v.get("project").and_then(|p| p.get("dependencies")).and_then(|d| d.as_array()) {
        lines.extend(a.iter().filter_map(|x| x.as_str().map(String::from)));
    }
    if let Some(t) = v.get("project").and_then(|p| p.get("optional-dependencies")).and_then(|d| d.as_table()) {
        for arr in t.values().filter_map(|x| x.as_array()) {
            lines.extend(arr.iter().filter_map(|x| x.as_str().map(String::from)));
        }
    }
    Ok(parse_requirements(&lines.join("\n")))
}

/// package-lock.json (v1, v2, v3): every installed (name, version), unique.
pub fn parse_npm_lock(json_text: &str) -> Result<Vec<(String, String)>> {
    let v: Value = serde_json::from_str(json_text).context("package-lock.json: invalid JSON")?;
    let mut set = std::collections::BTreeSet::new();
    if let Some(pk) = v["packages"].as_object() {
        for (path, info) in pk {
            if path.is_empty() {
                continue;
            }
            let name = path.rsplit("node_modules/").next().unwrap_or("");
            if let (false, Some(ver)) = (name.is_empty(), info["version"].as_str()) {
                set.insert((name.to_string(), ver.to_string()));
            }
        }
    } else {
        fn walk(deps: &Value, set: &mut std::collections::BTreeSet<(String, String)>) {
            if let Some(m) = deps.as_object() {
                for (n, info) in m {
                    if let Some(ver) = info["version"].as_str() {
                        set.insert((n.clone(), ver.to_string()));
                    }
                    walk(&info["dependencies"], set);
                }
            }
        }
        walk(&v["dependencies"], &mut set);
    }
    Ok(set.into_iter().collect())
}

pub fn parse_npm_outdated(stdout: &str, lock: &BTreeMap<String, String>, dev: &[String]) -> Vec<DepOutdated> {
    let Ok(v) = serde_json::from_str::<Value>(stdout.trim()) else { return vec![] };
    let mut out = vec![];
    for (name, info) in v.as_object().into_iter().flatten() {
        let latest = info["latest"].as_str().unwrap_or("").to_string();
        let current = info["current"].as_str().map(String::from).or_else(|| lock.get(name).cloned()).unwrap_or_default();
        if latest.is_empty() || current.is_empty() || !is_newer(&current, &latest) {
            continue;
        }
        out.push(DepOutdated { name: name.clone(), change: classify(&current, &latest), current, latest, dev: dev.contains(name) });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// `npm audit --json` (report v2). A top-level `error` (e.g. no lockfile) yields `Err(message)`.
pub fn parse_npm_audit(stdout: &str, lock: &BTreeMap<String, String>) -> std::result::Result<Vec<Vuln>, String> {
    let v: Value = serde_json::from_str(stdout.trim()).map_err(|_| "npm audit: unreadable output".to_string())?;
    if let Some(e) = v.get("error") {
        return Err(e["summary"].as_str().or(e["code"].as_str()).unwrap_or("npm audit failed").to_string());
    }
    let mut out = vec![];
    for (name, info) in v["vulnerabilities"].as_object().into_iter().flatten() {
        let adv = info["via"].as_array().and_then(|a| a.iter().find(|x| x.is_object()));
        let id = adv
            .and_then(|a| a["url"].as_str())
            .and_then(|u| u.rsplit('/').next())
            .or_else(|| adv.and_then(|a| a["title"].as_str()))
            .unwrap_or("advisory")
            .to_string();
        let fix = match &info["fixAvailable"] {
            Value::Object(o) => o.get("version").and_then(|x| x.as_str()).map(String::from),
            Value::Bool(true) => Some("available".into()),
            _ => None,
        };
        out.push(Vuln {
            package: name.clone(),
            version: lock.get(name).cloned().unwrap_or_default(),
            id,
            severity: info["severity"].as_str().map(String::from),
            summary: adv.and_then(|a| a["title"].as_str()).map(String::from),
            fix,
            source: "npm audit".into(),
        });
    }
    out.sort_by(|a, b| a.package.cmp(&b.package));
    Ok(out)
}

/// `pip-audit -f json`.
pub fn parse_pip_audit(stdout: &str) -> std::result::Result<Vec<Vuln>, String> {
    let v: Value = serde_json::from_str(stdout.trim()).map_err(|_| "pip-audit: unreadable output".to_string())?;
    let mut out = vec![];
    for d in v["dependencies"].as_array().into_iter().flatten() {
        for x in d["vulns"].as_array().into_iter().flatten() {
            out.push(Vuln {
                package: d["name"].as_str().unwrap_or("").into(),
                version: d["version"].as_str().unwrap_or("").into(),
                id: x["id"].as_str().unwrap_or("").into(),
                severity: None,
                summary: x["description"].as_str().map(|s| s.chars().take(160).collect()),
                fix: x["fix_versions"].as_array().and_then(|a| a.first()).and_then(|f| f.as_str()).map(String::from),
                source: "pip-audit".into(),
            });
        }
    }
    Ok(out)
}

/// First line of `pip index versions <name>`: `requests (2.31.0)`.
pub fn parse_pip_latest(stdout: &str, name: &str) -> Option<String> {
    let norm = |s: &str| s.to_lowercase().replace(['_', '.'], "-");
    let line = stdout.lines().find(|l| !l.trim().is_empty())?;
    let (n, rest) = line.split_once(" (")?;
    (norm(n.trim()) == norm(name)).then(|| rest.split(')').next().unwrap_or("").trim().to_string()).filter(|v| !v.is_empty())
}

/// `cargo search <name> --limit 1`: `serde = "1.0.200"    # ...`.
pub fn parse_cargo_search(stdout: &str, name: &str) -> Option<String> {
    let prefix = format!("{name} = \"");
    stdout.lines().find_map(|l| {
        let rest = l.trim().strip_prefix(&prefix)?;
        rest.split('"').next().map(String::from)
    })
}

pub struct CargoDep {
    pub name: String,
    pub req: String,
    pub dev: bool,
}

/// Direct, registry-sourced dependencies from Cargo.toml (path/git/workspace-inherited are skipped).
pub fn parse_cargo_toml(text: &str) -> Result<Vec<CargoDep>> {
    let v: toml::Value = toml::from_str(text).context("Cargo.toml: invalid TOML")?;
    let mut out = vec![];
    let mut collect = |table: Option<&toml::Value>, dev: bool| {
        for (key, spec) in table.and_then(|t| t.as_table()).into_iter().flatten() {
            let (name, req) = match spec {
                toml::Value::String(s) => (key.clone(), s.clone()),
                toml::Value::Table(t) => {
                    if t.contains_key("path") || t.contains_key("git") {
                        continue;
                    }
                    let Some(ver) = t.get("version").and_then(|x| x.as_str()) else { continue };
                    (t.get("package").and_then(|x| x.as_str()).unwrap_or(key).to_string(), ver.to_string())
                }
                _ => continue,
            };
            out.push(CargoDep { name, req, dev });
        }
    };
    collect(v.get("dependencies"), false);
    collect(v.get("build-dependencies"), false);
    collect(v.get("dev-dependencies"), true);
    collect(v.get("workspace").and_then(|w| w.get("dependencies")), false);
    Ok(out)
}

/// Cargo.lock: registry packages as (name, version).
pub fn parse_cargo_lock(text: &str) -> Result<Vec<(String, String)>> {
    let v: toml::Value = toml::from_str(text).context("Cargo.lock: invalid TOML")?;
    Ok(v.get("package")
        .and_then(|p| p.as_array())
        .into_iter()
        .flatten()
        .filter(|p| p.get("source").and_then(|s| s.as_str()).is_some_and(|s| s.starts_with("registry+")))
        .filter_map(|p| Some((p.get("name")?.as_str()?.to_string(), p.get("version")?.as_str()?.to_string())))
        .collect())
}

fn req_base(req: &str) -> Option<String> {
    let t = req.trim().trim_start_matches(['^', '~', '=', '<', '>', ' ']);
    let v = t.split([',', ' ']).next()?;
    v.chars().next().is_some_and(|c| c.is_ascii_digit()).then(|| v.to_string())
}

// ------------------------------------------------------------------------ OSV.dev

pub fn osv_temp_path(chunk: usize) -> PathBuf {
    std::env::temp_dir().join(format!("updatehub-osv-{}-{}.json", std::process::id(), chunk))
}

pub fn osv_command(body_path: &Path) -> CommandSpec {
    CommandSpec::args_owned(
        "projects",
        "curl",
        vec![
            "-sS".into(), "--max-time".into(), "60".into(), "-X".into(), "POST".into(), OSV_URL.into(),
            "-H".into(), "Content-Type: application/json".into(), "--data-binary".into(),
            format!("@{}", body_path.to_string_lossy()),
        ],
    )
    .with_timeout(Duration::from_secs(90))
}

pub fn osv_body(ecosystem: &str, items: &[(String, String)]) -> String {
    let queries: Vec<Value> =
        items.iter().map(|(n, v)| json!({"package": {"name": n, "ecosystem": ecosystem}, "version": v})).collect();
    json!({ "queries": queries }).to_string()
}

pub fn parse_osv(response: &str, items: &[(String, String)]) -> Result<Vec<Vuln>> {
    let v: Value = serde_json::from_str(response.trim()).context("OSV.dev: invalid response")?;
    let results = v["results"].as_array().context("OSV.dev: no results")?;
    let mut out = vec![];
    for (i, res) in results.iter().enumerate() {
        let Some((name, ver)) = items.get(i) else { break };
        for x in res["vulns"].as_array().into_iter().flatten() {
            if let Some(id) = x["id"].as_str() {
                out.push(Vuln {
                    package: name.clone(), version: ver.clone(), id: id.into(), severity: None, summary: None, fix: None,
                    source: "osv".into(),
                });
            }
        }
    }
    Ok(out)
}

/// Sends only (name, version, ecosystem) triples to OSV.dev.
pub fn osv_query(r: &dyn CommandRunner, ecosystem: &str, items: &[(String, String)]) -> Result<Vec<Vuln>> {
    let mut all = vec![];
    for (i, chunk) in items.chunks(OSV_CHUNK).enumerate() {
        let path = osv_temp_path(i);
        std::fs::write(&path, osv_body(ecosystem, chunk))?;
        let o = r.run(&osv_command(&path));
        let _ = std::fs::remove_file(&path);
        if !o.success() {
            anyhow::bail!("OSV.dev request failed: {}", o.stderr.trim());
        }
        all.extend(parse_osv(&o.stdout, chunk)?);
    }
    all.dedup_by(|a, b| a.package == b.package && a.id == b.id);
    Ok(all)
}

// ------------------------------------------------------------------------ scanning

/// Runs `f` over `items` on a few threads, preserving order.
fn par_map<T: Send, R: Send>(items: Vec<T>, threads: usize, f: &(dyn Fn(T) -> R + Sync)) -> Vec<R> {
    if items.is_empty() {
        return vec![];
    }
    let per = items.len().div_ceil(threads.max(1));
    let mut chunks: Vec<Vec<T>> = vec![];
    let mut it = items.into_iter().peekable();
    while it.peek().is_some() {
        chunks.push(it.by_ref().take(per).collect());
    }
    std::thread::scope(|s| {
        let hs: Vec<_> = chunks.into_iter().map(|c| s.spawn(move || c.into_iter().map(f).collect::<Vec<R>>())).collect();
        hs.into_iter().flat_map(|h| h.join().expect("lookup thread panicked")).collect()
    })
}

fn read(dir: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(name)).ok()
}

fn scan_npm(r: &dyn CommandRunner, dir: &Path, audit: &Audit) -> EcoReport {
    let mut rep = EcoReport::new("npm", "package.json");
    let pkg: Value = match read(dir, "package.json").map(|t| serde_json::from_str(&t)) {
        Some(Ok(v)) => v,
        _ => {
            rep.error = Some("package.json could not be read".into());
            return rep;
        }
    };
    let keys = |k: &str| -> Vec<String> { pkg[k].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default() };
    let dev = keys("devDependencies");
    rep.deps_total = keys("dependencies").len() + dev.len();
    let lock_list = read(dir, "package-lock.json").and_then(|t| parse_npm_lock(&t).ok()).unwrap_or_default();
    let lock: BTreeMap<String, String> = lock_list.iter().cloned().collect();
    let has_modules = dir.join("node_modules").is_dir();
    if lock.is_empty() && !has_modules {
        rep.notes.push("no package-lock.json and no node_modules: installed versions are unknown".into());
    }
    if !r.exists("npm") {
        rep.notes.push("npm is not installed: outdated check and npm audit skipped".into());
    } else {
        let o = r.run(&CommandSpec::new("projects", "npm", &["outdated", "--json"]).in_dir(dir));
        if o.timed_out || !matches!(o.exit_code, Some(0) | Some(1)) {
            rep.notes.push(format!("npm outdated failed: {}", o.stderr.trim().lines().next().unwrap_or("")));
        } else {
            rep.outdated = parse_npm_outdated(&o.stdout, &lock, &dev);
        }
        if audit.native {
            if lock.is_empty() && !has_modules {
                rep.notes.push("npm audit skipped: it needs a lockfile or node_modules".into());
            } else {
                let o = r.run(&CommandSpec::new("projects", "npm", &["audit", "--json"]).in_dir(dir).with_timeout(Duration::from_secs(120)));
                match parse_npm_audit(&o.stdout, &lock) {
                    Ok(v) => rep.vulns.extend(v),
                    Err(e) => rep.notes.push(format!("npm audit: {e}")),
                }
            }
        }
    }
    if audit.osv && !lock_list.is_empty() {
        match osv_query(r, "npm", &lock_list) {
            Ok(v) => rep.vulns.extend(v),
            Err(e) => rep.notes.push(format!("OSV.dev: {e:#}")),
        }
    }
    rep
}

fn pip_program(r: &dyn CommandRunner) -> Option<(String, Vec<String>)> {
    if r.exists("pip") {
        Some(("pip".into(), vec![]))
    } else if r.exists("python3") {
        Some(("python3".into(), vec!["-m".into(), "pip".into()]))
    } else if r.exists("python") {
        Some(("python".into(), vec!["-m".into(), "pip".into()]))
    } else {
        None
    }
}

fn scan_python(r: &dyn CommandRunner, dir: &Path, audit: &Audit) -> EcoReport {
    let files = requirement_files(dir);
    let manifest = if dir.join("pyproject.toml").is_file() && files.is_empty() { "pyproject.toml" } else { "requirements*.txt" };
    let mut rep = EcoReport::new("python", manifest);
    let (mut pins, mut unpinned) = (vec![], 0usize);
    for f in &files {
        if let Ok(t) = std::fs::read_to_string(f) {
            let (p, u) = parse_requirements(&t);
            pins.extend(p);
            unpinned += u;
        }
    }
    if let Some(t) = read(dir, "pyproject.toml") {
        match parse_pyproject(&t) {
            Ok((p, u)) => {
                pins.extend(p);
                unpinned += u;
            }
            Err(e) => rep.notes.push(format!("{e:#}")),
        }
    }
    pins.sort();
    pins.dedup();
    rep.deps_total = pins.len() + unpinned;
    if unpinned > 0 {
        rep.notes.push(format!("{unpinned} dependencies are not pinned with ==: they are not checked for updates"));
    }
    // Latest versions: read-only index queries; never installs anything, never touches any environment.
    match pip_program(r) {
        None => rep.notes.push("pip not found: outdated check skipped".into()),
        Some((prog, pre)) => {
            if pins.len() > MAX_LOOKUPS {
                rep.notes.push(format!("only the first {MAX_LOOKUPS} pinned dependencies were checked"));
            }
            let work: Vec<(String, String)> = pins.iter().take(MAX_LOOKUPS).cloned().collect();
            let found = par_map(work, LOOKUP_THREADS, &|(n, v): (String, String)| {
                let mut args = pre.clone();
                args.extend(["index".into(), "versions".into(), n.clone()]);
                let o = r.run(&CommandSpec::args_owned("projects", &prog, args));
                let latest = if o.success() { parse_pip_latest(&o.stdout, &n) } else { None };
                (n, v, latest)
            });
            for (n, v, latest) in found {
                if let Some(l) = latest {
                    if is_newer(&v, &l) {
                        rep.outdated.push(DepOutdated { name: n, change: classify(&v, &l), current: v, latest: l, dev: false });
                    }
                }
            }
        }
    }
    if audit.native && r.exists("pip-audit") {
        if let Some(f) = files.iter().find(|f| f.file_name().is_some_and(|n| n == "requirements.txt")).or(files.first()) {
            let name = f.file_name().unwrap().to_string_lossy().to_string();
            let o = r.run(
                &CommandSpec::new("projects", "pip-audit", &["-r", &name, "--no-deps", "--disable-pip", "-f", "json"])
                    .in_dir(dir)
                    .with_timeout(Duration::from_secs(180)),
            );
            match parse_pip_audit(&o.stdout) {
                Ok(v) => rep.vulns.extend(v),
                Err(_) => rep.notes.push(format!("pip-audit: {}", o.stderr.trim().lines().last().unwrap_or("failed"))),
            }
        }
    }
    if audit.osv && !pins.is_empty() {
        match osv_query(r, "PyPI", &pins) {
            Ok(v) => rep.vulns.extend(v),
            Err(e) => rep.notes.push(format!("OSV.dev: {e:#}")),
        }
    }
    rep
}

fn scan_cargo(r: &dyn CommandRunner, dir: &Path, audit: &Audit) -> EcoReport {
    let mut rep = EcoReport::new("cargo", "Cargo.toml");
    let deps = match read(dir, "Cargo.toml").map(|t| parse_cargo_toml(&t)) {
        Some(Ok(d)) => d,
        Some(Err(e)) => {
            rep.error = Some(format!("{e:#}"));
            return rep;
        }
        None => {
            rep.error = Some("Cargo.toml could not be read".into());
            return rep;
        }
    };
    rep.deps_total = deps.len();
    // Cargo.lock may live in a parent (workspace root).
    let lock = dir.ancestors().take(5).find_map(|d| read(d, "Cargo.lock")).and_then(|t| parse_cargo_lock(&t).ok()).unwrap_or_default();
    let locked = |name: &str| -> Option<String> {
        lock.iter().filter(|(n, _)| n == name).map(|(_, v)| v.clone()).reduce(|a, b| if is_newer(&a, &b) { b } else { a })
    };
    let work: Vec<(String, String, bool)> = deps
        .iter()
        .filter_map(|d| Some((d.name.clone(), locked(&d.name).or_else(|| req_base(&d.req))?, d.dev)))
        .take(MAX_LOOKUPS)
        .collect();
    if deps.len() > MAX_LOOKUPS {
        rep.notes.push(format!("only the first {MAX_LOOKUPS} dependencies were checked"));
    }
    if lock.is_empty() {
        rep.notes.push("no Cargo.lock found: versions are taken from the declared requirements".into());
    }
    if !r.exists("cargo") {
        rep.notes.push("cargo is not installed: outdated check skipped".into());
    } else {
        let found = par_map(work, LOOKUP_THREADS, &|(n, v, dev): (String, String, bool)| {
            let o = r.run(&CommandSpec::new("projects", "cargo", &["search", &n, "--limit", "1"]));
            let latest = if o.success() { parse_cargo_search(&o.stdout, &n) } else { None };
            (n, v, dev, latest)
        });
        for (n, v, dev, latest) in found {
            if let Some(l) = latest {
                if is_newer(&v, &l) {
                    rep.outdated.push(DepOutdated { name: n, change: classify(&v, &l), current: v, latest: l, dev });
                }
            }
        }
    }
    if audit.osv {
        if lock.is_empty() {
            rep.notes.push("OSV.dev skipped: no Cargo.lock".into());
        } else {
            let items: Vec<(String, String)> = lock.iter().take(2000).cloned().collect();
            match osv_query(r, "crates.io", &items) {
                Ok(v) => rep.vulns.extend(v),
                Err(e) => rep.notes.push(format!("OSV.dev: {e:#}")),
            }
        }
    } else {
        rep.notes.push("vulnerability data for Rust comes from OSV.dev (disabled in settings)".into());
    }
    rep
}

/// The same advisory can come from several sources; keep one entry per (package, id),
/// preferring the one that carries a severity.
pub fn dedupe_vulns(v: &mut Vec<Vuln>) {
    v.sort_by(|a, b| {
        (a.package.as_str(), a.id.as_str(), a.severity.is_none()).cmp(&(b.package.as_str(), b.id.as_str(), b.severity.is_none()))
    });
    v.dedup_by(|b, a| a.package == b.package && a.id == b.id);
}

/// Scans one project directory. Read-only.
pub fn scan_project(r: &dyn CommandRunner, dir: &Path, audit: &Audit) -> ProjectReport {
    let mut ecosystems = vec![];
    if dir.join("package.json").is_file() {
        ecosystems.push(scan_npm(r, dir, audit));
    }
    if dir.join("pyproject.toml").is_file() || !requirement_files(dir).is_empty() {
        ecosystems.push(scan_python(r, dir, audit));
    }
    if dir.join("Cargo.toml").is_file() {
        ecosystems.push(scan_cargo(r, dir, audit));
    }
    for e in &mut ecosystems {
        dedupe_vulns(&mut e.vulns);
    }
    ProjectReport { path: dir.to_string_lossy().to_string(), ecosystems }
}

impl Engine {
    /// Scans every configured project folder (and the manifests found below it). Read-only.
    pub fn scan_projects(&self) -> Vec<ProjectReport> {
        let cfg = self.config();
        self.scan_paths(&cfg.projects, &cfg.audit)
    }

    /// Same, for explicit folders and audit settings (used by the CLI).
    pub fn scan_paths(&self, roots: &[String], audit: &Audit) -> Vec<ProjectReport> {
        let mut out = vec![];
        for root in roots {
            let root = Path::new(root);
            if !root.is_dir() {
                out.push(ProjectReport {
                    path: root.to_string_lossy().to_string(),
                    ecosystems: vec![{
                        let mut e = EcoReport::new("-", "-");
                        e.error = Some("folder not found".into());
                        e
                    }],
                });
                continue;
            }
            for dir in discover(root) {
                out.push(scan_project(self.runner.as_ref(), &dir, audit));
            }
        }
        out
    }
}
