//! Three-player turn and river spots: the input, the betting tree and who
//! is paid what where it ends.
//!
//! Players are numbered in the order they act. Values are chips from the
//! start of the spot, as in [`crate::solve`]. All three players can win the
//! starting pot, so a player who was all in for less on an earlier street
//! can't be described.

pub mod solve;
pub mod values;

use crate::cards::parse_board;
use crate::spot::{
    default_raise_cap, default_threads, default_threshold, Menu, MAX_CHIPS, MAX_ITERATIONS, MAX_LINES,
    MAX_RAISE_CAP,
};
use crate::tree::{Action, Kind};
use serde::Deserialize;

/// Nodes a three-player tree may have, counting what follows the river card
/// once.
const MAX_NODES: usize = 200_000;

const SAME: f32 = 1e-3;

/// A three-player spot at the start of the turn or the river. Amounts are in
/// chips (any unit, usually big blinds).
#[derive(Debug, Clone, Deserialize)]
pub struct ThreeSpot {
    /// Four cards for a turn spot, five for a river spot.
    pub board: String,
    /// Each player's weighted range, first to act first.
    pub ranges: [String; 3],
    /// The pot at the start of the street. All three players can win it.
    pub pot: f32,
    /// Chips each player has behind at the start of the street.
    pub stacks: [f32; 3],
    /// Sizes on the turn. Required for a turn spot and not read for a river
    /// spot.
    #[serde(default)]
    pub turn: Option<Menu>,
    pub river: Menu,
    /// A bet or raise that would put in at least this share of the chips the
    /// player has behind becomes an all-in.
    #[serde(default = "default_threshold")]
    pub allin_threshold: f32,
    /// Raises allowed per street, not counting the first bet.
    #[serde(default = "default_raise_cap")]
    pub raise_cap: u32,
    /// Stop once the players' mean best-response gain is at or under this
    /// percent of the pot.
    pub target_exploitability: f32,
    pub max_iterations: u32,
    #[serde(default = "default_threads")]
    pub threads: usize,
    /// Stop after this many seconds even if the target isn't reached.
    #[serde(default)]
    pub max_seconds: Option<f64>,
    /// Refuse a spot whose regrets, strategy sums and nodes would need more
    /// memory. A turn spot without it may take 1024 MB.
    #[serde(default)]
    pub max_memory_mb: Option<usize>,
    /// Decision nodes to report, each a line of actions from the root. In a
    /// turn spot they are turn decisions.
    #[serde(default)]
    pub lines: Vec<Vec<String>>,
    /// Starts the solve from random regrets drawn with this seed, to check
    /// that different starting points reach the same strategy.
    #[serde(default)]
    pub start_seed: Option<u64>,
    /// Locks, which three-player spots refuse.
    #[serde(default)]
    pub locks: Vec<serde_json::Value>,
}

impl ThreeSpot {
    /// Rejects input that is malformed or would build an unreasonable tree.
    pub fn validate(&self) -> Result<(), String> {
        if !self.locks.is_empty() {
            return Err("three-player spots don't take locks".into());
        }
        if !(self.pot.is_finite() && self.pot > 0.0 && self.pot <= MAX_CHIPS) {
            return Err(format!("pot must be positive and at most {MAX_CHIPS}"));
        }
        if self
            .stacks
            .iter()
            .any(|s| !(s.is_finite() && *s >= 0.0 && *s <= MAX_CHIPS))
        {
            return Err(format!("stacks must be between 0 and {MAX_CHIPS}"));
        }
        for (street, menu) in [("turn", self.turn.as_ref()), ("river", Some(&self.river))] {
            let Some(menu) = menu else { continue };
            menu.validate(street)?;
            if menu.donk.is_some() || menu.bet_geometric {
                return Err(format!(
                    "a three-player {street} menu takes no donk or geometric sizes"
                ));
            }
        }
        if !(self.allin_threshold > 0.0 && self.allin_threshold <= 1.0) {
            return Err("allin_threshold must be in (0, 1]".into());
        }
        if self.raise_cap > MAX_RAISE_CAP {
            return Err(format!("raise_cap must be at most {MAX_RAISE_CAP}"));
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
        if self.max_memory_mb == Some(0) {
            return Err("max_memory_mb must be at least 1".into());
        }
        if self.lines.len() > MAX_LINES {
            return Err(format!("at most {MAX_LINES} lines"));
        }
        Ok(())
    }

    /// Whether the spot starts on the turn, from the cards on its board.
    fn on_turn(&self) -> Result<bool, String> {
        match parse_board(&self.board)?.len() {
            4 if self.turn.is_none() => Err("a turn spot needs a turn menu".into()),
            4 => Ok(true),
            5 => Ok(false),
            _ => Err("a three-player spot needs a four-card (turn) or five-card (river) board".into()),
        }
    }
}

/// One pot: the main pot or a side pot.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub amount: f32,
    /// Who can win it.
    pub eligible: [bool; 3],
}

