use super::*;
use crate::ast::{BinOp, UnOp};

#[test]
fn integers_wrap_to_their_type() {
    assert_eq!(wrap(32768, 16, true), -32768);
    assert_eq!(wrap(-1, 16, false), 65535);
    assert_eq!(wrap(300, 8, false), 44);
    assert_eq!(wrap(-1, 64, false), -1);
    assert_eq!(Type::INT.coerce(Value::Int(40000)), Ok(Value::Int(-25536)));
    assert_eq!(Type::UINT.coerce(Value::Real(2.5)), Ok(Value::Int(2)));
    assert_eq!(Type::UINT.coerce(Value::Real(3.5)), Ok(Value::Int(4)));
    assert_eq!(Type::INT.coerce(Value::Real(-2.5)), Ok(Value::Int(-2)));
    assert_eq!(Type::DINT.coerce(Value::Real(f64::NAN)), Ok(Value::Int(0)));
    assert_eq!(Type::Bool.coerce(Value::Int(2)), Ok(Value::Bool(true)));
    assert!(Type::Bool.coerce(Value::Real(1.0)).is_err());
    assert!(Type::INT.coerce(Value::Str("1".into())).is_err());
}

#[test]
fn days_of_the_calendar() {
    let days_of = |year, month, day| date_of(year, month, day).map(|ms| ms / DAY_MS);
    assert_eq!(days_of(1970, 1, 1), Some(0));
    assert_eq!(days_of(2000, 2, 29), Some(11_016));
    assert_eq!(days_of(2026, 12, 16), Some(20_803));
    assert_eq!(days_of(1969, 12, 31), Some(-1));
    // Every day there and back, over the leap years of four centuries.
    let mut days = days_of(1899, 12, 31).unwrap();
    for year in 1900..=2400 {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        for (month, length) in [
            31,
            28 + i64::from(leap),
            31,
            30,
            31,
            30,
            31,
            31,
            30,
            31,
            30,
            31,
        ]
        .into_iter()
        .enumerate()
        {
            for day in 1..=length {
                days += 1;
                let month = month as i64 + 1;
                assert_eq!(days_of(year, month, day), Some(days));
                assert_eq!(date_parts(days * DAY_MS), [year, month, day]);
            }
        }
    }
    for (year, month, day) in [(2026, 2, 29), (2100, 2, 29), (2026, 13, 1), (2026, 4, 31)] {
        assert_eq!(days_of(year, month, day), None, "{year}-{month}-{day}");
    }
    assert_eq!(days_of(0, 1, 1), None);
}

#[test]
fn dates_and_times_of_day_are_written_as_they_are_read() {
    let read = |word: &str, text: &str| date_literal(word, text).unwrap();
    let dt = read("DT", "2026-12-16-14:30:00.25").unwrap();
    assert_eq!(dt, Value::Dt(1_797_431_400_250));
    assert_eq!(dt.to_string(), "DT#2026-12-16-14:30:00.250");
    assert_eq!(
        read("DATE_AND_TIME", "1970-01-01-00:00:00"),
        Ok(Value::Dt(0))
    );
    let date = read("D", "2026-12-16").unwrap();
    assert_eq!(date, Value::Date(1_797_379_200_000));
    assert_eq!(date.to_string(), "D#2026-12-16");
    assert_eq!(
        read("LDATE", "1969-12-31").unwrap().to_string(),
        "D#1969-12-31"
    );
    let tod = read("TIME_OF_DAY", "23:59:59.999").unwrap();
    assert_eq!(tod, Value::Tod(DAY_MS - 1));
    assert_eq!(tod.to_string(), "TOD#23:59:59.999");
    assert_eq!(read("TOD", "07:05:00").unwrap().to_string(), "TOD#07:05:00");
    for (word, text) in [
        ("D", "2026-02-30"),
        ("D", "2026-12"),
        ("TOD", "24:00:00"),
        ("TOD", "12:60:00"),
        ("TOD", "12:00"),
        ("TOD", "12:00:-1"),
        ("DT", "2026-12-16"),
        ("DT", "2026-12-16-25:00:00"),
    ] {
        let error = read(word, text).unwrap_err();
        assert!(error.contains("is not a literal such as"), "{error}");
    }
    assert!(date_literal("INT", "5").is_none());
}

