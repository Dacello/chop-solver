//! The heads-up preflop game with calls and 3-bets: the opener raises, the
//! responder folds, calls, 3-bets or goes all in, the opener folds, calls or
//! goes all in over a 3-bet, and an all-in is called or folded to.
//!
//! The two lines that see a flop end in leaves whose values the caller
//! supplies, one per combo and player, as in depth-limited solving with one
//! continuation strategy (Brown, Sandholm and Amos 2018). A combo's payoff
//! at a leaf is its value times the opponent's reach it can be dealt
//! against. Lines that end in a fold or an all-in are exact, as in
//! [`super::solve_preflop`].

use super::{
    cards, default_threads, disjoint, dot, per_deal, share, weights, yes, PerCombo, CHECK_EVERY, MAX_CHIPS,
    MAX_ITERATIONS,
};
use crate::equity::{combo_index, equities, Equities, COMBOS};
use crate::range::parse_range;
use crate::solve::{ComboReport, Keep, NodeReport, Stop};
use crate::tree::{Action, Kind};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::time::Instant;

/// A value at a leaf for one hand.
#[derive(Debug, Clone, Deserialize)]
pub struct HandValue {
    /// One range token: a combo such as `AhKh` or a hand class such as
    /// `AKs`, `AK` or `QQ`. Later entries win over earlier ones.
    #[serde(alias = "cards")]
    pub hand: String,
    /// The hand's value in chips from the start of the flop. An entry
    /// without one is skipped.
    #[serde(default)]
    pub ev: Option<f32>,
}

/// Both players' values at one flop leaf.
#[derive(Debug, Clone, Deserialize)]
pub struct LeafValues {
    pub opener: Vec<HandValue>,
    pub responder: Vec<HandValue>,
    /// The value of a combo no entry names. Without it, every combo in a
    /// player's range needs an entry.
    #[serde(default)]
    pub missing_ev: Option<f32>,
}

/// The values at the flop leaves.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Leaves {
    /// The responder called the open.
    #[serde(default)]
    pub call: Option<LeafValues>,
    /// The opener called the 3-bet.
    #[serde(default)]
    pub threebet_call: Option<LeafValues>,
}

/// A heads-up preflop spot where the responder may call or 3-bet the open.
/// Amounts are in chips (any unit, usually big blinds).
#[derive(Debug, Clone, Deserialize)]
pub struct DeepSpot {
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
    /// What the responder 3-bets to. Without it the responder has no 3-bet.
    #[serde(default)]
    pub threebet: Option<f32>,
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
    /// Whether the opener may go all in over a 3-bet.
    #[serde(default = "yes")]
    pub opener_may_shove: bool,
    /// Whether the responder may fold to the open.
    #[serde(default = "yes")]
    pub responder_may_fold: bool,
    /// Whether the responder may call the open.
    #[serde(default = "yes")]
    pub responder_may_call: bool,
    /// Whether the responder may go all in over the open.
    #[serde(default = "yes")]
    pub responder_may_shove: bool,
    /// Values at the flop leaves the tree has.
    #[serde(default)]
    pub leaves: Leaves,
    /// Stop once exploitability is at or under this percent of the pot.
    pub target_exploitability: f32,
    pub max_iterations: u32,
    #[serde(default = "default_threads")]
    pub threads: usize,
    /// Stop after this many seconds even if the target isn't reached.
    #[serde(default)]
    pub max_seconds: Option<f64>,
}

