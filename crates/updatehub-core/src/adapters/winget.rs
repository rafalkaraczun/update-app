use crate::adapter::{run_ok, PackageAdapter};
use crate::exec::{CommandRunner, CommandSpec, UPGRADE_TIMEOUT};
use crate::model::{Outdated, Package};
use crate::versioning::classify;
use anyhow::{Context, Result};

pub struct Winget;
const ID: &str = "winget";

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub name: String,
    pub id: String,
    pub version: String,
    pub available: Option<String>,
    pub source: Option<String>,
}

/// Start offsets (in chars) of header columns; columns are separated by 2+ spaces.
fn column_starts(header: &[char]) -> Vec<usize> {
    let mut v = vec![];
    for i in 0..header.len() {
        let non_space = !header[i].is_whitespace();
        let boundary = i == 0
            || (header[i - 1].is_whitespace() && (i < 2 || header[i - 2].is_whitespace()));
        if non_space && boundary {
            v.push(i);
        }
    }
    v
}

fn slice(line: &[char], from: usize, to: Option<usize>) -> String {
    let end = to.unwrap_or(line.len()).min(line.len());
    if from >= end {
        return String::new();
    }
    line[from..end].iter().collect::<String>().trim().to_string()
}

fn clean_version(v: &str) -> String {
    v.trim_start_matches(['<', '>', '~', ' ']).trim().to_string()
}

fn looks_like_id(s: &str) -> bool {
    !s.is_empty() && !s.contains(' ')
}

/// Parses the fixed-width table printed by `winget list` / `winget upgrade`.
/// Header names are localized, so only positions are used.
pub fn parse_table(stdout: &str) -> Vec<Row> {
    // Progress spinners use \r: keep only what follows the last \r on each line.
    let lines: Vec<&str> = stdout
        .lines()
        .map(|l| l.rsplit('\r').next().unwrap_or(l))
        .collect();
    let sep = lines.iter().position(|l| {
        let t = l.trim();
        t.len() >= 10 && t.chars().all(|c| c == '-')
    });
    let Some(sep) = sep else { return vec![] };
    if sep == 0 {
        return vec![];
    }
    let header: Vec<char> = lines[sep - 1].chars().collect();
    let starts = column_starts(&header);
    if starts.len() < 3 {
        return vec![];
    }
    let mut rows = vec![];
    for l in &lines[sep + 1..] {
        if l.trim().is_empty() {
            break; // end of the first table; footer / second table is ignored
        }
        let chars: Vec<char> = l.chars().collect();
        let col = |i: usize| slice(&chars, starts[i], starts.get(i + 1).copied());
        let id = col(1);
        if chars.len() <= starts[1] || !looks_like_id(&id) {
            continue; // footer line such as "3 upgrades available."
        }
        let (available, source) = match starts.len() {
            n if n >= 5 => (Some(col(3)).filter(|s| !s.is_empty()), Some(col(4))),
            4 => (None, Some(col(3))),
            _ => (None, None),
        };
        rows.push(Row {
            name: col(0),
            id,
            version: clean_version(&col(2)),
            available: available.map(|a| clean_version(&a)),
            source: source.filter(|s| !s.is_empty()),
        });
    }
    rows
}

pub fn parse_outdated(stdout: &str) -> Vec<Outdated> {
    parse_table(stdout)
        .into_iter()
        .filter_map(|r| {
            let available = r.available?;
            if available.is_empty() || available == r.version {
                return None;
            }
            let informational = r.source.as_deref() == Some("msstore")
                || r.version.eq_ignore_ascii_case("unknown");
            Some(Outdated {
                adapter: ID.into(),
                id: r.id,
                name: r.name,
                change: classify(&r.version, &available),
                current: r.version,
                available,
                source: r.source,
                kind: None,
                informational,
            })
        })
        .collect()
}

impl PackageAdapter for Winget {
    fn id(&self) -> &'static str {
        ID
    }
    fn display_name(&self) -> &'static str {
        "winget"
    }
    fn supported_on_this_os(&self) -> bool {
        cfg!(windows)
    }
    fn checks_running_apps(&self) -> bool {
        true
    }
    fn is_available(&self, r: &dyn CommandRunner) -> bool {
        self.supported_on_this_os() && r.exists("winget")
    }

    fn list_installed(&self, r: &dyn CommandRunner) -> Result<Vec<Package>> {
        let out = run_ok(
            r,
            CommandSpec::new(
                ID,
                "winget",
                &["list", "--accept-source-agreements", "--disable-interactivity"],
            ),
        )?;
        Ok(parse_table(&out)
            .into_iter()
            .map(|r| Package {
                adapter: ID.into(),
                id: r.id,
                name: r.name,
                version: r.version,
                source: r.source,
            })
            .collect())
    }

    fn list_outdated(&self, r: &dyn CommandRunner) -> Result<Vec<Outdated>> {
        let out = r.run(&CommandSpec::new(
            ID,
            "winget",
            &["upgrade", "--accept-source-agreements", "--disable-interactivity"],
        ));
        if out.timed_out {
            anyhow::bail!("winget upgrade timed out");
        }
        let parsed = parse_outdated(&out.stdout);
        if parsed.is_empty() && !out.success() {
            anyhow::bail!("winget upgrade failed (exit {:?}): {}", out.exit_code, out.stderr.trim());
        }
        Ok(parsed)
    }

    fn upgrade_commands(&self, p: &Outdated) -> Vec<CommandSpec> {
        // Hash / signature verification is never disabled (no --ignore-security-hash).
        let mut args: Vec<String> = ["upgrade", "--id", &p.id, "--exact", "--version", &p.available]
            .iter()
            .map(|s| s.to_string())
            .collect();
        if let Some(src) = &p.source {
            args.push("--source".into());
            args.push(src.clone());
        }
        for a in ["--accept-package-agreements", "--accept-source-agreements", "--disable-interactivity"] {
            args.push(a.into());
        }
        vec![CommandSpec::args_owned(ID, "winget", args).with_timeout(UPGRADE_TIMEOUT)]
    }

    fn snapshot(&self, r: &dyn CommandRunner) -> Result<String> {
        let tmp = std::env::temp_dir().join(format!("updatehub-winget-{}.json", std::process::id()));
        let path = tmp.to_string_lossy().to_string();
        run_ok(
            r,
            CommandSpec::new(
                ID,
                "winget",
                &["export", "-o", &path, "--accept-source-agreements", "--disable-interactivity"],
            ),
        )?;
        let s = std::fs::read_to_string(&tmp).context("reading winget export")?;
        let _ = std::fs::remove_file(&tmp);
        Ok(s)
    }
}