#[test]
fn dates_add_up_as_the_standard_has_it() {
    let read = |word: &str, text: &str| date_literal(word, text).unwrap().unwrap();
    let (noon, late) = (read("TOD", "12:00:00"), read("TOD", "23:30:00"));
    let hour = Value::Time(3_600_000);
    let eve = read("DT", "2026-12-31-23:30:00");
    assert_eq!(
        binary(BinOp::Add, eve.clone(), hour.clone())
            .unwrap()
            .to_string(),
        "DT#2027-01-01-00:30:00"
    );
    assert_eq!(
        binary(BinOp::Sub, eve.clone(), Value::Time(DAY_MS))
            .unwrap()
            .to_string(),
        "DT#2026-12-30-23:30:00"
    );
    // A time of day goes round midnight.
    assert_eq!(
        binary(BinOp::Add, late.clone(), hour.clone())
            .unwrap()
            .to_string(),
        "TOD#00:30:00"
    );
    assert_eq!(
        binary(BinOp::Sub, noon.clone(), Value::Time(13 * 3_600_000))
            .unwrap()
            .to_string(),
        "TOD#23:00:00"
    );
    assert_eq!(
        binary(BinOp::Sub, late.clone(), noon.clone()),
        Ok(Value::Time(41_400_000))
    );
    assert_eq!(
        binary(BinOp::Sub, read("D", "2027-01-01"), read("D", "2026-12-16")),
        Ok(Value::Time(16 * DAY_MS))
    );
    assert_eq!(
        binary(BinOp::Sub, eve.clone(), read("DT", "2026-12-31-22:00:00")),
        Ok(Value::Time(5_400_000))
    );
    assert_eq!(
        binary(BinOp::Lt, noon.clone(), late.clone()),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        binary(BinOp::Eq, eve.clone(), eve.clone()),
        Ok(Value::Bool(true))
    );
    // What the standard does not have.
    assert!(binary(BinOp::Add, eve.clone(), eve.clone()).is_err());
    assert!(binary(BinOp::Add, hour.clone(), eve.clone()).is_err());
    assert!(binary(BinOp::Add, read("D", "2026-12-16"), hour).is_err());
    assert!(binary(BinOp::Lt, noon, eve.clone()).is_err());
    assert!(binary(BinOp::Mul, eve.clone(), Value::Int(2)).is_err());
    assert!(binary(BinOp::Eq, eve, Value::Int(2)).is_err());
}

