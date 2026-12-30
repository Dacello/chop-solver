//! What a solve is asked to do, as read from JSON.

use serde::Deserialize;
use std::collections::BTreeMap;

use crate::cells::Storage;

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
    /// On the turn of a flop spot or the river of a flop or turn spot, bets
    /// as a percent of the pot for the out-of-position player leading into
    /// the last street's last aggressor, in place of `bet`.
    #[serde(default)]
    pub donk: Option<Vec<f32>>,
    /// Extra raises in chips, each the amount raised to on this street, like
    /// the exact raise a player faced.
    #[serde(default)]
    pub raise_chips: Vec<f32>,
    /// Raises as a multiple of the opponent's bet or raise: 2.5 raises to
    /// 2.5 times what the opponent has put in on this street.
    #[serde(default)]
    pub raise_x: Vec<f32>,
    /// Whether to offer the bet that, made at the same share of the pot on
    /// every street left, puts the shorter stack all in by the river.
    #[serde(default)]
    pub bet_geometric: bool,
    /// Whether an all-in is always offered.
    #[serde(default = "yes")]
    pub allin: bool,
}

pub(crate) fn yes() -> bool {
    true
}

pub(crate) fn default_threshold() -> f32 {
    0.95
}

pub(crate) fn default_raise_cap() -> u32 {
    3
}

pub(crate) fn default_threads() -> usize {
    2
}

fn default_memory() -> usize {
    1024
}

/// Largest pot or stack accepted, in chips.
pub(crate) const MAX_CHIPS: f32 = 1e7;
const MAX_SIZES: usize = 10;
pub(crate) const MAX_RAISE_CAP: u32 = 8;
pub(crate) const MAX_ITERATIONS: u32 = 100_000;
pub(crate) const MAX_LINES: usize = 64;
const MAX_LOCKS: usize = 64;
/// Steps a lock's line may have, cards included.
const MAX_LOCK_STEPS: usize = 48;

impl Menu {
    pub(crate) fn validate(&self, street: &str) -> Result<(), String> {
        if self.bet.len() + self.bet_chips.len() > MAX_SIZES
            || self.raise.len() + self.raise_x.len() + self.raise_chips.len() > MAX_SIZES
        {
            return Err(format!(
                "the {street} menu has more than {MAX_SIZES} sizes of one kind"
            ));
        }
        if self
            .donk
            .as_ref()
            .is_some_and(|d| d.len() + self.bet_chips.len() > MAX_SIZES)
        {
            return Err(format!(
                "the {street} menu has more than {MAX_SIZES} sizes of one kind"
            ));
        }
        let percents = self
            .bet
            .iter()
            .chain(&self.raise)
            .chain(self.donk.iter().flatten());
        if percents.clone().any(|p| !p.is_finite() || *p < 1.0) {
            return Err(format!(
                "{street} bet, raise and donk sizes must be at least 1 (percent of the pot)"
            ));
        }
        if self.bet_chips.iter().any(|c| !c.is_finite() || *c <= 0.0) {
            return Err(format!("{street} bet_chips must be positive"));
        }
        if self.raise_chips.iter().any(|c| !c.is_finite() || *c <= 0.0) {
            return Err(format!("{street} raise_chips must be positive"));
        }
        if self.raise_x.iter().any(|x| !x.is_finite() || *x <= 1.0) {
            return Err(format!("{street} raise_x multiples must be more than 1"));
        }
        Ok(())
    }
}

