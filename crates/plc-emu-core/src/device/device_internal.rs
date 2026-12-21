//! A device: its memory, the tags its register maps name, and its vendor.
//!
//! Two sides use it. A protocol frontend reads and writes raw cells through [`Device::read`] and
//! [`Device::write`], which answer as the vendor says. A program reads and writes named
//! values in engineering units through an [`Image`], which holds the device for the length of a
//! scan, so that a master never sees half of one.
//!
//! A device holds no handle to what it is reached by: the protocol holds the device. An `Endpoint`
//! of `plc-emu-modbus` is a unit id and an `Arc<Device>`, and turns each request into a read or a
//! write here; the Modbus TCP server and the serial line both serve endpoints, which `launch.rs` of
//! `plc-emu` makes. So one device may be on both at once, or on neither.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use serde::Serialize;

use crate::{
    codec::{self, ByteOrder, DataType, Scalar},
    events::EventLog,
    map::{Access, Area, RegisterMap},
    memory::Memory,
    time::SiteTime,
    vendor::{PartialValue, RangeWrite, ReadOnlyWrite, UnmappedRead, UnmappedWrite, Vendor},
};

/// A tag's place in [`Device::tags`].
pub type TagId = usize;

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
    fn element(&self, name: &str, at: usize) -> String {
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

/// Why a device refuses a request: the Modbus exception it answers with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Exception 01.
    IllegalFunction,
    /// Exception 02.
    IllegalAddress,
    /// Exception 03.
    IllegalValue,
}

/// How a device's communication is disturbed, for tests.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Comm {
    /// As the vendor says.
    Normal,
    /// No answer: a master times out.
    Silent,
    /// Every request gets this exception code.
    Exception(u8),
    /// Every answer waits this many seconds more.
    Slow(f64),
}

impl std::fmt::Display for Comm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Comm::Normal => f.write_str("normal"),
            Comm::Silent => f.write_str("silent"),
            Comm::Exception(code) => write!(f, "exception {code:02X}"),
            Comm::Slow(seconds) => write!(f, "slow, {seconds} s more"),
        }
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
    time: SiteTime,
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

#[derive(Debug)]
struct State {
    memory: Memory,
    forces: BTreeMap<TagId, f64>,
    comm: Comm,
    /// When the disturbance ends, in milliseconds of the site's time.
    comm_until: Option<f64>,
}

impl State {
    /// Puts what is forced back in its place, after a write of raw registers.
    fn keep_forced(&mut self, tags: &[Tag]) {
        for (tag, value) in &self.forces {
            put(&tags[*tag], &mut self.memory, *value);
        }
    }
}

/// How many overlapping values a device notes one by one.
const OVERLAP_NOTES: usize = 10;

/// One emulated controller.
#[derive(Debug)]
pub struct Device {
    name: String,
    vendor: Vendor,
    tags: Vec<Tag>,
    by_name: HashMap<String, TagId>,
    by_folded_name: HashMap<String, TagId>,
    arrays: HashMap<String, TagArray>,
    /// The points of each area, as (first register, last register, tag), by first register.
    cover: [Vec<(u16, u16, TagId)>; 4],
    /// The most registers a point takes.
    span: u16,
    state: Mutex<State>,
    events: Arc<EventLog>,
    stats: Stats,
    notes: Vec<String>,
    running: AtomicBool,
}

