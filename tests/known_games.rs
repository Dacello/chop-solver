use chop_solver::solve::solve;
use chop_solver::spot::Spot;

fn spot(json: &str) -> Spot {
    serde_json::from_str(json).unwrap()
}

fn freq(node: &chop_solver::solve::NodeReport, cards: &str, action: usize) -> f32 {
    node.combos.iter().find(|c| c.cards == cards).unwrap().strategy[action]
}

/// The textbook river toy game: OOP holds the nuts or air in equal amounts, IP
/// a bluff catcher, and the only bet is pot-sized. At equilibrium OOP bets the
/// nuts every time and bluffs half its air (one bluff for every two value
/// bets), and IP calls half the time.
#[test]
fn solves_the_polarized_river_game() {
    let s = spot(
        r#"{"board": "Kc Td 7h 4s 2c", "oop_range": "KhKs,3d3s", "ip_range": "QhQs",
            "pot": 10, "stack": 1000,
            "river": {"bet": [100], "allin": false},
            "target_exploitability": 0.01, "max_iterations": 20000, "threads": 1,
            "lines": [[], ["bet:10"]]}"#,
    );
    let out = solve(&s).unwrap();
    assert!(out.exploitability_pct <= 0.01, "{}", out.exploitability_pct);
    let (root, facing) = (&out.nodes[0], &out.nodes[1]);
    assert_eq!(root.actions.len(), 2);
    assert!((freq(root, "KsKh", 1) - 1.0).abs() < 0.02);
    assert!((freq(root, "3s3d", 1) - 0.5).abs() < 0.02);
    assert!((freq(facing, "QsQh", 1) - 0.5).abs() < 0.02);

    // the nuts win the pot, plus the bet when called: 10 + 0.5 * 10
    let nuts = root.combos.iter().find(|c| c.cards == "KsKh").unwrap();
    assert!((nuts.ev[1].unwrap() - 15.0).abs() < 0.1, "{:?}", nuts.ev);
}

/// When IP can never win, it folds to every bet and OOP's value is the pot.
#[test]
fn a_dominated_range_folds() {
    let s = spot(
        r#"{"board": "Kc Td 7h 4s 2c", "oop_range": "KhKs", "ip_range": "3d3s",
            "pot": 10, "stack": 50,
            "river": {"bet": [50, 100]},
            "target_exploitability": 0.01, "max_iterations": 2000, "threads": 1,
            "lines": [["bet:5"]]}"#,
    );
    let out = solve(&s).unwrap();
    assert!(freq(&out.nodes[0], "3s3d", 0) > 0.99);
}

/// A turn spot runs every river card and still converges.
#[test]
fn converges_on_a_turn_spot() {
    let s = spot(
        r#"{"board": "Qs 9h 4d 2c", "oop_range": "AQ,KQs,99,44,JTs,65s,A5s",
            "ip_range": "QJs,TT,88,AJs,KTs,76s",
            "pot": 10, "stack": 30,
            "turn": {"bet": [33, 66, 125], "raise": [300]},
            "river": {"bet": [66], "raise": [300]},
            "target_exploitability": 0.3, "max_iterations": 2000, "threads": 2,
            "lines": [["check"]]}"#,
    );
    let out = solve(&s).unwrap();
    assert!(out.exploitability_pct <= 0.3, "{}", out.exploitability_pct);
    let node = &out.nodes[0];
    assert_eq!(node.player, 1);
    for c in &node.combos {
        let total: f32 = c.strategy.iter().sum();
        assert!((total - 1.0).abs() < 1e-3);
    }
}

