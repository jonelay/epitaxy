//! Shared plumbing for `epitaxy start` and `epitaxy save`: git access, the session-number
//! rule and the filename parsers. Everything derivable from git and `notes/sessions/` lives
//! here so the binary stays thin and the model writes only what needs judgment.
//!
//! This library is internal to the session tools, not a stable API: its items change with the
//! binary and are not published (`publish = false`).

#![warn(missing_docs)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub mod lattice;
pub mod render;
pub mod save;
pub mod start;
pub mod worktrees;

/// Session-record directory, relative to the repository root.
pub const SD: &str = "notes/sessions";
/// The handoff file; line 2 is `Session: NN`, the number of the session that last saved it.
pub const NEXT: &str = "notes/sessions/NEXT-SESSION.md";

/// Why a command did not complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fail {
    /// A precondition was not met; nothing was changed (exit 1).
    Refused(String),
    /// Something broke: git, the filesystem or the environment (exit 2).
    Failed(String),
}

impl Fail {
    /// The process exit code: 1 for [`Fail::Refused`], 2 for [`Fail::Failed`].
    ///
    /// # Examples
    ///
    /// ```
    /// use epitaxy::Fail;
    /// assert_eq!(Fail::Refused("no".into()).code(), 1);
    /// assert_eq!(Fail::Failed("git".into()).code(), 2);
    /// ```
    pub fn code(&self) -> i32 {
        match self {
            Fail::Refused(_) => 1,
            Fail::Failed(_) => 2,
        }
    }
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Fail::Refused(m) | Fail::Failed(m)) = self;
        f.write_str(m)
    }
}

impl std::error::Error for Fail {}

impl From<String> for Fail {
    /// A bare message is a breakage ([`Fail::Failed`]).
    fn from(m: String) -> Self {
        Fail::Failed(m)
    }
}

impl From<std::io::Error> for Fail {
    /// A filesystem error is a breakage ([`Fail::Failed`]).
    fn from(e: std::io::Error) -> Self {
        Fail::Failed(e.to_string())
    }
}

/// Git variables that name a repository, index or object store. Inherited (say, from a git hook)
/// they would point every `git -C <dir>` call at the wrong repository, so child processes lose them.
pub(crate) const GIT_LOCATION_VARS: [&str; 9] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_QUARANTINE_PATH",
];

/// A command with the inherited repository-location `GIT_*` variables removed and prompts off.
fn clean_cmd(prog: &str) -> Command {
    let mut c = Command::new(prog);
    for v in GIT_LOCATION_VARS {
        c.env_remove(v);
    }
    c.env("GIT_TERMINAL_PROMPT", "0");
    c
}

/// Read a text file, replacing invalid UTF-8 with U+FFFD, so a stray byte does not make a file
/// that exists look missing.
pub(crate) fn read_lossy(p: impl AsRef<Path>) -> std::io::Result<String> {
    std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// Run a program in `dir` (the current directory when `None`) and return its trimmed stdout,
/// or `None` if it fails to start or exits nonzero.
fn run_in(prog: &str, args: &[&str], dir: Option<&Path>) -> Option<String> {
    let mut c = clean_cmd(prog);
    c.args(args).stdin(Stdio::null()).stderr(Stdio::null());
    if let Some(d) = dir {
        c.current_dir(d);
    }
    let out = c.output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

/// Run a program and return its trimmed stdout, or `None` if it fails to start or exits nonzero.
pub(crate) fn run(prog: &str, args: &[&str]) -> Option<String> {
    run_in(prog, args, None)
}

/// Like [`run`] in `dir`, but a failure carries the last lines of stderr (stdout if stderr is empty).
fn run_res_in(prog: &str, args: &[&str], dir: Option<&Path>) -> Result<String, String> {
    let mut c = clean_cmd(prog);
    c.args(args).stdin(Stdio::null());
    if let Some(d) = dir {
        c.current_dir(d);
    }
    let out = c.output().map_err(|e| format!("{prog}: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string());
    }
    let mut text = String::from_utf8_lossy(&out.stderr).trim_end().to_string();
    if text.is_empty() {
        text = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
    }
    let lines: Vec<&str> = text.lines().collect();
    let tail = lines[lines.len().saturating_sub(8)..].join("\n");
    Err(format!(
        "{prog} {} failed ({}):\n{tail}",
        args.first().unwrap_or(&""),
        out.status
    ))
}

/// The git arguments for a branch status line. `status.aheadBehind=true` is forced: with it off
/// git prints `[different]` in place of `[ahead N, behind M]`, and the flags read the counts.
pub(crate) const STATUS_SB: [&str; 4] = ["-c", "status.aheadBehind=true", "status", "-sb"];

/// Seconds one `git fetch` may take ([`Repo::fetch`]).
const FETCH_SECS: u64 = 20;
/// Bytes kept of each fetch stream: only the last lines of an error are ever shown.
const FETCH_BYTES: usize = 16 * 1024;

/// How a [`run_bounded`] child ended.
#[derive(Debug)]
pub(crate) enum End {
    /// It could not be started (or, rarely, not waited for); the text is the OS error.
    NotStarted(String),
    /// It exited by itself, with this status.
    Exited(std::process::ExitStatus),
    /// It was still running at the deadline and was killed.
    TimedOut,
}

/// Which end of an over-long stream [`run_bounded`] keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Keep {
    /// The first bytes (a report read from its top).
    Head,
    /// The last bytes (an error or summary printed at the end).
    Tail,
}

/// One captured stream of a [`run_bounded`] child.
#[derive(Debug, Default)]
pub(crate) struct Captured {
    /// The kept bytes as text; invalid UTF-8 (also a character split by the cap) is U+FFFD.
    pub(crate) text: String,
    /// Whether bytes were dropped because the stream was longer than the cap.
    pub(crate) cut: bool,
    /// Whether the stream had not reached end-of-file when the wait for it ended: a process the
    /// child left behind still held it open, so more could have followed `text`. A reader
    /// treats this as it treats `cut`: the text is not the whole output.
    pub(crate) incomplete: bool,
    /// Whether the kept bytes were not valid UTF-8, so `text` holds U+FFFD in their place (a
    /// character split by the cap counts). A reader that needs the exact text refuses it.
    pub(crate) lossy: bool,
}

/// The result of [`run_bounded`].
#[derive(Debug)]
pub(crate) struct Ran {
    /// How the child ended.
    pub(crate) end: End,
    /// Its standard output, capped.
    pub(crate) stdout: Captured,
    /// Its standard error, capped.
    pub(crate) stderr: Captured,
}

/// How long [`run_bounded`] waits for a pipe to reach end-of-file once the child is gone. A
/// direct child's pipes close with it; only a process it left behind keeps one open this long,
/// and the stream is then marked [`Captured::incomplete`].
const PIPE_GRACE: std::time::Duration = std::time::Duration::from_millis(500);

/// The stored bytes of one pipe with whether any were dropped, shared with its reader thread.
type Stored = std::sync::Arc<std::sync::Mutex<(Vec<u8>, bool)>>;
/// What [`drain`] hands back: the store, and a channel that yields or closes at end-of-file.
type Reader = (Stored, std::sync::mpsc::Receiver<()>);

/// Read `pipe` to its end on a detached thread, storing at most `cap` bytes (twice that,
/// transiently, for [`Keep::Tail`]) and discarding the rest so the writer never blocks.
fn drain(pipe: Option<impl std::io::Read + Send + 'static>, cap: usize, keep: Keep) -> Reader {
    let shared = std::sync::Arc::new(std::sync::Mutex::new((Vec::new(), false)));
    let (tx, done) = std::sync::mpsc::channel();
    let Some(mut pipe) = pipe else {
        return (shared, done); // `tx` drops here: the stream counts as finished.
    };
    let buf = std::sync::Arc::clone(&shared);
    std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        loop {
            let n = match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            let mut g = buf
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match keep {
                Keep::Head => {
                    let room = cap.saturating_sub(g.0.len()).min(n);
                    g.0.extend_from_slice(&chunk[..room]);
                    g.1 |= room < n;
                }
                Keep::Tail => {
                    g.0.extend_from_slice(&chunk[..n]);
                    if g.0.len() > cap.saturating_mul(2) {
                        let drop = g.0.len() - cap;
                        g.0.drain(..drop);
                        g.1 = true;
                    }
                }
            }
        }
        let _ = tx.send(());
    });
    (shared, done)
}

