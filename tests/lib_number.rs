//! `number()` rules against scratch repositories: exclusion, remote refs, and the maximum.

mod common;
use common::{commit_all, handoff, isolate_git, scratch_session_repo, sh};
use session::{Repo, number, number_on};

#[test]
fn current_branch_is_excluded() {
    isolate_git();
    let t = scratch_session_repo(); // handoff says Session: 3
    let d = t.path();
    sh(d, &["checkout", "-q", "-b", "feat/session-9-mine"]);
    let repo = Repo::at(d);
    assert_eq!(
        number(&repo),
        Ok(4),
        "the branch being worked on does not count"
    );
    assert_eq!(
        number_on(&repo, ""),
        Ok(10),
        "a detached caller counts every branch"
    );
    sh(d, &["branch", "session-7-other"]);
    assert_eq!(number(&repo), Ok(8), "other branches still count");
}

#[test]
fn remote_refs_count() {
    isolate_git();
    let t = scratch_session_repo();
    let d = t.path();
    sh(
        d,
        &[
            "update-ref",
            "refs/remotes/origin/feat/session-12-x",
            "HEAD",
        ],
    );
    assert_eq!(number(&Repo::at(d)), Ok(13));
    // A remote ref of the current branch's name is the same branch, so it is excluded too.
    sh(d, &["checkout", "-q", "-b", "feat/session-12-x"]);
    assert_eq!(number(&Repo::at(d)), Ok(4));
}

#[test]
fn greatest_of_handoff_log_and_branch_wins() {
    isolate_git();
    let t = scratch_session_repo(); // handoff 3
    let d = t.path();
    let s = d.join("notes/sessions");
    let repo = Repo::at(d);
    assert_eq!(number(&repo), Ok(4), "handoff alone");
    std::fs::write(s.join("session-07-a-2026-01-01.md"), "x").unwrap();
    assert_eq!(number(&repo), Ok(8), "log beats handoff");
    sh(d, &["branch", "session-5-b"]);
    assert_eq!(number(&repo), Ok(8), "a lower branch changes nothing");
    sh(d, &["branch", "session-20-c"]);
    assert_eq!(number(&repo), Ok(21), "branch beats log");
    std::fs::write(s.join("NEXT-SESSION.md"), handoff(30)).unwrap();
    commit_all(d, "h30");
    assert_eq!(number(&repo), Ok(31), "handoff beats both");
}

#[test]
fn no_sources_gives_one() {
    isolate_git();
    let t = tempfile::tempdir().unwrap();
    common::init_repo(t.path());
    sh(t.path(), &["commit", "-q", "--allow-empty", "-m", "i"]);
    assert_eq!(number(&Repo::at(t.path())), Ok(1));
}
