//! Hands that get a value without being in the range.

use chop_solver::solve::{estimate, solve, RootValue, Solution};
use chop_solver::spot::Spot;
use serde_json::{json, Value};

/// The polarized river game: OOP holds the nuts or air in equal amounts, IP
/// a bluff catcher, and the only bet is the pot.
fn polarized(over: Value) -> Spot {
    let mut spot = json!({
        "board": "Kc Td 7h 4s 2c", "oop_range": "KhKs,3d3s", "ip_range": "QhQs",
        "pot": 10, "stack": 1000, "river": {"bet": [100], "allin": false},
        "target_exploitability": 0.01, "max_iterations": 20000,
        "root_values": true, "lines": [[], ["bet:10"]]
    });
    for (key, value) in over.as_object().unwrap() {
        spot[key] = value.clone();
    }
    serde_json::from_value(spot).unwrap()
}

fn solved(over: Value) -> Solution {
    solve(&polarized(over)).unwrap()
}

fn find<'a>(values: &'a [RootValue], cards: &str) -> &'a RootValue {
    values.iter().find(|v| v.cards == cards).unwrap()
}

#[test]
fn values_hands_outside_the_range() {
    let out = solved(json!({"value_hands": {"oop": "AhAs,5d5h", "ip": "JhJs,KhKs,6d6s"}}));
    let [oop, ip] = out.root_values.as_ref().unwrap();
    let ev = |values: &[RootValue], cards: &str| find(values, cards).ev.unwrap();
    // aces beat the bluff catcher as the nuts do, and fives lose to it
    assert!((ev(oop, "AsAh") - 15.0).abs() < 0.1, "{}", ev(oop, "AsAh"));
    assert!(ev(oop, "5h5d").abs() < 0.1, "{}", ev(oop, "5h5d"));
    // jacks and sixes catch bluffs as well as queens do
    let queens = ev(ip, "QsQh");
    for cards in ["JsJh", "6s6d"] {
        assert!((ev(ip, cards) - queens).abs() < 0.1, "{cards}: {}", ev(ip, cards));
    }
    // kings only ever meet the air: they win the pot, and a bet when it bluffs
    assert!((ev(ip, "KsKh") - 15.0).abs() < 0.2, "{}", ev(ip, "KsKh"));
    assert_eq!(find(ip, "JsJh").weight, 0.0);
}

#[test]
fn value_hands_leave_the_solve_alone() {
    let without = solved(json!({}));
    let with = solved(json!({"value_hands": {"ip": "JJ:0,QhQs,9c9d:0.3,Kc5c"}}));
    assert_eq!(with.exploitability_pct, without.exploitability_pct);
    assert_eq!(with.iterations, without.iterations);
    let nodes = |out: &Solution| serde_json::to_string(&out.nodes).unwrap();
    assert_eq!(nodes(&with), nodes(&without));
    let (a, b) = (without.root_values.unwrap(), with.root_values.unwrap());
    let text = |values: &[RootValue]| serde_json::to_string(values).unwrap();
    assert_eq!(text(&a[0]), text(&b[0]));
    // the range comes first, then the six jacks and one nine; the queens are
    // in the range already and the board holds a king
    assert_eq!(text(&a[1]), text(&b[1][..1]));
    assert_eq!(b[1].len(), 1 + 6 + 1);
}

/// The same in 16-bit storage, from a decision part-way through the street.
#[test]
fn values_hands_after_a_line_in_16_bits() {
    let facing_a_bet = |over: Value| {
        let mut spot = json!({"after": ["bet:10"], "storage": "i16", "lines": [[]]});
        for (key, value) in over.as_object().unwrap() {
            spot[key] = value.clone();
        }
        solved(spot)
    };
    let without = facing_a_bet(json!({}));
    let with = facing_a_bet(json!({"value_hands": {"ip": "JhJs,KhKs"}}));
    let nodes = |out: &Solution| serde_json::to_string(&out.nodes).unwrap();
    assert_eq!(nodes(&with), nodes(&without));
    assert_eq!(with.exploitability_pct, without.exploitability_pct);
    let ip = &with.root_values.as_ref().unwrap()[1];
    let ev = |cards: &str| find(ip, cards).ev.unwrap();
    assert!(
        (ev("JsJh") - ev("QsQh")).abs() < 0.1,
        "{} {}",
        ev("JsJh"),
        ev("QsQh")
    );
    // kings only ever meet the air, so calling wins the pot and the bet
    assert!((ev("KsKh") - 20.0).abs() < 0.1, "{}", ev("KsKh"));
}

/// The same on a turn spot whose suits are shared.
#[test]
fn value_hands_leave_a_turn_solve_alone() {
    let turn = |over: Value| {
        let mut spot = json!({
            "board": "Qs 9s 4h 2h", "oop_range": "AQ,KQs,99", "ip_range": "QJs,TT,AJs",
            "pot": 10, "stack": 30, "turn": {"bet": [66]}, "river": {"bet": [66]},
            "target_exploitability": 0, "max_iterations": 20, "root_values": true, "lines": [[]]
        });
        for (key, value) in over.as_object().unwrap() {
            spot[key] = value.clone();
        }
        solve(&serde_json::from_value(spot).unwrap()).unwrap()
    };
    let without = turn(json!({}));
    let with = turn(json!({"value_hands": {"oop": "76s,AA", "ip": "KK,54s"}}));
    assert_eq!(with.tree_nodes, without.tree_nodes);
    assert_eq!(with.exploitability_pct, without.exploitability_pct);
    let text = |values: &[RootValue]| serde_json::to_string(values).unwrap();
    let (a, b) = (without.root_values.unwrap(), with.root_values.unwrap());
    for (a, b) in a.iter().zip(&b) {
        assert_eq!(text(a), text(&b[..a.len()]));
        assert!(b[a.len()..].iter().all(|v| v.ev.is_some()));
    }
}

#[test]
fn a_value_hand_without_an_opponent_has_no_value() {
    let out = solved(json!({"oop_range": "KhKs", "value_hands": {"ip": "Kh5h"}}));
    assert_eq!(find(&out.root_values.unwrap()[1], "Kh5h").ev, None);
}

#[test]
fn estimates_count_value_hands() {
    let size = |over: Value| estimate(&polarized(over)).unwrap();
    let (without, with) = (size(json!({})), size(json!({"value_hands": {"oop": "AA,JJ,99"}})));
    assert!(with.total_mb > without.total_mb);
    assert_eq!(with.cells_mb, without.cells_mb);
    assert_eq!(with.tree_nodes, without.tree_nodes);
}

#[test]
fn refuses_value_hands_it_cannot_value() {
    let error = |over: Value| solve(&polarized(over)).unwrap_err();
    let hands = json!({"ip": "JJ"});
    assert!(error(json!({"value_hands": hands, "root_values": false})).contains("root_values"));
    let locks = json!([{"line": [], "strategy": {"check": 1}}]);
    assert!(error(json!({"value_hands": hands, "locks": locks})).contains("locks"));
    assert!(error(json!({"value_hands": {"ip": "ZZ"}})).contains("Z"));
}
