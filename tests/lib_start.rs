//! `start::run` sections and `gather` details against scratch repositories.
//! Environment-dependent pieces (hooksPath, default sync repos, `ent`) run as child processes.

mod common;
use common::{
    SESSION_SAVE, SESSION_START, cmd, commit_all, handoff, isolate_git, run, scratch_session_repo,
    sh,
};
use session::Repo;
use session::start::{Opts, run as start};

/// Empty the workspace list once for this binary so `start` touches only the scratch repo.
fn quiet() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    isolate_git();
    ONCE.call_once(|| {
        // SAFETY: runs once before any test body in this binary starts a process or thread.
        unsafe { std::env::set_var("SESSION_SYNC_REPOS", "") };
    });
}

fn report(d: &std::path::Path) -> String {
    start(&Repo::at(d), &Opts::default()).unwrap()
}

/// `origin/main` points at the current commit; no real remote is needed.
fn fake_default(d: &std::path::Path) {
    sh(d, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
}

#[test]
fn on_default_branch_has_no_not_on_default_section() {
    quiet();
    let t = scratch_session_repo();
    fake_default(t.path());
    assert!(!report(t.path()).contains("NOT ON DEFAULT BRANCH"));
}

#[test]
fn not_on_default_branch_identical_suppressed_and_newer_handoffs() {
    quiet();
    let t = scratch_session_repo(); // main: Session 3
    let d = t.path();
    fake_default(d);
    sh(d, &["checkout", "-q", "-b", "feat/x"]);
    let r = report(d);
    assert!(
        r.contains("## NOT ON DEFAULT BRANCH (feat/x) vs origin/main\n(handoff identical)"),
        "{r}"
    );

    // This branch is ahead (Session 4): the default branch's older copy collapses to one line.
    std::fs::write(d.join("notes/sessions/NEXT-SESSION.md"), handoff(4)).unwrap();
    commit_all(d, "h4");
    let r = report(d);
    assert!(
        r.contains("origin/main handoff suppressed (Session: 3, this branch's is 4)"),
        "{r}"
    );

    // The default branch is ahead (Session 9): its text is shown in full.
    sh(d, &["checkout", "-q", "main"]);
    std::fs::write(
        d.join("notes/sessions/NEXT-SESSION.md"),
        "# H\nSession: 9\nNEWER-BODY\n",
    )
    .unwrap();
    commit_all(d, "h9");
    fake_default(d);
    sh(d, &["checkout", "-q", "feat/x"]);
    let r = report(d);
    assert!(
        r.contains("-- origin/main handoff:\n# H\nSession: 9\nNEWER-BODY"),
        "{r}"
    );
}

#[test]
fn worktrees_show_ahead_then_behind() {
    quiet();
    let t = scratch_session_repo();
    let d = t.path();
    let wt = tempfile::tempdir().unwrap();
    let wtp = wt.path().join("feat");
    sh(
        d,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feat/w",
            wtp.to_str().unwrap(),
        ],
    );
    for i in 0..2 {
        std::fs::write(wtp.join(format!("w{i}")), "x").unwrap();
        commit_all(&wtp, &format!("w{i}"));
    }
    std::fs::write(d.join("m"), "x").unwrap();
    commit_all(d, "m"); // main moves one commit past the branch point
    fake_default(d);
    let r = report(d);
    let w = r.split("## WORKTREES\n").nth(1).expect("worktrees section");
    let feat = w.lines().find(|l| l.contains("feat/w")).expect(w);
    assert!(feat.contains("+2/-1"), "ahead 2, behind 1: {feat}");
    let main = w.lines().find(|l| l.contains("* main")).expect(w);
    assert!(main.contains("+0/-0"), "{main}");
}

#[test]
fn decisions_fall_back_to_the_latest_log() {
    quiet();
    let t = scratch_session_repo();
    let d = t.path();
    let s = d.join("notes/sessions");
    std::fs::write(
        s.join("session-03-a-2026-11-01.md"),
        "# S3\n## Design Decisions\n- chose X\n## Next\nq\n",
    )
    .unwrap();
    let r = report(d);
    assert!(
        r.contains("## DECISIONS (session-03-a-2026-11-01.md; the handoff has no decisions block)\n## Design Decisions\n- chose X"),
        "{r}"
    );
    assert!(!r.contains("## Next"), "stops at the next heading: {r}");

    std::fs::write(
        s.join("NEXT-SESSION.md"),
        "# H\nSession: 3\n## Decisions\n- y\n",
    )
    .unwrap();
    assert!(
        !report(d).contains("## DECISIONS ("),
        "handoff already has decisions"
    );

    std::fs::write(s.join("NEXT-SESSION.md"), handoff(3)).unwrap();
    std::fs::write(s.join("session-03-a-2026-11-01.md"), "# S3\nno section\n").unwrap();
    assert!(
        !report(d).contains("## DECISIONS ("),
        "no section in the log, nothing printed"
    );
}

