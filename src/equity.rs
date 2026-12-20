//! All-in equity before the flop for every pair of hole-card combos.
//!
//! The crate ships the table in `data/preflop_equity.bin`: one win count for
//! each ordered pair of combos, with pairs that differ only by a relabelling
//! of the suits stored once. [`build_table`] computes it from [`evaluate`].

use crate::cards::{rank, suit, Card};
use crate::eval::evaluate;
use rayon::prelude::*;
use std::sync::OnceLock;

/// Two-card combos in a deck.
pub const COMBOS: usize = 1326;

/// Five-card boards that can run out against two hands.
pub const BOARDS: u32 = 1_712_304;

const NO_CLASS: u32 = u32::MAX;
const DEAD: u32 = u32::MAX;

static BYTES: &[u8] = include_bytes!("../data/preflop_equity.bin");

/// A combo's index from 0 to 1325, whichever order its cards come in.
pub fn combo_index(a: Card, b: Card) -> usize {
    let (lo, hi) = (a.min(b) as usize, a.max(b) as usize);
    hi * (hi - 1) / 2 + lo
}

const CARDS: [[Card; 2]; COMBOS] = {
    let mut cards = [[0; 2]; COMBOS];
    let mut hi = 1;
    while hi < 52 {
        let mut lo = 0;
        while lo < hi {
            cards[hi * (hi - 1) / 2 + lo] = [hi as Card, lo as Card];
            lo += 1;
        }
        hi += 1;
    }
    cards
};

/// The cards of a combo index, higher card first.
pub fn combo_cards(index: usize) -> [Card; 2] {
    CARDS[index]
}

fn overlap(h: usize, g: usize) -> bool {
    let (a, b) = (combo_cards(h), combo_cards(g));
    a[0] == b[0] || a[0] == b[1] || a[1] == b[0] || a[1] == b[1]
}

/// The 24 ways to relabel the suits.
fn suit_maps() -> Vec<[u8; 4]> {
    let mut maps = Vec::new();
    for a in 0..4u8 {
        for b in 0..4u8 {
            for c in 0..4u8 {
                for d in 0..4u8 {
                    if a != b && a != c && a != d && b != c && b != d && c != d {
                        maps.push([a, b, c, d]);
                    }
                }
            }
        }
    }
    maps
}

fn relabel(card: Card, map: &[u8; 4]) -> Card {
    rank(card) * 4 + map[suit(card) as usize]
}

/// Each combo's index under each suit relabelling.
fn combo_maps() -> Vec<Vec<u16>> {
    suit_maps()
        .iter()
        .map(|map| {
            (0..COMBOS)
                .map(|i| {
                    let [a, b] = combo_cards(i);
                    combo_index(relabel(a, map), relabel(b, map)) as u16
                })
                .collect()
        })
        .collect()
}

/// The class of every ordered pair of combos, and the number of classes.
/// Pairs that share a card have no class.
fn classes() -> (Vec<u32>, usize) {
    let maps = combo_maps();
    let mut class = vec![NO_CLASS; COMBOS * COMBOS];
    let mut count = 0;
    for h in 0..COMBOS {
        for g in 0..COMBOS {
            if overlap(h, g) {
                continue;
            }
            let first = maps
                .iter()
                .map(|m| m[h] as usize * COMBOS + m[g] as usize)
                .min()
                .unwrap_or(0);
            if first == h * COMBOS + g {
                class[first] = count as u32;
                count += 1;
            } else {
                class[h * COMBOS + g] = class[first];
            }
        }
    }
    (class, count)
}

/// One board from each set of boards that are the same up to a relabelling
/// of the suits, with the size of its set.
fn boards() -> Vec<([Card; 5], u32)> {
    let maps = suit_maps();
    let mut out = Vec::new();
    for a in 0..52u8 {
        for b in a + 1..52 {
            for c in b + 1..52 {
                for d in c + 1..52 {
                    for e in d + 1..52 {
                        let board = [a, b, c, d, e];
                        let mut same = 0;
                        let mut first = true;
                        for map in &maps {
                            let mut other = board.map(|card| relabel(card, map));
                            other.sort_unstable();
                            if other < board {
                                first = false;
                                break;
                            }
                            same += (other == board) as u32;
                        }
                        if first {
                            out.push((board, 24 / same));
                        }
                    }
                }
            }
        }
    }
    out
}

