# Lattice scan

How `epitaxy start` and `epitaxy save gather` run [Lattice](https://github.com/jonelay/lattice)
checks. The summary is in the [README](../README.md#lattice-scan).

## Listing the scans

List the scans in `notes/sessions/latt-scan`, one `latt validate` argument line each:

```
# requirements, specs and tests
--profile profiles/openspec.yaml --adapter ./adapters/openspec --target .
```

No shell reads the lines. Without the file there is no section, and without `latt` on PATH the
section says so.

## The report

`epitaxy start` and `epitaxy save gather` print a `## LATTICE` section: per scan, the exit code,
the findings counted by severity and the first five errors. Severity is matched in any case.

```
## LATTICE
--profile profiles/openspec.yaml --adapter ./adapters/openspec --target .
exit 1: 1 error, 36 hints
  VACANCY specs/cli/spec.md:12 edge to a missing node
```

A finding is untrusted text ([Untrusted text](limits.md#untrusted-text)).

## Limits

At most four scans run, in the repository root, for 60 s each and 120 s together. A scan the
120 s leave no time for is listed as not run.

## Output that cannot be read

Anything but a JSON object with a `findings` array prints `unreadable latt output` and never
reads as `no findings`.

| Output | Prints |
|---|---|
| An error message, or a cut, reshaped or malformed document, or nesting deeper than 64 | `unreadable latt output` with its first characters |
| Over 1 MiB | `unreadable latt output (over 1024 KiB, cut)` |
| Not valid UTF-8 | `unreadable latt output (not valid UTF-8)` |
| Held open by a process after `latt` has exited | `unreadable latt output (incomplete: …)` |

## Trust

An `--adapter` path is a program the scan runs; see the [README](../README.md#lattice-scan).
