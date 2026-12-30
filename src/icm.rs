//! Prize money for chip stacks by the Independent Chip Model, also called
//! Malmuth-Harville: a player finishes first in proportion to their chips,
//! and each later place goes the same way among the players still without
//! one. It knows only the stacks and the prizes.

/// The most players [`prize_money`] takes.
pub const MAX_PLAYERS: usize = 12;

/// Each player's expected prize. `prizes` starts with first place, and places
/// past its end pay nothing. Players without chips share the lowest places.
/// Every amount must be finite.
///
/// # Panics
///
/// Panics with more than [`MAX_PLAYERS`] stacks.
pub fn prize_money(stacks: &[f64], prizes: &[f64]) -> Vec<f64> {
    let players = stacks.len();
    assert!(players <= MAX_PLAYERS, "at most {MAX_PLAYERS} players");
    let prize = |place: usize| prizes.get(place).copied().unwrap_or(0.0);
    let holds = |set: usize, i: usize| set & (1 << i) != 0;
    let alive: Vec<usize> = (0..players).filter(|&i| stacks[i] > 0.0).collect();
    let mut money = vec![0.0; players];

    // the chance that the players in each set take the first places, in any order
    let mut chance = vec![0.0; 1 << players];
    chance[0] = 1.0;
    for set in 0..chance.len() {
        let place = set.count_ones() as usize;
        if chance[set] == 0.0 || place >= prizes.len() {
            continue;
        }
        let left: f64 = alive
            .iter()
            .filter(|&&i| !holds(set, i))
            .map(|&i| stacks[i])
            .sum();
        for &i in alive.iter().filter(|&&i| !holds(set, i)) {
            let next = chance[set] * stacks[i] / left;
            money[i] += next * prize(place);
            chance[set | 1 << i] += next;
        }
    }

    let busted = players - alive.len();
    if busted > 0 {
        let share = (alive.len()..players).map(prize).sum::<f64>() / busted as f64;
        for i in (0..players).filter(|&i| stacks[i] <= 0.0) {
            money[i] = share;
        }
    }
    money
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(got: &[f64], want: &[f64], within: f64) {
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() <= within, "{got:?}, want {want:?}");
        }
    }

    #[test]
    fn equal_stacks_share_the_prizes() {
        close(
            &prize_money(&[10.0; 4], &[500.0, 300.0, 200.0]),
            &[250.0; 4],
            1e-9,
        );
    }

    #[test]
    fn two_players_are_paid_in_proportion_to_chips() {
        // both have second place, and the rest goes by the chance of winning
        close(&prize_money(&[15.0, 5.0], &[650.0, 350.0]), &[575.0, 425.0], 1e-9);
    }

    /// 8, 17, 6 and 6 chips, with each place worked out by hand.
    #[test]
    fn matches_a_sum_over_finishing_orders() {
        let first = 8.0 / 37.0;
        let second = 8.0 / 37.0 * (17.0 / 20.0 + 6.0 / 31.0 + 6.0 / 31.0);
        // the pairs who can finish ahead of the player, in either order
        let ahead = |a: f64, b: f64| a / 37.0 * b / (37.0 - a) + b / 37.0 * a / (37.0 - b);
        let third = ahead(17.0, 6.0) * 8.0 / 14.0 * 2.0 + ahead(6.0, 6.0) * 8.0 / 25.0;
        let want = first * 500.0 + second * 300.0 + third * 200.0;
        let got = prize_money(&[17.0, 8.0, 6.0, 6.0], &[500.0, 300.0, 200.0]);
        assert!((got[1] - want).abs() < 1e-9, "{got:?}, want {want}");
        assert!((got.iter().sum::<f64>() - 1000.0).abs() < 1e-9);
    }

    #[test]
    fn a_player_without_chips_takes_the_lowest_place() {
        let paid = prize_money(&[20.0, 0.0, 10.0], &[500.0, 300.0, 200.0]);
        assert_eq!(paid[1], 200.0);
        assert_eq!(prize_money(&[20.0, 0.0, 10.0], &[500.0, 300.0])[1], 0.0);
        // two out on the same hand share what is left
        assert_eq!(
            prize_money(&[20.0, 0.0, 0.0], &[500.0, 300.0, 200.0]),
            [500.0, 250.0, 250.0]
        );
    }
}
