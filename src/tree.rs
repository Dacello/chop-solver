//! The game tree for a spot: who acts, what they can do, and what each line
//! costs. Amounts are exact; nothing is rounded to whole chips.

use crate::cards::Card;
use crate::cells::Cells;
use crate::lock::{Live, Locked, Spec, Step};
use crate::range::Combo;
use crate::spot::{Menu, Spot};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Check,
    Bet,
    Call,
    Raise,
    AllIn,
    Fold,
}

/// One action. `amount` is what the player has put in on this street once
/// it's taken (so a raise's amount is the raise-to).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Action {
    pub kind: Kind,
    pub amount: f32,
}

/// Board slot of the spot's own board. A card's own slot is the board with
/// that card dealt, and `river_slot` gives the board with a turn and a river
/// dealt on a flop.
pub const NO_CARD: usize = 52;

/// Number of board slots.
pub const SLOTS: usize = 53 + 52 * 52;

/// The slot of a flop with `turn` and `river` dealt, the same either way round.
pub fn river_slot(turn: usize, river: Card) -> usize {
    let (lo, hi) = (turn.min(river as usize), turn.max(river as usize));
    53 + lo * 52 + hi
}

/// The street a decision is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Street {
    Flop,
    Turn,
    River,
}

impl Street {
    /// The street a board of `cards` cards starts on.
    pub fn of(cards: usize) -> Option<Street> {
        match cards {
            3 => Some(Street::Flop),
            4 => Some(Street::Turn),
            5 => Some(Street::River),
            _ => None,
        }
    }
}

/// A river card dealt in the tree, standing for itself and for every card
/// that plays the same once two suits are swapped.
#[derive(Debug, Clone, PartialEq)]
pub struct Deal {
    pub card: Card,
    /// The cards it stands for, each with the index of its suit swap.
    pub mirrors: Vec<(Card, usize)>,
}

pub enum Node {
    Decision {
        player: u8,
        /// One more than the index of the decision's lock table, or zero
        /// when nothing is locked here.
        lock: u32,
        actions: Vec<Action>,
        children: Vec<Node>,
        regret: Cells,
        sum: Cells,
    },
    Chance {
        deals: Vec<Deal>,
        children: Vec<Node>,
        /// Cards it can deal to one pair of hands.
        cards: f32,
    },
    Fold {
        folder: usize,
        /// Chips each player put in since the spot began.
        total: [f32; 2],
        board: usize,
    },
    Showdown {
        total: [f32; 2],
        board: usize,
    },
}

impl Node {
    pub fn is_terminal(&self) -> bool {
        matches!(self, Node::Fold { .. } | Node::Showdown { .. })
    }
}

#[derive(Clone)]
struct State {
    on: Street,
    board: usize,
    street: [f32; 2],
    total: [f32; 2],
    player: usize,
    raises: u32,
    /// Who last bet or raised on this street.
    aggressor: Option<usize>,
    /// Who last bet or raised on the street before.
    last_aggressor: Option<usize>,
    /// The locks whose lines pass through here.
    locks: Vec<Live>,
}

/// Steps an `after` line may have.
const MAX_AFTER: usize = 16;

/// The state the spot's `after` line leads to on `street`: the top of the
/// street when there is none.
fn start(spot: &Spot, street: Street) -> Result<State, String> {
    let mut s = State {
        on: street,
        board: NO_CARD,
        street: [0.0; 2],
        total: [0.0; 2],
        player: 0,
        raises: 0,
        aggressor: None,
        last_aggressor: None,
        locks: Vec::new(),
    };
    if spot.after.len() > MAX_AFTER {
        return Err(format!("after takes at most {MAX_AFTER} steps"));
    }
    for step in &spot.after {
        let (p, o) = (s.player, 1 - s.player);
        let token = step.trim().to_ascii_lowercase();
        let behind = spot.stack - s.total[p];
        let to = match token.split_once(':') {
            Some(("bet" | "raise", amount)) => amount
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|x| x.is_finite())
                .ok_or_else(|| format!("after: bad amount in {step:?}"))?,
            _ => match token.as_str() {
                "allin" | "all-in" | "all_in" => s.street[p] + behind,
                "check" if s.street[o] > s.street[p] + SAME => {
                    return Err(format!("after: {step:?} can't answer a bet"));
                }
                "check" if p == 1 => {
                    return Err(
                        "after must stop at a decision on the spot's street: the second check ends it".into(),
                    );
                }
                "check" => {
                    s.player = o;
                    continue;
                }
                "call" | "fold" => {
                    return Err(format!(
                        "after must stop at a decision on the spot's street: {step:?} ends it"
                    ));
                }
                _ => return Err(format!("after: unknown step {step:?}")),
            },
        };
        let add = to - s.street[p];
        if to <= s.street[o] + SAME || add <= SAME {
            return Err(format!("after: {step:?} must put in more than the opponent has"));
        }
        if add > behind + SAME {
            return Err(format!("after: {step:?} is more than the stack"));
        }
        let add = if add >= behind - SAME { behind } else { add };
        if s.street[o] > s.street[p] {
            s.raises += 1;
        }
        s.street[p] += add;
        s.total[p] += add;
        s.aggressor = Some(p);
        s.player = o;
    }
    Ok(s)
}

