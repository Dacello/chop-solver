use chop_solver::cards::{card_name, parse_card};
use chop_solver::equity::{combo_cards, combo_index, equities, COMBOS};
use chop_solver::preflop::deep::{solve_deep, DeepSolution, DeepSpot, LeafReport};
use chop_solver::preflop::{solve_preflop, PreflopSpot};
use chop_solver::range::parse_range;
use chop_solver::solve::{ComboReport, NodeReport};
use chop_solver::tree::Kind;
use serde_json::{json, Value};

fn solved(spot: &Value) -> DeepSolution {
    let spot: DeepSpot = serde_json::from_value(spot.clone()).unwrap();
    solve_deep(&spot).unwrap()
}

fn combo<'a>(node: &'a NodeReport, cards: &str) -> &'a ComboReport {
    node.combos.iter().find(|c| c.cards == cards).unwrap()
}

fn index(cards: &str) -> usize {
    combo_index(
        parse_card(&cards[0..2]).unwrap(),
        parse_card(&cards[2..4]).unwrap(),
    )
}

fn equity(a: &str, b: &str) -> f32 {
    equities().equity(index(a), index(b))
}

fn close(got: f32, want: f32, within: f32) -> bool {
    (got - want).abs() <= within
}

/// A range's weight per combo index.
fn dense(range: &str) -> Vec<f64> {
    let mut out = vec![0.0; COMBOS];
    for c in parse_range(range, &[]).unwrap() {
        out[combo_index(c.cards[0], c.cards[1])] = c.weight as f64;
    }
    out
}

/// A combo's weight in a range string, zero when it is left out.
fn weight_in(range: &str, cards: &str) -> f32 {
    dense(range)[index(cards)] as f32
}

/// One aces against one kings, 100 deep. Calling the open is worth 5 on the
/// flop for the 1.5 it costs, folding is worth nothing and shoving runs into
/// aces.
#[test]
fn calls_when_the_flop_is_worth_more_than_the_call() {
    let out = solved(&json!({
        "stack": 100, "responder_posted": 1, "dead": 0.5, "open": 2.5,
        "opener_range": "AsAh", "responder_range": "KsKh", "opener_may_fold": false,
        "leaves": {"call": {
            "opener": [{"hand": "AA", "ev": 4}],
            "responder": [{"hand": "KK", "ev": 5}]
        }},
        "target_exploitability": 0.0, "max_iterations": 300
    }));
    assert!(out.exploitability_pct <= 0.001, "{}", out.exploitability_pct);
    let [root, facing_open, facing_shove] = &out.nodes[..] else {
        panic!()
    };
    let kinds: Vec<Kind> = facing_open.actions.iter().map(|a| a.kind).collect();
    assert_eq!(kinds, [Kind::Fold, Kind::Call, Kind::AllIn]);
    assert_eq!(facing_open.actions[1].amount, 2.5);
    assert_eq!(facing_shove.line, ["raise:2.5", "allin"]);

    let kings = combo(facing_open, "KsKh");
    assert!(kings.strategy[1] > 0.999, "{:?}", kings.strategy);
    assert_eq!(kings.ev[0], Some(0.0));
    assert!(close(kings.ev[1].unwrap(), 5.0 - 1.5, 1e-4), "{:?}", kings.ev);
    // called by aces: equity in a 200.5 pot for the 99 more it costs
    let shove = equity("KsKh", "AsAh") * 200.5 - 99.0;
    assert!(close(kings.ev[2].unwrap(), shove, 0.01), "{:?}", kings.ev);
    // the opener's flop is worth 4 for the 2.5 it put in
    assert!(close(combo(root, "AsAh").ev[0].unwrap(), 4.0 - 2.5, 1e-3));

    let [leaf] = &out.leaves[..] else { panic!() };
    assert_eq!(leaf.name, "call");
    assert_eq!(leaf.line, ["raise:2.5", "call"]);
    assert_eq!((leaf.pot, leaf.stack), (5.5, 97.5));
    assert!(close(leaf.reach, 1.0, 1e-3));
    assert_eq!(leaf.opener_range, "AsAh:1");
    assert!(
        weight_in(&leaf.responder_range, "KsKh") > 0.999,
        "{}",
        leaf.responder_range
    );
    assert!(close(leaf.value_sum.unwrap(), 9.0, 1e-3));
}

