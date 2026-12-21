//! The runtime: the scan cycle of every device and of the world, on one thread.
//!
//! Each device runs its programs once a scan, holding its memory for the length of the scan,
//! so that a master never reads half of one. The world runs on its own cycle. A program reaches
//! outside itself by name:
//!
//! - the values of its device's register maps, by their names: `flow`, `level` (in any case, with
//!   anything but letters and digits written `_`), in engineering units; an array of the map
//!   (a point with a `count`) is an array, `arr[3]`, with the map's indices;
//! - its device's memory, by direct address: `%MW100`, `x AT %MD10 : REAL`, where the
//!   vendor says; an array there, `log AT %MW200 : ARRAY[0..9] OF INT`, takes one value of
//!   the address's size after another, and an array of `BOOL` at `%MX200.0` one bit after
//!   another;
//! - the world's global variables, by their names;
//! - another device's values, as `DEVICE.NAME`: `pump_2.speed`, `tank.level`;
//! - `EMU_INDEX`, which copy of a replicated device it runs in, from 1, and `EMU_UNIT_ID`, its
//!   unit id: the site's `unit_id`, one more for each copy after the first unless the copies take
//!   a port each.
//!
//! The world reaches the devices' values the same way, as `DEVICE.NAME`.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Result, anyhow};
use plc_emu_core::{
    Area, ByteOrder, DataType, Device, EventLog, Image, Rng, Scalar, SiteTime, Tag, TagArray,
    TagId, codec,
    vendor::{DirectAddress, Hardware},
};
use plc_emu_st::{
    Direct, Host, Instructions, Machine, ProgramInfo, Resolver, Trigger, Type, Unit, Value,
};
use tokio::sync::watch;

use crate::{
    site::{DeviceConfig, OnFault, Site, WorldConfig, fold},
    sources::Sources,
};

/// What a name a program does not declare stands for.
#[derive(Debug, Clone)]
enum Binding {
    /// A value of a device's map.
    Tag { device: usize, tag: TagId, ty: Type },
    /// An array of values of a device's map: the tags from `first` on, of dimensions `dims`,
    /// each of type `ty`.
    Tags {
        device: usize,
        first: TagId,
        dims: Vec<usize>,
        ty: Type,
    },
    /// A global variable of the world.
    World { at: usize, ty: Type },
    /// Raw memory of a device, at a direct address: a value of type `ty`, or an array of them
    /// of dimensions `dims`, one after another.
    Raw {
        device: usize,
        area: Area,
        register: u16,
        words: u16,
        bit: Option<u8>,
        data: DataType,
        order: ByteOrder,
        ty: Type,
        dims: Vec<usize>,
    },
    /// A value that does not change.
    Const(Value),
}

/// The program type of a value of a map.
fn tag_type(tag: &Tag) -> Type {
    if tag.is_bool() {
        return Type::Bool;
    }
    if let Some((first, last)) = tag.bits {
        return if last - first < 16 {
            Type::UINT
        } else {
            Type::UDINT
        };
    }
    if tag.scale != 1.0 || tag.offset != 0.0 {
        return Type::LReal;
    }
    match tag.data_type {
        DataType::Bool => Type::Bool,
        DataType::Int8 => Type::SINT,
        DataType::Uint8 => Type::USINT,
        DataType::Int16 => Type::INT,
        DataType::Uint16 => Type::UINT,
        DataType::Int32 => Type::DINT,
        DataType::Uint32 => Type::UDINT,
        DataType::Int64 => Type::LINT,
        DataType::Uint64 => Type::ULINT,
        DataType::Float32 => Type::Real,
        DataType::Float64 => Type::LReal,
        DataType::String(_) => Type::STRING,
    }
}

fn to_value(ty: &Type, x: f64) -> Value {
    match ty {
        Type::Bool => Value::Bool(x != 0.0),
        Type::Int {
            bits: 64,
            signed: false,
            ..
        } if x >= 9_223_372_036_854_775_808.0 => Value::Big(x.round() as u64),
        Type::Int { .. } => Value::Int(x.round() as i64),
        Type::Real => Value::Real(f64::from(x as f32)),
        Type::Time => Value::Time(x.round() as i64),
        Type::LTime => Value::LTime(x.round() as i64),
        _ => Value::Real(x),
    }
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or(0.0)
}

/// Where `path` leads in an array of dimensions `dims`: the place of its first element, the
/// elements counted in their order from 0, and the dimensions left under it.
fn descend<'d>(dims: &'d [usize], path: &[usize]) -> (usize, &'d [usize]) {
    let mut at = 0;
    let mut left = dims;
    for &index in path {
        let Some((_, inner)) = left.split_first() else {
            break;
        };
        at += index * inner.iter().product::<usize>();
        left = inner;
    }
    (at, left)
}

/// What an array of dimensions `dims` holds from element `at` on: the element when no dimension
/// is left, else an array of what lies along the first.
fn gather(dims: &[usize], at: usize, element: &mut dyn FnMut(usize) -> Value) -> Value {
    match dims.split_first() {
        None => element(at),
        Some((len, inner)) => {
            let width: usize = inner.iter().product();
            Value::Array(
                (0..*len)
                    .map(|index| gather(inner, at + index * width, element))
                    .collect(),
            )
        }
    }
}

/// Stores `value` the way [`gather`] reads it.
fn scatter(dims: &[usize], at: usize, value: Value, element: &mut dyn FnMut(usize, Value)) {
    match (dims.split_first(), value) {
        (None, value) => element(at, value),
        (Some((len, inner)), Value::Array(items)) => {
            let width: usize = inner.iter().product();
            for (index, item) in items.into_iter().take(*len).enumerate() {
                scatter(inner, at + index * width, item, element);
            }
        }
        // An array takes an array: the types are checked.
        _ => {}
    }
}

/// The value of `tag` as a program of type `ty` takes it.
fn tag_value(image: &Image<'_>, tag: TagId, ty: &Type) -> Value {
    match image.scalar(tag) {
        Scalar::Number(x) => to_value(ty, x),
        Scalar::Text(text) => Value::Str(text),
    }
}

fn set_tag(image: &mut Image<'_>, tag: TagId, value: Value) {
    match value {
        // A program assigns a STRING only to a string: the types are checked.
        Value::Str(text) => {
            let _ = image.set_scalar(tag, &Scalar::Text(text));
        }
        other => image.set(tag, number(&other)),
    }
}

/// Element `at` of the raw memory a program names by a direct address: `words` registers each
/// from `register` on, or a bit each from `bit` of it on, or a coil each.
struct Cells {
    area: Area,
    register: u16,
    words: u16,
    bit: Option<u8>,
    data: DataType,
    order: ByteOrder,
}

impl Cells {
    /// The register of element `at`, and its bit there when it is a bit of a word.
    fn place(&self, at: usize) -> (u16, Option<u8>) {
        match self.bit {
            Some(bit) if !self.area.is_bits() => {
                let bit = usize::from(bit) + at;
                (self.register + (bit / 16) as u16, Some((bit % 16) as u8))
            }
            _ => (self.register + (at * usize::from(self.words)) as u16, None),
        }
    }

    fn load(&self, image: &Image<'_>, at: usize, ty: &Type) -> Value {
        let (register, bit) = self.place(at);
        let cells = image.words(self.area, register, self.words);
        match (self.area.is_bits(), bit) {
            (true, _) => Value::Bool(cells[0] != 0),
            (false, Some(bit)) => Value::Bool((cells[0] >> bit) & 1 == 1),
            (false, None) => to_value(ty, codec::decode(self.data, self.order, &cells)),
        }
    }

    fn store(&self, image: &mut Image<'_>, at: usize, value: &Value) {
        let (register, bit) = self.place(at);
        if self.area.is_bits() {
            image.set_words(self.area, register, &[u16::from(number(value) != 0.0)]);
        } else if let Some(bit) = bit {
            let word = image.words(self.area, register, 1)[0];
            let word = if number(value) != 0.0 {
                word | (1 << bit)
            } else {
                word & !(1 << bit)
            };
            image.set_words(self.area, register, &[word]);
        } else {
            let words = codec::encode(self.data, self.order, number(value));
            image.set_words(self.area, register, &words);
        }
    }
}