#[test]
fn dates_convert_to_their_parts_and_to_numbers() {
    let read = |word: &str, text: &str| date_literal(word, text).unwrap().unwrap();
    let dt = read("DT", "2026-12-16-14:30:00.5");
    assert_eq!(
        convert(&Type::Date, dt.clone()),
        Ok(read("D", "2026-12-16"))
    );
    assert_eq!(
        convert(&Type::Tod, dt.clone()),
        Ok(read("TOD", "14:30:00.5"))
    );
    assert_eq!(
        convert(&Type::Dt, read("D", "2026-12-16")),
        Ok(read("DT", "2026-12-16-00:00:00"))
    );
    // The seconds since 1970 for a date; the milliseconds since midnight for a time of day.
    assert_eq!(
        convert(&Type::UDINT, dt.clone()),
        Ok(Value::Int(1_797_431_400))
    );
    assert_eq!(
        convert(&Type::LReal, dt.clone()),
        Ok(Value::Real(1_797_431_400.5))
    );
    assert_eq!(
        convert(&Type::Dt, Value::Int(1_797_431_400)),
        Ok(read("DT", "2026-12-16-14:30:00"))
    );
    assert_eq!(convert(&Type::Dt, Value::Real(0.25)), Ok(Value::Dt(250)));
    assert_eq!(
        convert(&Type::Date, Value::Int(1_797_431_400)),
        Ok(read("D", "2026-12-16"))
    );
    assert_eq!(
        convert(&Type::UDINT, read("TOD", "00:00:01.5")),
        Ok(Value::Int(1500))
    );
    assert_eq!(
        convert(&Type::Tod, Value::Int(90_000_000)),
        Ok(read("TOD", "01:00:00"))
    );
    assert_eq!(
        convert(&Type::Time, read("TOD", "01:00:00")),
        Ok(Value::Time(3_600_000))
    );
    assert_eq!(
        convert(&Type::Tod, Value::Time(3_600_000)),
        Ok(read("TOD", "01:00:00"))
    );
    assert_eq!(
        convert(&Type::STRING, dt.clone()),
        Ok(Value::Str("DT#2026-12-16-14:30:00.500".into()))
    );
    assert_eq!(
        convert(&Type::Dt, Value::Str("dt#2026-12-16-14:30:00.5".into())),
        Ok(dt.clone())
    );
    assert_eq!(
        convert(&Type::Dt, Value::Str(" 2026-12-16-14:30:00.5 ".into())),
        Ok(dt.clone())
    );
    assert_eq!(
        convert(&Type::Tod, Value::Str("14:30:00".into())),
        Ok(read("TOD", "14:30:00"))
    );
    assert!(convert(&Type::Dt, Value::Str("D#2026-12-16".into())).is_err());
    assert!(convert(&Type::Date, Value::Str("yesterday".into())).is_err());
    // Without a conversion, only its like goes into a date.
    assert!(Type::Dt.coerce(Value::Int(5)).is_err());
    assert!(Type::Date.coerce(dt.clone()).is_err());
    assert!(Type::DINT.coerce(dt.clone()).is_err());
    assert_eq!(Type::Dt.coerce(dt.clone()), Ok(dt));
}

#[test]
fn a_real_keeps_32_bits() {
    let Ok(Value::Real(x)) = Type::Real.coerce(Value::Real(0.1)) else {
        panic!()
    };
    assert_eq!(x, f64::from(0.1f32));
    assert_eq!(Type::LReal.coerce(Value::Real(0.1)), Ok(Value::Real(0.1)));
    assert_eq!(Type::Real.coerce(Value::Int(3)), Ok(Value::Real(3.0)));
}

#[test]
fn arithmetic() {
    let int = Value::Int;
    assert_eq!(binary(BinOp::Div, int(7), int(2)), Ok(int(3)));
    assert_eq!(binary(BinOp::Div, int(-7), int(2)), Ok(int(-3)));
    assert_eq!(
        binary(BinOp::Div, int(7), Value::Real(2.0)),
        Ok(Value::Real(3.5))
    );
    assert!(binary(BinOp::Div, int(7), int(0)).is_err());
    assert_eq!(binary(BinOp::Mod, int(7), int(0)), Ok(int(0)));
    assert_eq!(binary(BinOp::Mod, int(-7), int(3)), Ok(int(-1)));
    assert_eq!(binary(BinOp::Pow, int(2), int(10)), Ok(Value::Real(1024.0)));
    assert_eq!(
        binary(BinOp::Add, Value::Time(1500), Value::Time(500)),
        Ok(Value::Time(2000))
    );
    assert_eq!(
        binary(BinOp::Mul, Value::Time(1000), Value::Real(1.5)),
        Ok(Value::Time(1500))
    );
    assert!(binary(BinOp::Add, Value::Bool(true), int(1)).is_err());
    assert!(binary(BinOp::Add, Value::Str("a".into()), Value::Str("b".into())).is_err());
}

