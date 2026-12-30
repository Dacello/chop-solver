use chop_solver::cards::parse_card;
use chop_solver::equity::{combo_index, equities, BOARDS, COMBOS};
use chop_solver::range::parse_range;
use chop_solver::shove::{solve_shove, ShoveSolution, ShoveSpot, CLASSES};
use chop_solver::solve::Stop;
use serde_json::{json, Value};

/// A four-handed bubble: three of the four are paid.
fn bubble() -> Value {
    json!({
        "stacks": [15, 10], "blinds": [0.5, 1], "antes": [0, 1],
        "folded_stacks": [6, 6], "prizes": [500, 300, 200],
        "target_exploitability": 0.01, "max_iterations": 20000
    })
}

fn spot(json: Value) -> ShoveSpot {
    serde_json::from_value(json).unwrap()
}

fn solved(json: Value) -> ShoveSolution {
    let out = solve_shove(&spot(json)).unwrap();
    assert_eq!(out.stopped, Stop::Target);
    out
}

fn close(got: [f64; 2], want: [f64; 2], within: f64) {
    assert!(
        (0..2).all(|p| (got[p] - want[p]).abs() <= within),
        "{got:?}, want {want:?}"
    );
}

/// Combos in a hand class, by index.
fn combos(hand: &str) -> Vec<usize> {
    parse_range(hand, &[])
        .unwrap()
        .iter()
        .map(|c| combo_index(c.cards[0], c.cards[1]))
        .collect()
}

/// How often each combo puts its chips in.
fn dense<'a>(plays: impl Iterator<Item = (&'a str, f64)>) -> Vec<f64> {
    let mut out = vec![f64::NAN; COMBOS];
    for (hand, often) in plays {
        for i in combos(hand) {
            out[i] = often;
        }
    }
    assert!(out.iter().all(|x| !x.is_nan()));
    out
}

fn shoves(out: &ShoveSolution) -> Vec<f64> {
    dense(out.shove.iter().map(|r| (r.hand.as_str(), r.shove)))
}

fn calls(out: &ShoveSolution) -> Vec<f64> {
    dense(out.call.iter().map(|r| (r.hand.as_str(), r.call)))
}

/// Percent of all hands that put their chips in.
fn share(play: &[f64]) -> f64 {
    play.iter().sum::<f64>() / COMBOS as f64 * 100.0
}

/// The stacks and prizes of a published sit-and-go bubble, from
/// https://www.pokerlistings.com/poker-strategies/tournament-nl-holdem/how-to-play-most-profitably-on-the-bubble-with-the-help-of-icm
#[test]
fn matches_a_published_bubble() {
    let o = spot(json!({
        "stacks": [5000, 3000], "blinds": [150, 300], "antes": [25, 25], "dead": 50,
        "folded_stacks": [1975, 3475], "prizes": [225, 135, 90],
        "target_exploitability": 0.01, "max_iterations": 1
    }))
    .outcomes();
    assert!((o.big_blind_folds[1] - 101.0).abs() < 1.0, "{o:?}");
    assert!((o.big_blind_wins[1] - 159.0).abs() < 1.0, "{o:?}");
    assert_eq!(o.small_blind_wins[1], 0.0);
}

#[test]
fn a_tie_is_priced_from_its_own_stacks() {
    let o = spot(bubble()).outcomes();
    close(o.big_blind_folds, [o.big_blind_folds[0], 244.20], 0.005);
    close(o.tie, [o.tie[0], 267.04], 0.005);
    close(o.big_blind_wins, [o.big_blind_wins[0], 374.83], 0.005);
    let halfway = (o.big_blind_wins[1] + o.small_blind_wins[1]) / 2.0;
    assert!((o.tie[1] - halfway).abs() > 50.0);
}

