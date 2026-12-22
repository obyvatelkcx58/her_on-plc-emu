use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use crate::map::{Area, MapError, Point, RawMap, RegisterMap, bit_field, point};

impl RegisterMap {
    /// Reads and checks the register map in `path`.
    pub fn load(path: &Path) -> Result<RegisterMap, MapError> {
        let place = path.display().to_string();
        let text = std::fs::read_to_string(path)
            .map_err(|error| MapError::new(&place, error.to_string()))?;
        let stem = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        RegisterMap::parse(&text, &place, &stem)
    }

    /// Reads and checks a register map; `place` names it in errors, `default_name` names it if
    /// its `[map]` does not.
    pub fn parse(text: &str, place: &str, default_name: &str) -> Result<RegisterMap, MapError> {
        let raw: RawMap =
            toml::from_str(text).map_err(|error| MapError::new(place, error.to_string()))?;
        // Where each unknown key is: a key a whole map uses is one note, not one a value.
        let mut unknown: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut note = |at: &str, extra: &BTreeMap<String, toml::Value>| {
            for key in extra
                .keys()
                .filter(|key| !IGNORED_KEYS.contains(&key.as_str()))
            {
                unknown.entry(key.clone()).or_default().push(at.to_owned());
            }
        };
        note(place, &raw.extra);
        let header = raw.map.unwrap_or_default();
        note(&format!("{place} [map]"), &header.extra);
        let base = header.address_base.unwrap_or(0);
        if base > 1 {
            return Err(MapError::new(
                format!("{place} [map] address_base"),
                "must be 0 or 1",
            ));
        }
        if raw.points.is_empty() {
            return Err(MapError::new(place, "no [points]"));
        }
        let mut points = Vec::with_capacity(raw.points.len());
        for (name, data) in raw.points {
            let at = format!("{place} [points] {name}");
            note(&at, &data.extra);
            points.push(point(&at, name, data, base)?);
        }
        let mut bits = Vec::with_capacity(raw.bits.len());
        for (name, data) in raw.bits {
            let at = format!("{place} [bits] {name}");
            note(&at, &data.extra);
            bits.push(bit_field(&at, name, data, &points)?);
        }
        let mut names = BTreeSet::new();
        for name in points
            .iter()
            .map(|p| &p.name)
            .chain(bits.iter().map(|b| &b.name))
        {
            if !names.insert(name) {
                return Err(MapError::new(
                    place,
                    format!("the name {name} is used more than once"),
                ));
            }
        }
        points.sort_by_key(|p| (p.area, p.register));
        Ok(RegisterMap {
            name: header.name.unwrap_or_else(|| default_name.to_owned()),
            description: header.description.unwrap_or_default(),
            byte_order: header.byte_order,
            points,
            bits,
            notes: notes(&unknown),
            unknown,
        })
    }

    /// Takes `keys` in silence: keys the file carries for another program that reads it too.
    pub fn allow(&mut self, keys: &[String]) {
        self.unknown.retain(|key, _| !keys.contains(key));
        self.notes = notes(&self.unknown);
    }

    /// The point named `name`.
    pub fn point(&self, name: &str) -> Option<&Point> {
        self.points.iter().find(|p| p.name == name)
    }
}

/// One note an unknown key, with the first place it is at.
fn notes(unknown: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    unknown
        .iter()
        .filter_map(|(key, places)| {
            let first = places.first()?;
            Some(match places.len() {
                1 => format!("{first}: unknown key {key:?}, not used"),
                n => format!("{first} and {} more: unknown key {key:?}, not used", n - 1),
            })
        })
        .collect()
}

/// Keys a client of the device reads in the same file, which mean nothing to an emulator.
const IGNORED_KEYS: [&str; 2] = ["deadband", "refresh"];

/// The area and zero-based register of a Modicon address: 40120 is holding register 120 when
/// `base` is 0 and 119 when it is 1; 410000 is holding register 10000; 17 is coil 17.
pub fn parse_address(address: u32, base: u8) -> Result<(Area, u16), String> {
    let digits = address.to_string();
    let (area, index) = match digits.len() {
        1..=4 => (Area::Coil, address),
        5 | 6 => {
            let area = match &digits[..1] {
                "1" => Area::DiscreteInput,
                "3" => Area::InputRegister,
                "4" => Area::HoldingRegister,
                other => return Err(format!("{address}: there is no area {other}xxxx")),
            };
            let index = digits[1..].parse::<u32>().map_err(|e| e.to_string())?;
            (area, index)
        }
        _ => {
            return Err(format!(
                "{address} is not an address such as 40120, 30001 or 17"
            ));
        }
    };
    let register = i64::from(index) - i64::from(base);
    let register = u16::try_from(register).map_err(|_| format!("{address} is out of range"))?;
    Ok((area, register))
}
