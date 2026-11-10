//! `number()` against a scratch repository with a linked worktree. Own test binary: the
//! working directory is process-wide.

mod common;
use common::{init_repo, isolate_git, sh};

#[test]
fn worktree_branch_counts() {
    isolate_git();
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let d = base.join("repo");
    init_repo(&d);
    sh(&d, &["commit", "-q", "--allow-empty", "-m", "init"]);
    let wt = base.join("wt");
    sh(
        &d,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feat/session-50-x",
            wt.to_str().unwrap(),
        ],
    );
    std::env::set_current_dir(&d).unwrap();
    assert_eq!(session::number(), Ok(51));
    sh(
        &d,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feat/session-4294967295-x",
            base.join("wt2").to_str().unwrap(),
        ],
    );
    assert_eq!(
        session::number(),
        Ok(u32::MAX),
        "saturates instead of overflowing"
    );
    let nogit = base.join("nogit");
    std::fs::create_dir_all(&nogit).unwrap();
    std::env::set_current_dir(&nogit).unwrap();
    assert!(
        session::number().is_err(),
        "git failure is an error, not zero"
    );
}
