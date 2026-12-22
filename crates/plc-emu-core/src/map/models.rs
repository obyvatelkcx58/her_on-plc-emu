use std::collections::BTreeMap;

use serde::Deserialize;

use crate::{
    codec::{ByteOrder, DataType, Scalar},
    map::{Access, Area, RawAlarm, RawBitSpec, RawDims, RawInitial, TypeName},
};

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
    pub(super) fn new(place: impl Into<String>, message: impl Into<String>) -> MapError {
        MapError {
            place: place.into(),
            message: message.into(),
        }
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
    pub(super) unknown: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct RawHeader {
    pub(super) name: Option<String>,
    pub(super) description: Option<String>,
    pub(super) byte_order: Option<ByteOrder>,
    pub(super) address_base: Option<u8>,
    #[serde(flatten)]
    pub(super) extra: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Deserialize)]
pub(super) struct RawMap {
    pub(super) map: Option<RawHeader>,
    #[serde(default)]
    pub(super) points: BTreeMap<String, RawPoint>,
    #[serde(default)]
    pub(super) bits: BTreeMap<String, RawBits>,
    #[serde(flatten)]
    pub(super) extra: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Deserialize)]
pub(super) struct RawPoint {
    pub(super) address: Option<u32>,
    pub(super) area: Option<Area>,
    pub(super) register: Option<u16>,
    #[serde(rename = "type")]
    pub(super) data_type: TypeName,
    pub(super) length: Option<u16>,
    pub(super) initial: Option<RawInitial>,
    pub(super) byte_order: Option<ByteOrder>,
    pub(super) scale: Option<f64>,
    pub(super) offset: Option<f64>,
    pub(super) unit: Option<String>,
    pub(super) description: Option<String>,
    pub(super) access: Option<Access>,
    pub(super) min: Option<f64>,
    pub(super) max: Option<f64>,
    pub(super) alarm: Option<RawAlarm>,
    pub(super) retain: Option<bool>,
    pub(super) count: Option<RawDims>,
    pub(super) stride: Option<RawDims>,
    pub(super) first: Option<i64>,
    #[serde(flatten)]
    pub(super) extra: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Deserialize)]
pub(super) struct RawBits {
    pub(super) source: String,
    pub(super) bits: RawBitSpec,
    #[serde(default)]
    pub(super) labels: Vec<String>,
    pub(super) description: Option<String>,
    pub(super) alarm: Option<RawAlarm>,
    #[serde(flatten)]
    pub(super) extra: BTreeMap<String, toml::Value>,
}
