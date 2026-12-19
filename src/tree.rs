//! The game tree for a spot: who acts, what they can do, and what each line
//! costs. Amounts are exact; nothing is rounded to whole chips.

use crate::cards::Card;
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

/// Board slot of a terminal: `NO_CARD` for the spot's own board, otherwise
/// the river card dealt in the tree.
pub const NO_CARD: usize = 52;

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
        player: usize,
        actions: Vec<Action>,
        children: Vec<Node>,
        /// Regrets and strategy sums, action-major: `[action * combos + combo]`.
        regret: Vec<f32>,
        sum: Vec<f32>,
    },
    Chance {
        deals: Vec<Deal>,
        children: Vec<Node>,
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
    river: bool,
    board: usize,
    street: [f32; 2],
    total: [f32; 2],
    player: usize,
    raises: u32,
}

pub struct Builder<'a> {
    spot: &'a Spot,
    river: bool,
    combos: [usize; 2],
    /// River cards a turn spot deals.
    deals: Vec<Deal>,
    pub nodes: usize,
    /// Regret and strategy-sum entries allocated so far.
    cells: usize,
    max_cells: usize,
    /// Set once the tree outgrows its node or memory budget; building then
    /// stops adding decisions.
    pub over_budget: bool,
}

/// Nodes a tree may have, whatever its memory.
const MAX_NODES: usize = 500_000;

const SAME: f32 = 1e-3;

impl<'a> Builder<'a> {
    /// `river` says whether the spot starts on the river; `deals` are the
    /// river cards a turn spot deals.
    pub fn new(spot: &'a Spot, river: bool, combos: [usize; 2], deals: Vec<Deal>) -> Self {
        Builder {
            spot,
            river,
            combos,
            deals,
            nodes: 0,
            cells: 0,
            // regrets and strategy sums are two f32 per cell
            max_cells: spot.max_memory_mb.saturating_mul(1 << 20) / 8,
            over_budget: false,
        }
    }

    pub fn build(&mut self) -> Node {
        self.decision(State {
            river: self.river,
            board: NO_CARD,
            street: [0.0; 2],
            total: [0.0; 2],
            player: 0,
            raises: 0,
        })
    }

    fn menu(&self, river: bool) -> &Menu {
        if river {
            &self.spot.river
        } else {
            self.spot.turn.as_ref().expect("a turn spot needs a turn menu")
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
        let menu = self.menu(s.river);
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
                for pct in &menu.bet {
                    push(&mut out, Kind::Bet, pct / 100.0 * pot);
                }
                for chips in &menu.bet_chips {
                    push(&mut out, Kind::Bet, *chips);
                }
                if menu.bet_geometric {
                    let streets = if s.river { 1.0 } else { 2.0 };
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
                for pct in &menu.raise {
                    push(&mut out, Kind::Raise, facing + pct / 100.0 * after_call);
                }
                let threshold = self.spot.allin_threshold * behind;
                let multiples = menu.raise_x.iter().map(|x| x * s.street[o]);
                for to in multiples.chain(menu.raise_chips.iter().copied()) {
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

    fn decision(&mut self, s: State) -> Node {
        self.nodes += 1;
        let actions = self.actions(&s);
        self.cells += actions.len() * self.combos[s.player];
        if self.over_budget || self.nodes > MAX_NODES || self.cells > self.max_cells {
            self.over_budget = true;
            return Node::Showdown {
                total: s.total,
                board: s.board,
            };
        }
        let children = actions.iter().map(|a| self.child(&s, a)).collect();
        let size = actions.len() * self.combos[s.player];
        Node::Decision {
            player: s.player,
            actions,
            children,
            regret: vec![0.0; size],
            sum: vec![0.0; size],
        }
    }

    fn child(&mut self, s: &State, a: &Action) -> Node {
        let p = s.player;
        let o = 1 - p;
        let mut next = s.clone();
        let added = a.amount - s.street[p];
        next.street[p] = a.amount;
        next.total[p] += added;
        match a.kind {
            Kind::Fold => {
                self.nodes += 1;
                Node::Fold {
                    folder: p,
                    total: s.total,
                    board: s.board,
                }
            }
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
                next.player = o;
                self.decision(next)
            }
        }
    }

    fn end_street(&mut self, s: State) -> Node {
        self.nodes += 1;
        if s.river {
            return Node::Showdown {
                total: s.total,
                board: s.board,
            };
        }
        let deals = self.deals.clone();
        let all_in = self.behind(&s, 0) <= SAME || self.behind(&s, 1) <= SAME;
        let children = deals
            .iter()
            .map(|deal| {
                let c = deal.card;
                if all_in {
                    self.nodes += 1;
                    Node::Showdown {
                        total: s.total,
                        board: c as usize,
                    }
                } else {
                    self.decision(State {
                        river: true,
                        board: c as usize,
                        street: [0.0; 2],
                        total: s.total,
                        player: 0,
                        raises: 0,
                    })
                }
            })
            .collect();
        Node::Chance { deals, children }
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
        match Builder::new(s, true, [1, 1], Vec::new()).build() {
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
        let root = Builder::new(&s, true, [1, 1], Vec::new()).build();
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

    #[test]
    fn raise_chips_raise_to_an_exact_amount() {
        let mut s = spot(10_000.0);
        s.river.bet = vec![50.0];
        s.river.raise = vec![300.0];
        s.river.raise_chips = vec![4.0, 15.0, 65.0];
        s.river.allin = false;
        let root = Builder::new(&s, true, [1, 1], Vec::new()).build();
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
        let root = Builder::new(&s, true, [1, 1], Vec::new()).build();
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
        let root = Builder::new(&s, true, [1, 1], Vec::new()).build();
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
    fn raise_multiples_scale_the_bet_faced() {
        let mut s = spot(10_000.0);
        s.raise_cap = 2;
        s.river.bet = vec![50.0];
        s.river.raise = Vec::new();
        s.river.raise_x = vec![2.5];
        s.river.allin = false;
        let root = Builder::new(&s, true, [1, 1], Vec::new()).build();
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
        let root = Builder::new(&t, false, [1, 1], Vec::new()).build();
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
        let root = Builder::new(&s, true, [1, 1], Vec::new()).build();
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
        let root = Builder::new(&s, false, [1, 1], Vec::new()).build();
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
        let root = Builder::new(&s, false, [1, 1], Vec::new()).build();
        let Node::Decision { actions, .. } = &root else {
            unreachable!()
        };
        assert_eq!(
            actions.iter().map(|a| (a.kind, a.amount)).collect::<Vec<_>>(),
            vec![(Kind::Check, 0.0), (Kind::AllIn, 12.0)]
        );
    }
}
