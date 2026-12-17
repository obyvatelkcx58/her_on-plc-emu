//! A site: the devices to emulate, what each of them runs, and the world they sit in, from one
//! TOML file. Paths in it are relative to the file.
//!
//! ```toml
//! [site]
//! name = "demo"
//! http = "127.0.0.1:8080"          # the REST API; left out, there is none
//! seed = 1                          # jitter and EMU_RANDOM() draw the same numbers every run
//! time_scale = 1.0                  # 10: ten seconds of the process pass in one
//! map_keys = ["tag"]                # keys the maps carry for another program: taken in silence
//! retain = "state/retain.json"      # where `plc-emu run` keeps the values that outlive it: the
//!                                   # RETAIN variables, the values of the maps marked retain;
//!                                   # left out, every start is a cold one
//!
//! [world]                           # programs that simulate the process, not a device
//! programs = ["world/process.st"]
//! scan = "100ms"
//!
//! [[devices]]
//! name = "plc"
//! listen = "0.0.0.0:5020"           # Modbus TCP
//! serial = { port = "/dev/ttyUSB0", baud = 19200, parity = "even", stop_bits = 1 }
//!                                   # Modbus RTU, beside listen or in its place; without the two
//!                                   # the device is not on the network. The devices of one port
//!                                   # share its line. All but the port may be left out: these are
//!                                   # the defaults, 2 stop bits where parity is "none". The port
//!                                   # "pty:line" is a pseudo-terminal, which a master on this
//!                                   # host opens at the path line
//! unit_id = 1
//! vendor = "schneider-modicon" # a built-in one, or a file
//! maps = ["maps/plc.toml"]
//! programs = ["lib:control", "st/plc.st"]  # ST or IL, PLCopen XML (ladder, FBD, SFC, IL), or a
//!                                        # library built into the emulator
//! scan = "50ms"                     # left out, the tasks' interval or the vendor's scan;
//!                                   # 0: cyclic, the next scan as soon as the last one ends
//! params = { FLOW_MAX = 400.0 }     # global variables of the programs, set from here
//! initial = { level = 55.0 }        # values of the map at start; an array's name sets every
//!                                   # element, "arr[3]" one
//! access = { flow = "read-write" }  # what a master may do, against the map
//! overrides = { timing = { delay = "5ms" }, clock = { offset = -2.5 } }   # of the vendor
//! replicate = 3                     # plc-1, plc-2, plc-3, at unit ids 1, 2 and 3
//! on_fault = "stop"                 # a program error stops the device (stop), or is logged (continue)
//! ```

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsStr,
    net::{SocketAddr, ToSocketAddrs},
    path::{Component, Path, PathBuf},
};

use anyhow::{Context as _, Result, anyhow, bail};
use plc_emu_core::{Access, RegisterMap, Scalar, Seconds, Vendor};
use plc_emu_modbus_rtu::Serial;
use plc_emu_st::Value;
use serde::Deserialize;

use crate::{link::Link, sources::program_path};

/// What a program error does to a device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OnFault {
    /// The device stops running its programs, as a controller halts; it still answers.
    #[default]
    Stop,
    /// The error is logged and the next scan runs.
    Continue,
}

