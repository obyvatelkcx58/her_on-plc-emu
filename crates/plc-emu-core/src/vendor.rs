//! Vendors: how a family of controllers behaves on the wire, whatever its program does.
//!
//! A vendor is a TOML file. [`Vendor::default`] is the `generic` one; the files in
//! `vendors/` are built in ([`Vendor::builtin`]), and a site may name a file of its
//! own. Every key is optional and takes the generic value when left out:
//!
//! ```toml
//! name = "schneider-modicon"
//! byte_order = "CDAB"            # of the values whose map does not say
//! scan = "50ms"                  # the scan cycle, unless the site sets one
//! functions = [1, 2, 3, 4, 5, 6, 15, 16, 23, 43]
//!
//! [addressing]
//! words = 32464                  # registers 0..words exist even where the map names nothing
//! unmapped_read = "illegal-address"
//! shared_registers = true        # functions 3 and 4 read the same words
//!
//! [connections]
//! max = 16
//!
//! [timing]
//! delay = "2ms"                  # every answer waits this long, and up to `jitter` more
//! answer = "end-of-scan"         # requests are served between scans
//! per_scan = 8                   # and no more than this many of them a scan
//!
//! [hardware]                     # what makes a scan take as long as on the real processor
//! description = "BMX P34 2020: the processor of a Modicon M340 rack"
//! cpu = "BMX P34 2020"
//! bit = "0.123us"                # one instruction on bits, on words, in floating point
//! word = "0.217us"
//! float = "1us"
//! overhead = "0.7ms"             # the system's share of each scan
//!
//! [iec."%MW"]                    # where a program's %MW100 lives
//! area = "holding-register"
//!
//! [iec."%IW"]
//! area = "input-register"
//! levels = [64, 1]               # an address has two numbers: %IW2.5 is register 2 * 64 + 5
//! ```

use std::{collections::BTreeMap, path::Path};

use serde::{Deserialize, Serialize};

use crate::{codec::ByteOrder, duration::Seconds, map::Area};

/// What a read of an address that does not exist answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnmappedRead {
    /// Zeros.
    Zero,
    /// Exception 02, illegal data address.
    IllegalAddress,
}

/// What a write to an address that does not exist does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnmappedWrite {
    /// The value is kept and reads back.
    Accept,
    /// The write is acknowledged and dropped.
    Ignore,
    /// Exception 02, illegal data address.
    IllegalAddress,
}

/// What a write to a value the map marks read-only does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReadOnlyWrite {
    /// The value is stored, as plain controller memory is; the program overwrites it on its
    /// next scan if it drives that value.
    Accept,
    /// The write is acknowledged and dropped.
    Ignore,
    /// Exception 02, illegal data address.
    IllegalAddress,
}

/// What a write of a value outside the `min` and `max` of its point does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RangeWrite {
    /// Stored as it is: controller memory knows no ranges, the program checks them.
    Accept,
    /// Stored at the nearest end of the range.
    Clamp,
    /// Exception 03, illegal data value, and nothing is stored.
    IllegalValue,
}

/// What a request that cuts a multi-register value in two gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PartialValue {
    /// Served: registers are registers.
    Allow,
    /// Exception 02, illegal data address.
    IllegalAddress,
}

/// What happens to a connection over the limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Overflow {
    /// The new connection is closed at once.
    Refuse,
    /// The oldest connection is closed to make room.
    DropOldest,
}

/// Whether the unit id of a request matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnitIdPolicy {
    /// Any unit id is answered, as most Modbus TCP devices do.
    Any,
    /// Only the device's own unit id is answered.
    Strict,
}

/// What a request for a unit id nobody has gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnknownUnit {
    /// No answer: the master times out.
    Silent,
    /// Exception 0B, gateway target device failed to respond.
    GatewayTargetFailed,
    /// Exception 0A, gateway path unavailable.
    GatewayPathUnavailable,
}

/// How many items one request may ask for; over it, exception 03.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    /// Registers in one read (functions 3 and 4).
    pub read_registers: u16,
    /// Registers in one write (function 16).
    pub write_registers: u16,
    /// Bits in one read (functions 1 and 2).
    pub read_bits: u16,
    /// Bits in one write (function 15).
    pub write_bits: u16,
    /// Registers read by one read/write (function 23).
    pub rw_read_registers: u16,
    /// Registers written by one read/write (function 23).
    pub rw_write_registers: u16,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            read_registers: 125,
            write_registers: 123,
            read_bits: 2000,
            write_bits: 1968,
            rw_read_registers: 125,
            rw_write_registers: 121,
        }
    }
}

/// What exists, and what happens at the edges of the map.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Addressing {
    /// Registers `0..words` exist even where the map names nothing: plain controller memory.
    pub words: u32,
    /// Bits `0..bits` exist even where the map names nothing.
    pub bits: u32,
    /// A read of an address that does not exist.
    pub unmapped_read: UnmappedRead,
    /// A write to an address that does not exist.
    pub unmapped_write: UnmappedWrite,
    /// A write to a value the map marks read-only.
    pub read_only_write: ReadOnlyWrite,
    /// A write of a value outside the range its point gives.
    pub range_write: RangeWrite,
    /// A request that cuts a multi-register value in two.
    pub partial_value: PartialValue,
    /// Input registers and holding registers are the same words.
    pub shared_registers: bool,
    /// Discrete inputs and coils are the same bits.
    pub shared_bits: bool,
}

