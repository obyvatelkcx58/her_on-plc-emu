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
//!
//! A [site in parts](crate::link) has one file too, the main part's: a part that joins gets from
//! it what its devices keep, and tells it what has changed.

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
pub(crate) const EVERY: Duration = Duration::from_secs(1);

/// A program's value in the file. A duration is `{ "ms": 5000 }`, an `LTIME` `{ "ns": 5 }`,
/// and a date or a time of day `{ "at": "DT#2026-12-16-14:30:00" }`: no text is taken for one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum Stored {
    Flag(bool),
    Whole(i64),
    /// A `ULINT` above 2^63.
    Large(u64),
    Number(f64),
    Text(String),
    Time {
        ms: i64,
    },
    LongTime {
        ns: i64,
    },
    Moment {
        at: String,
    },
}

impl Stored {
    fn of(value: &Value) -> Option<Stored> {
        Some(match value {
            Value::Bool(flag) => Stored::Flag(*flag),
            Value::Int(n) => Stored::Whole(*n),
            Value::Big(n) => Stored::Large(*n),
            Value::Real(x) if x.is_finite() => Stored::Number(*x),
            Value::Time(ms) => Stored::Time { ms: *ms },
            Value::LTime(ns) => Stored::LongTime { ns: *ns },
            Value::Date(_) | Value::Tod(_) | Value::Dt(_) | Value::LTod(_) | Value::LDt(_) => {
                Stored::Moment {
                    at: value.to_string(),
                }
            }
            Value::Str(text) => Stored::Text(text.clone()),
            Value::Real(_) | Value::Array(_) | Value::Record(_) | Value::Ref(_) => return None,
        })
    }

