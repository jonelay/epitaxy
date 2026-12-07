//! Black-box tests of `epitaxy start` and `epitaxy save`: child processes with `current_dir`,
//! exit code and key output text. They pin behaviour across the `Repo { root }` refactor.

mod common;
use common::*;

fn plain_repo() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    init_repo(t.path());
    t
}

// ---------- epitaxy start ----------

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
fn a_branch_behind_its_upstream_raises_behind() {
    let (t, _o) = repo_with_origin();
    let d = t.path();
    const FLAG: &str =
        "\n>>> BEHIND: tell the user and `git pull --ff-only` before trusting the handoff\n";
    let r = run(SESSION_START, d, &[]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert!(!r.out.contains(">>> BEHIND"), "{}", r.out);
    std::fs::write(d.join("x.txt"), "x").unwrap();
    commit_all(d, "ahead");
    sh(d, &["push", "-q", "origin", "main"]);
    sh(d, &["reset", "-q", "--hard", "HEAD~1"]);
    let r = run(SESSION_START, d, &[]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert!(r.out.contains(&format!("[behind 1]{FLAG}")), "{}", r.out);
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
            r.err.contains("usage: epitaxy start"),
            "{args:?}: {}",
            r.err
        );
        assert!(r.out.is_empty(), "{args:?}");
    }
}