/// Run `cmd` to its end or to `deadline`, whichever comes first, keeping at most `cap` bytes of
/// each of stdout and stderr (the end `keep` names). The one way the session tools run a
/// program that may hang or flood; no external `timeout` program is involved.
///
/// The child gets a null stdin. Each pipe is read on its own thread, past the cap too, so a
/// chatty child is never blocked and memory stays bounded.
///
/// The child is started as the leader of a new process group. At the deadline the whole group
/// is killed (`SIGKILL`, which cannot be ignored), so the processes the child started die with
/// it (a shell script's commands, an adapter under `latt`, ssh under `git fetch`), and
/// [`End::TimedOut`] is returned. See [`kill_group`] for how, and for what escapes it.
///
/// A new group is a background group of the terminal, as it was under the `timeout` program:
/// a child that reads the terminal (a passphrase prompt) is stopped until the deadline, and
/// Ctrl-C reaches this process only. std cannot catch a signal, so a parent ended that way
/// leaves its children to finish by themselves, with no deadline.
///
/// A child that exits by itself, with any status, is not followed by a kill, as it was not
/// under the `timeout` program: the processes it left running are left alone and keep running
/// (a connection ssh keeps for reuse, a helper a script put in the background). The readers
/// then get [`PIPE_GRACE`], once for both pipes, to reach end-of-file. A pipe one of those
/// processes still holds open after that is not waited for: what was read of it is returned,
/// marked [`Captured::incomplete`], and later output is lost. Its reader thread stays, detached
/// and blocked in a read, and ends when the last such process closes the pipe or exits (with
/// this process at the latest).
pub(crate) fn run_bounded(
    cmd: Command,
    deadline: std::time::Duration,
    cap: usize,
    keep: Keep,
) -> Ran {
    run_bounded_grace(cmd, deadline, cap, keep, PIPE_GRACE)
}

/// Kill `child` and every process still in the group it leads, then reap it.
///
/// std has no `killpg`, so the system `kill` program sends the signal (`kill -KILL -- -<pgid>`,
/// POSIX): `/bin/kill` first, so a narrowed `PATH` does not matter, then `kill` on `PATH`. If
/// neither runs, only the child itself is killed, as before. The group is signalled before the
/// child is reaped, while its id cannot have been reused. A descendant that moved to a group or
/// session of its own (a daemon) is not reached.
fn kill_group(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let group = format!("-{}", child.id());
        for kill in ["/bin/kill", "kill"] {
            let sent = Command::new(kill)
                .args(["-KILL", "--", &group])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if sent.is_ok_and(|s| s.success()) {
                break;
            }
        }
    }
    let _ = child.kill();
    // Reap it so no zombie is left; a killed process is reaped at once.
    let _ = child.wait();
}

