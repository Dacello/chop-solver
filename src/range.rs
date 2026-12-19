//! Weighted hole-card ranges: "AA,AKs:0.5,AKo,AhKh:0.02".

use crate::cards::{parse_card, parse_rank, Card};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Combo {
    pub cards: [Card; 2],
    pub weight: f32,
}

impl Combo {
    pub fn holds(&self, card: Card) -> bool {
        self.cards[0] == card || self.cards[1] == card
    }

    pub fn overlaps(&self, other: &Combo) -> bool {
        self.holds(other.cards[0]) || self.holds(other.cards[1])
    }
}

/// Every combo a token names: a pair ("QQ"), suited ("AKs"), offsuit ("AKo"),
/// both ("AK") or one exact combo ("AhKh").
fn token_combos(token: &str) -> Result<Vec<[Card; 2]>, String> {
    if !token.is_ascii() {
        return Err(format!("range token {token:?} must be plain ASCII"));
    }
    let chars: Vec<char> = token.chars().collect();
    if chars.len() == 4 {
        let a = parse_card(&token[0..2])?;
        let b = parse_card(&token[2..4])?;
        if a == b {
            return Err(format!("{token:?} repeats a card"));
        }
        return Ok(vec![[a, b]]);
    }
    if chars.len() < 2 || chars.len() > 3 {
        return Err(format!(
            "range token {token:?} is not a hand like AKs, QQ or AhKh"
        ));
    }
    let (r1, r2) = (parse_rank(chars[0])?, parse_rank(chars[1])?);
    let kind = chars.get(2).copied();
    match (kind, r1 == r2) {
        (None, _) | (Some('s'), false) | (Some('o'), false) => {}
        (Some(other), _) => return Err(format!("{token:?}: unknown suffix {other:?}")),
    }
    let mut out = Vec::new();
    for s1 in 0..4u8 {
        for s2 in 0..4u8 {
            let (a, b) = (r1 * 4 + s1, r2 * 4 + s2);
            let keep = if r1 == r2 {
                kind.is_none() && s1 < s2
            } else {
                match kind {
                    Some('s') => s1 == s2,
                    Some('o') => s1 != s2,
                    _ => true,
                }
            };
            if keep {
                out.push([a, b]);
            }
        }
    }
    Ok(out)
}

/// Parses a range and drops combos that hold a dead card. When two tokens name
/// the same combo, the later one's weight wins. Zero-weight combos are left out.
pub fn parse_range(text: &str, dead: &[Card]) -> Result<Vec<Combo>, String> {
    let mut weights: BTreeMap<(Card, Card), f32> = BTreeMap::new();
    for raw in text.split(',') {
        let item = raw.trim();
        if item.is_empty() {
            continue;
        }
        let (hand, weight) = match item.split_once(':') {
            Some((h, w)) => {
                let w: f32 = w.trim().parse().map_err(|_| format!("{item:?}: bad weight"))?;
                if !(0.0..=1.0).contains(&w) {
                    return Err(format!("{item:?}: weight must be between 0 and 1"));
                }
                (h.trim(), w)
            }
            None => (item, 1.0),
        };
        for [a, b] in token_combos(hand)? {
            weights.insert((a.min(b), a.max(b)), weight);
        }
    }
    Ok(weights
        .into_iter()
        .filter(|&((a, b), w)| w > 0.0 && !dead.contains(&a) && !dead.contains(&b))
        .map(|((a, b), weight)| Combo {
            cards: [b, a],
            weight,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::parse_board;

    #[test]
    fn counts_combos() {
        assert_eq!(parse_range("QQ", &[]).unwrap().len(), 6);
        assert_eq!(parse_range("AKs", &[]).unwrap().len(), 4);
        assert_eq!(parse_range("AKo", &[]).unwrap().len(), 12);
        assert_eq!(parse_range("AK", &[]).unwrap().len(), 16);
        assert_eq!(parse_range("AhKh", &[]).unwrap().len(), 1);
    }

    #[test]
    fn drops_dead_cards_and_keeps_later_weights() {
        let board = parse_board("As Kd 2c").unwrap();
        let r = parse_range("AA,AKs:0.5,AhKh:0.02", &board).unwrap();
        assert_eq!(r.len(), 3 + 2);
        let ahkh = r
            .iter()
            .find(|c| c.holds(parse_card("Ah").unwrap()) && c.holds(parse_card("Kh").unwrap()));
        assert_eq!(ahkh.unwrap().weight, 0.02);
    }

    #[test]
    fn rejects_bad_tokens() {
        assert!(parse_range("AKx", &[]).is_err());
        assert!(parse_range("AA:2", &[]).is_err());
        assert!(parse_range("22+", &[]).is_err());
        assert!(parse_range("Aéhh", &[]).is_err());
    }
}
