//! Checks the solver against GTOpen on the 60 spots in `bench/spots/`: for one
//! hand per spot, how often we take GTOpen's most frequent action must be
//! within 0.15 of how often GTOpen takes it. River spots run by default; turn
//! spots are slow in a debug build and run with `--ignored`. The solves also
//! have to match `bench/results/`, bit for bit.

mod common;

use chop_solver::solve::{solve, NodeReport};
use chop_solver::spot::Spot;
use chop_solver::tree::Kind;
use common::Record;
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Deserialize)]
struct Reference {
    spot: String,
    hero: String,
    top: String,
    share: f32,
}

#[derive(Deserialize)]
struct References {
    spots: Vec<Reference>,
}

const BENCH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/bench");

/// Names an action the way the reference does: a bet by its nearest menu
/// fraction of the pot, and anything near the whole stack as all-in.
fn name(kind: Kind, amount: f32, pot: f32, stack: f32) -> String {
    match kind {
        Kind::Check => "check".into(),
        Kind::Fold => "fold".into(),
        Kind::Call => "call".into(),
        _ if kind == Kind::AllIn || amount >= 0.85 * stack => "all_in".into(),
        Kind::Raise => "raise".into(),
        _ => {
            let f = [0.33f32, 0.66, 1.25, 1.5, 2.0];
            let best = f
                .iter()
                .min_by(|a, b| (amount / pot - **a).abs().total_cmp(&(amount / pot - **b).abs()));
            format!("bet:{}", best.unwrap())
        }
    }
}

fn same_hand(a: &str, b: &str) -> bool {
    let (x, y) = (&a[..2], &a[2..]);
    (b.starts_with(x) && b.ends_with(y)) || (b.starts_with(y) && b.ends_with(x))
}

fn check(street: &str) {
    let refs: References =
        serde_json::from_str(&std::fs::read_to_string(format!("{BENCH}/gtopen.json")).unwrap()).unwrap();
    let mut misses = Vec::new();
    let mut record = Record::new(street);
    for r in refs.spots.iter().filter(|r| r.spot.contains(street)) {
        let spot: Spot =
            serde_json::from_str(&std::fs::read_to_string(format!("{BENCH}/spots/{}", r.spot)).unwrap())
                .unwrap();
        let out = solve(&spot).unwrap();
        record.add(&r.spot, &out);
        assert!(
            out.exploitability_pct <= spot.target_exploitability as f64 + 1e-6,
            "{}",
            r.spot
        );
        let node: &NodeReport = &out.nodes[0];
        let combo = node.combos.iter().find(|c| same_hand(&c.cards, &r.hero)).unwrap();
        let mut freq: HashMap<String, f32> = HashMap::new();
        for (a, f) in node.actions.iter().zip(&combo.strategy) {
            *freq
                .entry(name(a.kind, a.amount, spot.pot, spot.stack))
                .or_default() += f;
        }
        let ours = freq.get(&r.top).copied().unwrap_or(0.0);
        if (ours - r.share).abs() > 0.15 {
            misses.push(format!("{}: {} {} vs GTOpen {}", r.spot, r.top, ours, r.share));
        }
    }
    assert!(misses.is_empty(), "{misses:#?}");
    record.check();
}

#[test]
fn matches_gtopen_on_river_spots() {
    check("river");
}

#[test]
#[ignore]
fn matches_gtopen_on_turn_spots() {
    check("turn");
}
