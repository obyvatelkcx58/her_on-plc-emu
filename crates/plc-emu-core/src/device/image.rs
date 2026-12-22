use std::sync::MutexGuard;

use crate::{
    codec::{self, DataType, Scalar},
    device::{Device, State, Tag, TagId, TagValue},
    map::Area,
    memory::Memory,
};

impl Device {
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
pub(super) fn take(tag: &Tag, memory: &Memory) -> f64 {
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
pub(super) fn put(tag: &Tag, memory: &mut Memory, value: f64) {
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
pub(super) fn store(tag: &Tag, memory: &mut Memory, value: &Scalar) {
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
