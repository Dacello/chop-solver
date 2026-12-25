//! The heads-up preflop game where one player opens and the other shoves or
//! folds: the opener folds or raises, the responder folds or goes all in,
//! and the opener folds or calls. Every line ends in a fold or an all-in, so
//! the values are exact from the all-in equity table.
//!
//! Values are chips from the start of the spot, as in [`crate::solve`]:
//! chips already posted are in the pot, so folding at once is worth zero.

pub mod deep;

use crate::cards::card_name;
use crate::equity::{combo_cards, equities, Equities, COMBOS};
use crate::range::parse_range;
use crate::solve::{ComboReport, Keep, NodeReport, Stop};
use crate::tree::{Action, Kind};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::time::Instant;

const MAX_CHIPS: f32 = 1e7;
const MAX_ITERATIONS: u32 = 100_000;
/// Iterations between exploitability checks.
const CHECK_EVERY: u32 = 10;

fn yes() -> bool {
    true
}

fn default_threads() -> usize {
    2
}

/// A heads-up preflop spot where the responder may only shove or fold.
/// Amounts are in chips (any unit, usually big blinds).
#[derive(Debug, Clone, Deserialize)]
pub struct PreflopSpot {
    /// Chips each player started the hand with, counting what they posted.
    pub stack: f32,
    /// Blind or ante the opener has already put in.
    #[serde(default)]
    pub opener_posted: f32,
    /// Blind or ante the responder has already put in.
    #[serde(default)]
    pub responder_posted: f32,
    /// Chips in the pot from players who have folded.
    #[serde(default)]
    pub dead: f32,
    /// What the opener raises to.
    pub open: f32,
    /// The opener's hands before acting. Every hand when left out.
    #[serde(default)]
    pub opener_range: Option<String>,
    /// The responder's hands before acting. Every hand when left out.
    #[serde(default)]
    pub responder_range: Option<String>,
    /// Whether the opener may fold instead of opening. When false, every
    /// hand in `opener_range` opens.
    #[serde(default = "yes")]
    pub opener_may_fold: bool,
    /// Stop once exploitability is at or under this percent of the pot.
    pub target_exploitability: f32,
    pub max_iterations: u32,
    #[serde(default = "default_threads")]
    pub threads: usize,
    /// Stop after this many seconds even if the target isn't reached.
    #[serde(default)]
    pub max_seconds: Option<f64>,
}

