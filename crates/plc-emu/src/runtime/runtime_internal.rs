use std::{
    path::PathBuf,
    sync::Arc,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Result, anyhow};
use plc_emu_core::{Device, EventLog, Rng, SiteTime};
use plc_emu_st::{Instructions, Machine, Unit, Value};
use tokio::sync::watch;

use crate::{
    runtime::{Asserts, Binding, Clock, Directory, Lateness, Names, Station, Tasks, World, period},
    site::{Site, fold},
    sources::Sources,
};

/// Builds the machine of `units`, with what its names stand for.
pub(super) fn build(
    units: &[Arc<Unit>],
    params: &[(String, Value)],
    names: &mut Names<'_>,
    seed: u64,
) -> Result<Option<(Machine, Vec<Binding>)>> {
    if units.is_empty() {
        return Ok(None);
    }
    let refs: Vec<&Unit> = units.iter().map(|u| u.as_ref()).collect();
    let mut machine = Machine::build(&refs, params, names).map_err(|e| anyhow!(e))?;
    machine.seed(seed);
    Ok(Some((machine, std::mem::take(&mut names.bindings))))
}

/// Every machine of a site, and the time.
#[derive(Debug)]
pub struct Runtime {
    /// The site's name.
    pub name: String,
    /// What happened.
    pub events: Arc<EventLog>,
    /// The world, if the site has one.
    pub world: Option<World>,
    /// The devices.
    pub stations: Vec<Station>,
    pub(super) directory: Directory,
    pub(super) clock: Clock,
    pub(super) rng: Rng,
    started: Instant,
    /// Counts the steps that scanned something.
    pub(super) scanned: watch::Sender<u64>,
    /// What converting PLCopen files left out.
    pub warnings: Vec<String>,
    /// The `ASSERT`s that failed.
    pub asserts: Asserts,
}

impl Runtime {
    /// The machines of `site`, ready to run in the host's time.
    pub fn build(site: &Site) -> Result<Runtime> {
        Runtime::build_in(site, SiteTime::real())
    }

    /// The machines of `site` in a time that stands still until [`Runtime::advance`] moves it:
    /// for tests, which then go the same way every run. A site without a seed takes 1.
    pub fn simulated(site: &Site) -> Result<Runtime> {
        Runtime::build_in(site, SiteTime::simulated())
    }

    fn build_in(site: &Site, time: SiteTime) -> Result<Runtime> {
        let events = Arc::new(EventLog::new(site.events));
        let seed = site.seed.or(time.is_simulated().then_some(1));
        let mut rng = seed.map_or_else(Rng::new, Rng::seeded);
        let mut sources = Sources::default();

        let mut devices = Vec::new();
        for config in &site.devices {
            let device = Device::new(
                &config.name,
                config.vendor.clone(),
                &config.maps,
                &config.access,
                events.clone(),
            )
            .map_err(|e| anyhow!("device {}: {e}", config.name))?
            .with_time(time.clone());
            for (name, value) in &config.initial {
                let tags = device.tags_named(name).ok_or_else(|| {
                    anyhow!(
                        "device {}: initial: its maps have no value {name}",
                        config.name
                    )
                })?;
                for tag in tags {
                    device
                        .image()
                        .set_scalar(tag, value)
                        .map_err(|e| anyhow!("device {}: initial: {e}", config.name))?;
                }
            }
            devices.push(Arc::new(device));
        }
        let directory = Directory::new(devices);

        let world = match &site.world {
            None => None,
            Some(config) => {
                let units = sources.load_all(&config.programs)?;
                let mut names = Names {
                    me: None,
                    directory: &directory,
                    world: None,
                    consts: Vec::new(),
                    bindings: Vec::new(),
                };
                match build(&units, &config.params, &mut names, rng.next_u64())
                    .map_err(|e| anyhow!("world: {e}"))?
                {
                    None => None,
                    Some((machine, bindings)) => {
                        let programs = machine.programs();
                        let period_ms = period(Some(config.scan), &programs, config.scan);
                        Some(World {
                            config: config.clone(),
                            tasks: Tasks::new(&programs),
                            machine,
                            bindings,
                            period_ms,
                            // In a part that does not run it, it is never due.
                            next_ms: if config.here { 0.0 } else { f64::INFINITY },
                            running: config.here,
                            fault: None,
                            scans: 0,
                            late: Lateness::default(),
                        })
                    }
                }
            }
        };

        let mut stations = Vec::new();
        for (at, config) in site.devices.iter().enumerate() {
            // The programs of a device run where it does.
            let files: &[PathBuf] = if config.here { &config.programs } else { &[] };
            let units = sources.load_all(files)?;
            let mut names = Names {
                me: Some(at),
                directory: &directory,
                world: world.as_ref().map(|w| &w.machine),
                consts: vec![
                    ("EMU_INDEX".into(), Value::Int(i64::from(config.index))),
                    ("EMU_UNIT_ID".into(), Value::Int(i64::from(config.unit_id))),
                ],
                bindings: Vec::new(),
            };
            let built = build(&units, &config.params, &mut names, rng.next_u64())
                .map_err(|e| anyhow!("device {}: {e}", config.name))?;
            let (machine, bindings) = built.map_or((None, Vec::new()), |(m, b)| (Some(m), b));
            let programs = machine.as_ref().map(Machine::programs).unwrap_or_default();
            let period_ms = period(config.scan, &programs, config.vendor.scan.0);
            // Devices do not start in step: each at its own moment of its first period. One that
            // runs in another part of the site is never due here.
            let start = rng.unit() * period_ms;
            let next_ms = if config.here { start } else { f64::INFINITY };
            stations.push(Station {
                config: config.clone(),
                device: directory.devices[at].clone(),
                machine,
                bindings,
                tasks: Tasks::new(&programs),
                period_ms,
                next_ms,
                end_ms: None,
                ticks: watch::channel(0).0,
                fault: None,
                scans: 0,
                late: Lateness::default(),
                last_scan_us: 0,
                max_scan_us: 0,
                hardware_scan_us: 0,
                instructions: Instructions::default(),
            });
        }

        let clock = Clock {
            scale: if time.is_simulated() {
                1.0
            } else {
                site.time_scale
            },
            time,
            start_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64() * 1000.0),
        };
        let mut runtime = Runtime {
            name: site.name.clone(),
            events,
            world,
            stations,
            directory,
            clock,
            rng,
            started: Instant::now(),
            scanned: watch::channel(0).0,
            warnings: sources.warnings,
            asserts: Asserts::default(),
        };
        runtime.cold_start_all();
        Ok(runtime)
    }

    /// Changes whenever something here has scanned, which is when programs have changed values.
    pub(crate) fn scanned(&self) -> watch::Receiver<u64> {
        self.scanned.subscribe()
    }

    /// Seconds since the runtime was built, in real time.
    pub fn uptime(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    /// The time of the site, in milliseconds since it started.
    pub fn sim_ms(&self) -> f64 {
        self.clock.sim_ms()
    }

    /// Whether the site's time passes only when [`Runtime::advance`] moves it.
    pub fn is_simulated(&self) -> bool {
        self.clock.time.is_simulated()
    }

    /// The device named `name`, by its place.
    pub fn station(&self, name: &str) -> Option<usize> {
        let folded = fold(name);
        self.stations
            .iter()
            .position(|s| fold(&s.config.name) == folded)
    }
}
