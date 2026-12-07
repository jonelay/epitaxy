//! `epitaxy save`: `gather` prints what a handoff needs; `finish` verifies and commits it.

use crate::{Fail, NEXT, Repo, SD, number, run};
use std::fmt::Write;

/// Print the handoff inputs: number, current handoff, commits since the last save, issues.
/// Never writes. `prune` adds the report of the program `$SESSION_PRUNE_CMD` names.
///
/// # Errors
/// [`Fail::Failed`] when the repository has no session files (probably the wrong directory)
/// or the session number cannot be computed.
///
/// # Examples
///
/// ```
/// use epitaxy::{Repo, save::gather};
/// let dir = tempfile::tempdir().unwrap(); // no session files
/// let e = gather(&Repo::at(dir.path()), false).unwrap_err();
/// assert_eq!(e.code(), 2);
/// assert!(e.to_string().starts_with("STOP"));
/// ```
pub fn gather(repo: &Repo, prune: bool) -> Result<String, Fail> {
    let git = |a: &[&str]| repo.git(a);
    // Like `start`, fetch only when the branch tracks something; a repo with no remote has nothing to fetch.
    let fetched = if git(&["rev-parse", "--abbrev-ref", "@{u}"]).is_some() {
        repo.fetch(None).map(|_| ())
    } else {
        Ok(())
    };
    let has = |f: &str| repo.path(&format!("{SD}/{f}")).exists();
    repo.check_session_files()?;
    let mut o = String::new();
    let br = repo
        .git_res(&["branch", "--show-current"])
        .unwrap_or_default();
    if let Some(a) = crate::addendum_of(repo, &br) {
        let _ = writeln!(
            o,
            "## NUMBER\nAddendum to session {a}  (branch {br}: keep the number, edit its log and NEXT-SESSION.md in place)"
        );
    } else {
        let _ = writeln!(
            o,
            "## NUMBER\nN={}  (greatest of Session:, logs, session branches, plus one)",
            number(repo)?
        );
    }
    if fetched.is_err() {
        let _ = writeln!(o, "fetch failed (numbers may be stale)");
    }
    let _ = writeln!(
        o,
        "## HOST\n{}  (finish records it as a `Host:` trailer on the session commit)",
        crate::local_host()
    );
    for f in ["CLAUDE.md", "AGENTS.md"] {
        if std::fs::read_to_string(repo.path(f))
            .is_ok_and(|t| t.to_lowercase().contains("handoff override"))
        {
            let _ = writeln!(
                o,
                "## RULES\nproject rules in {f} mention a handoff override: read that section first"
            );
        }
    }
    let _ = writeln!(o, "## FILES");
    for f in ["backlog.md", "design-decisions.md", "session-log.md"] {
        if has(f) {
            let _ = writeln!(o, "has {SD}/{f}");
        }
    }
    if let Ok(t) = crate::read_lossy(repo.path(&format!("{SD}/session-log.md"))) {
        if let Some(l) = t.lines().find(|l| l.contains("Last context save")) {
            let _ = writeln!(o, "{}", crate::render::unflag(l));
        }
    }
    if let Ok(t) = crate::read_lossy(repo.path(NEXT)) {
        // Quoted text, not this program's flags: see `render::unflag`.
        let t = crate::render::unflag_lines(&t);
        let _ = writeln!(o, "## NEXT-SESSION.md\n{}", t.trim_end());
    }
    if let Ok(t) = crate::read_lossy(repo.path(&format!("{SD}/backlog.md"))) {
        let t = crate::render::unflag_lines(&t);
        let _ = writeln!(o, "## backlog.md\n{}", t.trim_end());
    }
    let _ = writeln!(
        o,
        "## GIT\n{}",
        repo.git_or_marker(&["log", "--oneline", "-15"])
    );
    if let Some(base) = git(&["log", "-1", "--format=%H", "--", NEXT]).filter(|b| !b.is_empty()) {
        let range = format!("{base}..HEAD");
        let _ = writeln!(o, "-- since last save ({}):", &base[..7.min(base.len())]);
        let log = repo.git_or_marker(&["log", "--oneline", &range]);
        let all: Vec<&str> = log.lines().collect();
        let _ = writeln!(o, "{}", all[..all.len().min(25)].join("\n"));
        if all.len() > 25 {
            let _ = writeln!(
                o,
                "(+{} older commits; the last save is far back)",
                all.len() - 25
            );
        }
        let stat = repo.git_or_marker(&["diff", "--stat", &range]);
        let lines: Vec<&str> = stat.lines().collect();
        let from = lines.len().saturating_sub(25);
        let _ = writeln!(o, "{}", lines[from..].join("\n"));
    }
    let _ = writeln!(
        o,
        "-- status:\n{}",
        repo.git_or_marker(&crate::STATUS_SB)
            .lines()
            .take(20)
            .collect::<Vec<_>>()
            .join("\n")
    );
    if repo.run("sh", &["-c", "command -v ent"]).is_some()
        && git(&["rev-parse", "-q", "--verify", "origin/entomologist-data"]).is_some()
    {
        let mut c = crate::clean_cmd("ent");
        c.arg("list").current_dir(&repo.root);
        let r = crate::run_bounded(
            c,
            std::time::Duration::from_secs(ENT_SECS),
            ENT_BYTES,
            crate::Keep::Head,
        );
        let body = match &r.end {
            crate::End::TimedOut => format!("(ent list timed out at {ENT_SECS} s)"),
            // A failed or unstartable `ent list` prints as an empty list, as it always has.
            crate::End::Exited(s) if s.success() => {
                crate::render::ent_digest(r.stdout.text.trim_end(), 40, 100)
            }
            _ => crate::render::ent_digest("", 40, 100),
        };
        let _ = writeln!(o, "## ENT issues\n{body}");
    }
    if let Some(s) = crate::lattice::section(repo) {
        let _ = writeln!(o, "## LATTICE\n{s}");
    }
    if prune {
        let p = prune_cmd(repo, std::env::var("SESSION_PRUNE_CMD").ok().as_deref());
        if let Err(why) = &p {
            let _ = writeln!(o, "## PRUNE (unavailable: {why})");
        }
        if let Ok(p) = p {
            // Run with no arguments. Exit 1 is a report, not a failure; keep stdout and stderr.
            let mut c = std::process::Command::new(&p);
            c.current_dir(&repo.root);
            // Only the last lines are shown, so the end of each stream is what is kept.
            let r = crate::run_bounded(
                c,
                std::time::Duration::from_secs(PRUNE_SECS),
                PRUNE_BYTES,
                crate::Keep::Tail,
            );
            let both = format!("{}{}", r.stdout.text, r.stderr.text);
            // 124 is the code the `timeout` program used; the header keeps it for a timeout.
            let (code, t) = match &r.end {
                crate::End::Exited(s) => (s.code().unwrap_or(-1), both),
                crate::End::TimedOut => (124, both),
                crate::End::NotStarted(e) => (-1, e.clone()),
            };
            let l: Vec<&str> = t.lines().collect();
            let note = match (code, &r.end) {
                (_, crate::End::TimedOut) => format!(" — timed out at {PRUNE_SECS} s"),
                (0 | 1, _) => String::new(),
                (c, _) => format!(" — exit {c}: breakage, say so"),
            };
            let _ = writeln!(
                o,
                "## PRUNE (dry run, exit {code}{note})\n{}",
                l[l.len().saturating_sub(12)..].join("\n")
            );
            // `cut` is not said: only the last lines are printed, so the start is dropped
            // anyway. A stream still held open may lack its end, which is what is printed.
            if r.stdout.incomplete || r.stderr.incomplete {
                let _ = writeln!(
                    o,
                    "(output may be missing: a process the program left running still holds it open)"
                );
            }
        }
    }
    Ok(o)
}

