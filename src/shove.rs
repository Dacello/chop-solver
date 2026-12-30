//! Blind against blind, shove or fold: everyone else has folded, the small
//! blind goes all in or folds, and the big blind calls or folds. Results are
//! worth chips, or prize money by [`crate::icm`].
//!
//! In prize money one player's loss isn't the other's gain, because the
//! players who folded gain too. A solve is then not certain to be
//! unexploitable, so it reports what each player could still gain by changing
//! only their own play.
//!
//! Both players may hold any hand, so a hand class plays as one.

use crate::cards::{card_name, rank, suit};
use crate::equity::{combo_cards, equities, BOARDS, COMBOS};
use crate::icm::{prize_money, MAX_PLAYERS};
use crate::solve::{Keep, Stop};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use std::time::Instant;

/// Hand classes, such as AA, AKs and AKo.
pub const CLASSES: usize = 169;

const MAX_CHIPS: f64 = 1e7;
const MAX_ITERATIONS: u32 = 100_000;
/// With prizes, how many times the next prize each has to be, and how many big
/// blinds the shorter stack can be. Past either, a call can risk so much more
/// than the pot is worth that a solve within its target can still be far from
/// the right play.
const MIN_PRIZE_RATIO: f64 = 1.2;
const MAX_PRIZE_DEPTH: f64 = 40.0;
/// Iterations between accuracy checks.
const CHECK_EVERY: u32 = 10;
/// Hands an opponent can hold against two known cards.
const OPPONENTS: f64 = 1225.0;

/// Everyone else has folded and the small blind is to act. Amounts are in
/// chips (any unit, usually big blinds). Pairs give the small blind first.
#[derive(Debug, Clone, Deserialize)]
pub struct ShoveSpot {
    /// Chips each blind started the hand with, counting what they posted.
    pub stacks: [f64; 2],
    pub blinds: [f64; 2],
    /// The ante each of the two paid, on top of their blind.
    #[serde(default)]
    pub antes: [f64; 2],
    /// Chips in the pot from players who have folded.
    #[serde(default)]
    pub dead: f64,
    /// What each player who folded has left. Changes the results only with
    /// `prizes`.
    #[serde(default)]
    pub folded_stacks: Vec<f64>,
    /// The prizes still to be won, first place first. Results are worth chips
    /// when left out. Each has to be at least 1.2 times the next, not
    /// counting what every player left is sure of, and the shorter of the two
    /// stacks can be at most 40 big blinds.
    #[serde(default)]
    pub prizes: Option<Vec<f64>>,
    /// Stop once neither player can gain more than this percent of the pot by
    /// changing only their own play.
    pub target_exploitability: f64,
    pub max_iterations: u32,
    /// Stop after this many seconds even if the target isn't reached.
    #[serde(default)]
    pub max_seconds: Option<f64>,
}

