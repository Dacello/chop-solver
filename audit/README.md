# Solver audit, December 2026

How chop-solver compares with other heads-up postflop solvers, in general and
not for one app's spots: accuracy, speed, memory and features.

## Method

`audit/spots.json` holds eleven turn and river spots built by
`make_spots.py`: single-raised, 3-bet and 4-bet pots, dry, wet, monotone and
paired boards, 100bb and 200bb deep, three or four bet sizes, and three kinds
of node (first to act, in position after a check, facing a 75% bet). Ranges
run up to about 550 combos a side and include partial weights. Every solver
gets the same expanded ranges and the same menu.

The `Solver audit` workflow solves them with chop-solver, GTOpen
(`6fb2830`, Apache-2.0) and ucsandman/postflop (`5fc7ee3`, MIT) on
ubuntu-24.04 runners (2 vCPU), one solve at a time with 2 threads, to 0.3% of
the pot on the turn and 0.1% on the river, each by its own best response.
For ten hero combos per spot it compares the strategies by total variation
distance (0 is identical, 1 is disjoint). The run below is
[50425252841](https://github.com/Dacello/chop-solver/actions/runs/50425252841).

b-inary's postflop-solver and TexasSolver are AGPL and were left out; Pio,
GTO+ and the cloud solvers aren't available to run.

## Results

| Spot | Solver | Time | Iterations | Exploitability | Peak MB | Distance to ours | Same top as ours | Distance to GTOpen |
|---|---|---|---|---|---|---|---|---|
| srp-turn-dry | ours | 21.62s | 354 | 0.286% | 55 |  |  | 0.008 |
| srp-turn-dry | gtopen | 22.12s | 350 | 0.293% | 67 | 0.008 | 10/10 |  |
| srp-turn-dry | postflop | 61.12s | 500 | 0.291% | 79 | 0.021 | 10/10 | 0.026 |
| srp-turn-dry-vs-check | ours | 21.60s | 354 | 0.286% | 55 |  |  | 0.011 |
| srp-turn-dry-vs-check | gtopen | 21.93s | 350 | 0.293% | 66 | 0.011 | 10/10 |  |
| srp-turn-dry-vs-check | postflop | 60.70s | 500 | 0.291% | 323 | 0.023 | 10/10 | 0.029 |
| srp-turn-wet-4sizes | ours | 27.54s | 369 | 0.287% | 65 |  |  | 0.011 |
| srp-turn-wet-4sizes | gtopen | 25.82s | 340 | 0.299% | 73 | 0.011 | 9/10 |  |
| srp-turn-wet-4sizes | postflop | 72.73s | 500 | 0.282% | 324 | 0.043 | 10/10 | 0.051 |
| srp-turn-deep-200bb | ours | 97.16s | 727 | 0.294% | 120 |  |  | 0.019 |
| srp-turn-deep-200bb | gtopen | 68.57s | 690 | 0.293% | 103 | 0.019 | 10/10 |  |
| srp-turn-deep-200bb | postflop | 261.93s | 1000 | 0.262% | 388 | 0.031 | 10/10 | 0.045 |
| 3bp-turn | ours | 0.80s | 120 | 0.260% | 15 |  |  | 0.027 |
| 3bp-turn | gtopen | 0.99s | 140 | 0.268% | 35 | 0.027 | 10/10 |  |
| 3bp-turn | postflop | 2.65s | 200 | 0.226% | 723 | 0.082 | 10/10 | 0.059 |
| 3bp-turn-vs-check | ours | 0.80s | 120 | 0.260% | 15 |  |  | 0.022 |
| 3bp-turn-vs-check | gtopen | 1.00s | 140 | 0.268% | 35 | 0.022 | 10/10 |  |
| 3bp-turn-vs-check | postflop | 2.64s | 200 | 0.226% | 723 | 0.046 | 9/10 | 0.055 |
| srp-river-dry | ours | 0.07s | 312 | 0.097% | 15 |  |  | 0.002 |
| srp-river-dry | gtopen | 0.08s | 310 | 0.099% | 27 | 0.002 | 10/10 |  |
| srp-river-dry | postflop | 0.27s | 500 | 0.074% | 723 | 0.039 | 10/10 | 0.041 |
| srp-river-facing-75 | ours | 0.07s | 312 | 0.097% | 15 |  |  | 0.017 |
| srp-river-facing-75 | gtopen | 0.08s | 310 | 0.099% | 27 | 0.017 | 10/10 |  |
| srp-river-facing-75 | postflop | 0.26s | 500 | 0.074% | 723 | 0.373 | 6/10 | 0.366 |
| srp-river-monotone | ours | 0.07s | 336 | 0.096% | 15 |  |  | 0.003 |
| srp-river-monotone | gtopen | 0.08s | 340 | 0.099% | 27 | 0.003 | 10/10 |  |
| srp-river-monotone | postflop | 0.28s | 600 | 0.081% | 723 | 0.035 | 10/10 | 0.033 |
| 3bp-river-paired | ours | 0.00s | 120 | 0.092% | 15 |  |  | 0.000 |
| 3bp-river-paired | gtopen | 0.00s | 120 | 0.091% | 23 | 0.000 | 10/10 |  |
| 3bp-river-paired | postflop | 0.01s | 200 | 0.071% | 723 | 0.072 | 10/10 | 0.072 |
| 4bp-river-low-spr | ours | 0.00s | 87 | 0.100% | 15 |  |  | 0.013 |
| 4bp-river-low-spr | gtopen | 0.00s | 80 | 0.095% | 23 | 0.013 | 10/10 |  |
| 4bp-river-low-spr | postflop | 0.00s | 200 | 0.036% | 723 | 0.099 | 10/10 | 0.105 |

| Solver | Turn median | Turn max | River median | River max | Peak MB max | Mean distance to ours |
|---|---|---|---|---|---|---|
| ours | 21.61s | 97.16s | 0.07s | 0.07s | 120 | 0.000 |
| gtopen | 22.03s | 68.57s | 0.08s | 0.08s | 103 | 0.012 |
| postflop | 60.91s | 261.93s | 0.26s | 0.28s | 723 | 0.079 |

- **Accuracy.** chop-solver and GTOpen, two independent implementations,
  agree on 109 of 110 top actions, with a mean distance of 0.012. On the
  river they're nearly identical (0.000 to 0.017). Both reach their targets
  on every spot.
- **Speed.** On par with GTOpen: the 100bb turn spots take 22s to 28s on
  either, 3-bet pots and rivers are slightly faster on ours. The 200bb turn
  spot is our weak point: 97s against 69s, about 35% slower per iteration.
  ucsandman/postflop is about 3x slower than both.
- **Memory.** 15MB to 120MB, the lowest of the three on all but the deep
  spot.
- **postflop disagrees** with both of the others facing a bet (distance
  0.37), so it most likely sizes raises differently, not a problem in either
  of the other two.

## Features against the field

From the solvers' docs and source (PioSOLVER, GTO+, b-inary
postflop-solver, TexasSolver, GTOpen, ucsandman/postflop, MonkerSolver, GTO
Wizard). Ordered by how standard each is.

