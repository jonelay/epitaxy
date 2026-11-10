//! `session-save gather [--prune]` prints the handoff inputs; `session-save finish NN SLUG [DATE]
//! [--body TEXT]...` verifies the written session files, updates `session-log.md` and commits them.

use session::save::{check_finish_args, finish_with, gather};
use session::{Fail, Repo};

const FINISH: &str = "session-save finish NN SLUG [DATE] [--body TEXT]...";
const USAGE: &str = "usage: session-save [gather [--prune] | finish NN SLUG [DATE] [--body TEXT]...]\n\
  finish --body TEXT (alias -m, repeatable): append TEXT to the commit message after a blank line,\n\
  one line per use (write each as a '- ' bullet); there is no default body.\n\
  On a session-NN-addendum[-K] branch, finish updates the existing NN files and commits\n\
  'session NN addendum: SLUG'.";

/// Split `finish` arguments into positionals and the joined `--body`/`-m` text.
fn split_finish(a: &[String]) -> Result<(Vec<&String>, Option<String>), Fail> {
    let (mut pos, mut body) = (Vec::new(), Vec::<&str>::new());
    let mut it = a.iter();
    while let Some(x) = it.next() {
        if x == "--body" || x == "-m" {
            let Some(t) = it.next() else {
                return Err(Fail::Failed(format!("{x} needs text; usage: {FINISH}")));
            };
            body.push(t);
        } else {
            pos.push(x);
        }
    }
    Ok((pos, (!body.is_empty()).then(|| body.join("\n"))))
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.iter().any(|x| x == "--help" || x == "-h") {
        println!("{USAGE}");
        return;
    }
    if a.iter().any(|x| x == "--version") {
        println!("session {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let r = match a.first().map(String::as_str) {
        Some("gather") | None => {
            let flags = a.get(1..).unwrap_or_default();
            if flags.iter().all(|x| x == "--prune") {
                Repo::discover()
                    .map_err(Fail::from)
                    .and_then(|repo| gather(&repo, !flags.is_empty()))
            } else {
                Err(Fail::Failed(USAGE.into()))
            }
        }
        Some("finish") => split_finish(&a[1..]).and_then(|(pos, body)| {
            match (pos.first().and_then(|n| n.parse().ok()), pos.get(1)) {
                (Some(n), Some(slug)) => {
                    let date = pos.get(2).map(|d| d.as_str());
                    check_finish_args(slug, date).and_then(|()| {
                        finish_with(&Repo::discover()?, n, slug, date, body.as_deref())
                    })
                }
                _ => Err(Fail::Failed(format!("usage: {FINISH}"))),
            }
        }),
        _ => Err(Fail::Failed(USAGE.into())),
    };
    match r {
        Ok(s) => print!("{s}"),
        Err(e) => {
            eprintln!("session-save: {e}");
            std::process::exit(e.code());
        }
    }
}
