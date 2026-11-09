//! `session-start`: one report that replaces the startup skill's reads.

use crate::{NEXT, SD, decisions_section, enter_root, git, git_in, latest_log, number};
use std::fmt::Write;

/// Options for [`run`].
#[derive(Default)]
pub struct Opts {
    /// Also print `git log -5` and `git status` (the agent harness normally injects them).
    pub git: bool,
    /// Hosts to sync-check over ssh, e.g. `box`.
    pub hosts: Vec<String>,
}

/// Repositories whose sync state is reported: `$SESSION_SYNC_REPOS` (colon-separated) or the
/// shared workspace repos.
pub fn sync_repos() -> Vec<String> {
    if let Ok(v) = std::env::var("SESSION_SYNC_REPOS") {
        return v
            .split(':')
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
    }
    let h = std::env::var("HOME").unwrap_or_default();
    ["projects", "projects/tools", "projects/ref"]
        .iter()
        .map(|r| format!("{h}/{r}"))
        .collect()
}

fn first_line(s: Option<String>) -> String {
    s.and_then(|s| s.lines().next().map(String::from))
        .unwrap_or_default()
}

/// Print the startup report. Returns the process exit code.
pub fn run(o: &Opts) -> i32 {
    if let Err(e) = enter_root() {
        eprintln!("session-start: {e}");
        return 2;
    }
    let mut out = String::new();
    let next_text = std::fs::read_to_string(NEXT).ok();
    let n = number();
    let prev = latest_log();
    let last = next_text.as_deref().and_then(crate::last_save);
    let prev_desc = match (&prev, last) {
        (Some((_, (pn, name, date))), _) => {
            format!("{pn} ({name}, {})", date.as_deref().unwrap_or("undated"))
        }
        (None, Some(l)) => format!("{l}"),
        (None, None) => "none found".into(),
    };
    let _ = writeln!(out, "This is Session {n}. Previous session: {prev_desc}.");
    let _ = writeln!(
        out,
        "(`Session:` in the handoff is the last save; this number is that plus one, checked against logs and session branches.)"
    );

    let _ = writeln!(out, "\n## SYNC");
    if git(&["rev-parse", "--abbrev-ref", "@{u}"]).is_some() {
        git(&["fetch", "-q"]);
        let st = first_line(git(&["status", "-sb"]));
        let _ = writeln!(out, "{st}");
        if st.contains("behind") {
            let _ = writeln!(
                out,
                ">>> BEHIND: tell the user and `git pull --ff-only` before trusting the handoff"
            );
        }
    } else {
        let _ = writeln!(out, "(no upstream)");
    }
    let br = git(&["branch", "--show-current"]).unwrap_or_default();
    let def = git(&["symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD"])
        .unwrap_or_else(|| "origin/main".into());
    let def = if git(&["rev-parse", "-q", "--verify", &def]).is_some() {
        def
    } else {
        "origin/master".into()
    };
    if !br.is_empty()
        && br != def.trim_start_matches("origin/")
        && git(&["rev-parse", "-q", "--verify", &def]).is_some()
    {
        let _ = writeln!(out, "\n## NOT ON DEFAULT BRANCH ({br}) vs {def}");
        if let Some(stat) = git(&["diff", "--stat", &def, "--", NEXT]).filter(|s| !s.is_empty()) {
            let _ = writeln!(out, "{stat}\n-- {def} handoff:");
            if let Some(t) = git(&["show", &format!("{def}:{NEXT}")]) {
                let _ = writeln!(out, "{t}");
            }
        } else {
            let _ = writeln!(out, "(handoff identical)");
        }
    }

    let _ = writeln!(out, "\n## HANDOFF");
    match &next_text {
        Some(t) => {
            let _ = writeln!(out, "{}", t.trim_end());
        }
        None => {
            let _ = writeln!(
                out,
                "(missing; newest log: {})",
                prev.as_ref().map_or("none", |(f, _)| f)
            );
        }
    }

    if let Some((file, _)) = &prev {
        let lacks = next_text
            .as_deref()
            .is_none_or(|t| !t.to_lowercase().contains("decisions"));
        if lacks {
            if let Ok(t) = std::fs::read_to_string(format!("{SD}/{file}")) {
                let d = decisions_section(&t, 30);
                if !d.is_empty() {
                    let _ = writeln!(
                        out,
                        "\n## DECISIONS ({file}; the handoff has no decisions block)\n{d}"
                    );
                }
            }
        }
    }

    if o.git {
        let _ = writeln!(out, "\n## GIT");
        if let Some(l) = git(&["log", "--oneline", "-5"]) {
            let _ = writeln!(out, "{l}");
        }
        if let Some(s) = git(&["status", "-s"]) {
            for l in s.lines().take(15) {
                let _ = writeln!(out, "{l}");
            }
        }
    }

    let repos = sync_repos();
    let _ = writeln!(out, "\n## WORKSPACE");
    for r in &repos {
        git_in(r, &["fetch", "-q"]);
        let name = r.rsplit('/').next().unwrap_or(r);
        let _ = writeln!(
            out,
            "{name:<8} {}",
            first_line(git_in(r, &["status", "-sb"]))
        );
    }
    if let Some(r) = repos.iter().find(|r| r.ends_with("/projects")) {
        let hp = git_in(r, &["config", "core.hooksPath"]).unwrap_or_else(|| "UNSET".into());
        let _ = writeln!(
            out,
            "hooksPath={hp}{}",
            if hp == "hooks" {
                ""
            } else {
                "  <<< expected: hooks"
            }
        );
    }
    for h in &o.hosts {
        let _ = writeln!(out, "\n## {}", h.to_uppercase());
        let script: String = repos
            .iter()
            .map(|r| {
                let rel = r.rsplit_once("/projects").map_or(r.as_str(), |(_, t)| t);
                let p = format!("$HOME/projects{rel}");
                format!(r#"git -C {p} fetch -q 2>&1; printf '%-8s %s dirty=%s\n' "$(basename {p})" "$(git -C {p} status -sb | head -1)" "$(git -C {p} status --porcelain | wc -l)";"#)
            })
            .collect();
        match crate::run(
            "timeout",
            &["20", "ssh", "-o", "ConnectTimeout=6", h, &script],
        ) {
            Some(t) => {
                let _ = writeln!(out, "{t}");
            }
            None => {
                let _ = writeln!(out, "(unreachable or ssh failed)");
            }
        }
    }
    print!("{out}");
    0
}
