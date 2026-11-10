//! Black-box tests of `session-start` and `session-save`: child processes with `current_dir`,
//! exit code and key output text. They pin behaviour across the `Repo { root }` refactor;
//! lines marked `BUG` pin a known defect and flip when it is fixed.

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
fn gather_unknown_flag_is_usage_exit_2() {
    let t = scratch_session_repo();
    let r = run(SESSION_SAVE, t.path(), &["gather", "--anything"]);
    assert_eq!(r.code, 2, "{}", r.err);
    assert!(r.err.contains("usage: session-save [gather"), "{}", r.err);
    assert!(r.out.is_empty(), "{}", r.out);
}

#[test]
fn help_and_version_print_to_stdout_exit_0() {
    let t = scratch_session_repo();
    for (bin, name) in [
        (SESSION_START, "session-start"),
        (SESSION_SAVE, "session-save"),
    ] {
        for flag in ["--help", "-h"] {
            let r = run(bin, t.path(), &[flag]);
            assert_eq!(r.code, 0, "{name} {flag}: {}", r.err);
            assert!(r.out.starts_with(&format!("usage: {name}")), "{}", r.out);
            assert!(r.err.is_empty(), "{}", r.err);
        }
        let r = run(bin, t.path(), &["--version"]);
        assert_eq!(r.code, 0, "{}", r.err);
        assert_eq!(r.out, format!("session {}\n", env!("CARGO_PKG_VERSION")));
    }
    let r = run(SESSION_SAVE, t.path(), &["gather", "--help"]);
    assert_eq!(
        (r.code, r.out.starts_with("usage:")),
        (0, true),
        "{}",
        r.err
    );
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
fn finish_preserves_crlf_log_without_trailing_newline() {
    // Untouched lines keep their bytes; the new row follows the log's CRLF style.
    let t = scratch_session_repo();
    let d = t.path();
    let lp = d.join("notes/sessions/session-log.md");
    std::fs::write(&lp, "# Session Log\r\n\r\n| # | Session | Date | File |").unwrap();
    commit_all(d, "crlf log");
    write_session(d, 4, "t", "2026-11-09");
    let r = run(SESSION_SAVE, d, &["finish", "4", "t", "2026-11-09"]);
    assert_eq!(r.code, 0, "{}", r.err);
    let log = std::fs::read_to_string(&lp).unwrap();
    assert!(
        log.starts_with("# Session Log\r\n**Last context save:** Session 4 — 2026-11-09\r\n\r\n"),
        "{log:?}"
    );
    assert!(
        log.contains("| File |\r\n| 4 | t | 2026-11-09 |") && log.ends_with(".md) |\r\n"),
        "{log:?}"
    );
    assert_eq!(
        log.matches('\n').count(),
        log.matches("\r\n").count(),
        "{log:?}"
    );
}

#[test]
fn finish_rerun_on_crlf_log_is_already_saved() {
    let t = scratch_session_repo();
    let d = t.path();
    std::fs::write(
        d.join("notes/sessions/session-log.md"),
        "# Session Log\r\n\r\n| # | Session | Date | File |",
    )
    .unwrap();
    commit_all(d, "crlf log");
    write_session(d, 4, "t", "2026-11-09");
    let a = ["finish", "4", "t", "2026-11-09"];
    assert_eq!(run(SESSION_SAVE, d, &a).code, 0);
    let r = run(SESSION_SAVE, d, &a);
    assert_eq!(r.code, 1, "{}", r.err);
    assert!(r.err.contains("already saved"), "{}", r.err);
}

#[test]
fn finish_failed_commit_unstages_user_staged_backlog() {
    // The undo path unstages only what this run staged, so a backlog.md the user
    // had staged on purpose stays staged. Here the pre-commit hook forces the undo.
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
    assert_eq!(
        String::from_utf8_lossy(&staged.stdout).trim(),
        "notes/sessions/backlog.md",
        "only the user's staged file remains"
    );
}

// ---------- review findings: handoff reading, caps, workspace gate, env ----------

fn start_out(t: &tempfile::TempDir) -> Run {
    let r = run(SESSION_START, t.path(), &[]);
    assert_eq!(r.code, 0, "{}", r.err);
    r
}

#[test]
fn start_reads_a_non_utf8_handoff_instead_of_calling_it_missing() {
    let t = scratch_session_repo();
    let mut b = b"# Next Session Handoff\nSession: 7\n\nCaf\xe9 body\n".to_vec();
    b.push(b'\n');
    std::fs::write(t.path().join("notes/sessions/NEXT-SESSION.md"), b).unwrap();
    commit_all(t.path(), "latin1");
    let r = start_out(&t);
    assert!(r.out.starts_with("This is Session 8."), "{}", r.out);
    assert!(
        r.out.contains("Caf") && !r.out.contains("(missing"),
        "{}",
        r.out
    );
}

#[test]
fn start_numbers_from_a_handoff_with_blank_line_2() {
    let t = scratch_session_repo();
    std::fs::write(
        t.path().join("notes/sessions/NEXT-SESSION.md"),
        "# Next Session Handoff\n\nSession: 11\n\nBody.\n",
    )
    .unwrap();
    commit_all(t.path(), "blank 2");
    assert!(start_out(&t).out.starts_with("This is Session 12."));
}

#[test]
fn start_ignores_a_date_first_log_name() {
    let t = scratch_session_repo();
    std::fs::write(
        t.path().join("notes/sessions/session-2026-11-09-notes.md"),
        "x\n",
    )
    .unwrap();
    commit_all(t.path(), "date-first");
    assert!(start_out(&t).out.starts_with("This is Session 4."));
}

#[test]
fn start_caps_a_long_handoff_and_names_the_file() {
    let t = scratch_session_repo();
    let mut h = handoff(3);
    for i in 0..400 {
        h.push_str(&format!("line {i}\n"));
    }
    std::fs::write(t.path().join("notes/sessions/NEXT-SESSION.md"), &h).unwrap();
    commit_all(t.path(), "long");
    let r = start_out(&t);
    assert!(
        r.out.contains("line 90") && !r.out.contains("line 150"),
        "{}",
        r.out
    );
    assert!(
        r.out
            .contains("more lines cut; full text: notes/sessions/NEXT-SESSION.md"),
        "{}",
        r.out
    );
    assert!(r.out.lines().count() < 130, "{}", r.out.lines().count());
}

#[test]
fn start_shows_workspace_only_under_home_cc_or_when_asked() {
    let t = scratch_session_repo();
    let outside = |env: Option<&str>| {
        let mut c = cmd(SESSION_START, t.path(), &[]);
        match env {
            Some(v) => c.env("SESSION_SYNC_REPOS", v),
            None => c.env_remove("SESSION_SYNC_REPOS"),
        };
        String::from_utf8_lossy(&c.output().unwrap().stdout).into_owned()
    };
    assert!(!outside(None).contains("## WORKSPACE"), "outside ~/projects");
    assert!(outside(Some("")).contains("## WORKSPACE"), "explicit list");

    let home = tempfile::tempdir().unwrap();
    let proj = home.path().join("projects/proj");
    init_repo(&proj);
    std::fs::create_dir_all(proj.join("notes/sessions")).unwrap();
    std::fs::write(proj.join("notes/sessions/NEXT-SESSION.md"), handoff(3)).unwrap();
    commit_all(&proj, "init");
    let mut c = cmd(SESSION_START, &proj, &[]);
    c.env("HOME", home.path()).env_remove("SESSION_SYNC_REPOS");
    let out = String::from_utf8_lossy(&c.output().unwrap().stdout).into_owned();
    assert!(out.contains("## WORKSPACE"), "{out}");
}

#[test]
fn inherited_git_dir_does_not_redirect_the_tools() {
    let t = scratch_session_repo();
    let other = plain_repo();
    let r = cmd(SESSION_START, t.path(), &[])
        .env("GIT_DIR", other.path().join(".git"))
        .env("GIT_WORK_TREE", other.path())
        .env("GIT_INDEX_FILE", other.path().join(".git/index"))
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&r.stdout);
    assert_eq!(
        r.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&r.stderr)
    );
    assert!(out.starts_with("This is Session 4."), "{out}");
}