/// River cards that differ by a swap of suits share a subtree, and the
/// solution is the unreduced one.
#[test]
fn isomorphic_river_cards_share_a_subtree() {
    let solved = |board: &str, isomorphism: bool| {
        let s = spot(&format!(
            r#"{{"board": "{board}", "oop_range": "AQ,KQs,99,44,JTs,65s,A5s",
                "ip_range": "QJs,TT,88,AJs,KTs,76s",
                "pot": 10, "stack": 30,
                "turn": {{"bet": [33, 66, 125], "raise": [300]}},
                "river": {{"bet": [66], "raise": [300]}},
                "target_exploitability": 0.05, "max_iterations": 4000, "threads": 2,
                "isomorphism": {isomorphism}, "lines": [[]]}}"#
        ));
        solve(&s).unwrap()
    };
    // clubs and diamonds swap; then clubs, diamonds and hearts all do
    for board in ["Qs 9s 4h 2h", "Qs 9s 4s 2s"] {
        let (whole, shared) = (solved(board, false), solved(board, true));
        assert!(shared.tree_nodes < whole.tree_nodes, "{board}");
        assert!(
            shared.exploitability_pct <= 0.05,
            "{board}: {}",
            shared.exploitability_pct
        );
        let pairs = whole.nodes[0].combos.iter().zip(&shared.nodes[0].combos);
        let mut worst = 0.0f32;
        for (a, b) in pairs {
            assert_eq!(a.cards, b.cards);
            for (x, y) in a.strategy.iter().zip(&b.strategy) {
                worst = worst.max((x - y).abs());
            }
        }
        assert!(worst < 0.05, "{board}: strategies differ by {worst}");
    }
}

/// 16-bit regrets and strategy sums reach the same target and strategies.
#[test]
fn sixteen_bit_storage_matches_full_precision() {
    let solved = |storage: &str| {
        let s = spot(&format!(
            r#"{{"board": "Qs 9s 4h 2h", "oop_range": "AQ,KQs,99,44,JTs,65s,A5s",
                "ip_range": "QJs,TT,88,AJs,KTs,76s",
                "pot": 10, "stack": 30,
                "turn": {{"bet": [33, 66, 125], "raise": [300]}},
                "river": {{"bet": [66], "raise": [300]}},
                "target_exploitability": 0.05, "max_iterations": 4000, "threads": 2,
                "storage": "{storage}", "lines": [[], ["check", "bet:6.6"]]}}"#
        ));
        solve(&s).unwrap()
    };
    let (full, half) = (solved("f32"), solved("i16"));
    assert!(half.exploitability_pct <= 0.05, "{}", half.exploitability_pct);
    // the root, and a node after a bet where some combos rarely get to
    for (a, b) in full.nodes.iter().zip(&half.nodes) {
        let mut worst = 0.0f32;
        for (x, y) in a.combos.iter().zip(&b.combos) {
            for (p, q) in x.strategy.iter().zip(&y.strategy) {
                worst = worst.max((p - q).abs());
            }
        }
        assert!(worst < 0.05, "{:?}: strategies differ by {worst}", a.line);
    }
}

/// A tree too big for 32-bit storage fits in 16-bit.
#[test]
fn sixteen_bit_storage_fits_twice_the_tree() {
    let s = |storage: &str| {
        spot(&format!(
            r#"{{"board": "Kc Td 7h 4s", "oop_range": "AA,KK,QQ,JJ,TT,AK,AQ,AJ,KQ",
                "ip_range": "AA,KK,QQ,JJ,TT,AK,AQ,AJ,KQ", "pot": 10, "stack": 100,
                "turn": {{"bet": [33, 66]}}, "river": {{"bet": [33, 66]}},
                "target_exploitability": 100, "max_iterations": 1, "max_memory_mb": 4, "storage": "{storage}"}}"#
        ))
    };
    assert!(solve(&s("f32")).is_err());
    assert!(solve(&s("i16")).is_ok());
}

/// A board with four suits and no pair leaves nothing to swap.
#[test]
fn a_rainbow_board_shares_nothing() {
    let nodes = |isomorphism: bool| {
        let s = spot(&format!(
            r#"{{"board": "Qs 9h 4d 2c", "oop_range": "AQ,99", "ip_range": "QJs,TT",
                "pot": 10, "stack": 30, "turn": {{"bet": [66]}}, "river": {{"bet": [66]}},
                "target_exploitability": 1, "max_iterations": 10,
                "isomorphism": {isomorphism}}}"#
        ));
        solve(&s).unwrap().tree_nodes
    };
    assert_eq!(nodes(true), nodes(false));
}

