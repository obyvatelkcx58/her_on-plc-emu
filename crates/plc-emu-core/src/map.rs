//! Register maps: what is at which address of one type of device.
//!
//! One TOML file per device type, one line per value:
//!
//! ```toml
//! [map]
//! name = "Pump station"
//! byte_order = "CDAB"  # of every value that does not say; the device's personality's if left out
//! address_base = 0     # 0: 40120 is holding register 120 on the wire; 1: it is register 119
//!
//! [points]
//! flow       = { address = 40120, type = "float32", unit = "m3/h" }
//! level      = { address = 41059, type = "uint16", scale = 0.1, unit = "%" }
//! speedLimit = { address = 41100, type = "float32", unit = "%", access = "read-write", min = 0, max = 100 }
//! alarms     = { address = 41060, type = "uint16", alarm = true }
//! runCmd     = { address = 17, type = "bool", access = "read-write" }        # coil 17
//! doorOpen   = { area = "discrete-input", register = 3, type = "bool" }     # the area by name
//! version    = { address = 41200, type = "uint16", initial = 3 }
//! serial     = { address = 41201, type = "string", length = 16, initial = "PS-0001" }
//! arr  = { address = 42001, type = "uint16", scale = 0.001, unit = "V", count = 16 }
//! moduleTemp = { address = 43001, type = "int16", count = [4, 8], stride = [100, 2] }
//!
//! [bits]
//! pumpFault = { source = "alarms", bits = 0, alarm = true }
//! levelBand = { source = "alarms", bits = "6-7", labels = ["Normal", "Low", "Very low", "Empty"] }
//! ```
//!
//! An address is in the Modicon convention: the area digit, then the register. `4xxxx` are
//! holding registers, `3xxxx` input registers, `1xxxx` discrete inputs, and a number below 10000
//! is a coil (`0xxxx` without its leading zero). Above 9999 it takes six digits (`410000`). Or
//! name the area, and give the register as it goes on the wire, from 0.
//!
//! The engineering value is `raw * scale + offset`. `access` is `read` (when left out),
//! `read-write` or `write`: what a master may do with the value. `alarm = true`, or the name of
//! the alarm, makes a value an alarm: active while it is not 0.
//!
//! The types are `bool`, `int8`, `uint8`, `int16`, `uint16`, `int32`, `uint32`, `int64`,
//! `uint64`, `float32`, `float64` and `string`. An `int8` or a `uint8` takes a register and is
//! its low byte: below 0 the high byte is all ones, as in an `int16` of the same number, and what
//! a master writes there does not count.
//!
//! A `string` is text, two characters a register: `length` says how many characters it holds.
//! `initial` is what a value holds when the device starts, 0 or no text when left out: a number,
//! `true` or `false`, or the text of a string. `retain = true` makes a value outlive the
//! emulator, where the site names a file to keep such values in: a setpoint a device stores, a
//! counter that goes on from where it was.
//!
//! `count` makes a point an array: so many values of its type, one after another from its
//! address, each a value of its own for a master, `arr[1]` to `arr[16]`, and together
//! an `ARRAY[1..16]` for a program. `stride` says how many registers lie from one value to the
//! next, where other values lie in between; left out, the values are packed. More dimensions take
//! a list each, the outermost first: `moduleTemp[2,5]` is the fifth module of the second rack,
//! with the racks 100 registers apart and the modules 2. `first` is the index of the first value,
//! 1 when left out. What else the point says holds for each of its values, and a bit field of an
//! array is an array of its own.
//!
//! Keys that only a client of the device has a use for (`deadband`, `refresh`) are accepted, so
//! that one file can describe the device to both sides; any other key is unknown, and each
//! unknown key is a note that [`RegisterMap::notes`] returns, for `plc-emu check`.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::codec::{self, ByteOrder, DataType, Scalar};

/// What is wrong with a register map, and where.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{place}: {message}")]
pub struct MapError {
    /// The file, table and key.
    pub place: String,
    /// What is wrong.
    pub message: String,
}

impl MapError {
    fn new(place: impl Into<String>, message: impl Into<String>) -> MapError {
        MapError {
            place: place.into(),
            message: message.into(),
        }
    }
}

/// One of the four Modbus data areas.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Deserialize,
    Serialize
)]
#[serde(rename_all = "kebab-case")]
pub enum Area {
    /// Coils, 0xxxx: bits a master reads (function 1) and writes (5, 15).
    #[serde(alias = "coils")]
    Coil,
    /// Discrete inputs, 1xxxx: bits a master reads (function 2).
    #[serde(alias = "discrete", alias = "discrete-inputs")]
    DiscreteInput,
    /// Input registers, 3xxxx: words a master reads (function 4).
    #[serde(alias = "input", alias = "input-registers")]
    InputRegister,
    /// Holding registers, 4xxxx: words a master reads (3) and writes (6, 16, 22, 23).
    #[serde(alias = "holding", alias = "holding-registers")]
    HoldingRegister,
}

