//! `PATH` for tools started by a GUI app.
//!
//! On macOS an app launched from Finder, the Dock or a LaunchAgent does not get the shell's
//! `PATH`: it sees only `/usr/bin:/bin:/usr/sbin:/sbin`. Homebrew (`/opt/homebrew/bin`), Rust
//! (`~/.cargo/bin`), nvm-managed Node, pipx and the like would all look "not installed". So the
//! user's login shell is asked for its `PATH` once, and a list of well-known tool folders is added
//! on top. Nothing else is read from the shell, and nothing here runs on Windows.

use std::path::Path;
use std::sync::OnceLock;

const START: &str = "__UH_PATH_START__";
const END: &str = "__UH_PATH_END__";

/// Folders where package managers put their tools, checked for existence before use.
pub fn well_known_dirs(home: Option<&Path>) -> Vec<String> {
    let mut v: Vec<String> = ["/opt/homebrew/bin", "/opt/homebrew/sbin", "/usr/local/bin", "/usr/local/sbin"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    if let Some(h) = home {
        for rel in [".cargo/bin", ".local/bin", ".pyenv/shims", ".volta/bin", ".bun/bin", "go/bin", ".dotnet/tools", ".composer/vendor/bin", ".config/composer/vendor/bin"] {
            v.push(h.join(rel).to_string_lossy().to_string());
        }
    }
    v
}

/// Extracts the value printed between the markers, ignoring any noise a shell startup file prints.
pub fn parse_marked_path(out: &str) -> Option<String> {
    let s = out.split(START).nth(1)?;
    let p = s.split(END).next()?.trim();
    (!p.is_empty() && !p.contains('\n')).then(|| p.to_string())
}

/// Merges `PATH` lists keeping the first occurrence of each entry (so earlier lists win).
/// Empty entries are dropped (an empty `PATH` entry would mean "current directory").
pub fn merge_path(lists: &[&str]) -> String {
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<&str> = vec![];
    for l in lists {
        for e in l.split(':') {
            if !e.is_empty() && seen.insert(e) {
                out.push(e);
            }
        }
    }
    out.join(":")
}

#[cfg(unix)]
fn login_shell_path() -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let shell = std::env::var("SHELL").ok().filter(|s| s.starts_with('/') && Path::new(s).exists()).unwrap_or_else(|| "/bin/zsh".into());
    // -i so that files like ~/.zshrc (where nvm and friends are set up) are read as well.
    let script = format!("printf '%s%s%s' '{START}' \"$PATH\" '{END}'");
    let mut child = Command::new(shell).args(["-ilc", &script]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() > Duration::from_secs(6) => {
                let _ = child.kill();
                let _ = child.wait();
                return None; // a slow or interactive shell startup must never hang UpdateHub
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => return None,
        }
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    parse_marked_path(&out)
}

/// Makes the tools a user normally has in their terminal visible to this process and its children.
/// Idempotent; does nothing on Windows.
pub fn ensure_tool_path() {
    #[cfg(unix)]
    {
        static DONE: OnceLock<()> = OnceLock::new();
        DONE.get_or_init(|| {
            let current = std::env::var("PATH").unwrap_or_default();
            let login = login_shell_path().unwrap_or_default();
            let home = dirs::home_dir();
            let known: Vec<String> = well_known_dirs(home.as_deref()).into_iter().filter(|d| Path::new(d).is_dir()).collect();
            let merged = merge_path(&[&login, &current, &known.join(":")]);
            if !merged.is_empty() {
                std::env::set_var("PATH", merged);
            }
        });
    }
    #[cfg(not(unix))]
    {
        static DONE: OnceLock<()> = OnceLock::new();
        DONE.get_or_init(|| {});
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marked_path_ignores_shell_noise() {
        let out = format!("Last login: today\nwelcome!\n{START}/opt/homebrew/bin:/usr/bin{END}\nbye\n");
        assert_eq!(parse_marked_path(&out).as_deref(), Some("/opt/homebrew/bin:/usr/bin"));
        assert_eq!(parse_marked_path("no markers"), None);
        assert_eq!(parse_marked_path(&format!("{START}{END}")), None);
        assert_eq!(parse_marked_path(&format!("{START}a\nb{END}")), None, "a multi-line value is not a PATH");
    }

    #[test]
    fn merge_keeps_first_occurrence_and_drops_empty_entries() {
        assert_eq!(merge_path(&["/a:/b", "/b:/c", "", "/d::/a"]), "/a:/b:/c:/d");
        assert_eq!(merge_path(&["", ""]), "");
    }

    #[test]
    fn well_known_dirs_cover_homebrew_on_both_architectures() {
        let d = well_known_dirs(Some(Path::new("/Users/x")));
        assert!(d.contains(&"/opt/homebrew/bin".to_string()), "Apple Silicon");
        assert!(d.contains(&"/usr/local/bin".to_string()), "Intel");
        let cargo = Path::new("/Users/x").join(".cargo/bin").to_string_lossy().to_string();
        assert!(d.contains(&cargo));
    }
}
