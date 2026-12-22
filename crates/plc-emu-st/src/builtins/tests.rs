use super::*;
use crate::value::{Coding, Value};

fn call(name: &str, args: &[Value]) -> Result<Value, String> {
    pure(Builtin::lookup(name).unwrap(), args, None)
}

#[test]
fn numbers() {
    let (int, real) = (Value::Int, Value::Real);
    assert_eq!(call("ABS", &[int(-5)]), Ok(int(5)));
    assert_eq!(call("SQRT", &[real(9.0)]), Ok(real(3.0)));
    assert_eq!(call("MAX", &[int(1), real(2.5), int(2)]), Ok(real(2.5)));
    assert_eq!(call("MIN", &[int(1), real(2.5)]), Ok(int(1)));
    assert_eq!(call("LIMIT", &[int(0), int(15), int(10)]), Ok(int(10)));
    assert_eq!(
        call("LIMIT", &[real(0.0), real(-3.0), real(10.0)]),
        Ok(real(0.0))
    );
    assert_eq!(
        call("SEL", &[Value::Bool(true), int(1), int(2)]),
        Ok(int(2))
    );
    assert_eq!(call("MUX", &[int(1), int(10), int(20)]), Ok(int(20)));
    assert!(call("MUX", &[int(2), int(10), int(20)]).is_err());
    assert_eq!(call("TRUNC", &[real(-2.7)]), Ok(int(-2)));
    assert_eq!(call("ROUND", &[real(2.5)]), Ok(int(2)));
    assert_eq!(call("ROUND", &[real(-3.5)]), Ok(int(-4)));
    assert_eq!(call("ADD", &[int(1), int(2), int(3)]), Ok(int(6)));
    assert_eq!(call("GT", &[int(3), int(2), int(1)]), Ok(Value::Bool(true)));
    assert_eq!(
        call("GT", &[int(3), int(2), int(2)]),
        Ok(Value::Bool(false))
    );
    assert!(call("SQRT", &[Value::Str("x".into())]).is_err());
    assert!(call("SQRT", &[]).is_err());
}

#[test]
fn shifts_stay_in_their_width() {
    let word = Some((16, false));
    let shift = |name: &str, x: i64, n: i64| {
        pure(
            Builtin::lookup(name).unwrap(),
            &[Value::Int(x), Value::Int(n)],
            word,
        )
    };
    assert_eq!(shift("SHL", 0x8001, 1), Ok(Value::Int(0x0002)));
    assert_eq!(shift("SHR", 0x8001, 1), Ok(Value::Int(0x4000)));
    assert_eq!(shift("ROL", 0x8001, 1), Ok(Value::Int(0x0003)));
    assert_eq!(shift("ROR", 0x8001, 1), Ok(Value::Int(0xC000)));
    assert_eq!(shift("ROL", 0x1234, 16), Ok(Value::Int(0x1234)));
    assert_eq!(shift("SHL", 1, 16), Ok(Value::Int(0)));
    assert_eq!(
        call("SHL", &[Value::Int(1), Value::Int(40)]),
        Ok(Value::Int(1 << 40))
    );
}

