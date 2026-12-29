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

/// A hand class: two ranks and an optional `s` or `o` suffix.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Class {
    high: u8,
    low: u8,
    kind: Option<char>,
}

fn parse_class(token: &str) -> Result<Class, String> {
    let chars: Vec<char> = token.chars().collect();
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
    Ok(Class {
        high: r1.max(r2),
        low: r1.min(r2),
        kind,
    })
}

fn class_combos(c: Class) -> Vec<[Card; 2]> {
    let mut out = Vec::new();
    for s1 in 0..4u8 {
        for s2 in 0..4u8 {
            let (a, b) = (c.high * 4 + s1, c.low * 4 + s2);
            let keep = if c.high == c.low {
                s1 < s2
            } else {
                match c.kind {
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
    out
}

/// The classes from `from` to `to`, both included: pairs step both ranks,
/// other hands step the low rank and keep the high one.
fn class_span(token: &str, from: Class, to: Class) -> Result<Vec<Class>, String> {
    let pairs = from.high == from.low && to.high == to.low;
    let same_high = from.high == to.high && from.high != from.low && to.high != to.low;
    if !(pairs || (same_high && from.kind == to.kind)) {
        return Err(format!(
            "{token:?}: a span joins two pairs, or two hands with the same top card and suffix"
        ));
    }
    let (lo, hi) = (from.low.min(to.low), from.low.max(to.low));
    Ok((lo..=hi)
        .map(|r| Class {
            high: if pairs { r } else { from.high },
            low: r,
            kind: from.kind,
        })
        .collect())
}

/// Every combo a token names: a pair ("QQ"), suited ("AKs"), offsuit ("AKo"),
/// both ("AK") or one exact combo ("AhKh"). A trailing `+` takes pairs up to
/// aces and other hands up to one rank below the top card ("22+", "A2s+"), and
/// a dash spans two hands ("TT-77", "KTo-K8o").
fn token_combos(token: &str) -> Result<Vec<[Card; 2]>, String> {
    if !token.is_ascii() {
        return Err(format!("range token {token:?} must be plain ASCII"));
    }
    if token.len() == 4 && !token.contains(['+', '-']) {
        let a = parse_card(&token[0..2])?;
        let b = parse_card(&token[2..4])?;
        if a == b {
            return Err(format!("{token:?} repeats a card"));
        }
        return Ok(vec![[a, b]]);
    }
    let classes = if let Some(base) = token.strip_suffix('+') {
        let base = base.trim();
        if base.is_empty() {
            return Err(format!("{token:?}: a + needs a hand before it, like 22+"));
        }
        let c = parse_class(base)?;
        let top = if c.high == c.low { 12 } else { c.high - 1 };
        let last = Class {
            high: if c.high == c.low { top } else { c.high },
            low: top,
            kind: c.kind,
        };
        class_span(token, c, last)?
    } else if let Some((a, b)) = token.split_once('-') {
        class_span(token, parse_class(a.trim())?, parse_class(b.trim())?)?
    } else {
        vec![parse_class(token)?]
    };
    Ok(classes.into_iter().flat_map(class_combos).collect())
}

/// Parses a range and drops combos that hold a dead card. When two tokens name
/// the same combo, the later one's weight wins. Zero-weight combos are left out.
pub fn parse_range(text: &str, dead: &[Card]) -> Result<Vec<Combo>, String> {
    let mut combos = parse_combos(text, dead)?;
    combos.retain(|c| c.weight > 0.0);
    Ok(combos)
}

/// `parse_range` with the zero-weight combos kept.
pub(crate) fn parse_combos(text: &str, dead: &[Card]) -> Result<Vec<Combo>, String> {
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
        .filter(|&((a, b), _)| !dead.contains(&a) && !dead.contains(&b))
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
        assert!(parse_range("22+-33", &[]).is_err());
        assert!(parse_range("KTo-QTo", &[]).is_err());
        assert!(parse_range("KTs-K8o", &[]).is_err());
        assert!(parse_range("22-AK", &[]).is_err());
        assert!(parse_range("A2s-K5s", &[]).is_err());
        assert!(parse_range("22-AKs", &[]).is_err());
        assert!(parse_range("AK-AA", &[]).is_err());
        assert!(parse_range("AK-AQs", &[]).is_err());
        let bare = parse_range("+", &[]).unwrap_err();
        assert!(bare.contains("needs a hand"), "{bare}");
        assert!(parse_range("Aéhh", &[]).is_err());
    }

    fn same(a: &str, b: &str) {
        assert_eq!(
            parse_range(a, &[]).unwrap(),
            parse_range(b, &[]).unwrap(),
            "{a} vs {b}"
        );
    }

    #[test]
    fn expands_shorthand() {
        same("22+", "22,33,44,55,66,77,88,99,TT,JJ,QQ,KK,AA");
        same("A2s+", "A2s,A3s,A4s,A5s,A6s,A7s,A8s,A9s,ATs,AJs,AQs,AKs");
        same("KTo-K8o", "KTo,K9o,K8o");
        same("K8o-KTo", "KTo,K9o,K8o");
        same("TT-77", "77,88,99,TT");
        same("QJ+", "QJ");
        same("T9s+", "T9s");
        same("AA+", "AA");
        same(
            "22+,A2s+,KTo-K8o,QJs:0.5",
            "22,33,44,55,66,77,88,99,TT,JJ,QQ,KK,AA,\
             A2s,A3s,A4s,A5s,A6s,A7s,A8s,A9s,ATs,AJs,AQs,AKs,KTo,K9o,K8o,QJs:0.5",
        );
        assert_eq!(parse_range("22+", &[]).unwrap().len(), 78);
    }

    #[test]
    fn shorthand_takes_spaces_lowercase_and_other_span_kinds() {
        same("TT - 77", "TT-77");
        same("22 +", "22+");
        same("a2s+", "A2s+");
        same("kto-k8o", "KTo-K8o");
        same("K9s-K6s", "K9s,K8s,K7s,K6s");
        same("AK-AQ", "AK,AQ");
    }

    #[test]
    fn later_weights_win_over_shorthand() {
        same(
            "A2s+:0.5,AKs",
            "A2s:0.5,A3s:0.5,A4s:0.5,A5s:0.5,A6s:0.5,A7s:0.5,\
              A8s:0.5,A9s:0.5,ATs:0.5,AJs:0.5,AQs:0.5,AKs",
        );
        same("AKs,A2s+:0.5", "A2s+:0.5");
    }
}
