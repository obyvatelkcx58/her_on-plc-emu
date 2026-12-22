use super::*;
use crate::{Direct, Pos, Value};

fn lex(source: &str) -> Vec<Tok> {
    let mut toks: Vec<Tok> = tokens(source, "t")
        .unwrap()
        .into_iter()
        .map(|(t, _)| t)
        .collect();
    assert_eq!(toks.pop(), Some(Tok::Eof));
    toks
}

#[test]
fn numbers() {
    assert_eq!(
        lex("42 1_000 16#FF 2#1010_1010 8#17"),
        [
            Tok::Int(42),
            Tok::Int(1000),
            Tok::Int(255),
            Tok::Int(170),
            Tok::Int(15)
        ]
    );
    assert_eq!(
        lex("1.5 2.0E-3 1e3 0.5"),
        [
            Tok::Real(1.5),
            Tok::Real(0.002),
            Tok::Real(1000.0),
            Tok::Real(0.5)
        ]
    );
    // A range is not a real number.
    assert_eq!(lex("1..5"), [Tok::Int(1), Tok::DotDot, Tok::Int(5)]);
    assert_eq!(
        lex("9223372036854775807 18446744073709551615 16#8000_0000_0000_0000"),
        [Tok::Int(i64::MAX), Tok::Big(u64::MAX), Tok::Big(1 << 63)]
    );
    assert!(tokens("18446744073709551616", "t").is_err());
    assert!(tokens("7#12", "t").is_err());
}