/// Seconds the prune program may take.
const PRUNE_SECS: u64 = 90;
/// Seconds `ent list` may take in `gather`, and the bytes of its output kept: the digest shows
/// 40 lines of 100 characters at most.
const ENT_SECS: u64 = 20;
const ENT_BYTES: usize = 64 * 1024;
/// Bytes kept from the end of each of its streams; twelve lines are printed.
const PRUNE_BYTES: usize = 16 * 1024;

/// The program `gather --prune` runs: the path in `value` (`$SESSION_PRUNE_CMD`; a relative one
/// is relative to the root, where it runs), or why it is unavailable. No path is built in.
fn prune_cmd(repo: &Repo, value: Option<&str>) -> Result<std::path::PathBuf, String> {
    let v = value
        .filter(|v| !v.is_empty())
        .ok_or("SESSION_PRUNE_CMD is not set")?;
    let p = repo.path(v);
    if p.is_file() {
        Ok(p)
    } else {
        Err(format!("SESSION_PRUNE_CMD: {v} not found"))
    }
}

/// The value checks of [`finish`], which need no repository.
///
/// # Errors
/// [`Fail::Refused`] for a slug outside `[a-z0-9-]+` or a date not shaped `YYYY-MM-DD`.
///
/// # Examples
///
/// ```
/// use epitaxy::save::check_finish_args;
/// assert!(check_finish_args("cleanup-1", Some("2026-11-09")).is_ok());
/// assert!(check_finish_args("Bad", None).is_err());
/// assert!(check_finish_args("ok", Some("9/11")).is_err());
/// ```
pub fn check_finish_args(slug: &str, date: Option<&str>) -> Result<(), Fail> {
    if !crate::valid_slug(slug) {
        return Err(Fail::Refused(format!("bad slug '{slug}': use [a-z0-9-]+")));
    }
    if let Some(d) = date.filter(|d| !crate::valid_date(d)) {
        return Err(Fail::Refused(format!("bad date '{d}': use YYYY-MM-DD")));
    }
    Ok(())
}

