//! Solves one small spot of each kind for a fixed number of iterations and
//! compares it with `bench/results/small.txt`. `tests/bench.rs` and
//! `tests/three_bench.rs` do the same for the spots they solve.

mod common;

use chop_solver::preflop::deep::{solve_deep, DeepSpot};
use chop_solver::preflop::{solve_preflop, PreflopSpot};
use chop_solver::shove::{solve_shove, ShoveSpot};
use chop_solver::solve::{solve, Solution};
use chop_solver::three::solve::{solve_three, ThreeSolution};
use chop_solver::three::ThreeSpot;
use common::Record;
use serde_json::{json, Value};

/// The spot with the fields of `over` put in.
fn with(mut spot: Value, over: Value) -> Value {
    for (key, value) in over.as_object().unwrap() {
        spot[key] = value.clone();
    }
    spot
}

fn heads_up(spot: Value) -> Solution {
    solve(&serde_json::from_value(spot).unwrap()).unwrap()
}

fn three(spot: Value) -> ThreeSolution {
    let spot: ThreeSpot = serde_json::from_value(spot).unwrap();
    solve_three(&spot).unwrap()
}

#[test]
fn small_solves_match_their_record() {
    let mut record = Record::new("small");
    let menu = json!({"bet": [50], "raise": [100]});
    let menus = |board: &str| {
        let mut menus = json!({"river": menu});
        if board.len() < 14 {
            menus["turn"] = menu.clone();
        }
        if board.len() < 11 {
            menus["flop"] = menu.clone();
        }
        menus
    };
    let postflop = |board: &str| {
        let spot = json!({
            "board": board, "oop_range": "AA,77,KQs,A5s,T9s:0.5", "ip_range": "QQ,KJs:0.4,65s,A9o",
            "pot": 10, "stack": 40,
            "target_exploitability": 0, "max_iterations": 40, "root_values": true,
            "lines": [[], ["check"], ["bet:5"]]
        });
        with(spot, menus(board))
    };
    // hearts and spades swap here, and clubs and diamonds
    let turn = postflop("Ks 7s 2h 8h");
    record.add("flop", &heads_up(postflop("Ks 7s 2d")));
    record.add("turn", &heads_up(turn.clone()));
    record.add(
        "turn_16_bit",
        &heads_up(with(turn.clone(), json!({"storage": "i16"}))),
    );
    record.add(
        "turn_unshared",
        &heads_up(with(turn.clone(), json!({"isomorphism": false}))),
    );
    record.add(
        "turn_after_a_bet",
        &heads_up(with(turn.clone(), json!({"after": ["bet:5"], "lines": [[]]}))),
    );
    let lock = json!([{"line": ["check", "check", "*", "bet:5"], "strategy": {"fold": 1}}]);
    record.add("turn_locked", &heads_up(with(turn, json!({"locks": lock}))));
    record.add("river", &heads_up(postflop("Ks 7s 2d 8c 3h")));

    let sides = json!({
        "ranges": ["AA,77,KQs", "QQ,KJs:0.4,A9o", "JJ,98s,AKo"],
        "pot": 12, "stacks": [40, 25, 60],
        "target_exploitability": 0, "max_iterations": 20,
        "lines": [[], ["check"], ["check", "check"]]
    });
    for (name, board) in [("three_turn", "Ks 7s 2d 8c"), ("three_river", "Ks 7s 2d 8c 3h")] {
        let spot = with(with(sides.clone(), menus(board)), json!({"board": board}));
        record.add(name, &three(spot));
    }

    let preflop = json!({
        "stack": 20, "responder_posted": 1, "dead": 0.5, "open": 2,
        "opener_range": "22+,A2s+,K9s+,QTs+,A8o+,KTo+", "opener_may_fold": false,
        "target_exploitability": 0, "max_iterations": 100
    });
    let spot: PreflopSpot = serde_json::from_value(preflop.clone()).unwrap();
    record.add("preflop", &solve_preflop(&spot).unwrap());

    let hands = |evs: [f32; 3]| json!([{"hand": "AA", "ev": evs[0]}, {"hand": "KK", "ev": evs[1]}, {"hand": "76s", "ev": evs[2]}]);
    let deep = with(
        preflop,
        json!({
            "stack": 100, "threebet": 9, "opener_range": "AA,KK,76s", "responder_range": "AA,KK,76s",
            "leaves": {
                "call": {"opener": hands([5.0, 4.0, 1.0]), "responder": hands([4.5, 3.5, 1.5])},
                "threebet_call": {"opener": hands([14.0, 9.0, 5.0]), "responder": hands([15.0, 10.0, 6.0])}
            }
        }),
    );
    let spot: DeepSpot = serde_json::from_value(deep).unwrap();
    record.add("preflop_deep", &solve_deep(&spot).unwrap());

    let shove = json!({
        "stacks": [15, 10], "blinds": [0.5, 1], "antes": [0, 1], "folded_stacks": [6, 6],
        "target_exploitability": 0, "max_iterations": 100
    });
    let prizes = json!({"prizes": [500, 300, 200]});
    for (name, spot) in [("shove", shove.clone()), ("shove_prizes", with(shove, prizes))] {
        let spot: ShoveSpot = serde_json::from_value(spot).unwrap();
        record.add(name, &solve_shove(&spot).unwrap());
    }
    record.check();
}
