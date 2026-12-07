//! `epitaxy start`: one report in place of reading each file by hand.

use crate::{Fail, NEXT, Repo, SD, decisions_section, number_on};
use std::fmt::Write;

/// Most handoff lines printed (the handoff target is 60); the rest is cut with a marker.
const HANDOFF_LINES: usize = 100;
/// Most handoff bytes printed, so one huge line cannot flood the report.
const HANDOFF_BYTES: usize = 12_000;

/// Non-merge commits after the last save at which the handoff is flagged as not covering them.
const STALE_COMMITS: u32 = 10;
/// Days since the last save at which the handoff is flagged as old.
const STALE_DAYS: u64 = 30;

/// Options for [`run`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Opts {
    /// Also print `git log -5` and `git status` (the agent harness normally injects them).
    pub git: bool,
    /// Hosts to sync-check over ssh, added to those `$SESSION_HOSTS` names.
    pub hosts: Vec<String>,
}

/// The names this machine goes by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Local {
    /// The first label, lowercased ([`crate::short_host`]): the name printed and recorded.
    pub(crate) short: String,
    /// The name as `hostname` or `$SESSION_HOST` gave it ([`crate::local_name`]).
    pub(crate) full: String,
}

impl Local {
    /// This machine, from the full name it was given.
    pub(crate) fn named(full: &str) -> Self {
        Local {
            short: crate::short_host(full),
            full: full.trim().to_string(),
        }
    }
}

/// Whether the listed host `h` is this machine, and so is not contacted. A name without a dot
/// is, when it is the local short name. A dotted name is only when it is the whole local name:
/// `alpha.example.org` is not assumed to be the machine called `alpha`, since skipping another
/// machine hides its state and asking this one over ssh merely costs a call. An IPv4 address is
/// never assumed local. Case is ignored.
fn is_local(h: &str, local: &Local) -> bool {
    let h = h.trim();
    if h.parse::<std::net::Ipv4Addr>().is_ok() {
        false
    } else if h.contains('.') {
        h.eq_ignore_ascii_case(&local.full)
    } else {
        h.eq_ignore_ascii_case(&local.short)
    }
}

/// Whether a `Host:` trailer names this machine. `epitaxy save finish` writes the short name
/// ([`crate::local_host`]), so that is what it is compared with; a trailer holding the whole
/// local name matches too. Two machines that share a short name cannot be told apart here.
fn saved_here(trailer: &str, local: &Local) -> bool {
    let t = trailer.trim();
    t.eq_ignore_ascii_case(&local.short) || t.eq_ignore_ascii_case(&local.full)
}

/// The hosts to check: `$SESSION_HOSTS`, then `extra`, without repeats. Names are compared in
/// full, ignoring case, so `a.example.com` and `a.example.org` are two hosts; every name for
/// the `local` machine ([`is_local`]) counts as one.
pub(crate) fn check_hosts(extra: &[String], local: &Local) -> Vec<String> {
    let mut all = crate::split_hosts(&std::env::var("SESSION_HOSTS").unwrap_or_default());
    all.extend(extra.iter().cloned());
    dedup_hosts(all, local)
}

fn dedup_hosts(mut all: Vec<String>, local: &Local) -> Vec<String> {
    let mut seen = Vec::new();
    all.retain(|h| {
        let s = if is_local(h, local) {
            // No other key can equal this one: it is not a host name.
            "\0local".to_string()
        } else {
            h.trim().to_lowercase()
        };
        !seen.contains(&s) && {
            seen.push(s);
            true
        }
    });
    all
}

