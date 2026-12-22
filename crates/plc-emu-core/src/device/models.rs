use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};

use serde::Serialize;

use crate::{
    codec::{ByteOrder, DataType, Scalar},
    device::TagId,
    map::{Access, Area},
    time::SiteTime,
};

/// A named value of a device: a point of a register map, or a bit field of one.
#[derive(Debug, Clone, PartialEq)]
pub struct Tag {
    /// Its name in the map.
    pub name: String,
    /// Its area.
    pub area: Area,
    /// Its first register, zero-based, as sent on the wire.
    pub register: u16,
    /// How it is held.
    pub data_type: DataType,
    /// Its byte order.
    pub byte_order: ByteOrder,
    /// Engineering value = raw * scale + offset.
    pub scale: f64,
    /// Engineering value = raw * scale + offset.
    pub offset: f64,
    /// For a bit field: the first and the last bit of the point's raw integer.
    pub bits: Option<(u8, u8)>,
    /// For a bit field that is an enumeration: the label of each value.
    pub labels: Vec<String>,
    /// What a master may do with it.
    pub access: Access,
    /// Its engineering unit.
    pub unit: Option<String>,
    /// What it is.
    pub description: Option<String>,
    /// The lowest valid engineering value.
    pub min: Option<f64>,
    /// The highest valid engineering value.
    pub max: Option<f64>,
    /// An alarm: active while its value is not 0.
    pub alarm: bool,
    /// Whether its value outlives the emulator, where the site keeps such values.
    pub retain: bool,
}

impl Tag {
    /// How many registers (or coils) its point takes.
    pub fn registers(&self) -> u16 {
        self.data_type.registers()
    }

    /// Whether its value is true or false: a bool, or a field of one bit.
    pub fn is_bool(&self) -> bool {
        match self.bits {
            Some((first, last)) => first == last,
            None => self.data_type == DataType::Bool,
        }
    }

    /// Whether its value is a whole number: an unscaled integer, or a bit field.
    pub fn is_integer(&self) -> bool {
        self.bits.is_some()
            || (self.data_type.is_integer() && self.scale == 1.0 && self.offset == 0.0)
    }

    /// Its Modicon address, such as 40120.
    pub fn address(&self) -> u32 {
        self.area.address(self.register)
    }
}

/// An array of values: the tags of a point with a `count`, or of a bit field of one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagArray {
    /// The tag of its first element; the others follow it, the last dimension running fastest.
    pub first: TagId,
    /// How many elements lie along each dimension, the outermost first.
    pub dims: Vec<usize>,
    /// The index of the first element of each dimension.
    pub low: i64,
}

impl TagArray {
    /// How many elements it has.
    pub fn len(&self) -> usize {
        self.dims.iter().product()
    }

    /// Whether it has no element: never, as a map's count is 1 or more.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Its tags, in order.
    pub fn tags(&self) -> std::ops::Range<TagId> {
        self.first..self.first + self.len()
    }

    /// The name of its element number `at`, counted from 0 in the order of the tags: `name[2,5]`.
    pub(super) fn element(&self, name: &str, at: usize) -> String {
        let mut left = at;
        let mut indices: Vec<String> = Vec::with_capacity(self.dims.len());
        for len in self.dims.iter().rev() {
            indices.push((self.low + (left % len) as i64).to_string());
            left /= len;
        }
        indices.reverse();
        format!("{name}[{}]", indices.join(","))
    }
}

/// A tag and its value, for people.
#[derive(Debug, Clone, Serialize)]
pub struct TagValue {
    /// The tag's name.
    pub name: String,
    /// Its Modicon address.
    pub address: u32,
    /// Its type, such as `float32`, or `bits 6-7`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Its engineering value, or its text.
    pub value: Scalar,
    /// Its unit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// What a master may do with it.
    pub access: Access,
    /// Whether the value is forced.
    pub forced: bool,
    /// What it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Counters of what masters did.
#[derive(Debug, Default)]
pub struct Stats {
    /// Requests received.
    pub requests: AtomicU64,
    /// Requests answered with an exception.
    pub exceptions: AtomicU64,
    /// Requests that wrote.
    pub writes: AtomicU64,
    /// Connections open now.
    pub connections: AtomicU64,
    /// Connections refused or dropped for the limit.
    pub refused: AtomicU64,
    pub(super) time: SiteTime,
    /// When the last request came, in milliseconds of the site's time.
    last_request: Mutex<Option<f64>>,
}

impl Stats {
    /// Counts a request, now.
    pub fn request(&self) {
        self.requests.fetch_add(1, Ordering::Relaxed);
        *self.last_request.lock().unwrap_or_else(|e| e.into_inner()) = Some(self.time.ms());
    }

    /// Seconds since the last request; `None` if there never was one.
    pub fn idle(&self) -> Option<f64> {
        let last = *self.last_request.lock().unwrap_or_else(|e| e.into_inner());
        last.map(|at| (self.time.ms() - at) / 1000.0)
    }
}