impl Area {
    /// Every area.
    pub const ALL: [Area; 4] = [
        Area::Coil,
        Area::DiscreteInput,
        Area::InputRegister,
        Area::HoldingRegister,
    ];

    /// Whether its cells are bits.
    pub fn is_bits(self) -> bool {
        matches!(self, Area::Coil | Area::DiscreteInput)
    }

    /// Whether a master can write it at all.
    pub fn writable(self) -> bool {
        matches!(self, Area::Coil | Area::HoldingRegister)
    }

    /// The first digit of a Modicon address in this area.
    pub fn digit(self) -> u32 {
        match self {
            Area::Coil => 0,
            Area::DiscreteInput => 1,
            Area::InputRegister => 3,
            Area::HoldingRegister => 4,
        }
    }

    /// Its place in [`Area::ALL`].
    pub fn index(self) -> usize {
        match self {
            Area::Coil => 0,
            Area::DiscreteInput => 1,
            Area::InputRegister => 2,
            Area::HoldingRegister => 3,
        }
    }

    /// The Modicon address of `register` in this area, such as 40120.
    pub fn address(self, register: u16) -> u32 {
        let width = if register > 9999 { 100_000 } else { 10_000 };
        self.digit() * width + u32::from(register)
    }
}

impl std::fmt::Display for Area {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Area::Coil => "coil",
            Area::DiscreteInput => "discrete input",
            Area::InputRegister => "input register",
            Area::HoldingRegister => "holding register",
        })
    }
}

/// What a master may do with a value.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Hash,
    Deserialize,
    Serialize
)]
#[serde(rename_all = "kebab-case")]
pub enum Access {
    /// Read only, the default.
    #[default]
    Read,
    /// Read and written.
    ReadWrite,
    /// Written only: a command register that does not read back.
    Write,
}

impl Access {
    /// Whether a master reads the value back.
    pub fn readable(self) -> bool {
        self != Access::Write
    }

    /// Whether a master may write the value.
    pub fn writable(self) -> bool {
        self != Access::Read
    }
}

/// A value held in one or more registers, or in one coil.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    /// Its name in the map.
    pub name: String,
    /// Its area.
    pub area: Area,
    /// Its first register, zero-based, as sent on the wire.
    pub register: u16,
    /// How it is held.
    pub data_type: DataType,
    /// Its byte order, if the map says: its own, else the map's.
    pub byte_order: Option<ByteOrder>,
    /// Engineering value = raw * scale + offset.
    pub scale: f64,
    /// Engineering value = raw * scale + offset.
    pub offset: f64,
    /// Its engineering unit, such as `m3/h`.
    pub unit: Option<String>,
    /// What it is.
    pub description: Option<String>,
    /// What a master may do with it.
    pub access: Access,
    /// The lowest valid engineering value.
    pub min: Option<f64>,
    /// The highest valid engineering value.
    pub max: Option<f64>,
    /// An alarm: active while its value is not 0.
    pub alarm: bool,
    /// What it holds when the device starts, if not 0 or no text.
    pub initial: Option<Scalar>,
    /// Whether its value outlives the emulator, where the site keeps such values.
    pub retain: bool,
    /// For an array of values, its dimensions, the outermost first; none for one value.
    pub dims: Vec<Dim>,
    /// The index of the first value of each dimension of an array.
    pub first: i64,
}

/// One dimension of an array of values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dim {
    /// How many values lie along it.
    pub count: u32,
    /// How many registers (or coils) lie from one of them to the next.
    pub stride: u32,
}

impl Point {
    /// How many registers (or coils) it takes; each of its values, when it is an array.
    pub fn registers(&self) -> u16 {
        self.data_type.registers()
    }

    /// The first register of each of its values: of the one, or of the elements of an array in
    /// their order, the last dimension running fastest.
    pub fn starts(&self) -> Vec<u16> {
        let mut starts = vec![u32::from(self.register)];
        for dim in &self.dims {
            starts = starts
                .iter()
                .flat_map(|start| (0..dim.count).map(move |at| start + at * dim.stride))
                .collect();
        }
        // A map that is read has every value in its area.
        starts.into_iter().map(|start| start as u16).collect()
    }
}

/// Bits `first_bit..=last_bit` of an integer point: a flag, a number, or one of `labels`.
#[derive(Debug, Clone, PartialEq)]
pub struct BitField {
    /// Its name in the map.
    pub name: String,
    /// The point the bits are taken from.
    pub source: String,
    /// The first bit, 0 being the least significant.
    pub first_bit: u8,
    /// The last bit.
    pub last_bit: u8,
    /// The label of each value, if the bits are an enumeration.
    pub labels: Vec<String>,
    /// What it is.
    pub description: Option<String>,
    /// An alarm: active while its value is not 0.
    pub alarm: bool,
}

