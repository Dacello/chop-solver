# chop-solver

A heads-up no-limit hold'em solver for turn and river spots, using
Discounted CFR (Brown and Sandholm 2019) with an exact best response for
exploitability.

It takes poker inputs only: a board, two weighted ranges, the pot, the
effective stack, a bet menu and a stop rule. It returns strategies,
per-action EVs, reach and exploitability for the nodes asked for.

## Usage

```sh
cargo build --release
./target/release/chop-solver solve spot.json --threads 2
```

A spot is JSON. Amounts are chips, the out-of-position player acts first,
and `stack` is what each player has behind at the start of the street.

```json
{
  "board": "Qs 9h 4d 2c",
  "oop_range": "AQ,KQs,99,44:0.5",
  "ip_range": "QJs,TT,88,AJs",
  "pot": 10,
  "stack": 30,
  "turn": {"bet": [33, 66, 125], "raise": [300]},
  "river": {"bet": [66], "raise": [300]},
  "target_exploitability": 0.3,
  "max_iterations": 2000,
  "lines": [[], ["check", "bet:6.6"]]
}
```

- `bet` sizes are percents of the pot, `raise` sizes percents of the pot
  after calling. `bet_chips` adds exact sizes. An all-in is offered unless
  `"allin": false`, and any bet over `allin_threshold` (default 0.95) of
  the stack becomes one. `raise_cap` (default 3) limits raises per street.
- The solve stops at `target_exploitability`, a percent of the pot, at
  `max_iterations`, or after `max_seconds`; `stopped` in the output says
  which. A tree whose regrets would need more than `max_memory_mb`
  (default 1024) is refused before solving, as is malformed input.
- On a turn board where two suits can be swapped without changing the
  board or either range, river cards that differ only by that swap share
  one subtree. `"isomorphism": false` turns this off.
- Each entry in `lines` names a decision by the actions that lead to it.
  The output gives, for every combo there, its reach, the average strategy
  and each action's EV.

## Checks

`cargo test --release -- --include-ignored` runs the unit tests, a toy game
with a known equilibrium, and 60 turn and river spots in `bench/`, where
each top action is checked against GTOpen's.

## Ground rules

- Written from the papers. No code from TexasSolver, b-inary's
  postflop-solver or any other AGPL or unlicensed solver.
- Nothing specific to one app: no positions, curricula or spot keys.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in the work by you, as defined in the Apache-2.0
license, shall be dual licensed as above, without any additional terms or
conditions.
