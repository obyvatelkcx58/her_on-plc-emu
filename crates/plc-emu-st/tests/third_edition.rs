//! What the third edition of IEC 61131-3 brought, and the dialects that took it: classes,
//! methods and interfaces, namespaces, references and pointers, arrays of any length, single
//! characters, parts of words; and what the standard had all along but the emulator lacked:
//! `RTC`, `SEMA`, `VAR_CONFIG`, `VAR_ACCESS` and tasks that interrupt one another.

use plc_emu_st::{
    Direct, Host, Instructions, Machine, NoHost, Resolver, Trigger, Type, Value, parse,
};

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

fn run_error(source: &str) -> String {
    build(source)
        .scan(&mut NoHost::default())
        .unwrap_err()
        .to_string()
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

const SHAPES: &str = "
    INTERFACE IShape
        METHOD Area : LREAL END_METHOD
        METHOD Name : STRING END_METHOD
    END_INTERFACE

    FUNCTION_BLOCK ABSTRACT Shape IMPLEMENTS IShape
        VAR_INPUT scale : LREAL := 1.0; END_VAR
        VAR calls : INT; END_VAR
        METHOD ABSTRACT Area : LREAL END_METHOD
        METHOD Name : STRING
            Name := 'shape';
        END_METHOD
        METHOD Count : INT
            calls := calls + 1;
            Count := calls;
        END_METHOD
    END_FUNCTION_BLOCK

    FUNCTION_BLOCK Square EXTENDS Shape
        VAR_INPUT side : LREAL; END_VAR
        METHOD Area : LREAL
            Area := side * side * scale;
        END_METHOD
        METHOD Name : STRING
            Name := CONCAT('square, a ', SUPER^.Name());
        END_METHOD
    END_FUNCTION_BLOCK

    FUNCTION_BLOCK Circle EXTENDS Shape
        VAR_INPUT r : LREAL; END_VAR
        METHOD Area : LREAL
            Area := 3.0 * r * r * scale;
        END_METHOD
    END_FUNCTION_BLOCK
";

#[test]
fn methods_are_called_on_what_an_object_is() {
    let m = run(&format!(
        "{SHAPES}
        PROGRAM P
        VAR
            sq : Square := (side := 2.0);
            ci : Circle := (r := 1.0, scale := 2.0);
            shapes : ARRAY[1..2] OF IShape;
            one : REF_TO Shape;
            i : INT;
            total : LREAL;
            names : STRING;
            counted : INT;
        END_VAR
            shapes[1] := sq;
            shapes[2] := ci;
            FOR i := 1 TO 2 DO
                total := total + shapes[i].Area();
                names := CONCAT(names, shapes[i].Name());
            END_FOR;
            one := REF(ci);
            counted := one^.Count();
            counted := ci.Count() + sq.Count();
        END_PROGRAM"
    ));
    assert_eq!(m.watch("P.total"), Some(Value::Real(10.0)));
    assert_eq!(text(&m, "P.names"), "square, a shapeshape");
    assert_eq!(int(&m, "P.counted"), 3);
    assert_eq!(int(&m, "P.ci.calls"), 2);
    assert_eq!(text(&m, "P.one"), "P.ci");
    assert_eq!(text(&m, "P.shapes[1]"), "P.sq");
}

#[test]
fn a_block_that_extends_another_runs_its_own_body_and_super_runs_the_other() {
    let m = run("
        FUNCTION_BLOCK Counter
            VAR_INPUT step : INT := 1; END_VAR
            VAR_OUTPUT n : INT; END_VAR
            n := n + step;
        END_FUNCTION_BLOCK

        FUNCTION_BLOCK Twice EXTENDS Counter
            VAR_OUTPUT calls : INT; END_VAR
            SUPER();
            SUPER^();
            calls := calls + 1;
        END_FUNCTION_BLOCK

        PROGRAM P
        VAR c : Twice; n, calls : INT; base : REF_TO Counter; END_VAR
            c(step := 5, n => n);
            base := REF(c);
            base^(step := 1);
            calls := c.calls;
        END_PROGRAM");
    // Through a reference to what it extends, it is still a Twice: its own body runs.
    assert_eq!(int(&m, "P.n"), 10);
    assert_eq!(int(&m, "P.c.n"), 12);
    assert_eq!(int(&m, "P.calls"), 2);
}

#[test]
fn this_and_methods_that_call_one_another() {
    let m = run("
        CLASS Account
            VAR balance : LREAL; END_VAR
            VAR PRIVATE hidden : INT := 7; END_VAR
            METHOD PUBLIC Deposit
                VAR_INPUT amount : LREAL; END_VAR
                THIS^.balance := THIS^.balance + amount;
            END_METHOD
            METHOD Twice
                VAR_INPUT amount : LREAL; END_VAR
                Deposit(amount);
                THIS^.Deposit(amount := amount);
            END_METHOD
            METHOD Me : REF_TO Account
                Me := THIS;
            END_METHOD
            METHOD Secret : INT
                Secret := hidden;
            END_METHOD
        END_CLASS

        PROGRAM P
        VAR a : Account; same : BOOL; s : INT; END_VAR
            a.Twice(2.5);
            same := a.Me() = REF(a);
            s := a.Secret();
        END_PROGRAM");
    assert_eq!(m.watch("P.a.balance"), Some(Value::Real(5.0)));
    assert!(flag(&m, "P.same"));
    assert_eq!(int(&m, "P.s"), 7);
}

#[test]
fn what_object_orientation_does_not_allow_is_refused() {
    let cases = [
        (
            "FUNCTION_BLOCK ABSTRACT A END_FUNCTION_BLOCK PROGRAM P VAR a : A; END_VAR END_PROGRAM",
            "A is ABSTRACT: only what extends it makes a variable",
        ),
        (
            "FUNCTION_BLOCK FINAL A END_FUNCTION_BLOCK FUNCTION_BLOCK B EXTENDS A END_FUNCTION_BLOCK",
            "A is FINAL: nothing extends it",
        ),
        (
            "FUNCTION_BLOCK A EXTENDS B END_FUNCTION_BLOCK FUNCTION_BLOCK B EXTENDS A END_FUNCTION_BLOCK",
            "A extends itself",
        ),
        (
            "FUNCTION_BLOCK A METHOD OVERRIDE M END_METHOD END_FUNCTION_BLOCK",
            "M overrides nothing: no block it extends has it",
        ),
        (
            "INTERFACE I METHOD M : INT END_METHOD END_INTERFACE
             FUNCTION_BLOCK A IMPLEMENTS I END_FUNCTION_BLOCK",
            "A has no method I.M of I",
        ),
        (
            "INTERFACE I METHOD M : INT END_METHOD END_INTERFACE
             FUNCTION_BLOCK A IMPLEMENTS I METHOD M : BOOL END_METHOD END_FUNCTION_BLOCK",
            "I.M does not take and give what I says it does",
        ),
        (
            "FUNCTION_BLOCK A METHOD FINAL M END_METHOD END_FUNCTION_BLOCK
             FUNCTION_BLOCK B EXTENDS A METHOD M END_METHOD END_FUNCTION_BLOCK",
            "M is FINAL: nothing overrides it",
        ),
        (
            "CLASS C VAR PRIVATE x : INT; END_VAR END_CLASS
             PROGRAM P VAR c : C; y : INT; END_VAR y := c.x; END_PROGRAM",
            "x is PRIVATE to C",
        ),
        (
            "CLASS C METHOD PROTECTED M END_METHOD END_CLASS
             PROGRAM P VAR c : C; END_VAR c.M(); END_PROGRAM",
            "C.M is PROTECTED to C",
        ),
        (
            "CLASS C END_CLASS PROGRAM P VAR c : C; END_VAR c(); END_PROGRAM",
            "a class has no statements of its own: call its methods",
        ),
        (
            "FUNCTION_BLOCK A METHOD FB_INIT END_METHOD END_FUNCTION_BLOCK",
            "a controller calls FB_INIT as it makes an instance or lets it go",
        ),
        (
            "PROGRAM P VAR x : INT; END_VAR x := SUPER^.y; END_PROGRAM",
            "SUPER: P extends nothing",
        ),
    ];
    for (source, wanted) in cases {
        let error = build_error(source);
        assert!(error.contains(wanted), "{source}\n{error}");
    }
}

#[test]
fn namespaces_qualify_names_and_using_brings_them_in() {
    let m = run("
        NAMESPACE Plant
            TYPE Mode : (IDLE, RUN); END_TYPE
            FUNCTION Double : INT VAR_INPUT x : INT; END_VAR Double := 2 * x; END_FUNCTION
            NAMESPACE Pumps
                FUNCTION_BLOCK Pump
                    VAR_OUTPUT twice : INT; mode : Mode := Mode#RUN; END_VAR
                    twice := Double(21);
                END_FUNCTION_BLOCK
            END_NAMESPACE
        END_NAMESPACE

        PROGRAM P
        USING Plant.Pumps;
        VAR a : Pump; b : Plant.Pumps.Pump; x, y : INT; END_VAR
            a();
            x := a.twice;
            y := Plant.Double(4);
        END_PROGRAM");
    assert_eq!(int(&m, "P.x"), 42);
    assert_eq!(int(&m, "P.y"), 8);
    assert_eq!(int(&m, "P.b.mode"), 1);
    let error = build_error(
        "NAMESPACE N FUNCTION F : INT F := 1; END_FUNCTION END_NAMESPACE
         PROGRAM P VAR x : INT; END_VAR x := F(); END_PROGRAM",
    );
    assert!(error.contains("F is not a function"), "{error}");
}

#[test]
fn references_and_pointers() {
    let m = run("
        TYPE Pair : STRUCT a, b : INT; END_STRUCT END_TYPE
        FUNCTION Bump
            VAR_INPUT p : REF_TO INT; END_VAR
            p^ := p^ + 1;
        END_FUNCTION

        PROGRAM P
        VAR
            x : INT := 5;
            pair : Pair;
            r : REF_TO INT;
            q : POINTER TO INT;
            pp : REF_TO Pair;
            alias : REFERENCE TO INT;
            list : ARRAY[0..3] OF INT := [10, 20, 30, 40];
            walk : POINTER TO INT;
            sum, third, size : INT;
            valid, empty, before : BOOL;
            nothing : REF_TO INT;
        END_VAR
            r := REF(x);
            r^ := r^ * 2;
            Bump(REF(x));
            q := ADR(x);
            q^ := q^ + 100;
            pp := REF(pair);
            pp^.b := 3;
            alias REF= x;
            alias := alias + 1000;
            walk := ADR(list);
            third := walk[2];
            WHILE walk < ADR(list) + 4 * SIZEOF(list[0]) DO
                sum := sum + walk^;
                walk := walk + SIZEOF(INT);
            END_WHILE;
            size := SIZEOF(pair);
            valid := __ISVALIDREF(r);
            empty := nothing = NULL AND nothing = 0;
            before := ADR(list[1]) < ADR(list[2]);
        END_PROGRAM");
    assert_eq!(int(&m, "P.x"), 1111);
    assert_eq!(int(&m, "P.pair.b"), 3);
    assert_eq!(int(&m, "P.third"), 30);
    assert_eq!(int(&m, "P.sum"), 100);
    assert_eq!(int(&m, "P.size"), 4);
    assert!(flag(&m, "P.valid") && flag(&m, "P.empty") && flag(&m, "P.before"));
    assert_eq!(text(&m, "P.r"), "P.x");
    assert_eq!(text(&m, "P.alias"), "P.x");
    assert_eq!(text(&m, "P.nothing"), "NULL");
}

#[test]
fn a_reference_that_refers_to_nothing_stops_the_program() {
    let error = run_error(
        "PROGRAM P VAR r : REF_TO INT; x : INT; END_VAR
         x := r^;
         END_PROGRAM",
    );
    assert_eq!(
        error,
        "test.st:2:16: a reference that refers to nothing (NULL) is followed"
    );
    let error = run_error(
        "FUNCTION Leak : REF_TO INT VAR local : INT; END_VAR Leak := REF(local); END_FUNCTION
         PROGRAM P VAR r : REF_TO INT; x : INT; END_VAR
         r := Leak();
         x := r^;
         END_PROGRAM",
    );
    assert!(
        error.contains("a reference to a variable of a call that has ended"),
        "{error}"
    );
    let error = run_error(
        "PROGRAM P VAR list : ARRAY[1..2] OF INT; p : POINTER TO INT; END_VAR
         p := ADR(list) + 3 * SIZEOF(INT);
         END_PROGRAM",
    );
    assert!(
        error.contains("the pointer leaves the array it points into"),
        "{error}"
    );
}

#[test]
fn a_cast_with_attempt_gives_null_when_the_object_is_not_of_the_type() {
    let m = run(&format!(
        "{SHAPES}
        PROGRAM P
        VAR
            sq : Square;
            any : IShape;
            asSquare : REF_TO Square;
            asCircle : REF_TO Circle;
            isSquare, isCircle : BOOL;
        END_VAR
            any := sq;
            asSquare ?= any;
            asCircle ?= any;
            isSquare := asSquare <> 0;
            isCircle := asCircle <> NULL;
        END_PROGRAM"
    ));
    assert!(flag(&m, "P.isSquare"));
    assert!(!flag(&m, "P.isCircle"));
}

#[test]
fn in_outs_are_linked_to_their_arguments() {
    let m = run("
        FUNCTION_BLOCK Acc
            VAR_IN_OUT total : INT; END_VAR
            VAR_INPUT add : INT; END_VAR
            total := total + add;
        END_FUNCTION_BLOCK
        FUNCTION Swap
            VAR_IN_OUT a, b : INT; END_VAR
            VAR t : INT; END_VAR
            t := a; a := b; b := t;
        END_FUNCTION
        PROGRAM P
        VAR acc : Acc; sum : INT := 1; x : INT := 1; y : INT := 2; w : WORD; END_VAR
            acc(total := sum, add := 4);
            acc(total := sum, add := 5);
            Swap(x, y);
            w.%X3 := TRUE;
        END_PROGRAM");
    assert_eq!(int(&m, "P.sum"), 10);
    assert_eq!(int(&m, "P.acc.total"), 10);
    assert_eq!((int(&m, "P.x"), int(&m, "P.y")), (2, 1));
    assert_eq!(int(&m, "P.w"), 8);
}

#[test]
fn arrays_of_any_length() {
    let m = run("
        FUNCTION Sum : DINT
            VAR_IN_OUT list : ARRAY[*] OF INT; END_VAR
            VAR i : DINT; END_VAR
            FOR i := LOWER_BOUND(list, 1) TO UPPER_BOUND(list, 1) DO
                Sum := Sum + list[i];
            END_FOR;
        END_FUNCTION
        FUNCTION Corner : INT
            VAR_INPUT table : ARRAY[*, *] OF INT; END_VAR
            Corner := table[UPPER_BOUND(table, 1), UPPER_BOUND(table, 2)];
        END_FUNCTION
        FUNCTION Clear
            VAR_IN_OUT list : ARRAY[*] OF INT; END_VAR
            VAR i : DINT; END_VAR
            FOR i := LOWER_BOUND(list, 1) TO UPPER_BOUND(list, 1) DO
                list[i] := 0;
            END_FOR;
        END_FUNCTION
        PROGRAM P
        VAR
            small : ARRAY[1..3] OF INT := [1, 2, 3];
            large : ARRAY[-2..2] OF INT := [10, 20, 30, 40, 50];
            table : ARRAY[0..1, 5..6] OF INT := [1, 2, 3, 4];
            a, b, c : DINT;
        END_VAR
            a := Sum(small);
            b := Sum(large);
            c := Corner(table);
            Clear(small);
        END_PROGRAM");
    assert_eq!(int(&m, "P.a"), 6);
    assert_eq!(int(&m, "P.b"), 150);
    assert_eq!(int(&m, "P.c"), 4);
    assert_eq!(int(&m, "P.small[2]"), 0);
    let error =
        build_error("FUNCTION_BLOCK F VAR list : ARRAY[*] OF INT; END_VAR END_FUNCTION_BLOCK");
    assert!(
        error.contains("ARRAY[*] is for a VAR_IN_OUT or a VAR_INPUT"),
        "{error}"
    );
}

#[test]
fn characters_and_parts_of_words() {
    let m = run("
        PROGRAM P
        VAR
            c : CHAR := 'A';
            w : WCHAR := \"Ω\";
            s : STRING;
            code, wide : INT;
            next : CHAR;
            word : DWORD := 16#12345678;
            low : BYTE;
            high : WORD;
            bit : BOOL;
        END_VAR
            code := CHAR_TO_INT(c);
            wide := WCHAR_TO_UINT(w);
            next := INT_TO_CHAR(code + 1);
            s := CONCAT(c, next);
            low := word.%B0;
            high := word.%W1;
            bit := word.%X4;
            word.%B3 := 16#AB;
        END_PROGRAM");
    assert_eq!(int(&m, "P.code"), 65);
    assert_eq!(int(&m, "P.wide"), 937);
    assert_eq!(text(&m, "P.s"), "AB");
    assert_eq!(int(&m, "P.low"), 0x78);
    assert_eq!(int(&m, "P.high"), 0x1234);
    assert!(flag(&m, "P.bit"));
    assert_eq!(int(&m, "P.word"), 0xAB34_5678);
    assert!(
        build_error("PROGRAM P VAR c : CHAR := 'AB'; END_VAR END_PROGRAM")
            .contains("'AB' is not one character")
    );
    assert!(
        build_error("PROGRAM P VAR w : WORD; b : BYTE; END_VAR b := w.%B2; END_PROGRAM")
            .contains("has no byte 2")
    );
}

#[test]
fn the_clock_and_the_semaphore_of_the_standard() {
    let mut m = build(
        "
        PROGRAM P
        VAR
            clock : RTC;
            set : BOOL;
            now : DT;
            sem : SEMA;
            claim, release, first, second : BOOL;
        END_VAR
            clock(IN := set, PDT := DT#2026-12-16-08:00:00, CDT => now);
            sem(CLAIM := claim, RELEASE := release, BUSY => first);
            sem(CLAIM := claim, RELEASE := release, BUSY => second);
        END_PROGRAM",
    );
    let mut host = NoHost::default();
    m.poke("P.claim", Value::Bool(true)).unwrap();
    m.poke("P.set", Value::Bool(true)).unwrap();
    m.scan(&mut host).unwrap();
    assert!(!flag(&m, "P.first") && flag(&m, "P.second"));
    host.now_ms = 90_000;
    m.scan(&mut host).unwrap();
    assert_eq!(
        m.watch("P.now").map(|v| v.to_string()),
        Some("DT#2026-12-16-08:01:30".into())
    );
    m.poke("P.claim", Value::Bool(false)).unwrap();
    m.poke("P.release", Value::Bool(true)).unwrap();
    m.scan(&mut host).unwrap();
    assert!(!flag(&m, "P.second"));
    // A program of its own that declares one of these names keeps it.
    let m = run("
        FUNCTION_BLOCK RTC VAR_OUTPUT mine : BOOL; END_VAR mine := TRUE; END_FUNCTION_BLOCK
        PROGRAM P VAR r : RTC; ok : BOOL; END_VAR r(); ok := r.mine; END_PROGRAM");
    assert!(flag(&m, "P.ok"));
}

struct Plant {
    inputs: [i64; 8],
    outputs: [i64; 8],
    now_ms: i64,
}

impl Resolver for Plant {
    fn name(&mut self, _: &str) -> Option<(u32, Type)> {
        None
    }

    fn direct(&mut self, address: &Direct, _: Option<&Type>) -> Result<(u32, Type), String> {
        let at = u32::from(address.bit.unwrap_or(0)) + address.index;
        let id = match address.location {
            'I' => at,
            _ => 100 + at,
        };
        let ty = match address.size {
            Some('W') => Type::INT,
            _ => Type::Bool,
        };
        Ok((id, ty))
    }
}

impl Host for Plant {
    fn load(&mut self, id: u32, _: &[usize]) -> Value {
        match id {
            0..100 => Value::Int(self.inputs[id as usize]),
            _ => Value::Int(self.outputs[id as usize - 100]),
        }
    }

    fn store(&mut self, id: u32, _: &[usize], value: Value) {
        if id >= 100 {
            self.outputs[id as usize - 100] = value.as_i64().unwrap_or(0);
        }
    }

    fn now_ms(&mut self) -> i64 {
        self.now_ms
    }
}

#[test]
fn a_configuration_gives_addresses_initial_values_and_names() {
    let source = "
        FUNCTION_BLOCK Valve
            VAR open AT %Q* : BOOL; limit : INT := 1; END_VAR
            VAR_INPUT go : BOOL; END_VAR
            open := go;
        END_FUNCTION_BLOCK
        PROGRAM Main
            VAR_INPUT level : INT; END_VAR
            VAR_OUTPUT high : BOOL; END_VAR
            VAR v1, v2 : Valve; sensor AT %I* : INT; seen : INT; END_VAR
            v1(go := level > 5);
            v2(go := sensor > 5);
            seen := sensor;
            high := v1.open;
        END_PROGRAM
        CONFIGURATION Cell
            VAR_GLOBAL tank : INT := 7; alarm : BOOL; END_VAR
            RESOURCE Cpu ON PLC
                TASK Fast(INTERVAL := T#10ms);
                PROGRAM M WITH Fast : Main(level := tank, high => alarm);
            END_RESOURCE
            VAR_CONFIG
                Cpu.M.v1.open AT %QX0.1 : BOOL;
                Cpu.M.v2.open AT %QX0.2 : BOOL;
                Cpu.M.sensor AT %IW3 : INT;
                Cpu.M.v2.limit : INT := 9;
            END_VAR
            VAR_ACCESS
                Level : Cpu.M.level : INT READ_ONLY;
                Limit : M.v2.limit : INT READ_WRITE;
            END_VAR
        END_CONFIGURATION";
    let unit = parse(source, "test.st").unwrap();
    let mut plant = Plant {
        inputs: [0, 0, 0, 8, 0, 0, 0, 0],
        outputs: [0; 8],
        now_ms: 0,
    };
    let mut m = Machine::build(&[&unit], &[], &mut plant).unwrap_or_else(|e| panic!("{e}"));
    m.scan(&mut plant).unwrap();
    assert_eq!(plant.outputs[1], 1);
    assert_eq!(plant.outputs[2], 1);
    assert_eq!(int(&m, "M.seen"), 8);
    assert!(flag(&m, "alarm"));
    assert_eq!(int(&m, "Limit"), 9);
    assert_eq!(int(&m, "Level"), 7);
    assert_eq!(
        m.poke("Level", Value::Int(1)).unwrap_err(),
        "Level is READ_ONLY"
    );
    m.poke("Limit", Value::Int(4)).unwrap();
    assert_eq!(int(&m, "M.v2.limit"), 4);
    assert!(!m.variables().iter().any(|(name, _)| name.contains("open")));

    let missing = source.replace("Cpu.M.v2.open AT %QX0.2 : BOOL;", "");
    let unit = parse(&missing, "test.st").unwrap();
    let error = Machine::build(&[&unit], &[], &mut plant).unwrap_err();
    assert_eq!(
        error.message,
        "M.v2.open is declared AT %Q*: VAR_CONFIG gives it no address"
    );
}

#[test]
fn a_task_of_a_higher_priority_interrupts_one_of_a_lower() {
    let source = "
        VAR_GLOBAL go, done : BOOL; log : ARRAY[1..4] OF INT; n : INT; END_VAR
        PROGRAM Slow
            n := n + 1; log[n] := 1;
            go := TRUE;
            n := n + 1; log[n] := 2;
        END_PROGRAM
        PROGRAM Urgent
            n := n + 1; log[n] := 9;
        END_PROGRAM
        CONFIGURATION C
            TASK Background(INTERVAL := T#100ms, PRIORITY := 5);
            TASK Alarm(SINGLE := go, PRIORITY := 1);
            PROGRAM S WITH Background : Slow;
            PROGRAM U WITH Alarm : Urgent;
        END_CONFIGURATION";
    let mut m = build(source);
    // The urgent one comes first in a scan; it waits for the edge of GO.
    assert_eq!(m.programs()[0].name, "U");
    let mut host = NoHost::default();
    assert_eq!(m.triggers(&mut host), [Trigger::Off, Trigger::None]);
    m.run(1, &mut host).unwrap();
    let log: Vec<i64> = (1..=3).map(|i| int(&m, &format!("log[{i}]"))).collect();
    assert_eq!(log, [1, 9, 2]);
    // Its edge is spent: the next scan does not run it again.
    assert_eq!(m.triggers(&mut host), [Trigger::On, Trigger::None]);
}

/// A host whose clock moves with the instructions: an interval task comes due in the middle of
/// a long program.
struct Timed {
    now_ms: i64,
    next_ms: i64,
    faults: Vec<String>,
}

impl Host for Timed {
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

    fn faulted(&mut self, _: usize, error: &plc_emu_st::Error) -> bool {
        self.faults.push(error.to_string());
        true
    }
}

#[test]
fn an_interval_task_interrupts_when_its_time_comes() {
    let mut m = build(
        "
        VAR_GLOBAL turns, ticks : INT; seen : ARRAY[1..10] OF INT; END_VAR
        PROGRAM Long
            VAR i : INT; END_VAR
            FOR i := 1 TO 40 DO turns := turns + 1; END_FOR;
        END_PROGRAM
        PROGRAM Tick
            ticks := ticks + 1;
            seen[ticks] := turns;
            IF ticks = 2 THEN ticks := ticks / 0; END_IF;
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
        faults: Vec::new(),
    };
    m.run(1, &mut host).unwrap();
    assert_eq!(int(&m, "turns"), 40);
    assert!(int(&m, "ticks") >= 2);
    assert!(int(&m, "seen[1]") > 0 && int(&m, "seen[1]") < 40);
    assert_eq!(host.faults.len(), 1);
    assert!(
        host.faults[0].contains("division by zero"),
        "{:?}",
        host.faults
    );
}
