use serde::{Deserialize, Serialize};

/// How a value is held in registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DataType {
    /// One register (or one coil), true when it is not 0.
    Bool,
    /// The low byte of one register, signed. Below 0 the high byte is all ones, so that a
    /// master that takes the register as a signed 16-bit value reads the same number.
    Int8,
    /// The low byte of one register, unsigned; the high byte is 0.
    Uint8,
    /// One register, signed.
    Int16,
    /// One register, unsigned.
    Uint16,
    /// Two registers, signed.
    Int32,
    /// Two registers, unsigned.
    Uint32,
    /// Two registers, IEEE 754 single precision.
    Float32,
    /// Four registers, signed.
    Int64,
    /// Four registers, unsigned.
    Uint64,
    /// Four registers, IEEE 754 double precision.
    Float64,
    /// Text in this many registers, two bytes a register: see [`decode_text`].
    ///
    /// [`decode_text`]: crate::codec::decode_text
    String(u16),
}

impl DataType {
    /// How many registers a value takes.
    pub fn registers(self) -> u16 {
        match self {
            DataType::Bool
            | DataType::Int8
            | DataType::Uint8
            | DataType::Int16
            | DataType::Uint16 => 1,
            DataType::Int32 | DataType::Uint32 | DataType::Float32 => 2,
            DataType::Int64 | DataType::Uint64 | DataType::Float64 => 4,
            DataType::String(registers) => registers,
        }
    }

    /// Whether the value is an integer: bit fields can be taken from it.
    #[inline]
    pub fn is_integer(self) -> bool {
        !matches!(
            self,
            DataType::Bool | DataType::Float32 | DataType::Float64 | DataType::String(_)
        )
    }

    /// How many bits a number of the type has: where its bit fields may lie.
    #[inline]
    pub fn bits(self) -> u16 {
        match self {
            DataType::Int8 | DataType::Uint8 => 8,
            other => other.registers() * 16,
        }
    }

    /// Its name in a register map.
    #[inline]
    pub fn name(self) -> &'static str {
        match self {
            DataType::Bool => "bool",
            DataType::Int8 => "int8",
            DataType::Uint8 => "uint8",
            DataType::Int16 => "int16",
            DataType::Uint16 => "uint16",
            DataType::Int32 => "int32",
            DataType::Uint32 => "uint32",
            DataType::Float32 => "float32",
            DataType::Int64 => "int64",
            DataType::Uint64 => "uint64",
            DataType::Float64 => "float64",
            DataType::String(_) => "string",
        }
    }
}

/// The byte order of a value, A being its most significant byte. The names are those of a 32-bit
/// value; a 64-bit value follows the same two rules, a 16-bit value the second only.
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
pub enum ByteOrder {
    /// Big-endian: the most significant word first, each word big-endian.
    #[default]
    ABCD,
    /// The least significant word first, each word big-endian.
    CDAB,
    /// The most significant word first, the bytes of each word swapped.
    BADC,
    /// Little-endian: the least significant word first, the bytes of each word swapped.
    DCBA,
}

impl ByteOrder {
    /// Whether the least significant word comes first.
    pub fn low_word_first(self) -> bool {
        matches!(self, ByteOrder::CDAB | ByteOrder::DCBA)
    }

    /// Whether the two bytes of each word are swapped.
    pub fn bytes_swapped(self) -> bool {
        matches!(self, ByteOrder::BADC | ByteOrder::DCBA)
    }
}

/// A value by name: a number in engineering units, a bool being 0 or 1, or the text of a
/// string.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Scalar {
    /// A number.
    Number(f64),
    /// A text.
    Text(String),
}

impl std::fmt::Display for Scalar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Scalar::Number(x) => write!(f, "{x}"),
            Scalar::Text(text) => write!(f, "{text:?}"),
        }
    }
}
