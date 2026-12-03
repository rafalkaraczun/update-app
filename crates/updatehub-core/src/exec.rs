//! Command execution layer. Every external command goes through `CommandRunner`:
//! real runs have a timeout and are logged; tests use `MockRunner`.

use crate::history::History;
use std::collections::HashMap;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);
pub const UPGRADE_TIMEOUT: Duration = Duration::from_secs(1800);
/// Generous, because a silently cut package list would look like removed software.
const MAX_CAPTURE: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct CommandSpec {
    pub adapter: String,
    pub program: String,
    pub args: Vec<String>,
    pub timeout: Duration,
    /// Working directory (used for read-only project scans).
    pub cwd: Option<std::path::PathBuf>,
}

impl CommandSpec {
    pub fn new(adapter: &str, program: &str, args: &[&str]) -> Self {
        Self {
            adapter: adapter.into(),
            program: program.into(),
            args: args.iter().map(|s| s.to_string()).collect(),
            timeout: DEFAULT_TIMEOUT,
            cwd: None,
        }
    }
    pub fn args_owned(adapter: &str, program: &str, args: Vec<String>) -> Self {
        Self { adapter: adapter.into(), program: program.into(), args, timeout: DEFAULT_TIMEOUT, cwd: None }
    }
    pub fn with_timeout(mut self, t: Duration) -> Self {
        self.timeout = t;
        self
    }
    pub fn in_dir(mut self, dir: &std::path::Path) -> Self {
        self.cwd = Some(dir.to_path_buf());
        self
    }
    /// Human-readable command line (used by dry-run, logs and mock lookup).
    pub fn display(&self) -> String {
        let mut s = self.program.clone();
        for a in &self.args {
            s.push(' ');
            if a.contains(' ') {
                s.push('"');
                s.push_str(a);
                s.push('"');
            } else {
                s.push_str(a);
            }
        }
        s
    }
}

#[derive(Debug, Clone, Default)]
pub struct CommandOutput {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub duration_ms: u64,
}

impl CommandOutput {
    pub fn ok(stdout: &str) -> Self {
        Self { exit_code: Some(0), stdout: stdout.into(), ..Default::default() }
    }
    pub fn success(&self) -> bool {
        self.exit_code == Some(0) && !self.timed_out
    }
}

pub trait CommandRunner: Send + Sync {
    fn run(&self, spec: &CommandSpec) -> CommandOutput;
    /// Is the program resolvable on PATH?
    fn exists(&self, program: &str) -> bool;
}

pub struct RealRunner;

fn read_capped(mut r: impl Read) -> (String, bool) {
    let mut truncated = false;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match r.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if buf.len() < MAX_CAPTURE {
                    buf.extend_from_slice(&chunk[..n]);
                } else {
                    truncated = true;
                }
            }
        }
    }
    (String::from_utf8_lossy(&buf).into_owned(), truncated)
}

impl CommandRunner for RealRunner {
    fn exists(&self, program: &str) -> bool {
        which::which(program).is_ok()
    }

    fn run(&self, spec: &CommandSpec) -> CommandOutput {
        let start = Instant::now();
        let path = match which::which(&spec.program) {
            Ok(p) => p,
            Err(_) => {
                return CommandOutput {
                    stderr: format!("program not found: {}", spec.program),
                    ..Default::default()
                }
            }
        };
        let mut cmd = Command::new(path);
        cmd.args(&spec.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("NO_COLOR", "1")
            .env("CI", "1");
        if let Some(d) = &spec.cwd {
            cmd.current_dir(d);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                return CommandOutput { stderr: format!("spawn failed: {e}"), ..Default::default() }
            }
        };
        let out_h = child.stdout.take().map(|s| std::thread::spawn(move || read_capped(s)));
        let err_h = child.stderr.take().map(|s| std::thread::spawn(move || read_capped(s)));
        let mut timed_out = false;
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break Some(st),
                Ok(None) => {
                    if start.elapsed() > spec.timeout {
                        timed_out = true;
                        let _ = child.kill();
                        let _ = child.wait();
                        break None;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(_) => break None,
            }
        };
        let (stdout, cut) = out_h.map(|h| h.join().unwrap_or_default()).unwrap_or_default();
        let (mut stderr, _) = err_h.map(|h| h.join().unwrap_or_default()).unwrap_or_default();
        if cut {
            stderr.push_str("\noutput too large, treated as failed");
        }
        CommandOutput {
            // Incomplete output must not pass as a result.
            exit_code: if cut { None } else { status.and_then(|s| s.code()) },
            stdout,
            stderr,
            timed_out,
            duration_ms: start.elapsed().as_millis() as u64,
        }
    }
}

/// Wraps a runner and writes every command to the audit log.
pub struct LoggedRunner {
    pub inner: Arc<dyn CommandRunner>,
    pub history: Arc<History>,
}

impl CommandRunner for LoggedRunner {
    fn exists(&self, program: &str) -> bool {
        self.inner.exists(program)
    }
    fn run(&self, spec: &CommandSpec) -> CommandOutput {
        let out = self.inner.run(spec);
        self.history.log_command(spec, &out);
        out
    }
}

/// Test double: maps a command line to a canned output. Unknown commands fail loudly.
#[derive(Default)]
pub struct MockRunner {
    responses: Mutex<HashMap<String, CommandOutput>>,
    pub calls: Mutex<Vec<String>>,
    missing: Mutex<Vec<String>>,
}

impl MockRunner {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn on(self, cmdline: &str, out: CommandOutput) -> Self {
        self.responses.lock().unwrap().insert(cmdline.into(), out);
        self
    }
    pub fn without(self, program: &str) -> Self {
        self.missing.lock().unwrap().push(program.into());
        self
    }
    pub fn called(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl CommandRunner for MockRunner {
    fn exists(&self, program: &str) -> bool {
        !self.missing.lock().unwrap().iter().any(|m| m == program)
    }
    fn run(&self, spec: &CommandSpec) -> CommandOutput {
        let line = spec.display();
        self.calls.lock().unwrap().push(line.clone());
        self.responses.lock().unwrap().get(&line).cloned().unwrap_or(CommandOutput {
            stderr: format!("MockRunner: no response for `{line}`"),
            ..Default::default()
        })
    }
}
