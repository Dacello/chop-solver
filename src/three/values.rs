//! What a three-player end of the tree is worth to one player, for each of
//! their hands, given how often the other two get there with each of theirs.
//!
//! Card removal is exact: no two of the three hands share a card.

use super::{Layer, SAME};
use crate::cards::Card;
use crate::eval::evaluate;
use crate::range::Combo;
use std::cell::RefCell;

thread_local! {
    /// The sweep's sets, empty between calls: every hand, the weaker hands
    /// and the tied hands, for each of the two opponents.
    static SETS: RefCell<[Set; 6]> = RefCell::new(std::array::from_fn(|_| Set::new()));
}

/// One player's hands with their strengths on the board.
pub struct Hands {
    pub combos: Vec<Combo>,
    pub strength: Vec<u32>,
    /// Hand indices from the weakest to the strongest.
    order: Vec<usize>,
}

impl Hands {
    pub fn new(combos: Vec<Combo>, board: &[Card]) -> Hands {
        let strength: Vec<u32> = combos
            .iter()
            .map(|c| {
                let mut cards = board.to_vec();
                cards.extend(c.cards);
                evaluate(&cards)
            })
            .collect();
        let mut order: Vec<usize> = (0..combos.len()).collect();
        order.sort_by_key(|&i| strength[i]);
        Hands {
            combos,
            strength,
            order,
        }
    }

    pub fn len(&self) -> usize {
        self.combos.len()
    }

    pub fn is_empty(&self) -> bool {
        self.combos.is_empty()
    }
}

fn cards(c: &Combo) -> [usize; 2] {
    [c.cards[0] as usize, c.cards[1] as usize]
}

/// Reach for a set of one player's hands: by pair of cards, by card and in
/// total.
struct Set {
    pair: Vec<f64>,
    card: [f64; 52],
    total: f64,
}

impl Set {
    fn new() -> Set {
        Set {
            pair: vec![0.0; 52 * 52],
            card: [0.0; 52],
            total: 0.0,
        }
    }

    fn add(&mut self, [a, b]: [usize; 2], reach: f64) {
        self.pair[a * 52 + b] += reach;
        self.pair[b * 52 + a] += reach;
        self.card[a] += reach;
        self.card[b] += reach;
        self.total += reach;
    }

    /// Empties a set that holds only `members`.
    fn clear(&mut self, members: &[([usize; 2], f64)]) {
        for &([a, b], _) in members {
            self.pair[a * 52 + b] = 0.0;
            self.pair[b * 52 + a] = 0.0;
        }
        self.card = [0.0; 52];
        self.total = 0.0;
    }

    fn of([a, b]: [usize; 2], set: &Set) -> f64 {
        set.pair[a * 52 + b]
    }
}

/// The reach two sets give to the same pair of cards, multiplied: by card
/// and in total.
#[derive(Clone, Copy)]
struct Shared {
    card: [f64; 52],
    total: f64,
}

impl Shared {
    const NONE: Shared = Shared {
        card: [0.0; 52],
        total: 0.0,
    };

    /// Over `members` of one set, against the other set.
    fn over(members: &[([usize; 2], f64)], other: &Set) -> Shared {
        let mut out = Shared::NONE;
        for &([a, b], reach) in members {
            let both = reach * other.pair[a * 52 + b];
            out.card[a] += both;
            out.card[b] += both;
            out.total += both;
        }
        out
    }

    fn add(&mut self, other: &Shared) {
        for (x, y) in self.card.iter_mut().zip(&other.card) {
            *x += y;
        }
        self.total += other.total;
    }
}

/// The reach of every pair of one hand from `a` and one from `b` where the
/// two and the hand `h` share no card.
fn pairs(a: &Set, b: &Set, shared: &Shared, h: [usize; 2]) -> f64 {
    let [h0, h1] = h;
    let (own_a, own_b) = (Set::of(h, a), Set::of(h, b));
    let free_a = a.total - a.card[h0] - a.card[h1] + own_a;
    let free_b = b.total - b.card[h0] - b.card[h1] + own_b;
    let (a0, a1) = (&a.pair[h0 * 52..h0 * 52 + 52], &a.pair[h1 * 52..h1 * 52 + 52]);
    let (b0, b1) = (&b.pair[h0 * 52..h0 * 52 + 52], &b.pair[h1 * 52..h1 * 52 + 52]);
    // pairs that share a card, counted once per shared card
    let on = |c: usize| (a.card[c] - a0[c] - a1[c]) * (b.card[c] - b0[c] - b1[c]);
    let clash: f64 = (0..52).map(on).sum::<f64>() - on(h0) - on(h1);
    // the same two cards in both hands were counted twice
    let same = shared.total - shared.card[h0] - shared.card[h1] + own_a * own_b;
    free_a * free_b - clash + same
}

