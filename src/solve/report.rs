//! What a solve returns: the solution, and the strategies, EVs and reach
//! at the decisions asked for.

use super::{average, scaled, value, Game, Mode};
use crate::cards::card_name;
use crate::tree::{Action, Kind, Node};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct ComboReport {
    pub cards: String,
    pub weight: f32,
    /// How often the player's own strategy brings this combo here.
    pub reach: f32,
    /// Average strategy, in the order of the node's actions.
    pub strategy: Vec<f32>,
    /// EV of each action in chips from the start of the spot, with both
    /// players on their average strategies afterwards. None when no opponent
    /// combo reaches the node.
    pub ev: Vec<Option<f32>>,
}

#[derive(Debug, Serialize)]
pub struct NodeReport {
    pub line: Vec<String>,
    pub player: usize,
    pub actions: Vec<Action>,
    /// Share of the opponent's range weight that reaches the node.
    pub opponent_reach: f32,
    pub combos: Vec<ComboReport>,
}

/// Why a solve stopped.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    Target,
    Iterations,
    Deadline,
}

#[derive(Debug, Serialize)]
pub struct Solution {
    pub stopped: Stop,
    pub iterations: u32,
    pub exploitability_pct: f64,
    pub seconds: f64,
    pub tree_nodes: usize,
    pub nodes: Vec<NodeReport>,
    /// Each player's combos with their values at the start of the spot, the
    /// out-of-position player first. Present when the spot asks for
    /// `root_values`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_values: Option<[Vec<RootValue>; 2]>,
}

#[derive(Debug, Serialize)]
pub struct RootValue {
    pub cards: String,
    pub weight: f32,
    /// The combo's EV in chips from the start of the spot, with both players
    /// on their average strategies. A combo from `value_hands` plays its best
    /// response instead. None when the opponent's range holds no hand the
    /// combo can be dealt against.
    pub ev: Option<f32>,
}

/// Player `t`'s combos with their values at the root.
pub fn root_values(g: &Game, root: &Node, t: usize) -> Vec<RootValue> {
    root_values_as(g, root, t, Mode::Average)
}

/// `root_values` with player `t` playing by `mode`.
pub(super) fn root_values_as(g: &Game, root: &Node, t: usize, mode: Mode) -> Vec<RootValue> {
    let wo = g.weights(1 - t);
    let mut values = vec![0.0; g.combos[t].len()];
    value(g, root, mode, t, &wo, &mut values);
    let (total, pc) = g.card_sums(1 - t, &wo);
    let none = 1e-6 * total.max(f32::MIN_POSITIVE);
    g.combos[t]
        .iter()
        .enumerate()
        .map(|(h, c)| {
            let compat = g.compatible(t, h, &wo, total, &pc);
            RootValue {
                cards: format!("{}{}", card_name(c.cards[0]), card_name(c.cards[1])),
                weight: c.weight,
                ev: (compat > none).then(|| values[h] / compat),
            }
        })
        .collect()
}

pub(crate) fn pick(actions: &[Action], token: &str) -> Result<usize, String> {
    let token = token.trim().to_ascii_lowercase();
    let kind = |k: Kind| actions.iter().position(|a| a.kind == k);
    let found = match token.split_once(':') {
        Some((word, amount)) if word == "bet" || word == "raise" => {
            let x: f32 = amount.parse().map_err(|_| format!("bad amount in {token:?}"))?;
            actions
                .iter()
                .enumerate()
                .filter(|(_, a)| matches!(a.kind, Kind::Bet | Kind::Raise | Kind::AllIn))
                .min_by(|a, b| (a.1.amount - x).abs().total_cmp(&(b.1.amount - x).abs()))
                .map(|(i, _)| i)
        }
        _ => match token.as_str() {
            "check" => kind(Kind::Check),
            "call" => kind(Kind::Call),
            "fold" => kind(Kind::Fold),
            "allin" | "all-in" | "all_in" => kind(Kind::AllIn),
            _ => return Err(format!("unknown step {token:?}")),
        },
    };
    found.ok_or_else(|| format!("{token:?} isn't offered here"))
}

pub fn report(g: &Game, root: &Node, line: &[String]) -> Result<NodeReport, String> {
    let mut reach = [g.weights(0), g.weights(1)];
    let mut node = root;
    for step in line {
        match node {
            Node::Decision {
                player,
                lock,
                actions,
                children,
                sum,
                ..
            } => {
                let p = *player as usize;
                let k = pick(actions, step)?;
                let s = average(sum, actions.len(), g.combos[p].len(), g.lock(*lock));
                reach[p] = scaled(&reach[p], &s, k);
                node = &children[k];
            }
            _ => return Err(format!("line {line:?} leaves the street before {step:?}")),
        }
    }
    let Node::Decision {
        player,
        lock,
        actions,
        children,
        sum,
        ..
    } = node
    else {
        return Err(format!("line {line:?} doesn't end at a decision"));
    };
    let p = *player as usize;
    let o = 1 - p;
    let m = g.combos[p].len();
    let s = average(sum, actions.len(), m, g.lock(*lock));
    let (total, pc) = g.card_sums(o, &reach[o]);
    // f32 card removal leaves residue when hero blocks every combo that gets
    // here, so "nobody reaches" is judged against the reach that does
    let none = 1e-6 * total.max(f32::MIN_POSITIVE);
    let mut values = vec![vec![0.0f32; m]; actions.len()];
    for (k, child) in children.iter().enumerate() {
        value(g, child, Mode::Average, p, &reach[o], &mut values[k]);
    }
    let combos = (0..m)
        .map(|h| {
            let c = g.combos[p][h];
            let compat = g.compatible(p, h, &reach[o], total, &pc);
            ComboReport {
                cards: format!("{}{}", card_name(c.cards[0]), card_name(c.cards[1])),
                weight: c.weight,
                reach: reach[p][h],
                strategy: (0..actions.len()).map(|k| s[k * m + h]).collect(),
                ev: (0..actions.len())
                    .map(|k| (compat > none).then(|| values[k][h] / compat))
                    .collect(),
            }
        })
        .collect();
    let all: f32 = g.weights(o).iter().sum();
    Ok(NodeReport {
        line: line.to_vec(),
        player: p,
        actions: actions.clone(),
        opponent_reach: reach[o].iter().sum::<f32>() / all,
        combos,
    })
}