/// A register map: the values of one type of device.
#[derive(Debug, Clone, PartialEq)]
pub struct RegisterMap {
    /// Its name.
    pub name: String,
    /// What it maps.
    pub description: String,
    /// The byte order of the values that do not set their own, if the map says.
    pub byte_order: Option<ByteOrder>,
    /// Its values, by area and register.
    pub points: Vec<Point>,
    /// The bit fields taken from them.
    pub bits: Vec<BitField>,
    /// What the file says that the emulator does not use: unknown keys, most likely typing
    /// mistakes.
    pub notes: Vec<String>,
    /// The unknown keys, each with where it is.
    unknown: BTreeMap<String, Vec<String>>,
}

impl RegisterMap {
    /// Reads and checks the register map in `path`.
    pub fn load(path: &Path) -> Result<RegisterMap, MapError> {
        let place = path.display().to_string();
        let text = std::fs::read_to_string(path)
            .map_err(|error| MapError::new(&place, error.to_string()))?;
        let stem = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        RegisterMap::parse(&text, &place, &stem)
    }

    /// Reads and checks a register map; `place` names it in errors, `default_name` names it if
    /// its `[map]` does not.
    pub fn parse(text: &str, place: &str, default_name: &str) -> Result<RegisterMap, MapError> {
        let raw: RawMap =
            toml::from_str(text).map_err(|error| MapError::new(place, error.to_string()))?;
        // Where each unknown key is: a key a whole map uses is one note, not one a value.
        let mut unknown: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut note = |at: &str, extra: &BTreeMap<String, toml::Value>| {
            for key in extra
                .keys()
                .filter(|key| !IGNORED_KEYS.contains(&key.as_str()))
            {
                unknown.entry(key.clone()).or_default().push(at.to_owned());
            }
        };
        note(place, &raw.extra);
        let header = raw.map.unwrap_or_default();
        note(&format!("{place} [map]"), &header.extra);
        let base = header.address_base.unwrap_or(0);
        if base > 1 {
            return Err(MapError::new(
                format!("{place} [map] address_base"),
                "must be 0 or 1",
            ));
        }
        if raw.points.is_empty() {
            return Err(MapError::new(place, "no [points]"));
        }
        let mut points = Vec::with_capacity(raw.points.len());
        for (name, data) in raw.points {
            let at = format!("{place} [points] {name}");
            note(&at, &data.extra);
            points.push(point(&at, name, data, base)?);
        }
        let mut bits = Vec::with_capacity(raw.bits.len());
        for (name, data) in raw.bits {
            let at = format!("{place} [bits] {name}");
            note(&at, &data.extra);
            bits.push(bit_field(&at, name, data, &points)?);
        }
        let mut names = BTreeSet::new();
        for name in points
            .iter()
            .map(|p| &p.name)
            .chain(bits.iter().map(|b| &b.name))
        {
            if !names.insert(name) {
                return Err(MapError::new(
                    place,
                    format!("the name {name} is used more than once"),
                ));
            }
        }
        points.sort_by_key(|p| (p.area, p.register));
        Ok(RegisterMap {
            name: header.name.unwrap_or_else(|| default_name.to_owned()),
            description: header.description.unwrap_or_default(),
            byte_order: header.byte_order,
            points,
            bits,
            notes: notes(&unknown),
            unknown,
        })
    }

    /// Takes `keys` in silence: keys the file carries for another program that reads it too.
    pub fn allow(&mut self, keys: &[String]) {
        self.unknown.retain(|key, _| !keys.contains(key));
        self.notes = notes(&self.unknown);
    }

    /// The point named `name`.
    pub fn point(&self, name: &str) -> Option<&Point> {
        self.points.iter().find(|p| p.name == name)
    }
}

/// One note an unknown key, with the first place it is at.
fn notes(unknown: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    unknown
        .iter()
        .filter_map(|(key, places)| {
            let first = places.first()?;
            Some(match places.len() {
                1 => format!("{first}: unknown key {key:?}, not used"),
                n => format!("{first} and {} more: unknown key {key:?}, not used", n - 1),
            })
        })
        .collect()
}

/// Keys a client of the device reads in the same file, which mean nothing to an emulator.
const IGNORED_KEYS: [&str; 2] = ["deadband", "refresh"];

