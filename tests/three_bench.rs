//! Solves the 20 three-player river spots in `bench/three/` and the three
//! turn spots there with the narrowest ranges. There is no outside reference for three players, so the checks are the ones a solve
//! can make of itself: it reaches its target, no player gains much alone,
//! the values add up to the pot, and a second starting point agrees. The
//! solves also have to match `bench/results/`, bit for bit.

mod common;

use chop_solver::three::solve::{solve_three, ThreeSolution};
use chop_solver::three::ThreeSpot;
use common::Record;
use serde_json::{json, Value};

const BENCH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/bench/three");

/// The turn spots solved here. The others take minutes each.
const TURNS: [usize; 3] = [8, 9, 11];

fn read(file: &str) -> Vec<Value> {
    serde_json::from_str(&std::fs::read_to_string(format!("{BENCH}/{file}")).unwrap()).unwrap()
}

fn spots() -> Vec<Value> {
    read("spots.json")
}

fn solved(spot: &Value, bets: &[u32], seed: Option<u64>) -> ThreeSolution {
    let mut spot = spot.clone();
    spot["river"] = json!({"bet": bets, "raise_x": [3]});
    spot["target_exploitability"] = json!(0.1);
    spot["max_iterations"] = json!(3000);
    spot["lines"] = json!([[], ["check"], ["check", "check"]]);
    spot["start_seed"] = json!(seed);
    let spot: ThreeSpot = serde_json::from_value(spot).unwrap();
    solve_three(&spot).unwrap()
}

/// Solves every `step`th spot.
fn check(name: &str, bets: &[u32], step: usize) {
    let mut record = Record::new(name);
    for (i, spot) in spots().iter().enumerate().step_by(step) {
        let out = solved(spot, bets, None);
        record.add(&i.to_string(), &out);
        let pot = spot["pot"].as_f64().unwrap();
        assert!(out.exploitability_pct <= 0.1, "spot {i}: {:?}", out.gains_pct);
        assert!(
            out.gains_pct.iter().all(|g| *g < 0.3),
            "spot {i}: {:?}",
            out.gains_pct
        );
        let total: f64 = out.values.iter().sum();
        assert!(
            (total - pot).abs() < 1e-3 * pot,
            "spot {i}: {:?} for a pot of {pot}",
            out.values
        );
    }
    record.check();
}

#[test]
#[ignore]
fn reaches_the_target_with_one_bet_size() {
    check("three_river_one_bet", &[66], 1);
}

#[test]
#[ignore]
fn reaches_the_target_with_five_bet_sizes() {
    check("three_river_five_bets", &[33, 66, 125, 150, 200], 2);
}

/// Over the reported decisions and weighted by reach: the share of hands
/// where two solves have the same top action or every frequency within five
/// points, and the mean of the largest frequency gap.
fn agreement(a: &ThreeSolution, b: &ThreeSolution) -> (f64, f64) {
    let (mut same, mut gaps, mut all) = (0.0f64, 0.0f64, 0.0f64);
    for (x, y) in a.nodes.iter().zip(&b.nodes) {
        for (p, q) in x.combos.iter().zip(&y.combos) {
            let top = |s: &[f32]| (0..s.len()).max_by(|i, j| s[*i].total_cmp(&s[*j]));
            let gap = p
                .strategy
                .iter()
                .zip(&q.strategy)
                .map(|(u, v)| (u - v).abs())
                .fold(0.0, f32::max);
            let weight = (p.reach * x.opponent_reach) as f64;
            all += weight;
            gaps += weight * gap as f64;
            if top(&p.strategy) == top(&q.strategy) || gap <= 0.05 {
                same += weight;
            }
        }
    }
    (same / all, gaps / all)
}

#[test]
#[ignore]
fn a_second_starting_point_agrees() {
    for (i, spot) in spots().iter().enumerate().take(8) {
        let (a, b) = (solved(spot, &[66], None), solved(spot, &[66], Some(427)));
        assert!(b.exploitability_pct <= 0.1, "spot {i}: {:?}", b.gains_pct);
        let (share, gap) = agreement(&a, &b);
        println!("spot {i}: same top action or within 5 points on {share:.3} of reach, mean gap {gap:.3}");
        assert!(
            share > 0.95 && gap < 0.05,
            "spot {i}: {share:.3} of reach, mean gap {gap:.3}"
        );
    }
}

/// One bet size on each street, to 0.3% of the pot.
fn solved_turn(spot: &Value, seed: Option<u64>) -> ThreeSolution {
    let mut spot = spot.clone();
    for street in ["turn", "river"] {
        spot[street] = json!({"bet": [66], "raise_x": [3], "allin": false});
    }
    spot["target_exploitability"] = json!(0.3);
    spot["max_iterations"] = json!(1000);
    let bet = format!("bet:{}", 0.66 * spot["pot"].as_f64().unwrap());
    spot["lines"] = json!([
        [],
        ["check"],
        ["check", "check"],
        [bet],
        [bet, "call"],
        ["check", "check", bet]
    ]);
    spot["start_seed"] = json!(seed);
    let spot: ThreeSpot = serde_json::from_value(spot).unwrap();
    solve_three(&spot).unwrap()
}

#[test]
#[ignore]
fn turns_reach_the_target_and_a_second_starting_point_agrees() {
    let spots = read("turn_spots.json");
    let mut record = Record::new("three_turn");
    for i in TURNS {
        let (a, b) = (solved_turn(&spots[i], None), solved_turn(&spots[i], Some(427)));
        record.add(&i.to_string(), &a);
        for out in [&a, &b] {
            assert!(out.exploitability_pct <= 0.3, "turn {i}: {:?}", out.gains_pct);
            assert!(
                out.gains_pct.iter().all(|g| *g < 0.5),
                "turn {i}: {:?}",
                out.gains_pct
            );
            let pot = spots[i]["pot"].as_f64().unwrap();
            let total: f64 = out.values.iter().sum();
            assert!((total - pot).abs() < 1e-3 * pot, "turn {i}: {:?}", out.values);
        }
        let pot = spots[i]["pot"].as_f64().unwrap();
        for (x, y) in a.values.iter().zip(&b.values) {
            assert!(
                (x - y).abs() < 2e-3 * pot,
                "turn {i}: {:?} vs {:?}",
                a.values,
                b.values
            );
        }
        let (share, gap) = agreement(&a, &b);
        println!("turn {i}: same top action or within 5 points on {share:.3} of reach, mean gap {gap:.3}");
        assert!(
            share > 0.95 && gap < 0.05,
            "turn {i}: {share:.3} of reach, mean gap {gap:.3}"
        );
    }
    record.check();
}
