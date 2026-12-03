//! Audit log (SQLite): every command with time, exit code, stdout/stderr,
//! and every upgrade operation with version before/after.

use crate::exec::{CommandOutput, CommandSpec};
use anyhow::Result;
use rusqlite::{params, Connection};
use serde::Serialize;
use std::path::Path;
use std::sync::Mutex;

pub struct History {
    pub(crate) conn: Mutex<Connection>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CommandRecord {
    pub id: i64,
    pub ts: String,
    pub adapter: String,
    pub cmdline: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub duration_ms: i64,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct OperationRecord {
    pub id: i64,
    pub ts: String,
    pub adapter: String,
    pub package: String,
    pub from_version: String,
    pub to_version: String,
    pub origin: String,
    pub status: String,
    pub message: String,
    pub commands: String,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS commands(
  id INTEGER PRIMARY KEY AUTOINCREMENT, ts TEXT NOT NULL, adapter TEXT NOT NULL,
  cmdline TEXT NOT NULL, exit_code INTEGER, timed_out INTEGER NOT NULL,
  duration_ms INTEGER NOT NULL, stdout TEXT NOT NULL, stderr TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS operations(
  id INTEGER PRIMARY KEY AUTOINCREMENT, ts TEXT NOT NULL, adapter TEXT NOT NULL,
  package TEXT NOT NULL, from_version TEXT NOT NULL, to_version TEXT NOT NULL,
  origin TEXT NOT NULL, status TEXT NOT NULL, message TEXT NOT NULL, commands TEXT NOT NULL);
";

/// One quoted CSV cell.
pub(crate) fn csv_cell(s: &str) -> String {
    // A cell starting with = + - @ (or tab/CR) is run as a formula by Excel: prefix it.
    let guard = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { "'" } else { "" };
    format!("\"{guard}{}\"", s.replace('"', "\"\""))
}

const MAX_LOGGED: usize = 256 * 1024;

fn clip(s: &str) -> &str {
    let mut end = s.len().min(MAX_LOGGED);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn now() -> String {
    chrono::Local::now().to_rfc3339()
}

impl History {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(SCHEMA)?;
        conn.execute_batch(crate::ledger::SCHEMA)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    pub fn in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        conn.execute_batch(crate::ledger::SCHEMA)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    pub fn log_command(&self, spec: &CommandSpec, out: &CommandOutput) {
        let c = self.conn.lock().unwrap();
        let _ = c.execute(
            "INSERT INTO commands(ts,adapter,cmdline,exit_code,timed_out,duration_ms,stdout,stderr)
             VALUES(?,?,?,?,?,?,?,?)",
            params![
                now(), spec.adapter, spec.display(), out.exit_code, out.timed_out as i32,
                out.duration_ms as i64, clip(&out.stdout), clip(&out.stderr)
            ],
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn log_operation(
        &self, adapter: &str, package: &str, from: &str, to: &str, origin: &str,
        status: &str, message: &str, commands: &[String],
    ) {
        let c = self.conn.lock().unwrap();
        let _ = c.execute(
            "INSERT INTO operations(ts,adapter,package,from_version,to_version,origin,status,message,commands)
             VALUES(?,?,?,?,?,?,?,?,?)",
            params![now(), adapter, package, from, to, origin, status, message, commands.join("\n")],
        );
    }

    pub fn recent_operations(&self, limit: usize) -> Result<Vec<OperationRecord>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare(
            "SELECT id,ts,adapter,package,from_version,to_version,origin,status,message,commands
             FROM operations ORDER BY id DESC LIMIT ?",
        )?;
        let rows = st.query_map([limit as i64], |r| {
            Ok(OperationRecord {
                id: r.get(0)?, ts: r.get(1)?, adapter: r.get(2)?, package: r.get(3)?,
                from_version: r.get(4)?, to_version: r.get(5)?, origin: r.get(6)?,
                status: r.get(7)?, message: r.get(8)?, commands: r.get(9)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn get_operation(&self, id: i64) -> Result<Option<OperationRecord>> {
        Ok(self.recent_operations(100_000)?.into_iter().find(|o| o.id == id))
    }

    pub fn recent_commands(&self, limit: usize) -> Result<Vec<CommandRecord>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare(
            "SELECT id,ts,adapter,cmdline,exit_code,timed_out,duration_ms,stdout,stderr
             FROM commands ORDER BY id DESC LIMIT ?",
        )?;
        let rows = st.query_map([limit as i64], |r| {
            Ok(CommandRecord {
                id: r.get(0)?, ts: r.get(1)?, adapter: r.get(2)?, cmdline: r.get(3)?,
                exit_code: r.get(4)?, timed_out: r.get::<_, i32>(5)? != 0,
                duration_ms: r.get(6)?, stdout: r.get(7)?, stderr: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn operations_csv(&self, limit: usize) -> Result<String> {
        use csv_cell as esc;
        let mut out = String::from("ts,adapter,package,from,to,origin,status,message,commands\n");
        for o in self.recent_operations(limit)? {
            out.push_str(&[
                esc(&o.ts), esc(&o.adapter), esc(&o.package), esc(&o.from_version),
                esc(&o.to_version), esc(&o.origin), esc(&o.status), esc(&o.message), esc(&o.commands),
            ].join(","));
            out.push('\n');
        }
        Ok(out)
    }
}