impl Device {
    /// A device named `name` that serves `maps` as `vendor` says. `access` overrides what
    /// a master may do with the tags it names.
    pub fn new(
        name: &str,
        vendor: Vendor,
        maps: &[RegisterMap],
        access: &BTreeMap<String, Access>,
        events: Arc<EventLog>,
    ) -> Result<Device, String> {
        let shared = &vendor.addressing;
        let storage = |area: Area| match area {
            Area::InputRegister if shared.shared_registers => Area::HoldingRegister,
            Area::DiscreteInput if shared.shared_bits => Area::Coil,
            other => other,
        };
        let mut tags: Vec<Tag> = Vec::new();
        let mut by_name: HashMap<String, TagId> = HashMap::new();
        let mut arrays: HashMap<String, TagArray> = HashMap::new();
        let mut notes = Vec::new();
        for map in maps {
            notes.extend(map.notes.iter().cloned());
            let twice = |name: &str| format!("{}: the name {name} is used in two maps", map.name);
            // Puts a value among the tags: under `name`, or as the next element of `array`.
            let add = |tags: &mut Vec<Tag>,
                       by_name: &mut HashMap<String, TagId>,
                       name: &str,
                       array: Option<&TagArray>,
                       tag: Tag| {
                let name = match array {
                    Some(array) => array.element(name, tags.len() - array.first),
                    None => name.to_owned(),
                };
                if by_name.insert(name.clone(), tags.len()).is_some() {
                    return Err(twice(&name));
                }
                tags.push(Tag { name, ..tag });
                Ok(())
            };
            for point in &map.points {
                let point_access = access.get(&point.name).copied().unwrap_or(point.access);
                if point_access.writable() && !storage(point.area).writable() {
                    return Err(format!(
                        "{}: a {} cannot be written, whatever its access says",
                        point.name, point.area
                    ));
                }
                let array = (!point.dims.is_empty()).then(|| TagArray {
                    first: tags.len(),
                    dims: point.dims.iter().map(|dim| dim.count as usize).collect(),
                    low: point.first,
                });
                if by_name.contains_key(&point.name) || arrays.contains_key(&point.name) {
                    return Err(twice(&point.name));
                }
                for register in point.starts() {
                    let tag = Tag {
                        name: String::new(),
                        area: point.area,
                        register,
                        data_type: point.data_type,
                        byte_order: point
                            .byte_order
                            .or(map.byte_order)
                            .unwrap_or(vendor.byte_order),
                        scale: point.scale,
                        offset: point.offset,
                        bits: None,
                        labels: Vec::new(),
                        access: point_access,
                        unit: point.unit.clone(),
                        description: point.description.clone(),
                        min: point.min,
                        max: point.max,
                        alarm: point.alarm,
                        retain: point.retain,
                    };
                    add(&mut tags, &mut by_name, &point.name, array.as_ref(), tag)?;
                }
                if let Some(array) = array {
                    arrays.insert(point.name.clone(), array);
                }
            }
            for field in &map.bits {
                if by_name.contains_key(&field.name) || arrays.contains_key(&field.name) {
                    return Err(twice(&field.name));
                }
                // The bits of an array are an array: a field of each of its elements.
                let (sources, array) = match arrays.get(&field.source) {
                    Some(source) => (
                        source.tags(),
                        Some(TagArray {
                            first: tags.len(),
                            ..source.clone()
                        }),
                    ),
                    None => {
                        let source = by_name[&field.source];
                        (source..source + 1, None)
                    }
                };
                for source in sources {
                    let tag = Tag {
                        scale: 1.0,
                        offset: 0.0,
                        bits: Some((field.first_bit, field.last_bit)),
                        labels: field.labels.clone(),
                        unit: None,
                        description: field.description.clone(),
                        min: None,
                        max: None,
                        alarm: field.alarm,
                        // Its point's to keep, not its own.
                        retain: false,
                        ..tags[source].clone()
                    };
                    add(&mut tags, &mut by_name, &field.name, array.as_ref(), tag)?;
                }
                if let Some(array) = array {
                    arrays.insert(field.name.clone(), array);
                }
            }
        }
        if let Some(unknown) = access
            .keys()
            .find(|name| !by_name.contains_key(*name) && !arrays.contains_key(*name))
        {
            return Err(format!("access: there is no value named {unknown}"));
        }
        let mut by_folded_name = HashMap::new();
        for (id, tag) in tags.iter().enumerate() {
            let folded = tag.name.to_uppercase();
            if let Some(other) = by_folded_name.insert(folded, id) {
                notes.push(format!(
                    "{} and {} differ only by case: a program sees the second",
                    tags[other].name, tag.name
                ));
            }
        }
        let mut cover: [Vec<(u16, u16, TagId)>; 4] = Default::default();
        let mut extents = Vec::new();
        for (id, tag) in tags
            .iter()
            .enumerate()
            .filter(|(_, tag)| tag.bits.is_none())
        {
            let last = tag.register + (tag.registers() - 1);
            cover[storage(tag.area).index()].push((tag.register, last, id));
            extents.push((tag.area, tag.register, tag.registers()));
        }
        let mut overlaps = 0;
        for list in &mut cover {
            list.sort();
            for pair in list.windows(2) {
                if pair[1].0 <= pair[0].1 {
                    overlaps += 1;
                    // Two arrays laid over each other overlap at every element.
                    if overlaps <= OVERLAP_NOTES {
                        notes.push(format!(
                            "{} and {} overlap at {}",
                            tags[pair[0].2].name,
                            tags[pair[1].2].name,
                            tags[pair[1].2].address()
                        ));
                    }
                }
            }
        }
        if overlaps > OVERLAP_NOTES {
            notes.push(format!(
                "and {} more values overlap",
                overlaps - OVERLAP_NOTES
            ));
        }
        let span = extents.iter().map(|(_, _, n)| *n).max().unwrap_or(1);
        let mut memory = Memory::new(&extents, shared.shared_registers, shared.shared_bits);
        for point in maps.iter().flat_map(|map| &map.points) {
            if let Some(initial) = &point.initial {
                let these = match arrays.get(&point.name) {
                    Some(array) => array.tags(),
                    None => {
                        let tag = by_name[&point.name];
                        tag..tag + 1
                    }
                };
                for tag in these {
                    store(&tags[tag], &mut memory, initial);
                }
            }
        }
        Ok(Device {
            name: name.to_owned(),
            vendor,
            tags,
            by_name,
            by_folded_name,
            arrays,
            cover,
            span,
            state: Mutex::new(State {
                memory,
                forces: BTreeMap::new(),
                comm: Comm::Normal,
                comm_until: None,
            }),
            events,
            stats: Stats::default(),
            notes,
            running: AtomicBool::new(true),
        })
    }

    /// The same device in the time of its site. Without it a device lives in the host's time;
    /// in a simulated one, how long it was idle and how long its communication is disturbed
    /// are counted in the time a test moves.
    pub fn with_time(mut self, time: SiteTime) -> Device {
        self.stats.time = time;
        self
    }

    /// The time it lives in.
    pub fn time(&self) -> &SiteTime {
        &self.stats.time
    }

    /// Whether its programs run: a controller in STOP still answers, with the values it
    /// stopped at.
    pub fn running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    /// Says whether its programs run.
    pub fn set_running(&self, running: bool) {
        self.running.store(running, Ordering::Relaxed);
    }

    /// Its name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// How it behaves on the wire.
    pub fn vendor(&self) -> &Vendor {
        &self.vendor
    }

    /// Its tags.
    pub fn tags(&self) -> &[Tag] {
        &self.tags
    }

    /// The tag named `name`, exactly.
    pub fn tag(&self, name: &str) -> Option<TagId> {
        self.by_name.get(name).copied()
    }

    /// The tag whose name is `folded` when written in upper case: how a program, which does not
    /// tell `flow` from `FLOW`, finds it.
    pub fn tag_folded(&self, folded: &str) -> Option<TagId> {
        self.by_folded_name.get(folded).copied()
    }

    /// The array named `name`, exactly: a point with a `count`, whose elements are tags named
    /// `name[1]`, `name[2]`, ...
    pub fn array(&self, name: &str) -> Option<&TagArray> {
        self.arrays.get(name)
    }

    /// Its arrays, by name.
    pub fn arrays(&self) -> impl Iterator<Item = (&str, &TagArray)> {
        self.arrays
            .iter()
            .map(|(name, array)| (name.as_str(), array))
    }

