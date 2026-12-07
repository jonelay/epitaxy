//! `epitaxy start` outside a session repository.

mod common;

#[test]
fn start_stops_without_session_files() {
    common::isolate_git();
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    common::init_repo(d);
    let e =
        epitaxy::start::run(&epitaxy::Repo::at(d), &epitaxy::start::Opts::default()).unwrap_err();
    assert_eq!(e.code(), 2);
    assert!(e.to_string().contains("STOP"), "{e}");
}
