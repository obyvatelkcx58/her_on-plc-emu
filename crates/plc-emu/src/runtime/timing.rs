use plc_emu_core::SiteTime;
use plc_emu_st::{ProgramInfo, Trigger};

/// The time of the site: milliseconds since it started, faster than real time if it says.
#[derive(Debug, Clone)]
pub(super) struct Clock {
    pub(super) time: SiteTime,
    pub(super) start_unix_ms: f64,
    /// How much faster than the host's time; 1 in simulated time, which has no pace.
    pub(super) scale: f64,
}

impl Clock {
    pub(super) fn sim_ms(&self) -> f64 {
        self.time.ms() * self.scale
    }

    /// What a device's own clock shows at `sim_ms`, in milliseconds since 1970.
    pub(super) fn unix_ms(&self, sim_ms: f64, offset: f64, drift_ppm: f64) -> i64 {
        (self.start_unix_ms + sim_ms + offset * 1000.0 + drift_ppm * 1e-6 * sim_ms) as i64
    }
}

/// When the programs of a machine are due: each at its task's interval, or every scan.
#[derive(Debug, Clone)]
pub(super) struct Tasks {
    intervals: Vec<Option<f64>>,
    /// The moment each program is due at by its interval; none before it runs first.
    next: Vec<Option<f64>>,
}

impl Tasks {
    pub(super) fn new(programs: &[ProgramInfo]) -> Tasks {
        Tasks {
            intervals: programs
                .iter()
                .map(|p| p.interval_ms.map(|ms| ms as f64))
                .collect(),
            next: vec![None; programs.len()],
        }
    }

    /// Whether program `index` runs in the scan at `now`, which is due every `period`.
    pub(super) fn due(&mut self, index: usize, trigger: Trigger, now: f64, period: f64) -> bool {
        match trigger {
            Trigger::None => {}
            Trigger::Rose => return true,
            Trigger::On => return false,
            Trigger::Off if self.intervals[index].is_none() => return false,
            Trigger::Off => {}
        }
        let Some(interval) = self.intervals[index] else {
            return true;
        };
        let moment = self.next[index].unwrap_or(now);
        // Half a scan early is on time: a task runs at the scan nearest its moment.
        if now < moment - period / 2.0 {
            return false;
        }
        // The moments are an interval apart, whichever scans they fall to; missed ones are left
        // out.
        let after = moment + interval;
        self.next[index] = Some(if after > now { after } else { now + interval });
        true
    }

    /// Whether program `index`, of a higher priority than the one that runs, interrupts it at
    /// `at`: at the edge of its variable, or when the moment of its interval comes.
    pub(super) fn interrupts(&mut self, index: usize, trigger: Trigger, at: f64) -> bool {
        match trigger {
            Trigger::Rose => return true,
            Trigger::On => return false,
            Trigger::None | Trigger::Off => {}
        }
        let (Some(interval), Some(moment)) = (self.intervals[index], self.next[index]) else {
            return false;
        };
        if at < moment {
            return false;
        }
        let after = moment + interval;
        self.next[index] = Some(if after > at { after } else { at + interval });
        true
    }

    pub(super) fn reset(&mut self) {
        self.next.iter_mut().for_each(|next| *next = None);
    }
}

/// The period of a machine: what the site says, or its tasks' shortest interval, or `fallback`,
/// at which the programs without a task run and the edges that tasks wait for are looked for.
pub(super) fn period(set: Option<f64>, programs: &[ProgramInfo], fallback: f64) -> f64 {
    if let Some(seconds) = set {
        return seconds * 1000.0;
    }
    let fallback = fallback * 1000.0;
    let shortest = programs
        .iter()
        .filter_map(|p| p.interval_ms)
        .min()
        .map_or(fallback, |ms| (ms as f64).max(1.0));
    if programs.iter().any(|p| p.interval_ms.is_none() && !p.event) {
        fallback
    } else if programs.iter().any(|p| p.event) {
        shortest.min(fallback)
    } else {
        shortest
    }
}

/// The shortest scan of a cyclic task on the emulator, in milliseconds: shorter cycles would
/// cost the host more than they show.
pub(super) const CYCLIC_FLOOR_MS: f64 = 1.0;

/// The next moment of a cycle: one period after the last, or now, if the thread fell behind.
pub(super) fn later(next: f64, period: f64, now: f64) -> f64 {
    let after = next + period;
    if after < now { now } else { after }
}
