use crate::{
    codec::{self, ByteOrder, DataType, Scalar},
    map::{
        BitField, Dim, MapError, Point, RawAlarm, RawBitSpec, RawBits, RawDims, RawInitial,
        RawPoint, TypeName, parse_address,
    },
};

pub(super) fn point(place: &str, name: String, raw: RawPoint, base: u8) -> Result<Point, MapError> {
    let (area, register) = match (raw.address, raw.area, raw.register) {
        (Some(address), None, None) => parse_address(address, base)
            .map_err(|e| MapError::new(format!("{place} address"), e))?,
        (None, Some(area), Some(register)) => (area, register),
        _ => {
            return Err(MapError::new(
                place,
                "give either address (40120), or area and register (\"holding-register\", 120)",
            ));
        }
    };
    let data_type = match (raw.data_type, raw.length) {
        (TypeName::String, Some(length @ 1..)) => DataType::String(length.div_ceil(2)),
        (TypeName::String, _) => {
            return Err(MapError::new(
                place,
                "a string needs its length: how many characters it holds, two a register",
            ));
        }
        (_, Some(_)) => {
            return Err(MapError::new(
                format!("{place} length"),
                "is the length of a string, and the type is not string",
            ));
        }
        (TypeName::Bool, None) => DataType::Bool,
        (TypeName::Int8, None) => DataType::Int8,
        (TypeName::Uint8, None) => DataType::Uint8,
        (TypeName::Int16, None) => DataType::Int16,
        (TypeName::Uint16, None) => DataType::Uint16,
        (TypeName::Int32, None) => DataType::Int32,
        (TypeName::Uint32, None) => DataType::Uint32,
        (TypeName::Float32, None) => DataType::Float32,
        (TypeName::Int64, None) => DataType::Int64,
        (TypeName::Uint64, None) => DataType::Uint64,
        (TypeName::Float64, None) => DataType::Float64,
    };
    let text = matches!(data_type, DataType::String(_));
    if area.is_bits() && data_type != DataType::Bool {
        return Err(MapError::new(
            format!("{place} type"),
            format!("a {area} holds one bit: the type must be bool"),
        ));
    }
    if (text || data_type == DataType::Bool) && (raw.scale.is_some() || raw.offset.is_some()) {
        return Err(MapError::new(
            place,
            format!("a {} cannot be scaled", data_type.name()),
        ));
    }
    if text
        && (raw.min.is_some()
            || raw.max.is_some()
            || raw.alarm.as_ref().is_some_and(RawAlarm::is_alarm))
    {
        return Err(MapError::new(place, "a string has no min, max or alarm"));
    }
    if u32::from(register) + u32::from(data_type.registers()) > 0x1_0000 {
        return Err(MapError::new(
            place,
            "the value does not end below register 65536",
        ));
    }
    if let (Some(min), Some(max)) = (raw.min, raw.max)
        && min > max
    {
        return Err(MapError::new(
            place,
            format!("min {min} is above max {max}"),
        ));
    }
    let scale = raw.scale.unwrap_or(1.0);
    if scale == 0.0 || !scale.is_finite() {
        return Err(MapError::new(
            format!("{place} scale"),
            "must be a finite number other than 0",
        ));
    }
    let access = raw.access.unwrap_or_default();
    if access.writable() && !area.writable() {
        return Err(MapError::new(
            format!("{place} access"),
            format!("a {area} cannot be written: only coils and holding registers can"),
        ));
    }
    let dims = match raw.count {
        Some(count) => dimensions(place, count.each(), raw.stride, register, data_type)?,
        None if raw.stride.is_some() || raw.first.is_some() => {
            return Err(MapError::new(
                place,
                "stride and first are of an array: give its count",
            ));
        }
        None => Vec::new(),
    };
    let mut point = Point {
        name,
        area,
        register,
        data_type,
        byte_order: raw.byte_order,
        scale,
        offset: raw.offset.unwrap_or(0.0),
        unit: raw.unit.filter(|u| !u.is_empty()),
        description: raw.description.filter(|d| !d.is_empty()),
        access,
        min: raw.min,
        max: raw.max,
        alarm: raw.alarm.is_some_and(|a| a.is_alarm()),
        initial: None,
        retain: raw.retain.unwrap_or(false),
        dims,
        first: raw.first.unwrap_or(1),
    };
    if let Some(initial) = raw.initial {
        let place = format!("{place} initial");
        point.initial = Some(starting_value(&place, initial, &point, raw.length)?);
    }
    Ok(point)
}