/// With two players left, prize money goes up in step with chips.
#[test]
fn two_players_left_play_as_they_do_for_chips() {
    for stacks in [[10, 10], [15, 6], [6, 15], [4, 8]] {
        let mut game = bubble();
        game["stacks"] = json!(stacks);
        game["folded_stacks"] = json!([]);
        game["prizes"] = json!([650, 350]);
        game["target_exploitability"] = json!(0.002);
        let money = solved(game.clone());
        game["prizes"] = Value::Null;
        let chips = solved(game);
        for (a, b) in [(shoves(&money), shoves(&chips)), (calls(&money), calls(&chips))] {
            let (a, b) = (share(&a), share(&b));
            assert!((a - b).abs() < 1.0, "{stacks:?}: {a}% and {b}%");
        }
    }
}

/// The best reply of each player, worked out one pair of hands at a time.
#[test]
fn gains_match_a_sum_over_every_deal() {
    let table = equities();
    for prizes in [json!([500, 300, 200]), Value::Null] {
        let mut game = bubble();
        game["prizes"] = prizes;
        // stopped early, so there is something left to gain
        game["max_iterations"] = json!(7);
        let out = solve_shove(&spot(game)).unwrap();
        assert_eq!(out.stopped, Stop::Iterations);
        assert_eq!(out.iterations, 7);
        let (shove, call, o) = (shoves(&out), calls(&out), out.outcomes);
        let mut gains = [0.0; 2];
        let mut deals = 0.0;
        for h in 0..COMBOS {
            let (mut shoved, mut folded) = (0.0, 0.0);
            let (mut called, mut passed) = (0.0, 0.0);
            for g in 0..COMBOS {
                let (Some(won), Some(lost)) = (table.wins(h, g), table.wins(g, h)) else {
                    continue;
                };
                deals += 1.0;
                let [win, lose] = [won, lost].map(|n| n as f64 / BOARDS as f64);
                let tie = 1.0 - win - lose;
                let all_in = win * o.small_blind_wins[0] + tie * o.tie[0] + lose * o.big_blind_wins[0];
                shoved += call[g] * all_in + (1.0 - call[g]) * o.big_blind_folds[0];
                folded += o.small_blind_folds[0];
                let all_in = win * o.big_blind_wins[1] + tie * o.tie[1] + lose * o.small_blind_wins[1];
                called += shove[g] * all_in;
                passed += shove[g] * o.big_blind_folds[1];
            }
            gains[0] += shoved.max(folded) - shove[h] * shoved - (1.0 - shove[h]) * folded;
            gains[1] += called.max(passed) - call[h] * called - (1.0 - call[h]) * passed;
        }
        let gains = gains.map(|g| g / deals);
        assert!(gains[0].max(gains[1]) > 0.0);
        close(out.gains, gains, 1e-9);
    }
}

/// Every value reported for a hand, worked out from one of its combos, with
/// each blind having the bigger stack.
#[test]
fn reported_values_match_a_sum_over_every_deal() {
    let table = equities();
    for stacks in [[15, 10], [6, 15]] {
        let mut game = bubble();
        game["stacks"] = json!(stacks);
        game["max_iterations"] = json!(7);
        let out = solve_shove(&spot(game)).unwrap();
        let (shove, call, o) = (shoves(&out), calls(&out), out.outcomes);
        // how often the hand wins, ties and loses against a range, and how
        // often it meets no hand of the range
        let against = |h: usize, range: &[f64]| {
            let (mut deals, mut win, mut lose, mut met) = (0.0, 0.0, 0.0, 0.0);
            for (g, often) in range.iter().enumerate() {
                if let (Some(won), Some(lost)) = (table.wins(h, g), table.wins(g, h)) {
                    deals += 1.0;
                    met += often;
                    win += often * won as f64 / BOARDS as f64;
                    lose += often * lost as f64 / BOARDS as f64;
                }
            }
            [win, met - win - lose, lose, deals - met].map(|x| x / deals)
        };
        let same = |a: f64, b: f64, hand: &str| assert!((a - b).abs() < 1e-9, "{hand}: {a} and {b}");
        for r in &out.shove {
            let [win, tie, lose, folds] = against(combos(&r.hand)[0], &call);
            let ev = win * o.small_blind_wins[0]
                + tie * o.tie[0]
                + lose * o.big_blind_wins[0]
                + folds * o.big_blind_folds[0];
            same(r.shove_ev, ev, &r.hand);
            same(r.fold_ev, o.small_blind_folds[0], &r.hand);
        }
        for r in &out.call {
            let [win, tie, lose, _] = against(combos(&r.hand)[0], &shove);
            let met = win + tie + lose;
            let ev = win * o.big_blind_wins[1] + tie * o.tie[1] + lose * o.small_blind_wins[1];
            same(r.win.unwrap(), win / met, &r.hand);
            same(r.tie.unwrap(), tie / met, &r.hand);
            same(r.call_ev.unwrap(), ev / met, &r.hand);
            same(r.fold_ev, o.big_blind_folds[1], &r.hand);
        }
    }
}

