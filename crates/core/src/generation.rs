//! Generation IDs for cancelling stale work.
//!
//! Each new piece of on-screen text bumps the generation. Results that come back
//! tagged with an older generation are dropped instead of being displayed, so a
//! slow translation can never overwrite a newer line.

use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Generation(pub u64);

#[derive(Debug, Default)]
pub struct GenerationCounter(AtomicU64);

impl GenerationCounter {
    pub const fn new() -> Self {
        Self(AtomicU64::new(0))
    }

    /// A counter whose first generation is `n + 1`: a restarted producer keeps
    /// numbering above everything its predecessor sent to the same display.
    pub const fn starting_after(n: u64) -> Self {
        Self(AtomicU64::new(n))
    }

    /// Start a new generation and return it.
    pub fn bump(&self) -> Generation {
        Generation(self.0.fetch_add(1, Ordering::AcqRel) + 1)
    }

    pub fn current(&self) -> Generation {
        Generation(self.0.load(Ordering::Acquire))
    }

    /// True when `g` is still the newest generation, i.e. its result may be shown.
    pub fn is_current(&self, g: Generation) -> bool {
        self.current() == g
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_counter_can_start_above_an_earlier_one() {
        let first = GenerationCounter::new();
        first.bump();
        let last = first.bump();
        let second = GenerationCounter::starting_after(last.0);
        assert!(second.bump() > last);
    }

    #[test]
    fn stale_generation_is_rejected() {
        let counter = GenerationCounter::new();
        let first = counter.bump();
        assert!(counter.is_current(first));
        let second = counter.bump();
        assert!(!counter.is_current(first));
        assert!(counter.is_current(second));
        assert!(second > first);
    }
}