/// Verify the written session files, update `session-log.md`, and commit them.
/// Returns the paths report, or an error with the exit code to use.
///
/// # Errors
/// [`Fail::Refused`] (exit 1, nothing changed) for a bad slug or date, a missing session file,
/// a `NEXT-SESSION.md` whose line 2 is not `Session: nn`, a number another session has passed,
/// a `session-log.md` that cannot be read or is not UTF-8, a rerun with nothing left to commit,
/// or other paths already staged.
/// [`Fail::Failed`] (exit 2) when git fails or the commit is rejected; the log is then restored
/// and the named files unstaged.
///
/// # Examples
///
/// ```
/// use epitaxy::{Repo, save::finish};
/// let e = finish(&Repo::at("."), 1, "../x", None).unwrap_err();
/// assert_eq!(e.code(), 1);
/// assert!(e.to_string().contains("bad slug"));
/// ```
pub fn finish(repo: &Repo, nn: u32, slug: &str, date: Option<&str>) -> Result<String, Fail> {
    finish_with(repo, nn, slug, date, None)
}

/// [`finish`] with an optional commit-message `body` (appended after a blank line; blank text
/// is ignored). On an addendum branch (`session-NN-addendum[-K]`, NN equal to `nn`) the existing
/// log and handoff are updated in place and the subject reads `session NN addendum: slug`.
///
/// # Errors
/// As [`finish`].
///
/// # Examples
///
/// ```
/// use epitaxy::{Repo, save::finish_with};
/// let e = finish_with(&Repo::at("."), 1, "../x", None, Some("- b")).unwrap_err();
/// assert_eq!(e.code(), 1);
/// ```
pub fn finish_with(
    repo: &Repo,
    nn: u32,
    slug: &str,
    date: Option<&str>,
    body: Option<&str>,
) -> Result<String, Fail> {
    check_finish_args(slug, date)?;
    let date = match date {
        Some(d) => d.to_string(),
        None => run("date", &["+%F"]).ok_or_else(|| Fail::Failed("cannot read the date".into()))?,
    };
    let file = format!("session-{nn:02}-{slug}-{date}.md");
    let fail = |m: String| Err(Fail::Refused(m));
    if !repo.path(&format!("{SD}/{file}")).exists() {
        return fail(format!("missing {SD}/{file}"));
    }
    let next =
        crate::read_lossy(repo.path(NEXT)).map_err(|e| Fail::Refused(format!("{NEXT}: {e}")))?;
    if next.lines().nth(1) != Some(&format!("Session: {nn}")) {
        return fail(format!("{NEXT} line 2 must be 'Session: {nn}'"));
    }
    let cur = number(repo)?;
    if cur > nn + 1 {
        return fail(format!(
            "number moved: another session passed {nn} (next free {})",
            cur - 1
        ));
    }
    let mut o = String::new();
    let len = next.lines().count();
    if len > 60 {
        let _ = writeln!(o, "warn: {NEXT} is {len} lines (target 60)");
    }
    let mut files = vec![format!("{SD}/{file}"), NEXT.to_string()];
    for f in ["backlog.md", "design-decisions.md"] {
        let p = format!("{SD}/{f}");
        let st = repo.git_res(&["status", "--porcelain", "--", &p])?;
        if !st.is_empty() {
            files.push(p);
        }
    }
    let logp = format!("{SD}/session-log.md");
    // No log is a repository without one; a log that cannot be read or is not UTF-8 is refused
    // rather than skipped, since writing it back would lose or change its bytes.
    let orig_log = match std::fs::read(repo.path(&logp)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return fail(format!("{logp}: {e}")),
        Ok(b) => match String::from_utf8(b) {
            Ok(t) => Some(t),
            Err(_) => return fail(format!("{logp} is not valid UTF-8; fix its encoding")),
        },
    };
    let mut new_log = None;
    if let Some(t) = &orig_log {
        // Edit line by line keeping each line's own terminator, so untouched bytes (CRLF, a
        // missing final newline) survive; new lines use the log's dominant style.
        let eol = if t.contains("\r\n") { "\r\n" } else { "\n" };
        let mut lines: Vec<String> = t.split_inclusive('\n').map(String::from).collect();
        let body = |l: &str| l.trim_end_matches(['\r', '\n']).to_string();
        let save = format!("**Last context save:** Session {nn} — {date}");
        match lines
            .iter_mut()
            .find(|l| l.starts_with("**Last context save:**"))
        {
            Some(l) => {
                let end = l[body(l).len()..].to_string();
                *l = save + &end;
            }
            None => {
                if let Some(f) = lines.first_mut().filter(|l| !l.ends_with('\n')) {
                    f.push_str(eol);
                }
                lines.insert(1.min(lines.len()), save + eol);
            }
        }
        if !lines.iter().any(|l| l.starts_with(&format!("| {nn} |"))) {
            if let Some(last) = lines.last_mut().filter(|l| !l.ends_with('\n')) {
                last.push_str(eol);
            }
            lines.push(format!(
                "| {nn} | {slug} | {date} | [{file}]({file}) |{eol}"
            ));
        }
        new_log = Some(lines.concat());
        files.push(logp.clone());
    }
    let mut pathspec = vec!["--"];
    pathspec.extend(files.iter().map(String::as_str));
    // Rerun after a save: every named file is tracked and clean, and the log needs no change.
    let mut status = vec!["status", "--porcelain"];
    status.extend_from_slice(&pathspec);
    let dirty = repo.git_res(&status)?;
    if dirty.is_empty() && new_log.as_ref() == orig_log.as_ref() {
        return Err(Fail::Refused(format!(
            "already saved: session {nn} files are committed and unchanged"
        )));
    }
    let staged = repo.git_res(&["diff", "--cached", "--name-only", "-z"])?;
    let pre_staged: Vec<&str> = staged
        .split('\0')
        .filter(|p| files.iter().any(|f| f == p))
        .collect();
    let stray: Vec<&str> = staged
        .split('\0')
        .filter(|p| !p.is_empty() && !files.iter().any(|f| f == p))
        .collect();
    if !stray.is_empty() {
        return Err(Fail::Refused(format!(
            "other paths are already staged; commit or unstage them first: {}",
            stray.join(", ")
        )));
    }
    if let Some(t) = &new_log {
        std::fs::write(repo.path(&logp), t)?;
    }
    let undo = |e: String| {
        if let Some(t) = &orig_log {
            let _ = std::fs::write(repo.path(&logp), t);
        }
        // Unstage only what this run staged: a file the user had staged stays staged.
        let mut reset = vec!["reset", "-q", "--"];
        reset.extend(
            files
                .iter()
                .map(String::as_str)
                .filter(|f| !pre_staged.contains(f)),
        );
        if reset.len() > 3 {
            let _ = repo.git_res(&reset);
        }
        Fail::Failed(format!("{e}\n(session-log.md restored, files unstaged)"))
    };
    let mut add = vec!["add"];
    add.extend_from_slice(&pathspec);
    repo.git_res(&add).map_err(undo)?;
    let br = repo
        .git_res(&["branch", "--show-current"])
        .unwrap_or_default();
    let mut msg = if crate::addendum_branch(&br) == Some(nn) {
        format!("session {nn} addendum: {slug}")
    } else {
        format!("session {nn}: {slug}")
    };
    if let Some(b) = body.map(str::trim).filter(|b| !b.is_empty()) {
        msg = format!("{msg}\n\n{b}");
    }
    // A trailer, so `epitaxy start` on any machine can say where this save happened.
    msg = format!("{msg}\n\nHost: {}", crate::local_host());
    let mut commit = vec!["commit", "-q", "-m", &msg];
    commit.extend_from_slice(&pathspec);
    repo.git_res(&commit).map_err(undo)?;
    let _ = writeln!(
        o,
        "{}\npaths:",
        repo.git(&["log", "-1", "--oneline"]).unwrap_or_default()
    );
    for f in &files {
        let _ = writeln!(o, "  {f}");
    }
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::{finish, prune_cmd};
    use crate::Repo;

    /// The README quotes these limits; a change must update it and this pin together.
    #[test]
    fn the_prune_and_ent_limits_are_the_documented_ones() {
        assert_eq!((super::PRUNE_SECS, super::PRUNE_BYTES), (90, 16 * 1024));
        assert_eq!((super::ENT_SECS, super::ENT_BYTES), (20, 64 * 1024));
    }

    #[test]
    fn prune_unavailable_has_a_reason() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repo::at(dir.path());
        for unset in [None, Some("")] {
            assert_eq!(
                prune_cmd(&repo, unset).unwrap_err(),
                "SESSION_PRUNE_CMD is not set"
            );
        }
        assert_eq!(
            prune_cmd(&repo, Some("/nonexistent/x")).unwrap_err(),
            "SESSION_PRUNE_CMD: /nonexistent/x not found"
        );
        // A directory is not a program; a relative path is looked up in the root.
        std::fs::create_dir(dir.path().join("d")).unwrap();
        assert!(prune_cmd(&repo, Some("d")).is_err());
        std::fs::write(dir.path().join("p"), "").unwrap();
        assert_eq!(prune_cmd(&repo, Some("p")).unwrap(), dir.path().join("p"));
    }

    #[test]
    fn finish_refuses_bad_slug_and_date() {
        let e = finish(&Repo::at("."), 1, "../x", None).unwrap_err();
        assert_eq!(e.code(), 1);
        assert!(e.to_string().contains("bad slug"), "{e}");
        let e = finish(&Repo::at("."), 1, "a|b", Some("2026-01-01")).unwrap_err();
        assert_eq!(e.code(), 1);
        assert!(e.to_string().contains("bad slug"), "{e}");
        let e = finish(&Repo::at("."), 1, "ok", Some("2026/01/01")).unwrap_err();
        assert_eq!(e.code(), 1);
        assert!(e.to_string().contains("bad date"), "{e}");
    }
}
