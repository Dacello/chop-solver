//! Discounted CFR over the whole tree, vectorized over each player's combos,
//! with an exact best response for exploitability.
//!
//! Values are chips from the start of the spot: winning counts the starting
//! pot plus the opponent's chips put in since, losing counts your own.

use crate::cards::{card_name, Card};
use crate::cells::Cells;
use crate::eval::evaluate;
use crate::range::{parse_range, Combo};
use crate::spot::Spot;
use crate::tree::{river_slot, Action, Builder, Deal, Kind, Node, Street, NO_CARD, SLOTS};
use rayon::prelude::*;
use serde::Serialize;
use std::time::Instant;

/// Opponent reach in total and per card.
type Sums = (f32, [f32; 52]);

// DCFR (Brown and Sandholm 2019) with alpha 1.5, beta 0 and gamma 3. The
// paper's gamma of 2 takes about 5% more iterations on the bench spots.
const ALPHA: f64 = 1.5;
const GAMMA: f64 = 3.0;

/// What an iteration keeps of the positive regrets, the negative regrets and
/// the strategy sums before it adds to them.
#[derive(Clone, Copy)]
pub(crate) struct Keep {
    pub(crate) positive: f32,
    pub(crate) negative: f32,
    pub(crate) sum: f32,
}

impl Keep {
    pub(crate) fn at(iteration: u32) -> Keep {
        let t = iteration as f64;
        let ta = t.powf(ALPHA);
        Keep {
            positive: (ta / (ta + 1.0)) as f32,
            negative: 0.5,
            sum: (t / (t + 1.0)).powf(GAMMA) as f32,
        }
    }
}

/// Per-card sums, padded to 64 so `slot` indexes them without a bounds check.
type PerCard = [f32; 64];

#[inline(always)]
fn slot(card: Card) -> usize {
    card as usize & 63
}

/// One of a combo's cards, for summing reach per card.
#[derive(Clone, Copy)]
struct Held {
    combo: u16,
    card: Card,
}

/// One addition to a running sum: the sum it extends and the combo whose
/// reach it adds.
#[derive(Clone, Copy)]
struct Add {
    onto: u16,
    combo: u16,
}

/// One step of a showdown sweep up the strength order: the combo whose
/// reach joins the overall running sum, and two additions to the per-card
/// running sums. The per-card additions run in their own order, interleaved
/// across cards, and ride along two per step so the loops share one pass.
#[derive(Clone, Copy)]
struct Step {
    combo: u16,
    adds: [Add; 2],
}

/// Where the opponent reach below some strength ends: in the overall
/// running sum, and in the running sums of each of a combo's two cards.
#[derive(Clone, Copy)]
struct Ends {
    run: u16,
    cards: [u16; 2],
}

/// One of a player's combos the board doesn't block, with where its
/// showdown sums sit in the opponent's `Sweep`.
#[derive(Clone, Copy)]
struct Hand {
    combo: u16,
    cards: [Card; 2],
    /// The same two cards in the opponent's range.
    twin: Option<u16>,
    /// The opponent reach that is weaker.
    weaker: Ends,
    /// The opponent reach that is weaker or equal.
    at_most: Ends,
}

/// A player's live combos as the opponent at a showdown. Per-card running
/// sum `52 + i` is addition `i`; sums 0 to 51 are each card's empty sum.
struct Sweep {
    /// One step per live combo, weakest first.
    steps: Vec<Step>,
    /// Each card's final running sum.
    last: [u16; 52],
}

/// Per board: each player's live combos, their order by strength, and which
/// combos the board blocks.
struct Table {
    hands: [Vec<Hand>; 2],
    sweep: [Sweep; 2],
    blocked: [Vec<bool>; 2],
}

impl Table {
    fn bytes(&self) -> usize {
        let per_player = |p: usize| {
            self.hands[p].len() * size_of::<Hand>()
                + self.sweep[p].steps.len() * size_of::<Step>()
                + size_of::<Sweep>()
                + self.blocked[p].len()
        };
        size_of::<Table>() + per_player(0) + per_player(1)
    }
}

pub struct Game {
    pot: f32,
    combos: [Vec<Combo>; 2],
    /// For each combo, the index of the same two cards in the other range.
    twin: [Vec<Option<u16>>; 2],
    tables: Vec<Option<Table>>,
    /// Each player's (combo, card) pairs for `card_sums`, a card's combos in
    /// order but the cards interleaved, two per entry.
    held: [Vec<[Held; 2]>; 2],
    /// Suit swaps that leave the board and both ranges as they are: for each
    /// player's combo, the combo it becomes.
    swaps: Vec<[Vec<u16>; 2]>,
    /// For each board slot, the cards dealt next.
    next: Vec<Vec<Deal>>,
    /// For each player and card, whether each combo holds the card.
    holding: [Vec<Vec<bool>>; 2],
}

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
fn swapped(combos: &[Combo], x: u8, y: u8) -> Option<Vec<u16>> {
    let to = |c: &Combo| {
        let [a, b] = c.cards.map(|card| swap_suits(card, x, y));
        combos
            .iter()
            .position(|o| o.holds(a) && o.holds(b) && o.weight == c.weight)
            .map(|i| i as u16)
    };
    combos.iter().map(to).collect()
}