#[test]
fn reports_the_accuracy_and_whether_it_was_reached() {
    let out = solved(bubble());
    // 2.5 of the 37 chips are in the pot
    let pot = 2.5 / 37.0 * 1000.0;
    let most = out.gains[0].max(out.gains[1]);
    assert!((out.exploitability_pct - most / pot * 100.0).abs() < 1e-9);
    assert!(out.exploitability_pct <= 0.01);

    let mut game = bubble();
    game["target_exploitability"] = json!(0);
    game["max_iterations"] = json!(20);
    let out = solve_shove(&spot(game.clone())).unwrap();
    assert_eq!((out.stopped, out.iterations), (Stop::Iterations, 20));
    assert!(out.exploitability_pct > 0.0);

    // chips from players who folded are in the pot too
    game["dead"] = json!(0.5);
    game["max_iterations"] = json!(7);
    let out = solve_shove(&spot(game)).unwrap();
    assert!(out.exploitability_pct > 0.0);
    let pot = 3.0 / 37.5 * 1000.0;
    let most = out.gains[0].max(out.gains[1]);
    assert!((out.exploitability_pct - most / pot * 100.0).abs() < 1e-9);
}

#[test]
fn stops_when_out_of_time() {
    let mut game = bubble();
    game["target_exploitability"] = json!(0);
    game["max_seconds"] = json!(1e-9);
    let out = solve_shove(&spot(game)).unwrap();
    assert_eq!((out.stopped, out.iterations), (Stop::Deadline, 1));
}

/// The second pass plays each hand one way. The first plays every hand half
/// the time, which would show in the average.
#[test]
fn the_first_pass_stays_out_of_the_average() {
    let mut game = bubble();
    game["target_exploitability"] = json!(0);
    game["max_iterations"] = json!(2);
    let out = solve_shove(&spot(game)).unwrap();
    for play in shoves(&out).into_iter().chain(calls(&out)) {
        assert!(play == 0.0 || play == 1.0, "{play}");
    }
}

/// Prize money makes the big blind fold hands that call for chips.
#[test]
fn the_bubble_turns_calls_into_folds() {
    let money = solved(bubble());
    let mut game = bubble();
    game["prizes"] = Value::Null;
    let chips = solved(game);
    assert_eq!((money.shove.len(), money.call.len()), (CLASSES, CLASSES));
    assert!(share(&calls(&money)) < share(&calls(&chips)) / 4.0);

    let hand = |out: &ShoveSolution, name: &str| {
        let r = out.call.iter().find(|r| r.hand == name).unwrap();
        (
            r.call,
            r.call_ev.unwrap() - r.fold_ev,
            r.win.unwrap(),
            r.tie.unwrap(),
        )
    };
    let (call, edge, win, tie) = hand(&money, "A7o");
    assert!(call < 0.01 && edge < -20.0, "{call} {edge}");
    // the small blind shoves any two cards here
    assert!(share(&shoves(&money)) > 99.9);
    assert!((win - 0.5717).abs() < 1e-3 && (tie - 0.0334).abs() < 1e-3);
    assert!(hand(&chips, "A7o").0 > 0.99);
    assert!(hand(&money, "AA").0 > 0.99);
}

