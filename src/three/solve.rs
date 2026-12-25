//! Discounted CFR for three players on a turn or river tree, with each
//! player's exact best response.
//!
//! With three players regret minimization isn't known to reach a Nash
//! equilibrium, so a solve is judged by what it reports: how much each
//! player could gain by changing only their own strategy.

use super::values::{deals, end_values, others, Hands};
use super::{build, Layer, Node, ThreeSpot};
use crate::cards::{card_name, parse_board, Card};
use crate::range::{parse_range, Combo};
use crate::solve::{pick, ComboReport, Keep, NodeReport, Stop};
use crate::tree::Action;
use rayon::prelude::*;
use serde::Serialize;
use std::time::Instant;

/// Iterations between best-response checks.
const CHECK_EVERY: u32 = 10;

/// Memory a turn spot may take when it doesn't say, in megabytes.
const TURN_MEMORY_MB: usize = 1024;

/// The share of deals each river card comes in: a turn board and three hands
/// leave 42 cards.
const RIVER_SHARE: f32 = 1.0 / 42.0;

/// The tree with regrets and strategy sums at each decision, one cell per
/// action and hand.
enum Tree {
    Decision {
        player: usize,
        actions: Vec<Action>,
        children: Vec<Tree>,
        regret: Vec<f32>,
        sum: Vec<f32>,
    },
    /// One child per river card, in the order of [`Game::rivers`].
    River(Vec<Tree>),
    End {
        folded: [bool; 3],
        put: [f32; 3],
        pots: Vec<Layer>,
    },
}

impl Tree {
    /// `start` gives each regret its starting value.
    fn of(node: &Node, g: &Game, start: &mut impl FnMut() -> f32) -> Tree {
        match node {
            Node::Decision {
                player,
                actions,
                children,
            } => {
                let cells = actions.len() * g.hands[*player].len();
                Tree::Decision {
                    player: *player,
                    actions: actions.clone(),
                    regret: (0..cells).map(|_| start()).collect(),
                    children: children.iter().map(|c| Tree::of(c, g, start)).collect(),
                    sum: vec![0.0; cells],
                }
            }
            Node::River(next) => {
                Tree::River(g.rivers.iter().map(|r| Tree::of(next, &r.game, start)).collect())
            }
            Node::End { folded, put, pots } => Tree::End {
                folded: *folded,
                put: *put,
                pots: pots.clone(),
            },
        }
    }

    /// The nodes and bytes the tree for `node` will hold.
    fn size(node: &Node, g: &Game) -> (usize, usize) {
        let own = std::mem::size_of::<Tree>();
        let (bytes, below) = match node {
            Node::Decision {
                player,
                actions,
                children,
            } => {
                let cells = actions.len() * g.hands[*player].len();
                (
                    own + std::mem::size_of_val(&actions[..]) + cells * 2 * std::mem::size_of::<f32>(),
                    children.iter().map(|c| Tree::size(c, g)).collect::<Vec<_>>(),
                )
            }
            Node::River(next) => (own, g.rivers.iter().map(|r| Tree::size(next, &r.game)).collect()),
            Node::End { pots, .. } => (own + std::mem::size_of_val(&pots[..]), Vec::new()),
        };
        below
            .into_iter()
            .fold((1, bytes), |(n, b), (nodes, bytes)| (n + nodes, b + bytes))
    }
}

/// The hands each player can hold on one board.
struct Game {
    hands: [Hands; 3],
    /// The game after each river card. Empty once the board has five cards.
    rivers: Vec<River>,
}

/// The game after one river card, without the hands that hold it.
struct River {
    game: Game,
    /// For each player's hands here, their place among the hands on the turn.
    from: [Vec<usize>; 3],
}