/// How the copies of a replicated device are told apart.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReplicateBy {
    /// One address, one unit id each: devices behind a gateway.
    #[default]
    Unit,
    /// One port each, the same unit id.
    Port,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawHeader {
    name: Option<String>,
    description: String,
    http: Option<String>,
    seed: Option<u64>,
    time_scale: Option<f64>,
    events: Option<usize>,
    map_keys: Vec<String>,
    retain: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWorld {
    #[serde(default)]
    programs: Vec<String>,
    scan: Option<Seconds>,
    #[serde(default)]
    params: toml::Table,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDevice {
    name: String,
    #[serde(default)]
    description: String,
    listen: Option<String>,
    serial: Option<Serial>,
    unit_id: Option<u8>,
    vendor: Option<String>,
    /// The name of `vendor` before 0.11.1, read when `vendor` is left out. It is deprecated: a
    /// site should give `vendor` instead.
    #[deprecated(note = "use `vendor` instead")]
    personality: Option<String>,
    #[serde(default)]
    maps: Vec<String>,
    #[serde(default)]
    programs: Vec<String>,
    scan: Option<Seconds>,
    #[serde(default)]
    params: toml::Table,
    #[serde(default)]
    initial: toml::Table,
    #[serde(default)]
    access: BTreeMap<String, Access>,
    #[serde(default)]
    overrides: toml::Table,
    replicate: Option<u32>,
    #[serde(default)]
    replicate_by: ReplicateBy,
    #[serde(default)]
    on_fault: OnFault,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSite {
    #[serde(default)]
    site: RawHeader,
    world: Option<RawWorld>,
    #[serde(default)]
    devices: Vec<RawDevice>,
}

/// The world: programs that simulate what the devices measure and drive.
#[derive(Debug, Clone)]
pub struct WorldConfig {
    /// Its program files.
    pub programs: Vec<PathBuf>,
    /// How often it runs, in seconds.
    pub scan: f64,
    /// Its global variables, set from the site.
    pub params: Vec<(String, Value)>,
    /// Whether it runs in this process, and not in another part of the site.
    pub here: bool,
}

/// One device of the site, a copy of a replicated one included.
#[derive(Debug, Clone)]
pub struct DeviceConfig {
    /// Its name; a copy's ends in `-1`, `-2`, ...
    pub name: String,
    /// The name the site gives it, which all the copies of a replicated device share.
    pub group: String,
    /// What it is.
    pub description: String,
    /// Which copy it is, from 1; 1 for a device that is not replicated.
    pub index: u32,
    /// The address it listens at, if it answers Modbus TCP.
    pub listen: Option<SocketAddr>,
    /// The serial line it is on, if it answers Modbus RTU.
    pub serial: Option<Serial>,
    /// Its unit id.
    pub unit_id: u8,
    /// How it behaves on the wire, with the site's overrides.
    pub vendor: Vendor,
    /// What is in its memory.
    pub maps: Vec<RegisterMap>,
    /// Its program files.
    pub programs: Vec<PathBuf>,
    /// Its scan cycle in seconds, if the site sets one.
    pub scan: Option<f64>,
    /// Its programs' global variables, set from the site.
    pub params: Vec<(String, Value)>,
    /// Values of its map at start, by name.
    pub initial: Vec<(String, Scalar)>,
    /// What a master may do, against the map.
    pub access: BTreeMap<String, Access>,
    /// What a program error does.
    pub on_fault: OnFault,
    /// Whether it runs in this process, and not in another part of the site.
    pub here: bool,
}

/// A site, read and checked.
#[derive(Debug, Clone)]
pub struct Site {
    /// The file it was read from.
    pub path: PathBuf,
    /// Its name.
    pub name: String,
    /// What it is.
    pub description: String,
    /// Where the REST API listens.
    pub http: Option<SocketAddr>,
    /// The seed of jitter and of `EMU_RANDOM()`; none, a new one every run.
    pub seed: Option<u64>,
    /// How much faster than real time the site runs.
    pub time_scale: f64,
    /// How many events the log keeps.
    pub events: usize,
    /// The file that keeps what outlives the emulator: see [`crate::retain`].
    pub retain: Option<PathBuf>,
    /// How this process meets those that run the rest of the site; `None` when it runs all of it.
    pub link: Option<Link>,
    /// The world, if any.
    pub world: Option<WorldConfig>,
    /// The devices, the copies of replicated ones included.
    pub devices: Vec<DeviceConfig>,
    /// What is odd about it: unknown keys of its maps, values that overlap.
    pub notes: Vec<String>,
}

impl Site {
    /// Reads and checks the site in `path`, with its maps and vendors.
    pub fn load(path: &Path) -> Result<Site> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let base = path.parent().unwrap_or(Path::new("."));
        Site::parse(&text, path, base)
    }

    /// Reads and checks a site; `path` names it in messages, and `base` is where its relative
    /// paths start.
    pub fn parse(text: &str, path: &Path, base: &Path) -> Result<Site> {
        let raw: RawSite = toml::from_str(text).map_err(|e| anyhow!("{}: {e}", path.display()))?;
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let file = |name: &str| base.join(name);
        let mut notes = Vec::new();

        let time_scale = raw.site.time_scale.unwrap_or(1.0);
        if !(time_scale.is_finite() && time_scale > 0.0) {
            bail!("[site] time_scale must be a number above 0");
        }
        let http = raw
            .site
            .http
            .as_deref()
            .map(address)
            .transpose()
            .context("[site] http")?;

        let world = match raw.world {
            None => None,
            Some(world) => Some(WorldConfig {
                programs: world
                    .programs
                    .iter()
                    .map(|p| program_path(base, p))
                    .collect(),
                scan: world.scan.map_or(0.1, |s| s.0).max(0.001),
                params: params(&world.params).context("[world] params")?,
                here: true,
            }),
        };

        let raw_map_keys = raw.site.map_keys.clone();
        let mut devices = Vec::new();
        for raw in raw.devices {
            let place = format!("device {}", raw.name);
            let named = vendor_name(&raw, &place, &mut notes);
            let found = vendor_file(named, base);
            if Path::new(&found) != Path::new(named) {
                notes.push(format!("{place}: vendor {named} is read from {found}"));
            }
            let vendor = Vendor::named(&found, base).map_err(|e| anyhow!("{place}: {e}"))?;
            let vendor =
                tuned(vendor, &raw.overrides).with_context(|| format!("{place}: overrides"))?;
            let mut maps = Vec::new();
            for map in &raw.maps {
                let mut map = RegisterMap::load(&file(map)).map_err(|e| anyhow!("{place}: {e}"))?;
                map.allow(&raw_map_keys);
                notes.extend(map.notes.iter().map(|n| format!("{place}: {n}")));
                maps.push(map);
            }
            let listen = raw
                .listen
                .as_deref()
                .map(address)
                .transpose()
                .with_context(|| format!("{place}: listen"))?;
            let serial = raw
                .serial
                .map(|serial| line(serial, base))
                .transpose()
                .with_context(|| format!("{place}: serial"))?;
            let unit_id = raw.unit_id.unwrap_or(1);
            let count = raw.replicate.unwrap_or(1);
            if count == 0 {
                bail!("{place}: replicate is at least 1");
            }
            let params = params(&raw.params).with_context(|| format!("{place}: params"))?;
            let initial = initial(&raw.initial).with_context(|| format!("{place}: initial"))?;
            for index in 1..=count {
                let step = index - 1;
                let (name, unit_id, listen) = if count == 1 {
                    (raw.name.clone(), unit_id, listen)
                } else {
                    let name = format!("{}-{index}", raw.name);
                    match raw.replicate_by {
                        ReplicateBy::Unit => {
                            let unit = u8::try_from(u32::from(unit_id) + step).map_err(|_| {
                                anyhow!("{place}: {count} copies from unit id {unit_id} pass 255")
                            })?;
                            (name, unit, listen)
                        }
                        ReplicateBy::Port => {
                            let listen = listen
                                .map(|mut at| {
                                    let port = u16::try_from(u32::from(at.port()) + step).map_err(
                                        |_| anyhow!("{place}: {count} copies pass port 65535"),
                                    )?;
                                    at.set_port(port);
                                    Ok::<_, anyhow::Error>(at)
                                })
                                .transpose()?;
                            (name, unit_id, listen)
                        }
                    }
                };
                devices.push(DeviceConfig {
                    name,
                    group: raw.name.clone(),
                    description: raw.description.clone(),
                    index,
                    listen,
                    serial: serial.clone(),
                    unit_id,
                    vendor: vendor.clone(),
                    maps: maps.clone(),
                    programs: raw.programs.iter().map(|p| program_path(base, p)).collect(),
                    scan: raw.scan.map(|s| s.0),
                    params: params.clone(),
                    initial: initial.clone(),
                    access: raw.access.clone(),
                    on_fault: raw.on_fault,
                    here: true,
                });
            }
        }

        let mut names = HashSet::new();
        let mut places = HashSet::new();
        let mut lines = HashMap::new();
        let mut units = HashSet::new();
        for device in &devices {
            if !names.insert(fold(&device.name)) {
                bail!(
                    "two devices are named {} (names are told apart without case and punctuation)",
                    device.name
                );
            }
            if let Some(listen) = device.listen
                && !places.insert((listen, device.unit_id))
            {
                bail!(
                    "two devices listen at {listen} with unit id {}",
                    device.unit_id
                );
            }
            if let Some(serial) = &device.serial {
                let line = lines.entry(&serial.port).or_insert(serial).to_string();
                if line != serial.to_string() {
                    bail!("one serial port has two settings, {line} and {serial}");
                }
                if device.unit_id == 0 {
                    bail!(
                        "device {}: on a serial line unit id 0 is all the devices",
                        device.name
                    );
                }
                if !units.insert((&serial.port, device.unit_id)) {
                    bail!(
                        "two devices are on the line {line} with unit id {}",
                        device.unit_id
                    );
                }
            }
        }
        Ok(Site {
            path: path.to_owned(),
            name: raw.site.name.unwrap_or(stem),
            description: raw.site.description,
            http,
            seed: raw.site.seed,
            time_scale,
            events: raw.site.events.unwrap_or(1000).max(1),
            retain: raw.site.retain.as_deref().map(file),
            link: None,
            world,
            devices,
            notes,
        })
    }

    /// Which devices `names` stand for: the name of a replicated one stands for all its copies.
    fn named(&self, names: &[String]) -> Result<Vec<bool>> {
        let goes_by = |device: &DeviceConfig, name: &String| {
            [&device.name, &device.group]
                .iter()
                .any(|own| fold(own) == fold(name))
        };
        if let Some(unknown) =
            (names.iter()).find(|name| !self.devices.iter().any(|device| goes_by(device, name)))
        {
            bail!("the site has no device {unknown}");
        }
        Ok((self.devices.iter())
            .map(|device| names.iter().any(|name| goes_by(device, name)))
            .collect())
    }

    /// Makes this the part of the site that runs the devices `only` names and no other, linked
    /// to the rest as `link` says: see [`crate::link`].
    pub fn part(&mut self, only: &[String], link: Link) -> Result<()> {
        let here = self.named(only)?;
        for (device, here) in self.devices.iter_mut().zip(here) {
            device.here = here;
        }
        if matches!(link, Link::Join(_)) {
            // The main part runs the world, and keeps the values of the whole site.
            if let Some(world) = &mut self.world {
                world.here = false;
            }
            self.retain = None;
        }
        self.link = Some(link);
        Ok(())
    }

    /// Makes this the main part of the site, which starts a process for the devices that each of
    /// `parts` names and runs the rest: see [`crate::split`].
    pub fn split(&mut self, parts: Vec<Vec<String>>) -> Result<()> {
        // The part each device runs in: this one is 0.
        let mut runs_in = vec![0; self.devices.len()];
        for (part, names) in (1..).zip(&parts) {
            for (at, named) in self.named(names)?.into_iter().enumerate() {
                if !named {
                    continue;
                }
                if runs_in[at] > 0 {
                    bail!("{} is named twice", self.devices[at].name);
                }
                runs_in[at] = part;
            }
        }
        let mut owners = BTreeMap::new();
        let mut lines = BTreeMap::new();
        for (device, &part) in self.devices.iter_mut().zip(&runs_in) {
            device.here = part == 0;
            if let Some(listen) = device.listen.filter(|at| at.port() != 0) {
                let (owner, name) = owners
                    .entry(listen)
                    .or_insert_with(|| (part, device.name.clone()));
                if *owner != part {
                    bail!(
                        "{name} and {} both listen at {listen}: one process has to run them",
                        device.name
                    );
                }
            }
            if let Some(serial) = &device.serial {
                let (owner, name) = lines
                    .entry(serial.port.clone())
                    .or_insert_with(|| (part, device.name.clone()));
                if *owner != part {
                    bail!(
                        "{name} and {} are both on the serial port {}: one process has to run them",
                        device.name,
                        serial.port
                    );
                }
            }
        }
        self.link = Some(Link::Split(parts));
        Ok(())
    }
}

/// A name as a program writes it: upper case, and anything but a letter or a digit an `_`.
pub fn fold(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect()
}

/// A serial line as the site gives it, with the path of a pseudo-terminal made whole.
fn line(serial: Serial, base: &Path) -> Result<Serial> {
    serial.check().map_err(|e| anyhow!(e))?;
    let link = serial.pseudo_terminal().map(|link| base.join(link));
    Ok(match link {
        None => serial,
        Some(link) => serial.on_pseudo_terminal(&link),
    })
}

pub(crate) fn address(text: &str) -> Result<SocketAddr> {
    text.to_socket_addrs()
        .with_context(|| format!("{text} is not an address such as 0.0.0.0:502"))?
        .next()
        .ok_or_else(|| anyhow!("{text} names no address"))
}

/// The vendor a device names: its `vendor`, else its deprecated `personality`, else `generic`.
#[allow(deprecated)]
fn vendor_name<'a>(raw: &'a RawDevice, place: &str, notes: &mut Vec<String>) -> &'a str {
    match (&raw.vendor, &raw.personality) {
        (None, Some(_)) => notes.push(format!(
            "{place}: personality, the name of vendor before 0.11.1, is deprecated and read as \
             vendor: give vendor instead"
        )),
        (Some(_), Some(_)) => notes.push(format!(
            "{place}: personality, the name of vendor before 0.11.1, is deprecated and left out \
             for vendor"
        )),
        _ => {}
    }
    raw.vendor
        .as_deref()
        .or(raw.personality.as_deref())
        .unwrap_or("generic")
}

