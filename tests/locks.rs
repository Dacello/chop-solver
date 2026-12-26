use chop_solver::cards::{card_name, parse_board};
use chop_solver::range::parse_range;
use chop_solver::solve::{estimate, solve, NodeReport, RootValue, Solution};
use chop_solver::spot::Spot;
use chop_solver::three::{solve::solve_three, ThreeSpot};
use chop_solver::tree::Kind;

fn spot(json: &str) -> Spot {
    serde_json::from_str(json).unwrap()
}

fn freq(node: &NodeReport, cards: &str, action: usize) -> f32 {
    node.combos.iter().find(|c| c.cards == cards).unwrap().strategy[action]
}

fn root_ev(values: &[RootValue], cards: &str) -> f32 {
    values.iter().find(|c| c.cards == cards).unwrap().ev.unwrap()
}

/// The output as JSON, without the time the solve took.
fn json(mut out: Solution) -> String {
    out.seconds = 0.0;
    serde_json::to_string(&out).unwrap()
}

/// The polarized river game of `known_games`: OOP holds the nuts or air in
/// equal amounts, IP a bluff catcher, and the only bet is the pot.
fn polarized(locks: &str) -> Solution {
    solve(&spot(&format!(
        r#"{{"board": "Kc Td 7h 4s 2c", "oop_range": "KhKs,3d3s", "ip_range": "QhQs",
            "pot": 10, "stack": 1000,
            "river": {{"bet": [100], "allin": false}},
            "target_exploitability": 0.01, "max_iterations": 20000, "threads": 1,
            "lines": [[], ["bet:10"]], "root_values": true, "locks": {locks}}}"#
    )))
    .unwrap()
}

