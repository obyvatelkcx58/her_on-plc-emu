//! Register words to numbers and back.
//!
//! Written on its own, from the Modbus conventions, and not shared with any client: an emulator
//! that used its client's codec would agree with the client's mistakes.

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

/// The bytes of `words`, reordered from `order` to big-endian. Each order is its own inverse, so
/// the same function takes big-endian words to `order`.
fn reorder(words: &[u16], order: ByteOrder) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(words.len() * 2);
    let mut push = |word: &u16| {
        let [high, low] = word.to_be_bytes();
        if order.bytes_swapped() {
            bytes.extend([low, high]);
        } else {
            bytes.extend([high, low]);
        }
    };
    if order.low_word_first() {
        words.iter().rev().for_each(&mut push);
    } else {
        words.iter().for_each(&mut push);
    }
    bytes
}

fn array<const N: usize>(bytes: &[u8]) -> [u8; N] {
    let mut out = [0; N];
    let n = bytes.len().min(N);
    out[..n].copy_from_slice(&bytes[..n]);
    out
}

/// The raw number in `words`, before any scaling: a bool is 0 or 1, a string is not a number.
/// Words missing at the end count as 0.
pub fn decode(data_type: DataType, order: ByteOrder, words: &[u16]) -> f64 {
    let bytes = reorder(words, order);
    match data_type {
        DataType::String(_) => f64::NAN,
        DataType::Bool => f64::from(u8::from(words.first().is_some_and(|w| *w != 0))),
        DataType::Int8 => f64::from(array::<2>(&bytes)[1].cast_signed()),
        DataType::Uint8 => f64::from(array::<2>(&bytes)[1]),
        DataType::Int16 => f64::from(i16::from_be_bytes(array(&bytes))),
        DataType::Uint16 => f64::from(u16::from_be_bytes(array(&bytes))),
        DataType::Int32 => f64::from(i32::from_be_bytes(array(&bytes))),
        DataType::Uint32 => f64::from(u32::from_be_bytes(array(&bytes))),
        DataType::Float32 => f64::from(f32::from_be_bytes(array(&bytes))),
        DataType::Int64 => i64::from_be_bytes(array(&bytes)) as f64,
        DataType::Uint64 => u64::from_be_bytes(array(&bytes)) as f64,
        DataType::Float64 => f64::from_be_bytes(array(&bytes)),
    }
}

/// The words that hold the raw number `raw`. An integer is rounded and saturates at the ends of
/// its type, as a controller's conversion block does; not-a-number is 0. A string holds no
/// number: its words are NUL.
pub fn encode(data_type: DataType, order: ByteOrder, raw: f64) -> Vec<u16> {
    let raw = if raw.is_nan() { 0.0 } else { raw };
    let rounded = raw.round();
    let bytes: Vec<u8> = match data_type {
        DataType::String(registers) => vec![0; usize::from(registers) * 2],
        DataType::Bool => vec![0, u8::from(raw != 0.0)],
        DataType::Int8 => i16::from(rounded as i8).to_be_bytes().to_vec(),
        DataType::Uint8 => vec![0, rounded as u8],
        DataType::Int16 => (rounded as i16).to_be_bytes().to_vec(),
        DataType::Uint16 => (rounded as u16).to_be_bytes().to_vec(),
        DataType::Int32 => (rounded as i32).to_be_bytes().to_vec(),
        DataType::Uint32 => (rounded as u32).to_be_bytes().to_vec(),
        DataType::Float32 => {
            let single = (raw as f32).clamp(f32::MIN, f32::MAX);
            single.to_be_bytes().to_vec()
        }
        DataType::Int64 => (rounded as i64).to_be_bytes().to_vec(),
        DataType::Uint64 => (rounded as u64).to_be_bytes().to_vec(),
        DataType::Float64 => raw.to_be_bytes().to_vec(),
    };
    let words: Vec<u16> = bytes
        .chunks(2)
        .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
        .collect();
    reorder(&words, order)
        .chunks(2)
        .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
        .collect()
}

