//! Locks: one player's play fixed for some hands at one decision.

use crate::cards::{parse_card, Card};
use crate::range::{parse_range, Combo};
use crate::solve::pick;
use crate::spot::Spot;
use crate::tree::Action;

/// One step of a lock's line.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Step {
    /// An action, as written.
    Act(String),
    /// A card dealt.
    Card(Card),
    /// Whichever card is dealt.
    AnyCard,
}

/// A lock as read from the spot, before the tree says which decisions it
/// names.
#[derive(Debug, Clone)]
pub(crate) struct Spec {
    pub(crate) steps: Vec<Step>,
    /// The hands covered, each with its lower card first. `None` covers
    /// every hand.
    hands: Option<Vec<[Card; 2]>>,
    /// Each action named, as written, with its share.
    strategy: Vec<(String, f32)>,
}

/// A lock on its way down the tree: which lock, and the step of its line it
/// has reached.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Live {
    pub(crate) lock: u32,
    pub(crate) at: u32,
}

/// The locked play at one decision.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Locked {
    /// Whether each of the player's combos is locked here.
    on: Vec<bool>,
    /// The locked combos' strategy, action-major like a node's cells.
    strategy: Vec<f32>,
}

fn pair(a: Card, b: Card) -> [Card; 2] {
    [a.min(b), a.max(b)]
}

/// `card` with suits `x` and `y` swapped.
fn swap_suits(card: Card, x: u8, y: u8) -> Card {
    match card & 3 {
        s if s == x => card - x + y,
        s if s == y => card - y + x,
        _ => card,
    }
}

/// Reads the spot's locks. `Spot::validate` has checked their sizes and
/// frequencies.
pub(crate) fn parse(spot: &Spot, board: &[Card]) -> Result<Vec<Spec>, String> {
    let one = |lock: &crate::spot::Lock| -> Result<Spec, String> {
        let mut steps = Vec::with_capacity(lock.line.len());
        for step in &lock.line {
            let text = step.trim();
            steps.push(match parse_card(text) {
                _ if text == "*" => Step::AnyCard,
                Ok(card) if board.contains(&card) => {
                    return Err(format!("{text} in its line is already on the board"));
                }
                Ok(card) => Step::Card(card),
                Err(_) => Step::Act(step.clone()),
            });
        }
        let hands = match &lock.hands {
            None => None,
            Some(text) if text.contains(':') => return Err("hands take no weights".into()),
            Some(text) => {
                let combos = parse_range(text, board)?;
                if combos.is_empty() {
                    return Err("hands names no hand the board allows".into());
                }
                Some(combos.iter().map(|c| pair(c.cards[0], c.cards[1])).collect())
            }
        };
        let total: f32 = lock.strategy.values().sum();
        let strategy = lock
            .strategy
            .iter()
            .map(|(token, share)| (token.clone(), share / total))
            .collect();
        Ok(Spec {
            steps,
            hands,
            strategy,
        })
    };
    spot.locks
        .iter()
        .enumerate()
        .map(|(i, lock)| one(lock).map_err(|e| named(i, &e)))
        .collect()
}

/// An error about lock `i`, counted from one as a reader would.
pub(crate) fn named(i: usize, error: &str) -> String {
    format!("lock {}: {error}", i + 1)
}

/// Whether a swap of suits `x` and `y` leaves every lock as it is: its hands
/// map onto themselves and every card in its line stays the same card.
pub(crate) fn keeps(specs: &[Spec], x: u8, y: u8) -> bool {
    let swap = |card: Card| swap_suits(card, x, y);
    specs.iter().all(|spec| {
        let cards = spec
            .steps
            .iter()
            .all(|step| !matches!(step, Step::Card(c) if swap(*c) != *c));
        let hands = spec.hands.as_ref().is_none_or(|hands| {
            hands
                .iter()
                .all(|&[a, b]| hands.contains(&pair(swap(a), swap(b))))
        });
        cards && hands
    })
}

impl Spec {
    fn covers(&self, combo: &Combo) -> bool {
        self.hands
            .as_ref()
            .is_none_or(|hands| hands.contains(&pair(combo.cards[0], combo.cards[1])))
    }
}