// ---------- addenda, ids without an index, commit body ----------

fn last_msg(d: &std::path::Path) -> String {
    let o = std::process::Command::new("git")
        .args(["log", "-1", "--format=%B"])
        .current_dir(d)
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn addendum_branch_reports_the_existing_number() {
    let t = scratch_session_repo();
    let d = t.path();
    sh(d, &["checkout", "-q", "-b", "feat/session-3-addendum"]);
    let r = run(SESSION_START, d, &[]);
    assert!(r.out.starts_with("Addendum to session 3."), "{}", r.out);
    let g = run(SESSION_SAVE, d, &["gather"]);
    assert!(
        g.out.contains("## NUMBER\nAddendum to session 3"),
        "{}",
        g.out
    );
    sh(d, &["checkout", "-q", "-b", "feat/session-3-addendum-2"]);
    assert!(
        run(SESSION_START, d, &[])
            .out
            .starts_with("Addendum to session 3.")
    );
    // A number other than the handoff's is not an addendum.
    sh(d, &["checkout", "-q", "-b", "feat/session-7-addendum"]);
    assert!(
        run(SESSION_START, d, &[])
            .out
            .starts_with("This is Session 4.")
    );
}

#[test]
fn finish_on_an_addendum_branch_updates_in_place() {
    let t = scratch_session_repo();
    let d = t.path();
    let s = d.join("notes/sessions");
    write_session(d, 3, "t", "2026-11-09");
    commit_all(d, "session 3: t");
    sh(d, &["checkout", "-q", "-b", "feat/session-3-addendum"]);
    std::fs::write(s.join("session-03-t-2026-11-09.md"), "# S\nmore\n").unwrap();
    let r = run(SESSION_SAVE, d, &["finish", "3", "t", "2026-11-09"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    assert!(
        last_msg(d).starts_with("session 3 addendum: t\n"),
        "{}",
        last_msg(d)
    );
    let log = std::fs::read_to_string(s.join("session-log.md")).unwrap();
    assert_eq!(log.matches("| 3 |").count(), 1, "{log}");
}

#[test]
fn finish_body_is_appended_to_the_commit_message() {
    let t = scratch_session_repo();
    let d = t.path();
    write_session(d, 4, "t", "2026-11-09");
    let r = run(
        SESSION_SAVE,
        d,
        &[
            "finish",
            "4",
            "t",
            "2026-11-09",
            "--body",
            "- one",
            "-m",
            "- two",
        ],
    );
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    assert_eq!(last_msg(d).trim_end(), "session 4: t\n\n- one\n- two");
    let r = run(SESSION_SAVE, d, &["finish", "4", "t", "--body"]);
    assert_eq!(r.code, 2, "{}", r.err);
    assert!(run(SESSION_SAVE, d, &["--help"]).out.contains("--body"));
}

#[test]
fn finish_without_body_has_no_body() {
    let t = scratch_session_repo();
    let d = t.path();
    write_session(d, 4, "t", "2026-11-09");
    run(SESSION_SAVE, d, &["finish", "4", "t", "2026-11-09"]);
    assert_eq!(last_msg(d).trim_end(), "session 4: t");
}

#[test]
fn start_keeps_ids_visible_without_an_index() {
    let t = scratch_session_repo();
    let d = t.path();
    let id = "9a1428c4f731dc2f2d992cdc4722f7f1";
    std::fs::write(
        d.join("notes/sessions/NEXT-SESSION.md"),
        format!("# H\nSession: 3\n\n## Next\n1. Fix it (`{id}`).\n"),
    )
    .unwrap();
    let r = run(SESSION_START, d, &[]);
    assert!(r.out.contains(id), "{}", r.out);
    assert!(!r.out.contains("hidden"), "{}", r.out);
}