/// The vendor file a device names, as [`Vendor::named`] takes it. A path through a folder
/// `vendors` or `personalities`, the folder's name before 0.11.1, is looked for under `vendors`
/// first, then under `personalities`, so that sites of either time find their files. A built-in
/// vendor, another path and a file found under neither are left as they are.
fn vendor_file(name: &str, base: &Path) -> String {
    const FOLDERS: [&str; 2] = ["vendors", "personalities"];
    let through = |part: &Component| FOLDERS.iter().any(|folder| part.as_os_str() == *folder);
    let path = Path::new(name);
    if Vendor::builtin(name).is_some() || !path.components().any(|part| through(&part)) {
        return name.to_owned();
    }
    FOLDERS
        .map(|folder| {
            path.components()
                .map(|part| {
                    if through(&part) {
                        Component::Normal(OsStr::new(folder))
                    } else {
                        part
                    }
                })
                .collect::<PathBuf>()
        })
        .into_iter()
        .find(|path| base.join(path).is_file())
        .map_or_else(
            || name.to_owned(),
            |path| path.to_string_lossy().into_owned(),
        )
}

/// The vendor with the site's overrides: its TOML, with theirs laid over it.
fn tuned(vendor: Vendor, overrides: &toml::Table) -> Result<Vendor> {
    if overrides.is_empty() {
        return Ok(vendor);
    }
    fn merge(base: &mut toml::Value, over: &toml::Value) {
        match (base, over) {
            (toml::Value::Table(base), toml::Value::Table(over)) => {
                for (key, value) in over {
                    match base.get_mut(key) {
                        Some(old) => merge(old, value),
                        None => {
                            base.insert(key.clone(), value.clone());
                        }
                    }
                }
            }
            (base, over) => *base = over.clone(),
        }
    }
    let mut value = toml::Value::try_from(&vendor)?;
    merge(&mut value, &toml::Value::Table(overrides.clone()));
    Vendor::parse(&toml::to_string(&value)?).map_err(|e| anyhow!(e))
}