| Feature | Field | chop-solver |
|---|---|---|
| Flop solving | every serious solver | no: turn and river only |
| Suit isomorphism | Pio, b-inary, TexasSolver | no |
| Node locking | Pio, GTO+, b-inary, GTOpen, postflop, GTO Wizard | no |
| Per-player, per-street menus with donk bets | all | one menu per street for both players |
| Raise sizes as a multiple of the bet, geometric sizes | b-inary, GTOpen, Pio | percent of pot only |
| Range shorthand (`22+`, `A2s+`, `KTo-K8o`) | all | no |
| Add, remove and force lines | Pio, b-inary | no |
| EV and equity per hand and action | all | EV per action at reported nodes; no equity |
| Rake (percent with cap) | b-inary, GTOpen, Pio | no |
| 16-bit storage, memory estimate before solving | b-inary, postflop, Pio, GTO+ | budget refuses big trees; no compression |
| Save and load solutions | all | no |
| Exploitability by exact best response | b-inary, GTOpen, postflop | yes |
| Deadline, input validation, memory budget | rarely documented | yes |
| Preflop, multiway, ICM, GPU | some | no |

## Verdict

For what it does, solving heads-up turn and river spots to a target
exploitability, chop-solver is as accurate as GTOpen, as fast on typical
spots, lighter on memory, and about 3x faster than the other permissive Rust
solver. It is not yet a general-purpose solver: it lacks flop solving,
isomorphism and node locking, and its tree options are narrower than every
other tool's. The follow-ups below, in order, close that gap; flop solving
needs isomorphism and compression to be practical, so those come first.

1. Range shorthand and per-player menus with donk bets, raise multiples and
   geometric sizes (small, and they unblock standard benchmark spots).
2. Skip subtrees no one reaches during training, and reuse buffers, to close
   the deep-stack gap.
3. Suit isomorphism and 16-bit storage.
4. Flop solving.
5. Node locking, rake, equity output, and save and load.