/// The pots player `t` can win, added up by which opponents contest them:
/// neither, the first, the second, or both.
fn contested(t: usize, folded: [bool; 3], pots: &[Layer]) -> [f64; 4] {
    let [a, b] = others(t);
    let mut out = [0.0; 4];
    for pot in pots.iter().filter(|p| p.eligible[t] && !folded[t]) {
        let (ca, cb) = (pot.eligible[a] && !folded[a], pot.eligible[b] && !folded[b]);
        out[usize::from(ca) + 2 * usize::from(cb)] += pot.amount as f64;
    }
    out
}

pub(crate) fn others(t: usize) -> [usize; 2] {
    [(t + 1) % 3, (t + 2) % 3]
}

/// Player `t`'s value for each hand at an end of the tree, summed over the
/// other two players' hands weighted by `reach`. `reach[t]` is not read.
pub fn end_values(
    t: usize,
    hands: &[Hands; 3],
    reach: [&[f32]; 3],
    folded: [bool; 3],
    put: [f32; 3],
    pots: &[Layer],
    out: &mut [f32],
) {
    SETS.with_borrow_mut(|sets| {
        let [a, b] = others(t);
        let members = [a, b].map(|o| -> Vec<([usize; 2], f64)> {
            (0..hands[o].len())
                .map(|i| (cards(&hands[o].combos[i]), reach[o][i] as f64))
                .collect()
        });
        let (all, rest) = sets.split_at_mut(2);
        let (less, tied) = rest.split_at_mut(2);
        for k in 0..2 {
            for &(c, r) in &members[k] {
                all[k].add(c, r);
            }
        }
        sweep(t, hands, reach, folded, put, pots, out, &members, all, less, tied);
        for k in 0..2 {
            all[k].clear(&members[k]);
            less[k].clear(&members[k]);
        }
    });
}

/// The work of [`end_values`], with `all` filled and `less` and `tied` empty.
#[allow(clippy::too_many_arguments)]
fn sweep(
    t: usize,
    hands: &[Hands; 3],
    reach: [&[f32]; 3],
    folded: [bool; 3],
    put: [f32; 3],
    pots: &[Layer],
    out: &mut [f32],
    members: &[Vec<([usize; 2], f64)>; 2],
    all: &[Set],
    less: &mut [Set],
    tied: &mut [Set],
) {
    let [a, b] = others(t);
    let both = Shared::over(&members[0], &all[1]);
    let [alone, with_a, with_b, with_both] = contested(t, folded, pots);
    let cost = put[t] as f64;
    if with_a + with_b + with_both <= SAME as f64 {
        for (o, c) in out.iter_mut().zip(&hands[t].combos) {
            *o = ((alone - cost) * pairs(&all[0], &all[1], &both, cards(c))) as f32;
        }
        return;
    }

    // sweep up the strengths: `less` holds the opponents' weaker hands and
    // `tied` the ones as strong as the hands being valued
    // shared reach for each pair of sets, indexed by `LESS`, `TIED` and `ALL`
    const LESS: usize = 0;
    const TIED: usize = 1;
    const ALL: usize = 2;
    let mut shared = [[Shared::NONE; 3]; 3];
    shared[ALL][ALL] = both;
    let mut at = [0usize; 3];
    let next = |at: &[usize; 3]| {
        [t, a, b]
            .iter()
            .enumerate()
            .filter_map(|(k, &p)| hands[p].order.get(at[k]).map(|&i| hands[p].strength[i]))
            .min()
    };
    while let Some(strength) = next(&at) {
        let mut group: [Vec<([usize; 2], f64)>; 2] = [Vec::new(), Vec::new()];
        for (k, o) in [a, b].into_iter().enumerate() {
            while let Some(&i) = hands[o].order.get(at[k + 1]) {
                if hands[o].strength[i] != strength {
                    break;
                }
                group[k].push((cards(&hands[o].combos[i]), reach[o][i] as f64));
                at[k + 1] += 1;
            }
            for &(c, r) in &group[k] {
                tied[k].add(c, r);
            }
        }
        shared[TIED][ALL] = Shared::over(&group[0], &all[1]);
        shared[TIED][LESS] = Shared::over(&group[0], &less[1]);
        shared[TIED][TIED] = Shared::over(&group[0], &tied[1]);
        shared[ALL][TIED] = Shared::over(&group[1], &all[0]);
        shared[LESS][TIED] = Shared::over(&group[1], &less[0]);
        let ties = [!group[0].is_empty(), !group[1].is_empty()];

        while let Some(&i) = hands[t].order.get(at[0]) {
            if hands[t].strength[i] != strength {
                break;
            }
            at[0] += 1;
            let h = cards(&hands[t].combos[i]);
            let sum = |x: usize, y: usize| {
                let set = |k: usize, which: usize| match which {
                    LESS => &less[k],
                    TIED => &tied[k],
                    _ => &all[k],
                };
                // an empty tie adds nothing
                if (x == TIED && !ties[0]) || (y == TIED && !ties[1]) {
                    return 0.0;
                }
                pairs(set(0, x), set(1, y), &shared[x][y], h)
            };
            let mut value = (alone - cost) * sum(ALL, ALL);
            if with_a > 0.0 {
                value += with_a * (sum(LESS, ALL) + sum(TIED, ALL) / 2.0);
            }
            if with_b > 0.0 {
                value += with_b * (sum(ALL, LESS) + sum(ALL, TIED) / 2.0);
            }
            if with_both > 0.0 {
                let split = (sum(TIED, LESS) + sum(LESS, TIED)) / 2.0 + sum(TIED, TIED) / 3.0;
                value += with_both * (sum(LESS, LESS) + split);
            }
            out[i] = value as f32;
        }

        // the tied hands are weaker than everything still to come
        let (tied_less, less_tied, tied_tied) = (shared[TIED][LESS], shared[LESS][TIED], shared[TIED][TIED]);
        shared[LESS][LESS].add(&tied_less);
        shared[LESS][LESS].add(&less_tied);
        shared[LESS][LESS].add(&tied_tied);
        let (tied_all, all_tied) = (shared[TIED][ALL], shared[ALL][TIED]);
        shared[LESS][ALL].add(&tied_all);
        shared[ALL][LESS].add(&all_tied);
        for k in 0..2 {
            for &(c, r) in &group[k] {
                less[k].add(c, r);
            }
            tied[k].clear(&group[k]);
        }
    }
}

