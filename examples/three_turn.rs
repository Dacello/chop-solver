//! Spike for Dacello/chop_poker#478: a throwaway three-player turn solve, to
//! measure time, memory and accuracy. Not part of the crate's API.
//!
//! `cargo run --release --example three_turn -- SPOTS.json INDEX [options]`
//!
//! Options: `--turn 66` and `--river 66` (bet sizes in percent of the pot,
//! comma separated), `--target 0.1`, `--iters 2000`, `--seconds 600`,
//! `--rivers 13|26` (solve a sample of the river cards), `--count` (only
//! count the tree), `--dump FILE` (turn strategies), `--frozen FILE` (hold
//! the turn strategies from a dump and solve only the rivers), `--check 10`,
//! `--threads 2`.

use chop_solver::cards::{card_name, parse_board, Card};
use chop_solver::range::parse_range;
use chop_solver::three::values::{deals, end_values, Hands};
use chop_solver::three::{layers, Layer};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::time::Instant;

const SAME: f32 = 1e-3;
const RAISE_X: f32 = 3.0;
const RAISE_CAP: u32 = 3;
const ALLIN_THRESHOLD: f32 = 0.95;

#[derive(Deserialize)]
struct SpotFile {
    board: Vec<String>,
    ranges: [Vec<String>; 3],
    pot: f32,
    stacks: [f32; 3],
}

struct Cfg {
    pot: f32,
    stacks: [f32; 3],
    /// Bet sizes on the turn and on the river.
    bets: [Vec<f32>; 2],
}

#[derive(Clone)]
struct State {
    /// Chips each player has put in since the start of the turn.
    put: [f32; 3],
    folded: [bool; 3],
    player: usize,
    raises: u32,
    last_raise: f32,
    pending: usize,
    answered: [Option<f32>; 3],
    street: usize,
    /// What the players still in had put in when the street began.
    base: f32,
}

enum Shape {
    Decision {
        player: usize,
        street: usize,
        labels: Vec<String>,
        children: Vec<Shape>,
    },
    /// The river card is dealt; the same subtree follows every card.
    Chance(Box<Shape>),
    End {
        folded: [bool; 3],
        put: [f32; 3],
        pots: Vec<Layer>,
    },
}

impl Cfg {
    fn limit(&self, s: &State, p: usize) -> f32 {
        let others = (0..3)
            .filter(|&o| o != p && !s.folded[o])
            .map(|o| self.stacks[o])
            .fold(0.0, f32::max);
        self.stacks[p].min(others)
    }

    fn can_act(&self, s: &State, p: usize) -> bool {
        !s.folded[p] && self.limit(s, p) - s.put[p] > SAME
    }

    fn pot(&self, s: &State) -> f32 {
        self.pot + s.put.iter().sum::<f32>()
    }

    /// Each action's label and what the player has put in once it's taken.
    fn actions(&self, s: &State) -> Vec<(String, f32)> {
        let p = s.player;
        let top = s.put.iter().copied().fold(0.0, f32::max);
        let facing = top - s.put[p];
        let behind = self.limit(s, p) - s.put[p];
        let threshold = ALLIN_THRESHOLD * behind;
        let mut out: Vec<(String, f32)> = Vec::new();
        let push = |out: &mut Vec<(String, f32)>, kind: &str, add: f32| {
            let all_in = add >= behind - SAME || add >= threshold;
            let add = if all_in { behind } else { add };
            let amount = s.put[p] + add;
            let label = if all_in {
                "allin".to_string()
            } else {
                format!("{kind}:{:.2}", amount - s.base)
            };
            if add > SAME && !out.iter().skip(1).any(|(_, a)| (a - amount).abs() < SAME) {
                out.push((label, amount));
            }
        };
        if facing <= SAME {
            out.push(("check".into(), s.put[p]));
            let pot = self.pot(s);
            for pct in &self.bets[s.street] {
                push(&mut out, "bet", pct / 100.0 * pot);
            }
            return out;
        }
        out.push(("fold".into(), s.put[p]));
        out.push(("call".into(), s.put[p] + facing.min(behind)));
        let reopened = s.answered[p].is_none_or(|at| top - at >= s.last_raise - SAME);
        if behind > facing + SAME && s.raises < RAISE_CAP && reopened {
            let to = s.base + RAISE_X * (top - s.base);
            let add = to - s.put[p];
            let all_in = add >= behind - SAME || add >= threshold;
            if to - top >= s.last_raise - SAME || all_in {
                let before = out.len();
                push(&mut out, "raise", add);
                // the call is never the same amount as a raise
                debug_assert!(out.len() >= before);
            }
        }
        out
    }