/// The type of a direct address: what the program declares, if it fits, or the bit string of
/// its size.
fn direct_type(words: u16, bit: bool, declared: Option<&Type>) -> Result<(DataType, Type), String> {
    if bit {
        return match declared {
            None | Some(Type::Bool) => Ok((DataType::Bool, Type::Bool)),
            Some(other) => Err(format!("a bit holds a BOOL, not a {}", other.name())),
        };
    }
    let fits = |ty: &Type| -> Option<DataType> {
        Some(match (words, ty) {
            (1, Type::Bool) => DataType::Bool,
            (
                1,
                Type::Int {
                    bits: 8 | 16,
                    signed: true,
                    ..
                },
            ) => DataType::Int16,
            (
                1,
                Type::Int {
                    bits: 8 | 16,
                    signed: false,
                    ..
                },
            ) => DataType::Uint16,
            (
                2,
                Type::Int {
                    bits: 32,
                    signed: true,
                    ..
                },
            )
            | (2, Type::Time) => DataType::Int32,
            (
                2,
                Type::Int {
                    bits: 32,
                    signed: false,
                    ..
                },
            ) => DataType::Uint32,
            (2, Type::Real) => DataType::Float32,
            (
                4,
                Type::Int {
                    bits: 64,
                    signed: true,
                    ..
                },
            )
            | (4, Type::Time | Type::LTime) => DataType::Int64,
            (
                4,
                Type::Int {
                    bits: 64,
                    signed: false,
                    ..
                },
            ) => DataType::Uint64,
            (4, Type::LReal) => DataType::Float64,
            _ => return None,
        })
    };
    let ty = match declared {
        Some(ty) => ty.clone(),
        None => match words {
            1 => Type::UINT,
            2 => Type::UDINT,
            _ => Type::ULINT,
        },
    };
    match fits(&ty) {
        Some(data) => Ok((data, ty)),
        None => Err(format!("a {} does not fit {words} register(s)", ty.name())),
    }
}

/// The devices' names and values, for programs to find.
#[derive(Debug)]
struct Directory {
    devices: Vec<Arc<Device>>,
    by_name: HashMap<String, usize>,
    tags: Vec<HashMap<String, TagId>>,
    arrays: Vec<HashMap<String, TagArray>>,
}

impl Directory {
    fn new(devices: Vec<Arc<Device>>) -> Directory {
        let by_name = devices
            .iter()
            .enumerate()
            .map(|(at, d)| (fold(d.name()), at))
            .collect();
        let tags = devices
            .iter()
            .map(|d| {
                d.tags()
                    .iter()
                    .enumerate()
                    .map(|(id, tag)| (fold(&tag.name), id))
                    .collect()
            })
            .collect();
        let arrays = devices
            .iter()
            .map(|d| {
                d.arrays()
                    .map(|(name, array)| (fold(name), array.clone()))
                    .collect()
            })
            .collect();
        Directory {
            devices,
            by_name,
            tags,
            arrays,
        }
    }

    /// The value `name` of a device's maps, or the array of them, with its type in a program.
    fn value(&self, device: usize, name: &str) -> Option<(Binding, Type)> {
        let tags = self.devices[device].tags();
        if let Some(&tag) = self.tags[device].get(name) {
            let ty = tag_type(&tags[tag]);
            let binding = Binding::Tag {
                device,
                tag,
                ty: ty.clone(),
            };
            return Some((binding, ty));
        }
        let array = self.arrays[device].get(name)?;
        let element = tag_type(&tags[array.first]);
        let ty = array
            .dims
            .iter()
            .rev()
            .fold(element.clone(), |elem, &len| Type::Array {
                low: array.low,
                len,
                elem: Box::new(elem),
            });
        let binding = Binding::Tags {
            device,
            first: array.first,
            dims: array.dims.clone(),
            ty: element,
        };
        Some((binding, ty))
    }
}

/// Says what a program's undeclared names are, and records it.
struct Names<'a> {
    me: Option<usize>,
    directory: &'a Directory,
    world: Option<&'a Machine>,
    consts: Vec<(String, Value)>,
    bindings: Vec<Binding>,
}

impl Names<'_> {
    fn bind(&mut self, binding: Binding) -> u32 {
        self.bindings.push(binding);
        (self.bindings.len() - 1) as u32
    }
}

impl Resolver for Names<'_> {
    fn name(&mut self, name: &str) -> Option<(u32, Type)> {
        if let Some((_, value)) = self.consts.iter().find(|(known, _)| known == name) {
            let ty = match value {
                Value::Int(_) => Type::UDINT,
                Value::Str(_) => Type::STRING,
                _ => Type::Bool,
            };
            let value = value.clone();
            return Some((self.bind(Binding::Const(value)), ty));
        }
        if let Some(me) = self.me
            && let Some((binding, ty)) = self.directory.value(me, name)
        {
            return Some((self.bind(binding), ty));
        }
        if let Some(world) = self.world
            && let Some((at, ty)) = world.global(name)
        {
            return Some((self.bind(Binding::World { at, ty: ty.clone() }), ty));
        }
        let (device, value) = name.split_once('.')?;
        let device = *self.directory.by_name.get(device)?;
        let (binding, ty) = self.directory.value(device, value)?;
        Some((self.bind(binding), ty))
    }

    fn direct(&mut self, address: &Direct, declared: Option<&Type>) -> Result<(u32, Type), String> {
        let Some(me) = self.me else {
            return Err(
                "the world has no memory of its own: name a device's value as DEVICE.NAME".into(),
            );
        };
        let device = &self.directory.devices[me];
        let vendor = device.vendor();
        let located = vendor.locate(&DirectAddress {
            location: address.location,
            size: address.size,
            numbers: address.numbers.clone(),
        })?;
        let bit = located.area.is_bits() || located.bit.is_some();
        // An array takes one value of the address's size after another.
        let mut dims = Vec::new();
        let mut element = declared;
        while let Some(Type::Array { len, elem, .. }) = element {
            dims.push(*len);
            element = Some(elem);
        }
        let (data, ty) = direct_type(located.words, bit, element)?;
        let count: usize = dims.iter().product();
        let cells = match located.bit {
            Some(first) if !located.area.is_bits() => (usize::from(first) + count).div_ceil(16),
            _ => count * usize::from(located.words),
        };
        if usize::from(located.register) + cells > 0x1_0000 {
            return Err(format!(
                "{address}: the array runs past the end of the area"
            ));
        }
        let whole = declared.cloned().unwrap_or_else(|| ty.clone());
        let binding = Binding::Raw {
            device: me,
            area: located.area,
            register: located.register,
            words: located.words,
            bit: located.bit,
            data,
            order: vendor.byte_order,
            ty,
            dims,
        };
        Ok((self.bind(binding), whole))
    }
}

/// The time of the site: milliseconds since it started, faster than real time if it says.
#[derive(Debug, Clone)]
struct Clock {
    time: SiteTime,
    start_unix_ms: f64,
    /// How much faster than the host's time; 1 in simulated time, which has no pace.
    scale: f64,
}

impl Clock {
    fn sim_ms(&self) -> f64 {
        self.time.ms() * self.scale
    }

    /// What a device's own clock shows at `sim_ms`, in milliseconds since 1970.
    fn unix_ms(&self, sim_ms: f64, offset: f64, drift_ppm: f64) -> i64 {
        (self.start_unix_ms + sim_ms + offset * 1000.0 + drift_ppm * 1e-6 * sim_ms) as i64
    }
}

/// What a program reaches while it runs.
struct ScanHost<'a> {
    own: Option<(usize, Image<'a>)>,
    directory: &'a Directory,
    world: Option<&'a mut Machine>,
    bindings: &'a [Binding],
    now_ms: i64,
    unix_ms: i64,
    idle: f64,
    events: &'a EventLog,
    source: &'a str,
    interrupts: Option<Interrupts<'a>>,
    asserts: &'a mut Asserts,
}

/// The `ASSERT`s of the site's programs that failed.
#[derive(Debug, Default)]
pub struct Asserts {
    /// How many times one failed.
    pub count: u64,
    /// What the last one said, after the name of its device.
    pub last: Option<String>,
    /// Where those that failed are: each is logged the first time it fails.
    seen: HashSet<String>,
}

/// What the programs of a scan need to interrupt one another: their tasks, and what the
/// instructions they ran take on the hardware.
struct Interrupts<'a> {
    tasks: &'a mut Tasks,
    /// The hardware's times, if it gives any: without, a scan takes no time.
    hardware: Option<&'a Hardware>,
    /// Whether a program goes on when one that interrupted it faults.
    go_on: bool,
    /// The faults of the programs that interrupted others, when those went on.
    faults: Vec<String>,
}

impl ScanHost<'_> {
    fn with_image<R>(&mut self, device: usize, f: impl FnOnce(&mut Image<'_>) -> R) -> R {
        match &mut self.own {
            Some((own, image)) if *own == device => f(image),
            _ => f(&mut self.directory.devices[device].image()),
        }
    }
}