/// Against an OOP whose air never bets, a bet is always the nuts: calling it
/// loses the bet, and the bluff catcher wins the pot whenever OOP has air.
#[test]
fn folds_to_a_player_who_never_bluffs() {
    let out = polarized(r#"[{"line": [], "hands": "3d3s", "strategy": {"check": 1}}]"#);
    assert!(out.exploitability_pct <= 0.01, "{}", out.exploitability_pct);
    let (root, facing) = (&out.nodes[0], &out.nodes[1]);
    assert_eq!(freq(root, "3s3d", 0), 1.0);
    assert_eq!(freq(root, "3s3d", 1), 0.0);
    if let Some(call) = facing.combos[0].ev[1] {
        assert!((call + 10.0).abs() < 0.01, "{call}");
    }
    let [oop, ip] = out.root_values.as_ref().unwrap();
    assert!((root_ev(oop, "KsKh") - 10.0).abs() < 0.05);
    assert!(root_ev(oop, "3s3d").abs() < 0.05);
    assert!((root_ev(ip, "QsQh") - 5.0).abs() < 0.05);
}

/// Against an OOP whose air always bets, calling wins 20 half the time and
/// loses 10 the other half. The solve reaches its target although the air
/// would gain 10 by checking: a locked hand's play isn't the player's to
/// change.
#[test]
fn calls_a_player_who_always_bluffs() {
    let out = polarized(r#"[{"line": [], "hands": "3d3s", "strategy": {"bet:10": 1}}]"#);
    assert!(out.exploitability_pct <= 0.01, "{}", out.exploitability_pct);
    let (root, facing) = (&out.nodes[0], &out.nodes[1]);
    assert_eq!(freq(root, "3s3d", 1), 1.0);
    assert!(freq(root, "KsKh", 1) > 0.98);
    assert!(freq(facing, "QsQh", 1) > 0.98);
    let [oop, ip] = out.root_values.as_ref().unwrap();
    assert!((root_ev(oop, "KsKh") - 20.0).abs() < 0.1);
    assert!((root_ev(oop, "3s3d") + 10.0).abs() < 0.1);
    assert!((root_ev(ip, "QsQh") - 5.0).abs() < 0.1);
}

/// Against an IP who folds to every bet, OOP bets everything and takes the
/// pot.
#[test]
fn bets_everything_into_a_player_who_always_folds() {
    let out = polarized(r#"[{"line": ["bet:10"], "strategy": {"fold": 1}}]"#);
    assert!(out.exploitability_pct <= 0.01, "{}", out.exploitability_pct);
    let (root, facing) = (&out.nodes[0], &out.nodes[1]);
    assert_eq!(facing.player, 1);
    assert_eq!(freq(facing, "QsQh", 0), 1.0);
    assert!(freq(root, "3s3d", 1) > 0.98);
    let [oop, ip] = out.root_values.as_ref().unwrap();
    assert!((root_ev(oop, "KsKh") - 10.0).abs() < 0.05);
    assert!((root_ev(oop, "3s3d") - 10.0).abs() < 0.05);
    assert!(root_ev(ip, "QsQh").abs() < 0.05);
}

/// A locked hand reports the lock's frequencies as given, and a later lock
/// overrides an earlier one for the hands they share.
#[test]
fn reports_the_locked_strategy_and_the_later_lock_wins() {
    let out = polarized(
        r#"[{"line": [], "strategy": {"check": 1}},
            {"line": [], "hands": "3d3s", "strategy": {"check": 0.3, "bet:10": 0.7}}]"#,
    );
    let root = &out.nodes[0];
    assert!((freq(root, "3s3d", 0) - 0.3).abs() < 1e-6);
    assert!((freq(root, "3s3d", 1) - 0.7).abs() < 1e-6);
    assert_eq!(freq(root, "KsKh", 0), 1.0);
}

const RIVER: &str = r#""board": "Qs 9h 4d 2c 7s", "oop_range": "AQ,KQs,99,JTs,65s",
    "ip_range": "QJs,TT,AJs,88,KTs", "pot": 10, "stack": 30,
    "river": {"bet": [66], "raise": [100]},
    "target_exploitability": 0.02, "max_iterations": 20000, "threads": 1,
    "lines": [[]], "root_values": true"#;

/// A step that names `kind` at `amount`.
fn step(kind: Kind, amount: f32) -> String {
    match kind {
        Kind::Check => "check".into(),
        Kind::Call => "call".into(),
        Kind::Fold => "fold".into(),
        Kind::AllIn => "allin".into(),
        Kind::Bet => format!("bet:{amount}"),
        Kind::Raise => format!("raise:{amount}"),
    }
}

/// Locking a player onto their equilibrium strategy leaves the game's values
/// where they were.
#[test]
fn a_lock_on_the_equilibrium_strategy_keeps_the_values() {
    let free = solve(&spot(&format!("{{{RIVER}}}"))).unwrap();
    let root = &free.nodes[0];
    let locks: Vec<String> = root
        .combos
        .iter()
        .map(|combo| {
            let shares: Vec<String> = root
                .actions
                .iter()
                .zip(&combo.strategy)
                .map(|(a, share)| format!("{:?}: {share}", step(a.kind, a.amount)))
                .collect();
            format!(
                r#"{{"line": [], "hands": "{}", "strategy": {{{}}}}}"#,
                combo.cards,
                shares.join(", ")
            )
        })
        .collect();
    let locked = solve(&spot(&format!(r#"{{{RIVER}, "locks": [{}]}}"#, locks.join(", ")))).unwrap();
    assert!(locked.exploitability_pct <= 0.02, "{}", locked.exploitability_pct);
    for (a, b) in root.combos.iter().zip(&locked.nodes[0].combos) {
        for (x, y) in a.strategy.iter().zip(&b.strategy) {
            assert!((x - y).abs() < 1e-5, "{}: {x} vs {y}", a.cards);
        }
    }
    let (free, locked) = (free.root_values.unwrap(), locked.root_values.unwrap());
    for t in 0..2 {
        for (a, b) in free[t].iter().zip(&locked[t]) {
            let (x, y) = (a.ev.unwrap(), b.ev.unwrap());
            assert!((x - y).abs() < 0.05, "{}: {x} vs {y}", a.cards);
        }
    }
}

/// An empty list of locks is no locks: the output is the same bit for bit.
#[test]
fn an_empty_list_of_locks_changes_nothing() {
    let plain = solve(&spot(&format!("{{{RIVER}}}"))).unwrap();
    let empty = solve(&spot(&format!(r#"{{{RIVER}, "locks": []}}"#))).unwrap();
    assert_eq!(json(plain), json(empty));
}

#[test]
fn rejects_bad_locks() {
    let err = |locks: &str| {
        let s = spot(&format!(r#"{{{RIVER}, "locks": {locks}}}"#));
        let solved = solve(&s).unwrap_err();
        assert_eq!(estimate(&s).unwrap_err(), solved);
        solved
    };
    let has = |locks: &str, part: &str| {
        let e = err(locks);
        assert!(e.contains(part), "{e}");
    };
    has(
        r#"[{"line": ["check", "check"], "strategy": {"check": 1}}]"#,
        "doesn't lead to a decision",
    );
    has(
        r#"[{"line": ["bet:6.6", "fold"], "strategy": {"check": 1}}]"#,
        "doesn't lead to a decision",
    );
    has(
        r#"[{"line": ["call"], "strategy": {"check": 1}}]"#,
        "isn't offered here",
    );
    has(
        r#"[{"line": ["3h"], "strategy": {"check": 1}}]"#,
        "a card where a player acts",
    );
    has(
        r#"[{"line": ["Qs"], "strategy": {"check": 1}}]"#,
        "already on the board",
    );
    has(r#"[{"line": [], "strategy": {"call": 1}}]"#, "isn't offered here");
    has(r#"[{"line": [], "strategy": {"jam": 1}}]"#, "unknown step");
    has(
        r#"[{"line": [], "strategy": {"bet:6": 0.5, "bet:7": 0.5}}]"#,
        "another key already has",
    );
    has(r#"[{"line": [], "strategy": {"check": 0.5}}]"#, "add up to");
    has(
        r#"[{"line": [], "strategy": {"check": 1.5, "bet:6.6": -0.5}}]"#,
        "zero or more",
    );
    has(r#"[{"line": [], "strategy": {}}]"#, "add up to");
    has(
        r#"[{"line": [], "hands": "AA", "strategy": {"check": 1}}]"#,
        "none of its hands",
    );
    has(
        r#"[{"line": [], "hands": "99:0.5", "strategy": {"check": 1}}]"#,
        "no weights",
    );
    has(
        r#"[{"line": [], "strategy": {"check": 1}}, {"line": ["jam"], "strategy": {"check": 1}}]"#,
        "lock 2:",
    );
    let many = vec![r#"{"line": [], "strategy": {"check": 1}}"#; 65].join(",");
    has(&format!("[{many}]"), "at most 64 locks");
}

#[test]
fn three_player_spots_refuse_locks() {
    let s: ThreeSpot = serde_json::from_str(
        r#"{"board": "Kc Td 7h 4s 2c", "ranges": ["AA", "KK", "QQ"], "pot": 10, "stacks": [20, 20, 20],
            "river": {"bet": [50]}, "target_exploitability": 0.5, "max_iterations": 10,
            "locks": [{"line": [], "strategy": {"check": 1}}]}"#,
    )
    .unwrap();
    assert!(solve_three(&s).unwrap_err().contains("locks"));
}

/// A turn spot where clubs and diamonds swap.
fn turn(isomorphism: bool, locks: &str) -> Solution {
    solve(&spot(&format!(
        r#"{{"board": "Qs 9s 4h 2h", "oop_range": "AQ,KQs,99,44,JTs", "ip_range": "QJs,TT,88,AJs",
            "pot": 10, "stack": 30,
            "turn": {{"bet": [66]}}, "river": {{"bet": [66]}},
            "target_exploitability": 0.05, "max_iterations": 4000, "threads": 2,
            "isomorphism": {isomorphism}, "lines": [[], ["check"]], "root_values": true,
            "locks": {locks}}}"#
    )))
    .unwrap()
}

/// "*" is the same lock on every river card.
#[test]
fn any_card_is_one_lock_per_card() {
    let board = parse_board("Qs 9s 4h 2h").unwrap();
    let each: Vec<String> = (0..52)
        .filter(|c| !board.contains(c))
        .map(|c| {
            format!(
                r#"{{"line": ["check", "check", "{}"], "hands": "AQ", "strategy": {{"check": 1}}}}"#,
                card_name(c)
            )
        })
        .collect();
    let star = turn(
        false,
        r#"[{"line": ["check", "check", "*"], "hands": "AQ", "strategy": {"check": 1}}]"#,
    );
    assert!(star.exploitability_pct <= 0.05, "{}", star.exploitability_pct);
    let free = turn(false, "[]");
    assert_ne!(
        json(turn(false, "[]")),
        json(turn(false, &format!("[{}]", each[..1].join(","))))
    );
    assert_eq!(json(star), json(turn(false, &format!("[{}]", each.join(",")))));
    assert_eq!(free.tree_nodes, turn(false, "[]").tree_nodes);
}

/// A lock that treats two suits alike keeps their shared subtrees and gives
/// the unreduced solution. One that tells them apart gives the sharing up.
#[test]
fn locks_keep_only_the_suit_swaps_they_respect() {
    let class = r#"[{"line": ["check", "check", "*"], "hands": "AQ,99", "strategy": {"check": 1}}]"#;
    let (whole, shared) = (turn(false, class), turn(true, class));
    assert!(shared.tree_nodes < whole.tree_nodes);
    assert_eq!(shared.tree_nodes, turn(true, "[]").tree_nodes);
    assert!(shared.exploitability_pct <= 0.05, "{}", shared.exploitability_pct);
    for (a, b) in whole.nodes.iter().zip(&shared.nodes) {
        for (x, y) in a.combos.iter().zip(&b.combos) {
            for (p, q) in x.strategy.iter().zip(&y.strategy) {
                assert!((p - q).abs() < 0.05, "{}: {p} vs {q}", x.cards);
            }
        }
    }
    let (whole, shared) = (whole.root_values.unwrap(), shared.root_values.unwrap());
    for t in 0..2 {
        for (a, b) in whole[t].iter().zip(&shared[t]) {
            let (x, y) = (a.ev.unwrap(), b.ev.unwrap());
            assert!((x - y).abs() < 0.05, "{}: {x} vs {y}", a.cards);
        }
    }

    let one_suit = r#"[{"line": ["check", "check", "*"], "hands": "AcQc", "strategy": {"check": 1}}]"#;
    assert_eq!(turn(true, one_suit).tree_nodes, whole_nodes());
    let one_card = r#"[{"line": ["check", "check", "7c"], "strategy": {"check": 1}}]"#;
    assert_eq!(turn(true, one_card).tree_nodes, whole_nodes());
}

fn whole_nodes() -> usize {
    let s = spot(
        r#"{"board": "Qs 9s 4h 2h", "oop_range": "AQ,KQs,99,44,JTs", "ip_range": "QJs,TT,88,AJs",
            "pot": 10, "stack": 30, "turn": {"bet": [66]}, "river": {"bet": [66]},
            "target_exploitability": 0.05, "max_iterations": 4000, "isomorphism": false}"#,
    );
    estimate(&s).unwrap().tree_nodes
}

#[test]
fn rejects_turn_locks_that_miss_the_card() {
    let err = |locks: &str| {
        let s = spot(&format!(
            r#"{{"board": "Qs 9s 4h 2h", "oop_range": "AQ,99", "ip_range": "QJs,TT",
                "pot": 10, "stack": 30, "turn": {{"bet": [66]}}, "river": {{"bet": [66]}},
                "target_exploitability": 0.5, "max_iterations": 10, "locks": {locks}}}"#
        ));
        estimate(&s).unwrap_err()
    };
    let e = err(r#"[{"line": ["check", "check", "check"], "strategy": {"check": 1}}]"#);
    assert!(e.contains("needs a card"), "{e}");
    let e = err(r#"[{"line": ["check", "check"], "strategy": {"check": 1}}]"#);
    assert!(e.contains("needs a card"), "{e}");
    let e = err(r#"[{"line": ["allin", "call", "*"], "strategy": {"check": 1}}]"#);
    assert!(e.contains("doesn't lead to a decision"), "{e}");
}

/// On a flop spot a lock two cards down holds on every turn and river, and
/// the players' values still add up to the pot.
#[test]
fn a_flop_spot_locks_the_river() {
    let (board, oop, ip) = ("Ks 7s 2s", "AA,77,KQs,As5s", "QQ,KJs:0.5,65s");
    let solved = |locks: &str| {
        solve(&spot(&format!(
            r#"{{"board": "{board}", "oop_range": "{oop}", "ip_range": "{ip}", "pot": 10, "stack": 40,
                "flop": {{"bet": [50]}}, "turn": {{"bet": [66]}}, "river": {{"bet": [66]}},
                "target_exploitability": 0.5, "max_iterations": 2000, "threads": 2,
                "root_values": true, "locks": {locks}}}"#
        )))
        .unwrap()
    };
    // IP gives up every river it is checked to after two streets of checks
    let out = solved(
        r#"[{"line": ["check", "check", "*", "check", "check", "*", "bet:6.6"], "strategy": {"fold": 1}}]"#,
    );
    assert!(out.exploitability_pct <= 0.5, "{}", out.exploitability_pct);
    let free = solved("[]");
    assert_eq!(out.tree_nodes, free.tree_nodes);
    let flop = parse_board(board).unwrap();
    let ranges = [parse_range(oop, &flop).unwrap(), parse_range(ip, &flop).unwrap()];
    let total = |values: &[Vec<RootValue>; 2], t: usize| -> f64 {
        let mut total = 0.0f64;
        let mut deals = 0.0f64;
        for (combo, value) in ranges[t].iter().zip(&values[t]) {
            let against: f32 = ranges[1 - t]
                .iter()
                .filter(|o| !combo.overlaps(o))
                .map(|o| o.weight)
                .sum();
            total += (combo.weight * against * value.ev.unwrap()) as f64;
            deals += (combo.weight * against) as f64;
        }
        total / deals
    };
    let (locked, free) = (out.root_values.unwrap(), free.root_values.unwrap());
    assert!((total(&locked, 0) + total(&locked, 1) - 10.0).abs() < 1e-3);
    // folding to every such bet can only cost IP
    assert!(total(&locked, 1) < total(&free, 1) + 0.05);
    assert!(total(&locked, 0) > total(&free, 0) - 0.05);
}
