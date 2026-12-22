use std::{collections::HashMap, sync::Arc};

use anyhow::Result;
use plc_emu_core::{Device, TagArray, TagId, vendor::DirectAddress};
use plc_emu_st::{Direct, Machine, Resolver, Type, Value};

use crate::{
    runtime::{Binding, direct_type, tag_type},
    site::fold,
};

/// The devices' names and values, for programs to find.
#[derive(Debug)]
pub(super) struct Directory {
    pub(super) devices: Vec<Arc<Device>>,
    by_name: HashMap<String, usize>,
    tags: Vec<HashMap<String, TagId>>,
    arrays: Vec<HashMap<String, TagArray>>,
}

impl Directory {
    pub(super) fn new(devices: Vec<Arc<Device>>) -> Directory {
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
pub(super) struct Names<'a> {
    pub(super) me: Option<usize>,
    pub(super) directory: &'a Directory,
    pub(super) world: Option<&'a Machine>,
    pub(super) consts: Vec<(String, Value)>,
    pub(super) bindings: Vec<Binding>,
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
