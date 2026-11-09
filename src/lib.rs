//! Shared plumbing for `session-start` and `session-save`: git access, the session-number
//! rule and the filename parsers. Everything derivable from git and `notes/sessions/` lives
//! here so the binaries stay thin and the model writes only what needs judgment.

use std::path::PathBuf;
use std::process::{Command, Stdio};

pub mod save;
pub mod start;

/// Session-record directory, relative to the repository root.
pub const SD: &str = "notes/sessions";
/// The handoff file; line 2 is `Session: NN`, the number of the session that last saved it.
pub const NEXT: &str = "notes/sessions/NEXT-SESSION.md";

/// Run a program and return its trimmed stdout, or `None` if it fails to start or exits nonzero.
pub fn run(prog: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

/// Run `git` with `args`; see [`run`].
pub fn git(args: &[&str]) -> Option<String> {
    run("git", args)
}

/// Run `git -C dir` with `args`; see [`run`].
pub fn git_in(dir: &str, args: &[&str]) -> Option<String> {
    let mut v = vec!["-C", dir];
    v.extend_from_slice(args);
    git(&v)
}

/// Change into the repository root and return it.
pub fn enter_root() -> Result<PathBuf, String> {
    let top = git(&["rev-parse", "--show-toplevel"]).ok_or("not a git repository")?;
    std::env::set_current_dir(&top).map_err(|e| e.to_string())?;
    Ok(PathBuf::from(top))
}

fn leading_number(s: &str) -> Option<u32> {
    let d: String = s.chars().take_while(char::is_ascii_digit).collect();
    d.parse().ok()
}

/// The number on a `Session: NN` line in handoff text.
pub fn last_save(text: &str) -> Option<u32> {
    text.lines().find_map(|l| {
        l.strip_prefix("Session:")
            .and_then(|r| leading_number(r.trim_start()))
    })
}

/// A parsed log file name: number, name, date.
pub type LogInfo = (u32, String, Option<String>);

/// Split a log file name `session-NN-<name>-YYYY-MM-DD.md` into number, name and date.
pub fn parse_log(file: &str) -> Option<LogInfo> {
    let rest = file.strip_prefix("session-")?.strip_suffix(".md")?;
    let (num, rest) = rest.split_once('-')?;
    let n: u32 = num.parse().ok()?;
    let b = rest.as_bytes();
    let dated = rest.len() > 11
        && b[rest.len() - 11] == b'-'
        && rest[rest.len() - 10..].chars().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                c == '-'
            } else {
                c.is_ascii_digit()
            }
        });
    if dated {
        Some((
            n,
            rest[..rest.len() - 11].to_string(),
            Some(rest[rest.len() - 10..].to_string()),
        ))
    } else {
        Some((n, rest.to_string(), None))
    }
}

/// The number in a branch name containing `session-NN`.
pub fn branch_number(name: &str) -> Option<u32> {
    let i = name.find("session-")?;
    leading_number(&name[i + 8..])
}

/// Highest `session-NN-*.md` log in `notes/sessions/`, as parsed by [`parse_log`].
pub fn latest_log() -> Option<(String, LogInfo)> {
    let mut best: Option<(String, LogInfo)> = None;
    for e in std::fs::read_dir(SD).ok()?.flatten() {
        let f = e.file_name().to_string_lossy().to_string();
        if let Some(p) = parse_log(&f) {
            if best.as_ref().is_none_or(|(_, b)| p.0 > b.0) {
                best = Some((f, p));
            }
        }
    }
    best
}

/// The next session number: one more than the greatest of the handoff's `Session:`, the
/// highest log, and the highest `session-NN` branch (local and remote) other than the current
/// one. Each source only raises the number.
pub fn number() -> u32 {
    let mut n = std::fs::read_to_string(NEXT)
        .ok()
        .and_then(|t| last_save(&t))
        .unwrap_or(0);
    if let Some((_, (v, _, _))) = latest_log() {
        n = n.max(v);
    }
    let cur = git(&["branch", "--show-current"]).unwrap_or_default();
    if let Some(list) = git(&["branch", "-a", "--list", "*session-*"]) {
        for l in list.lines() {
            let b = l
                .trim_start_matches(['*', ' '])
                .split(' ')
                .next()
                .unwrap_or("");
            if b == cur || b.strip_prefix("remotes/origin/") == Some(cur.as_str()) {
                continue;
            }
            if let Some(v) = branch_number(b) {
                n = n.max(v);
            }
        }
    }
    n + 1
}

/// The Design Decisions section of a session log, capped at `max` lines.
pub fn decisions_section(text: &str, max: usize) -> String {
    let mut out = Vec::new();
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
    fn log_names_parse() {
        let (n, name, date) = parse_log("session-12-rustdoc-skills-2026-09-29.md").unwrap();
        assert_eq!(
            (n, name.as_str(), date.as_deref()),
            (12, "rustdoc-skills", Some("2026-09-29"))
        );
        assert_eq!(parse_log("session-3-x.md").unwrap().1, "x");
        assert!(parse_log("session-log.md").is_none());
        assert!(parse_log("NEXT-SESSION.md").is_none());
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
    fn decisions_stop_at_next_heading() {
        let t = "# S\n**What**\nx\n**Design Decisions**\n- a\n- b\n**Surprises**\nz\n";
        assert_eq!(decisions_section(t, 30), "**Design Decisions**\n- a\n- b");
        assert_eq!(
            decisions_section("## Design Decisions\n- a\n## Next\nq", 30),
            "## Design Decisions\n- a"
        );
    }
}