    fn end(&self, s: &State) -> Shape {
        Shape::End {
            folded: s.folded,
            put: s.put,
            pots: layers(self.pot, s.put, s.folded),
        }
    }

    fn node(&self, mut s: State) -> Shape {
        let live = s.folded.iter().filter(|f| !**f).count();
        let next = (1..=3).map(|k| (s.player + k) % 3).find(|&i| self.can_act(&s, i));
        let (Some(next), true) = (next, live > 1 && s.pending > 0) else {
            return self.street_over(&s);
        };
        s.player = next;
        let actions = self.actions(&s);
        let children = actions.iter().map(|a| self.child(&s, a.1)).collect();
        Shape::Decision {
            player: next,
            street: s.street,
            labels: actions.into_iter().map(|a| a.0).collect(),
            children,
        }
    }

    fn street_over(&self, s: &State) -> Shape {
        let live = s.folded.iter().filter(|f| !**f).count();
        if live <= 1 || s.street == 1 {
            return self.end(s);
        }
        let mut river = s.clone();
        river.street = 1;
        river.base = s.put.iter().copied().fold(0.0, f32::max);
        river.raises = 0;
        river.last_raise = 0.0;
        river.answered = [None; 3];
        river.player = 2;
        river.pending = (0..3).filter(|&i| self.can_act(&river, i)).count();
        let sub = if river.pending >= 2 {
            self.node(river)
        } else {
            self.end(s)
        };
        Shape::Chance(Box::new(sub))
    }

    fn child(&self, s: &State, amount: f32) -> Shape {
        let p = s.player;
        let mut next = s.clone();
        let top = s.put.iter().copied().fold(0.0, f32::max);
        let facing = top - s.put[p];
        let fold = facing > SAME && (amount - s.put[p]).abs() <= SAME;
        next.put[p] = amount;
        next.answered[p] = Some(amount.max(top));
        if fold {
            next.folded[p] = true;
            next.pending -= 1;
        } else if amount > top + SAME {
            if top > s.base + SAME {
                next.raises += 1;
            }
            if amount - top >= s.last_raise - SAME {
                next.last_raise = amount - top;
            }
            next.pending = (0..3).filter(|&i| i != p && self.can_act(&next, i)).count();
        } else {
            next.pending -= 1;
        }
        self.node(next)
    }

    fn build(&self) -> Shape {
        let mut start = State {
            put: [0.0; 3],
            folded: [false; 3],
            player: 2,
            raises: 0,
            last_raise: 0.0,
            pending: 0,
            answered: [None; 3],
            street: 0,
            base: 0.0,
        };
        start.pending = (0..3).filter(|&i| self.can_act(&start, i)).count();
        self.node(start)
    }
}

#[derive(Default, Debug, Serialize, Clone)]
struct Count {
    turn_decisions: usize,
    /// Lines that reach the river with at least two players in.
    river_lines: usize,
    /// Of those, lines where the river has no betting left.
    runouts: usize,
    river_decisions_per_card: usize,
    ends_per_card: usize,
    turn_cells: usize,
    river_cells_per_card: usize,
}

fn count(shape: &Shape, sizes: [usize; 3], river: bool, c: &mut Count) {
    match shape {
        Shape::Decision {
            player,
            labels,
            children,
            ..
        } => {
            let cells = labels.len() * sizes[*player];
            if river {
                c.river_decisions_per_card += 1;
                c.river_cells_per_card += cells;
            } else {
                c.turn_decisions += 1;
                c.turn_cells += cells;
            }
            children.iter().for_each(|ch| count(ch, sizes, river, c));
        }
        Shape::Chance(sub) => {
            c.river_lines += 1;
            if matches!(**sub, Shape::End { .. }) {
                c.runouts += 1;
            }
            count(sub, sizes, true, c);
        }
        Shape::End { .. } => {
            if river {
                c.ends_per_card += 1;
            }
        }
    }
}

enum Tree {
    Decision {
        player: usize,
        street: usize,
        labels: Vec<String>,
        children: Vec<Tree>,
        regret: Vec<f32>,
        sum: Vec<f32>,
    },
    /// One child per river card in the game, in the game's order.
    Chance(Vec<Tree>),
    End {
        folded: [bool; 3],
        put: [f32; 3],
        pots: Vec<Layer>,
    },
}