/// Splits the starting pot and what each player put in since into the main
/// pot and side pots. A folded player's chips stay in.
pub fn layers(pot: f32, put: [f32; 3], folded: [bool; 3]) -> Vec<Layer> {
    let mut levels: Vec<f32> = (0..3).filter(|&i| !folded[i]).map(|i| put[i]).collect();
    levels.sort_by(f32::total_cmp);
    levels.dedup_by(|a, b| (*a - *b).abs() <= SAME);
    let mut out: Vec<Layer> = Vec::new();
    let mut below = 0.0;
    for (k, &level) in levels.iter().enumerate() {
        let top = if k + 1 == levels.len() {
            f32::INFINITY
        } else {
            level
        };
        let amount: f32 = put.iter().map(|p| p.min(top) - p.min(below)).sum();
        out.push(Layer {
            amount: amount + if k == 0 { pot } else { 0.0 },
            eligible: [0, 1, 2].map(|i| !folded[i] && put[i] >= level - SAME),
        });
        below = level;
    }
    out
}

/// What each player wins or loses on one deal, in chips from the start of
/// the spot. `strength` is a player's hand strength, or `None` if they
/// folded; ties split a pot evenly.
pub fn payoffs(pots: &[Layer], put: [f32; 3], strength: [Option<u32>; 3]) -> [f32; 3] {
    let mut out = put.map(|p| -p);
    for pot in pots {
        let in_it = |i: &usize| pot.eligible[*i] && strength[*i].is_some();
        let best = (0..3).filter(in_it).filter_map(|i| strength[i]).max();
        let winners: Vec<usize> = (0..3).filter(in_it).filter(|&i| strength[i] == best).collect();
        for &i in &winners {
            out[i] += pot.amount / winners.len() as f32;
        }
    }
    out
}

#[derive(Debug)]
pub enum Node {
    Decision {
        player: usize,
        actions: Vec<Action>,
        children: Vec<Node>,
    },
    /// The river card is dealt, and what follows is the same for every card.
    River(Box<Node>),
    /// The betting is over: one player is left, or the hands are shown.
    End {
        folded: [bool; 3],
        /// Chips each player put in from the start of the spot.
        put: [f32; 3],
        pots: Vec<Layer>,
    },
}

#[derive(Clone)]
struct State {
    /// Whether the river card is still to come.
    turn: bool,
    /// Chips each player put in on earlier streets.
    before: [f32; 3],
    /// Chips each player put in on this street.
    put: [f32; 3],
    folded: [bool; 3],
    player: usize,
    raises: u32,
    /// The size of the last full bet or raise, which a raise must match.
    last_raise: f32,
    /// Players still to act before the betting closes.
    pending: usize,
    /// The bet each player last answered, or `None` before they have acted.
    answered: [Option<f32>; 3],
}

struct Builder<'a> {
    spot: &'a ThreeSpot,
    nodes: usize,
}