impl DeepSpot {
    /// Rejects input that is malformed.
    pub fn validate(&self) -> Result<(), String> {
        let amounts = [
            self.stack,
            self.opener_posted,
            self.responder_posted,
            self.dead,
            self.open,
            self.threebet.unwrap_or(0.0),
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
        if self.threebet.is_some_and(|t| t <= self.open || t >= self.stack) {
            return Err("threebet must be more than the open and less than the stack".into());
        }
        let replies = [
            self.responder_may_fold,
            self.responder_may_call,
            self.threebet.is_some(),
            self.responder_may_shove,
        ];
        if !replies.contains(&true) {
            return Err("the responder needs at least one action".into());
        }
        if self.responder_may_call && self.leaves.call.is_none() {
            return Err("leaves.call is needed when the responder may call".into());
        }
        if self.threebet.is_some() && self.leaves.threebet_call.is_none() {
            return Err("leaves.threebet_call is needed when the responder may 3-bet".into());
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

/// A flop leaf as the solve left it.
#[derive(Debug, Serialize)]
pub struct LeafReport {
    /// `call` or `threebet_call`.
    pub name: &'static str,
    pub line: Vec<String>,
    /// The pot at the start of the flop.
    pub pot: f32,
    /// What each player has behind at the start of the flop.
    pub stack: f32,
    /// Share of the deals that reach the leaf.
    pub reach: f32,
    /// The opener's hands that reach the leaf, as a weighted range.
    pub opener_range: String,
    /// The responder's hands that reach the leaf, as a weighted range.
    pub responder_range: String,
    /// The two players' leaf values added up, per deal that reaches the
    /// leaf. Equal to `pot` when the values match these ranges. None when
    /// no deal reaches the leaf.
    pub value_sum: Option<f32>,
}

#[derive(Debug, Serialize)]
pub struct DeepSolution {
    pub stopped: Stop,
    pub iterations: u32,
    pub exploitability_pct: f64,
    pub seconds: f64,
    /// Every decision in the tree, each before the decisions that follow
    /// it. The opener is player 0.
    pub nodes: Vec<NodeReport>,
    /// The flop leaves in the tree.
    pub leaves: Vec<LeafReport>,
}

const OPENER: usize = 0;
const RESPONDER: usize = 1;

/// Decisions, by the slot their regrets are kept in.
const ROOT: usize = 0;
const FACING_OPEN: usize = 1;
const FACING_THREEBET: usize = 2;
const FACING_FOURBET: usize = 3;
const FACING_SHOVE: usize = 4;
const SLOTS: usize = 5;

struct Decision {
    player: usize,
    slot: usize,
    line: Vec<String>,
    actions: Vec<Action>,
    children: Vec<Node>,
}

enum Node {
    Decision(Decision),
    /// `loser` folded after adding `paid` to the pot.
    Fold {
        loser: usize,
        paid: f32,
    },
    AllIn,
    /// A flop leaf, by its index in the game's leaves.
    Flop(usize),
}

struct Leaf {
    name: &'static str,
    line: Vec<String>,
    pot: f32,
    stack: f32,
    /// Each player's value per combo from the start of the flop.
    value: [PerCombo; 2],
    /// What each player has added to the pot on the way here.
    paid: [f32; 2],
}

/// One player's values at a leaf, by combo index.
fn leaf_table(
    entries: &[HandValue],
    missing: Option<f32>,
    range: &[f32],
    place: &str,
) -> Result<PerCombo, String> {
    let mut out = vec![f32::NAN; COMBOS];
    for entry in entries {
        let Some(ev) = entry.ev else { continue };
        if !(ev.is_finite() && ev.abs() <= MAX_CHIPS) {
            return Err(format!("{place}: bad value for {:?}", entry.hand));
        }
        if entry.hand.contains([',', ':']) {
            return Err(format!("{place}: {:?} must be one hand", entry.hand));
        }
        let combos = parse_range(&entry.hand, &[]).map_err(|e| format!("{place}: {e}"))?;
        if combos.is_empty() {
            return Err(format!("{place}: {:?} names no hand", entry.hand));
        }
        for combo in combos {
            out[combo_index(combo.cards[0], combo.cards[1])] = ev;
        }
    }
    if missing.is_some_and(|m| !(m.is_finite() && m.abs() <= MAX_CHIPS)) {
        return Err(format!("{place}: bad missing_ev"));
    }
    for (c, value) in out.iter_mut().enumerate() {
        if value.is_nan() {
            if missing.is_none() && range[c] > 0.0 {
                return Err(format!("{place} has no value for {}", cards(c)));
            }
            *value = missing.unwrap_or(0.0);
        }
    }
    Ok(out)
}

/// Average or current strategies: per slot, per action, per combo.
type Profile = Vec<Vec<PerCombo>>;

struct Game {
    table: &'static Equities,
    range: [PerCombo; 2],
    pot: f32,
    /// Both stacks and the dead chips.
    showdown: f32,
    /// What each player adds to the pot by going all in.
    stack_cost: [f32; 2],
    leaves: Vec<Leaf>,
    root: Node,
    /// Weight of every pair of hands the two ranges can be dealt.
    deals: f64,
}

fn weighted_sum(a: &[f32], b: &[f32]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x * y) as f64).sum()
}

impl Game {
    fn new(spot: &DeepSpot) -> Result<Game, String> {
        spot.validate()?;
        let range = [weights(&spot.opener_range)?, weights(&spot.responder_range)?];
        let deals = weighted_sum(&range[RESPONDER], &disjoint(&range[OPENER]));
        if deals <= 0.0 {
            return Err("the ranges share no pair of hands that can be dealt together".into());
        }
        let posted = [spot.opener_posted, spot.responder_posted];
        let action = |kind, amount| Action { kind, amount };
        let open = format!("raise:{}", spot.open);
        let line = |steps: &[&str]| -> Vec<String> {
            let rest = steps.iter().map(|s| s.to_string());
            std::iter::once(open.clone()).chain(rest).collect()
        };

        let mut leaves = Vec::new();
        let mut leaf = |name: &'static str, given: &Option<LeafValues>, amount: f32, line: Vec<String>| {
            let given = given.as_ref().ok_or("a leaf is missing its values")?;
            let table = |entries: &[HandValue], t: usize, who: &str| {
                let place = format!("leaves.{name}.{who}");
                leaf_table(entries, given.missing_ev, &range[t], &place)
            };
            leaves.push(Leaf {
                name,
                line,
                pot: 2.0 * amount + spot.dead,
                stack: spot.stack - amount,
                value: [
                    table(&given.opener, OPENER, "opener")?,
                    table(&given.responder, RESPONDER, "responder")?,
                ],
                paid: [amount - posted[OPENER], amount - posted[RESPONDER]],
            });
            Ok::<Node, String>(Node::Flop(leaves.len() - 1))
        };

        let mut replies = Vec::new();
        if spot.responder_may_fold {
            let fold = Node::Fold {
                loser: RESPONDER,
                paid: 0.0,
            };
            replies.push((action(Kind::Fold, posted[RESPONDER]), fold));
        }
        if spot.responder_may_call {
            let flop = leaf("call", &spot.leaves.call, spot.open, line(&["call"]))?;
            replies.push((action(Kind::Call, spot.open), flop));
        }
        if let Some(threebet) = spot.threebet {
            let raise = format!("raise:{threebet}");
            let fold = Node::Fold {
                loser: OPENER,
                paid: spot.open - posted[OPENER],
            };
            let called = line(&[raise.as_str(), "call"]);
            let flop = leaf("threebet_call", &spot.leaves.threebet_call, threebet, called)?;
            let mut answers = vec![
                (action(Kind::Fold, spot.open), fold),
                (action(Kind::Call, threebet), flop),
            ];
            if spot.opener_may_shove {
                let fold = Node::Fold {
                    loser: RESPONDER,
                    paid: threebet - posted[RESPONDER],
                };
                let facing = decision(
                    RESPONDER,
                    FACING_FOURBET,
                    line(&[raise.as_str(), "allin"]),
                    vec![
                        (action(Kind::Fold, threebet), fold),
                        (action(Kind::Call, spot.stack), Node::AllIn),
                    ],
                );
                answers.push((action(Kind::AllIn, spot.stack), facing));
            }
            let facing = decision(OPENER, FACING_THREEBET, line(&[raise.as_str()]), answers);
            replies.push((action(Kind::Raise, threebet), facing));
        }
        if spot.responder_may_shove {
            let fold = Node::Fold {
                loser: OPENER,
                paid: spot.open - posted[OPENER],
            };
            let facing = decision(
                OPENER,
                FACING_SHOVE,
                line(&["allin"]),
                vec![
                    (action(Kind::Fold, spot.open), fold),
                    (action(Kind::Call, spot.stack), Node::AllIn),
                ],
            );
            replies.push((action(Kind::AllIn, spot.stack), facing));
        }
        let facing_open = decision(RESPONDER, FACING_OPEN, line(&[]), replies);
        let mut first = vec![(action(Kind::Raise, spot.open), facing_open)];
        if spot.opener_may_fold {
            let fold = Node::Fold {
                loser: OPENER,
                paid: 0.0,
            };
            first.insert(0, (action(Kind::Fold, posted[OPENER]), fold));
        }
        let root = decision(OPENER, ROOT, vec![], first);

        Ok(Game {
            table: equities(),
            range,
            pot: spot.opener_posted + spot.responder_posted + spot.dead,
            showdown: 2.0 * spot.stack + spot.dead,
            stack_cost: [spot.stack - posted[OPENER], spot.stack - posted[RESPONDER]],
            leaves,
            root,
            deals,
        })
    }

    /// What the end of a line is worth to player `p`, per combo and before
    /// dividing by the opponent hands the combo allows. Combos outside the
    /// player's range may be left at zero.
    fn end(&self, node: &Node, p: usize, opp: &[f32]) -> PerCombo {
        let against = disjoint(opp);
        match node {
            Node::Fold { loser, paid } => {
                let chips = if *loser == p { 0.0 - paid } else { self.pot + paid };
                against.iter().map(|d| chips * d).collect()
            }
            Node::AllIn => (0..COMBOS)
                .into_par_iter()
                .map(|h| {
                    if self.range[p][h] <= 0.0 {
                        return 0.0;
                    }
                    self.showdown * dot(self.table.row(h), opp) - self.stack_cost[p] * against[h]
                })
                .collect(),
            Node::Flop(i) => {
                let leaf = &self.leaves[*i];
                leaf.value[p]
                    .iter()
                    .zip(&against)
                    .map(|(v, d)| (v - leaf.paid[p]) * d)
                    .collect()
            }
            Node::Decision(_) => unreachable!("a decision is not the end of a line"),
        }
    }

    /// Player `p`'s value at `node` per combo against `opp`, the opponent's
    /// weight that gets here. The opponent follows `profile`, and so does
    /// `p` unless `best` has it take its best action at every decision.
    fn value(&self, node: &Node, p: usize, opp: &[f32], profile: &Profile, best: bool) -> PerCombo {
        let Node::Decision(d) = node else {
            return self.end(node, p, opp);
        };
        let sigma = &profile[d.slot];
        if d.player == p {
            let values: Vec<PerCombo> = d
                .children
                .iter()
                .map(|child| self.value(child, p, opp, profile, best))
                .collect();
            return (0..COMBOS)
                .map(|c| {
                    let each = values.iter().zip(sigma).map(|(v, s)| (v[c], s[c]));
                    if best {
                        each.map(|(v, _)| v).fold(f32::NEG_INFINITY, f32::max)
                    } else {
                        each.map(|(v, s)| s * v).sum()
                    }
                })
                .collect();
        }
        let mut out = vec![0.0; COMBOS];
        for (child, s) in d.children.iter().zip(sigma) {
            let reach = scaled(opp, s);
            let value = self.value(child, p, &reach, profile, best);
            out.iter_mut().zip(&value).for_each(|(o, v)| *o += v);
        }
        out
    }

    /// Nash distance as a percent of the pot: the mean of what each player
    /// gains by switching to its best response, with the leaf values held
    /// as given.
    fn exploitability(&self, average: &Profile) -> f64 {
        let mut gain = 0.0f64;
        for p in 0..2 {
            let opp = &self.range[1 - p];
            let best = self.value(&self.root, p, opp, average, true);
            let held = self.value(&self.root, p, opp, average, false);
            for c in 0..COMBOS {
                gain += (self.range[p][c] as f64) * (best[c] as f64 - held[c] as f64);
            }
        }
        gain / self.deals / 2.0 / self.pot as f64 * 100.0
    }
}

fn decision(player: usize, slot: usize, line: Vec<String>, options: Vec<(Action, Node)>) -> Node {
    let (actions, children) = options.into_iter().unzip();
    Node::Decision(Decision {
        player,
        slot,
        line,
        actions,
        children,
    })
}

fn scaled(reach: &[f32], by: &[f32]) -> PerCombo {
    reach.iter().zip(by).map(|(r, s)| r * s).collect()
}

/// Each action's share of `cells` per combo, with an even split where a
/// combo has nothing above zero.
fn shares(cells: &[PerCombo]) -> Vec<PerCombo> {
    let mut out = vec![vec![0.0; COMBOS]; cells.len()];
    let even = 1.0 / cells.len().max(1) as f32;
    for c in 0..COMBOS {
        let total: f32 = cells.iter().map(|a| a[c].max(0.0)).sum();
        for (o, a) in out.iter_mut().zip(cells) {
            o[c] = if total > 0.0 { a[c].max(0.0) / total } else { even };
        }
    }
    out
}

/// The running solve: regrets and strategy sums per slot, action and combo.
struct Trainer {
    regret: Profile,
    sum: Profile,
}

impl Trainer {
    fn new(node: &Node) -> Trainer {
        let mut sizes = [0; SLOTS];
        count(node, &mut sizes);
        let zero = || -> Profile { sizes.iter().map(|&n| vec![vec![0.0; COMBOS]; n]).collect() };
        Trainer {
            regret: zero(),
            sum: zero(),
        }
    }

