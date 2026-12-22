use plc_emu_core::{DataType, Image, Scalar, Tag, TagId};
use plc_emu_st::{Type, Value};

/// The program type of a value of a map.
pub(super) fn tag_type(tag: &Tag) -> Type {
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

pub(super) fn to_value(ty: &Type, x: f64) -> Value {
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

pub(super) fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or(0.0)
}

/// Where `path` leads in an array of dimensions `dims`: the place of its first element, the
/// elements counted in their order from 0, and the dimensions left under it.
pub(super) fn descend<'d>(dims: &'d [usize], path: &[usize]) -> (usize, &'d [usize]) {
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
pub(super) fn gather(dims: &[usize], at: usize, element: &mut dyn FnMut(usize) -> Value) -> Value {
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
pub(super) fn scatter(
    dims: &[usize],
    at: usize,
    value: Value,
    element: &mut dyn FnMut(usize, Value),
) {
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
pub(super) fn tag_value(image: &Image<'_>, tag: TagId, ty: &Type) -> Value {
    match image.scalar(tag) {
        Scalar::Number(x) => to_value(ty, x),
        Scalar::Text(text) => Value::Str(text),
    }
}

pub(super) fn set_tag(image: &mut Image<'_>, tag: TagId, value: Value) {
    match value {
        // A program assigns a STRING only to a string: the types are checked.
        Value::Str(text) => {
            let _ = image.set_scalar(tag, &Scalar::Text(text));
        }
        other => image.set(tag, number(&other)),
    }
}
