---
name: session-save
description: Save a session for resuming later. Gathers the inputs with `epitaxy save gather`, then writes the session log and `NEXT-SESSION.md` and commits them with `epitaxy save finish`. Use at the end of a session, or when asked to write a handoff.
argument-hint: "[session name]"
---

# Session save

Two turns: gather, then write and commit. `epitaxy` computes everything derivable; you write
only what needs judgment. Not installed:
`cargo install --locked --git https://github.com/jonelay/epitaxy`.

If nothing substantive has happened yet (no edits, no commits), the user probably meant
`/session-start`; run that instead.

**Project rules win.** A project's CLAUDE.md or AGENTS.md may change the handoff's path, line
budget, numbering, branch or pre-commit checks. `gather` prints a `## RULES` section when
either file contains the text "handoff override"; read that section before writing. If it
names a branch, create it first. Run its checks in the same Bash call as the writes, before
`finish`.

## Turn 1: gather

Run `epitaxy save gather`. It writes nothing. It prints:

- the session number `N`: the highest of the handoff's `Session:` line, the logs and the
  `session-NN` branches, plus one. Exit 2 with `STOP` means the directory has no session
  files; confirm the repository with the user;
- the current `NEXT-SESSION.md` and `backlog.md`, and which optional files exist;
- commits and a diffstat since the last save, and the working-tree status.

On a `session-NN-addendum` branch where NN equals the handoff's `Session:`, `## NUMBER` reads
"Addendum to session NN". Keep NN and edit that session's log and handoff in place.

## Turn 2: write and commit, in one Bash call

Write the files with heredocs, then end with `epitaxy save finish`.

1. `notes/sessions/session-NN-<slug>-YYYY-MM-DD.md`, the slug 2 to 4 lowercase words joined
   by hyphens. Header `# Session NN: <name>`, then `**Date:**` and `**Previous:**`. Sections,
   scaled to the session and omitted when empty:
   - What Happened: grouped by unit of work, tied to commits, with the how.
   - Design Decisions: each with its reason.
   - Surprises and Workarounds: the mechanism, not the symptom.
   - Commits and Key Files: copy them from the gather output; do not re-run git.
2. `notes/sessions/NEXT-SESSION.md`, 60 lines or fewer (`finish` warns past 60). Line 1 is
   `# Next Session Handoff`; line 2 is `Session: NN`. Then `##` sections:
   - What Happened: 2 to 3 sentences.
   - Current State.
   - Recent decisions: at most 3 lines, the ones that change what to do next. When the
     handoff contains the word "decisions", `epitaxy start` does not also print the log's
     Design Decisions.
   - What's Next: at most 6 one-liners.
   - Open Items: flag an item that has been open for 5 or more sessions.
   - Reference: at most 4 lines.

   Leave out anything `epitaxy` derives: commit hashes, ahead and behind counts, file counts.
   Move deferrals that have aged out to `backlog.md` if the project has one, without
   duplicating them.
3. If a CLAUDE.md holds dated state from this session, move it into the handoff.
4. `epitaxy save finish NN <slug> [DATE] [--body TEXT]...`. Each `--body` (or `-m`) adds one
   line to the commit message; write it as a `- ` bullet. `finish` refuses unless the log
   exists and line 2 of `NEXT-SESSION.md` is `Session: NN`; it also refuses when another
   session has passed NN or when paths outside the session files are already staged. It
   updates `session-log.md` if there is one, stages the session files, `backlog.md` and
   `design-decisions.md` when they changed, commits `session NN: <slug>` with a `Host:` trailer, and prints
   the paths.

Report the paths `finish` printed. If N differs from the number `epitaxy start` gave, say so.
Do not push unless the user asks.