#[test]
fn strings() {
    let s = |text: &str| Value::Str(text.into());
    assert_eq!(call("LEN", &[s("hello")]), Ok(Value::Int(5)));
    assert_eq!(call("CONCAT", &[s("ab"), s("cd"), s("e")]), Ok(s("abcde")));
    assert_eq!(call("LEFT", &[s("hello"), Value::Int(2)]), Ok(s("he")));
    assert_eq!(call("RIGHT", &[s("hello"), Value::Int(2)]), Ok(s("lo")));
    assert_eq!(
        call("MID", &[s("hello"), Value::Int(3), Value::Int(2)]),
        Ok(s("ell"))
    );
    assert_eq!(call("FIND", &[s("hello"), s("ll")]), Ok(Value::Int(3)));
    assert_eq!(call("FIND", &[s("hello"), s("x")]), Ok(Value::Int(0)));
    assert_eq!(
        call("INSERT", &[s("ABC"), s("XY"), Value::Int(2)]),
        Ok(s("ABXYC"))
    );
    assert_eq!(
        call("INSERT", &[s("ABC"), s("XY"), Value::Int(9)]),
        Ok(s("ABCXY"))
    );
    assert_eq!(
        call("DELETE", &[s("ABXYC"), Value::Int(2), Value::Int(3)]),
        Ok(s("ABC"))
    );
    assert_eq!(
        call("DELETE", &[s("ABC"), Value::Int(5), Value::Int(2)]),
        Ok(s("A"))
    );
    assert_eq!(
        call(
            "REPLACE",
            &[s("ABCDE"), s("X"), Value::Int(2), Value::Int(3)]
        ),
        Ok(s("ABXE"))
    );
    assert_eq!(
        call("BCD_TO_INT", &[Value::Int(0x1234)]),
        Ok(Value::Int(1234))
    );
    assert_eq!(
        call("WORD_BCD_TO_INT", &[Value::Int(0x0099)]),
        Ok(Value::Int(99))
    );
    assert!(call("BCD_TO_INT", &[Value::Int(0x12A4)]).is_err());
    assert_eq!(
        call("INT_TO_BCD", &[Value::Int(1234)]),
        Ok(Value::Int(0x1234))
    );
    assert!(call("INT_TO_BCD", &[Value::Int(-1)]).is_err());
    assert_eq!(
        pure(Builtin::ToBcd, &[Value::Int(9999)], Some((16, true))),
        Ok(Value::Int(0x9999))
    );
    assert!(pure(Builtin::ToBcd, &[Value::Int(10_000)], Some((16, true))).is_err());
}

fn timer(kind: StdFb) -> Vec<Value> {
    kind.fields().iter().map(|field| field.ty.zero()).collect()
}

#[test]
fn on_delay() {
    let mut t = timer(StdFb::Ton(false));
    t[1] = Value::Time(1000);
    t[0] = Value::Bool(true);
    step(StdFb::Ton(false), &mut t, 5000);
    assert_eq!((&t[2], &t[3]), (&Value::Bool(false), &Value::Time(0)));
    step(StdFb::Ton(false), &mut t, 5600);
    assert_eq!((&t[2], &t[3]), (&Value::Bool(false), &Value::Time(600)));
    step(StdFb::Ton(false), &mut t, 6000);
    assert_eq!((&t[2], &t[3]), (&Value::Bool(true), &Value::Time(1000)));
    step(StdFb::Ton(false), &mut t, 9000);
    assert_eq!((&t[2], &t[3]), (&Value::Bool(true), &Value::Time(1000)));
    t[0] = Value::Bool(false);
    step(StdFb::Ton(false), &mut t, 9100);
    assert_eq!((&t[2], &t[3]), (&Value::Bool(false), &Value::Time(0)));
}

#[test]
fn off_delay_and_pulse() {
    let mut t = timer(StdFb::Tof(false));
    t[1] = Value::Time(1000);
    step(StdFb::Tof(false), &mut t, 0);
    assert_eq!(t[2], Value::Bool(false));
    t[0] = Value::Bool(true);
    step(StdFb::Tof(false), &mut t, 100);
    assert_eq!(t[2], Value::Bool(true));
    t[0] = Value::Bool(false);
    step(StdFb::Tof(false), &mut t, 200);
    step(StdFb::Tof(false), &mut t, 1100);
    assert_eq!((&t[2], &t[3]), (&Value::Bool(true), &Value::Time(900)));
    step(StdFb::Tof(false), &mut t, 1200);
    assert_eq!((&t[2], &t[3]), (&Value::Bool(false), &Value::Time(1000)));

    let mut p = timer(StdFb::Tp(false));
    p[1] = Value::Time(500);
    p[0] = Value::Bool(true);
    step(StdFb::Tp(false), &mut p, 0);
    assert_eq!(p[2], Value::Bool(true));
    // Letting go of the input does not cut the pulse short.
    p[0] = Value::Bool(false);
    step(StdFb::Tp(false), &mut p, 300);
    assert_eq!((&p[2], &p[3]), (&Value::Bool(true), &Value::Time(300)));
    step(StdFb::Tp(false), &mut p, 500);
    assert_eq!((&p[2], &p[3]), (&Value::Bool(false), &Value::Time(0)));
    p[0] = Value::Bool(true);
    step(StdFb::Tp(false), &mut p, 600);
    assert_eq!(p[2], Value::Bool(true));
}

