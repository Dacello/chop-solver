# Changelog

## Unreleased

- `chop-solver shove` and `shove::solve_shove` solve blind against blind,
  shove or fold, with a stack for each player and antes. Results are worth
  chips, or prize money when the spot has `prizes`. The output reports what
  each player could gain by changing only their own play.
  Payouts where two places win the same or nearly the same, and prizes with
  both stacks over 40 big blinds, are refused for now.
- `icm::prize_money` gives each player's expected prize from the stacks.
- The EVs of actions in postflop spots move, heads-up and three-player. They
  now have the combo play as well as it can after the action. They used to
  have it play its average strategy, which is an even split where the combo
  never goes, so an action a combo almost never takes could look far too bad.
  Strategies, exploitability, reach, `root_values` and preflop results are
  unchanged.

## 0.7.0 (2026-12-26)

- Node locking: a heads-up spot takes `locks`, each fixing one player's
  strategy for some hands at one decision on any street of the spot. The
  solve finds the best play around them, and exploitability counts only the
  play a player can change. See `docs/node-locking.md`.
- `Spot` and `ThreeSpot` have a new `locks` field and `tree::Node::Decision`
  a new `lock` field, with `player` now a `u8`, so Rust code that builds or
  matches them needs a change. JSON inputs don't.
- Heads-up turn and flop solves are faster: the 20 bench turns take 13%
  less time on the same machine.
- Heads-up results for spots without locks, preflop results and three-player
  results are unchanged.

## 0.6.1 (2026-12-25)

- Three-player turn and river spots solve more than twice as fast. Their
  results move slightly, because sums are added up in a different order.
- Heads-up and preflop results are unchanged.
- The crate's homepage and the README point at https://chop.poker.

## 0.6.0 (2026-12-25)

Tagged but never published to crates.io. These changes first shipped there in
0.6.1.

- Three-player turn spots: a four-card board with a `turn` menu in a
  `chop-solver three` spot plays the turn, all 48 river cards and the river.
  `max_memory_mb` refuses a three-player spot that needs more memory, with a
  default of 1024 for turn spots.
- `ThreeSpot` has new fields and `three::Node` a new variant, so Rust code
  that builds or matches them needs a change. JSON inputs don't.
- Heads-up, preflop and three-player river results are unchanged.

## 0.5.2 (2026-12-20)

- `chop-solver preflop-deep` and `preflop::deep::solve_deep` solve the
  heads-up preflop game where the responder may fold, call, 3-bet to one
  size or go all in against an open, and the opener may fold, call or go
  all in over the 3-bet. The called open and the called 3-bet end in leaves
  whose values per hand the caller gives, in the convention of
  `root_values`. The output adds the weighted ranges that reach each leaf.
- Flop, turn, river, three-player and shove-or-fold results are unchanged.

## 0.5.1 (2026-12-19)

- Three-player river spots: `chop-solver three` and
  `three::solve::solve_three` take three ranges and a stack per player,
  build the betting tree with side pots, and report each player's
  best-response gain with the strategies and EVs. A three-player solve is
  not an unexploitable strategy; see the README.
- Heads-up results are unchanged.

## 0.5.0 (2026-12-19)

- `chop-solver preflop` and `preflop::solve_preflop` solve the heads-up
  preflop game where one player opens and the other shoves or folds, from
  blinds, an open size, a stack and optional ranges.
- `equity::equities` gives the preflop all-in equity of every pair of hands,
  from a table shipped with the crate.
- `"root_values": true` in a spot adds each combo's value at the start of
  the spot to the output, for both players. Without it the output is
  unchanged.
- `after` in a spot lists actions already taken on the street, and the tree
  starts at the decision they lead to. Spots without it solve as before.
- Flop, turn and river results are unchanged.

## 0.4.0 (2026-12-18)

- Flop spots: a three-card board with `flop`, `turn` and `river` menus deals
  every turn and river card, sharing subtrees between cards that differ by a
  suit swap. `flop_ip` gives the in-position player its own flop menu, and a
  turn menu's `donk` sizes apply when the out-of-position player leads into
  the flop's aggressor.
- `chop-solver estimate` and `solve::estimate` size a spot's tree, memory
  and time per iteration without building it.
- `max_memory_mb` now limits the whole tree (cells, nodes and showdown
  tables), not just regrets and strategy sums, so a spot near its limit may
  now be refused. Accepted spots solve exactly as before.

## 0.3.0 (2026-12-18)

- `raise_chips` in a bet menu adds raises to exact amounts in chips.
- Range shorthand: `22+`, `A2s+`, and spans such as `TT-77`, `KTo-K8o`,
  `K9s-K6s` and `AK-AQ`.
- `turn_ip` and `river_ip` give the in-position player its own menus, and a
  river menu's `donk` sizes apply when the out-of-position player leads into
  the turn's aggressor.
- `"storage": "i16"` keeps regrets and strategy sums in 16 bits, for
  a little over half the memory. The default stays `"f32"`, and its results are
  unchanged.
- `raise_x` raises to a multiple of the bet faced, and `bet_geometric` offers
  the bet that gets all in by the river at an even share of the pot.
- Percent `raise` sizes smaller than a min-raise are dropped unless they are
  all-in. This changes results for menus that had such sizes.

## 0.2.0 (2026-12-18)

- About 2.7x faster on deep-stacked turn spots.
- River cards that differ only by a suit swap the board and both ranges
  allow now share one subtree. `"isomorphism": false` turns this off.
- Strategy sums are discounted with gamma 3, which moves results slightly.
- Requires Rust 1.88.

## 0.1.0

- First release: DCFR turn and river solver with exact best response, JSON
  spots and solutions, and the `chop-solver` command-line tool.