impl Builder<'_> {
    /// The most player `p` can put in on this street: what is left of their
    /// stack, or of the biggest stack among the others still in if that is
    /// less.
    fn limit(&self, s: &State, p: usize) -> f32 {
        let others = (0..3)
            .filter(|&o| o != p && !s.folded[o])
            .map(|o| self.spot.stacks[o])
            .fold(0.0, f32::max);
        self.spot.stacks[p].min(others) - s.before[p]
    }

    fn can_act(&self, s: &State, p: usize) -> bool {
        !s.folded[p] && self.limit(s, p) - s.put[p] > SAME
    }

    fn pot(&self, s: &State) -> f32 {
        self.spot.pot + s.before.iter().sum::<f32>() + s.put.iter().sum::<f32>()
    }

    fn menu(&self, s: &State) -> &Menu {
        match &self.spot.turn {
            Some(turn) if s.turn => turn,
            _ => &self.spot.river,
        }
    }

    fn actions(&self, s: &State) -> Vec<Action> {
        let p = s.player;
        let menu = self.menu(s);
        let top = s.put.iter().copied().fold(0.0, f32::max);
        let facing = top - s.put[p];
        let behind = self.limit(s, p) - s.put[p];
        let threshold = self.spot.allin_threshold * behind;
        let mut out: Vec<Action> = Vec::new();
        let push = |out: &mut Vec<Action>, kind: Kind, add: f32| {
            let (kind, add) = if add >= behind - SAME || add >= threshold {
                (Kind::AllIn, behind)
            } else {
                (kind, add)
            };
            let amount = s.put[p] + add;
            let taken = |a: &Action| {
                a.kind != Kind::Check && a.kind != Kind::Fold && (a.amount - amount).abs() < SAME
            };
            if add > SAME && !out.iter().any(taken) {
                out.push(Action { kind, amount });
            }
        };
        if facing <= SAME {
            out.push(Action {
                kind: Kind::Check,
                amount: s.put[p],
            });
            let pot = self.pot(s);
            for pct in &menu.bet {
                push(&mut out, Kind::Bet, pct / 100.0 * pot);
            }
            for chips in &menu.bet_chips {
                push(&mut out, Kind::Bet, *chips);
            }
            if menu.allin {
                push(&mut out, Kind::AllIn, behind);
            }
            return out;
        }
        out.push(Action {
            kind: Kind::Fold,
            amount: s.put[p],
        });
        out.push(Action {
            kind: Kind::Call,
            amount: s.put[p] + facing.min(behind),
        });
        // an all-in for less than a full raise doesn't reopen the betting to
        // a player who has already answered the bet before it
        let reopened = s.answered[p].is_none_or(|at| top - at >= s.last_raise - SAME);
        if behind > facing + SAME && s.raises < self.spot.raise_cap && reopened {
            let after_call = self.pot(s) + facing;
            let percents = menu.raise.iter().map(|pct| top + pct / 100.0 * after_call);
            let multiples = menu.raise_x.iter().map(|x| x * top);
            let chips = menu.raise_chips.iter().copied();
            for to in percents.chain(multiples).chain(chips) {
                let add = to - s.put[p];
                let all_in = add >= behind - SAME || add >= threshold;
                // a raise must add at least the bet or raise it answers
                if to - top >= s.last_raise - SAME || all_in {
                    push(&mut out, Kind::Raise, add);
                }
            }
            if menu.allin {
                push(&mut out, Kind::AllIn, behind);
            }
        }
        out
    }

    fn end(&mut self, s: &State) -> Node {
        self.nodes += 1;
        let put = [0, 1, 2].map(|i| s.before[i] + s.put[i]);
        Node::End {
            folded: s.folded,
            put,
            pots: layers(self.spot.pot, put, s.folded),
        }
    }

    /// What follows the turn's betting when two or more players are still
    /// in: the river card, then the river's betting if anyone has chips.
    fn river(&mut self, s: &State) -> Node {
        self.nodes += 1;
        let before = [0, 1, 2].map(|i| s.before[i] + s.put[i]);
        let river = self.street(false, before, s.folded);
        Node::River(Box::new(self.node(river)))
    }

    /// The start of a street, before anyone has acted on it.
    fn street(&self, turn: bool, before: [f32; 3], folded: [bool; 3]) -> State {
        let mut s = State {
            turn,
            before,
            put: [0.0; 3],
            folded,
            // the search for who acts next starts after this player
            player: 2,
            raises: 0,
            last_raise: 0.0,
            pending: 0,
            answered: [None; 3],
        };
        s.pending = (0..3).filter(|&i| self.can_act(&s, i)).count();
        s
    }

    /// The node the betting has reached: the next player's decision, or the
    /// river card or the end once nobody is left to act.
    fn node(&mut self, mut s: State) -> Node {
        let live = s.folded.iter().filter(|f| !**f).count();
        let next = (1..=3).map(|k| (s.player + k) % 3).find(|&i| self.can_act(&s, i));
        let (Some(next), true) = (next, live > 1 && s.pending > 0) else {
            return if s.turn && live > 1 {
                self.river(&s)
            } else {
                self.end(&s)
            };
        };
        s.player = next;
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return self.end(&s);
        }
        let actions = self.actions(&s);
        let children = actions.iter().map(|a| self.child(&s, a)).collect();
        Node::Decision {
            player: next,
            actions,
            children,
        }
    }

    fn child(&mut self, s: &State, a: &Action) -> Node {
        let p = s.player;
        let mut next = s.clone();
        let top = s.put.iter().copied().fold(0.0, f32::max);
        next.put[p] = a.amount;
        next.answered[p] = Some(a.amount.max(top));
        match a.kind {
            Kind::Fold => {
                next.folded[p] = true;
                next.pending -= 1;
            }
            Kind::Bet | Kind::Raise | Kind::AllIn if a.amount > top + SAME => {
                if top > SAME {
                    next.raises += 1;
                }
                if a.amount - top >= s.last_raise - SAME {
                    next.last_raise = a.amount - top;
                }
                next.pending = (0..3).filter(|&i| i != p && self.can_act(&next, i)).count();
            }
            // a check, a call, or an all-in for no more than the bet
            _ => next.pending -= 1,
        }
        self.node(next)
    }
}