    /// The tags named `name`: the one, or every element of the array.
    pub fn tags_named(&self, name: &str) -> Option<std::ops::Range<TagId>> {
        match self.arrays.get(name) {
            Some(array) => Some(array.tags()),
            None => self.tag(name).map(|tag| tag..tag + 1),
        }
    }

    /// What is odd about its maps: unknown keys, overlapping values.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// What masters did.
    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    /// The event log it writes to.
    pub fn events(&self) -> &Arc<EventLog> {
        &self.events
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn storage(&self, area: Area) -> Area {
        let shared = &self.vendor.addressing;
        match area {
            Area::InputRegister if shared.shared_registers => Area::HoldingRegister,
            Area::DiscreteInput if shared.shared_bits => Area::Coil,
            other => other,
        }
    }

    /// The point that holds `address` of `area`.
    fn covering(&self, area: Area, address: u16) -> Option<TagId> {
        let list = &self.cover[self.storage(area).index()];
        let after = list.partition_point(|(first, _, _)| *first <= address);
        list[..after]
            .iter()
            .rev()
            .take_while(|(first, _, _)| address - *first < self.span)
            .find(|(_, last, _)| *last >= address)
            .map(|(_, _, tag)| *tag)
    }

    /// Whether a request for `address..end` cuts a multi-register value in two.
    fn cuts(&self, area: Area, address: u16, end: u32) -> bool {
        self.cover[self.storage(area).index()]
            .iter()
            .any(|(first, last, _)| {
                let (first, last, start) =
                    (u32::from(*first), u32::from(*last), u32::from(address));
                let overlaps = first < end && last >= start;
                overlaps && (first < start || last >= end)
            })
    }

    fn exists(&self, memory: &Memory, area: Area, address: u16) -> bool {
        let addressing = &self.vendor.addressing;
        let size = if area.is_bits() {
            addressing.bits
        } else {
            addressing.words
        };
        memory.mapped(area, address) || u32::from(address) < size
    }

    /// What a master reads: `count` cells of `area` from `address`, as the vendor allows.
    pub fn read(&self, area: Area, address: u16, count: u16) -> Result<Vec<u16>, Refusal> {
        let end = u32::from(address) + u32::from(count);
        if count == 0 || end > 0x1_0000 {
            return Err(Refusal::IllegalAddress);
        }
        let addressing = &self.vendor.addressing;
        let state = self.lock();
        if addressing.unmapped_read == UnmappedRead::IllegalAddress
            && (address..=(end - 1) as u16).any(|at| !self.exists(&state.memory, area, at))
        {
            return Err(Refusal::IllegalAddress);
        }
        if addressing.partial_value == PartialValue::IllegalAddress && self.cuts(area, address, end)
        {
            return Err(Refusal::IllegalAddress);
        }
        let mut cells = state.memory.read(area, address, count);
        // A command register that does not read back.
        for (offset, cell) in cells.iter_mut().enumerate() {
            let at = address + offset as u16;
            if self
                .covering(area, at)
                .is_some_and(|tag| !self.tags[tag].access.readable())
            {
                *cell = 0;
            }
        }
        Ok(cells)
    }

    /// What a master writes: `values` to `area` from `address`, as the vendor allows.
    pub fn write(&self, area: Area, address: u16, values: &[u16]) -> Result<(), Refusal> {
        self.modify(area, address, values.len(), |_| values.to_vec())
    }

    /// Function 22: sets holding register `address` to `(it AND and) OR (or AND NOT and)`, in
    /// one step that no scan comes between.
    pub fn mask_write(&self, address: u16, and: u16, or: u16) -> Result<(), Refusal> {
        self.modify(Area::HoldingRegister, address, 1, |old| {
            vec![(old[0] & and) | (or & !and)]
        })
    }

    /// Writes `count` cells of `area` from `address`: the values `make` gives for the ones
    /// that are there.
    fn modify(
        &self,
        area: Area,
        address: u16,
        count: usize,
        make: impl FnOnce(&[u16]) -> Vec<u16>,
    ) -> Result<(), Refusal> {
        let end = u32::from(address) + count as u32;
        if !area.writable() {
            return Err(Refusal::IllegalFunction);
        }
        if count == 0 || end > 0x1_0000 {
            return Err(Refusal::IllegalAddress);
        }
        let addressing = &self.vendor.addressing;
        let mut state = self.lock();
        let mut kept = vec![true; count];
        for (offset, keep) in kept.iter_mut().enumerate() {
            let at = address + offset as u16;
            match self.covering(area, at) {
                Some(tag) if self.tags[tag].access.writable() => {}
                Some(_) => match addressing.read_only_write {
                    ReadOnlyWrite::Accept => {}
                    ReadOnlyWrite::Ignore => *keep = false,
                    ReadOnlyWrite::IllegalAddress => return Err(Refusal::IllegalAddress),
                },
                None if self.exists(&state.memory, area, at) => {}
                None => match addressing.unmapped_write {
                    UnmappedWrite::Accept => {}
                    UnmappedWrite::Ignore => *keep = false,
                    UnmappedWrite::IllegalAddress => return Err(Refusal::IllegalAddress),
                },
            }
        }
        if addressing.partial_value == PartialValue::IllegalAddress && self.cuts(area, address, end)
        {
            return Err(Refusal::IllegalAddress);
        }
        let old = state.memory.read(area, address, count as u16);
        let values = make(&old);
        for (offset, value) in values
            .iter()
            .enumerate()
            .filter(|(offset, _)| kept[*offset])
        {
            state.memory.set(area, address + offset as u16, *value);
        }
        if addressing.range_write != RangeWrite::Accept {
            let touched: Vec<TagId> = self.cover[self.storage(area).index()]
                .iter()
                .filter(|(first, last, _)| u32::from(*first) < end && *last >= address)
                .map(|(_, _, tag)| *tag)
                .collect();
            for tag in touched {
                let tag = &self.tags[tag];
                let (min, max) = (tag.min.unwrap_or(f64::MIN), tag.max.unwrap_or(f64::MAX));
                if tag.min.is_none() && tag.max.is_none() {
                    continue;
                }
                let value = take(tag, &state.memory);
                if value >= min && value <= max {
                    continue;
                }
                if addressing.range_write == RangeWrite::Clamp && !value.is_nan() {
                    put(tag, &mut state.memory, value.clamp(min, max));
                } else {
                    state.memory.write(area, address, &old);
                    return Err(Refusal::IllegalValue);
                }
            }
        }
        state.keep_forced(&self.tags);
        self.stats.writes.fetch_add(1, Ordering::Relaxed);
        let text = self.describe_write(area, address, &values, &kept);
        drop(state);
        self.events.push(&self.name, "write", text);
        Ok(())
    }

    /// What a write was, for the event log: the values it set, by name where it set them whole.
    fn describe_write(&self, area: Area, address: u16, values: &[u16], kept: &[bool]) -> String {
        let mut parts = Vec::new();
        let mut offset = 0;
        while offset < values.len() {
            let at = address + offset as u16;
            let whole = self.covering(area, at).filter(|tag| {
                let tag = &self.tags[*tag];
                tag.register == at && offset + usize::from(tag.registers()) <= values.len()
            });
            let dropped = if kept[offset] { "" } else { " (dropped)" };
            match whole {
                Some(id) => {
                    let tag = &self.tags[id];
                    let words = &values[offset..offset + usize::from(tag.registers())];
                    let value = match tag.data_type {
                        DataType::String(_) => {
                            Scalar::Text(codec::decode_text(tag.byte_order, words))
                        }
                        data => Scalar::Number(
                            codec::decode(data, tag.byte_order, words) * tag.scale + tag.offset,
                        ),
                    };
                    let unit = tag
                        .unit
                        .as_deref()
                        .map(|u| format!(" {u}"))
                        .unwrap_or_default();
                    parts.push(format!("{} = {value}{unit}{dropped}", tag.name));
                    offset += usize::from(tag.registers());
                }
                None => {
                    parts.push(format!(
                        "{} = {:#06x}{dropped}",
                        area.address(at),
                        values[offset]
                    ));
                    offset += 1;
                }
            }
        }
        if parts.len() > 8 {
            let more = parts.len() - 8;
            parts.truncate(8);
            parts.push(format!("and {more} more"));
        }
        parts.join(", ")
    }

    /// Holds the device for a program's scan.
    pub fn image(&self) -> Image<'_> {
        Image {
            device: self,
            state: self.lock(),
        }
    }

