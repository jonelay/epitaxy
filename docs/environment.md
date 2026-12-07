# Environment

No repository list, host or prune program is built in: these variables name them. All are
optional.

| Variable | Read by | Meaning |
|---|---|---|
| `SESSION_SYNC_REPOS` | `epitaxy start` | Colon-separated repository paths. The entry `.` is the current repository. Unset or empty: none. |
| `SESSION_HOSTS` | `epitaxy start` | Other machines to check over ssh ([Hosts and staleness](hosts.md)). |
| `SESSION_HOST` | both | The local machine's name, in place of `hostname`. |
| `SESSION_PRUNE_CMD` | `epitaxy save gather --prune` | Path to a program that reports what could be cleaned up. Unset or empty: none. |

## `SESSION_SYNC_REPOS`

- Each listed repository is fetched (20 s limit) and gets one row in a `## WORKSPACE` section,
  labelled with the last component of its path.
- The same list is what each host in `SESSION_HOSTS` is asked about.
- With nothing listed there is no section and no ssh call.
- `.` resolves to the absolute root of the current repository; write other entries as absolute
  paths.
- On another host, a path under `$HOME` is looked up under that host's `$HOME`, and any other
  path is used as written.

## `SESSION_PRUNE_CMD`

`gather --prune` runs the program with no arguments in the repository root and prints the last
12 lines of its output under `## PRUNE`.

- The limit is 90 s. Then the program is killed and the header says `timed out`.
- A process the program left running is not killed when the program exits by itself. If it still
  holds the output open half a second later, a line after the section says output may be missing.
- The program should report without deleting anything. Exit 0 or 1 is a report; any other code is
  flagged as breakage.
- A relative path is relative to the repository root.
- When the variable is unset or the file is missing, the section says which.