impl ShoveSpot {
    /// Rejects input that is malformed or outside what a solve supports.
    pub fn validate(&self) -> Result<(), String> {
        let fine = |a: &f64| a.is_finite() && *a >= 0.0 && *a <= MAX_CHIPS;
        let mut amounts = self.stacks.iter().chain(&self.blinds).chain(&self.antes);
        if !(amounts.all(fine) && fine(&self.dead) && self.folded_stacks.iter().all(fine)) {
            return Err(format!("amounts must be between 0 and {MAX_CHIPS}"));
        }
        if self.blinds[1] <= 0.0 || self.blinds[0] > self.blinds[1] {
            return Err("the big blind must be more than zero and at least the small blind".into());
        }
        if (0..2).any(|p| self.stacks[p] - self.antes[p] <= self.blinds[1]) {
            return Err("both players need more than a big blind after their ante".into());
        }
        if self.folded_stacks.contains(&0.0) {
            return Err("folded_stacks must be more than zero".into());
        }
        let players = 2 + self.folded_stacks.len();
        if players > MAX_PLAYERS {
            return Err(format!("at most {MAX_PLAYERS} players"));
        }
        if let Some(prizes) = &self.prizes {
            if prizes.is_empty() || prizes.len() > players {
                return Err("prizes needs one to as many places as there are players".into());
            }
            if !prizes.iter().all(fine) {
                return Err(format!("prizes must be between 0 and {MAX_CHIPS}"));
            }
            if prizes.windows(2).any(|p| p[0] < p[1]) {
                return Err("prizes must run from the largest to the smallest".into());
            }
            let left = self.prizes_left(prizes);
            if left[0] <= 0.0 {
                return Err("prizes must pay some places more than others".into());
            }
            if left.windows(2).any(|p| p[0] < p[1] * (MIN_PRIZE_RATIO - 1e-9)) {
                return Err(format!(
                    "equal or nearly equal prizes aren't supported: each prize must be at \
                     least {MIN_PRIZE_RATIO} times the next, not counting what every player \
                     left is sure of"
                ));
            }
            if self.stacks[0].min(self.stacks[1]) > MAX_PRIZE_DEPTH * self.blinds[1] {
                return Err(format!(
                    "with prizes, the shorter of the two stacks can be at most \
                     {MAX_PRIZE_DEPTH} big blinds"
                ));
            }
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

    fn pot(&self) -> f64 {
        self.blinds.iter().chain(&self.antes).sum::<f64>() + self.dead
    }

    /// Each prize without what every player left is sure of, which is the
    /// last place's prize. A difference that is only rounding counts as none.
    fn prizes_left(&self, prizes: &[f64]) -> Vec<f64> {
        let players = self.stacks.len() + self.folded_stacks.len();
        let last = prizes.get(players - 1).copied().unwrap_or(0.0);
        let left = |prize: &f64| {
            if prize - last > prize * 1e-9 {
                prize - last
            } else {
                0.0
            }
        };
        prizes.iter().map(left).collect()
    }

    /// What the pot is worth. With prizes, its share of the chips in play is
    /// its share of the prize money still to be won. What the last place pays
    /// is everyone's already.
    fn pot_value(&self) -> f64 {
        match &self.prizes {
            None => self.pot(),
            Some(prizes) => {
                let chips = self.stacks.iter().chain(&self.folded_stacks).sum::<f64>() + self.dead;
                self.pot() / chips * self.prizes_left(prizes).iter().sum::<f64>()
            }
        }
    }

    /// What every way the hand can end is worth, for a spot that passes
    /// [`ShoveSpot::validate`].
    pub fn outcomes(&self) -> Outcomes {
        let antes = self.antes[0] + self.antes[1] + self.dead;
        let [a, b] = [0, 1].map(|p| self.stacks[p] - self.antes[p]);
        let all_in = a.min(b);
        let end = |small: f64, big: f64| match &self.prizes {
            None => [small, big],
            Some(prizes) => {
                let mut stacks = vec![small, big];
                stacks.extend(&self.folded_stacks);
                let money = prize_money(&stacks, prizes);
                [money[0], money[1]]
            }
        };
        Outcomes {
            small_blind_folds: end(a - self.blinds[0], b + self.blinds[0] + antes),
            big_blind_folds: end(a + self.blinds[1] + antes, b - self.blinds[1]),
            small_blind_wins: end(a + all_in + antes, b - all_in),
            tie: end(a + antes / 2.0, b + antes / 2.0),
            big_blind_wins: end(a - all_in, b + all_in + antes),
        }
    }
}

/// What each way the hand can end is worth to the small blind and to the big
/// blind: the chips they are left with, or their prize money.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Outcomes {
    pub small_blind_folds: [f64; 2],
    /// The big blind folds to the shove.
    pub big_blind_folds: [f64; 2],
    pub small_blind_wins: [f64; 2],
    pub tie: [f64; 2],
    pub big_blind_wins: [f64; 2],
}

#[derive(Debug, Serialize)]
pub struct ShoveSolution {
    pub stopped: Stop,
    pub iterations: u32,
    /// The larger of the two gains, as a percent of the pot. With prizes the
    /// pot is worth its share of the chips in play, counted in the prize
    /// money still to be won.
    pub exploitability_pct: f64,
    /// What the small blind and the big blind could each gain by changing
    /// only their own play, in chips or prize money.
    pub gains: [f64; 2],
    pub seconds: f64,
    pub outcomes: Outcomes,
    /// The small blind's play, by hand class.
    pub shove: Vec<ShoveReport>,
    /// The big blind's play facing the shove, by hand class.
    pub call: Vec<CallReport>,
}

#[derive(Debug, Serialize)]
pub struct ShoveReport {
    pub hand: String,
    /// How often the hand shoves, from 0 to 1.
    pub shove: f64,
    pub fold_ev: f64,
    pub shove_ev: f64,
}

#[derive(Debug, Serialize)]
pub struct CallReport {
    pub hand: String,
    /// How often the hand calls, from 0 to 1.
    pub call: f64,
    pub fold_ev: f64,
    /// `None` when the small blind never shoves, like `win` and `tie`.
    pub call_ev: Option<f64>,
    /// How often the hand wins against the hands that shove, from 0 to 1.
    pub win: Option<f64>,
    pub tie: Option<f64>,
}

/// A value for every hand class.
type PerClass = Vec<f64>;

/// A combo's class: pairs on the diagonal of a 13 by 13 grid from aces down,
/// suited hands above it and offsuit hands below.
fn class_of(combo: usize) -> usize {
    let [high, low] = combo_cards(combo);
    let (row, col) = (12 - rank(high) as usize, 12 - rank(low) as usize);
    if suit(high) == suit(low) {
        row * 13 + col
    } else {
        col * 13 + row
    }
}

/// Matchups between hand classes. Each entry is for one hand of the row's
/// class: how many hands of the column's class it can face, and how many of
/// those it beats and ties, averaged over the boards.
struct Matchups {
    faced: Vec<f64>,
    wins: Vec<f64>,
    ties: Vec<f64>,
    /// Combos in each class.
    combos: PerClass,
    names: Vec<String>,
}

impl Matchups {
    fn new() -> Matchups {
        let table = equities();
        let class: Vec<usize> = (0..COMBOS).map(class_of).collect();
        let mut combos = vec![0.0; CLASSES];
        let mut names = vec![String::new(); CLASSES];
        for (combo, &c) in class.iter().enumerate() {
            combos[c] += 1.0;
            let [high, low] = combo_cards(combo).map(|card| card_name(card)[..1].to_string());
            let kind = match (high == low, c / 13 < c % 13) {
                (true, _) => "",
                (_, true) => "s",
                _ => "o",
            };
            names[c] = format!("{high}{low}{kind}");
        }
        let zero = || vec![0u64; CLASSES * CLASSES];
        let (mut faced, mut wins, mut losses) = (zero(), zero(), zero());
        for h in 0..COMBOS {
            for g in 0..COMBOS {
                if let (Some(won), Some(lost)) = (table.wins(h, g), table.wins(g, h)) {
                    let pair = class[h] * CLASSES + class[g];
                    faced[pair] += 1;
                    wins[pair] += won as u64;
                    losses[pair] += lost as u64;
                }
            }
        }
        let boards = BOARDS as u64;
        let ties: Vec<u64> = (0..CLASSES * CLASSES)
            .map(|k| faced[k] * boards - wins[k] - losses[k])
            .collect();
        let each = |sums: Vec<u64>, per: f64| -> Vec<f64> {
            sums.iter()
                .enumerate()
                .map(|(k, &x)| x as f64 / per / combos[k / CLASSES])
                .collect()
        };
        Matchups {
            faced: each(faced, 1.0),
            wins: each(wins, BOARDS as f64),
            ties: each(ties, BOARDS as f64),
            combos,
            names,
        }
    }

