//! The `## WORKTREES` section: a worktree is a lane, and git already knows about it.
//!
//! Printed only when the repository has more than one live worktree. Named worktrees get one line
//! each; Claude's `.claude/worktrees/agent-*` isolation copies collapse into a count so a repo
//! with seventeen of them costs one line.

/// One entry of `git worktree list --porcelain`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wt {
    /// Absolute path of the work tree.
    pub path: String,
    /// Checked-out branch, `None` when detached.
    pub branch: Option<String>,
    /// Git reports the work tree as prunable (its directory is gone).
    pub prunable: bool,
    /// A bare repository entry, which has no work tree.
    pub bare: bool,
}

/// Parse `git worktree list --porcelain`.
///
/// # Examples
///
/// ```
/// use epitaxy::worktrees::parse;
/// let wts = parse("worktree /r\nbranch refs/heads/main\n\nworktree /r/w\nprunable gone\n");
/// assert_eq!(wts.len(), 2);
/// assert_eq!(wts[0].branch.as_deref(), Some("main"));
/// assert!(wts[1].branch.is_none() && wts[1].prunable);
/// ```
pub fn parse(porcelain: &str) -> Vec<Wt> {
    let mut out = Vec::new();
    let mut cur: Option<Wt> = None;
    for line in porcelain.lines().chain(std::iter::once("")) {
        if let Some(p) = line.strip_prefix("worktree ") {
            cur = Some(Wt {
                path: p.to_string(),
                branch: None,
                prunable: false,
                bare: false,
            });
        } else if let Some(w) = cur.as_mut() {
            if let Some(b) = line.strip_prefix("branch ") {
                w.branch = Some(b.strip_prefix("refs/heads/").unwrap_or(b).to_string());
            } else if line.starts_with("prunable") {
                w.prunable = true;
            } else if line == "bare" {
                w.bare = true;
            } else if line.is_empty() {
                out.extend(cur.take());
            }
        }
    }
    out
}

/// A Claude Code isolation worktree, not a lane someone named.
///
/// # Examples
///
/// ```
/// use epitaxy::worktrees::is_agent;
/// assert!(is_agent("/r/.claude/worktrees/agent-1"));
/// assert!(!is_agent("/r/lane"));
/// ```
pub fn is_agent(path: &str) -> bool {
    path.contains("/.claude/worktrees/")
}

/// What was learned about one named worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Absolute path of the work tree.
    pub path: String,
    /// Branch name, or `(detached)`.
    pub branch: String,
    /// This is the work tree the command ran in.
    pub current: bool,
    /// Commits ahead of / behind the default branch, when known.
    pub ahead_behind: Option<(u32, u32)>,
    /// Uncommitted entries, when known.
    pub dirty: Option<usize>,
    /// Age of the last commit, e.g. `3 days ago`.
    pub age: String,
    /// `Session:` of this worktree's own handoff.
    pub last_save: Option<u32>,
}

/// Agent worktrees, summarised.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Agents {
    /// How many agent worktrees exist.
    pub total: usize,
    /// How many of them have a branch already merged into the default branch.
    pub merged: usize,
}

/// A handoff more than this many sessions behind the newest is called stale.
pub const STALE_AFTER: u32 = 3;
/// Named worktrees listed before `+N more`.
pub const MAX_ROWS: usize = 10;

fn tilde(path: &str, home: &str) -> String {
    match path.strip_prefix(home) {
        Some(rest) if !home.is_empty() && rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_string(),
    }
}

/// The section body, or `None` when there is only one live worktree.
pub fn section(rows: &[Row], agents: &Agents, prunable: usize, home: &str) -> Option<String> {
    if rows.len() + agents.total < 2 {
        return None;
    }
    let newest = rows.iter().filter_map(|r| r.last_save).max();
    let mut out = String::new();
    for r in rows.iter().take(MAX_ROWS) {
        let mut cols = vec![
            format!("{} {}", if r.current { "*" } else { " " }, r.branch),
            r.ahead_behind
                .map_or("?".into(), |(a, b)| format!("+{a}/-{b}")),
            match r.dirty {
                Some(0) => "clean".into(),
                Some(n) => format!("{n} dirty"),
                None => "?".into(),
            },
            r.age.clone(),
        ];
        if let Some(s) = r.last_save {
            let stale = newest.is_some_and(|n| n > s + STALE_AFTER);
            cols.push(format!("handoff {s}{}", if stale { " STALE" } else { "" }));
        }
        cols.push(tilde(&r.path, home));
        out.push_str(&cols.join("  "));
        out.push('\n');
    }
    if rows.len() > MAX_ROWS {
        out.push_str(&format!(
            "(+{} more named worktrees)\n",
            rows.len() - MAX_ROWS
        ));
    }
    if agents.total > 0 {
        out.push_str(&format!(
            "{} agent worktrees ({} merged, {} not); `git worktree remove` drops a merged one\n",
            agents.total,
            agents.merged,
            agents.total - agents.merged
        ));
    }
    if prunable > 0 {
        out.push_str(&format!(
            "{prunable} prunable entries (`git worktree prune`)\n"
        ));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PORCELAIN: &str = "worktree /h/repos/p\nHEAD abc\nbranch refs/heads/main\n\nworktree /h/repos/p-wt\nHEAD def\nbranch refs/heads/feat/x\n\nworktree /tmp/gone\nHEAD 000\ndetached\nprunable gitdir file points to non-existent location\n\nworktree /h/repos/p/.claude/worktrees/agent-1\nHEAD 111\nbranch refs/heads/worktree-agent-1\n";

    fn row(b: &str, save: Option<u32>) -> Row {
        Row {
            path: format!("/h/repos/{b}"),
            branch: b.into(),
            current: b == "main",
            ahead_behind: Some((2, 0)),
            dirty: Some(0),
            age: "1 day ago".into(),
            last_save: save,
        }
    }

    #[test]
    fn parses_branches_prunable_and_detached() {
        let w = parse(PORCELAIN);
        assert_eq!(w.len(), 4);
        assert_eq!(w[1].branch.as_deref(), Some("feat/x"));
        assert!(w[2].prunable && w[2].branch.is_none());
        assert!(is_agent(&w[3].path) && !is_agent(&w[0].path));
    }

    #[test]
    fn single_worktree_prints_nothing() {
        assert!(section(&[row("main", Some(5))], &Agents::default(), 0, "/h").is_none());
    }

    #[test]
    fn stale_handoff_is_flagged_and_path_shortened() {
        let s = section(
            &[row("main", Some(10)), row("feat/x", Some(5))],
            &Agents::default(),
            0,
            "/h",
        )
        .unwrap();
        assert!(
            s.contains("handoff 5 STALE") && !s.contains("handoff 10 STALE"),
            "{s}"
        );
        assert!(s.contains("~/repos/feat/x"));
    }

    #[test]
    fn agents_collapse_to_one_line() {
        let a = Agents {
            total: 17,
            merged: 14,
        };
        let s = section(&[row("main", None)], &a, 2, "/h").unwrap();
        assert_eq!(s.lines().count(), 3, "{s}");
        assert!(s.contains("17 agent worktrees (14 merged, 3 not)"));
        assert!(s.contains("2 prunable"));
    }

    #[test]
    fn rows_are_capped() {
        let rows: Vec<Row> = (0..13).map(|i| row(&format!("b{i}"), None)).collect();
        let s = section(&rows, &Agents::default(), 0, "/h").unwrap();
        assert_eq!(s.lines().count(), MAX_ROWS + 1);
        assert!(s.contains("+3 more"));
    }
}
