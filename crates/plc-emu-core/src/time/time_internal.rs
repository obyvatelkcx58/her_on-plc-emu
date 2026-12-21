//! The time of a site: the host's, or one that a test moves.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

/// The time of a site, in milliseconds since it started.
///
/// Real time passes by itself. Simulated time stands still until [`SiteTime::move_to`] moves it:
/// a test that moves it runs as fast as the host computes, and goes the same way every run,
/// whatever else the host does.
#[derive(Debug, Clone)]
pub struct SiteTime(Kind);

#[derive(Debug, Clone)]
enum Kind {
    Real(Instant),
    /// The bits of the milliseconds, an `f64`: a moment it is moved to reads back as it was given.
    Simulated(Arc<AtomicU64>),
}

impl SiteTime {
    /// The host's time, from now.
    pub fn real() -> SiteTime {
        SiteTime(Kind::Real(Instant::now()))
    }

    /// A time that stands at 0 until it is moved.
    pub fn simulated() -> SiteTime {
        SiteTime(Kind::Simulated(Arc::new(AtomicU64::new(0))))
    }

    /// Whether it passes only when it is moved.
    pub fn is_simulated(&self) -> bool {
        matches!(self.0, Kind::Simulated(_))
    }

    /// The milliseconds since the site started.
    pub fn ms(&self) -> f64 {
        match &self.0 {
            Kind::Real(start) => start.elapsed().as_secs_f64() * 1000.0,
            Kind::Simulated(bits) => f64::from_bits(bits.load(Ordering::Relaxed)),
        }
    }

    /// Moves a simulated time on to `ms`, never back. Real time takes no orders.
    pub fn move_to(&self, ms: f64) {
        if let Kind::Simulated(bits) = &self.0
            && ms.is_finite()
            && ms > 0.0
        {
            // The bits of positive numbers are in the order of the numbers.
            bits.fetch_max(ms.to_bits(), Ordering::Relaxed);
        }
    }
}

impl Default for SiteTime {
    fn default() -> SiteTime {
        SiteTime::real()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulated_time_stands_still_until_it_is_moved() {
        let time = SiteTime::simulated();
        let shared = time.clone();
        assert!(time.is_simulated() && time.ms() == 0.0);
        time.move_to(37.123_456_789);
        assert_eq!(shared.ms(), 37.123_456_789);
        time.move_to(12.0);
        time.move_to(f64::NAN);
        assert_eq!(shared.ms(), 37.123_456_789, "never back");
    }

    #[test]
    fn real_time_passes_by_itself() {
        let time = SiteTime::real();
        assert!(!time.is_simulated());
        time.move_to(1e9);
        assert!(time.ms() < 1e6);
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert!(time.ms() >= 2.0);
    }
}
