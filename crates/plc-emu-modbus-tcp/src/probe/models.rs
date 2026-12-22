use std::time::Duration;

/// What to ask, and how much of it.
#[derive(Debug, Clone)]
pub struct Options {
    /// The unit id to ask.
    pub unit: u8,
    /// A holding register that exists: the reads that are timed ask for it.
    pub address: u16,
    /// How many requests each series of timed requests has.
    pub samples: u32,
    /// How long to wait for one answer.
    pub timeout: Duration,
    /// A holding register whose value changes, to see how often it does.
    pub watch: Option<u16>,
    /// How long to watch it.
    pub watch_for: Duration,
    /// How many connections to open at once, to find the limit; 0 leaves the test out. On a
    /// controller in service this can lock another master out for a moment.
    pub connections: u32,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            unit: 1,
            address: 0,
            samples: 200,
            timeout: Duration::from_secs(2),
            watch: None,
            watch_for: Duration::from_secs(10),
            connections: 0,
        }
    }
}

/// How long answers took, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Latency {
    /// How many answers were timed.
    pub count: usize,
    /// The quickest.
    pub min: f64,
    /// The one in the middle.
    pub median: f64,
    /// The one 95 in 100 are quicker than.
    pub p95: f64,
    /// The slowest.
    pub max: f64,
}

impl Latency {
    /// The figures of `samples`, in milliseconds.
    pub fn of(samples: &[f64]) -> Latency {
        if samples.is_empty() {
            return Latency::default();
        }
        let mut sorted = samples.to_vec();
        sorted.sort_by(f64::total_cmp);
        let at = |part: f64| sorted[((sorted.len() - 1) as f64 * part).round() as usize];
        Latency {
            count: sorted.len(),
            min: sorted[0],
            median: at(0.5),
            p95: at(0.95),
            max: sorted[sorted.len() - 1],
        }
    }
}

impl std::fmt::Display for Latency {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "min {:.1} ms, median {:.1} ms, 95% under {:.1} ms, max {:.1} ms ({} answers)",
            self.min, self.median, self.p95, self.max, self.count
        )
    }
}