/// The text in `words`: two bytes a register, the first in the high byte, up to the first NUL;
/// bytes that are not UTF-8 are replaced. Of `order`, text takes only the swap of the bytes of
/// each register (`BADC`, `DCBA`): its registers are in order, whatever the word order of a
/// number.
pub fn decode_text(order: ByteOrder, words: &[u16]) -> String {
    let bytes: Vec<u8> = words
        .iter()
        .flat_map(|word| {
            let [high, low] = word.to_be_bytes();
            if order.bytes_swapped() {
                [low, high]
            } else {
                [high, low]
            }
        })
        .collect();
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

/// The `registers` words that hold `text`, padded with NUL; a text too long is cut at the end
/// of the last character that fits.
pub fn encode_text(order: ByteOrder, text: &str, registers: u16) -> Vec<u16> {
    let room = usize::from(registers) * 2;
    let mut end = text.len().min(room);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut bytes = text.as_bytes()[..end].to_vec();
    bytes.resize(room, 0);
    bytes
        .chunks(2)
        .map(|pair| {
            if order.bytes_swapped() {
                u16::from_be_bytes([pair[1], pair[0]])
            } else {
                u16::from_be_bytes([pair[0], pair[1]])
            }
        })
        .collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    const ORDERS: [ByteOrder; 4] = [
        ByteOrder::ABCD,
        ByteOrder::CDAB,
        ByteOrder::BADC,
        ByteOrder::DCBA,
    ];

    #[test]
    fn float32_in_every_order() {
        // 1.0 is 0x3F80_0000.
        assert_eq!(
            encode(DataType::Float32, ByteOrder::ABCD, 1.0),
            [0x3F80, 0x0000]
        );
        assert_eq!(
            encode(DataType::Float32, ByteOrder::CDAB, 1.0),
            [0x0000, 0x3F80]
        );
        assert_eq!(
            encode(DataType::Float32, ByteOrder::BADC, 1.0),
            [0x803F, 0x0000]
        );
        assert_eq!(
            encode(DataType::Float32, ByteOrder::DCBA, 1.0),
            [0x0000, 0x803F]
        );
        // 0x1234_5678 shows every byte's place.
        assert_eq!(
            encode(DataType::Uint32, ByteOrder::ABCD, 305_419_896.0),
            [0x1234, 0x5678]
        );
        assert_eq!(
            encode(DataType::Uint32, ByteOrder::CDAB, 305_419_896.0),
            [0x5678, 0x1234]
        );
        assert_eq!(
            encode(DataType::Uint32, ByteOrder::BADC, 305_419_896.0),
            [0x3412, 0x7856]
        );
        assert_eq!(
            encode(DataType::Uint32, ByteOrder::DCBA, 305_419_896.0),
            [0x7856, 0x3412]
        );
    }

    #[test]
    fn round_trips() {
        let cases = [
            (DataType::Bool, 1.0),
            (DataType::Int8, -123.0),
            (DataType::Uint8, 234.0),
            (DataType::Int16, -1234.0),
            (DataType::Uint16, 54_321.0),
            (DataType::Int32, -123_456_789.0),
            (DataType::Uint32, 4_000_000_000.0),
            (DataType::Float32, -2500.5),
            (DataType::Int64, -9_007_199_254_740_991.0),
            (DataType::Uint64, 9_007_199_254_740_991.0),
            (DataType::Float64, 1.234_567_890_123e-7),
        ];
        for (data_type, value) in cases {
            for order in ORDERS {
                let words = encode(data_type, order, value);
                assert_eq!(words.len(), usize::from(data_type.registers()));
                assert_eq!(
                    decode(data_type, order, &words),
                    value,
                    "{data_type:?} {order:?}"
                );
            }
        }
    }

    #[test]
    fn sixty_four_bits_in_low_word_first() {
        let words = encode(
            DataType::Uint64,
            ByteOrder::CDAB,
            0x0001_0002_0003_0004_u64 as f64,
        );
        assert_eq!(words, [0x0004, 0x0003, 0x0002, 0x0001]);
    }

    #[test]
    fn eight_bits_are_the_low_byte_of_a_register() {
        let order = ByteOrder::ABCD;
        assert_eq!(encode(DataType::Uint8, order, 200.0), [0x00C8]);
        assert_eq!(encode(DataType::Int8, order, 100.0), [0x0064]);
        // Below 0 the sign fills the high byte: -2 is -2 for a master that reads an int16 too.
        assert_eq!(encode(DataType::Int8, order, -2.0), [0xFFFE]);
        assert_eq!(encode(DataType::Int8, order, -128.0), [0xFF80]);
        // What a master leaves in the high byte does not count.
        assert_eq!(decode(DataType::Int8, order, &[0x00FE]), -2.0);
        assert_eq!(decode(DataType::Int8, order, &[0xFFFE]), -2.0);
        assert_eq!(decode(DataType::Uint8, order, &[0x12C8]), 200.0);
        // With the bytes of a register swapped, the value is in the other one.
        assert_eq!(encode(DataType::Uint8, ByteOrder::BADC, 200.0), [0xC800]);
        assert_eq!(decode(DataType::Uint8, ByteOrder::DCBA, &[0xC812]), 200.0);
        assert_eq!(encode(DataType::Int8, order, 300.0), [0x007F]);
        assert_eq!(encode(DataType::Int8, order, -300.0), [0xFF80]);
        assert_eq!(encode(DataType::Uint8, order, 300.0), [0x00FF]);
        assert_eq!(encode(DataType::Uint8, order, -5.0), [0]);
        assert_eq!((DataType::Uint8.bits(), DataType::Uint32.bits()), (8, 32));
    }

    #[test]
    fn integers_saturate() {
        assert_eq!(encode(DataType::Int16, ByteOrder::ABCD, 1e9), [0x7FFF]);
        assert_eq!(encode(DataType::Int16, ByteOrder::ABCD, -1e9), [0x8000]);
        assert_eq!(encode(DataType::Uint16, ByteOrder::ABCD, -5.0), [0]);
        assert_eq!(encode(DataType::Uint16, ByteOrder::ABCD, 2.5), [3]);
        assert_eq!(encode(DataType::Float32, ByteOrder::ABCD, f64::NAN), [0, 0]);
        let huge = encode(DataType::Float32, ByteOrder::ABCD, 1e300);
        assert_eq!(
            decode(DataType::Float32, ByteOrder::ABCD, &huge),
            f64::from(f32::MAX)
        );
    }

    #[test]
    fn text() {
        let words = encode_text(ByteOrder::ABCD, "ABC", 3);
        assert_eq!(words, [0x4142, 0x4300, 0x0000]);
        assert_eq!(decode_text(ByteOrder::ABCD, &words), "ABC");
        // The word order of a number does not move text; a byte swap does.
        assert_eq!(encode_text(ByteOrder::CDAB, "ABC", 2), [0x4142, 0x4300]);
        assert_eq!(encode_text(ByteOrder::DCBA, "ABC", 2), [0x4241, 0x0043]);
        assert_eq!(decode_text(ByteOrder::BADC, &[0x4241, 0x0043]), "ABC");
        // Cut where it does not fit, never in a character.
        assert_eq!(
            decode_text(ByteOrder::ABCD, &encode_text(ByteOrder::ABCD, "ABCDE", 2)),
            "ABCD"
        );
        assert_eq!(
            decode_text(ByteOrder::ABCD, &encode_text(ByteOrder::ABCD, "AÄ", 1)),
            "A"
        );
        assert_eq!(encode(DataType::String(2), ByteOrder::ABCD, 7.0), [0, 0]);
        assert!(decode(DataType::String(2), ByteOrder::ABCD, &[0x4142, 0]).is_nan());
    }

    #[test]
    fn bool_is_any_non_zero_word() {
        assert_eq!(decode(DataType::Bool, ByteOrder::ABCD, &[0x0100]), 1.0);
        assert_eq!(decode(DataType::Bool, ByteOrder::ABCD, &[0]), 0.0);
        assert_eq!(encode(DataType::Bool, ByteOrder::ABCD, 7.0), [1]);
    }
}