    fn get() -> &'static Matchups {
        static MATCHUPS: OnceLock<Matchups> = OnceLock::new();
        MATCHUPS.get_or_init(Matchups::new)
    }

    /// How many hands each class faces, beats and ties when the opponent's
    /// classes play as often as `play` says.
    fn against(&self, play: &[f64]) -> [PerClass; 3] {
        [&self.faced, &self.wins, &self.ties].map(|table| {
            table
                .as_chunks::<CLASSES>()
                .0
                .iter()
                .map(|row| row.iter().zip(play).map(|(x, p)| x * p).sum())
                .collect()
        })
    }

    /// The mean of a value over every hand that can be dealt.
    fn mean(&self, value: impl Fn(usize) -> f64) -> f64 {
        (0..CLASSES).map(|i| self.combos[i] * value(i)).sum::<f64>() / COMBOS as f64
    }
}

/// What shoving is worth to each class when the big blind calls as `call`
/// says.
fn shove_values(m: &Matchups, o: &Outcomes, call: &[f64]) -> PerClass {
    let [faced, wins, ties] = m.against(call);
    (0..CLASSES)
        .map(|i| {
            let losses = faced[i] - wins[i] - ties[i];
            let folds = OPPONENTS - faced[i];
            (folds * o.big_blind_folds[0]
                + wins[i] * o.small_blind_wins[0]
                + ties[i] * o.tie[0]
                + losses * o.big_blind_wins[0])
                / OPPONENTS
        })
        .collect()
}