/// [`run_bounded`] with the wait for the pipes as a parameter (a test passes a short one).
fn run_bounded_grace(
    mut cmd: Command,
    deadline: std::time::Duration,
    cap: usize,
    keep: Keep,
    grace: std::time::Duration,
) -> Ran {
    use std::time::{Duration, Instant};
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return Ran {
                end: End::NotStarted(e.to_string()),
                stdout: Captured::default(),
                stderr: Captured::default(),
            };
        }
    };
    let out = drain(child.stdout.take(), cap, keep);
    let err = drain(child.stderr.take(), cap, keep);
    let started = Instant::now();
    let mut nap = Duration::from_millis(1);
    let end = loop {
        match child.try_wait() {
            Ok(Some(status)) => break End::Exited(status),
            Ok(None) => {}
            Err(e) => {
                kill_group(&mut child);
                break End::NotStarted(format!("wait failed: {e}"));
            }
        }
        let left = deadline.saturating_sub(started.elapsed());
        if left.is_zero() {
            kill_group(&mut child);
            break End::TimedOut;
        }
        std::thread::sleep(nap.min(left));
        nap = (nap * 2).min(Duration::from_millis(20));
    };
    // One grace period for both pipes; a reader still blocked after it is left behind, and
    // its stream is incomplete. A closed channel is a stream that never opened: finished.
    let until = Instant::now() + grace;
    let take = |(shared, done): Reader| {
        let incomplete = matches!(
            done.recv_timeout(until.saturating_duration_since(Instant::now())),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        );
        let mut g = shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (mut bytes, mut cut) = (std::mem::take(&mut g.0), g.1);
        if bytes.len() > cap {
            // Only `Keep::Tail` stores past the cap.
            bytes.drain(..bytes.len() - cap);
            cut = true;
        }
        let (text, lossy) = match String::from_utf8(bytes) {
            Ok(t) => (t, false),
            Err(e) => (String::from_utf8_lossy(e.as_bytes()).into_owned(), true),
        };
        Captured {
            text,
            cut,
            incomplete,
            lossy,
        }
    };
    Ran {
        end,
        stdout: take(out),
        stderr: take(err),
    }
}

#[cfg(test)]
mod bounded_tests {
    use super::{End, Keep, run_bounded, run_bounded_grace};
    use std::process::Command;
    use std::time::{Duration, Instant};

    /// Far longer than any test may take: a wait this long ends by a kill or at end-of-file,
    /// never by running out, however slow the machine.
    const LONG: Duration = Duration::from_secs(120);
    /// A deadline meant to be reached, long enough for a stalled machine to start a shell and
    /// have it print a line first.
    const SHORT: Duration = Duration::from_secs(3);

    fn sh(script: &str) -> Command {
        let mut c = Command::new("sh");
        c.args(["-c", script]);
        c
    }

