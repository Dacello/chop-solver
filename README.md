# chop-solver

A heads-up no-limit hold'em solver for turn and river spots, using
Discounted CFR (Brown and Sandholm 2019) with an exact best response for
exploitability.

It takes poker inputs only: a board, two weighted ranges, the pot, the
effective stack, a bet menu and a stop rule. It returns strategies,
per-action EVs, reach and exploitability for the nodes asked for.

Status: not started. The design and the measurements behind it are in
ADR 014 of the Chop repo; the engine starts from the spike prototype
measured there.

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
