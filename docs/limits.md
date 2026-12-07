# Time limits and untrusted text

## Time limits

`epitaxy` enforces every time limit itself. No `timeout` program is needed.

- At a limit they kill the program with the processes in its process group (what it started,
  unless one moved to a group of its own), through the system `kill` (`/bin/kill`, or `kill` on
  PATH). Without one, only the program itself is killed.
- A program run under a limit cannot prompt on the terminal.
- Ctrl-C (or an agent killing the hook) stops the command but not a program it is waiting for.
  That program, a `git fetch` or `ssh` in flight, runs on to its own end with no time limit.

| Program | Limit |
|---|---|
| `git fetch` of the current branch's upstream | 20 s |
| Each `SESSION_SYNC_REPOS` fetch | 20 s |
| Host check over ssh | 20 s for one repository, 10 s more for each further one, up to 120 s ([details](hosts.md#limits)) |
| Lattice scan | 60 s each, 120 s together, at most four ([details](lattice.md#limits)) |
| `ent list` | 20 s |
| `SESSION_PRUNE_CMD` | 90 s ([details](environment.md#session_prune_cmd)) |

Output is read up to a fixed size: 16 KiB of each stream from a `git fetch` or the prune
program, 64 KiB from a host check or `ent list`, 1 MiB from a Lattice scan.

## Untrusted text

A remote host's rows, a `latt` finding, the handoff, `backlog.md` and `ent` issue lines are text
the tool did not write. It prints them with control characters as spaces and puts a backslash in
front of any line that would start with `>>>`, so none of them can start with `>>>` and read as
a flag.
