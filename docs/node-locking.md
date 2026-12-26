# Node locking

A lock fixes how one player plays some hands at one decision. The solve then
finds the other player's best play against that, and the locked player's best
play everywhere the lock doesn't reach. It answers questions like "how should
I play the river against someone who never bluffs it?".

Locks are for heads-up flop, turn and river spots. A spot without locks
solves exactly as it did before locks existed, bit for bit.

## Input

`locks` is a list on the spot. Each lock has a line, a strategy and,
optionally, the hands it covers:

```json
"locks": [
  {"line": ["check"], "hands": "7s6s,A5s", "strategy": {"check": 1}},
  {"line": ["bet:6.6"], "strategy": {"fold": 0.7, "call": 0.3}}
]
```

- `line` names a decision the way an entry in `lines` does, from the
  decision the spot starts at (after `after`, if the spot has one). The
  player who acts there is the one locked.
- `strategy` gives how often the locked hands take each action. Keys are
  steps as in `lines`: `check`, `call`, `fold`, `allin`, `bet:X` and
  `raise:X`, where `X` picks the nearest size offered. Actions left out get
  zero. The frequencies must add up to 1, and two keys may not pick the same
  action.
- `hands` is a range without weights, such as `"AKs,QhJh,77"`. Without it
  the lock covers every hand in the player's range. Hands that aren't in the
  player's range are skipped, but a lock that covers none of the range is an
  error.

A lock holds whole strategies only: a locked hand takes its actions at the
frequencies given and has no choice left at that decision.

When two locks cover the same hand at the same decision, the later one in
the list wins.

A spot takes at most 64 locks.

## Lines past the spot's street

A lock's line may go on to later streets, which an entry in `lines` can't.
Where a card is dealt the line has a step for it: a card such as `"Kh"`, or
`"*"` for every card.

```json
{"line": ["check", "check", "*", "bet:10"], "hands": "QJs", "strategy": {"fold": 1}}
```

On a turn spot that is: after the turn checks through, on any river, facing a
bet of 10, the in-position player folds queen-jack suited. With `"2c"` in
place of `"*"` the lock holds on the two of clubs only.

A `"*"` lock is one lock per card, so a later lock that names a card
overrides it there for the hands they share.

Hands that hold a dealt card never arrive at the decision, so a lock that
covers them does nothing for them.

## Suit isomorphism

With `isomorphism` on, cards that differ only by a swap of two suits share a
subtree when the swap leaves the board and both ranges as they are. A lock
can break that symmetry: locking `AhKh` and not `AsKs` makes hearts and
spades play differently.

So a suit swap is used only if it also leaves every lock as it is: the swap
maps the lock's hands onto themselves, and every card named in its line stays
the same card. Other swaps are dropped for the spot, which costs time and
memory but never accuracy. A lock over all hands, or over whole classes such
as `AKs`, with `"*"` for its cards keeps every swap.

## Training

At a locked decision the locked hands play the lock's strategy on every
iteration, and their regrets are not used. Hands the lock doesn't cover
train as usual at the same decision. Values flow through locked hands like
through any others, so both players adapt to the lock everywhere else in the
tree.

A locked hand's reported strategy is exactly the lock's, also when the hand
never reaches the decision.

## What exploitability means with locks

Without locks, `exploitability_pct` is the mean of what each player would
gain by switching to their best reply to the other's solved strategy.

With locks the best reply keeps the player's own locks: locked hands still
play the lock at locked decisions, and everything else is free. So the
figure is the mean of what each player would gain by changing the play that
is theirs to change. `target_exploitability` stops the solve on that figure.

- For the player who isn't locked it means what it always did: their play
  is within the target of the best reply to the opponent as solved, locks
  included.
- For the locked player it says the rest of their play is within the target
  of the best they can do while keeping the lock.
- It doesn't say what the lock costs. For that, solve the spot with and
  without the locks and compare `root_values`.

The locked game is still zero-sum, so the players' values still add up to
the pot.

## Output

The output has the same fields. Reported strategies and EVs at and below a
locked decision are for the locked game.

## Three-player spots

`chop-solver three` refuses a spot with `locks`.

## Not included

- Locks that only rule actions out for a hand ("never raises with these")
  while leaving it to choose among the rest.
- Locks on preflop spots.
- Reporting decisions past the spot's own street.