impl Game {
    fn new(combos: &[Vec<Combo>; 3], board: &[Card]) -> Game {
        let cards = if board.len() == 4 { 0..52 } else { 0..0 };
        Game {
            hands: [0, 1, 2].map(|p| Hands::new(combos[p].clone(), board)),
            rivers: cards
                .filter(|c| !board.contains(c))
                .map(|card| River::new(combos, board, card))
                .collect(),
        }
    }
}

impl River {
    fn new(combos: &[Vec<Combo>; 3], board: &[Card], card: Card) -> River {
        let from = [0, 1, 2].map(|p| -> Vec<usize> {
            (0..combos[p].len())
                .filter(|&i| !combos[p][i].holds(card))
                .collect()
        });
        let left = [0, 1, 2].map(|p| from[p].iter().map(|&i| combos[p][i]).collect());
        let board: Vec<Card> = board.iter().copied().chain([card]).collect();
        River {
            game: Game::new(&left, &board),
            from,
        }
    }

    /// Player `p`'s reach on the turn, for the hands left here.
    fn keep(&self, p: usize, reach: &[f32]) -> Vec<f32> {
        self.from[p].iter().map(|&i| reach[i]).collect()
    }

    fn reach(&self, reach: &Reach) -> Reach {
        [0, 1, 2].map(|p| self.keep(p, &reach[p]))
    }
}

/// Player `t`'s values on the turn from their values after each river card.
fn over_rivers(g: &Game, t: usize, values: &[Vec<f32>]) -> Vec<f32> {
    let mut out = vec![0.0; g.hands[t].len()];
    for (river, value) in g.rivers.iter().zip(values) {
        for (&i, v) in river.from[t].iter().zip(value) {
            out[i] += v * RIVER_SHARE;
        }
    }
    out
}

type Reach = [Vec<f32>; 3];

fn views(reach: &Reach) -> [&[f32]; 3] {
    [&reach[0], &reach[1], &reach[2]]
}

/// Regret matching: each action in proportion to its positive regret.
fn matched(regret: &[f32], actions: usize, n: usize) -> Vec<f32> {
    let mut s = vec![0.0; regret.len()];
    for h in 0..n {
        let total: f32 = (0..actions).map(|k| regret[k * n + h].max(0.0)).sum();
        for k in 0..actions {
            s[k * n + h] = if total > 0.0 {
                regret[k * n + h].max(0.0) / total
            } else {
                1.0 / actions as f32
            };
        }
    }
    s
}

fn averaged(sum: &[f32], actions: usize, n: usize) -> Vec<f32> {
    let mut s = vec![0.0; sum.len()];
    for h in 0..n {
        let total: f32 = (0..actions).map(|k| sum[k * n + h]).sum();
        for k in 0..actions {
            s[k * n + h] = if total > 0.0 {
                sum[k * n + h] / total
            } else {
                1.0 / actions as f32
            };
        }
    }
    s
}

/// `reach` with player `p`'s hands scaled by how often they take action `k`.
fn after(reach: &Reach, p: usize, strategy: &[f32], k: usize) -> Reach {
    let mut next = reach.clone();
    let n = next[p].len();
    for (r, s) in next[p].iter_mut().zip(&strategy[k * n..(k + 1) * n]) {
        *r *= s;
    }
    next
}

fn nobody(reach: &[f32]) -> bool {
    reach.iter().all(|r| *r == 0.0)
}

/// Adds player `t`'s current strategy to its strategy sums below a node the
/// others don't reach this pass. Nothing there has a value to learn from,
/// but the average strategy still counts how `t` would play it.
fn keep_averaging(g: &Game, node: &mut Tree, t: usize, own: &[f32], keep: Keep) {
    if nobody(own) {
        return;
    }
    let (player, actions, children, regret, sum) = match node {
        Tree::Decision {
            player,
            actions,
            children,
            regret,
            sum,
        } => (player, actions, children, regret, sum),
        Tree::River(children) => {
            children
                .par_iter_mut()
                .zip(&g.rivers)
                .for_each(|(child, r)| keep_averaging(&r.game, child, t, &r.keep(t, own), keep));
            return;
        }
        Tree::End { .. } => return,
    };
    if *player != t {
        for child in children {
            keep_averaging(g, child, t, own, keep);
        }
        return;
    }
    let n = g.hands[t].len();
    let strategy = matched(regret, actions.len(), n);
    for (k, child) in children.iter_mut().enumerate() {
        let mut next = own.to_vec();
        for h in 0..n {
            let s = &mut sum[k * n + h];
            *s = *s * keep.sum + own[h] * strategy[k * n + h];
            next[h] *= strategy[k * n + h];
        }
        keep_averaging(g, child, t, &next, keep);
    }
}

