use std::{collections::BTreeMap, net::SocketAddr, path::PathBuf};

use plc_emu_core::{Access, RegisterMap, Scalar, Seconds, Vendor};
use plc_emu_modbus_rtu::Serial;
use plc_emu_st::Value;
use serde::Deserialize;

use crate::{
    link::Link,
    site::{OnFault, ReplicateBy},
};

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct RawHeader {
    pub(super) name: Option<String>,
    pub(super) description: String,
    pub(super) http: Option<String>,
    pub(super) seed: Option<u64>,
    pub(super) time_scale: Option<f64>,
    pub(super) events: Option<usize>,
    pub(super) map_keys: Vec<String>,
    pub(super) retain: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawWorld {
    #[serde(default)]
    pub(super) programs: Vec<String>,
    pub(super) scan: Option<Seconds>,
    #[serde(default)]
    pub(super) params: toml::Table,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawDevice {
    pub(super) name: String,
    #[serde(default)]
    pub(super) description: String,
    pub(super) listen: Option<String>,
    pub(super) serial: Option<Serial>,
    pub(super) unit_id: Option<u8>,
    pub(super) vendor: Option<String>,
    /// The name of `vendor` before 0.11.1, read when `vendor` is left out. It is deprecated: a
    /// site should give `vendor` instead.
    #[deprecated(note = "use `vendor` instead")]
    pub(super) personality: Option<String>,
    #[serde(default)]
    pub(super) maps: Vec<String>,
    #[serde(default)]
    pub(super) programs: Vec<String>,
    pub(super) scan: Option<Seconds>,
    #[serde(default)]
    pub(super) params: toml::Table,
    #[serde(default)]
    pub(super) initial: toml::Table,
    #[serde(default)]
    pub(super) access: BTreeMap<String, Access>,
    #[serde(default)]
    pub(super) overrides: toml::Table,
    pub(super) replicate: Option<u32>,
    #[serde(default)]
    pub(super) replicate_by: ReplicateBy,
    #[serde(default)]
    pub(super) on_fault: OnFault,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawSite {
    #[serde(default)]
    pub(super) site: RawHeader,
    pub(super) world: Option<RawWorld>,
    #[serde(default)]
    pub(super) devices: Vec<RawDevice>,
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
