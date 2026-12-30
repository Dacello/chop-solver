use chop_solver::cards::{parse_board, Card};
use chop_solver::eval::evaluate;
use chop_solver::range::parse_range;
use chop_solver::solve::{estimate, solve};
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

fn root_ev(values: &[chop_solver::solve::RootValue], cards: &str) -> f32 {
    values.iter().find(|c| c.cards == cards).unwrap().ev.unwrap()
}

/// In the polarized river game the nuts are worth the pot plus half a bet,
/// air is worth nothing, and the bluff catcher gets the rest of the pot.
#[test]
fn reports_root_values_for_both_players() {
    let json = |root_values: &str| {
        format!(
            r#"{{"board": "Kc Td 7h 4s 2c", "oop_range": "KhKs,3d3s", "ip_range": "QhQs",
                "pot": 10, "stack": 1000,
                "river": {{"bet": [100], "allin": false}},
                "target_exploitability": 0.01, "max_iterations": 20000, "threads": 1{root_values}}}"#
        )
    };
    let out = solve(&spot(&json(r#", "root_values": true"#))).unwrap();
    let [oop, ip] = out.root_values.as_ref().unwrap();
    assert_eq!((oop.len(), ip.len()), (2, 1));
    assert!((root_ev(oop, "KsKh") - 15.0).abs() < 0.1);
    assert!(root_ev(oop, "3s3d").abs() < 0.1);
    assert!((root_ev(ip, "QsQh") - 2.5).abs() < 0.1);
    assert_eq!(ip[0].weight, 1.0);

    let plain = solve(&spot(&json(""))).unwrap();
    assert!(plain.root_values.is_none());
    assert!(!serde_json::to_string(&plain).unwrap().contains("root_values"));
}

/// On a flop, the first player's root value is its strategy's mix of the
/// action EVs, short of what better play later could gain, and the two
/// players' values add up to the pot.
#[test]
fn flop_root_values_add_up_to_the_pot() {
    let (board, oop, ip) = ("Ks 7s 2s", "AA,77,KQs,As5s", "QQ,KJs:0.5,65s");
    let out = solve(&spot(&format!(
        r#"{{"board": "{board}", "oop_range": "{oop}", "ip_range": "{ip}", "pot": 10, "stack": 40,
            "flop": {{"bet": [50]}}, "turn": {{"bet": [66]}}, "river": {{"bet": [66]}},
            "target_exploitability": 0.5, "max_iterations": 2000, "threads": 2,
            "lines": [[]], "root_values": true}}"#
    )))
    .unwrap();
    let values = out.root_values.as_ref().unwrap();
    let (mut gained, mut dealt) = (0.0, 0.0);
    for (combo, value) in out.nodes[0].combos.iter().zip(&values[0]) {
        assert_eq!(combo.cards, value.cards);
        let mixed: f32 = combo
            .strategy
            .iter()
            .zip(&combo.ev)
            .map(|(s, ev)| s * ev.unwrap())
            .sum();
        let gain = mixed - value.ev.unwrap();
        assert!(gain > -1e-3, "{}: {mixed} vs {:?}", combo.cards, value.ev);
        gained += combo.weight * gain;
        dealt += combo.weight;
    }
    // both players' gains are within the target, 0.5% of a pot of 10 each on average
    assert!(gained / dealt < 0.1, "{}", gained / dealt);
    let flop = parse_board(board).unwrap();
    let ranges = [parse_range(oop, &flop).unwrap(), parse_range(ip, &flop).unwrap()];
    let (mut total, mut deals) = ([0.0f64; 2], 0.0f64);
    for t in 0..2 {
        assert_eq!(values[t].len(), ranges[t].len());
        for (combo, value) in ranges[t].iter().zip(&values[t]) {
            let against: f32 = ranges[1 - t]
                .iter()
                .filter(|o| !combo.overlaps(o))
                .map(|o| o.weight)
                .sum();
            total[t] += (combo.weight * against * value.ev.unwrap()) as f64;
            deals += (combo.weight * against) as f64 / 2.0;
        }
    }
    assert!(
        ((total[0] + total[1]) / deals - 10.0).abs() < 1e-3,
        "{total:?} over {deals}"
    );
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
                "target_exploitability": 100, "max_iterations": 1, "max_memory_mb": 5, "storage": "{storage}"}}"#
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

