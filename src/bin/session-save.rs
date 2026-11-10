//! `session-save gather [--prune]` prints the handoff inputs; `session-save finish NN SLUG [DATE]`
//! verifies the written session files, updates `session-log.md` and commits them.

use session::Fail;
use session::save::{finish, gather};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let r = match a.first().map(String::as_str) {
        Some("gather") | None => gather(a.iter().any(|x| x == "--prune")),
        Some("finish") => match (a.get(1).and_then(|n| n.parse().ok()), a.get(2)) {
            (Some(n), Some(slug)) => finish(n, slug, a.get(3).map(String::as_str)),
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
