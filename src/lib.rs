//! Shared plumbing for `session-start` and `session-save`: git access, the session-number
//! rule and the filename parsers. Everything derivable from git and `notes/sessions/` lives
//! here so the binaries stay thin and the model writes only what needs judgment.
//!
//! This library is internal to the session tools, not a stable API: its items change with the
//! binaries and are not published (`publish = false`).

#![warn(missing_docs)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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
    /// killed after 20 s. Any failure is an `Err`, including a timeout.
    ///
    /// # Errors
    /// The fetch failed, timed out or could not start.
    pub(crate) fn fetch(&self, dir: Option<&str>) -> Result<String, String> {
        let mut args = vec!["20", "git"];
        if let Some(d) = dir {
            args.extend(["-C", d]);
        }
        args.extend(["fetch", "-q"]);
        run_res_in("timeout", &args, Some(&self.root))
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
/// use session::last_save;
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
/// use session::valid_date;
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
/// use session::valid_slug;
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
/// use session::{LogFile, parse_log};
/// assert_eq!(
///     parse_log("session-12-rustdoc-skills-2026-09-29.md"),
///     Some(LogFile {
///         file: "session-12-rustdoc-skills-2026-09-29.md".into(),
///         number: 12,
///         name: "rustdoc-skills".into(),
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
/// use session::branch_number;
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
/// use session::addendum_branch;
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
/// use session::{Repo, number};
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
/// use session::decisions_section;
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
        let l = parse_log("session-12-rustdoc-skills-2026-09-29.md").unwrap();
        assert_eq!(
            (l.number, l.name.as_str(), l.date.as_deref()),
            (12, "rustdoc-skills", Some("2026-09-29"))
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
