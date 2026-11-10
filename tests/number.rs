//! `number()` against a scratch repository with a linked worktree.

mod common;
use common::{init_repo, isolate_git, sh};
use session::Repo;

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
    let repo = Repo::at(&d);
    assert_eq!(session::number(&repo), Ok(51));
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
        session::number(&repo),
        Ok(u32::MAX),
        "saturates instead of overflowing"
    );
    let nogit = base.join("nogit");
    std::fs::create_dir_all(&nogit).unwrap();
    assert!(
        session::number(&Repo::at(&nogit)).is_err(),
        "git failure is an error, not zero"
    );
}

#[test]
fn two_repos_work_in_parallel_threads() {
    isolate_git();
    let tmp = tempfile::tempdir().unwrap();
    let mk = |name: &str, n: u32| {
        let d = tmp.path().join(name);
        init_repo(&d);
        let s = d.join("notes/sessions");
        std::fs::create_dir_all(&s).unwrap();
        std::fs::write(s.join("NEXT-SESSION.md"), format!("# H\nSession: {n}\n")).unwrap();
        sh(&d, &["add", "-A"]);
        sh(&d, &["commit", "-q", "-m", "init"]);
        Repo::at(d)
    };
    let (a, b) = (mk("a", 10), mk("b", 20));
    std::thread::scope(|s| {
        let ha = s.spawn(|| (0..20).map(|_| session::number(&a)).collect::<Vec<_>>());
        let hb = s.spawn(|| (0..20).map(|_| session::number(&b)).collect::<Vec<_>>());
        assert!(ha.join().unwrap().iter().all(|r| *r == Ok(11)));
        assert!(hb.join().unwrap().iter().all(|r| *r == Ok(21)));
    });
}
