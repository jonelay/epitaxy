//! Host awareness, staleness flags and the Lattice scan, through the built binaries.

mod common;
use common::{
    SESSION_SAVE, SESSION_START, cmd, commit_all, handoff, isolate_git, run, scratch_session_repo,
};
use std::path::Path;
use std::process::Command;

fn out(c: &mut Command) -> String {
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// Save session 4 through `epitaxy save finish`, as `testhost`.
fn save_4(d: &Path) {
    let s = d.join("notes/sessions");
    std::fs::write(s.join("NEXT-SESSION.md"), handoff(4)).unwrap();
    std::fs::write(s.join("session-04-t-2026-11-09.md"), "# S\n").unwrap();
    let r = run(SESSION_SAVE, d, &["finish", "4", "t", "2026-11-09"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
}

#[test]
fn start_names_the_host_and_the_last_save() {
    isolate_git();
    let t = scratch_session_repo();
    let d = t.path();
    // The scratch repo's first commit carries no trailer: no host is claimed for it.
    let o = run(SESSION_START, d, &[]).out;
    let line = o.lines().nth(2).unwrap_or_default();
    assert!(
        line.starts_with("Host: testhost. Last save: today (")
            && line.ends_with("; 0 commits since."),
        "{o}"
    );
    assert!(!o.contains(">>>"), "{o}");

    save_4(d);
    let o = run(SESSION_START, d, &[]).out;
    assert!(o.contains("Last save: today on testhost ("), "{o}");
    assert!(!o.contains(">>>"), "{o}");
    assert!(
        run(SESSION_SAVE, d, &["gather"])
            .out
            .contains("## HOST\ntesthost ")
    );
}

#[test]
fn a_save_from_another_host_is_flagged() {
    isolate_git();
    let t = scratch_session_repo();
    let d = t.path();
    save_4(d);
    let o = out(cmd(SESSION_START, d, &[]).env("SESSION_HOST", "Other.lan"));
    assert!(
        o.contains("Host: other. Last save: today on testhost ("),
        "{o}"
    );
    assert!(o.contains(">>> LAST SAVE WAS ON testhost:"), "{o}");
}

#[test]
fn commits_after_the_save_flag_a_stale_handoff() {
    isolate_git();
    let t = scratch_session_repo();
    let d = t.path();
    for i in 0..9 {
        std::fs::write(d.join("work.txt"), format!("{i}\n")).unwrap();
        commit_all(d, "work");
    }
    let o = run(SESSION_START, d, &[]).out;
    assert!(
        o.contains("; 9 commits since.") && !o.contains(">>> STALE"),
        "{o}"
    );
    std::fs::write(d.join("work.txt"), "last\n").unwrap();
    commit_all(d, "work");
    let o = run(SESSION_START, d, &[]).out;
    assert!(
        o.contains(">>> STALE HANDOFF: 10 commits landed after the last save"),
        "{o}"
    );
}

#[test]
fn an_old_save_is_flagged() {
    isolate_git();
    let t = scratch_session_repo();
    let d = t.path();
    std::fs::write(
        d.join("notes/sessions/NEXT-SESSION.md"),
        handoff(3) + "more\n",
    )
    .unwrap();
    let o = Command::new("git")
        .args(["commit", "-qam", "old save"])
        .current_dir(d)
        .env("GIT_COMMITTER_DATE", "2020-01-01T00:00:00Z")
        .output()
        .unwrap();
    assert!(o.status.success());
    let o = run(SESSION_START, d, &[]).out;
    assert!(o.contains(">>> OLD HANDOFF: saved "), "{o}");
}

#[test]
fn the_local_host_is_never_contacted() {
    isolate_git();
    let t = scratch_session_repo();
    let d = t.path();
    // Named twice (list and flag: its whole name in another case, and its short name): one
    // section, no ssh.
    let o = out(cmd(SESSION_START, d, &["--host", "testhost"])
        .env("SESSION_HOST", "testhost.lan")
        .env("SESSION_HOSTS", "TestHost.lan:-bad"));
    assert_eq!(o.matches("## TESTHOST").count(), 1, "{o}");
    assert!(
        o.contains("## TESTHOST.LAN\n(this host, not contacted)"),
        "{o}"
    );
    assert!(o.contains("\nHost: testhost. Last save: "), "{o}");
    assert!(
        o.contains("## -BAD\n(invalid host name, not contacted)"),
        "{o}"
    );
    // A host is named with `--host NAME`; there is no flag per host.
    let r = run(SESSION_START, d, &["--alpha"]);
    assert_eq!(r.code, 2, "--alpha is not a flag: {}", r.out);
}

/// A directory holding an executable `ssh` that appends its arguments to `<dir>/called` and
/// prints one status row; no host is ever contacted.
fn fake_ssh() -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("ssh");
    let log = dir.path().join("called");
    std::fs::write(
        &p,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{}'\necho 'proj     ## main...origin/main [ahead 2] tracked=0 untracked=0 unpushed=2'\n",
            log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

#[test]
fn named_hosts_with_no_repositories_are_not_contacted() {
    isolate_git();
    let home = tempfile::tempdir().unwrap();
    let d = home.path().join("work/proj");
    common::init_repo(&d);
    std::fs::create_dir_all(d.join("notes/sessions")).unwrap();
    std::fs::write(d.join("notes/sessions/NEXT-SESSION.md"), handoff(3)).unwrap();
    commit_all(&d, "init");
    let ssh = fake_ssh();
    let called = ssh.path().join("called");
    let go = |repos: Option<&str>| {
        let mut c = cmd(SESSION_START, &d, &["--host", "flag-box"]);
        c.env("HOME", home.path())
            .env("SESSION_HOST", "testhost.lan")
            .env("SESSION_HOSTS", "otherbox:TestHost.lan:-bad");
        match repos {
            Some(v) => c.env("SESSION_SYNC_REPOS", v),
            None => c.env_remove("SESSION_SYNC_REPOS"),
        };
        with_path(&mut c, ssh.path())
    };
    let none = "(no repositories listed; SESSION_SYNC_REPOS names them, `.` for this repository)";
    for repos in [None, Some("")] {
        let o = go(repos);
        assert!(o.contains(&format!("## OTHERBOX\n{none}\n")), "{o}");
        assert!(o.contains(&format!("## FLAG-BOX\n{none}\n")), "{o}");
        assert_eq!(o.matches(none).count(), 2, "{o}");
        // The reasons a host is skipped outright still come first.
        assert!(
            o.contains("## TESTHOST.LAN\n(this host, not contacted)"),
            "{o}"
        );
        assert!(
            o.contains("## -BAD\n(invalid host name, not contacted)"),
            "{o}"
        );
        assert!(!o.contains("## WORKSPACE"), "{o}");
        assert!(!called.exists(), "ssh was run with nothing to check: {o}");
    }

    // Positive control: with `.` listed the same fake is run once per contactable host, and the
    // current repository is addressed under the remote home.
    let o = go(Some("."));
    assert!(!o.contains(none), "{o}");
    assert!(
        o.contains("## OTHERBOX\nproj     ## main...origin/main [ahead 2] tracked=0 untracked=0 unpushed=2\n>>> STRANDED ON otherbox: proj: ahead 2 — "),
        "{o}"
    );
    let log = std::fs::read_to_string(&called).unwrap();
    assert_eq!(log.matches("BatchMode=yes").count(), 2, "{log}");
    assert_eq!(log.matches(r#"p="$HOME"/'work/proj';"#).count(), 2, "{log}");
    assert!(log.contains("\notherbox\n") && log.contains("\nflag-box\n"));
    assert!(!log.to_lowercase().contains("testhost"), "{log}");
}

/// A committed session repository at `<home>/work/proj`.
fn home_with_proj() -> (tempfile::TempDir, std::path::PathBuf) {
    let home = tempfile::tempdir().unwrap();
    let d = home.path().join("work/proj");
    common::init_repo(&d);
    std::fs::create_dir_all(d.join("notes/sessions")).unwrap();
    std::fs::write(d.join("notes/sessions/NEXT-SESSION.md"), handoff(3)).unwrap();
    commit_all(&d, "init");
    (home, d)
}

#[test]
fn hosts_that_share_a_first_label_are_each_checked() {
    isolate_git();
    let (home, d) = home_with_proj();
    let ssh = fake_ssh();
    let called = ssh.path().join("called");
    let go = |local: &str, hosts: &str| {
        let _ = std::fs::remove_file(&called);
        let mut c = cmd(SESSION_START, &d, &[]);
        c.env("HOME", home.path())
            .env("SESSION_HOST", local)
            .env("SESSION_HOSTS", hosts)
            .env("SESSION_SYNC_REPOS", ".");
        let o = with_path(&mut c, ssh.path());
        (o, std::fs::read_to_string(&called).unwrap_or_default())
    };
    // Two addresses and two domains: four hosts, none of them this one.
    let (o, log) = go(
        "testhost",
        "192.0.2.1,192.0.2.2,a.example.com,a.example.org,A.Example.com",
    );
    for h in ["192.0.2.1", "192.0.2.2", "a.example.com", "a.example.org"] {
        assert!(
            o.contains(&format!("## {}\nproj ", h.to_uppercase())),
            "{o}"
        );
        assert!(
            log.contains(&format!("\n{h}\n")),
            "{h} not contacted: {log}"
        );
    }
    assert_eq!(o.matches("\n## A.EXAMPLE.COM\n").count(), 1, "{o}");
    assert_eq!(log.matches("BatchMode=yes").count(), 4, "{log}");

    // An address is not cut to `192`: a host named `192` is another machine.
    let (o, log) = go("192", "192.0.2.1");
    assert!(o.contains("## 192.0.2.1\nproj "), "{o}");
    assert!(log.contains("\n192.0.2.1\n"), "{log}");

    // An address is never assumed to be this machine, even when that is its name here: an
    // extra ssh call to oneself costs less than another machine left unchecked.
    let (o, log) = go("192.0.2.1", "192.0.2.1 192.0.2.2");
    assert!(o.contains("\nHost: 192.0.2.1. Last save: "), "{o}");
    assert!(!o.contains("(this host, not contacted)"), "{o}");
    assert!(o.contains("## 192.0.2.1\nproj "), "{o}");
    assert!(o.contains("## 192.0.2.2\nproj "), "{o}");
    assert_eq!(log.matches("BatchMode=yes").count(), 2, "{log}");
}

/// A directory holding an executable `ssh` that runs the script it is given with `sh`, with
/// `remote_home` as `$HOME`: the real remote script against scratch repositories, no host.
fn fake_ssh_running(remote_home: &Path) -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("ssh");
    std::fs::write(
        &p,
        format!(
            "#!/bin/sh\nfor a; do last=$a; done\nHOME='{}' exec sh -c \"$last\"\n",
            remote_home.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

/// A copy of a repository under `<remote>/r/<name>`, pushed to its own bare `origin`.
fn remote_copy(remote: &Path, name: &str) -> std::path::PathBuf {
    let bare = remote.join(format!("origins/{name}.git"));
    std::fs::create_dir_all(&bare).unwrap();
    common::sh(&bare, &["init", "-q", "--bare", "-b", "main"]);
    let d = remote.join("r").join(name);
    common::init_repo(&d);
    std::fs::write(d.join("f.txt"), "0\n").unwrap();
    commit_all(&d, "init");
    common::sh(&d, &["remote", "add", "origin", bare.to_str().unwrap()]);
    common::sh(&d, &["push", "-q", "-u", "origin", "main"]);
    d
}

#[test]
fn stranded_work_on_a_host_is_flagged_by_kind() {
    isolate_git();
    let (home, d) = home_with_proj();
    let remote = tempfile::tempdir().unwrap();
    let r = remote.path();
    let edit = |d: &Path, text: &str| {
        std::fs::write(d.join("f.txt"), text).unwrap();
        commit_all(d, "work");
    };
    let ahead = remote_copy(r, "ahead");
    edit(&ahead, "1\n");
    edit(&ahead, "2\n");
    let noup = remote_copy(r, "noup");
    common::sh(&noup, &["checkout", "-q", "-b", "feat"]);
    edit(&noup, "1\n");
    let gone = remote_copy(r, "gone");
    common::sh(&gone, &["checkout", "-q", "-b", "feat2"]);
    edit(&gone, "1\n");
    common::sh(&gone, &["push", "-q", "-u", "origin", "feat2"]);
    common::sh(&gone, &["push", "-q", "origin", "--delete", "feat2"]);
    edit(&gone, "2\n");
    let tracked = remote_copy(r, "tracked");
    std::fs::write(tracked.join("f.txt"), "changed\n").unwrap();
    let untrk = remote_copy(r, "untrk");
    std::fs::write(untrk.join("build.out"), "x\n").unwrap();
    std::fs::write(untrk.join("build2.out"), "x\n").unwrap();
    remote_copy(r, "clean");

    // The same relative paths under the local home; `missing` exists on neither side.
    let names = [
        "ahead", "noup", "gone", "missing", "tracked", "untrk", "clean",
    ];
    let repos: Vec<String> = names
        .iter()
        .map(|n| format!("{}/r/{n}", home.path().display()))
        .collect();
    let ssh = fake_ssh_running(r);
    let mut c = cmd(SESSION_START, &d, &["--host", "beta"]);
    c.env("HOME", home.path())
        .env("SESSION_SYNC_REPOS", repos.join(":"));
    let o = with_path(&mut c, ssh.path());
    let section = o.split("\n## BETA\n").nth(1).unwrap_or_default();
    let tail = "commits or changes there that are not pushed";
    let want = format!(
        "\
ahead    ## main...origin/main [ahead 2] tracked=0 untracked=0 unpushed=2
noup     ## feat tracked=0 untracked=0 unpushed=1
gone     ## feat2...origin/feat2 [gone] tracked=0 untracked=0 unpushed=2
missing  MISSING (no git repository at this path)
tracked  ## main...origin/main tracked=1 untracked=0 unpushed=0
untrk    ## main...origin/main tracked=0 untracked=2 unpushed=0
clean    ## main...origin/main tracked=0 untracked=0 unpushed=0
>>> STRANDED ON beta: ahead: ahead 2 — {tail}
>>> STRANDED ON beta: noup: 1 commit not on the fetched remote — {tail}
>>> STRANDED ON beta: gone: 2 commits not on the fetched remote — {tail}
>>> STRANDED ON beta: tracked: 1 tracked change — {tail}
"
    );
    assert_eq!(section, want, "{o}");
}

#[test]
fn a_save_that_leaves_the_handoff_unchanged_is_still_the_last_save() {
    isolate_git();
    let t = scratch_session_repo();
    let d = t.path();
    let s = d.join("notes/sessions");
    std::fs::write(s.join("NEXT-SESSION.md"), handoff(4)).unwrap();
    std::fs::write(s.join("session-04-t-2026-11-09.md"), "# S\n").unwrap();
    let finish = ["finish", "4", "t", "2026-11-09"];
    out(cmd(SESSION_SAVE, d, &finish).env("SESSION_HOST", "alpha"));
    // On another machine only the session log gains a line; finish commits it.
    std::fs::write(s.join("session-04-t-2026-11-09.md"), "# S\nmore\n").unwrap();
    out(cmd(SESSION_SAVE, d, &finish).env("SESSION_HOST", "beta"));
    let changed = out(Command::new("git")
        .args(["show", "--name-only", "--format=%B", "HEAD"])
        .current_dir(d));
    assert!(changed.contains("Host: beta"), "{changed}");
    assert!(!changed.contains("NEXT-SESSION.md"), "{changed}");

    let o = out(cmd(SESSION_START, d, &[]).env("SESSION_HOST", "beta"));
    assert!(o.contains("Host: beta. Last save: today on beta ("), "{o}");
    assert!(o.contains("; 0 commits since."), "{o}");
    assert!(!o.contains(">>> LAST SAVE WAS ON"), "{o}");
    // A later commit without the trailer does not become the save.
    std::fs::write(s.join("session-04-t-2026-11-09.md"), "# S\nmore\nyet\n").unwrap();
    commit_all(d, "notes: touch the log by hand");
    let o = out(cmd(SESSION_START, d, &[]).env("SESSION_HOST", "alpha"));
    assert!(o.contains("Last save: today on beta ("), "{o}");
    assert!(o.contains("; 1 commit since."), "{o}");
    assert!(o.contains(">>> LAST SAVE WAS ON beta:"), "{o}");
}

/// A directory holding an executable `latt` that prints `stdout` and exits `code`.
fn fake_latt(stdout: &str, code: i32) -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("latt");
    std::fs::write(
        &p,
        format!("#!/bin/sh\necho \"$@\" >&2\ncat <<'EOF'\n{stdout}\nEOF\nexit {code}\n"),
    )
    .unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

/// Run `c` with a PATH of two directories: `front` (the fake under test) and a scratch one of
/// symlinks to the programs the binaries and the fakes call. No system directory is on it, so
/// the result does not depend on what else the machine has installed (`latt`, `timeout`).
fn with_path(c: &mut Command, front: &Path) -> String {
    let tools = tempfile::tempdir().unwrap();
    let host_path = std::env::var_os("PATH").unwrap();
    for name in ["git", "sh", "cat", "head", "grep", "basename"] {
        let real = std::env::split_paths(&host_path)
            .map(|d| d.join(name))
            .find(|p| p.is_file())
            .unwrap_or_else(|| panic!("{name} is not on PATH"));
        std::os::unix::fs::symlink(real, tools.path().join(name)).unwrap();
    }
    let path = std::env::join_paths([front, tools.path()]).unwrap();
    out(c.env("PATH", path))
}

#[test]
fn the_lattice_scan_reports_counts_in_start_and_gather() {
    isolate_git();
    let t = scratch_session_repo();
    let d = t.path();
    let json = r#"{"findings": [
      {"code": "VACANCY", "file": "reg.md", "line": 7, "message": "edge to a missing node", "node_id": "A-1", "severity": "error"},
      {"code": "COVERAGE", "file": "reg.md", "line": 9, "message": "untested", "node_id": "A-2", "severity": "warning"}],
      "scope": {"files": 1}}"#;
    let want = "## LATTICE\n--profile p.yaml --target .\nexit 1: 1 error, 1 warning\n  VACANCY reg.md:7 edge to a missing node\n";

    // No scan file: no section, and latt is not run.
    let bin = fake_latt(json, 1);
    assert!(!with_path(&mut cmd(SESSION_START, d, &[]), bin.path()).contains("LATTICE"));

    std::fs::write(
        d.join("notes/sessions/latt-scan"),
        "# the register\n--profile p.yaml --target .\n",
    )
    .unwrap();
    let o = with_path(&mut cmd(SESSION_START, d, &[]), bin.path());
    assert!(o.contains(want), "{o}");
    let o = with_path(&mut cmd(SESSION_SAVE, d, &["gather"]), bin.path());
    assert!(o.contains(want), "{o}");

    // Exit 2 is "could not run", with latt's first stderr line (here, the arguments it got).
    let broken = fake_latt("", 2);
    let o = with_path(&mut cmd(SESSION_START, d, &[]), broken.path());
    assert!(
        o.contains("could not run (exit 2): validate --profile p.yaml --target . --format json"),
        "{o}"
    );

    // No latt at all: said once, nothing run.
    let empty = tempfile::tempdir().unwrap();
    let o = with_path(&mut cmd(SESSION_START, d, &[]), empty.path());
    assert!(
        o.contains("(latt is not on PATH; 1 scan(s) in notes/sessions/latt-scan not run)"),
        "{o}"
    );
}

/// Commit everything with `msg` at a fixed past date (author and committer).
fn commit_dated(d: &Path, msg: &str, date: &str) {
    common::sh(d, &["add", "-A"]);
    let o = Command::new("git")
        .args(["commit", "-q", "-m", msg])
        .current_dir(d)
        .env("GIT_AUTHOR_DATE", date)
        .env("GIT_COMMITTER_DATE", date)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn an_older_save_merged_from_a_side_branch_is_not_the_last_save() {
    isolate_git();
    let t = scratch_session_repo();
    let d = t.path();
    let s = d.join("notes/sessions");
    // An old save on a side branch: a session log and the trailer, the handoff untouched.
    common::sh(d, &["checkout", "-q", "-b", "side"]);
    std::fs::write(s.join("session-02-old-2020-01-01.md"), "# S\n").unwrap();
    commit_dated(d, "session 2: old\n\nHost: oldbox", "2020-01-01T00:00:00Z");
    common::sh(d, &["checkout", "-q", "main"]);
    save_4(d);
    common::sh(d, &["merge", "-q", "--no-ff", "-m", "merge side", "side"]);

    // The merge brings the old save into `<handoff commit>..HEAD`, but it is not a
    // descendant of the handoff commit: it did not come after it.
    let o = run(SESSION_START, d, &[]).out;
    assert!(o.contains("Last save: today on testhost ("), "{o}");
    assert!(!o.contains(">>> LAST SAVE WAS ON"), "{o}");
    assert!(!o.contains(">>> OLD HANDOFF"), "{o}");
    // The merged commit is still one the handoff does not cover.
    assert!(o.contains("; 1 commit since."), "{o}");

    // A save made after the handoff's on a branch and merged in is later, and is the save.
    common::sh(d, &["checkout", "-q", "-b", "after"]);
    std::fs::write(s.join("session-04-t-2026-11-09.md"), "# S\nmore\n").unwrap();
    commit_all(d, "session 4: t\n\nHost: beta");
    common::sh(d, &["checkout", "-q", "main"]);
    common::sh(d, &["merge", "-q", "--no-ff", "-m", "merge after", "after"]);
    let o = run(SESSION_START, d, &[]).out;
    assert!(o.contains("Last save: today on beta ("), "{o}");
    assert!(o.contains("; 0 commits since."), "{o}");
    assert!(o.contains(">>> LAST SAVE WAS ON beta:"), "{o}");
}

#[test]
fn hidden_counts_and_a_failed_fetch_do_not_read_as_clean() {
    isolate_git();
    let (home, d) = home_with_proj();
    let remote = tempfile::tempdir().unwrap();
    let r = remote.path();
    // A checkout configured to print `[different]` in place of the counts.
    let hidden = remote_copy(r, "hidden");
    common::sh(&hidden, &["config", "status.aheadBehind", "false"]);
    std::fs::write(hidden.join("f.txt"), "1\n").unwrap();
    commit_all(&hidden, "work");
    // A checkout whose remote cannot be fetched.
    let nofetch = remote_copy(r, "nofetch");
    common::sh(
        &nofetch,
        &["remote", "set-url", "origin", "/nonexistent/epitaxy.git"],
    );

    let ssh = fake_ssh_running(r);
    let mut c = cmd(SESSION_START, &d, &["--host", "beta"]);
    c.env("HOME", home.path()).env(
        "SESSION_SYNC_REPOS",
        format!("{0}/r/hidden:{0}/r/nofetch", home.path().display()),
    );
    let o = with_path(&mut c, ssh.path());
    let section = o.split("\n## BETA\n").nth(1).unwrap_or_default();
    for want in [
        "hidden   ## main...origin/main [ahead 1] tracked=0 untracked=0 unpushed=1\n",
        ">>> STRANDED ON beta: hidden: ahead 1 — ",
        "nofetch  ## main...origin/main tracked=0 untracked=0 unpushed=0\n\
         nofetch  FETCH FAILED (this row is counted against refs fetched earlier)\n",
    ] {
        assert!(section.contains(want), "{want:?} not in:\n{o}");
    }
    assert!(!section.contains("hidden   FETCH FAILED"), "{o}");
}

#[test]
fn a_directory_inside_another_repository_is_missing_not_a_second_row() {
    isolate_git();
    let (home, d) = home_with_proj();
    let remote = tempfile::tempdir().unwrap();
    let r = remote.path();
    // `outer` has a tracked change; `outer/sub` is a plain directory in it, not a repository.
    let outer = remote_copy(r, "outer");
    std::fs::write(outer.join("f.txt"), "changed\n").unwrap();
    std::fs::create_dir(outer.join("sub")).unwrap();

    let ssh = fake_ssh_running(r);
    let mut c = cmd(SESSION_START, &d, &["--host", "beta"]);
    c.env("HOME", home.path()).env(
        "SESSION_SYNC_REPOS",
        format!("{0}/r/outer:{0}/r/outer/sub", home.path().display()),
    );
    let o = with_path(&mut c, ssh.path());
    let section = o.split("\n## BETA\n").nth(1).unwrap_or_default();
    assert_eq!(
        section,
        "outer    ## main...origin/main tracked=1 untracked=0 unpushed=0\n\
         sub      MISSING (no git repository at this path)\n\
         >>> STRANDED ON beta: outer: 1 tracked change — commits or changes there that are not pushed\n",
        "{o}"
    );
}

#[test]
fn a_branch_deleted_upstream_is_not_hidden_by_a_stale_remote_ref() {
    isolate_git();
    let (home, d) = home_with_proj();
    let remote = tempfile::tempdir().unwrap();
    let r = remote.path();
    // Pushed, then deleted in the origin by someone else: this copy still has
    // `refs/remotes/origin/feat`, which a plain fetch keeps.
    let stale = remote_copy(r, "stale");
    common::sh(&stale, &["checkout", "-q", "-b", "feat"]);
    std::fs::write(stale.join("f.txt"), "1\n").unwrap();
    commit_all(&stale, "work");
    common::sh(&stale, &["push", "-q", "-u", "origin", "feat"]);
    common::sh(
        &r.join("origins/stale.git"),
        &["branch", "-q", "-D", "feat"],
    );

    let ssh = fake_ssh_running(r);
    let mut c = cmd(SESSION_START, &d, &["--host", "beta"]);
    c.env("HOME", home.path()).env(
        "SESSION_SYNC_REPOS",
        format!("{}/r/stale", home.path().display()),
    );
    let o = with_path(&mut c, ssh.path());
    let section = o.split("\n## BETA\n").nth(1).unwrap_or_default();
    assert_eq!(
        section,
        "stale    ## feat...origin/feat [gone] tracked=0 untracked=0 unpushed=1\n\
         >>> STRANDED ON beta: stale: 1 commit not on the fetched remote — commits or changes there that are not pushed\n",
        "{o}"
    );
}

#[test]
fn only_the_fetched_remote_counts_as_having_a_commit() {
    isolate_git();
    let (home, d) = home_with_proj();
    let remote = tempfile::tempdir().unwrap();
    let r = remote.path();
    // A copy with a second remote, `backup`, and one commit on `feat` pushed to it.
    let with_backup = |name: &str, push: &[&str]| {
        let c = remote_copy(r, name);
        let bare = r.join(format!("backups/{name}.git"));
        std::fs::create_dir_all(&bare).unwrap();
        common::sh(&bare, &["init", "-q", "--bare", "-b", "main"]);
        common::sh(&c, &["remote", "add", "backup", bare.to_str().unwrap()]);
        common::sh(&c, &["checkout", "-q", "-b", "feat"]);
        std::fs::write(c.join("f.txt"), "1\n").unwrap();
        commit_all(&c, "work");
        common::sh(&c, push);
        (c, bare)
    };
    // Deleted in `backup` by someone else. Only `origin` is fetched and pruned, so
    // `refs/remotes/backup/feat` stays; it must not count as having the commit.
    let (_, bare) = with_backup("stale2", &["push", "-q", "backup", "feat"]);
    common::sh(&bare, &["branch", "-q", "-D", "feat"]);
    // Still in `backup`, which is not fetched: not known to be there, so counted as well.
    with_backup("kept", &["push", "-q", "backup", "feat"]);
    // `backup` is the branch's upstream: it is the remote fetched and counted against.
    let (up, _) = with_backup("upstrm", &["push", "-q", "-u", "backup", "feat"]);
    std::fs::write(up.join("f.txt"), "2\n").unwrap();
    commit_all(&up, "more");
    // The only remote is not `origin` and the branch has no upstream: every remote counts.
    let (other, _) = with_backup("other", &["push", "-q", "backup", "feat"]);
    common::sh(&other, &["remote", "remove", "origin"]);

    let names = ["stale2", "kept", "upstrm", "other"];
    let repos: Vec<String> = names
        .iter()
        .map(|n| format!("{}/r/{n}", home.path().display()))
        .collect();
    let ssh = fake_ssh_running(r);
    let mut c = cmd(SESSION_START, &d, &["--host", "beta"]);
    c.env("HOME", home.path())
        .env("SESSION_SYNC_REPOS", repos.join(":"));
    let o = with_path(&mut c, ssh.path());
    let section = o.split("\n## BETA\n").nth(1).unwrap_or_default();
    let tail = "commits or changes there that are not pushed";
    let want = format!(
        "\
stale2   ## feat tracked=0 untracked=0 unpushed=1
kept     ## feat tracked=0 untracked=0 unpushed=1
upstrm   ## feat...backup/feat [ahead 1] tracked=0 untracked=0 unpushed=1
other    ## feat tracked=0 untracked=0 unpushed=0
>>> STRANDED ON beta: stale2: 1 commit not on the fetched remote — {tail}
>>> STRANDED ON beta: kept: 1 commit not on the fetched remote — {tail}
>>> STRANDED ON beta: upstrm: ahead 1 — {tail}
"
    );
    assert_eq!(section, want, "{o}");
}

#[test]
fn a_qualified_name_with_the_local_first_label_is_another_machine() {
    isolate_git();
    let (home, d) = home_with_proj();
    let ssh = fake_ssh();
    let called = ssh.path().join("called");
    let go = |local: &str, hosts: &str| {
        let _ = std::fs::remove_file(&called);
        let mut c = cmd(SESSION_START, &d, &[]);
        c.env("HOME", home.path())
            .env("SESSION_HOST", local)
            .env("SESSION_HOSTS", hosts)
            .env("SESSION_SYNC_REPOS", ".");
        let o = with_path(&mut c, ssh.path());
        (o, std::fs::read_to_string(&called).unwrap_or_default())
    };
    // This machine is `alpha`: `alpha.example.org` may be anyone's, so it is asked.
    let (o, log) = go("alpha", "alpha.example.org Alpha");
    assert!(o.contains("## ALPHA.EXAMPLE.ORG\nproj "), "{o}");
    assert!(o.contains("## ALPHA\n(this host, not contacted)"), "{o}");
    assert_eq!(log.matches("BatchMode=yes").count(), 1, "{log}");
    assert!(log.contains("\nalpha.example.org\n"), "{log}");

    // Known by its full name, this machine is that name and its short form, in any case;
    // the same first label under another domain is not it.
    let (o, log) = go(
        "alpha.example.org",
        "ALPHA.example.org alpha alpha.example.com",
    );
    assert!(o.contains("\nHost: alpha. Last save: "), "{o}");
    assert!(
        o.contains("## ALPHA.EXAMPLE.ORG\n(this host, not contacted)"),
        "{o}"
    );
    assert_eq!(o.matches("(this host, not contacted)").count(), 1, "{o}");
    assert!(o.contains("## ALPHA.EXAMPLE.COM\nproj "), "{o}");
    assert_eq!(log.matches("BatchMode=yes").count(), 1, "{log}");
}