/// For each of player `t`'s hands, the reach of every pair of the other
/// two players' hands it can be dealt with.
pub fn deals(t: usize, hands: &[Hands; 3], reach: [&[f32]; 3], out: &mut [f32]) {
    let pots = [Layer {
        amount: 1.0,
        eligible: [0, 1, 2].map(|i| i == t),
    }];
    end_values(t, hands, reach, [false; 3], [0.0; 3], &pots, out);
}

#[cfg(test)]
mod tests {
    use super::super::{layers, payoffs};
    use super::*;
    use crate::cards::parse_board;
    use crate::range::parse_range;

    /// The same values one deal at a time.
    fn slow(
        t: usize,
        hands: &[Hands; 3],
        reach: [&[f32]; 3],
        folded: [bool; 3],
        put: [f32; 3],
        pots: &[Layer],
    ) -> Vec<f64> {
        let [a, b] = others(t);
        let mut out = vec![0.0f64; hands[t].len()];
        for (i, h) in hands[t].combos.iter().enumerate() {
            for (j, x) in hands[a].combos.iter().enumerate() {
                for (k, y) in hands[b].combos.iter().enumerate() {
                    if h.overlaps(x) || h.overlaps(y) || x.overlaps(y) {
                        continue;
                    }
                    let mut strength = [None; 3];
                    for (p, s) in [
                        (t, hands[t].strength[i]),
                        (a, hands[a].strength[j]),
                        (b, hands[b].strength[k]),
                    ] {
                        strength[p] = (!folded[p]).then_some(s);
                    }
                    let paid = payoffs(pots, put, strength)[t] as f64;
                    out[i] += reach[a][j] as f64 * reach[b][k] as f64 * paid;
                }
            }
        }
        out
    }

    fn three(board: &str, ranges: [&str; 3]) -> [Hands; 3] {
        let board = parse_board(board).unwrap();
        ranges.map(|r| Hands::new(parse_range(r, &board).unwrap(), &board))
    }