/// The host line and its staleness flags: where this run is, when and where the last save was,
/// and how much landed since. `now` is seconds since the Unix epoch.
pub(crate) fn save_lines(local: &Local, last: Option<&crate::LastSave>, now: u64) -> String {
    let host = local.short.as_str();
    let Some(l) = last else {
        return format!("Host: {host}. Last save: none committed.\n");
    };
    let days = now.saturating_sub(l.epoch) / 86_400;
    let age = match days {
        0 => "today".to_string(),
        1 => "1 day ago".to_string(),
        d => format!("{d} days ago"),
    };
    let sha = &l.sha[..7.min(l.sha.len())];
    let on = l
        .host
        .as_deref()
        .map_or(String::new(), |h| format!(" on {h}"));
    let mut o = format!(
        "Host: {host}. Last save: {age}{on} ({sha}); {} commit{} since.\n",
        l.since,
        if l.since == 1 { "" } else { "s" }
    );
    if let Some(h) = l.host.as_deref().filter(|h| !saved_here(h, local)) {
        let _ = writeln!(
            o,
            ">>> LAST SAVE WAS ON {h}: uncommitted files, builds and services there are not on {host}"
        );
    }
    if l.since >= STALE_COMMITS {
        let _ = writeln!(
            o,
            ">>> STALE HANDOFF: {} commits landed after the last save and it does not cover them (`git log --oneline {sha}..HEAD`)",
            l.since
        );
    }
    if days >= STALE_DAYS {
        let _ = writeln!(
            o,
            ">>> OLD HANDOFF: saved {days} days ago; check its claims against the tree before acting on them"
        );
    }
    o
}

/// The flag for one row of a remote sync report
/// (`<name> <status> tracked=N untracked=N unpushed=N`) when that copy holds work
/// that is not pushed: commits ahead of its upstream, commits not on the fetched remote when the branch has
/// no upstream or its upstream is gone, or changes to tracked files. Untracked files are in the
/// row and raise no flag; neither does a `MISSING` row or any other line.
///
/// # Examples
///
/// ```
/// use epitaxy::start::stranded;
/// let l = "proj     ## main...origin/main [ahead 2, behind 1] tracked=3 untracked=9 unpushed=2";
/// assert_eq!(stranded(l).as_deref(), Some("proj: ahead 2, 3 tracked changes"));
/// let l = "x        ## feat tracked=0 untracked=0 unpushed=1";
/// assert_eq!(stranded(l).as_deref(), Some("x: 1 commit not on the fetched remote"));
/// let l = "x        ## feat...origin/feat [gone] tracked=0 untracked=0 unpushed=4";
/// assert_eq!(stranded(l).as_deref(), Some("x: 4 commits not on the fetched remote"));
/// assert_eq!(stranded("ref      ## main...origin/main tracked=0 untracked=5 unpushed=0"), None);
/// let behind = "x        ## feat/ahead-1...origin/feat/ahead-1 [behind 4] tracked=0 untracked=0 unpushed=0";
/// assert_eq!(stranded(behind), None);
/// assert_eq!(stranded("gone     MISSING (no git repository at this path)"), None);
/// ```
pub fn stranded(line: &str) -> Option<String> {
    // The three counts are read from the right: the name and the branch may hold anything.
    let num = |s: &str| s.trim().parse::<u32>().ok();
    let (rest, unpushed) = line.rsplit_once(" unpushed=")?;
    let (rest, untracked) = rest.rsplit_once(" untracked=")?;
    let (rest, tracked) = rest.rsplit_once(" tracked=")?;
    let (unpushed, _, tracked) = (num(unpushed)?, num(untracked)?, num(tracked)?);
    let (name, status) = rest.split_once(" ## ")?;
    let bracket = status
        .rsplit_once(" [")
        .and_then(|(_, b)| b.strip_suffix(']'));
    let ahead = bracket.and_then(|b| b.split(", ").find_map(|p| p.strip_prefix("ahead ")));
    // With a live upstream `ahead` is the count; without one, the commits no remote has.
    let no_upstream = !status.contains("...") || bracket == Some("gone");
    let plural = |n: u32| if n == 1 { "" } else { "s" };
    let mut parts = Vec::new();
    parts.extend(ahead.map(|n| format!("ahead {n}")));
    if no_upstream && unpushed > 0 {
        parts.push(format!(
            "{unpushed} commit{} not on the fetched remote",
            plural(unpushed)
        ));
    }
    if tracked > 0 {
        parts.push(format!("{tracked} tracked change{}", plural(tracked)));
    }
    (!parts.is_empty()).then(|| format!("{}: {}", name.trim(), parts.join(", ")))
}

