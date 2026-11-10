# session

Start and save coding-agent sessions from git-tracked notes, in one call each. No dependencies.

```sh
session-start [--git] [--host NAME]...   # prefix + starting context (also --help, --version)
session-save gather [--prune]                       # handoff inputs, writes nothing
session-save finish NN SLUG [DATE] [--body TEXT]... # verify, update session-log, commit (-m = --body)
```

In Claude Code, type `!session-start` in a cleared session: the output lands in the conversation
with no agent turn, then state your task. A skill or slash command can wrap
the same binaries.

## What it reads

`notes/sessions/NEXT-SESSION.md` (line 2 `Session: NN` = the session that last saved it),
`session-NN-<name>-YYYY-MM-DD.md` logs, `session-log.md`, optional `backlog.md` and
`design-decisions.md`, `session-*` branches, and `ent list` when `ent` and `origin/entomologist-data`
exist. The next number is one more than the greatest of those sources; each only raises it.

`SESSION_SYNC_REPOS` (colon-separated paths) overrides the repos whose sync is reported
(default `~/projects`, `~/projects/tools`, `~/projects/ref`).

Exit: 0 ok · 1 refused (missing file, wrong `Session:` line, number taken) · 2 could not run.
