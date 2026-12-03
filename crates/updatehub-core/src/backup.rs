//! Safety copies of the user's data (history, version register, settings).
//!
//! The data folder is separate from the program folder, so reinstalling keeps it. These copies
//! cover the other risk: a new build that damages the data. A copy is made before a new build
//! opens the database for the first time, and otherwise once a week.

use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const KEEP: usize = 10;
const EVERY: Duration = Duration::from_secs(7 * 24 * 3600);

/// Changes whenever the program file changes, even if the version number was not raised.
pub fn build_fingerprint() -> (String, String) {
    let exe = std::env::current_exe().ok();
    let name = exe.as_ref().and_then(|p| p.file_stem()).map_or("updatehub".into(), |s| s.to_string_lossy().to_string());
    let meta = exe.and_then(|p| std::fs::metadata(p).ok());
    let len = meta.as_ref().map_or(0, |m| m.len());
    let modified = meta
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    (name, format!("{} {len} {modified}", env!("CARGO_PKG_VERSION")))
}

fn backups(root: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("backup-")))
        .collect();
    v.sort(); // the name starts with the timestamp
    v
}

/// Makes a copy if this build is new here or the latest copy is old. Returns the folder it made.
/// `program` separates the app from the command line tool, which share one data folder.
pub fn backup_if_needed(dir: &Path, program: &str, fingerprint: &str, now: chrono::DateTime<chrono::Local>) -> Result<Option<PathBuf>> {
    let db = dir.join("history.db");
    let root = dir.join("backups");
    let stamp = root.join(format!("build-{program}.txt"));
    let new_build = std::fs::read_to_string(&stamp).map_or(true, |s| s != fingerprint);
    if db.exists() {
        let latest_is_old = backups(&root)
            .last()
            .and_then(|p| std::fs::metadata(p).ok()?.modified().ok())
            .map_or(true, |t| t.elapsed().is_ok_and(|age| age > EVERY));
        if !new_build && !latest_is_old {
            return Ok(None);
        }
    } else {
        // First start ever: nothing to copy yet.
        std::fs::create_dir_all(&root)?;
        std::fs::write(&stamp, fingerprint)?;
        return Ok(None);
    }

    let target = root.join(format!("backup-{}", now.format("%Y%m%d-%H%M%S%3f")));
    std::fs::create_dir_all(&target)?;
    // VACUUM INTO gives a consistent copy even while another UpdateHub process is writing.
    let copy = target.join("history.db");
    Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .and_then(|c| c.execute("VACUUM INTO ?1", [copy.to_string_lossy()]))
        .with_context(|| format!("copying {}", db.display()))?;
    let config = dir.join("config.toml");
    if config.exists() {
        std::fs::copy(&config, target.join("config.toml"))?;
    }
    std::fs::write(&stamp, fingerprint)?;

    let all = backups(&root);
    for old in all.iter().take(all.len().saturating_sub(KEEP)) {
        let _ = std::fs::remove_dir_all(old);
    }
    Ok(Some(target))
}
