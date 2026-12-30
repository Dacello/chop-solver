//! A no-limit hold'em solver: heads-up flop, turn and river spots, the
//! heads-up preflop game, and turn and river spots with three players.
//!
//! Give it a [`spot::Spot`] and [`solve::solve`] returns the strategies, EVs
//! and reach for the decisions asked for, with the solve's exploitability.
//! [`preflop::solve_preflop`] solves the preflop game where one player opens
//! and the other shoves or folds, [`preflop::deep::solve_deep`] the one where
//! the other may also call or 3-bet, with the values of the flops that
//! follow given, and [`equity::equities`] has the all-in equity of every pair
//! of hands. [`three::solve::solve_three`] solves a turn or river spot with
//! three players and reports what each could gain by changing their own play.
//! [`shove::solve_shove`] solves blind against blind, shove or fold, paid in
//! chips or in prize money.
//!
//! ```
//! use chop_solver::{solve::solve, spot::Spot};
//!
//! let spot: Spot = serde_json::from_str(r#"{
//!     "board": "Qs 9h 4d 2c 7s",
//!     "oop_range": "AQ,KQs,99", "ip_range": "QJs,TT,AJs",
//!     "pot": 10, "stack": 30,
//!     "river": {"bet": [66]},
//!     "target_exploitability": 0.5, "max_iterations": 1000,
//!     "lines": [[]]
//! }"#).unwrap();
//!
//! // `solve` runs on the current rayon pool; install one to cap threads.
//! let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
//! let solution = pool.install(|| solve(&spot)).unwrap();
//! assert_eq!(solution.nodes[0].line, Vec::<String>::new());
//! ```

pub mod cards;
pub mod cells;
pub mod equity;
pub mod eval;
pub mod icm;
mod lock;
pub mod preflop;
pub mod range;
pub mod shove;
pub mod solve;
pub mod spot;
pub mod three;
pub mod tree;
