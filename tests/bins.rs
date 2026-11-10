//! Black-box tests of `session-start` and `session-save`: child processes with `current_dir`,
//! exit code and key output text. These pin CURRENT behaviour ahead of the `Repo { root }`
//! refactor; lines marked `BUG` pin a known defect and flip when it is fixed.

mod common;
use common::*;

fn plain_repo() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    init_repo(t.path());
    t
}

// ---------- session-start ----------

#[test]
fn start_stops_outside_session_repo() {
    let t = plain_repo();
    let r = run(SESSION_START, t.path(), &[]);
    assert_eq!(r.code, 2, "{}", r.err);
    assert!(r.err.contains("STOP"), "{}", r.err);
    assert!(r.out.is_empty());
}

#[test]
fn start_stops_outside_any_repo() {
    let t = tempfile::tempdir().unwrap();
    let r = run(SESSION_START, t.path(), &[]);
    assert_eq!(r.code, 2);
    assert!(r.err.contains("not a git repository"), "{}", r.err);
}

#[test]
fn start_happy_path() {
    let t = scratch_session_repo();
    let r = run(SESSION_START, t.path(), &[]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert!(r.out.starts_with("This is Session 4."), "{}", r.out);
    assert!(r.out.contains("## SYNC\n(no upstream)"), "{}", r.out);
    assert!(
        r.out.contains("## HANDOFF\n# Next Session Handoff"),
        "{}",
        r.out
    );
    assert!(r.out.contains("Body line."), "{}", r.out);
    assert!(!r.out.contains("## GIT"), "{}", r.out);
}

#[test]
fn start_git_flag_adds_git_section() {
    let t = scratch_session_repo();
    let r = run(SESSION_START, t.path(), &["--git"]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert!(r.out.contains("## GIT"), "{}", r.out);
    assert!(r.out.contains("init"), "{}", r.out);
}

#[test]
fn start_runs_from_a_subdirectory() {
    let t = scratch_session_repo();
    let r = run(SESSION_START, &t.path().join("notes/sessions"), &[]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert!(r.out.starts_with("This is Session 4."), "{}", r.out);
}

#[test]
fn start_number_counts_other_session_branch() {
    let t = scratch_session_repo();
    sh(t.path(), &["branch", "session-9-other"]);
    let r = run(SESSION_START, t.path(), &[]);
    assert!(r.out.starts_with("This is Session 10."), "{}", r.out);
}

/// A scratch session repo whose `origin` is a bare repo, with `main` pushed and tracking.
fn repo_with_origin() -> (tempfile::TempDir, tempfile::TempDir) {
    let t = scratch_session_repo();
    let o = tempfile::tempdir().unwrap();
    sh(o.path(), &["init", "-q", "--bare", "-b", "main"]);
    let url = o.path().to_str().unwrap().to_string();
    sh(t.path(), &["remote", "add", "origin", &url]);
    sh(t.path(), &["push", "-q", "-u", "origin", "main"]);
    (t, o)
}

#[test]
fn start_fetches_before_numbering() {
    let (t, o) = repo_with_origin();
    // A second clone publishes session-9-x; `t` has not fetched it yet.
    let other = tempfile::tempdir().unwrap();
    let url = o.path().to_str().unwrap();
    sh(other.path(), &["clone", "-q", url, "."]);
    sh(
        other.path(),
        &["push", "-q", "origin", "HEAD:refs/heads/session-9-x"],
    );
    let r = run(SESSION_START, t.path(), &[]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert!(r.out.starts_with("This is Session 10."), "{}", r.out);
}

#[test]
fn start_reports_workspace_fetch_failure_in_input_order() {
    let t = scratch_session_repo();
    let good = plain_repo();
    let bad = plain_repo();
    sh(
        bad.path(),
        &["remote", "add", "origin", "/nonexistent/remote.git"],
    );
    let repos = format!("{}:{}", bad.path().display(), good.path().display());
    let r = cmd(SESSION_START, t.path(), &[])
        .env("SESSION_SYNC_REPOS", repos)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&r.stdout);
    assert_eq!(r.status.code(), Some(0));
    let ws = out.split("## WORKSPACE\n").nth(1).unwrap();
    let name = |p: &std::path::Path| p.file_name().unwrap().to_string_lossy().into_owned();
    let (bn, gn) = (name(bad.path()), name(good.path()));
    let failed = format!("fetch failed: {bn}");
    let (fi, gi) = (ws.find(&failed), ws.find(&format!("{gn:<8}")));
    assert!(fi.is_some() && gi.is_some() && fi < gi, "{ws}");
    assert_eq!(ws.matches("fetch failed").count(), 1, "{ws}");
}

#[test]
fn start_rejects_bad_flags() {
    let t = scratch_session_repo();
    for args in [
        &["--host", "-oProxyCommand=x"][..],
        &["--bogus"][..],
        &["--host"][..],
    ] {
        let r = run(SESSION_START, t.path(), args);
        assert_eq!(r.code, 2, "{args:?}");
        assert!(
            r.err.contains("usage: session-start"),
            "{args:?}: {}",
            r.err
        );
        assert!(r.out.is_empty(), "{args:?}");
    }
}

#[test]
fn start_accepts_empty_sync_repos() {
    let t = scratch_session_repo();
    let r = cmd(SESSION_START, t.path(), &[])
        .env("SESSION_SYNC_REPOS", "")
        .output()
        .unwrap();
    assert_eq!(r.status.code(), Some(0));
}

// ---------- session-save: gather ----------

#[test]
fn gather_bare_and_explicit_agree_on_sections() {
    let t = scratch_session_repo();
    for args in [&[][..], &["gather"][..]] {
        let r = run(SESSION_SAVE, t.path(), args);
        assert_eq!(r.code, 0, "{}", r.err);
        assert!(r.out.starts_with("## NUMBER\nN=4  "), "{}", r.out);
        for h in ["## FILES", "## NEXT-SESSION.md", "## GIT", "-- status:"] {
            assert!(r.out.contains(h), "{h} missing: {}", r.out);
        }
        assert!(
            r.out.contains("has notes/sessions/session-log.md"),
            "{}",
            r.out
        );
        assert!(
            r.out.contains("**Last context save:** Session 3"),
            "{}",
            r.out
        );
        assert!(!r.out.contains("## PRUNE"), "{}", r.out);
    }
}

#[test]
fn gather_stops_outside_session_repo() {
    let t = plain_repo();
    let r = run(SESSION_SAVE, t.path(), &["gather"]);
    assert_eq!(r.code, 2);
    assert!(r.err.contains("STOP"), "{}", r.err);
}

#[test]
fn gather_accepts_unknown_flag_silently() {
    // BUG: an unknown `gather` flag should be a usage error; flip this then.
    let t = scratch_session_repo();
    let r = run(SESSION_SAVE, t.path(), &["gather", "--anything"]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert!(r.out.starts_with("## NUMBER"), "{}", r.out);
}

#[test]
fn gather_unknown_subcommand_is_usage_exit_2() {
    let t = scratch_session_repo();
    let r = run(SESSION_SAVE, t.path(), &["bogus"]);
    assert_eq!(r.code, 2);
    assert!(r.err.contains("usage: session-save [gather"), "{}", r.err);
}

#[test]
fn gather_fetches_only_with_an_upstream() {
    // No remote at all: nothing to fetch, nothing reported.
    let t = scratch_session_repo();
    let r = run(SESSION_SAVE, t.path(), &[]);
    assert!(!r.out.contains("fetch failed"), "{}", r.out);
    // A remote without an upstream is not fetched either (as in start).
    sh(
        t.path(),
        &["remote", "add", "origin", "/nonexistent/remote.git"],
    );
    let r = run(SESSION_SAVE, t.path(), &[]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert!(!r.out.contains("fetch failed"), "{}", r.out);
    // With an upstream, an unreachable remote is reported.
    sh(t.path(), &["config", "branch.main.remote", "origin"]);
    sh(
        t.path(),
        &["config", "branch.main.merge", "refs/heads/main"],
    );
    sh(
        t.path(),
        &["update-ref", "refs/remotes/origin/main", "HEAD"],
    );
    let r = run(SESSION_SAVE, t.path(), &[]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert!(
        r.out.contains("fetch failed (numbers may be stale)"),
        "{}",
        r.out
    );
    let s = run(SESSION_START, t.path(), &[]);
    assert!(s.out.contains("fetch failed"), "{}", s.out);
}

#[test]
fn gather_since_last_save_range_and_cap() {
    let t = scratch_session_repo();
    let d = t.path();
    // First gather: the handoff was last touched by "init", so the range is empty.
    let r = run(SESSION_SAVE, d, &[]);
    assert!(r.out.contains("-- since last save ("), "{}", r.out);
    assert!(!r.out.contains("older commits"), "{}", r.out);
    for i in 0..27 {
        std::fs::write(d.join(format!("f{i}.txt")), "x").unwrap();
        commit_all(d, &format!("commit-{i:02}"));
    }
    let r = run(SESSION_SAVE, d, &[]);
    let section = r
        .out
        .split("-- since last save")
        .nth(1)
        .expect("range section");
    let listed = section.lines().filter(|l| l.contains(" commit-")).count();
    assert_eq!(listed, 25, "{section}");
    assert!(
        section.contains("(+2 older commits; the last save is far back)"),
        "{section}"
    );
    assert!(section.contains("f26.txt"), "stat tail kept: {section}");
}

#[test]
fn gather_flags_handoff_override_rules() {
    let t = scratch_session_repo();
    std::fs::write(t.path().join("CLAUDE.md"), "# P\n## Handoff override\nx\n").unwrap();
    let r = run(SESSION_SAVE, t.path(), &[]);
    assert!(
        r.out.contains("## RULES\nproject rules in CLAUDE.md"),
        "{}",
        r.out
    );
}

fn prune_home(script: &str) -> tempfile::TempDir {
    let h = tempfile::tempdir().unwrap();
    let dir = h.path().join(".local/bin");
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("session-prune");
    std::fs::write(&p, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    h
}

#[test]
fn gather_prune_exit_mapping() {
    let t = scratch_session_repo();
    for (code, note) in [(0, ""), (1, ""), (3, " — exit 3: breakage, say so")] {
        let h = prune_home(&format!("#!/bin/sh\necho report-line\nexit {code}\n"));
        let o = cmd(SESSION_SAVE, t.path(), &["gather", "--prune"])
            .env("HOME", h.path())
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&o.stdout);
        assert_eq!(o.status.code(), Some(0));
        assert!(
            out.contains(&format!(
                "## PRUNE (dry run, exit {code}{note})\nreport-line"
            )),
            "{code}: {out}"
        );
    }
}

#[test]
fn gather_prune_unavailable_names_the_script() {
    let t = scratch_session_repo();
    let r = run(SESSION_SAVE, t.path(), &["gather", "--prune"]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert!(r.out.contains("## PRUNE (unavailable:"), "{}", r.out);
    assert!(r.out.contains("session-prune not found"), "{}", r.out);
}

// ---------- session-save: finish ----------

/// Write the session-N files (handoff line 2 and the session file) without committing.
fn write_session(d: &std::path::Path, n: u32, slug: &str, date: &str) {
    let s = d.join("notes/sessions");
    std::fs::write(s.join("NEXT-SESSION.md"), handoff(n)).unwrap();
    std::fs::write(s.join(format!("session-{n:02}-{slug}-{date}.md")), "# S\n").unwrap();
}

#[test]
fn finish_usage_errors() {
    let t = scratch_session_repo();
    let d = t.path();
    // Argument shape is checked by the bin: exit 2 (Fail::Failed).
    for args in [
        &["finish"][..],
        &["finish", "abc", "slug"][..],
        &["finish", "4"][..],
    ] {
        let r = run(SESSION_SAVE, d, args);
        assert_eq!(r.code, 2, "{args:?}");
        assert!(
            r.err.contains("usage: session-save finish NN SLUG"),
            "{}",
            r.err
        );
    }
    // Value checks are refusals: exit 1.
    let r = run(SESSION_SAVE, d, &["finish", "4", "Bad/Slug"]);
    assert_eq!((r.code, r.err.contains("bad slug")), (1, true), "{}", r.err);
    let r = run(SESSION_SAVE, d, &["finish", "4", "ok", "2026/01/01"]);
    assert_eq!((r.code, r.err.contains("bad date")), (1, true), "{}", r.err);
}

#[test]
fn finish_missing_file_is_refused() {
    let t = scratch_session_repo();
    let r = run(SESSION_SAVE, t.path(), &["finish", "4", "t", "2026-11-09"]);
    assert_eq!(r.code, 1);
    assert!(
        r.err
            .contains("missing notes/sessions/session-04-t-2026-11-09.md"),
        "{}",
        r.err
    );
}

#[test]
fn finish_wrong_handoff_line_is_refused() {
    let t = scratch_session_repo();
    let d = t.path();
    write_session(d, 4, "t", "2026-11-09");
    std::fs::write(d.join("notes/sessions/NEXT-SESSION.md"), handoff(7)).unwrap();
    let r = run(SESSION_SAVE, d, &["finish", "4", "t", "2026-11-09"]);
    assert_eq!(r.code, 1);
    assert!(r.err.contains("line 2 must be 'Session: 4'"), "{}", r.err);
}

#[test]
fn finish_commits_then_refuses_rerun() {
    let t = scratch_session_repo();
    let d = t.path();
    write_session(d, 4, "t", "2026-11-09");
    let r = run(SESSION_SAVE, d, &["finish", "4", "t", "2026-11-09"]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert!(r.out.contains("session 4: t"), "{}", r.out);
    assert!(
        r.out
            .contains("paths:\n  notes/sessions/session-04-t-2026-11-09.md"),
        "{}",
        r.out
    );
    let log = std::fs::read_to_string(d.join("notes/sessions/session-log.md")).unwrap();
    assert!(
        log.contains("**Last context save:** Session 4 — 2026-11-09"),
        "{log}"
    );
    assert!(log.contains("| 4 | t | 2026-11-09 |"), "{log}");
    let r = run(SESSION_SAVE, d, &["finish", "4", "t", "2026-11-09"]);
    assert_eq!(r.code, 1);
    assert!(r.err.contains("already saved"), "{}", r.err);
}

#[test]
fn finish_refuses_when_another_file_is_staged() {
    let t = scratch_session_repo();
    let d = t.path();
    write_session(d, 4, "t", "2026-11-09");
    std::fs::write(d.join("other.txt"), "x").unwrap();
    sh(d, &["add", "other.txt"]);
    let r = run(SESSION_SAVE, d, &["finish", "4", "t", "2026-11-09"]);
    assert_eq!(r.code, 1);
    assert!(r.err.contains("other.txt"), "{}", r.err);
}

#[test]
fn finish_refuses_when_number_moved() {
    let t = scratch_session_repo();
    let d = t.path();
    write_session(d, 4, "t", "2026-11-09");
    sh(d, &["branch", "session-6-other"]);
    let r = run(SESSION_SAVE, d, &["finish", "4", "t", "2026-11-09"]);
    assert_eq!(r.code, 1);
    assert!(
        r.err
            .contains("number moved: another session passed 4 (next free 6)"),
        "{}",
        r.err
    );
}

#[test]
fn finish_refuses_when_another_session_log_exists() {
    let t = scratch_session_repo();
    let d = t.path();
    write_session(d, 4, "t", "2026-11-09");
    std::fs::write(
        d.join("notes/sessions/session-07-z-2026-11-01.md"),
        "# S7\n",
    )
    .unwrap();
    let r = run(SESSION_SAVE, d, &["finish", "4", "t", "2026-11-09"]);
    assert_eq!(r.code, 1);
    assert!(r.err.contains("number moved"), "{}", r.err);
}

#[test]
fn finish_normalises_log_without_trailing_newline() {
    // BUG: the log is rewritten via lines().join("\n") + "\n", so CRLF becomes LF and a
    // log lacking a final newline gains one. Preserving the bytes is undecided.
    let t = scratch_session_repo();
    let d = t.path();
    let lp = d.join("notes/sessions/session-log.md");
    std::fs::write(&lp, "# Session Log\r\n\r\n| # | Session | Date | File |").unwrap();
    commit_all(d, "crlf log");
    write_session(d, 4, "t", "2026-11-09");
    let r = run(SESSION_SAVE, d, &["finish", "4", "t", "2026-11-09"]);
    assert_eq!(r.code, 0, "{}", r.err);
    let log = std::fs::read_to_string(&lp).unwrap();
    assert!(!log.contains('\r'), "{log:?}");
    assert!(
        log.ends_with(
            "| 4 | t | 2026-11-09 | [session-04-t-2026-11-09.md](session-04-t-2026-11-09.md) |\n"
        ),
        "{log:?}"
    );
}

#[test]
fn finish_failed_commit_unstages_user_staged_backlog() {
    // BUG: the undo path runs `git reset` on every named path, which also unstages a
    // backlog.md the user had staged on purpose. Here the pre-commit hook forces the undo.
    use std::os::unix::fs::PermissionsExt;
    let t = scratch_session_repo();
    let d = t.path();
    let s = d.join("notes/sessions");
    std::fs::write(s.join("backlog.md"), "one\n").unwrap();
    commit_all(d, "backlog");
    write_session(d, 4, "t", "2026-11-09");
    std::fs::write(s.join("backlog.md"), "two\n").unwrap();
    sh(d, &["add", "notes/sessions/backlog.md"]);
    let hook = d.join(".git/hooks/pre-commit");
    std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let r = run(SESSION_SAVE, d, &["finish", "4", "t", "2026-11-09"]);
    assert_eq!(r.code, 2, "{}", r.err);
    assert!(
        r.err.contains("session-log.md restored, files unstaged"),
        "{}",
        r.err
    );
    let staged = std::process::Command::new("git")
        .args(["diff", "--cached", "--name-only"])
        .current_dir(d)
        .output()
        .unwrap();
    assert!(
        staged.stdout.is_empty(),
        "backlog.md unstaged: {:?}",
        staged.stdout
    );
}
