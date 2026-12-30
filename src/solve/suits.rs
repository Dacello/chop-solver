//! Suit swaps that leave a board and both ranges as they are, and the cards
//! dealt once cards that play alike share a subtree.

use crate::cards::Card;
use crate::range::Combo;
use crate::tree::Deal;

/// `card` with suits `x` and `y` swapped.
fn swap_suits(card: Card, x: u8, y: u8) -> Card {
    match card & 3 {
        s if s == x => card - x + y,
        s if s == y => card - y + x,
        _ => card,
    }
}

/// Where a swap of suits `x` and `y` sends each combo, if it leaves the
/// range as it is.
pub(super) fn swapped(combos: &[Combo], x: u8, y: u8) -> Option<Vec<u16>> {
    let to = |c: &Combo| {
        let [a, b] = c.cards.map(|card| swap_suits(card, x, y));
        combos
            .iter()
            .position(|o| o.holds(a) && o.holds(b) && o.weight == c.weight)
            .map(|i| i as u16)
    };
    combos.iter().map(to).collect()
}

/// The suit swaps that leave the spot's board and both ranges as they are.
pub(super) struct SuitSwaps {
    /// Each swap's two suits, lower first.
    pub(super) pairs: Vec<(u8, u8)>,
    /// For each swap and player, the combo each of its combos becomes.
    pub(super) swaps: Vec<[Vec<u16>; 2]>,
}

impl SuitSwaps {
    /// Leaves out the swaps `keep` is false for.
    pub(super) fn retain(&mut self, keep: impl Fn(u8, u8) -> bool) {
        let kept: Vec<bool> = self.pairs.iter().map(|&(x, y)| keep(x, y)).collect();
        let mut pairs = kept.iter();
        self.pairs.retain(|_| *pairs.next().expect("a flag per swap"));
        let mut swaps = kept.iter();
        self.swaps.retain(|_| *swaps.next().expect("a flag per swap"));
    }
}

fn keeps_board(board: &[Card], x: u8, y: u8) -> bool {
    board.iter().all(|&b| board.contains(&swap_suits(b, x, y)))
}

pub(super) fn suit_swaps(board: &[Card], combos: &[Vec<Combo>; 2], enabled: bool) -> SuitSwaps {
    let mut out = SuitSwaps {
        pairs: Vec::new(),
        swaps: Vec::new(),
    };
    if !enabled {
        return out;
    }
    for y in 1..4u8 {
        for x in 0..y {
            if !keeps_board(board, x, y) {
                continue;
            }
            if let (Some(oop), Some(ip)) = (swapped(&combos[0], x, y), swapped(&combos[1], x, y)) {
                out.pairs.push((x, y));
                out.swaps.push([oop, ip]);
            }
        }
    }
    out
}

/// For each suit, the lowest suit it can swap with on `board` and that
/// swap's index.
pub(super) fn plays_as(board: &[Card], swaps: &SuitSwaps) -> [(u8, usize); 4] {
    let mut out = [(0, 0), (1, 0), (2, 0), (3, 0)];
    for y in 1..4u8 {
        for x in 0..y {
            let found = swaps.pairs.iter().position(|&p| p == (x, y));
            if let Some(i) = found.filter(|_| keeps_board(board, x, y)) {
                out[y as usize] = (x, i);
                break;
            }
        }
    }
    out
}

/// The cards dealt to `board`: one per card that plays alike under the
/// suit swaps, carrying the cards it stands for.
pub(super) fn deals(board: &[Card], plays_as: &[(u8, usize); 4]) -> Vec<Deal> {
    let mut deals: Vec<Deal> = Vec::new();
    for card in (0..52).filter(|c| !board.contains(c)) {
        let (suit, swap) = plays_as[card as usize & 3];
        let shown = card - (card & 3) + suit;
        match deals.iter_mut().find(|d| shown != card && d.card == shown) {
            Some(deal) => deal.mirrors.push((card, swap)),
            None => deals.push(Deal {
                card,
                mirrors: Vec::new(),
            }),
        }
    }
    deals
}