impl Spot {
    /// Rejects input that is malformed or would build an unreasonable tree.
    pub fn validate(&self) -> Result<(), String> {
        if !(self.pot.is_finite() && self.pot > 0.0 && self.pot <= MAX_CHIPS) {
            return Err(format!("pot must be positive and at most {MAX_CHIPS}"));
        }
        if !(self.stack.is_finite() && self.stack >= 0.0 && self.stack <= MAX_CHIPS) {
            return Err(format!("stack must be between 0 and {MAX_CHIPS}"));
        }
        if let Some(flop) = &self.flop {
            flop.validate("flop")?;
        }
        if let Some(turn) = &self.turn {
            turn.validate("turn")?;
        }
        self.river.validate("river")?;
        if let Some(menu) = &self.flop_ip {
            if self.flop.is_none() {
                return Err("flop_ip needs a flop menu".into());
            }
            menu.validate("flop_ip")?;
        }
        if let Some(menu) = &self.turn_ip {
            if self.turn.is_none() {
                return Err("turn_ip needs a turn menu".into());
            }
            menu.validate("turn_ip")?;
        }
        if let Some(menu) = &self.river_ip {
            menu.validate("river_ip")?;
        }
        let donks = [
            ("flop", self.flop.as_ref()),
            ("flop_ip", self.flop_ip.as_ref()),
            ("turn_ip", self.turn_ip.as_ref()),
            ("river_ip", self.river_ip.as_ref()),
        ];
        if let Some((street, _)) = donks.iter().find(|(_, m)| m.is_some_and(|m| m.donk.is_some())) {
            return Err(format!("donk sizes go in the turn or river menu, not {street}"));
        }
        if !(self.allin_threshold > 0.0 && self.allin_threshold <= 1.0) {
            return Err("allin_threshold must be in (0, 1]".into());
        }
        if self.raise_cap > MAX_RAISE_CAP {
            return Err(format!("raise_cap must be at most {MAX_RAISE_CAP}"));
        }
        if !(self.target_exploitability.is_finite() && self.target_exploitability >= 0.0) {
            return Err("target_exploitability must be a non-negative number".into());
        }
        if self.max_iterations == 0 || self.max_iterations > MAX_ITERATIONS {
            return Err(format!("max_iterations must be between 1 and {MAX_ITERATIONS}"));
        }
        if self.max_seconds.is_some_and(|s| !(s.is_finite() && s > 0.0)) {
            return Err("max_seconds must be positive".into());
        }
        if self.lines.len() > MAX_LINES {
            return Err(format!("at most {MAX_LINES} lines"));
        }
        if self.locks.len() > MAX_LOCKS {
            return Err(format!("at most {MAX_LOCKS} locks"));
        }
        for (i, lock) in self.locks.iter().enumerate() {
            lock.validate().map_err(|e| crate::lock::named(i, &e))?;
        }
        if self.value_hands.is_some() {
            if !self.root_values {
                return Err("value_hands needs root_values".into());
            }
            if !self.locks.is_empty() {
                return Err("value_hands and locks can't be used together".into());
            }
        }
        crate::tree::check_after(self)?;
        Ok(())
    }
}

/// One player's play fixed for some hands at one decision.
#[derive(Debug, Clone, Deserialize)]
pub struct Lock {
    /// The decision, as a line of actions from the root like an entry in
    /// `lines`. Past the spot's street it has a step for each card dealt: a
    /// card such as "Kh", or "*" for every card.
    pub line: Vec<String>,
    /// The hands locked, as a range without weights. Without it, every hand
    /// in the range of the player who acts there.
    #[serde(default)]
    pub hands: Option<String>,
    /// How often the locked hands take each action, keyed by a step such as
    /// "check" or "bet:6.6". Actions left out get zero.
    pub strategy: BTreeMap<String, f32>,
}

impl Lock {
    fn validate(&self) -> Result<(), String> {
        if self.line.len() > MAX_LOCK_STEPS {
            return Err(format!("its line takes at most {MAX_LOCK_STEPS} steps"));
        }
        if self.strategy.len() > 2 * MAX_SIZES + 4 {
            return Err("strategy names more actions than a decision can offer".into());
        }
        if self.strategy.values().any(|f| !(f.is_finite() && *f >= 0.0)) {
            return Err("strategy frequencies must be zero or more".into());
        }
        let total: f32 = self.strategy.values().sum();
        if (total - 1.0).abs() > 1e-3 {
            return Err(format!("strategy frequencies add up to {total}, not 1"));
        }
        Ok(())
    }
}

/// Hands outside each player's range to give a value. They are never dealt.
/// The value is a best response, which can be much too high for a hand whose
/// best line the range rarely takes.
/// Weights are ignored. A hand without its other suits can stop suits from
/// being shared, which makes the tree larger.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValueHands {
    #[serde(default)]
    pub oop: Option<String>,
    #[serde(default)]
    pub ip: Option<String>,
}

