//! Scratch buffers that threads reuse, so training doesn't allocate at
//! every node.

thread_local! {
    /// Spare buffers, so training doesn't allocate at every node.
    static POOL: std::cell::RefCell<Vec<Vec<f32>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Buffers a thread keeps; more are dropped. Rayon hands buffers between
/// threads, so an uncapped pool grows on whichever thread collects them.
const POOL_CAP: usize = 16;

/// A scratch buffer from the pool of the thread that asked. It goes to the
/// pool of the thread that drops it.
pub(super) struct Buf {
    all: Vec<f32>,
    len: usize,
}

/// A buffer of length `n` holding whatever its last user left in it.
pub(super) fn take(n: usize) -> Buf {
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