impl Tree {
    fn of(shape: &Shape, sizes: [usize; 3], rivers: usize) -> Tree {
        match shape {
            Shape::Decision {
                player,
                street,
                labels,
                children,
            } => {
                let cells = labels.len() * sizes[*player];
                Tree::Decision {
                    player: *player,
                    street: *street,
                    labels: labels.clone(),
                    children: children.iter().map(|c| Tree::of(c, sizes, rivers)).collect(),
                    regret: vec![0.0; cells],
                    sum: vec![0.0; cells],
                }
            }
            Shape::Chance(sub) => Tree::Chance((0..rivers).map(|_| Tree::of(sub, sizes, rivers)).collect()),
            Shape::End { folded, put, pots } => Tree::End {
                folded: *folded,
                put: *put,
                pots: pots.clone(),
            },
        }
    }
}

struct River {
    hands: [Hands; 3],
    /// Hands that hold the river card.
    blocked: [Vec<bool>; 3],
    /// The card's share of the deals.
    weight: f32,
}

struct Game {
    turn: [Hands; 3],
    rivers: Vec<River>,
    pot: f64,
    /// Hold the turn strategies and train only the rivers.
    frozen: bool,
}

impl Game {
    fn hands(&self, river: Option<usize>) -> &[Hands; 3] {
        match river {
            Some(r) => &self.rivers[r].hands,
            None => &self.turn,
        }
    }
}

#[derive(Clone, Copy)]
struct Keep {
    positive: f32,
    negative: f32,
    sum: f32,
}

impl Keep {
    /// DCFR with alpha 1.5, beta 0 and gamma 2.
    fn at(iteration: u32) -> Keep {
        let t = iteration as f64;
        let ta = t.powf(1.5);
        Keep {
            positive: (ta / (ta + 1.0)) as f32,
            negative: 0.5,
            sum: (t / (t + 1.0)).powi(2) as f32,
        }
    }
}

type Reach = [Vec<f32>; 3];

fn views(reach: &Reach) -> [&[f32]; 3] {
    [&reach[0], &reach[1], &reach[2]]
}

fn others(t: usize) -> [usize; 2] {
    [(t + 1) % 3, (t + 2) % 3]
}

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

/// `reach` with the hands that hold the river card removed.
fn dealt(g: &Game, r: usize, reach: &Reach) -> Reach {
    let mut next = reach.clone();
    for p in 0..3 {
        for (x, b) in next[p].iter_mut().zip(&g.rivers[r].blocked[p]) {
            if *b {
                *x = 0.0;
            }
        }
    }
    next
}

fn held(g: &Game, street: usize) -> bool {
    g.frozen && street == 0
}

fn keep_averaging(g: &Game, node: &mut Tree, t: usize, own: &[f32], keep: Keep, river: Option<usize>) {
    if nobody(own) {
        return;
    }
    match node {
        Tree::End { .. } => {}
        Tree::Chance(children) => {
            children.par_iter_mut().enumerate().for_each(|(r, child)| {
                let mut next = own.to_vec();
                for (x, b) in next.iter_mut().zip(&g.rivers[r].blocked[t]) {
                    if *b {
                        *x = 0.0;
                    }
                }
                keep_averaging(g, child, t, &next, keep, Some(r));
            });
        }
        Tree::Decision {
            player,
            street,
            labels,
            children,
            regret,
            sum,
        } => {
            if *player != t {
                for child in children {
                    keep_averaging(g, child, t, own, keep, river);
                }
                return;
            }
            let n = g.turn[t].len();
            let hold = held(g, *street);
            let strategy = if hold {
                averaged(sum, labels.len(), n)
            } else {
                matched(regret, labels.len(), n)
            };
            for (k, child) in children.iter_mut().enumerate() {
                let mut next = own.to_vec();
                for h in 0..n {
                    if !hold {
                        let s = &mut sum[k * n + h];
                        *s = *s * keep.sum + own[h] * strategy[k * n + h];
                    }
                    next[h] *= strategy[k * n + h];
                }
                keep_averaging(g, child, t, &next, keep, river);
            }
        }
    }
}