impl PreflopSpot {
    /// Rejects input that is malformed.
    pub fn validate(&self) -> Result<(), String> {
        let amounts = [
            self.stack,
            self.opener_posted,
            self.responder_posted,
            self.dead,
            self.open,
        ];
        if amounts
            .iter()
            .any(|a| !(a.is_finite() && *a >= 0.0 && *a <= MAX_CHIPS))
        {
            return Err(format!("amounts must be between 0 and {MAX_CHIPS}"));
        }
        if self.opener_posted + self.responder_posted + self.dead <= 0.0 {
            return Err("someone must have posted a blind or an ante".into());
        }
        if self.open <= self.opener_posted || self.open <= self.responder_posted {
            return Err("open must be more than either player has posted".into());
        }
        if self.open >= self.stack {
            return Err("open must be less than the stack".into());
        }
        if !(self.target_exploitability.is_finite() && self.target_exploitability >= 0.0) {
            return Err("target_exploitability must be a non-negative number".into());
        }
        if self.max_iterations == 0 || self.max_iterations > MAX_ITERATIONS {
            return Err(format!("max_iterations must be between 1 and {MAX_ITERATIONS}"));
        }
        if self.max_seconds.is_some_and(|s| !(s.is_finite() && s > 0.0)) {
            return Err("max_seconds must be positive".into());
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct PreflopSolution {
    pub stopped: Stop,
    pub iterations: u32,
    pub exploitability_pct: f64,
    pub seconds: f64,
    /// The opener's first decision, the responder's decision facing the open
    /// and the opener's decision facing the shove. The opener is player 0.
    pub nodes: Vec<NodeReport>,
}

/// A value for every combo index.
type PerCombo = Vec<f32>;

fn weights(range: &Option<String>) -> Result<PerCombo, String> {
    let mut out = vec![0.0; COMBOS];
    match range {
        None => out.fill(1.0),
        Some(text) => {
            for combo in parse_range(text, &[])? {
                out[crate::equity::combo_index(combo.cards[0], combo.cards[1])] = combo.weight;
            }
        }
    }
    Ok(out)
}

/// For each combo, the sum of `v` over the combos that share no card with it.
fn disjoint(v: &[f32]) -> PerCombo {
    let mut per_card = [0.0f64; 52];
    let mut total = 0.0f64;
    for (i, &x) in v.iter().enumerate() {
        let [a, b] = combo_cards(i);
        per_card[a as usize] += x as f64;
        per_card[b as usize] += x as f64;
        total += x as f64;
    }
    v.iter()
        .enumerate()
        .map(|(i, &x)| {
            let [a, b] = combo_cards(i);
            (total - per_card[a as usize] - per_card[b as usize] + x as f64).max(0.0) as f32
        })
        .collect()
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut lanes = [0.0f32; 8];
    let ((a8, a_rest), (b8, b_rest)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    for (x, y) in a8.iter().zip(b8) {
        for k in 0..8 {
            lanes[k] += x[k] * y[k];
        }
    }
    let tail: f32 = a_rest.iter().zip(b_rest).map(|(x, y)| x * y).sum();
    lanes.iter().sum::<f32>() + tail
}

/// For each combo, its equity against `v` summed over the combos in `v`.
fn equity_against(table: &Equities, v: &[f32]) -> PerCombo {
    (0..COMBOS)
        .into_par_iter()
        .map(|h| dot(table.row(h), v))
        .collect()
}

/// Regrets or strategy sums for the two actions of one decision.
#[derive(Clone)]
struct Pairs(Vec<[f32; 2]>);

impl Pairs {
    fn new() -> Pairs {
        Pairs(vec![[0.0; 2]; COMBOS])
    }

    /// How often regret matching takes the second action.
    fn matched(&self) -> PerCombo {
        self.0
            .iter()
            .map(|r| {
                let (no, yes) = (r[0].max(0.0), r[1].max(0.0));
                if no + yes > 0.0 {
                    yes / (no + yes)
                } else {
                    0.5
                }
            })
            .collect()
    }

    fn add_regret(&mut self, i: usize, keep: Keep, regret: [f32; 2]) {
        for (r, add) in self.0[i].iter_mut().zip(regret) {
            *r = *r * if *r > 0.0 { keep.positive } else { keep.negative } + add;
        }
    }

    fn add_sum(&mut self, i: usize, keep: Keep, reach: f32, second: f32) {
        let s = &mut self.0[i];
        s[0] = s[0] * keep.sum + reach * (1.0 - second);
        s[1] = s[1] * keep.sum + reach * second;
    }
}

/// What the opener's actions are worth against a shoving strategy, per
/// combo and before dividing by the responder hands the combo allows.
struct OpenerValues {
    /// Winning the pot when the responder folds to the open.
    steal: PerCombo,
    fold: PerCombo,
    call: PerCombo,
    /// Responder weight that shoves.
    shoves: PerCombo,
}

/// What shoving is worth to the responder against the opener's strategy.
struct ResponderValues {
    shove: PerCombo,
    /// Winning the pot when the opener folds at once.
    walk: PerCombo,
    /// Opener weight that opens.
    opens: PerCombo,
}

struct Game {
    table: &'static Equities,
    range: [PerCombo; 2],
    pot: f32,
    /// Both stacks and the dead chips.
    showdown: f32,
    /// What each player adds to the pot by opening or shoving.
    open_cost: f32,
    stack_cost: [f32; 2],
    may_fold: bool,
}

impl Game {
    fn new(spot: &PreflopSpot) -> Result<Game, String> {
        spot.validate()?;
        let range = [weights(&spot.opener_range)?, weights(&spot.responder_range)?];
        let game = Game {
            table: equities(),
            range,
            pot: spot.opener_posted + spot.responder_posted + spot.dead,
            showdown: 2.0 * spot.stack + spot.dead,
            open_cost: spot.open - spot.opener_posted,
            stack_cost: [
                spot.stack - spot.opener_posted,
                spot.stack - spot.responder_posted,
            ],
            may_fold: spot.opener_may_fold,
        };
        if game.deals() <= 0.0 {
            return Err("the ranges share no pair of hands that can be dealt together".into());
        }
        Ok(game)
    }

    /// Weight of every pair of hands the two ranges can be dealt.
    fn deals(&self) -> f64 {
        let against = disjoint(&self.range[0]);
        self.range[1]
            .iter()
            .zip(&against)
            .map(|(w, d)| (w * d) as f64)
            .sum()
    }

    fn opener_values(&self, shove: &[f32]) -> OpenerValues {
        let r = &self.range[1];
        let shoving: PerCombo = r.iter().zip(shove).map(|(w, s)| w * s).collect();
        let folding: PerCombo = r.iter().zip(shove).map(|(w, s)| w * (1.0 - s)).collect();
        let shoves = disjoint(&shoving);
        let won = equity_against(self.table, &shoving);
        OpenerValues {
            steal: disjoint(&folding).iter().map(|d| self.pot * d).collect(),
            fold: shoves.iter().map(|d| -self.open_cost * d).collect(),
            call: won
                .iter()
                .zip(&shoves)
                .map(|(e, d)| self.showdown * e - self.stack_cost[0] * d)
                .collect(),
            shoves,
        }
    }

    fn responder_values(&self, open: &[f32], call: &[f32]) -> ResponderValues {
        let r = &self.range[0];
        let opening: PerCombo = r.iter().zip(open).map(|(w, o)| w * o).collect();
        let calling: PerCombo = opening.iter().zip(call).map(|(a, c)| a * c).collect();
        let passing: PerCombo = opening.iter().zip(call).map(|(a, c)| a * (1.0 - c)).collect();
        let folding: PerCombo = r.iter().zip(open).map(|(w, o)| w * (1.0 - o)).collect();
        let (called, folded) = (disjoint(&calling), disjoint(&passing));
        let won = equity_against(self.table, &calling);
        ResponderValues {
            shove: (0..COMBOS)
                .map(|g| {
                    (self.pot + self.open_cost) * folded[g] + self.showdown * won[g]
                        - self.stack_cost[1] * called[g]
                })
                .collect(),
            walk: disjoint(&folding).iter().map(|d| self.pot * d).collect(),
            opens: disjoint(&opening),
        }
    }

    /// Nash distance as a percent of the pot: the mean of what each player's
    /// best response gains.
    fn exploitability(&self, open: &[f32], call: &[f32], shove: &[f32]) -> f64 {
        let ov = self.opener_values(shove);
        let rv = self.responder_values(open, call);
        let mut best = 0.0f64;
        for h in 0..COMBOS {
            let opened = ov.steal[h] + ov.fold[h].max(ov.call[h]);
            let value = if self.may_fold { opened.max(0.0) } else { opened };
            best += (self.range[0][h] * value) as f64;
        }
        for g in 0..COMBOS {
            best += (self.range[1][g] * (rv.walk[g] + rv.shove[g].max(0.0))) as f64;
        }
        let pot = self.pot as f64;
        (best / self.deals() - pot) / 2.0 / pot * 100.0
    }
}

/// The running solve: regrets and strategy sums for the three decisions.
struct Trainer {
    open: [Pairs; 2],
    call: [Pairs; 2],
    shove: [Pairs; 2],
}

const REGRET: usize = 0;
const SUM: usize = 1;

fn averaged(sums: &Pairs) -> PerCombo {
    sums.0
        .iter()
        .map(|s| {
            if s[0] + s[1] > 0.0 {
                s[1] / (s[0] + s[1])
            } else {
                0.5
            }
        })
        .collect()
}

impl Trainer {
    fn new() -> Trainer {
        let two = || [Pairs::new(), Pairs::new()];
        Trainer {
            open: two(),
            call: two(),
            shove: two(),
        }
    }

    fn opening(&self, g: &Game) -> PerCombo {
        if g.may_fold {
            self.open[REGRET].matched()
        } else {
            vec![1.0; COMBOS]
        }
    }

    fn iterate(&mut self, g: &Game, keep: Keep) {
        let ov = g.opener_values(&self.shove[REGRET].matched());
        let (open, call) = (self.opening(g), self.call[REGRET].matched());
        for h in 0..COMBOS {
            if g.range[0][h] <= 0.0 {
                continue;
            }
            let facing = call[h] * ov.call[h] + (1.0 - call[h]) * ov.fold[h];
            let opened = ov.steal[h] + facing;
            let value = open[h] * opened;
            self.call[REGRET].add_regret(h, keep, [ov.fold[h] - facing, ov.call[h] - facing]);
            self.call[SUM].add_sum(h, keep, open[h], call[h]);
            if g.may_fold {
                self.open[REGRET].add_regret(h, keep, [-value, opened - value]);
                self.open[SUM].add_sum(h, keep, 1.0, open[h]);
            }
        }
        let rv = g.responder_values(&self.opening(g), &self.call[REGRET].matched());
        let shove = self.shove[REGRET].matched();
        for i in 0..COMBOS {
            if g.range[1][i] <= 0.0 {
                continue;
            }
            let value = shove[i] * rv.shove[i];
            self.shove[REGRET].add_regret(i, keep, [-value, rv.shove[i] - value]);
            self.shove[SUM].add_sum(i, keep, 1.0, shove[i]);
        }
    }

    /// The average strategies: how often each combo opens, calls the shove
    /// and shoves.
    fn average(&self, g: &Game) -> [PerCombo; 3] {
        let open = if g.may_fold {
            averaged(&self.open[SUM])
        } else {
            vec![1.0; COMBOS]
        };
        [open, averaged(&self.call[SUM]), averaged(&self.shove[SUM])]
    }
}

fn cards(index: usize) -> String {
    let [a, b] = combo_cards(index);
    format!("{}{}", card_name(a), card_name(b))
}

/// `value` per unit of opponent weight, or `None` when no opponent hand gets
/// here.
fn per_deal(value: f32, opponents: f32) -> Option<f32> {
    (opponents > 1e-6).then_some(value / opponents)
}

fn share(part: &[f32], whole: &[f32]) -> f32 {
    let (p, w): (f64, f64) = (
        part.iter().map(|x| *x as f64).sum(),
        whole.iter().map(|x| *x as f64).sum(),
    );
    (p / w) as f32
}

fn reports(spot: &PreflopSpot, g: &Game, [open, call, shove]: &[PerCombo; 3]) -> Vec<NodeReport> {
    let ov = g.opener_values(shove);
    let rv = g.responder_values(open, call);
    let responders = disjoint(&g.range[1]);
    let action = |kind, amount| Action { kind, amount };
    let raise = format!("raise:{}", spot.open);
    let held = |t: usize| (0..COMBOS).filter(move |&i| g.range[t][i] > 0.0);

    let root = held(0)
        .map(|h| {
            let facing = call[h] * ov.call[h] + (1.0 - call[h]) * ov.fold[h];
            let opened = per_deal(ov.steal[h] + facing, responders[h]);
            let (strategy, ev) = if g.may_fold {
                (vec![1.0 - open[h], open[h]], vec![opened.map(|_| 0.0), opened])
            } else {
                (vec![1.0], vec![opened])
            };
            ComboReport {
                cards: cards(h),
                weight: g.range[0][h],
                reach: g.range[0][h],
                strategy,
                ev,
            }
        })
        .collect();
    let facing_open = held(1)
        .map(|i| {
            let shoved = per_deal(rv.shove[i], rv.opens[i]);
            ComboReport {
                cards: cards(i),
                weight: g.range[1][i],
                reach: g.range[1][i],
                strategy: vec![1.0 - shove[i], shove[i]],
                ev: vec![shoved.map(|_| 0.0), shoved],
            }
        })
        .collect();
    let facing_shove = held(0)
        .map(|h| ComboReport {
            cards: cards(h),
            weight: g.range[0][h],
            reach: g.range[0][h] * open[h],
            strategy: vec![1.0 - call[h], call[h]],
            ev: vec![
                per_deal(ov.fold[h], ov.shoves[h]),
                per_deal(ov.call[h], ov.shoves[h]),
            ],
        })
        .collect();

    let opening: PerCombo = g.range[0].iter().zip(open).map(|(w, o)| w * o).collect();
    let shoving: PerCombo = g.range[1].iter().zip(shove).map(|(w, s)| w * s).collect();
    let mut root_actions = vec![action(Kind::Raise, spot.open)];
    if g.may_fold {
        root_actions.insert(0, action(Kind::Fold, spot.opener_posted));
    }
    vec![
        NodeReport {
            line: vec![],
            player: 0,
            actions: root_actions,
            opponent_reach: 1.0,
            combos: root,
        },
        NodeReport {
            line: vec![raise.clone()],
            player: 1,
            actions: vec![
                action(Kind::Fold, spot.responder_posted),
                action(Kind::AllIn, spot.stack),
            ],
            opponent_reach: share(&opening, &g.range[0]),
            combos: facing_open,
        },
        NodeReport {
            line: vec![raise, "allin".into()],
            player: 0,
            actions: vec![action(Kind::Fold, spot.open), action(Kind::Call, spot.stack)],
            opponent_reach: share(&shoving, &g.range[1]),
            combos: facing_shove,
        },
    ]
}

/// Solves the spot until the target or the iteration cap and reports its
/// three decisions. Runs on the current rayon pool and does not read
/// `spot.threads`.
pub fn solve_preflop(spot: &PreflopSpot) -> Result<PreflopSolution, String> {
    let started = Instant::now();
    let game = Game::new(spot)?;
    let mut trainer = Trainer::new();
    let target = spot.target_exploitability as f64;
    let (mut iterations, mut expl) = (0, f64::INFINITY);
    let mut stopped = Stop::Iterations;
    for it in 1..=spot.max_iterations {
        trainer.iterate(&game, Keep::at(it));
        iterations = it;
        let late = spot
            .max_seconds
            .is_some_and(|s| started.elapsed().as_secs_f64() >= s);
        if it % CHECK_EVERY == 0 || it == spot.max_iterations || late {
            let [open, call, shove] = trainer.average(&game);
            expl = game.exploitability(&open, &call, &shove);
            if expl <= target {
                stopped = Stop::Target;
                break;
            }
            if late {
                stopped = Stop::Deadline;
                break;
            }
        }
    }
    Ok(PreflopSolution {
        stopped,
        iterations,
        exploitability_pct: expl,
        seconds: started.elapsed().as_secs_f64(),
        nodes: reports(spot, &game, &trainer.average(&game)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(extra: &str) -> PreflopSpot {
        serde_json::from_str(&format!(
            r#"{{"stack": 20, "responder_posted": 1, "dead": 0.5, "open": 2.5,
                "target_exploitability": 0.1, "max_iterations": 100{extra}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn refuses_bad_amounts() {
        assert!(spot("").validate().is_ok());
        let mut s = spot("");
        s.open = 20.0;
        assert!(s.validate().unwrap_err().contains("less than the stack"));
        s.open = 1.0;
        assert!(s.validate().unwrap_err().contains("more than either"));
        let mut s = spot("");
        (s.responder_posted, s.dead) = (0.0, 0.0);
        assert!(s.validate().unwrap_err().contains("posted"));
        let mut s = spot("");
        s.stack = f32::NAN;
        assert!(s.validate().is_err());
        let mut s = spot("");
        s.max_iterations = 0;
        assert!(s.validate().is_err());
    }

    #[test]
    fn refuses_ranges_that_block_each_other() {
        let s = spot(r#", "opener_range": "AsAh", "responder_range": "AsKs""#);
        assert!(solve_preflop(&s).unwrap_err().contains("dealt together"));
        let s = spot(r#", "opener_range": "AKx""#);
        assert!(solve_preflop(&s).is_err());
    }

    #[test]
    fn sums_weight_over_disjoint_combos() {
        let mut v = vec![0.0; COMBOS];
        let idx = |a, b| crate::equity::combo_index(a, b);
        (v[idx(51, 50)], v[idx(51, 3)], v[idx(7, 3)], v[idx(9, 8)]) = (1.0, 2.0, 4.0, 8.0);
        let d = disjoint(&v);
        assert_eq!(d[idx(51, 50)], 12.0);
        assert_eq!(d[idx(51, 3)], 8.0);
        assert_eq!(d[idx(9, 8)], 7.0);
        assert_eq!(d[idx(50, 7)], 10.0);
    }
}
