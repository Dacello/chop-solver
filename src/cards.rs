//! Cards as `rank * 4 + suit`, ranks 2 to A as 0 to 12, suits c, d, h, s.

pub type Card = u8;

const RANKS: &[u8; 13] = b"23456789TJQKA";
const SUITS: &[u8; 4] = b"cdhs";

pub fn rank(card: Card) -> u8 {
    card >> 2
}

pub fn suit(card: Card) -> u8 {
    card & 3
}

pub fn parse_card(text: &str) -> Result<Card, String> {
    if !text.is_ascii() {
        return Err(format!("card {text:?} must be plain ASCII"));
    }
    let bytes = text.as_bytes();
    if bytes.len() != 2 {
        return Err(format!("card {text:?} must be a rank and a suit, like Ah"));
    }
    let r = RANKS
        .iter()
        .position(|&c| c == bytes[0].to_ascii_uppercase())
        .ok_or_else(|| format!("card {text:?} has an unknown rank"))?;
    let s = SUITS
        .iter()
        .position(|&c| c == bytes[1].to_ascii_lowercase())
        .ok_or_else(|| format!("card {text:?} has an unknown suit"))?;
    Ok((r * 4 + s) as Card)
}

pub fn card_name(card: Card) -> String {
    format!(
        "{}{}",
        RANKS[rank(card) as usize] as char,
        SUITS[suit(card) as usize] as char
    )
}

pub fn rank_char(r: u8) -> char {
    RANKS[r as usize] as char
}

pub fn parse_rank(c: char) -> Result<u8, String> {
    RANKS
        .iter()
        .position(|&x| x == c.to_ascii_uppercase() as u8)
        .map(|r| r as u8)
        .ok_or_else(|| format!("unknown rank {c:?}"))
}

pub fn parse_suit(c: char) -> Result<u8, String> {
    SUITS
        .iter()
        .position(|&x| x == c.to_ascii_lowercase() as u8)
        .map(|s| s as u8)
        .ok_or_else(|| format!("unknown suit {c:?}"))
}

/// A board written as "Ah Kd 2c", "Ah,Kd,2c" or "AhKd2c".
pub fn parse_board(text: &str) -> Result<Vec<Card>, String> {
    if !text.is_ascii() {
        return Err(format!("board {text:?} must be plain ASCII"));
    }
    let compact: String = text.chars().filter(|c| !c.is_whitespace() && *c != ',').collect();
    if !compact.len().is_multiple_of(2) {
        return Err(format!("board {text:?} has a dangling character"));
    }
    let cards = (0..compact.len())
        .step_by(2)
        .map(|i| parse_card(&compact[i..i + 2]))
        .collect::<Result<Vec<_>, _>>()?;
    for (i, c) in cards.iter().enumerate() {
        if cards[..i].contains(c) {
            return Err(format!("board {text:?} repeats {}", card_name(*c)));
        }
    }
    Ok(cards)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_every_card() {
        for c in 0..52u8 {
            assert_eq!(parse_card(&card_name(c)).unwrap(), c);
        }
    }

    #[test]
    fn parses_boards_in_every_spelling() {
        let want = parse_board("Ah Kd 2c").unwrap();
        assert_eq!(parse_board("Ah,Kd,2c").unwrap(), want);
        assert_eq!(parse_board("AhKd2c").unwrap(), want);
        assert!(parse_board("Ah Ah").is_err());
        assert!(parse_board("AhKéd2c3s").is_err());
    }
}
