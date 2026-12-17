//! What the fourth edition of IEC 61131-3 brought: `ASSERT`, mutexes and semaphores, UTF-8
//! strings, strings as bytes, properties; and what the third had that the emulator lacked:
//! edges of inputs, typed counters and timers, byte order, validation, charts written as
//! text, `LTIME` in nanoseconds and `ULINT` above 2^63.

use plc_emu_st::{Instructions, Machine, NoHost, Trigger, Value, parse};

fn build(source: &str) -> Machine {
    let unit = parse(source, "test.st").unwrap_or_else(|error| panic!("{error}"));
    Machine::build(&[&unit], &[], &mut NoHost::default()).unwrap_or_else(|error| panic!("{error}"))
}

fn run(source: &str) -> Machine {
    let mut machine = build(source);
    machine
        .scan(&mut NoHost::default())
        .unwrap_or_else(|error| panic!("{error}"));
    machine
}

fn build_error(source: &str) -> String {
    let unit = match parse(source, "test.st") {
        Ok(unit) => unit,
        Err(error) => return error.to_string(),
    };
    Machine::build(&[&unit], &[], &mut NoHost::default())
        .unwrap_err()
        .to_string()
}

fn scan_at(machine: &mut Machine, now_ms: i64) {
    let mut host = NoHost {
        now_ms,
        ..NoHost::default()
    };
    machine
        .scan(&mut host)
        .unwrap_or_else(|error| panic!("{error}"));
}

fn int(machine: &Machine, name: &str) -> i64 {
    match machine.watch(name) {
        Some(Value::Int(n)) => n,
        other => panic!("{name} is {other:?}"),
    }
}

fn flag(machine: &Machine, name: &str) -> bool {
    match machine.watch(name) {
        Some(Value::Bool(b)) => b,
        other => panic!("{name} is {other:?}"),
    }
}

fn text(machine: &Machine, name: &str) -> String {
    match machine.watch(name) {
        Some(Value::Str(s)) => s,
        other => panic!("{name} is {other:?}"),
    }
}

#[test]
fn an_input_of_r_edge_or_f_edge_sees_the_edge() {
    let mut m = build(
        "
        FUNCTION_BLOCK Count
            VAR_INPUT up : BOOL R_EDGE; down : BOOL F_EDGE; END_VAR
            VAR_OUTPUT rises, falls : INT; END_VAR
            IF up THEN rises := rises + 1; END_IF;
            IF down THEN falls := falls + 1; END_IF;
        END_FUNCTION_BLOCK
        PROGRAM P
            VAR c : Count; x : BOOL; n : INT; END_VAR
            n := n + 1;
            x := n = 2 OR n = 3 OR n = 5;
            c(up := x, down := x);
        END_PROGRAM",
    );
    for _ in 0..6 {
        scan_at(&mut m, 0);
    }
    assert_eq!(int(&m, "P.c.rises"), 2);
    assert_eq!(int(&m, "P.c.falls"), 2);
    // What sees the edge is the emulator's own.
    assert!(m.variables().iter().all(|(name, _)| !name.contains(' ')));
    let error =
        build_error("FUNCTION F : INT VAR_INPUT x : BOOL R_EDGE; END_VAR F := 1; END_FUNCTION");
    assert!(error.contains("remembers nothing"), "{error}");
    let error =
        build_error("FUNCTION_BLOCK B VAR_INPUT x : INT R_EDGE; END_VAR END_FUNCTION_BLOCK");
    assert!(error.contains("of type BOOL"), "{error}");
}

