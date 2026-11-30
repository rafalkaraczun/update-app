//! Detects whether the application behind a package is currently running, so that
//! upgrades skip it instead of killing it. The matching is heuristic (names/ids),
//! which is why a manual "run anyway" override exists. Processes are never killed.

use crate::exec::{CommandRunner, CommandSpec};
use crate::model::Outdated;
use serde::Deserialize;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Proc {
    /// Process name (Windows) or `.app` bundle name (macOS).
    #[serde(default)]
    pub n: String,
    /// Windows file description, e.g. "Google Chrome".
    #[serde(default)]
    pub d: String,
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

const WIN_SCRIPT: &str = "Get-Process | Where-Object {$_.Path} | ForEach-Object { [pscustomobject]@{n=$_.ProcessName; d=$_.Description} } | ConvertTo-Json -Compress";

pub fn parse_windows(json: &str) -> Vec<Proc> {
    let s = json.trim();
    if s.is_empty() {
        return vec![];
    }
    // ConvertTo-Json yields an object (not an array) for a single process.
    serde_json::from_str::<Vec<Proc>>(s)
        .or_else(|_| serde_json::from_str::<Proc>(s).map(|p| vec![p]))
        .unwrap_or_default()
}

/// `ps -axo comm=` lines such as `/Applications/Safari.app/Contents/MacOS/Safari`.
pub fn parse_ps(out: &str) -> Vec<Proc> {
    let mut v = vec![];
    for line in out.lines() {
        if let Some(end) = line.find(".app/") {
            let start = line[..end].rfind('/').map(|i| i + 1).unwrap_or(0);
            v.push(Proc { n: line[start..end].to_string(), d: String::new() });
        }
    }
    v.dedup_by(|a, b| a.n == b.n);
    v
}

/// The command used to list processes (public so tests can mock it exactly).
pub fn list_command() -> CommandSpec {
    if cfg!(windows) {
        CommandSpec::new("system", "powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", WIN_SCRIPT])
    } else {
        CommandSpec::new("system", "ps", &["-axo", "comm="])
    }
}

pub fn list(r: &dyn CommandRunner) -> Vec<Proc> {
    let o = r.run(&list_command());
    if !o.success() {
        return vec![];
    }
    if cfg!(windows) { parse_windows(&o.stdout) } else { parse_ps(&o.stdout) }
}

/// Name of the matching running process, if any.
pub fn running_match(pkg: &Outdated, procs: &[Proc]) -> Option<String> {
    let name = norm(&pkg.name);
    let segments: Vec<String> = pkg
        .id
        .split(['.', '-', '_', '/'])
        .map(norm)
        .filter(|s| s.len() >= 4)
        .collect();
    let id_all = norm(&pkg.id);
    for p in procs {
        let n = norm(&p.n);
        let d = norm(&p.d);
        let by_proc = n.len() >= 4 && (segments.contains(&n) || n == id_all || (name.len() >= 5 && n == name));
        let by_desc = d.len() >= 5 && name.contains(&d);
        if by_proc || by_desc {
            return Some(p.n.clone());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ChangeKind;

    fn pkg(id: &str, name: &str) -> Outdated {
        Outdated {
            adapter: "winget".into(), id: id.into(), name: name.into(), current: "1".into(),
            available: "2".into(), source: None, change: ChangeKind::Major, kind: None, informational: false,
        }
    }

    fn procs() -> Vec<Proc> {
        parse_windows(r#"[{"n":"chrome","d":"Google Chrome"},{"n":"Code","d":"Visual Studio Code"},{"n":"Docker Desktop","d":"Docker Desktop"},{"n":"svchost","d":"Host Process for Windows Services"}]"#)
    }

    #[test]
    fn matches_by_id_segment_description_and_name() {
        assert!(running_match(&pkg("Google.Chrome.EXE", "Google Chrome"), &procs()).is_some());
        assert!(running_match(&pkg("Microsoft.VisualStudioCode", "Microsoft Visual Studio Code (User)"), &procs()).is_some());
        assert!(running_match(&pkg("Docker.DockerDesktop", "Docker Desktop"), &procs()).is_some());
    }

    #[test]
    fn does_not_match_unrelated() {
        assert!(running_match(&pkg("Git.Git", "Git"), &procs()).is_none());
        assert!(running_match(&pkg("Mozilla.Firefox", "Mozilla Firefox"), &procs()).is_none());
    }

    #[test]
    fn single_process_object_and_empty() {
        assert_eq!(parse_windows(r#"{"n":"a","d":"b"}"#).len(), 1);
        assert!(parse_windows("").is_empty());
    }

    #[test]
    fn macos_bundles() {
        let p = parse_ps("/Applications/Safari.app/Contents/MacOS/Safari\n/usr/sbin/cfprefsd\n/Applications/Visual Studio Code.app/Contents/MacOS/Electron\n");
        assert_eq!(p.len(), 2);
        let mut cask = pkg("visual-studio-code", "visual-studio-code");
        cask.adapter = "brew".into();
        assert!(running_match(&cask, &p).is_some());
        assert!(running_match(&pkg("firefox", "firefox"), &p).is_none());
    }
}
