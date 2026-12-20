# chop-solver

[![crates.io](https://img.shields.io/crates/v/chop-solver.svg)](https://crates.io/crates/chop-solver)
[![docs.rs](https://img.shields.io/docsrs/chop-solver)](https://docs.rs/chop-solver)
[![CI](https://github.com/Dacello/chop-solver/actions/workflows/ci.yml/badge.svg)](https://github.com/Dacello/chop-solver/actions/workflows/ci.yml)

A heads-up no-limit hold'em solver for flop, turn and river spots, written in
Rust. It uses Discounted CFR (Brown and Sandholm 2019) and measures
exploitability with an exact best response.

You give it a board, two weighted ranges, the pot, the effective stack, a
bet menu and a stop rule. It returns the average strategy, per-action EVs
and reach for every combo at the decisions you ask about, along with the
solve's exploitability.

It also solves the preflop game where one player opens and the other shoves
or folds, exactly, from a table of all-in equities.

It powers the on-demand solves in [Chop](https://github.com/Dacello/chop_poker),
a GTO poker trainer, but takes poker inputs only and has nothing specific to
that app.

## Scope

- Heads-up, two players. River spots can also have three players.
- Flop, turn and river spots. A flop spot deals every turn and river card,
  a turn spot every river card.
- Before the flop, only the game where the responder shoves or folds
  against an open. Preflop spots with calls or smaller raises are not
  supported.
- The whole tree is held in memory, so wide ranges with many bet sizes need
  more memory and time. `max_memory_mb` refuses spots that would need more
  memory, and `chop-solver estimate` sizes a spot before solving it. A flop
  spot with wide ranges and one bet and raise size per street needs about
  2.8 GB, or 1.7 GB with `"storage": "i16"`.

## Install

The command-line tool:

```sh
cargo install chop-solver
```

As a library:

```sh
cargo add chop-solver
```

The minimum supported Rust version is in `rust-version` in `Cargo.toml`.

## Command line

```sh
chop-solver solve spot.json --threads 2
```

It reads one spot from a JSON file and prints the solution as JSON on
stdout. Errors go to stderr with a non-zero exit code. `--threads` overrides
the spot's `threads` field.

```sh
chop-solver estimate spot.json
```

It sizes the spot's tree without building it:

```json
{"tree_nodes": 922164, "cells_mb": 1559.2, "total_mb": 1746.0, "fits": false, "seconds_per_iteration": 1.67}
```

`total_mb` is the regrets and strategy sums (`cells_mb`), the tree's nodes
and the showdown tables. It is what `max_memory_mb` limits, and `fits` says
whether the spot is within it. Peak resident memory runs 10 to 20% over it,
so leave that much headroom. `seconds_per_iteration` is a rough
guide for two threads on an Apple M5, exploitability checks included.

```sh
chop-solver preflop preflop.json --threads 2
```

It solves a preflop shove-or-fold spot, described under
[Preflop shove or fold](#preflop-shove-or-fold).

A river spot:

```json
{
  "board": "Qs 9h 4d 2c 7s",
  "oop_range": "AQ,KQs,99,44:0.5",
  "ip_range": "QJs,TT,88,AJs",
  "pot": 10,
  "stack": 30,
  "river": {"bet": [66], "raise": [300]},
  "target_exploitability": 0.3,
  "max_iterations": 2000,
  "lines": [[], ["check", "bet:6.6"]]
}
```

A turn spot has a four-card board and a `turn` menu as well:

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
  "lines": [[]]
}
```

A flop spot has a three-card board and `flop` and `turn` menus:

```json
{
  "board": "Ks 7d 2c",
  "oop_range": "AA,KK,77,AK,KQs,QJs,T9s",
  "ip_range": "QQ,JJ,AK,KJs,A7s,65s",
  "pot": 6,
  "stack": 97,
  "flop": {"bet": [33], "raise": [300]},
  "turn": {"bet": [66], "raise": [300]},
  "river": {"bet": [75], "raise": [300]},
  "target_exploitability": 0.5,
  "max_iterations": 2000,
  "lines": [[], ["check"]]
}
```

## Library

```rust
use chop_solver::{solve::solve, spot::Spot};

let spot: Spot = serde_json::from_str(r#"{
    "board": "Qs 9h 4d 2c 7s",
    "oop_range": "AQ,KQs,99", "ip_range": "QJs,TT,AJs",
    "pot": 10, "stack": 30,
    "river": {"bet": [66]},
    "target_exploitability": 0.5, "max_iterations": 1000,
    "lines": [[]]
}"#)?;

let solution = solve(&spot)?;
println!("{:?} after {} iterations", solution.stopped, solution.iterations);
```

`solve` runs on the current [rayon](https://docs.rs/rayon) thread pool and
does not read `spot.threads`. To cap threads, run it inside your own pool:

```rust
let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build()?;
let solution = pool.install(|| solve(&spot))?;
```

Errors are plain `String`s describing what was wrong with the input.

## Spot reference

Amounts are chips in any unit, usually big blinds. The out-of-position
player (OOP) acts first. `pot` and `stack` are the pot and what each player
has behind at the start of the street.

| Field | Required | Meaning |
|---|---|---|
| `board` | yes | Three cards for a flop spot, four for a turn spot, five for a river spot, like `"Qs 9h 4d 2c"`. |
| `oop_range`, `ip_range` | yes | Weighted ranges, see below. |
| `pot` | yes | Pot at the start of the street. |
| `stack` | yes | Effective stack behind at the start of the street. |
| `flop` | flop spots | Bet menu for the flop. |
| `turn` | flop and turn spots | Bet menu for the turn. |
| `river` | yes | Bet menu for the river. |
| `flop_ip`, `turn_ip`, `river_ip` | no | The in-position player's menus, when they differ. `flop`, `turn` and `river` then apply to the out-of-position player only. |
| `target_exploitability` | yes | Stop once exploitability is at or under this percent of the pot. |
| `max_iterations` | yes | Stop after this many iterations (at most 100,000). |
| `max_seconds` | no | Stop after this many seconds. |
| `threads` | no | Threads for the CLI. Default 2. |
| `allin_threshold` | no | A bet or raise that puts in at least this share of the stack becomes an all-in. Default 0.95. |
| `raise_cap` | no | Raises allowed per street after the first bet. Default 3, at most 8. |
| `max_memory_mb` | no | Refuse spots whose tree, regrets, strategy sums and showdown tables would need more memory than this. Default 1024. |
| `isomorphism` | no | Where two suits can be swapped without changing the board or either range, turn and river cards that differ only by that swap share one subtree. Default `true`. |
| `storage` | no | `"f32"` or `"i16"`. 16-bit regrets and strategy sums take about half the memory, so trees twice the size fit in `max_memory_mb`, and solve about 20% slower. Default `"f32"`. |
| `after` | no | Actions already taken on the street, see below. The tree starts at the decision they lead to. |
| `lines` | no | Decisions to report, see below. |
| `root_values` | no | Whether to report every combo's value at the start of the spot for both players, see Output. Default `false`. |

A bet menu:

| Field | Meaning |
|---|---|
| `bet` | Bet sizes as percents of the pot. |
| `bet_chips` | Extra bet sizes in chips, for an exact size such as a bet the player faced. |
| `raise` | Raise sizes as percents of the pot after calling. Like every raise size, one below a legal min-raise is skipped unless it is all-in. |
| `donk` | Turn menu of a flop spot, or river menu of a flop or turn spot: bet sizes as percents of the pot for the out-of-position player leading into the player who last bet or raised the street before, in place of `bet`. |
| `raise_chips` | Extra raises in chips, each the amount raised to on the street, for an exact size such as a raise the player faced. A size below a legal min-raise is skipped unless it is all-in. |
| `raise_x` | Raises as multiples of the opponent's bet or raise: `2.5` raises to 2.5 times what the opponent has put in on the street. Each must be more than 1, and a raise below a legal min-raise is skipped unless it is all-in. |
| `bet_geometric` | Whether to offer the bet that, made at the same share of the pot on every street left, gets the shorter stack all in by the river. Default `false`. |
| `allin` | Whether an all-in is always offered. Default `true`. |

Input that is malformed or would build an unreasonable tree is refused
before solving.

### Ranges

A range is a comma-separated list of hands, each with an optional weight
after a colon (default 1):

- `QQ` is every pair of queens.
- `AKs` is the suited combos, `AKo` the offsuit ones, `AK` both.
- `AhKh` is one exact combo.
- `22+` is every pair from twos up. `A2s+` is `A2s` up to `AKs`: the
  lower card climbs to one below the top card.
- `TT-77`, `KTo-K8o`, `K9s-K6s` and `AK-AQ` include both ends, in either
  order. A span joins two pairs, or two hands with the same top card and
  suffix (or both without one).
- `44:0.5` gives each combo of fours a weight of 0.5.

Combos that hold a board card are dropped. When two entries name the same
combo, the later weight wins.

### Lines

Each entry in `lines` names one decision by the actions that lead to it
from the start of the street. `[]` is the first decision. Steps are
`check`, `call`, `fold`, `allin`, `bet:X` and `raise:X`, where `X` is the
amount in chips and picks the nearest size offered. Lines stay on the
spot's own street: on a flop spot they can't go past the turn card, and on
a turn spot past the river card.

### After a line

`after` starts the tree part-way through the spot's street, for solving
from a bet a player has already made:

```json
"after": ["check", "bet:6.6"]
```

- Steps are `check`, `bet:X`, `raise:X` and `allin`, where `X` is what the
  player has put in on the street once the step is taken, in chips. The
  amounts are used as given and need not be on a menu.
- The line must stop at a decision on the spot's own street, so it can't
  hold a `call`, a `fold` or a second check.
- `pot` and `stack` stay as they were at the start of the street. The
  line's chips are added to the pot, and raises in it count toward
  `raise_cap`.
- `oop_range` and `ip_range` are the ranges as they arrive at that
  decision, weighted by the caller.
- `lines` start from that decision: `[]` is the decision after the line.
- EVs are still chips from the start of the street, so folding to the bet
  is worth zero to a player who has put nothing in, and minus their own
  chips to one who has.

## Output

```json
{
  "stopped": "target",
  "iterations": 30,
  "exploitability_pct": 0.1005,
  "seconds": 0.0002,
  "tree_nodes": 21,
  "nodes": [
    {
      "line": [],
      "player": 0,
      "actions": [
        {"kind": "check", "amount": 0.0},
        {"kind": "bet", "amount": 6.6},
        {"kind": "all_in", "amount": 30.0}
      ],
      "opponent_reach": 1.0,
      "combos": [
        {
          "cards": "4h4c",
          "weight": 0.5,
          "reach": 0.5,
          "strategy": [0.45, 0.406, 0.144],
          "ev": [10.02, 10.018, 10.006]
        }
      ]
    }
  ]
}
```

- `stopped` is `target`, `iterations` or `deadline`.
- `exploitability_pct` is a percent of the starting pot.
- Each node lists its `actions`. An action's `amount` is what the player has
  put in on the street once it's taken, so a raise's amount is the
  raise-to.
- `player` is 0 for OOP and 1 for IP. `opponent_reach` is the share of the
  opponent's range weight that reaches the node.
- For each combo, `strategy` and `ev` follow the order of `actions`. EVs are
  chips from the start of the spot, with both players on their average
  strategies afterwards, and `null` when no opponent combo reaches the node.

With `"root_values": true` the output also has `root_values`: the
out-of-position player's combos, then the in-position player's, each with
its EV at the start of the spot.

```json
"root_values": [
  [{"cards": "7h7c", "weight": 1.0, "ev": 6.049}],
  [{"cards": "6c5c", "weight": 1.0, "ev": 0.002}]
]
```

`ev` is in chips from the start of the spot with both players on their
average strategies, and `null` when the opponent's range has no hand the
combo can be dealt against. Weighted by the hands each combo can be dealt
against, the two players' values add up to the pot.

## Preflop shove or fold

`chop-solver preflop` and `preflop::solve_preflop` solve the heads-up game
where the opener folds or raises to `open`, the responder folds or goes all
in, and the opener folds or calls. Every line ends in a fold or an all-in,
so the values come straight from all-in equities and need no postflop solve.
A full-range spot solves to 0.01% of the pot in about 100 iterations and
well under a second.

The button opens to 2.5 with 20 behind and the small blind has folded:

```json
{
  "stack": 20,
  "responder_posted": 1,
  "dead": 0.5,
  "open": 2.5,
  "target_exploitability": 0.01,
  "max_iterations": 10000
}
```

| Field | Required | Meaning |
|---|---|---|
| `stack` | yes | Chips each player started the hand with, counting what they posted. |
| `open` | yes | What the opener raises to. More than either player posted and less than `stack`. |
| `opener_posted`, `responder_posted` | no | Blind or ante each player has already put in. Default 0. |
| `dead` | no | Chips in the pot from players who have folded. Default 0. |
| `opener_range`, `responder_range` | no | Weighted ranges each player starts with. Default every hand. |
| `opener_may_fold` | no | Whether the opener may fold instead of opening. With `false`, every hand in `opener_range` opens. Default `true`. |
| `target_exploitability` | yes | Stop once exploitability is at or under this percent of the pot. |
| `max_iterations` | yes | Stop after this many iterations (at most 100,000). |
| `max_seconds` | no | Stop after this many seconds. |
| `threads` | no | Threads for the CLI. Default 2. |

The output has `stopped`, `iterations`, `exploitability_pct` and `seconds`
as a postflop solve does, and three `nodes` in the same shape: the opener's
first decision (`fold`, `raise`), the responder facing the open (`fold`,
`all_in`) and the opener facing the shove (`fold`, `call`). The opener is
player 0. The pot is what has been posted, so folding at once has an EV of
zero and folding to the shove loses what the open added. With
`opener_may_fold` off, the first node has `raise` as its only action.

The equities come from `data/preflop_equity.bin`, which ships with the crate
and holds how many of the 1,712,304 boards each hand wins against each other
hand. `equity::equities` reads it, and
`cargo run --release --example equity_table OUT.bin` rebuilds it from the
hand evaluator in about ten seconds.

## Three players on the river

`chop-solver three SPOT.json` and `three::solve::solve_three` solve a river
spot with three players, each with their own stack.

```json
{
  "board": "Kd 3h Ad 6h 6c",
  "ranges": ["AA,KK,AK,AQ", "AK,AQ,66,33", "AA,A6,QQ,JJ"],
  "pot": 20,
  "stacks": [60, 25, 90],
  "river": {"bet": [66], "raise_x": [3]},
  "target_exploitability": 0.1,
  "max_iterations": 3000,
  "lines": [[], ["check"], ["check", "check"]]
}
```

| Field | Required | Meaning |
|---|---|---|
| `board` | yes | Five cards. |
| `ranges` | yes | Three weighted ranges, first to act first. |
| `pot` | yes | Pot at the start of the river. All three players can win it. |
| `stacks` | yes | Chips each player has behind at the start of the river. |
| `river` | yes | One bet menu for all three players, without `donk` or `bet_geometric`. |
| `target_exploitability` | yes | Stop once the mean gain described below is at or under this percent of the pot. |
| `max_iterations` | yes | Stop after this many iterations (at most 100,000). |
| `max_seconds`, `allin_threshold`, `raise_cap`, `threads`, `lines` | no | As for a heads-up spot. |
| `start_seed` | no | Start from random regrets drawn with this seed, to check that different starting points agree. |

Unequal stacks make side pots. Nobody can bet more than the biggest stack
among the others still in. A raise must add at least the last full bet or
raise unless it is all-in, and an all-in for less than a full raise doesn't
reopen the betting to a player who has already answered the bet before it.
A player who was all in for less on an earlier street can't be described.

The output has `stopped`, `iterations`, `seconds`, `tree_nodes` and `nodes`
as a heads-up solve does, with these differences:

- `gains_pct` is what each player could gain by changing only their own
  strategy, as a percent of the pot, from an exact best response.
  `exploitability_pct` is their mean.
- `values` is each player's value in chips. They add up to the pot.
- At a node, `opponent_reach` is the product of the other two players'
  shares, and EVs are against both of them on their average strategies.

With three players, regret minimization isn't known to reach a Nash
equilibrium, an equilibrium needn't be unique, and playing one doesn't
protect a player when the other two deviate. What a solve does show is
`gains_pct`: with these ranges and sizes, no player gains more than that by
changing only their own play. Don't describe a three-player solve as
unexploitable.

## Accuracy

`bench/` holds 60 turn and river spots solved with GTOpen. The ignored tests
in `tests/bench.rs` solve each one and check that every top action matches
GTOpen's. `bench/three/` holds 20 three-player river spots; the ignored tests in
`tests/three_bench.rs` solve each with one bet size and half of them with five, and check
that it reaches 0.1% of the pot, that no player gains more than 0.3% alone
and that solves from two starting points agree. `tests/three.rs` checks that a third player who can never act or win
leaves the heads-up solution, and the three-player end values are checked
against a sum over every deal. `tests/known_games.rs` checks toy games whose equilibrium is known
in closed form. `tests/preflop.rs` does the same for the preflop game and
checks its exploitability against a best response worked out one pair of
hands at a time.

## Development

```sh
cargo build --release
RAYON_NUM_THREADS=2 cargo test --release                       # unit and toy-game tests
RAYON_NUM_THREADS=2 cargo test --release -- --include-ignored  # plus the 60 bench spots
cargo fmt --check
cargo clippy --release --all-targets -- -D warnings
```

Always test in release mode; debug builds are too slow for the solver
tests. See [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request.

## References

- Noam Brown and Tuomas Sandholm, "Solving Imperfect-Information Games via
  Discounted Regret Minimization", AAAI 2019.
- Martin Zinkevich et al., "Regret Minimization in Games with Incomplete
  Information", NeurIPS 2007.
- Nick Abou Risk and Duane Szafron, "Using Counterfactual Regret
  Minimization to Create Competitive Multiplayer Poker Agents", AAMAS 2010.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in the work by you, as defined in the Apache-2.0
license, shall be dual licensed as above, without any additional terms or
conditions.