/// A combo's share of the pot against another over every turn and river,
/// ties counting half.
fn equity(flop: &[Card], ours: [Card; 2], theirs: [Card; 2]) -> f64 {
    let dead = |c: Card| flop.contains(&c) || ours.contains(&c) || theirs.contains(&c);
    let live: Vec<Card> = (0..52).filter(|&c| !dead(c)).collect();
    let (mut won, mut runouts) = (0.0, 0.0);
    for (i, &turn) in live.iter().enumerate() {
        for &river in &live[i + 1..] {
            let mut board = flop.to_vec();
            board.extend([turn, river]);
            let (mut a, mut b) = (board.clone(), board);
            a.extend(ours);
            b.extend(theirs);
            won += match evaluate(&a).cmp(&evaluate(&b)) {
                std::cmp::Ordering::Greater => 1.0,
                std::cmp::Ordering::Equal => 0.5,
                std::cmp::Ordering::Less => 0.0,
            };
            runouts += 1.0;
        }
    }
    won / runouts
}

/// The polarized game played on the flop with a pot-sized all-in. OOP holds
/// a set or a draw in equal amounts, IP top pair, and only OOP can bet. With
/// pot P, bet B and IP's equity `n` against the set and `a` against the
/// draw, OOP bets the set every time and the draw at x = (B - n(P + 2B)) /
/// (a(P + 2B) - B), which leaves IP indifferent to calling. IP calls at
/// y = aP / (P + B - (1 - a)(P + 2B)), which leaves the draw indifferent to
/// betting and checking down.
#[test]
fn solves_the_polarized_flop_game() {
    let (board, set, draw, top) = ("Ks 7d 2c", "7s7h", "6h5h", "AhKh");
    let s = spot(&format!(
        r#"{{"board": "{board}", "oop_range": "{set},{draw}", "ip_range": "{top}",
            "pot": 10, "stack": 10,
            "flop": {{"bet": [100]}}, "flop_ip": {{"bet": [], "allin": false}},
            "turn": {{"bet": [], "allin": false}}, "river": {{"bet": [], "allin": false}},
            "target_exploitability": 0.01, "max_iterations": 100000, "threads": 2,
            "lines": [[], ["allin"]]}}"#
    ));
    let out = solve(&s).unwrap();
    assert!(out.exploitability_pct <= 0.01, "{}", out.exploitability_pct);
    let flop = parse_board(board).unwrap();
    let cards = |h: &str| parse_board(&format!("{} {}", &h[..2], &h[2..])).unwrap();
    let combo = |h: &str| [cards(h)[0], cards(h)[1]];
    let n = equity(&flop, combo(top), combo(set));
    let a = equity(&flop, combo(top), combo(draw));
    let (p, b) = (10.0, 10.0);
    let x = (b - n * (p + 2.0 * b)) / (a * (p + 2.0 * b) - b);
    let y = a * p / (p + b - (1.0 - a) * (p + 2.0 * b));
    assert!(0.1 < x && x < 0.9 && 0.1 < y && y < 0.9, "{x} {y}");
    let (root, facing) = (&out.nodes[0], &out.nodes[1]);
    assert!((freq(root, "7s7h", 1) - 1.0).abs() < 0.01);
    assert!(
        (freq(root, "6h5h", 1) as f64 - x).abs() < 0.01,
        "{} vs {x}",
        freq(root, "6h5h", 1)
    );
    assert!(
        (freq(facing, "AhKh", 1) as f64 - y).abs() < 0.01,
        "{} vs {y}",
        freq(facing, "AhKh", 1)
    );
}