/// Rejects an `after` line that isn't a legal run of actions ending at a
/// decision.
pub fn check_after(spot: &Spot) -> Result<(), String> {
    start(spot, Street::River).map(|_| ())
}

pub struct Builder<'a> {
    spot: &'a Spot,
    street: Street,
    combos: [usize; 2],
    /// For each board slot, the cards dealt next.
    deals: &'a [Vec<Deal>],
    pub nodes: usize,
    /// Bytes of regrets and strategy sums so far.
    pub bytes: usize,
    /// Bytes of the nodes themselves so far.
    pub node_bytes: usize,
    /// Regret and strategy-sum cells, one per action and combo.
    pub cells: usize,
    /// Fold and showdown evaluations per pass, in combos.
    pub terminal_combos: usize,
    /// Bytes the solve holds besides the tree, which count toward the budget.
    pub table_bytes: usize,
    max_bytes: usize,
    max_nodes: usize,
    /// Whether to allocate the tree. Without it the builder only counts.
    allocate: bool,
    /// Set once the tree outgrows its node or memory budget; an allocating
    /// builder then stops adding decisions.
    pub over_budget: bool,
    specs: &'a [Spec],
    ranges: [&'a [Combo]; 2],
    /// The lock tables built so far, each with the player, the number of
    /// actions and the locks it was built from.
    locked: Vec<(usize, usize, Vec<u32>, Locked)>,
    /// Whether each lock has reached a decision.
    landed: Vec<bool>,
    lock_error: Option<String>,
}

/// Nodes a turn or river tree may have, whatever its memory.
const MAX_NODES: usize = 500_000;

/// Nodes a flop tree may have, whatever its memory.
const MAX_FLOP_NODES: usize = 50_000_000;

const SAME: f32 = 1e-3;

impl<'a> Builder<'a> {
    /// `street` is the street the spot starts on; `deals` gives, for each
    /// board slot, the cards dealt next.
    pub fn new(spot: &'a Spot, street: Street, combos: [usize; 2], deals: &'a [Vec<Deal>]) -> Self {
        Builder {
            spot,
            street,
            combos,
            deals,
            nodes: 0,
            bytes: 0,
            node_bytes: 0,
            cells: 0,
            terminal_combos: 0,
            table_bytes: 0,
            max_bytes: spot.max_memory_mb.saturating_mul(1 << 20),
            max_nodes: if street == Street::Flop {
                MAX_FLOP_NODES
            } else {
                MAX_NODES
            },
            allocate: true,
            over_budget: false,
            specs: &[],
            ranges: [&[], &[]],
            locked: Vec::new(),
            landed: Vec::new(),
            lock_error: None,
        }
    }