#[test]
fn comparisons_and_logic() {
    let int = Value::Int;
    assert_eq!(
        binary(BinOp::Lt, int(1), Value::Real(1.5)),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        binary(BinOp::Ge, Value::Time(5), Value::Time(5)),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        binary(BinOp::Eq, Value::Real(f64::NAN), Value::Real(f64::NAN)),
        Ok(Value::Bool(false))
    );
    assert_eq!(
        binary(BinOp::Ne, Value::Real(f64::NAN), int(1)),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        binary(BinOp::Lt, Value::Str("a".into()), Value::Str("b".into())),
        Ok(Value::Bool(true))
    );
    assert!(binary(BinOp::Lt, Value::Str("a".into()), int(1)).is_err());
    assert_eq!(
        binary(BinOp::And, int(0b1100), int(0b1010)),
        Ok(int(0b1000))
    );
    assert_eq!(
        binary(BinOp::Xor, Value::Bool(true), Value::Bool(true)),
        Ok(Value::Bool(false))
    );
    assert_eq!(
        binary(BinOp::And, Value::Bool(true), int(4)),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        unary(UnOp::Not, int(0x00FF), Some((16, false))),
        Ok(int(0xFF00))
    );
    assert_eq!(unary(UnOp::Not, int(0), None), Ok(int(-1)));
    assert_eq!(
        binary(
            BinOp::Eq,
            Value::Array(vec![int(1)]),
            Value::Array(vec![int(1)])
        ),
        Ok(Value::Bool(true))
    );
}

#[test]
fn conversions() {
    assert_eq!(
        convert(&Type::STRING, Value::Int(42)),
        Ok(Value::Str("42".into()))
    );
    assert_eq!(
        convert(&Type::STRING, Value::Bool(true)),
        Ok(Value::Str("TRUE".into()))
    );
    assert_eq!(
        convert(&Type::INT, Value::Str(" 42 ".into())),
        Ok(Value::Int(42))
    );
    assert_eq!(
        convert(&Type::Real, Value::Str("1.5".into())),
        Ok(Value::Real(1.5))
    );
    assert!(convert(&Type::INT, Value::Str("x".into())).is_err());
    assert_eq!(convert(&Type::Time, Value::Int(250)), Ok(Value::Time(250)));
    assert_eq!(convert(&Type::DINT, Value::Time(250)), Ok(Value::Int(250)));
}

#[test]
fn ulint_above_2_63_and_ltime_in_nanoseconds() {
    let top = Value::Big(u64::MAX);
    assert_eq!(Type::ULINT.coerce(Value::Int(-1)), Ok(top.clone()));
    assert_eq!(
        binary(BinOp::Add, top.clone(), Value::Int(1)).and_then(|v| Type::ULINT.coerce(v)),
        Ok(Value::Int(0))
    );
    assert_eq!(
        binary(BinOp::Gt, top.clone(), Value::Int(i64::MAX)),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        convert(&Type::STRING, top),
        Ok(Value::Str(u64::MAX.to_string()))
    );
    assert_eq!(
        convert(&Type::LTime, Value::Time(2)),
        Ok(Value::LTime(2_000_000))
    );
    // A span comes to the nearest millisecond.
    assert_eq!(
        convert(&Type::Time, Value::LTime(2_499_999)),
        Ok(Value::Time(2))
    );
    assert_eq!(
        convert(&Type::Time, Value::LTime(2_500_000)),
        Ok(Value::Time(3))
    );
    assert_eq!(Value::LTime(1_000_005).to_string(), "LT#1000005ns");
}

#[test]
fn a_string_of_a_length_keeps_so_many_characters() {
    let four = Type::Str(Text {
        max: Some(4),
        coding: Coding::Utf8,
    });
    assert_eq!(
        four.coerce(Value::Str("d\u{e9}j\u{e0} vu".into())),
        Ok(Value::Str("d\u{e9}j\u{e0}".into()))
    );
    let long = "x".repeat(STRING_LIMIT as usize + 5);
    let Ok(Value::Str(kept)) = Type::STRING.coerce(Value::Str(long)) else {
        panic!()
    };
    assert_eq!(kept.len(), STRING_LIMIT as usize);
}
