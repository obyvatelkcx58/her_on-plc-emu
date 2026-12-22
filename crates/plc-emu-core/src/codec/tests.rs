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