/// A value of the site as a program's value: a `T#` string is a duration, a `D#`, `TOD#` or
/// `DT#` one a date, a time of day or both.
pub fn value(value: &toml::Value) -> Result<Value> {
    Ok(match value {
        toml::Value::Boolean(b) => Value::Bool(*b),
        toml::Value::Integer(n) => Value::Int(*n),
        toml::Value::Float(x) => Value::Real(*x),
        toml::Value::String(text) => literal(text).unwrap_or_else(|| Value::Str(text.clone())),
        toml::Value::Array(items) => {
            Value::Array(items.iter().map(self::value).collect::<Result<_>>()?)
        }
        other => bail!(
            "{other} is not a value a program holds: give a number, TRUE or FALSE, a string, T#5s or a list"
        ),
    })
}

/// The milliseconds of a duration written `T#1m30s` or `TIME#500ms`.
pub fn duration(text: &str) -> Option<i64> {
    let upper = text.trim().to_uppercase();
    if !(upper.starts_with("T#") || upper.starts_with("TIME#") || upper.starts_with("LTIME#")) {
        return None;
    }
    let tokens = plc_emu_st::lexer::tokens(&upper, "value").ok()?;
    match tokens.first().map(|t| &t.0) {
        Some(plc_emu_st::lexer::Tok::Time(Value::Time(ms))) => Some(*ms),
        Some(plc_emu_st::lexer::Tok::Time(Value::LTime(ns))) => Some(ns.div_euclid(1_000_000)),
        _ => None,
    }
}

