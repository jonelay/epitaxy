# Changelog

All notable changes to Epitaxy are documented here.
Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

This project uses [Semantic Versioning](https://semver.org/spec/v2.0.0.html). While below
1.0.0, a minor bump (0.x.0) may break a public surface. The public surfaces are the two
subcommands' flags and exit codes, the `SESSION_*` variables, the `Host:` commit trailer and the
files they read under `notes/sessions/`. The report text
is written for an agent to read and may change in any release; the library crate is internal to
`epitaxy`.

## [Unreleased]

## [0.1.1] — 2026-12-07

### Added

- Two agent skills, `skills/session-start` and `skills/session-save`, that run `epitaxy start`
  and `epitaxy save`. README, "Skills".

## [0.1.0] — 2026-12-06

First public release.

### Added

- One `epitaxy` binary with two subcommands, `start` and `save`.
- `epitaxy start`: next session number, sync state and handoff in one report; `--git` adds
  recent history. README, "What it reads".
- `epitaxy save gather` (writes nothing) and `epitaxy save finish` (verifies the written files,
  updates `session-log.md`, commits). Exit codes: README, "Exit codes".
- Addendum branches (`feat/session-NN-addendum[-K]`) in both subcommands.
- Host awareness: the local machine and the last save in the report, and a `Host:` trailer on
  the session commit; `SESSION_HOST` sets the recorded name. [docs/hosts.md](docs/hosts.md).
- Staleness flags `BEHIND`, `LAST SAVE WAS ON`, `STALE HANDOFF`, `OLD HANDOFF` and `STRANDED ON`.
  README, "Hosts and staleness".
- `SESSION_SYNC_REPOS` and the `## WORKSPACE` section; nothing is built in.
  [docs/environment.md](docs/environment.md).
- `SESSION_HOSTS` and `--host NAME`: sync checks of other machines over ssh, with
  `git fetch --prune` on one remote in each listed checkout. [docs/hosts.md](docs/hosts.md).
- Untrusted text (remote rows, `latt` findings, handoff, `backlog.md`, `ent list`) printed so it
  cannot pose as a `>>>` flag. [docs/limits.md](docs/limits.md#untrusted-text).
- Built-in time and byte limits on every external program, with no `timeout` program needed.
  [docs/limits.md](docs/limits.md).
- Lattice scan from `notes/sessions/latt-scan`, with strict reading of `latt` output.
  [docs/lattice.md](docs/lattice.md).
- `epitaxy save gather --prune` with `SESSION_PRUNE_CMD`. [docs/environment.md](docs/environment.md).
- README: a `SessionStart` hook entry for Claude Code, and the handoff from other agents.

[Unreleased]: https://github.com/jonelay/epitaxy/compare/v0.1.1...HEAD
[0.1.1]: https://github.com/jonelay/epitaxy/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/jonelay/epitaxy/releases/tag/v0.1.0
