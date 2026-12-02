//! Unused applications: GUI apps that have not been opened for a long time (default one year).
//! Read-only report. UpdateHub never uninstalls anything; it groups the candidates, shows how
//! confident the evidence is, and gives the command the user can run (or copy) themselves.
//!
//! Evidence:
//!  - Windows: the per-user "UserAssist" registry data (launches from Explorer / Start / shortcuts),
//!    matched to the Uninstall registry entries by install folder, icon path or name.
//!    Apps started some other way (services, command line, other launchers) can look unused,
//!    so apps with no evidence at all are reported in a separate, lower-confidence group.
//!  - macOS: Spotlight's `kMDItemLastUsedDate` for every `.app` in /Applications.

use crate::engine::Engine;
use crate::exec::{CommandRunner, CommandSpec};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const MAX_LAUNCH_GAP_YEAR: i32 = 2005; // earlier timestamps are an empty FILETIME, not a real launch

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct InstalledApp {
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub install_location: String,
    pub icon_path: String,
    pub uninstall: String,
    pub size_mb: Option<u64>,
    /// YYYY-MM-DD when known.
    pub install_date: Option<String>,
    /// Pre-computed by the macOS scanner (Spotlight); `None` on Windows (matched later).
    pub last_used: Option<DateTime<Utc>>,
    pub run_count: u32,
    pub has_evidence: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Evidence {
    pub path: String,
    pub count: u32,
    pub last: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UnusedApp {
    pub key: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub last_used: Option<String>,
    pub days_unused: Option<i64>,
    pub run_count: u32,
    pub size_mb: Option<u64>,
    pub install_date: Option<String>,
    /// The command to remove it, for the user to run themselves.
    pub uninstall_hint: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UnusedReport {
    pub threshold_days: u32,
    /// Evidence says: last opened longer ago than the threshold.
    pub unused: Vec<UnusedApp>,
    /// No evidence of any launch found (lower confidence: may be used in ways that are not tracked).
    pub no_data: Vec<UnusedApp>,
    /// Tools normally run from a terminal (Python, Node, Git, ...): launch tracking cannot see that use.
    pub cli_like: Vec<UnusedApp>,
    pub recent: usize,
    pub kept: usize,
    pub note: String,
}

pub fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

// --------------------------------------------------------------------------- Windows

pub fn installed_script() -> &'static str {
    "[Console]::OutputEncoding=[Text.Encoding]::UTF8\n$paths='HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*','HKLM:\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*','HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*'\n\
Get-ItemProperty $paths -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName } | ForEach-Object {\n\
 [pscustomobject]@{ n=[string]$_.DisplayName; v=[string]$_.DisplayVersion; p=[string]$_.Publisher; loc=[string]$_.InstallLocation; icon=[string]$_.DisplayIcon; un=[string]$_.UninstallString; sz=[int64]$_.EstimatedSize; sys=[int]$_.SystemComponent; parent=[string]$_.ParentKeyName; date=[string]$_.InstallDate }\n\
} | ConvertTo-Json -Compress"
}

pub fn userassist_script() -> &'static str {
    "[Console]::OutputEncoding=[Text.Encoding]::UTF8\n$map=@{'{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}'=${env:ProgramFiles(x86)};'{6D809377-6AF0-444B-8957-A3773F02200E}'=$env:ProgramFiles;'{905E63B6-C1BF-494E-B29C-65B732D3D21A}'=$env:ProgramFiles;'{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}'=\"$env:windir\\System32\";'{F38BF404-1D43-42F2-9305-67DE0B28FC23}'=$env:windir;'{5E6C858F-0E22-4760-9AFE-EA3317B67173}'=$env:USERPROFILE;'{F1B32785-6FBA-4FCF-9D55-7B8E7F157091}'=$env:LOCALAPPDATA;'{3EB685DB-65F9-4CF6-A03A-E3EF65729F3D}'=$env:APPDATA;'{A77F5D77-2E2B-44C3-A6A2-ABA601054A51}'=\"$env:APPDATA\\Microsoft\\Windows\\Start Menu\\Programs\";'{0139D44E-6AFE-49F2-8690-3DAFCAE6FFB8}'=\"$env:ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\"}\n\
function Rot13([string]$s){ -join ($s.ToCharArray() | ForEach-Object { $c=[int]$_; if($c -ge 65 -and $c -le 90){[char]((($c-65+13)%26)+65)} elseif($c -ge 97 -and $c -le 122){[char]((($c-97+13)%26)+97)} else {[char]$c} }) }\n\
$out = foreach($g in '{CEBFF5CD-ACE2-4F4F-9178-9926F41749EA}','{F4E57C4B-2036-45F0-A9AB-443BCFE33D9F}'){\n\
 $k=\"HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\UserAssist\\$g\\Count\"\n\
 if(Test-Path $k){ $key=Get-Item $k; foreach($n in $key.GetValueNames()){ $b=$key.GetValue($n)\n\
  if($b -is [byte[]] -and $b.Length -ge 68){ $p=Rot13 $n; foreach($id in $map.Keys){ if($map[$id] -and $p.StartsWith($id)){ $p=$map[$id]+$p.Substring($id.Length); break } }\n\
   $ft=[BitConverter]::ToInt64($b,60); $last=$null; if($ft -gt 0){ $last=[DateTime]::FromFileTimeUtc($ft).ToString('o') }\n\
   [pscustomobject]@{ p=[string]$p; c=[BitConverter]::ToInt32($b,4); l=[string]$last } } } } }\n\
$out | ConvertTo-Json -Compress"
}

#[derive(Deserialize)]
struct RawApp {
    #[serde(default)]
    n: String,
    #[serde(default)]
    v: String,
    #[serde(default)]
    p: String,
    #[serde(default)]
    loc: String,
    #[serde(default)]
    icon: String,
    #[serde(default)]
    un: String,
    #[serde(default)]
    sz: i64,
    #[serde(default)]
    sys: i64,
    #[serde(default)]
    parent: String,
    #[serde(default)]
    date: String,
}

fn parse_list<T: for<'a> Deserialize<'a>>(json: &str) -> Vec<T> {
    let t = json.trim().trim_start_matches('\u{feff}');
    if t.is_empty() {
        return vec![];
    }
    // ConvertTo-Json: a single object is not wrapped in an array.
    serde_json::from_str::<Vec<T>>(t).or_else(|_| serde_json::from_str::<T>(t).map(|x| vec![x])).unwrap_or_default()
}

fn ymd(s: &str) -> Option<String> {
    let d = NaiveDate::parse_from_str(s.trim(), "%Y%m%d").ok()?;
    Some(d.format("%Y-%m-%d").to_string())
}

/// Components that are installed but are not "opened": updates, runtimes, drivers, SDKs...
pub fn is_component(a: &InstalledApp) -> bool {
    let n = a.name.to_lowercase();
    ["redistributable", "runtime", "hosting bundle", "sdk", "webview2", "update for", "hotfix", "security update", "driver", "language pack", "visual c++", "targeting pack", "apphost", ".net host", ".net core", "build tools", "vcredist", "service pack", "windows software development"]
        .iter()
        .any(|k| n.contains(k))
}

pub fn parse_installed_windows(json: &str) -> Vec<InstalledApp> {
    let mut seen = std::collections::BTreeSet::new();
    parse_list::<RawApp>(json)
        .into_iter()
        .filter(|r| r.sys == 0 && r.parent.is_empty() && !r.n.trim().is_empty())
        .filter(|r| seen.insert((norm(&r.n), r.v.clone())))
        .map(|r| InstalledApp {
            name: r.n.trim().to_string(),
            version: r.v,
            publisher: r.p,
            install_location: r.loc,
            icon_path: r.icon,
            uninstall: r.un,
            size_mb: (r.sz > 0).then_some((r.sz as u64) / 1024),
            install_date: ymd(&r.date),
            ..Default::default()
        })
        .collect()
}

#[derive(Deserialize)]
struct RawEv {
    #[serde(default)]
    p: String,
    #[serde(default)]
    c: i64,
    #[serde(default)]
    l: String,
}

pub fn parse_userassist(json: &str) -> Vec<Evidence> {
    parse_list::<RawEv>(json)
        .into_iter()
        .map(|e| {
            let last = DateTime::parse_from_rfc3339(e.l.trim()).ok().map(|d| d.with_timezone(&Utc)).filter(|d| {
                use chrono::Datelike;
                d.year() >= MAX_LAUNCH_GAP_YEAR
            });
            Evidence { path: e.p, count: e.c.max(0) as u32, last }
        })
        .collect()
}

fn clean_path(p: &str) -> String {
    let p = p.trim().trim_matches('"');
    let p = p.split(',').next().unwrap_or(p); // DisplayIcon: "C:\x\a.exe",0
    p.trim().trim_matches('"').replace('/', "\\").to_lowercase()
}

/// Developer tools / runtimes that are mostly started from a terminal or by other programs.
pub fn looks_cli(name: &str) -> bool {
    let n = name.to_lowercase();
    ["python", "node.js", "nodejs", "git ", "git for windows", "java", "jdk", "jre", "rustup", "rust ", "golang", "go programming", "cmake", "msys2", "cygwin", "mingw", "ruby", "perl", "openssh", "nmap", "npcap", "winget", "chocolatey", "scoop", "mamba", "miniconda", "anaconda", "llvm", "gnu ", "ffmpeg", "curl", "powershell"]
        .iter()
        .any(|k| n == k.trim() || n.contains(k))
}

const GENERIC: &[&str] = &["setup", "install", "installer", "uninstall", "uninst", "update", "updater", "launcher", "helper", "service", "agent", "crashreporter", "unins000", "config"];

/// Evidence that belongs to `app`: (latest launch, total launch count, any evidence found).
pub fn match_evidence(app: &InstalledApp, ev: &[Evidence]) -> (Option<DateTime<Utc>>, u32, bool) {
    let loc = clean_path(&app.install_location);
    let loc = loc.trim_end_matches('\\').to_string();
    let icon = clean_path(&app.icon_path);
    let name = norm(&app.name);
    let (mut last, mut count, mut found) = (None::<DateTime<Utc>>, 0u32, false);
    for e in ev {
        let p = clean_path(&e.path);
        // Windows paths must split on `\` even when this code runs on macOS/Linux (Path would not).
        let file = p.rsplit(['\\', '/']).next().unwrap_or("");
        let base = norm(file.rsplit_once('.').map_or(file, |(stem, _)| stem));
        let by_loc = loc.len() > 6 && (p == loc || p.starts_with(&format!("{loc}\\")));
        let by_icon = !icon.is_empty() && icon.ends_with(".exe") && p == icon;
        let by_name = base.len() >= 5 && !GENERIC.contains(&base.as_str()) && name.contains(&base);
        if by_loc || by_icon || by_name {
            found = true;
            count += e.count;
            if let Some(l) = e.last {
                last = Some(last.map_or(l, |x| x.max(l)));
            }
        }
    }
    (last, count, found)
}

// --------------------------------------------------------------------------- macOS

/// `mdls` output for one app. `kMDItemLastUsedDate = 2025-03-01 10:00:00 +0000` or `(null)`.
pub fn parse_mdls(out: &str) -> (Option<DateTime<Utc>>, u32, Option<u64>, String) {
    let (mut last, mut count, mut size, mut ver) = (None, 0u32, None, String::new());
    for l in out.lines() {
        let Some((k, v)) = l.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim().trim_matches('"'));
        if v == "(null)" {
            continue;
        }
        match k {
            "kMDItemLastUsedDate" => {
                last = DateTime::parse_from_str(v, "%Y-%m-%d %H:%M:%S %z").ok().map(|d| d.with_timezone(&Utc));
            }
            "kMDItemUseCount" => count = v.parse().unwrap_or(0),
            "kMDItemFSSize" => size = v.parse::<u64>().ok().map(|b| b / (1024 * 1024)),
            "kMDItemVersion" => ver = v.to_string(),
            _ => {}
        }
    }
    (last, count, size, ver)
}

