//! A heads-up no-limit hold'em solver for turn and river spots.
//!
//! Give it a [`spot::Spot`] and [`solve::solve`] returns the strategies, EVs
//! and reach for the decisions asked for, with the solve's exploitability.

pub mod cards;
pub mod eval;
pub mod range;
pub mod solve;
pub mod spot;
pub mod tree;