#[test]
fn durations_strings_and_typed_literals() {
    assert_eq!(
        lex("T#1h2m3s4ms TIME#500ms t#1.5s T#-250ms T#1d"),
        [3_723_004, 500, 1500, -250, 86_400_000].map(|ms| Tok::Time(Value::Time(ms)))
    );
    // Nanoseconds are an LTIME's: what is said to be one, or has a part of a millisecond.
    assert_eq!(
        lex("LT#1ms T#5ns LTIME#1s_2us3ns T#1.5us T#-1500us"),
        [1_000_000, 5, 1_000_002_003, 1500, -1_500_000].map(|ns| Tok::Time(Value::LTime(ns)))
    );
    assert!(tokens("LT#300000d", "t").is_err());
    assert_eq!(
        lex("'it$'s' 'a$Nb'"),
        [Tok::Str("it's".into()), Tok::Str("a\nb".into())]
    );
    assert_eq!(
        lex(r#"'$41$P${1F579}b' "$0041$2211${9}$42""#),
        [
            Tok::Str("A\u{c}\u{1F579}b".into()),
            Tok::Wide("A\u{2211}\tB".into())
        ]
    );
    for (bad, why) in [
        ("'$4g'", "$ takes two hex digits"),
        ("'${41'", "${ takes hex digits and a }"),
        ("'${110000}'", "no character has the code 110000"),
        ("'$z'", "unknown $ escape"),
    ] {
        let error = tokens(bad, "t").unwrap_err().to_string();
        assert!(error.contains(why), "{error}");
    }
    assert_eq!(
        lex("INT#5 real#1.5 BOOL#TRUE"),
        [
            Tok::Typed("INT".into()),
            Tok::Int(5),
            Tok::Typed("REAL".into()),
            Tok::Real(1.5),
            Tok::Typed("BOOL".into()),
            Tok::Word("TRUE".into())
        ]
    );
    assert!(tokens("T#5parsecs", "t").is_err());
}

#[test]
fn dates_and_times_of_day() {
    let shown: Vec<String> = lex(
        "D#2026-12-16 date#2026-12-16 TOD#14:30:00.5 TIME_OF_DAY#07:05:00 \
             DT#2026-12-16-14:30:00 DATE_AND_TIME#2026-12-16-14:30:00 LDT#1970-01-01-00:00:00",
    )
    .iter()
    .map(Tok::describe)
    .collect();
    assert_eq!(
        shown,
        [
            "D#2026-12-16",
            "D#2026-12-16",
            "TOD#14:30:00.500",
            "TOD#07:05:00",
            "DT#2026-12-16-14:30:00",
            "DT#2026-12-16-14:30:00",
            "LDT#1970-01-01-00:00:00"
        ]
    );
    // A - after the last digit is a subtraction, a . or a ) what follows.
    let shown: Vec<String> = lex("(D#2026-12-16-D#2026-12-01).x TOD#12:00:00-T#1h")
        .iter()
        .map(Tok::describe)
        .collect();
    assert_eq!(
        shown,
        [
            "(",
            "D#2026-12-16",
            "-",
            "D#2026-12-01",
            ")",
            ".",
            "X",
            "TOD#12:00:00",
            "-",
            "T#3600000ms"
        ]
    );
    let error = tokens("x := DT#2026-12-16;", "t").unwrap_err().to_string();
    assert!(
        error.contains("DT#2026-12-16 is not a literal such as DT#2026-12-16-14:30:00"),
        "{error}"
    );
    assert!(tokens("D#2026-13-01", "t").is_err());
}

#[test]
fn words_operators_and_comments() {
    assert_eq!(
        lex(
            "x := a_1 <> b; (* note (* nested *) *) y => z // end\n{attribute 'x'} ** <= >= & /* c */ ."
        ),
        [
            Tok::Word("X".into()),
            Tok::Assign,
            Tok::Word("A_1".into()),
            Tok::Ne,
            Tok::Word("B".into()),
            Tok::Semi,
            Tok::Word("Y".into()),
            Tok::Arrow,
            Tok::Word("Z".into()),
            Tok::Power,
            Tok::Le,
            Tok::Ge,
            Tok::Amp,
            Tok::Dot
        ]
    );
    assert!(tokens("(* open", "t").is_err());
}

#[test]
fn direct_addresses_and_positions() {
    let direct = |location, size, numbers: &[u32]| {
        let numbers = numbers.to_vec();
        Tok::Direct(Direct {
            location,
            size,
            numbers,
        })
    };
    assert_eq!(
        lex("%MW100 %qx0.3 %M5 %MD4 %IW2.5.7.1"),
        [
            direct('M', Some('W'), &[100]),
            direct('Q', Some('X'), &[0, 3]),
            direct('M', None, &[5]),
            direct('M', Some('D'), &[4]),
            direct('I', Some('W'), &[2, 5, 7, 1])
        ]
    );
    assert_eq!(
        lex("%I* %qx* w.%X3 w.%b1 p^.x a ?= b"),
        [
            Tok::OpenDirect('I'),
            Tok::OpenDirect('Q'),
            Tok::Word("W".into()),
            Tok::Dot,
            Tok::Part(1, 3),
            Tok::Word("W".into()),
            Tok::Dot,
            Tok::Part(8, 1),
            Tok::Word("P".into()),
            Tok::Caret,
            Tok::Dot,
            Tok::Word("X".into()),
            Tok::Word("A".into()),
            Tok::Attempt,
            Tok::Word("B".into())
        ]
    );
    let toks = tokens("a\n  b", "t").unwrap();
    assert_eq!(toks[1].1, Pos { line: 2, col: 3 });
    let error = tokens("a\n  !", "prog.st").unwrap_err();
    assert_eq!(error.to_string(), "prog.st:2:3: unexpected character '!'");
}

#[test]
fn spans_end_where_tokens_do() {
    let at = |line, col| Pos { line, col };
    let ends: Vec<(Pos, Pos)> = spans("x := 'é'; (* c *)\n  T#1s", "t")
        .unwrap()
        .into_iter()
        .map(|(_, from, to)| (from, to))
        .collect();
    assert_eq!(
        ends,
        [
            (at(1, 1), at(1, 2)),
            (at(1, 3), at(1, 5)),
            (at(1, 6), at(1, 9)),
            (at(1, 9), at(1, 10)),
            (at(2, 3), at(2, 7)),
            (at(2, 7), at(2, 7))
        ]
    );
}
