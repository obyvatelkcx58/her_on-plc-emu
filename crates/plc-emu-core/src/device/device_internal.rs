use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::{
    device::{Comm, Stats, Tag, TagArray, TagId, put},
    events::EventLog,
    memory::Memory,
    time::SiteTime,
    vendor::Vendor,
};

#[derive(Debug)]
pub(super) struct State {
    pub(super) memory: Memory,
    pub(super) forces: BTreeMap<TagId, f64>,
    pub(super) comm: Comm,
    /// When the disturbance ends, in milliseconds of the site's time.
    pub(super) comm_until: Option<f64>,
}

impl State {
    /// Puts what is forced back in its place, after a write of raw registers.
    pub(super) fn keep_forced(&mut self, tags: &[Tag]) {
        for (tag, value) in &self.forces {
            put(&tags[*tag], &mut self.memory, *value);
        }
    }
}

/// How many overlapping values a device notes one by one.
pub(super) const OVERLAP_NOTES: usize = 10;

/// One emulated controller.
#[derive(Debug)]
pub struct Device {
    pub(super) name: String,
    pub(super) vendor: Vendor,
    pub(super) tags: Vec<Tag>,
    pub(super) by_name: HashMap<String, TagId>,
    pub(super) by_folded_name: HashMap<String, TagId>,
    pub(super) arrays: HashMap<String, TagArray>,
    /// The points of each area, as (first register, last register, tag), by first register.
    pub(super) cover: [Vec<(u16, u16, TagId)>; 4],
    /// The most registers a point takes.
    pub(super) span: u16,
    pub(super) state: Mutex<State>,
    pub(super) events: Arc<EventLog>,
    pub(super) stats: Stats,
    pub(super) notes: Vec<String>,
    pub(super) running: AtomicBool,
}

impl Device {
    /// The same device in the time of its site. Without it a device lives in the host's time;
    /// in a simulated one, how long it was idle and how long its communication is disturbed
    /// are counted in the time a test moves.
    pub fn with_time(mut self, time: SiteTime) -> Device {
        self.stats.time = time;
        self
    }

    /// The time it lives in.
    pub fn time(&self) -> &SiteTime {
        &self.stats.time
    }

    /// Whether its programs run: a controller in STOP still answers, with the values it
    /// stopped at.
    pub fn running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    /// Says whether its programs run.
    pub fn set_running(&self, running: bool) {
        self.running.store(running, Ordering::Relaxed);
    }

    /// Its name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// How it behaves on the wire.
    pub fn vendor(&self) -> &Vendor {
        &self.vendor
    }

    /// Its tags.
    pub fn tags(&self) -> &[Tag] {
        &self.tags
    }

    /// The tag named `name`, exactly.
    pub fn tag(&self, name: &str) -> Option<TagId> {
        self.by_name.get(name).copied()
    }

    /// The tag whose name is `folded` when written in upper case: how a program, which does not
    /// tell `flow` from `FLOW`, finds it.
    pub fn tag_folded(&self, folded: &str) -> Option<TagId> {
        self.by_folded_name.get(folded).copied()
    }

    /// The array named `name`, exactly: a point with a `count`, whose elements are tags named
    /// `name[1]`, `name[2]`, ...
    pub fn array(&self, name: &str) -> Option<&TagArray> {
        self.arrays.get(name)
    }

    /// Its arrays, by name.
    pub fn arrays(&self) -> impl Iterator<Item = (&str, &TagArray)> {
        self.arrays
            .iter()
            .map(|(name, array)| (name.as_str(), array))
    }

    /// The tags named `name`: the one, or every element of the array.
    pub fn tags_named(&self, name: &str) -> Option<std::ops::Range<TagId>> {
        match self.arrays.get(name) {
            Some(array) => Some(array.tags()),
            None => self.tag(name).map(|tag| tag..tag + 1),
        }
    }

    /// What is odd about its maps: unknown keys, overlapping values.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// What masters did.
    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    /// The event log it writes to.
    pub fn events(&self) -> &Arc<EventLog> {
        &self.events
    }

    /// Disturbs the device's communication, for `seconds` or until set again.
    pub fn set_comm(&self, comm: Comm, seconds: Option<f64>) {
        let mut state = self.lock();
        state.comm = comm;
        state.comm_until = seconds
            .filter(|s| s.is_finite() && *s > 0.0)
            .map(|s| self.stats.time.ms() + s * 1000.0);
    }

    /// How the device's communication is disturbed now.
    pub fn comm(&self) -> Comm {
        let mut state = self.lock();
        if state
            .comm_until
            .is_some_and(|until| self.stats.time.ms() >= until)
        {
            state.comm = Comm::Normal;
            state.comm_until = None;
        }
        state.comm
    }
}