/// With no chips behind, a flop spot checks down, and each combo's EV is its
/// equity over every turn and river, net of card removal.
#[test]
fn a_flop_with_nothing_behind_pays_its_equity() {
    let (board, oop, ip, pot) = ("Ks 7s 2s", "AA,QQ,As5s", "KQ,JJ,65s", 10.0);
    let s = spot(&format!(
        r#"{{"board": "{board}", "oop_range": "{oop}", "ip_range": "{ip}", "pot": {pot}, "stack": 0,
            "flop": {{"bet": [50]}}, "turn": {{"bet": [50]}}, "river": {{"bet": [50]}},
            "target_exploitability": 0.01, "max_iterations": 10, "lines": [[]]}}"#
    ));
    let out = solve(&s).unwrap();
    assert_eq!(estimate(&s).unwrap().tree_nodes, out.tree_nodes);
    let flop = parse_board(board).unwrap();
    let theirs = parse_range(ip, &flop).unwrap();
    for (combo, report) in parse_range(oop, &flop).unwrap().iter().zip(&out.nodes[0].combos) {
        let (mut won, mut weight) = (0.0f64, 0.0f64);
        for o in theirs.iter().filter(|o| !combo.overlaps(o)) {
            let dead = |c: Card| flop.contains(&c) || combo.holds(c) || o.holds(c);
            let live: Vec<Card> = (0..52).filter(|&c| !dead(c)).collect();
            for (i, &turn) in live.iter().enumerate() {
                for &river in &live[i + 1..] {
                    let mut seven = flop.clone();
                    seven.extend([turn, river]);
                    let mut ours = seven.clone();
                    ours.extend(combo.cards);
                    seven.extend(o.cards);
                    let (a, b) = (evaluate(&ours), evaluate(&seven));
                    let share = if a > b {
                        1.0
                    } else if a == b {
                        0.5
                    } else {
                        0.0
                    };
                    won += o.weight as f64 * share;
                    weight += o.weight as f64;
                }
            }
        }
        let ev = report.ev[0].unwrap() as f64;
        let equity = pot * won / weight;
        assert!((ev - equity).abs() < 1e-3, "{}: {ev} vs {equity}", report.cards);
    }
}

/// Turn and river cards that differ by a swap of suits share a subtree on a
/// flop, and the solution is the unreduced one.
#[test]
fn a_flop_spot_converges_with_shared_subtrees() {
    let solved = |isomorphism: bool| {
        let s = spot(&format!(
            r#"{{"board": "Ks 7s 2s", "oop_range": "AA,77,KQs,As5s", "ip_range": "QQ,KJs,65s",
                "pot": 10, "stack": 40,
                "flop": {{"bet": [50]}}, "turn": {{"bet": [66]}}, "river": {{"bet": [66]}},
                "target_exploitability": 0.3, "max_iterations": 2000, "threads": 2,
                "isomorphism": {isomorphism}, "lines": [[], ["check"]]}}"#
        ));
        solve(&s).unwrap()
    };
    let (whole, shared) = (solved(false), solved(true));
    assert!(shared.tree_nodes < whole.tree_nodes);
    for out in [&whole, &shared] {
        assert!(out.exploitability_pct <= 0.3, "{}", out.exploitability_pct);
    }
    for (a, b) in whole.nodes.iter().zip(&shared.nodes) {
        let mut worst = 0.0f32;
        for (x, y) in a.combos.iter().zip(&b.combos) {
            assert_eq!(x.cards, y.cards);
            for (p, q) in x.strategy.iter().zip(&y.strategy) {
                worst = worst.max((p - q).abs());
            }
        }
        assert!(worst < 0.05, "{:?}: strategies differ by {worst}", a.line);
    }
}