/// The opener holds kings, the responder aces or seven-deuce, and the only
/// reply to the open is a 3-bet. Calling it is worth nothing on the flop, so
/// the opener shoves or folds. Seven-deuce 3-bets just often enough that
/// shoving and folding kings are worth the same, and the opener folds just
/// often enough that the bluff breaks even.
#[test]
fn threebet_bluffs_and_shoves_over_them_at_the_indifference_points() {
    let out = solved(&json!({
        "stack": 12, "responder_posted": 1, "dead": 0.5, "open": 2.5, "threebet": 6,
        "opener_range": "KsKh", "responder_range": "AdAc,7d2c", "opener_may_fold": false,
        "responder_may_call": false, "responder_may_shove": false,
        "leaves": {"threebet_call": {"opener": [], "responder": [], "missing_ev": 0}},
        "target_exploitability": 0.0005, "max_iterations": 50000
    }));
    assert!(out.exploitability_pct <= 0.0005, "{}", out.exploitability_pct);
    let [_, facing_open, facing_threebet, facing_fourbet] = &out.nodes[..] else {
        panic!()
    };
    assert_eq!(facing_threebet.line, ["raise:2.5", "raise:6"]);
    assert_eq!(facing_fourbet.line, ["raise:2.5", "raise:6", "allin"]);
    let kinds: Vec<Kind> = facing_threebet.actions.iter().map(|a| a.kind).collect();
    assert_eq!(kinds, [Kind::Fold, Kind::Call, Kind::AllIn]);

    // a shove into aces gets equity in a 24.5 pot for 12, and wins the 1.5
    // and the 5 the 3-bet added when seven-deuce folds; folding loses 2.5
    let vs_aces = equity("KsKh", "AdAc") * 24.5 - 12.0;
    let bluff = (-2.5 - vs_aces) / (6.5 + 2.5);
    // a bluff wins 4 when the opener folds and loses 5 when it shoves
    let fold = 5.0 / 9.0;

    assert!(combo(facing_open, "AdAc").strategy[1] > 0.99);
    let got = combo(facing_open, "7d2c").strategy[1];
    assert!(close(got, bluff, 0.01), "bluffs {got}, want {bluff}");
    let kings = combo(facing_threebet, "KsKh");
    assert!(close(kings.strategy[0], fold, 0.01), "{:?}", kings.strategy);
    assert!(kings.strategy[1] < 0.01);
    assert!(close(kings.ev[0].unwrap(), -2.5, 1e-3));
    assert!(close(kings.ev[1].unwrap(), -6.0, 1e-3));
    assert!(close(kings.ev[2].unwrap(), -2.5, 0.02), "{:?}", kings.ev);
    assert!(combo(facing_fourbet, "AdAc").strategy[1] > 0.99);
    assert!(combo(facing_fourbet, "7d2c").strategy[1] < 0.01);
    assert!(close(combo(facing_fourbet, "7d2c").ev[0].unwrap(), -5.0, 1e-3));
    assert!(close(facing_threebet.opponent_reach, (1.0 + bluff) / 2.0, 0.01));
}

