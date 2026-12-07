# Epitaxy

Start and save coding-agent sessions from git-tracked notes, in one call each. No dependencies.

A repository keeps its handoff in `notes/sessions/`. `epitaxy start` prints the next session
number, the sync state and the handoff in one report, so an agent begins with its context.
`epitaxy save` gathers what a handoff needs, then checks the written files and commits them.

```sh
epitaxy start [--git] [--host NAME]...              # prefix + starting context (also --help, --version)
epitaxy save gather [--prune]                       # handoff inputs, writes nothing
epitaxy save finish NN SLUG [DATE] [--body TEXT]... # verify, update session-log, commit (-m = --body)
```

```console
$ epitaxy start
This is Session 4. Previous session: 3 (parser, 2026-12-05).
(Highest of handoff, logs and branches, plus one.)
Host: alpha. Last save: today on alpha (28ff2b3); 0 commits since.

## SYNC
(no upstream)

## HANDOFF
# Next Session Handoff
Session: 3

## Next
- Wire the parser into the CLI.
```

## Quick start

In a git repository, with `git` and the `epitaxy` binary on PATH:

```sh
mkdir -p notes/sessions
printf '# Next Session Handoff\nSession: 0\n' > notes/sessions/NEXT-SESSION.md
git add notes && git commit -m 'Add handoff'
epitaxy start        # without notes/sessions/NEXT-SESSION.md it exits 2
```

To end a session, run `epitaxy save gather`, write `notes/sessions/session-NN-<slug>-YYYY-MM-DD.md`
and update `NEXT-SESSION.md` (`Session: NN` on line 2), then `epitaxy save finish NN <slug>`.

In Claude Code, type `!epitaxy start` in a cleared session: the output lands in the conversation
with no agent turn, then state your task.

## Install

```sh
cargo install --locked --git https://github.com/jonelay/epitaxy
```

Needs:

