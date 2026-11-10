//! `session-start`: one report that replaces the startup skill's reads.

use crate::{Fail, NEXT, Repo, SD, decisions_section, number_on};
use std::fmt::Write;

/// Most handoff lines printed (the handoff target is 60); the rest is cut with a marker.
const HANDOFF_LINES: usize = 100;
/// Most handoff bytes printed, so one huge line cannot flood the report.
const HANDOFF_BYTES: usize = 12_000;

/// Options for [`run`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Opts {
    /// Also print `git log -5` and `git status` (the agent harness normally injects them).
    pub git: bool,
    /// Hosts to sync-check over ssh, e.g. `box`.
    pub hosts: Vec<String>,
}

/// Repositories whose sync state is reported: `$SESSION_SYNC_REPOS` (colon-separated) or the
/// shared workspace repos.
pub(crate) fn sync_repos() -> Vec<String> {
    if let Ok(v) = std::env::var("SESSION_SYNC_REPOS") {
        return v
            .split(':')
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
    }
    let h = std::env::var("HOME").unwrap_or_default();
    ["projects", "projects/tools", "projects/ref"]
        .iter()
        .map(|r| format!("{h}/{r}"))
        .collect()
}

fn first_line(s: Option<String>) -> String {
    match s {
        None => "(git failed)".into(),
        Some(s) => s.lines().next().map(String::from).unwrap_or_default(),
    }
}

