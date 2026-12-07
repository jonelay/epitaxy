# Contributing to Epitaxy

## Reporting bugs and requesting features

Open an issue on [GitHub Issues](https://github.com/jonelay/epitaxy/issues). Include the
command, its full output and exit code, and the names of the files under `notes/sessions/`.

## Development setup

Requires Rust 1.85 or later, `git`, a POSIX `sh` plus `seq`, `sleep` and `kill`. CI pins its toolchain in `.github/workflows/ci.yml`.

```bash
git clone https://github.com/jonelay/epitaxy.git
cd epitaxy
cargo build --locked
```

## Where a change goes

- `src/lib.rs` owns `Repo` (every git call and file read goes through it; nothing changes the
  process working directory), the session-number rule and the filename parsers. `src/start.rs`
  and `src/save.rs` build the two reports; `src/bin/epitaxy.rs` only dispatches the subcommand,
  parses its flags and builds the `Repo`.
- The crate has no dependencies beyond `std`; `tempfile` is for tests only.
- A change to a behaviour in the README or `docs/` updates them in the same commit.
- A user-visible change gets an entry in [CHANGELOG.md](CHANGELOG.md) under Unreleased.

## Submitting a change

Open a pull request against `main` from a branch of your fork, with the gate below passing.
Commit messages use `<component>: <imperative summary>` (for example `session: Cap the host
rows`), then a blank line and short bullets saying what changed and why. One logical change per
commit.

Contributions are licensed as the README says: under either the Apache License 2.0 or the MIT
license, at your option, with no additional terms.

## Security

`epitaxy start` runs the programs a repository's `notes/sessions/latt-scan` names (see the
README's Lattice section), so that is by design. For any other security problem, open an issue
that names the command and the impact but holds no working exploit, and details can be
agreed there.

## Running tests

`.github/workflows/ci.yml` runs the same steps:

```bash
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --locked
```

`tests/bins.rs` runs the built `epitaxy` in scratch repositories and pins their output and exit
codes. `tests/lib_*.rs` call the library against a `Repo`. `tests/common` isolates the tests from
the host's git configuration and home directory.

## Release binaries

`tools/release-binaries.sh <rev> <out-dir>` builds `epitaxy-x86_64-linux` and `epitaxy-aarch64-linux`
against glibc 2.28 and writes `SHA256SUMS`; its header lists what it needs. Nothing is uploaded.