/// One pass of regret updates for player `t`. Returns `t`'s values per hand,
/// weighted by the other two players' reach.
fn train(g: &Game, node: &mut Tree, t: usize, reach: &Reach, keep: Keep) -> Vec<f32> {
    let n = g.hands[t].len();
    let [a, b] = others(t);
    if nobody(&reach[a]) || nobody(&reach[b]) {
        keep_averaging(g, node, t, &reach[t], keep);
        return vec![0.0; n];
    }
    match node {
        Tree::End { folded, put, pots } => {
            let mut out = vec![0.0; n];
            end_values(t, &g.hands, views(reach), *folded, *put, pots, &mut out);
            out
        }
        Tree::River(children) => {
            let values: Vec<Vec<f32>> = children
                .par_iter_mut()
                .zip(&g.rivers)
                .map(|(child, r)| train(&r.game, child, t, &r.reach(reach), keep))
                .collect();
            over_rivers(g, t, &values)
        }
        Tree::Decision {
            player,
            actions,
            children,
            regret,
            sum,
        } => {
            let p = *player;
            let strategy = matched(regret, actions.len(), g.hands[p].len());
            let values: Vec<Vec<f32>> = children
                .par_iter_mut()
                .enumerate()
                .map(|(k, child)| train(g, child, t, &after(reach, p, &strategy, k), keep))
                .collect();
            if p != t {
                let mut out = vec![0.0; n];
                for value in &values {
                    out.iter_mut().zip(value).for_each(|(o, v)| *o += v);
                }
                return out;
            }
            let mut out = vec![0.0; n];
            for (k, value) in values.iter().enumerate() {
                for h in 0..n {
                    out[h] += strategy[k * n + h] * value[h];
                }
            }
            for (k, value) in values.iter().enumerate() {
                for h in 0..n {
                    let r = &mut regret[k * n + h];
                    *r = *r * if *r > 0.0 { keep.positive } else { keep.negative } + value[h] - out[h];
                    let s = &mut sum[k * n + h];
                    *s = *s * keep.sum + reach[t][h] * strategy[k * n + h];
                }
            }
            out
        }
    }
}

/// Player `t`'s values per hand with the others on their average strategies.
struct Values {
    /// With `t` on its average strategy.
    average: Vec<f32>,
    /// With `t` on its best reply.
    best: Vec<f32>,
}

