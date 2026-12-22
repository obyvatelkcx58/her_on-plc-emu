use std::sync::{MutexGuard, atomic::Ordering};

use crate::{
    codec::{self, DataType, Scalar},
    device::{Device, Refusal, State, TagId, put, take},
    map::Area,
    memory::Memory,
    vendor::{PartialValue, RangeWrite, ReadOnlyWrite, UnmappedRead, UnmappedWrite},
};

impl Device {
    pub(super) fn lock(&self) -> MutexGuard<'_, State> {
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
}
