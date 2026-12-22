use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    codec::ByteOrder,
    duration::Seconds,
    map::Area,
    vendor::{
        Answer, Overflow, PartialValue, RangeWrite, ReadOnlyWrite, UnitIdPolicy, UnknownUnit,
        UnmappedRead, UnmappedWrite,
    },
};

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