/// The (combo, card) pairs of `combos`, a card's combos in order but the
/// cards interleaved, so sums per card don't wait on one another.
fn interleave(combos: &[Combo]) -> Vec<[Held; 2]> {
    let mut by_card: Vec<Vec<u16>> = vec![Vec::new(); 52];
    for (i, c) in combos.iter().enumerate() {
        by_card[c.cards[0] as usize].push(i as u16);
        by_card[c.cards[1] as usize].push(i as u16);
    }
    let longest = by_card.iter().map(Vec::len).max().unwrap_or(0);
    let mut out = Vec::with_capacity(2 * combos.len());
    for step in 0..longest {
        for (card, list) in by_card.iter().enumerate() {
            if let Some(&combo) = list.get(step) {
                out.push(Held {
                    combo,
                    card: card as Card,
                });
            }
        }
    }
    out.as_chunks::<2>().0.to_vec()
}

/// The suit swaps that leave the spot's board and both ranges as they are.
struct SuitSwaps {
    /// Each swap's two suits, lower first.
    pairs: Vec<(u8, u8)>,
    /// For each swap and player, the combo each of its combos becomes.
    swaps: Vec<[Vec<u16>; 2]>,
}

fn keeps_board(board: &[Card], x: u8, y: u8) -> bool {
    board.iter().all(|&b| board.contains(&swap_suits(b, x, y)))
}