/// The dimensions of an array of `counts` values of `data_type` from `register`: `strides` apart,
/// or packed. Its values must lie in the area, and apart from each other.
fn dimensions(
    place: &str,
    counts: Vec<u32>,
    strides: Option<RawDims>,
    register: u16,
    data_type: DataType,
) -> Result<Vec<Dim>, MapError> {
    let registers = u64::from(data_type.registers());
    let at = |key: &str| format!("{place} {key}");
    if counts.is_empty() || counts.contains(&0) {
        return Err(MapError::new(
            at("count"),
            "is how many values the array has along each dimension: 1 or more",
        ));
    }
    let total: u64 = counts.iter().map(|count| u64::from(*count)).product();
    if total * registers > 0x1_0000 {
        return Err(MapError::new(
            at("count"),
            format!("{total} values of {registers} register(s) do not fit an area"),
        ));
    }
    let strides = match strides {
        Some(strides) => strides.each(),
        // Packed: the values of the last dimension one after another, and each outer dimension
        // as far apart as what it holds is long.
        None => {
            let mut strides = vec![registers as u32; counts.len()];
            for dim in (0..counts.len() - 1).rev() {
                strides[dim] = strides[dim + 1] * counts[dim + 1];
            }
            strides
        }
    };
    if strides.len() != counts.len() || strides.contains(&0) {
        return Err(MapError::new(
            at("stride"),
            format!(
                "is how many registers lie from one value to the next: {} number(s), 1 or more",
                counts.len()
            ),
        ));
    }
    let span: u64 = counts
        .iter()
        .zip(&strides)
        .map(|(count, stride)| u64::from(count - 1) * u64::from(*stride))
        .sum();
    if u64::from(register) + span + registers > 0x1_0000 {
        return Err(MapError::new(
            place,
            "the array does not end below register 65536",
        ));
    }
    let dims: Vec<Dim> = counts
        .iter()
        .zip(&strides)
        .map(|(&count, &stride)| Dim {
            count,
            // What lies along a dimension of one value is never stepped over.
            stride: if count == 1 { 1 } else { stride },
        })
        .collect();
    let mut starts: Vec<u64> = vec![0];
    for dim in &dims {
        starts = starts
            .iter()
            .flat_map(|start| {
                (0..u64::from(dim.count)).map(move |n| start + n * u64::from(dim.stride))
            })
            .collect();
    }
    starts.sort_unstable();
    if starts.windows(2).any(|pair| pair[1] - pair[0] < registers) {
        return Err(MapError::new(
            at("stride"),
            format!("the values overlap: each takes {registers} register(s)"),
        ));
    }
    Ok(dims)
}

/// What `point` holds at start, as `raw` says: text for a string, which must fit its `length`;
/// a number for any other type, within its min and max and the range of its type.
fn starting_value(
    place: &str,
    raw: RawInitial,
    point: &Point,
    length: Option<u16>,
) -> Result<Scalar, MapError> {
    let value = match (raw, point.data_type) {
        (RawInitial::Text(text), DataType::String(_)) => {
            let length = length.unwrap_or_default();
            if text.len() > usize::from(length) {
                return Err(MapError::new(
                    place,
                    format!("{text:?} is longer than the {length} characters of the string"),
                ));
            }
            return Ok(Scalar::Text(text));
        }
        (RawInitial::Text(text), other) => {
            return Err(MapError::new(
                place,
                format!("{text:?} is text, and a {} holds a number", other.name()),
            ));
        }
        (_, DataType::String(_)) => {
            return Err(MapError::new(place, "a string holds text, in quotes"));
        }
        (RawInitial::Flag(flag), _) => f64::from(u8::from(flag)),
        (RawInitial::Number(x), _) => x,
    };
    if let Some(min) = point.min.filter(|min| value < *min) {
        return Err(MapError::new(place, format!("{value} is below min {min}")));
    }
    if let Some(max) = point.max.filter(|max| value > *max) {
        return Err(MapError::new(place, format!("{value} is above max {max}")));
    }
    if point.data_type.is_integer() {
        let raw = ((value - point.offset) / point.scale).round();
        let order = ByteOrder::ABCD;
        let held = codec::decode(
            point.data_type,
            order,
            &codec::encode(point.data_type, order, raw),
        );
        if held != raw {
            return Err(MapError::new(
                place,
                format!("{value} does not fit a {}", point.data_type.name()),
            ));
        }
    }
    Ok(Scalar::Number(value))
}

pub(super) fn bit_field(
    place: &str,
    name: String,
    raw: RawBits,
    points: &[Point],
) -> Result<BitField, MapError> {
    let source = points
        .iter()
        .find(|p| p.name == raw.source)
        .ok_or_else(|| {
            MapError::new(
                format!("{place} source"),
                format!("no point {}", raw.source),
            )
        })?;
    if !source.data_type.is_integer() {
        return Err(MapError::new(
            format!("{place} source"),
            format!(
                "{} is a {}, not an integer",
                source.name,
                source.data_type.name()
            ),
        ));
    }
    let (first_bit, last_bit) = match raw.bits {
        RawBitSpec::One(bit) => (bit, bit),
        RawBitSpec::Range(range) => {
            let parse = |text: &str| text.trim().parse::<u8>().ok();
            let (first, last) = match range.split_once('-') {
                Some((first, last)) => (parse(first), parse(last)),
                None => (parse(&range), parse(&range)),
            };
            first.zip(last).ok_or_else(|| {
                MapError::new(
                    format!("{place} bits"),
                    "is one bit, 3, or a range, \"6-7\"",
                )
            })?
        }
    };
    let width = source.data_type.bits();
    if first_bit > last_bit || u16::from(last_bit) >= width || last_bit - first_bit >= 32 {
        return Err(MapError::new(
            format!("{place} bits"),
            format!("{first_bit}-{last_bit} is not a range of at most 32 bits within {width}"),
        ));
    }
    Ok(BitField {
        name,
        source: raw.source,
        first_bit,
        last_bit,
        labels: raw.labels,
        description: raw.description.filter(|d| !d.is_empty()),
        alarm: raw.alarm.is_some_and(|a| a.is_alarm()),
    })
}