/// The 3-bet is called: each player's flop value less what they put in.
#[test]
fn a_called_threebet_pays_the_flop_value_less_the_chips_put_in() {
    let out = solved(&json!({
        "stack": 100, "opener_posted": 0.5, "responder_posted": 1, "open": 3, "threebet": 11,
        "opener_range": "QhQd", "responder_range": "JcJd", "opener_may_fold": false,
        "opener_may_shove": false, "responder_may_call": false, "responder_may_shove": false,
        "leaves": {"threebet_call": {
            "opener": [{"cards": "QhQd", "weight": 1.0, "ev": 12}],
            "responder": [{"cards": "JdJc", "weight": 1.0, "ev": 20}]
        }},
        "target_exploitability": 0.0, "max_iterations": 300
    }));
    assert!(out.exploitability_pct <= 0.001, "{}", out.exploitability_pct);
    let [root, facing_open, facing_threebet] = &out.nodes[..] else {
        panic!()
    };
    // folding to the 3-bet loses the 2.5 the open added, calling makes 12 for 10.5
    let queens = combo(facing_threebet, "QhQd");
    assert!(queens.strategy[1] > 0.999);
    assert!(close(queens.ev[0].unwrap(), -2.5, 1e-4));
    assert!(close(queens.ev[1].unwrap(), 12.0 - 10.5, 1e-4));
    assert!(close(combo(root, "QhQd").ev[0].unwrap(), 1.5, 1e-3));
    let jacks = combo(facing_open, "JdJc");
    assert!(jacks.strategy[1] > 0.999);
    assert!(close(jacks.ev[1].unwrap(), 20.0 - 10.0, 1e-3));

    let [leaf] = &out.leaves[..] else { panic!() };
    assert_eq!(leaf.name, "threebet_call");
    assert_eq!(leaf.line, ["raise:3", "raise:11", "call"]);
    assert_eq!((leaf.pot, leaf.stack), (22.0, 89.0));
    assert!(close(leaf.value_sum.unwrap(), 32.0, 1e-3));
}

/// The opener's ace-king of spades can't be dealt against the responder's
/// aces with the ace of spades, so it only ever meets the seven-deuce that
/// folds.
#[test]
fn a_hand_only_meets_the_hands_it_can_be_dealt_against() {
    let out = solved(&json!({
        "stack": 100, "responder_posted": 1, "dead": 0.5, "open": 2.5,
        "opener_range": "AsKs,QhQd", "responder_range": "AsAh,7c2d", "opener_may_fold": false,
        "responder_may_shove": false,
        "leaves": {"call": {
            "opener": [{"hand": "AKs", "ev": 3}, {"hand": "QQ", "ev": 6}],
            "responder": [{"hand": "AA", "ev": 9}, {"hand": "72o", "ev": 0.5}]
        }},
        "target_exploitability": 0.0, "max_iterations": 300
    }));
    let [root, facing_open] = &out.nodes[..] else {
        panic!()
    };
    assert!(combo(facing_open, "AsAh").strategy[1] > 0.999);
    assert!(combo(facing_open, "7c2d").strategy[1] < 0.001);
    assert!(close(combo(facing_open, "AsAh").ev[1].unwrap(), 7.5, 1e-3));
    assert!(close(combo(facing_open, "7c2d").ev[1].unwrap(), -1.0, 1e-3));
    // ace-king takes the 1.5 every time; queens take it half the time and
    // see a flop worth 6 for 2.5 the other half
    assert!(close(combo(root, "AsKs").ev[0].unwrap(), 1.5, 1e-3));
    assert!(close(
        combo(root, "QhQd").ev[0].unwrap(),
        0.5 * 1.5 + 0.5 * 3.5,
        1e-3
    ));

    // one of the three deals sees the flop, and only queens against aces
    let [leaf] = &out.leaves[..] else { panic!() };
    assert!(close(leaf.reach, 1.0 / 3.0, 1e-3), "{}", leaf.reach);
    assert!(close(leaf.value_sum.unwrap(), 6.0 + 9.0, 1e-3));
    assert_eq!(weight_in(&leaf.opener_range, "AsKs"), 1.0);
    assert_eq!(weight_in(&leaf.opener_range, "QhQd"), 1.0);
    assert!(weight_in(&leaf.responder_range, "AsAh") > 0.999);
    assert!(weight_in(&leaf.responder_range, "7c2d") < 0.001);
}

const SHOVE_OR_FOLD: [&str; 2] = [
    r#"{"stack": 20, "responder_posted": 1, "dead": 0.5, "open": 2.5,
        "target_exploitability": 0.05, "max_iterations": 5000"#,
    r#"{"stack": 16, "opener_posted": 0.5, "responder_posted": 1, "open": 3,
        "opener_range": "22+,A2s+,KTs+,ATo+", "responder_range": "55+,AJs+,AKo,T9s:0.5",
        "opener_may_fold": false, "target_exploitability": 0.01, "max_iterations": 5000"#,
];

