//! Discounted CFR for three players on a river tree, with each player's
//! exact best response.
//!
//! With three players regret minimization isn't known to reach a Nash
//! equilibrium, so a solve is judged by what it reports: how much each
//! player could gain by changing only their own strategy.

use super::values::{deals, end_values, others, Hands};
use super::{build, Layer, Node, ThreeSpot};
use crate::cards::card_name;
use crate::range::parse_range;
use crate::solve::{pick, ComboReport, Keep, NodeReport, Stop};
use crate::tree::Action;
use rayon::prelude::*;
use serde::Serialize;
use std::time::Instant;

/// Iterations between best-response checks.
const CHECK_EVERY: u32 = 10;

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
    End {
        folded: [bool; 3],
        put: [f32; 3],
        pots: Vec<Layer>,
    },
}

impl Tree {
    /// `start` gives each regret its starting value.
    fn of(node: Node, sizes: [usize; 3], start: &mut impl FnMut() -> f32) -> Tree {
        match node {
            Node::Decision {
                player,
                actions,
                children,
            } => {
                let cells = actions.len() * sizes[player];
                Tree::Decision {
                    player,
                    actions,
                    regret: (0..cells).map(|_| start()).collect(),
                    children: children.into_iter().map(|c| Tree::of(c, sizes, start)).collect(),
                    sum: vec![0.0; cells],
                }
            }
            Node::End { folded, put, pots } => Tree::End { folded, put, pots },
        }
    }
}

struct Game {
    hands: [Hands; 3],
    pot: f64,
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
    let Tree::Decision {
        player,
        actions,
        children,
        regret,
        sum,
    } = node
    else {
        return;
    };
    if nobody(own) {
        return;
    }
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

/// Player `t`'s values per hand with the others on their average strategies
/// and `t` on its average strategy, or on its best reply when `best` is set.
fn value(g: &Game, node: &Tree, t: usize, reach: &Reach, best: bool) -> Vec<f32> {
    let n = g.hands[t].len();
    let [a, b] = others(t);
    if nobody(&reach[a]) || nobody(&reach[b]) {
        return vec![0.0; n];
    }
    match node {
        Tree::End { folded, put, pots } => {
            let mut out = vec![0.0; n];
            end_values(t, &g.hands, views(reach), *folded, *put, pots, &mut out);
            out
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
            let mut out = vec![if best && p == t { f32::NEG_INFINITY } else { 0.0 }; n];
            let values: Vec<Vec<f32>> = children
                .par_iter()
                .enumerate()
                .map(|(k, child)| {
                    if p == t {
                        value(g, child, t, reach, best)
                    } else {
                        value(g, child, t, &after(reach, p, &strategy, k), best)
                    }
                })
                .collect();
            for (k, v) in values.iter().enumerate() {
                if p != t {
                    out.iter_mut().zip(v).for_each(|(o, v)| *o += v);
                    continue;
                }
                for h in 0..n {
                    out[h] = if best {
                        out[h].max(v[h])
                    } else {
                        out[h] + strategy[k * n + h] * v[h]
                    };
                }
            }
            out
        }
    }
}

/// What each player gains by switching to their best reply, as a percent
/// of the pot, and each player's value on the average strategies in chips.
fn gains(g: &Game, root: &Tree, start: &Reach) -> ([f64; 3], [f64; 3]) {
    let mut dealt = vec![0.0; g.hands[0].len()];
    deals(0, &g.hands, views(start), &mut dealt);
    let all: f64 = dealt.iter().zip(&start[0]).map(|(d, w)| (d * w) as f64).sum();
    let mean = |t: usize, best: bool| -> f64 {
        let v = value(g, root, t, start, best);
        v.iter().zip(&start[t]).map(|(v, w)| (v * w) as f64).sum::<f64>() / all
    };
    let values = [0, 1, 2].map(|t| mean(t, false));
    let gains = [0, 1, 2].map(|t| (mean(t, true) - values[t]) / g.pot * 100.0);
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
            return Err(format!("line {line:?} ends before {step:?}"));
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
    let values: Vec<Vec<f32>> = children.iter().map(|c| value(g, c, p, &reach, false)).collect();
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

/// Solves a three-player river spot until the target or the iteration cap
/// and reports the requested lines. Runs on the current rayon pool and
/// does not read `spot.threads`; the result is the same on any number of
/// threads.
pub fn solve_three(spot: &ThreeSpot) -> Result<ThreeSolution, String> {
    let started = Instant::now();
    let (root, tree_nodes) = build(spot)?;
    let board = crate::cards::parse_board(&spot.board)?;
    if board.len() != 5 {
        return Err("a three-player spot needs a five-card board".into());
    }
    let mut ranges = Vec::new();
    for (i, text) in spot.ranges.iter().enumerate() {
        let combos = parse_range(text, &board)?;
        if combos.is_empty() {
            return Err(format!("player {i}'s range has no hands on this board"));
        }
        ranges.push(Hands::new(combos, &board));
    }
    let hands: [Hands; 3] = ranges.try_into().map_err(|_| "three ranges")?;
    let start: Reach = [0, 1, 2].map(|p| hands[p].combos.iter().map(|c| c.weight).collect());
    let game = Game {
        hands,
        pot: spot.pot as f64,
    };
    let mut dealt = vec![0.0; game.hands[0].len()];
    deals(0, &game.hands, views(&start), &mut dealt);
    if dealt.iter().all(|d| *d <= 0.0) {
        return Err("the ranges share no three hands that can be dealt together".into());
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
    let mut root = Tree::of(root, [0, 1, 2].map(|p| game.hands[p].len()), &mut first_regret);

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
            (gained, values) = gains(&game, &root, &start);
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
