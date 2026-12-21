//! A device's memory: the four Modbus areas.
//!
//! What the register map covers is held densely; a write a vendor accepts outside the map
//! is kept too, so that it reads back. Two areas can be one memory, as on controllers where
//! functions 3 and 4 read the same words.

use std::collections::HashMap;

use crate::map::Area;

/// One area: cells of 16 bits (a bit area holds 0 or 1 in each).
#[derive(Debug, Clone, Default)]
struct Space {
    first: u16,
    cells: Vec<u16>,
    mapped: Vec<bool>,
    stray: HashMap<u16, u16>,
}

impl Space {
    fn index(&self, address: u16) -> Option<usize> {
        let index = usize::from(address.checked_sub(self.first)?);
        (index < self.cells.len()).then_some(index)
    }

    fn mapped(&self, address: u16) -> bool {
        self.index(address).is_some_and(|i| self.mapped[i])
    }

    fn get(&self, address: u16) -> u16 {
        match self.index(address) {
            Some(index) => self.cells[index],
            None => self.stray.get(&address).copied().unwrap_or(0),
        }
    }

    /// Puts `value` at `address`, and says whether it is another one than before.
    fn set(&mut self, address: u16, value: u16) -> bool {
        let before = match self.index(address) {
            Some(index) => std::mem::replace(&mut self.cells[index], value),
            None => self.stray.insert(address, value).unwrap_or(0),
        };
        before != value
    }
}

/// The memory of one device.
#[derive(Debug, Clone)]
pub struct Memory {
    spaces: [Space; 4],
    /// Which space holds each area: its own, or another's when two areas are one memory.
    held_by: [usize; 4],
    changes: u64,
}

impl Memory {
    /// A memory whose map covers `extents`, each an area, a first address and a count.
    /// `shared_registers`: input registers are the holding registers; `shared_bits`: discrete
    /// inputs are the coils.
    pub fn new(extents: &[(Area, u16, u16)], shared_registers: bool, shared_bits: bool) -> Memory {
        let mut held_by = [0, 1, 2, 3];
        if shared_registers {
            held_by[Area::InputRegister.index()] = Area::HoldingRegister.index();
        }
        if shared_bits {
            held_by[Area::DiscreteInput.index()] = Area::Coil.index();
        }
        let mut spaces: [Space; 4] = Default::default();
        for (space, slot) in spaces.iter_mut().enumerate() {
            let runs: Vec<(u32, u32)> = extents
                .iter()
                .filter(|(area, _, count)| held_by[area.index()] == space && *count > 0)
                .map(|(_, first, count)| (u32::from(*first), u32::from(*first) + u32::from(*count)))
                .collect();
            let (Some(first), Some(end)) = (
                runs.iter().map(|r| r.0).min(),
                runs.iter().map(|r| r.1).max(),
            ) else {
                continue;
            };
            let end = end.min(0x1_0000);
            let length = (end - first) as usize;
            slot.first = first as u16;
            slot.cells = vec![0; length];
            slot.mapped = vec![false; length];
            for (from, to) in runs {
                for address in from..to.min(end) {
                    slot.mapped[(address - first) as usize] = true;
                }
            }
        }
        Memory {
            spaces,
            held_by,
            changes: 0,
        }
    }

    /// How many times a cell has changed: as long as it is the same, so are the cells.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    fn space(&self, area: Area) -> &Space {
        &self.spaces[self.held_by[area.index()]]
    }

    /// Whether the map covers `address` of `area`.
    pub fn mapped(&self, area: Area, address: u16) -> bool {
        self.space(area).mapped(address)
    }

    /// The cell at `address` of `area`: 0 if nothing was ever put there.
    pub fn get(&self, area: Area, address: u16) -> u16 {
        self.space(area).get(address)
    }

    /// Puts `value` at `address` of `area`.
    pub fn set(&mut self, area: Area, address: u16, value: u16) {
        let value = if area.is_bits() {
            u16::from(value != 0)
        } else {
            value
        };
        let changed = self.spaces[self.held_by[area.index()]].set(address, value);
        self.changes += u64::from(changed);
    }

    /// `count` cells from `address`; what lies past the end of the area reads 0.
    pub fn read(&self, area: Area, address: u16, count: u16) -> Vec<u16> {
        (0..u32::from(count))
            .map(|offset| match u16::try_from(u32::from(address) + offset) {
                Ok(at) => self.get(area, at),
                Err(_) => 0,
            })
            .collect()
    }

    /// Puts `values` from `address` on; what lies past the end of the area is dropped.
    pub fn write(&mut self, area: Area, address: u16, values: &[u16]) {
        for (offset, value) in values.iter().enumerate() {
            if let Ok(at) = u16::try_from(u32::from(address) + offset as u32) {
                self.set(area, at, *value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_and_stray() {
        let mut memory = Memory::new(
            &[
                (Area::HoldingRegister, 100, 4),
                (Area::HoldingRegister, 120, 2),
            ],
            false,
            false,
        );
        assert!(memory.mapped(Area::HoldingRegister, 103));
        assert!(!memory.mapped(Area::HoldingRegister, 104));
        assert!(memory.mapped(Area::HoldingRegister, 121));
        assert!(!memory.mapped(Area::InputRegister, 100));
        memory.write(Area::HoldingRegister, 102, &[7, 8, 9]);
        assert_eq!(memory.read(Area::HoldingRegister, 101, 5), [0, 7, 8, 9, 0]);
        // Outside the map: kept all the same.
        memory.set(Area::HoldingRegister, 9000, 42);
        assert_eq!(memory.get(Area::HoldingRegister, 9000), 42);
        assert_eq!(memory.get(Area::InputRegister, 9000), 0);
        // The last register of the area.
        memory.write(Area::HoldingRegister, 65535, &[1, 2]);
        assert_eq!(memory.read(Area::HoldingRegister, 65535, 2), [1, 0]);
    }

    #[test]
    fn counts_what_changes() {
        let mut memory = Memory::new(&[(Area::HoldingRegister, 100, 4)], true, false);
        memory.write(Area::HoldingRegister, 100, &[7, 0, 9]);
        assert_eq!(memory.changes(), 2);
        memory.write(Area::InputRegister, 100, &[7, 0, 9]);
        memory.set(Area::HoldingRegister, 9000, 0);
        assert_eq!(memory.changes(), 2);
        memory.set(Area::InputRegister, 102, 8);
        memory.set(Area::HoldingRegister, 9000, 42);
        memory.set(Area::Coil, 3, 0xFF00);
        memory.set(Area::Coil, 3, 1);
        assert_eq!(memory.changes(), 5);
    }

    #[test]
    fn shared_areas() {
        let mut memory = Memory::new(
            &[(Area::InputRegister, 10, 2), (Area::Coil, 0, 8)],
            true,
            true,
        );
        memory.set(Area::HoldingRegister, 10, 5);
        assert_eq!(memory.get(Area::InputRegister, 10), 5);
        assert!(memory.mapped(Area::HoldingRegister, 11));
        memory.set(Area::Coil, 3, 0xFF00);
        assert_eq!(memory.get(Area::DiscreteInput, 3), 1);
    }
}