    /// A scratch directory and the shell text of a background process that lasts for as long
    /// as the file `hold` in it does: until the directory is dropped, a failed test included.
    /// It keeps the pipes it was started with open and needs no kill.
    fn holder() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let flag = dir.path().join("hold");
        std::fs::write(&flag, "").unwrap();
        let text = format!("(while [ -e '{}' ]; do sleep 1; done)", flag.display());
        (dir, text)
    }

    #[test]
    fn a_child_that_ignores_sigterm_is_killed_at_the_deadline() {
        let t = Instant::now();
        let r = run_bounded(
            sh("trap '' TERM; exec sleep 600"),
            Duration::from_millis(300),
            1000,
            Keep::Head,
        );
        assert!(matches!(r.end, End::TimedOut), "{:?}", r.end);
        // Back at the kill, not at the end of the sleep: a tenth of it is slack enough.
        assert!(t.elapsed() < Duration::from_secs(60), "{:?}", t.elapsed());
    }

    #[test]
    fn output_past_the_cap_is_dropped_and_the_child_still_finishes() {
        let big = "head -c 3000000 /dev/zero | tr '\\0' x; echo err >&2";
        let r = run_bounded(sh(big), Duration::from_secs(20), 1000, Keep::Head);
        assert!(
            matches!(r.end, End::Exited(s) if s.success()),
            "{:?}",
            r.end
        );
        assert_eq!((r.stdout.text.len(), r.stdout.cut), (1000, true));
        assert_eq!((r.stderr.text.as_str(), r.stderr.cut), ("err\n", false));

        let lines = "i=0; while [ $i -lt 3000 ]; do echo line$i; i=$((i+1)); done";
        let r = run_bounded(sh(lines), Duration::from_secs(20), 64, Keep::Tail);
        assert!(r.stdout.cut && r.stdout.text.len() <= 64, "{:?}", r.stdout);
        assert!(r.stdout.text.ends_with("line2998\nline2999\n"));
        let r = run_bounded(sh("echo a"), Duration::from_secs(20), 64, Keep::Tail);
        assert_eq!((r.stdout.text.as_str(), r.stdout.cut), ("a\n", false));
    }

    #[test]
    fn a_grandchild_holding_stdout_does_not_hang_the_caller() {
        let (_dir, held) = holder();
        // The wait for the pipes is a few seconds, so a stalled reader still gets the line.
        let r = run_bounded_grace(
            sh(&format!("{held} & echo started")),
            LONG,
            1000,
            Keep::Head,
            SHORT,
        );
        assert!(
            matches!(r.end, End::Exited(s) if s.success()),
            "{:?}",
            r.end
        );
        // What was read is returned, marked as possibly not all of it; stderr was held too.
        // `incomplete` is the proof that the caller is back while the process left behind
        // still runs: its pipes were open after the wait, so it was neither waited for nor
        // killed (a kill closes them, as the timeout case below shows).
        assert_eq!(
            (
                r.stdout.text.as_str(),
                r.stdout.incomplete,
                r.stderr.incomplete
            ),
            ("started\n", true, true)
        );

        // After a kill the shell's `sleep` child dies with it (same group): the pipe closes.
        // The wait for it is long, so only end-of-file ends it with the stream complete.
        let r = run_bounded_grace(
            sh("echo up; sleep 600; echo never"),
            SHORT,
            1000,
            Keep::Head,
            LONG,
        );
        assert!(matches!(r.end, End::TimedOut), "{:?}", r.end);
        assert_eq!(
            (r.stdout.text.as_str(), r.stdout.incomplete),
            ("up\n", false)
        );
    }

    #[test]
    fn a_stream_is_incomplete_only_when_its_reader_did_not_finish() {
        // Stdout is held by the process left behind for longer than the wait for it, however
        // short that is: the only outcome a short wait is used to show. The holder lasts until
        // `_dir` is dropped, so it cannot end first.
        let (_dir, held) = holder();
        let r = run_bounded_grace(
            sh(&format!("{held} 2>/dev/null & echo a")),
            LONG,
            64,
            Keep::Head,
            Duration::from_millis(50),
        );
        assert!(r.stdout.incomplete && !r.stdout.cut, "{:?}", r.stdout);
        // A stream that ended is complete, cut or not; so is one after a timeout's group kill.
        // The wait is long and ends at end-of-file, so a slow machine changes nothing.
        let r = run_bounded_grace(sh("echo abcdef"), LONG, 3, Keep::Head, LONG);
        assert_eq!(
            (r.stdout.text.as_str(), r.stdout.cut, r.stdout.incomplete),
            ("abc", true, false)
        );
        let r = run_bounded_grace(sh("sleep 600 & echo a; wait"), SHORT, 64, Keep::Head, LONG);
        assert!(matches!(r.end, End::TimedOut), "{:?}", r.end);
        assert_eq!(
            (r.stdout.text.as_str(), r.stdout.incomplete),
            ("a\n", false)
        );
    }

    #[test]
    fn a_missing_program_is_not_started() {
        let r = run_bounded(
            Command::new("/nonexistent/epitaxy-no-such-program"),
            Duration::from_secs(5),
            1000,
            Keep::Head,
        );
        assert!(matches!(r.end, End::NotStarted(_)), "{:?}", r.end);
    }

    /// Whether process `pid` still runs, or why that cannot be told. A zombie does not: it is
    /// dead and only waits to be reaped.
    ///
    /// With a `/proc` the answer is the state in `/proc/<pid>/stat` (the field after the
    /// command name, which is in parentheses and may hold any character). Without one it is
    /// `kill -0`, which cannot tell a zombie from a running process; failing to run `kill` is
    /// an error, not "gone".
    fn alive(pid: u32) -> Result<bool, String> {
        if std::path::Path::new("/proc/self/stat").exists() {
            let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
                return Ok(false);
            };
            let state = stat
                .rsplit_once(')')
                .and_then(|(_, rest)| rest.trim_start().chars().next());
            return match state {
                Some('Z' | 'X') => Ok(false),
                Some(_) => Ok(true),
                None => Err(format!("unreadable /proc/{pid}/stat: {stat:?}")),
            };
        }
        let mut why = String::new();
        for kill in ["/bin/kill", "kill"] {
            match Command::new(kill)
                .args(["-0", &pid.to_string()])
                .stdin(std::process::Stdio::null())
                .output()
            {
                Ok(o) => return Ok(o.status.success()),
                Err(e) => why.push_str(&format!("{kill}: {e}; ")),
            }
        }
        Err(format!("no /proc and kill could not be run: {why}"))
    }

    /// Whether process `pid` is gone, asked until `within` has passed: a killed process is
    /// not gone at once. Panics when that cannot be told, so the test cannot pass unasked.
    fn gone(pid: u32, within: Duration) -> bool {
        let t = Instant::now();
        loop {
            match alive(pid) {
                Ok(false) => return true,
                Ok(true) => {}
                Err(why) => panic!("cannot tell whether process {pid} runs: {why}"),
            }
            if t.elapsed() > within {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn the_liveness_probe_tells_a_running_process_from_a_dead_one() {
        let mut c = Command::new("sleep").arg("600").spawn().unwrap();
        let pid = c.id();
        let before = (alive(pid), gone(pid, Duration::from_millis(100)));
        c.kill().unwrap();
        // Killed and not yet reaped: a zombie, which with a `/proc` already counts as gone.
        let zombie = !std::path::Path::new("/proc/self/stat").exists() || gone(pid, LONG);
        c.wait().unwrap();
        assert_eq!(before, (Ok(true), false));
        assert!(zombie, "a zombie counted as running");
        assert!(gone(pid, LONG));
    }

    #[test]
    fn a_timeout_kills_the_descendants_too() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("pid");
        // The shell stays (it waits), and its background `sleep` is a grandchild of ours.
        let script = format!("sleep 600 & echo $! > '{}'; wait", pidfile.display());
        let r = run_bounded(sh(&script), SHORT, 1000, Keep::Head);
        assert!(matches!(r.end, End::TimedOut), "{:?}", r.end);
        let pid: u32 = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(gone(pid, LONG), "the grandchild {pid} outlived the timeout");
    }
}

/// A git repository (or worktree) root. Every git call and file read of the session tools goes
/// through one, so nothing depends on the process working directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    /// The top-level directory of the work tree.
    pub root: PathBuf,
}

