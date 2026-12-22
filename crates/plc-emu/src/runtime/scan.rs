use std::time::{Duration, Instant};

use crate::{
    runtime::{CYCLIC_FLOOR_MS, Interrupts, Runtime, ScanHost, later},
    site::OnFault,
};

impl Runtime {
    /// The moment the next scan, or the end of one on its hardware, is due.
    fn due(&self) -> f64 {
        self.stations
            .iter()
            .map(|s| s.next_ms)
            .chain(self.stations.iter().filter_map(|s| s.end_ms))
            .chain(self.world.iter().map(|w| w.next_ms))
            .fold(f64::MAX, f64::min)
    }

    /// Moves a simulated time `ms` milliseconds on, and runs every scan that falls due on the
    /// way, each at its own moment. Does nothing to a site in the host's time.
    pub fn advance(&mut self, ms: f64) {
        if !self.is_simulated() {
            return;
        }
        let target = self.clock.time.ms() + ms.max(0.0);
        let mut done = f64::NEG_INFINITY;
        loop {
            let next = self.due();
            // What is still due after its scan has a cycle too short to add to the time: the
            // time moves on all the same.
            let at = if next > done { next } else { done + 0.001 };
            if at > target {
                break;
            }
            done = at;
            self.clock.time.move_to(at);
            self.step();
        }
        self.clock.time.move_to(target);
    }

    /// Runs what is due, and says how long the thread may sleep before something else is.
    pub fn step(&mut self) -> Duration {
        let now = self.clock.sim_ms();
        // The scans that end now on their hardware.
        for station in &mut self.stations {
            if station.end_ms.is_some_and(|end| end <= now) {
                station.end_ms = None;
                station.ticks.send_modify(|count| *count += 1);
            }
        }
        let mut scanned = false;
        if self.world.as_ref().is_some_and(|w| w.next_ms <= now) {
            self.scan_world(now);
            scanned = true;
        }
        for at in 0..self.stations.len() {
            if self.stations[at].next_ms <= now {
                self.scan_device(at, now);
                scanned = true;
            }
        }
        if scanned {
            self.scanned.send_modify(|count| *count += 1);
        }
        let next = self.due();
        if next == f64::MAX {
            return Duration::from_millis(100);
        }
        let wait = (next - self.clock.sim_ms()).max(0.0) / self.clock.scale;
        Duration::from_secs_f64(wait / 1000.0)
    }

    fn scan_world(&mut self, now: f64) {
        let Runtime {
            world,
            directory,
            events,
            asserts,
            ..
        } = self;
        let Some(world) = world.as_mut() else { return };
        if world.scans > 0 {
            world.late.note(
                (self.clock.sim_ms() - world.next_ms) / self.clock.scale,
                world.period_ms > 0.0 && world.next_ms + world.period_ms < now,
            );
        }
        world.next_ms = later(world.next_ms, world.period_ms, now);
        if !world.running {
            return;
        }
        let mut host = ScanHost {
            own: None,
            directory,
            world: None,
            bindings: &world.bindings,
            now_ms: now as i64,
            unix_ms: self.clock.unix_ms(now, 0.0, 0.0),
            idle: 0.0,
            events,
            source: "world",
            interrupts: Some(Interrupts {
                tasks: &mut world.tasks,
                hardware: None,
                go_on: false,
                faults: Vec::new(),
            }),
            asserts,
        };
        let triggers = world.machine.triggers(&mut host);
        for (index, trigger) in triggers.into_iter().enumerate() {
            let due = { host.interrupts.as_mut() }
                .is_some_and(|run| run.tasks.due(index, trigger, now, world.period_ms));
            if due && let Err(error) = world.machine.run(index, &mut host) {
                events.push("world", "fault", format!("{error}; the world stops"));
                world.fault = Some(error.to_string());
                world.running = false;
                break;
            }
        }
        world.scans += 1;
    }