fn train(g: &Game, node: &mut Tree, t: usize, reach: &Reach, keep: Keep, river: Option<usize>) -> Vec<f32> {
    let n = g.turn[t].len();
    let [a, b] = others(t);
    if nobody(&reach[a]) || nobody(&reach[b]) {
        keep_averaging(g, node, t, &reach[t], keep, river);
        return vec![0.0; n];
    }
    match node {
        Tree::End { folded, put, pots } => {
            let mut out = vec![0.0; n];
            end_values(t, g.hands(river), views(reach), *folded, *put, pots, &mut out);
            out
        }
        Tree::Chance(children) => {
            let values: Vec<Vec<f32>> = children
                .par_iter_mut()
                .enumerate()
                .map(|(r, child)| {
                    let mut v = train(g, child, t, &dealt(g, r, reach), keep, Some(r));
                    let river = &g.rivers[r];
                    for (x, b) in v.iter_mut().zip(&river.blocked[t]) {
                        *x = if *b { 0.0 } else { *x * river.weight };
                    }
                    v
                })
                .collect();
            let mut out = vec![0.0; n];
            for value in &values {
                out.iter_mut().zip(value).for_each(|(o, v)| *o += v);
            }
            out
        }
        Tree::Decision {
            player,
            street,
            labels,
            children,
            regret,
            sum,
        } => {
            let p = *player;
            let hold = held(g, *street);
            let strategy = if hold {
                averaged(sum, labels.len(), g.turn[p].len())
            } else {
                matched(regret, labels.len(), g.turn[p].len())
            };
            let values: Vec<Vec<f32>> = children
                .par_iter_mut()
                .enumerate()
                .map(|(k, child)| train(g, child, t, &after(reach, p, &strategy, k), keep, river))
                .collect();
            let mut out = vec![0.0; n];
            if p != t {
                for value in &values {
                    out.iter_mut().zip(value).for_each(|(o, v)| *o += v);
                }
                return out;
            }
            for (k, value) in values.iter().enumerate() {
                for h in 0..n {
                    out[h] += strategy[k * n + h] * value[h];
                }
            }
            if hold {
                return out;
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
fn value(g: &Game, node: &Tree, t: usize, reach: &Reach, best: bool, river: Option<usize>) -> Vec<f32> {
    let n = g.turn[t].len();
    let [a, b] = others(t);
    if nobody(&reach[a]) || nobody(&reach[b]) {
        return vec![0.0; n];
    }
    match node {
        Tree::End { folded, put, pots } => {
            let mut out = vec![0.0; n];
            end_values(t, g.hands(river), views(reach), *folded, *put, pots, &mut out);
            out
        }
        Tree::Chance(children) => {
            let values: Vec<Vec<f32>> = children
                .par_iter()
                .enumerate()
                .map(|(r, child)| {
                    let mut v = value(g, child, t, &dealt(g, r, reach), best, Some(r));
                    let river = &g.rivers[r];
                    for (x, b) in v.iter_mut().zip(&river.blocked[t]) {
                        *x = if *b { 0.0 } else { *x * river.weight };
                    }
                    v
                })
                .collect();
            let mut out = vec![0.0; n];
            for value in &values {
                out.iter_mut().zip(value).for_each(|(o, v)| *o += v);
            }
            out
        }
        Tree::Decision {
            player,
            labels,
            children,
            sum,
            ..
        } => {
            let p = *player;
            let strategy = averaged(sum, labels.len(), g.turn[p].len());
            let values: Vec<Vec<f32>> = children
                .par_iter()
                .enumerate()
                .map(|(k, child)| {
                    if p == t {
                        value(g, child, t, reach, best, river)
                    } else {
                        value(g, child, t, &after(reach, p, &strategy, k), best, river)
                    }
                })
                .collect();
            let mut out = vec![if best && p == t { f32::NEG_INFINITY } else { 0.0 }; n];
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

fn gains(g: &Game, root: &Tree, start: &Reach) -> ([f64; 3], [f64; 3]) {
    let mut seen = vec![0.0; g.turn[0].len()];
    deals(0, &g.turn, views(start), &mut seen);
    let all: f64 = seen.iter().zip(&start[0]).map(|(d, w)| (d * w) as f64).sum();
    let mean = |t: usize, best: bool| -> f64 {
        let v = value(g, root, t, start, best, None);
        v.iter().zip(&start[t]).map(|(v, w)| (v * w) as f64).sum::<f64>() / all
    };
    let values = [0, 1, 2].map(|t| mean(t, false));
    let gains = [0, 1, 2].map(|t| (mean(t, true) - values[t]) / g.pot * 100.0);
    (gains, values)
}

#[derive(Serialize, Deserialize)]
struct DumpNode {
    line: Vec<String>,
    player: usize,
    actions: Vec<String>,
    /// The product of the other two players' shares of their ranges here.
    opponent_reach: f32,
    /// Per hand: cards, reach, then each action's frequency.
    hands: Vec<(String, f32, Vec<f32>)>,
    /// Per hand, each action's EV in chips, when the hand can be dealt here.
    evs: Vec<Option<Vec<f32>>>,
}

fn dump(
    g: &Game,
    node: &Tree,
    start: &Reach,
    reach: &Reach,
    line: &mut Vec<String>,
    out: &mut Vec<DumpNode>,
) {
    let Tree::Decision {
        player,
        street: 0,
        labels,
        children,
        sum,
        ..
    } = node
    else {
        return;
    };
    let p = *player;
    let n = g.turn[p].len();
    let strategy = averaged(sum, labels.len(), n);
    let share = |o: usize| reach[o].iter().sum::<f32>() / start[o].iter().sum::<f32>();
    let [a, b] = others(p);
    let values: Vec<Vec<f32>> = children
        .iter()
        .map(|c| value(g, c, p, reach, false, None))
        .collect();
    let mut seen = vec![0.0; n];
    deals(p, &g.turn, views(reach), &mut seen);
    let most = seen.iter().copied().fold(f32::MIN_POSITIVE, f32::max);
    out.push(DumpNode {
        line: line.clone(),
        player: p,
        actions: labels.clone(),
        opponent_reach: share(a) * share(b),
        hands: (0..n)
            .map(|h| {
                let c = g.turn[p].combos[h];
                (
                    format!("{}{}", card_name(c.cards[0]), card_name(c.cards[1])),
                    reach[p][h],
                    (0..labels.len()).map(|k| strategy[k * n + h]).collect(),
                )
            })
            .collect(),
        evs: (0..n)
            .map(|h| {
                (seen[h] > 1e-6 * most).then(|| {
                    let ev = |v: &Vec<f32>| {
                        if (v[h] / seen[h]).is_finite() {
                            v[h] / seen[h]
                        } else {
                            0.0
                        }
                    };
                    values.iter().map(ev).collect()
                })
            })
            .collect(),
    });
    for (k, child) in children.iter().enumerate() {
        line.push(labels[k].clone());
        dump(g, child, start, &after(reach, p, &strategy, k), line, out);
        line.pop();
    }
}

/// Sets the turn strategies from a dump of the same tree, in the same order.
fn load(node: &mut Tree, from: &mut std::vec::IntoIter<DumpNode>) {
    let Tree::Decision {
        street: 0,
        labels,
        children,
        sum,
        ..
    } = node
    else {
        return;
    };
    let d = from
        .next()
        .expect("the dump has fewer turn decisions than the tree");
    assert_eq!(&d.actions, labels, "the dump is of another tree");
    let n = d.hands.len();
    for (h, hand) in d.hands.iter().enumerate() {
        for (k, f) in hand.2.iter().enumerate() {
            sum[k * n + h] = *f;
        }
    }
    for child in children {
        load(child, from);
    }
}

/// The river cards to solve: all of them, or one or two suits of each rank.
fn river_cards(board: &[Card], sample: Option<usize>) -> Vec<Card> {
    let free = |c: Card| !board.contains(&c);
    let Some(k) = sample else {
        return (0..52).filter(|c| free(*c)).collect();
    };
    let per_rank = if k <= 13 { 1 } else { 2 };
    let mut out = Vec::new();
    for rank in 0..13u8 {
        let mut taken = 0;
        for step in [0u8, 2, 1, 3] {
            let card = rank * 4 + (rank + step) % 4;
            if free(card) && taken < per_rank {
                out.push(card);
                taken += 1;
            }
        }
    }
    out
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn sizes(text: &str) -> Vec<f32> {
    text.split(',')
        .map(|s| s.trim().parse().expect("a bet size"))
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let spots: Vec<SpotFile> = serde_json::from_str(&std::fs::read_to_string(&args[1]).unwrap()).unwrap();
    let index: usize = args[2].parse().unwrap();
    let spot = &spots[index];
    let cfg = Cfg {
        pot: spot.pot,
        stacks: spot.stacks,
        bets: [
            sizes(&arg(&args, "--turn").unwrap_or("66".into())),
            sizes(&arg(&args, "--river").unwrap_or("66".into())),
        ],
    };
    let target: f64 = arg(&args, "--target").map_or(0.1, |s| s.parse().unwrap());
    let max_iters: u32 = arg(&args, "--iters").map_or(2000, |s| s.parse().unwrap());
    let max_seconds: f64 = arg(&args, "--seconds").map_or(f64::INFINITY, |s| s.parse().unwrap());
    let check: u32 = arg(&args, "--check").map_or(10, |s| s.parse().unwrap());
    let threads: usize = arg(&args, "--threads").map_or(2, |s| s.parse().unwrap());
    let sample: Option<usize> = arg(&args, "--rivers").map(|s| s.parse().unwrap());

    let board = parse_board(&spot.board.join(" ")).unwrap();
    assert_eq!(board.len(), 4, "a turn board");
    let combos = [0, 1, 2].map(|p| parse_range(&spot.ranges[p].join(","), &board).unwrap());
    let n = [0, 1, 2].map(|p| combos[p].len());
    let shape = cfg.build();
    let mut c = Count::default();
    count(&shape, n, false, &mut c);
    let cards = river_cards(&board, sample);
    let rivers_with_betting = c.river_lines - c.runouts;
    let cells = c.turn_cells + c.river_cells_per_card * cards.len();
    println!(
        "spot {index} hands {n:?} rivers {} {c:?} betting_lines {rivers_with_betting} decisions {} cells {cells} mb {:.0}",
        cards.len(),
        c.turn_decisions + c.river_decisions_per_card * cards.len(),
        cells as f64 * 8.0 / 1e6
    );
    if args.iter().any(|a| a == "--count") {
        return;
    }

    // a deal of three hands leaves 42 of the 48 cards for the river
    let weight = 48.0 / cards.len() as f32 / 42.0;
    let rivers: Vec<River> = cards
        .iter()
        .map(|&card| {
            let mut full = board.clone();
            full.push(card);
            River {
                hands: [0, 1, 2].map(|p| Hands::new(combos[p].clone(), &full)),
                blocked: [0, 1, 2].map(|p| combos[p].iter().map(|c| c.holds(card)).collect()),
                weight,
            }
        })
        .collect();
    let frozen = arg(&args, "--frozen");
    let game = Game {
        turn: [0, 1, 2].map(|p| Hands::new(combos[p].clone(), &board)),
        rivers,
        pot: spot.pot as f64,
        frozen: frozen.is_some(),
    };
    let start: Reach = [0, 1, 2].map(|p| combos[p].iter().map(|c| c.weight).collect());
    let mut root = Tree::of(&shape, n, game.rivers.len());
    if let Some(path) = &frozen {
        let nodes: Vec<DumpNode> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        load(&mut root, &mut nodes.into_iter());
    }

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    pool.install(|| {
        let started = Instant::now();
        let (mut gained, mut values) = ([f64::INFINITY; 3], [0.0; 3]);
        let mut iterations = 0;
        let mut stopped = "iterations";
        let mut training = 0.0;
        for it in 1..=max_iters {
            let before = Instant::now();
            for t in 0..3 {
                train(&game, &mut root, t, &start, Keep::at(it), None);
            }
            training += before.elapsed().as_secs_f64();
            iterations = it;
            let late = started.elapsed().as_secs_f64() >= max_seconds;
            if it % check == 0 || it == max_iters || late {
                (gained, values) = gains(&game, &root, &start);
                let mean = gained.iter().sum::<f64>() / 3.0;
                println!(
                    "it {it} seconds {:.1} mean {mean:.4} gains {:.4} {:.4} {:.4}",
                    started.elapsed().as_secs_f64(),
                    gained[0],
                    gained[1],
                    gained[2]
                );
                if mean <= target {
                    stopped = "target";
                    break;
                }
                if late {
                    stopped = "deadline";
                    break;
                }
            }
        }
        println!(
            "done spot {index} stopped {stopped} iterations {iterations} seconds {:.1} per_iteration {:.3} mean {:.4} gains {gained:.4?} values {values:.3?} sum {:.3} pot {}",
            started.elapsed().as_secs_f64(),
            training / iterations as f64,
            gained.iter().sum::<f64>() / 3.0,
            values.iter().sum::<f64>(),
            spot.pot
        );
        if let Some(path) = arg(&args, "--dump") {
            let mut out = Vec::new();
            dump(&game, &root, &start, &start, &mut Vec::new(), &mut out);
            std::fs::write(path, serde_json::to_string(&out).unwrap()).unwrap();
        }
    });
}