fn value(g: &Game, node: &Tree, t: usize, reach: &Reach) -> Values {
    let n = g.hands[t].len();
    let [a, b] = others(t);
    let same = |values: Vec<f32>| Values {
        best: values.clone(),
        average: values,
    };
    if nobody(&reach[a]) || nobody(&reach[b]) {
        return same(vec![0.0; n]);
    }
    match node {
        Tree::End { folded, put, pots } => {
            let mut out = vec![0.0; n];
            end_values(t, &g.hands, views(reach), *folded, *put, pots, &mut out);
            same(out)
        }
        Tree::River(children) => {
            let (average, best): (Vec<_>, Vec<_>) = children
                .par_iter()
                .zip(&g.rivers)
                .map(|(child, r)| {
                    let v = value(&r.game, child, t, &r.reach(reach));
                    (v.average, v.best)
                })
                .unzip();
            Values {
                average: over_rivers(g, t, &average),
                best: over_rivers(g, t, &best),
            }
        }
        Tree::Decision {
            player,
            actions,
            children,
            sum,
            ..
        } => {
            let p = *player;
            let strategy = averaged(sum, actions.len(), g.hands[p].len());
            let values: Vec<Values> = children
                .par_iter()
                .enumerate()
                .map(|(k, child)| {
                    if p == t {
                        value(g, child, t, reach)
                    } else {
                        value(g, child, t, &after(reach, p, &strategy, k))
                    }
                })
                .collect();
            let mut average = vec![0.0; n];
            let mut best = vec![if p == t { f32::NEG_INFINITY } else { 0.0 }; n];
            for (k, v) in values.iter().enumerate() {
                for h in 0..n {
                    if p == t {
                        average[h] += strategy[k * n + h] * v.average[h];
                        best[h] = best[h].max(v.best[h]);
                    } else {
                        average[h] += v.average[h];
                        best[h] += v.best[h];
                    }
                }
            }
            Values { average, best }
        }
    }
}

/// What each player gains by switching to their best reply, as a percent
/// of the pot, and each player's value on the average strategies in chips.
fn gains(g: &Game, root: &Tree, start: &Reach, pot: f64) -> ([f64; 3], [f64; 3]) {
    let mut dealt = vec![0.0; g.hands[0].len()];
    deals(0, &g.hands, views(start), &mut dealt);
    let all: f64 = dealt.iter().zip(&start[0]).map(|(d, w)| (d * w) as f64).sum();
    let mean = |t: usize, v: &[f32]| -> f64 {
        v.iter().zip(&start[t]).map(|(v, w)| (v * w) as f64).sum::<f64>() / all
    };
    let (mut gains, mut values) = ([0.0; 3], [0.0; 3]);
    for t in 0..3 {
        let v = value(g, root, t, start);
        values[t] = mean(t, &v.average);
        gains[t] = (mean(t, &v.best) - values[t]) / pot * 100.0;
    }
    (gains, values)
}

#[derive(Debug, Serialize)]
pub struct ThreeSolution {
    pub stopped: Stop,
    pub iterations: u32,
    /// The mean of the three players' best-response gains, as a percent of
    /// the pot.
    pub exploitability_pct: f64,
    /// What each player gains by changing only their own strategy, as a
    /// percent of the pot.
    pub gains_pct: [f64; 3],
    /// Each player's value in chips from the start of the spot. They add
    /// up to the pot.
    pub values: [f64; 3],
    pub seconds: f64,
    pub tree_nodes: usize,
    pub nodes: Vec<NodeReport>,
}

fn report(g: &Game, root: &Tree, start: &Reach, line: &[String]) -> Result<NodeReport, String> {
    let mut reach = start.clone();
    let mut node = root;
    for step in line {
        let Tree::Decision {
            player,
            actions,
            children,
            sum,
            ..
        } = node
        else {
            return Err(match node {
                Tree::River(_) => format!("line {line:?} goes past the river card at {step:?}"),
                _ => format!("line {line:?} ends before {step:?}"),
            });
        };
        let k = pick(actions, step)?;
        let strategy = averaged(sum, actions.len(), g.hands[*player].len());
        reach = after(&reach, *player, &strategy, k);
        node = &children[k];
    }
    let Tree::Decision {
        player,
        actions,
        children,
        sum,
        ..
    } = node
    else {
        return Err(format!("line {line:?} doesn't end at a decision"));
    };
    let p = *player;
    let n = g.hands[p].len();
    let strategy = averaged(sum, actions.len(), n);
    let values: Vec<Vec<f32>> = children.iter().map(|c| value(g, c, p, &reach).average).collect();
    let mut dealt = vec![0.0; n];
    deals(p, &g.hands, views(&reach), &mut dealt);
    let most = dealt.iter().copied().fold(f32::MIN_POSITIVE, f32::max);
    let combos = (0..n)
        .map(|h| {
            let c = g.hands[p].combos[h];
            ComboReport {
                cards: format!("{}{}", card_name(c.cards[0]), card_name(c.cards[1])),
                weight: c.weight,
                reach: reach[p][h],
                strategy: (0..actions.len()).map(|k| strategy[k * n + h]).collect(),
                ev: (0..actions.len())
                    .map(|k| (dealt[h] > 1e-6 * most).then(|| values[k][h] / dealt[h]))
                    .collect(),
            }
        })
        .collect();
    let share = |o: usize| reach[o].iter().sum::<f32>() / start[o].iter().sum::<f32>();
    let [a, b] = others(p);
    Ok(NodeReport {
        line: line.to_vec(),
        player: p,
        actions: actions.clone(),
        opponent_reach: share(a) * share(b),
        combos,
    })
}