/// After a pot-sized bet from the nuts and some air, a bluff catcher calls
/// when the air is more than half the nuts and folds when it is less.
#[test]
fn an_after_line_solves_from_the_bet() {
    let facing = |air: f32| {
        let out = solve(&spot(&format!(
            r#"{{"board": "Kc Td 7h 4s 2c", "oop_range": "KhKs,3d3s:{air}", "ip_range": "QhQs",
                "pot": 10, "stack": 1000, "after": ["bet:10"],
                "river": {{"bet": [100], "raise": [], "allin": false}},
                "target_exploitability": 0.01, "max_iterations": 20000, "threads": 1,
                "lines": [[]]}}"#
        )))
        .unwrap();
        assert!(out.exploitability_pct <= 0.01, "{}", out.exploitability_pct);
        let node = &out.nodes[0];
        assert_eq!(node.player, 1);
        assert_eq!(node.actions.len(), 2);
        assert_eq!(node.actions[1].amount, 10.0);
        assert_eq!(node.opponent_reach, 1.0);
        (freq(node, "QsQh", 1), node.combos[0].ev.clone())
    };
    let (calls, ev) = facing(0.75);
    assert!(calls > 0.99, "{calls}");
    // folding gives up nothing more; calling wins 20 from air and loses 10 to the nuts
    assert_eq!(ev[0], Some(0.0));
    assert!(
        (ev[1].unwrap() - (0.75 * 20.0 - 10.0) / 1.75).abs() < 0.01,
        "{ev:?}"
    );
    let (calls, _) = facing(0.25);
    assert!(calls < 0.01, "{calls}");
}

/// When the first player can only check, the game after the check is the
/// whole game, so both solve to the same strategies and EVs.
#[test]
fn an_after_line_matches_the_whole_tree() {
    let solved = |after: &str, lines: &str| {
        solve(&spot(&format!(
            r#"{{"board": "Qs 9h 4d 2c 7s", "oop_range": "AQ,KQs,99,44:0.5,JTs", "ip_range": "QJs,TT,88,AJs,KJs",
                "pot": 10, "stack": 30, "after": {after},
                "river": {{"bet": [], "raise": [100], "allin": false}},
                "river_ip": {{"bet": [66], "raise": [100]}},
                "target_exploitability": 0.02, "max_iterations": 20000, "threads": 1,
                "lines": {lines}}}"#
        )))
        .unwrap()
    };
    let whole = solved("[]", r#"[["check"], ["check", "bet:6.6"]]"#);
    let part = solved(r#"["check"]"#, r#"[[], ["bet:6.6"]]"#);
    assert!(part.tree_nodes < whole.tree_nodes);
    for (a, b) in whole.nodes.iter().zip(&part.nodes) {
        assert_eq!((a.player, &a.actions), (b.player, &b.actions));
        for (x, y) in a.combos.iter().zip(&b.combos) {
            assert_eq!(x.cards, y.cards);
            for k in 0..x.strategy.len() {
                assert!(
                    (x.strategy[k] - y.strategy[k]).abs() < 0.05,
                    "{} {:?} {:?}",
                    x.cards,
                    x.strategy,
                    y.strategy
                );
                if let (Some(p), Some(q)) = (x.ev[k], y.ev[k]) {
                    assert!((p - q).abs() < 0.05, "{} {:?} {:?}", x.cards, x.ev, y.ev);
                }
            }
        }
    }
}

#[test]
fn rejects_an_after_line_that_ends_the_street() {
    let s = spot(
        r#"{"board": "Kc Td 7h 4s 2c", "oop_range": "KK", "ip_range": "QQ", "pot": 10, "stack": 50,
            "after": ["bet:5", "call"], "river": {"bet": [50]},
            "target_exploitability": 0.1, "max_iterations": 10}"#,
    );
    assert!(solve(&s).unwrap_err().contains("ends it"));
    assert!(estimate(&s).unwrap_err().contains("ends it"));
}

/// An estimate counts the tree a solve builds and says when it won't fit.
#[test]
fn estimates_the_tree_without_building_it() {
    let s = |memory: usize| {
        spot(&format!(
            r#"{{"board": "Qs 9h 4d 2c", "oop_range": "AQ,KQs,99,44", "ip_range": "QJs,TT,88",
                "pot": 10, "stack": 30, "turn": {{"bet": [33, 66]}}, "river": {{"bet": [66]}},
                "target_exploitability": 100, "max_iterations": 1, "max_memory_mb": {memory}}}"#
        ))
    };
    let small = estimate(&s(1024)).unwrap();
    assert!(small.fits);
    assert_eq!(small.tree_nodes, solve(&s(1024)).unwrap().tree_nodes);
    assert!(small.total_mb > small.cells_mb && small.seconds_per_iteration > 0.0);
    assert!(!estimate(&s(0)).unwrap().fits);
}

