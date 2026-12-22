use serde::{Deserialize, Serialize};

/// One of the four Modbus data areas.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Deserialize,
    Serialize
)]
#[serde(rename_all = "kebab-case")]
pub enum Area {
    /// Coils, 0xxxx: bits a master reads (function 1) and writes (5, 15).
    #[serde(alias = "coils")]
    Coil,
    /// Discrete inputs, 1xxxx: bits a master reads (function 2).
    #[serde(alias = "discrete", alias = "discrete-inputs")]
    DiscreteInput,
    /// Input registers, 3xxxx: words a master reads (function 4).
    #[serde(alias = "input", alias = "input-registers")]
    InputRegister,
    /// Holding registers, 4xxxx: words a master reads (3) and writes (6, 16, 22, 23).
    #[serde(alias = "holding", alias = "holding-registers")]
    HoldingRegister,
}

impl Area {
    /// Every area.
    pub const ALL: [Area; 4] = [
        Area::Coil,
        Area::DiscreteInput,
        Area::InputRegister,
        Area::HoldingRegister,
    ];

    /// Whether its cells are bits.
    pub fn is_bits(self) -> bool {
        matches!(self, Area::Coil | Area::DiscreteInput)
    }

    /// Whether a master can write it at all.
    pub fn writable(self) -> bool {
        matches!(self, Area::Coil | Area::HoldingRegister)
    }

    /// The first digit of a Modicon address in this area.
    pub fn digit(self) -> u32 {
        match self {
            Area::Coil => 0,
            Area::DiscreteInput => 1,
            Area::InputRegister => 3,
            Area::HoldingRegister => 4,
        }
    }

    /// Its place in [`Area::ALL`].
    pub fn index(self) -> usize {
        match self {
            Area::Coil => 0,
            Area::DiscreteInput => 1,
            Area::InputRegister => 2,
            Area::HoldingRegister => 3,
        }
    }

    /// The Modicon address of `register` in this area, such as 40120.
    pub fn address(self, register: u16) -> u32 {
        let width = if register > 9999 { 100_000 } else { 10_000 };
        self.digit() * width + u32::from(register)
    }
}

impl std::fmt::Display for Area {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Area::Coil => "coil",
            Area::DiscreteInput => "discrete input",
            Area::InputRegister => "input register",
            Area::HoldingRegister => "holding register",
        })
    }
}

/// What a master may do with a value.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Hash,
    Deserialize,
    Serialize
)]
#[serde(rename_all = "kebab-case")]
pub enum Access {
    /// Read only, the default.
    #[default]
    Read,
    /// Read and written.
    ReadWrite,
    /// Written only: a command register that does not read back.
    Write,
}

impl Access {
    /// Whether a master reads the value back.
    pub fn readable(self) -> bool {
        self != Access::Write
    }

    /// Whether a master may write the value.
    pub fn writable(self) -> bool {
        self != Access::Read
    }
}

/// `count = 16`, or a number a dimension: `count = [4, 8]`.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(super) enum RawDims {
    One(u32),
    Each(Vec<u32>),
}

impl RawDims {
    pub(super) fn each(self) -> Vec<u32> {
        match self {
            RawDims::One(one) => vec![one],
            RawDims::Each(each) => each,
        }
    }
}

/// A type as a map names it; a string's length is a key of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum TypeName {
    Bool,
    Int8,
    Uint8,
    Int16,
    Uint16,
    Int32,
    Uint32,
    Float32,
    Int64,
    Uint64,
    Float64,
    String,
}

/// `initial = 3`, `true`, or the text of a string.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(super) enum RawInitial {
    Flag(bool),
    Number(f64),
    Text(String),
}

/// `alarm = true`, or the kind of alarm.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(super) enum RawAlarm {
    Flag(bool),
    Kind(String),
}

impl RawAlarm {
    pub(super) fn is_alarm(&self) -> bool {
        match self {
            RawAlarm::Flag(flag) => *flag,
            RawAlarm::Kind(kind) => !kind.trim().is_empty(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(super) enum RawBitSpec {
    One(u8),
    Range(String),
}