    fn current(&self) -> Profile {
        self.regret.iter().map(|slot| shares(slot)).collect()
    }

    fn average(&self) -> Profile {
        self.sum.iter().map(|slot| shares(slot)).collect()
    }

    /// One pass for each player, the responder against the opener's updated
    /// strategy.
    fn iterate(&mut self, g: &Game, keep: Keep) {
        let ones = vec![1.0; COMBOS];
        for p in 0..2 {
            let now = self.current();
            self.train(g, &g.root, p, &ones, &g.range[1 - p], &now, keep);
        }
    }

    /// Player `p`'s value at `node` on the current strategies, updating its
    /// regrets and strategy sums on the way. `own` is how often `p`'s
    /// strategy gets each combo here.
    #[allow(clippy::too_many_arguments)]
    fn train(
        &mut self,
        g: &Game,
        node: &Node,
        p: usize,
        own: &[f32],
        opp: &[f32],
        now: &Profile,
        keep: Keep,
    ) -> PerCombo {
        let Node::Decision(d) = node else {
            return g.end(node, p, opp);
        };
        let sigma = &now[d.slot];
        if d.player != p {
            let mut out = vec![0.0; COMBOS];
            for (child, s) in d.children.iter().zip(sigma) {
                let value = self.train(g, child, p, own, &scaled(opp, s), now, keep);
                out.iter_mut().zip(&value).for_each(|(o, v)| *o += v);
            }
            return out;
        }
        let values: Vec<PerCombo> = d
            .children
            .iter()
            .zip(sigma)
            .map(|(child, s)| self.train(g, child, p, &scaled(own, s), opp, now, keep))
            .collect();
        let mut out = vec![0.0; COMBOS];
        for c in 0..COMBOS {
            if g.range[p][c] <= 0.0 {
                continue;
            }
            let value: f32 = values.iter().zip(sigma).map(|(v, s)| s[c] * v[c]).sum();
            out[c] = value;
            for (a, action) in values.iter().enumerate() {
                let r = &mut self.regret[d.slot][a][c];
                let kept = if *r > 0.0 { keep.positive } else { keep.negative };
                *r = *r * kept + action[c] - value;
                let s = &mut self.sum[d.slot][a][c];
                *s = *s * keep.sum + own[c] * sigma[a][c];
            }
        }
        out
    }
}

fn count(node: &Node, sizes: &mut [usize; SLOTS]) {
    if let Node::Decision(d) = node {
        sizes[d.slot] = d.actions.len();
        d.children.iter().for_each(|child| count(child, sizes));
    }
}

/// `reach` as a weighted range the postflop solver reads, with weights to
/// four decimals and combos that round to zero left out.
fn range_string(reach: &[f32]) -> String {
    let mut parts = Vec::new();
    for (c, r) in reach.iter().enumerate() {
        let weight = (r.clamp(0.0, 1.0) * 1e4).round() / 1e4;
        if weight > 0.0 {
            parts.push(format!("{}:{}", cards(c), weight));
        }
    }
    parts.join(",")
}

struct Reports {
    nodes: Vec<NodeReport>,
    leaves: Vec<LeafReport>,
}

/// Reports `node` and everything under it. `reach` is each player's range
/// weight that gets here on the average strategies.
fn report(g: &Game, node: &Node, reach: &[PerCombo; 2], average: &Profile, out: &mut Reports) {
    match node {
        Node::Decision(d) => {
            let (p, sigma) = (d.player, &average[d.slot]);
            let opp = &reach[1 - p];
            let facing = disjoint(opp);
            let values: Vec<PerCombo> = d
                .children
                .iter()
                .map(|child| g.value(child, p, opp, average, false))
                .collect();
            let combos = (0..COMBOS)
                .filter(|&c| g.range[p][c] > 0.0)
                .map(|c| ComboReport {
                    cards: cards(c),
                    weight: g.range[p][c],
                    reach: reach[p][c],
                    strategy: sigma.iter().map(|s| s[c]).collect(),
                    ev: values.iter().map(|v| per_deal(v[c], facing[c])).collect(),
                })
                .collect();
            out.nodes.push(NodeReport {
                line: d.line.clone(),
                player: p,
                actions: d.actions.clone(),
                opponent_reach: share(opp, &g.range[1 - p]),
                combos,
            });
            for (child, s) in d.children.iter().zip(sigma) {
                let mut next = reach.clone();
                next[p] = scaled(&reach[p], s);
                report(g, child, &next, average, out);
            }
        }
        Node::Flop(i) => {
            let leaf = &g.leaves[*i];
            let facing = [disjoint(&reach[RESPONDER]), disjoint(&reach[OPENER])];
            let pairs = weighted_sum(&reach[OPENER], &facing[OPENER]);
            let mut values = 0.0f64;
            for p in 0..2 {
                for c in 0..COMBOS {
                    values += (reach[p][c] * facing[p][c]) as f64 * leaf.value[p][c] as f64;
                }
            }
            out.leaves.push(LeafReport {
                name: leaf.name,
                line: leaf.line.clone(),
                pot: leaf.pot,
                stack: leaf.stack,
                reach: (pairs / g.deals) as f32,
                opener_range: range_string(&reach[OPENER]),
                responder_range: range_string(&reach[RESPONDER]),
                value_sum: (pairs > 1e-9 * g.deals).then_some((values / pairs) as f32),
            });
        }
        Node::Fold { .. } | Node::AllIn => {}
    }
}

/// Solves the spot until the target or the iteration cap and reports every
/// decision and flop leaf. Runs on the current rayon pool and does not read
/// `spot.threads`.
pub fn solve_deep(spot: &DeepSpot) -> Result<DeepSolution, String> {
    let started = Instant::now();
    let game = Game::new(spot)?;
    let mut trainer = Trainer::new(&game.root);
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
            expl = game.exploitability(&trainer.average());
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
    let mut out = Reports {
        nodes: Vec::new(),
        leaves: Vec::new(),
    };
    report(&game, &game.root, &game.range, &trainer.average(), &mut out);
    Ok(DeepSolution {
        stopped,
        iterations,
        exploitability_pct: expl,
        seconds: started.elapsed().as_secs_f64(),
        nodes: out.nodes,
        leaves: out.leaves,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(extra: &str) -> DeepSpot {
        serde_json::from_str(&format!(
            r#"{{"stack": 100, "responder_posted": 1, "dead": 0.5, "open": 2.5,
                "opener_range": "AA", "responder_range": "KK",
                "target_exploitability": 0.1, "max_iterations": 100{extra}}}"#
        ))
        .unwrap()
    }

    const CALL: &str = r#""call": {"opener": [{"hand": "AA", "ev": 4}],
        "responder": [{"hand": "KK", "ev": 2}]}"#;
    const THREEBET: &str = r#""threebet_call": {"opener": [{"hand": "AA", "ev": 15}],
        "responder": [{"hand": "KK", "ev": 8}]}"#;

    #[test]
    fn refuses_bad_input() {
        let both = format!(r#", "threebet": 11, "leaves": {{{CALL}, {THREEBET}}}"#);
        assert!(spot(&both).validate().is_ok());
        let err = spot("").validate().unwrap_err();
        assert!(err.contains("leaves.call"), "{err}");
        let err = spot(&format!(r#", "threebet": 11, "leaves": {{{CALL}}}"#))
            .validate()
            .unwrap_err();
        assert!(err.contains("leaves.threebet_call"), "{err}");
        let mut s = spot(&both);
        s.threebet = Some(2.5);
        assert!(s.validate().unwrap_err().contains("more than the open"));
        s.threebet = Some(100.0);
        assert!(s.validate().unwrap_err().contains("less than the stack"));
        let mut s = spot(&both);
        (s.threebet, s.responder_may_fold) = (None, false);
        (s.responder_may_call, s.responder_may_shove) = (false, false);
        assert!(s.validate().unwrap_err().contains("at least one action"));
    }

    #[test]
    fn a_hand_in_range_needs_a_leaf_value() {
        let leaves = r#", "leaves": {"call": {"opener": [{"hand": "AA", "ev": 4}],
            "responder": [{"hand": "KsKh", "ev": 2}]}}"#;
        let err = solve_deep(&spot(leaves)).err().unwrap();
        assert!(err.contains("leaves.call.responder has no value for K"), "{err}");
        let filled = leaves.replace(r#"2}]"#, r#"2}], "missing_ev": 0"#);
        assert!(solve_deep(&spot(&filled)).is_ok());
        let two = leaves.replace("KsKh", "KK,QQ");
        assert!(solve_deep(&spot(&two)).err().unwrap().contains("one hand"));
    }

    #[test]
    fn a_combo_value_wins_over_its_class_when_it_comes_later() {
        let range = weights(&Some("AK".into())).unwrap();
        let entry = |hand: &str, ev| HandValue {
            hand: hand.into(),
            ev,
        };
        let entries = [
            entry("AK", Some(1.0)),
            entry("AKs", Some(2.0)),
            entry("AhKh", Some(3.0)),
            entry("AsKs", None),
        ];
        let table = leaf_table(&entries, None, &range, "here").unwrap();
        let at = |text: &str| {
            let combo = parse_range(text, &[]).unwrap()[0];
            table[combo_index(combo.cards[0], combo.cards[1])]
        };
        assert_eq!(at("AhKd"), 1.0);
        assert_eq!(at("AsKs"), 2.0);
        assert_eq!(at("AhKh"), 3.0);
    }

    #[test]
    fn writes_reach_as_a_range_the_postflop_solver_reads() {
        let mut reach = vec![0.0; COMBOS];
        let idx = |a, b| combo_index(a, b);
        (reach[idx(51, 50)], reach[idx(51, 47)], reach[idx(3, 2)]) = (1.0, 0.37004, 0.00004);
        let text = range_string(&reach);
        assert_eq!(text, "AsKs:0.37,AsAh:1");
        let parsed = parse_range(&text, &[]).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].weight, 0.37);
    }
}