/// A range that weighs suits differently keeps them apart.
#[test]
fn uneven_ranges_share_nothing() {
    let nodes = |oop: &str| {
        let s = spot(&format!(
            r#"{{"board": "Qs 9s 4s 2s", "oop_range": "{oop}", "ip_range": "QJs,TT",
                "pot": 10, "stack": 30, "turn": {{"bet": [66]}}, "river": {{"bet": [66]}},
                "target_exploitability": 1, "max_iterations": 10}}"#
        ));
        solve(&s).unwrap().tree_nodes
    };
    assert!(nodes("AQ,99") < nodes("AQ,99,AhKh:0.5,AdKd:0.4,AcKc:0.3"));
}

#[test]
fn rejects_bad_spots() {
    let base = r#""oop_range": "AA", "ip_range": "KK", "pot": 10, "stack": 50,
                  "river": {"bet": [50]}, "target_exploitability": 0.1, "max_iterations": 10"#;
    assert!(solve(&spot(&format!(r#"{{"board": "Ah Kd 2c", {base}}}"#))).is_err());
    assert!(solve(&spot(&format!(r#"{{"board": "Ah Kd 2c 3s", {base}}}"#))).is_err());
    assert!(solve(&spot(&format!(r#"{{"board": "Ah Ad Kc Kd Ks", {base}}}"#))).is_err());
}

#[test]
fn rejects_unsafe_input() {
    let ok = r#""board": "Kc Td 7h 4s 2c", "oop_range": "AA", "ip_range": "KK", "river": {"bet": [50]},
                "target_exploitability": 0.1, "max_iterations": 10"#;
    let bad = [
        r#""pot": 0, "stack": 50"#,
        r#""pot": 10, "stack": 1e30"#,
        r#""pot": 10, "stack": 50, "raise_cap": 1000"#,
        r#""pot": 10, "stack": 50, "max_seconds": -1"#,
    ];
    for extra in bad {
        assert!(solve(&spot(&format!("{{{ok}, {extra}}}"))).is_err(), "{extra}");
    }
    let tiny = r#"{"board": "Kc Td 7h 4s 2c", "oop_range": "AA", "ip_range": "KK", "pot": 10, "stack": 50,
                   "river": {"bet": [0.01]}, "target_exploitability": 0.1, "max_iterations": 10}"#;
    assert!(solve(&spot(tiny)).is_err());
}

/// A tree past its memory budget is refused before any solving.
#[test]
fn refuses_trees_over_budget() {
    let s = spot(
        r#"{"board": "Kc Td 7h 4s 2c", "oop_range": "AA,KK,QQ,JJ,TT,AK,AQ,AJ", "ip_range": "AA,KK,QQ,JJ,TT,AK,AQ,AJ",
            "pot": 10, "stack": 10000, "raise_cap": 8,
            "river": {"bet": [10, 20, 30, 40, 50, 60, 70, 80, 90, 100], "raise": [10, 20, 30, 40, 50]},
            "target_exploitability": 0.1, "max_iterations": 10, "max_memory_mb": 16}"#,
    );
    let err = solve(&s).unwrap_err();
    assert!(err.contains("16 MB"), "{err}");
}

/// A deadline stops the solve and says so.
#[test]
fn stops_at_the_deadline() {
    let s = spot(
        r#"{"board": "Qs 9h 4d 2c", "oop_range": "AQ,KQs,99,44,JTs,65s,A5s,KK,QJ", "ip_range": "QJs,TT,88,AJs,KTs,76s,AA",
            "pot": 10, "stack": 100,
            "turn": {"bet": [33, 66, 125], "raise": [300]}, "river": {"bet": [66], "raise": [300]},
            "target_exploitability": 0.0, "max_iterations": 100000, "max_seconds": 0.2, "threads": 1}"#,
    );
    let out = solve(&s).unwrap();
    assert_eq!(out.stopped, chop_solver::solve::Stop::Deadline);
    assert!(out.seconds < 2.0);
}