impl Host for ScanHost<'_> {
    fn load(&mut self, id: u32, path: &[usize]) -> Value {
        let Some(binding) = self.bindings.get(id as usize) else {
            return Value::default();
        };
        match binding {
            Binding::Tag { device, tag, ty } => {
                self.with_image(*device, |image| tag_value(image, *tag, ty))
            }
            Binding::Tags {
                device,
                first,
                dims,
                ty,
            } => {
                let (at, left) = descend(dims, path);
                self.with_image(*device, |image| {
                    gather(left, at, &mut |at| tag_value(image, first + at, ty))
                })
            }
            Binding::World { at, ty } => self
                .world
                .as_ref()
                .map(|world| world.load_global(*at, ty, path))
                .unwrap_or_default(),
            Binding::Raw {
                device,
                area,
                register,
                words,
                bit,
                data,
                order,
                ty,
                dims,
            } => {
                let cells = Cells {
                    area: *area,
                    register: *register,
                    words: *words,
                    bit: *bit,
                    data: *data,
                    order: *order,
                };
                let (at, left) = descend(dims, path);
                self.with_image(*device, |image| {
                    gather(left, at, &mut |at| cells.load(image, at, ty))
                })
            }
            Binding::Const(value) => value.clone(),
        }
    }

    fn store(&mut self, id: u32, path: &[usize], value: Value) {
        let Some(binding) = self.bindings.get(id as usize) else {
            return;
        };
        match binding {
            Binding::Tag { device, tag, .. } => {
                self.with_image(*device, |image| set_tag(image, *tag, value));
            }
            Binding::Tags {
                device,
                first,
                dims,
                ..
            } => {
                let (at, left) = descend(dims, path);
                self.with_image(*device, |image| {
                    scatter(left, at, value, &mut |at, value| {
                        set_tag(image, first + at, value);
                    });
                });
            }
            Binding::World { at, ty } => {
                if let Some(world) = self.world.as_mut() {
                    world.store_global(*at, ty, path, value);
                }
            }
            Binding::Raw {
                device,
                area,
                register,
                words,
                bit,
                data,
                order,
                dims,
                ..
            } => {
                let cells = Cells {
                    area: *area,
                    register: *register,
                    words: *words,
                    bit: *bit,
                    data: *data,
                    order: *order,
                };
                let (at, left) = descend(dims, path);
                self.with_image(*device, |image| {
                    scatter(left, at, value, &mut |at, value| {
                        cells.store(image, at, &value);
                    });
                });
            }
            Binding::Const(_) => {}
        }
    }

    fn now_ms(&mut self) -> i64 {
        self.now_ms
    }

    fn unix_ms(&mut self) -> i64 {
        self.unix_ms
    }

    fn log(&mut self, text: &str) {
        self.events.push(self.source, "program", text);
    }

    fn assertion(&mut self, failed: &plc_emu_st::Error) {
        let asserts = &mut *self.asserts;
        asserts.count += 1;
        asserts.last = Some(format!("{}: {failed}", self.source));
        let at = format!("{} {}:{}", failed.file, failed.pos.line, failed.pos.col);
        if asserts.seen.insert(format!("{} {at}", self.source)) {
            self.events.push(self.source, "assert", failed.to_string());
        }
    }

    fn idle(&mut self) -> f64 {
        self.idle
    }

    fn due(&mut self, program: usize, trigger: Trigger, spent: &Instructions) -> Option<i64> {
        let Some(interrupts) = self.interrupts.as_mut() else {
            return (trigger == Trigger::Rose).then_some(self.now_ms);
        };
        // How far into the scan the program has come, on the hardware.
        let elapsed = interrupts.hardware.map_or(0.0, |hardware| {
            let busy = hardware.scan_time(spent.bit, spent.word, spent.float);
            (busy - hardware.overhead.0) * 1000.0
        });
        let at = self.now_ms as f64 + elapsed;
        { interrupts.tasks.interrupts(program, trigger, at) }.then_some(at as i64)
    }

    fn faulted(&mut self, _: usize, error: &plc_emu_st::Error) -> bool {
        let Some(interrupts) = self.interrupts.as_mut() else {
            return false;
        };
        if interrupts.go_on {
            interrupts.faults.push(error.to_string());
        }
        interrupts.go_on
    }
}

/// When the programs of a machine are due: each at its task's interval, or every scan.
#[derive(Debug, Clone)]
struct Tasks {
    intervals: Vec<Option<f64>>,
    /// The moment each program is due at by its interval; none before it runs first.
    next: Vec<Option<f64>>,
}

impl Tasks {
    fn new(programs: &[ProgramInfo]) -> Tasks {
        Tasks {
            intervals: programs
                .iter()
                .map(|p| p.interval_ms.map(|ms| ms as f64))
                .collect(),
            next: vec![None; programs.len()],
        }
    }

    /// Whether program `index` runs in the scan at `now`, which is due every `period`.
    fn due(&mut self, index: usize, trigger: Trigger, now: f64, period: f64) -> bool {
        match trigger {
            Trigger::None => {}
            Trigger::Rose => return true,
            Trigger::On => return false,
            Trigger::Off if self.intervals[index].is_none() => return false,
            Trigger::Off => {}
        }
        let Some(interval) = self.intervals[index] else {
            return true;
        };
        let moment = self.next[index].unwrap_or(now);
        // Half a scan early is on time: a task runs at the scan nearest its moment.
        if now < moment - period / 2.0 {
            return false;
        }
        // The moments are an interval apart, whichever scans they fall to; missed ones are left
        // out.
        let after = moment + interval;
        self.next[index] = Some(if after > now { after } else { now + interval });
        true
    }

    /// Whether program `index`, of a higher priority than the one that runs, interrupts it at
    /// `at`: at the edge of its variable, or when the moment of its interval comes.
    fn interrupts(&mut self, index: usize, trigger: Trigger, at: f64) -> bool {
        match trigger {
            Trigger::Rose => return true,
            Trigger::On => return false,
            Trigger::None | Trigger::Off => {}
        }
        let (Some(interval), Some(moment)) = (self.intervals[index], self.next[index]) else {
            return false;
        };
        if at < moment {
            return false;
        }
        let after = moment + interval;
        self.next[index] = Some(if after > at { after } else { at + interval });
        true
    }

    fn reset(&mut self) {
        self.next.iter_mut().for_each(|next| *next = None);
    }
}

/// The period of a machine: what the site says, or its tasks' shortest interval, or `fallback`,
/// at which the programs without a task run and the edges that tasks wait for are looked for.
fn period(set: Option<f64>, programs: &[ProgramInfo], fallback: f64) -> f64 {
    if let Some(seconds) = set {
        return seconds * 1000.0;
    }
    let fallback = fallback * 1000.0;
    let shortest = programs
        .iter()
        .filter_map(|p| p.interval_ms)
        .min()
        .map_or(fallback, |ms| (ms as f64).max(1.0));
    if programs.iter().any(|p| p.interval_ms.is_none() && !p.event) {
        fallback
    } else if programs.iter().any(|p| p.event) {
        shortest.min(fallback)
    } else {
        shortest
    }
}

/// How late the scans of a device, or of the world, start, in microseconds of real time: the
/// host was busy, or the thread that scans was with another device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Lateness {
    /// The last scan's.
    pub last_us: u64,
    /// The latest one's.
    pub max_us: u64,
    sum_us: u64,
    scans: u64,
    /// How many scans started so late that a cycle before them was left out.
    pub overruns: u64,
}

impl Lateness {
    fn note(&mut self, late_ms: f64, overrun: bool) {
        self.last_us = (late_ms.max(0.0) * 1000.0).round() as u64;
        self.max_us = self.max_us.max(self.last_us);
        self.sum_us += self.last_us;
        self.scans += 1;
        self.overruns += u64::from(overrun);
    }

    /// The mean of every scan's.
    pub fn mean_us(&self) -> u64 {
        self.sum_us.checked_div(self.scans).unwrap_or(0)
    }
}

/// The world and its programs.
#[derive(Debug)]
pub struct World {
    config: WorldConfig,
    machine: Machine,
    bindings: Vec<Binding>,
    tasks: Tasks,
    period_ms: f64,
    next_ms: f64,
    /// Whether its programs run.
    pub running: bool,
    /// The error that stopped it, if one did.
    pub fault: Option<String>,
    /// How many scans it has run.
    pub scans: u64,
    /// How late its scans start.
    pub late: Lateness,
}

/// A device and its programs.
#[derive(Debug)]
pub struct Station {
    /// What the site says of it.
    pub config: DeviceConfig,
    /// The device.
    pub device: Arc<Device>,
    machine: Option<Machine>,
    bindings: Vec<Binding>,
    tasks: Tasks,
    period_ms: f64,
    next_ms: f64,
    /// When the scan that runs ends on the hardware: its end is signalled then.
    end_ms: Option<f64>,
    ticks: watch::Sender<u64>,
    /// The error that stopped it, or the last one, if one did.
    pub fault: Option<String>,
    /// How many scans it has run.
    pub scans: u64,
    /// How late its scans start.
    pub late: Lateness,
    /// How long its last scan took the emulator, in microseconds of real time.
    pub last_scan_us: u64,
    /// The longest one.
    pub max_scan_us: u64,
    /// How long its last scan takes on the hardware of its vendor, in microseconds; 0
    /// when the vendor gives no processor times.
    pub hardware_scan_us: u64,
    /// The instructions of its last scan.
    pub instructions: Instructions,
}

impl Station {
    /// The scan counter its Modbus server waits on, for vendors that answer between
    /// scans.
    pub fn scans(&self) -> watch::Receiver<u64> {
        self.ticks.subscribe()
    }

    /// Its scan cycle, in milliseconds.
    pub fn period_ms(&self) -> f64 {
        self.period_ms
    }

    /// The programs it runs.
    pub fn programs(&self) -> Vec<ProgramInfo> {
        self.machine
            .as_ref()
            .map(Machine::programs)
            .unwrap_or_default()
    }
}