impl Repo {
    /// A repository rooted at `root`, taken as given (no git call).
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Repo { root: root.into() }
    }

    /// The repository containing the process working directory.
    ///
    /// # Errors
    /// The directory is not inside a git work tree.
    pub fn discover() -> Result<Self, String> {
        let top = run("git", &["rev-parse", "--show-toplevel"]).ok_or("not a git repository")?;
        Ok(Repo::at(top))
    }

    /// `rel` resolved against the root.
    pub fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    /// Run a program with the root as its working directory; see [`run`].
    pub(crate) fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
        run_in(prog, args, Some(&self.root))
    }

    /// Run `git` with `args` in the root, keeping the last lines of stderr
    /// (stdout if stderr is empty) on failure.
    pub(crate) fn git_res(&self, args: &[&str]) -> Result<String, String> {
        run_res_in("git", args, Some(&self.root))
    }

    /// Run `git` with `args` in the root; see [`run`].
    pub(crate) fn git(&self, args: &[&str]) -> Option<String> {
        self.run("git", args)
    }

    /// Run `git -C dir` with `args`; a relative `dir` is relative to the root. See [`run`].
    pub(crate) fn git_in(&self, dir: &str, args: &[&str]) -> Option<String> {
        let mut v = vec!["-C", dir];
        v.extend_from_slice(args);
        self.git(&v)
    }

    /// Output of `git args`, or the marker `(git failed)` for display-only sections.
    pub(crate) fn git_or_marker(&self, args: &[&str]) -> String {
        self.git(args).unwrap_or_else(|| "(git failed)".into())
    }

    /// `git fetch -q` in `dir` (the root when `None`; a relative `dir` is relative to the root),
    /// killed after [`FETCH_SECS`]. Any failure is an `Err`, including a timeout.
    ///
    /// # Errors
    /// The fetch failed, timed out or could not start.
    pub(crate) fn fetch(&self, dir: Option<&str>) -> Result<String, String> {
        let mut c = clean_cmd("git");
        c.current_dir(&self.root);
        if let Some(d) = dir {
            c.args(["-C", d]);
        }
        c.args(["fetch", "-q"]);
        let r = run_bounded(
            c,
            std::time::Duration::from_secs(FETCH_SECS),
            FETCH_BYTES,
            Keep::Tail,
        );
        match r.end {
            End::Exited(s) if s.success() => Ok(r.stdout.text.trim_end().to_string()),
            End::Exited(s) => {
                let mut text = r.stderr.text.trim_end();
                if text.is_empty() {
                    text = r.stdout.text.trim_end();
                }
                let lines: Vec<&str> = text.lines().collect();
                let tail = lines[lines.len().saturating_sub(8)..].join("\n");
                Err(format!("git fetch failed ({s}):\n{tail}"))
            }
            End::TimedOut => Err(format!("git fetch timed out at {FETCH_SECS} s")),
            End::NotStarted(e) => Err(format!("git: {e}")),
        }
    }

    /// Highest `session-NN-*.md` log in `notes/sessions/`, as parsed by [`parse_log`]. Logs
    /// sharing a number resolve to the greatest file name.
    pub(crate) fn latest_log(&self) -> Option<LogFile> {
        let mut best: Option<LogFile> = None;
        for e in std::fs::read_dir(self.path(SD)).ok()?.flatten() {
            let f = e.file_name().to_string_lossy().to_string();
            if let Some(p) = parse_log(&f) {
                // Equal numbers: the greatest file name, so the result ignores `read_dir` order.
                if best
                    .as_ref()
                    .is_none_or(|b| (p.number, &p.file) > (b.number, &b.file))
                {
                    best = Some(p);
                }
            }
        }
        best
    }

    /// Refuse to continue when the repository has no session files: probably the wrong directory.
    ///
    /// # Errors
    /// None of `NEXT-SESSION.md`, `session-log.md` or a `session-NN` log exists.
    pub(crate) fn check_session_files(&self) -> Result<(), String> {
        let has = |f: &str| self.path(&format!("{SD}/{f}")).exists();
        if has("NEXT-SESSION.md") || has("session-log.md") || self.latest_log().is_some() {
            return Ok(());
        }
        Err(format!(
            "STOP: no {SD}/NEXT-SESSION.md, session-log.md or session-NN files — probably the wrong cwd. Confirm with the user."
        ))
    }

    /// The last save: the commit that last changed the handoff, unless a later commit under
    /// `notes/sessions/` carries a `Host:` trailer. `epitaxy save finish` writes that trailer, and
    /// a rerun or an addendum can commit a session log while the handoff stays as it was.
    /// A history without trailers is read by the first rule alone.
    ///
    /// Later means a descendant of the handoff's commit, on any merged branch. A save merged in
    /// from a branch that forked before that commit is in `<commit>..HEAD` too, but it did not
    /// come after it and is not taken. `since` counts every non-merge commit `HEAD` has that
    /// the chosen save does not, such merged-in commits included: the handoff covers none.
    pub(crate) fn last_save_commit(&self) -> Option<LastSave> {
        const FMT: &str = "--format=%H%x1f%ct%x1f%(trailers:key=Host,valueonly,separator=%x2c)";
        let parse = |line: &str| {
            let mut it = line.split('\x1f');
            let sha = it.next().filter(|s| !s.is_empty())?.to_string();
            let epoch: u64 = it.next()?.trim().parse().ok()?;
            let host = it
                .next()
                .and_then(|h| h.split(',').next_back())
                .map(str::trim)
                .filter(|h| !h.is_empty())
                .map(String::from);
            Some((sha, epoch, host))
        };
        let base = self
            .git(&["log", "-1", FMT, "--", NEXT])
            .and_then(|l| parse(&l));
        // Only commits after the handoff's own are listed, so the output stays short; `--grep`
        // also matches a body line, so the trailer itself must be present. `--ancestry-path`
        // keeps the descendants of the handoff's commit only (git refuses it without a bottom
        // commit, so it goes with the range); `--full-history` keeps a save on either side of a
        // merge.
        let range = base
            .as_ref()
            .map_or_else(|| "HEAD".to_string(), |(sha, ..)| format!("{sha}..HEAD"));
        let mut args = vec!["log", "-50", FMT, "--grep=^Host: ", "--full-history"];
        if base.is_some() {
            args.push("--ancestry-path");
        }
        args.extend([range.as_str(), "--", SD]);
        let later = self.git(&args).and_then(|t| {
            t.lines()
                .filter_map(parse)
                .find(|(_, _, host)| host.is_some())
        });
        let (sha, epoch, host) = later.or(base)?;
        let since = self
            .git(&[
                "rev-list",
                "--count",
                "--no-merges",
                &format!("{sha}..HEAD"),
            ])
            .and_then(|n| n.trim().parse().ok())
            .unwrap_or(0);
        Some(LastSave {
            sha,
            epoch,
            host,
            since,
        })
    }
}

