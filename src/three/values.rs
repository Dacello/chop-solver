//! What a three-player end of the tree is worth to one player, for each of
//! their hands, given how often the other two get there with each of theirs.
//!
//! Card removal is exact: no two of the three hands share a card.

use super::{Layer, SAME};
use crate::cards::Card;
use crate::eval::evaluate;
use crate::range::Combo;
use std::cell::RefCell;

const CARDS: usize = 52;

/// A value for each card.
type PerCard = [f64; CARDS];

thread_local! {
    static SCRATCH: RefCell<Scratch> = RefCell::new(Scratch::new());
}

/// One player's hands with their strengths on the board.
pub struct Hands {
    pub combos: Vec<Combo>,
    pub strength: Vec<u32>,
    /// The hands from the weakest to the strongest.
    order: Vec<Ranked>,
}

/// A hand's place in [`Hands`], with its cards and strength.
struct Ranked {
    hand: usize,
    cards: [usize; 2],
    strength: u32,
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
        let mut order: Vec<Ranked> = combos
            .iter()
            .zip(&strength)
            .enumerate()
            .map(|(hand, (c, &strength))| Ranked {
                hand,
                cards: cards(c),
                strength,
            })
            .collect();
        order.sort_by_key(|r| r.strength);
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

/// An opponent's hand that gets to the end being valued.
struct Member {
    cards: [usize; 2],
    strength: u32,
    reach: f64,
}

/// Reach for a set of one player's hands: by pair of cards, by card and in
/// total.
struct Set {
    pair: Box<[PerCard; CARDS]>,
    card: PerCard,
    total: f64,
}

impl Set {
    fn new() -> Set {
        Set {
            pair: Box::new([[0.0; CARDS]; CARDS]),
            card: [0.0; CARDS],
            total: 0.0,
        }
    }

    fn add(&mut self, [a, b]: [usize; 2], reach: f64) {
        self.pair[a][b] += reach;
        self.pair[b][a] += reach;
        self.card[a] += reach;
        self.card[b] += reach;
        self.total += reach;
    }

    /// Empties a set that holds only `members`.
    fn clear(&mut self, members: &[Member]) {
        for m in members {
            let [a, b] = m.cards;
            self.pair[a][b] = 0.0;
            self.pair[b][a] = 0.0;
        }
        self.card = [0.0; CARDS];
        self.total = 0.0;
    }

    fn of(&self, [a, b]: [usize; 2]) -> f64 {
        self.pair[a][b]
    }

    /// The reach of the hands that share no card with `h`.
    fn free(&self, h: [usize; 2]) -> f64 {
        self.total - self.card[h[0]] - self.card[h[1]] + self.of(h)
    }

    /// The reach on each card among the hands that share no card with `h`.
    #[inline(always)]
    fn free_cards(&self, h: [usize; 2]) -> PerCard {
        let (with_0, with_1) = (&self.pair[h[0]], &self.pair[h[1]]);
        let mut out: PerCard = std::array::from_fn(|c| self.card[c] - with_0[c] - with_1[c]);
        out[h[0]] = 0.0;
        out[h[1]] = 0.0;
        out
    }
}

/// The reach two sets give to the same pair of cards, multiplied: by card
/// and in total.
struct Shared {
    card: PerCard,
    total: f64,
}

impl Shared {
    fn new() -> Shared {
        Shared {
            card: [0.0; CARDS],
            total: 0.0,
        }
    }

    fn add(&mut self, [a, b]: [usize; 2], both: f64) {
        // a hand only one set holds adds nothing
        if both != 0.0 {
            self.card[a] += both;
            self.card[b] += both;
            self.total += both;
        }
    }

