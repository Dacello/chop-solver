//! Storage for a decision node's regrets and strategy sums.

use serde::Deserialize;

/// How regrets and strategy sums are stored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Storage {
    /// 32-bit floats.
    #[default]
    F32,
    /// 16-bit integers with one scale per node: half the memory, a little
    /// slower, and slightly less precise.
    I16,
}

impl Storage {
    /// Bytes one cell takes.
    pub fn bytes(self) -> usize {
        match self {
            Storage::F32 => 4,
            Storage::I16 => 2,
        }
    }
}

/// One value per action and combo, action-major: `[action * combos + combo]`.
pub enum Cells {
    Full(Vec<f32>),
    /// Each value is `scale` times its integer. `seed` drives the rounding.
    Half {
        values: Vec<i16>,
        scale: f32,
        seed: u32,
    },
}

impl Cells {
    pub fn zeros(n: usize, storage: Storage) -> Self {
        match storage {
            Storage::F32 => Cells::Full(vec![0.0; n]),
            Storage::I16 => Cells::Half {
                values: vec![0; n],
                scale: 0.0,
                seed: 0x9e37_79b9 ^ n as u32,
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
            Cells::Half { values, scale, .. } => {
                for (o, &v) in out.iter_mut().zip(values) {
                    *o = v as f32 * scale;
                }
            }
        }
    }

    /// Replaces the values with `from`. 16-bit storage rounds up or down at
    /// random in proportion to the remainder, so small changes that one step
    /// can't hold still count on average.
    pub fn write(&mut self, from: &[f32]) {
        match self {
            Cells::Full(v) => v.copy_from_slice(from),
            Cells::Half { values, scale, seed } => {
                let top = from.iter().fold(0.0f32, |m, x| m.max(x.abs()));
                *scale = top / i16::MAX as f32;
                let inverse = if top > 0.0 { 1.0 / *scale } else { 0.0 };
                // a hash of the write and the index, so a solve rounds the
                // same way every run
                *seed = seed.wrapping_add(1);
                let base = seed.wrapping_mul(0x9e37_79b9);
                for (i, (v, &x)) in values.iter_mut().zip(from).enumerate() {
                    let mut h = base ^ i as u32;
                    h = (h ^ (h >> 16)).wrapping_mul(0x045d_9f3b);
                    h ^= h >> 16;
                    let dither = (h >> 8) as f32 * (1.0 / (1 << 24) as f32);
                    *v = (x * inverse + dither).floor() as i16;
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
        let mut cells = Cells::zeros(from.len(), Storage::I16);
        cells.write(&from);
        let mut back = [0.0; 5];
        cells.read(&mut back);
        for (x, y) in from.iter().zip(back) {
            assert!((x - y).abs() <= 3.0 / i16::MAX as f32);
        }
    }

    #[test]
    fn half_storage_of_zeros_reads_zeros() {
        let mut cells = Cells::zeros(3, Storage::I16);
        cells.write(&[0.0; 3]);
        let mut back = [1.0; 3];
        cells.read(&mut back);
        assert_eq!(back, [0.0; 3]);
    }
}
