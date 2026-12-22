use std::path::PathBuf;

use anyhow::Result;
use plc_emu_st::{Machine, Value};

use crate::{
    runtime::{Names, Runtime, ScanHost, Tasks, build, period},
    sources::Sources,
};

impl Runtime {
    pub(super) fn cold_start_all(&mut self) {
        for at in 0..self.stations.len() {
            self.cold_start(at);
        }
    }

    /// Gives a device's located variables their initial values.
    fn cold_start(&mut self, at: usize) {
        let Runtime {
            world,
            stations,
            directory,
            events,
            asserts,
            ..
        } = self;
        let station = &mut stations[at];
        let Some(machine) = &station.machine else {
            return;
        };
        let mut host = ScanHost {
            own: Some((at, directory.devices[at].image())),
            directory,
            world: world.as_mut().map(|w| &mut w.machine),
            bindings: &station.bindings,
            now_ms: 0,
            unix_ms: 0,
            idle: 0.0,
            events,
            source: &station.config.name,
            interrupts: None,
            asserts,
        };
        machine.start(&mut host);
    }

    /// Runs a device's programs again; `cold` gives every variable its initial value first.
    pub fn restart(&mut self, at: usize, cold: bool) {
        let station = &mut self.stations[at];
        station.fault = None;
        if cold && let Some(machine) = station.machine.as_mut() {
            machine.reset();
            station.tasks.reset();
        }
        station.device.set_running(true);
        if cold {
            self.cold_start(at);
        }
        let what = if cold { "cold restart" } else { "run" };
        self.events
            .push(&self.stations[at].config.name, "program", what);
    }

    /// A warm restart of a device's programs: their `RETAIN` variables and the device's memory
    /// keep their values, every other variable takes its initial value again.
    pub fn warm_restart(&mut self, at: usize) {
        let station = &mut self.stations[at];
        station.fault = None;
        if let Some(machine) = station.machine.as_mut() {
            machine.warm_reset();
            station.tasks.reset();
        }
        station.device.set_running(true);
        self.events
            .push(&self.stations[at].config.name, "program", "warm restart");
    }

    /// Stops a device's programs; it still answers.
    pub fn stop(&mut self, at: usize) {
        self.stations[at].device.set_running(false);
        self.events
            .push(&self.stations[at].config.name, "program", "stop");
    }

    /// Reads a device's program files again and runs them from their initial values. On an
    /// error the programs that ran go on.
    pub fn reload(&mut self, at: usize) -> Result<Vec<String>> {
        let mut sources = Sources::default();
        let config = self.stations[at].config.clone();
        let units = sources.load_all(&config.programs)?;
        let seed = self.rng.next_u64();
        let mut names = Names {
            me: Some(at),
            directory: &self.directory,
            world: self.world.as_ref().map(|w| &w.machine),
            consts: vec![
                ("EMU_INDEX".into(), Value::Int(i64::from(config.index))),
                ("EMU_UNIT_ID".into(), Value::Int(i64::from(config.unit_id))),
            ],
            bindings: Vec::new(),
        };
        let built = build(&units, &config.params, &mut names, seed)?;
        let station = &mut self.stations[at];
        let kept = station
            .machine
            .as_ref()
            .map(Machine::retained)
            .unwrap_or_default();
        let (mut machine, bindings) = built.map_or((None, Vec::new()), |(m, b)| (Some(m), b));
        // What the new programs still declare RETAIN, of the same type, keeps its value.
        let mut restored = 0;
        if let Some(machine) = machine.as_mut() {
            let wanted: std::collections::HashSet<String> = machine
                .retained()
                .into_iter()
                .map(|(path, _)| path)
                .collect();
            for (path, value) in kept {
                if wanted.contains(&path) && machine.poke(&path, value).is_ok() {
                    restored += 1;
                }
            }
        }
        let programs = machine.as_ref().map(Machine::programs).unwrap_or_default();
        station.tasks = Tasks::new(&programs);
        station.period_ms = period(config.scan, &programs, config.vendor.scan.0);
        station.machine = machine;
        station.bindings = bindings;
        station.fault = None;
        station.device.set_running(true);
        self.cold_start(at);
        let what = if restored > 0 {
            format!("reloaded, {restored} retained values kept")
        } else {
            "reloaded".to_owned()
        };
        self.events.push(&config.name, "program", what);
        Ok(sources.warnings)
    }

    /// A device's program variables, or the world's when `at` is `None`: only the global ones in
    /// a part of the site that does not run it.
    pub fn variables(&self, at: Option<usize>) -> Vec<(String, Value)> {
        if at.is_none() && !self.runs_here(at) {
            return self.world_globals();
        }
        let machine = match at {
            Some(at) => self.stations[at].machine.as_ref(),
            None => self.world.as_ref().map(|w| &w.machine),
        };
        machine.map(Machine::variables).unwrap_or_default()
    }

    /// Whether a device runs in this part of the site, or the world when `at` is `None`.
    pub fn runs_here(&self, at: Option<usize>) -> bool {
        match at {
            Some(at) => self.stations[at].config.here,
            None => self.world.as_ref().is_none_or(|w| w.config.here),
        }
    }

    /// The world's global variables, named as [`Runtime::variables`] names them.
    pub fn world_globals(&self) -> Vec<(String, Value)> {
        self.world
            .as_ref()
            .map(|w| w.machine.global_variables())
            .unwrap_or_default()
    }

    /// The variables a device's programs keep through a warm restart, or the world's when `at`
    /// is `None`: none in a part of the site that does not run them.
    pub fn retained(&self, at: Option<usize>) -> Vec<(String, Value)> {
        if !self.runs_here(at) {
            return Vec::new();
        }
        let machine = match at {
            Some(at) => self.stations[at].machine.as_ref(),
            None => self.world.as_ref().map(|w| &w.machine),
        };
        machine.map(Machine::retained).unwrap_or_default()
    }

    /// One variable, named as [`Runtime::variables`] names it.
    pub fn watch(&self, at: Option<usize>, path: &str) -> Option<Value> {
        let machine = match at {
            Some(at) => self.stations[at].machine.as_ref(),
            None => self.world.as_ref().map(|w| &w.machine),
        };
        machine?.watch(path)
    }

    /// Stores a value in a variable of a device's programs, or of the world's.
    pub fn poke(&mut self, at: Option<usize>, path: &str, value: Value) -> Result<(), String> {
        let machine = match at {
            Some(at) => self.stations[at].machine.as_mut(),
            None => self.world.as_mut().map(|w| &mut w.machine),
        };
        let machine = machine.ok_or("there is no program there")?;
        machine.poke(path, value)
    }

    /// The world's program files.
    pub fn world_programs(&self) -> Vec<PathBuf> {
        self.world
            .as_ref()
            .map(|w| w.config.programs.clone())
            .unwrap_or_default()
    }
}
