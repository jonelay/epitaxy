//! `session-start [--git] [--host NAME]...` — print the session prefix and starting context.
//! Meant for Claude Code's `!session-start`: output lands in the conversation with no agent turn.

use session::start::{Opts, run};
use session::{Fail, Repo};

const USAGE: &str = "usage: session-start [--git] [--host NAME]...";

fn main() {
    let mut o = Opts::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--git" => o.git = true,
            "--help" | "-h" => return println!("{USAGE}"),
            "--version" => return println!("session {}", env!("CARGO_PKG_VERSION")),
            "--host" => match args.next() {
                Some(h) if session::start::valid_host(&h) => o.hosts.push(h),
                _ => return usage(),
            },
            _ => return usage(),
        }
    }
    let r = Repo::discover()
        .map_err(Fail::from)
        .and_then(|repo| run(&repo, &o));
    match r {
        Ok(s) => print!("{s}"),
        Err(e) => {
            eprintln!("session-start: {e}");
            std::process::exit(e.code());
        }
    }
}

fn usage() {
    eprintln!("{USAGE}");
    std::process::exit(2);
}