/// The last save, as [`Repo::last_save_commit`] finds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LastSave {
    /// Full commit id.
    pub sha: String,
    /// Commit time, seconds since the Unix epoch.
    pub epoch: u64,
    /// The `Host:` trailer `epitaxy save finish` wrote, if the commit has one.
    pub host: Option<String>,
    /// Non-merge commits on `HEAD` after the save.
    pub since: u32,
}

/// A host name cut to its first label and lowercased, so `Alpha.lan` and `alpha` compare equal.
/// An IPv4 address has no first label and is kept whole.
///
/// # Examples
///
/// ```
/// use epitaxy::short_host;
/// assert_eq!(short_host("Alpha.lan\n"), "alpha");
/// assert_eq!(short_host("192.0.2.1"), "192.0.2.1");
/// ```
pub fn short_host(h: &str) -> String {
    let h = h.trim();
    if h.parse::<std::net::Ipv4Addr>().is_ok() {
        return h.to_string();
    }
    h.split('.').next().unwrap_or_default().to_lowercase()
}

/// The name of the machine this process runs on, as given (trimmed, not shortened):
/// `$SESSION_HOST` when set, else `hostname`, else `/etc/hostname`; `unknown` when none answers.
pub(crate) fn local_name() -> String {
    let named = std::env::var("SESSION_HOST")
        .ok()
        .filter(|h| !h.trim().is_empty())
        .or_else(|| run("hostname", &[]))
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|h| h.trim().to_string())
        .filter(|h| !short_host(h).is_empty());
    named.unwrap_or_else(|| "unknown".into())
}

/// The machine this process runs on: `$SESSION_HOST` when set, else `hostname`, else
/// `/etc/hostname`, shortened by [`short_host`]; `unknown` when none answers. This is the name
/// printed, and the one `epitaxy save finish` records in the `Host:` trailer.
pub fn local_host() -> String {
    short_host(&local_name())
}

/// Split a host list such as `$SESSION_HOSTS`: names separated by colons, commas or blanks.
///
/// # Examples
///
/// ```
/// use epitaxy::split_hosts;
/// assert_eq!(split_hosts("alpha:beta, box.example"), ["alpha", "beta", "box.example"]);
/// assert!(split_hosts("").is_empty());
/// ```
pub fn split_hosts(s: &str) -> Vec<String> {
    s.split(|c: char| c == ':' || c == ',' || c.is_whitespace())
        .filter(|h| !h.is_empty())
        .map(String::from)
        .collect()
}
fn leading_number(s: &str) -> Option<u32> {
    let d: String = s.chars().take_while(char::is_ascii_digit).collect();
    d.parse().ok()
}

/// The number on the `Session: NN` line of handoff text: line 2, or the first non-blank line after
/// the title when line 2 is blank. Body lines are ignored.
///
/// # Examples
///
/// ```
/// use epitaxy::last_save;
/// assert_eq!(last_save("# Next Session Handoff\nSession: 12abc\n"), Some(12));
/// assert_eq!(last_save("# Next Session Handoff\nSession:\n"), None);
/// assert_eq!(last_save("# x\nbody\nSession: 9\n"), None);
/// assert_eq!(last_save("# x\n\nSession: 9\n"), Some(9));
/// ```
pub fn last_save(text: &str) -> Option<u32> {
    text.lines()
        .skip(1)
        .find(|l| !l.trim().is_empty())
        .and_then(|l| l.strip_prefix("Session:"))
        .and_then(|r| leading_number(r.trim_start()))
}

/// Whether `s` has the shape `YYYY-MM-DD` (digits and dashes only; no calendar check).
///
/// # Examples
///
/// ```
/// use epitaxy::valid_date;
/// assert!(valid_date("2026-11-09"));
/// assert!(!valid_date("2026-1-09") && !valid_date("../../etc") && !valid_date("2026-11-09x"));
/// ```
pub fn valid_date(s: &str) -> bool {
    s.len() == 10
        && s.chars().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                c == '-'
            } else {
                c.is_ascii_digit()
            }
        })
}

