# chop-solver

[![crates.io](https://img.shields.io/crates/v/chop-solver.svg)](https://crates.io/crates/chop-solver)
[![docs.rs](https://img.shields.io/docsrs/chop-solver)](https://docs.rs/chop-solver)
[![CI](https://github.com/Dacello/chop-solver/actions/workflows/ci.yml/badge.svg)](https://github.com/Dacello/chop-solver/actions/workflows/ci.yml)

A no-limit hold'em solver written in Rust: heads-up flop, turn and river
spots, the heads-up preflop game, and turn and river spots with three
players. It uses Discounted CFR (Brown and Sandholm 2019) and measures
exploitability with an exact best response.

You give it a board, two weighted ranges, the pot, the effective stack, a
bet menu and a stop rule. It returns the average strategy, per-action EVs
and reach for every combo at the decisions you ask about, along with the
solve's exploitability.

It also solves the preflop game where one player opens and the other shoves
or folds, exactly, from a table of all-in equities, and the deeper game where
the other may also call or 3-bet, given a value for each hand on the flops
that follow.

With three players it solves turn and river spots with a stack per player
and side pots, and reports what each player could gain by changing only
their own play. See
[Three players on the turn and river](#three-players-on-the-turn-and-river)
for what such a solve does and doesn't show.

It powers the on-demand solves in [Chop Poker](https://chop.poker),
a GTO poker trainer, but takes poker inputs only and has nothing specific to
that app.

## Scope

- Two players, or three on the turn and river. Three-player flops and
  three-player preflop aren't solved.
- Flop, turn and river spots. A flop spot deals every turn and river card,
  a turn spot every river card.
- Before the flop, the game where the responder shoves or folds against an
  open, and the game where it may also call or 3-bet to one size. The
  second needs the values of its flops from the caller; nothing here solves
  from the first preflop action through the river in one go.
- Blind against blind before the flop, shove or fold, with a stack for each
  player. Results are worth chips or tournament prize money.
- The whole tree is held in memory, so wide ranges with many bet sizes need
  more memory and time. `max_memory_mb` refuses spots that would need more
  memory, and `chop-solver estimate` sizes a spot before solving it. A flop
  spot with wide ranges and one bet and raise size per street needs about
  2.8 GB, or 1.7 GB with `"storage": "i16"`.
- Node locking on heads-up flop, turn and river spots: fix one player's
  play at a decision and solve around it. See [Locks](#locks).
- No rake or saved solutions.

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
the spot's `threads` field. Unless `max_seconds` stops it, a heads-up solve
gives the same result on any number of threads.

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

```sh
chop-solver preflop-deep preflop.json --threads 2
```

It solves a preflop spot with calls and 3-bets, described under
[Preflop with calls and 3-bets](#preflop-with-calls-and-3-bets).

```sh
chop-solver three three.json --threads 2
```

It solves a turn or river spot with three players, described under
[Three players on the turn and river](#three-players-on-the-turn-and-river).

```sh
chop-solver shove shove.json
```

It solves blind against blind, shove or fold, described under
[Blind against blind, for chips or prizes](#blind-against-blind-for-chips-or-prizes).
It runs on one thread.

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
| `storage` | no | `"f32"` or `"i16"`. 16-bit regrets and strategy sums take about half the memory, so trees twice the size fit in `max_memory_mb`, and solve about 15% slower. Default `"f32"`. |
| `after` | no | Actions already taken on the street, see below. The tree starts at the decision they lead to. |
| `lines` | no | Decisions to report, see below. |
| `root_values` | no | Whether to report every combo's value at the start of the spot for both players, see Output. Default `false`. |
| `locks` | no | Decisions where one player's play is fixed for some hands, see below. |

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

### Locks

A lock fixes how one player plays some hands at one decision. The solve
finds the other player's best play against that, and the locked player's
best play everywhere else:

```json
"locks": [
  {"line": ["check"], "hands": "7s6s,A5s", "strategy": {"check": 1}}
]
```

- `line` names the decision as an entry in `lines` does. Unlike those, it
  may go on to later streets, with a step for each card dealt: a card such
  as `"Kh"`, or `"*"` for every card.
- `hands` is a range without weights. Without it the lock covers the whole
  range of the player who acts there.
- `strategy` gives how often the locked hands take each action, keyed by a
  step such as `check` or `bet:6.6`. The frequencies add up to 1, and
  actions left out get zero.
- When two locks cover the same hand at the same decision, the later one
  wins. A spot takes at most 64 locks.
- `exploitability_pct` then counts only the play a player can change: a
  best reply keeps the player's own locks.

[docs/node-locking.md](docs/node-locking.md) has the details, including
which suit swaps a lock keeps. Three-player spots refuse locks.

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
  chips from the start of the spot, and `null` when no opponent combo reaches
  the node. The opponent plays their average strategy and the combo plays as
  well as it can afterwards, since a combo that never takes an action has no
  strategy of its own after it.
- An action the player's whole range almost never takes can still have an EV
  that is far off, because the opponent has hardly learned to answer it.

With `"root_values": true` the output also has `root_values`: the
out-of-position player's combos, then the in-position player's, each with
its EV at the start of the spot.

```json
"root_values": [
  [{"cards": "7h7c", "weight": 1.0, "ev": 6.049}],
  [{"cards": "6c5c", "weight": 1.0, "ev": 0.002}]
]
```

This `ev` is in chips from the start of the spot with both players on their
average strategies, so it can be a little under the mix of the combo's action
EVs. It is `null` when the opponent's range has no hand the combo can be
dealt against. Weighted by the hands each combo can be dealt against, the two
players' values add up to the pot.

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

## Preflop with calls and 3-bets

`chop-solver preflop-deep` and `preflop::deep::solve_deep` solve the
heads-up preflop game for stacks too deep to shove or fold:

- The opener folds or raises to `open`.
- The responder folds, calls, 3-bets to `threebet` or goes all in.
- Facing the 3-bet, the opener folds, calls or goes all in, and the
  responder folds or calls that all-in.
- Facing the responder's all-in, the opener folds or calls.

Lines that end in a fold or an all-in are exact, as in the shove-or-fold
game. The two lines that see a flop, the called open and the called 3-bet,
end in leaves. The solver doesn't play those flops. You give it a value for
every hand at each leaf, and it treats a combo's payoff there as that value
times the opponent's weight the combo can be dealt against. This is
depth-limited solving with one continuation strategy (Brown, Sandholm and
Amos 2018).

The button opens to 2.5 with 100 behind, the small blind has folded and the
big blind can 3-bet to 11:

```json
{
  "stack": 100,
  "responder_posted": 1,
  "dead": 0.5,
  "open": 2.5,
  "threebet": 11,
  "opener_range": "22+,A2s+,K9s+,QTs+,JTs,ATo+,KJo+",
  "opener_may_fold": false,
  "leaves": {
    "call": {
      "opener": [{"hand": "AA", "ev": 9.1}, {"hand": "AKs", "ev": 4.4}],
      "responder": [{"hand": "AA", "ev": 8.7}, {"hand": "72o", "ev": 0.9}],
      "missing_ev": 0
    },
    "threebet_call": {
      "opener": [{"hand": "AA", "ev": 31.0}],
      "responder": [{"hand": "AA", "ev": 29.5}, {"hand": "AhKh", "ev": 12.2}],
      "missing_ev": 0
    }
  },
  "target_exploitability": 0.05,
  "max_iterations": 20000
}
```

`stack`, `open`, `opener_posted`, `responder_posted`, `dead`,
`opener_range`, `responder_range`, `opener_may_fold`,
`target_exploitability`, `max_iterations`, `max_seconds` and `threads` mean
what they do for a shove-or-fold spot. The rest:

| Field | Required | Meaning |
|---|---|---|
| `threebet` | no | What the responder 3-bets to, in chips: more than `open` and less than `stack`. Without it the responder has no 3-bet. |
| `responder_may_fold`, `responder_may_call`, `responder_may_shove` | no | Whether the responder may fold to the open, call it, or go all in over it. Default `true`. |
| `opener_may_shove` | no | Whether the opener may go all in over a 3-bet. Default `true`. |
| `leaves.call` | when the responder may call | Values on the flop after the open is called. |
| `leaves.threebet_call` | with `threebet` | Values on the flop after the 3-bet is called. |

A leaf has `opener` and `responder`, each a list of `{"hand", "ev"}`:

- `hand` is one range token: a combo (`AhKh`) or a hand class (`AKs`,
  `AK`, `QQ`, and the shorthand ranges take). Every combo it names gets the
  value. A later entry wins over an earlier one, so list classes first and
  single combos after them. `cards` is read as `hand`, extra fields are
  ignored and an entry whose `ev` is `null` is skipped, so the entries of a
  flop solve's `root_values` can be passed as they are.
- `missing_ev` is the value of every combo no entry names. Without it, a
  combo in the player's range with no entry is an error. Zero is a safe
  floor: a player can always check and fold the flop.

### Leaf values

A leaf value is what `root_values` reports for a flop solve: the combo's
expected chips from the start of the flop, with the flop's pot not yet won
and nothing more put in. A hand that wins the whole pot every time is worth
the pot, one that always checks and folds is worth zero, and the two
players' values add up to the pot. The solver takes off what the player put
in before the flop itself. Each leaf of the output gives the `pot` and
`stack` a flop solve for it must use:

| Leaf | Flop `pot` | Flop `stack` | Player's preflop EV |
|---|---|---|---|
| `call` | `2 * open + dead` | `stack - open` | value - (`open` - posted) |
| `threebet_call` | `2 * threebet + dead` | `stack - threebet` | value - (`threebet` - posted) |

In the spot above, the called open makes a pot of 5.5 with 97.5 behind. If
the big blind's `AhKh` is worth 3.1 on the flop, calling has an EV of
3.1 - (2.5 - 1) = 1.6, against zero for folding. The opener's aces at 9.1
have an EV of 9.1 - 2.5 = 6.6 on that line. The called 3-bet makes a pot of
22.5 with 89 behind, and a responder hand worth 12.2 there has an EV of
12.2 - (11 - 1) = 2.2 when the 3-bet is called.

A value stands for every flop and every opponent hand the combo can meet,
so average a combo's `root_values` over your flops, weighting each flop by
how likely it is and by the opponent weight the combo can be dealt against
on it.

### Output

`stopped`, `iterations`, `exploitability_pct` and `seconds` are as for a
shove-or-fold spot, and `nodes` has every decision in the same shape, each
before the decisions that follow it: the opener's first decision, the
responder facing the open (`["raise:2.5"]`), the opener facing the 3-bet
(`["raise:2.5", "raise:11"]`), the responder facing the all-in over it
(`["raise:2.5", "raise:11", "allin"]`) and the opener facing the
responder's all-in (`["raise:2.5", "allin"]`). Actions switched off, and
the decisions only they lead to, are left out. The opener is player 0, and
EVs are chips from the start of the spot with what was posted in the pot.

`leaves` has the flop leaves in the tree:

```json
"leaves": [
  {
    "name": "call",
    "line": ["raise:2.5", "call"],
    "pot": 5.5,
    "stack": 97.5,
    "reach": 0.412,
    "opener_range": "2d2c:1,2h2c:1",
    "responder_range": "2d2c:0.8125,2h2c:0.8125",
    "value_sum": 5.47
  }
]
```

- `opener_range` and `responder_range` are the hands that reach the leaf on
  the average strategies, as weighted ranges a flop spot takes. A weight is
  the combo's range weight times how often it takes the line, to four
  decimals, and combos that round to zero are left out.
- `reach` is the share of the deals that get to the leaf.
- `value_sum` is the two players' leaf values added up over the deals that
  reach the leaf. It equals `pot` when the values came from these ranges,
  and it is `null` when no deal reaches the leaf.

### The outer loop

The values at a leaf depend on the ranges that reach it, and those ranges
come out of the solve. One solve holds the values fixed, so the answer is
only as good as the values. To close the loop, start from a guess at the
ranges, solve the flops, pass the values in, solve preflop, take the ranges
from `leaves`, and repeat. What the loop settles on is a fixed point:
preflop play that is a best response to the flop values its own ranges
produce.

- Damp it. With fixed values almost every hand has one best line, so hands
  at the edge of a range flip from pass to pass. Averaging the values over
  the passes (pass `k` moves them `1/k` of the way to the new ones) settles
  in the checked-down game of `tests/preflop_deep.rs`; a fixed blend can
  keep swinging.
- Watch `value_sum` against `pot` at each leaf. They meet as the values
  come to match the ranges.
- A hand that is out of a range has no value from that pass's flop solves.
  Keep every hand you want considered in the flop ranges at a small weight,
  or give it `missing_ev`.

`exploitability_pct` is measured with the leaf values held as given: the
mean of what each player could gain over their own value by a best
response, as a percent of the pot, from an exact best response. With values
that add up to the leaf's pot for every pair of hands the game is zero-sum
and this is the usual measure. Values from flop solves add up over the
ranges but not pair by pair, so the game is not quite zero-sum and regret
minimization is not guaranteed to reach the target; check `stopped`.

A spot with the call and the 3-bet switched off is the shove-or-fold game,
and solves to the same answer.

## Blind against blind, for chips or prizes

`chop-solver shove` and `shove::solve_shove` solve the game where everyone
else has folded, the small blind folds or goes all in, and the big blind
calls or folds. Either player may hold any hand.

Four players are left in a tournament that pays three. The big blind has 10
and has paid a 1bb ante:

```json
{
  "stacks": [15, 10],
  "blinds": [0.5, 1],
  "antes": [0, 1],
  "folded_stacks": [6, 6],
  "prizes": [500, 300, 200],
  "target_exploitability": 0.01,
  "max_iterations": 10000
}
```

| Field | Required | Meaning |
|---|---|---|
| `stacks` | yes | Chips the small blind and the big blind started the hand with, counting what they posted. Each needs more than a big blind after the ante. |
| `blinds` | yes | The small blind and the big blind. |
| `antes` | no | The ante each of the two paid on top of the blind. Default 0. |
| `dead` | no | Chips in the pot from players who have folded. Default 0. |
| `folded_stacks` | no | What each player who folded has left. It only matters with `prizes`. At most 12 players in all. |
| `prizes` | no | The prizes still to be won, first place first. Left out, results are worth chips. Each prize must be at least 1.2 times the next, not counting what every player left is sure of, so payouts where two places win the same, such as satellites and double-or-nothings, aren't supported. With prizes, the shorter of the two stacks can be at most 40 big blinds. |
| `target_exploitability` | yes | Stop once neither player can gain more than this percent of the pot by changing only their own play. |
| `max_iterations` | yes | Stop after this many iterations (at most 100,000). The first pass learns nothing, so a solve stopped there plays every hand half the time. |
| `max_seconds` | no | Stop after this many seconds. |

With `prizes`, a result is worth the player's prize money by the Independent
Chip Model at the stacks the hand leaves behind (`icm::prize_money`). A tie
is priced from its own stacks, not halfway between winning and losing.

The output has `stopped`, `iterations` and `seconds` as the other solves do,
and:

- `outcomes`: what each way the hand can end is worth, as
  `[small blind, big blind]`. In chips that is the stack each is left with.
- `shove` and `call`: for each of the 169 hand classes, how often it shoves
  or calls and what each choice is worth, in the same unit as `outcomes`.
  `call` also has how often the hand wins and ties against the hands that
  shove. `call_ev`, `win` and `tie` are null if the small blind never shoves.
  If it hardly ever does, they are against the few hands it does shove.
- `gains`: what each player could gain by changing only their own play, in
  the same unit.
- `exploitability_pct`: the larger gain as a percent of the pot. With
  `prizes`, the pot is worth its share of the chips in play, counted in the
  prize money still to be won. If every player left is already paid, that
  leaves out what the last place pays.

In prize money the two players' results don't add up to a fixed amount: when
they clash, the players who folded gain. So nothing guarantees that a solve
settles on play that can't be exploited, as with
[three players](#three-players-on-the-turn-and-river), and `gains` is the
check on each solve. The example above takes 20 iterations.

`gains` says what the play gives up, not how close each hand is to its best
play. How often a hand near break-even shoves or calls can be well off within
the target, and which of its choices is worth more can come out wrong by a
little. The spots to watch are two blinds of 15 big blinds or more with shorter
stacks behind them. There a solve may never reach its target, and more
iterations or a lower target can make it worse. Check that `stopped` is
`target` before you use a solve with `prizes`.

ICM knows only the stacks and the prizes. It leaves out skill, who pays the
blinds next and how the rest of the tournament will be played.

## Three players on the turn and river

`chop-solver three SPOT.json` and `three::solve::solve_three` solve a turn or
river spot with three players, each with their own stack.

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
| `board` | yes | Four cards for a turn spot, five for a river spot. |
| `ranges` | yes | Three weighted ranges, first to act first. |
| `pot` | yes | Pot at the start of the street. All three players can win it. |
| `stacks` | yes | Chips each player has behind at the start of the street. |
| `turn` | for a turn spot | Turn bet menu, with the same rules as `river`. |
| `river` | yes | One bet menu for all three players, without `donk` or `bet_geometric`. |
| `target_exploitability` | yes | Stop once the mean gain described below is at or under this percent of the pot. |
| `max_iterations` | yes | Stop after this many iterations (at most 100,000). |
| `max_seconds`, `allin_threshold`, `raise_cap`, `threads`, `lines` | no | As for a heads-up spot. |
| `max_memory_mb` | no | Refuse a spot whose tree needs more memory. Default 1024 for a turn spot, no limit for a river spot. |
| `start_seed` | no | Start from random regrets drawn with this seed, to check that different starting points agree. |

A turn spot plays the turn, each of the 48 river cards and the river. Every
card is solved on its own, without grouping suits or hands, so a turn takes
from tens of seconds to minutes where a river takes a second or two. Its
`lines` are turn decisions; a line
can't go past the river card. Action amounts are what a player has put in
on the street, and EVs and `values` count chips from the start of the spot.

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
  shares, and EVs are against both of them on their average strategies,
  with the combo playing as well as it can after the action.

With three players, regret minimization isn't known to reach a Nash
equilibrium, an equilibrium needn't be unique, and playing one doesn't
protect a player when the other two deviate. What a solve does show is
`gains_pct`: with these ranges and sizes, no player gains more than that by
changing only their own play. Don't describe a three-player solve as
unexploitable.

## Accuracy

`bench/spots/` holds 40 river and 20 turn spots solved with GTOpen.
`tests/bench.rs` solves each one and checks that the top action matches
GTOpen's; the turn spots are among the ignored tests. `bench/three/` holds
20 three-player river spots; the ignored
tests in `tests/three_bench.rs` solve each with one bet size and half of
them with five, and check that it reaches 0.1% of the pot, that no player
gains more than 0.3% alone and that solves from two starting points agree.
It also holds 20 three-player turn spots; the ignored test solves the three
with the narrowest ranges to 0.3% of the pot. `tests/three.rs` checks that a
third player who can never act or win leaves the heads-up solution, and that
a turn where nobody can bet is worth the average of its 48 river solves.
Turn values and the three-player end values are checked against a sum over
every deal. `tests/known_games.rs` checks toy games whose equilibrium is
known in closed form. `tests/preflop.rs` does the same for the preflop game
and checks its exploitability against a best response worked out one pair of
hands at a time. `tests/preflop_deep.rs` does both for the game with calls
and 3-bets, with made-up leaf values, and checks that it agrees with the
shove-or-fold solve when the call and the 3-bet are off. `tests/shove.rs`
checks prize money against a published bubble, checks that two players left
play as they do for chips, and works out both players' gains one pair of
hands at a time.

`bench/results/` records the exact results of the bench solves and of one
small spot of each kind (`tests/results.rs`), so a change that moves them
fails a test.

## Development

```sh
cargo build --release
RAYON_NUM_THREADS=2 cargo test --release                       # unit and toy-game tests
RAYON_NUM_THREADS=2 cargo test --release -- --include-ignored  # plus the slow bench tests
cargo fmt --check
cargo clippy --release --all-targets -- -D warnings
```

Always test in release mode; debug builds are too slow for the solver
tests. See [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request.

## References

- Noam Brown and Tuomas Sandholm, "Solving Imperfect-Information Games via
  Discounted Regret Minimization", AAAI 2019.
- Noam Brown, Tuomas Sandholm and Brandon Amos, "Depth-Limited Solving for
  Imperfect-Information Games", NeurIPS 2018.
- Martin Zinkevich et al., "Regret Minimization in Games with Incomplete
  Information", NeurIPS 2007.
- Nick Abou Risk and Duane Szafron, "Using Counterfactual Regret
  Minimization to Create Competitive Multiplayer Poker Agents", AAMAS 2010.
- Michael Johanson, Kevin Waugh, Michael Bowling and Martin Zinkevich,
  "Accelerating Best Response Calculation in Large Extensive Games", IJCAI
  2011, for showdown values in one pass over hands sorted by strength.

- David Harville, "Assigning Probabilities to the Outcomes of Multi-Entry
  Competitions", Journal of the American Statistical Association 1973, for
  the Independent Chip Model.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in the work by you, as defined in the Apache-2.0
license, shall be dual licensed as above, without any additional terms or
conditions.