/// With the call and the 3-bet switched off the game is the shove-or-fold
/// game, and the two solvers agree on it.
#[test]
fn without_a_call_or_a_threebet_it_is_the_shove_or_fold_solve() {
    for text in SHOVE_OR_FOLD {
        let spot: PreflopSpot = serde_json::from_str(&format!("{text}}}")).unwrap();
        let want = solve_preflop(&spot).unwrap();
        let spot: DeepSpot =
            serde_json::from_str(&format!(r#"{text}, "responder_may_call": false}}"#)).unwrap();
        let got = solve_deep(&spot).unwrap();

        assert!(got.leaves.is_empty());
        assert_eq!(got.iterations, want.iterations);
        assert_eq!(got.stopped, want.stopped);
        assert!((got.exploitability_pct - want.exploitability_pct).abs() < 1e-3);
        assert_eq!(got.nodes.len(), want.nodes.len());
        let mut worst = 0.0f32;
        for (g, w) in got.nodes.iter().zip(&want.nodes) {
            assert_eq!((&g.line, g.player, &g.actions), (&w.line, w.player, &w.actions));
            assert!(close(g.opponent_reach, w.opponent_reach, 1e-4));
            assert_eq!(g.combos.len(), w.combos.len());
            for (a, b) in g.combos.iter().zip(&w.combos) {
                assert_eq!((&a.cards, a.weight), (&b.cards, b.weight));
                worst = worst.max((a.reach - b.reach).abs());
                for (x, y) in a.strategy.iter().zip(&b.strategy) {
                    worst = worst.max((x - y).abs());
                }
                for (x, y) in a.ev.iter().zip(&b.ev) {
                    assert_eq!(x.is_some(), y.is_some());
                    worst = worst.max((x.unwrap_or(0.0) - y.unwrap_or(0.0)).abs());
                }
            }
        }
        // the two add the same terms in a different order
        assert!(worst < 1e-4, "strategies or EVs differ by {worst}");
    }
}

const RANKS: &str = "AKQJT98765432";

/// The 169 hand classes.
fn classes() -> Vec<String> {
    let ranks: Vec<char> = RANKS.chars().collect();
    let mut out = Vec::new();
    for (i, a) in ranks.iter().enumerate() {
        out.push(format!("{a}{a}"));
        for b in &ranks[i + 1..] {
            out.push(format!("{a}{b}s"));
            out.push(format!("{a}{b}o"));
        }
    }
    out
}

/// A hand class's all-in equity against a range.
fn class_equity(class: &str, against: &[f64]) -> f64 {
    let table = equities();
    let c = parse_range(class, &[]).unwrap()[0];
    let h = combo_index(c.cards[0], c.cards[1]);
    let (mut won, mut dealt) = (0.0, 0.0);
    for (g, w) in against.iter().enumerate() {
        if table.wins(h, g).is_some() {
            won += w * table.equity(h, g) as f64;
            dealt += w;
        }
    }
    won / dealt
}

/// Made-up leaf values for testing, not flop solves: a share of the pot
/// that grows with the hand's all-in equity against the other player's
/// starting range, steeper by `slope`, scaled by `edge`.
fn synthetic(pot: f64, against: &[f64], slope: f64, edge: f64) -> Value {
    classes()
        .iter()
        .map(|class| {
            let share = (0.5 + slope * (class_equity(class, against) - 0.5)).clamp(0.0, 1.0);
            json!({"hand": class, "ev": pot * share * edge})
        })
        .collect()
}

const WIDE_OPEN: &str = "22+,A2s+,K2s+,Q5s+,J7s+,T7s+,97s+,86s+,75s+,64s+,54s,A2o+,K8o+,Q9o+,J9o+,T9o";
const DEFEND: &str = "22+,A2s+,K2s+,Q2s+,J4s+,T6s+,96s+,85s+,75s+,64s+,53s+,43s,A2o+,K7o+,Q8o+,J8o+,T8o+,98o";

/// A spot with every action, and synthetic leaf values that don't add up to
/// the pot.
fn every_action(stack: f64, may_fold: bool) -> Value {
    let (open, threebet, dead) = (2.5, 9.0, 0.5);
    let (opener, responder) = (dense(WIDE_OPEN), dense(DEFEND));
    json!({
        "stack": stack, "responder_posted": 1, "dead": dead, "open": open, "threebet": threebet,
        "opener_range": WIDE_OPEN, "responder_range": DEFEND, "opener_may_fold": may_fold,
        "leaves": {
            "call": {
                "opener": synthetic(2.0 * open + dead, &responder, 1.2, 1.05),
                "responder": synthetic(2.0 * open + dead, &opener, 1.2, 0.9)
            },
            "threebet_call": {
                "opener": synthetic(2.0 * threebet + dead, &responder, 1.8, 1.05),
                "responder": synthetic(2.0 * threebet + dead, &opener, 1.8, 0.9)
            }
        },
        "target_exploitability": 0.02, "max_iterations": 20000
    })
}

/// A leaf's values per combo for the opener and the responder.
fn leaf_values(spot: &Value, name: &str) -> [Vec<f64>; 2] {
    ["opener", "responder"].map(|who| {
        let mut out = vec![0.0; COMBOS];
        for entry in spot["leaves"][name][who].as_array().unwrap() {
            let ev = entry["ev"].as_f64().unwrap();
            for c in parse_range(entry["hand"].as_str().unwrap(), &[]).unwrap() {
                out[combo_index(c.cards[0], c.cards[1])] = ev;
            }
        }
        out
    })
}

/// A node's weights and average strategy per combo index.
fn strategy(node: &NodeReport) -> (Vec<f64>, Vec<Vec<f64>>) {
    let mut weight = vec![0.0; COMBOS];
    let mut freq = vec![vec![0.0; COMBOS]; node.actions.len()];
    for c in &node.combos {
        weight[index(&c.cards)] = c.weight as f64;
        for (a, s) in c.strategy.iter().enumerate() {
            freq[a][index(&c.cards)] = *s as f64;
        }
    }
    (weight, freq)
}

/// Each player's value and best-response value per deal, worked out one
/// pair of hands at a time from the reported strategies. The spot has every
/// action.
fn brute_values(spot: &Value, out: &DeepSolution) -> ([f64; 2], [f64; 2]) {
    let table = equities();
    let amount = |key: &str| spot[key].as_f64().unwrap_or(0.0);
    let (stack, open, threebet) = (amount("stack"), amount("open"), amount("threebet"));
    let posted = [amount("opener_posted"), amount("responder_posted")];
    let pot = posted[0] + posted[1] + amount("dead");
    let showdown = 2.0 * stack + amount("dead");
    let may_fold = spot["opener_may_fold"].as_bool().unwrap();
    let (call, called) = (leaf_values(spot, "call"), leaf_values(spot, "threebet_call"));

    let [root, facing_open, facing_threebet, facing_fourbet, facing_shove] = &out.nodes[..] else {
        panic!()
    };
    let (wo, first) = strategy(root);
    let opens = &first[usize::from(may_fold)];
    let (wr, reply) = strategy(facing_open);
    let (_, over) = strategy(facing_threebet);
    let (_, last) = strategy(facing_fourbet);
    let (_, snap) = strategy(facing_shove);

    let (mut held, mut best, mut deals) = ([0.0; 2], [0.0; 2], 0.0);
    for h in 0..COMBOS {
        // the opener's lines: stolen blinds, the called open, then fold,
        // call or shove over the 3-bet and fold or call against the shove
        let (mut steal, mut flop) = (0.0, 0.0);
        let (mut three, mut all_in) = ([0.0; 3], [0.0; 2]);
        for g in 0..COMBOS {
            if table.wins(h, g).is_none() {
                continue;
            }
            deals += wo[h] * wr[g];
            let run_out = table.equity(h, g) as f64 * showdown - (stack - posted[0]);
            steal += wr[g] * reply[0][g] * pot;
            flop += wr[g] * reply[1][g] * (call[0][h] - (open - posted[0]));
            let raised = wr[g] * reply[2][g];
            three[0] -= raised * (open - posted[0]);
            three[1] += raised * (called[0][h] - (threebet - posted[0]));
            three[2] += raised * (last[0][g] * (pot + threebet - posted[1]) + last[1][g] * run_out);
            let shoved = wr[g] * reply[3][g];
            all_in[0] -= shoved * (open - posted[0]);
            all_in[1] += shoved * run_out;
        }
        let mix = |values: &[f64], freq: &[Vec<f64>]| -> f64 {
            values.iter().zip(freq).map(|(v, f)| v * f[h]).sum()
        };
        let top = |values: &[f64]| values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let played = steal + flop + mix(&three, &over) + mix(&all_in, &snap);
        let ideal = steal + flop + top(&three) + top(&all_in);
        held[0] += wo[h] * opens[h] * played;
        best[0] += wo[h] * if may_fold { ideal.max(0.0) } else { ideal };
    }
    for g in 0..COMBOS {
        // the responder's lines: a walk, then fold, call, 3-bet or shove
        let (mut walk, mut replies) = (0.0, [0.0; 4]);
        let mut fourbet = [0.0; 2];
        for h in 0..COMBOS {
            if table.wins(g, h).is_none() {
                continue;
            }
            let run_out = table.equity(g, h) as f64 * showdown - (stack - posted[1]);
            let stolen = pot + open - posted[0];
            walk += wo[h] * (1.0 - opens[h]) * pot;
            let opened = wo[h] * opens[h];
            replies[1] += opened * (call[1][g] - (open - posted[1]));
            replies[2] +=
                opened * (over[0][h] * stolen + over[1][h] * (called[1][g] - (threebet - posted[1])));
            fourbet[0] -= opened * over[2][h] * (threebet - posted[1]);
            fourbet[1] += opened * over[2][h] * run_out;
            replies[3] += opened * (snap[0][h] * stolen + snap[1][h] * run_out);
        }
        let facing = last[0][g] * fourbet[0] + last[1][g] * fourbet[1];
        let mut played = walk;
        let mut ideal = f64::NEG_INFINITY;
        for (a, value) in replies.iter().enumerate() {
            let (mixed, top) = if a == 2 {
                (value + facing, value + fourbet[0].max(fourbet[1]))
            } else {
                (*value, *value)
            };
            played += reply[a][g] * mixed;
            ideal = ideal.max(top);
        }
        held[1] += wr[g] * played;
        best[1] += wr[g] * (walk + ideal);
    }
    (held.map(|v| v / deals), best.map(|v| v / deals))
}

/// The reported exploitability matches a best response worked out one pair
/// of hands at a time, with the leaf values held fixed.
#[test]
fn reports_the_gain_of_an_exact_best_response() {
    let spot = every_action(40.0, true);
    let out = solved(&spot);
    assert!(out.exploitability_pct <= 0.02, "{}", out.exploitability_pct);
    assert_eq!(out.nodes.len(), 5);
    let (held, best) = brute_values(&spot, &out);
    let brute = (best[0] - held[0] + best[1] - held[1]) / 2.0 / 1.5 * 100.0;
    assert!(brute >= -1e-6, "{brute}");
    assert!(
        (brute - out.exploitability_pct).abs() < 0.005,
        "{brute} vs {}",
        out.exploitability_pct
    );
}

/// Every chip is accounted for: the two players' values add up to the pot,
/// plus what the leaf values add or take where they don't sum to the leaf's
/// pot.
#[test]
fn values_add_up_to_the_pot_and_the_leaf_surplus() {
    let spot = every_action(40.0, false);
    let out = solved(&spot);
    let (held, _) = brute_values(&spot, &out);
    assert_eq!(out.leaves.len(), 2);
    let mut surplus = 0.0;
    for leaf in &out.leaves {
        assert!(leaf.reach > 0.01, "{} reach {}", leaf.name, leaf.reach);
        surplus += (leaf.reach * (leaf.value_sum.unwrap() - leaf.pot)) as f64;
    }
    assert!(
        surplus.abs() > 0.01,
        "the synthetic values should not be consistent"
    );
    let total = held[0] + held[1];
    assert!(
        (total - 1.5 - surplus).abs() < 0.002,
        "{total} vs {}",
        1.5 + surplus
    );

    // the root EVs the solver reports are the same values
    let (opener, responder) = (dense(WIDE_OPEN), dense(DEFEND));
    let table = equities();
    let (mut reported, mut deals) = (0.0, 0.0);
    for c in &out.nodes[0].combos {
        let h = index(&c.cards);
        let against: f64 = (0..COMBOS)
            .filter(|&g| table.wins(h, g).is_some())
            .map(|g| responder[g])
            .sum();
        deals += opener[h] * against;
        reported += opener[h] * against * c.ev[0].unwrap() as f64;
    }
    assert!((reported / deals - held[0]).abs() < 0.002);
}

/// When both players' values at a leaf add up to its pot for every pair of
/// hands, the game is zero-sum and the players' values add up to the pot.
#[test]
fn with_values_that_share_the_leaf_pot_the_players_share_the_pot() {
    let mut spot = every_action(40.0, false);
    let split = |pot: f64, opener: f64| {
        let side = |share: f64| -> Value {
            classes()
                .iter()
                .map(|class| json!({"hand": class, "ev": pot * share}))
                .collect()
        };
        json!({"opener": side(opener), "responder": side(1.0 - opener)})
    };
    spot["leaves"]["call"] = split(5.5, 0.5);
    spot["leaves"]["threebet_call"] = split(18.5, 0.6);
    let out = solved(&spot);
    assert!(out.exploitability_pct <= 0.02, "{}", out.exploitability_pct);
    for leaf in &out.leaves {
        if leaf.reach > 1e-4 {
            assert!(close(leaf.value_sum.unwrap(), leaf.pot, 1e-3), "{}", leaf.name);
        }
    }
    let (held, best) = brute_values(&spot, &out);
    assert!((held[0] + held[1] - 1.5).abs() < 0.002, "{held:?}");
    // in a zero-sum game the best responses bound the value from both sides
    assert!(best[0] >= held[0] - 1e-6 && best[1] >= held[1] - 1e-6);
}

/// A 100 big blind spot with every hand for the responder and synthetic
/// leaf values, solved to the target.
#[test]
fn solves_a_hundred_big_blinds_under_the_target() {
    let (open, threebet, dead) = (2.5, 11.0, 0.5);
    let (opener, everyone) = (dense(WIDE_OPEN), vec![1.0; COMBOS]);
    let spot = json!({
        "stack": 100, "responder_posted": 1, "dead": dead, "open": open, "threebet": threebet,
        "opener_range": WIDE_OPEN, "opener_may_fold": false,
        "leaves": {
            "call": {
                "opener": synthetic(2.0 * open + dead, &everyone, 1.2, 1.05),
                "responder": synthetic(2.0 * open + dead, &opener, 1.2, 0.9)
            },
            "threebet_call": {
                "opener": synthetic(2.0 * threebet + dead, &everyone, 1.8, 1.05),
                "responder": synthetic(2.0 * threebet + dead, &opener, 1.8, 0.9)
            }
        },
        "target_exploitability": 0.05, "max_iterations": 20000
    });
    let out = solved(&spot);
    assert!(out.exploitability_pct <= 0.05, "{}", out.exploitability_pct);
    assert_eq!(out.nodes.len(), 5);
    assert_eq!(out.nodes[1].combos.len(), COMBOS);
    // aces never fold to the open, and seven-deuce never puts the stack in
    let facing_open = &out.nodes[1];
    assert!(combo(facing_open, "AsAh").strategy[0] < 0.01);
    assert!(combo(facing_open, "7d2c").strategy[3] < 0.01);
    // combos of one hand class play alike
    let (a, b) = (combo(facing_open, "KsQs"), combo(facing_open, "KhQh"));
    for (x, y) in a.strategy.iter().zip(&b.strategy) {
        assert!((x - y).abs() < 0.05, "{:?} vs {:?}", a.strategy, b.strategy);
    }
    // the ranges that see each flop are ones the postflop solver reads
    for leaf in &out.leaves {
        assert!(!parse_range(&leaf.opener_range, &[]).unwrap().is_empty());
        assert!(!parse_range(&leaf.responder_range, &[]).unwrap().is_empty());
    }
}

/// Every combo's share of `pot` when the hand is checked down against
/// `against`, or `fallback` for a combo that range can't be dealt to.
fn checked_down(pot: f64, against: &[f64], fallback: &[f64]) -> Vec<f64> {
    let table = equities();
    (0..COMBOS)
        .map(|h| {
            let (mut won, mut dealt) = (0.0, 0.0);
            for (g, w) in against.iter().enumerate() {
                if *w > 0.0 && table.wins(h, g).is_some() {
                    won += w * table.equity(h, g) as f64;
                    dealt += w;
                }
            }
            if dealt > 1e-9 {
                pot * won / dealt
            } else {
                fallback[h]
            }
        })
        .collect()
}

fn entries(values: &[f64]) -> Value {
    values
        .iter()
        .enumerate()
        .map(|(h, v)| {
            let [a, b] = combo_cards(h);
            json!({"hand": format!("{}{}", card_name(a), card_name(b)), "ev": v})
        })
        .collect()
}

/// The outer loop on a game whose flops need no solver: after a call the
/// hand is checked down, so a combo's flop value is its all-in equity in
/// the leaf's pot against the range that gets there. Solving with values
/// from the last pass's ranges, averaged over the passes, ends on values
/// that add up to the pot over the ranges that come out.
#[test]
fn the_outer_loop_settles_on_values_that_match_its_ranges() {
    let (open, threebet, dead) = (2.5, 9.0, 0.5);
    let pots = [2.0 * open + dead, 2.0 * threebet + dead];
    let mut spot = every_action(40.0, false);
    let start = [dense(WIDE_OPEN), dense(DEFEND)];
    let flat = [vec![0.0; COMBOS], vec![0.0; COMBOS]];
    // values[leaf][player], first against the starting ranges
    let mut values: Vec<[Vec<f64>; 2]> = pots
        .iter()
        .map(|pot| [0, 1].map(|p| checked_down(*pot, &start[1 - p], &flat[p])))
        .collect();
    // how far each leaf's values are from adding up to its pot
    let off = |out: &DeepSolution| -> Vec<f32> {
        let gap = |leaf: &LeafReport| (leaf.value_sum.unwrap() - leaf.pot).abs() / leaf.pot;
        out.leaves.iter().map(gap).collect()
    };
    let mut first = Vec::new();
    let mut last = Vec::new();
    for pass in 1..=25 {
        for (name, value) in ["call", "threebet_call"].iter().zip(&values) {
            spot["leaves"][name] = json!({"opener": entries(&value[0]), "responder": entries(&value[1])});
        }
        let out = solved(&spot);
        assert!(out.exploitability_pct <= 0.02, "{}", out.exploitability_pct);
        for (i, leaf) in out.leaves.iter().enumerate() {
            assert!(leaf.reach > 0.01, "{} reach {}", leaf.name, leaf.reach);
            let ranges = [dense(&leaf.opener_range), dense(&leaf.responder_range)];
            for p in 0..2 {
                let fresh = checked_down(pots[i], &ranges[1 - p], &values[i][p]);
                for (old, new) in values[i][p].iter_mut().zip(&fresh) {
                    *old += (new - *old) / pass as f64;
                }
            }
        }
        last = off(&out);
        if pass == 1 {
            first = last.clone();
        }
    }
    assert!(first[0] > 0.03 && first[1] > 0.1, "{first:?}");
    assert!(last[0] < 0.005 && last[1] < 0.02, "{last:?}");
}