    fn scan_device(&mut self, at: usize, now: f64) {
        let Runtime {
            world,
            stations,
            directory,
            events,
            clock,
            rng,
            asserts,
            ..
        } = self;
        let station = &mut stations[at];
        let jitter = station.config.vendor.timing.scan_jitter.0 * 1000.0 * rng.unit();
        // The first scan is as late as the site was to start, which says nothing of the host.
        // The others are late by the clock, not by `now`: the scans before them in this step
        // took their time.
        if station.scans > 0 {
            station.late.note(
                (clock.sim_ms() - station.next_ms) / clock.scale,
                station.period_ms > 0.0 && station.next_ms + station.period_ms + jitter < now,
            );
        }
        let planned = later(station.next_ms, station.period_ms + jitter, now);
        station.next_ms = planned;
        let device = &directory.devices[at];
        // How long the scan takes on the hardware, in milliseconds.
        let mut busy_ms = 0.0;
        if device.running()
            && let Some(machine) = station.machine.as_mut()
        {
            let begun = Instant::now();
            let clock_of = &device.vendor().clock;
            let hardware = &station.config.vendor.hardware;
            let mut host = ScanHost {
                own: Some((at, device.image())),
                directory,
                world: world.as_mut().map(|w| &mut w.machine),
                bindings: &station.bindings,
                now_ms: now as i64,
                unix_ms: clock.unix_ms(now, clock_of.offset, clock_of.drift_ppm),
                idle: device.stats().idle().unwrap_or(f64::from(u32::MAX)),
                events,
                source: &station.config.name,
                interrupts: Some(Interrupts {
                    tasks: &mut station.tasks,
                    hardware: hardware.timed().then_some(hardware),
                    go_on: station.config.on_fault == OnFault::Continue,
                    faults: Vec::new(),
                }),
                asserts,
            };
            let triggers = machine.triggers(&mut host);
            for (index, trigger) in triggers.into_iter().enumerate() {
                let due = { host.interrupts.as_mut() }
                    .is_some_and(|run| run.tasks.due(index, trigger, now, station.period_ms));
                if !due {
                    continue;
                }
                if let Err(error) = machine.run(index, &mut host) {
                    let text = error.to_string();
                    let what = match station.config.on_fault {
                        OnFault::Stop => {
                            device.set_running(false);
                            "the device stops"
                        }
                        OnFault::Continue => "the scan goes on",
                    };
                    if station.fault.as_deref() != Some(text.as_str())
                        || station.config.on_fault == OnFault::Stop
                    {
                        events.push(&station.config.name, "fault", format!("{text}; {what}"));
                    }
                    station.fault = Some(text);
                    if station.config.on_fault == OnFault::Stop {
                        break;
                    }
                }
            }
            let faults = host.interrupts.take().map(|run| run.faults);
            drop(host);
            // Those of the programs that interrupted others, which went on.
            for text in faults.unwrap_or_default() {
                if station.fault.as_deref() != Some(text.as_str()) {
                    events.push(
                        &station.config.name,
                        "fault",
                        format!("{text}; the scan goes on"),
                    );
                }
                station.fault = Some(text);
            }
            let took = begun.elapsed().as_micros() as u64;
            station.last_scan_us = took;
            station.max_scan_us = station.max_scan_us.max(took);
            let count = machine.take_instructions();
            if hardware.timed() {
                busy_ms = hardware.scan_time(count.bit, count.word, count.float) * 1000.0;
            }
            station.instructions = count;
            station.hardware_scan_us = (busy_ms * 1000.0).round() as u64;
        }
        // The scan ends when it would on the hardware: what waits for its end waits until then,
        // and the next one starts no sooner; a cyclic task starts the next one at once.
        let end = now + busy_ms;
        station.next_ms = if station.period_ms > 0.0 {
            planned.max(end)
        } else {
            end.max(now + CYCLIC_FLOOR_MS) + jitter
        };
        station.scans += 1;
        if busy_ms > 0.0 {
            station.end_ms = Some(end);
        } else {
            station.ticks.send_modify(|count| *count += 1);
        }
    }
}
