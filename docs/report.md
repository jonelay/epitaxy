# Report sections

Parts of the report that appear only under some conditions.

## `## WORKTREES`

Printed by `epitaxy start` when the repository has two or more live worktrees (`git worktree
list`; prunable and bare entries do not count). Each named worktree gets one row:

`* branch  +A/-B  clean|N dirty  age  handoff N [STALE]  path`

- `*` marks the worktree the command ran in. `+A/-B` is commits ahead of and behind the default
  branch. `age` is the last commit's age. `handoff N` is that worktree's own `Session:`, and
  `STALE` means it is more than 3 sessions behind the newest handoff among the rows.
- At most 10 rows print; the rest are counted as `(+N more named worktrees)`.
- A worktree whose path contains `/.claude/worktrees/` (Claude Code's isolation copies) is not a
  row. They are counted on one line: `N agent worktrees (M merged, K not)`, with M the ones whose
  branch is merged into the default branch.
- A last line counts prunable entries (`git worktree prune`).

## `## RULES`

Printed by `epitaxy save gather` when `CLAUDE.md` or `AGENTS.md` in the repository root contains
the text `handoff override` (any case). One line per file names it: a project that changes the
handoff rules says so in that section, and it outranks the defaults. The files are not otherwise
parsed.

## The handoff and its size cap

`epitaxy start` prints `NEXT-SESSION.md` under `## HANDOFF` cut to 100 lines and 12,000 bytes,
whichever is reached first. A cut ends with `(+N more lines cut; full text:
notes/sessions/NEXT-SESSION.md)`. The file on disk is never changed.

### `## Index` ids

A handoff may end with a table under a `## Index` heading, one row per issue: the key in the first
cell and the issue id (8 to 40 hex digits) in the second. When the table has at least one row,
`epitaxy start` rewrites the handoff for reading:

- A backticked id that matches one row (the id may be abbreviated) becomes that row's key.
- Any other backticked id, a hex run of 8 to 40 characters with both a digit and a letter, is
  removed along with the punctuation around it.
- The index table is not printed.

With no index rows nothing is rewritten. When anything is, a line follows the handoff:
`(N ids named from the index, M hidden, index of K not shown; full text: notes/sessions/NEXT-SESSION.md)`.

## Invalid UTF-8

The handoff, `session-log.md` and `backlog.md` are read lossily: a byte that is not valid UTF-8
prints as U+FFFD, so a file that exists never looks missing. Only `epitaxy save finish` refuses
a `session-log.md` that is not valid UTF-8 (exit 1, nothing changed).
