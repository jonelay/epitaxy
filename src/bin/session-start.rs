//! `session-start [--git] [--host NAME]...` — print the session prefix and starting context.
//! Meant for Claude Code's `!session-start`: output lands in the conversation with no agent turn.

use session::start::{Opts, run};

fn main() {
    let mut o = Opts::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--git" => o.git = true,
            "--host" => match args.next() {
                Some(h) => o.hosts.push(h),
                None => return usage(),
            },
            _ => return usage(),
        }
    }
    std::process::exit(run(&o));
}

fn usage() {
    eprintln!("usage: session-start [--git] [--host NAME]...");
    std::process::exit(2);
}