#[test]
fn typed_counters_and_timers_and_the_long_names_of_their_parameters() {
    let mut m = build(
        "
        PROGRAM P
            VAR
                up : CTU_DINT; down : CTD_ULINT; t : TON_LTIME; latch : SR; c : CTU;
                elapsed : LTIME; n : DINT;
            END_VAR
            up(CU := NOT up.CU, PV := 100000);
            down(CD := NOT down.CD, LOAD := up.CV = 1, PV := ULINT#18446744073709551615);
            t(IN := TRUE, PT := LTIME#1ms);
            elapsed := t.ET;
            latch(SET1 := up.CV = 2, RESET := FALSE);
            c(CU := TRUE, RESET := FALSE, PV := 1);
            n := up.CV;
        END_PROGRAM",
    );
    for ms in 0..4 {
        scan_at(&mut m, ms);
    }
    assert_eq!(int(&m, "P.n"), 2);
    assert_eq!(
        m.watch("P.down.CV"),
        Some(Value::Big(18_446_744_073_709_551_614))
    );
    assert!(flag(&m, "P.t.Q"));
    assert_eq!(m.watch("P.elapsed"), Some(Value::LTime(1_000_000)));
    assert!(flag(&m, "P.latch.Q1"));
    assert!(flag(&m, "P.c.Q"));
}

#[test]
fn ltime_counts_nanoseconds_and_ulint_goes_above_2_63() {
    let m = run("
        PROGRAM P
            VAR
                t : LTIME := LTIME#1ms5ns; ns, ms : LINT; short : TIME;
                big : ULINT := ULINT#18446744073709551615; half : ULINT; wrapped : ULINT;
                kind : INT; above : BOOL;
            END_VAR
            ns := LTIME_TO_LINT(t);
            short := LTIME_TO_TIME(t);
            ms := TIME_TO_LINT(short);
            half := big / 2;
            wrapped := big + 1;
            above := big > half;
            CASE big OF
                18446744073709551615: kind := 1;
            ELSE
                kind := 2;
            END_CASE;
        END_PROGRAM");
    assert_eq!(int(&m, "P.ns"), 1_000_005);
    assert_eq!(int(&m, "P.ms"), 1);
    assert_eq!(
        m.watch("P.half"),
        Some(Value::Int(9_223_372_036_854_775_807))
    );
    assert_eq!(int(&m, "P.wrapped"), 0);
    assert!(flag(&m, "P.above"));
    assert_eq!(int(&m, "P.kind"), 1);
}

#[test]
fn byte_order_and_validation() {
    let m = run("
        PROGRAM P
            VAR
                w : WORD := 16#1234; big, back, same : WORD; d : DINT; r : REAL;
                ok, nan, bcd, not_bcd : BOOL;
            END_VAR
            big := TO_BIG_ENDIAN(w);
            back := FROM_BIG_ENDIAN(big);
            same := TO_LITTLE_ENDIAN(w);
            d := TO_BIG_ENDIAN(DINT#1);
            r := 1.5;
            ok := IS_VALID(r);
            r := SQRT(-1.0);
            nan := IS_VALID(r);
            bcd := IS_VALID_BCD(WORD#16#1234);
            not_bcd := IS_VALID_BCD(BYTE#16#1A);
        END_PROGRAM");
    assert_eq!(int(&m, "P.big"), 0x3412);
    assert_eq!(int(&m, "P.back"), 0x1234);
    assert_eq!(int(&m, "P.same"), 0x1234);
    assert_eq!(int(&m, "P.d"), 0x0100_0000);
    assert!(flag(&m, "P.ok"));
    assert!(!flag(&m, "P.nan"));
    assert!(flag(&m, "P.bcd"));
    assert!(!flag(&m, "P.not_bcd"));
    let error = build_error("PROGRAM P VAR w : WORD; END_VAR w := TO_BIG_ENDIAN(5); END_PROGRAM");
    assert!(error.contains("INT#16#1234"), "{error}");
}

const CHART: &str = "
    PROGRAM P
        VAR n : INT; filled, alarm, pulse : BOOL; END_VAR
        INITIAL_STEP Idle: END_STEP
        STEP Fill: count(N); filled(S); pulse(P); alarm(D, T#250ms); END_STEP
        STEP Done: filled(R); END_STEP
        TRANSITION FROM Idle TO Fill := TRUE; END_TRANSITION
        TRANSITION full (PRIORITY := 1) FROM Fill TO Done := n >= 3; END_TRANSITION
        TRANSITION FROM Fill TO Idle := n >= 3; END_TRANSITION
        TRANSITION FROM Done TO Idle := FALSE; END_TRANSITION
        ACTION count: n := n + 1; END_ACTION
    END_PROGRAM";

#[test]
fn a_chart_written_as_text_runs_its_steps_and_actions() {
    let mut m = build(CHART);
    scan_at(&mut m, 0);
    assert!(flag(&m, "P.Idle.X"));
    scan_at(&mut m, 100);
    assert!(flag(&m, "P.Fill.X") && !flag(&m, "P.Idle.X"));
    // P: on in the scan the step is entered.
    assert!(flag(&m, "P.filled") && flag(&m, "P.pulse"));
    scan_at(&mut m, 200);
    assert!(!flag(&m, "P.pulse") && !flag(&m, "P.alarm"));
    scan_at(&mut m, 400);
    // D: on once the step has been active long enough.
    assert!(flag(&m, "P.alarm"));
    assert_eq!(int(&m, "P.n"), 3);
    scan_at(&mut m, 500);
    // The transition of the higher priority wins; R resets what S set.
    assert!(flag(&m, "P.Done.X") && !flag(&m, "P.Idle.X"));
    assert!(!flag(&m, "P.filled") && !flag(&m, "P.alarm"));
    assert_eq!(m.watch("P.Done.T"), Some(Value::Time(0)));
    scan_at(&mut m, 700);
    assert_eq!(m.watch("P.Done.T"), Some(Value::Time(200)));
}

#[test]
fn simultaneous_steps_and_charts_in_function_blocks() {
    let mut m = build(
        "
        FUNCTION_BLOCK Pair
            VAR_OUTPUT a, b : INT; END_VAR
            INITIAL_STEP S0: END_STEP
            STEP S1: inc_a(N); END_STEP
            STEP S2: inc_b(N); END_STEP
            STEP S3: END_STEP
            TRANSITION FROM S0 TO (S1, S2) := TRUE; END_TRANSITION
            TRANSITION FROM (S1, S2) TO S3 := a >= 2; END_TRANSITION
            ACTION inc_a: a := a + 1; END_ACTION
            ACTION inc_b: b := b + 1; END_ACTION
        END_FUNCTION_BLOCK
        PROGRAM P VAR one, two : Pair; END_VAR one(); END_PROGRAM",
    );
    for ms in 0..5 {
        scan_at(&mut m, ms);
    }
    assert_eq!((int(&m, "P.one.a"), int(&m, "P.one.b")), (2, 2));
    assert!(flag(&m, "P.one.S3.X"));
    assert!(!flag(&m, "P.two.S0.X"));
    let refused = [
        ("PROGRAM P STEP A: END_STEP END_PROGRAM", "INITIAL_STEP"),
        (
            "PROGRAM P INITIAL_STEP A: END_STEP TRANSITION FROM A TO B := TRUE; END_TRANSITION \
             END_PROGRAM",
            "B is no step",
        ),
        (
            "PROGRAM P INITIAL_STEP A: x(L); END_STEP END_PROGRAM",
            "takes a duration",
        ),
        (
            "FUNCTION F : INT INITIAL_STEP A: END_STEP END_FUNCTION",
            "cannot be a chart",
        ),
        (
            "PROGRAM P VAR x : INT; END_VAR x := 1; INITIAL_STEP A: END_STEP END_PROGRAM",
            "a body of its own",
        ),
    ];
    for (source, says) in refused {
        let error = build_error(source);
        assert!(error.contains(says), "{source}: {error}");
    }
}

#[test]
fn strings_of_a_length_and_of_utf_8() {
    let m = run("
        PROGRAM P
            VAR
                s : STRING[4]; u : USTRING; c : UCHAR; w : WCHAR;
                max, cut, units, chars, wide : DINT;
            END_VAR
            s := 'abcdef';
            cut := LEN(s);
            max := LEN_MAX(s);
            u := U#'d${E9}j${E0}';
            u := CONCAT(u, U#' vu');
            units := LEN_CODE_UNIT(u);
            chars := LEN(u);
            c := UCHAR#'A';
            w := \"x\";
            wide := LEN_CODE_UNIT(WSTRING#\"ab\");
        END_PROGRAM");
    assert_eq!(text(&m, "P.s"), "abcd");
    assert_eq!(int(&m, "P.cut"), 4);
    assert_eq!(int(&m, "P.max"), 4);
    assert_eq!(text(&m, "P.u"), "déjà vu");
    assert_eq!(int(&m, "P.chars"), 7);
    assert_eq!(int(&m, "P.units"), 9);
    assert_eq!(text(&m, "P.c"), "A");
    assert_eq!(text(&m, "P.w"), "x");
    assert_eq!(int(&m, "P.wide"), 2);
}

#[test]
fn strings_to_arrays_of_bytes_and_back() {
    let m = run("
        PROGRAM P
            VAR
                b : ARRAY[0..3] OF BYTE; u : ARRAY[0..2] OF BYTE; w : ARRAY[0..3] OF BYTE;
                s, t : STRING; first, second, last : BYTE;
            END_VAR
            STRING_TO_ARRAY_OF_BYTE('AB', b);
            u := USTRING_TO_ARRAY_OF_BYTE(U#'${E9}');
            w := WSTRING_TO_ARRAY_OF_BYTE(\"A\");
            s := ARRAY_OF_BYTE_TO_STRING(b);
            first := u[0]; second := u[1]; last := b[3];
            t := ARRAY_OF_BYTE_TO_STRING(w);
        END_PROGRAM");
    assert_eq!((int(&m, "P.b[0]"), int(&m, "P.b[1]")), (65, 66));
    assert_eq!(int(&m, "P.last"), 0);
    assert_eq!((int(&m, "P.first"), int(&m, "P.second")), (0xC3, 0xA9));
    assert_eq!((int(&m, "P.w[0]"), int(&m, "P.w[1]")), (65, 0));
    assert_eq!(text(&m, "P.s"), "AB");
    assert_eq!(text(&m, "P.t"), "A");
    let error = build_error(
        "PROGRAM P VAR n : ARRAY[0..1] OF INT; END_VAR STRING_TO_ARRAY_OF_BYTE('A', n); \
         END_PROGRAM",
    );
    assert!(error.contains("not an array of bytes"), "{error}");
}

#[test]
fn a_failed_assert_tells_the_host_and_the_program_goes_on() {
    let mut m = build(
        "
        PROGRAM P
            VAR n : INT := 120; after : BOOL; END_VAR
            ASSERT(n < 100);
            ASSERT(IN := n > 0);
            ASSERT(NOT after);
            after := TRUE;
        END_PROGRAM",
    );
    let mut host = NoHost::default();
    m.scan(&mut host).unwrap();
    assert_eq!(host.log, ["test.st:4:13: ASSERT n < 100 failed: 120 < 100"]);
    m.scan(&mut host).unwrap();
    assert_eq!(host.log.len(), 3);
    assert_eq!(host.log[2], "test.st:6:13: ASSERT NOT after failed");
}

#[test]
fn a_mutex_and_a_semaphore() {
    let m = run("
        PROGRAM P
            VAR
                m : MUTEX; s : SEMA;
                first, again, freed, last, extra, taken, empty, given : BOOL; count : UDINT;
            END_VAR
            first := m.LOCK();
            again := MUTEX_LOCK(m);
            count := m.LOCK_COUNT;
            freed := m.UNLOCK();
            last := m.UNLOCK();
            extra := m.UNLOCK();
            empty := s.TRY_ACQUIRE();
            given := SEMA_RELEASE(s);
            taken := s.TRY_ACQUIRE();
        END_PROGRAM");
    assert!(flag(&m, "P.first") && flag(&m, "P.again"));
    assert_eq!(int(&m, "P.count"), 2);
    assert!(flag(&m, "P.freed") && flag(&m, "P.last") && !flag(&m, "P.extra"));
    assert!(!flag(&m, "P.empty") && flag(&m, "P.given") && flag(&m, "P.taken"));
    assert_eq!(int(&m, "P.m.LOCK_COUNT"), 0);
}

#[test]
fn a_program_that_would_wait_for_a_mutex_stops() {
    let source = "
        VAR_GLOBAL m : MUTEX; s : SEMA; END_VAR
        PROGRAM Keep VAR got : BOOL; END_VAR got := m.TRYLOCK(); END_PROGRAM
        PROGRAM Want VAR tried : BOOL; END_VAR tried := m.TRYLOCK(); m.LOCK(); END_PROGRAM
        PROGRAM Take s.ACQUIRE(); END_PROGRAM
        CONFIGURATION C
            TASK T(PRIORITY := 1);
            PROGRAM K WITH T : Keep;
            PROGRAM W WITH T : Want;
            PROGRAM A WITH T : Take;
        END_CONFIGURATION";
    let mut m = build(source);
    let mut host = NoHost::default();
    m.run(0, &mut host).unwrap();
    let error = m.run(1, &mut host).unwrap_err().to_string();
    assert!(error.contains("LOCK: K holds the mutex"), "{error}");
    assert!(!flag(&m, "W.tried"));
    let error = m.run(2, &mut host).unwrap_err().to_string();
    assert!(error.contains("TRY_ACQUIRE"), "{error}");
}

/// A host whose clock moves with the instructions: an interval task comes due in the middle of
/// a long program.
struct Timed {
    now_ms: i64,
    next_ms: i64,
}

impl plc_emu_st::Host for Timed {
    fn load(&mut self, _: u32, _: &[usize]) -> Value {
        Value::default()
    }

    fn store(&mut self, _: u32, _: &[usize], _: Value) {}

    fn now_ms(&mut self) -> i64 {
        self.now_ms
    }

    fn due(&mut self, _: usize, _: Trigger, spent: &Instructions) -> Option<i64> {
        let at = self.now_ms + spent.total() as i64;
        (at >= self.next_ms).then(|| {
            self.next_ms += 50;
            at
        })
    }
}

#[test]
fn no_task_interrupts_a_program_that_holds_a_mutex() {
    let mut m = build(
        "
        VAR_GLOBAL turns, ticks : INT; seen : ARRAY[1..100] OF INT; m : MUTEX; END_VAR
        PROGRAM Long
            VAR i : INT; END_VAR
            m.LOCK();
            FOR i := 1 TO 40 DO turns := turns + 1; END_FOR;
            m.UNLOCK();
            FOR i := 1 TO 40 DO turns := turns + 1; END_FOR;
        END_PROGRAM
        PROGRAM Tick
            ticks := ticks + 1;
            seen[ticks] := turns;
        END_PROGRAM
        CONFIGURATION C
            TASK Slow(INTERVAL := T#1s, PRIORITY := 9);
            TASK Fast(INTERVAL := T#50ms, PRIORITY := 0);
            PROGRAM L WITH Slow : Long;
            PROGRAM T WITH Fast : Tick;
        END_CONFIGURATION",
    );
    let mut host = Timed {
        now_ms: 0,
        next_ms: 50,
    };
    m.run(1, &mut host).unwrap();
    assert_eq!(int(&m, "turns"), 80);
    assert!(int(&m, "seen[1]") >= 40, "{}", int(&m, "seen[1]"));
}

#[test]
fn properties_get_and_set() {
    let m = run("
        FUNCTION_BLOCK Tank
            VAR stored : INT; END_VAR
            PROPERTY_GET Level : INT Level := stored * 2; END_PROPERTY
            PROPERTY_SET Level : INT stored := Level; END_PROPERTY
            PROPERTY_GET Full : BOOL Full := Level >= 10; END_PROPERTY
        END_FUNCTION_BLOCK
        PROGRAM P
            VAR t : Tank; n : INT; full : BOOL; END_VAR
            t.Level := 5;
            n := t.Level;
            full := t.Full;
        END_PROGRAM");
    assert_eq!(int(&m, "P.n"), 10);
    assert!(flag(&m, "P.full"));
    let error = build_error(
        "FUNCTION_BLOCK B PROPERTY_GET Size : INT Size := 1; END_PROPERTY END_FUNCTION_BLOCK
         PROGRAM P VAR b : B; END_VAR b.Size := 2; END_PROGRAM",
    );
    assert!(error.contains("is only read"), "{error}");
    let error = build_error(
        "FUNCTION_BLOCK B VAR size : INT; END_VAR
         PROPERTY_GET Size : INT Size := size; END_PROPERTY END_FUNCTION_BLOCK",
    );
    assert!(error.contains("takes a name of its own"), "{error}");
}

#[test]
fn named_values_and_the_defaults_of_types() {
    let m = run("
        TYPE
            Colors : DWORD (Red := 16#00FF0000, Green := 16#0000FF00) := Green;
            Level : INT := 5;
            Mode : (Off, Slow, Fast) := Slow;
            Levels : ARRAY[1..2] OF Level;
        END_TYPE
        PROGRAM P
            VAR c : Colors; d : DWORD; l : Level; m : Mode; slow : BOOL; ls : Levels; END_VAR
            d := c OR Colors#Red;
            slow := m = Mode#Slow;
        END_PROGRAM");
    assert_eq!(int(&m, "P.d"), 0x00FF_FF00);
    assert_eq!(int(&m, "P.l"), 5);
    assert!(flag(&m, "P.slow"));
    assert_eq!(int(&m, "P.ls[2]"), 5);
}

#[test]
fn what_is_in_an_internal_namespace_is_for_the_one_around_it() {
    let source = "
        NAMESPACE Outer
            NAMESPACE INTERNAL Inner
                FUNCTION Two : INT Two := 2; END_FUNCTION
            END_NAMESPACE
            FUNCTION Four : INT Four := Inner.Two() * 2; END_FUNCTION
        END_NAMESPACE";
    let m = run(&format!(
        "{source} PROGRAM P VAR n : INT; END_VAR n := Outer.Four(); END_PROGRAM"
    ));
    assert_eq!(int(&m, "P.n"), 4);
    let error = build_error(&format!(
        "{source} PROGRAM P VAR n : INT; END_VAR n := Outer.Inner.Two(); END_PROGRAM"
    ));
    assert!(error.contains("TWO"), "{error}");
}

#[test]
fn typed_functions_truncation_and_negated_outputs() {
    let m = run("
        PROGRAM P
            VAR
                a : INT; t, u : DINT; s : LREAL; t2 : TON; off : BOOL; up : CTU; done : BOOL;
                rel : RS;
            END_VAR
            a := ADD_INT(30000, 2767);
            t := LREAL_TRUNC_DINT(2.9);
            u := TRUNC_DINT(-2.5);
            s := MUL_LREAL(1.5, 2);
            t2(IN := FALSE, PT := T#1s, NOT Q => off);
            up(CU := TRUE, PV := 5, NOT Q => done);
            rel(SET := TRUE, RESET1 := FALSE);
        END_PROGRAM");
    assert_eq!(int(&m, "P.a"), 32767);
    assert_eq!((int(&m, "P.t"), int(&m, "P.u")), (2, -2));
    assert_eq!(m.watch("P.s"), Some(Value::Real(3.0)));
    assert!(flag(&m, "P.off") && flag(&m, "P.done"));
    assert!(flag(&m, "P.rel.Q1"));
}

#[test]
fn structures_with_relative_addresses_and_repeated_constants() {
    let m = run("
        VAR_GLOBAL CONSTANT N : INT := 4; END_VAR
        TYPE Head : STRUCT
            code AT %B0 : INT;
            length AT %B2 : USINT;
            urgent AT %X3.0 : BOOL;
        END_STRUCT; END_TYPE
        PROGRAM P
            VAR h : Head; a : ARRAY[0..N - 1] OF INT := [N(7)]; END_VAR
            h.code := 258; h.urgent := TRUE;
        END_PROGRAM");
    assert_eq!(int(&m, "P.h.code"), 258);
    assert!(flag(&m, "P.h.urgent"));
    assert_eq!(int(&m, "P.a[3]"), 7);
}
