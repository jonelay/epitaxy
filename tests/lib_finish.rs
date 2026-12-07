//! `finish` branches against scratch repositories.

mod common;
use common::{commit_all, handoff, isolate_git, scratch_session_repo, sh};
use epitaxy::Repo;
use epitaxy::save::finish;
use std::path::Path;

const DATE: &str = "2026-11-09";

fn write_session(d: &Path, n: u32, handoff_text: &str) {
    let s = d.join("notes/sessions");
    std::fs::write(s.join("NEXT-SESSION.md"), handoff_text).unwrap();
    std::fs::write(s.join(format!("session-{n:02}-t-{DATE}.md")), "# S\n").unwrap();
}

fn committed_files(d: &Path) -> String {
    let o = std::process::Command::new("git")
        .args(["show", "--name-only", "--format=", "HEAD"])
        .current_dir(d)
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn missing_last_context_save_line_is_inserted_at_line_two() {
    isolate_git();
    let t = scratch_session_repo();
    let d = t.path();
    let lp = d.join("notes/sessions/session-log.md");
    std::fs::write(&lp, "# Session Log\n\n| # | Session | Date | File |\n").unwrap();
    commit_all(d, "log without save line");
    write_session(d, 4, &handoff(4));
    finish(&Repo::at(d), 4, "t", Some(DATE)).unwrap();
    let log = std::fs::read_to_string(&lp).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines[0], "# Session Log");
    assert_eq!(
        lines[1], "**Last context save:** Session 4 — 2026-11-09",
        "{log}"
    );
    assert_eq!(log.matches("Last context save").count(), 1);
}

#[test]
fn works_without_a_session_log() {
    isolate_git();
    let t = scratch_session_repo();
    let d = t.path();
    sh(d, &["rm", "-q", "notes/sessions/session-log.md"]);
    commit_all(d, "drop log");
    write_session(d, 4, &handoff(4));
    let r = finish(&Repo::at(d), 4, "t", Some(DATE)).unwrap();
    assert!(!r.contains("session-log.md"), "{r}");
    assert!(!d.join("notes/sessions/session-log.md").exists());
    assert!(committed_files(d).contains("session-04-t-2026-11-09.md"));
}

#[test]
fn backlog_and_design_decisions_join_only_when_dirty() {
    isolate_git();
    let t = scratch_session_repo();
    let d = t.path();
    let s = d.join("notes/sessions");
    std::fs::write(s.join("backlog.md"), "one\n").unwrap();
    std::fs::write(s.join("design-decisions.md"), "one\n").unwrap();
    commit_all(d, "docs");
    write_session(d, 4, &handoff(4));
    // backlog modified, design-decisions untouched.
    std::fs::write(s.join("backlog.md"), "two\n").unwrap();
    let r = finish(&Repo::at(d), 4, "t", Some(DATE)).unwrap();
    assert!(r.contains("  notes/sessions/backlog.md"), "{r}");
    assert!(!r.contains("design-decisions.md"), "{r}");
    let c = committed_files(d);
    assert!(
        c.contains("backlog.md") && !c.contains("design-decisions.md"),
        "{c}"
    );

    // An untracked design-decisions.md counts as dirty; a committed, unchanged backlog does not.
    write_session(d, 5, &handoff(5));
    std::fs::write(s.join("design-decisions.md"), "three\n").unwrap();
    let r = finish(&Repo::at(d), 5, "t", Some(DATE)).unwrap();
    assert!(r.contains("  notes/sessions/design-decisions.md"), "{r}");
    assert!(!r.contains("backlog.md"), "{r}");
}

#[test]
fn long_handoff_warns_at_sixty_one_lines_not_sixty() {
    isolate_git();
    let t = scratch_session_repo();
    let d = t.path();
    let body = |n: usize| {
        format!(
            "# Next Session Handoff\nSession: 4\n{}",
            "x\n".repeat(n - 2)
        )
    };
    write_session(d, 4, &body(60));
    let r = finish(&Repo::at(d), 4, "t", Some(DATE)).unwrap();
    assert!(!r.contains("warn:"), "{r}");
    write_session(d, 5, &body(61).replace("Session: 4", "Session: 5"));
    let r = finish(&Repo::at(d), 5, "t", Some(DATE)).unwrap();
    assert!(
        r.contains("warn: notes/sessions/NEXT-SESSION.md is 61 lines (target 60)"),
        "{r}"
    );
}