    /// Has the tree carry the spot's locks, for players holding `ranges`.
    pub(crate) fn with_locks(mut self, specs: &'a [Spec], ranges: [&'a [Combo]; 2]) -> Self {
        self.specs = specs;
        self.ranges = ranges;
        self.landed = vec![false; specs.len()];
        self
    }

    /// The lock tables the tree's decisions index, or what is wrong with a
    /// lock. Call it once the tree is built.
    pub(crate) fn locked(&mut self) -> Result<Vec<Locked>, String> {
        if let Some(error) = self.lock_error.take() {
            return Err(error);
        }
        if let Some(i) = self.landed.iter().position(|landed| !landed) {
            return Err(crate::lock::named(i, "its line doesn't lead to a decision"));
        }
        Ok(std::mem::take(&mut self.locked)
            .into_iter()
            .map(|entry| entry.3)
            .collect())
    }

    /// Notes that lock `lock` can't be placed. The first problem is the one
    /// reported.
    fn fail(&mut self, lock: u32, error: &str) {
        self.lock_error
            .get_or_insert_with(|| crate::lock::named(lock as usize, error));
    }

    /// Notes that the lines of `locks` run past the end of the hand.
    fn fail_all(&mut self, locks: &[Live]) {
        if let Some(first) = locks.first() {
            self.fail(first.lock, "its line doesn't lead to a decision");
        }
    }

    /// Sorts the locks arriving at a decision: the id of the table for those
    /// that end here (zero for none), and for each action the locks that go
    /// on through it.
    fn lock_here(&mut self, live: Vec<Live>, player: usize, actions: &[Action]) -> (u32, Vec<Vec<Live>>) {
        if live.is_empty() {
            return (0, Vec::new());
        }
        let specs = self.specs;
        let mut routes = vec![Vec::new(); actions.len()];
        let mut here: Vec<u32> = Vec::new();
        for l in live {
            match specs[l.lock as usize].steps.get(l.at as usize) {
                None => here.push(l.lock),
                Some(Step::Act(token)) => match crate::solve::pick(actions, token) {
                    Ok(k) => routes[k].push(Live {
                        lock: l.lock,
                        at: l.at + 1,
                    }),
                    Err(e) => self.fail(l.lock, &format!("line: {e}")),
                },
                Some(_) => self.fail(l.lock, "its line has a card where a player acts"),
            }
        }
        if here.is_empty() {
            return (0, routes);
        }
        for &i in &here {
            self.landed[i as usize] = true;
        }
        let known = self
            .locked
            .iter()
            .position(|(p, a, which, _)| *p == player && *a == actions.len() && *which == here);
        let index = match known {
            Some(index) => index,
            None => match Locked::at(specs, &here, actions, self.ranges[player]) {
                Ok(table) => {
                    self.node_bytes += table.bytes();
                    self.locked.push((player, actions.len(), here, table));
                    self.locked.len() - 1
                }
                Err(e) => {
                    self.lock_error.get_or_insert(e);
                    return (0, routes);
                }
            },
        };
        (index as u32 + 1, routes)
    }

    /// A builder that counts the whole tree without allocating it, and sets
    /// `over_budget` if the tree wouldn't fit.
    pub fn counter(spot: &'a Spot, street: Street, combos: [usize; 2], deals: &'a [Vec<Deal>]) -> Self {
        Builder {
            allocate: false,
            ..Builder::new(spot, street, combos, deals)
        }
    }

    /// Builds the tree from the node the spot's `after` line leads to.
    /// `Spot::validate` has checked the line.
    pub fn build(&mut self) -> Node {
        let mut state = start(self.spot, self.street).expect("a validated after line");
        state.locks = (0..self.specs.len() as u32)
            .map(|lock| Live { lock, at: 0 })
            .collect();
        self.decision(state)
    }

    fn menu(&self, street: Street, player: usize) -> &Menu {
        let spot = self.spot;
        let (oop, ip) = match street {
            Street::Flop => (
                spot.flop.as_ref().expect("a flop spot needs a flop menu"),
                spot.flop_ip.as_ref(),
            ),
            Street::Turn => (
                spot.turn.as_ref().expect("a turn spot needs a turn menu"),
                spot.turn_ip.as_ref(),
            ),
            Street::River => (&spot.river, spot.river_ip.as_ref()),
        };
        if player == 1 {
            ip.unwrap_or(oop)
        } else {
            oop
        }
    }

    fn behind(&self, s: &State, p: usize) -> f32 {
        self.spot.stack - s.total[p]
    }

    fn pot(&self, s: &State) -> f32 {
        self.spot.pot + s.total[0] + s.total[1]
    }

    fn actions(&self, s: &State) -> Vec<Action> {
        let p = s.player;
        let o = 1 - p;
        let menu = self.menu(s.on, p);
        let behind = self.behind(s, p);
        let facing = s.street[o] - s.street[p];
        let mut out: Vec<Action> = Vec::new();
        let push = |out: &mut Vec<Action>, kind: Kind, add: f32| {
            let (kind, add) = if add >= behind - SAME || add >= self.spot.allin_threshold * behind {
                (Kind::AllIn, behind)
            } else {
                (kind, add)
            };
            if add <= SAME {
                return;
            }
            let amount = s.street[p] + add;
            if !out
                .iter()
                .any(|a| a.kind != Kind::Check && a.kind != Kind::Fold && (a.amount - amount).abs() < SAME)
            {
                out.push(Action { kind, amount });
            }
        };
        if facing <= SAME {
            out.push(Action {
                kind: Kind::Check,
                amount: s.street[p],
            });
            if behind > SAME {
                let pot = self.pot(s);
                let bets = match &menu.donk {
                    Some(donk) if p == 0 && s.last_aggressor == Some(1) => donk,
                    _ => &menu.bet,
                };
                for pct in bets {
                    push(&mut out, Kind::Bet, pct / 100.0 * pot);
                }
                for chips in &menu.bet_chips {
                    push(&mut out, Kind::Bet, *chips);
                }
                if menu.bet_geometric {
                    let streets = match s.on {
                        Street::Flop => 3.0,
                        Street::Turn => 2.0,
                        Street::River => 1.0,
                    };
                    let stack = behind.min(self.behind(s, o));
                    let share = ((1.0 + 2.0 * stack / pot).powf(1.0 / streets) - 1.0) / 2.0;
                    push(&mut out, Kind::Bet, share * pot);
                }
                if menu.allin {
                    push(&mut out, Kind::AllIn, behind);
                }
            }
        } else {
            out.push(Action {
                kind: Kind::Fold,
                amount: s.street[p],
            });
            out.push(Action {
                kind: Kind::Call,
                amount: s.street[p] + facing.min(behind),
            });
            let can_raise =
                behind > facing + SAME && self.behind(s, o) > SAME && s.raises < self.spot.raise_cap;
            if can_raise {
                let after_call = self.pot(s) + facing;
                let threshold = self.spot.allin_threshold * behind;
                let percents = menu
                    .raise
                    .iter()
                    .map(|pct| s.street[o] + pct / 100.0 * after_call);
                let multiples = menu.raise_x.iter().map(|x| x * s.street[o]);
                let chips = menu.raise_chips.iter().copied();
                for to in percents.chain(multiples).chain(chips) {
                    let add = to - s.street[p];
                    let all_in = add >= behind - SAME || add >= threshold;
                    // a raise must add at least the bet or raise it answers
                    if to - s.street[o] >= facing - SAME || all_in {
                        push(&mut out, Kind::Raise, add);
                    }
                }
                if menu.allin {
                    push(&mut out, Kind::AllIn, behind);
                }
            }
        }
        out
    }

    /// What a counting builder leaves in place of a subtree it has counted.
    fn placeholder() -> Node {
        Node::Showdown {
            total: [0.0; 2],
            board: NO_CARD,
        }
    }

    /// Counts a fold or showdown.
    fn terminal(&mut self, node: Node) -> Node {
        self.nodes += 1;
        self.node_bytes += size_of::<Node>();
        self.terminal_combos += self.combos[0] + self.combos[1];
        node
    }

    fn decision(&mut self, mut s: State) -> Node {
        self.nodes += 1;
        let actions = self.actions(&s);
        let m = self.combos[s.player];
        self.bytes += self.spot.storage.bytes(actions.len() * m, m);
        self.cells += actions.len() * m;
        self.node_bytes += size_of::<Node>() + actions.len() * size_of::<Action>();
        let held = self.bytes + self.node_bytes + self.table_bytes;
        self.over_budget |= self.nodes > self.max_nodes || held > self.max_bytes;
        if self.over_budget && self.allocate {
            return Node::Showdown {
                total: s.total,
                board: s.board,
            };
        }
        let (lock, mut routes) = self.lock_here(std::mem::take(&mut s.locks), s.player, &actions);
        let children = actions
            .iter()
            .enumerate()
            .map(|(k, a)| {
                let locks = routes.get_mut(k).map(std::mem::take).unwrap_or_default();
                self.child(&s, a, locks)
            })
            .collect();
        if !self.allocate {
            return Self::placeholder();
        }
        let size = actions.len() * m;
        Node::Decision {
            player: s.player as u8,
            lock,
            actions,
            children,
            regret: Cells::zeros(size, m, self.spot.storage),
            sum: Cells::zeros(size, m, self.spot.storage),
        }
    }

    fn child(&mut self, s: &State, a: &Action, locks: Vec<Live>) -> Node {
        let p = s.player;
        let o = 1 - p;
        let mut next = s.clone();
        if a.kind == Kind::Fold {
            self.fail_all(&locks);
        }
        next.locks = locks;
        let added = a.amount - s.street[p];
        next.street[p] = a.amount;
        next.total[p] += added;
        match a.kind {
            Kind::Fold => self.terminal(Node::Fold {
                folder: p,
                total: s.total,
                board: s.board,
            }),
            Kind::Check if p == 1 => self.end_street(next),
            Kind::Check => {
                next.player = o;
                self.decision(next)
            }
            Kind::Call => self.end_street(next),
            Kind::Bet | Kind::Raise | Kind::AllIn => {
                if s.street[o] > s.street[p] {
                    next.raises += 1;
                }
                next.aggressor = Some(p);
                next.player = o;
                self.decision(next)
            }
        }
    }

    fn end_street(&mut self, s: State) -> Node {
        let (next, slot): (Street, fn(usize, Card) -> usize) = match s.on {
            Street::River => {
                self.fail_all(&s.locks);
                return self.terminal(Node::Showdown {
                    total: s.total,
                    board: s.board,
                });
            }
            Street::Flop => (Street::Turn, |_, card| card as usize),
            // a turn spot's own board is its slot, so the river card's slot
            // is the card's
            Street::Turn if s.board == NO_CARD => (Street::River, |_, card| card as usize),
            Street::Turn => (Street::River, river_slot),
        };
        self.nodes += 1;
        let all: &'a [Vec<Deal>] = self.deals;
        let deals = &all[s.board];
        let cards = (52 - 4 - if next == Street::Turn { 3 } else { 4 }) as f32;
        let all_in = self.behind(&s, 0) <= SAME || self.behind(&s, 1) <= SAME;
        let specs = self.specs;
        let step = |l: &Live| specs[l.lock as usize].steps.get(l.at as usize);
        if let Some(l) = s
            .locks
            .iter()
            .find(|l| !matches!(step(l), Some(Step::Card(_) | Step::AnyCard)))
        {
            self.fail(
                l.lock,
                "its line needs a card, or \"*\", where the next card is dealt",
            );
        }
        let children = deals
            .iter()
            .map(|deal| {
                let locks: Vec<Live> = s
                    .locks
                    .iter()
                    .filter(|l| match step(l) {
                        Some(Step::Card(card)) => *card == deal.card,
                        Some(Step::AnyCard) => true,
                        _ => false,
                    })
                    .map(|l| Live {
                        lock: l.lock,
                        at: l.at + 1,
                    })
                    .collect();
                if all_in && next == Street::River {
                    self.fail_all(&locks);
                }
                let state = State {
                    on: next,
                    board: slot(s.board, deal.card),
                    street: [0.0; 2],
                    total: s.total,
                    player: 0,
                    raises: 0,
                    aggressor: None,
                    last_aggressor: s.aggressor,
                    locks,
                };
                match (all_in, next) {
                    (true, Street::River) => self.terminal(Node::Showdown {
                        total: s.total,
                        board: state.board,
                    }),
                    (true, _) => self.end_street(state),
                    (false, _) => self.decision(state),
                }
            })
            .collect();
        let mirrors: usize = deals.iter().map(|d| d.mirrors.len()).sum();
        self.node_bytes +=
            size_of::<Node>() + deals.len() * size_of::<Deal>() + mirrors * size_of::<(Card, usize)>();
        if !self.allocate {
            return Self::placeholder();
        }
        Node::Chance {
            deals: deals.clone(),
            children,
            cards,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(stack: f32) -> Spot {
        serde_json::from_str(&format!(
            r#"{{"board":"Ah Kd 7c 2s 3h","oop_range":"QQ","ip_range":"JJ","pot":10,"stack":{stack},
                "river":{{"bet":[33,66,125,150,200],"raise":[300]}},
                "target_exploitability":0.1,"max_iterations":10}}"#
        ))
        .unwrap()
    }

    fn root_actions(s: &Spot) -> Vec<Action> {
        match Builder::new(s, Street::River, [1, 1], &[]).build() {
            Node::Decision { actions, .. } => actions,
            _ => unreachable!(),
        }
    }

    #[test]
    fn bets_are_exact_percents_of_the_pot() {
        let amounts: Vec<i32> = root_actions(&spot(100.0))
            .iter()
            .map(|a| (a.amount * 100.0).round() as i32)
            .collect();
        assert_eq!(amounts, vec![0, 330, 660, 1250, 1500, 2000, 10000]);
    }

    #[test]
    fn big_bets_become_all_in() {
        let acts = root_actions(&spot(14.0));
        let kinds: Vec<Kind> = acts.iter().map(|a| a.kind).collect();
        assert_eq!(
            kinds,
            vec![Kind::Check, Kind::Bet, Kind::Bet, Kind::Bet, Kind::AllIn]
        );
        assert_eq!(acts.last().unwrap().amount, 14.0);
    }

    #[test]
    fn raises_stop_at_the_cap() {
        let mut s = spot(10_000.0);
        s.raise_cap = 1;
        s.river.bet = vec![50.0];
        s.river.allin = false;
        let root = Builder::new(&s, Street::River, [1, 1], &[]).build();
        // check, bet 5, raise to 5 + 3 * 20 = 65, then only fold or call
        let Node::Decision { children, .. } = root else {
            unreachable!()
        };
        let Node::Decision {
            actions, children, ..
        } = &children[1]
        else {
            unreachable!()
        };
        assert_eq!(
            actions[2],
            Action {
                kind: Kind::Raise,
                amount: 65.0
            }
        );
        let Node::Decision { actions, .. } = &children[2] else {
            unreachable!()
        };
        assert_eq!(
            actions.iter().map(|a| a.kind).collect::<Vec<_>>(),
            vec![Kind::Fold, Kind::Call]
        );
    }

    fn same_tree(a: &Node, b: &Node) -> bool {
        match (a, b) {
            (
                Node::Decision {
                    player: p,
                    actions: x,
                    children: c,
                    ..
                },
                Node::Decision {
                    player: q,
                    actions: y,
                    children: d,
                    ..
                },
            ) => p == q && x == y && c.len() == d.len() && c.iter().zip(d).all(|(m, n)| same_tree(m, n)),
            (
                Node::Fold {
                    folder: p, total: x, ..
                },
                Node::Fold {
                    folder: q, total: y, ..
                },
            ) => p == q && x == y,
            (Node::Showdown { total: x, .. }, Node::Showdown { total: y, .. }) => x == y,
            _ => false,
        }
    }

    fn after(steps: &str) -> Spot {
        serde_json::from_str(&format!(
            r#"{{"board":"Ah Kd 7c 2s 3h","oop_range":"QQ","ip_range":"JJ","pot":10,"stack":100,
                "river":{{"bet":[50],"raise":[100]}},"raise_cap":2,"after":{steps},
                "target_exploitability":0.1,"max_iterations":10}}"#
        ))
        .unwrap()
    }

    #[test]
    fn an_after_line_starts_at_the_node_it_leads_to() {
        let whole = Builder::new(&after("[]"), Street::River, [1, 1], &[]).build();
        let from = |steps: &str| Builder::new(&after(steps), Street::River, [1, 1], &[]).build();
        // root: check, bet 5, all-in; facing the bet: fold, call, raise to 25, all-in
        let bet = child(&whole, 1);
        assert!(same_tree(&from(r#"["bet:5"]"#), bet));
        assert!(same_tree(&from(r#"["check"]"#), child(&whole, 0)));
        assert!(same_tree(
            &from(r#"["check", "bet:5"]"#),
            child(child(&whole, 0), 1)
        ));
        assert!(same_tree(&from(r#"["bet:5", "raise:25"]"#), child(bet, 2)));
        assert!(same_tree(&from(r#"["bet:5", "allin"]"#), child(bet, 3)));
        assert!(same_tree(
            &from(r#"["Bet:5", " RAISE:25 ", "raise:100"]"#),
            child(child(bet, 2), 3)
        ));
        assert!(!same_tree(&from(r#"["bet:6"]"#), bet));
        // the raise cap counts the raises already made
        let capped = from(r#"["bet:5", "raise:25", "raise:60"]"#);
        assert_eq!(amounts(&capped), vec![25.0, 60.0]);
    }

    #[test]
    fn an_after_line_must_be_legal_and_stop_at_a_decision() {
        let err = |steps: &str| check_after(&after(steps)).unwrap_err();
        assert!(check_after(&after(r#"["check", "bet:5", "raise:20"]"#)).is_ok());
        assert!(err(r#"["check", "check"]"#).contains("ends it"));
        assert!(err(r#"["bet:5", "call"]"#).contains("ends it"));
        assert!(err(r#"["bet:5", "fold"]"#).contains("ends it"));
        assert!(err(r#"["bet:5", "check"]"#).contains("can't answer a bet"));
        assert!(err(r#"["bet:5", "raise:5"]"#).contains("more than the opponent"));
        assert!(err(r#"["bet:0"]"#).contains("more than the opponent"));
        assert!(err(r#"["bet:101"]"#).contains("more than the stack"));
        assert!(err(r#"["allin", "allin"]"#).contains("more than the opponent"));
        assert!(err(r#"["bet:x"]"#).contains("bad amount"));
        assert!(err(r#"["bet:NaN"]"#).contains("bad amount"));
        assert!(err(r#"["jam"]"#).contains("unknown step"));
        let long = format!("[{}]", vec![r#""check""#; 17].join(","));
        assert!(err(&long).contains("at most"));
    }

    /// Deals for a turn spot that deals no river cards.
    fn no_deals() -> Vec<Vec<Deal>> {
        vec![Vec::new(); NO_CARD + 1]
    }

    fn amounts(node: &Node) -> Vec<f32> {
        match node {
            Node::Decision { actions, .. } => actions.iter().map(|a| a.amount).collect(),
            _ => unreachable!(),
        }
    }

    fn child(node: &Node, i: usize) -> &Node {
        match node {
            Node::Decision { children, .. } | Node::Chance { children, .. } => &children[i],
            _ => unreachable!(),
        }
    }

    #[test]
    fn each_player_gets_its_own_menu_and_donks_use_donk_sizes() {
        let s: Spot = serde_json::from_str(
            r#"{"board":"Ah Kd 7c 2s","oop_range":"QQ","ip_range":"JJ","pot":10,"stack":1000,
                "turn":{"bet":[50],"allin":false},
                "turn_ip":{"bet":[100],"allin":false},
                "river":{"bet":[50],"donk":[25],"allin":false},
                "target_exploitability":0.1,"max_iterations":10}"#,
        )
        .unwrap();
        s.validate().unwrap();
        let deal = Deal {
            card: crate::cards::parse_card("3h").unwrap(),
            mirrors: Vec::new(),
        };
        let mut deals = vec![Vec::new(); NO_CARD + 1];
        deals[NO_CARD] = vec![deal];
        let root = Builder::new(&s, Street::Turn, [1, 1], &deals).build();
        assert_eq!(amounts(&root), vec![0.0, 5.0]);
        let ip = child(&root, 0);
        assert_eq!(amounts(ip), vec![0.0, 10.0]);
        // IP bets the turn, OOP calls: OOP leads the river with the donk size
        let donk = child(child(child(ip, 1), 1), 0);
        assert_eq!(amounts(donk), vec![0.0, 7.5]);
        // OOP bets the turn, IP calls: the river uses the usual bet sizes
        let lead = child(child(child(&root, 1), 1), 0);
        assert_eq!(amounts(lead), vec![0.0, 10.0]);
        // check, check: no turn aggressor, so no donk
        let checked = child(child(ip, 0), 0);
        assert_eq!(amounts(checked), vec![0.0, 5.0]);
    }

    #[test]
    fn donk_sizes_belong_on_a_street_after_the_first() {
        let donk = |m: &mut Menu| m.donk = Some(vec![25.0]);
        let mut s = spot(100.0);
        s.board = "Ah Kd 7c 2s".into();
        s.turn = Some(s.river.clone());
        s.validate().unwrap();
        // a turn spot can't tell who led the flop
        let mut t = s.clone();
        donk(t.turn.as_mut().unwrap());
        t.validate().unwrap();
        assert!(crate::solve::solve(&t).unwrap_err().contains("flop spot"));
        let mut t = s.clone();
        t.flop = Some(s.river.clone());
        donk(t.flop.as_mut().unwrap());
        assert!(t.validate().unwrap_err().contains("not flop"));
        let mut t = s.clone();
        let mut ip = s.river.clone();
        donk(&mut ip);
        t.turn_ip = Some(ip.clone());
        assert!(t.validate().unwrap_err().contains("not turn_ip"));
        let mut t = s.clone();
        t.river_ip = Some(ip);
        assert!(t.validate().unwrap_err().contains("not river_ip"));
        // a river spot can't tell who led the turn
        let mut r = spot(100.0);
        donk(&mut r.river);
        r.validate().unwrap();
        assert!(crate::solve::solve(&r).unwrap_err().contains("turn spot"));
    }

    fn turn_spot(extra: &str) -> Spot {
        serde_json::from_str(&format!(
            r#"{{"board":"Ah Kd 7c 2s","oop_range":"QQ","ip_range":"JJ","pot":10,"stack":1000,
                "turn":{{"bet":[50],"raise":[100],"allin":false}},
                "river":{{"bet":[50],"raise":[100],"donk":[25],"allin":false}},
                {extra}
                "target_exploitability":0.1,"max_iterations":10}}"#
        ))
        .unwrap()
    }

    fn turn_tree(s: &Spot) -> Node {
        let deal = Deal {
            card: crate::cards::parse_card("3h").unwrap(),
            mirrors: Vec::new(),
        };
        let mut deals = vec![Vec::new(); NO_CARD + 1];
        deals[NO_CARD] = vec![deal];
        Builder::new(s, Street::Turn, [1, 1], &deals).build()
    }

    #[test]
    fn a_turn_check_raise_makes_oop_the_aggressor() {
        let root = turn_tree(&turn_spot(""));
        // check, IP bets 5, OOP raises to 5 + 20 = 25, IP calls
        let raise = child(child(&root, 0), 1);
        assert_eq!(amounts(raise), vec![0.0, 5.0, 25.0]);
        let river = child(child(child(raise, 2), 1), 0);
        // OOP bet last, so the river lead uses bet: 50% of 60
        assert_eq!(amounts(river), vec![0.0, 30.0]);
    }

    #[test]
    fn ip_raises_a_donk_with_its_own_river_sizes() {
        let s = turn_spot(r#""river_ip":{"bet":[75],"raise":[50],"allin":false},"#);
        let root = turn_tree(&s);
        // check, IP bets 5, OOP calls; pot 20 on the river
        let donk = child(child(child(child(&root, 0), 1), 1), 0);
        assert_eq!(amounts(donk), vec![0.0, 5.0]);
        // IP faces the 5 donk: raise to 5 + 50% of 30 = 20
        assert_eq!(amounts(child(donk, 1)), vec![0.0, 5.0, 20.0]);
        // after an OOP river check, IP bets with river_ip: 75% of 20
        assert_eq!(amounts(child(donk, 0)), vec![0.0, 15.0]);
    }

    #[test]
    fn ip_falls_back_to_the_shared_river_menu() {
        let root = turn_tree(&turn_spot(""));
        let river = child(child(child(&root, 0), 0), 0);
        // check, check: no donk; IP's river bet comes from river, 50% of 10
        assert_eq!(amounts(river), vec![0.0, 5.0]);
        assert_eq!(amounts(child(river, 0)), vec![0.0, 5.0]);
    }

    #[test]
    fn raise_chips_raise_to_an_exact_amount() {
        let mut s = spot(10_000.0);
        s.river.bet = vec![50.0];
        s.river.raise = vec![300.0];
        s.river.raise_chips = vec![4.0, 15.0, 65.0];
        s.river.allin = false;
        let root = Builder::new(&s, Street::River, [1, 1], &[]).build();
        let Node::Decision { children, .. } = root else {
            unreachable!()
        };
        let Node::Decision { actions, .. } = &children[1] else {
            unreachable!()
        };
        // facing a bet of 5: the 300% raise to 65, then 15; 4 is below the bet
        // and 65 is a duplicate
        assert_eq!(
            actions.iter().map(|a| a.amount).collect::<Vec<_>>(),
            vec![0.0, 5.0, 65.0, 15.0]
        );
    }

    #[test]
    fn raise_chips_below_a_min_raise_are_dropped_unless_all_in() {
        let mut s = spot(100.0);
        s.river.bet = vec![150.0];
        s.river.raise = Vec::new();
        s.river.raise_chips = vec![19.8, 30.0];
        s.river.allin = false;
        let root = Builder::new(&s, Street::River, [1, 1], &[]).build();
        let Node::Decision { children, .. } = &root else {
            unreachable!()
        };
        // facing a bet of 15, a raise to 19.8 adds less than 15
        let Node::Decision { actions, .. } = &children[1] else {
            unreachable!()
        };
        assert_eq!(
            actions.iter().map(|a| a.amount).collect::<Vec<_>>(),
            vec![0.0, 15.0, 30.0]
        );
        // with 20 behind, 19.8 is an all-in and stays
        s.stack = 20.0;
        let root = Builder::new(&s, Street::River, [1, 1], &[]).build();
        let Node::Decision { children, .. } = &root else {
            unreachable!()
        };
        let Node::Decision { actions, .. } = &children[1] else {
            unreachable!()
        };
        assert_eq!(actions[2].kind, Kind::AllIn);
        assert_eq!(actions[2].amount, 20.0);
    }

    #[test]
    fn a_river_slot_is_the_same_either_way_round() {
        assert_eq!(river_slot(3, 9), river_slot(9, 3));
        assert_ne!(river_slot(3, 9), river_slot(3, 10));
        assert!(river_slot(0, 1) > NO_CARD && river_slot(50, 51) < SLOTS);
    }

    #[test]
    fn a_flop_spot_deals_a_turn_then_a_river_with_its_own_menus() {
        let s: Spot = serde_json::from_str(
            r#"{"board":"Ah Kd 7c","oop_range":"QQ","ip_range":"JJ","pot":10,"stack":1000,
                "flop":{"bet":[50],"allin":false},
                "flop_ip":{"bet":[100],"allin":false},
                "turn":{"bet":[50],"donk":[25],"allin":false},
                "river":{"bet":[50],"allin":false},
                "target_exploitability":0.1,"max_iterations":10}"#,
        )
        .unwrap();
        s.validate().unwrap();
        let card = |c: &str| crate::cards::parse_card(c).unwrap();
        let deal = |c: &str| Deal {
            card: card(c),
            mirrors: Vec::new(),
        };
        let mut deals = vec![Vec::new(); NO_CARD + 1];
        deals[NO_CARD] = vec![deal("2s")];
        deals[card("2s") as usize] = vec![deal("3h")];
        let root = Builder::new(&s, Street::Flop, [1, 1], &deals).build();
        assert_eq!(amounts(&root), vec![0.0, 5.0]);
        let ip = child(&root, 0);
        assert_eq!(amounts(ip), vec![0.0, 10.0]);
        // IP bets the flop, OOP calls: a turn chance node, then OOP donks
        let Node::Chance { cards, .. } = child(child(ip, 1), 1) else {
            unreachable!()
        };
        assert_eq!(*cards, 45.0);
        let turn = child(child(child(ip, 1), 1), 0);
        assert_eq!(amounts(turn), vec![0.0, 7.5]);
        // check, check on the turn: a river chance node on the turn and river slot
        let Node::Chance { cards, children, .. } = child(child(turn, 0), 0) else {
            unreachable!()
        };
        assert_eq!(*cards, 44.0);
        let Node::Decision { children, .. } = &children[0] else {
            unreachable!()
        };
        let Node::Decision { children, .. } = &children[0] else {
            unreachable!()
        };
        let Node::Showdown { board, .. } = &children[0] else {
            unreachable!()
        };
        assert_eq!(*board, river_slot(card("2s") as usize, card("3h")));
    }

    #[test]
    fn raise_multiples_scale_the_bet_faced() {
        let mut s = spot(10_000.0);
        s.raise_cap = 2;
        s.river.bet = vec![50.0];
        s.river.raise = Vec::new();
        s.river.raise_x = vec![2.5];
        s.river.allin = false;
        let root = Builder::new(&s, Street::River, [1, 1], &[]).build();
        let Node::Decision { children, .. } = root else {
            unreachable!()
        };
        // check, bet 5: IP raises to 12.5, then OOP re-raises to 31.25
        let Node::Decision {
            actions, children, ..
        } = &children[1]
        else {
            unreachable!()
        };
        assert_eq!(actions[2].amount, 12.5);
        let Node::Decision { actions, .. } = &children[2] else {
            unreachable!()
        };
        assert_eq!(actions[2].amount, 31.25);
    }

    #[test]
    fn geometric_bets_get_all_in_by_the_river() {
        let mut s = spot(40.0);
        s.river.bet = Vec::new();
        s.river.bet_geometric = true;
        s.river.allin = false;
        // one street left: the geometric bet is the whole stack
        let acts = root_actions(&s);
        assert_eq!(acts[1].kind, Kind::AllIn);
        assert_eq!(acts[1].amount, 40.0);
        // two streets with pot 10 and stack 40: (1 + 8)^(1/2) = 3, so a bet
        // of the pot each street, 10 then 30
        let mut t = s.clone();
        t.board = "Ah Kd 7c 2s".into();
        t.turn = Some(s.river.clone());
        let root = Builder::new(&t, Street::Turn, [1, 1], &no_deals()).build();
        assert_eq!(
            match root {
                Node::Decision { actions, .. } => actions[1].amount,
                _ => unreachable!(),
            },
            10.0
        );
    }

    #[test]
    fn raise_multiples_below_a_min_raise_are_dropped() {
        let mut s = spot(10_000.0);
        s.river.bet = vec![50.0];
        s.river.raise = Vec::new();
        s.river.raise_x = vec![1.5, 2.0];
        s.river.allin = false;
        let root = Builder::new(&s, Street::River, [1, 1], &[]).build();
        let Node::Decision { children, .. } = &root else {
            unreachable!()
        };
        // facing a bet of 5: 1.5x is a raise to 7.5, under the min-raise to 10
        let Node::Decision { actions, .. } = &children[1] else {
            unreachable!()
        };
        assert_eq!(
            actions.iter().map(|a| a.amount).collect::<Vec<_>>(),
            vec![0.0, 5.0, 10.0]
        );
    }

    #[test]
    fn geometric_bets_merge_with_equal_sizes_and_all_ins() {
        let mut s = spot(40.0);
        s.board = "Ah Kd 7c 2s".into();
        let mut turn = s.river.clone();
        turn.bet = vec![100.0];
        turn.bet_geometric = true;
        turn.allin = false;
        s.turn = Some(turn);
        // pot 10, stack 40: the geometric bet is the pot bet, offered once
        let root = Builder::new(&s, Street::Turn, [1, 1], &no_deals()).build();
        let Node::Decision { actions, .. } = &root else {
            unreachable!()
        };
        assert_eq!(
            actions.iter().map(|a| a.amount).collect::<Vec<_>>(),
            vec![0.0, 10.0]
        );
        // stack 12: the geometric bet of about 4.22 is over 30% of the stack,
        // so it becomes the all-in, which the menu offers too
        s.stack = 12.0;
        s.allin_threshold = 0.3;
        let turn = s.turn.as_mut().unwrap();
        turn.bet = Vec::new();
        turn.allin = true;
        let root = Builder::new(&s, Street::Turn, [1, 1], &no_deals()).build();
        let Node::Decision { actions, .. } = &root else {
            unreachable!()
        };
        assert_eq!(
            actions.iter().map(|a| (a.kind, a.amount)).collect::<Vec<_>>(),
            vec![(Kind::Check, 0.0), (Kind::AllIn, 12.0)]
        );
    }

    #[test]
    fn percent_raises_below_a_min_raise_are_dropped() {
        let mut s = spot(10_000.0);
        s.river.bet = vec![50.0];
        s.river.raise = vec![20.0, 25.0];
        s.river.allin = false;
        let root = Builder::new(&s, Street::River, [1, 1], &[]).build();
        let Node::Decision { children, .. } = &root else {
            unreachable!()
        };
        // facing a bet of 5 with 20 in the pot after calling: 20% adds 4, under
        // the min-raise; 25% adds 5 and raises to 10
        let Node::Decision { actions, .. } = &children[1] else {
            unreachable!()
        };
        assert_eq!(
            actions.iter().map(|a| a.amount).collect::<Vec<_>>(),
            vec![0.0, 5.0, 10.0]
        );
    }
}
