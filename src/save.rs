//! `session-save`: `gather` prints what a handoff needs; `finish` verifies and commits it.

use crate::{Fail, NEXT, Repo, SD, number, run};
use std::fmt::Write;

/// Print the handoff inputs: number, current handoff, commits since the last save, issues.
/// Never writes. `prune` adds the prune dry run.
///
/// # Errors
/// [`Fail::Failed`] when the repository has no session files (probably the wrong directory)
/// or the session number cannot be computed.
///
/// # Examples
///
/// ```
/// use session::{Repo, save::gather};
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
    if let Ok(t) = std::fs::read_to_string(repo.path(&format!("{SD}/session-log.md"))) {
        if let Some(l) = t.lines().find(|l| l.contains("Last context save")) {
            let _ = writeln!(o, "{l}");
        }
    }
    if let Ok(t) = crate::read_lossy(repo.path(NEXT)) {
        let _ = writeln!(o, "## NEXT-SESSION.md\n{}", t.trim_end());
    }
    if let Ok(t) = std::fs::read_to_string(repo.path(&format!("{SD}/backlog.md"))) {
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
        repo.git_or_marker(&["status", "-sb"])
            .lines()
            .take(20)
            .collect::<Vec<_>>()
            .join("\n")
    );
    if repo.run("sh", &["-c", "command -v ent"]).is_some()
        && git(&["rev-parse", "-q", "--verify", "origin/entomologist-data"]).is_some()
    {
        let _ = writeln!(
            o,
            "## ENT issues\n{}",
            crate::render::ent_digest(&repo.run("ent", &["list"]).unwrap_or_default(), 40, 100)
        );
    }
    if prune {
        let p = prune_script(std::env::var("HOME").ok().as_deref());
        if let Err(why) = &p {
            let _ = writeln!(o, "## PRUNE (unavailable: {why})");
        }
        if let Ok(p) = p {
            // Exit 1 is a report, not a failure (prune § exit codes); keep stdout and stderr.
            let r = std::process::Command::new("timeout")
                .args(["90", &p])
                .current_dir(&repo.root)
                .stdin(std::process::Stdio::null())
                .output();
            let (code, t) = match r {
                Ok(x) => (
                    x.status.code().unwrap_or(-1),
                    format!(
                        "{}{}",
                        String::from_utf8_lossy(&x.stdout),
                        String::from_utf8_lossy(&x.stderr)
                    ),
                ),
                Err(e) => (-1, e.to_string()),
            };
            let l: Vec<&str> = t.lines().collect();
            let note = match code {
                0 | 1 => String::new(),
                124 => " — timed out at 90 s".into(),
                c => format!(" — exit {c}: breakage, say so"),
            };
            let _ = writeln!(
                o,
                "## PRUNE (dry run, exit {code}{note})\n{}",
                l[l.len().saturating_sub(12)..].join("\n")
            );
        }
    }
    Ok(o)
}

/// The prune script under `home`, or why it is unavailable.
fn prune_script(home: Option<&str>) -> Result<String, String> {
    let h = home.ok_or("$HOME is unset")?;
    let p = format!("{h}/.local/bin/session-prune");
    if std::path::Path::new(&p).exists() {
        Ok(p)
    } else {
        Err(format!("{p} not found"))
    }
}

/// The value checks of [`finish`], which need no repository.
///
/// # Errors
/// [`Fail::Refused`] for a slug outside `[a-z0-9-]+` or a date not shaped `YYYY-MM-DD`.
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
/// a rerun with nothing left to commit, or other paths already staged.
/// [`Fail::Failed`] (exit 2) when git fails or the commit is rejected; the log is then restored
/// and the named files unstaged.
///
/// # Examples
///
/// ```
/// use session::{Repo, save::finish};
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
/// use session::{Repo, save::finish_with};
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
    let orig_log = std::fs::read_to_string(repo.path(&logp)).ok();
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
    use super::{finish, prune_script};
    use crate::Repo;

    #[test]
    fn prune_unavailable_has_a_reason() {
        assert!(prune_script(None).unwrap_err().contains("HOME"));
        assert!(
            prune_script(Some("/nonexistent-home"))
                .unwrap_err()
                .contains("not found")
        );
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
