//! `session-save`: `gather` prints what a handoff needs; `finish` verifies and commits it.

use crate::{NEXT, SD, enter_root, git, number, run};
use std::fmt::Write;

/// Print the handoff inputs: number, current handoff, commits since the last save, issues.
/// Never writes. `prune` adds the prune dry run.
pub fn gather(prune: bool) -> Result<String, (i32, String)> {
    enter_root().map_err(|e| (2, e))?;
    git(&["fetch", "-q"]);
    let has = |f: &str| std::path::Path::new(&format!("{SD}/{f}")).exists();
    let any_log = crate::latest_log().is_some();
    if !has("NEXT-SESSION.md") && !has("session-log.md") && !any_log {
        return Err((
            2,
            format!(
                "STOP: no {SD}/NEXT-SESSION.md, session-log.md or session-NN files — probably the wrong cwd. Confirm with the user."
            ),
        ));
    }
    let mut o = String::new();
    let _ = writeln!(
        o,
        "## NUMBER\nN={}  (greatest of Session:, logs, session branches, plus one)",
        number()
    );
    for f in ["CLAUDE.md", "AGENTS.md"] {
        if std::fs::read_to_string(f).is_ok_and(|t| t.to_lowercase().contains("handoff override")) {
            let _ = writeln!(
                o,
                "## RULES\nproject rules in {f} mention a handoff override: read that section first"
            );
        }
    }
    let _ = writeln!(o, "## FILES");
    for f in ["backlog.md", "design-decisions.md", "session-log.md"] {
        if has(f) {
            let _ = writeln!(o, "has {SD}/{f}");
        }
    }
    if let Ok(t) = std::fs::read_to_string(format!("{SD}/session-log.md")) {
        if let Some(l) = t.lines().find(|l| l.contains("Last context save")) {
            let _ = writeln!(o, "{l}");
        }
    }
    if let Ok(t) = std::fs::read_to_string(NEXT) {
        let _ = writeln!(o, "## NEXT-SESSION.md\n{}", t.trim_end());
    }
    if let Ok(t) = std::fs::read_to_string(format!("{SD}/backlog.md")) {
        let _ = writeln!(o, "## backlog.md\n{}", t.trim_end());
    }
    let _ = writeln!(
        o,
        "## GIT\n{}",
        git(&["log", "--oneline", "-15"]).unwrap_or_default()
    );
    if let Some(base) = git(&["log", "-1", "--format=%H", "--", NEXT]).filter(|b| !b.is_empty()) {
        let range = format!("{base}..HEAD");
        let _ = writeln!(o, "-- since last save ({}):", &base[..7.min(base.len())]);
        let _ = writeln!(
            o,
            "{}",
            git(&["log", "--oneline", &range]).unwrap_or_default()
        );
        let stat = git(&["diff", "--stat", &range]).unwrap_or_default();
        let lines: Vec<&str> = stat.lines().collect();
        let from = lines.len().saturating_sub(25);
        let _ = writeln!(o, "{}", lines[from..].join("\n"));
    }
    let _ = writeln!(
        o,
        "-- status:\n{}",
        git(&["status", "-sb"])
            .unwrap_or_default()
            .lines()
            .take(20)
            .collect::<Vec<_>>()
            .join("\n")
    );
    if run("sh", &["-c", "command -v ent"]).is_some()
        && git(&["rev-parse", "-q", "--verify", "origin/entomologist-data"]).is_some()
    {
        let _ = writeln!(
            o,
            "## ENT issues\n{}",
            run("ent", &["list"])
                .unwrap_or_default()
                .lines()
                .take(40)
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
    if prune {
        let p = format!(
            "{}/.local/bin/session-prune",
            std::env::var("HOME").unwrap_or_default()
        );
        if std::path::Path::new(&p).exists() {
            let t = run("timeout", &["90", &p])
                .unwrap_or_else(|| "(prune dry run failed or timed out)".into());
            let l: Vec<&str> = t.lines().collect();
            let _ = writeln!(
                o,
                "## PRUNE (dry run)\n{}",
                l[l.len().saturating_sub(12)..].join("\n")
            );
        }
    }
    Ok(o)
}

/// Verify the written session files, update `session-log.md`, and commit them.
/// Returns the paths report, or an error with the exit code to use.
pub fn finish(nn: u32, slug: &str, date: Option<&str>) -> Result<String, (i32, String)> {
    enter_root().map_err(|e| (2, e))?;
    let date = match date {
        Some(d) => d.to_string(),
        None => run("date", &["+%F"]).ok_or((2, "cannot read the date".to_string()))?,
    };
    let file = format!("session-{nn:02}-{slug}-{date}.md");
    let fail = |m: String| Err((1, m));
    if !std::path::Path::new(&format!("{SD}/{file}")).exists() {
        return fail(format!("missing {SD}/{file}"));
    }
    let next = std::fs::read_to_string(NEXT).map_err(|e| (1, format!("{NEXT}: {e}")))?;
    if next.lines().nth(1) != Some(&format!("Session: {nn}")) {
        return fail(format!("{NEXT} line 2 must be 'Session: {nn}'"));
    }
    let cur = number();
    if cur > nn + 1 {
        return fail(format!(
            "number moved: another session passed {nn} (next free {})",
            cur - 1
        ));
    }
    let mut o = String::new();
    let len = next.lines().count();
    if len > 60 {
        let _ = writeln!(o, "warn: {NEXT} is {len} lines (target 60)");
    }
    let mut files = vec![format!("{SD}/{file}"), NEXT.to_string()];
    for f in ["backlog.md", "design-decisions.md"] {
        let p = format!("{SD}/{f}");
        if git(&["status", "--porcelain", "--", &p]).is_some_and(|s| !s.is_empty()) {
            files.push(p);
        }
    }
    let logp = format!("{SD}/session-log.md");
    if let Ok(t) = std::fs::read_to_string(&logp) {
        let mut lines: Vec<String> = t.lines().map(String::from).collect();
        let save = format!("**Last context save:** Session {nn} — {date}");
        match lines
            .iter_mut()
            .find(|l| l.starts_with("**Last context save:**"))
        {
            Some(l) => *l = save,
            None => lines.insert(1.min(lines.len()), save),
        }
        if !lines.iter().any(|l| l.starts_with(&format!("| {nn} |"))) {
            lines.push(format!("| {nn} | {slug} | {date} | [{file}]({file}) |"));
        }
        std::fs::write(&logp, lines.join("\n") + "\n").map_err(|e| (2, e.to_string()))?;
        files.push(logp);
    }
    let mut add = vec!["add", "--"];
    add.extend(files.iter().map(String::as_str));
    git(&add).ok_or((2, "git add failed".to_string()))?;
    git(&["commit", "-q", "-m", &format!("session {nn}: {slug}")])
        .ok_or((2, "git commit failed (hook or nothing staged)".to_string()))?;
    let _ = writeln!(
        o,
        "{}\npaths:",
        git(&["log", "-1", "--oneline"]).unwrap_or_default()
    );
    for f in &files {
        let _ = writeln!(o, "  {f}");
    }
    Ok(o)
}