/// Most lines and bytes of one host's ssh output printed, and most `>>> STRANDED` flags per host.
const HOST_LINES: usize = 40;
const HOST_BYTES: usize = 4_000;
const HOST_FLAGS: usize = 10;

/// One host's section body: its rows, capped, then a flag per row [`stranded`] picks out. The
/// flags are read from the whole text, so a row cut from the display is still flagged.
///
/// The rows are another machine's output, so each goes through [`crate::render::unflag`]
/// first: no control character is printed, and a row that would open with `>>>` gets a
/// backslash, leaving the flags written here as the only lines with that mark.
fn host_report(h: &str, text: &str) -> String {
    let rows: Vec<String> = text.lines().map(crate::render::unflag).collect();
    let text = rows.join("\n");
    let mut o = crate::render::cap(&text, HOST_LINES, HOST_BYTES, &format!("ssh {h}"));
    o.push('\n');
    let flags: Vec<String> = rows.iter().filter_map(|r| stranded(r)).collect();
    for s in flags.iter().take(HOST_FLAGS) {
        let _ = writeln!(
            o,
            ">>> STRANDED ON {h}: {} — commits or changes there that are not pushed",
            crate::render::clip(s, 120)
        );
    }
    if flags.len() > HOST_FLAGS {
        let _ = writeln!(
            o,
            "(+{} more repositories with unpushed work on {h})",
            flags.len() - HOST_FLAGS
        );
    }
    o
}

/// Printed under a named host when no repository is listed to check there.
const NO_REPOS: &str =
    "(no repositories listed; SESSION_SYNC_REPOS names them, `.` for this repository)";

/// Repositories whose sync state is reported: the paths `$SESSION_SYNC_REPOS` lists, with `.`
/// meaning the repository at `root`. Unset or empty lists none; no path is built in.
pub(crate) fn sync_repos(root: &std::path::Path) -> Vec<String> {
    parse_sync_repos(
        &std::env::var("SESSION_SYNC_REPOS").unwrap_or_default(),
        root,
    )
}

/// Split a colon-separated repository list, dropping empty entries. The entry `.` becomes the
/// absolute `root`, so its row is labelled with the directory's name and [`remote_script`] can
/// place it under the remote home; every other entry is kept as written.
fn parse_sync_repos(list: &str, root: &std::path::Path) -> Vec<String> {
    list.split(':')
        .filter(|s| !s.is_empty())
        .map(|s| {
            if s == "." {
                // Not canonicalized: `remote_script` matches `$HOME` as a string prefix.
                let abs = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
                abs.to_string_lossy().into_owned()
            } else {
                s.to_string()
            }
        })
        .collect()
}

fn first_line(s: Option<String>) -> String {
    match s {
        None => "(git failed)".into(),
        Some(s) => s.lines().next().map(String::from).unwrap_or_default(),
    }
}

/// The `## WORKSPACE` status of the listed repository `r`. A directory inside another
/// repository gets the `MISSING` text a checked host prints for it ([`remote_script`]), not
/// the outer repository's state.
fn local_row(repo: &Repo, r: &str) -> String {
    match repo.git_in(r, &["rev-parse", "--show-prefix"]) {
        Some(prefix) if !prefix.is_empty() => "MISSING (no git repository at this path)".into(),
        _ => first_line(repo.git_in(r, &crate::STATUS_SB)),
    }
}

