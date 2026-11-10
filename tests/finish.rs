//! `finish` against a scratch repository.

mod common;
use common::{init_repo, isolate_git, sh};
use session::Repo;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

fn handoff(n: u32) -> String {
    format!("# Next Session Handoff\nSession: {n}\n")
}

#[test]
fn finish_updates_log_and_commits() {
    isolate_git();
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path().to_path_buf();
    init_repo(&d);
    std::fs::create_dir_all(d.join("notes/sessions")).unwrap();
    let s = d.join("notes/sessions");
    std::fs::write(s.join("NEXT-SESSION.md"), handoff(3)).unwrap();
    std::fs::write(s.join("session-log.md"), "# Session Log\n\n**Last context save:** Session 2 — x\n\n| # | Session | Date | File |\n|---|---|---|---|\n").unwrap();
    sh(&d, &["add", "-A"]);
    sh(&d, &["commit", "-q", "-m", "init"]);

    let repo = Repo::at(&d);
    assert_eq!(session::number(&repo), Ok(4));
    std::fs::write(s.join("NEXT-SESSION.md"), handoff(4)).unwrap();
    let missing = session::save::finish(&repo, 4, "t", Some("2026-11-09")).unwrap_err();
    assert_eq!(missing.code(), 1, "{missing:?}");
    assert!(
        missing.to_string().contains("session-04-t-2026-11-09.md"),
        "names the missing file: {missing:?}"
    );
    std::fs::write(s.join("session-04-t-2026-11-09.md"), "# S4\n").unwrap();
    let r = session::save::finish(&repo, 4, "t", Some("2026-11-09")).unwrap();
    assert!(r.contains("session 4: t"), "{r}");
    let log = std::fs::read_to_string(s.join("session-log.md")).unwrap();
    assert!(
        log.contains("Session 4 — 2026-11-09") && log.contains("| 4 | t |"),
        "{log}"
    );
    let again = session::save::finish(&repo, 4, "t", Some("2026-11-09")).unwrap_err();
    assert_eq!(
        again.code(),
        1,
        "rerun is a refusal, not breakage: {again:?}"
    );
    assert!(again.to_string().contains("already saved"), "{again:?}");

    // Session 5 with a failing pre-commit hook: the log must be unchanged afterwards.
    std::fs::write(s.join("NEXT-SESSION.md"), handoff(5)).unwrap();
    std::fs::write(s.join("session-05-u-2026-11-10.md"), "# S5\n").unwrap();
    let hook = d.join(".git/hooks/pre-commit");
    std::fs::write(&hook, "#!/bin/sh\necho HOOKMSG-nope >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let before = std::fs::read_to_string(s.join("session-log.md")).unwrap();
    let e = session::save::finish(&repo, 5, "u", Some("2026-11-10")).unwrap_err();
    assert_eq!(e.code(), 2, "{e:?}");
    assert!(e.to_string().contains("HOOKMSG-nope"), "{e:?}");
    assert_eq!(
        std::fs::read_to_string(s.join("session-log.md")).unwrap(),
        before,
        "log restored after a failed commit"
    );
    let staged = Command::new("git")
        .args(["diff", "--cached", "--name-only"])
        .current_dir(&d)
        .output()
        .unwrap();
    assert!(staged.stdout.is_empty(), "files unstaged after failure");

    // Something else already staged: refuse rather than sweep it into the commit.
    std::fs::remove_file(&hook).unwrap();
    std::fs::write(d.join("other.txt"), "x").unwrap();
    sh(&d, &["add", "other.txt"]);
    let e = session::save::finish(&repo, 5, "u", Some("2026-11-10")).unwrap_err();
    assert_eq!(e.code(), 1, "{e:?}");
    assert!(e.to_string().contains("other.txt"), "{e:?}");
    sh(&d, &["reset", "-q", "other.txt"]);
    let r = session::save::finish(&repo, 5, "u", Some("2026-11-10")).unwrap();
    assert!(r.contains("session 5: u"), "{r}");
}