/// The value of a text that is a literal of a duration, of a date or of a time of day and
/// nothing else: `T#1m30s`, `D#2026-12-16`, `TOD#14:30:00`, `DT#2026-12-16-14:30:00`, and the
/// long ones, `LTOD#14:30:00.000000001`.
pub fn literal(text: &str) -> Option<Value> {
    if let Some(ms) = duration(text) {
        return Some(Value::Time(ms));
    }
    let upper = text.trim().to_uppercase();
    upper.split_once('#')?;
    let tokens = plc_emu_st::lexer::tokens(&upper, "value").ok()?;
    match tokens.as_slice() {
        [
            (plc_emu_st::lexer::Tok::Time(value), _),
            (plc_emu_st::lexer::Tok::Eof, _),
        ] => Some(value.clone()),
        _ => None,
    }
}

fn params(table: &toml::Table) -> Result<Vec<(String, Value)>> {
    table
        .iter()
        .map(|(name, v)| Ok((name.clone(), value(v).with_context(|| name.clone())?)))
        .collect()
}

fn initial(table: &toml::Table) -> Result<Vec<(String, Scalar)>> {
    table
        .iter()
        .map(|(name, v)| Ok((name.clone(), scalar(v).with_context(|| name.clone())?)))
        .collect()
}

/// A value of a map as a site or a scenario gives it: a number, `true` or `false`, or text.
pub(crate) fn scalar(value: &toml::Value) -> Result<Scalar> {
    Ok(match value {
        toml::Value::Boolean(b) => Scalar::Number(f64::from(u8::from(*b))),
        toml::Value::Integer(n) => Scalar::Number(*n as f64),
        toml::Value::Float(x) => Scalar::Number(*x),
        toml::Value::String(text) => Scalar::Text(text.clone()),
        other => bail!("{other} is not a number, true, false or text"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: &str = r#"
        [points]
        level = { address = 40001, type = "uint16", scale = 0.1 }
    "#;

    fn site(text: &str) -> Result<Site> {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("plc-emu-site-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("map.toml"), MAP).unwrap();
        Site::parse(text, &dir.join("site.toml"), &dir)
    }

    #[test]
    fn copies_and_overrides() {
        let site = site(
            r#"
            [site]
            name = "test"
            [[devices]]
            name = "pump"
            listen = "127.0.0.1:1502"
            unit_id = 10
            vendor = "modicon"
            maps = ["map.toml"]
            replicate = 3
            params = { LIMIT = 5.5, NAME = "x", PERIOD = "T#1m30s", FLAGS = [true, false] }
            initial = { level = 55.5 }
            overrides = { timing = { delay = "7ms" }, connections = { max = 2 } }
            [[devices]]
            name = "valve"
            listen = "127.0.0.1:1600"
            replicate = 2
            replicate_by = "port"
            "#,
        )
        .unwrap();
        let names: Vec<&str> = site.devices.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["pump-1", "pump-2", "pump-3", "valve-1", "valve-2"]);
        assert_eq!(site.devices[2].unit_id, 12);
        assert_eq!(site.devices[2].index, 3);
        assert_eq!(site.devices[4].listen.unwrap().port(), 1601);
        let pump = &site.devices[0];
        assert_eq!(pump.vendor.name, "schneider-modicon");
        assert_eq!(pump.vendor.timing.delay, Seconds(0.007));
        assert_eq!(pump.vendor.connections.max, 2);
        assert_eq!(
            pump.vendor.byte_order,
            plc_emu_core::ByteOrder::CDAB,
            "the rest stays"
        );
        assert!(
            pump.params
                .contains(&("PERIOD".into(), Value::Time(90_000)))
        );
        assert!(
            pump.params
                .contains(&("NAME".into(), Value::Str("x".into())))
        );
        assert_eq!(pump.initial, [("level".to_owned(), Scalar::Number(55.5))]);
    }

    #[test]
    fn sites_of_before_vendors() {
        let dir = std::env::temp_dir().join(format!("plc-emu-site-old-{}", std::process::id()));
        for folder in ["vendors", "personalities"] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
        }
        let files = [
            ("vendors/moved.toml", "moved"),
            ("personalities/kept.toml", "kept"),
            ("vendors/both.toml", "new"),
            ("personalities/both.toml", "old"),
        ];
        for (file, name) in files {
            std::fs::write(dir.join(file), format!("name = \"{name}\"")).unwrap();
        }
        let site = Site::parse(
            r#"
            [[devices]]
            name = "a"
            personality = "modicon"
            [[devices]]
            name = "b"
            personality = "personalities/moved.toml"
            [[devices]]
            name = "c"
            vendor = "vendors/kept.toml"
            [[devices]]
            name = "d"
            vendor = "personalities/both.toml"
            [[devices]]
            name = "e"
            vendor = "ge-fanuc"
            personality = "modicon"
            [[devices]]
            name = "f"
            vendor = "vendors/both.toml"
            "#,
            &dir.join("site.toml"),
            &dir,
        )
        .unwrap();
        let vendors: Vec<&str> = site
            .devices
            .iter()
            .map(|d| d.vendor.name.as_str())
            .collect();
        assert_eq!(
            vendors,
            [
                "schneider-modicon",
                "moved",
                "kept",
                "new",
                "ge-fanuc",
                "new"
            ],
            "vendors first, then personalities"
        );
        let noted = |device: &str| {
            site.notes
                .iter()
                .any(|n| n.starts_with(&format!("device {device}:")))
        };
        assert!(
            ["a", "b", "c", "d", "e"].into_iter().all(noted) && !noted("f"),
            "{:#?}",
            site.notes
        );
        assert!(
            Site::parse(
                "[[devices]]\nname = \"g\"\nvendor = \"personalities/none.toml\"",
                &dir.join("site.toml"),
                &dir,
            )
            .unwrap_err()
            .to_string()
            .contains("personalities/none.toml"),
            "a file found nowhere is the one the site names"
        );
    }

    #[test]
    fn devices_on_serial_lines() {
        let site = site(
            r#"
            [[devices]]
            name = "drive"
            serial = { port = "pty:run/bus", baud = 9600 }
            unit_id = 11
            replicate = 2
            [[devices]]
            name = "meter"
            listen = "127.0.0.1:1502"
            serial = { port = "/dev/ttyUSB0", parity = "none" }
            "#,
        )
        .unwrap();
        let line = |at: usize| site.devices[at].serial.as_ref().unwrap();
        assert_eq!(line(0), line(1));
        assert_eq!(site.devices[1].unit_id, 12);
        // Its path starts where the site's file is.
        let link = site.path.parent().unwrap().join("run/bus");
        assert_eq!(line(0).pseudo_terminal(), Some(link.as_path()));
        assert_eq!(line(2).to_string(), "/dev/ttyUSB0 19200 8N2");

        let refused = |first: &str, second: &str| {
            let text =
                format!("[[devices]]\nname = \"a\"\n{first}\n[[devices]]\nname = \"b\"\n{second}");
            format!("{:#}", self::site(&text).unwrap_err())
        };
        let line = "serial = { port = \"COM3\" }";
        let twice = refused(line, line);
        assert_eq!(
            twice,
            "two devices are on the line COM3 19200 8E1 with unit id 1"
        );
        let other = refused(
            line,
            "serial = { port = \"COM3\", baud = 9600 }\nunit_id = 2",
        );
        assert!(other.contains("two settings"), "{other}");
        let all = refused("", "serial = { port = \"COM3\" }\nunit_id = 0");
        assert!(all.contains("device b"), "{all}");
        let bits = refused("serial = { port = \"COM3\", stop_bits = 3 }", "");
        assert!(bits.contains("device a: serial: stop_bits"), "{bits}");
    }

    #[test]
    fn a_part_runs_the_devices_it_names() {
        let text = r#"
            [world]
            programs = ["world.st"]
            [[devices]]
            name = "pump"
            listen = "127.0.0.1:1502"
            programs = ["pump.st"]
            replicate = 2
            [[devices]]
            name = "main valve"
            listen = "127.0.0.1:1600"
            [[devices]]
            name = "valve-1"
            listen = "127.0.0.1:1601"
        "#;
        let main = || Link::Listen(([127, 0, 0, 1], 7084).into());
        let other = || Link::Join("10.0.0.1:7084".into());
        let part = |only: &[&str], link| {
            let mut site = site(text)?;
            let only: Vec<String> = only.iter().map(|name| (*name).to_owned()).collect();
            site.part(&only, link)?;
            let runs = site.devices.iter().filter(|device| device.here);
            let runs: Vec<String> = runs.map(|device| device.name.clone()).collect();
            Ok::<_, anyhow::Error>((site, runs))
        };

        let (site, runs) = part(&["pump"], other()).unwrap();
        assert_eq!(runs, ["pump-1", "pump-2"]);
        assert!(!site.world.unwrap().here);
        assert_eq!(site.devices.len(), 4, "the rest of the site is there");
        let (site, runs) = part(&["Main_Valve", "pump-2"], main()).unwrap();
        assert_eq!(runs, ["pump-2", "main valve"]);
        assert!(site.world.unwrap().here);

        // A name that ends in a number is no copy of one without it.
        let unknown = part(&["pump", "valve"], main()).unwrap_err();
        assert_eq!(unknown.to_string(), "the site has no device valve");

        // The main part keeps the values of all of them.
        for (link, keeps) in [(main(), true), (other(), false)] {
            let mut site = self::site("[site]\nretain = \"kept.json\"").unwrap();
            site.part(&[], link).unwrap();
            assert_eq!(site.retain.is_some(), keeps);
        }

        // One that starts the others runs what it names for none of them.
        let split = |parts: &[&str]| {
            let mut site = self::site(text)?;
            let names = |part: &&str| part.split(',').map(str::to_owned).collect();
            site.split(parts.iter().map(names).collect())?;
            let runs = site.devices.iter().filter(|device| device.here);
            let runs: Vec<String> = runs.map(|device| device.name.clone()).collect();
            assert!(site.world.unwrap().here);
            Ok::<_, anyhow::Error>(runs)
        };
        assert_eq!(split(&["pump"]).unwrap(), ["main valve", "valve-1"]);
        assert_eq!(split(&["valve-1", "pump,main valve"]).unwrap(), [""; 0]);
        for (parts, why) in [
            (&["pump,fan"][..], "the site has no device fan"),
            (&["pump", "pump-2"], "pump-2 is named twice"),
            (
                &["pump-2"],
                "pump-1 and pump-2 both listen at 127.0.0.1:1502: one process has to run them",
            ),
        ] {
            assert_eq!(split(parts).unwrap_err().to_string(), why);
        }
        let mut site = self::site(
            "[[devices]]\nname = \"a\"\nserial = { port = \"COM3\" }\n\
             [[devices]]\nname = \"b\"\nserial = { port = \"COM3\" }\nunit_id = 2",
        )
        .unwrap();
        let refused = site.split(vec![vec!["b".to_owned()]]).unwrap_err();
        assert_eq!(
            refused.to_string(),
            "a and b are both on the serial port COM3: one process has to run them"
        );
    }

    #[test]
    fn mistakes_are_named() {
        let unknown =
            site("[[devices]]\nname = \"a\"\nlisten = \"127.0.0.1:1\"\nsacn = \"1s\"").unwrap_err();
        assert!(format!("{unknown:#}").contains("sacn"), "{unknown:#}");
        let twice = site(
            "[[devices]]\nname = \"a\"\nlisten = \"127.0.0.1:1\"\n[[devices]]\nname = \"b\"\nlisten = \"127.0.0.1:1\"",
        )
        .unwrap_err();
        assert!(format!("{twice:#}").contains("unit id 1"), "{twice:#}");
        let typo = site("[[devices]]\nname = \"a\"\noverrides = { timing = { dleay = \"1ms\" } }")
            .unwrap_err();
        assert!(format!("{typo:#}").contains("dleay"), "{typo:#}");
        let same =
            site("[[devices]]\nname = \"pump-1\"\n[[devices]]\nname = \"PUMP_1\"").unwrap_err();
        assert!(format!("{same:#}").contains("two devices"), "{same:#}");
    }
}
