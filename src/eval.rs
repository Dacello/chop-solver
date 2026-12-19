//! Hand strength for five to seven cards. A higher number is a better hand;
//! equal numbers tie.

use crate::cards::{rank, suit, Card};

fn straight_high(mask: u32) -> Option<u32> {
    (4..=12).rev().find(|&hi| (mask >> (hi - 4)) & 0x1F == 0x1F).or(
        // the wheel: A-2-3-4-5
        if mask & 0x100F == 0x100F { Some(3) } else { None },
    )
}

/// The top `k` ranks in `mask`, packed four bits each, highest first.
fn top_ranks(mask: u32, k: u32) -> u32 {
    let mut packed = 0;
    let mut got = 0;
    for r in (0..13).rev() {
        if got == k {
            break;
        }
        if mask & (1 << r) != 0 {
            packed = (packed << 4) | r;
            got += 1;
        }
    }
    packed << (4 * (k - got))
}

pub fn evaluate(cards: &[Card]) -> u32 {
    let mut counts = [0u8; 13];
    let mut suit_counts = [0u8; 4];
    let mut suit_masks = [0u32; 4];
    let mut ranks = 0u32;
    for &c in cards {
        let (r, s) = (rank(c) as usize, suit(c) as usize);
        counts[r] += 1;
        suit_counts[s] += 1;
        suit_masks[s] |= 1 << r;
        ranks |= 1 << r;
    }
    let flush = (0..4).find(|&s| suit_counts[s] >= 5);
    if let Some(s) = flush {
        if let Some(hi) = straight_high(suit_masks[s]) {
            return (8 << 20) | hi;
        }
    }
    let (mut quad, mut trips, mut pairs) = (None, Vec::new(), Vec::new());
    for r in (0..13u32).rev() {
        match counts[r as usize] {
            4 => quad = quad.or(Some(r)),
            3 => trips.push(r),
            2 => pairs.push(r),
            _ => {}
        }
    }
    if let Some(q) = quad {
        return (7 << 20) | (q << 16) | (top_ranks(ranks & !(1 << q), 1) << 12);
    }
    if let Some(&t) = trips.first() {
        let pair = trips
            .get(1)
            .copied()
            .into_iter()
            .chain(pairs.first().copied())
            .max();
        if let Some(p) = pair {
            return (6 << 20) | (t << 16) | (p << 12);
        }
    }
    if let Some(s) = flush {
        return (5 << 20) | top_ranks(suit_masks[s], 5);
    }
    if let Some(hi) = straight_high(ranks) {
        return (4 << 20) | hi;
    }
    if let Some(&t) = trips.first() {
        return (3 << 20) | (t << 16) | (top_ranks(ranks & !(1 << t), 2) << 8);
    }
    if pairs.len() >= 2 {
        let (a, b) = (pairs[0], pairs[1]);
        return (2 << 20) | (a << 16) | (b << 12) | (top_ranks(ranks & !(1 << a) & !(1 << b), 1) << 8);
    }
    if let Some(&p) = pairs.first() {
        return (1 << 20) | (p << 16) | (top_ranks(ranks & !(1 << p), 3) << 4);
    }
    top_ranks(ranks, 5)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::parse_board;

    fn eval(text: &str) -> u32 {
        evaluate(&parse_board(text).unwrap())
    }

    /// An independent five-card scorer: category from rank counts, then kickers
    /// ordered by count and rank.
    fn naive5(cards: &[Card]) -> (u8, Vec<u8>) {
        let mut counts = [0u8; 13];
        for &c in cards {
            counts[rank(c) as usize] += 1;
        }
        let mut groups: Vec<(u8, u8)> = (0..13u8)
            .filter(|&r| counts[r as usize] > 0)
            .map(|r| (counts[r as usize], r))
            .collect();
        groups.sort_by(|a, b| b.cmp(a));
        let flush = cards.iter().all(|&c| suit(c) == suit(cards[0]));
        let mut rs: Vec<u8> = groups.iter().map(|g| g.1).collect();
        let straight = groups.len() == 5 && (rs[0] - rs[4] == 4 || rs == [12, 3, 2, 1, 0]);
        if straight && rs[0] == 12 && rs[1] == 3 {
            rs = vec![3];
        }
        let shape: Vec<u8> = groups.iter().map(|g| g.0).collect();
        let cat = match (straight, flush, shape.as_slice()) {
            (true, true, _) => 8,
            (_, _, [4, 1]) => 7,
            (_, _, [3, 2]) => 6,
            (_, true, _) => 5,
            (true, _, _) => 4,
            (_, _, [3, 1, 1]) => 3,
            (_, _, [2, 2, 1]) => 2,
            (_, _, [2, 1, 1, 1]) => 1,
            _ => 0,
        };
        if straight {
            rs.truncate(1);
        }
        (cat, rs)
    }

    fn naive7(cards: &[Card]) -> (u8, Vec<u8>) {
        let mut best = (0, vec![]);
        for skip_a in 0..7 {
            for skip_b in skip_a + 1..7 {
                let five: Vec<Card> = (0..7)
                    .filter(|&i| i != skip_a && i != skip_b)
                    .map(|i| cards[i])
                    .collect();
                best = best.max(naive5(&five));
            }
        }
        best
    }

    #[test]
    fn orders_the_categories() {
        let hands = [
            "2c 4d 6h 8s Td Qc Kh",
            "2c 2d 6h 8s Td Qc Kh",
            "2c 2d 6h 6s Td Qc Kh",
            "2c 2d 2h 8s Td Qc Kh",
            "Ac 2d 3h 4s 5d Qc Kh",
            "2c 3d 4h 5s 6d Qc Kh",
            "2c 4c 6c 8c Tc Qd Kh",
            "2c 2d 2h 8s 8d Qc Kh",
            "2c 2d 2h 2s Td Qc Kh",
            "9c Tc Jc Qc Kc 2d 3h",
        ];
        for pair in hands.windows(2) {
            assert!(
                eval(pair[0]) < eval(pair[1]),
                "{} should lose to {}",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn matches_a_naive_scorer_on_random_hands() {
        let mut seed = 290u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut hands = Vec::new();
        while hands.len() < 4000 {
            let mut cards: Vec<Card> = Vec::new();
            while cards.len() < 7 {
                let c = (next() % 52) as Card;
                if !cards.contains(&c) {
                    cards.push(c);
                }
            }
            hands.push(cards);
        }
        for a in hands.windows(2) {
            let fast = evaluate(&a[0]).cmp(&evaluate(&a[1]));
            let slow = naive7(&a[0]).cmp(&naive7(&a[1]));
            assert_eq!(fast, slow, "{:?} vs {:?}", a[0], a[1]);
        }
    }
}
