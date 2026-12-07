# Hosts and staleness

How `epitaxy start` reports the last save and checks other machines. The summary and the flag
table are in the [README](../README.md#hosts-and-staleness).

## The host line

The report's third line and the `Host:` trailer are described in the
[README](../README.md#hosts-and-staleness). The name is `hostname` cut to its first label (an IPv4 address is kept
whole); `SESSION_HOST` overrides it. The trailer holds that short name, so two machines whose
names differ only after the first dot record the same one.

### What counts as the last save

- The commit that last changed the handoff, or
- a later commit under `notes/sessions/` that carries the trailer (a rerun of `finish` that
  changed only the session log).

Later means a descendant of that commit: an older save merged in from a side branch is not taken.

## Naming other hosts

`SESSION_HOSTS` (names separated by colons, commas or blanks) lists the other machines that keep
a copy of the same repositories. `--host NAME` adds one for a single run.

- A name may hold only `A-Z a-z 0-9 . _ -` and may not start with `-`. `user@box` is refused:
  `--host user@box` prints the usage text and exits 2, and the same entry in `SESSION_HOSTS` gets
  the line `(invalid host name, not contacted)`. Names go to `ssh` as written, so put a user or
  port in an `~/.ssh/config` alias and list the alias.
- Names are compared in full, ignoring case, so `box.example` and `box.test` are two hosts.
- The local machine is recognised, and not contacted, when the entry is its short name (`alpha`)
  or its whole name as `hostname` or `SESSION_HOST` gives it (`alpha.example.org`).
- Any other dotted name is taken for another machine, even one with the same first label, and an
  IPv4 address always is. The cost is at most one ssh call to this machine, where skipping would
  leave another one unchecked.

## The check

Each other host is asked over ssh (no password prompt) about the repositories
`SESSION_SYNC_REPOS` lists ([Environment](environment.md)). It needs `git` and a POSIX shell.
With none listed, no host is contacted and each host's section says so.

Per repository, the host runs `git fetch --prune <remote>` for one remote: the current branch's
(`branch.<name>.remote`), or else `origin`. It prints one row.

The check therefore changes that checkout in one way. It updates that remote's remote-tracking
refs and removes those whose branch was deleted there (a stale one would count the branch's
commits as pushed). Branches, the index and the work tree are not touched.

```
## BETA
proj     ## main...origin/main [ahead 2] tracked=1 untracked=4 unpushed=2
notes    ## feat tracked=0 untracked=0 unpushed=3
tools    MISSING (no git repository at this path)
>>> STRANDED ON beta: proj: ahead 2, 1 tracked change — commits or changes there that are not pushed
>>> STRANDED ON beta: notes: 3 commits not on the fetched remote — commits or changes there that are not pushed
```

### Reading a row

| Field | Counts |
|---|---|
| `tracked` | changed tracked files |
| `untracked` | untracked files and directories |
| `unpushed` | commits on `HEAD` that no remote-tracking branch of the fetched remote has |

- The refs of another remote are not refreshed and so not trusted: a commit pushed only to a
  second remote counts as unpushed.
- Where the chosen name is no configured remote (a repository with no `origin` on a branch with
  no upstream, for one), plain `git fetch --prune` runs and the refs of every remote count.
- Untracked files (build output, for one) raise no flag.
- A path with no repository, or a directory inside another repository, gets the `MISSING` row
  instead of a clean-looking one.
- Status lines are read with `status.aheadBehind=true`, so a checkout that hides the counts
  still raises `BEHIND` and `STRANDED`.
- A row whose fetch failed is followed by a `FETCH FAILED` line: its counts are against refs
  fetched earlier.

### Limits

- The limit for the whole check grows with the list: 20 s for one repository and 10 s more for
  each further one, up to 120 s, because the host fetches the repositories in turn.
- A check that runs out of time is killed and prints the rows it finished, with their flags,
  then `(timed out at N s: …)`.
- A host that refuses or cannot be reached prints `(unreachable or ssh failed)`.
- At most 40 lines (4,000 bytes) of a host's output and 10 flags are printed, and at most 64 KiB
  of it is read. Output cut there, or still held open by a process after ssh has exited, is
  followed by a line saying that rows may be missing.

The rows are the other machine's text ([Untrusted text](limits.md#untrusted-text)). The other
time limits are in [Time limits](limits.md#time-limits).