- Rust 1.85 or later, `git`, a POSIX `sh` and `kill` on PATH.
- `ssh`, for host checks.
- `latt`, for the [Lattice](https://github.com/jonelay/lattice#install) scan.

Each GitHub release also attaches Linux binaries for x86_64 and aarch64 (glibc 2.28 or
later) with a `SHA256SUMS` file: `sha256sum -c --ignore-missing SHA256SUMS`, then
`chmod +x` and drop the architecture suffix.

## What it reads

- `notes/sessions/NEXT-SESSION.md`: line 2, `Session: NN`, is the session that last saved it.
- `session-NN-<name>-YYYY-MM-DD.md` logs.
- Branches whose name contains `session-NN`.

The next number is one more than the greatest of three sources: the handoff's `Session:`, the
highest-numbered log, and the highest such branch, local or remote, other than the current one.
Each only raises it. A branch whose last path part is `session-NN-addendum` or
`session-NN-addendum-K` is an addendum branch: when NN equals the handoff's `Session:`, both
commands treat the work as an addendum to session NN, and `finish` updates that log and handoff
in place.

`session-log.md`, `backlog.md` and `design-decisions.md` are optional and never change the
number. `epitaxy save gather` says which exist and prints `backlog.md`. `epitaxy save finish`
updates `session-log.md` and commits the other two when they have changed.

`epitaxy save gather` alone also prints a `## ENT issues` digest of `ent list`, when `ent` is on
PATH and the branch `origin/entomologist-data` exists. Without both, the section is
omitted. `epitaxy start` never calls it.

Conditional sections (`## WORKTREES`, `## RULES`), the handoff size cap and `## Index` ids are in
[docs/report.md](docs/report.md).

## Exit codes

| Code | Meaning |
|---|---|
| 0 | ok |
| 1 | refused, from `epitaxy save finish` only: missing or non-UTF-8 log file, wrong `Session:` line, number taken, a bad slug or date |
| 2 | could not run: no repository, no session files, a git failure, unknown or non-UTF-8 arguments |

## Hooks

A `SessionStart` hook can run the command for you. In Claude Code, add this entry to
`.claude/settings.json`:

```json
{
  "hooks": {
    "SessionStart": [
      {
        "matcher": "startup|clear|compact",
        "hooks": [{ "type": "command", "command": "epitaxy start" }]
      }
    ]
  }
}
```

Before you add it:

- **Failure.** When `epitaxy start` fails it exits 2 and prints only to stderr, so no report
  is printed to stdout. A repository with no session files is such a failure, so configure the
  hook only in projects that have session files.
- **Cost.** The agent waits for the hook on every matching start. That covers:
  - a `git fetch` when the branch has an upstream (20 s limit);
  - the [Lattice scans](docs/lattice.md);
  - the repository and host checks that `SESSION_SYNC_REPOS` and `SESSION_HOSTS` turn on
    ([Hosts and staleness](docs/hosts.md), [Environment](docs/environment.md)).

  Each has its own limit, and the limits add up. Leave `SESSION_HOSTS` unset or empty for the
  hook (`"command": "SESSION_HOSTS= epitaxy start"`) and pass `--host` by hand when you want
  the check.
- **Duplicates.** With the hook in place, a skill or a typed `!epitaxy start` prints the report a
  second time.

## Using with other agents

The handoff is a plain markdown file, so an agent with no hook can still read it. For agents that
read `AGENTS.md` (see [agents.md](https://agents.md/)), one line there is enough:

```markdown
Run `epitaxy start`, or read `notes/sessions/NEXT-SESSION.md`.
```

[Aider](https://aider.chat/docs/usage/conventions.html) can load the handoff read-only with
`aider --read notes/sessions/NEXT-SESSION.md`, or with `read: notes/sessions/NEXT-SESSION.md` in
`.aider.conf.yml`. Reading the file gives the raw handoff only: no session number, sync state or
staleness flags.

## Hosts and staleness

The report's third line names the machine it runs on and the last save: its age, the host it
was made on and the non-merge commits since. `epitaxy save finish` records the host as a `Host:`
trailer on the session commit, which is where the next start reads it.

The trailer is part of the commit message, so **the machine's host name is published wherever
the repository is pushed**. `finish` always writes it; to keep the real name out of a public
history, set `SESSION_HOST` to the name you want recorded.

A line starting `>>>` is a flag to act on:

| Flag | When |
|---|---|
| `>>> BEHIND` | the branch is behind its upstream |
| `>>> LAST SAVE WAS ON <host>` | the last save's `Host:` trailer names another machine |
| `>>> STALE HANDOFF` | 10 or more non-merge commits landed after the last save |
| `>>> OLD HANDOFF` | the last save is 30 or more days old |
| `>>> STRANDED ON <host>` | a repository on a checked host has commits ahead of its upstream, commits not on the fetched remote (no upstream, or the upstream is gone), or changed tracked files |

`SESSION_HOSTS` lists other machines that keep a copy of the same repositories, and `--host NAME`
adds one for a single run. Each is asked over ssh about the repositories in
`SESSION_SYNC_REPOS`. [docs/hosts.md](docs/hosts.md) has how the last save is found, how host names
are matched, what the check changes in the other checkout, the row format and the limits.

## Lattice scan

A repository that keeps a [Lattice](https://github.com/jonelay/lattice) register can have it
checked at both ends of a session. List one `latt validate` argument line per scan in
`notes/sessions/latt-scan`:

```
--profile profiles/openspec.yaml --adapter ./adapters/openspec --target .
```

`epitaxy start` and `epitaxy save gather` then print a `## LATTICE` section: per scan, the exit
code, the findings counted by severity and the first five errors.

An `--adapter` path is a program the scan runs, so starting a session in a repository runs what
its `latt-scan` names. Read that file before the first start in a repository you do not trust.
The rest is in [docs/lattice.md](docs/lattice.md).

## Environment

Four optional variables (`SESSION_SYNC_REPOS`, `SESSION_HOSTS`, `SESSION_HOST`,
`SESSION_PRUNE_CMD`) set the repositories, hosts and prune program; none is built in. See
[docs/environment.md](docs/environment.md).

## Time limits and untrusted text

Every time limit is enforced by `epitaxy` ([limits](docs/limits.md#time-limits)). Text the tool
did not write (remote rows, `latt` findings, handoff, `backlog.md`, `ent` lines) is printed so it
cannot read as a `>>>` flag ([details](docs/limits.md#untrusted-text)).

## Skills

Two Claude Code skills drive the commands:

- [`skills/session-start/`](skills/session-start/SKILL.md) runs `epitaxy start`, acts on its
  flags and gives a short briefing.
- [`skills/session-save/`](skills/session-save/SKILL.md) runs `epitaxy save gather`, has the
  agent write the session log and handoff, then runs `epitaxy save finish`.

Copy either directory into your agent's skills directory (for Claude Code, `~/.claude/skills/`).
`epitaxy` works without them.

## The name

In crystal growth, epitaxy is a layer that takes its order from the layer beneath it. Here each
session takes its starting context from the handoff the last one left.

## License

Licensed under either of the [Apache License, Version 2.0](LICENSE-APACHE) or the
[MIT license](LICENSE-MIT), at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.
