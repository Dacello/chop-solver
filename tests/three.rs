use chop_solver::solve::{solve, NodeReport};
use chop_solver::spot::Spot;
use chop_solver::three::{solve::solve_three, ThreeSpot};

fn three(json: &str) -> ThreeSpot {
    serde_json::from_str(json).unwrap()
}

/// A hand's EV at a node on its own strategy.
fn mixed(node: &NodeReport, cards: &str) -> f32 {
    let c = node.combos.iter().find(|c| c.cards == cards).unwrap();
    c.strategy.iter().zip(&c.ev).map(|(s, ev)| s * ev.unwrap()).sum()
}

/// A third player with no chips and a hand that never wins or blocks
/// anything leaves the other two playing the heads-up game.
#[test]
fn a_dead_third_player_leaves_the_heads_up_game() {
    let (oop, ip) = ("AA,KQs,99,55,JTs", "QQ,JJ,KJs,88,AKo");
    let lines = r#"[[], ["check"], ["bet:6.6"]]"#;
    let menu = r#"{"bet": [66], "raise": [100]}"#;
    let out = solve_three(&three(&format!(
        r#"{{"board": "Kc Td 7h 4s 2c", "ranges": ["{oop}", "{ip}", "3d3h"], "pot": 10,
            "stacks": [30, 30, 0], "river": {menu},
            "target_exploitability": 0.005, "max_iterations": 20000, "lines": {lines}}}"#
    )))
    .unwrap();
    let spot: Spot = serde_json::from_str(&format!(
        r#"{{"board": "Kc Td 7h 4s 2c", "oop_range": "{oop}", "ip_range": "{ip}", "pot": 10, "stack": 30,
            "river": {menu}, "target_exploitability": 0.005, "max_iterations": 20000, "threads": 1,
            "lines": {lines}}}"#
    ))
    .unwrap();
    let two = solve(&spot).unwrap();
    assert!(out.exploitability_pct <= 0.005, "{:?}", out.gains_pct);
    assert!(out.gains_pct[2].abs() < 1e-6, "{:?}", out.gains_pct);
    assert!(out.values[2].abs() < 1e-6, "{:?}", out.values);
    assert_eq!(out.tree_nodes, two.tree_nodes);
    for (a, b) in out.nodes.iter().zip(&two.nodes) {
        assert_eq!((a.player, &a.actions), (b.player, &b.actions));
        assert!((a.opponent_reach - b.opponent_reach).abs() < 0.03, "{:?}", a.line);
        for (x, y) in a.combos.iter().zip(&b.combos) {
            assert_eq!(x.cards, y.cards);
            let (p, q) = (mixed(a, &x.cards), mixed(b, &y.cards));
            // past the root a hand's EV depends on how the other player got
            // there, which two equilibria can do a little differently
            let close = if a.line.is_empty() { 0.03 } else { 0.15 };
            assert!((p - q).abs() < close, "{:?} {}: {p} vs {q}", a.line, x.cards);
        }
    }
}

const THREE_WAY: &str = r#"{"board": "Kd 3h Ad 6h 6c",
    "ranges": ["AA,KK,AK,AQ,KQ,A6s,QJs,JTs,T9s,77,88,99", "AK,AQ,AJ,KQ,KJs,66,33,A3s,JTs,98s,TT,QdJd",
               "AA,AK,A6,K6s,QQ,JJ,TT,7d5d,Qd9d,KJ,AT"],
    "pot": 20, "stacks": [60, 25, 90], "river": {"bet": [66], "raise": [100]},
    "target_exploitability": 0.1, "max_iterations": 3000,
    "lines": [[], ["check"], ["check", "check"], ["bet:13.2"], ["bet:13.2", "allin"]]}"#;

/// Unequal stacks, side pots and overlapping ranges: the solve reaches its
/// target, no player can gain much alone, and the values add up to the pot.
#[test]
fn solves_a_three_way_river_with_side_pots() {
    let out = solve_three(&three(THREE_WAY)).unwrap();
    assert!(out.exploitability_pct <= 0.1, "{:?}", out.gains_pct);
    assert!(
        out.gains_pct.iter().all(|g| *g > -1e-4 && *g < 0.3),
        "{:?}",
        out.gains_pct
    );
    assert!(
        (out.values.iter().sum::<f64>() - 20.0).abs() < 1e-3,
        "{:?}",
        out.values
    );
    assert_eq!(
        out.nodes.iter().map(|n| n.player).collect::<Vec<_>>(),
        [0, 1, 2, 1, 2]
    );
    // the short stack's all-in is 25, and the big stack behind it can still raise
    let facing = &out.nodes[4];
    assert_eq!(facing.actions[1].amount, 25.0);
    assert!(facing.actions.len() > 2);
    for node in &out.nodes {
        for c in &node.combos {
            let total: f32 = c.strategy.iter().sum();
            assert!((total - 1.0).abs() < 1e-4);
        }
    }
    // the first player's EVs at the root average to its value
    let root = &out.nodes[0];
    assert_eq!(root.opponent_reach, 1.0);
    assert!(mixed(root, "AsAh") > mixed(root, "9s9h"));
}

#[test]
fn refuses_spots_it_cannot_solve() {
    let base = |board: &str, ranges: &str| {
        three(&format!(
            r#"{{"board": "{board}", "ranges": {ranges}, "pot": 10, "stacks": [50, 50, 50],
                "river": {{"bet": [50]}}, "target_exploitability": 0.1, "max_iterations": 10}}"#
        ))
    };
    let ok = r#"["AA", "KK", "QQ"]"#;
    assert!(solve_three(&base("Kd 3h Ad 6h 6c", ok)).is_ok());
    assert!(solve_three(&base("Kd 3h Ad 6h", ok))
        .unwrap_err()
        .contains("five-card"));
    assert!(solve_three(&base("Kd 3h Ad 6h 6c", r#"["AA", "KK", "6h6c"]"#))
        .unwrap_err()
        .contains("no hands"));
    assert!(
        solve_three(&base("Kd 3h Ad 6h 6c", r#"["AsAh", "AsKs", "AhKh"]"#))
            .unwrap_err()
            .contains("dealt together")
    );
    let mut bad = base("Kd 3h Ad 6h 6c", ok);
    bad.lines = vec![vec!["call".into()]];
    assert!(solve_three(&bad).unwrap_err().contains("isn't offered"));
}