/// Adds `weight` to `wins[h][g]` for every pair of combos where `h` beats
/// `g` on the board.
fn count_board(board: &[Card; 5], weight: u32, wins: &mut [u32]) {
    let mut strength = [DEAD; COMBOS];
    let mut cards = [0; 7];
    cards[..5].copy_from_slice(board);
    for (i, s) in strength.iter_mut().enumerate() {
        let [a, b] = combo_cards(i);
        if !board.contains(&a) && !board.contains(&b) {
            cards[5] = a;
            cards[6] = b;
            *s = evaluate(&cards);
        }
    }
    for (row, &mine) in wins.as_chunks_mut::<COMBOS>().0.iter_mut().zip(&strength) {
        if mine == DEAD {
            continue;
        }
        for (count, &theirs) in row.iter_mut().zip(&strength) {
            *count += weight * (mine > theirs) as u32;
        }
    }
}

/// How many boards each combo wins on against each other combo, as a
/// `COMBOS` by `COMBOS` matrix. Runs on the current rayon pool.
fn count_wins() -> Vec<u32> {
    let boards = boards();
    let zero = || vec![0u32; COMBOS * COMBOS];
    let add = |mut a: Vec<u32>, b: Vec<u32>| {
        a.iter_mut().zip(&b).for_each(|(x, y)| *x += y);
        a
    };
    let chunk = boards.len().div_ceil(64);
    // per representative board, weighted by how many boards it stands for
    let partial = boards
        .par_chunks(chunk)
        .map(|part| {
            let mut wins = zero();
            for (board, weight) in part {
                count_board(board, *weight, &mut wins);
            }
            wins
        })
        .reduce(zero, add);
    // a pair's count over all boards is its count over the representatives,
    // summed over every relabelling of the pair
    let maps = combo_maps();
    let mut wins = zero();
    wins.par_chunks_mut(COMBOS).enumerate().for_each(|(h, row)| {
        for (g, count) in row.iter_mut().enumerate() {
            let sum: u32 = maps
                .iter()
                .map(|m| partial[m[h] as usize * COMBOS + m[g] as usize])
                .sum();
            *count = sum / 24;
        }
    });
    wins
}

