//! Whole programs through the parser and the machine.

use plc_emu_st::{
    Direct, Host, Instructions, Machine, NoHost, Resolver, Trigger, Type, Value, parse,
};

fn build(source: &str) -> Machine {
    let unit = parse(source, "test.st").unwrap();
    Machine::build(&[&unit], &[], &mut NoHost::default()).unwrap_or_else(|error| panic!("{error}"))
}

/// Builds the program and scans it once.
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

fn int(machine: &Machine, name: &str) -> i64 {
    match machine.watch(name) {
        Some(Value::Int(n)) => n,
        other => panic!("{name} is {other:?}"),
    }
}

fn real(machine: &Machine, name: &str) -> f64 {
    match machine.watch(name) {
        Some(Value::Real(x)) => x,
        other => panic!("{name} is {other:?}"),
    }
}

fn flag(machine: &Machine, name: &str) -> bool {
    match machine.watch(name) {
        Some(Value::Bool(b)) => b,
        other => panic!("{name} is {other:?}"),
    }
}

#[test]
fn basic_assertion() {
    let source = r"
     ASSERT(1 + 1 = 2);
    ";
    let _ = run(source);
}

#[test]
fn a_body_in_instruction_list() {
    let mut m = build(
        "FUNCTION Larger : INT
        VAR_INPUT a, b : INT; END_VAR
            LD a
            GT b
            JMPC first
            LD b
            JMP both
        first: LD a
        both: ST Larger
        END_FUNCTION

        PROGRAM P
        VAR
            i, sum, larger2 : INT;
            go, done : BOOL;
            list : ARRAY[0..4] OF INT := [1, 2, 3, 4, 5];
            edges : CTU;
            pulse : TP;
        END_VAR
            (* adds up the list *)
            LD 0
            ST i
            ST sum
        next:
            LD sum
            ADD list[i]
            ST sum
            LD i
            ADD 1
            ST i
            LT 5
            JMPC next

            LD sum
            Larger 7
            ST larger2
            LD go
            CU edges
            CAL pulse(IN := (LD go
                             ANDN done), PT := T#1s)
            LD edges.CV
            GE 2
            S done
        END_PROGRAM",
    );
    for (scan, go) in [true, true, false, true].into_iter().enumerate() {
        m.poke("P.go", Value::Bool(go)).unwrap();
        m.poke("P.edges.PV", Value::Int(2)).unwrap();
        let now_ms = scan as i64 * 100;
        let mut host = NoHost {
            now_ms,
            ..NoHost::default()
        };
        m.scan(&mut host).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!((int(&m, "P.sum"), int(&m, "P.larger2")), (15, 15));
        assert_eq!(flag(&m, "P.done"), scan == 3);
        assert!(flag(&m, "P.pulse.Q"));
    }
}

#[test]
fn a_mistake_in_instruction_list_is_at_its_line() {
    let program = |il: &str| format!("PROGRAM P\nVAR n : INT; END_VAR\n{il}\nEND_PROGRAM");
    for (il, why) in [
        ("LD n\nJMP out", "test.st:4:1: there is no label out"),
        ("LD n\n\nST nothing", "test.st:5:4: NOTHING is not declared"),
        ("LD n\nST n n", "test.st:4:6: "),
        ("LD n\nADD   1   ST n", "test.st:4:11: ST belongs"),
        ("LD n\nMAX 1, 2 ST n", "test.st:4:10: ST belongs"),
        // What the statements are found wrong in is at the word of the instruction it is in.
        ("LD n\nADDD 1\nST n", "test.st:4:1: ADDD is not a function"),
        (
            "LD n\nADD 1\nADD\t m\nADD 2\nST n",
            "test.st:5:6: M is not declared",
        ),
        // A declaration out of its place begins no IL.
        ("m : INT;\nm := 1;", "test.st:3:3: "),
        ("a: LD n\nJMP a", "stuck"),
    ] {
        if why == "stuck" {
            let mut m = build(&program(il));
            m.set_budget(1000);
            let error = m.scan(&mut NoHost::default()).unwrap_err();
            assert_eq!(error.pos.line, 4, "{error}");
        } else {
            let error = build_error(&program(il));
            assert!(error.starts_with(why), "{il}: {error}");
        }
    }
}

#[test]
fn integers_and_reals_behave_as_their_types() {
    let m = run("PROGRAM P
        VAR
            small : INT := 32767;
            byte1 : BYTE := 16#F0;
            word1 : WORD := 16#00FF;
            flipped, shifted, rotated : WORD;
            quotient, remainder, rounded : INT;
            ratio : REAL;
            third : REAL;
            long : LREAL;
            unsigned : UINT;
            lowbit, highbit : BOOL;
            mask : WORD;
            same : BOOL;
            abc : INT;
        END_VAR
        small := small + 1;
        flipped := NOT word1;
        same := (NOT word1) = 16#FF00;
        shifted := SHL(word1, 12);
        rotated := ROL(word1, 12);
        quotient := 7 / 2;
        remainder := -7 MOD 3;
        ratio := 7 / 2.0;
        rounded := 2.5;
        third := 1.0 / 3.0;
        long := 1.0 / 3.0;
        unsigned := -1;
        lowbit := byte1.0;
        highbit := byte1.7;
        mask.3 := TRUE;
        mask.15 := TRUE;
        mask.3 := FALSE;
        mask.0 := lowbit OR highbit;
        abc := 2 ; // This is a comment that should be ignored.
    END_PROGRAM");
    assert_eq!(int(&m, "P.small"), -32768);
    assert_eq!(int(&m, "P.flipped"), 0xFF00);
    assert!(flag(&m, "P.same"));
    assert_eq!(int(&m, "P.shifted"), 0xF000);
    assert_eq!(int(&m, "P.rotated"), 0xF00F);
    assert_eq!((int(&m, "P.quotient"), int(&m, "P.remainder")), (3, -1));
    assert_eq!(real(&m, "P.ratio"), 3.5);
    assert_eq!(int(&m, "P.rounded"), 2);
    assert_eq!(real(&m, "P.third"), f64::from(1.0f32 / 3.0));
    assert_eq!(real(&m, "P.long"), 1.0 / 3.0);
    assert_eq!(int(&m, "P.unsigned"), 65535);
    assert!(!flag(&m, "P.lowbit") && flag(&m, "P.highbit"));
    assert_eq!(int(&m, "P.mask"), 0x8001);
    assert_eq!(int(&m, "P.abc"), 2);
}

#[test]
fn control_flow() {
    let m = run(
        "TYPE Mode : (IDLE, STARTING := 5, RUNNING, TRIPPED); END_TYPE
        PROGRAM P
        VAR
            i, sum, evens, down, loops, tries : INT;
            mode : Mode := RUNNING;
            band, word : INT;
            early : BOOL;
        END_VAR
        FOR i := 1 TO 10 DO
            sum := sum + i;
            IF i MOD 2 = 1 THEN CONTINUE; END_IF;
            evens := evens + 1;
        END_FOR;
        FOR i := 10 TO 1 BY -3 DO down := down * 10 + i; END_FOR;
        WHILE TRUE DO
            loops := loops + 1;
            IF loops >= 4 THEN EXIT; END_IF;
        END_WHILE;
        REPEAT tries := tries + 1; UNTIL tries >= 3 END_REPEAT;
        CASE mode OF
            IDLE: word := 1;
            Mode#STARTING, RUNNING: word := 2;
        ELSE
            word := 3;
        END_CASE;
        CASE sum OF
            0..9: band := 1;
            10..99: band := 2;
            100, 200: band := 3;
        END_CASE;
        IF sum > 100 THEN band := -1; ELSIF sum = 55 THEN early := TRUE; ELSE band := -2; END_IF;
        IF mode <> Mode#RUNNING THEN early := FALSE; END_IF;
        RETURN;
        band := 99;
    END_PROGRAM",
    );
    assert_eq!((int(&m, "P.sum"), int(&m, "P.evens")), (55, 5));
    assert_eq!(int(&m, "P.down"), 10741);
    assert_eq!((int(&m, "P.loops"), int(&m, "P.tries")), (4, 3));
    assert_eq!((int(&m, "P.word"), int(&m, "P.band")), (2, 2));
    assert!(flag(&m, "P.early"));
    assert_eq!(int(&m, "P.mode"), 6);
    // After the loop the counter is one step past its last value.
    assert_eq!(int(&m, "P.i"), -2);
}

#[test]
fn arrays_and_structures() {
    let m = run("TYPE
            Point : STRUCT x : REAL; y : REAL := 1.0; END_STRUCT;
            Curve : STRUCT points : ARRAY[1..4] OF Point; count : INT := 4; END_STRUCT;
        END_TYPE
        VAR_GLOBAL CONSTANT N : INT := 3; END_VAR
        PROGRAM P
        VAR
            row : ARRAY[0..N] OF INT := [10, 20, 2(7)];
            table : ARRAY[1..2, 1..3] OF INT := [1, 2, 3, 4, 5, 6];
            curve : Curve := (count := 2);
            start : Point := (x := 0.5, y := 2.5);
            copy : Point;
            i : INT;
            total, corner : INT;
            area : REAL;
            equal : BOOL;
        END_VAR
        FOR i := 0 TO N DO total := total + row[i]; END_FOR;
        corner := table[2, 3] * 10 + table[1, 2];
        table[2, 1] := 40;
        curve.points[1] := start;
        curve.points[2].x := 4.0;
        curve.points[curve.count].y := curve.points[1].y * 2.0;
        copy := curve.points[2];
        area := copy.x * copy.y;
        equal := copy = curve.points[2];
    END_PROGRAM");
    assert_eq!(int(&m, "P.total"), 44);
    assert_eq!(int(&m, "P.corner"), 62);
    assert_eq!(int(&m, "P.table[2][1]"), 40);
    assert_eq!(real(&m, "P.curve.points[1].x"), 0.5);
    assert_eq!(real(&m, "P.curve.points[3].y"), 1.0);
    assert_eq!(real(&m, "P.area"), 20.0);
    assert!(flag(&m, "P.equal"));
    assert_eq!(int(&m, "P.curve.count"), 2);
}

#[test]
fn functions() {
    let m = run("FUNCTION Clamp : REAL
            VAR_INPUT x, low, high : REAL; END_VAR
            IF x < low THEN Clamp := low; RETURN; END_IF;
            Clamp := MIN(x, high);
        END_FUNCTION
        FUNCTION DivMod : INT
            VAR_INPUT a, b : INT; END_VAR
            VAR_OUTPUT rest : INT; END_VAR
            VAR_IN_OUT calls : INT; END_VAR
            calls := calls + 1;
            rest := a MOD b;
            DivMod := a / b;
        END_FUNCTION
        FUNCTION Factorial : DINT
            VAR_INPUT n : DINT; END_VAR
            IF n <= 1 THEN Factorial := 1; ELSE Factorial := n * Factorial(n - 1); END_IF;
        END_FUNCTION
        PROGRAM P
        VAR
            a, b, c : REAL;
            q, r, count : INT;
            f : DINT;
        END_VAR
        a := Clamp(5.0, 0.0, 3.0);
        b := Clamp(x := -2.0, low := -1.0, high := 1.0);
        c := Clamp(high := 9.0, x := 4.0);
        q := DivMod(17, 5, rest => r, calls := count);
        q := q + DivMod(a := 9, b := 4, calls := count);
        f := Factorial(10);
    END_PROGRAM");
    assert_eq!(
        (real(&m, "P.a"), real(&m, "P.b"), real(&m, "P.c")),
        (3.0, -1.0, 4.0)
    );
    assert_eq!(
        (int(&m, "P.q"), int(&m, "P.r"), int(&m, "P.count")),
        (5, 2, 2)
    );
    assert_eq!(int(&m, "P.f"), 3_628_800);
}

#[test]
fn function_blocks_keep_their_state() {
    let source = "FUNCTION_BLOCK Counter
            VAR_INPUT step : INT := 1; END_VAR
            VAR_OUTPUT total : INT; END_VAR
            VAR calls : INT; END_VAR
            calls := calls + 1;
            total := total + step;
        END_FUNCTION_BLOCK
        FUNCTION_BLOCK Pair
            VAR a, b : Counter; END_VAR
            VAR_OUTPUT sum : INT; END_VAR
            a(step := 1);
            b(step := 10);
            sum := a.total + b.total;
        END_FUNCTION_BLOCK
        VAR_GLOBAL shared : Counter; END_VAR
        PROGRAM P
        VAR
            one : Counter;
            pair : Pair;
            many : ARRAY[1..3] OF Counter;
            i, got, last : INT;
        END_VAR
        one();
        one(step := 5, total => got);
        pair();
        FOR i := 1 TO 3 DO many[i](step := i); END_FOR;
        shared(step := 100);
        last := many[3].total + shared.total;
    END_PROGRAM";
    let mut m = run(source);
    assert_eq!(
        (
            int(&m, "P.one.total"),
            int(&m, "P.got"),
            int(&m, "P.one.calls")
        ),
        (6, 6, 2)
    );
    assert_eq!(int(&m, "P.pair.sum"), 11);
    m.scan(&mut NoHost::default()).unwrap();
    // An input that a call leaves out keeps what the last call gave it: 6 + 5 + 5.
    assert_eq!(int(&m, "P.one.total"), 16);
    assert_eq!(int(&m, "P.pair.sum"), 22);
    assert_eq!(int(&m, "P.pair.b.calls"), 2);
    assert_eq!(int(&m, "P.many[2].total"), 4);
    assert_eq!(int(&m, "shared.total"), 200);
    assert_eq!(int(&m, "P.last"), 206);
    assert_eq!(int(&m, "P.one.step"), 5);
    m.reset();
    assert_eq!(int(&m, "P.one.total"), 0);
    assert_eq!(int(&m, "P.one.step"), 1);
}

#[test]
fn timers_run_on_the_hosts_clock() {
    let unit = parse(
        "PROGRAM P
        VAR
            start : BOOL;
            delay : TON;
            pulse : TP;
            edge : R_TRIG;
            count : CTU;
            ready, blink : BOOL;
            elapsed : TIME;
            starts : INT;
            seconds : REAL;
        END_VAR
        delay(IN := start, PT := T#2s, Q => ready, ET => elapsed);
        pulse(IN := ready, PT := T#500ms);
        blink := pulse.Q;
        edge(CLK := ready);
        count(CU := edge.Q, PV := 2);
        starts := count.CV;
        seconds := seconds + EMU_DT();
    END_PROGRAM",
        "test.st",
    )
    .unwrap();
    let mut host = NoHost::default();
    let mut m = Machine::build(&[&unit], &[], &mut host).unwrap();
    let scan = |m: &mut Machine, host: &mut NoHost, ms: i64| {
        host.now_ms += ms;
        m.scan(host).unwrap();
    };
    scan(&mut m, &mut host, 100);
    assert!(!flag(&m, "P.ready"));
    m.poke("P.start", Value::Bool(true)).unwrap();
    scan(&mut m, &mut host, 100);
    scan(&mut m, &mut host, 1500);
    assert!(!flag(&m, "P.ready"));
    assert_eq!(m.watch("P.elapsed"), Some(Value::Time(1500)));
    scan(&mut m, &mut host, 500);
    assert!(flag(&m, "P.ready") && flag(&m, "P.blink"));
    assert_eq!(m.watch("p.delay.et"), Some(Value::Time(2000)));
    assert_eq!(int(&m, "P.starts"), 1);
    scan(&mut m, &mut host, 600);
    assert!(flag(&m, "P.ready") && !flag(&m, "P.blink"));
    assert_eq!(int(&m, "P.starts"), 1);
    m.poke("P.start", Value::Bool(false)).unwrap();
    scan(&mut m, &mut host, 100);
    assert!(!flag(&m, "P.ready"));
    m.poke("P.start", Value::Bool(true)).unwrap();
    scan(&mut m, &mut host, 100);
    scan(&mut m, &mut host, 2000);
    assert_eq!(int(&m, "P.starts"), 2);
    assert!(flag(&m, "P.count.Q"));
    // The first scan has no previous one to measure from.
    assert!((real(&m, "P.seconds") - 4.9).abs() < 1e-6);
}

#[test]
fn globals_constants_and_overrides() {
    let source = "VAR_GLOBAL CONSTANT
            Rated : REAL := 1000.0;
            Units : INT := 4;
        END_VAR
        VAR_GLOBAL
            total : REAL;
            share : ARRAY[1..Units] OF REAL;
        END_VAR
        PROGRAM P
        VAR_EXTERNAL total : REAL; END_VAR
        VAR CONSTANT Half : REAL := Rated / 2.0; END_VAR
        VAR i : INT; END_VAR
        FOR i := 1 TO Units DO share[i] := Rated / Units; END_FOR;
        total := Half + share[Units];
    END_PROGRAM";
    let m = run(source);
    assert_eq!(real(&m, "total"), 750.0);
    assert_eq!(real(&m, "share[4]"), 250.0);

    let unit = parse(source, "test.st").unwrap();
    let overrides = [
        ("rated".to_owned(), Value::Int(500)),
        ("Units".to_owned(), Value::Int(2)),
    ];
    let mut m = Machine::build(&[&unit], &overrides, &mut NoHost::default()).unwrap();
    m.scan(&mut NoHost::default()).unwrap();
    assert_eq!(real(&m, "total"), 500.0);
    assert_eq!(m.watch("share[3]"), None);
    let (index, ty) = m.global("SHARE").unwrap();
    assert!(matches!(ty, Type::Array { low: 1, len: 2, .. }));
    assert_eq!(m.load_global(index, &ty, &[1]), Value::Real(250.0));
    m.store_global(index, &ty, &[0], Value::Int(7));
    assert_eq!(real(&m, "share[1]"), 7.0);

    let overrides = [("Ratd".to_owned(), Value::Int(500))];
    let error = Machine::build(&[&unit], &overrides, &mut NoHost::default()).unwrap_err();
    assert_eq!(error.message, "there is no global variable RATD to set");
}

/// A device's tags and registers, as the emulator's runtime gives them to a program.
#[derive(Default)]
struct Bench {
    tags: Vec<(String, Type, Value)>,
    now_ms: i64,
    log: Vec<String>,
}

impl Bench {
    fn tag(&mut self, name: &str, ty: Type) {
        let zero = ty.zero();
        self.tags.push((name.to_uppercase(), ty, zero));
    }

    fn get(&self, name: &str) -> &Value {
        &self
            .tags
            .iter()
            .find(|(known, _, _)| known == &name.to_uppercase())
            .unwrap()
            .2
    }

    fn set(&mut self, name: &str, value: Value) {
        self.tags
            .iter_mut()
            .find(|(known, _, _)| known == &name.to_uppercase())
            .unwrap()
            .2 = value;
    }
}

impl Resolver for Bench {
    fn name(&mut self, name: &str) -> Option<(u32, Type)> {
        let at = self.tags.iter().position(|(known, _, _)| known == name)?;
        Some((at as u32, self.tags[at].1.clone()))
    }

    fn direct(&mut self, address: &Direct, ty: Option<&Type>) -> Result<(u32, Type), String> {
        if address.location == 'I' && address.numbers[0] > 100 {
            return Err("this device has 100 inputs".into());
        }
        let ty = match (ty, address.size, address.numbers.get(1)) {
            (Some(ty), _, _) => ty.clone(),
            (None, Some('X') | None, _) | (None, _, Some(_)) => Type::Bool,
            (None, Some('D'), _) => Type::DINT,
            (None, _, _) => Type::INT,
        };
        let name = address.to_string();
        if let Some(at) = self.tags.iter().position(|(known, _, _)| *known == name) {
            return Ok((at as u32, ty));
        }
        self.tag(&name, ty.clone());
        Ok((self.tags.len() as u32 - 1, ty))
    }
}

impl Host for Bench {
    fn load(&mut self, id: u32, path: &[usize]) -> Value {
        let mut value = &self.tags[id as usize].2;
        for index in path {
            let Value::Array(items) = value else {
                return Value::default();
            };
            value = &items[*index];
        }
        value.clone()
    }

    fn store(&mut self, id: u32, path: &[usize], value: Value) {
        let mut slot = &mut self.tags[id as usize].2;
        for index in path {
            let Value::Array(items) = slot else { return };
            slot = &mut items[*index];
        }
        *slot = value;
    }

    fn now_ms(&mut self) -> i64 {
        self.now_ms
    }

    fn log(&mut self, text: &str) {
        self.log.push(text.to_owned());
    }
}

#[test]
fn undeclared_names_and_direct_addresses_are_the_hosts() {
    let mut bench = Bench::default();
    bench.tag("flowSet", Type::Real);
    bench.tag("flow", Type::Real);
    bench.tag("Status", Type::UINT);
    bench.tag("Motor.Speed", Type::INT);
    bench.tag(
        "unitFlow",
        Type::Array {
            low: 1,
            len: 3,
            elem: Box::new(Type::Real),
        },
    );
    let unit = parse(
        "PROGRAM Ctrl
        VAR
            target AT %MW100 : REAL := 12.5;
            running AT %QX0.1 : BOOL;
            i : INT;
            sum : REAL;
        END_VAR
        VAR_EXTERNAL Status : UINT; END_VAR
        flow := flow + (flowSet - flow) * 0.5;
        running := flow > 1.0;
        status.0 := running;
        Status.4 := TRUE;
        %MW7 := %MW7 + 1;
        Motor.Speed := %MW7 * 100;
        FOR i := 1 TO 3 DO unitFlow[i] := target * i; sum := sum + unitFlow[i]; END_FOR;
        IF %IX0.3 THEN EMU_LOG('input 3 is on, sum', sum); END_IF;
    END_PROGRAM",
        "ctrl.st",
    )
    .unwrap();
    let mut m = Machine::build(&[&unit], &[], &mut bench).unwrap();
    m.start(&mut bench);
    assert_eq!(bench.get("%MW100"), &Value::Real(12.5));
    bench.set("flowSet", Value::Real(100.0));
    m.scan(&mut bench).unwrap();
    assert_eq!(bench.get("flow"), &Value::Real(50.0));
    assert_eq!(bench.get("%QX0.1"), &Value::Bool(true));
    assert_eq!(bench.get("Status"), &Value::Int(0b1_0001));
    assert_eq!(bench.get("Motor.Speed"), &Value::Int(100));
    assert_eq!(
        bench.get("unitFlow"),
        &Value::Array(vec![
            Value::Real(12.5),
            Value::Real(25.0),
            Value::Real(37.5)
        ])
    );
    assert!(bench.log.is_empty());
    bench.set("%IX0.3", Value::Bool(true));
    m.scan(&mut bench).unwrap();
    assert_eq!(bench.get("flow"), &Value::Real(75.0));
    assert_eq!(bench.log, ["input 3 is on, sum 150"]);
    // What lives in the host is not the machine's to list.
    assert!(m.watch("Ctrl.target").is_none());
    assert_eq!(m.watch("Ctrl.sum"), Some(Value::Real(150.0)));

    let unit = parse("PROGRAM P\n  x := %IW500;\nEND_PROGRAM", "bad.st").unwrap();
    let error = Machine::build(&[&unit], &[], &mut bench).unwrap_err();
    assert_eq!(error.to_string(), "bad.st:2:3: X is not declared");
    let unit = parse("PROGRAM P\n  flowSet := %IW500;\nEND_PROGRAM", "bad.st").unwrap();
    let error = Machine::build(&[&unit], &[], &mut bench).unwrap_err();
    assert_eq!(
        error.to_string(),
        "bad.st:2:14: %IW500: this device has 100 inputs"
    );
}

#[test]
fn a_section_without_declarations_runs_on_tags() {
    let mut bench = Bench::default();
    for name in ["Start", "Stop", "Motor"] {
        bench.tag(name, Type::Bool);
    }
    let unit = parse(
        "Motor := (Start OR Motor) AND NOT Stop;\n%MW1 := %MW1 + 1;",
        "latch.st",
    )
    .unwrap();
    let mut m = Machine::build(&[&unit], &[], &mut bench).unwrap();
    assert_eq!(m.programs()[0].name, "latch");
    bench.set("Start", Value::Bool(true));
    m.scan(&mut bench).unwrap();
    bench.set("Start", Value::Bool(false));
    m.scan(&mut bench).unwrap();
    assert_eq!(bench.get("Motor"), &Value::Bool(true));
    bench.set("Stop", Value::Bool(true));
    m.scan(&mut bench).unwrap();
    assert_eq!(bench.get("Motor"), &Value::Bool(false));
    assert_eq!(bench.get("%MW1"), &Value::Int(3));
}

#[test]
fn a_configuration_names_what_runs_and_how_often() {
    let unit = parse(
        "PROGRAM Fast VAR n : INT; END_VAR n := n + 1; END_PROGRAM
        PROGRAM Slow VAR n : INT; END_VAR n := n + 1; END_PROGRAM
        PROGRAM Unused VAR n : INT; END_VAR n := n + 1; END_PROGRAM
        CONFIGURATION Config0
          RESOURCE Res0 ON PLC
            TASK quick(INTERVAL := T#20ms);
            TASK lazy(INTERVAL := T#1s);
            PROGRAM a WITH quick : Fast;
            PROGRAM b WITH lazy : Slow;
            PROGRAM c WITH quick : Fast;
          END_RESOURCE
        END_CONFIGURATION",
        "test.st",
    )
    .unwrap();
    let mut m = Machine::build(&[&unit], &[], &mut NoHost::default()).unwrap();
    let programs = m.programs();
    let seen: Vec<(&str, &str, Option<i64>)> = programs
        .iter()
        .map(|p| (p.name.as_str(), p.program.as_str(), p.interval_ms))
        .collect();
    assert_eq!(
        seen,
        [
            ("a", "Fast", Some(20)),
            ("b", "Slow", Some(1000)),
            ("c", "Fast", Some(20))
        ]
    );
    m.run(0, &mut NoHost::default()).unwrap();
    m.run(0, &mut NoHost::default()).unwrap();
    m.run(2, &mut NoHost::default()).unwrap();
    assert_eq!((int(&m, "a.n"), int(&m, "b.n"), int(&m, "c.n")), (2, 0, 1));
    assert!(m.run(3, &mut NoHost::default()).is_err());
}

#[test]
fn two_resources_have_names_and_tasks_of_their_own() {
    let source = "PROGRAM Count
          VAR_EXTERNAL step : INT; END_VAR
          VAR n : INT; END_VAR
          n := n + step;
        END_PROGRAM
        CONFIGURATION Plant
          RESOURCE Left ON PLC
            VAR_GLOBAL step : INT := 1; END_VAR
            TASK Cyclic(INTERVAL := T#10ms, PRIORITY := 3);
            PROGRAM main WITH Cyclic : Count;
          END_RESOURCE
          RESOURCE Right ON PLC
            VAR_GLOBAL step : INT := 2; alone : INT := 7; END_VAR
            TASK Cyclic(INTERVAL := T#1s, PRIORITY := 1);
            PROGRAM main WITH Cyclic : Count;
            PROGRAM other : Count;
          END_RESOURCE
        END_CONFIGURATION";
    let unit = parse(source, "test.st").unwrap();
    let overrides = [("right.step".to_owned(), Value::Int(5))];
    let mut m = Machine::build(&[&unit], &overrides, &mut NoHost::default()).unwrap();
    let programs = m.programs();
    let seen: Vec<(&str, Option<i64>, Option<i64>)> = programs
        .iter()
        .map(|p| (p.name.as_str(), p.interval_ms, p.priority))
        .collect();
    assert_eq!(
        seen,
        [
            ("Left.main", Some(10), Some(3)),
            ("Right.main", Some(1000), Some(1)),
            ("other", None, None)
        ]
    );
    let names: Vec<String> = m.globals().into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["Left.step", "Right.step", "alone"]);
    assert!(m.global("step").is_none());
    let (index, ty) = m.global("LEFT.STEP").unwrap();
    m.store_global(index, &ty, &[], Value::Int(100));
    m.scan(&mut NoHost::default()).unwrap();
    assert_eq!(int(&m, "Left.main.n"), 100);
    assert_eq!((int(&m, "Right.main.n"), int(&m, "other.n")), (5, 5));
}

#[test]
fn a_task_interrupts_the_programs_of_its_own_resource() {
    let mut m = build(
        "VAR_GLOBAL go : BOOL; n : INT; log : ARRAY[1..4] OF INT; END_VAR
        PROGRAM Slow go := TRUE; n := n + 1; log[n] := 1; END_PROGRAM
        PROGRAM Urgent
          VAR_INPUT mark : INT; END_VAR
          n := n + 1; log[n] := mark;
        END_PROGRAM
        CONFIGURATION Plant
          RESOURCE Left ON PLC
            TASK Background(INTERVAL := T#100ms, PRIORITY := 5);
            TASK Alarm(SINGLE := go, PRIORITY := 1);
            PROGRAM slow WITH Background : Slow;
            PROGRAM near WITH Alarm : Urgent(mark := 8);
          END_RESOURCE
          RESOURCE Right ON PLC
            TASK Alarm(SINGLE := go, PRIORITY := 0);
            PROGRAM far WITH Alarm : Urgent(mark := 9);
          END_RESOURCE
        END_CONFIGURATION",
    );
    let names: Vec<String> = m.programs().into_iter().map(|p| p.name).collect();
    assert_eq!(names, ["near", "slow", "far"]);
    m.run(1, &mut NoHost::default()).unwrap();
    assert_eq!((int(&m, "log[1]"), int(&m, "log[2]")), (8, 1));
    assert_eq!(int(&m, "n"), 2);
}

#[test]
fn the_programs_of_a_scan_run_by_priority() {
    let m = run("VAR_GLOBAL trace : STRING; END_VAR
        PROGRAM A trace := CONCAT(trace, 'a'); END_PROGRAM
        PROGRAM B trace := CONCAT(trace, 'b'); END_PROGRAM
        PROGRAM C trace := CONCAT(trace, 'c'); END_PROGRAM
        PROGRAM D trace := CONCAT(trace, 'd'); END_PROGRAM
        PROGRAM E trace := CONCAT(trace, 'e'); END_PROGRAM
        CONFIGURATION Config0
          RESOURCE Res0 ON PLC
            TASK low(INTERVAL := T#20ms, PRIORITY := 5);
            TASK high(INTERVAL := T#20ms, PRIORITY := 0);
            TASK plain(INTERVAL := T#20ms);
            PROGRAM first : A;
            PROGRAM second WITH low : B;
            PROGRAM third WITH plain : C;
            PROGRAM fourth WITH high : D;
            PROGRAM fifth WITH high : E;
          END_RESOURCE
        END_CONFIGURATION");
    // The highest priority first, its two programs as they are declared; then the lower one;
    // then those that state none, as they are declared.
    let order: Vec<(String, Option<i64>)> = m
        .programs()
        .into_iter()
        .map(|program| (program.name, program.priority))
        .collect();
    let named = |name: &str, priority| (name.to_owned(), priority);
    assert_eq!(
        order,
        [
            named("fourth", Some(0)),
            named("fifth", Some(0)),
            named("second", Some(5)),
            named("first", None),
            named("third", None)
        ]
    );
    assert_eq!(m.watch("trace"), Some(Value::Str("debac".into())));
}

#[test]
fn a_task_waits_for_the_edge_of_its_variable() {
    let source = |single: &str| {
        format!(
            "VAR_GLOBAL start : BOOL; word1 : WORD; END_VAR
            PROGRAM A ; END_PROGRAM
            CONFIGURATION Config0
              RESOURCE Res0 ON PLC
                TASK event(SINGLE := {single}, PRIORITY := 1);
                PROGRAM one WITH event : A;
                PROGRAM two WITH event : A;
                PROGRAM three : A;
              END_RESOURCE
            END_CONFIGURATION"
        )
    };
    for (single, on, off) in [
        ("start", Value::Bool(true), Value::Bool(false)),
        ("word1.3", Value::Int(8), Value::Int(7)),
    ] {
        let mut m = build(&source(single));
        let variable = single.trim_end_matches(".3");
        let events: Vec<bool> = m.programs().iter().map(|p| p.event).collect();
        assert_eq!(events, [true, true, false]);
        for (value, expected) in [
            (&off, Trigger::Off),
            (&on, Trigger::Rose),
            (&on, Trigger::On),
            (&off, Trigger::Off),
            (&on, Trigger::Rose),
        ] {
            m.poke(variable, value.clone()).unwrap();
            let triggers = m.triggers(&mut NoHost::default());
            assert_eq!(triggers, [expected, expected, Trigger::None]);
        }
    }
    assert!(!build(&source("FALSE")).programs()[0].event);
    for (single, why) in [
        ("word1", "SINGLE takes a variable of type BOOL"),
        ("stop", "STOP is not declared"),
    ] {
        let error = build_error(&source(single));
        assert!(error.contains(why), "{error}");
    }
}

#[test]
fn functions_written_as_blocks_take_en_and_eno() {
    // The shape of the text an editor makes of a ladder or a function block diagram.
    let m = run("PROGRAM P
        VAR
            a : INT := 7; b : INT := 5;
            go : BOOL := TRUE; stop : BOOL;
            sum, kept, picked, bounded, biggest : INT;
            ok1, ok2, above, all : BOOL;
            text : STRING;
            n : INT;
            ratio : REAL;
        END_VAR
        sum := ADD(EN := go, IN1 := a, IN2 := b, ENO => ok1);
        kept := 99;
        kept := SUB(EN := stop, IN1 := a, IN2 := b, ENO => ok2);
        above := GT(a, b);
        all := AND(above, ok1, NOT(ok2));
        picked := SEL(G := above, IN0 := a, IN1 := b);
        bounded := LIMIT(MN := 0, IN := a * b, MX := 20);
        biggest := MAX(a, b, 12, 3);
        text := CONCAT('Q=', INT_TO_STRING(sum), ' m3');
        n := LEN(text) + STRING_TO_INT(' 30 ');
        ratio := INT_TO_REAL(a) / 2 + TO_REAL(b);
    END_PROGRAM");
    assert_eq!((int(&m, "P.sum"), int(&m, "P.kept")), (12, 0));
    assert!(flag(&m, "P.ok1") && !flag(&m, "P.ok2") && flag(&m, "P.above") && flag(&m, "P.all"));
    assert_eq!(
        (
            int(&m, "P.picked"),
            int(&m, "P.bounded"),
            int(&m, "P.biggest")
        ),
        (5, 20, 12)
    );
    assert_eq!(m.watch("P.text"), Some(Value::Str("Q=12 m3".into())));
    assert_eq!(int(&m, "P.n"), 37);
    assert_eq!(real(&m, "P.ratio"), 8.5);
}

#[test]
fn a_fault_stops_the_scan_and_says_where() {
    let mut m = build(
        "PROGRAM P
        VAR
            n, d, done : INT;
            table : ARRAY[1..3] OF INT;
        END_VAR
        n := n + 1;
        IF n = 2 THEN done := 10 / d; END_IF;
        IF n = 3 THEN table[n + 1] := 1; END_IF;
        IF n = 4 THEN WHILE TRUE DO d := d; END_WHILE; END_IF;
        done := n;
    END_PROGRAM",
    );
    m.set_budget(10_000);
    let mut host = NoHost::default();
    m.scan(&mut host).unwrap();
    assert_eq!(
        m.scan(&mut host).unwrap_err().to_string(),
        "test.st:7:34: division by zero"
    );
    // What ran before the fault stays, what was to come did not happen.
    assert_eq!((int(&m, "P.n"), int(&m, "P.done")), (2, 1));
    assert_eq!(
        m.scan(&mut host).unwrap_err().to_string(),
        "test.st:8:28: index 4 is outside 1..3"
    );
    let stuck = m.scan(&mut host).unwrap_err();
    assert!(stuck.message.contains("does not end"), "{stuck}");
    m.scan(&mut host).unwrap();
    assert_eq!(int(&m, "P.done"), 5);

    let mut m = build(
        "FUNCTION Loop : INT VAR_INPUT n : INT; END_VAR Loop := Loop(n + 1); END_FUNCTION
        PROGRAM P VAR x : INT; END_VAR x := Loop(0); END_PROGRAM",
    );
    let deep = m.scan(&mut host).unwrap_err();
    assert!(deep.message.contains("nest too deep"), "{deep}");
}

#[test]
fn what_does_not_add_up_is_refused_before_it_runs() {
    let program = |body: &str| {
        format!(
            "PROGRAM P\nVAR i : INT; r : REAL; s : STRING; b : BOOL; t : TON; a : ARRAY[1..2] OF INT; END_VAR\nVAR CONSTANT K : INT := 3; END_VAR\n{body}\nEND_PROGRAM"
        )
    };
    let error = |body: &str| build_error(&program(body));
    assert_eq!(error("x := 1;"), "test.st:4:1: X is not declared");
    assert_eq!(
        error("K := 4;"),
        "test.st:4:1: a constant cannot be changed"
    );
    assert_eq!(error("i := s;"), "test.st:4:1: STRING does not go into INT");
    assert_eq!(
        error("s := 5.0;"),
        "test.st:4:1: LREAL does not go into STRING"
    );
    assert_eq!(error("b := r;"), "test.st:4:1: REAL does not go into BOOL");
    assert_eq!(
        error("a := i;"),
        "test.st:4:1: INT does not go into ARRAY OF INT"
    );
    assert_eq!(
        error("i := Nope(1);"),
        "test.st:4:10: NOPE is not a function"
    );
    assert_eq!(
        error("r := SQRT(1.0, 2.0);"),
        "test.st:4:10: SQRT takes 1 arguments, not 2"
    );
    assert_eq!(
        error("t(IN := b, PRESET := T#1s);"),
        "test.st:4:12: the function block has no parameter PRESET"
    );
    assert_eq!(
        error("t(IN := s);"),
        "test.st:4:3: IN: STRING does not go into BOOL"
    );
    assert_eq!(
        error("t(IN := b, Q => s);"),
        "test.st:4:12: Q: BOOL does not go into STRING"
    );
    assert_eq!(error("b := t.DONE;"), "test.st:4:7: there is no DONE in it");
    assert_eq!(
        error("i := t(IN := b);"),
        "test.st:4:7: a function block has no value: call it in a statement of its own, then read its outputs"
    );
    assert_eq!(error("i := a[1][2];"), "test.st:4:10: INT has no elements");
    assert_eq!(error("b := r.3;"), "test.st:4:7: REAL has no bit 3");
    assert_eq!(error("b := i.16;"), "test.st:4:7: INT has no bit 16");
    assert_eq!(
        error("FOR r := 1 TO 3 DO i := 1; END_FOR;"),
        "test.st:4:1: FOR counts with an integer variable"
    );
    assert_eq!(
        error("CASE i OF r: i := 1; END_CASE;"),
        "test.st:4:11: this must be a constant"
    );
    assert!(error("i := 1 +;").contains("expected a value"));

    // A local instance hides the global of the same name, whatever the case of either: what the
    // call passes is then the instance, and that is told before the program runs.
    assert_eq!(
        build_error(
            "FUNCTION_BLOCK Scale VAR_INPUT K : LREAL; END_VAR VAR_OUTPUT Y : LREAL; END_VAR Y := K; END_FUNCTION_BLOCK
            VAR_GLOBAL GAIN : LREAL := 2.0; END_VAR
            PROGRAM P VAR gain : Scale; END_VAR gain(K := GAIN); END_PROGRAM"
        ),
        "test.st:3:54: K: a function block does not go into LREAL"
    );

    assert_eq!(
        build_error("PROGRAM P VAR x : Missing; END_VAR END_PROGRAM"),
        "test.st:1:19: MISSING is not a type"
    );
    assert_eq!(
        build_error("PROGRAM P VAR x, X : INT; END_VAR END_PROGRAM"),
        "test.st:1:18: X is declared twice"
    );
    assert_eq!(
        build_error("FUNCTION_BLOCK A VAR inner : A; END_VAR END_FUNCTION_BLOCK"),
        "test.st:1:1: A contains itself"
    );
    // The standard has the values left over ignored.
    let m = run("PROGRAM P VAR a : ARRAY[1..2] OF INT := [1, 2, 3]; END_VAR END_PROGRAM");
    assert_eq!((int(&m, "P.a[1]"), int(&m, "P.a[2]")), (1, 2));
    assert_eq!(
        build_error("PROGRAM P VAR x : INT := y; y : INT; END_VAR END_PROGRAM"),
        "test.st:1:26: Y is not declared"
    );
    assert_eq!(
        build_error("PROGRAM TON END_PROGRAM"),
        "test.st:1:1: the name TON is taken"
    );
}

#[test]
fn variables_are_listed_as_they_are_spelled() {
    let m = run("TYPE Limits : STRUCT low, high : REAL; END_STRUCT; END_TYPE
        VAR_GLOBAL siteName : STRING := 'north'; END_VAR
        PROGRAM Main
        VAR
            rampRate : REAL := 0.5;
            limits : Limits := (high := 10.0);
            delay : TON;
            pair : ARRAY[0..1] OF BOOL;
        END_VAR
        rampRate := rampRate * 2.0;
    END_PROGRAM");
    let names: Vec<String> = m.variables().into_iter().map(|(name, _)| name).collect();
    assert_eq!(
        names,
        [
            "siteName",
            "Main.rampRate",
            "Main.limits.low",
            "Main.limits.high",
            "Main.delay.IN",
            "Main.delay.PT",
            "Main.delay.Q",
            "Main.delay.ET",
            "Main.delay.START",
            "Main.delay.RUN",
            "Main.delay.M",
            "Main.pair[0]",
            "Main.pair[1]",
        ]
    );
    let mut m = m;
    m.poke("main.limits.HIGH", Value::Int(3)).unwrap();
    m.poke("Main.pair[1]", Value::Bool(true)).unwrap();
    assert_eq!(m.watch("Main.limits.high"), Some(Value::Real(3.0)));
    assert_eq!(m.watch("Main.pair[1]"), Some(Value::Bool(true)));
    assert!(m.poke("Main.limits", Value::Int(3)).is_err());
    assert!(m.poke("Main.nothing", Value::Int(3)).is_err());
    assert!(m.poke("Main.rampRate", Value::Str("x".into())).is_err());
}

#[test]
fn a_scan_counts_its_instructions_as_a_data_sheet_does() {
    let mut m = run("PROGRAM P
        VAR x : BOOL; y : BOOL; n : INT; r : REAL; i : INT; END_VAR
        x := NOT y;
        n := n + 1;
        r := r * 2.0;
    END_PROGRAM");
    // On bits: load y, NOT, store x. On words: the program's call, load n, the addition, store n,
    // load r and store r. In floating point: the multiplication.
    assert_eq!(
        m.take_instructions(),
        Instructions {
            bit: 3,
            word: 6,
            float: 1
        }
    );
    // Asked again, the count starts over.
    assert_eq!(m.take_instructions().total(), 0);
    // A loop counts its turns: each a comparison, a jump and a step, and its body.
    let mut m = run("PROGRAM P
        VAR i : INT; n : INT; END_VAR
        FOR i := 1 TO 10 DO n := n + i; END_FOR;
    END_PROGRAM");
    let count = m.take_instructions();
    assert!(count.word > 50 && count.bit >= 10, "{count:?}");
}

#[test]
fn strings_are_edited_and_numbers_coded_in_bcd() {
    let m = run("PROGRAM P
        VAR
            name : STRING := 'pump 1';
            inserted, deleted, replaced : STRING;
            count : INT := 1234;
            coded : WORD;
            back : INT;
            wide : UDINT;
        END_VAR
        inserted := INSERT(IN1 := name, IN2 := 'house ', P := 0);
        deleted := DELETE(IN := inserted, L := 6, P := 1);
        replaced := REPLACE(name, 'motor', 4, 1);
        coded := INT_TO_BCD(count);
        back := WORD_BCD_TO_INT(coded);
        wide := BCD_TO_UDINT(DWORD#16#00123456);
        END_PROGRAM");
    let text = |name: &str| match m.watch(name) {
        Some(Value::Str(text)) => text,
        other => panic!("{name} is {other:?}"),
    };
    assert_eq!(text("P.INSERTED"), "house pump 1");
    assert_eq!(text("P.DELETED"), "pump 1");
    assert_eq!(text("P.REPLACED"), "motor 1");
    assert_eq!(int(&m, "P.CODED"), 0x1234);
    assert_eq!(int(&m, "P.BACK"), 1234);
    assert_eq!(int(&m, "P.WIDE"), 123_456);
    let error = build_error("PROGRAM P VAR c : WORD; END_VAR c := INT_TO_BCD(); END_PROGRAM");
    assert!(error.contains("INT_TO_BCD"), "{error}");
}

#[test]
fn an_enumeration_value_is_named_with_its_type() {
    let m = run("TYPE Mode : (IDLE, RUN := 5, TRIP); END_TYPE
        PROGRAM P
        VAR mode : Mode := Mode#IDLE; same, other : BOOL; END_VAR
        mode := Mode#TRIP;
        same := mode = Mode#TRIP;
        other := Mode#RUN = 5;
        END_PROGRAM");
    assert_eq!(int(&m, "P.mode"), 6);
    assert!(flag(&m, "P.same") && flag(&m, "P.other"));
    let error = build_error(
        "TYPE Mode : (IDLE, RUN); END_TYPE PROGRAM P VAR m : Mode; END_VAR m := Mode#STOP; END_PROGRAM",
    );
    assert!(
        error.contains("Mode has no value STOP") || error.contains("MODE has no value STOP"),
        "{error}"
    );
    let error = build_error("PROGRAM P VAR m : INT; END_VAR m := Shape#ROUND; END_PROGRAM");
    assert!(error.contains("is not an enumeration"), "{error}");
}

#[test]
fn dates_and_times_of_day() {
    let m = run("PROGRAM P
        VAR
            day : DATE := D#2026-12-16;
            start : TOD := TOD#22:00:00;
            stop : TIME_OF_DAY := TOD#06:00:00;
            now : DT := DT#2026-12-16-23:15:30.250;
            epoch : DATE_AND_TIME;
            later, built, midnight : DT;
            clock, made : TOD;
            today, first : DATE;
            since, open : TIME;
            night, same : BOOL;
            seconds : UDINT;
            text : STRING;
            weekday : INT;
            year, month, dayOfMonth, hour, minute, second, ms : INT;
            h2, m2 : INT;
        END_VAR
        later := now + T#1h;
        clock := DT_TO_TOD(now);
        today := DATE_AND_TIME_TO_DATE(later);
        since := later - DT#2026-12-16-00:00:00;
        open := SUB_TOD_TOD(stop, start) + T#24h;
        (* A window round midnight: after the start, or before the stop. *)
        night := clock >= start OR clock < stop;
        same := today = day;
        seconds := DT_TO_UDINT(now);
        text := DT_TO_STRING(later);
        weekday := DAY_OF_WEEK(day);
        midnight := CONCAT_DATE_TOD(today, TOD#00:00:00);
        SPLIT_DT(IN := now, YEAR => year, MONTH => month, DAY => dayOfMonth, HOUR => hour,
                 MINUTE => minute, SECOND => second, MILLISECOND => ms);
        SPLIT_TOD(start, HOUR => h2, MINUTE => m2);
        built := CONCAT_DT(year, month, dayOfMonth, hour, minute, second, ms);
        first := CONCAT_DATE(YEAR := year, MONTH := month, DAY := 1);
        made := CONCAT_TOD(h2, m2 + 5, 0, 0);
        END_PROGRAM");
    let shown = |name: &str| m.watch(name).unwrap().to_string();
    assert_eq!(shown("P.epoch"), "DT#1970-01-01-00:00:00");
    assert_eq!(shown("P.later"), "DT#2026-12-17-00:15:30.250");
    assert_eq!(shown("P.clock"), "TOD#23:15:30.250");
    assert_eq!(shown("P.today"), "D#2026-12-17");
    assert_eq!(shown("P.since"), "T#87330250ms");
    assert_eq!(shown("P.open"), "T#28800000ms");
    assert!(flag(&m, "P.night") && !flag(&m, "P.same"));
    assert_eq!(int(&m, "P.seconds"), 1_797_462_930);
    assert_eq!(shown("P.text"), "DT#2026-12-17-00:15:30.250");
    // The 16th of December 2026 is a Wednesday.
    assert_eq!(int(&m, "P.weekday"), 3);
    assert_eq!(shown("P.midnight"), "DT#2026-12-17-00:00:00");
    let parts: Vec<i64> = [
        "year",
        "month",
        "dayOfMonth",
        "hour",
        "minute",
        "second",
        "ms",
    ]
    .iter()
    .map(|name| int(&m, &format!("P.{name}")))
    .collect();
    assert_eq!(parts, [2026, 12, 16, 23, 15, 30, 250]);
    assert_eq!(shown("P.built"), shown("P.now"));
    assert_eq!(shown("P.first"), "D#2026-12-01");
    assert_eq!(shown("P.made"), "TOD#22:05:00");

    // What does not add up is refused before it runs, or stops the scan.
    let refused = |body: &str| {
        build_error(&format!(
            "PROGRAM P VAR d : DATE; t : TOD; dt : DT; n : DINT; END_VAR {body} END_PROGRAM"
        ))
    };
    assert!(
        refused("dt := n;").contains("DINT"),
        "{}",
        refused("dt := n;")
    );
    assert!(
        refused("n := dt;").contains("DATE_AND_TIME"),
        "{}",
        refused("n := dt;")
    );
    assert!(
        refused("d := dt;").contains("DATE_AND_TIME"),
        "{}",
        refused("d := dt;")
    );
    assert!(refused("SPLIT_DATE(d, HOUR => n);").contains("no output HOUR"));
    let mut machine = build(
        "PROGRAM P VAR d : DATE; n : INT := 30; END_VAR
        d := CONCAT_DATE(2026, 2, n); END_PROGRAM",
    );
    let error = machine
        .scan(&mut NoHost::default())
        .unwrap_err()
        .to_string();
    assert!(error.contains("there is no day 2026-2-30"), "{error}");

    // The host's clock as a date and time.
    let mut machine =
        build("PROGRAM P VAR now : DT; END_VAR now := TO_DT(EMU_UNIX()); END_PROGRAM");
    let mut host = NoHost {
        now_ms: 1_797_431_400_000,
        ..NoHost::default()
    };
    machine.scan(&mut host).unwrap();
    assert_eq!(
        machine.watch("P.now").unwrap().to_string(),
        "DT#2026-12-16-14:30:00"
    );
}

#[test]
fn a_warm_restart_keeps_what_is_retained() {
    let mut m = build(
        "VAR_GLOBAL RETAIN total : DINT; END_VAR
        VAR_GLOBAL scans : DINT; END_VAR
        PROGRAM P
        VAR RETAIN kept : INT := 1; timer : TON; END_VAR
        VAR PERSISTENT also : INT; END_VAR
        VAR NON_RETAIN gone : INT := 1; END_VAR
        VAR lost : INT; END_VAR
        kept := kept + 1; also := also + 1; gone := gone + 1; lost := lost + 1;
        total := total + 1; scans := scans + 1;
        END_PROGRAM",
    );
    for _ in 0..3 {
        m.scan(&mut NoHost::default()).unwrap();
    }
    let retained: Vec<String> = m.retained().into_iter().map(|(path, _)| path).collect();
    assert!(retained.contains(&"total".to_owned()), "{retained:?}");
    assert!(retained.contains(&"P.kept".to_owned()), "{retained:?}");
    assert!(
        retained.iter().any(|path| path.starts_with("P.timer.")),
        "{retained:?}"
    );
    assert!(
        !retained
            .iter()
            .any(|path| path.contains("gone") || path.contains("lost"))
    );
    m.warm_reset();
    let values = |m: &Machine| {
        ["total", "scans", "P.kept", "P.also", "P.gone", "P.lost"].map(|name| int(m, name))
    };
    assert_eq!(values(&m), [3, 0, 4, 3, 1, 0]);
    m.reset();
    assert_eq!(values(&m), [0, 0, 1, 0, 1, 0]);
}
