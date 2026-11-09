//! `finish` against a scratch repository. One test: the working directory is process-wide.

use std::process::Command;

fn sh(dir: &std::path::Path, args: &[&str]) {
    assert!(
        Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn finish_updates_log_and_commits() {
    let d = std::env::temp_dir().join(format!("session-test-{}", std::process::id()));
    std::fs::create_dir_all(d.join("notes/sessions")).unwrap();
    sh(&d, &["init", "-q", "-b", "main"]);
    sh(&d, &["config", "user.email", "t@t"]);
    sh(&d, &["config", "user.name", "t"]);
    let s = d.join("notes/sessions");
    std::fs::write(
        s.join("NEXT-SESSION.md"),
        "# Next Session Handoff\nSession: 3\n",
    )
    .unwrap();
    std::fs::write(s.join("session-log.md"), "# Session Log\n\n**Last context save:** Session 2 — x\n\n| # | Session | Date | File |\n|---|---|---|---|\n").unwrap();
    sh(&d, &["add", "-A"]);
    sh(&d, &["commit", "-q", "-m", "init"]);

    std::env::set_current_dir(&d).unwrap();
    assert_eq!(session::number(), 4);
    std::fs::write(
        s.join("NEXT-SESSION.md"),
        "# Next Session Handoff\nSession: 4\n",
    )
    .unwrap();
    assert!(
        session::save::finish(4, "t", Some("2026-11-09")).is_err(),
        "missing session file"
    );
    std::fs::write(s.join("session-04-t-2026-11-09.md"), "# S4\n").unwrap();
    let r = session::save::finish(4, "t", Some("2026-11-09")).unwrap();
    assert!(r.contains("session 4: t"), "{r}");
    let log = std::fs::read_to_string(s.join("session-log.md")).unwrap();
    assert!(
        log.contains("Session 4 — 2026-11-09") && log.contains("| 4 | t |"),
        "{log}"
    );
    assert!(
        session::save::finish(4, "t", Some("2026-11-09")).is_err(),
        "second save, nothing staged"
    );
    let _ = std::fs::remove_dir_all(&d);
}