/// Builds the machine of `units`, with what its names stand for.
fn build(
    units: &[Arc<Unit>],
    params: &[(String, Value)],
    names: &mut Names<'_>,
    seed: u64,
) -> Result<Option<(Machine, Vec<Binding>)>> {
    if units.is_empty() {
        return Ok(None);
    }
    let refs: Vec<&Unit> = units.iter().map(|u| u.as_ref()).collect();
    let mut machine = Machine::build(&refs, params, names).map_err(|e| anyhow!(e))?;
    machine.seed(seed);
    Ok(Some((machine, std::mem::take(&mut names.bindings))))
}

/// Every machine of a site, and the time.
#[derive(Debug)]
pub struct Runtime {
    /// The site's name.
    pub name: String,
    /// What happened.
    pub events: Arc<EventLog>,
    /// The world, if the site has one.
    pub world: Option<World>,
    /// The devices.
    pub stations: Vec<Station>,
    directory: Directory,
    clock: Clock,
    rng: Rng,
    started: Instant,
    /// Counts the steps that scanned something.
    scanned: watch::Sender<u64>,
    /// What converting PLCopen files left out.
    pub warnings: Vec<String>,
    /// The `ASSERT`s that failed.
    pub asserts: Asserts,
}

impl Runtime {
    /// The machines of `site`, ready to run in the host's time.
    pub fn build(site: &Site) -> Result<Runtime> {
        Runtime::build_in(site, SiteTime::real())
    }

    /// The machines of `site` in a time that stands still until [`Runtime::advance`] moves it:
    /// for tests, which then go the same way every run. A site without a seed takes 1.
    pub fn simulated(site: &Site) -> Result<Runtime> {
        Runtime::build_in(site, SiteTime::simulated())
    }

