# Agent instructions

Read `README.md` for what the solver does and `CONTRIBUTING.md` for the rules
every change follows, especially the clean-room rule.

## Commands

Rust from Homebrew's rustup is keg-only; put `/opt/homebrew/opt/rustup/bin` on
PATH if `cargo` isn't found.

```sh
cargo build --release
RAYON_NUM_THREADS=2 cargo test --release                       # quick
RAYON_NUM_THREADS=2 cargo test --release -- --include-ignored  # plus 60 bench spots
cargo fmt --check
cargo clippy --release --all-targets -- -D warnings
./target/release/chop-solver solve SPOT.json --threads 2
```

## Rules

- Use 2 threads or fewer and run one solve or bench at a time. Never start a
  solve in the background and leave it running.
- Run the ignored bench tests for any change under `src/` that could move
  results, and report before and after numbers in the pull request.
- Branch off `origin/main` and open pull requests as drafts. Draft pull
  requests run no CI; mark one ready to run it.
- Don't publish to crates.io or push tags unless asked. A version bump
  changes every downstream solve cache key.
- Doc comments are short and say what the code does, not how it got there.
