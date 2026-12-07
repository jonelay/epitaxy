---
name: session-start
description: Start a coding session from the repository's handoff. Runs `epitaxy start`, acts on the `>>>` flags it prints, and gives a short briefing. Use at the start of a session in a repository that keeps `notes/sessions/NEXT-SESSION.md`.
argument-hint: "[--host NAME] [--git]"
---

# Session start

Run one command before reading anything else: `epitaxy start`. Add `--host NAME` to
sync-check another machine over ssh, and `--git` only if recent history is not already in
context. The output is already visible to the user: do not echo the report back.

If the command fails, show the error and stop.

- `command not found`: install with `cargo install --locked --git https://github.com/jonelay/epitaxy`.
- `STOP: ... probably the wrong cwd` (exit 2): the directory has no session files. Ask the
  user which repository.

The report opens with "This is Session N. Previous session: ...". N is the highest of the
handoff's `Session:` line, the session logs and the `session-NN` branches, plus one; the
`Session:` line is the last save, not the next session. Sections follow: `## SYNC`, `##
HANDOFF`, and, when they apply, `## WORKTREES`, `## LATTICE`, `## WORKSPACE`.

## Act on flags

A line that starts with `>>>` is a flag. The README's flag table lists the triggers.

- `>>> BEHIND`: tell the user and run `git pull --ff-only` first; the handoff may be stale.
- `>>> LAST SAVE WAS ON`, `>>> STALE HANDOFF`, `>>> OLD HANDOFF`, `>>> STRANDED ON`: say so in
  the briefing, and check the handoff's claims against the tree before acting on them.
- `## LATTICE` with errors or "could not run": a briefing item. Do not fix it unasked.
- `## NOT ON DEFAULT BRANCH`: the report shows the handoff diff against the default branch.
  Brief the one that matches the work the user names; ask if none. A higher session number
  alone does not choose.
- A repository or workspace shown ahead, behind or dirty: flag it; do not fix it silently.

## Project rules win

A project's CLAUDE.md or AGENTS.md may change the handoff's location, numbering, branches or
hooks. Its rules outrank this skill. Read an extra file only if the handoff calls it critical.
If a `SessionStart` hook already printed the report, do not run `epitaxy start` again.

## Briefing

Keep it short:

- the headline state;
- the top two or three next items;
- items the handoff marks as stale;
- one question.

Do not restate the handoff; point to `notes/sessions/NEXT-SESSION.md`.