/// What calling adds over folding for each class, times how often the small
/// blind shoves into it.
fn call_edges(m: &Matchups, o: &Outcomes, shove: &[f64]) -> PerClass {
    let [faced, wins, ties] = m.against(shove);
    (0..CLASSES)
        .map(|i| {
            let losses = faced[i] - wins[i] - ties[i];
            (wins[i] * o.big_blind_wins[1] + ties[i] * o.tie[1] + losses * o.small_blind_wins[1]
                - faced[i] * o.big_blind_folds[1])
                / OPPONENTS
        })
        .collect()
}

/// One player's regrets and strategy sums, for not putting chips in and for
/// putting them in.
struct Trainer {
    regret: Vec<[f64; 2]>,
    sum: Vec<[f64; 2]>,
}

/// How often each class takes the second action, in proportion to its
/// positive weights. Half the time when it has none.
fn second(weights: &[[f64; 2]]) -> PerClass {
    weights
        .iter()
        .map(|w| {
            let (no, yes) = (w[0].max(0.0), w[1].max(0.0));
            if no + yes > 0.0 {
                yes / (no + yes)
            } else {
                0.5
            }
        })
        .collect()
}

impl Trainer {
    fn new() -> Trainer {
        Trainer {
            regret: vec![[0.0; 2]; CLASSES],
            sum: vec![[0.0; 2]; CLASSES],
        }
    }

    /// `edge` is what the second action adds over the first. The first pass
    /// plays every hand half the time, having learned nothing, so it stays out
    /// of the average.
    fn update(&mut self, keep: &Keep, edge: &[f64], first: bool) {
        let play = second(&self.regret);
        for i in 0..CLASSES {
            let regret = [-play[i] * edge[i], (1.0 - play[i]) * edge[i]];
            let played = [1.0 - play[i], play[i]];
            for a in 0..2 {
                let r = &mut self.regret[i][a];
                let kept = if *r > 0.0 { keep.positive } else { keep.negative };
                *r = *r * kept as f64 + regret[a];
                if !first {
                    self.sum[i][a] = self.sum[i][a] * keep.sum as f64 + played[a];
                }
            }
        }
    }
}

/// How often, at the least, the big blind trains against each hand shoving.
/// When nobody shoves it would otherwise learn nothing and keep its starting
/// play, which can be what stops the small blind from shoving.
const TRACE: f64 = 1e-6;

struct Game {
    matchups: &'static Matchups,
    outcomes: Outcomes,
}

impl Game {
    fn shove_edges(&self, call: &[f64]) -> PerClass {
        shove_values(self.matchups, &self.outcomes, call)
            .iter()
            .map(|v| v - self.outcomes.small_blind_folds[0])
            .collect()
    }

    fn call_edges(&self, shove: &[f64]) -> PerClass {
        call_edges(self.matchups, &self.outcomes, shove)
    }

    /// What each player gains by playing their best against the other.
    fn gains(&self, shove: &[f64], call: &[f64]) -> [f64; 2] {
        let gain =
            |edge: PerClass, play: &[f64]| self.matchups.mean(|i| edge[i].max(0.0) - play[i] * edge[i]);
        [
            gain(self.shove_edges(call), shove),
            gain(self.call_edges(shove), call),
        ]
    }