/// The table counts hands by their class, so one combo has to match its row.
#[test]
fn a_combo_wins_as_often_as_its_class() {
    let mut game = bubble();
    game["max_iterations"] = json!(5);
    let out = solve_shove(&spot(game)).unwrap();
    let shove = shoves(&out);
    let table = equities();
    for (name, cards) in [("QQ", ["Qd", "Qc"]), ("T9s", ["Th", "9h"]), ("A2o", ["As", "2d"])] {
        let h = combo_index(parse_card(cards[0]).unwrap(), parse_card(cards[1]).unwrap());
        let (mut faced, mut won) = (0.0, 0.0);
        for (g, often) in shove.iter().enumerate() {
            if let Some(wins) = table.wins(h, g) {
                faced += often;
                won += often * wins as f64 / BOARDS as f64;
            }
        }
        let row = out.call.iter().find(|r| r.hand == name).unwrap();
        assert!((row.win.unwrap() - won / faced).abs() < 1e-9, "{name}");
    }
}

/// The plays at the usual target are close to those of a solve 50 times
/// tighter, from flat prizes to a single one and from short stacks to the
/// deepest allowed.
#[test]
fn the_target_is_tight_enough() {
    let prizes = [
        json!([500, 300, 200]),
        json!([144, 120, 100]),
        json!([600, 500]),
        json!([100]),
        json!([1000, 900, 890, 890]),
        Value::Null,
    ];
    for prizes in &prizes {
        for stacks in [[6, 6], [15, 6], [6, 15], [20, 20], [100, 25], [40, 40]] {
            for folded in [[6.0, 6.0], [1.0, 1.0], [0.3, 15.0]] {
                let mut game = bubble();
                game["stacks"] = json!(stacks);
                game["folded_stacks"] = json!(folded);
                game["prizes"] = prizes.clone();
                let usual = solved(game.clone());
                game["target_exploitability"] = json!(0.0002);
                let tight = solved(game);
                for (a, b) in [(shoves(&usual), shoves(&tight)), (calls(&usual), calls(&tight))] {
                    let (a, b) = (share(&a), share(&b));
                    assert!(
                        (a - b).abs() < 3.0,
                        "{prizes} {stacks:?} {folded:?}: {a}% and {b}%"
                    );
                }
            }
        }
    }
}

/// On the first pass every small blind hand would rather fold than be called
/// half the time. The big blind still learns to fold, and that shows the small
/// blind it can shove.
#[test]
fn a_solve_gets_past_never_shoving() {
    for stacks in [[15, 15], [40, 40]] {
        let mut game = bubble();
        game["stacks"] = json!(stacks);
        game["blinds"] = json!([0, 1]);
        game["antes"] = json!([0, 0]);
        game["folded_stacks"] = json!([1, 1]);
        game["prizes"] = json!([144, 120, 100]);
        let out = solved(game);
        assert!(
            share(&shoves(&out)) > 95.0,
            "{stacks:?}: {}",
            share(&shoves(&out))
        );
        assert!(share(&calls(&out)) < 1.0, "{stacks:?}: {}", share(&calls(&out)));
    }
}

/// Money both players already have doesn't change the play or when to stop.
#[test]
fn money_already_won_does_not_loosen_the_target() {
    let mut game = bubble();
    game["stacks"] = json!([10, 10]);
    game["folded_stacks"] = json!([]);
    game["target_exploitability"] = json!(0.1);
    game["prizes"] = json!([100]);
    let bare = solved(game.clone());
    game["prizes"] = json!([1000, 900]);
    let paid = solved(game);
    assert_eq!(bare.iterations, paid.iterations);
    assert!((bare.exploitability_pct - paid.exploitability_pct).abs() < 1e-6);
}