/// Whether `h` is a plain host name: `[A-Za-z0-9._-]+`, not starting with `-` (an ssh option).
///
/// # Examples
///
/// ```
/// use session::start::valid_host;
/// assert!(valid_host("box") && valid_host("box.lan"));
/// assert!(!valid_host("-oProxyCommand=x"), "would be read as an ssh option");
/// assert!(!valid_host("h;rm") && !valid_host("u@h") && !valid_host(""));
/// ```
pub fn valid_host(h: &str) -> bool {
    !h.is_empty()
        && !h.starts_with('-')
        && h.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Quote `s` as one POSIX shell word.
pub(crate) fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The remote shell snippet that reports each repo's sync state. A repo under `home` is
/// addressed as `"$HOME"/<relative path>` so the remote home applies; any other path is used as is.
pub(crate) fn remote_script(repos: &[String], home: &str) -> String {
    repos
        .iter()
        .map(|r| {
            let p = match r
                .strip_prefix(home)
                .filter(|_| !home.is_empty())
                .and_then(|t| t.strip_prefix('/'))
            {
                Some(rel) => format!("\"$HOME\"/{}", shell_quote(rel)),
                None => shell_quote(r),
            };
            format!(
                r#"p={p}; git -C "$p" fetch -q 2>&1; printf '%-8s %s dirty=%s\n' "$(basename "$p")" "$(git -C "$p" status -sb | head -1)" "$(git -C "$p" status --porcelain | wc -l)";"#
            )
        })
        .collect()
}

/// Run `script` on `host` over ssh: no password prompt, 6 s to connect, 20 s in all.
fn ssh_check(host: &str, script: &str) -> Option<String> {
    crate::run(
        "timeout",
        &[
            "20",
            "ssh",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=6",
            "--",
            host,
            script,
        ],
    )
}

/// Split a default ref such as `origin/main` into remote and branch.
fn split_default(def: &str) -> (&str, &str) {
    def.split_once('/').unwrap_or(("origin", def))
}

/// Whether a `git status -sb` header reports `[... behind N]`; branch names do not count.
fn is_behind(status: &str) -> bool {
    status.rsplit_once('[').is_some_and(|(_, b)| {
        b.trim_end_matches(']')
            .split(", ")
            .any(|p| p.starts_with("behind "))
    })
}

/// What to print about the default branch's handoff. Its full text is shown only when it is newer
/// than this branch's (a higher `Session:`) or this branch has none; otherwise one marker line,
/// so an older copy never repeats most of the branch's own handoff.
///
/// # Examples
///
/// ```
/// use session::start::default_branch_handoff;
/// let stat = " NEXT.md | 2 +-\n 1 file changed, 1 insertion(+), 1 deletion(-)";
/// let older = default_branch_handoff(
///     Some("# H\nSession: 406\n"),
///     Some("# H\nSession: 405\nlong"),
///     stat,
///     "origin/main",
/// );
/// assert!(older.starts_with("origin/main handoff suppressed (Session: 405"));
/// let none = default_branch_handoff(Some("# H\nSession: 3\n"), None, stat, "origin/main");
/// assert!(none.ends_with("(origin/main has no handoff)"));
/// ```
pub fn default_branch_handoff(
    ours: Option<&str>,
    theirs: Option<&str>,
    stat: &str,
    def: &str,
) -> String {
    let summary = stat.lines().last().unwrap_or("").trim();
    let (ours_n, theirs_n) = (
        ours.and_then(crate::last_save),
        theirs.and_then(crate::last_save),
    );
    match (ours_n, theirs_n, theirs) {
        (Some(o), Some(t), _) if t <= o => format!(
            "{def} handoff suppressed (Session: {t}, this branch's is {o}); diff: {summary}"
        ),
        (_, _, Some(text)) => format!(
            "{stat}\n-- {def} handoff:\n{}",
            crate::render::cap(text, HANDOFF_LINES, HANDOFF_BYTES, &format!("{def}:{NEXT}"))
        ),
        _ => format!("{stat}\n({def} has no handoff)"),
    }
}

/// Gather the worktree rows with a handful of git calls and render the section.
fn worktrees_section(repo: &Repo, def: &str) -> Option<String> {
    use crate::worktrees::{Agents, Row, is_agent, parse, section};
    let root = repo.root.to_string_lossy();
    let git = |a: &[&str]| repo.git(a);
    let git_in = |d: &str, a: &[&str]| repo.git_in(d, a);
    let all = parse(&git(&["worktree", "list", "--porcelain"])?);
    let prunable = all.iter().filter(|w| w.prunable).count();
    let live: Vec<_> = all.iter().filter(|w| !w.prunable && !w.bare).collect();
    if live.len() < 2 {
        return None;
    }
    let merged: Vec<String> = git(&["branch", "--merged", def, "--format=%(refname:short)"])
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect();
    let mut agents = Agents::default();
    let mut rows = Vec::new();
    for w in live {
        if is_agent(&w.path) {
            agents.total += 1;
            if w.branch.as_ref().is_some_and(|b| merged.contains(b)) {
                agents.merged += 1;
            }
            continue;
        }
        let ab = git_in(
            &w.path,
            &[
                "rev-list",
                "--left-right",
                "--count",
                &format!("{def}...HEAD"),
            ],
        )
        .and_then(|s| {
            let mut it = s.split_whitespace().map(|n| n.parse::<u32>().ok());
            let (behind, ahead) = (it.next()??, it.next()??);
            Some((ahead, behind))
        });
        rows.push(Row {
            path: w.path.clone(),
            branch: w.branch.clone().unwrap_or_else(|| "(detached)".into()),
            current: w.path == *root,
            ahead_behind: ab,
            dirty: git_in(&w.path, &["status", "--porcelain"]).map(|s| s.lines().count()),
            age: git_in(&w.path, &["log", "-1", "--format=%cr"]).unwrap_or_default(),
            last_save: crate::read_lossy(format!("{}/{NEXT}", w.path))
                .ok()
                .and_then(|t| crate::last_save(&t)),
        });
    }
    let home = std::env::var("HOME").unwrap_or_default();
    section(&rows, &agents, prunable, &home)
}

/// Build the startup report.
///
/// # Errors
/// [`Fail::Failed`] (exit 2) when the repository, the session files or the number cannot be read.
pub fn run(repo: &Repo, o: &Opts) -> Result<String, Fail> {
    let root = &repo.root;
    let git = |a: &[&str]| repo.git(a);
    repo.check_session_files()?;
    let repos = sync_repos();
    let home = std::env::var("HOME").unwrap_or_default();
    let has_upstream = git(&["rev-parse", "--abbrev-ref", "@{u}"]).is_some();
    let home_path = std::path::Path::new(&home);
    let in_cc = !home.is_empty()
        && root
            .canonicalize()
            .ok()
            .zip(home_path.join("projects").canonicalize().ok())
            .is_some_and(|(r, cc)| r.starts_with(cc));
    // The WORKSPACE rows describe `~/projects`; elsewhere they are noise unless the list was asked for.
    let show_ws = in_cc || std::env::var_os("SESSION_SYNC_REPOS").is_some();
    let here = root.canonicalize().ok();
    // Start every other repo's fetch now: they overlap with the current repo's fetch, the
    // numbering and the ssh checks, and are joined at the WORKSPACE section. A repo that is the
    // current one (fetched below) is skipped.
    let fan: Vec<_> = repos
        .iter()
        .map(|r| {
            let done = has_upstream && here.is_some() && root.join(r).canonicalize().ok() == here;
            (show_ws && !done).then(|| {
                let (repo, r) = (repo.clone(), r.clone());
                std::thread::spawn(move || {
                    let failed = repo.fetch(Some(&r)).is_err();
                    (failed, first_line(repo.git_in(&r, &["status", "-sb"])))
                })
            })
        })
        .collect();
    // The ssh checks run while everything else does; they are joined last.
    let ssh: Vec<_> = o
        .hosts
        .iter()
        .map(|h| {
            valid_host(h).then(|| {
                let (h, script) = (h.clone(), remote_script(&repos, &home));
                std::thread::spawn(move || ssh_check(&h, &script))
            })
        })
        .collect();
    let mut out = String::new();
    let (next_text, next_err) = match crate::read_lossy(repo.path(NEXT)) {
        Ok(t) => (Some(t), None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (None, None),
        Err(e) => (None, Some(e.to_string())),
    };
    // Fetch before numbering: `number()` counts remote session branches, which must be current.
    let fetch_failed = has_upstream && repo.fetch(None).is_err();
    let br = repo
        .git_res(&["branch", "--show-current"])
        .map_err(|e| Fail::Failed(format!("cannot number the session: {e}")))?;
    let n = number_on(repo, &br)
        .map_err(|e| Fail::Failed(format!("cannot number the session: {e}")))?;
    let prev = repo.latest_log();
    let last = next_text.as_deref().and_then(crate::last_save);
    let prev_desc = match (&prev, last) {
        (Some(l), _) => {
            format!(
                "{} ({}, {})",
                l.number,
                l.name,
                l.date.as_deref().unwrap_or("undated")
            )
        }
        (None, Some(l)) => format!("{l}"),
        (None, None) => "none found".into(),
    };
    if let Some(a) = crate::addendum_of(repo, &br) {
        let _ = writeln!(
            out,
            "Addendum to session {a}. Previous session: {prev_desc}."
        );
        let _ = writeln!(
            out,
            "(Branch `{br}` is an addendum branch: keep number {a}, edit its log and NEXT-SESSION.md in place; `session-save finish {a} <slug>` commits it as an addendum.)"
        );
    } else {
        let _ = writeln!(out, "This is Session {n}. Previous session: {prev_desc}.");
        let _ = writeln!(
            out,
            "(`Session:` in the handoff is the last save; this number is that plus one, checked against logs and session branches.)"
        );
    }

    let _ = writeln!(out, "\n## SYNC");
    if has_upstream {
        if fetch_failed {
            let _ = writeln!(out, "fetch failed (numbers may be stale)");
        }
        let st = first_line(git(&["status", "-sb"]));
        let _ = writeln!(out, "{st}");
        if is_behind(&st) {
            let _ = writeln!(
                out,
                ">>> BEHIND: tell the user and `git pull --ff-only` before trusting the handoff"
            );
        }
    } else {
        let _ = writeln!(out, "(no upstream)");
    }
    let def = git(&["symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD"])
        .unwrap_or_else(|| "origin/main".into());
    // `Some(true)` once verified; the `origin/master` fallback is verified only if it is needed.
    let (def, known) = if git(&["rev-parse", "-q", "--verify", &def]).is_some() {
        (def, Some(true))
    } else {
        ("origin/master".to_string(), None)
    };
    if !br.is_empty()
        && br != split_default(&def).1
        && known.unwrap_or_else(|| git(&["rev-parse", "-q", "--verify", &def]).is_some())
    {
        let _ = writeln!(out, "\n## NOT ON DEFAULT BRANCH ({br}) vs {def}");
        if let Some(stat) = git(&["diff", "--stat", &def, "--", NEXT]).filter(|s| !s.is_empty()) {
            let theirs = git(&["show", &format!("{def}:{NEXT}")]);
            let _ = writeln!(
                out,
                "{}",
                default_branch_handoff(next_text.as_deref(), theirs.as_deref(), &stat, &def)
            );
        } else {
            let _ = writeln!(out, "(handoff identical)");
        }
    }

    if let Some(w) = worktrees_section(repo, &def) {
        let _ = writeln!(out, "\n## WORKTREES\n{}", w.trim_end());
    }

    let _ = writeln!(out, "\n## HANDOFF");
    match &next_text {
        Some(t) => {
            let (shown, rep) = crate::render::render(t);
            let _ = writeln!(
                out,
                "{}",
                crate::render::cap(&shown, HANDOFF_LINES, HANDOFF_BYTES, NEXT)
            );
            if let Some(m) = crate::render::marker(&rep, NEXT) {
                let _ = writeln!(out, "{m}");
            }
        }
        None => {
            let what =
                next_err.map_or_else(|| "missing".to_string(), |e| format!("unreadable: {e}"));
            let _ = writeln!(
                out,
                "({what}; newest log: {})",
                prev.as_ref().map_or("none", |l| &l.file)
            );
        }
    }

    if let Some(file) = prev.as_ref().map(|l| &l.file) {
        let lacks = next_text
            .as_deref()
            .is_none_or(|t| !t.to_lowercase().contains("decisions"));
        if lacks {
            if let Ok(t) = crate::read_lossy(repo.path(&format!("{SD}/{file}"))) {
                let d = decisions_section(&t, 30);
                if !d.is_empty() {
                    let _ = writeln!(
                        out,
                        "\n## DECISIONS ({file}; the handoff has no decisions block)\n{d}"
                    );
                }
            }
        }
    }

    if o.git {
        let _ = writeln!(out, "\n## GIT");
        let _ = writeln!(out, "{}", repo.git_or_marker(&["log", "--oneline", "-5"]));
        for l in repo.git_or_marker(&["status", "-s"]).lines().take(15) {
            let _ = writeln!(out, "{l}");
        }
    }

    if show_ws {
        let _ = writeln!(out, "\n## WORKSPACE");
        // Joined in input order so the text does not depend on which fetch finishes first.
        let rows: Vec<_> = repos
            .iter()
            .zip(fan)
            .map(|(r, job)| match job {
                Some(j) => j.join().unwrap_or_default(),
                None => (false, first_line(repo.git_in(r, &["status", "-sb"]))),
            })
            .collect();
        let hooks = repos
            .iter()
            .find(|r| r.ends_with("/projects"))
            .map(|r| repo.git_in(r, &["config", "core.hooksPath"]));
        for (r, (failed, st)) in repos.iter().zip(&rows) {
            let name = r.rsplit('/').next().unwrap_or(r);
            let _ = writeln!(out, "{name:<8} {st}");
            if *failed {
                let _ = writeln!(out, "fetch failed: {name}");
            }
        }
        if let Some(hp) = hooks {
            let hp = hp.unwrap_or_else(|| "UNSET".into());
            let _ = writeln!(
                out,
                "hooksPath={hp}{}",
                if hp == "hooks" {
                    ""
                } else {
                    "  <<< expected: hooks"
                }
            );
        }
    }
    for (h, job) in o.hosts.iter().zip(ssh) {
        let _ = writeln!(out, "\n## {}", h.to_uppercase());
        let Some(job) = job else {
            let _ = writeln!(out, "(invalid host name, not contacted)");
            continue;
        };
        match job.join().unwrap_or_default() {
            Some(t) => {
                let _ = writeln!(out, "{t}");
            }
            None => {
                let _ = writeln!(out, "(unreachable or ssh failed)");
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::default_branch_handoff as f;
    use super::{is_behind, remote_script, shell_quote, split_default, valid_host};

    #[test]
    fn behind_reads_the_bracket_not_the_branch_name() {
        assert!(is_behind("## main...origin/main [behind 2]"));
        assert!(is_behind("## main...origin/main [ahead 1, behind 3]"));
        assert!(!is_behind("## feat/behind-x...origin/feat/behind-x"));
        assert!(!is_behind("## main...origin/main [ahead 1]"));
        assert!(!is_behind("## main...origin/main [gone]"));
    }

    #[test]
    fn hosts_are_validated() {
        assert!(valid_host("box") && valid_host("a.b_c-1"));
        assert!(!valid_host("") && !valid_host("-oProxyCommand=x") && !valid_host("a b"));
        assert!(!valid_host("h;rm") && !valid_host("u@h"));
    }

    #[test]
    fn quoting_survives_metacharacters() {
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        let s = remote_script(&["/home/u/projects/x y; rm".into(), "/opt/r".into()], "/home/u");
        assert!(s.contains(r#"p="$HOME"/'projects/x y; rm';"#), "{s}");
        assert!(s.contains("p='/opt/r';"), "{s}");
    }

    #[test]
    fn default_ref_names_its_remote() {
        assert_eq!(split_default("upstream/main"), ("upstream", "main"));
        assert_eq!(split_default("origin/feat/x"), ("origin", "feat/x"));
    }

    #[test]
    fn remote_script_parses_as_shell() {
        // Syntax check only (`sh -n`); the script is never run against a host.
        let repos = [
            "/home/u/projects".to_string(),
            "/home/u/it's a dir; $(rm -rf x)".to_string(),
            "/opt/`x`".to_string(),
        ];
        for home in ["/home/u", ""] {
            let s = remote_script(&repos, home);
            let o = std::process::Command::new("sh")
                .args(["-n", "-c", &s])
                .output()
                .unwrap();
            assert!(
                o.status.success(),
                "{}\n{s}",
                String::from_utf8_lossy(&o.stderr)
            );
        }
        assert_eq!(remote_script(&[], "/h"), "");
    }

    const STAT: &str = " NEXT.md | 2 +-\n 1 file changed, 1 insertion(+), 1 deletion(-)";

    #[test]
    fn older_default_is_one_line() {
        let r = f(
            Some("# H\nSession: 406\nbody"),
            Some("# H\nSession: 405\nlong"),
            STAT,
            "origin/main",
        );
        assert_eq!(r.lines().count(), 1);
        assert!(r.contains("suppressed") && r.contains("405") && r.contains("1 file changed"));
        assert!(!r.contains("long"));
    }

    #[test]
    fn newer_default_is_shown_in_full() {
        let r = f(
            Some("# H\nSession: 405\n"),
            Some("# H\nSession: 406\nnewer text"),
            STAT,
            "origin/main",
        );
        assert!(r.contains("newer text") && r.contains(STAT));
    }

    #[test]
    fn branch_without_handoff_shows_default() {
        let r = f(None, Some("# H\nSession: 3\nx"), STAT, "origin/main");
        assert!(r.contains("handoff:\n# H"));
    }

    #[test]
    fn default_without_handoff_says_so() {
        assert!(f(Some("# H\nSession: 3\n"), None, STAT, "origin/main").contains("no handoff"));
    }
}