    fn value(&self) -> Option<Value> {
        Some(match self {
            Stored::Flag(flag) => Value::Bool(*flag),
            Stored::Whole(n) => Value::Int(*n),
            Stored::Large(n) => Value::Big(*n),
            Stored::Number(x) => Value::Real(*x),
            Stored::Text(text) => Value::Str(text.clone()),
            Stored::Time { ms } => Value::Time(*ms),
            Stored::LongTime { ns } => Value::LTime(*ns),
            Stored::Moment { at } => {
                crate::site::literal(at).filter(|v| !matches!(v, Value::Time(_)))?
            }
        })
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

#[cfg(test)]
mod tests {
    use plc_emu_core::Area;

    use super::*;
    use crate::{
        launch::{Bind, Running},
        site::Site,
    };

    const SITE: &str = r#"
        [site]
        retain = "state/kept.json"

        [world]
        programs = ["world.st"]
        scan = "100ms"

        [[devices]]
        name = "plc"
        maps = ["map.toml"]
        programs = ["main.st"]
        scan = "100ms"
        initial = { limit = 40 }
    "#;

    const MAP: &str = r#"
        [points]
        energy = { address = 30001, type = "float32", retain = true }
        limit = { address = 40001, type = "uint16", access = "read-write", retain = true }
        label = { address = 40010, type = "string", length = 4, access = "read-write", retain = true }
        speed = { address = 40020, type = "uint16", access = "read-write" }
    "#;

    const MAIN: &str = "PROGRAM Main
        VAR RETAIN
            starts : INT;
            hours : LREAL;
            hold : TIME := T#1s;
            note : STRING := '5s';
            log : ARRAY[1..3] OF INT;
        END_VAR
        VAR
            scans : INT;
            first : BOOL := TRUE;
        END_VAR
        IF first THEN
            starts := starts + 1;
            first := FALSE;
        END_IF;
        scans := scans + 1;
        hours := hours + 0.5;
        hold := hold + T#100ms;
        log[2] := log[2] + 2;
        energy := energy + 1.5;
        END_PROGRAM";

    const WORLD: &str = "VAR_GLOBAL RETAIN
            LEVEL : LREAL := 10.0;
        END_VAR
        PROGRAM World
        LEVEL := LEVEL + 1.0;
        END_PROGRAM";

    fn site(name: &str) -> Site {
        let dir =
            std::env::temp_dir().join(format!("plc-emu-retain-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (file, text) in [("map.toml", MAP), ("main.st", MAIN), ("world.st", WORLD)] {
            std::fs::write(dir.join(file), text).unwrap();
        }
        Site::parse(SITE, &dir.join("site.toml"), &dir).unwrap()
    }

    fn start(site: &Site) -> Result<Running> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(Running::start_simulated(site, Bind::Ephemeral))
    }

    /// The program's variables, the world's level and the device's registers.
    fn state(running: &Running) -> (Vec<Option<Value>>, Vec<u16>) {
        let runtime = running.runtime.lock().unwrap();
        let names = ["starts", "hours", "hold", "note", "log[2]", "scans"];
        let mut values: Vec<Option<Value>> = names
            .iter()
            .map(|name| runtime.watch(Some(0), &format!("Main.{name}")))
            .collect();
        values.push(runtime.watch(None, "LEVEL"));
        let device = &runtime.stations[0].device;
        let mut words = device.read(Area::InputRegister, 1, 2).unwrap();
        words.extend(device.read(Area::HoldingRegister, 1, 1).unwrap());
        words.extend(device.read(Area::HoldingRegister, 10, 2).unwrap());
        words.extend(device.read(Area::HoldingRegister, 20, 1).unwrap());
        (values, words)
    }

    #[test]
    fn what_is_kept_comes_back_after_a_stop() {
        let site = site("stop");
        let file = site.retain.clone().unwrap();
        let running = start(&site).unwrap();
        assert!(file.exists(), "the file is written at the start");
        let device = running.devices[0].device.clone();
        device.write(Area::HoldingRegister, 1, &[55]).unwrap();
        device
            .write(Area::HoldingRegister, 10, &[0x5053, 0x3100])
            .unwrap();
        device.write(Area::HoldingRegister, 20, &[7]).unwrap();
        running.advance(1.0);
        let (before, words) = state(&running);
        assert_eq!(before[0], Some(Value::Int(1)));
        assert_eq!(before[3], Some(Value::Str("5s".into())));
        assert_eq!(words[2..], [55, 0x5053, 0x3100, 7]);
        drop(running);

        let text = std::fs::read_to_string(&file).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        let plc = &json["devices"]["plc"];
        assert_eq!(plc["points"]["limit"], 55.0);
        assert_eq!(plc["points"]["label"], "PS1");
        assert_eq!(plc["points"].get("speed"), None);
        assert_eq!(plc["variables"]["Main.note"], "5s");
        assert_eq!(
            plc["variables"]["Main.hold"]["ms"],
            before[2].clone().unwrap().as_f64().unwrap()
        );
        assert_eq!(plc["variables"].get("Main.scans"), None);
        assert_eq!(
            json["world"]["variables"]["LEVEL"],
            before[6].clone().unwrap().as_f64().unwrap()
        );

        // What was kept is back before the first scan; the rest starts anew.
        let running = start(&site).unwrap();
        let (after, again) = state(&running);
        assert_eq!(after[..5], before[..5]);
        assert_eq!(after[5], Some(Value::Int(0)));
        assert_eq!(after[6], before[6]);
        assert_eq!(again[..5], words[..5]);
        assert_eq!(again[5], 0);
        let events = running.runtime.lock().unwrap().events.since(0, 10);
        assert!(events.iter().any(|event| event.source == "plc"
            && event.kind == "retain"
            && event.text == "10 kept values restored"));
        running.advance(0.1);
        let (later, _) = state(&running);
        assert_eq!(later[0], Some(Value::Int(2)));
    }

    #[test]
    fn the_file_is_written_when_a_kept_value_changes() {
        let site = site("change");
        let file = site.retain.clone().unwrap();
        let runtime = Arc::new(Mutex::new(Runtime::simulated(&site).unwrap()));
        let keeper = Keeper::start(&file, &runtime).unwrap();
        let first = std::fs::read_to_string(&file).unwrap();
        // Nothing has changed: the file is left alone, here even left away.
        std::fs::remove_file(&file).unwrap();
        keeper.save();
        assert!(!file.exists());
        runtime.lock().unwrap().advance(500.0);
        keeper.save();
        let second = std::fs::read_to_string(&file).unwrap();
        assert_ne!(first, second);
        // A value that is not kept changes nothing.
        let device = runtime.lock().unwrap().stations[0].device.clone();
        device.write(Area::HoldingRegister, 20, &[9]).unwrap();
        std::fs::remove_file(&file).unwrap();
        keeper.save();
        assert!(!file.exists());
    }

    #[test]
    fn a_file_is_taken_as_far_as_the_site_still_keeps_it() {
        let site = site("stale");
        let file = site.retain.clone().unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        // speed and scans are not kept, gone and ghost are not there.
        std::fs::write(
            &file,
            r#"{ "devices": {
                "plc": { "points": { "limit": 12, "speed": 9, "gone": 1 },
                         "variables": { "Main.starts": 4, "Main.scans": 99, "Main.gone": 1 } },
                "ghost": { "points": { "x": 1 } } } }"#,
        )
        .unwrap();
        let running = start(&site).unwrap();
        let (values, words) = state(&running);
        assert_eq!(values[0], Some(Value::Int(4)));
        assert_eq!(values[5], Some(Value::Int(0)));
        assert_eq!((words[2], words[5]), (12, 0));
        drop(running);

        std::fs::write(&file, "{ \"devices\": [1, 2] }").unwrap();
        let error = format!("{:#}", start(&site).unwrap_err());
        assert!(
            error.contains("kept.json") && error.contains("cold start"),
            "{error}"
        );
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "{ \"devices\": [1, 2] }",
            "the file is left as it was found"
        );
    }

    #[test]
    fn a_value_reads_back_as_the_kind_it_was() {
        let cases = [
            (Value::Bool(true), "true"),
            (Value::Int(5), "5"),
            (Value::Int(-9_007_199_254_740_993), "-9007199254740993"),
            (Value::Real(5.0), "5.0"),
            (Value::Real(0.1), "0.1"),
            (Value::Time(1500), r#"{"ms":1500}"#),
            (Value::Str("T#5s".into()), r#""T#5s""#),
            (
                Value::Dt(1_797_431_400_250),
                r#"{"at":"DT#2026-12-16-14:30:00.250"}"#,
            ),
            (Value::Tod(52_200_000), r#"{"at":"TOD#14:30:00"}"#),
            (Value::Date(-86_400_000), r#"{"at":"D#1969-12-31"}"#),
        ];
        for (value, text) in cases {
            let stored = Stored::of(&value).unwrap();
            assert_eq!(serde_json::to_string(&stored).unwrap(), text);
            let back: Stored = serde_json::from_str(text).unwrap();
            assert_eq!(back.value(), Some(value));
        }
        assert_eq!(Stored::of(&Value::Real(f64::NAN)), None);
    }
}
