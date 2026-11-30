use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use updatehub_core::config::Audit;
use updatehub_core::exec::{CommandOutput, MockRunner};
use updatehub_core::model::ChangeKind;
use updatehub_core::projects::*;

static N: AtomicUsize = AtomicUsize::new(0);

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("updatehub-proj-{}-{}-{}", std::process::id(), name, N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn put(dir: &Path, rel: &str, content: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, content).unwrap();
}

/// Snapshot of every file (path -> bytes) under `dir`.
fn tree(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(d: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else {
                out.insert(p.clone(), std::fs::read(&p).unwrap());
            }
        }
    }
    let mut m = BTreeMap::new();
    walk(dir, &mut m);
    m
}

fn audit(native: bool, osv: bool) -> Audit {
    Audit { native, osv }
}

// ---- discovery ---------------------------------------------------------------------------

#[test]
fn discover_finds_manifests_and_skips_dependency_dirs() {
    let d = tmp("disc");
    put(&d, "package.json", "{}");
    put(&d, "api/Cargo.toml", "");
    put(&d, "web/requirements-dev.txt", "");
    put(&d, "node_modules/left-pad/package.json", "{}");
    put(&d, "target/debug/Cargo.toml", "");
    put(&d, ".git/x/package.json", "{}");
    put(&d, "a/b/c/d/e/package.json", "{}"); // deeper than the depth limit
    let found: Vec<String> = discover(&d).iter().map(|p| p.strip_prefix(&d).unwrap().to_string_lossy().replace('\\', "/")).collect();
    assert_eq!(found, vec!["", "api", "web"]);
}

// ---- parsers -----------------------------------------------------------------------------

#[test]
fn requirements_pins_and_unpinned() {
    let (pins, unpinned) = parse_requirements(
        "# comment\nrequests==2.31.0\nflask[async]==3.0.0 ; python_version > '3.8'\nnumpy>=1.20\n-r base.txt\n--index-url https://x\n\
         django==4.2.1 \\\n    --hash=sha256:abc\npandas==2.*\nclick\n",
    );
    assert_eq!(
        pins,
        vec![("requests".into(), "2.31.0".into()), ("flask".into(), "3.0.0".into()), ("django".into(), "4.2.1".into())]
    );
    assert_eq!(unpinned, 3, "numpy (range), pandas (wildcard), click (no version)");
}

#[test]
fn pyproject_pep621() {
    let (pins, unpinned) = parse_pyproject(
        "[project]\nname='x'\ndependencies=['requests==2.31.0','rich>=13']\n[project.optional-dependencies]\ndev=['pytest==8.0.0']\n",
    )
    .unwrap();
    assert_eq!(pins.len(), 2);
    assert_eq!(unpinned, 1);
    assert!(parse_pyproject("not [valid").is_err());
}

#[test]
fn npm_lock_v3_and_v1() {
    let v3 = r#"{"lockfileVersion":3,"packages":{"":{"name":"x"},"node_modules/a":{"version":"1.0.0"},"node_modules/a/node_modules/b":{"version":"2.0.0"},"node_modules/@s/c":{"version":"3.0.0"}}}"#;
    let l = parse_npm_lock(v3).unwrap();
    assert_eq!(l, vec![("@s/c".into(), "3.0.0".into()), ("a".into(), "1.0.0".into()), ("b".into(), "2.0.0".into())]);
    let v1 = r#"{"lockfileVersion":1,"dependencies":{"a":{"version":"1.0.0","dependencies":{"b":{"version":"2.0.0"}}}}}"#;
    assert_eq!(parse_npm_lock(v1).unwrap().len(), 2);
}

#[test]
fn npm_outdated_uses_lock_when_not_installed_and_flags_dev() {
    let lock: BTreeMap<String, String> = [("lodash".to_string(), "4.17.15".to_string())].into();
    let out = parse_npm_outdated(
        r#"{"lodash":{"wanted":"4.17.21","latest":"4.17.21"},"jest":{"current":"29.0.0","latest":"30.0.0"},"same":{"current":"1.0.0","latest":"1.0.0"},"nolock":{"latest":"2.0.0"}}"#,
        &lock,
        &["jest".to_string()],
    );
    let names: Vec<&str> = out.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, vec!["jest", "lodash"], "unchanged and unknown-current entries are dropped");
    assert!(out[0].dev && out[0].change == ChangeKind::Major);
    assert_eq!(out[1].current, "4.17.15");
}