fn nested_cc(home: &std::path::Path, hooks: Option<&str>) -> String {
    let cc = home.join("projects");
    common::init_repo(&cc);
    if let Some(h) = hooks {
        sh(&cc, &["config", "core.hooksPath", h]);
    }
    cc.to_str().unwrap().to_string()
}

#[test]
fn hooks_path_line_reports_expected_unexpected_and_unset() {
    for (hooks, want) in [
        (Some("hooks"), "hooksPath=hooks\n"),
        (Some("other"), "hooksPath=other  <<< expected: hooks\n"),
        (None, "hooksPath=UNSET  <<< expected: hooks\n"),
    ] {
        let t = scratch_session_repo();
        let home = tempfile::tempdir().unwrap();
        let cc = nested_cc(home.path(), hooks);
        let r = cmd(SESSION_START, t.path(), &[])
            .env("SESSION_SYNC_REPOS", &cc)
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&r.stdout);
        assert!(out.contains(want), "{hooks:?}: {out}");
    }
}

#[test]
fn no_hooks_line_without_a_cc_repo_in_the_list() {
    let t = scratch_session_repo();
    let r = run(SESSION_START, t.path(), &[]);
    assert!(!r.out.contains("hooksPath"), "{}", r.out);
}

#[test]
fn sync_repos_defaults_to_home_cc_and_env_overrides() {
    let t = scratch_session_repo();
    let home = t.path(); // cmd() sets HOME to the scratch dir
    nested_cc(home, Some("hooks"));
    // Run inside `$HOME/projects`: the default list is shown only for a repo under it.
    let cc = home.join("projects");
    std::fs::create_dir_all(cc.join("notes/sessions")).unwrap();
    std::fs::write(
        cc.join("notes/sessions/NEXT-SESSION.md"),
        common::handoff(3),
    )
    .unwrap();
    let out = |env: Option<&str>| {
        let mut c = cmd(SESSION_START, &cc, &[]);
        c.env("HOME", home);
        match env {
            Some(v) => c.env("SESSION_SYNC_REPOS", v),
            None => c.env_remove("SESSION_SYNC_REPOS"),
        };
        String::from_utf8_lossy(&c.output().unwrap().stdout).into_owned()
    };
    let d = out(None);
    let ws = d.split("## WORKSPACE\n").nth(1).unwrap();
    assert!(
        ws.contains("hooksPath=hooks"),
        "default list includes $HOME/projects: {ws}"
    );
    assert!(ws.contains("tools") && ws.contains("ref"), "{ws}");
    let e = out(Some(""));
    assert!(
        !e.split("## WORKSPACE\n")
            .nth(1)
            .unwrap()
            .contains("hooksPath"),
        "{e}"
    );
}

#[test]
fn gather_reports_ent_issues_when_ent_and_data_branch_exist() {
    use std::os::unix::fs::PermissionsExt;
    let t = scratch_session_repo();
    let d = t.path();
    let bin = tempfile::tempdir().unwrap();
    let ent = bin.path().join("ent");
    std::fs::write(&ent, "#!/bin/sh\nseq 1 50 | sed 's/^/issue-/'\n").unwrap();
    std::fs::set_permissions(&ent, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap()
    );
    let go = || {
        let o = cmd(SESSION_SAVE, d, &[])
            .env("PATH", &path)
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    assert!(
        !go().contains("## ENT issues"),
        "no origin/entomologist-data yet"
    );
    sh(
        d,
        &[
            "update-ref",
            "refs/remotes/origin/entomologist-data",
            "HEAD",
        ],
    );
    let out = go();
    let sec = out.split("## ENT issues\n").nth(1).expect(&out);
    assert_eq!(
        sec.lines().filter(|l| l.starts_with("issue-")).count(),
        40,
        "capped at 40"
    );
    assert!(
        sec.contains("issue-1\n") && !sec.contains("issue-41"),
        "{sec}"
    );
}

#[test]
fn gather_prints_sections_for_files_and_status_cap() {
    quiet();
    let t = scratch_session_repo();
    let d = t.path();
    let s = d.join("notes/sessions");
    std::fs::write(s.join("backlog.md"), "BL-ITEM\n").unwrap();
    for i in 0..30 {
        std::fs::write(d.join(format!("u{i:02}.txt")), "x").unwrap();
    }
    let out = session::save::gather(&Repo::at(d), false).unwrap();
    assert!(
        out.contains("has notes/sessions/backlog.md\nhas notes/sessions/session-log.md"),
        "{out}"
    );
    assert!(out.contains("## backlog.md\nBL-ITEM"), "{out}");
    assert!(
        out.contains("## NEXT-SESSION.md\n# Next Session Handoff"),
        "{out}"
    );
    let st = out.split("-- status:\n").nth(1).unwrap();
    assert!(
        st.lines().count() <= 20,
        "status capped at 20 lines: {}",
        st.lines().count()
    );
}
