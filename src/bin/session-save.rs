//! `session-save gather [--prune]` prints the handoff inputs; `session-save finish NN SLUG [DATE]`
//! verifies the written session files, updates `session-log.md` and commits them.

use session::save::{check_finish_args, finish, gather};
use session::{Fail, Repo};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let repo = || Repo::discover().map_err(Fail::Failed);
    let r = match a.first().map(String::as_str) {
        Some("gather") | None => gather_cmd(&a),
        Some("finish") => match (a.get(1).and_then(|n| n.parse().ok()), a.get(2)) {
            (Some(n), Some(slug)) => {
                let date = a.get(3).map(String::as_str);
                check_finish_args(slug, date).and_then(|()| finish(&repo()?, n, slug, date))
            }
            _ => Err(Fail::Failed(
                "usage: session-save finish NN SLUG [DATE]".into(),
            )),
        },
        _ => Err(Fail::Failed(
            "usage: session-save [gather [--prune] | finish NN SLUG [DATE]]".into(),
        )),
    };
    match r {
        Ok(s) => print!("{s}"),
        Err(e) => {
            eprintln!("session-save: {e}");
            std::process::exit(e.code());
        }
    }
}

fn gather_cmd(a: &[String]) -> Result<String, Fail> {
    gather(
        &Repo::discover().map_err(Fail::Failed)?,
        a.iter().any(|x| x == "--prune"),
    )
}