#[test]
fn edges_counters_and_latches() {
    let mut edge = timer(StdFb::RTrig);
    let mut seen = Vec::new();
    for clock in [false, true, true, false, true] {
        edge[0] = Value::Bool(clock);
        step(StdFb::RTrig, &mut edge, 0);
        seen.push(edge[1] == Value::Bool(true));
    }
    assert_eq!(seen, [false, true, false, false, true]);

    let mut counter = timer(StdFb::Ctu(Count::Int));
    counter[2] = Value::Int(2);
    for up in [true, true, false, true, false, true] {
        counter[0] = Value::Bool(up);
        step(StdFb::Ctu(Count::Int), &mut counter, 0);
    }
    // Three rising edges: a held input counts once.
    assert_eq!(
        (&counter[3], &counter[4]),
        (&Value::Bool(true), &Value::Int(3))
    );
    counter[1] = Value::Bool(true);
    step(StdFb::Ctu(Count::Int), &mut counter, 0);
    assert_eq!(
        (&counter[3], &counter[4]),
        (&Value::Bool(false), &Value::Int(0))
    );

    let mut latch = timer(StdFb::Rs);
    latch[0] = Value::Bool(true);
    step(StdFb::Rs, &mut latch, 0);
    assert_eq!(latch[2], Value::Bool(true));
    latch[0] = Value::Bool(false);
    step(StdFb::Rs, &mut latch, 0);
    assert_eq!(latch[2], Value::Bool(true));
    latch[1] = Value::Bool(true);
    step(StdFb::Rs, &mut latch, 0);
    assert_eq!(latch[2], Value::Bool(false));
}

#[test]
fn a_mutex_has_one_owner_and_a_semaphore_counts() {
    let mut mutex = timer(StdFb::Mutex);
    assert_eq!(operate(Operation::Lock, &mut mutex, 1), Ok((true, 1)));
    // Its owner takes it again; another would have to wait.
    assert_eq!(operate(Operation::Lock, &mut mutex, 1), Ok((true, 0)));
    assert_eq!(operate(Operation::Lock, &mut mutex, 2), Err(1));
    assert_eq!(operate(Operation::TryLock, &mut mutex, 2), Ok((false, 0)));
    assert_eq!(operate(Operation::Unlock, &mut mutex, 2), Ok((false, 0)));
    assert_eq!(operate(Operation::Unlock, &mut mutex, 1), Ok((true, 0)));
    assert_eq!(operate(Operation::Unlock, &mut mutex, 1), Ok((true, -1)));
    assert_eq!(mutex, [Value::Int(0), Value::Int(0)]);
    assert_eq!(operate(Operation::TryLock, &mut mutex, 2), Ok((true, 1)));

    let mut sema = timer(StdFb::Sema);
    assert_eq!(operate(Operation::Acquire, &mut sema, 1), Err(0));
    assert_eq!(operate(Operation::Release, &mut sema, 1), Ok((true, -1)));
    assert_eq!(operate(Operation::TryAcquire, &mut sema, 2), Ok((true, 1)));
    assert_eq!(operate(Operation::TryAcquire, &mut sema, 2), Ok((false, 0)));
}

#[test]
fn strings_as_bytes() {
    let bytes = |coding, text: &str, room: Option<i64>| -> Vec<i64> {
        let mut args = vec![Value::Str(text.into())];
        args.extend(room.map(Value::Int));
        match pure(Builtin::ToBytes(coding), &args, None) {
            Ok(Value::Array(items)) => items.iter().filter_map(Value::as_i64).collect(),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(
        bytes(Coding::Byte, "A\u{e9}\u{263a}", None),
        [65, 0xE9, i64::from(b'?')]
    );
    assert_eq!(bytes(Coding::Utf8, "\u{e9}", Some(3)), [0xC3, 0xA9, 0]);
    assert_eq!(bytes(Coding::Utf16, "AB", Some(3)), [65, 0, 66]);
    let text = |coding, items: &[i64]| {
        let array = Value::Array(items.iter().map(|b| Value::Int(*b)).collect());
        pure(Builtin::FromBytes(coding), &[array], None)
    };
    assert_eq!(
        text(Coding::Byte, &[65, 66, 0, 67]),
        Ok(Value::Str("AB".into()))
    );
    assert_eq!(
        text(Coding::Utf8, &[0xC3, 0xA9]),
        Ok(Value::Str("\u{e9}".into()))
    );
    assert_eq!(
        text(Coding::Utf16, &[65, 0, 0, 0, 66, 0]),
        Ok(Value::Str("A".into()))
    );
}