    fn shove_reports(&self, shove: &[f64], call: &[f64]) -> Vec<ShoveReport> {
        let values = shove_values(self.matchups, &self.outcomes, call);
        (0..CLASSES)
            .map(|i| ShoveReport {
                hand: self.matchups.names[i].clone(),
                shove: shove[i],
                fold_ev: self.outcomes.small_blind_folds[0],
                shove_ev: values[i],
            })
            .collect()
    }

    fn call_reports(&self, shove: &[f64], call: &[f64]) -> Vec<CallReport> {
        let o = &self.outcomes;
        let [faced, wins, ties] = self.matchups.against(shove);
        (0..CLASSES)
            .map(|i| {
                let share = |part: f64| (faced[i] > 1e-6).then(|| part / faced[i]);
                let (win, tie) = (share(wins[i]), share(ties[i]));
                let call_ev = win.zip(tie).map(|(win, tie)| {
                    win * o.big_blind_wins[1] + tie * o.tie[1] + (1.0 - win - tie) * o.small_blind_wins[1]
                });
                CallReport {
                    hand: self.matchups.names[i].clone(),
                    call: call[i],
                    fold_ev: o.big_blind_folds[1],
                    call_ev,
                    win,
                    tie,
                }
            })
            .collect()
    }
}

/// Solves the spot until the target, the iteration cap or the time limit.
pub fn solve_shove(spot: &ShoveSpot) -> Result<ShoveSolution, String> {
    let started = Instant::now();
    spot.validate()?;
    let game = Game {
        matchups: Matchups::get(),
        outcomes: spot.outcomes(),
    };
    let pot = spot.pot_value();
    let (mut small, mut big) = (Trainer::new(), Trainer::new());
    let mut iterations = 0;
    loop {
        iterations += 1;
        let keep = Keep::at(iterations);
        let first = iterations == 1;
        small.update(&keep, &game.shove_edges(&second(&big.regret)), first);
        let shove: PerClass = second(&small.regret).iter().map(|s| s.max(TRACE)).collect();
        big.update(&keep, &game.call_edges(&shove), first);

        let last = iterations == spot.max_iterations;
        let late = spot
            .max_seconds
            .is_some_and(|s| started.elapsed().as_secs_f64() >= s);
        if !(iterations % CHECK_EVERY == 0 || last || late) {
            continue;
        }
        let (shove, call) = (second(&small.sum), second(&big.sum));
        let gains = game.gains(&shove, &call);
        let exploitability_pct = gains[0].max(gains[1]) / pot * 100.0;
        let stopped = if exploitability_pct <= spot.target_exploitability {
            Stop::Target
        } else if late {
            Stop::Deadline
        } else if last {
            Stop::Iterations
        } else {
            continue;
        };
        return Ok(ShoveSolution {
            stopped,
            iterations,
            exploitability_pct,
            gains,
            seconds: started.elapsed().as_secs_f64(),
            outcomes: game.outcomes,
            shove: game.shove_reports(&shove, &call),
            call: game.call_reports(&shove, &call),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(extra: &str) -> ShoveSpot {
        serde_json::from_str(&format!(
            r#"{{"stacks": [15, 10], "blinds": [0.5, 1], "antes": [0, 1],
                "target_exploitability": 0.1, "max_iterations": 1000{extra}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn refuses_bad_input() {
        let refused = |change: &dyn Fn(&mut ShoveSpot), why: &str| {
            let mut s = spot(r#", "folded_stacks": [6, 6], "prizes": [500, 300, 200]"#);
            assert!(s.validate().is_ok());
            change(&mut s);
            let error = s.validate().unwrap_err();
            assert!(error.contains(why), "{error}");
        };
        refused(&|s| s.stacks[0] = f64::NAN, "amounts");
        refused(&|s| s.dead = -1.0, "amounts");
        refused(&|s| s.blinds = [1.0, 0.5], "big blind");
        refused(&|s| s.stacks[1] = 2.0, "more than a big blind");
        refused(&|s| s.folded_stacks[0] = 0.0, "folded_stacks");
        refused(&|s| s.folded_stacks = vec![6.0; 11], "players");
        refused(&|s| s.prizes = Some(vec![]), "places");
        refused(&|s| s.prizes = Some(vec![1.0; 5]), "places");
        refused(&|s| s.prizes = Some(vec![200.0, 300.0]), "largest");
        refused(&|s| s.prizes = Some(vec![2e7, 1e7]), "prizes must be between");
        refused(&|s| s.prizes = Some(vec![500.0, -1.0]), "prizes must be between");
        refused(&|s| s.prizes = Some(vec![250.0; 4]), "more than others");
        // equal but for rounding
        refused(
            &|s| s.prizes = Some(vec![0.1 + 0.2, 0.3, 0.3, 0.3]),
            "more than others",
        );
        for prizes in [
            vec![200.0; 3],
            vec![200.0; 2],
            vec![239.0, 200.0],
            // a satellite that pays the next place less
            vec![1000.0, 1000.0, 400.0],
            vec![1300.0, 1000.0, 1000.0],
            // $900 of each prize is already everyone's
            vec![1000.0, 1000.0, 1000.0, 900.0],
        ] {
            refused(&|s| s.prizes = Some(prizes.clone()), "nearly equal");
        }
        refused(
            &|s| {
                s.folded_stacks = vec![6.0; 3];
                s.prizes = Some(vec![1000.0, 1000.0, 1000.0, 900.0]);
            },
            "nearly equal",
        );
        refused(&|s| s.stacks = [40.5, 41.0], "40 big blinds");
        refused(&|s| s.target_exploitability = -1.0, "target");
        refused(&|s| s.max_iterations = 0, "max_iterations");
        refused(&|s| s.max_seconds = Some(0.0), "max_seconds");
    }

    #[test]
    fn takes_prizes_and_stacks_up_to_the_limits() {
        let fine = |stacks: [f64; 2], prizes: Option<Vec<f64>>| {
            let mut s = spot(r#", "folded_stacks": [6, 6]"#);
            (s.stacks, s.prizes) = (stacks, prizes);
            s.validate().unwrap();
        };
        fine([40.0, 200.0], Some(vec![240.0, 200.0]));
        fine([40.0, 40.0], Some(vec![288.0, 240.0, 200.0]));
        fine([40.0, 40.0], Some(vec![200.0]));
        fine([40.0, 40.0], Some(vec![1000.0, 900.0, 900.0, 900.0]));
        // chips have no limits
        fine([200.0, 200.0], None);
    }

    #[test]
    fn names_every_class() {
        let m = Matchups::get();
        let count = |suffix: char| m.names.iter().filter(|n| n.ends_with(suffix)).count();
        assert_eq!((count('s'), count('o')), (78, 78));
        for (name, combos) in m.names.iter().zip(&m.combos) {
            let want = match name.len() {
                2 => 6.0,
                _ if name.ends_with('s') => 4.0,
                _ => 12.0,
            };
            assert_eq!(*combos, want, "{name}");
        }
        assert_eq!((m.names[0].as_str(), m.names[1].as_str()), ("AA", "AKs"));
        assert_eq!(m.names[13], "AKo");
    }

    #[test]
    fn every_hand_faces_1225_others() {
        let [faced, wins, ties] = Matchups::get().against(&[1.0; CLASSES]);
        for i in 0..CLASSES {
            assert!((faced[i] - OPPONENTS).abs() < 1e-9);
            assert!(wins[i] + ties[i] < faced[i]);
        }
    }

    #[test]
    fn chips_only_move_between_players() {
        let mut s = spot("");
        (s.antes, s.dead) = ([0.25, 0.25], 0.5);
        let o = s.outcomes();
        assert_eq!(o.small_blind_folds, [14.25, 11.25]);
        assert_eq!(o.big_blind_folds, [16.75, 8.75]);
        assert_eq!(o.small_blind_wins, [25.5, 0.0]);
        assert_eq!(o.tie, [15.25, 10.25]);
        assert_eq!(o.big_blind_wins, [5.0, 20.5]);
    }
}
