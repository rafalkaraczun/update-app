//! User data must survive new versions of UpdateHub.

use rusqlite::Connection;
use std::path::PathBuf;
use updatehub_core::backup::backup_if_needed;
use updatehub_core::config::Config;
use updatehub_core::history::History;

fn temp(tag: &str) -> PathBuf {
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("updatehub-test-{tag}-{}-{nonce}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn operations(db: &std::path::Path) -> usize {
    History::open(db).unwrap().recent_operations(100).unwrap().len()
}

#[test]
fn a_database_from_an_older_version_keeps_its_history() {
    let d = temp("old");
    let db = d.join("history.db");
    // The schema as it was before the version register existed.
    Connection::open(&db)
        .unwrap()
        .execute_batch(
            "CREATE TABLE operations(id INTEGER PRIMARY KEY AUTOINCREMENT, ts TEXT NOT NULL, adapter TEXT NOT NULL,
             package TEXT NOT NULL, from_version TEXT NOT NULL, to_version TEXT NOT NULL,
             origin TEXT NOT NULL, status TEXT NOT NULL, message TEXT NOT NULL, commands TEXT NOT NULL);
             INSERT INTO operations VALUES(1,'t','npm','x','1','2','manual','success','','');",
        )
        .unwrap();
    assert_eq!(operations(&db), 1);
    assert_eq!(operations(&db), 1, "opening again changes nothing");
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn settings_from_another_version_still_load() {
    let d = temp("cfg");
    let p = d.join("config.toml");
    std::fs::write(&p, "language = \"en\"\nsome_future_option = true\n").unwrap();
    let c = Config::load(&p).unwrap();
    assert_eq!(c.language, "en");
    c.save(&p).unwrap();
    assert_eq!(Config::load(&p).unwrap().language, "en");
    assert!(!d.join("config.toml.tmp").exists());
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_new_build_copies_the_data_first() {
    let d = temp("backup");
    let now = chrono::Local::now();
    let later = |s: i64| now + chrono::Duration::seconds(s);
    assert!(backup_if_needed(&d, "app", "v1", now).unwrap().is_none(), "nothing to copy on first start");

    History::open(&d.join("history.db")).unwrap().log_operation("npm", "x", "1", "2", "manual", "success", "", &[]);
    std::fs::write(d.join("config.toml"), "language = \"en\"\n").unwrap();

    let b = backup_if_needed(&d, "app", "v2", later(1)).unwrap().expect("new build");
    assert_eq!(operations(&b.join("history.db")), 1);
    assert!(b.join("config.toml").exists());
    assert!(backup_if_needed(&d, "app", "v2", later(2)).unwrap().is_none(), "same build, recent copy");
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn only_the_newest_copies_are_kept() {
    let d = temp("rotate");
    drop(History::open(&d.join("history.db")).unwrap());
    let now = chrono::Local::now();
    let mut last = None;
    for i in 0..13i64 {
        last = backup_if_needed(&d, "app", &format!("v{i}"), now + chrono::Duration::seconds(i)).unwrap();
    }
    let left = std::fs::read_dir(d.join("backups")).unwrap().flatten().filter(|e| e.path().is_dir()).count();
    assert_eq!(left, 10);
    assert!(last.unwrap().exists());
    std::fs::remove_dir_all(d).unwrap();
}