/// Whether `s` is a usable log slug: non-empty, only `[a-z0-9-]`.
///
/// # Examples
///
/// ```
/// use epitaxy::valid_slug;
/// assert!(valid_slug("cleanup-5"));
/// assert!(!valid_slug("../x") && !valid_slug("a|b") && !valid_slug("A") && !valid_slug(""));
/// ```
pub fn valid_slug(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A parsed log file name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogFile {
    /// The file name as given.
    pub file: String,
    /// The session number.
    pub number: u32,
    /// The slug between the number and the date.
    pub name: String,
    /// The `YYYY-MM-DD` suffix, when present.
    pub date: Option<String>,
}

/// Split a log file name `session-NN-<name>-YYYY-MM-DD.md` into number, name and date.
///
/// # Examples
///
/// ```
/// use epitaxy::{LogFile, parse_log};
/// assert_eq!(
///     parse_log("session-12-parser-fixes-2026-09-29.md"),
///     Some(LogFile {
///         file: "session-12-parser-fixes-2026-09-29.md".into(),
///         number: 12,
///         name: "parser-fixes".into(),
///         date: Some("2026-09-29".into()),
///     })
/// );
/// assert_eq!(parse_log("NEXT-SESSION.md"), None);
/// ```
pub fn parse_log(file: &str) -> Option<LogFile> {
    let rest = file.strip_prefix("session-")?.strip_suffix(".md")?;
    let (num, rest) = rest.split_once('-')?;
    let n: u32 = num.parse().ok()?;
    // `session-2026-11-09-x.md` is date-first, not session 2026.
    let rb = rest.as_bytes();
    if num.len() == 4
        && rb.len() >= 5
        && rb[..5].iter().enumerate().all(|(i, c)| {
            if i == 2 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
    {
        return None;
    }
    let b = rest.as_bytes();
    let dated = rest.len() > 11
        && b[rest.len() - 11] == b'-'
        && rest.is_char_boundary(rest.len() - 10)
        && valid_date(&rest[rest.len() - 10..]);
    let (name, date) = if dated {
        (
            rest[..rest.len() - 11].to_string(),
            Some(rest[rest.len() - 10..].to_string()),
        )
    } else {
        (rest.to_string(), None)
    };
    Some(LogFile {
        file: file.to_string(),
        number: n,
        name,
        date,
    })
}

/// The number in a branch name containing `session-NN`.
///
/// # Examples
///
/// ```
/// use epitaxy::branch_number;
/// assert_eq!(branch_number("remotes/origin/feat/session-93-addendum"), Some(93));
/// assert_eq!(branch_number("feat/session-begin-x"), None);
/// ```
pub fn branch_number(name: &str) -> Option<u32> {
    let i = name.find("session-")?;
    leading_number(&name[i + 8..])
}

/// The session number NN when `branch` is an addendum branch: its last path part is
/// `session-NN-addendum` or `session-NN-addendum-K` (K a number).
///
/// # Examples
///
/// ```
/// use epitaxy::addendum_branch;
/// assert_eq!(addendum_branch("feat/session-12-addendum"), Some(12));
/// assert_eq!(addendum_branch("feat/session-12-addendum-3"), Some(12));
/// assert_eq!(addendum_branch("feat/session-12-addendum-x"), None);
/// assert_eq!(addendum_branch("feat/session-12-other"), None);
/// ```
pub fn addendum_branch(branch: &str) -> Option<u32> {
    let last = branch.rsplit('/').next()?;
    let rest = last.strip_prefix("session-")?;
    let n = leading_number(rest)?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let tail = rest[digits..].strip_prefix("-addendum")?;
    let ok = tail.is_empty()
        || tail
            .strip_prefix('-')
            .is_some_and(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()));
    ok.then_some(n)
}

/// The session number this work is an addendum to: the current branch is an addendum branch for
/// the very number in the handoff's `Session:` line.
pub fn addendum_of(repo: &Repo, branch: &str) -> Option<u32> {
    let n = addendum_branch(branch)?;
    let t = read_lossy(repo.path(NEXT)).ok()?;
    (last_save(&t) == Some(n)).then_some(n)
}

/// The next session number: one more than the greatest of the handoff's `Session:`, the
/// highest log, and the highest `session-NN` branch (local and remote) other than the current
/// one. Each source only raises the number.
///
/// # Errors
/// A git failure is an error: a silent default would hand out a number that may be taken.
///
/// # Examples
///
/// ```
/// use epitaxy::{Repo, number};
/// let dir = tempfile::tempdir().unwrap(); // not a git repository
/// assert!(number(&Repo::at(dir.path())).is_err());
/// ```
pub fn number(repo: &Repo) -> Result<u32, String> {
    number_on(repo, &repo.git_res(&["branch", "--show-current"])?)
}

/// [`number`] for a caller that already knows the current branch name (`cur`, empty when detached).
///
/// # Errors
/// As [`number`].
pub fn number_on(repo: &Repo, cur: &str) -> Result<u32, String> {
    let mut n = read_lossy(repo.path(NEXT))
        .ok()
        .and_then(|t| last_save(&t))
        .unwrap_or(0);
    if let Some(l) = repo.latest_log() {
        n = n.max(l.number);
    }
    let list = repo.git_res(&[
        "for-each-ref",
        "--format=%(refname)",
        "refs/heads",
        "refs/remotes",
    ])?;
    for l in list.lines() {
        let Some(b) = short_branch(l) else { continue };
        if b == cur {
            continue;
        }
        if let Some(v) = branch_number(b) {
            n = n.max(v);
        }
    }
    Ok(n.saturating_add(1))
}

/// The branch name in a full ref: `refs/heads/x` gives `x`, `refs/remotes/<remote>/x` gives `x`.
fn short_branch(refname: &str) -> Option<&str> {
    if let Some(b) = refname.strip_prefix("refs/heads/") {
        return Some(b);
    }
    refname
        .strip_prefix("refs/remotes/")?
        .split_once('/')
        .map(|(_, b)| b)
}

/// The Design Decisions section of a session log, capped at `max` lines.
///
/// # Examples
///
/// ```
/// use epitaxy::decisions_section;
/// let t = "## Design Decisions\n- a\n- b\n## Next\nq";
/// assert_eq!(decisions_section(t, 30), "## Design Decisions\n- a\n- b");
/// assert_eq!(decisions_section(t, 2), "## Design Decisions\n- a");
/// assert_eq!(decisions_section(t, 0), "");
/// ```
pub fn decisions_section(text: &str, max: usize) -> String {
    let mut out = Vec::new();
    if max == 0 {
        return String::new();
    }
    let mut on = false;
    for l in text.lines() {
        let head =
            l.starts_with("## ") || (l.starts_with("**") && l.len() > 2 && l.ends_with("**"));
        if on && head {
            break;
        }
        if !on && head && l.contains("Design Decisions") {
            on = true;
        }
        if on {
            out.push(l);
            if out.len() >= max {
                break;
            }
        }
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The README quotes this limit; a change must update it and this pin together.
    #[test]
    fn the_fetch_limit_is_the_documented_one() {
        assert_eq!((FETCH_SECS, FETCH_BYTES), (20, 16 * 1024));
    }

    #[test]
    fn last_save_reads_line_two() {
        assert_eq!(last_save("# Next Session Handoff\nSession: 12\n"), Some(12));
        assert_eq!(last_save("# x\n"), None);
    }

    #[test]
    fn last_save_ignores_body_lines() {
        assert_eq!(last_save("# x\nbody\nSession: 9\n"), None);
        assert_eq!(last_save("# x\nSession: 4\nSession: 9\n"), Some(4));
        assert_eq!(last_save("Session: 9\n"), None, "line 1 is the title");
    }

    #[test]
    fn log_name_without_slug_keeps_date_in_name() {
        // Pinned: `finish` always writes a slug, so a bare date after the number is a name.
        let l = parse_log("session-5-2026-09-29.md").unwrap();
        assert_eq!((l.name.as_str(), l.date), ("2026-09-29", None));
        let l = parse_log("session-5--2026-09-29.md").unwrap();
        assert_eq!((l.name.as_str(), l.date), ("-2026-09-29", None));
    }

    #[test]
    fn log_names_parse() {
        let l = parse_log("session-12-parser-fixes-2026-09-29.md").unwrap();
        assert_eq!(
            (l.number, l.name.as_str(), l.date.as_deref()),
            (12, "parser-fixes", Some("2026-09-29"))
        );
        assert_eq!(parse_log("session-3-x.md").unwrap().name, "x");
        assert!(parse_log("session-log.md").is_none());
        assert!(parse_log("NEXT-SESSION.md").is_none());
    }

    #[test]
    fn parse_log_total_on_odd_input() {
        let parts = [
            "session-",
            "-",
            "7",
            "12",
            ".md",
            "é",
            "日本",
            "-2026-09-29",
            "x",
            "2026-1",
            "ü-",
            "--",
            "9",
            "😀",
        ];
        for a in parts {
            for b in parts {
                for c in parts {
                    for d in parts {
                        let name = format!("{a}{b}{c}{d}");
                        let _ = parse_log(&name);
                        let _ = parse_log(&format!("session-{name}.md"));
                        let _ = parse_log(&format!("session-5-{name}-2026-09-29.md"));
                    }
                }
            }
        }
    }

    #[test]
    fn branches_parse() {
        assert_eq!(
            branch_number("remotes/origin/feat/session-93-addendum"),
            Some(93)
        );
        assert_eq!(branch_number("feat/session-begin-x"), None);
    }

    #[test]
    fn fail_codes_and_display() {
        let (r, f) = (Fail::Refused("no".into()), Fail::Failed("boom".into()));
        assert_eq!((r.code(), f.code()), (1, 2));
        assert_eq!(f.to_string(), "boom");
        let _: &dyn std::error::Error = &r;
        assert_eq!(Fail::from(String::from("x")), Fail::Failed("x".into()));
        let io = std::io::Error::other("disk");
        assert_eq!(Fail::from(io), Fail::Failed("disk".into()));
    }

    #[test]
    fn decisions_never_exceed_max() {
        let t = "## Design Decisions\n- a\n- b\n";
        assert_eq!(decisions_section(t, 0), "");
        assert_eq!(decisions_section(t, 1), "## Design Decisions");
    }

    #[test]
    fn slug_and_date_shapes() {
        assert!(valid_slug("a-b-9") && !valid_slug("") && !valid_slug("a/b"));
        assert!(!valid_slug("a|b") && !valid_slug("A") && !valid_slug("../x"));
        assert!(valid_date("2026-11-09") && !valid_date("2026-1-09") && !valid_date("2026/11/09"));
        assert!(!valid_date("2026-11-09x") && !valid_date("../../etc"));
    }

    #[test]
    fn short_branch_strips_any_remote() {
        assert_eq!(
            short_branch("refs/heads/feat/session-5"),
            Some("feat/session-5")
        );
        assert_eq!(short_branch("refs/remotes/up/feat/x"), Some("feat/x"));
        assert_eq!(short_branch("refs/tags/v1"), None);
    }

    #[test]
    fn latest_log_tie_is_the_greatest_file_name() {
        // Several logs share a number; the answer must not depend on `read_dir` order, which
        // varies by filesystem. Create the files in both orders so either order scheme is hit.
        let names: Vec<String> = (0..20)
            .map(|i| format!("session-05-t{i:02}-2026-01-01.md"))
            .collect();
        for rev in [false, true] {
            let d = std::env::temp_dir().join(format!("session-tie-{}-{rev}", std::process::id()));
            std::fs::create_dir_all(d.join(SD)).unwrap();
            let mut order = names.clone();
            if rev {
                order.reverse();
            }
            for n in &order {
                std::fs::write(d.join(SD).join(n), "x").unwrap();
            }
            std::fs::write(d.join(SD).join("session-04-z-2026-01-01.md"), "x").unwrap();
            let got = Repo::at(&d).latest_log().unwrap();
            std::fs::remove_dir_all(&d).unwrap();
            assert_eq!(got.file, "session-05-t19-2026-01-01.md", "reverse={rev}");
        }
    }

    #[test]
    fn decisions_stop_at_next_heading() {
        let t = "# S\n**What**\nx\n**Design Decisions**\n- a\n- b\n**Surprises**\nz\n";
        assert_eq!(decisions_section(t, 30), "**Design Decisions**\n- a\n- b");
        assert_eq!(
            decisions_section("## Design Decisions\n- a\n## Next\nq", 30),
            "## Design Decisions\n- a"
        );
    }
}
