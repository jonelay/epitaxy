//! `epitaxy start [--git] [--host NAME]...` prints the session prefix and starting context
//! (meant for Claude Code's `!epitaxy start`: the output lands in the conversation with no agent
//! turn). `epitaxy save gather [--prune]` prints the handoff inputs; `epitaxy save finish NN SLUG
//! [DATE] [--body TEXT]...` verifies the written session files, updates `session-log.md` and
//! commits them.

use epitaxy::save::{check_finish_args, finish_with, gather};
use epitaxy::start::{Opts, run, valid_host};
use epitaxy::{Fail, Repo};

const TOP: &str = "usage: epitaxy start [--git] [--host NAME]...\n\
\x20      epitaxy save (gather [--prune] | finish NN SLUG [DATE] [--body TEXT]...)\n\
\x20      epitaxy --help | --version\n\
  start prints the session prefix and starting context; save gather prints the handoff inputs;\n\
  save finish verifies the written session files and commits them. `epitaxy start --help` and\n\
  `epitaxy save --help` describe each command.";

const START: &str = "usage: epitaxy start [--git] [--host NAME]...\n\
  --host NAME (repeatable): sync-check NAME over ssh, with the hosts $SESSION_HOSTS lists;\n\
  the machine this runs on is never contacted.\n\
  $SESSION_SYNC_REPOS (colon-separated paths, `.` for this repository): the repositories the\n\
  WORKSPACE section and the host checks report; unset or empty, none.";

const FINISH: &str = "epitaxy save finish NN SLUG [DATE] [--body TEXT]...";
const SAVE: &str = "usage: epitaxy save (gather [--prune] | finish NN SLUG [DATE] [--body TEXT]...)\n\
  gather --prune: also run the program $SESSION_PRUNE_CMD names (no arguments, in the repository\n\
  root, 90 s limit) and print the last lines of its report.\n\
  finish --body TEXT (alias -m, repeatable): append TEXT to the commit message after a blank line,\n\
  one line per use (write each as a '- ' bullet); there is no default body.\n\
  On a session-NN-addendum[-K] branch, finish updates the existing NN files and commits\n\
  'session NN addendum: SLUG'.";

/// Print `usage` to stderr and exit 2.
fn usage(usage: &str) -> ! {
    eprintln!("{usage}");
    std::process::exit(2);
}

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

/// `epitaxy start`: the arguments after the subcommand.
fn start(args: &[String]) -> Result<String, Fail> {
    let mut o = Opts::default();
    let mut args = args.iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--git" => o.git = true,
            "--help" | "-h" => return Ok(format!("{START}\n")),
            "--version" => return Ok(version()),
            "--host" => match args.next() {
                Some(h) if valid_host(h) => o.hosts.push(h.clone()),
                _ => usage(START),
            },
            _ => usage(START),
        }
    }
    run(&Repo::discover()?, &o)
}

/// `epitaxy save`: the arguments after the subcommand.
fn save(a: &[String]) -> Result<String, Fail> {
    if a.iter().any(|x| x == "--help" || x == "-h") {
        return Ok(format!("{SAVE}\n"));
    }
    if a.iter().any(|x| x == "--version") {
        return Ok(version());
    }
    match a.first().map(String::as_str) {
        Some("gather") => {
            let flags = &a[1..];
            if flags.iter().all(|x| x == "--prune") {
                gather(&Repo::discover()?, !flags.is_empty())
            } else {
                Err(Fail::Failed(SAVE.into()))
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
        _ => Err(Fail::Failed(SAVE.into())),
    }
}

fn version() -> String {
    format!("epitaxy {}\n", env!("CARGO_PKG_VERSION"))
}

fn main() {
    // An argument that is not UTF-8 is a usage error (exit 2), not a panic; it is not read
    // lossily, since a `--body` would then commit U+FFFD.
    let Ok(a) = std::env::args_os()
        .skip(1)
        .map(std::ffi::OsString::into_string)
        .collect::<Result<Vec<String>, _>>()
    else {
        eprintln!("epitaxy: argument is not valid UTF-8\n{TOP}");
        std::process::exit(2);
    };
    let (name, r) = match a.first().map(String::as_str) {
        Some("--help" | "-h") => return println!("{TOP}"),
        Some("--version") => return print!("{}", version()),
        Some("start") => ("start", start(&a[1..])),
        Some("save") => ("save", save(&a[1..])),
        _ => usage(TOP),
    };
    match r {
        Ok(s) => print!("{s}"),
        Err(e) => {
            eprintln!("epitaxy {name}: {e}");
            std::process::exit(e.code());
        }
    }
}
