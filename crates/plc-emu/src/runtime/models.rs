use std::{collections::HashSet, sync::Arc};

use plc_emu_core::Device;
use plc_emu_st::{Instructions, Machine, ProgramInfo};
use tokio::sync::watch;

use crate::{
    runtime::{Binding, Tasks},
    site::{DeviceConfig, WorldConfig},
};

/// The `ASSERT`s of the site's programs that failed.
#[derive(Debug, Default)]
pub struct Asserts {
    /// How many times one failed.
    pub count: u64,
    /// What the last one said, after the name of its device.
    pub last: Option<String>,
    /// Where those that failed are: each is logged the first time it fails.
    pub(super) seen: HashSet<String>,
}

/// How late the scans of a device, or of the world, start, in microseconds of real time: the
/// host was busy, or the thread that scans was with another device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Lateness {
    /// The last scan's.
    pub last_us: u64,
    /// The latest one's.
    pub max_us: u64,
    sum_us: u64,
    scans: u64,
    /// How many scans started so late that a cycle before them was left out.
    pub overruns: u64,
}

impl Lateness {
    pub(super) fn note(&mut self, late_ms: f64, overrun: bool) {
        self.last_us = (late_ms.max(0.0) * 1000.0).round() as u64;
        self.max_us = self.max_us.max(self.last_us);
        self.sum_us += self.last_us;
        self.scans += 1;
        self.overruns += u64::from(overrun);
    }

    /// The mean of every scan's.
    pub fn mean_us(&self) -> u64 {
        self.sum_us.checked_div(self.scans).unwrap_or(0)
    }
}

/// The world and its programs.
#[derive(Debug)]
pub struct World {
    pub(super) config: WorldConfig,
    pub(super) machine: Machine,
    pub(super) bindings: Vec<Binding>,
    pub(super) tasks: Tasks,
    pub(super) period_ms: f64,
    pub(super) next_ms: f64,
    /// Whether its programs run.
    pub running: bool,
    /// The error that stopped it, if one did.
    pub fault: Option<String>,
    /// How many scans it has run.
    pub scans: u64,
    /// How late its scans start.
    pub late: Lateness,
}

/// A device and its programs.
#[derive(Debug)]
pub struct Station {
    /// What the site says of it.
    pub config: DeviceConfig,
    /// The device.
    pub device: Arc<Device>,
    pub(super) machine: Option<Machine>,
    pub(super) bindings: Vec<Binding>,
    pub(super) tasks: Tasks,
    pub(super) period_ms: f64,
    pub(super) next_ms: f64,
    /// When the scan that runs ends on the hardware: its end is signalled then.
    pub(super) end_ms: Option<f64>,
    pub(super) ticks: watch::Sender<u64>,
    /// The error that stopped it, or the last one, if one did.
    pub fault: Option<String>,
    /// How many scans it has run.
    pub scans: u64,
    /// How late its scans start.
    pub late: Lateness,
    /// How long its last scan took the emulator, in microseconds of real time.
    pub last_scan_us: u64,
    /// The longest one.
    pub max_scan_us: u64,
    /// How long its last scan takes on the hardware of its vendor, in microseconds; 0
    /// when the vendor gives no processor times.
    pub hardware_scan_us: u64,
    /// The instructions of its last scan.
    pub instructions: Instructions,
}

impl Station {
    /// The scan counter its Modbus server waits on, for vendors that answer between
    /// scans.
    pub fn scans(&self) -> watch::Receiver<u64> {
        self.ticks.subscribe()
    }

    /// Its scan cycle, in milliseconds.
    pub fn period_ms(&self) -> f64 {
        self.period_ms
    }

    /// The programs it runs.
    pub fn programs(&self) -> Vec<ProgramInfo> {
        self.machine
            .as_ref()
            .map(Machine::programs)
            .unwrap_or_default()
    }
}