pub(crate) fn mac_inventory(r: &dyn CommandRunner) -> Vec<InstalledApp> {
    let mut dirs: Vec<PathBuf> = vec![PathBuf::from("/Applications")];
    if let Some(h) = dirs::home_dir() {
        dirs.push(h.join("Applications"));
    }
    let mut apps = vec![];
    for d in dirs {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "app") {
                apps.push(p);
            }
        }
    }
    apps.sort();
    apps.into_iter()
        .map(|p| {
            let o = r.run(&CommandSpec::new("usage", "mdls", &[
                "-name", "kMDItemLastUsedDate", "-name", "kMDItemUseCount", "-name", "kMDItemFSSize", "-name", "kMDItemVersion",
                &p.to_string_lossy(),
            ]));
            let (last, count, size, ver) = if o.success() { parse_mdls(&o.stdout) } else { (None, 0, None, String::new()) };
            InstalledApp {
                name: p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
                version: ver,
                install_location: p.to_string_lossy().to_string(),
                size_mb: size,
                last_used: last,
                run_count: count,
                has_evidence: last.is_some(),
                ..Default::default()
            }
        })
        .collect()
}

// --------------------------------------------------------------------------- classification

pub(crate) fn run_script(r: &dyn CommandRunner, script: &str, tag: &str) -> Option<String> {
    let path = script_path(tag);
    std::fs::write(&path, script).ok()?;
    let o = r.run(
        &CommandSpec::new("usage", "powershell.exe", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", &path.to_string_lossy()])
            .with_timeout(std::time::Duration::from_secs(120)),
    );
    let _ = std::fs::remove_file(&path);
    o.success().then_some(o.stdout)
}

pub fn script_path(tag: &str) -> PathBuf {
    // Unpredictable name: another process cannot guess it and plant a file there first.
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    std::env::temp_dir().join(format!("updatehub-usage-{}-{}-{:x}.ps1", std::process::id(), tag, nonce))
}

/// Characters that are safe in a copied command line without quoting.
pub fn plain_name(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+' | '@'))
}

/// The hint is text the user may paste into a terminal, and the id comes from installed-app data.
/// Anything that could break out of the quotes (or run a second command) gets a plain instruction.
pub fn hint_winget(id: &str) -> String {
    if plain_name(id) && !id.starts_with('-') {
        format!("winget uninstall --id {id}")
    } else if id.chars().any(|c| c.is_control() || matches!(c, '"' | '`' | '$' | '&' | '|' | ';' | '<' | '>' | '%' | '^' | '\'')) || id.starts_with('-') {
        "Settings -> Apps -> Installed apps -> Uninstall".to_string()
    } else {
        format!("winget uninstall --id \"{id}\"")
    }
}

/// Pure classification, so it can be tested without a system.
pub fn classify(
    apps: Vec<InstalledApp>,
    ev: &[Evidence],
    now: DateTime<Utc>,
    threshold_days: u32,
    keep: &[String],
    hints: &dyn Fn(&InstalledApp) -> String,
) -> UnusedReport {
    let (mut unused, mut no_data, mut cli_like, mut recent, mut kept) = (vec![], vec![], vec![], 0usize, 0usize);
    for a in apps {
        if is_component(&a) {
            continue;
        }
        if keep.iter().any(|k| *k == norm(&a.name)) {
            kept += 1;
            continue;
        }
        let (last, count, found) = if a.has_evidence || a.last_used.is_some() {
            (a.last_used, a.run_count, a.last_used.is_some())
        } else {
            match_evidence(&a, ev)
        };
        let days = last.map(|l| (now - l).num_days());
        let item = |days: Option<i64>| UnusedApp {
            key: norm(&a.name),
            name: a.name.clone(),
            version: a.version.clone(),
            publisher: a.publisher.clone(),
            last_used: last.map(|l| l.format("%Y-%m-%d").to_string()),
            days_unused: days,
            run_count: if found { count.max(a.run_count) } else { 0 }, // 0 = unknown (Windows often records 0)
            size_mb: a.size_mb,
            install_date: a.install_date.clone(),
            uninstall_hint: hints(&a),
        };
        match days {
            Some(d) if d >= i64::from(threshold_days) => {
                if looks_cli(&a.name) { cli_like.push(item(Some(d))) } else { unused.push(item(Some(d))) }
            }
            Some(_) => recent += 1,
            None => {
                // Never seen launching. Recently installed apps are not suspicious yet.
                let new = a
                    .install_date
                    .as_deref()
                    .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
                    .is_some_and(|d| (now.date_naive() - d).num_days() < i64::from(threshold_days));
                if new {
                    recent += 1;
                } else if looks_cli(&a.name) {
                    cli_like.push(item(None));
                } else {
                    no_data.push(item(None));
                }
            }
        }
    }
    unused.sort_by(|a, b| b.days_unused.cmp(&a.days_unused));
    no_data.sort_by(|a, b| b.size_mb.cmp(&a.size_mb));
    cli_like.sort_by(|a, b| b.size_mb.cmp(&a.size_mb));
    UnusedReport {
        threshold_days,
        unused,
        no_data,
        cli_like,
        recent,
        kept,
        note: if cfg!(windows) {
            "Windows records launches from Explorer, Start and shortcuts. Apps started in other ways (services, command line, other launchers) can look unused or have no data.".into()
        } else {
            "Based on Spotlight's last-used date; requires Spotlight indexing to be on.".into()
        },
    }
}

impl Engine {
    /// Read-only report of apps not opened for `threshold_days`. Nothing is uninstalled.
    pub fn unused_apps(&self, threshold_days: u32) -> UnusedReport {
        let r = self.runner.as_ref();
        let cfg = self.config();
        let (apps, ev) = if cfg!(windows) {
            let apps = run_script(r, installed_script(), "apps").map(|j| parse_installed_windows(&j)).unwrap_or_default();
            let ev = run_script(r, userassist_script(), "ua").map(|j| parse_userassist(&j)).unwrap_or_default();
            (apps, ev)
        } else {
            (mac_inventory(r), vec![])
        };
        // Uninstall hints from the package managers that know the app.
        let winget_ids: Vec<(String, String)> = if cfg!(windows) {
            self.adapter("winget")
                .and_then(|a| a.list_installed(r).ok())
                .unwrap_or_default()
                .into_iter()
                .map(|p| (norm(&p.name), p.id))
                .collect()
        } else {
            vec![]
        };
        let casks: Vec<String> = if cfg!(target_os = "macos") {
            r.run(&CommandSpec::new("usage", "brew", &["list", "--cask"])).stdout.lines().map(|l| l.trim().to_string()).collect()
        } else {
            vec![]
        };
        let hints = move |a: &InstalledApp| -> String {
            if cfg!(windows) {
                if let Some((_, id)) = winget_ids.iter().find(|(n, _)| *n == norm(&a.name)) {
                    return hint_winget(id);
                }
                a.uninstall.clone()
            } else if let Some(c) = casks.iter().find(|c| norm(c) == norm(&a.name) && plain_name(c)) {
                format!("brew uninstall --cask {c}")
            } else {
                format!("Move to Trash: {}", a.install_location)
            }
        };
        classify(apps, &ev, Utc::now(), threshold_days, &cfg.unused.keep, &hints)
    }
}