/// The tree's nodes count toward the budget, so a flop with many sizes and
/// narrow ranges is refused although its regrets and sums are small.
#[test]
fn counts_nodes_toward_the_budget() {
    let s = |memory: f64| {
        spot(&format!(
            r#"{{"board": "Ks 7d 2c", "oop_range": "AhAd", "ip_range": "QhQd", "pot": 10, "stack": 100,
                "flop": {{"bet": [33, 66], "raise": [300]}}, "turn": {{"bet": [33, 66], "raise": [300]}},
                "river": {{"bet": [33, 66], "raise": [300]}},
                "target_exploitability": 100, "max_iterations": 1, "max_memory_mb": {memory}}}"#
        ))
    };
    let sized = estimate(&s(1024.0)).unwrap();
    assert!(sized.total_mb > 2.0 * sized.cells_mb + 1.0, "{sized:?}");
    let between = (sized.cells_mb + 1.0).ceil();
    assert!(between < sized.total_mb);
    assert!(!estimate(&s(between)).unwrap().fits);
    assert!(solve(&s(between)).unwrap_err().contains("MB"));
}

#[test]
fn rejects_bad_spots() {
    let base = r#""oop_range": "AA", "ip_range": "KK", "pot": 10, "stack": 50,
                  "river": {"bet": [50]}, "target_exploitability": 0.1, "max_iterations": 10"#;
    assert!(solve(&spot(&format!(r#"{{"board": "Ah Kd 2c", {base}}}"#))).is_err());
    assert!(solve(&spot(&format!(r#"{{"board": "Ah Kd 2c 3s", {base}}}"#))).is_err());
    assert!(solve(&spot(&format!(r#"{{"board": "Ah Ad Kc Kd Ks", {base}}}"#))).is_err());
    let turn = r#""turn": {"bet": [50]}"#;
    assert!(solve(&spot(&format!(r#"{{"board": "Ah Kd 2c", {turn}, {base}}}"#))).is_err());
    assert!(solve(&spot(&format!(r#"{{"board": "Ah Kd", {turn}, {base}}}"#))).is_err());
    let flop = r#""flop": {"bet": [50]}"#;
    let err = solve(&spot(&format!(
        r#"{{"board": "Ah Kd 2c 3s", {flop}, {turn}, {base}}}"#
    )))
    .unwrap_err();
    assert!(err.contains("flop spot"), "{err}");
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

/// Kings that raise all in every time are worth about as much calling, with
/// 7.4 left for the river: a hand that never calls still plays the river well.
#[test]
fn a_call_a_hand_never_makes_is_valued_with_good_play_after_it() {
    let out = solve(&spot(
        r#"{"board": "5s 8d Js 8h", "pot": 37.1, "stack": 55.1,
            "oop_range": "22+,A2s+,K6s+,Q8s+,J8s+,T7s+,97s+,86s+,75s+,64s+,53s+,43s,A7o+,A5o,K9o+,Q9o+,J9o+,T8o+,98o",
            "ip_range": "22+,ATs+,A9s,A5s,KTs+,QTs+,JTs,T9s,98s,87s,76s,65s,AQo,KQo",
            "turn": {"bet": [33, 66, 125], "bet_chips": [15.9], "raise": [300], "raise_chips": [47.7]},
            "river": {"bet": [66], "raise": [300]},
            "target_exploitability": 0.3, "max_iterations": 1000, "threads": 2,
            "lines": [["check", "bet:15.9", "raise:47.7"]]}"#,
    ))
    .unwrap();
    let kings = out.nodes[0]
        .combos
        .iter()
        .find(|c| c.cards == "KsKd" || c.cards == "KdKs")
        .unwrap();
    let [_, call, shove] = kings.ev[..] else {
        panic!("{:?}", out.nodes[0].actions)
    };
    assert!(kings.strategy[1] < 0.01, "{:?}", kings.strategy);
    assert!((shove.unwrap() - call.unwrap()).abs() < 1.0, "{:?}", kings.ev);
}