impl Default for Addressing {
    fn default() -> Self {
        Addressing {
            words: 0,
            bits: 0,
            unmapped_read: UnmappedRead::IllegalAddress,
            unmapped_write: UnmappedWrite::IllegalAddress,
            read_only_write: ReadOnlyWrite::IllegalAddress,
            range_write: RangeWrite::IllegalValue,
            partial_value: PartialValue::Allow,
            shared_registers: false,
            shared_bits: false,
        }
    }
}

/// How many masters the device talks to at once.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Connections {
    /// The most connections at once; 0 is no limit.
    pub max: u32,
    /// What happens to one more.
    pub overflow: Overflow,
    /// A connection silent for this long is closed; 0 is never.
    pub idle_timeout: Seconds,
}

impl Default for Connections {
    fn default() -> Self {
        Connections {
            max: 0,
            overflow: Overflow::Refuse,
            idle_timeout: Seconds(0.0),
        }
    }
}

/// When a controller serves a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Answer {
    /// As it arrives: communication has a processor of its own, which answers from the image.
    #[default]
    Immediate,
    /// When the scan that is running ends: the controller serves communication between scans,
    /// so a master gets one answer a scan from each connection, and a write lands between two
    /// scans, never in the middle of one.
    EndOfScan,
}

/// How long things take: what makes an emulated controller keep the time of a real one.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Timing {
    /// Every answer waits this long.
    pub delay: Seconds,
    /// And up to this much more, at random.
    pub jitter: Seconds,
    /// When a request is served.
    pub answer: Answer,
    /// With [`Answer::EndOfScan`]: how many requests are served a scan, over all connections;
    /// the others wait their turn. 0 is as many as there are.
    pub per_scan: u32,
    /// How much longer than `scan` a scan may take, at random: a real cycle is not constant.
    pub scan_jitter: Seconds,
}

/// The controller's own clock, which stamps what it measures. A real one is set by hand or by
/// NTP and wanders between corrections.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Clock {
    /// How many seconds it is ahead of the host's clock; negative is behind.
    pub offset: f64,
    /// How fast it runs away from the host's clock, in parts per million: 50 is 4.3 s a day.
    pub drift_ppm: f64,
}

/// What the device is, and how fast its processor runs a program: what makes a scan take on the
/// emulator as long as it takes on the real thing. The emulator counts the instructions of each
/// scan as a data sheet counts them, on bits, on words and in floating point; the scan then ends,
/// and the requests that wait for its end are served, after `overhead` and the time of those
/// instructions. With no times the emulator's own time is the scan's, a few microseconds.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Hardware {
    /// What the device is and what it does.
    pub description: String,
    /// The processor the times are of: a CPU module, one model of the family.
    pub cpu: String,
    /// One instruction on bits: a contact, a coil, a logic operation, a conditional jump.
    pub bit: Seconds,
    /// One instruction on words: a move, a comparison, integer arithmetic, a call.
    pub word: Seconds,
    /// One instruction in floating point.
    pub float: Seconds,
    /// What the system takes of each scan besides the program: inputs and outputs, diagnostics,
    /// communication.
    pub overhead: Seconds,
}

impl Default for Hardware {
    fn default() -> Self {
        Hardware {
            description: "A Modbus TCP server of no particular make: no processor times, so a scan takes what it takes the emulator.".into(),
            cpu: String::new(),
            bit: Seconds(0.0),
            word: Seconds(0.0),
            float: Seconds(0.0),
            overhead: Seconds(0.0),
        }
    }
}

impl Hardware {
    /// Whether it gives any time; with none, a scan takes what it takes the emulator.
    pub fn timed(&self) -> bool {
        [self.bit, self.word, self.float, self.overhead]
            .iter()
            .any(|time| time.0 > 0.0)
    }

    /// The seconds a scan of so many instructions on bits, on words and in floating point takes
    /// on it, its overhead included.
    pub fn scan_time(&self, bit: u64, word: u64, float: u64) -> f64 {
        self.overhead.0
            + bit as f64 * self.bit.0
            + word as f64 * self.word.0
            + float as f64 * self.float.0
    }
}

/// What the device says it is: function 43/14 (read device identification) and 17 (report
/// server id). With no vendor name, function 43 answers exception 01.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Identity {
    /// Object 0x00.
    pub vendor_name: String,
    /// Object 0x01.
    pub product_code: String,
    /// Object 0x02, major.minor revision.
    pub revision: String,
    /// Object 0x03.
    pub vendor_url: String,
    /// Object 0x04.
    pub product_name: String,
    /// Object 0x05.
    pub model_name: String,
    /// Object 0x06.
    pub application_name: String,
    /// The server id function 17 reports.
    pub server_id: u8,
}

