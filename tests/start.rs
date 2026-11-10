//! `session-start` outside a session repository.

mod common;

#[test]
fn start_stops_without_session_files() {
    common::isolate_git();
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    common::init_repo(d);
    let e =
        session::start::run(&session::Repo::at(d), &session::start::Opts::default()).unwrap_err();
    assert_eq!(e.code(), 2);
    assert!(e.to_string().contains("STOP"), "{e}");
}
