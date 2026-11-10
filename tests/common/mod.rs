//! Shared scratch-repository helpers. Tests here never change the working directory; the git environment is set once per binary.
#![allow(dead_code)]

use std::path::Path;
use std::process::Command;

/// Make git ignore the host's global and system config (hooksPath, gpgsign, identity).
pub fn isolate_git() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    // Every test calls this first, so no test thread reads the environment before it is set.
    ONCE.call_once(|| {
        // SAFETY: runs once, before any test body spawns a process or thread of its own.
        unsafe {
            std::env::set_var("GIT_CONFIG_GLOBAL", "/dev/null");
            std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
            std::env::set_var("GIT_TERMINAL_PROMPT", "0");
        }
    });
}

/// Run git in `dir`; panics with git's stderr on failure.
pub fn sh(dir: &Path, args: &[&str]) {
    let o = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}

/// `git init` on `main` with a test identity and signing off.
pub fn init_repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    sh(dir, &["init", "-q", "-b", "main"]);
    sh(dir, &["config", "user.email", "t@t"]);
    sh(dir, &["config", "user.name", "t"]);
    sh(dir, &["config", "commit.gpgsign", "false"]);
}

// ---- black-box helpers: run the built binaries as child processes ----

use std::process::Output;

pub const SESSION_START: &str = env!("CARGO_BIN_EXE_session-start");
pub const SESSION_SAVE: &str = env!("CARGO_BIN_EXE_session-save");

/// A child process of `bin` in `dir`, isolated from host git config and the real HOME.
/// HOME is the scratch dir itself so `--prune` and workspace discovery never touch the user's files.
pub fn cmd(bin: &str, dir: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(bin);
    c.args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("HOME", dir)
        .env("SESSION_SYNC_REPOS", "");
    c
}

/// Captured result of a child run.
pub struct Run {
    pub code: i32,
    pub out: String,
    pub err: String,
}

pub fn run(bin: &str, dir: &Path, args: &[&str]) -> Run {
    let o: Output = cmd(bin, dir, args).output().unwrap();
    Run {
        code: o.status.code().unwrap(),
        out: String::from_utf8_lossy(&o.stdout).into_owned(),
        err: String::from_utf8_lossy(&o.stderr).into_owned(),
    }
}

pub fn handoff(n: u32) -> String {
    format!("# Next Session Handoff\nSession: {n}\n\nBody line.\n")
}

/// A committed scratch repo on `main` with `notes/sessions/NEXT-SESSION.md` at `Session: 3`
/// and a `session-log.md`. No remote.
pub fn scratch_session_repo() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    init_repo(d);
    let s = d.join("notes/sessions");
    std::fs::create_dir_all(&s).unwrap();
    std::fs::write(s.join("NEXT-SESSION.md"), handoff(3)).unwrap();
    std::fs::write(
        s.join("session-log.md"),
        "# Session Log\n\n**Last context save:** Session 3 — x\n\n| # | Session | Date | File |\n|---|---|---|---|\n",
    )
    .unwrap();
    sh(d, &["add", "-A"]);
    sh(d, &["commit", "-q", "-m", "init"]);
    tmp
}

/// Commit everything currently in the work tree.
pub fn commit_all(d: &Path, msg: &str) {
    sh(d, &["add", "-A"]);
    sh(d, &["commit", "-q", "-m", msg]);
}