/// Computes the bytes of `data/preflop_equity.bin`: a little-endian `u32`
/// win count for each class of ordered pairs. Takes about a minute on two
/// threads and runs on the current rayon pool.
pub fn build_table() -> Vec<u8> {
    let wins = count_wins();
    let (class, count) = classes();
    let mut table = vec![0u32; count];
    for (pair, &c) in class.iter().enumerate() {
        if c != NO_CLASS {
            table[c as usize] = wins[pair];
        }
    }
    table.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// The shipped table, expanded to every ordered pair of combos.
pub struct Equities {
    wins: Vec<u32>,
    class: Vec<u32>,
    equity: Vec<f32>,
}

impl Equities {
    /// Boards out of [`BOARDS`] on which combo `h` beats combo `g`, or `None`
    /// when they share a card.
    pub fn wins(&self, h: usize, g: usize) -> Option<u32> {
        match self.class[h * COMBOS + g] {
            NO_CLASS => None,
            c => Some(self.wins[c as usize]),
        }
    }

    /// The share of the pot combo `h` gets all in against combo `g`, with
    /// ties split. Zero when they share a card.
    pub fn equity(&self, h: usize, g: usize) -> f32 {
        self.equity[h * COMBOS + g]
    }

    /// Combo `h`'s equity against every combo, by combo index.
    pub fn row(&self, h: usize) -> &[f32] {
        &self.equity[h * COMBOS..(h + 1) * COMBOS]
    }
}

/// The equity table, expanded on first use.
pub fn equities() -> &'static Equities {
    static TABLE: OnceLock<Equities> = OnceLock::new();
    TABLE.get_or_init(|| {
        let (class, count) = classes();
        assert_eq!(
            BYTES.len(),
            count * 4,
            "data/preflop_equity.bin is the wrong size"
        );
        let wins: Vec<u32> = BYTES
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect();
        let mut equity = vec![0.0f32; COMBOS * COMBOS];
        for h in 0..COMBOS {
            for g in 0..COMBOS {
                let (won, lost) = (class[h * COMBOS + g], class[g * COMBOS + h]);
                if won != NO_CLASS {
                    let ahead = wins[won as usize] as f64 - wins[lost as usize] as f64;
                    equity[h * COMBOS + g] = (0.5 + ahead / (2.0 * BOARDS as f64)) as f32;
                }
            }
        }
        Equities { wins, class, equity }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::parse_card;

    fn combo(text: &str) -> usize {
        combo_index(parse_card(&text[0..2]).unwrap(), parse_card(&text[2..4]).unwrap())
    }

    /// Wins for `h` and for `g` over every board, straight from the evaluator.
    fn enumerate(h: usize, g: usize) -> (u32, u32) {
        let hole = [combo_cards(h), combo_cards(g)];
        let live: Vec<Card> = (0..52)
            .filter(|c| !hole[0].contains(c) && !hole[1].contains(c))
            .collect();
        let (mut won, mut lost) = (0, 0);
        for a in 0..live.len() {
            for b in a + 1..live.len() {
                for c in b + 1..live.len() {
                    for d in c + 1..live.len() {
                        for e in d + 1..live.len() {
                            let board = [live[a], live[b], live[c], live[d], live[e]];
                            let score = |hand: [Card; 2]| {
                                evaluate(&[
                                    board[0], board[1], board[2], board[3], board[4], hand[0], hand[1],
                                ])
                            };
                            let (x, y) = (score(hole[0]), score(hole[1]));
                            won += (x > y) as u32;
                            lost += (y > x) as u32;
                        }
                    }
                }
            }
        }
        (won, lost)
    }

    #[test]
    fn indexes_every_combo_once() {
        let mut seen = vec![false; COMBOS];
        for a in 0..52u8 {
            for b in 0..a {
                let i = combo_index(a, b);
                assert_eq!(combo_index(b, a), i);
                assert_eq!(combo_cards(i), [a, b]);
                assert!(!seen[i]);
                seen[i] = true;
            }
        }
    }

    #[test]
    fn stores_each_matchup_once() {
        assert_eq!(classes().1, 93_769);
        assert_eq!(BYTES.len(), 93_769 * 4);
    }

    #[test]
    fn has_one_board_per_suit_relabelling() {
        let boards = boards();
        assert_eq!(boards.len(), 134_459);
        assert_eq!(boards.iter().map(|b| b.1).sum::<u32>(), 2_598_960);
    }

    #[test]
    fn matches_the_evaluator_on_sample_matchups() {
        let table = equities();
        let matchups = [
            ("AsAh", "KsKh"),
            ("AsAh", "KdKc"),
            ("AhKh", "QsQd"),
            ("AsKd", "QsQd"),
            ("7d2c", "KsKh"),
            ("JhTh", "AsAd"),
            ("9s8s", "9d8d"),
            ("AcKc", "AdKs"),
            ("5h5d", "AhKd"),
            ("3c2d", "3s2h"),
        ];
        for (a, b) in matchups {
            let (h, g) = (combo(a), combo(b));
            let (won, lost) = enumerate(h, g);
            assert_eq!(table.wins(h, g), Some(won), "{a} vs {b}");
            assert_eq!(table.wins(g, h), Some(lost), "{b} vs {a}");
            let want = (won as f64 + (BOARDS - won - lost) as f64 / 2.0) / BOARDS as f64;
            assert!((table.equity(h, g) as f64 - want).abs() < 1e-6);
        }
    }

    #[test]
    fn equities_of_a_matchup_add_to_one() {
        let table = equities();
        for h in (0..COMBOS).step_by(7) {
            for g in 0..COMBOS {
                let sum = table.equity(h, g) + table.equity(g, h);
                if overlap(h, g) {
                    assert_eq!(table.wins(h, g), None);
                    assert_eq!(sum, 0.0);
                } else {
                    assert!(table.wins(h, g).unwrap() + table.wins(g, h).unwrap() <= BOARDS);
                    assert!((sum - 1.0).abs() < 1e-6);
                }
            }
        }
    }

    #[test]
    fn ranks_the_familiar_matchups() {
        let table = equities();
        let eq = |a, b| table.equity(combo(a), combo(b));
        // aces are about a 4 to 1 favourite over kings
        assert!((eq("AsAh", "KdKc") - 0.81).abs() < 0.01, "{}", eq("AsAh", "KdKc"));
        // a pair against two overcards is close to even
        assert!((eq("AhKh", "QsQd") - 0.46).abs() < 0.01, "{}", eq("AhKh", "QsQd"));
        assert!((eq("AsKs", "AhKh") - 0.5).abs() < 1e-6);
    }

    /// Rebuilds the whole table from the evaluator.
    #[test]
    #[ignore]
    fn shipped_table_matches_a_rebuild() {
        assert!(build_table() == BYTES);
    }
}