    fn reaches(hands: &[Hands; 3], seed: u64) -> [Vec<f32>; 3] {
        let mut s = seed;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            // some hands never get here
            if s.is_multiple_of(5) {
                0.0
            } else {
                (s % 1000) as f32 / 1000.0
            }
        };
        [0, 1, 2].map(|p| (0..hands[p].len()).map(|_| next()).collect())
    }

    fn check(hands: &[Hands; 3], folded: [bool; 3], put: [f32; 3], seed: u64) {
        let reach = reaches(hands, seed);
        let reach = [&reach[0][..], &reach[1][..], &reach[2][..]];
        let pots = layers(10.0, put, folded);
        for t in 0..3 {
            let mut fast = vec![0.0; hands[t].len()];
            end_values(t, hands, reach, folded, put, &pots, &mut fast);
            let want = slow(t, hands, reach, folded, put, &pots);
            let scale = want.iter().fold(1.0f64, |m, v| m.max(v.abs()));
            for (i, (f, w)) in fast.iter().zip(&want).enumerate() {
                assert!(
                    (*f as f64 - w).abs() <= 2e-5 * scale,
                    "player {t} hand {i} folded {folded:?} put {put:?}: {f} vs {w}"
                );
            }
        }
    }

    const ENDS: [([bool; 3], [f32; 3]); 9] = [
        ([false, false, false], [0.0, 0.0, 0.0]),
        ([false, false, false], [20.0, 20.0, 20.0]),
        ([false, false, false], [50.0, 20.0, 50.0]),
        ([false, false, false], [30.0, 60.0, 90.0]),
        ([false, true, false], [30.0, 10.0, 30.0]),
        ([true, false, false], [0.0, 40.0, 25.0]),
        ([false, false, true], [15.0, 15.0, 0.0]),
        ([true, true, false], [5.0, 0.0, 15.0]),
        ([false, true, true], [8.0, 0.0, 0.0]),
    ];

    #[test]
    fn matches_a_deal_by_deal_sum_with_overlapping_ranges() {
        let hands = three(
            "Kd 3h Ad 6h 6c",
            [
                "AA,KK,66,AK,A6s,KQ,QJs,T9s,33",
                "AK,AQ,KQ,KJs,66,33,A3s,JTs,98s",
                "AA,AK,A6,K6s,QQ,JJ,TT,7d5d,Qd9d",
            ],
        );
        assert!(hands.iter().all(|h| h.len() > 25));
        for (seed, (folded, put)) in ENDS.into_iter().enumerate() {
            check(&hands, folded, put, 427 + seed as u64);
        }
    }

    #[test]
    fn matches_when_most_hands_tie() {
        // the board plays for every hand without a spade flush
        let hands = three(
            "Ts Jd Qh Kc Ac",
            [
                "AA,KK,QJ,T9s,87s,22,33",
                "AK,AQ,QQ,JJ,98s,44,T9s",
                "KQ,KJ,TT,99,76s,55,QJs",
            ],
        );
        for (seed, (folded, put)) in ENDS.into_iter().enumerate() {
            check(&hands, folded, put, 9 + seed as u64);
        }
        // a flush board, where the three ranges split into few strengths
        let hands = three(
            "As Ks 9s 5s 2s",
            ["QQ,JJ,TT,AK,AQ,KQ", "AJ,KJ,QJ,JT,T9,98", "88,77,AT,KT,QT,T8s"],
        );
        for (seed, (folded, put)) in ENDS.into_iter().enumerate() {
            check(&hands, folded, put, 31 + seed as u64);
        }
    }

    #[test]
    fn counts_the_deals_a_hand_can_be_in() {
        let hands = three(
            "Kd 3h Ad 6h 6c",
            ["AsAh,QsQh", "AsKs,JhJc,QsJs", "AhKh,JhTh,9c8c"],
        );
        let ones = [vec![1.0; 2], vec![1.0; 3], vec![1.0; 3]];
        let reach = [&ones[0][..], &ones[1][..], &ones[2][..]];
        let mut out = vec![0.0; 2];
        deals(0, &hands, reach, &mut out);
        // aces block AsKs and AhKh, and JhJc blocks JhTh: (JhJc, 9c8c), (QsJs, JhTh), (QsJs, 9c8c)
        // queens block QsJs: AsKs with all three, JhJc with AhKh and 9c8c
        let by_cards = |cards: &str| {
            let i = hands[0]
                .combos
                .iter()
                .position(|c| {
                    format!(
                        "{}{}",
                        crate::cards::card_name(c.cards[0]),
                        crate::cards::card_name(c.cards[1])
                    ) == cards
                })
                .unwrap();
            out[i]
        };
        assert_eq!(by_cards("AsAh"), 3.0);
        assert_eq!(by_cards("QsQh"), 5.0);
    }
}
