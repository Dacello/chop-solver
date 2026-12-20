use chop_solver::cards::parse_card;
use chop_solver::equity::{combo_index, equities, COMBOS};
use chop_solver::preflop::{solve_preflop, PreflopSolution, PreflopSpot};
use chop_solver::range::parse_range;
use chop_solver::solve::{ComboReport, NodeReport};

fn solved(json: &str) -> PreflopSolution {
    let spot: PreflopSpot = serde_json::from_str(json).unwrap();
    solve_preflop(&spot).unwrap()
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

/// One hand each: kings can only fold or shove into aces, and shoving loses.
#[test]
fn kings_fold_to_aces() {
    let out = solved(
        r#"{"stack": 20, "responder_posted": 1, "dead": 0.5, "open": 2.5,
            "opener_range": "AsAh", "responder_range": "KsKh", "opener_may_fold": false,
            "target_exploitability": 0.001, "max_iterations": 5000}"#,
    );
    assert!(out.exploitability_pct <= 0.001, "{}", out.exploitability_pct);
    let [root, facing_open, facing_shove] = &out.nodes[..] else {
        panic!()
    };
    assert_eq!(root.actions.len(), 1);
    assert_eq!(facing_open.line, ["raise:2.5"]);
    assert_eq!(facing_shove.line, ["raise:2.5", "allin"]);

    let kings = combo(facing_open, "KsKh");
    assert!(kings.strategy[1] < 0.01, "{:?}", kings.strategy);
    // called every time: equity in a 40.5 pot for the 19 more it costs
    let shove = equity("KsKh", "AsAh") * 40.5 - 19.0;
    assert!((kings.ev[1].unwrap() - shove).abs() < 0.01, "{:?}", kings.ev);
    assert_eq!(kings.ev[0], Some(0.0));

    let aces = combo(facing_shove, "AsAh");
    assert!(aces.strategy[1] > 0.99);
    // the open takes the 1.5 in the pot
    assert!((combo(root, "AsAh").ev[0].unwrap() - 1.5).abs() < 0.01);
}

/// The opener holds kings, the responder aces or seven-deuce. The responder
/// bluffs just often enough that calling and folding kings are worth the
/// same, and the opener calls just often enough that the bluff breaks even.
#[test]
fn bluffs_and_bluff_catches_at_the_indifference_points() {
    let out = solved(
        r#"{"stack": 20, "responder_posted": 1, "dead": 0.5, "open": 2.5,
            "opener_range": "KsKh", "responder_range": "AdAc,7d2c", "opener_may_fold": false,
            "target_exploitability": 0.0005, "max_iterations": 50000}"#,
    );
    assert!(out.exploitability_pct <= 0.0005, "{}", out.exploitability_pct);
    let (showdown, to_call, steal) = (40.5, 20.0, 1.5 + 2.5);
    // per shove, calling wins equity * 40.5 - 20 and folding loses the 2.5 open
    let vs_aces = equity("KsKh", "AdAc") * showdown - to_call;
    let vs_bluff = equity("KsKh", "7d2c") * showdown - to_call;
    let bluff = -(vs_aces + 2.5) / (vs_bluff + 2.5);
    // a bluff wins 4 when it works and equity * 40.5 - 19 when called
    let called = equity("7d2c", "KsKh") * showdown - 19.0;
    let call = steal / (steal - called);

    let facing_open = &out.nodes[1];
    assert!(combo(facing_open, "AdAc").strategy[1] > 0.99);
    let got = combo(facing_open, "7d2c").strategy[1];
    assert!((got - bluff).abs() < 0.01, "bluffs {got}, want {bluff}");
    let got = combo(&out.nodes[2], "KsKh").strategy[1];
    assert!((got - call).abs() < 0.01, "calls {got}, want {call}");
    assert!((out.nodes[2].opponent_reach - (1.0 + bluff) / 2.0).abs() < 0.01);
}

/// What the best reply to `out` gains over the pot, as a percent of the pot,
/// worked out one pair of hands at a time.
fn brute_exploitability(spot: &PreflopSpot, out: &PreflopSolution) -> f64 {
    let table = equities();
    let dense = |node: &NodeReport, action: usize| {
        let (mut weight, mut freq) = (vec![0.0f64; COMBOS], vec![0.0f64; COMBOS]);
        for c in &node.combos {
            weight[index(&c.cards)] = c.weight as f64;
            freq[index(&c.cards)] = *c.strategy.get(action).unwrap_or(&1.0) as f64;
        }
        (weight, freq)
    };
    let may_fold = out.nodes[0].actions.len() == 2;
    let (wo, open) = dense(&out.nodes[0], usize::from(may_fold));
    let (wr, shove) = dense(&out.nodes[1], 1);
    let (_, call) = dense(&out.nodes[2], 1);
    let pot = (spot.opener_posted + spot.responder_posted + spot.dead) as f64;
    let showdown = (2.0 * spot.stack + spot.dead) as f64;
    let open_cost = (spot.open - spot.opener_posted) as f64;
    let (mut best, mut deals) = (0.0, 0.0);
    for (h, own) in wo.iter().enumerate() {
        let (mut steal, mut fold, mut called) = (0.0, 0.0, 0.0);
        for g in 0..COMBOS {
            let Some(_) = table.wins(h, g) else { continue };
            deals += own * wr[g];
            steal += wr[g] * (1.0 - shove[g]) * pot;
            fold -= wr[g] * shove[g] * open_cost;
            let won = table.equity(h, g) as f64 * showdown - (spot.stack - spot.opener_posted) as f64;
            called += wr[g] * shove[g] * won;
        }
        let opened = steal + fold.max(called);
        best += own * if may_fold { opened.max(0.0) } else { opened };
    }
    for (g, own) in wr.iter().enumerate() {
        let (mut walk, mut shoved) = (0.0, 0.0);
        for h in 0..COMBOS {
            let Some(_) = table.wins(g, h) else { continue };
            walk += wo[h] * (1.0 - open[h]) * pot;
            let won = table.equity(g, h) as f64 * showdown - (spot.stack - spot.responder_posted) as f64;
            shoved += wo[h] * open[h] * (call[h] * won + (1.0 - call[h]) * (pot + open_cost));
        }
        best += own * (walk + shoved.max(0.0));
    }
    (best / deals - pot) / 2.0 / pot * 100.0
}