/// The area and zero-based register of a Modicon address: 40120 is holding register 120 when
/// `base` is 0 and 119 when it is 1; 410000 is holding register 10000; 17 is coil 17.
pub fn parse_address(address: u32, base: u8) -> Result<(Area, u16), String> {
    let digits = address.to_string();
    let (area, index) = match digits.len() {
        1..=4 => (Area::Coil, address),
        5 | 6 => {
            let area = match &digits[..1] {
                "1" => Area::DiscreteInput,
                "3" => Area::InputRegister,
                "4" => Area::HoldingRegister,
                other => return Err(format!("{address}: there is no area {other}xxxx")),
            };
            let index = digits[1..].parse::<u32>().map_err(|e| e.to_string())?;
            (area, index)
        }
        _ => {
            return Err(format!(
                "{address} is not an address such as 40120, 30001 or 17"
            ));
        }
    };
    let register = i64::from(index) - i64::from(base);
    let register = u16::try_from(register).map_err(|_| format!("{address} is out of range"))?;
    Ok((area, register))
}

#[derive(Debug, Default, Deserialize)]
struct RawHeader {
    name: Option<String>,
    description: Option<String>,
    byte_order: Option<ByteOrder>,
    address_base: Option<u8>,
    #[serde(flatten)]
    extra: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Deserialize)]
struct RawMap {
    map: Option<RawHeader>,
    #[serde(default)]
    points: BTreeMap<String, RawPoint>,
    #[serde(default)]
    bits: BTreeMap<String, RawBits>,
    #[serde(flatten)]
    extra: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Deserialize)]
struct RawPoint {
    address: Option<u32>,
    area: Option<Area>,
    register: Option<u16>,
    #[serde(rename = "type")]
    data_type: TypeName,
    length: Option<u16>,
    initial: Option<RawInitial>,
    byte_order: Option<ByteOrder>,
    scale: Option<f64>,
    offset: Option<f64>,
    unit: Option<String>,
    description: Option<String>,
    access: Option<Access>,
    min: Option<f64>,
    max: Option<f64>,
    alarm: Option<RawAlarm>,
    retain: Option<bool>,
    count: Option<RawDims>,
    stride: Option<RawDims>,
    first: Option<i64>,
    #[serde(flatten)]
    extra: BTreeMap<String, toml::Value>,
}

/// `count = 16`, or a number a dimension: `count = [4, 8]`.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum RawDims {
    One(u32),
    Each(Vec<u32>),
}

impl RawDims {
    fn each(self) -> Vec<u32> {
        match self {
            RawDims::One(one) => vec![one],
            RawDims::Each(each) => each,
        }
    }
}

/// A type as a map names it; a string's length is a key of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum TypeName {
    Bool,
    Int8,
    Uint8,
    Int16,
    Uint16,
    Int32,
    Uint32,
    Float32,
    Int64,
    Uint64,
    Float64,
    String,
}

/// `initial = 3`, `true`, or the text of a string.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum RawInitial {
    Flag(bool),
    Number(f64),
    Text(String),
}

/// `alarm = true`, or the kind of alarm.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum RawAlarm {
    Flag(bool),
    Kind(String),
}

