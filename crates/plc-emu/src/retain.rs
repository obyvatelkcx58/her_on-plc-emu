//! What outlives the emulator. A controller keeps its retentive memory through a power cut; the
//! emulator keeps, in the file the site names, the values of the maps marked `retain = true` and
//! the `RETAIN` and `PERSISTENT` variables of the programs, the world's among them:
//!
//! ```toml
//! [site]
//! retain = "state/retain.json"      # left out, nothing is kept
//! ```
//!
//! The file is read when the site starts, once every value has its initial value: a kept value
//! wins over `initial`, and one that the maps and the programs no longer keep is left out. It is
//! written when a kept value has changed, at most once a second, and when the site stops. It is
//! JSON, and may be edited while the emulator does not run; without it the site starts cold.
//!
//! ```json
//! {
//!   "devices": {
//!     "plc": {
//!       "points": { "flowSet": 120.5, "serial": "PS-0001" },
//!       "variables": { "Main.hours": 1234.5, "Main.starts": 17, "Main.delay": { "ms": 5000 } }
//!     }
//!   }
//! }
//! ```
//!
//! A variable at a direct address (`AT %MW10`) is the device's memory, not the program's: the
//! point of the map that lies there keeps it. A number that is not finite is not kept.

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
use plc_emu_st::Value;
use serde::{Deserialize, Serialize};

use crate::runtime::Runtime;

/// How often the file is written while kept values change.
const EVERY: Duration = Duration::from_secs(1);

/// A program's value in the file. A duration is `{ "ms": 5000 }`: no text is taken for one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum Stored {
    Flag(bool),
    Whole(i64),
    Number(f64),
    Text(String),
    Time { ms: i64 },
}

impl Stored {
    fn of(value: &Value) -> Option<Stored> {
        Some(match value {
            Value::Bool(flag) => Stored::Flag(*flag),
            Value::Int(n) => Stored::Whole(*n),
            Value::Real(x) if x.is_finite() => Stored::Number(*x),
            Value::Time(ms) => Stored::Time { ms: *ms },
            Value::Str(text) => Stored::Text(text.clone()),
            Value::Real(_) | Value::Array(_) | Value::Record(_) => return None,
        })
    }

    fn value(&self) -> Value {
        match self {
            Stored::Flag(flag) => Value::Bool(*flag),
            Stored::Whole(n) => Value::Int(*n),
            Stored::Number(x) => Value::Real(*x),
            Stored::Text(text) => Value::Str(text.clone()),
            Stored::Time { ms } => Value::Time(*ms),
        }
    }
}

/// What a device keeps, or the world.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Holder {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    points: BTreeMap<String, Scalar>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    variables: BTreeMap<String, Stored>,
}

impl Holder {
    fn is_empty(&self) -> bool {
        self.points.is_empty() && self.variables.is_empty()
    }
}

/// What a site keeps.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Kept {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    devices: BTreeMap<String, Holder>,
    #[serde(skip_serializing_if = "Holder::is_empty")]
    world: Holder,
}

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
            wanted.contains(*path) && runtime.poke(at, path, stored.value()).is_ok()
        })
        .count()
}

impl Kept {
    /// What `runtime` holds now of what it keeps.
    pub fn of(runtime: &Runtime) -> Kept {
        let mut devices = BTreeMap::new();
        for (at, station) in runtime.stations.iter().enumerate() {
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

    /// Gives `runtime` its values back: those its maps and programs still keep. Says how many.
    pub fn restore(&self, runtime: &mut Runtime) -> usize {
        let mut all = 0;
        for at in 0..runtime.stations.len() {
            let name = runtime.stations[at].config.name.clone();
            let Some(holder) = self.devices.get(&name) else {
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
    /// What the file holds.
    written: Mutex<Kept>,
    stop: AtomicBool,
}

impl Keeper {
    /// Gives `runtime` what `path` holds, and writes the file: an error if either cannot be
    /// done, before anything runs.
    pub fn start(path: &Path, runtime: &Arc<Mutex<Runtime>>) -> Result<Arc<Keeper>> {
        let written = {
            let mut runtime = runtime.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(kept) = Kept::load(path)? {
                kept.restore(&mut runtime);
            }
            Kept::of(&runtime)
        };
        written.save(path)?;
        Ok(Arc::new(Keeper {
            path: path.to_owned(),
            runtime: runtime.clone(),
            written: Mutex::new(written),
            stop: AtomicBool::new(false),
        }))
    }

    /// Writes the file if a kept value has changed since it was written.
    pub fn save(&self) {
        let now = Kept::of(&self.runtime.lock().unwrap_or_else(|e| e.into_inner()));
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
