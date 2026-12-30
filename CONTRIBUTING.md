# Contributing

Bug reports, accuracy problems and pull requests are welcome. Please open an
issue first for anything larger than a small fix, so we can agree on the
approach before you spend time on it.

## Clean-room rule

This solver is written from the published papers. Do not copy, translate or
closely paraphrase code from TexasSolver, b-inary's postflop-solver or any
other solver under the AGPL or without a license, and do not read their
source while working on a change here. Papers, textbooks and permissively
licensed code with attribution are fine. If you are unsure, ask in the issue.

## Scope

The crate takes poker inputs only: a board, ranges, the pot, the stack, bet
menus and a stop rule. It should stay free of anything specific to one app,
such as seat positions, curricula or spot keys.

## Before you open a pull request

```sh
cargo fmt --check
cargo clippy --release --all-targets -- -D warnings
RAYON_NUM_THREADS=2 cargo test --release -- --include-ignored
```

`rust-toolchain.toml` sets the Rust version, here and in CI. Update it in a
pull request of its own, since a new clippy can fail code nobody touched.

Run tests in release mode; the solver tests are too slow in debug builds.
The default run solves the 40 river spots in `bench/spots/` and checks each
top action against GTOpen. The ignored tests do the same for the 20 turn
spots and run the three-player checks on `bench/three/`; they take a few
minutes, so run them for any change to the solver itself.

- Changes that move results (strategies, EVs or exploitability) need to say
  so in the pull request, with the bench results before and after. Keep
  them apart from changes that don't.
- A change meant to leave results alone should show it: solve the spots in
  `bench/spots/` with the old and the new binary and compare the output,
  `seconds` aside. Unless `max_seconds` stops it, a heads-up solve gives
  the same result on every run and any number of threads.
- The tests compare solves with the records in `bench/results/`, so a change
  that moves results fails them. If results are meant to move, record the
  new ones with
  `CHOP_SOLVER_RECORD=1 cargo test --release -- --include-ignored`, commit
  them in the same pull request and say in the changelog that results move.
- Performance changes should give timings before and after on the same
  machine and thread count.
- Keep `README.md` and `CHANGELOG.md` up to date with any change to the input
  or output format.

## Commits and pull requests

Use conventional commit prefixes (`feat:`, `fix:`, `perf:`, `refactor:`,
`docs:`, `chore:`) with a short subject. `main` is protected: changes land
through a pull request that passes CI and is approved by a code owner.

## Releases

The version in `Cargo.toml` follows semver. While the crate is below 1.0,
bump the patch version for fixes and for additions that keep every existing
input valid and the Rust API compatible, and the minor version for anything
that breaks either. Every release can move solve results, and downstream
caches key solves by crate version, so say in the changelog whether results
move. A release is tagged `vX.Y.Z` on `main` and published with
`cargo publish`.

## License

By contributing you agree that your work is dual licensed under MIT and
Apache-2.0, as described in the README.
