//! Storage for a decision node's regrets and strategy sums.

use serde::Deserialize;

/// How regrets and strategy sums are stored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Storage {
    /// 32-bit floats.
    #[default]
    F32,
    /// 16-bit integers with a scale per combo: a little over half the
    /// memory, about 15% slower, and slightly less precise.
    I16,
}

impl Storage {
    /// Bytes a regret and a strategy sum take for `cells` values over
    /// `combos` combos.
    pub fn bytes(self, cells: usize, combos: usize) -> usize {
        match self {
            Storage::F32 => 2 * 4 * cells,
            Storage::I16 => 2 * (2 * cells + combos),
        }
    }
}

/// One value per action and combo, action-major: `[action * combos + combo]`.
pub enum Cells {
    Full(Vec<f32>),
    /// Each value is its integer times its combo's scale, a power of two kept
    /// as an f32 exponent field. `seed` drives the rounding.
    Half {
        values: Vec<i16>,
        scales: Vec<u8>,
        seed: u32,
    },
}

/// The power of two with exponent field `field`.
#[inline(always)]
fn power(field: u8) -> f32 {
    f32::from_bits((field as u32) << 23)
}

impl Cells {
    pub fn zeros(cells: usize, combos: usize, storage: Storage) -> Self {
        match storage {
            Storage::F32 => Cells::Full(vec![0.0; cells]),
            Storage::I16 => Cells::Half {
                values: vec![0; cells],
                scales: vec![1; combos],
                seed: 0x9e37_79b9 ^ cells as u32,
            },
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Cells::Full(v) => v.len(),
            Cells::Half { values, .. } => values.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Writes the values into `out`.
    pub fn read(&self, out: &mut [f32]) {
        match self {
            Cells::Full(v) => out.copy_from_slice(v),
            Cells::Half { values, scales, .. } => {
                let m = scales.len().max(1);
                for (out, values) in out.chunks_mut(m).zip(values.chunks(m)) {
                    for ((o, &v), &s) in out.iter_mut().zip(values).zip(scales) {
                        *o = v as f32 * power(s);
                    }
                }
            }
        }
    }

    /// Replaces the values with `from`. 16-bit storage scales each combo to
    /// its own largest value, so a combo that rarely gets here keeps its
    /// strategy, and rounds up or down at random in proportion to the
    /// remainder, so small changes that one step can't hold still count on
    /// average.
    pub fn write(&mut self, from: &[f32]) {
        match self {
            Cells::Full(v) => v.copy_from_slice(from),
            Cells::Half { values, scales, seed } => {
                let m = scales.len().max(1);
                // a value under 2^(k+1) fits in 15 bits at scale 2^(k-14)
                scales.fill(1);
                for row in from.chunks(m) {
                    for (s, x) in scales.iter_mut().zip(row) {
                        let field = ((x.to_bits() >> 23) & 0xff) as u8;
                        *s = (*s).max(field.saturating_sub(14));
                    }
                }
                // a hash of the write and the index, so a solve rounds the
                // same way every run
                *seed = seed.wrapping_add(1);
                let base = seed.wrapping_mul(0x9e37_79b9);
                let rows = values.chunks_mut(m).zip(from.chunks(m));
                for (r, (values, from)) in rows.enumerate() {
                    let start = (r * m) as u32;
                    let cells = values.iter_mut().zip(from).zip(scales.iter());
                    for (i, ((v, &x), &s)) in cells.enumerate() {
                        let mut h = base ^ (start + i as u32);
                        h = (h ^ (h >> 16)).wrapping_mul(0x045d_9f3b);
                        h ^= h >> 16;
                        let dither = (h >> 8) as f32 * (1.0 / (1 << 24) as f32);
                        // the inverse of the scale, 2^(14-k)
                        let inverse = power(254 - s);
                        *v = (x * inverse + dither).floor() as i16;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_storage_keeps_values_to_within_a_step() {
        // the largest value is exact; the rest are within one step
        let from = [3.0, -1.5, 0.0, 0.001, -3.0];
        let mut cells = Cells::zeros(from.len(), from.len(), Storage::I16);
        cells.write(&from);
        let mut back = [0.0; 5];
        cells.read(&mut back);
        for (x, y) in from.iter().zip(back) {
            assert!((x - y).abs() <= x.abs() / 16384.0 + f32::MIN_POSITIVE, "{x} {y}");
        }
    }

    #[test]
    fn half_storage_of_zeros_reads_zeros() {
        let mut cells = Cells::zeros(3, 3, Storage::I16);
        cells.write(&[0.0; 3]);
        let mut back = [1.0; 3];
        cells.read(&mut back);
        assert_eq!(back, [0.0; 3]);
    }

    #[test]
    fn a_combo_far_below_the_others_keeps_its_strategy() {
        // two actions over two combos, the second at a millionth the reach,
        // both playing 70/30, with discounted sums as a solve keeps them
        let mut cells = Cells::zeros(4, 2, Storage::I16);
        let mut sums = [0.0f32; 4];
        for t in 1..2000 {
            cells.read(&mut sums);
            let kept = (t as f32 / (t as f32 + 1.0)).powi(3);
            for (k, share) in [0.7, 0.3].into_iter().enumerate() {
                for (h, reach) in [1.0, 1e-6].into_iter().enumerate() {
                    sums[k * 2 + h] = sums[k * 2 + h] * kept + reach * share;
                }
            }
            cells.write(&sums);
        }
        cells.read(&mut sums);
        let share = sums[1] / (sums[1] + sums[3]);
        assert!((share - 0.7).abs() < 0.01, "{share}");
    }
}