/// Where a program's direct addresses of one kind (`%MW`, `%QX`, ...) live.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IecRule {
    /// The Modbus area.
    pub area: Area,
    /// The address of index 0.
    #[serde(default)]
    pub base: u32,
    /// How many registers the address moves when the index moves by one: 1 where `%MD100` is
    /// `%MW100` and `%MW101`, 2 where `%MD1` is `%MW2` and `%MW3`.
    #[serde(default = "one")]
    pub step: u32,
    /// For a bit area: how many bits one index holds. 8 where `%QX2.3` is coil 19; 1 where
    /// `%M5` is coil 5.
    #[serde(default = "one")]
    pub bits_per_index: u32,
    /// For addresses of several numbers: how many indexes one of each number is. With `[64, 1]`,
    /// `%IW2.5` is index 133. One number more is a bit: `%MW7.3` where there is one level.
    #[serde(default = "one_level")]
    pub levels: Vec<u32>,
}

fn one() -> u32 {
    1
}

fn one_level() -> Vec<u32> {
    vec![1]
}

/// A direct address in a program, such as `%MW100`, `%MX3.2`, `%QX0.1` or `%IW2.5.7.1`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DirectAddress {
    /// `I`, `Q` or `M`.
    pub location: char,
    /// `X`, `B`, `W`, `D` or `L`; `None` when the address gives no size, which means a bit.
    pub size: Option<char>,
    /// The numbers after the prefix, with dots between them.
    pub numbers: Vec<u32>,
}

impl std::fmt::Display for DirectAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "%{}", self.location)?;
        if let Some(size) = self.size {
            write!(f, "{size}")?;
        }
        let numbers: Vec<String> = self.numbers.iter().map(u32::to_string).collect();
        f.write_str(&numbers.join("."))
    }
}

/// Where a direct address is in a device's memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Located {
    /// The area.
    pub area: Area,
    /// The first register, or the bit of a bit area.
    pub register: u16,
    /// How many registers the address spans: 1, 2 or 4.
    pub words: u16,
    /// The bit of the word, when the address is one bit of a register.
    pub bit: Option<u8>,
}

/// How a family of controllers behaves on the wire.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Vendor {
    /// Its name.
    pub name: String,
    /// What it stands for, and how sure it is.
    pub description: String,
    /// The documents its values come from. What they do not cover is an assumption.
    pub references: Vec<String>,
    /// The byte order of the values whose map does not say.
    pub byte_order: ByteOrder,
    /// The scan cycle, unless the site sets one; 0 is a cyclic task, whose scan starts again as
    /// soon as it ends.
    pub scan: Seconds,
    /// The function codes it answers; any other gets exception 01.
    pub functions: Vec<u8>,
    /// How much one request may ask for.
    pub limits: Limits,
    /// What exists, and what happens at the edges of the map.
    pub addressing: Addressing,
    /// How many masters it talks to.
    pub connections: Connections,
    /// How long an answer and a scan take.
    pub timing: Timing,
    /// The controller's own clock.
    pub clock: Clock,
    /// What it is, and how fast its processor is.
    pub hardware: Hardware,
    /// Whether the unit id matters.
    pub unit_id: UnitIdPolicy,
    /// What a request for a unit id nobody has gets.
    pub unknown_unit: UnknownUnit,
    /// What it says it is.
    pub identity: Identity,
    /// Where a program's direct addresses live, by prefix: `%MW`, `%MD`, `%QX`, `%M`, ...
    pub iec: BTreeMap<String, IecRule>,
}

impl Default for Vendor {
    fn default() -> Self {
        let rule = |area, step, bits_per_index| IecRule {
            area,
            base: 0,
            step,
            bits_per_index,
            levels: one_level(),
        };
        let iec = [
            ("%MW", rule(Area::HoldingRegister, 1, 1)),
            ("%MD", rule(Area::HoldingRegister, 2, 1)),
            ("%ML", rule(Area::HoldingRegister, 4, 1)),
            ("%MX", rule(Area::HoldingRegister, 1, 1)),
            ("%M", rule(Area::Coil, 1, 1)),
            ("%QW", rule(Area::HoldingRegister, 1, 1)),
            ("%QX", rule(Area::Coil, 1, 8)),
            ("%IW", rule(Area::InputRegister, 1, 1)),
            ("%IX", rule(Area::DiscreteInput, 1, 8)),
        ];
        Vendor {
            name: "generic".into(),
            description: "A strict Modbus TCP server: what the map does not name does not exist."
                .into(),
            references: Vec::new(),
            byte_order: ByteOrder::ABCD,
            scan: Seconds(0.1),
            functions: vec![1, 2, 3, 4, 5, 6, 15, 16, 17, 22, 23, 43],
            limits: Limits::default(),
            addressing: Addressing::default(),
            connections: Connections::default(),
            timing: Timing::default(),
            clock: Clock::default(),
            hardware: Hardware::default(),
            unit_id: UnitIdPolicy::Any,
            unknown_unit: UnknownUnit::Silent,
            identity: Identity::default(),
            iec: iec.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
        }
    }
}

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
