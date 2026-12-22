use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, atomic::AtomicBool},
};

use crate::{
    device::{Comm, Device, OVERLAP_NOTES, State, Stats, Tag, TagArray, TagId, store},
    events::EventLog,
    map::{Access, Area, RegisterMap},
    memory::Memory,
    vendor::Vendor,
};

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
}