/// Solves a three-player turn or river spot until the target or the iteration cap
/// and reports the requested lines. Runs on the current rayon pool and
/// does not read `spot.threads`; the result is the same on any number of
/// threads.
pub fn solve_three(spot: &ThreeSpot) -> Result<ThreeSolution, String> {
    let started = Instant::now();
    let (shape, _) = build(spot)?;
    let board = parse_board(&spot.board)?;
    let mut combos: [Vec<Combo>; 3] = Default::default();
    for (i, text) in spot.ranges.iter().enumerate() {
        combos[i] = parse_range(text, &board)?;
        if combos[i].is_empty() {
            return Err(format!("player {i}'s range has no hands on this board"));
        }
    }
    let start: Reach = [0, 1, 2].map(|p| combos[p].iter().map(|c| c.weight).collect());
    let game = Game::new(&combos, &board);
    let mut dealt = vec![0.0; game.hands[0].len()];
    deals(0, &game.hands, views(&start), &mut dealt);
    if dealt.iter().all(|d| *d <= 0.0) {
        return Err("the ranges share no three hands that can be dealt together".into());
    }
    let (tree_nodes, bytes) = Tree::size(&shape, &game);
    let default = (board.len() == 4).then_some(TURN_MEMORY_MB);
    if let Some(mb) = spot.max_memory_mb.or(default) {
        if bytes > mb.saturating_mul(1 << 20) {
            return Err(format!(
                "the tree needs {} MB, more than {mb}: use fewer sizes or narrower ranges",
                bytes.div_ceil(1 << 20)
            ));
        }
    }
    // xorshift, for regrets between zero and the pot
    let mut state = spot
        .start_seed
        .map(|seed| seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut first_regret = || match state.as_mut() {
        None => 0.0,
        Some(s) => {
            *s ^= *s << 13;
            *s ^= *s >> 7;
            *s ^= *s << 17;
            (*s >> 40) as f32 / (1u64 << 24) as f32 * spot.pot
        }
    };
    let mut root = Tree::of(&shape, &game, &mut first_regret);

    let target = spot.target_exploitability as f64;
    let mut stopped = Stop::Iterations;
    let mut iterations = 0;
    let (mut gained, mut values) = ([f64::INFINITY; 3], [0.0; 3]);
    for it in 1..=spot.max_iterations {
        for t in 0..3 {
            train(&game, &mut root, t, &start, Keep::at(it));
        }
        iterations = it;
        let late = spot
            .max_seconds
            .is_some_and(|s| started.elapsed().as_secs_f64() >= s);
        if it % CHECK_EVERY == 0 || it == spot.max_iterations || late {
            (gained, values) = gains(&game, &root, &start, spot.pot as f64);
            if gained.iter().sum::<f64>() / 3.0 <= target {
                stopped = Stop::Target;
                break;
            }
            if late {
                stopped = Stop::Deadline;
                break;
            }
        }
    }
    let nodes = spot
        .lines
        .iter()
        .map(|l| report(&game, &root, &start, l))
        .collect::<Result<_, _>>()?;
    Ok(ThreeSolution {
        stopped,
        iterations,
        exploitability_pct: gained.iter().sum::<f64>() / 3.0,
        gains_pct: gained,
        values,
        seconds: started.elapsed().as_secs_f64(),
        tree_nodes,
        nodes,
    })
}

#[cfg(test)]
mod tests {
    use super::super::payoffs;
    use super::*;

    /// Player values on the average strategies, one deal at a time. `deal`
    /// is each player's hand on this board, and its probability is `chance`.
    fn walk(g: &Game, node: &Tree, deal: [usize; 3], chance: f64, out: &mut [f64; 3]) {
        match node {
            Tree::End { folded, put, pots } => {
                let strength = [0, 1, 2].map(|p| (!folded[p]).then(|| g.hands[p].strength[deal[p]]));
                for (o, x) in out.iter_mut().zip(payoffs(pots, *put, strength)) {
                    *o += chance * x as f64;
                }
            }
            Tree::River(children) => {
                for (child, r) in children.iter().zip(&g.rivers) {
                    let here = [0, 1, 2].map(|p| r.from[p].iter().position(|&i| i == deal[p]));
                    if let [Some(a), Some(b), Some(c)] = here {
                        walk(&r.game, child, [a, b, c], chance / 42.0, out);
                    }
                }
            }
            Tree::Decision {
                player,
                actions,
                children,
                sum,
                ..
            } => {
                let n = g.hands[*player].len();
                let strategy = averaged(sum, actions.len(), n);
                for (k, child) in children.iter().enumerate() {
                    let s = strategy[k * n + deal[*player]] as f64;
                    walk(g, child, deal, chance * s, out);
                }
            }
        }
    }

    /// Bets on both streets, side pots and hands that hold river cards.
    #[test]
    fn turn_values_match_a_sum_over_every_deal() {
        let spot: ThreeSpot = serde_json::from_str(
            r#"{"board": "Kd 3h Ad 6h", "ranges": ["AsAc,KsQs:0.5,Th9h", "KhKc,QdJd,6s6c:0.7", "AhKs,7d7c,JhTh"],
                "pot": 10, "stacks": [40, 12, 30], "turn": {"bet": [50], "raise": [100]},
                "river": {"bet": [75]}, "raise_cap": 1, "target_exploitability": 0, "max_iterations": 1}"#,
        )
        .unwrap();
        let board = parse_board(&spot.board).unwrap();
        let combos = [0, 1, 2].map(|p| parse_range(&spot.ranges[p], &board).unwrap());
        let start: Reach = [0, 1, 2].map(|p| combos[p].iter().map(|c| c.weight).collect());
        let g = Game::new(&combos, &board);
        assert_eq!(g.rivers.len(), 48);
        let mut root = Tree::of(&build(&spot).unwrap().0, &g, &mut || 0.0);
        for it in 1..=5 {
            for t in 0..3 {
                train(&g, &mut root, t, &start, Keep::at(it));
            }
        }
        let (mut want, mut all) = ([0.0; 3], 0.0);
        for (a, x) in combos[0].iter().enumerate() {
            for (b, y) in combos[1].iter().enumerate() {
                for (c, z) in combos[2].iter().enumerate() {
                    if x.overlaps(y) || x.overlaps(z) || y.overlaps(z) {
                        continue;
                    }
                    let weight = (x.weight * y.weight * z.weight) as f64;
                    all += weight;
                    walk(&g, &root, [a, b, c], weight, &mut want);
                }
            }
        }
        let (gained, values) = gains(&g, &root, &start, 10.0);
        for (v, w) in values.iter().zip(want) {
            assert!((v - w / all).abs() < 1e-4, "{values:?} vs {want:?} over {all}");
        }
        assert!(gained.iter().all(|x| *x > -1e-4), "{gained:?}");
    }
}