#[test]
fn npm_audit_report_and_errors() {
    let report = r#"{"auditReportVersion":2,"vulnerabilities":{"lodash":{"name":"lodash","severity":"high","via":[{"source":1106,"name":"lodash","title":"Prototype Pollution in lodash","url":"https://github.com/advisories/GHSA-p6mc-m468-83gw","severity":"high","range":"<4.17.19"}],"fixAvailable":{"name":"lodash","version":"4.17.21","isSemVerMajor":false}},"minimist":{"name":"minimist","severity":"critical","via":["other"],"fixAvailable":true}}}"#;
    let lock: BTreeMap<String, String> = [("lodash".to_string(), "4.17.15".to_string())].into();
    let v = parse_npm_audit(report, &lock).unwrap();
    assert_eq!(v.len(), 2);
    let l = v.iter().find(|x| x.package == "lodash").unwrap();
    assert_eq!(l.id, "GHSA-p6mc-m468-83gw");
    assert_eq!(l.severity.as_deref(), Some("high"));
    assert_eq!(l.fix.as_deref(), Some("4.17.21"));
    assert_eq!(l.version, "4.17.15");
    let err = parse_npm_audit(r#"{"error":{"code":"ENOLOCK","summary":"This command requires an existing lockfile."}}"#, &lock);
    assert!(err.unwrap_err().contains("lockfile"));
    assert!(parse_npm_audit("garbage", &lock).is_err());
}

#[test]
fn pip_audit_report() {
    let r = r#"{"dependencies":[{"name":"flask","version":"0.5","vulns":[{"id":"PYSEC-2019-179","fix_versions":["1.0"],"description":"Denial of service"}]},{"name":"click","version":"8.1.7","vulns":[]}]}"#;
    let v = parse_pip_audit(r).unwrap();
    assert_eq!(v.len(), 1);
    assert_eq!((v[0].package.as_str(), v[0].id.as_str(), v[0].fix.as_deref()), ("flask", "PYSEC-2019-179", Some("1.0")));
}

#[test]
fn registry_lookups_parse() {
    assert_eq!(parse_pip_latest("requests (2.32.3)\nAvailable versions: 2.32.3, 2.31.0\n", "requests").as_deref(), Some("2.32.3"));
    assert_eq!(parse_pip_latest("Some_Pkg (1.2)\n", "some-pkg").as_deref(), Some("1.2"));
    assert!(parse_pip_latest("ERROR: No matching distribution found for nope\n", "nope").is_none());
    assert_eq!(parse_cargo_search("serde = \"1.0.200\"    # A generic serialization framework\nserde_json = \"1.0.1\"\n", "serde").as_deref(), Some("1.0.200"));
    assert!(parse_cargo_search("serde_json = \"1.0.1\"\n", "serde").is_none(), "exact crate name only");
}

#[test]
fn cargo_manifest_and_lock() {
    let deps = parse_cargo_toml(
        "[dependencies]\nserde = \"1.0\"\nlocal = { path = \"../local\" }\ngitdep = { git = \"https://x/y\" }\ninherited = { workspace = true }\nrenamed = { package = \"real-name\", version = \"2\" }\ntokio = { version = \"1\", features = [\"rt\"] }\n[dev-dependencies]\ncriterion = \"0.5\"\n",
    )
    .unwrap();
    let names: Vec<(&str, bool)> = deps.iter().map(|d| (d.name.as_str(), d.dev)).collect();
    assert_eq!(names, vec![("real-name", false), ("serde", false), ("tokio", false), ("criterion", true)]);
    let lock = parse_cargo_lock(
        "[[package]]\nname = \"serde\"\nversion = \"1.0.150\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n[[package]]\nname = \"me\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    assert_eq!(lock, vec![("serde".to_string(), "1.0.150".to_string())], "workspace/path packages are not registry packages");
}

// ---- OSV.dev -----------------------------------------------------------------------------

#[test]
fn osv_request_contains_only_name_version_ecosystem() {
    let body = osv_body("npm", &[("lodash".into(), "4.17.15".into())]);
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    let q = &v["queries"][0];
    assert_eq!(q["package"]["name"], "lodash");
    assert_eq!(q["package"]["ecosystem"], "npm");
    assert_eq!(q["version"], "4.17.15");
    assert_eq!(q.as_object().unwrap().len(), 2);
    assert_eq!(q["package"].as_object().unwrap().len(), 2);
    assert_eq!(v.as_object().unwrap().len(), 1, "nothing else is sent");
}

#[test]
fn osv_response_alignment() {
    let items = vec![("a".to_string(), "1".to_string()), ("b".to_string(), "2".to_string()), ("c".to_string(), "3".to_string())];
    let v = parse_osv(r#"{"results":[{},{"vulns":[{"id":"GHSA-1","modified":"x"},{"id":"CVE-2"}]},{}]}"#, &items).unwrap();
    assert_eq!(v.len(), 2);
    assert!(v.iter().all(|x| x.package == "b" && x.source == "osv"));
    assert!(parse_osv("<html>", &items).is_err());
}

// ---- scanning is read-only ---------------------------------------------------------------

fn npm_project() -> PathBuf {
    let d = tmp("npm");
    put(&d, "package.json", r#"{"name":"demo","dependencies":{"lodash":"^4.17.15"},"devDependencies":{"jest":"^29.0.0"}}"#);
    put(&d, "package-lock.json", r#"{"lockfileVersion":3,"packages":{"":{},"node_modules/lodash":{"version":"4.17.15"},"node_modules/jest":{"version":"29.0.0"}}}"#);
    d
}

fn npm_mock() -> MockRunner {
    MockRunner::new()
        .on("npm outdated --json", CommandOutput {
            exit_code: Some(1),
            stdout: r#"{"lodash":{"current":"4.17.15","latest":"4.17.21"},"jest":{"current":"29.0.0","latest":"30.0.0"}}"#.into(),
            ..Default::default()
        })
        .on("npm audit --json", CommandOutput {
            exit_code: Some(1),
            stdout: r#"{"vulnerabilities":{"lodash":{"name":"lodash","severity":"high","via":[{"title":"Prototype Pollution","url":"https://github.com/advisories/GHSA-p6mc-m468-83gw"}],"fixAvailable":true}}}"#.into(),
            ..Default::default()
        })
}

#[test]
fn scan_never_modifies_files_and_runs_only_read_only_commands() {
    let d = npm_project();
    put(&d, "requirements.txt", "requests==2.31.0\n");
    put(&d, "Cargo.toml", "[dependencies]\nserde = \"1.0\"\n");
    put(&d, "Cargo.lock", "[[package]]\nname = \"serde\"\nversion = \"1.0.150\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n");
    let before = tree(&d);
    let mock = npm_mock()
        .on("pip index versions requests", CommandOutput::ok("requests (2.32.3)\n"))
        .on("cargo search serde --limit 1", CommandOutput::ok("serde = \"1.0.200\"   # x\n"))
        .on(&osv_command(&osv_temp_path(0)).display(), CommandOutput::ok(r#"{"results":[{},{},{}]}"#));
    let rep = scan_project(&mock, &d, &audit(true, true));
    assert_eq!(rep.ecosystems.len(), 3);
    assert_eq!(before, tree(&d), "scan must not change, add or remove any project file");
    for c in mock.called() {
        if c.starts_with("curl ") {
            // The only network call outside the package managers: exactly the OSV.dev query.
            assert_eq!(c, osv_command(&osv_temp_path(0)).display());
            continue;
        }
        for bad in ["install", "update", "upgrade", " fix", " ci", "add ", "remove", "uninstall", "--force"] {
            assert!(!c.contains(bad), "mutating command executed: {c}");
        }
    }
}

#[test]
fn scan_npm_reports_outdated_and_vulns() {
    let d = npm_project();
    let rep = scan_project(&npm_mock(), &d, &audit(true, false));
    let npm = &rep.ecosystems[0];
    assert_eq!(npm.kind, "npm");
    assert_eq!(npm.deps_total, 2);
    assert_eq!(npm.outdated.len(), 2);
    assert_eq!(npm.vulns.len(), 1);
    assert_eq!(npm.vulns[0].source, "npm audit");
    assert_eq!(npm.vulns[0].version, "4.17.15");
}

#[test]
fn native_audit_can_be_switched_off_and_osv_is_off_by_default() {
    assert!(Audit::default().native && !Audit::default().osv, "OSV.dev must be opt-in");
    let d = npm_project();
    let mock = npm_mock();
    let rep = scan_project(&mock, &d, &audit(false, false));
    assert!(rep.ecosystems[0].vulns.is_empty());
    assert!(!mock.called().iter().any(|c| c.contains("audit")));
    assert!(!mock.called().iter().any(|c| c.starts_with("curl")), "no network lookup to OSV unless enabled");
}

#[test]
fn osv_is_queried_only_when_enabled_and_results_are_merged() {
    let d = npm_project();
    // Lock order is alphabetical: jest, lodash.
    let resp = r#"{"results":[{},{"vulns":[{"id":"GHSA-p6mc-m468-83gw"}]}]}"#;
    let mock = npm_mock().on(&osv_command(&osv_temp_path(0)).display(), CommandOutput::ok(resp));
    let rep = scan_project(&mock, &d, &audit(false, true));
    let v = &rep.ecosystems[0].vulns;
    assert_eq!(v.len(), 1);
    assert_eq!((v[0].package.as_str(), v[0].source.as_str()), ("lodash", "osv"));
    assert_eq!(mock.called().iter().filter(|c| c.starts_with("curl")).count(), 1);
}

#[test]
fn osv_failure_is_a_note_not_a_crash() {
    let d = npm_project();
    let rep = scan_project(&npm_mock(), &d, &audit(false, true)); // curl unmocked -> fails
    assert!(rep.ecosystems[0].notes.iter().any(|n| n.contains("OSV.dev")));
    assert_eq!(rep.ecosystems[0].outdated.len(), 2, "the rest of the report is still produced");
}

#[test]
fn project_without_lock_or_modules_explains_itself() {
    let d = tmp("nolock");
    put(&d, "package.json", r#"{"dependencies":{"a":"1.0.0"}}"#);
    let mock = MockRunner::new().on("npm outdated --json", CommandOutput::ok("{}"));
    let rep = scan_project(&mock, &d, &audit(true, false));
    let notes = rep.ecosystems[0].notes.join(" | ");
    assert!(notes.contains("installed versions are unknown"), "{notes}");
    assert!(notes.contains("npm audit skipped"), "{notes}");
    assert!(!mock.called().iter().any(|c| c.contains("audit")));
}

#[test]
fn python_and_cargo_outdated() {
    let d = tmp("multi");
    put(&d, "requirements.txt", "requests==2.31.0\nflask==3.0.0\nclick>=8\n");
    put(&d, "Cargo.toml", "[dependencies]\nserde = \"1.0\"\n");
    put(&d, "Cargo.lock", "[[package]]\nname = \"serde\"\nversion = \"1.0.150\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n");
    let mock = MockRunner::new()
        .on("pip index versions requests", CommandOutput::ok("requests (2.32.3)\n"))
        .on("pip index versions flask", CommandOutput::ok("flask (3.0.0)\n"))
        .on("cargo search serde --limit 1", CommandOutput::ok("serde = \"1.0.200\"\n"));
    let rep = scan_project(&mock, &d, &audit(false, false));
    let py = rep.ecosystems.iter().find(|e| e.kind == "python").unwrap();
    assert_eq!(py.outdated.len(), 1);
    assert_eq!(py.outdated[0].name, "requests");
    assert!(py.notes.iter().any(|n| n.contains("not pinned")));
    let cg = rep.ecosystems.iter().find(|e| e.kind == "cargo").unwrap();
    assert_eq!(cg.outdated.len(), 1);
    assert_eq!((cg.outdated[0].current.as_str(), cg.outdated[0].latest.as_str()), ("1.0.150", "1.0.200"));
    assert!(cg.notes.iter().any(|n| n.contains("OSV.dev")), "tells the user how to get Rust vulnerability data");
}

#[test]
fn same_advisory_from_two_sources_is_merged_keeping_severity() {
    let v = |src: &str, sev: Option<&str>| Vuln {
        package: "lodash".into(), version: "4.17.15".into(), id: "GHSA-35jh".into(), severity: sev.map(String::from),
        summary: None, fix: None, source: src.into(),
    };
    let mut all = vec![v("osv", None), v("npm audit", Some("high")), v("osv", None)];
    dedupe_vulns(&mut all);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].severity.as_deref(), Some("high"));
    assert_eq!(all[0].source, "npm audit");
}