/// A heads-up spot at the start of the flop, the turn or the river. The out-of-position
/// player acts first. Amounts are in chips (any unit, usually big blinds).
#[derive(Debug, Clone, Deserialize)]
pub struct Spot {
    /// Three cards for a flop spot, four for a turn spot, five for a river
    /// spot.
    pub board: String,
    pub oop_range: String,
    pub ip_range: String,
    /// The pot at the start of the street.
    pub pot: f32,
    /// Chips each player has behind at the start of the street.
    pub stack: f32,
    /// Sizes on the flop. Required for a flop spot.
    pub flop: Option<Menu>,
    /// Sizes on the turn. Required for a flop or turn spot.
    pub turn: Option<Menu>,
    pub river: Menu,
    /// The in-position player's flop sizes, when they differ from `flop`.
    #[serde(default)]
    pub flop_ip: Option<Menu>,
    /// The in-position player's turn sizes, when they differ from `turn`.
    #[serde(default)]
    pub turn_ip: Option<Menu>,
    /// The in-position player's river sizes, when they differ from `river`.
    #[serde(default)]
    pub river_ip: Option<Menu>,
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
    /// Stop after this many seconds even if the target isn't reached.
    #[serde(default)]
    pub max_seconds: Option<f64>,
    /// Refuse a spot whose tree, regrets, strategy sums and showdown tables
    /// would need more memory.
    #[serde(default = "default_memory")]
    pub max_memory_mb: usize,
    /// Whether river cards that differ only by a swap of two suits, which
    /// the board and both ranges allow, share one subtree.
    #[serde(default = "yes")]
    pub isomorphism: bool,
    /// How regrets and strategy sums are stored.
    #[serde(default)]
    pub storage: Storage,
    /// Actions already taken on the spot's street, such as ["check",
    /// "bet:6.6"]. The tree starts at the decision they lead to, with their
    /// chips in the pot, and the ranges are the ones that arrive there.
    #[serde(default)]
    pub after: Vec<String>,
    /// Decision nodes to report, each a line of actions from the root such as
    /// ["check", "bet:12.5"]. A sized step picks the nearest amount.
    #[serde(default)]
    pub lines: Vec<Vec<String>>,
    /// Whether to report every combo's value at the start of the spot, for
    /// both players.
    #[serde(default)]
    pub root_values: bool,
    /// Hands to report in `root_values` although they aren't in the range.
    #[serde(default)]
    pub value_hands: Option<ValueHands>,
    /// Decisions where one player's play is fixed for some hands. The solve
    /// finds the best play around them.
    #[serde(default)]
    pub locks: Vec<Lock>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(river: &str) -> Spot {
        serde_json::from_str(&format!(
            r#"{{"board":"Ah Kd 7c 2s 3h","oop_range":"QQ","ip_range":"JJ","pot":10,"stack":100,
                "river":{river},"target_exploitability":0.1,"max_iterations":10}}"#
        ))
        .unwrap()
    }

    #[test]
    fn raise_chips_must_be_positive() {
        assert!(spot(r#"{"bet":[50],"raise_chips":[20]}"#).validate().is_ok());
        assert!(spot(r#"{"bet":[50],"raise_chips":[0]}"#).validate().is_err());
        assert!(spot(r#"{"bet":[50],"raise_chips":[-5]}"#).validate().is_err());
    }

    #[test]
    fn raise_and_raise_chips_share_the_size_limit() {
        let ok = r#"{"bet":[50],"raise":[100,200,300,400,500],"raise_chips":[1,2,3,4,5]}"#;
        let over = r#"{"bet":[50],"raise":[100,200,300,400,500],"raise_chips":[1,2,3,4,5,6]}"#;
        assert!(spot(ok).validate().is_ok());
        assert!(spot(over).validate().is_err());
    }

    #[test]
    fn raise_x_must_be_more_than_one() {
        assert!(spot(r#"{"bet":[50],"raise_x":[2.5]}"#).validate().is_ok());
        assert!(spot(r#"{"bet":[50],"raise_x":[1]}"#).validate().is_err());
        assert!(spot(r#"{"bet":[50],"raise_x":[0.5]}"#).validate().is_err());
        let mut nan = spot(r#"{"bet":[50]}"#);
        nan.river.raise_x = vec![f32::NAN];
        assert!(nan.validate().is_err());
    }

    #[test]
    fn raise_x_shares_the_raise_size_limit() {
        let over = r#"{"bet":[50],"raise":[100,200,300],"raise_x":[2,3,4],"raise_chips":[1,2,3,4,5]}"#;
        assert!(spot(over).validate().is_err());
    }
}