/// Whether `h` is a plain host name: `[A-Za-z0-9._-]+`, not starting with `-` (an ssh option).
///
/// # Examples
///
/// ```
/// use epitaxy::start::valid_host;
/// assert!(valid_host("alpha") && valid_host("box.example"));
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
///
/// One row per repo, read by [`stranded`]; it needs `git` and POSIX `sh` utilities only:
///
/// ```text
/// <name>   <first line of git status -sb> tracked=N untracked=N unpushed=N
/// <name>   MISSING (no git repository at this path)
/// ```
///
/// A path that is a directory inside another repository is `MISSING` too (its `--show-prefix`
/// is not empty): its row would repeat the outer repository's state under the wrong name.
/// A row whose fetch failed is followed by a `<name> FETCH FAILED (...)` line: its counts are
/// against whatever refs an earlier fetch left. The status line is asked for with
/// `status.aheadBehind=true`, so a checkout configured to hide the counts still prints
/// `[ahead N]`, which [`stranded`] and the `BEHIND` flag read.
///
/// `tracked` counts changed tracked files, `untracked` the untracked entries, and `unpushed` the
/// commits on `HEAD` that no remote-tracking branch of one remote has (0 when `HEAD` has no
/// commit). That remote is the one fetched: the branch's (`branch.<name>.remote`), else
/// `origin`. The refs of any other remote are not refreshed, so they are not counted: a stale
/// one would still "have" the commits and hide them. When the chosen name is no configured
/// remote (no `origin`, a detached `HEAD`, a branch tracking a local one), git's own default is
/// fetched and every remote counts, as before.
///
/// The fetch prunes, for the same reason: it removes the refs of branches deleted in that
/// remote, in that checkout, and nothing else.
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
                concat!(
                    r#"p={p}; n=$(basename "$p"); f=0; "#,
                    r#"if [ -z "$(git -C "$p" rev-parse --show-prefix 2>&1)" ]; then "#,
                    r#"m=$(git -C "$p" config "branch.$(git -C "$p" symbolic-ref -q --short HEAD).remote" 2>/dev/null); "#,
                    r#"m=${{m:-origin}}; "#,
                    r#"if git -C "$p" config "remote.$m.url" >/dev/null 2>&1; "#,
                    r#"then git -C "$p" fetch -q --prune "$m" 2>&1 || f=1; x="--remotes=$m"; "#,
                    r#"else git -C "$p" fetch -q --prune 2>&1 || f=1; x=--remotes; fi; "#,
                    r#"s=$(git -C "$p" status --porcelain 2>/dev/null); "#,
                    r#"printf '%-8s %s tracked=%s untracked=%s unpushed=%s\n' "$n" "#,
                    r#""$(git -C "$p" -c status.aheadBehind=true status -sb | head -1)" "#,
                    r#""$(printf '%s\n' "$s" | grep -c '^[^?]')" "#,
                    r#""$(printf '%s\n' "$s" | grep -c '^??')" "#,
                    r#""$(git -C "$p" rev-list --count HEAD --not "$x" 2>/dev/null || echo 0)"; "#,
                    r#"[ "$f" = 0 ] || printf '%-8s FETCH FAILED (this row is counted against refs fetched earlier)\n' "$n"; "#,
                    r#"else printf '%-8s MISSING (no git repository at this path)\n' "$n"; fi;"#
                ),
                p = p
            )
        })
        .collect()
}

/// Seconds an ssh check may take with no repository to fetch: connecting and the shell.
const SSH_BASE_SECS: u64 = 10;
/// Seconds added per listed repository, since the remote script fetches each in turn.
const SSH_REPO_SECS: u64 = 10;
/// The most an ssh check may take however many repositories are listed: a start must end.
const SSH_MAX_SECS: u64 = 120;
/// Bytes of a host's output kept: far more than the [`HOST_LINES`] rows shown, so the flags
/// still see rows the display cuts, yet a flooding host cannot fill memory.
const SSH_BYTES: usize = 64 * 1024;

/// Seconds the ssh check of `repos` repositories may take: 20 for one, 10 more for each
/// further one, at most [`SSH_MAX_SECS`].
fn ssh_secs(repos: usize) -> u64 {
    let per = SSH_REPO_SECS.saturating_mul(u64::try_from(repos).unwrap_or(u64::MAX));
    SSH_BASE_SECS.saturating_add(per).min(SSH_MAX_SECS)
}

/// Run `script` on `host` over ssh: no password prompt, 6 s to connect, `secs` in all.
fn ssh_check(host: &str, script: &str, secs: u64) -> crate::Ran {
    let mut c = crate::clean_cmd("ssh");
    c.args([
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=6",
        "--",
        host,
        script,
    ]);
    crate::run_bounded(
        c,
        std::time::Duration::from_secs(secs),
        SSH_BYTES,
        crate::Keep::Head,
    )
}

