use std::path::Path;

use crate::vendor::{DirectAddress, Located, Vendor};

macro_rules! builtin {
    ($($name:literal),* $(,)?) => {
        /// The built-in vendors, by name, with their TOML.
        const BUILTIN: &[(&str, &str)] = &[
            $(($name, include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../vendors/", $name, ".toml"))),)*
        ];
    };
}

builtin!(
    "generic",
    "schneider-modicon",
    "rockwell-logix",
    "ge-fanuc",
    "siemens-s7",
    "beckhoff-twincat",
    "advantech-adam",
    "codesys",
    "openplc",
);

/// Other names the built-in vendors answer to: the maker alone, or the family alone.
const ALIASES: &[(&str, &str)] = &[
    ("schneider", "schneider-modicon"),
    ("schneider-electric", "schneider-modicon"),
    ("modicon", "schneider-modicon"),
    ("rockwell", "rockwell-logix"),
    ("allen-bradley", "rockwell-logix"),
    ("logix", "rockwell-logix"),
    ("ge", "ge-fanuc"),
    ("gefanuc", "ge-fanuc"),
    ("emerson", "ge-fanuc"),
    ("pacsystems", "ge-fanuc"),
    ("siemens", "siemens-s7"),
    ("s7", "siemens-s7"),
    ("beckhoff", "beckhoff-twincat"),
    ("twincat", "beckhoff-twincat"),
    ("advantech", "advantech-adam"),
    ("adam", "advantech-adam"),
];

impl Vendor {
    /// The names of the built-in vendors.
    pub fn builtins() -> Vec<&'static str> {
        BUILTIN.iter().map(|(name, _)| *name).collect()
    }

    /// The other names the built-in vendor `name` answers to.
    pub fn aliases(name: &str) -> Vec<&'static str> {
        ALIASES
            .iter()
            .filter(|(_, of)| *of == name)
            .map(|(alias, _)| *alias)
            .collect()
    }

    /// The built-in vendor named `name`, or known by that other name: `schneider` is
    /// `schneider-modicon`.
    pub fn builtin(name: &str) -> Option<Vendor> {
        let folded = name.to_lowercase().replace([' ', '_'], "-");
        let name = ALIASES
            .iter()
            .find(|(alias, _)| *alias == folded)
            .map_or(folded.as_str(), |(_, of)| *of);
        let (_, text) = BUILTIN.iter().find(|(n, _)| *n == name)?;
        Some(Vendor::parse(text).unwrap_or_else(|e| panic!("vendors/{name}.toml: {e}")))
    }

    /// The vendor a TOML text describes.
    pub fn parse(text: &str) -> Result<Vendor, String> {
        let vendor: Vendor = toml::from_str(text).map_err(|e| e.to_string())?;
        vendor.check()?;
        Ok(vendor)
    }

    /// The vendor `name` says: a built-in one, or the file at that path, relative to
    /// `base`.
    pub fn named(name: &str, base: &Path) -> Result<Vendor, String> {
        if let Some(vendor) = Vendor::builtin(name) {
            return Ok(vendor);
        }
        let path = base.join(name);
        let text = std::fs::read_to_string(&path).map_err(|e| {
            format!(
                "{name} is not a built-in vendor ({}) and {}: {e}",
                Vendor::builtins().join(", "),
                path.display()
            )
        })?;
        Vendor::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn check(&self) -> Result<(), String> {
        for (prefix, rule) in &self.iec {
            let valid = prefix.len() >= 2
                && prefix.starts_with('%')
                && matches!(&prefix[1..2], "I" | "Q" | "M")
                && matches!(&prefix[2..], "" | "X" | "B" | "W" | "D" | "L");
            if !valid {
                return Err(format!(
                    "[iec] {prefix:?} is not a prefix such as %MW, %QX or %M"
                ));
            }
            if rule.step == 0 || rule.bits_per_index == 0 {
                return Err(format!(
                    "[iec] {prefix}: step and bits_per_index are at least 1"
                ));
            }
            if rule.levels.is_empty() {
                return Err(format!("[iec] {prefix}: an address has one level at least"));
            }
        }
        Ok(())
    }

    /// Whether the device answers function code `function`.
    pub fn supports(&self, function: u8) -> bool {
        self.functions.contains(&function)
    }

    /// Where the direct address `address` is in this family's memory.
    pub fn locate(&self, address: &DirectAddress) -> Result<Located, String> {
        let exact = match address.size {
            Some(size) => format!("%{}{size}", address.location),
            None => format!("%{}", address.location),
        };
        let rule = self
            .iec
            .get(&exact)
            .or_else(|| match address.size {
                // No size letter means a bit: %M5 is %MX5 where the family has no %M of its own.
                None => self.iec.get(&format!("%{}X", address.location)),
                Some(_) => None,
            })
            .ok_or_else(|| {
                format!(
                    "{address}: the {} vendor has no {exact} addresses",
                    self.name
                )
            })?;
        let out_of_range = || format!("{address} is past the end of the area");
        let levels = rule.levels.len();
        let (numbers, bit) = match address.numbers.len() {
            count if count == levels => (&address.numbers[..], None),
            count if count == levels + 1 => {
                (&address.numbers[..levels], Some(address.numbers[levels]))
            }
            _ => {
                return Err(format!(
                    "{address}: an {exact} address of the {} vendor has {levels} number(s), and \
                     one more for a bit",
                    self.name
                ));
            }
        };
        let index: u64 = { numbers.iter().zip(&rule.levels) }
            .map(|(number, worth)| u64::from(*number) * u64::from(*worth))
            .fold(0, u64::saturating_add);
        if rule.area.is_bits() {
            if !matches!(address.size, None | Some('X')) {
                return Err(format!("{address}: {exact} is a bit area"));
            }
            let bit = bit.unwrap_or(0);
            if bit >= rule.bits_per_index {
                return Err(format!(
                    "{address}: a {exact} index holds {} bits",
                    rule.bits_per_index
                ));
            }
            let cell = index
                .saturating_mul(rule.bits_per_index.into())
                .saturating_add((rule.base + bit).into());
            return Ok(Located {
                area: rule.area,
                register: u16::try_from(cell).map_err(|_| out_of_range())?,
                words: 1,
                bit: None,
            });
        }
        let words: u16 = match address.size {
            None | Some('X') | Some('W') => 1,
            Some('D') => 2,
            Some('L') => 4,
            _ => return Err(format!("{address}: byte addresses are not supported")),
        };
        let bit = match (address.size, bit) {
            (None | Some('X'), bit) => Some(bit.unwrap_or(0)),
            (Some('W'), bit) => bit,
            (_, Some(_)) => return Err(format!("{address}: only a word has bits")),
            (_, None) => None,
        };
        if bit.is_some_and(|b| b > 15) {
            return Err(format!("{address}: a word has bits 0 to 15"));
        }
        let register = index
            .saturating_mul(rule.step.into())
            .saturating_add(rule.base.into());
        if register.saturating_add(words.into()) > 0x1_0000 {
            return Err(out_of_range());
        }
        Ok(Located {
            area: rule.area,
            register: register as u16,
            words,
            bit: bit.map(|bit| bit as u8),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{codec::ByteOrder, map::Area};

    fn address(location: char, size: Option<char>, index: u32, bit: Option<u32>) -> DirectAddress {
        DirectAddress {
            location,
            size,
            numbers: std::iter::once(index).chain(bit).collect(),
        }
    }

    #[test]
    fn builtins_parse() {
        for name in Vendor::builtins() {
            let vendor = Vendor::builtin(name).unwrap();
            assert_eq!(vendor.name, name);
            assert!(!vendor.description.is_empty(), "{name} says what it is");
        }
        // The generic file is the default, spelled out.
        assert_eq!(Vendor::builtin("generic").unwrap(), Vendor::default());
    }

    #[test]
    fn unknown_keys_are_refused() {
        assert!(Vendor::parse("nmae = \"x\"").is_err());
        assert!(Vendor::parse("[addressing]\nunmapped_read = \"sometimes\"").is_err());
        assert!(Vendor::parse("[iec.\"%ZZ\"]\narea = \"coil\"").is_err());
    }

    #[test]
    fn generic_addresses() {
        let p = Vendor::default();
        let at = |a| p.locate(&a).unwrap();
        assert_eq!(
            at(address('M', Some('W'), 100, None)),
            Located {
                area: Area::HoldingRegister,
                register: 100,
                words: 1,
                bit: None
            }
        );
        assert_eq!(at(address('M', Some('D'), 100, None)).register, 200);
        assert_eq!(at(address('M', Some('D'), 100, None)).words, 2);
        assert_eq!(at(address('M', Some('L'), 2, None)).register, 8);
        // A bit of a word, and a bit of the bit area.
        assert_eq!(at(address('M', Some('X'), 7, Some(3))).bit, Some(3));
        assert_eq!(at(address('M', Some('W'), 7, Some(15))).bit, Some(15));
        assert_eq!(
            at(address('M', None, 5, None)),
            Located {
                area: Area::Coil,
                register: 5,
                words: 1,
                bit: None
            }
        );
        assert_eq!(at(address('Q', Some('X'), 2, Some(3))).register, 19);
        assert_eq!(
            at(address('I', Some('X'), 0, Some(7))).area,
            Area::DiscreteInput
        );
        assert_eq!(
            at(address('I', Some('W'), 9, None)).area,
            Area::InputRegister
        );
        assert!(p.locate(&address('Q', Some('X'), 2, Some(8))).is_err());
        assert!(p.locate(&address('M', Some('B'), 2, None)).is_err());
        assert!(p.locate(&address('M', Some('D'), 40000, None)).is_err());
    }

    #[test]
    fn addresses_of_several_numbers() {
        let text = |levels| format!("[iec.\"%IW\"]\narea = \"input\"\nlevels = {levels}");
        let racks = Vendor::parse(&text("[64, 1]")).unwrap();
        let at = |numbers: &[u32]| {
            racks.locate(&DirectAddress {
                location: 'I',
                size: Some('W'),
                numbers: numbers.to_vec(),
            })
        };
        let located = at(&[2, 5]).unwrap();
        assert_eq!((located.register, located.bit), (133, None));
        let located = at(&[2, 5, 7]).unwrap();
        assert_eq!((located.register, located.bit), (133, Some(7)));
        assert!(at(&[2]).is_err() && at(&[2, 5, 7, 1]).is_err());
        assert!(at(&[1024, 0]).is_err() && at(&[u32::MAX, u32::MAX]).is_err());
        assert!(Vendor::parse(&text("[]")).is_err());
    }

    #[test]
    fn family_addresses() {
        // Modicon: %MD100 is %MW100 and %MW101.
        let modicon = Vendor::builtin("schneider-modicon").unwrap();
        assert_eq!(Vendor::builtin("Schneider Electric"), Some(modicon.clone()));
        assert_eq!(Vendor::builtin("gefanuc").unwrap().name, "ge-fanuc");
        assert_eq!(
            Vendor::aliases("rockwell-logix"),
            ["rockwell", "allen-bradley", "logix"]
        );
        for (alias, of) in ALIASES {
            assert!(Vendor::builtin(alias).is_some(), "{alias} is {of}");
        }
        assert_eq!(
            modicon
                .locate(&address('M', Some('D'), 100, None))
                .unwrap()
                .register,
            100
        );
        assert_eq!(modicon.byte_order, ByteOrder::CDAB);
        assert!(modicon.addressing.shared_registers);
        // OpenPLC: %MW0 is holding register 1024, %MD0 is 2048.
        let openplc = Vendor::builtin("openplc").unwrap();
        assert_eq!(
            openplc
                .locate(&address('M', Some('W'), 3, None))
                .unwrap()
                .register,
            1027
        );
        assert_eq!(
            openplc
                .locate(&address('M', Some('D'), 1, None))
                .unwrap()
                .register,
            2050
        );
        assert_eq!(
            openplc
                .locate(&address('Q', Some('W'), 5, None))
                .unwrap()
                .register,
            5
        );
        // ADAM-5510KW: the program's memory is 42001 on and its bits 02001 on; the module in
        // slot 3 has the points 00049 on and the channels 40025 on.
        let adam = Vendor::builtin("adam").unwrap();
        let at = |a| {
            let located = adam.locate(&a).unwrap();
            (located.area, located.register)
        };
        assert_eq!(
            at(address('M', Some('W'), 1, None)),
            (Area::HoldingRegister, 2001)
        );
        assert_eq!(
            at(address('M', Some('D'), 1, None)),
            (Area::HoldingRegister, 2002)
        );
        assert_eq!(at(address('M', Some('X'), 4, Some(1))), (Area::Coil, 2033));
        assert_eq!(
            at(address('I', Some('X'), 6, Some(1))),
            (Area::DiscreteInput, 49)
        );
        assert_eq!(
            at(address('Q', Some('W'), 24, None)),
            (Area::InputRegister, 24)
        );
    }

    #[test]
    fn hardware_times_a_scan() {
        let modicon = Vendor::builtin("schneider-modicon").unwrap().hardware;
        assert!(modicon.timed());
        assert!(!Vendor::default().hardware.timed());
        // 1000 instructions on bits, 500 on words and 10 in floating point, and the overhead.
        let seconds = modicon.scan_time(1000, 500, 10);
        let expected = modicon.overhead.0
            + 1000.0 * modicon.bit.0
            + 500.0 * modicon.word.0
            + 10.0 * modicon.float.0;
        assert!((seconds - expected).abs() < 1e-12);
        assert!(seconds > modicon.overhead.0);
        assert!(Vendor::parse("[hardware]\nbit = \"0.1us\"\nwatts = 3").is_err());
    }
}