fn suit_swaps(board: &[Card], combos: &[Vec<Combo>; 2], enabled: bool) -> SuitSwaps {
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
fn plays_as(board: &[Card], swaps: &SuitSwaps) -> [(u8, usize); 4] {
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
fn deals(board: &[Card], plays_as: &[(u8, usize); 4]) -> Vec<Deal> {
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

fn with(board: &[Card], card: Card) -> Vec<Card> {
    let mut out = board.to_vec();
    out.push(card);
    out
}

impl Game {
    pub fn new(spot: &Spot, board: &[Card]) -> Result<Game, String> {
        let combos = [
            parse_range(&spot.oop_range, board)?,
            parse_range(&spot.ip_range, board)?,
        ];
        for (p, c) in combos.iter().enumerate() {
            if c.is_empty() {
                return Err(format!("{} range is empty after the board", ["oop", "ip"][p]));
            }
        }
        let twin = [0, 1].map(|p| {
            combos[p]
                .iter()
                .map(|c| {
                    combos[1 - p]
                        .iter()
                        .position(|o| o.holds(c.cards[0]) && o.holds(c.cards[1]))
                        .map(|i| i as u16)
                })
                .collect()
        });
        let held = [interleave(&combos[0]), interleave(&combos[1])];
        let holding = [0, 1].map(|p| {
            (0..52)
                .map(|card| combos[p].iter().map(|c| c.holds(card)).collect())
                .collect()
        });
        let suits = suit_swaps(board, &combos, spot.isomorphism);
        // each slot that needs a table, with its board
        let mut boards: Vec<(usize, Vec<Card>)> = vec![(NO_CARD, board.to_vec())];
        let mut next = vec![Vec::new(); NO_CARD + 1];
        match board.len() {
            4 => {
                next[NO_CARD] = deals(board, &plays_as(board, &suits));
                for c in (0..52).filter(|c| !board.contains(c)) {
                    boards.push((c as usize, with(board, c)));
                }
            }
            3 => {
                let turns = deals(board, &plays_as(board, &suits));
                let mut seen = vec![false; SLOTS];
                for turn in &turns {
                    let four = with(board, turn.card);
                    let rivers = deals(&four, &plays_as(&four, &suits));
                    for river in &rivers {
                        let slot = river_slot(turn.card as usize, river.card);
                        if !std::mem::replace(&mut seen[slot], true) {
                            boards.push((slot, with(&four, river.card)));
                        }
                    }
                    boards.push((turn.card as usize, four));
                    next[turn.card as usize] = rivers;
                }
                next[NO_CARD] = turns;
            }
            _ => {}
        }
        let mut game = Game {
            pot: spot.pot,
            combos,
            twin,
            held,
            holding,
            swaps: suits.swaps,
            next,
            tables: (0..SLOTS).map(|_| None).collect(),
        };
        let built: Vec<(usize, Table)> = boards
            .par_iter()
            .map(|(slot, cards)| (*slot, game.table(cards)))
            .collect();
        for (slot, table) in built {
            game.tables[slot] = Some(table);
        }
        Ok(game)
    }

    /// Bytes the showdown tables take.
    fn table_bytes(&self) -> usize {
        self.tables.iter().flatten().map(Table::bytes).sum()
    }

    fn table(&self, board: &[Card]) -> Table {
        let blocked = [0, 1].map(|p| {
            self.combos[p]
                .iter()
                .map(|c| board.iter().any(|&b| c.holds(b)))
                .collect::<Vec<bool>>()
        });
        // live combos as (strength, combo), weakest first
        let sorted = [0, 1].map(|p| {
            let mut live: Vec<(i32, usize)> = self.combos[p]
                .iter()
                .enumerate()
                .filter(|(i, _)| !blocked[p][*i])
                .map(|(i, c)| {
                    let strength = if board.len() == 5 {
                        let mut seven = board.to_vec();
                        seven.extend_from_slice(&c.cards);
                        evaluate(&seven) as i32
                    } else {
                        0
                    };
                    (strength, i)
                })
                .collect();
            live.sort_by_key(|e| e.0);
            live
        });
        // per card, the strengths of the combos that hold it and the running
        // sum before each
        let mut by_card: [Vec<Vec<(i32, u16)>>; 2] = [vec![Vec::new(); 52], vec![Vec::new(); 52]];
        let sweep = [0, 1].map(|p| {
            let mut lists: Vec<Vec<(i32, u16)>> = vec![Vec::new(); 52];
            for &(strength, i) in &sorted[p] {
                for card in self.combos[p][i].cards {
                    lists[card as usize].push((strength, i as u16));
                }
            }
            let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
            let mut adds: Vec<Add> = Vec::new();
            let mut last: Vec<u16> = (0..52).collect();
            for step in 0..longest {
                for (card, list) in lists.iter().enumerate() {
                    if let Some(&(strength, combo)) = list.get(step) {
                        by_card[p][card].push((strength, last[card]));
                        adds.push(Add {
                            onto: last[card],
                            combo,
                        });
                        last[card] = (51 + adds.len()) as u16;
                    }
                }
            }
            for (card, list) in by_card[p].iter_mut().enumerate() {
                list.push((i32::MAX, last[card]));
            }
            let steps = sorted[p].iter().zip(adds.as_chunks::<2>().0);
            Sweep {
                last: std::array::from_fn(|card| last[card]),
                steps: steps
                    .map(|(&(_, combo), &adds)| Step {
                        combo: combo as u16,
                        adds,
                    })
                    .collect(),
            }
        });
        let hands = [0, 1].map(|p| {
            let theirs = &sorted[1 - p];
            let mut hands: Vec<Hand> = sorted[p]
                .iter()
                .map(|&(strength, i)| {
                    let cards = self.combos[p][i].cards;
                    let ends = |s: i32| Ends {
                        run: theirs.partition_point(|e| e.0 < s) as u16,
                        cards: cards.map(|card| {
                            let list = &by_card[1 - p][card as usize];
                            list[list.partition_point(|e| e.0 < s)].1
                        }),
                    };
                    Hand {
                        combo: i as u16,
                        cards,
                        twin: self.twin[p][i],
                        weaker: ends(strength),
                        at_most: ends(strength + 1),
                    }
                })
                .collect();
            hands.sort_by_key(|h| h.combo);
            hands
        });
        Table {
            hands,
            sweep,
            blocked,
        }
    }

    fn weights(&self, p: usize) -> Vec<f32> {
        self.combos[p].iter().map(|c| c.weight).collect()
    }

    /// Opponent reach in total and per card, for card removal.
    fn card_sums(&self, opp: usize, reach: &[f32]) -> Sums {
        // one loop, so the per-card sums fill the wait on the total's chain
        let mut total = 0.0;
        let mut per_card: PerCard = [0.0; 64];
        for (&r, [a, b]) in reach.iter().zip(&self.held[opp]) {
            total += r;
            per_card[slot(a.card)] += reach[a.combo as usize];
            per_card[slot(b.card)] += reach[b.combo as usize];
        }
        (total, per_card[..52].try_into().expect("52 cards"))
    }

    /// The opponent reach on combo `h`'s twin, which card removal takes out
    /// twice.
    #[inline(always)]
    fn twin_reach(&self, t: usize, h: usize, reach: &[f32]) -> f32 {
        self.twin[t][h].map_or(0.0, |i| reach[i as usize])
    }

    /// Opponent reach that doesn't share a card with combo `h` of player `t`.
    #[inline(always)]
    fn compatible(&self, t: usize, h: usize, reach: &[f32], total: f32, per_card: &[f32; 52]) -> f32 {
        let c = &self.combos[t][h];
        total - per_card[c.cards[0] as usize] - per_card[c.cards[1] as usize] + self.twin_reach(t, h, reach)
    }

    /// For each of player `t`'s combos, the opponent reach `ro` that shares
    /// no card with it.
    fn compatible_into(&self, t: usize, ro: &[f32], out: &mut [f32]) {
        let (total, per_card) = self.card_sums(1 - t, ro);
        for (h, o) in out.iter_mut().enumerate() {
            *o = self.compatible(t, h, ro, total, &per_card);
        }
    }

    /// Player `t`'s values at every fold and showdown among `nodes`, which
    /// the opponent reaches with `ro`. `out` has a row of combos per node;
    /// the rows of other nodes are left as they are.
    fn terminals(&self, nodes: &[Node], t: usize, ro: &[f32], out: &mut [f32]) {
        let m = self.combos[t].len();
        // a showdown works out the compatible reach on its way, so the
        // folds beside it take theirs from it
        let mut compatible = take(m);
        let first = nodes.iter().position(|n| matches!(n, Node::Showdown { .. }));
        match first {
            Some(k) => self.showdown(&nodes[k], t, ro, &mut compatible, &mut out[k * m..(k + 1) * m]),
            None if nodes.iter().any(Node::is_terminal) => self.compatible_into(t, ro, &mut compatible),
            None => return,
        }
        for (k, node) in nodes.iter().enumerate() {
            let row = &mut out[k * m..(k + 1) * m];
            match node {
                Node::Fold { folder, total, board } => {
                    let blocked = &self.tables[*board].as_ref().expect("fold board").blocked[t];
                    let pay = if *folder == t {
                        -total[t]
                    } else {
                        self.pot + total[1 - t]
                    };
                    for ((o, &blocked), &compatible) in row.iter_mut().zip(blocked).zip(compatible.iter()) {
                        let paid = pay * compatible;
                        *o = if blocked { 0.0 } else { paid };
                    }
                }
                Node::Showdown { .. } if Some(k) != first => self.showdown(node, t, ro, &mut take(m), row),
                _ => {}
            }
        }
    }

    /// Values at a showdown, and in `compatible` the opponent reach that
    /// shares no card with each combo (zero for a combo the board blocks).
    /// Running sums of the opponent's reach up the strength order, in all
    /// and per card, give each combo the reach that is weaker and the reach
    /// that is weaker or equal, net of card removal; the rest of the
    /// compatible reach is stronger. The sums run over the combos the board
    /// doesn't block, so `ro` must be zero for the others.
    fn showdown(&self, node: &Node, t: usize, ro: &[f32], compatible: &mut [f32], out: &mut [f32]) {
        let Node::Showdown { total, board } = node else {
            unreachable!("not a showdown")
        };
        let opp = 1 - t;
        let table = self.tables[*board].as_ref().expect("showdown board");
        let sweep = &table.sweep[opp];
        let win = self.pot + total[opp];
        let lose = -total[t];
        let tie = self.pot / 2.0 + (total[opp] - total[t]) / 2.0;

        // one loop, so the per-card sums fill the wait on the run's chain
        let n = sweep.steps.len();
        let mut run = take(n + 1);
        let mut held = take(52 + 2 * n);
        let mut so_far = 0.0f32;
        run[0] = 0.0;
        held[..52].fill(0.0);
        for (k, step) in sweep.steps.iter().enumerate() {
            so_far += ro[step.combo as usize];
            run[k + 1] = so_far;
            let [a, b] = step.adds;
            held[52 + 2 * k] = held[a.onto as usize] + ro[a.combo as usize];
            held[53 + 2 * k] = held[b.onto as usize] + ro[b.combo as usize];
        }
        let mut all: PerCard = [0.0; 64];
        for (sum, &last) in all.iter_mut().zip(&sweep.last) {
            *sum = held[last as usize];
        }

        out.fill(0.0);
        compatible.fill(0.0);
        for hand in &table.hands[t] {
            let h = hand.combo as usize;
            let (w, m) = (hand.weaker, hand.at_most);
            let weaker = run[w.run as usize] - held[w.cards[0] as usize] - held[w.cards[1] as usize];
            // the same two cards in the other range tie with us, and taking
            // out both cards removes them twice
            let same = hand.twin.map_or(0.0, |i| ro[i as usize]);
            let at_most = run[m.run as usize] - held[m.cards[0] as usize] - held[m.cards[1] as usize] + same;
            let free = so_far - all[slot(hand.cards[0])] - all[slot(hand.cards[1])] + same;
            compatible[h] = free;
            out[h] = (win - tie) * weaker + ((tie - lose) * at_most + lose * free);
        }
    }

    /// Copies `reach` into `out` with the combos that hold `card` zeroed.
    /// Returns whether any reach is left above zero.
    fn without_into(&self, p: usize, reach: &[f32], card: Card, out: &mut [f32]) -> bool {
        let mut live = false;
        let holding = &self.holding[p][card as usize];
        for ((o, &held), &r) in out.iter_mut().zip(holding).zip(reach) {
            *o = if held { 0.0 } else { r };
            live |= *o != 0.0;
        }
        live
    }
}

/// Writes the current strategy, from positive regrets, into `s`. Works an
/// action at a time so the loops vectorize.
fn regret_match(regret: &[f32], actions: usize, combos: usize, s: &mut [f32]) {
    let mut total = take(combos);
    for (t, r) in total.iter_mut().zip(regret) {
        *t = r.max(0.0);
    }
    for k in 1..actions {
        let row = &regret[k * combos..(k + 1) * combos];
        for (t, r) in total.iter_mut().zip(row) {
            *t += r.max(0.0);
        }
    }
    let uniform = 1.0 / actions as f32;
    for k in 0..actions {
        let row = &regret[k * combos..(k + 1) * combos];
        let out = &mut s[k * combos..(k + 1) * combos];
        for ((o, r), &t) in out.iter_mut().zip(row).zip(total.iter()) {
            *o = if t > 0.0 { r.max(0.0) / t } else { uniform };
        }
    }
}

thread_local! {
    /// Spare buffers, so training doesn't allocate at every node.
    static POOL: std::cell::RefCell<Vec<Vec<f32>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Buffers a thread keeps; more are dropped. Rayon hands buffers between
/// threads, so an uncapped pool grows on whichever thread collects them.
const POOL_CAP: usize = 16;

/// A scratch buffer from the pool of the thread that asked. It goes to the
/// pool of the thread that drops it.
struct Buf {
    all: Vec<f32>,
    len: usize,
}

/// A buffer of length `n` holding whatever its last user left in it.
fn take(n: usize) -> Buf {
    let mut all = POOL.with(|p| p.borrow_mut().pop()).unwrap_or_default();
    if all.len() < n {
        all.resize(n, 0.0);
    }
    Buf { all, len: n }
}

impl std::ops::Deref for Buf {
    type Target = [f32];

    fn deref(&self) -> &[f32] {
        &self.all[..self.len]
    }
}

impl std::ops::DerefMut for Buf {
    fn deref_mut(&mut self) -> &mut [f32] {
        &mut self.all[..self.len]
    }
}

impl Drop for Buf {
    fn drop(&mut self) {
        let all = std::mem::take(&mut self.all);
        POOL.with(|p| {
            let mut pool = p.borrow_mut();
            if pool.len() < POOL_CAP {
                pool.push(all);
            }
        });
    }
}

/// Runs `f` on `cells` as f32s and keeps what it leaves in them.
fn with_cells<R>(cells: &mut Cells, f: impl FnOnce(&mut [f32]) -> R) -> R {
    match cells {
        Cells::Full(values) => f(values),
        half => {
            let mut values = take(half.len());
            half.read(&mut values);
            let r = f(&mut values);
            half.write(&values);
            r
        }
    }
}

/// Runs `f` on `cells` as f32s.
fn read_cells<R>(cells: &Cells, f: impl FnOnce(&[f32]) -> R) -> R {
    match cells {
        Cells::Full(values) => f(values),
        half => {
            let mut values = take(half.len());
            half.read(&mut values);
            f(&values)
        }
    }
}

/// The average strategy from the strategy sums.
fn average(sum: &Cells, actions: usize, combos: usize) -> Vec<f32> {
    read_cells(sum, |sum| average_of(sum, actions, combos))
}

fn average_of(sum: &[f32], actions: usize, combos: usize) -> Vec<f32> {
    let mut s = vec![0.0; sum.len()];
    average_into(sum, actions, combos, &mut s);
    s
}

/// Writes the average strategy into `s`. Works an action at a time so the
/// loops vectorize.
fn average_into(sum: &[f32], actions: usize, combos: usize, s: &mut [f32]) {
    let mut total = take(combos);
    total.copy_from_slice(&sum[..combos]);
    for k in 1..actions {
        let row = &sum[k * combos..(k + 1) * combos];
        for (t, x) in total.iter_mut().zip(row) {
            *t += x;
        }
    }
    let uniform = 1.0 / actions as f32;
    for k in 0..actions {
        let row = &sum[k * combos..(k + 1) * combos];
        let out = &mut s[k * combos..(k + 1) * combos];
        for ((o, x), &t) in out.iter_mut().zip(row).zip(total.iter()) {
            *o = if t > 0.0 { x / t } else { uniform };
        }
    }
}

fn scaled(reach: &[f32], strategy: &[f32], k: usize) -> Vec<f32> {
    let mut out = vec![0.0; reach.len()];
    scale_into(reach, strategy, k, &mut out);
    out
}

/// `reach` times action `k`'s probability. Returns whether any is above zero.
fn scale_into(reach: &[f32], strategy: &[f32], k: usize, out: &mut [f32]) -> bool {
    let m = reach.len();
    let mut live = false;
    for ((o, r), s) in out.iter_mut().zip(reach).zip(&strategy[k * m..(k + 1) * m]) {
        *o = r * s;
        live |= *o != 0.0;
    }
    live
}

/// One DCFR pass that updates player `t`. `out` gets `t`'s counterfactual
/// values. `live` is false when no opponent combo reaches the node: every
/// value below is zero then, so folds and showdowns aren't evaluated, but
/// regrets are still discounted and the average strategy still accumulates.
#[allow(clippy::too_many_arguments)]
fn train(
    g: &Game,
    node: &mut Node,
    t: usize,
    rt: &[f32],
    ro: &[f32],
    live: bool,
    out: &mut [f32],
    keep: Keep,
) {
    match node {
        Node::Fold { .. } | Node::Showdown { .. } if !live => out.fill(0.0),
        Node::Fold { .. } | Node::Showdown { .. } => g.terminals(std::slice::from_ref(node), t, ro, out),
        Node::Chance {
            deals,
            children,
            cards,
        } => {
            let subs: Vec<Buf> = children
                .par_iter_mut()
                .zip(deals.par_iter())
                .map(|(child, deal)| {
                    let c = deal.card;
                    let mut sub = take(rt.len());
                    let mut rt2 = take(rt.len());
                    g.without_into(t, rt, c, &mut rt2);
                    if live {
                        let mut ro2 = take(ro.len());
                        let child_live = g.without_into(1 - t, ro, c, &mut ro2);
                        train(g, child, t, &rt2, &ro2, child_live, &mut sub, keep);
                    } else {
                        train(g, child, t, &rt2, ro, false, &mut sub, keep);
                    }
                    sub
                })
                .collect();
            // a mirror's values are the dealt card's with the suits swapped,
            // which takes the reach into it to be the same under the swap.
            // A combo that holds the dealt card has a value of zero below it.
            out.fill(0.0);
            for (sub, deal) in subs.iter().zip(deals) {
                for (o, x) in out.iter_mut().zip(sub.iter()) {
                    *o += x;
                }
                for &(_, swap) in &deal.mirrors {
                    for (o, &to) in out.iter_mut().zip(&g.swaps[swap][t]) {
                        *o += sub[to as usize];
                    }
                }
            }
            for o in out.iter_mut() {
                *o /= *cards;
            }
        }
        Node::Decision {
            player,
            children,
            regret,
            sum,
            ..
        } => {
            let p = *player;
            let a = children.len();
            let m = g.combos[p].len();
            if p == t {
                let s = with_cells(regret, |regret| {
                    let mut s = take(a * m);
                    regret_match(regret, a, m, &mut s);
                    let mut cf = take(a * m);
                    let mut reach = take(m);
                    if live {
                        g.terminals(children, t, ro, &mut cf);
                    }
                    for (k, child) in children.iter_mut().enumerate() {
                        if !(live && child.is_terminal()) {
                            scale_into(rt, &s, k, &mut reach);
                            train(g, child, t, &reach, ro, live, &mut cf[k * m..(k + 1) * m], keep);
                        }
                    }
                    out[..m].fill(0.0);
                    for k in 0..a {
                        let (sk, ck) = (&s[k * m..(k + 1) * m], &cf[k * m..(k + 1) * m]);
                        for ((o, x), y) in out.iter_mut().zip(sk).zip(ck) {
                            *o += x * y;
                        }
                    }
                    let out = &out[..m];
                    let (positive, negative) = (keep.positive, keep.negative);
                    for k in 0..a {
                        let span = k * m..(k + 1) * m;
                        let regret = regret[span.clone()].iter_mut().zip(&cf[span]).zip(out);
                        for ((r, c), o) in regret {
                            *r = *r * if *r > 0.0 { positive } else { negative } + c - o;
                        }
                    }
                    s
                });
                with_cells(sum, |sum| {
                    for k in 0..a {
                        let span = k * m..(k + 1) * m;
                        let sum = sum[span.clone()].iter_mut().zip(&s[span]).zip(rt);
                        for ((x, y), r) in sum {
                            *x = *x * keep.sum + r * y;
                        }
                    }
                });
            } else {
                out.fill(0.0);
                let mut sub = take(out.len());
                if live {
                    let mut s = take(a * m);
                    read_cells(regret, |regret| regret_match(regret, a, m, &mut s));
                    let mut r = take(m);
                    for (k, child) in children.iter_mut().enumerate() {
                        let child_live = scale_into(ro, &s, k, &mut r);
                        train(g, child, t, rt, &r, child_live, &mut sub, keep);
                        for (o, x) in out.iter_mut().zip(sub.iter()) {
                            *o += x;
                        }
                    }
                } else {
                    // the opponent's reach is all zero, and stays zero below
                    for child in children.iter_mut() {
                        train(g, child, t, rt, ro, false, &mut sub, keep);
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// `t` plays its best response.
    Best,
    /// Both play their average strategies.
    Average,
}

/// Player `t`'s counterfactual values with the opponent on its average strategy.
fn value(g: &Game, node: &Node, mode: Mode, t: usize, ro: &[f32], out: &mut [f32]) {
    // no opponent combo gets here, so every value below is zero
    if !node.is_terminal() && ro.iter().all(|&r| r == 0.0) {
        out.fill(0.0);
        return;
    }
    match node {
        Node::Fold { .. } | Node::Showdown { .. } => g.terminals(std::slice::from_ref(node), t, ro, out),
        Node::Chance {
            deals,
            children,
            cards,
        } => {
            // a mirror runs the dealt card's subtree with the suits swapped
            // going in and coming out
            let runs: Vec<(usize, Option<usize>)> = deals
                .iter()
                .enumerate()
                .flat_map(|(i, deal)| {
                    let mirrors = deal.mirrors.iter().map(move |&(_, swap)| (i, Some(swap)));
                    std::iter::once((i, None)).chain(mirrors)
                })
                .collect();
            let subs: Vec<Buf> = runs
                .par_iter()
                .map(|&(i, swap)| {
                    let mut sub = take(out.len());
                    let mut ro2 = take(ro.len());
                    match swap {
                        None => {
                            g.without_into(1 - t, ro, deals[i].card, &mut ro2);
                            value(g, &children[i], mode, t, &ro2, &mut sub);
                        }
                        Some(swap) => {
                            let mut swapped = take(ro.len());
                            for (s, &to) in swapped.iter_mut().zip(&g.swaps[swap][1 - t]) {
                                *s = ro[to as usize];
                            }
                            g.without_into(1 - t, &swapped, deals[i].card, &mut ro2);
                            let mut back = take(out.len());
                            value(g, &children[i], mode, t, &ro2, &mut back);
                            for (s, &to) in sub.iter_mut().zip(&g.swaps[swap][t]) {
                                *s = back[to as usize];
                            }
                        }
                    }
                    sub
                })
                .collect();
            // a combo that holds a run's card has a value of zero in it
            out.fill(0.0);
            for sub in &subs {
                for (o, x) in out.iter_mut().zip(sub.iter()) {
                    *o += x;
                }
            }
            for o in out.iter_mut() {
                *o /= *cards;
            }
        }
        Node::Decision {
            player,
            children,
            sum,
            ..
        } => {
            let p = *player;
            let a = children.len();
            let m = g.combos[p].len();
            // the best response needs no strategy at its own decisions
            let mut s = take(if p == t && mode == Mode::Best { 0 } else { a * m });
            if !s.is_empty() {
                read_cells(sum, |sum| average_into(sum, a, m, &mut s));
            }
            let n = out.len();
            let mut sub = take(n);
            if p == t {
                out.fill(if mode == Mode::Best {
                    f32::NEG_INFINITY
                } else {
                    0.0
                });
                let mut ends = take(a * n);
                g.terminals(children, t, ro, &mut ends);
                for (k, child) in children.iter().enumerate() {
                    let sub = if child.is_terminal() {
                        &ends[k * n..(k + 1) * n]
                    } else {
                        value(g, child, mode, t, ro, &mut sub);
                        &sub[..]
                    };
                    match mode {
                        Mode::Best => {
                            for (o, x) in out.iter_mut().zip(sub) {
                                *o = o.max(*x);
                            }
                        }
                        Mode::Average => {
                            for ((o, x), y) in out.iter_mut().zip(&s[k * m..(k + 1) * m]).zip(sub) {
                                *o += x * y;
                            }
                        }
                    }
                }
            } else {
                out.fill(0.0);
                let mut r = take(ro.len());
                for (k, child) in children.iter().enumerate() {
                    scale_into(ro, &s, k, &mut r);
                    value(g, child, mode, t, &r, &mut sub);
                    for (o, x) in out.iter_mut().zip(sub.iter()) {
                        *o += x;
                    }
                }
            }
        }
    }
}

/// Root value of player `t`'s values `out`, per unit of hand pairs.
fn root_value(g: &Game, t: usize, out: &[f32]) -> f64 {
    let wt = g.weights(t);
    let wo = g.weights(1 - t);
    let (total, pc) = g.card_sums(1 - t, &wo);
    let (mut v, mut norm) = (0.0f64, 0.0f64);
    for h in 0..wt.len() {
        v += (wt[h] * out[h]) as f64;
        norm += (wt[h] * g.compatible(t, h, &wo, total, &pc)) as f64;
    }
    v / norm
}

/// Nash distance as a percent of the pot: the mean of what each player's
/// best response gains.
pub fn exploitability(g: &Game, root: &Node) -> f64 {
    let mut best = 0.0;
    for t in 0..2 {
        let mut out = vec![0.0; g.combos[t].len()];
        value(g, root, Mode::Best, t, &g.weights(1 - t), &mut out);
        best += root_value(g, t, &out);
    }
    (best - g.pot as f64) / 2.0 / g.pot as f64 * 100.0
}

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

/// Iterations until the next exploitability check. A check costs about one
/// iteration, so after two checks it fits exploitability falling as `t^-k`
/// and waits for half the iterations that fit says are left, from 10 to 100.
fn check_gap(last: Option<(u32, f64)>, it: u32, expl: f64, target: f64) -> u32 {
    let Some((before, was)) = last else { return 10 };
    if !(expl.is_finite() && was.is_finite() && expl > 0.0 && target > 0.0 && was > expl) {
        return 10;
    }
    let k = (was / expl).ln() / (it as f64 / before as f64).ln();
    let needed = it as f64 * (expl / target).powf(1.0 / k) - it as f64;
    ((needed / 2.0).max(0.0) as u32).clamp(10, 100)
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
    /// on their average strategies. None when the opponent's range holds no
    /// hand the combo can be dealt against.
    pub ev: Option<f32>,
}

/// Player `t`'s combos with their values at the root.
pub fn root_values(g: &Game, root: &Node, t: usize) -> Vec<RootValue> {
    let wo = g.weights(1 - t);
    let mut values = vec![0.0; g.combos[t].len()];
    value(g, root, Mode::Average, t, &wo, &mut values);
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
                actions,
                children,
                sum,
                ..
            } => {
                let k = pick(actions, step)?;
                let s = average(sum, actions.len(), g.combos[*player].len());
                reach[*player] = scaled(&reach[*player], &s, k);
                node = &children[k];
            }
            _ => return Err(format!("line {line:?} leaves the street before {step:?}")),
        }
    }
    let Node::Decision {
        player,
        actions,
        children,
        sum,
        ..
    } = node
    else {
        return Err(format!("line {line:?} doesn't end at a decision"));
    };
    let p = *player;
    let o = 1 - p;
    let m = g.combos[p].len();
    let s = average(sum, actions.len(), m);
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

/// Checks the spot and sets up its game.
fn prepare(spot: &Spot) -> Result<(Game, Street), String> {
    spot.validate()?;
    let board = crate::cards::parse_board(&spot.board)?;
    let street =
        Street::of(board.len()).ok_or("the board must have 3 (flop), 4 (turn) or 5 (river) cards")?;
    if street == Street::Flop && spot.flop.is_none() {
        return Err("a flop spot needs a flop menu".into());
    }
    if street != Street::River && spot.turn.is_none() {
        return Err("a flop or turn spot needs a turn menu".into());
    }
    if street != Street::Flop && (spot.flop.is_some() || spot.flop_ip.is_some()) {
        return Err("flop menus need a flop spot: give a three-card board".into());
    }
    if street == Street::River && spot.river.donk.is_some() {
        return Err("donk sizes need a flop or turn spot: on a river spot, use the river bet sizes".into());
    }
    if street != Street::Flop && spot.turn.as_ref().is_some_and(|t| t.donk.is_some()) {
        return Err("turn donk sizes need a flop spot: on a turn spot, use the turn bet sizes".into());
    }
    Ok((Game::new(spot, &board)?, street))
}

/// What a solve would need, worked out without building its tree.
#[derive(Debug, Serialize)]
pub struct Estimate {
    pub tree_nodes: usize,
    /// Megabytes of regrets and strategy sums.
    pub cells_mb: f64,
    /// Megabytes the solve holds, which `max_memory_mb` limits: the cells,
    /// the nodes and the showdown tables.
    pub total_mb: f64,
    /// Whether the tree fits `max_memory_mb` and the node limit.
    pub fits: bool,
    /// Rough seconds per iteration on two threads.
    pub seconds_per_iteration: f64,
}

/// Nanoseconds per cell and per terminal combo in an iteration on two
/// threads, exploitability checks included, measured on the bench turn spots
/// and on flops. A flop's checks cost more, because the best response
/// plays out every card a suit swap stands for.
const NANOS_PER_UNIT: f64 = 1.5;
const FLOP_NANOS_PER_UNIT: f64 = 2.0;

/// Sizes the spot's tree and memory without allocating it.
pub fn estimate(spot: &Spot) -> Result<Estimate, String> {
    let (game, street) = prepare(spot)?;
    let sizes = [game.combos[0].len(), game.combos[1].len()];
    let mut counter = Builder::counter(spot, street, sizes, &game.next);
    counter.table_bytes = game.table_bytes();
    counter.build();
    let mb = |bytes: usize| bytes as f64 / (1 << 20) as f64;
    let units = (counter.cells + counter.terminal_combos) as f64;
    Ok(Estimate {
        tree_nodes: counter.nodes,
        cells_mb: mb(counter.bytes),
        total_mb: mb(counter.bytes + counter.node_bytes + counter.table_bytes),
        fits: !counter.over_budget,
        seconds_per_iteration: units
            * 1e-9
            * if street == Street::Flop {
                FLOP_NANOS_PER_UNIT
            } else {
                NANOS_PER_UNIT
            },
    })
}

/// Builds the tree, solves until the target or the iteration cap, and reports
/// the requested lines.
pub fn solve(spot: &Spot) -> Result<Solution, String> {
    let started = Instant::now();
    let (game, street) = prepare(spot)?;
    let sizes = [game.combos[0].len(), game.combos[1].len()];
    let mut builder = Builder::new(spot, street, sizes, &game.next);
    builder.table_bytes = game.table_bytes();
    let mut root = builder.build();
    if builder.over_budget {
        return Err(format!(
            "the tree needs more than {} MB or too many nodes: use fewer sizes or narrower ranges",
            spot.max_memory_mb
        ));
    }
    let roots = [game.weights(0), game.weights(1)];
    let (mut iterations, mut expl) = (0, f64::INFINITY);
    let mut stopped = Stop::Iterations;
    let mut next_check = 10;
    let mut last_check = None;
    let target = spot.target_exploitability as f64;
    for it in 1..=spot.max_iterations {
        for t in 0..2 {
            let mut out = vec![0.0; roots[t].len()];
            train(
                &game,
                &mut root,
                t,
                &roots[t],
                &roots[1 - t],
                true,
                &mut out,
                Keep::at(it),
            );
        }
        iterations = it;
        let late = spot
            .max_seconds
            .is_some_and(|s| started.elapsed().as_secs_f64() >= s);
        if it >= next_check || it == spot.max_iterations || late {
            expl = exploitability(&game, &root);
            if expl <= target {
                stopped = Stop::Target;
                break;
            }
            if late {
                stopped = Stop::Deadline;
                break;
            }
            next_check = it + check_gap(last_check, it, expl, target);
            last_check = Some((it, expl));
        }
    }
    let nodes = spot
        .lines
        .iter()
        .map(|l| report(&game, &root, l))
        .collect::<Result<_, _>>()?;
    let root_values = spot
        .root_values
        .then(|| [0, 1].map(|t| root_values(&game, &root, t)));
    Ok(Solution {
        root_values,
        iterations,
        exploitability_pct: expl,
        seconds: started.elapsed().as_secs_f64(),
        tree_nodes: builder.nodes,
        stopped,
        nodes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The chance node after both players check.
    fn first_chance(node: &mut Node) -> &mut Node {
        match node {
            Node::Decision { children, .. } => first_chance(&mut children[0]),
            other => other,
        }
    }

    #[test]
    fn a_combo_that_holds_the_dealt_card_is_worth_nothing_below_it() {
        let spot: Spot = serde_json::from_str(
            r#"{
                "board": "Qs 9h 4d 2c",
                "oop_range": "AQ,KQs,99,44,JTs,87s,A5s",
                "ip_range": "QJs,TT,88,AJs,KQ,76s,A9s",
                "pot": 10, "stack": 30,
                "turn": {"bet": [66]}, "river": {"bet": [66]},
                "target_exploitability": 0.3, "max_iterations": 5
            }"#,
        )
        .unwrap();
        let (game, street) = prepare(&spot).unwrap();
        let sizes = [game.combos[0].len(), game.combos[1].len()];
        let mut root = Builder::new(&spot, street, sizes, &game.next).build();
        let roots = [game.weights(0), game.weights(1)];
        for it in 1..=spot.max_iterations {
            for t in 0..2 {
                let mut out = vec![0.0; sizes[t]];
                train(
                    &game,
                    &mut root,
                    t,
                    &roots[t],
                    &roots[1 - t],
                    true,
                    &mut out,
                    Keep::at(it),
                );
            }
        }
        let Node::Chance { deals, children, .. } = first_chance(&mut root) else {
            panic!("checking twice should deal the river");
        };
        let mut held = 0;
        for t in 0..2 {
            for (deal, child) in deals.iter().zip(children.iter_mut()) {
                let mut ro = vec![0.0; sizes[1 - t]];
                game.without_into(1 - t, &roots[1 - t], deal.card, &mut ro);
                let mut outs = vec![vec![1.0; sizes[t]]; 3];
                value(&game, child, Mode::Best, t, &ro, &mut outs[0]);
                value(&game, child, Mode::Average, t, &ro, &mut outs[1]);
                train(&game, child, t, &roots[t], &ro, true, &mut outs[2], Keep::at(6));
                for out in &outs {
                    assert!(out.iter().any(|&x| x != 0.0));
                    for (c, &x) in game.combos[t].iter().zip(out) {
                        if c.holds(deal.card) {
                            assert_eq!(x.to_bits(), 0, "{:?} on {}", c.cards, card_name(deal.card));
                            held += 1;
                        }
                    }
                }
            }
        }
        assert!(held > 0);
    }
}