const BUTTON_VS_BIG_BLIND: &str = r#"{"stack": 20, "responder_posted": 1, "dead": 0.5, "open": 2.5,
    "target_exploitability": 0.05, "max_iterations": 5000}"#;

/// Every hand for both players, 20 big blinds deep.
#[test]
fn solves_every_hand_under_the_target() {
    let spot: PreflopSpot = serde_json::from_str(BUTTON_VS_BIG_BLIND).unwrap();
    let out = solve_preflop(&spot).unwrap();
    assert!(out.exploitability_pct <= 0.05, "{}", out.exploitability_pct);
    let brute = brute_exploitability(&spot, &out);
    assert!(
        (brute - out.exploitability_pct).abs() < 0.01,
        "{brute} vs {}",
        out.exploitability_pct
    );

    let [root, facing_open, facing_shove] = &out.nodes[..] else {
        panic!()
    };
    assert_eq!(root.combos.len(), COMBOS);
    assert!(combo(root, "AsAh").strategy[1] > 0.99);
    assert!(combo(facing_open, "AsAh").strategy[1] > 0.99);
    assert!(combo(facing_shove, "AsAh").strategy[1] > 0.99);
    assert!(combo(facing_open, "7d2c").strategy[1] < 0.01);
    assert!(combo(facing_shove, "7d2c").strategy[1] < 0.01);
    // aces make more by opening than the 1.5 in the pot
    assert!(combo(root, "AsAh").ev[1].unwrap() > 1.5);
    // a hand that folds to the shove loses the open
    assert_eq!(combo(facing_shove, "7d2c").ev[0], Some(-2.5));

    // combos of one hand class play alike
    let (a, b) = (combo(facing_open, "KsQs"), combo(facing_open, "KhQh"));
    assert!((a.strategy[1] - b.strategy[1]).abs() < 0.02);
    assert!((a.ev[1].unwrap() - b.ev[1].unwrap()).abs() < 0.01);
}

/// The two players' values add up to the pot.
#[test]
fn values_add_up_to_the_pot() {
    let out = solved(
        r#"{"stack": 16, "opener_posted": 0.5, "responder_posted": 1, "open": 3,
            "opener_range": "22+,A2s+,KTs+,ATo+", "responder_range": "55+,AJs+,AKo,T9s:0.5",
            "target_exploitability": 0.01, "max_iterations": 5000}"#,
    );
    assert!(out.exploitability_pct <= 0.01, "{}", out.exploitability_pct);
    let table = equities();
    let opener = parse_range("22+,A2s+,KTs+,ATo+", &[]).unwrap();
    let responder = parse_range("55+,AJs+,AKo,T9s:0.5", &[]).unwrap();
    let id = |c: &chop_solver::range::Combo| combo_index(c.cards[0], c.cards[1]);
    let mut deals = 0.0f64;
    for h in &opener {
        for g in &responder {
            if table.wins(id(h), id(g)).is_some() {
                deals += (h.weight * g.weight) as f64;
            }
        }
    }
    let against = |own: usize, other: &[chop_solver::range::Combo]| -> f64 {
        other
            .iter()
            .filter(|g| table.wins(own, id(g)).is_some())
            .map(|g| g.weight as f64)
            .sum()
    };
    let mut total = 0.0f64;
    for c in &out.nodes[0].combos {
        let ev = c.strategy[1] * c.ev[1].unwrap();
        total += c.weight as f64 * ev as f64 * against(index(&c.cards), &responder);
    }
    // the responder gets the pot when the opener folds, and its shove's value
    for c in &out.nodes[1].combos {
        let i = index(&c.cards);
        let mut opens = 0.0f64;
        for h in &out.nodes[0].combos {
            if table.wins(i, index(&h.cards)).is_some() {
                opens += (h.weight * h.strategy[1]) as f64;
            }
        }
        let walks = against(i, &opener) - opens;
        let shove = (c.strategy[1] * c.ev[1].unwrap_or(0.0)) as f64;
        total += c.weight as f64 * (walks * 1.5 + opens * shove);
    }
    assert!((total / deals - 1.5).abs() < 0.005, "{}", total / deals);
}

#[test]
fn a_weighted_combo_reports_its_weight() {
    let out = solved(
        r#"{"stack": 16, "opener_posted": 0.5, "responder_posted": 1, "open": 3,
            "opener_range": "22+,A2s+", "responder_range": "55+,T9s:0.5",
            "target_exploitability": 0.05, "max_iterations": 2000}"#,
    );
    let c = combo(&out.nodes[1], "Ts9s");
    assert_eq!((c.weight, c.reach), (0.5, 0.5));
    assert_eq!(out.nodes[1].combos.len(), 60 + 4);
    assert_eq!(out.nodes[1].actions[1].amount, 16.0);
}
