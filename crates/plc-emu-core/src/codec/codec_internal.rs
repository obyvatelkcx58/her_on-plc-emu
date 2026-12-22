use crate::codec::{ByteOrder, DataType};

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