    fn build_in(site: &Site, time: SiteTime) -> Result<Runtime> {
        let events = Arc::new(EventLog::new(site.events));
        let seed = site.seed.or(time.is_simulated().then_some(1));
        let mut rng = seed.map_or_else(Rng::new, Rng::seeded);
        let mut sources = Sources::default();

        let mut devices = Vec::new();
        for config in &site.devices {
            let device = Device::new(
                &config.name,
                config.vendor.clone(),
                &config.maps,
                &config.access,
                events.clone(),
            )
            .map_err(|e| anyhow!("device {}: {e}", config.name))?
            .with_time(time.clone());
            for (name, value) in &config.initial {
                let tags = device.tags_named(name).ok_or_else(|| {
                    anyhow!(
                        "device {}: initial: its maps have no value {name}",
                        config.name
                    )
                })?;
                for tag in tags {
                    device
                        .image()
                        .set_scalar(tag, value)
                        .map_err(|e| anyhow!("device {}: initial: {e}", config.name))?;
                }
            }
            devices.push(Arc::new(device));
        }
        let directory = Directory::new(devices);

        let world = match &site.world {
            None => None,
            Some(config) => {
                let units = sources.load_all(&config.programs)?;
                let mut names = Names {
                    me: None,
                    directory: &directory,
                    world: None,
                    consts: Vec::new(),
                    bindings: Vec::new(),
                };
                match build(&units, &config.params, &mut names, rng.next_u64())
                    .map_err(|e| anyhow!("world: {e}"))?
                {
                    None => None,
                    Some((machine, bindings)) => {
                        let programs = machine.programs();
                        let period_ms = period(Some(config.scan), &programs, config.scan);
                        Some(World {
                            config: config.clone(),
                            tasks: Tasks::new(&programs),
                            machine,
                            bindings,
                            period_ms,
                            // In a part that does not run it, it is never due.
                            next_ms: if config.here { 0.0 } else { f64::INFINITY },
                            running: config.here,
                            fault: None,
                            scans: 0,
                            late: Lateness::default(),
                        })
                    }
                }
            }
        };

        let mut stations = Vec::new();
        for (at, config) in site.devices.iter().enumerate() {
            // The programs of a device run where it does.
            let files: &[PathBuf] = if config.here { &config.programs } else { &[] };
            let units = sources.load_all(files)?;
            let mut names = Names {
                me: Some(at),
                directory: &directory,
                world: world.as_ref().map(|w| &w.machine),
                consts: vec![
                    ("EMU_INDEX".into(), Value::Int(i64::from(config.index))),
                    ("EMU_UNIT_ID".into(), Value::Int(i64::from(config.unit_id))),
                ],
                bindings: Vec::new(),
            };
            let built = build(&units, &config.params, &mut names, rng.next_u64())
                .map_err(|e| anyhow!("device {}: {e}", config.name))?;
            let (machine, bindings) = built.map_or((None, Vec::new()), |(m, b)| (Some(m), b));
            let programs = machine.as_ref().map(Machine::programs).unwrap_or_default();
            let period_ms = period(config.scan, &programs, config.vendor.scan.0);
            // Devices do not start in step: each at its own moment of its first period. One that
            // runs in another part of the site is never due here.
            let start = rng.unit() * period_ms;
            let next_ms = if config.here { start } else { f64::INFINITY };
            stations.push(Station {
                config: config.clone(),
                device: directory.devices[at].clone(),
                machine,
                bindings,
                tasks: Tasks::new(&programs),
                period_ms,
                next_ms,
                end_ms: None,
                ticks: watch::channel(0).0,
                fault: None,
                scans: 0,
                late: Lateness::default(),
                last_scan_us: 0,
                max_scan_us: 0,
                hardware_scan_us: 0,
                instructions: Instructions::default(),
            });
        }

        let clock = Clock {
            scale: if time.is_simulated() {
                1.0
            } else {
                site.time_scale
            },
            time,
            start_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64() * 1000.0),
        };
        let mut runtime = Runtime {
            name: site.name.clone(),
            events,
            world,
            stations,
            directory,
            clock,
            rng,
            started: Instant::now(),
            scanned: watch::channel(0).0,
            warnings: sources.warnings,
            asserts: Asserts::default(),
        };
        runtime.cold_start_all();
        Ok(runtime)
    }

    /// Changes whenever something here has scanned, which is when programs have changed values.
    pub(crate) fn scanned(&self) -> watch::Receiver<u64> {
        self.scanned.subscribe()
    }

    /// Seconds since the runtime was built, in real time.
    pub fn uptime(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    /// The time of the site, in milliseconds since it started.
    pub fn sim_ms(&self) -> f64 {
        self.clock.sim_ms()
    }

    /// Whether the site's time passes only when [`Runtime::advance`] moves it.
    pub fn is_simulated(&self) -> bool {
        self.clock.time.is_simulated()
    }

    /// The moment the next scan, or the end of one on its hardware, is due.
    fn due(&self) -> f64 {
        self.stations
            .iter()
            .map(|s| s.next_ms)
            .chain(self.stations.iter().filter_map(|s| s.end_ms))
            .chain(self.world.iter().map(|w| w.next_ms))
            .fold(f64::MAX, f64::min)
    }

    /// Moves a simulated time `ms` milliseconds on, and runs every scan that falls due on the
    /// way, each at its own moment. Does nothing to a site in the host's time.
    pub fn advance(&mut self, ms: f64) {
        if !self.is_simulated() {
            return;
        }
        let target = self.clock.time.ms() + ms.max(0.0);
        let mut done = f64::NEG_INFINITY;
        loop {
            let next = self.due();
            // What is still due after its scan has a cycle too short to add to the time: the
            // time moves on all the same.
            let at = if next > done { next } else { done + 0.001 };
            if at > target {
                break;
            }
            done = at;
            self.clock.time.move_to(at);
            self.step();
        }
        self.clock.time.move_to(target);
    }

    /// The device named `name`, by its place.
    pub fn station(&self, name: &str) -> Option<usize> {
        let folded = fold(name);
        self.stations
            .iter()
            .position(|s| fold(&s.config.name) == folded)
    }

    fn cold_start_all(&mut self) {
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

    /// Runs what is due, and says how long the thread may sleep before something else is.
    pub fn step(&mut self) -> Duration {
        let now = self.clock.sim_ms();
        // The scans that end now on their hardware.
        for station in &mut self.stations {
            if station.end_ms.is_some_and(|end| end <= now) {
                station.end_ms = None;
                station.ticks.send_modify(|count| *count += 1);
            }
        }
        let mut scanned = false;
        if self.world.as_ref().is_some_and(|w| w.next_ms <= now) {
            self.scan_world(now);
            scanned = true;
        }
        for at in 0..self.stations.len() {
            if self.stations[at].next_ms <= now {
                self.scan_device(at, now);
                scanned = true;
            }
        }
        if scanned {
            self.scanned.send_modify(|count| *count += 1);
        }
        let next = self.due();
        if next == f64::MAX {
            return Duration::from_millis(100);
        }
        let wait = (next - self.clock.sim_ms()).max(0.0) / self.clock.scale;
        Duration::from_secs_f64(wait / 1000.0)
    }

    fn scan_world(&mut self, now: f64) {
        let Runtime {
            world,
            directory,
            events,
            asserts,
            ..
        } = self;
        let Some(world) = world.as_mut() else { return };
        if world.scans > 0 {
            world.late.note(
                (self.clock.sim_ms() - world.next_ms) / self.clock.scale,
                world.period_ms > 0.0 && world.next_ms + world.period_ms < now,
            );
        }
        world.next_ms = later(world.next_ms, world.period_ms, now);
        if !world.running {
            return;
        }
        let mut host = ScanHost {
            own: None,
            directory,
            world: None,
            bindings: &world.bindings,
            now_ms: now as i64,
            unix_ms: self.clock.unix_ms(now, 0.0, 0.0),
            idle: 0.0,
            events,
            source: "world",
            interrupts: Some(Interrupts {
                tasks: &mut world.tasks,
                hardware: None,
                go_on: false,
                faults: Vec::new(),
            }),
            asserts,
        };
        let triggers = world.machine.triggers(&mut host);
        for (index, trigger) in triggers.into_iter().enumerate() {
            let due = { host.interrupts.as_mut() }
                .is_some_and(|run| run.tasks.due(index, trigger, now, world.period_ms));
            if due && let Err(error) = world.machine.run(index, &mut host) {
                events.push("world", "fault", format!("{error}; the world stops"));
                world.fault = Some(error.to_string());
                world.running = false;
                break;
            }
        }
        world.scans += 1;
    }

    fn scan_device(&mut self, at: usize, now: f64) {
        let Runtime {
            world,
            stations,
            directory,
            events,
            clock,
            rng,
            asserts,
            ..
        } = self;
        let station = &mut stations[at];
        let jitter = station.config.vendor.timing.scan_jitter.0 * 1000.0 * rng.unit();
        // The first scan is as late as the site was to start, which says nothing of the host.
        // The others are late by the clock, not by `now`: the scans before them in this step
        // took their time.
        if station.scans > 0 {
            station.late.note(
                (clock.sim_ms() - station.next_ms) / clock.scale,
                station.period_ms > 0.0 && station.next_ms + station.period_ms + jitter < now,
            );
        }
        let planned = later(station.next_ms, station.period_ms + jitter, now);
        station.next_ms = planned;
        let device = &directory.devices[at];
        // How long the scan takes on the hardware, in milliseconds.
        let mut busy_ms = 0.0;
        if device.running()
            && let Some(machine) = station.machine.as_mut()
        {
            let begun = Instant::now();
            let clock_of = &device.vendor().clock;
            let hardware = &station.config.vendor.hardware;
            let mut host = ScanHost {
                own: Some((at, device.image())),
                directory,
                world: world.as_mut().map(|w| &mut w.machine),
                bindings: &station.bindings,
                now_ms: now as i64,
                unix_ms: clock.unix_ms(now, clock_of.offset, clock_of.drift_ppm),
                idle: device.stats().idle().unwrap_or(f64::from(u32::MAX)),
                events,
                source: &station.config.name,
                interrupts: Some(Interrupts {
                    tasks: &mut station.tasks,
                    hardware: hardware.timed().then_some(hardware),
                    go_on: station.config.on_fault == OnFault::Continue,
                    faults: Vec::new(),
                }),
                asserts,
            };
            let triggers = machine.triggers(&mut host);
            for (index, trigger) in triggers.into_iter().enumerate() {
                let due = { host.interrupts.as_mut() }
                    .is_some_and(|run| run.tasks.due(index, trigger, now, station.period_ms));
                if !due {
                    continue;
                }
                if let Err(error) = machine.run(index, &mut host) {
                    let text = error.to_string();
                    let what = match station.config.on_fault {
                        OnFault::Stop => {
                            device.set_running(false);
                            "the device stops"
                        }
                        OnFault::Continue => "the scan goes on",
                    };
                    if station.fault.as_deref() != Some(text.as_str())
                        || station.config.on_fault == OnFault::Stop
                    {
                        events.push(&station.config.name, "fault", format!("{text}; {what}"));
                    }
                    station.fault = Some(text);
                    if station.config.on_fault == OnFault::Stop {
                        break;
                    }
                }
            }
            let faults = host.interrupts.take().map(|run| run.faults);
            drop(host);
            // Those of the programs that interrupted others, which went on.
            for text in faults.unwrap_or_default() {
                if station.fault.as_deref() != Some(text.as_str()) {
                    events.push(
                        &station.config.name,
                        "fault",
                        format!("{text}; the scan goes on"),
                    );
                }
                station.fault = Some(text);
            }
            let took = begun.elapsed().as_micros() as u64;
            station.last_scan_us = took;
            station.max_scan_us = station.max_scan_us.max(took);
            let count = machine.take_instructions();
            if hardware.timed() {
                busy_ms = hardware.scan_time(count.bit, count.word, count.float) * 1000.0;
            }
            station.instructions = count;
            station.hardware_scan_us = (busy_ms * 1000.0).round() as u64;
        }
        // The scan ends when it would on the hardware: what waits for its end waits until then,
        // and the next one starts no sooner; a cyclic task starts the next one at once.
        let end = now + busy_ms;
        station.next_ms = if station.period_ms > 0.0 {
            planned.max(end)
        } else {
            end.max(now + CYCLIC_FLOOR_MS) + jitter
        };
        station.scans += 1;
        if busy_ms > 0.0 {
            station.end_ms = Some(end);
        } else {
            station.ticks.send_modify(|count| *count += 1);
        }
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

/// The shortest scan of a cyclic task on the emulator, in milliseconds: shorter cycles would
/// cost the host more than they show.
const CYCLIC_FLOOR_MS: f64 = 1.0;

/// The next moment of a cycle: one period after the last, or now, if the thread fell behind.
fn later(next: f64, period: f64, now: f64) -> f64 {
    let after = next + period;
    if after < now { now } else { after }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_types() {
        assert_eq!(
            direct_type(1, false, None),
            Ok((DataType::Uint16, Type::UINT))
        );
        assert_eq!(
            direct_type(2, false, Some(&Type::Real)),
            Ok((DataType::Float32, Type::Real))
        );
        assert_eq!(
            direct_type(2, false, Some(&Type::DINT)),
            Ok((DataType::Int32, Type::DINT))
        );
        assert!(direct_type(1, false, Some(&Type::Real)).is_err());
        assert_eq!(direct_type(1, true, None), Ok((DataType::Bool, Type::Bool)));
        assert!(direct_type(1, true, Some(&Type::INT)).is_err());
    }

    #[test]
    fn tasks_run_at_their_interval() {
        let programs = [
            ProgramInfo {
                name: "a".into(),
                program: "A".into(),
                interval_ms: None,
                priority: None,
                event: false,
            },
            ProgramInfo {
                name: "b".into(),
                program: "B".into(),
                interval_ms: Some(100),
                priority: None,
                event: false,
            },
        ];
        assert_eq!(period(None, &programs, 0.02), 20.0);
        assert_eq!(period(Some(0.05), &programs, 0.02), 50.0);
        assert_eq!(period(None, &programs[1..], 0.02), 100.0);
        // An edge is looked for at every scan of the device, and at no fewer of them than the
        // intervals ask for.
        let mut event = programs[1].clone();
        event.event = true;
        assert_eq!(period(None, &[event.clone()], 0.02), 20.0);
        assert_eq!(period(None, &[event.clone()], 0.5), 100.0);
        event.interval_ms = None;
        assert_eq!(period(None, &[event], 0.02), 20.0);
        assert_eq!(period(None, &[], 0.02), 20.0);
        let mut tasks = Tasks::new(&programs);
        let runs: Vec<(bool, bool)> = (0..6)
            .map(|n| f64::from(n) * 50.0)
            .map(|now| {
                (
                    tasks.due(0, Trigger::None, now, 50.0),
                    tasks.due(1, Trigger::None, now, 50.0),
                )
            })
            .collect();
        assert_eq!(runs.iter().filter(|(a, _)| *a).count(), 6);
        assert_eq!(
            runs.iter().map(|(_, b)| *b).collect::<Vec<_>>(),
            [true, false, true, false, true, false]
        );
        let mut due = |index, trigger| tasks.due(index, trigger, 1000.0, 50.0);
        assert!(due(0, Trigger::Rose) && !due(0, Trigger::On) && !due(0, Trigger::Off));
        assert!(!due(1, Trigger::On) && due(1, Trigger::Off) && due(1, Trigger::Rose));
    }

    #[test]
    fn a_task_keeps_an_interval_that_is_no_multiple_of_the_scan() {
        let task = |ms| ProgramInfo {
            name: "a".into(),
            program: "A".into(),
            interval_ms: Some(ms),
            priority: None,
            event: false,
        };
        let runs = |interval: i64, scans: &[f64]| -> Vec<f64> {
            let mut tasks = Tasks::new(&[task(interval)]);
            let due = |now: &f64| tasks.due(0, Trigger::None, *now, 20.0);
            scans.iter().copied().filter(due).collect()
        };
        let scans: Vec<f64> = (0..500).map(|n| f64::from(n) * 20.0).collect();
        assert_eq!(
            runs(50, &scans)[..6],
            [0.0, 40.0, 100.0, 140.0, 200.0, 240.0]
        );
        for (interval, count) in [(5, 500), (20, 500), (50, 200), (70, 143), (1000, 10)] {
            assert_eq!(runs(interval, &scans).len(), count, "{interval} ms");
        }
        // What a pause leaves out is not made up for.
        let late = [0.0, 20.0, 400.0, 420.0, 440.0, 460.0];
        assert_eq!(runs(50, &late), [0.0, 400.0, 440.0]);
    }

    #[test]
    fn a_late_thread_does_not_catch_up_in_a_burst() {
        assert_eq!(later(100.0, 50.0, 120.0), 150.0);
        assert_eq!(later(100.0, 50.0, 400.0), 400.0);
    }

    const COUNT: &str = "PROGRAM Count VAR n : DINT; END_VAR n := n + 1; END_PROGRAM";

    /// A site in a directory of its own, with the program files it names.
    fn site(name: &str, programs: &[(&str, &str)], text: &str) -> Site {
        let dir = std::env::temp_dir().join(format!("plc-emu-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (file, program) in programs {
            std::fs::write(dir.join(file), program).unwrap();
        }
        Site::parse(text, &dir.join("site.toml"), &dir).unwrap()
    }

    const SLOW: &str = r#"
        [[devices]]
        name = "slow"
        programs = ["count.st"]
        scan = 0
        overrides = { hardware = { overhead = "50ms", word = "1ms" } }
    "#;

    #[test]
    fn a_scan_takes_as_long_as_on_its_hardware() {
        let site = site("hardware", &[("count.st", COUNT)], SLOW);
        let mut runtime = Runtime::build(&site).unwrap();
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(600) {
            let wait = runtime.step();
            std::thread::sleep(wait.min(Duration::from_millis(2)));
        }
        let station = &runtime.stations[0];
        // The program's call, the load of n, the addition and the store: 4 instructions on words,
        // 1 ms each, and 50 ms of the system's.
        assert_eq!(
            station.instructions,
            Instructions {
                bit: 0,
                word: 4,
                float: 0
            }
        );
        assert_eq!(station.hardware_scan_us, 54_000);
        // A cyclic task: a scan as soon as the last one ends, 54 ms each, not thousands of them.
        assert!((9..=12).contains(&station.scans), "{} scans", station.scans);
    }

    #[test]
    fn a_scan_that_starts_late_is_counted() {
        let text = r#"
            [[devices]]
            name = "plc"
            programs = ["count.st"]
            scan = "10ms"
        "#;
        let site = site("late", &[("count.st", COUNT)], text);
        let mut runtime = Runtime::build(&site).unwrap();
        while runtime.stations[0].scans < 3 {
            std::thread::sleep(runtime.step().min(Duration::from_millis(1)));
        }
        let before = runtime.stations[0].late.overruns;
        // The thread is away for more than three cycles.
        std::thread::sleep(Duration::from_millis(35));
        runtime.step();
        let late = runtime.stations[0].late;
        assert_eq!(
            (runtime.stations[0].scans, late.overruns),
            (4, before + 1),
            "one scan, however many cycles were left out"
        );
        assert!(
            late.last_us >= 25_000 && late.max_us >= late.last_us,
            "{late:?}"
        );
        assert!(late.mean_us() >= 8_000, "{late:?}");

        let mut simulated = Runtime::simulated(&site).unwrap();
        simulated.advance(1000.0);
        assert_eq!(simulated.stations[0].scans, 100);
        assert_eq!(
            simulated.stations[0].late.max_us, 0,
            "a time that is moved is never late"
        );
    }

    #[test]
    fn retained_values_last_through_a_warm_restart_and_a_reload() {
        let program = "PROGRAM Count VAR RETAIN kept : DINT; END_VAR VAR lost : DINT; END_VAR
            kept := kept + 1; lost := lost + 1; END_PROGRAM";
        let text = r#"
            [[devices]]
            name = "plc"
            programs = ["count.st"]
            scan = "100ms"
        "#;
        let site = site("retain", &[("count.st", program)], text);
        let mut runtime = Runtime::simulated(&site).unwrap();
        let value = |runtime: &Runtime, name: &str| runtime.watch(Some(0), name);
        runtime.advance(1000.0);
        assert_eq!(value(&runtime, "Count.kept"), Some(Value::Int(10)));
        runtime.warm_restart(0);
        assert_eq!(value(&runtime, "Count.kept"), Some(Value::Int(10)));
        assert_eq!(value(&runtime, "Count.lost"), Some(Value::Int(0)));
        runtime.advance(500.0);
        runtime.reload(0).unwrap();
        assert_eq!(value(&runtime, "Count.kept"), Some(Value::Int(15)));
        assert_eq!(value(&runtime, "Count.lost"), Some(Value::Int(0)));
        runtime.restart(0, true);
        assert_eq!(value(&runtime, "Count.kept"), Some(Value::Int(0)));
    }

    #[test]
    fn simulated_time_scans_when_it_is_moved() {
        let text = r#"
            [[devices]]
            name = "plc"
            programs = ["count.st"]
            scan = "100ms"
        "#;
        let site = site("simulated", &[("count.st", COUNT)], text);
        let mut runtime = Runtime::simulated(&site).unwrap();
        std::thread::sleep(Duration::from_millis(5));
        runtime.step();
        assert_eq!((runtime.sim_ms(), runtime.stations[0].scans), (0.0, 0));
        runtime.advance(1000.0);
        assert_eq!((runtime.sim_ms(), runtime.stations[0].scans), (1000.0, 10));
        // However the time is cut, a scan runs at its own moment.
        for _ in 0..1000 {
            runtime.advance(1.0);
        }
        assert_eq!((runtime.sim_ms(), runtime.stations[0].scans), (2000.0, 20));
        assert_eq!(runtime.watch(Some(0), "Count.n"), Some(Value::Int(20)));

        let mut real = Runtime::build(&site).unwrap();
        real.advance(1000.0);
        assert_eq!(real.stations[0].scans, 0, "the host's time takes no orders");
    }

    #[test]
    fn simulated_time_keeps_the_time_of_the_hardware() {
        let site = site("simulated-hardware", &[("count.st", COUNT)], SLOW);
        let mut runtime = Runtime::simulated(&site).unwrap();
        let ticks = runtime.stations[0].scans();
        runtime.advance(600.0);
        // Scans of 54 ms from 0: the twelfth starts at 594 ms and has not ended.
        assert_eq!(runtime.stations[0].scans, 12);
        assert_eq!(*ticks.borrow(), 11);
    }

    const ARRAYS: &str = r#"
        [points]
        total = { address = 40001, type = "float32" }
        cells = { address = 40101, type = "uint16", scale = 0.001, unit = "V", count = 4 }
        temps = { address = 40201, type = "int16", count = [2, 3], stride = [10, 2], first = 0 }
        status = { address = 40301, type = "uint16", count = 3 }
        names = { address = 40401, type = "string", length = 4, count = 2 }

        [bits]
        fault = { source = "status", bits = 0, alarm = true }
    "#;

    #[test]
    fn a_program_sees_the_arrays_of_its_map_and_of_its_memory() {
        let program = "PROGRAM Main
            VAR
                i, j : INT;
                done : BOOL;
                copy : ARRAY[1..4] OF LREAL;
                log AT %MW500 : ARRAY[0..3] OF INT := [7, 8, 9];
                wide AT %MD300 : ARRAY[1..2] OF REAL;
                flags AT %MX700.14 : ARRAY[0..3] OF BOOL;
                outs AT %QX1.0 : ARRAY[0..9] OF BOOL;
            END_VAR
            IF NOT done THEN
                FOR i := 1 TO 4 DO
                    cells[i] := cells[i] + INT_TO_LREAL(i) / 10.0;
                END_FOR;
                copy := cells;
                total := copy[1] + copy[2] + copy[3] + copy[4];
                done := TRUE;
            END_IF;
            FOR i := 0 TO 1 DO
                FOR j := 0 TO 2 DO
                    temps[i, j] := i * 10 + j;
                END_FOR;
            END_FOR;
            status[2] := 1;
            fault[3] := fault[2];
            names[2] := 'AB';
            log[3] := log[0] + log[1];
            wide[2] := 1.5;
            flags[1] := TRUE;
            flags[2] := flags[1];
            outs[9] := TRUE;
            END_PROGRAM";
        let reader = "PROGRAM Reader VAR seen : LREAL; END_VAR
            seen := PLC.cells[2] + INT_TO_LREAL(PLC.temps[1, 2]);
            END_PROGRAM";
        let text = r#"
            [[devices]]
            name = "plc"
            maps = ["map.toml"]
            programs = ["main.st"]
            scan = "100ms"
            initial = { cells = 3.0 }
            access = { cells = "read-write" }

            [[devices]]
            name = "reader"
            programs = ["reader.st"]
            scan = "100ms"
        "#;
        let files = [
            ("map.toml", ARRAYS),
            ("main.st", program),
            ("reader.st", reader),
        ];
        let mut runtime = Runtime::simulated(&site("arrays", &files, text)).unwrap();
        runtime.advance(100.0);
        let device = runtime.stations[0].device.clone();
        assert_eq!(device.tags().len(), 1 + 4 + 6 + 3 + 2 + 3);
        let get = |name: &str| device.image().scalar(device.tag(name).unwrap());
        let near = |name: &str, value: f64| match get(name) {
            Scalar::Number(x) => (x - value).abs() < 1e-9,
            Scalar::Text(_) => false,
        };
        let holding =
            |register, count| device.image().words(Area::HoldingRegister, register, count);
        assert_eq!(holding(101, 4), [3100, 3200, 3300, 3400]);
        assert!(near("cells[3]", 3.3) && near("total", 13.0));
        // The second row of temps is 10 registers after the first, its values 2 apart.
        assert!(near("temps[1,2]", 12.0));
        assert_eq!(holding(211, 5), [10, 0, 11, 0, 12]);
        assert_eq!(holding(301, 3), [0, 1, 1]);
        assert!(near("fault[2]", 1.0));
        assert_eq!(get("names[2]"), Scalar::Text("AB".into()));
        assert_eq!(holding(500, 4), [7, 8, 9, 15]);
        assert_eq!(holding(600, 4), [0, 0, 0x3FC0, 0]);
        assert_eq!(holding(700, 2), [0x8000, 0x0001]);
        assert_eq!(device.image().words(Area::Coil, 8, 10)[9], 1);
        // A master writes an element as any other value; the other device reads two of them.
        assert_eq!(device.write(Area::HoldingRegister, 102, &[4000]), Ok(()));
        runtime.advance(100.0);
        match runtime.watch(Some(1), "Reader.seen") {
            Some(Value::Real(seen)) => assert!((seen - 16.0).abs() < 1e-9, "{seen}"),
            other => panic!("{other:?}"),
        }

        let refused = |declaration: &str| {
            let program = format!("PROGRAM Main VAR {declaration} END_VAR END_PROGRAM");
            let files = [
                ("map.toml", ARRAYS),
                ("main.st", program.as_str()),
                ("reader.st", reader),
            ];
            let error = Runtime::simulated(&site("arrays-refused", &files, text)).unwrap_err();
            format!("{error:#}")
        };
        assert!(refused("a AT %MW10 : ARRAY[0..3] OF REAL;").contains("does not fit"));
        assert!(refused("a AT %MW65530 : ARRAY[0..9] OF INT;").contains("past the end"));
        assert!(refused("a AT %MX10.0 : ARRAY[0..3] OF INT;").contains("a bit holds a BOOL"));
    }

    #[test]
    fn a_program_sees_the_bytes_of_its_map_as_short_integers() {
        let map = r#"
            [points]
            steps = { address = 40001, type = "uint8", initial = 250 }
            trim = { address = 40002, type = "int8", access = "read-write" }
            sum = { address = 40003, type = "int16" }
        "#;
        // steps is a USINT and goes round at 256, as on a controller; trim is a SINT.
        let program = "PROGRAM Main
            steps := steps + 4;
            sum := trim + USINT_TO_INT(steps);
            END_PROGRAM";
        let text = r#"
            [[devices]]
            name = "plc"
            maps = ["map.toml"]
            programs = ["main.st"]
            scan = "100ms"
        "#;
        let site = site("bytes", &[("map.toml", map), ("main.st", program)], text);
        let mut runtime = Runtime::simulated(&site).unwrap();
        let device = runtime.stations[0].device.clone();
        let holding = Area::HoldingRegister;
        runtime.advance(100.0);
        assert_eq!(device.read(holding, 1, 3), Ok(vec![254, 0, 254]));
        assert_eq!(device.write(holding, 2, &[0xFFFD]), Ok(()));
        runtime.advance(100.0);
        assert_eq!(device.read(holding, 1, 3), Ok(vec![2, 0xFFFD, 0xFFFF]));
    }

    #[test]
    fn a_task_waits_for_the_edge_of_a_point_that_a_master_writes() {
        let program = "PROGRAM Count VAR n : DINT; END_VAR n := n + 1; END_PROGRAM
            CONFIGURATION plant
                TASK OnStart(SINGLE := startCmd, PRIORITY := 1);
                TASK OnWorld(SINGLE := alarm, INTERVAL := T#500ms, PRIORITY := 2);
                TASK Slow(INTERVAL := T#200ms, PRIORITY := 3);
                PROGRAM edges WITH OnStart : Count;
                PROGRAM both WITH OnWorld : Count;
                PROGRAM slow WITH Slow : Count;
            END_CONFIGURATION";
        let map = r#"
            [points]
            startCmd = { address = 17, type = "bool", access = "read-write" }
        "#;
        let text = r#"
            [world]
            programs = ["world.st"]
            scan = "100ms"

            [[devices]]
            name = "plc"
            maps = ["map.toml"]
            programs = ["count.st"]
            scan = "100ms"
        "#;
        let world = "VAR_GLOBAL alarm : BOOL; END_VAR PROGRAM World END_PROGRAM";
        let files = [
            ("count.st", program),
            ("map.toml", map),
            ("world.st", world),
        ];
        let mut runtime = Runtime::simulated(&site("event", &files, text)).unwrap();
        let device = runtime.stations[0].device.clone();
        let counts = |runtime: &Runtime| {
            ["edges.n", "both.n", "slow.n"].map(|name| match runtime.watch(Some(0), name) {
                Some(Value::Int(n)) => n,
                other => panic!("{name}: {other:?}"),
            })
        };
        let start = |on: u16| device.write(Area::Coil, 17, &[on]).unwrap();
        runtime.advance(1000.0);
        assert_eq!(counts(&runtime), [0, 2, 5]);
        start(1);
        runtime.poke(None, "alarm", Value::Bool(true)).unwrap();
        runtime.advance(1000.0);
        assert_eq!(counts(&runtime), [1, 3, 10], "an edge runs a program once");
        start(0);
        runtime.advance(100.0);
        start(1);
        runtime.advance(900.0);
        assert_eq!(counts(&runtime), [2, 3, 15]);
        // A restart forgets what the variable was: it is on, and that is an edge again.
        runtime.restart(0, true);
        runtime.advance(1000.0);
        assert_eq!(counts(&runtime), [1, 1, 5]);
    }

    #[test]
    fn a_task_of_a_higher_priority_interrupts_a_long_program_when_its_time_comes() {
        let program = "VAR_GLOBAL turns, ticks, seen : DINT; END_VAR
            PROGRAM Long VAR i : INT; END_VAR
                FOR i := 1 TO 100 DO turns := turns + 1; END_FOR;
            END_PROGRAM
            PROGRAM Tick
                ticks := ticks + 1;
                IF ticks = 2 THEN seen := turns; END_IF;
                IF ticks = 3 THEN ticks := ticks / 0; END_IF;
            END_PROGRAM
            CONFIGURATION plant
                TASK Slow(INTERVAL := T#2s, PRIORITY := 9);
                TASK Fast(INTERVAL := T#100ms, PRIORITY := 0);
                PROGRAM long WITH Slow : Long;
                PROGRAM tick WITH Fast : Tick;
            END_CONFIGURATION";
        let text = r#"
            [[devices]]
            name = "plc"
            programs = ["tasks.st"]
            on_fault = "continue"
            overrides = { hardware = { bit = "1ms", word = "1ms" } }
        "#;
        let mut runtime =
            Runtime::simulated(&site("interrupts", &[("tasks.st", program)], text)).unwrap();
        runtime.advance(1000.0);
        let int = |name: &str| match runtime.watch(Some(0), name) {
            Some(Value::Int(n)) => n,
            other => panic!("{name}: {other:?}"),
        };
        // The fast task ran in the middle of the long program, a hundred milliseconds of
        // instructions into it, and its fault did not stop the long one.
        assert_eq!(int("turns"), 100);
        assert!((1..100).contains(&int("seen")), "{}", int("seen"));
        assert!(int("ticks") >= 3);
        assert!(
            runtime.stations[0]
                .fault
                .as_deref()
                .is_some_and(|fault| fault.contains("division by zero"))
        );
    }

    #[test]
    fn resources_and_function_blocks_run_at_tasks_of_their_own() {
        let program = "FUNCTION_BLOCK Tally
                VAR_OUTPUT n : INT; END_VAR
                n := n + 1;
            END_FUNCTION_BLOCK
            PROGRAM Main
                VAR own, quick : Tally; END_VAR
                own();
            END_PROGRAM
            CONFIGURATION plant
                RESOURCE left ON PLC
                    TASK Cyclic(INTERVAL := T#500ms, PRIORITY := 2);
                    TASK Fast(INTERVAL := T#100ms, PRIORITY := 1);
                    PROGRAM main WITH Cyclic : Main(quick WITH Fast);
                END_RESOURCE
                RESOURCE right ON PLC
                    TASK Cyclic(INTERVAL := T#250ms, PRIORITY := 2);
                    PROGRAM main WITH Cyclic : Main;
                END_RESOURCE
            END_CONFIGURATION";
        let text = r#"
            [[devices]]
            name = "plc"
            programs = ["tasks.st"]
            scan = "50ms"
        "#;
        let mut runtime =
            Runtime::simulated(&site("resources", &[("tasks.st", program)], text)).unwrap();
        runtime.advance(1000.0);
        let seen = [
            "left.main.own.n",
            "left.main.quick.n",
            "right.main.own.n",
            "right.main.quick.n",
        ]
        .map(|name| runtime.watch(Some(0), name));
        assert_eq!(seen, [2, 10, 4, 0].map(|n| Some(Value::Int(n))));
    }

    #[test]
    fn a_device_reaches_the_members_of_the_worlds_structures_and_blocks_by_name() {
        let world = "TYPE
                Log : STRUCT last : ARRAY[1..2] OF INT; END_STRUCT;
                Pair : STRUCT a : INT; b : REAL; log : Log; END_STRUCT;
            END_TYPE
            VAR_GLOBAL shared : Pair := (a := 5, b := 2.5); beat : TON; END_VAR
            PROGRAM World shared.a := shared.a + 1; beat(IN := TRUE, PT := T#300ms); END_PROGRAM";
        // The device knows nothing of Pair: it names the members.
        let main = "PROGRAM Main VAR seen : INT; done : BOOL; END_VAR
            seen := shared.a; shared.b := 7.5; shared.log.last[2] := 3; done := beat.Q;
            END_PROGRAM";
        let text = r#"
            [world]
            programs = ["world.st"]
            scan = "100ms"

            [[devices]]
            name = "plc"
            programs = ["main.st"]
            scan = "100ms"
        "#;
        let files = [("world.st", world), ("main.st", main)];
        let mut runtime = Runtime::simulated(&site("world-members", &files, text)).unwrap();
        runtime.advance(1000.0);
        match runtime.watch(Some(0), "Main.seen") {
            Some(Value::Int(seen)) => assert!(seen > 5, "{seen}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(runtime.watch(None, "shared.b"), Some(Value::Real(7.5)));
        assert_eq!(
            runtime.watch(None, "shared.log.last[2]"),
            Some(Value::Int(3))
        );
        assert_eq!(runtime.watch(Some(0), "Main.done"), Some(Value::Bool(true)));
    }

    #[test]
    fn a_heartbeat_keeps_its_period_whatever_the_scans_do() {
        let program = "PROGRAM Main VAR beat : HeartbeatCounter; END_VAR beat(); END_PROGRAM";
        let text = r#"
            [[devices]]
            name = "plc"
            programs = ["lib:control", "main.st"]
            scan = "100ms"
            overrides = { timing = { scan_jitter = "7ms" } }
        "#;
        let site = site("heartbeat", &[("main.st", program)], text);
        let mut runtime = Runtime::simulated(&site).unwrap();
        runtime.advance(500_500.0);
        // One a second from the first scan on. A timer restarted at each count is up to a scan
        // late every time: 17 counts short by now.
        assert_eq!(
            runtime.watch(Some(0), "Main.beat.COUNT"),
            Some(Value::Int(500))
        );
    }

    const LIBRARY: &str = r#"
        [[devices]]
        name = "plc"
        programs = ["lib:control", "main.st"]
        scan = "100ms"
    "#;

    fn real(runtime: &Runtime, path: &str) -> f64 {
        match runtime.watch(Some(0), path) {
            Some(Value::Real(value)) => value,
            other => panic!("{path}: {other:?}"),
        }
    }

    fn flag(runtime: &Runtime, path: &str) -> bool {
        match runtime.watch(Some(0), path) {
            Some(Value::Bool(value)) => value,
            other => panic!("{path}: {other:?}"),
        }
    }

    #[test]
    fn a_controller_brings_its_value_to_the_setpoint() {
        // A process that gives 2 units for a unit of the output, 5 s behind.
        let program = "
            PROGRAM Main
            VAR
                sp : LREAL := 50.0;
                manual : BOOL;
                pid : Pid;
                process : FirstOrderLag;
            END_VAR
            pid(SP := sp, PV := process.OUT, KP := 0.4, TI := 5.0, TD := 0.5, MANUAL := manual,
                MANUAL_OUT := 10.0);
            process(IN := pid.OUT * 2.0, TAU := 5.0);
            END_PROGRAM";
        let mut runtime =
            Runtime::simulated(&site("pid", &[("main.st", program)], LIBRARY)).unwrap();
        let close = |runtime: &Runtime, path: &str, wanted: f64| {
            let value = real(runtime, path);
            assert!(
                (value - wanted).abs() < 0.5,
                "{path} is {value}, not {wanted}"
            );
        };
        runtime.advance(60_000.0);
        close(&runtime, "Main.process.OUT", 50.0);
        close(&runtime, "Main.pid.OUT", 25.0);
        assert!(!flag(&runtime, "Main.pid.AT_LIMIT"));

        // A setpoint the process cannot reach: the output stays at its limit, and leaves it as
        // soon as the setpoint is back. An integral that wound up for these two minutes would
        // hold it there for four more.
        runtime
            .poke(Some(0), "Main.sp", Value::Real(500.0))
            .unwrap();
        runtime.advance(120_000.0);
        close(&runtime, "Main.pid.OUT", 100.0);
        close(&runtime, "Main.process.OUT", 200.0);
        assert!(flag(&runtime, "Main.pid.AT_LIMIT"));
        runtime.poke(Some(0), "Main.sp", Value::Real(50.0)).unwrap();
        runtime.advance(60_000.0);
        close(&runtime, "Main.process.OUT", 50.0);

        // By hand, and back: the output goes on from where the hand left it.
        runtime
            .poke(Some(0), "Main.manual", Value::Bool(true))
            .unwrap();
        runtime.advance(60_000.0);
        close(&runtime, "Main.pid.OUT", 10.0);
        close(&runtime, "Main.process.OUT", 20.0);
        runtime
            .poke(Some(0), "Main.manual", Value::Bool(false))
            .unwrap();
        runtime.advance(100.0);
        close(&runtime, "Main.pid.OUT", 10.0);
        runtime.advance(60_000.0);
        close(&runtime, "Main.process.OUT", 50.0);
    }

    #[test]
    fn a_tank_fills_and_drains_between_two_levels() {
        // 6 units a second flow in; the drain takes 16 while it is on.
        let program = "
            PROGRAM Main
            VAR
                inflow : LREAL := 360.0;
                temperature : LREAL := 20.0;
                empty : BOOL;
                tank : Integrator;
                drain : Hysteresis;
                heater : Hysteresis;
            END_VAR
            tank(IN := inflow - SEL(drain.OUT, 0.0, 960.0), GAIN := 1.0 / 60.0, LOW := 0.0,
                 HIGH := 100.0, RESET := empty, INITIAL := 50.0);
            drain(IN := tank.OUT, ON_AT := 80.0, OFF_AT := 20.0);
            heater(IN := temperature, ON_AT := 18.0, OFF_AT := 22.0);
            END_PROGRAM";
        let mut runtime =
            Runtime::simulated(&site("tank", &[("main.st", program)], LIBRARY)).unwrap();
        runtime.advance(100.0);
        assert!((real(&runtime, "Main.tank.OUT") - 50.0).abs() < 1.0);
        let (mut low, mut high, mut turns) = (f64::MAX, f64::MIN, 0);
        let mut draining = false;
        for _ in 0..500 {
            runtime.advance(100.0);
            let level = real(&runtime, "Main.tank.OUT");
            low = low.min(level);
            high = high.max(level);
            if flag(&runtime, "Main.drain.OUT") != draining {
                draining = !draining;
                turns += 1;
            }
        }
        // A scan past each level at the most: 1 unit down, 0.6 up.
        assert!((18.9..=20.0).contains(&low), "{low}");
        assert!((80.0..=80.7).contains(&high), "{high}");
        // 5 s up to 80 at first, then 6 s down and 10 s up, time after time: in 50 s the drain
        // goes on three times and off three times.
        assert_eq!(turns, 6);

        // The limits hold, and a reset takes the value back.
        runtime
            .poke(Some(0), "Main.inflow", Value::Real(-60_000.0))
            .unwrap();
        runtime.advance(1_000.0);
        assert_eq!(real(&runtime, "Main.tank.OUT"), 0.0);
        runtime
            .poke(Some(0), "Main.empty", Value::Bool(true))
            .unwrap();
        runtime.advance(100.0);
        assert_eq!(real(&runtime, "Main.tank.OUT"), 50.0);

        // On while it is cold: between the two values the heater stays as it was.
        let mut heater = |temperature: f64| {
            runtime
                .poke(Some(0), "Main.temperature", Value::Real(temperature))
                .unwrap();
            runtime.advance(100.0);
            flag(&runtime, "Main.heater.OUT")
        };
        assert!(!heater(20.0));
        assert!(heater(17.5));
        assert!(heater(20.0));
        assert!(!heater(22.0));
        assert!(!heater(20.0));
    }
}
