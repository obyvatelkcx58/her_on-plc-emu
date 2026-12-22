use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context as _, Result};
use plc_emu_core::Scalar;

use crate::{
    retain::{Holder, Kept, Stored},
    runtime::Runtime,
};

/// How often the file is written while kept values change.
pub(crate) const EVERY: Duration = Duration::from_secs(1);

fn variables(runtime: &Runtime, at: Option<usize>) -> BTreeMap<String, Stored> {
    runtime
        .retained(at)
        .iter()
        .filter_map(|(path, value)| Some((path.clone(), Stored::of(value)?)))
        .collect()
}

/// Gives the programs of a device, or of the world, the variables they still keep.
fn give(runtime: &mut Runtime, at: Option<usize>, kept: &BTreeMap<String, Stored>) -> usize {
    let wanted: HashSet<String> = runtime
        .retained(at)
        .into_iter()
        .map(|(path, _)| path)
        .collect();
    kept.iter()
        .filter(|(path, stored)| {
            let value = stored.value().filter(|_| wanted.contains(*path));
            value.is_some_and(|value| runtime.poke(at, path, value).is_ok())
        })
        .count()
}

impl Kept {
    /// What `runtime` holds now of what it keeps, of all that runs in this part of the site.
    pub fn of(runtime: &Runtime) -> Kept {
        let mut devices = BTreeMap::new();
        for (at, station) in runtime.stations.iter().enumerate() {
            if !station.config.here {
                continue;
            }
            let image = station.device.image();
            let points = station
                .device
                .tags()
                .iter()
                .enumerate()
                .filter(|(_, tag)| tag.retain)
                .filter_map(|(id, tag)| match image.scalar(id) {
                    Scalar::Number(x) if !x.is_finite() => None,
                    value => Some((tag.name.clone(), value)),
                })
                .collect();
            drop(image);
            let holder = Holder {
                points,
                variables: variables(runtime, Some(at)),
            };
            if !holder.is_empty() {
                devices.insert(station.config.name.clone(), holder);
            }
        }
        let world = Holder {
            points: BTreeMap::new(),
            variables: variables(runtime, None),
        };
        Kept { devices, world }
    }

    /// Gives `runtime` its values back: those that the maps and programs of what runs in this
    /// part of the site still keep. Says how many.
    pub fn restore(&self, runtime: &mut Runtime) -> usize {
        let mut all = 0;
        for at in 0..runtime.stations.len() {
            let name = runtime.stations[at].config.name.clone();
            let Some(holder) = self
                .devices
                .get(&name)
                .filter(|_| runtime.runs_here(Some(at)))
            else {
                continue;
            };
            let device = runtime.stations[at].device.clone();
            let mut image = device.image();
            let mut taken = 0;
            for (point, value) in &holder.points {
                let tag = device.tag(point).filter(|tag| device.tags()[*tag].retain);
                if tag.is_some_and(|tag| image.set_scalar(tag, value).is_ok()) {
                    taken += 1;
                }
            }
            drop(image);
            taken += give(runtime, Some(at), &holder.variables);
            if taken > 0 {
                let text = format!("{taken} kept values restored");
                runtime.events.push(&name, "retain", text);
            }
            all += taken;
        }
        let taken = give(runtime, None, &self.world.variables);
        if taken > 0 {
            let text = format!("{taken} kept values restored");
            runtime.events.push("world", "retain", text);
        }
        all + taken
    }

    /// Reads `path`; a file that is not there is no values.
    pub fn load(path: &Path) -> Result<Option<Kept>> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
        };
        let kept = serde_json::from_str(&text).with_context(|| {
            format!(
                "{} is not what the emulator wrote: mend it, or remove it for a cold start",
                path.display()
            )
        })?;
        Ok(Some(kept))
    }

    /// Writes `path` whole: a file beside it first, which then takes its name, so that a stop
    /// half way leaves the old one.
    pub fn save(&self, path: &Path) -> Result<()> {
        let write = || -> Result<()> {
            if let Some(folder) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(folder)?;
            }
            let mut beside = path.as_os_str().to_owned();
            beside.push(".new");
            let beside = PathBuf::from(beside);
            std::fs::write(&beside, serde_json::to_string_pretty(self)? + "\n")?;
            std::fs::rename(&beside, path)?;
            Ok(())
        };
        write().with_context(|| format!("writing {}", path.display()))
    }
}

/// Keeps the file of a running site up to date.
#[derive(Debug)]
pub struct Keeper {
    path: PathBuf,
    runtime: Arc<Mutex<Runtime>>,
    /// What the devices that run in other parts of the site keep: what the file held at the
    /// start, until their part says what they hold.
    others: Mutex<Kept>,
    /// What the file holds.
    written: Mutex<Kept>,
    stop: AtomicBool,
}

impl Keeper {
    /// Gives `runtime` what `path` holds, and writes the file: an error if either cannot be
    /// done, before anything runs.
    pub fn start(path: &Path, runtime: &Arc<Mutex<Runtime>>) -> Result<Arc<Keeper>> {
        let mut kept = Kept::load(path)?.unwrap_or_default();
        {
            let mut runtime = runtime.lock().unwrap_or_else(|e| e.into_inner());
            kept.restore(&mut runtime);
            let elsewhere = |name: &String| {
                (runtime.stations.iter()).any(|s| s.config.name == *name && !s.config.here)
            };
            kept.devices.retain(|name, _| elsewhere(name));
            kept.world = Holder::default();
        }
        let keeper = Arc::new(Keeper {
            path: path.to_owned(),
            runtime: runtime.clone(),
            others: Mutex::new(kept),
            written: Mutex::default(),
            stop: AtomicBool::new(false),
        });
        let now = keeper.now();
        now.save(path)?;
        *keeper.written.lock().unwrap_or_else(|e| e.into_inner()) = now;
        Ok(keeper)
    }

    /// What the whole site keeps now.
    fn now(&self) -> Kept {
        let mut now = Kept::of(&self.runtime.lock().unwrap_or_else(|e| e.into_inner()));
        let others = self.others.lock().unwrap_or_else(|e| e.into_inner());
        now.devices.extend(others.devices.clone());
        now
    }

    /// What those of `devices` keep that run in another part of the site.
    pub(crate) fn of_others(&self, devices: &[&str]) -> Kept {
        let mut kept = (self.others.lock().unwrap_or_else(|e| e.into_inner())).clone();
        (kept.devices).retain(|name, _| devices.contains(&name.as_str()));
        kept
    }

    /// Takes what devices that run in another part of the site keep now.
    pub(crate) fn hear(&self, kept: Kept) {
        let mut others = self.others.lock().unwrap_or_else(|e| e.into_inner());
        others.devices.extend(kept.devices);
    }

    /// Writes the file if a kept value has changed since it was written.
    pub fn save(&self) {
        let now = self.now();
        let mut written = self.written.lock().unwrap_or_else(|e| e.into_inner());
        if now == *written {
            return;
        }
        match now.save(&self.path) {
            Ok(()) => *written = now,
            Err(error) => tracing::error!("{error:#}"),
        }
    }

    /// Saves every second, until [`Keeper::stop`]: the body of a thread of its own, away from
    /// the one that scans.
    pub fn run(&self) {
        while !self.stop.load(Ordering::Relaxed) {
            std::thread::park_timeout(EVERY);
            if !self.stop.load(Ordering::Relaxed) {
                self.save();
            }
        }
    }

    /// Ends [`Keeper::run`]; the thread that runs it is to be unparked.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
