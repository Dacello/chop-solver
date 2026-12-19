//! What a solve is asked to do, as read from JSON.

use serde::Deserialize;

/// Bet sizes for one street.
#[derive(Debug, Clone, Deserialize)]
pub struct Menu {
    /// Bets as a percent of the pot.
    pub bet: Vec<f32>,
    /// Extra bets in chips, for a size that isn't a round percent, like the
    /// exact bet a player faced.
    #[serde(default)]
    pub bet_chips: Vec<f32>,
    /// Raises as a percent of the pot after calling.
    #[serde(default)]
    pub raise: Vec<f32>,
    /// Whether an all-in is always offered.
    #[serde(default = "yes")]
    pub allin: bool,
}

fn yes() -> bool {
    true
}

fn default_threshold() -> f32 {
    0.95
}

fn default_raise_cap() -> u32 {
    3
}

fn default_threads() -> usize {
    2
}

/// A heads-up spot at the start of the turn or the river. The out-of-position
/// player acts first. Amounts are in chips (any unit, usually big blinds).
#[derive(Debug, Clone, Deserialize)]
pub struct Spot {
    /// Four cards for a turn spot, five for a river spot.
    pub board: String,
    pub oop_range: String,
    pub ip_range: String,
    /// The pot at the start of the street.
    pub pot: f32,
    /// Chips each player has behind at the start of the street.
    pub stack: f32,
    /// Sizes on the turn. Required for a turn spot.
    pub turn: Option<Menu>,
    pub river: Menu,
    /// A bet or raise that would put in at least this share of the chips the
    /// player has behind becomes an all-in.
    #[serde(default = "default_threshold")]
    pub allin_threshold: f32,
    /// Raises allowed per street, not counting the first bet.
    #[serde(default = "default_raise_cap")]
    pub raise_cap: u32,
    /// Stop once exploitability is at or under this percent of the pot.
    pub target_exploitability: f32,
    pub max_iterations: u32,
    #[serde(default = "default_threads")]
    pub threads: usize,
    /// Decision nodes to report, each a line of actions from the root such as
    /// ["check", "bet:12.5"]. A sized step picks the nearest amount.
    #[serde(default)]
    pub lines: Vec<Vec<String>>,
}
