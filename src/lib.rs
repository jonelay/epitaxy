//! Shared plumbing for `session-start` and `session-save`: git access, the session-number
//! rule and the filename parsers. Everything derivable from git and `notes/sessions/` lives
//! here so the binaries stay thin and the model writes only what needs judgment.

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

/// Run a program in `dir` (the current directory when `None`) and return its trimmed stdout,
/// or `None` if it fails to start or exits nonzero.
fn run_in(prog: &str, args: &[&str], dir: Option<&Path>) -> Option<String> {
    let mut c = Command::new(prog);
    c.args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    if let Some(d) = dir {
        c.current_dir(d);
    }
    let out = c.output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

/// Run a program and return its trimmed stdout, or `None` if it fails to start or exits nonzero.
pub fn run(prog: &str, args: &[&str]) -> Option<String> {
    run_in(prog, args, None)
}

/// Like [`run`] in `dir`, but a failure carries the last lines of stderr (stdout if stderr is empty).
fn run_res_in(prog: &str, args: &[&str], dir: Option<&Path>) -> Result<String, String> {
    let mut c = Command::new(prog);
    c.args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null());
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
    pub fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
        run_in(prog, args, Some(&self.root))
    }

    /// Run `git` with `args` in the root, keeping the last lines of stderr
    /// (stdout if stderr is empty) on failure.
    pub fn git_res(&self, args: &[&str]) -> Result<String, String> {
        run_res_in("git", args, Some(&self.root))
    }

    /// Run `git` with `args` in the root; see [`run`].
    pub fn git(&self, args: &[&str]) -> Option<String> {
        self.run("git", args)
    }

    /// Run `git -C dir` with `args`; a relative `dir` is relative to the root. See [`run`].
    pub fn git_in(&self, dir: &str, args: &[&str]) -> Option<String> {
        let mut v = vec!["-C", dir];
        v.extend_from_slice(args);
        self.git(&v)
    }

    /// Output of `git args`, or the marker `(git failed)` for display-only sections.
    pub fn git_or_marker(&self, args: &[&str]) -> String {
        self.git(args).unwrap_or_else(|| "(git failed)".into())
    }

    /// `git fetch -q` in `dir` (the root when `None`; a relative `dir` is relative to the root),
    /// killed after 20 s. Any failure is an `Err`, including a timeout.
    ///
    /// # Errors
    /// The fetch failed, timed out or could not start.
    pub fn fetch(&self, dir: Option<&str>) -> Result<String, String> {
        let mut args = vec!["20", "git"];
        if let Some(d) = dir {
            args.extend(["-C", d]);
        }
        args.extend(["fetch", "-q"]);
        run_res_in("timeout", &args, Some(&self.root))
    }

    /// Highest `session-NN-*.md` log in `notes/sessions/`, as parsed by [`parse_log`].
    pub fn latest_log(&self) -> Option<LogFile> {
        let mut best: Option<LogFile> = None;
        for e in std::fs::read_dir(self.path(SD)).ok()?.flatten() {
            let f = e.file_name().to_string_lossy().to_string();
            if let Some(p) = parse_log(&f) {
                if best.as_ref().is_none_or(|b| p.number > b.number) {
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
    pub fn check_session_files(&self) -> Result<(), String> {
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

/// The number on the `Session: NN` line (line 2) of handoff text; body lines are ignored.
///
/// # Examples
///
/// ```
/// use session::last_save;
/// assert_eq!(last_save("# Next Session Handoff\nSession: 12abc\n"), Some(12));
/// assert_eq!(last_save("# Next Session Handoff\nSession:\n"), None);
/// assert_eq!(last_save("# x\nbody\nSession: 9\n"), None);
/// ```
pub fn last_save(text: &str) -> Option<u32> {
    text.lines()
        .nth(1)
        .and_then(|l| l.strip_prefix("Session:"))
        .and_then(|r| leading_number(r.trim_start()))
}

/// Whether `s` has the shape `YYYY-MM-DD` (digits and dashes only; no calendar check).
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

/// The next session number: one more than the greatest of the handoff's `Session:`, the
/// highest log, and the highest `session-NN` branch (local and remote) other than the current
/// one. Each source only raises the number.
///
/// # Errors
/// A git failure is an error: a silent default would hand out a number that may be taken.
pub fn number(repo: &Repo) -> Result<u32, String> {
    number_on(repo, &repo.git_res(&["branch", "--show-current"])?)
}

/// [`number`] for a caller that already knows the current branch name (`cur`, empty when detached).
///
/// # Errors
/// As [`number`].
pub fn number_on(repo: &Repo, cur: &str) -> Result<u32, String> {
    let mut n = std::fs::read_to_string(repo.path(NEXT))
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
    fn decisions_stop_at_next_heading() {
        let t = "# S\n**What**\nx\n**Design Decisions**\n- a\n- b\n**Surprises**\nz\n";
        assert_eq!(decisions_section(t, 30), "**Design Decisions**\n- a\n- b");
        assert_eq!(
            decisions_section("## Design Decisions\n- a\n## Next\nq", 30),
            "## Design Decisions\n- a"
        );
    }
}