#[test]
fn an_argument_that_is_not_utf8_is_a_usage_error() {
    use std::os::unix::ffi::OsStrExt;
    let t = scratch_session_repo();
    let bad = std::ffi::OsStr::from_bytes(b"x\xff");
    for (bin, pre) in [
        (SESSION_START, &["--host"][..]),
        (SESSION_START, &[][..]),
        (
            SESSION_SAVE,
            &["finish", "4", "t", "2026-11-09", "--body"][..],
        ),
        (SESSION_SAVE, &[][..]),
        (TOP, &[][..]),
    ] {
        let o = cmd(bin, t.path(), pre).arg(bad).output().unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(2), "{pre:?}: {err}");
        assert!(
            err.contains("usage: epitaxy ") && !err.contains("panicked"),
            "{err}"
        );
        assert!(o.stdout.is_empty(), "{pre:?}");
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

// ---------- epitaxy save: gather ----------

#[test]
fn gather_prints_its_sections() {
    let t = scratch_session_repo();
    {
        let r = run(SESSION_SAVE, t.path(), &["gather"]);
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
    assert!(r.err.contains("usage: epitaxy save (gather"), "{}", r.err);
    assert!(r.out.is_empty(), "{}", r.out);
}

#[test]
fn help_and_version_print_to_stdout_exit_0() {
    let t = scratch_session_repo();
    for (bin, name) in [
        (SESSION_START, "epitaxy start"),
        (SESSION_SAVE, "epitaxy save"),
        (TOP, "epitaxy"),
    ] {
        for flag in ["--help", "-h"] {
            let r = run(bin, t.path(), &[flag]);
            assert_eq!(r.code, 0, "{name} {flag}: {}", r.err);
            assert!(r.out.starts_with(&format!("usage: {name}")), "{}", r.out);
            assert!(r.err.is_empty(), "{}", r.err);
        }
        let r = run(bin, t.path(), &["--version"]);
        assert_eq!(r.code, 0, "{}", r.err);
        assert_eq!(r.out, format!("epitaxy {}\n", env!("CARGO_PKG_VERSION")));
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
    assert!(r.err.contains("usage: epitaxy save (gather"), "{}", r.err);
}

#[test]
fn gather_fetches_only_with_an_upstream() {
    // No remote at all: nothing to fetch, nothing reported.
    let t = scratch_session_repo();
    let r = run(SESSION_SAVE, t.path(), &["gather"]);
    assert!(!r.out.contains("fetch failed"), "{}", r.out);
    // A remote without an upstream is not fetched either (as in start).
    sh(
        t.path(),
        &["remote", "add", "origin", "/nonexistent/remote.git"],
    );
    let r = run(SESSION_SAVE, t.path(), &["gather"]);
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
    let r = run(SESSION_SAVE, t.path(), &["gather"]);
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
    let r = run(SESSION_SAVE, d, &["gather"]);
    assert!(r.out.contains("-- since last save ("), "{}", r.out);
    assert!(!r.out.contains("older commits"), "{}", r.out);
    for i in 0..27 {
        std::fs::write(d.join(format!("f{i}.txt")), "x").unwrap();
        commit_all(d, &format!("commit-{i:02}"));
    }
    let r = run(SESSION_SAVE, d, &["gather"]);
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
    let r = run(SESSION_SAVE, t.path(), &["gather"]);
    assert!(
        r.out.contains("## RULES\nproject rules in CLAUDE.md"),
        "{}",
        r.out
    );
}

/// A directory holding an executable `prune-cmd` with the given text.
fn prune_cmd(script: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let h = tempfile::tempdir().unwrap();
    let p = h.path().join("prune-cmd");
    std::fs::write(&p, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    (h, p)
}

#[test]
fn gather_prune_exit_mapping() {
    let t = scratch_session_repo();
    for (code, note) in [(0, ""), (1, ""), (3, " — exit 3: breakage, say so")] {
        let (_h, p) = prune_cmd(&format!("#!/bin/sh\necho report-line\nexit {code}\n"));
        let o = cmd(SESSION_SAVE, t.path(), &["gather", "--prune"])
            .env("SESSION_PRUNE_CMD", &p)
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
fn gather_prune_says_when_a_process_left_behind_still_holds_the_output() {
    let t = scratch_session_repo();
    // The program exits 0 at once; the loop it left in the background keeps both pipes open
    // until the flag file goes, which it does with `h` at the end of the test.
    let (h, p) = prune_cmd("");
    let flag = h.path().join("hold");
    std::fs::write(&flag, "").unwrap();
    std::fs::write(
        &p,
        format!(
            "#!/bin/sh\n(while [ -e '{}' ]; do sleep 1; done) &\necho report-line\n",
            flag.display()
        ),
    )
    .unwrap();
    let o = cmd(SESSION_SAVE, t.path(), &["gather", "--prune"])
        .env("SESSION_PRUNE_CMD", &p)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert_eq!(o.status.code(), Some(0));
    assert!(
        out.ends_with(
            "## PRUNE (dry run, exit 0)\nreport-line\n\
             (output may be missing: a process the program left running still holds it open)\n"
        ),
        "{out}"
    );
}

#[test]
fn gather_prune_runs_the_command_bare_in_the_root_and_caps_its_output() {
    let t = scratch_session_repo();
    let (_h, p) = prune_cmd("#!/bin/sh\necho \"args=$# cwd=$(pwd -P)\" >&2\nseq 1 30\n");
    let sub = t.path().join("notes");
    let o = cmd(SESSION_SAVE, &sub, &["gather", "--prune"])
        .env("SESSION_PRUNE_CMD", &p)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    let sec = out
        .split("## PRUNE (dry run, exit 0)\n")
        .nth(1)
        .expect(&out);
    let root = t.path().canonicalize().unwrap();
    // The last 12 lines: stdout 20..30, then stderr.
    assert_eq!(sec.lines().count(), 12, "{sec}");
    assert!(sec.starts_with("20\n"), "{sec}");
    assert!(
        sec.ends_with(&format!("30\nargs=0 cwd={}\n", root.display())),
        "{sec}"
    );
}

#[test]
fn gather_prune_unavailable_names_the_variable() {
    let t = scratch_session_repo();
    let go = |env: Option<&str>| {
        let mut c = cmd(SESSION_SAVE, t.path(), &["gather", "--prune"]);
        if let Some(v) = env {
            c.env("SESSION_PRUNE_CMD", v);
        }
        let o = c.output().unwrap();
        assert_eq!(o.status.code(), Some(0));
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    for env in [None, Some("")] {
        let out = go(env);
        assert!(
            out.contains("## PRUNE (unavailable: SESSION_PRUNE_CMD is not set)\n"),
            "{env:?}: {out}"
        );
    }
    let out = go(Some("/nonexistent/prune-cmd"));
    assert!(
        out.contains(
            "## PRUNE (unavailable: SESSION_PRUNE_CMD: /nonexistent/prune-cmd not found)\n"
        ),
        "{out}"
    );
    // Without `--prune` the variable is not read.
    let o = cmd(SESSION_SAVE, t.path(), &["gather"])
        .env("SESSION_PRUNE_CMD", "/nonexistent/prune-cmd")
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&o.stdout).contains("## PRUNE"));
}

// ---------- epitaxy save: finish ----------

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
            r.err.contains("usage: epitaxy save finish NN SLUG"),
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
fn finish_refuses_a_log_that_is_not_utf8_and_changes_nothing() {
    let t = scratch_session_repo();
    let d = t.path();
    let lp = d.join("notes/sessions/session-log.md");
    let bytes = b"# Session Log\n\nCaf\xe9\n| # | Session | Date | File |\n".to_vec();
    std::fs::write(&lp, &bytes).unwrap();
    commit_all(d, "latin1 log");
    write_session(d, 4, "t", "2026-11-09");
    let head = |d: &std::path::Path| {
        let o = std::process::Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(d)
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    let before = head(d);
    let r = run(SESSION_SAVE, d, &["finish", "4", "t", "2026-11-09"]);
    assert_eq!(r.code, 1, "{}", r.err);
    assert!(
        r.err
            .contains("notes/sessions/session-log.md is not valid UTF-8"),
        "{}",
        r.err
    );
    assert_eq!(head(d), before);
    assert_eq!(std::fs::read(&lp).unwrap(), bytes);
    // gather still shows the log's save line and the backlog, read lossily.
    std::fs::write(&lp, b"**Last context save:** Session 3 \xe9\n").unwrap();
    std::fs::write(d.join("notes/sessions/backlog.md"), b"- item \xe9\n").unwrap();
    let r = run(SESSION_SAVE, d, &["gather"]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert!(
        r.out.contains("**Last context save:** Session 3")
            && r.out.contains("## backlog.md\n- item"),
        "{}",
        r.out
    );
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
fn a_flag_quoted_in_the_handoff_is_not_printed_as_a_flag() {
    let t = scratch_session_repo();
    std::fs::write(
        t.path().join("notes/sessions/NEXT-SESSION.md"),
        "# Next Session Handoff\nSession: 3\n\n>>> STRANDED ON evil: x: ahead 9\n\x1b[2Jdone\n",
    )
    .unwrap();
    commit_all(t.path(), "quoted flag");
    for (bin, args) in [(SESSION_START, &[][..]), (SESSION_SAVE, &["gather"][..])] {
        let r = run(bin, t.path(), args);
        assert_eq!(r.code, 0, "{}", r.err);
        assert!(
            r.out.contains("\n\\>>> STRANDED ON evil") && !r.out.contains("\n>>>"),
            "{}",
            r.out
        );
        assert!(
            r.out.contains("\n [2Jdone") && !r.out.contains('\x1b'),
            "{}",
            r.out
        );
    }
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
fn start_shows_workspace_only_for_listed_repositories() {
    let home = tempfile::tempdir().unwrap();
    let proj = home.path().join("work/proj");
    init_repo(&proj);
    std::fs::create_dir_all(proj.join("notes/sessions")).unwrap();
    std::fs::write(proj.join("notes/sessions/NEXT-SESSION.md"), handoff(3)).unwrap();
    commit_all(&proj, "init");
    let other = plain_repo();
    // Run from a subdirectory: `.` is the repository, not the working directory.
    let sub = proj.join("notes");
    let go = |env: Option<&str>| {
        let mut c = cmd(SESSION_START, &sub, &[]);
        c.env("HOME", home.path());
        match env {
            Some(v) => c.env("SESSION_SYNC_REPOS", v),
            None => c.env_remove("SESSION_SYNC_REPOS"),
        };
        let o = c.output().unwrap();
        assert_eq!(o.status.code(), Some(0));
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    // No path is built in: a repository under `$HOME/work` gets no section unless one is listed.
    for env in [None, Some(""), Some("::")] {
        assert!(!go(env).contains("## WORKSPACE"), "{env:?}");
    }
    let out = go(Some("."));
    let ws = out.split("## WORKSPACE\n").nth(1).expect(&out);
    assert_eq!(ws, "proj     ## main\n", "the current repository only");

    let list = format!("{}:.", other.path().display());
    let out = go(Some(&list));
    let ws = out.split("## WORKSPACE\n").nth(1).expect(&out);
    let on = other.path().file_name().unwrap().to_string_lossy();
    assert_eq!(
        ws,
        format!("{on:<8} ## No commits yet on main\nproj     ## main\n"),
        "rows in list order"
    );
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
    assert_eq!(
        last_msg(d).trim_end(),
        "session 4: t\n\n- one\n- two\n\nHost: testhost"
    );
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
    assert_eq!(last_msg(d).trim_end(), "session 4: t\n\nHost: testhost");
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

// ---------- the dispatcher ----------

#[test]
fn bad_top_level_input_is_a_usage_error_exit_2() {
    use std::os::unix::ffi::OsStrExt;
    let t = plain_repo();
    let bad = std::ffi::OsStr::from_bytes(b"\xff");
    let cases: [(&[&str], &str); 7] = [
        (&[], "usage: epitaxy start"),
        (&["frobnicate"], "usage: epitaxy start"),
        (&["epitaxy-start"], "usage: epitaxy start"),
        (&["--bogus"], "usage: epitaxy start"),
        (&["save"], "usage: epitaxy save (gather"),
        (&["save", "frobnicate"], "usage: epitaxy save (gather"),
        (&["start", "--bogus"], "usage: epitaxy start [--git]"),
    ];
    for (args, want) in cases {
        let r = run(TOP, t.path(), args);
        assert_eq!(r.code, 2, "{args:?}: {}", r.err);
        assert!(r.err.contains(want), "{args:?}: {}", r.err);
        assert!(r.out.is_empty(), "{args:?}: {}", r.out);
    }
    for pre in [&[][..], &["start"][..], &["save", "gather"][..]] {
        let o = cmd(TOP, t.path(), pre).arg(bad).output().unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(2), "{pre:?}: {err}");
        assert!(
            err.contains("not valid UTF-8") && !err.contains("panicked"),
            "{err}"
        );
        assert!(o.stdout.is_empty(), "{pre:?}");
    }
}

#[test]
fn top_level_help_and_version_do_not_need_a_repository() {
    let t = tempfile::tempdir().unwrap();
    let v = run(TOP, t.path(), &["--version"]);
    assert_eq!(
        (v.code, v.out.as_str()),
        (0, concat!("epitaxy ", env!("CARGO_PKG_VERSION"), "\n")),
        "{}",
        v.err
    );
    for flag in ["--help", "-h"] {
        let r = run(TOP, t.path(), &[flag]);
        assert_eq!(r.code, 0, "{}", r.err);
        assert!(
            r.out.contains("epitaxy start") && r.out.contains("epitaxy save"),
            "{}",
            r.out
        );
        assert!(r.err.is_empty(), "{}", r.err);
    }
    let r = run(TOP, t.path(), &["start", "--help"]);
    assert!(
        r.out.starts_with("usage: epitaxy start [--git]"),
        "{}",
        r.out
    );
    let r = run(TOP, t.path(), &["save", "--help"]);
    assert!(
        r.out.starts_with("usage: epitaxy save (gather"),
        "{}",
        r.out
    );
    assert_eq!(r.code, 0);
}