    /// Without the pairs that hold a card of `h`. `own` is the product for
    /// `h` itself.
    fn free(&self, h: [usize; 2], own: f64) -> f64 {
        self.total - self.card[h[0]] - self.card[h[1]] + own
    }
}

/// The sum of the products, in eight running sums so it vectorizes.
#[inline(always)]
fn dot(x: &PerCard, y: &PerCard) -> f64 {
    let mut sums = [0.0; 8];
    let ((xs, x_rest), (ys, y_rest)) = (x.as_chunks::<8>(), y.as_chunks::<8>());
    for (x, y) in xs.iter().zip(ys) {
        for i in 0..8 {
            sums[i] += x[i] * y[i];
        }
    }
    let rest: f64 = x_rest.iter().zip(y_rest).map(|(x, y)| x * y).sum();
    sums.iter().sum::<f64>() + rest
}

/// The reach of every pair of one hand from `a` and one from `b` where the
/// two and the hand `h` share no card.
#[inline(always)]
fn pairs(a: &Set, b: &Set, shared: &Shared, h: [usize; 2]) -> f64 {
    // pairs that share a card come out once per shared card, so the same two
    // cards in both hands go back in
    let clash = dot(&a.free_cards(h), &b.free_cards(h));
    a.free(h) * b.free(h) - clash + shared.free(h, a.of(h) * b.of(h))
}

/// What player `t` can win, by which opponents contest it.
struct Pots {
    alone: f64,
    /// Contested by one opponent only.
    one: [f64; 2],
    both: f64,
}

impl Pots {
    fn new(t: usize, folded: [bool; 3], pots: &[Layer]) -> Pots {
        let [a, b] = others(t);
        let mut out = Pots {
            alone: 0.0,
            one: [0.0; 2],
            both: 0.0,
        };
        for pot in pots.iter().filter(|p| p.eligible[t] && !folded[t]) {
            let amount = pot.amount as f64;
            match (pot.eligible[a] && !folded[a], pot.eligible[b] && !folded[b]) {
                (false, false) => out.alone += amount,
                (true, false) => out.one[0] += amount,
                (false, true) => out.one[1] += amount,
                (true, true) => out.both += amount,
            }
        }
        out
    }
}

pub(crate) fn others(t: usize) -> [usize; 2] {
    [(t + 1) % 3, (t + 2) % 3]
}

/// Each opponent's hands that lose to the hand being valued, with the ones
/// that tie it at half their reach.
struct Beaten {
    sets: [Set; 2],
    /// Each opponent's beaten hands with all of the other's.
    with_all: [Shared; 2],
    /// Both opponents' beaten hands.
    with_each_other: Shared,
}

impl Beaten {
    /// Adds hands of opponent `k` at `share` of their reach.
    fn add(&mut self, k: usize, hands: &[Member], share: f64, all: &[Set; 2]) {
        for m in hands {
            let reach = m.reach * share;
            self.with_all[k].add(m.cards, reach * all[1 - k].of(m.cards));
            self.with_each_other
                .add(m.cards, reach * self.sets[1 - k].of(m.cards));
            self.sets[k].add(m.cards, reach);
        }
    }
}

/// Working space. The sets are empty between calls, and each pair of them is
/// the two opponents'.
struct Scratch {
    /// The hands that get here, weakest first.
    members: [Vec<Member>; 2],
    all: [Set; 2],
    beaten: Beaten,
    tied: [Set; 2],
}

impl Scratch {
    fn new() -> Scratch {
        let sets = || [Set::new(), Set::new()];
        Scratch {
            members: [Vec::new(), Vec::new()],
            all: sets(),
            beaten: Beaten {
                sets: sets(),
                with_all: [Shared::new(), Shared::new()],
                with_each_other: Shared::new(),
            },
            tied: sets(),
        }
    }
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
    SCRATCH.with_borrow_mut(|scratch| {
        for (k, o) in others(t).into_iter().enumerate() {
            scratch.members[k].clear();
            for r in &hands[o].order {
                let reach = reach[o][r.hand] as f64;
                if reach != 0.0 {
                    scratch.all[k].add(r.cards, reach);
                    scratch.members[k].push(Member {
                        cards: r.cards,
                        strength: r.strength,
                        reach,
                    });
                }
            }
        }
        let [all_a, all_b] = &scratch.all;
        let mut shared = Shared::new();
        for m in &scratch.members[0] {
            shared.add(m.cards, m.reach * all_b.of(m.cards));
        }
        let won = Pots::new(t, folded, pots);
        let cost = put[t] as f64;
        if won.one[0] + won.one[1] + won.both <= SAME as f64 {
            for (o, c) in out.iter_mut().zip(&hands[t].combos) {
                *o = ((won.alone - cost) * pairs(all_a, all_b, &shared, cards(c))) as f32;
            }
        } else {
            showdown(&hands[t], &won, cost, &shared, scratch, out);
        }
        for (k, members) in scratch.members.iter().enumerate() {
            scratch.all[k].clear(members);
            scratch.beaten.sets[k].clear(members);
            scratch.beaten.with_all[k] = Shared::new();
        }
        scratch.beaten.with_each_other = Shared::new();
    });
}

/// Values where an opponent contests a pot, in one sweep up `own`'s
/// strengths. `shared` is for the two `all` sets.
///
/// Each value is a sum over pairs of opponent hands. A pot one opponent
/// contests pays its share of that opponent's `beaten` hands. A pot both
/// contest pays all of it against two weaker hands, half against a weaker
/// one and a tie, and a third against two ties. Pairs from the two `beaten`
/// sets count two ties as a quarter, so a twelfth more goes to those.
fn showdown(own: &Hands, won: &Pots, cost: f64, shared: &Shared, scratch: &mut Scratch, out: &mut [f32]) {
    let Scratch {
        members,
        all,
        beaten,
        tied,
    } = scratch;
    let [all_a, all_b] = &*all;
    let base = won.alone - cost;
    // an opponent who contests no pot is never beaten
    let contests = won.one.map(|pot| pot + won.both > 0.0);
    // how many of each opponent's hands are already in `beaten`
    let mut done = [0; 2];
    for group in own.order.chunk_by(|x, y| x.strength == y.strength) {
        let strength = group[0].strength;
        let ties = [0, 1].map(|k| {
            let from = |at: usize, below: u32| {
                at + members[k][at..].iter().take_while(|m| m.strength < below).count()
            };
            let start = from(done[k], strength);
            start..from(start, strength + 1)
        });
        for k in (0..2).filter(|&k| contests[k]) {
            beaten.add(k, &members[k][done[k]..ties[k].start], 1.0, all);
            beaten.add(k, &members[k][ties[k].clone()], 0.5, all);
        }
        let mut tied_both = Shared::new();
        let two_ties = won.both > 0.0 && ties.iter().all(|t| !t.is_empty());
        if two_ties {
            for k in 0..2 {
                for m in &members[k][ties[k].clone()] {
                    tied[k].add(m.cards, m.reach);
                }
            }
            for m in &members[0][ties[0].clone()] {
                tied_both.add(m.cards, m.reach * tied[1].of(m.cards));
            }
        }

        let [beaten_a, beaten_b] = &beaten.sets;
        for &Ranked { hand, cards: h, .. } in group {
            // the four products of `pairs`, weighted by what each pays, with
            // the second opponent's side added up first
            let (rest_a, rest_b, lose_b) = (all_a.free_cards(h), all_b.free_cards(h), beaten_b.free_cards(h));
            let (free_b, free_lose_b) = (all_b.free(h), beaten_b.free(h));
            let side = |all: f64, beaten: f64| -> PerCard {
                std::array::from_fn(|c| all * rest_b[c] + beaten * lose_b[c])
            };
            let (own_a, own_b) = (all_a.of(h), all_b.of(h));
            let (own_lose_a, own_lose_b) = (beaten_a.of(h), beaten_b.of(h));
            let mut value = all_a.free(h) * (base * free_b + won.one[1] * free_lose_b)
                - dot(&rest_a, &side(base, won.one[1]))
                + base * shared.free(h, own_a * own_b)
                + won.one[1] * beaten.with_all[1].free(h, own_a * own_lose_b);
            if contests[0] {
                value += beaten_a.free(h) * (won.one[0] * free_b + won.both * free_lose_b)
                    - dot(&beaten_a.free_cards(h), &side(won.one[0], won.both))
                    + won.one[0] * beaten.with_all[0].free(h, own_lose_a * own_b)
                    + won.both * beaten.with_each_other.free(h, own_lose_a * own_lose_b);
            }
            if two_ties {
                value += won.both / 12.0 * pairs(&tied[0], &tied[1], &tied_both, h);
            }
            out[hand] = value as f32;
        }

        for k in 0..2 {
            let ties = &members[k][ties[k].clone()];
            if contests[k] {
                beaten.add(k, ties, 0.5, all);
            }
            if two_ties {
                tied[k].clear(ties);
            }
        }
        done = ties.map(|t| t.end);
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