impl RawAlarm {
    fn is_alarm(&self) -> bool {
        match self {
            RawAlarm::Flag(flag) => *flag,
            RawAlarm::Kind(kind) => !kind.trim().is_empty(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum RawBitSpec {
    One(u8),
    Range(String),
}

#[derive(Debug, Deserialize)]
struct RawBits {
    source: String,
    bits: RawBitSpec,
    #[serde(default)]
    labels: Vec<String>,
    description: Option<String>,
    alarm: Option<RawAlarm>,
    #[serde(flatten)]
    extra: BTreeMap<String, toml::Value>,
}

fn point(place: &str, name: String, raw: RawPoint, base: u8) -> Result<Point, MapError> {
    let (area, register) = match (raw.address, raw.area, raw.register) {
        (Some(address), None, None) => parse_address(address, base)
            .map_err(|e| MapError::new(format!("{place} address"), e))?,
        (None, Some(area), Some(register)) => (area, register),
        _ => {
            return Err(MapError::new(
                place,
                "give either address (40120), or area and register (\"holding-register\", 120)",
            ));
        }
    };
    let data_type = match (raw.data_type, raw.length) {
        (TypeName::String, Some(length @ 1..)) => DataType::String(length.div_ceil(2)),
        (TypeName::String, _) => {
            return Err(MapError::new(
                place,
                "a string needs its length: how many characters it holds, two a register",
            ));
        }
        (_, Some(_)) => {
            return Err(MapError::new(
                format!("{place} length"),
                "is the length of a string, and the type is not string",
            ));
        }
        (TypeName::Bool, None) => DataType::Bool,
        (TypeName::Int8, None) => DataType::Int8,
        (TypeName::Uint8, None) => DataType::Uint8,
        (TypeName::Int16, None) => DataType::Int16,
        (TypeName::Uint16, None) => DataType::Uint16,
        (TypeName::Int32, None) => DataType::Int32,
        (TypeName::Uint32, None) => DataType::Uint32,
        (TypeName::Float32, None) => DataType::Float32,
        (TypeName::Int64, None) => DataType::Int64,
        (TypeName::Uint64, None) => DataType::Uint64,
        (TypeName::Float64, None) => DataType::Float64,
    };
    let text = matches!(data_type, DataType::String(_));
    if area.is_bits() && data_type != DataType::Bool {
        return Err(MapError::new(
            format!("{place} type"),
            format!("a {area} holds one bit: the type must be bool"),
        ));
    }
    if (text || data_type == DataType::Bool) && (raw.scale.is_some() || raw.offset.is_some()) {
        return Err(MapError::new(
            place,
            format!("a {} cannot be scaled", data_type.name()),
        ));
    }
    if text
        && (raw.min.is_some()
            || raw.max.is_some()
            || raw.alarm.as_ref().is_some_and(RawAlarm::is_alarm))
    {
        return Err(MapError::new(place, "a string has no min, max or alarm"));
    }
    if u32::from(register) + u32::from(data_type.registers()) > 0x1_0000 {
        return Err(MapError::new(
            place,
            "the value does not end below register 65536",
        ));
    }
    if let (Some(min), Some(max)) = (raw.min, raw.max)
        && min > max
    {
        return Err(MapError::new(
            place,
            format!("min {min} is above max {max}"),
        ));
    }
    let scale = raw.scale.unwrap_or(1.0);
    if scale == 0.0 || !scale.is_finite() {
        return Err(MapError::new(
            format!("{place} scale"),
            "must be a finite number other than 0",
        ));
    }
    let access = raw.access.unwrap_or_default();
    if access.writable() && !area.writable() {
        return Err(MapError::new(
            format!("{place} access"),
            format!("a {area} cannot be written: only coils and holding registers can"),
        ));
    }
    let dims = match raw.count {
        Some(count) => dimensions(place, count.each(), raw.stride, register, data_type)?,
        None if raw.stride.is_some() || raw.first.is_some() => {
            return Err(MapError::new(
                place,
                "stride and first are of an array: give its count",
            ));
        }
        None => Vec::new(),
    };
    let mut point = Point {
        name,
        area,
        register,
        data_type,
        byte_order: raw.byte_order,
        scale,
        offset: raw.offset.unwrap_or(0.0),
        unit: raw.unit.filter(|u| !u.is_empty()),
        description: raw.description.filter(|d| !d.is_empty()),
        access,
        min: raw.min,
        max: raw.max,
        alarm: raw.alarm.is_some_and(|a| a.is_alarm()),
        initial: None,
        retain: raw.retain.unwrap_or(false),
        dims,
        first: raw.first.unwrap_or(1),
    };
    if let Some(initial) = raw.initial {
        let place = format!("{place} initial");
        point.initial = Some(starting_value(&place, initial, &point, raw.length)?);
    }
    Ok(point)
}

/// The dimensions of an array of `counts` values of `data_type` from `register`: `strides` apart,
/// or packed. Its values must lie in the area, and apart from each other.
fn dimensions(
    place: &str,
    counts: Vec<u32>,
    strides: Option<RawDims>,
    register: u16,
    data_type: DataType,
) -> Result<Vec<Dim>, MapError> {
    let registers = u64::from(data_type.registers());
    let at = |key: &str| format!("{place} {key}");
    if counts.is_empty() || counts.contains(&0) {
        return Err(MapError::new(
            at("count"),
            "is how many values the array has along each dimension: 1 or more",
        ));
    }
    let total: u64 = counts.iter().map(|count| u64::from(*count)).product();
    if total * registers > 0x1_0000 {
        return Err(MapError::new(
            at("count"),
            format!("{total} values of {registers} register(s) do not fit an area"),
        ));
    }
    let strides = match strides {
        Some(strides) => strides.each(),
        // Packed: the values of the last dimension one after another, and each outer dimension
        // as far apart as what it holds is long.
        None => {
            let mut strides = vec![registers as u32; counts.len()];
            for dim in (0..counts.len() - 1).rev() {
                strides[dim] = strides[dim + 1] * counts[dim + 1];
            }
            strides
        }
    };
    if strides.len() != counts.len() || strides.contains(&0) {
        return Err(MapError::new(
            at("stride"),
            format!(
                "is how many registers lie from one value to the next: {} number(s), 1 or more",
                counts.len()
            ),
        ));
    }
    let span: u64 = counts
        .iter()
        .zip(&strides)
        .map(|(count, stride)| u64::from(count - 1) * u64::from(*stride))
        .sum();
    if u64::from(register) + span + registers > 0x1_0000 {
        return Err(MapError::new(
            place,
            "the array does not end below register 65536",
        ));
    }
    let dims: Vec<Dim> = counts
        .iter()
        .zip(&strides)
        .map(|(&count, &stride)| Dim {
            count,
            // What lies along a dimension of one value is never stepped over.
            stride: if count == 1 { 1 } else { stride },
        })
        .collect();
    let mut starts: Vec<u64> = vec![0];
    for dim in &dims {
        starts = starts
            .iter()
            .flat_map(|start| {
                (0..u64::from(dim.count)).map(move |n| start + n * u64::from(dim.stride))
            })
            .collect();
    }
    starts.sort_unstable();
    if starts.windows(2).any(|pair| pair[1] - pair[0] < registers) {
        return Err(MapError::new(
            at("stride"),
            format!("the values overlap: each takes {registers} register(s)"),
        ));
    }
    Ok(dims)
}

/// What `point` holds at start, as `raw` says: text for a string, which must fit its `length`;
/// a number for any other type, within its min and max and the range of its type.
fn starting_value(
    place: &str,
    raw: RawInitial,
    point: &Point,
    length: Option<u16>,
) -> Result<Scalar, MapError> {
    let value = match (raw, point.data_type) {
        (RawInitial::Text(text), DataType::String(_)) => {
            let length = length.unwrap_or_default();
            if text.len() > usize::from(length) {
                return Err(MapError::new(
                    place,
                    format!("{text:?} is longer than the {length} characters of the string"),
                ));
            }
            return Ok(Scalar::Text(text));
        }
        (RawInitial::Text(text), other) => {
            return Err(MapError::new(
                place,
                format!("{text:?} is text, and a {} holds a number", other.name()),
            ));
        }
        (_, DataType::String(_)) => {
            return Err(MapError::new(place, "a string holds text, in quotes"));
        }
        (RawInitial::Flag(flag), _) => f64::from(u8::from(flag)),
        (RawInitial::Number(x), _) => x,
    };
    if let Some(min) = point.min.filter(|min| value < *min) {
        return Err(MapError::new(place, format!("{value} is below min {min}")));
    }
    if let Some(max) = point.max.filter(|max| value > *max) {
        return Err(MapError::new(place, format!("{value} is above max {max}")));
    }
    if point.data_type.is_integer() {
        let raw = ((value - point.offset) / point.scale).round();
        let order = ByteOrder::ABCD;
        let held = codec::decode(
            point.data_type,
            order,
            &codec::encode(point.data_type, order, raw),
        );
        if held != raw {
            return Err(MapError::new(
                place,
                format!("{value} does not fit a {}", point.data_type.name()),
            ));
        }
    }
    Ok(Scalar::Number(value))
}

fn bit_field(
    place: &str,
    name: String,
    raw: RawBits,
    points: &[Point],
) -> Result<BitField, MapError> {
    let source = points
        .iter()
        .find(|p| p.name == raw.source)
        .ok_or_else(|| {
            MapError::new(
                format!("{place} source"),
                format!("no point {}", raw.source),
            )
        })?;
    if !source.data_type.is_integer() {
        return Err(MapError::new(
            format!("{place} source"),
            format!(
                "{} is a {}, not an integer",
                source.name,
                source.data_type.name()
            ),
        ));
    }
    let (first_bit, last_bit) = match raw.bits {
        RawBitSpec::One(bit) => (bit, bit),
        RawBitSpec::Range(range) => {
            let parse = |text: &str| text.trim().parse::<u8>().ok();
            let (first, last) = match range.split_once('-') {
                Some((first, last)) => (parse(first), parse(last)),
                None => (parse(&range), parse(&range)),
            };
            first.zip(last).ok_or_else(|| {
                MapError::new(
                    format!("{place} bits"),
                    "is one bit, 3, or a range, \"6-7\"",
                )
            })?
        }
    };
    let width = source.data_type.bits();
    if first_bit > last_bit || u16::from(last_bit) >= width || last_bit - first_bit >= 32 {
        return Err(MapError::new(
            format!("{place} bits"),
            format!("{first_bit}-{last_bit} is not a range of at most 32 bits within {width}"),
        ));
    }
    Ok(BitField {
        name,
        source: raw.source,
        first_bit,
        last_bit,
        labels: raw.labels,
        description: raw.description.filter(|d| !d.is_empty()),
        alarm: raw.alarm.is_some_and(|a| a.is_alarm()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(parse_address(40120, 0), Ok((Area::HoldingRegister, 120)));
        assert_eq!(parse_address(40120, 1), Ok((Area::HoldingRegister, 119)));
        assert_eq!(parse_address(410000, 0), Ok((Area::HoldingRegister, 10000)));
        assert_eq!(parse_address(30001, 1), Ok((Area::InputRegister, 0)));
        assert_eq!(parse_address(10007, 0), Ok((Area::DiscreteInput, 7)));
        assert_eq!(parse_address(17, 0), Ok((Area::Coil, 17)));
        assert_eq!(parse_address(1, 1), Ok((Area::Coil, 0)));
        assert!(parse_address(40000, 1).is_err());
        assert!(parse_address(50000, 0).is_err());
        assert!(parse_address(4_000_000, 0).is_err());
        assert_eq!(Area::HoldingRegister.address(120), 40120);
        assert_eq!(Area::HoldingRegister.address(10000), 410000);
    }

    const MAP: &str = r#"
        [map]
        name = "Test"
        byte_order = "CDAB"

        [points]
        flow = { address = 40120, type = "float32", unit = "m3/h", tag = "FT-101", deadband = 0.5 }
        level = { address = 41059, type = "uint16", scale = 0.1, unit = "%", refresh = "10s", tag = "LT-101" }
        alarms = { address = 41060, type = "uint16", alarm = "LEVEL_HIGH" }
        speedLimit = { address = 41100, type = "float32", access = "read-write", min = 0, max = 100, colour = "red" }
        runCmd = { address = 17, type = "bool", access = "read-write" }
        doorOpen = { area = "discrete-input", register = 3, type = "bool" }

        [bits]
        pumpFault = { source = "alarms", bits = 0, alarm = true }
        levelBand = { source = "alarms", bits = "6-7", labels = ["Normal", "Low", "Very low", "Empty"] }
    "#;

    #[test]
    fn parses() {
        let map = RegisterMap::parse(MAP, "test.toml", "test").unwrap();
        assert_eq!(map.name, "Test");
        assert_eq!(map.byte_order, Some(ByteOrder::CDAB));
        assert_eq!(map.points.len(), 6);
        let p = map.point("flow").unwrap();
        assert_eq!((p.area, p.register), (Area::HoldingRegister, 120));
        let limit = map.point("speedLimit").unwrap();
        assert_eq!(
            (limit.access, limit.min, limit.max),
            (Access::ReadWrite, Some(0.0), Some(100.0))
        );
        assert_eq!(map.point("runCmd").unwrap().area, Area::Coil);
        assert_eq!(map.point("doorOpen").unwrap().register, 3);
        assert!(map.point("alarms").unwrap().alarm);
        assert_eq!(map.bits.len(), 2);
        let band = map.bits.iter().find(|b| b.name == "levelBand").unwrap();
        assert_eq!((band.first_bit, band.last_bit), (6, 7));
        // The keys only a client has a use for pass in silence; a stranger is noted, once.
        assert_eq!(map.notes.len(), 2, "{:?}", map.notes);
        assert!(map.notes[0].contains("speedLimit") && map.notes[0].contains("\"colour\""));
        assert!(map.notes[1].contains("and 1 more") && map.notes[1].contains("\"tag\""));
        // A key another program reads in the same file, taken in silence.
        let mut map = map;
        map.allow(&["tag".to_owned()]);
        assert_eq!(map.notes.len(), 1, "{:?}", map.notes);
        assert!(map.notes[0].contains("\"colour\""));
    }

    #[test]
    fn refuses() {
        let bad = |points: &str| {
            RegisterMap::parse(&format!("[points]\n{points}"), "t", "t")
                .unwrap_err()
                .to_string()
        };
        assert!(bad("a = { address = 17, type = \"uint16\" }").contains("must be bool"));
        assert!(
            bad("a = { address = 30001, type = \"uint16\", access = \"write\" }")
                .contains("cannot be written")
        );
        assert!(bad("a = { type = \"uint16\" }").contains("give either address"));
        assert!(bad("a = { address = 40001, type = \"uint16\", scale = 0 }").contains("scale"));
        assert!(bad("a = { address = 465535, type = \"float32\" }").contains("65536"));
        let bits = RegisterMap::parse(
            "[points]\na = { address = 40001, type = \"float32\" }\n[bits]\nb = { source = \"a\", bits = 1 }",
            "t",
            "t",
        );
        assert!(bits.unwrap_err().to_string().contains("not an integer"));
        assert!(RegisterMap::parse("[map]\nname = \"x\"", "t", "t").is_err());
    }

    #[test]
    fn arrays() {
        let map = RegisterMap::parse(
            r#"
            [points]
            cells = { address = 42001, type = "uint16", count = 4 }
            power = { address = 43001, type = "float32", count = 3 }
            temps = { address = 44001, type = "int16", count = [2, 3], stride = [100, 2], first = 0 }
            grid = { address = 45001, type = "uint16", count = [2, 3] }
            flags = { address = 100, type = "bool", count = 65436 }
            "#,
            "t",
            "t",
        )
        .unwrap();
        let starts = |name: &str| map.point(name).unwrap().starts();
        assert_eq!(starts("cells"), [2001, 2002, 2003, 2004]);
        assert_eq!(
            starts("power"),
            [3001, 3003, 3005],
            "packed: two registers each"
        );
        assert_eq!(starts("temps"), [4001, 4003, 4005, 4101, 4103, 4105]);
        assert_eq!(starts("grid"), [5001, 5002, 5003, 5004, 5005, 5006]);
        assert_eq!(starts("flags").last(), Some(&65535));
        assert_eq!(
            (
                map.point("cells").unwrap().first,
                map.point("temps").unwrap().first
            ),
            (1, 0)
        );
        assert!(map.point("cells").unwrap().registers() == 1 && map.notes.is_empty());

        let bad = |point: &str| {
            RegisterMap::parse(&format!("[points]\na = {{ {point} }}"), "t", "t")
                .unwrap_err()
                .to_string()
        };
        assert!(bad(r#"address = 40001, type = "uint16", count = 0"#).contains("1 or more"));
        assert!(bad(r#"address = 40001, type = "uint16", stride = 2"#).contains("give its count"));
        assert!(bad(r#"address = 40001, type = "uint16", first = 0"#).contains("give its count"));
        assert!(
            bad(r#"address = 40001, type = "float32", count = 4, stride = 1"#).contains("overlap")
        );
        assert!(
            bad(r#"address = 40001, type = "uint16", count = [2, 3], stride = [2, 1]"#)
                .contains("overlap")
        );
        assert!(
            bad(r#"address = 40001, type = "uint16", count = [2, 3], stride = 4"#)
                .contains("2 number(s)")
        );
        assert!(bad(r#"address = 465000, type = "uint16", count = 600"#).contains("65536"));
        assert!(bad(r#"address = 40001, type = "float32", count = 40000"#).contains("do not fit"));
    }

    #[test]
    fn strings_and_initial_values() {
        let map = RegisterMap::parse(
            r#"
            [points]
            serial = { address = 40010, type = "string", length = 7, initial = "PS-0001" }
            version = { address = 40020, type = "uint16", initial = 3 }
            limit = { address = 40021, type = "int16", scale = 0.1, initial = -12.5 }
            enabled = { address = 5, type = "bool", initial = true }
            spare = { address = 40022, type = "string", length = 4 }
            "#,
            "t",
            "t",
        )
        .unwrap();
        let serial = map.point("serial").unwrap();
        assert_eq!(serial.data_type, DataType::String(4));
        assert_eq!(serial.registers(), 4);
        assert_eq!(serial.initial, Some(Scalar::Text("PS-0001".into())));
        assert_eq!(
            map.point("version").unwrap().initial,
            Some(Scalar::Number(3.0))
        );
        assert_eq!(
            map.point("limit").unwrap().initial,
            Some(Scalar::Number(-12.5))
        );
        assert_eq!(
            map.point("enabled").unwrap().initial,
            Some(Scalar::Number(1.0))
        );
        assert_eq!(map.point("spare").unwrap().initial, None);
        assert!(map.notes.is_empty(), "{:?}", map.notes);

        let bad = |point: &str| {
            RegisterMap::parse(&format!("[points]\na = {{ {point} }}"), "t", "t")
                .unwrap_err()
                .to_string()
        };
        assert!(bad(r#"address = 40001, type = "string""#).contains("needs its length"));
        assert!(bad(r#"address = 40001, type = "uint16", length = 2"#).contains("not string"));
        assert!(
            bad(r#"address = 40001, type = "string", length = 2, scale = 2"#).contains("scaled")
        );
        assert!(bad(r#"address = 40001, type = "string", length = 2, max = 2"#).contains("no min"));
        assert!(
            bad(r#"address = 40001, type = "string", length = 2, initial = "ABC""#)
                .contains("longer")
        );
        assert!(
            bad(r#"address = 40001, type = "string", length = 2, initial = 1"#).contains("text")
        );
        assert!(
            bad(r#"address = 40001, type = "uint16", initial = "1""#).contains("holds a number")
        );
        assert!(
            bad(r#"address = 40001, type = "uint16", initial = 70000"#).contains("does not fit")
        );
        assert!(bad(r#"address = 40001, type = "uint16", initial = -1"#).contains("does not fit"));
        assert!(bad(r#"address = 40001, type = "uint8", initial = 256"#).contains("does not fit"));
        assert!(bad(r#"address = 40001, type = "int8", initial = -129"#).contains("does not fit"));
        assert!(bad(r#"address = 17, type = "uint8""#).contains("must be bool"));
        assert!(
            bad(r#"address = 40001, type = "uint16", max = 10, initial = 11"#)
                .contains("above max")
        );
        assert!(bad(r#"address = 465530, type = "string", length = 14"#).contains("65536"));
    }
}