    /// Forces `tag` to `value`: programs no longer change it, and a master's write does not
    /// last. `None` releases it.
    pub fn force(&self, tag: TagId, value: Option<f64>) {
        let mut state = self.lock();
        match value {
            Some(value) => {
                put(&self.tags[tag], &mut state.memory, value);
                state.forces.insert(tag, value);
            }
            None => {
                state.forces.remove(&tag);
            }
        }
    }

    /// Every tag with its value.
    pub fn snapshot(&self) -> Vec<TagValue> {
        let image = self.image();
        self.tags
            .iter()
            .enumerate()
            .map(|(id, tag)| TagValue {
                name: tag.name.clone(),
                address: tag.address(),
                kind: match tag.bits {
                    Some((first, last)) if first == last => format!("bit {first}"),
                    Some((first, last)) => format!("bits {first}-{last}"),
                    None => tag.data_type.name().to_owned(),
                },
                value: image.scalar(id),
                unit: tag.unit.clone(),
                access: tag.access,
                forced: image.state.forces.contains_key(&id),
                description: tag.description.clone(),
            })
            .collect()
    }

    /// Disturbs the device's communication, for `seconds` or until set again.
    pub fn set_comm(&self, comm: Comm, seconds: Option<f64>) {
        let mut state = self.lock();
        state.comm = comm;
        state.comm_until = seconds
            .filter(|s| s.is_finite() && *s > 0.0)
            .map(|s| self.stats.time.ms() + s * 1000.0);
    }

    /// How the device's communication is disturbed now.
    pub fn comm(&self) -> Comm {
        let mut state = self.lock();
        if state
            .comm_until
            .is_some_and(|until| self.stats.time.ms() >= until)
        {
            state.comm = Comm::Normal;
            state.comm_until = None;
        }
        state.comm
    }
}

/// The unsigned type of the same width, to move bits without minding the sign.
fn unsigned(data_type: DataType) -> DataType {
    match data_type {
        DataType::Int8 => DataType::Uint8,
        DataType::Int16 => DataType::Uint16,
        DataType::Int32 => DataType::Uint32,
        DataType::Int64 => DataType::Uint64,
        other => other,
    }
}

fn mask(first: u8, last: u8) -> u64 {
    let width = u32::from(last - first) + 1;
    if width >= 64 {
        u64::MAX
    } else {
        (1 << width) - 1
    }
}

/// The engineering value of `tag` in `memory`.
fn take(tag: &Tag, memory: &Memory) -> f64 {
    let words = memory.read(tag.area, tag.register, tag.registers());
    match tag.bits {
        Some((first, last)) => {
            let raw = codec::decode(unsigned(tag.data_type), tag.byte_order, &words) as u64;
            ((raw >> first) & mask(first, last)) as f64
        }
        None => codec::decode(tag.data_type, tag.byte_order, &words) * tag.scale + tag.offset,
    }
}

/// Sets `tag` in `memory` to the engineering value `value`; a string, which holds no number,
/// stays as it is.
fn put(tag: &Tag, memory: &mut Memory, value: f64) {
    if let DataType::String(_) = tag.data_type {
        return;
    }
    let words = match tag.bits {
        Some((first, last)) => {
            let kind = unsigned(tag.data_type);
            let old = memory.read(tag.area, tag.register, tag.registers());
            let raw = codec::decode(kind, tag.byte_order, &old) as u64;
            let field = (value.round().max(0.0) as u64) & mask(first, last);
            let raw = (raw & !(mask(first, last) << first)) | (field << first);
            codec::encode(kind, tag.byte_order, raw as f64)
        }
        None => codec::encode(
            tag.data_type,
            tag.byte_order,
            (value - tag.offset) / tag.scale,
        ),
    };
    memory.write(tag.area, tag.register, &words);
}