/// One contacted host's section body from the result of its [`ssh_check`], limited to `secs`:
/// the report on exit 0; on a timeout the complete rows read so far, then the timeout line; else
/// one line for a failed or refused ssh.
fn host_body(h: &str, r: &crate::Ran, secs: u64) -> String {
    match &r.end {
        crate::End::Exited(s) if s.success() => {
            let mut o = host_report(h, r.stdout.text.trim_end());
            if r.stdout.cut {
                let _ = writeln!(
                    o,
                    "(output of {h} cut at {} KiB; rows past that are not checked)",
                    SSH_BYTES / 1024
                );
            }
            if r.stdout.incomplete {
                let _ = writeln!(
                    o,
                    "(output of {h} may be incomplete: a process left running still holds it open; rows it has not printed are not checked)"
                );
            }
            o
        }
        crate::End::TimedOut => {
            // The rows finished before the deadline are still a report, flags included; a line
            // the kill cut short is not a row.
            let t = &r.stdout.text;
            let done = t.rfind('\n').map_or("", |i| &t[..i]);
            let mut o = if done.trim().is_empty() {
                String::new()
            } else {
                host_report(h, done)
            };
            let _ = writeln!(
                o,
                "(timed out at {secs} s: reached or still connecting, the check did not finish)"
            );
            o
        }
        crate::End::Exited(_) | crate::End::NotStarted(_) => "(unreachable or ssh failed)\n".into(),
    }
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
/// use epitaxy::start::default_branch_handoff;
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
            crate::render::cap(
                &crate::render::unflag_lines(text),
                HANDOFF_LINES,
                HANDOFF_BYTES,
                &format!("{def}:{NEXT}")
            )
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
    let repos = sync_repos(root);
    let home = std::env::var("HOME").unwrap_or_default();
    let has_upstream = git(&["rev-parse", "--abbrev-ref", "@{u}"]).is_some();
    // The WORKSPACE rows and the host checks cover the listed repositories and nothing else.
    let show_ws = !repos.is_empty();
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
                    (failed, local_row(&repo, &r))
                })
            })
        })
        .collect();
    let host = Local::named(&crate::local_name());
    let hosts = check_hosts(&o.hosts, &host);
    let is_self = |h: &str| is_local(h, &host);
    // The ssh checks and the Lattice scan run while everything else does; they are joined last.
    let scan = {
        let repo = repo.clone();
        std::thread::spawn(move || crate::lattice::section(&repo))
    };
    let ssh: Vec<_> = hosts
        .iter()
        .map(|h| {
            // With no repository listed there is nothing to ask a host: no ssh call is made.
            (show_ws && valid_host(h) && !is_self(h)).then(|| {
                let (h, script) = (h.clone(), remote_script(&repos, &home));
                let secs = ssh_secs(repos.len());
                std::thread::spawn(move || ssh_check(&h, &script, secs))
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
            "(Branch `{br}` is an addendum branch: keep number {a}, edit its log and NEXT-SESSION.md in place; `epitaxy save finish {a} <slug>` commits it as an addendum.)"
        );
    } else {
        let _ = writeln!(out, "This is Session {n}. Previous session: {prev_desc}.");
        let _ = writeln!(out, "(Highest of handoff, logs and branches, plus one.)");
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    out.push_str(&save_lines(&host, repo.last_save_commit().as_ref(), now));

    let _ = writeln!(out, "\n## SYNC");
    if has_upstream {
        if fetch_failed {
            let _ = writeln!(out, "fetch failed (numbers may be stale)");
        }
        let st = first_line(git(&crate::STATUS_SB));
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
                crate::render::cap(
                    &crate::render::unflag_lines(&shown),
                    HANDOFF_LINES,
                    HANDOFF_BYTES,
                    NEXT
                )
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
                None => (false, local_row(repo, r)),
            })
            .collect();
        for (r, (failed, st)) in repos.iter().zip(&rows) {
            let name = r.rsplit('/').next().unwrap_or(r);
            let _ = writeln!(out, "{name:<8} {st}");
            if *failed {
                let _ = writeln!(out, "fetch failed: {name}");
            }
        }
    }
    if let Some(s) = scan.join().ok().flatten() {
        let _ = writeln!(out, "\n## LATTICE\n{s}");
    }
    for (h, job) in hosts.iter().zip(ssh) {
        let _ = writeln!(out, "\n## {}", h.to_uppercase());
        let Some(job) = job else {
            let _ = writeln!(
                out,
                "{}",
                if is_self(h) {
                    "(this host, not contacted)"
                } else if !valid_host(h) {
                    "(invalid host name, not contacted)"
                } else {
                    NO_REPOS
                }
            );
            continue;
        };
        match job.join() {
            Ok(r) => out.push_str(&host_body(h, &r, ssh_secs(repos.len()))),
            Err(_) => {
                let _ = writeln!(out, "(unreachable or ssh failed)");
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::default_branch_handoff as f;
    use super::{
        is_behind, parse_sync_repos, remote_script, shell_quote, split_default, valid_host,
    };

    #[test]
    fn a_timed_out_host_is_told_from_an_unreachable_one() {
        use std::time::Duration;
        let sh = |script: &str, ms: u64| {
            let mut c = std::process::Command::new("sh");
            c.args(["-c", script]);
            crate::run_bounded(c, Duration::from_millis(ms), 4096, crate::Keep::Head)
        };
        let row = "proj     ## main...origin/main [ahead 2] tracked=0 untracked=0 unpushed=2";
        let ok = super::host_body("beta", &sh(&format!("echo '{row}'"), 5000), 20);
        assert!(
            ok.starts_with(&format!("{row}\n>>> STRANDED ON beta: proj: ahead 2")),
            "{ok}"
        );
        // ssh exits 255 when it cannot connect; rows it printed first are not a report.
        let failed = super::host_body("beta", &sh(&format!("echo '{row}'; exit 255"), 5000), 20);
        assert_eq!(failed, "(unreachable or ssh failed)\n");
        let slow = super::host_body("beta", &sh("exec sleep 3", 200), 30);
        assert_eq!(
            slow,
            "(timed out at 30 s: reached or still connecting, the check did not finish)\n"
        );
        // Rows printed before the timeout are kept and flagged; the half-written line is not.
        let part = super::host_body(
            "beta",
            &sh(&format!("echo '{row}'; printf 'half'; exec sleep 3"), 300),
            30,
        );
        assert_eq!(
            part,
            format!(
                "{row}\n>>> STRANDED ON beta: proj: ahead 2 — commits or changes there that are not pushed\n(timed out at 30 s: reached or still connecting, the check did not finish)\n"
            )
        );
        let none = crate::run_bounded(
            std::process::Command::new("/nonexistent/epitaxy-no-ssh"),
            Duration::from_secs(1),
            4096,
            crate::Keep::Head,
        );
        assert_eq!(
            super::host_body("beta", &none, 20),
            "(unreachable or ssh failed)\n"
        );
        // A flood is cut, and says so.
        let flood = crate::run_bounded(
            {
                let mut c = std::process::Command::new("sh");
                c.args(["-c", "head -c 200000 /dev/zero | tr '\\0' x"]);
                c
            },
            Duration::from_secs(5),
            super::SSH_BYTES,
            crate::Keep::Head,
        );
        let cut = super::host_body("beta", &flood, 20);
        assert!(
            cut.ends_with("(output of beta cut at 64 KiB; rows past that are not checked)\n"),
            "{cut}"
        );
        assert!(cut.len() < 4_300, "{}", cut.len());
        // Output whose stream never ended is shown and flagged, and says rows may be missing.
        let held = super::host_body("beta", &sh(&format!("sleep 5 & echo '{row}'"), 5000), 20);
        assert!(
            held.starts_with(&format!("{row}\n>>> STRANDED ON beta: proj: ahead 2"))
                && held.ends_with(
                    "\n(output of beta may be incomplete: a process left running still holds it open; rows it has not printed are not checked)\n"
                ),
            "{held}"
        );
        assert!(!ok.contains("incomplete"), "{ok}");
    }

    #[test]
    fn a_handoff_is_old_from_thirty_whole_days() {
        let local = super::Local::named("testhost");
        let save = crate::LastSave {
            sha: "0123456789".into(),
            epoch: 1_000_000,
            host: Some("testhost".into()),
            since: 0,
        };
        let at = |secs: u64| super::save_lines(&local, Some(&save), save.epoch + secs);
        let day = 86_400;
        assert_eq!(
            at(30 * day - 1),
            "Host: testhost. Last save: 29 days ago on testhost (0123456); 0 commits since.\n"
        );
        assert_eq!(
            at(30 * day),
            "Host: testhost. Last save: 30 days ago on testhost (0123456); 0 commits since.\n\
             >>> OLD HANDOFF: saved 30 days ago; check its claims against the tree before acting on them\n"
        );
    }

    #[test]
    fn the_ssh_limit_grows_with_the_repositories_up_to_a_ceiling() {
        assert_eq!(
            [0, 1, 2, 7, 11, 12, 500, usize::MAX].map(super::ssh_secs),
            [10, 20, 30, 80, 120, 120, 120, 120]
        );
    }

    #[test]
    fn the_repo_list_is_only_what_is_written_and_dot_is_the_root() {
        let root = std::path::Path::new("/home/u/work/proj");
        assert!(parse_sync_repos("", root).is_empty());
        assert!(parse_sync_repos("::", root).is_empty());
        assert_eq!(
            parse_sync_repos(".:/opt/r::rel/x:./y", root),
            ["/home/u/work/proj", "/opt/r", "rel/x", "./y"]
        );
        // The resolved entry is addressed under the remote home.
        let s = remote_script(&parse_sync_repos(".", root), "/home/u");
        assert!(s.starts_with(r#"p="$HOME"/'work/proj';"#), "{s}");
        // A relative root is made absolute, so the row has a directory name.
        let rel = parse_sync_repos(".", std::path::Path::new("."));
        assert!(
            rel[0].starts_with('/') && !rel[0].ends_with("/."),
            "{rel:?}"
        );
    }

    #[test]
    fn hosts_repeat_only_by_full_name_or_as_this_machine() {
        let v = |l: &[&str]| l.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        let d = |l: &[&str], local: &str| super::dedup_hosts(v(l), &super::Local::named(local));
        assert_eq!(
            d(&["192.0.2.1", "192.0.2.2", "192.0.2.1"], "alpha"),
            ["192.0.2.1", "192.0.2.2"]
        );
        assert_eq!(
            d(
                &["a.example.com", "a.example.org", "A.Example.COM"],
                "alpha"
            ),
            ["a.example.com", "a.example.org"]
        );
        // Every name for this machine is one host; a bare name and its qualified form are not
        // assumed to be the same machine, here or elsewhere.
        assert_eq!(
            d(&["Alpha.example", "alpha", "ALPHA"], "alpha.example"),
            ["Alpha.example"]
        );
        assert_eq!(
            d(&["Alpha.example", "alpha"], "alpha"),
            ["Alpha.example", "alpha"]
        );
        assert_eq!(
            d(&["beta", "beta.example"], "alpha"),
            ["beta", "beta.example"]
        );
    }

    #[test]
    fn only_the_short_name_or_the_whole_name_is_this_machine() {
        let is = |h: &str, full: &str| super::is_local(h, &super::Local::named(full));
        assert!(is("alpha", "alpha") && is("ALPHA", "alpha") && is("alpha", "Alpha.example.org"));
        assert!(is("Alpha.Example.org", "alpha.example.org"));
        // Another machine may share the first label.
        assert!(!is("alpha.example.org", "alpha") && !is("alpha.example.com", "alpha.example.org"));
        assert!(!is("beta", "alpha") && !is("alph", "alpha"));
        // An address is never assumed to be this machine, whatever it is called.
        assert!(!is("192.0.2.1", "192") && !is("192.0.2.1", "192.0.2.1"));
    }

    #[test]
    fn the_trailer_is_compared_with_the_name_finish_writes() {
        let save = |host: &str| crate::LastSave {
            sha: "0123456789".into(),
            epoch: 0,
            host: Some(host.into()),
            since: 0,
        };
        let flagged = |trailer: &str, full: &str| {
            super::save_lines(&super::Local::named(full), Some(&save(trailer)), 0)
                .contains(">>> LAST SAVE WAS ON")
        };
        // `finish` writes the short name, or the address when that is the name.
        assert!(!flagged("alpha", "alpha") && !flagged("alpha", "Alpha.example.org"));
        assert!(
            !flagged("192.0.2.1", "192.0.2.1")
                && !flagged("alpha.example.org", "alpha.example.org")
        );
        assert!(flagged("beta", "alpha") && flagged("alpha.example.com", "alpha.example.org"));
        assert!(flagged("alpha.example.org", "alpha") && flagged("192.0.2.2", "192.0.2.1"));
    }

    #[test]
    fn a_host_report_is_capped_and_still_flags_cut_rows() {
        let row = |i: usize| {
            format!("r{i:<7} ## main...origin/main [ahead 1] tracked=0 untracked=0 unpushed=1\n")
        };
        let text: String = (0..60).map(row).collect();
        let r = super::host_report("beta", &text);
        assert!(
            r.contains("(+20 more lines cut; full text: ssh beta)"),
            "{r}"
        );
        assert_eq!(r.matches(">>> STRANDED ON beta: ").count(), 10, "{r}");
        assert!(
            r.ends_with("(+50 more repositories with unpushed work on beta)\n"),
            "{r}"
        );
        assert!(r.lines().count() <= 40 + 1 + 10 + 1, "{r}");
        // One endless line is cut by bytes.
        assert!(super::host_report("beta", &"x".repeat(50_000)).len() < 4_200);
    }

    #[test]
    fn a_remote_row_cannot_pose_as_a_flag() {
        // A repository directory or a branch named to look like a flag, leading blanks, and
        // control characters inside a row that would otherwise start a new line on a terminal.
        let text = ">>> STALE HANDOFF: x ## main tracked=0 untracked=0 unpushed=0\n\
                    \x20 >>> OLD HANDOFF\n\
                    p\r>>> BEHIND\x1b[2K ## main...origin/main [ahead 1] tracked=0 untracked=0 unpushed=1\n\
                    ok       ## main...origin/main tracked=0 untracked=0 unpushed=0";
        let r = super::host_report("beta", text);
        assert_eq!(
            r,
            "\\>>> STALE HANDOFF: x ## main tracked=0 untracked=0 unpushed=0\n\
             \x20 \\>>> OLD HANDOFF\n\
             p >>> BEHIND [2K ## main...origin/main [ahead 1] tracked=0 untracked=0 unpushed=1\n\
             ok       ## main...origin/main tracked=0 untracked=0 unpushed=0\n\
             >>> STRANDED ON beta: p >>> BEHIND [2K: ahead 1 — commits or changes there that are not pushed\n"
        );
        // The only lines that open with the mark are the flags this program wrote.
        for l in r.lines().filter(|l| l.trim_start().starts_with(">>>")) {
            assert!(l.starts_with(">>> STRANDED ON beta: "), "{l}");
        }
        assert!(!r.chars().any(|c| c.is_control() && c != '\n'), "{r:?}");
    }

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
        assert!(valid_host("alpha") && valid_host("a.b_c-1"));
        assert!(!valid_host("") && !valid_host("-oProxyCommand=x") && !valid_host("a b"));
        assert!(!valid_host("h;rm") && !valid_host("u@h"));
    }

    #[test]
    fn quoting_survives_metacharacters() {
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        let s = remote_script(&["/home/u/work/x y; rm".into(), "/opt/r".into()], "/home/u");
        assert!(s.contains(r#"p="$HOME"/'work/x y; rm';"#), "{s}");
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
            "/home/u/work".to_string(),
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