/// The spot's betting tree and its number of nodes, counting what follows
/// the river card once.
pub fn build(spot: &ThreeSpot) -> Result<(Node, usize), String> {
    spot.validate()?;
    let mut builder = Builder { spot, nodes: 0 };
    let start = builder.street(spot.on_turn()?, [0.0; 3], [false; 3]);
    if start.pending < 2 {
        return Err("at least two players need chips behind".into());
    }
    let root = builder.node(start);
    if builder.nodes > MAX_NODES {
        return Err("the tree has too many nodes: use fewer sizes".into());
    }
    Ok((root, builder.nodes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(stacks: &str, river: &str) -> ThreeSpot {
        serde_json::from_str(&format!(
            r#"{{"board": "Kd 3h Ad 6h 6c", "ranges": ["AA", "KK", "QQ"], "pot": 10, "stacks": {stacks},
                "river": {river}, "target_exploitability": 0.1, "max_iterations": 10}}"#
        ))
        .unwrap()
    }

    fn tree(stacks: &str, river: &str) -> Node {
        build(&spot(stacks, river)).unwrap().0
    }

    fn at<'a>(mut node: &'a Node, path: &[usize]) -> &'a Node {
        for &k in path {
            match node {
                Node::Decision { children, .. } => node = &children[k],
                Node::River(next) => panic!("{path:?} runs past the river card: {next:?}"),
                Node::End { .. } => panic!("{path:?} runs past the end"),
            }
        }
        node
    }

    fn look(node: &Node) -> (usize, Vec<(Kind, f32)>) {
        match node {
            Node::Decision { player, actions, .. } => {
                (*player, actions.iter().map(|a| (a.kind, a.amount)).collect())
            }
            _ => panic!("not a decision"),
        }
    }

    fn ended(node: &Node) -> ([bool; 3], [f32; 3], &[Layer]) {
        match node {
            Node::End { folded, put, pots } => (*folded, *put, pots),
            _ => panic!("not an end"),
        }
    }

    /// What each player has put in where `path` ends.
    fn ended_put(node: &Node, path: &[usize]) -> [f32; 3] {
        ended(at(node, path)).1
    }

    fn layer(amount: f32, eligible: [bool; 3]) -> Layer {
        Layer { amount, eligible }
    }

    const ONE_BET: &str = r#"{"bet": [50], "raise": [100], "allin": false}"#;

    #[test]
    fn splits_side_pots_by_what_each_player_put_in() {
        let all = [true; 3];
        assert_eq!(layers(10.0, [0.0; 3], [false; 3]), vec![layer(10.0, all)]);
        assert_eq!(
            layers(10.0, [50.0, 20.0, 50.0], [false; 3]),
            vec![layer(70.0, all), layer(60.0, [true, false, true])]
        );
        // a folded player's chips stay in the pots they reached
        assert_eq!(
            layers(10.0, [30.0, 10.0, 30.0], [false, true, false]),
            vec![layer(80.0, [true, false, true])]
        );
        assert_eq!(
            layers(10.0, [60.0, 40.0, 20.0], [false, true, false]),
            vec![
                layer(70.0, [true, false, true]),
                layer(60.0, [true, false, false])
            ]
        );
        assert_eq!(
            layers(10.0, [100.0, 60.0, 40.0], [false; 3]),
            vec![
                layer(130.0, all),
                layer(40.0, [true, true, false]),
                layer(40.0, [true, false, false])
            ]
        );
    }

    #[test]
    fn pays_each_pot_to_its_best_hand() {
        let put = [50.0, 20.0, 50.0];
        let pots = layers(10.0, put, [false; 3]);
        // the short stack wins the main pot, and the side pot goes to the better of the others
        assert_eq!(
            payoffs(&pots, put, [Some(5), Some(9), Some(3)]),
            [10.0, 50.0, -50.0]
        );
        assert_eq!(
            payoffs(&pots, put, [Some(9), Some(5), Some(3)]),
            [80.0, -20.0, -50.0]
        );
        // ties split a pot between the tied players who can win it
        assert_eq!(
            payoffs(&pots, put, [Some(9), Some(9), Some(3)]),
            [45.0, 15.0, -50.0]
        );
        let even = payoffs(&pots, put, [Some(4), Some(4), Some(4)]);
        let want = [70.0 / 3.0 - 20.0; 3];
        assert!(
            even.iter().zip(want).all(|(x, y)| (x - y).abs() < 1e-4),
            "{even:?}"
        );
        // a folded player wins nothing, even with the best hand
        let put = [30.0, 10.0, 30.0];
        let pots = layers(10.0, put, [false, true, false]);
        assert_eq!(
            payoffs(&pots, put, [Some(1), None, Some(2)]),
            [-30.0, -10.0, 50.0]
        );
    }

    /// Every end of the tree, with the pots adding up to the chips put in.
    fn ends(node: &Node, pot: f32, out: &mut Vec<([bool; 3], [f32; 3])>) {
        match node {
            Node::Decision { children, .. } => children.iter().for_each(|c| ends(c, pot, out)),
            Node::River(next) => ends(next, pot, out),
            Node::End { folded, put, pots } => {
                let held: f32 = pots.iter().map(|p| p.amount).sum();
                assert!(
                    (held - pot - put.iter().sum::<f32>()).abs() < 1e-3,
                    "{pots:?} {put:?}"
                );
                assert!(pots.iter().all(|p| p.eligible.iter().any(|e| *e)));
                assert!(folded.iter().filter(|f| !**f).count() >= 1);
                out.push((*folded, *put));
            }
        }
    }

    #[test]
    fn the_betting_goes_round_until_everyone_has_answered() {
        let root = tree("[100, 100, 100]", ONE_BET);
        assert_eq!(look(&root), (0, vec![(Kind::Check, 0.0), (Kind::Bet, 5.0)]));
        assert_eq!(look(at(&root, &[0])).0, 1);
        assert_eq!(look(at(&root, &[0, 0])).0, 2);
        // three checks show the hands down for the pot
        let (folded, put, pots) = ended(at(&root, &[0, 0, 0]));
        assert_eq!((folded, put), ([false; 3], [0.0; 3]));
        assert_eq!(pots, [layer(10.0, [true; 3])]);
        // a bet from the last player goes back round to the first two
        let bet = at(&root, &[0, 0, 1]);
        assert_eq!(
            look(bet),
            (0, vec![(Kind::Fold, 0.0), (Kind::Call, 5.0), (Kind::Raise, 25.0)])
        );
        assert_eq!(look(at(bet, &[1])).0, 1);
        assert_eq!(ended(at(bet, &[1, 1])).1, [5.0; 3]);
        // two folds leave the bettor with the pot
        let (folded, put, pots) = ended(at(bet, &[0, 0]));
        assert_eq!((folded, put), ([true, true, false], [0.0, 0.0, 5.0]));
        assert_eq!(pots, [layer(15.0, [false, false, true])]);
        // a raise reopens the betting for the bettor and the caller between
        let raised = at(&root, &[1, 1, 2]);
        assert_eq!(look(raised).0, 0);
        assert_eq!(look(at(raised, &[1])).0, 1);
        // the raise is the pot after calling: 5 + (10 + 5 + 5 + 5)
        assert_eq!(ended(at(raised, &[1, 1])).1, [30.0; 3]);
        let mut all = Vec::new();
        ends(&root, 10.0, &mut all);
        assert!(all.len() > 20);
    }

    #[test]
    fn a_short_stack_all_in_makes_a_side_pot() {
        let root = tree(
            "[100, 8, 100]",
            r#"{"bet": [100], "raise": [100], "allin": false}"#,
        );
        // the first player bets 10 and the short stack calls all in for 8
        let (player, actions) = look(at(&root, &[1]));
        assert_eq!((player, actions[1]), (1, (Kind::Call, 8.0)));
        assert_eq!(actions.len(), 2);
        let (_, put, pots) = ended(at(&root, &[1, 1, 1]));
        assert_eq!(put, [10.0, 8.0, 10.0]);
        assert_eq!(pots, [layer(34.0, [true; 3]), layer(4.0, [true, false, true])]);
        // the last player can still raise the first, who can call
        let raised = at(&root, &[1, 1, 2]);
        assert_eq!(look(raised).0, 0);
        assert_eq!(ended(at(raised, &[1])).1[1], 8.0);
        let mut all = Vec::new();
        ends(&root, 10.0, &mut all);
    }

    #[test]
    fn a_short_all_in_does_not_reopen_the_betting() {
        let menu = r#"{"bet": [100], "raise": [100], "allin": true}"#;
        let root = tree("[100, 12, 100]", menu);
        // a bet of 10, then the short stack is all in for 12: two more, not a full raise
        let short = at(&root, &[1, 2]);
        assert_eq!(ended_put(short, &[0, 0]), [10.0, 12.0, 0.0]);
        // the last player hasn't acted yet and can still raise
        let (player, actions) = look(short);
        assert_eq!(player, 2);
        assert_eq!(
            actions,
            vec![
                (Kind::Fold, 0.0),
                (Kind::Call, 12.0),
                (Kind::Raise, 56.0),
                (Kind::AllIn, 100.0)
            ]
        );
        // the bettor has, and facing only the short all-in may call or fold
        assert_eq!(
            look(at(short, &[1])),
            (0, vec![(Kind::Fold, 10.0), (Kind::Call, 12.0)])
        );
        // a full raise from the last player reopens it
        let (player, actions) = look(at(short, &[2]));
        assert_eq!(player, 0);
        assert_eq!(
            actions,
            vec![(Kind::Fold, 10.0), (Kind::Call, 56.0), (Kind::AllIn, 100.0)]
        );

        // a check is answered by any bet, so the checker can raise a short all-in bet
        let root = tree("[100, 100, 4]", menu);
        let (player, actions) = look(at(&root, &[0, 0, 1]));
        assert_eq!((player, actions[1]), (0, (Kind::Call, 4.0)));
        assert!(actions.iter().any(|a| a.0 == Kind::Raise));
    }

    #[test]
    fn nobody_bets_more_than_another_player_can_call() {
        let root = tree("[100, 30, 20]", r#"{"bet": [50], "raise": [100], "allin": true}"#);
        assert_eq!(look(&root).1.last(), Some(&(Kind::AllIn, 30.0)));
        // once the big stack folds, the middle stack can only put in the 20 the last one has
        let (player, actions) = look(at(&root, &[0, 0, 1, 0]));
        assert_eq!(player, 1);
        assert_eq!(
            actions,
            vec![(Kind::Fold, 0.0), (Kind::Call, 5.0), (Kind::AllIn, 20.0)]
        );
        let after_fold = at(&root, &[0, 0, 2, 1, 0]);
        assert!(matches!(after_fold, Node::End { .. }));
        let mut all = Vec::new();
        ends(&root, 10.0, &mut all);
        assert!(all
            .iter()
            .all(|(_, put)| put[0] <= 30.0 && put[1] <= 30.0 && put[2] <= 20.0));
    }

    #[test]
    fn raises_stop_at_the_cap_and_must_match_the_last_raise() {
        let mut s = spot(
            "[1000, 1000, 1000]",
            r#"{"bet": [50], "raise_chips": [8, 20], "allin": false}"#,
        );
        s.raise_cap = 1;
        let root = build(&s).unwrap().0;
        // a raise to 8 adds 3 to a bet of 5, less than the bet, so only 20 is offered
        assert_eq!(
            look(at(&root, &[1])).1,
            vec![(Kind::Fold, 0.0), (Kind::Call, 5.0), (Kind::Raise, 20.0)]
        );
        assert_eq!(
            look(at(&root, &[1, 2])).1,
            vec![(Kind::Fold, 0.0), (Kind::Call, 20.0)]
        );
    }

    #[test]
    fn refuses_bad_spots() {
        assert!(build(&spot("[100, 100, 100]", ONE_BET)).is_ok());
        let err = |stacks: &str, river: &str| build(&spot(stacks, river)).unwrap_err();
        assert!(err("[100, 0, 0]", ONE_BET).contains("two players"));
        assert!(err("[100, -1, 100]", ONE_BET).contains("stacks"));
        assert!(err("[100, 100, 100]", r#"{"bet": [50], "donk": [25]}"#).contains("donk"));
        assert!(err("[100, 100, 100]", r#"{"bet": [50], "bet_geometric": true}"#).contains("geometric"));
        assert!(err("[100, 100, 100]", r#"{"bet": [0.5]}"#).contains("at least 1"));
        let wide = r#"{"bet": [10, 20, 33, 50, 66, 75, 100, 125, 150, 200], "raise": [50, 100, 200, 300]}"#;
        let mut s = spot("[100000, 100000, 100000]", wide);
        s.raise_cap = 8;
        assert!(build(&s).unwrap_err().contains("too many nodes"));
    }

    #[test]
    fn a_player_with_no_chips_is_dealt_in_but_never_acts() {
        let root = tree("[100, 0, 100]", ONE_BET);
        assert_eq!(look(&root).0, 0);
        assert_eq!(look(at(&root, &[0])).0, 2);
        let (folded, _, pots) = ended(at(&root, &[1, 1]));
        assert_eq!(folded, [false; 3]);
        assert_eq!(pots, [layer(10.0, [true; 3]), layer(10.0, [true, false, true])]);
    }

    fn turn_tree(stacks: &str, turn: &str, river: &str) -> Node {
        let mut s = spot(stacks, river);
        s.board = "Kd 3h Ad 6h".into();
        s.turn = Some(serde_json::from_str(turn).unwrap());
        build(&s).unwrap().0
    }

    fn river(node: &Node) -> &Node {
        match node {
            Node::River(next) => next,
            _ => panic!("not a river card"),
        }
    }

    #[test]
    fn the_river_starts_a_new_street_with_the_turn_bets_in_the_pot() {
        let root = turn_tree(
            "[100, 100, 100]",
            r#"{"bet": [50], "raise": [100], "allin": false}"#,
            r#"{"bet": [100], "raise": [100], "allin": false}"#,
        );
        // checked through, the river starts with the first player and the same pot
        let checked = river(at(&root, &[0, 0, 0]));
        assert_eq!(look(checked), (0, vec![(Kind::Check, 0.0), (Kind::Bet, 10.0)]));
        // a bet of 5 and two calls make a pot of 25, and river amounts start again from zero
        let called = river(at(&root, &[1, 1, 1]));
        assert_eq!(look(called), (0, vec![(Kind::Check, 0.0), (Kind::Bet, 25.0)]));
        let (folded, put, pots) = ended(at(called, &[1, 1, 0]));
        assert_eq!((folded, put), ([false, false, true], [30.0, 30.0, 5.0]));
        assert_eq!(pots, [layer(75.0, [true, true, false])]);
        // a player who folded on the turn doesn't act on the river
        let two = river(at(&root, &[1, 0, 1]));
        assert_eq!(look(two).0, 0);
        assert_eq!(look(at(two, &[0])).0, 2);
        // a turn bet that everyone folds to ends the hand without a river card
        assert_eq!(ended(at(&root, &[1, 0, 0])).1, [5.0, 0.0, 0.0]);
        let mut all = Vec::new();
        ends(&root, 10.0, &mut all);
        assert!(all.iter().all(|(_, put)| put.iter().all(|p| *p <= 100.0)));
    }

    #[test]
    fn a_turn_all_in_leaves_the_river_to_the_others() {
        let menu = r#"{"bet": [100], "raise": [], "allin": false}"#;
        let root = turn_tree("[100, 8, 40]", menu, menu);
        // a bet of 10, the short stack all in for 8, and a call: a pot of 38
        let next = river(at(&root, &[1, 1, 1]));
        assert_eq!(look(next), (0, vec![(Kind::Check, 0.0), (Kind::AllIn, 30.0)]));
        assert_eq!(look(at(next, &[0])).0, 2);
        let (folded, put, pots) = ended(at(next, &[1, 1]));
        assert_eq!((folded, put), ([false; 3], [40.0, 8.0, 40.0]));
        assert_eq!(pots, [layer(34.0, [true; 3]), layer(64.0, [true, false, true])]);
        // with nobody left who can bet, the river card goes straight to the showdown
        let runout = river(at(&root, &[1, 1, 0]));
        assert_eq!(ended(runout).1, [10.0, 8.0, 0.0]);
        let mut all = Vec::new();
        ends(&root, 10.0, &mut all);
    }

    #[test]
    fn the_board_says_which_street_a_spot_starts_on() {
        let mut s = spot("[100, 100, 100]", ONE_BET);
        let river_nodes = build(&s).unwrap().1;
        s.turn = Some(s.river.clone());
        assert_eq!(build(&s).unwrap().1, river_nodes);
        s.board = "Kd 3h Ad 6h".into();
        assert!(build(&s).unwrap().1 > river_nodes);
        s.turn = None;
        assert!(build(&s).unwrap_err().contains("turn menu"));
        s.board = "Kd 3h Ad".into();
        assert!(build(&s).unwrap_err().contains("five-card"));
    }
}