/// Sets `tag` in `memory` to `value`: a string to its text, any other to its number.
fn store(tag: &Tag, memory: &mut Memory, value: &Scalar) {
    match value {
        Scalar::Number(x) => put(tag, memory, *x),
        Scalar::Text(text) => {
            let words = codec::encode_text(tag.byte_order, text, tag.registers());
            memory.write(tag.area, tag.register, &words);
        }
    }
}

/// A device held for a program's scan: its values by tag, in engineering units.
#[derive(Debug)]
pub struct Image<'a> {
    device: &'a Device,
    state: MutexGuard<'a, State>,
}

impl Image<'_> {
    /// The device.
    pub fn device(&self) -> &Device {
        self.device
    }

    /// The engineering value of `tag`.
    pub fn get(&self, tag: TagId) -> f64 {
        take(&self.device.tags[tag], &self.state.memory)
    }

    /// Sets `tag` to the engineering value `value`, unless it is forced.
    pub fn set(&mut self, tag: TagId, value: f64) {
        if !self.state.forces.contains_key(&tag) {
            put(&self.device.tags[tag], &mut self.state.memory, value);
        }
    }

    /// The text of `tag` if it is a string, else its engineering value.
    pub fn scalar(&self, tag: TagId) -> Scalar {
        let tag = &self.device.tags[tag];
        match tag.data_type {
            DataType::String(registers) => {
                let words = self.state.memory.read(tag.area, tag.register, registers);
                Scalar::Text(codec::decode_text(tag.byte_order, &words))
            }
            _ => Scalar::Number(take(tag, &self.state.memory)),
        }
    }

    /// Sets `tag` to `value`, unless it is forced: a string to text, any other to a number.
    pub fn set_scalar(&mut self, tag: TagId, value: &Scalar) -> Result<(), String> {
        let data = &self.device.tags[tag];
        match (data.data_type, value) {
            (DataType::String(_), Scalar::Number(x)) => {
                return Err(format!("{} is a string, and {x} is not text", data.name));
            }
            (DataType::String(_), Scalar::Text(_)) => {}
            (_, Scalar::Text(text)) => {
                return Err(format!("{} is a number, and {text:?} is text", data.name));
            }
            _ => {}
        }
        if !self.state.forces.contains_key(&tag) {
            store(data, &mut self.state.memory, value);
        }
        Ok(())
    }

    /// How many times a raw cell has changed: as long as it is the same, so are all values.
    pub fn changes(&self) -> u64 {
        self.state.memory.changes()
    }

    /// The raw cell at `register` of `area`.
    pub fn word(&self, area: Area, register: u16) -> u16 {
        self.state.memory.get(area, register)
    }

    /// `count` raw cells of `area` from `register`.
    pub fn words(&self, area: Area, register: u16, count: u16) -> Vec<u16> {
        self.state.memory.read(area, register, count)
    }

    /// Sets raw cells of `area` from `register`; what is forced stays.
    pub fn set_words(&mut self, area: Area, register: u16, words: &[u16]) {
        self.state.memory.write(area, register, words);
        self.state.keep_forced(&self.device.tags);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vendor::{Addressing, UnmappedRead};

    const MAP: &str = r#"
        [map]
        name = "Test"

        [points]
        flow = { address = 40120, type = "float32", unit = "m3/h" }
        fill = { address = 40130, type = "uint16", scale = 0.1, unit = "%" }
        alarms = { address = 40131, type = "uint16" }
        flowSet = { address = 40140, type = "float32", unit = "m3/h", access = "read-write" }
        reset = { address = 40150, type = "uint16", access = "write" }
        level = { address = 30010, type = "int16" }
        run = { address = 17, type = "bool", access = "read-write" }

        [bits]
        fanFault = { source = "alarms", bits = 0 }
        fillBand = { source = "alarms", bits = "6-7" }
    "#;

    fn device(vendor: Vendor) -> Device {
        let map = RegisterMap::parse(MAP, "test", "test").unwrap();
        Device::new(
            "dev",
            vendor,
            &[map],
            &BTreeMap::new(),
            Arc::new(EventLog::new(16)),
        )
        .unwrap()
    }

    #[test]
    fn a_program_sees_engineering_values() {
        let device = device(Vendor::default());
        let (p, fill, alarms) = (
            device.tag("flow").unwrap(),
            device.tag("fill").unwrap(),
            device.tag("alarms").unwrap(),
        );
        let (fan, band) = (
            device.tag("fanFault").unwrap(),
            device.tag("fillBand").unwrap(),
        );
        let mut image = device.image();
        image.set(p, -2500.5);
        image.set(fill, 55.5);
        image.set(band, 2.0);
        image.set(fan, 1.0);
        assert_eq!(image.get(p), -2500.5);
        assert_eq!(image.get(fill), 55.5);
        assert_eq!(image.get(alarms), f64::from(0b1000_0001_u16));
        assert_eq!(image.get(band), 2.0);
        drop(image);
        // On the wire: float32 big-endian at 120, the scaled integer at 130.
        assert_eq!(
            device.read(Area::HoldingRegister, 120, 2),
            Ok(vec![0xC51C, 0x4800])
        );
        assert_eq!(
            device.read(Area::HoldingRegister, 130, 2),
            Ok(vec![555, 0x81])
        );
        assert_eq!(device.tag_folded("FLOW"), Some(p));
        assert!(device.tags()[fan].is_bool() && !device.tags()[band].is_bool());
    }

    #[test]
    fn the_generic_personality_is_strict() {
        let device = device(Vendor::default());
        let holding = Area::HoldingRegister;
        // A gap, a read-only value, a write-only value.
        assert_eq!(device.read(holding, 122, 1), Err(Refusal::IllegalAddress));
        assert_eq!(device.read(holding, 120, 3), Err(Refusal::IllegalAddress));
        assert_eq!(
            device.write(holding, 120, &[1, 2]),
            Err(Refusal::IllegalAddress)
        );
        assert_eq!(device.write(holding, 140, &[0x447A, 0]), Ok(()));
        assert_eq!(device.read(holding, 140, 2), Ok(vec![0x447A, 0]));
        assert_eq!(device.write(holding, 150, &[1]), Ok(()));
        assert_eq!(
            device.read(holding, 150, 1),
            Ok(vec![0]),
            "a command does not read back"
        );
        assert_eq!(
            device.write(Area::InputRegister, 10, &[1]),
            Err(Refusal::IllegalFunction)
        );
        assert_eq!(device.write(Area::Coil, 17, &[1]), Ok(()));
        assert_eq!(device.read(Area::Coil, 17, 1), Ok(vec![1]));
        assert_eq!(device.read(holding, 65535, 2), Err(Refusal::IllegalAddress));
        let event = &device.events().since(0, 10)[0];
        assert_eq!(
            (event.kind.as_str(), event.text.as_str()),
            ("write", "flowSet = 1000 m3/h")
        );
    }

    #[test]
    fn a_controller_personality_is_plain_memory() {
        let device = device(Vendor {
            addressing: Addressing {
                words: 1000,
                unmapped_read: UnmappedRead::IllegalAddress,
                unmapped_write: UnmappedWrite::IllegalAddress,
                read_only_write: ReadOnlyWrite::Accept,
                shared_registers: true,
                ..Addressing::default()
            },
            ..Vendor::default()
        });
        let holding = Area::HoldingRegister;
        // Inside the memory a gap reads zero and takes a write; past it, nothing exists.
        assert_eq!(device.read(holding, 500, 2), Ok(vec![0, 0]));
        assert_eq!(device.write(holding, 500, &[7]), Ok(()));
        assert_eq!(device.read(holding, 500, 1), Ok(vec![7]));
        assert_eq!(device.read(holding, 1000, 1), Err(Refusal::IllegalAddress));
        // A status register takes a write until the program sets it again.
        assert_eq!(device.write(holding, 130, &[999]), Ok(()));
        assert_eq!(device.read(holding, 130, 1), Ok(vec![999]));
        let fill = device.tag("fill").unwrap();
        device.image().set(fill, 50.0);
        assert_eq!(device.read(holding, 130, 1), Ok(vec![500]));
        // Functions 3 and 4 read the same words.
        let level = device.tag("level").unwrap();
        device.image().set(level, -3.0);
        assert_eq!(device.read(holding, 10, 1), Ok(vec![0xFFFD]));
        assert_eq!(device.read(Area::InputRegister, 130, 1), Ok(vec![500]));
    }

    #[test]
    fn a_mask_write_changes_the_bits_it_names() {
        let device = device(Vendor::default());
        let holding = Area::HoldingRegister;
        device.write(holding, 140, &[0x0012, 0]).unwrap();
        // The example of the Modbus specification: 0x12 AND 0xF2 OR (0x25 AND NOT 0xF2).
        assert_eq!(device.mask_write(140, 0x00F2, 0x0025), Ok(()));
        assert_eq!(device.read(holding, 140, 1), Ok(vec![0x0017]));
        assert_eq!(
            device.mask_write(120, 0, 1),
            Err(Refusal::IllegalAddress),
            "read-only"
        );
        assert!(device.running());
        device.set_running(false);
        assert!(!device.running());
    }

    #[test]
    fn a_value_of_eight_bits_takes_a_register() {
        const BYTES: &str = r#"
            [points]
            count = { address = 40001, type = "uint8", access = "read-write", initial = 200 }
            trim = { address = 40002, type = "int8", access = "read-write", initial = -2 }
            gain = { address = 40003, type = "uint8", scale = 0.1, access = "read-write", max = 2 }
            flags = { address = 40004, type = "uint8", count = 2 }

            [bits]
            ready = { source = "flags", bits = 7 }
        "#;
        let map = RegisterMap::parse(BYTES, "test", "test").unwrap();
        let vendor = Vendor {
            addressing: Addressing {
                range_write: RangeWrite::IllegalValue,
                ..Addressing::default()
            },
            ..Vendor::default()
        };
        let events = Arc::new(EventLog::new(4));
        let device = Device::new("dev", vendor, &[map], &BTreeMap::new(), events).unwrap();
        let holding = Area::HoldingRegister;
        assert_eq!(device.read(holding, 1, 2), Ok(vec![0x00C8, 0xFFFE]));
        let (count, trim, gain) = (
            device.tag("count").unwrap(),
            device.tag("trim").unwrap(),
            device.tag("gain").unwrap(),
        );
        let ready = device.tag("ready[2]").unwrap();
        // A master that fills the high byte with the sign, and one that leaves it 0.
        device.write(holding, 2, &[0xFF85]).unwrap();
        assert_eq!(device.image().get(trim), -123.0);
        device.write(holding, 2, &[0x0085]).unwrap();
        assert_eq!(device.image().get(trim), -123.0);
        // min and max are of the value, as for any type; what does not fit the byte saturates.
        device.write(holding, 3, &[15]).unwrap();
        assert_eq!(device.image().get(gain), 1.5);
        assert_eq!(device.write(holding, 3, &[21]), Err(Refusal::IllegalValue));
        let mut image = device.image();
        image.set(count, 300.0);
        image.set(trim, -5.0);
        image.set(ready, 1.0);
        assert_eq!((image.get(count), image.get(ready)), (255.0, 1.0));
        drop(image);
        assert_eq!(
            device.read(holding, 1, 5),
            Ok(vec![0x00FF, 0xFFFB, 15, 0, 0x0080])
        );
        let bad = RegisterMap::parse(
            "[points]\nflags = { address = 40001, type = \"uint8\" }\n[bits]\nhigh = { source = \"flags\", bits = 8 }",
            "test",
            "test",
        );
        assert!(bad.unwrap_err().to_string().contains("within 8"));
    }

    #[test]
    fn a_value_out_of_its_range_is_refused_clamped_or_taken() {
        const RANGED: &str = r#"
            [points]
            speedLimit = { address = 40100, type = "float32", access = "read-write", min = 0, max = 5000 }
            mode = { address = 40102, type = "uint16", access = "read-write", min = 1, max = 3 }
        "#;
        let map = RegisterMap::parse(RANGED, "test", "test").unwrap();
        let make = |range_write| {
            let vendor = Vendor {
                addressing: Addressing {
                    range_write,
                    ..Addressing::default()
                },
                ..Vendor::default()
            };
            let events = Arc::new(EventLog::new(4));
            Device::new(
                "dev",
                vendor,
                std::slice::from_ref(&map),
                &BTreeMap::new(),
                events,
            )
            .unwrap()
        };
        let holding = Area::HoldingRegister;
        let minus_one = codec::encode(DataType::Float32, ByteOrder::ABCD, -1.0);
        let strict = make(RangeWrite::IllegalValue);
        strict.write(holding, 102, &[2]).unwrap();
        assert_eq!(
            strict.write(holding, 100, &minus_one),
            Err(Refusal::IllegalValue)
        );
        assert_eq!(
            strict.write(holding, 100, &[minus_one[0], minus_one[1], 9]),
            Err(Refusal::IllegalValue)
        );
        assert_eq!(
            strict.read(holding, 100, 3),
            Ok(vec![0, 0, 2]),
            "nothing was stored"
        );
        let clamping = make(RangeWrite::Clamp);
        clamping.write(holding, 102, &[9]).unwrap();
        assert_eq!(clamping.read(holding, 102, 1), Ok(vec![3]));
        let plain = make(RangeWrite::Accept);
        plain.write(holding, 102, &[9]).unwrap();
        assert_eq!(plain.read(holding, 102, 1), Ok(vec![9]));
    }

    #[test]
    fn half_a_value_can_be_refused() {
        let device = device(Vendor {
            addressing: Addressing {
                partial_value: PartialValue::IllegalAddress,
                ..Addressing::default()
            },
            ..Vendor::default()
        });
        assert_eq!(
            device.read(Area::HoldingRegister, 121, 1),
            Err(Refusal::IllegalAddress)
        );
        assert_eq!(
            device.read(Area::HoldingRegister, 120, 1),
            Err(Refusal::IllegalAddress)
        );
        assert!(device.read(Area::HoldingRegister, 120, 2).is_ok());
        assert_eq!(
            device.write(Area::HoldingRegister, 141, &[1]),
            Err(Refusal::IllegalAddress)
        );
    }

    #[test]
    fn a_forced_value_stays() {
        let device = device(Vendor::default());
        let set = device.tag("flowSet").unwrap();
        device.force(set, Some(42.0));
        device.image().set(set, 7.0);
        assert_eq!(device.image().get(set), 42.0);
        device
            .write(Area::HoldingRegister, 140, &[0x447A, 0])
            .unwrap();
        assert_eq!(device.image().get(set), 42.0);
        (device.image()).set_words(Area::HoldingRegister, 140, &[0x447A, 0]);
        assert_eq!(device.image().get(set), 42.0);
        assert!(
            device
                .snapshot()
                .iter()
                .find(|t| t.name == "flowSet")
                .unwrap()
                .forced
        );
        device.force(set, None);
        device.image().set(set, 7.0);
        assert_eq!(device.image().get(set), 7.0);
    }

    #[test]
    fn access_can_be_overridden_and_comm_disturbed() {
        let map = RegisterMap::parse(MAP, "test", "test").unwrap();
        let access = BTreeMap::from([("flow".to_owned(), Access::ReadWrite)]);
        let events = Arc::new(EventLog::new(4));
        let device = Device::new(
            "dev",
            Vendor::default(),
            std::slice::from_ref(&map),
            &access,
            events.clone(),
        )
        .unwrap();
        assert_eq!(device.write(Area::HoldingRegister, 120, &[0, 0]), Ok(()));
        let bad = BTreeMap::from([("nope".to_owned(), Access::ReadWrite)]);
        assert!(
            Device::new(
                "dev",
                Vendor::default(),
                std::slice::from_ref(&map),
                &bad,
                events.clone()
            )
            .is_err()
        );
        let input = BTreeMap::from([("level".to_owned(), Access::ReadWrite)]);
        assert!(Device::new("dev", Vendor::default(), &[map], &input, events).is_err());
        assert_eq!(device.comm(), Comm::Normal);
        device.set_comm(Comm::Exception(4), None);
        assert_eq!(device.comm(), Comm::Exception(4));
        device.set_comm(Comm::Silent, Some(0.001));
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert_eq!(device.comm(), Comm::Normal);
    }

    #[test]
    fn a_device_in_simulated_time_waits_for_the_time_to_be_moved() {
        let time = SiteTime::simulated();
        let device = device(Vendor::default()).with_time(time.clone());
        assert_eq!(device.stats().idle(), None);
        device.stats().request();
        device.set_comm(Comm::Silent, Some(10.0));
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert_eq!(device.stats().idle(), Some(0.0));
        assert_eq!(device.comm(), Comm::Silent);
        time.move_to(9_999.0);
        assert_eq!(device.stats().idle(), Some(9.999));
        assert_eq!(device.comm(), Comm::Silent);
        time.move_to(10_000.0);
        assert_eq!(device.comm(), Comm::Normal);
    }

    #[test]
    fn an_array_is_a_value_an_element() {
        let map = RegisterMap::parse(
            r#"
            [points]
            cells = { address = 40101, type = "uint16", scale = 0.001, count = 3, initial = 3.2, access = "read-write", max = 4.5 }
            temps = { address = 40201, type = "int16", count = [2, 2], first = 0 }
            status = { address = 40301, type = "uint16", count = 2 }
            other = { address = 40302, type = "uint16", count = 20 }

            [bits]
            fault = { source = "status", bits = 3, alarm = true }
            "#,
            "test",
            "test",
        )
        .unwrap();
        let vendor = Vendor {
            addressing: Addressing {
                range_write: RangeWrite::IllegalValue,
                ..Addressing::default()
            },
            ..Vendor::default()
        };
        let events = Arc::new(EventLog::new(4));
        let device = Device::new("dev", vendor, &[map], &BTreeMap::new(), events).unwrap();
        let names: Vec<&str> = device.tags().iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names[..3], ["cells[1]", "cells[2]", "cells[3]"]);
        assert_eq!(
            names[3..7],
            ["temps[0,0]", "temps[0,1]", "temps[1,0]", "temps[1,1]"]
        );
        assert_eq!(names[29..], ["fault[1]", "fault[2]"]);
        let cells = device.array("cells").unwrap();
        assert_eq!((cells.tags(), cells.low, cells.len()), (0..3, 1, 3));
        assert_eq!(device.array("temps").unwrap().dims, [2, 2]);
        assert_eq!(device.tags_named("fault"), Some(29..31));
        assert_eq!(device.tags_named("cells[2]"), Some(1..2));
        assert_eq!(device.tag("cells"), None);
        // Every element starts at the initial value, and keeps the point's range and access.
        let holding = Area::HoldingRegister;
        assert_eq!(device.read(holding, 101, 3), Ok(vec![3200, 3200, 3200]));
        assert_eq!(device.write(holding, 103, &[4100]), Ok(()));
        assert_eq!(
            device.write(holding, 102, &[4600]),
            Err(Refusal::IllegalValue)
        );
        assert_eq!(device.events().since(0, 10)[0].text, "cells[3] = 4.1");
        let fault = device.tag("fault[2]").unwrap();
        device.image().set(fault, 1.0);
        assert_eq!(device.read(holding, 301, 2), Ok(vec![0, 8]));
        // status[2] and other[1] share a register; the 19 after it lie alone.
        assert_eq!(device.notes().len(), 1, "{:?}", device.notes());
        assert!(device.notes()[0].contains("status[2] and other[1] overlap at 40302"));
    }

    #[test]
    fn arrays_that_overlap_are_not_noted_element_by_element() {
        let map = RegisterMap::parse(
            r#"
            [points]
            a = { address = 40001, type = "uint16", count = 50 }
            b = { address = 40001, type = "uint16", count = 50 }
            "#,
            "test",
            "test",
        )
        .unwrap();
        let events = Arc::new(EventLog::new(4));
        let device =
            Device::new("dev", Vendor::default(), &[map], &BTreeMap::new(), events).unwrap();
        assert_eq!(device.notes().len(), OVERLAP_NOTES + 1);
        assert_eq!(device.notes()[OVERLAP_NOTES], "and 40 more values overlap");
    }

    #[test]
    fn names_are_used_once() {
        let build = |text: &str| {
            let map = RegisterMap::parse(text, "test", "test").unwrap();
            let events = Arc::new(EventLog::new(4));
            Device::new("dev", Vendor::default(), &[map], &BTreeMap::new(), events).map(|_| ())
        };
        let element = build(
            "[points]\na = { address = 40001, type = \"uint16\", count = 2 }\n\"a[2]\" = { address = 40010, type = \"uint16\" }",
        );
        assert!(element.unwrap_err().contains("a[2] is used in two maps"));
        let field = build(
            "[points]\na = { address = 40001, type = \"uint16\", count = 2 }\n\"b[1]\" = { address = 40010, type = \"uint16\" }\n[bits]\nb = { source = \"a\", bits = 0 }",
        );
        assert!(field.unwrap_err().contains("b[1] is used in two maps"));
    }

    #[test]
    fn strings_and_initial_values() {
        let map = RegisterMap::parse(
            r#"
            [points]
            serial = { address = 40200, type = "string", length = 12, initial = "PS-0001" }
            label = { address = 40210, type = "string", length = 8, access = "read-write" }
            version = { address = 40220, type = "uint16", initial = 3 }
            "#,
            "test",
            "test",
        )
        .unwrap();
        let events = Arc::new(EventLog::new(4));
        let device =
            Device::new("dev", Vendor::default(), &[map], &BTreeMap::new(), events).unwrap();
        let holding = Area::HoldingRegister;
        let (serial, label) = (device.tag("serial").unwrap(), device.tag("label").unwrap());
        assert_eq!(
            device.read(holding, 200, 6),
            Ok(vec![0x5053, 0x2D30, 0x3030, 0x3100, 0, 0])
        );
        assert_eq!(
            device.image().scalar(serial),
            Scalar::Text("PS-0001".into())
        );
        let version = device.tag("version").unwrap();
        assert_eq!(device.image().scalar(version), Scalar::Number(3.0));
        // The sixth register of a read-only string is as read-only as its first.
        assert_eq!(
            device.write(holding, 205, &[0x4141]),
            Err(Refusal::IllegalAddress)
        );
        assert_eq!(device.write(holding, 210, &[0x4142, 0x4300, 0, 0]), Ok(()));
        assert_eq!(device.image().scalar(label), Scalar::Text("ABC".into()));
        assert_eq!(device.events().since(0, 10)[0].text, "label = \"ABC\"");
        let mut image = device.image();
        image
            .set_scalar(label, &Scalar::Text("longer than 8".into()))
            .unwrap();
        assert_eq!(image.scalar(label), Scalar::Text("longer t".into()));
        image.set(label, 5.0);
        assert_eq!(
            image.scalar(label),
            Scalar::Text("longer t".into()),
            "a number leaves it"
        );
        assert!(image.set_scalar(label, &Scalar::Number(1.0)).is_err());
        assert!(
            image
                .set_scalar(version, &Scalar::Text("4".into()))
                .is_err()
        );
    }
}