impl Locked {
    /// The locked play where locks `which`, in the order given, end at a
    /// decision with `actions` for a player holding `combos`. A later lock
    /// overrides an earlier one for the hands they share.
    pub(crate) fn at(
        specs: &[Spec],
        which: &[u32],
        actions: &[Action],
        combos: &[Combo],
    ) -> Result<Locked, String> {
        let (a, m) = (actions.len(), combos.len());
        let mut locked = Locked {
            on: vec![false; m],
            strategy: vec![0.0; a * m],
        };
        for &i in which {
            let spec = &specs[i as usize];
            let mut shares: Vec<Option<f32>> = vec![None; a];
            for (token, share) in &spec.strategy {
                let k = pick(actions, token).map_err(|e| named(i as usize, &format!("strategy: {e}")))?;
                if shares[k].replace(*share).is_some() {
                    return Err(named(
                        i as usize,
                        &format!("strategy: {token:?} picks an action another key already has"),
                    ));
                }
            }
            let mut covered = false;
            for (h, combo) in combos.iter().enumerate() {
                if spec.covers(combo) {
                    covered = true;
                    locked.on[h] = true;
                    for (k, share) in shares.iter().enumerate() {
                        locked.strategy[k * m + h] = share.unwrap_or(0.0);
                    }
                }
            }
            if !covered {
                return Err(named(i as usize, "none of its hands are in the player's range"));
            }
        }
        Ok(locked)
    }

    /// Bytes the table takes.
    pub(crate) fn bytes(&self) -> usize {
        size_of::<Locked>() + self.on.len() + self.strategy.len() * size_of::<f32>()
    }

    /// Overwrites the locked combos' part of strategy `s`.
    pub(crate) fn apply(&self, s: &mut [f32]) {
        let m = self.on.len().max(1);
        for (row, fixed) in s.chunks_mut(m).zip(self.strategy.chunks(m)) {
            for ((o, &f), &on) in row.iter_mut().zip(fixed).zip(&self.on) {
                if on {
                    *o = f;
                }
            }
        }
    }

    /// Whether combo `h` is locked.
    #[inline(always)]
    pub(crate) fn holds(&self, h: usize) -> bool {
        self.on[h]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::parse_board;

    fn specs(locks: &str) -> Result<Vec<Spec>, String> {
        let spot: Spot = serde_json::from_str(&format!(
            r#"{{"board":"Ah Kd 7c 2s","oop_range":"QQ","ip_range":"JJ","pot":10,"stack":100,
                "turn":{{"bet":[50]}},"river":{{"bet":[50]}},
                "target_exploitability":0.1,"max_iterations":10,"locks":{locks}}}"#
        ))
        .unwrap();
        parse(&spot, &parse_board(&spot.board).unwrap())
    }

    #[test]
    fn reads_actions_cards_and_any_card() {
        let read = specs(r#"[{"line":["check","Check","3h","*","bet:5"],"strategy":{"fold":1}}]"#).unwrap();
        assert_eq!(
            read[0].steps,
            vec![
                Step::Act("check".into()),
                Step::Act("Check".into()),
                Step::Card(parse_card("3h").unwrap()),
                Step::AnyCard,
                Step::Act("bet:5".into()),
            ]
        );
    }

    #[test]
    fn rejects_board_cards_weights_and_dead_hands() {
        let err = |locks: &str| specs(locks).unwrap_err();
        assert!(err(r#"[{"line":["Ah"],"strategy":{"fold":1}}]"#).contains("on the board"));
        assert!(err(r#"[{"line":[],"hands":"QQ:0.5","strategy":{"check":1}}]"#).contains("no weights"));
        assert!(err(r#"[{"line":[],"hands":"AhQh","strategy":{"check":1}}]"#).contains("no hand"));
        assert!(err(r#"[{"line":[],"hands":"QQx","strategy":{"check":1}}]"#).starts_with("lock 1:"));
    }

    #[test]
    fn strategies_are_normalized() {
        let read = specs(r#"[{"line":[],"strategy":{"check":0.25,"bet:5":0.7505}}]"#).unwrap();
        let total: f32 = read[0].strategy.iter().map(|s| s.1).sum();
        assert!((total - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_swap_is_kept_only_if_it_leaves_the_locks_alone() {
        // suits: c 0, d 1, h 2, s 3
        let whole = specs(r#"[{"line":["check","check","*"],"strategy":{"check":1}}]"#).unwrap();
        assert!(keeps(&whole, 2, 3));
        let class = specs(r#"[{"line":[],"hands":"QQ","strategy":{"check":1}}]"#).unwrap();
        assert!(keeps(&class, 2, 3));
        let one = specs(r#"[{"line":[],"hands":"QhQc","strategy":{"check":1}}]"#).unwrap();
        assert!(!keeps(&one, 2, 3));
        assert!(keeps(&one, 1, 3));
        let both = specs(r#"[{"line":[],"hands":"QhQc,QsQc","strategy":{"check":1}}]"#).unwrap();
        assert!(keeps(&both, 2, 3));
        let card = specs(r#"[{"line":["check","check","3h"],"strategy":{"check":1}}]"#).unwrap();
        assert!(!keeps(&card, 2, 3));
        assert!(keeps(&card, 0, 1));
    }
}
