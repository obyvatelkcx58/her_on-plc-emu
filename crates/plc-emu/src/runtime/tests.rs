use std::time::{Duration, Instant};

use plc_emu_core::{Area, DataType, Scalar};
use plc_emu_st::{Instructions, ProgramInfo, Trigger, Type, Value};

use super::*;
use crate::site::Site;

#[test]
fn direct_types() {
    assert_eq!(
        direct_type(1, false, None),
        Ok((DataType::Uint16, Type::UINT))
    );
    assert_eq!(
        direct_type(2, false, Some(&Type::Real)),
        Ok((DataType::Float32, Type::Real))
    );
    assert_eq!(
        direct_type(2, false, Some(&Type::DINT)),
        Ok((DataType::Int32, Type::DINT))
    );
    assert!(direct_type(1, false, Some(&Type::Real)).is_err());
    assert_eq!(direct_type(1, true, None), Ok((DataType::Bool, Type::Bool)));
    assert!(direct_type(1, true, Some(&Type::INT)).is_err());
}

#[test]
fn tasks_run_at_their_interval() {
    let programs = [
        ProgramInfo {
            name: "a".into(),
            program: "A".into(),
            interval_ms: None,
            priority: None,
            event: false,
        },
        ProgramInfo {
            name: "b".into(),
            program: "B".into(),
            interval_ms: Some(100),
            priority: None,
            event: false,
        },
    ];
    assert_eq!(period(None, &programs, 0.02), 20.0);
    assert_eq!(period(Some(0.05), &programs, 0.02), 50.0);
    assert_eq!(period(None, &programs[1..], 0.02), 100.0);
    // An edge is looked for at every scan of the device, and at no fewer of them than the
    // intervals ask for.
    let mut event = programs[1].clone();
    event.event = true;
    assert_eq!(period(None, &[event.clone()], 0.02), 20.0);
    assert_eq!(period(None, &[event.clone()], 0.5), 100.0);
    event.interval_ms = None;
    assert_eq!(period(None, &[event], 0.02), 20.0);
    assert_eq!(period(None, &[], 0.02), 20.0);
    let mut tasks = Tasks::new(&programs);
    let runs: Vec<(bool, bool)> = (0..6)
        .map(|n| f64::from(n) * 50.0)
        .map(|now| {
            (
                tasks.due(0, Trigger::None, now, 50.0),
                tasks.due(1, Trigger::None, now, 50.0),
            )
        })
        .collect();
    assert_eq!(runs.iter().filter(|(a, _)| *a).count(), 6);
    assert_eq!(
        runs.iter().map(|(_, b)| *b).collect::<Vec<_>>(),
        [true, false, true, false, true, false]
    );
    let mut due = |index, trigger| tasks.due(index, trigger, 1000.0, 50.0);
    assert!(due(0, Trigger::Rose) && !due(0, Trigger::On) && !due(0, Trigger::Off));
    assert!(!due(1, Trigger::On) && due(1, Trigger::Off) && due(1, Trigger::Rose));
}

#[test]
fn a_task_keeps_an_interval_that_is_no_multiple_of_the_scan() {
    let task = |ms| ProgramInfo {
        name: "a".into(),
        program: "A".into(),
        interval_ms: Some(ms),
        priority: None,
        event: false,
    };
    let runs = |interval: i64, scans: &[f64]| -> Vec<f64> {
        let mut tasks = Tasks::new(&[task(interval)]);
        let due = |now: &f64| tasks.due(0, Trigger::None, *now, 20.0);
        scans.iter().copied().filter(due).collect()
    };
    let scans: Vec<f64> = (0..500).map(|n| f64::from(n) * 20.0).collect();
    assert_eq!(
        runs(50, &scans)[..6],
        [0.0, 40.0, 100.0, 140.0, 200.0, 240.0]
    );
    for (interval, count) in [(5, 500), (20, 500), (50, 200), (70, 143), (1000, 10)] {
        assert_eq!(runs(interval, &scans).len(), count, "{interval} ms");
    }
    // What a pause leaves out is not made up for.
    let late = [0.0, 20.0, 400.0, 420.0, 440.0, 460.0];
    assert_eq!(runs(50, &late), [0.0, 400.0, 440.0]);
}

#[test]
fn a_late_thread_does_not_catch_up_in_a_burst() {
    assert_eq!(later(100.0, 50.0, 120.0), 150.0);
    assert_eq!(later(100.0, 50.0, 400.0), 400.0);
}

const COUNT: &str = "PROGRAM Count VAR n : DINT; END_VAR n := n + 1; END_PROGRAM";

/// A site in a directory of its own, with the program files it names.
fn site(name: &str, programs: &[(&str, &str)], text: &str) -> Site {
    let dir = std::env::temp_dir().join(format!("plc-emu-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (file, program) in programs {
        std::fs::write(dir.join(file), program).unwrap();
    }
    Site::parse(text, &dir.join("site.toml"), &dir).unwrap()
}

const SLOW: &str = r#"
        [[devices]]
        name = "slow"
        programs = ["count.st"]
        scan = 0
        overrides = { hardware = { overhead = "50ms", word = "1ms" } }
    "#;

#[test]
fn a_scan_takes_as_long_as_on_its_hardware() {
    let site = site("hardware", &[("count.st", COUNT)], SLOW);
    let mut runtime = Runtime::build(&site).unwrap();
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(600) {
        let wait = runtime.step();
        std::thread::sleep(wait.min(Duration::from_millis(2)));
    }
    let station = &runtime.stations[0];
    // The program's call, the load of n, the addition and the store: 4 instructions on words,
    // 1 ms each, and 50 ms of the system's.
    assert_eq!(
        station.instructions,
        Instructions {
            bit: 0,
            word: 4,
            float: 0
        }
    );
    assert_eq!(station.hardware_scan_us, 54_000);
    // A cyclic task: a scan as soon as the last one ends, 54 ms each, not thousands of them.
    assert!((9..=12).contains(&station.scans), "{} scans", station.scans);
}

#[test]
fn a_scan_that_starts_late_is_counted() {
    let text = r#"
            [[devices]]
            name = "plc"
            programs = ["count.st"]
            scan = "10ms"
        "#;
    let site = site("late", &[("count.st", COUNT)], text);
    let mut runtime = Runtime::build(&site).unwrap();
    while runtime.stations[0].scans < 3 {
        std::thread::sleep(runtime.step().min(Duration::from_millis(1)));
    }
    let before = runtime.stations[0].late.overruns;
    // The thread is away for more than three cycles.
    std::thread::sleep(Duration::from_millis(35));
    runtime.step();
    let late = runtime.stations[0].late;
    assert_eq!(
        (runtime.stations[0].scans, late.overruns),
        (4, before + 1),
        "one scan, however many cycles were left out"
    );
    assert!(
        late.last_us >= 25_000 && late.max_us >= late.last_us,
        "{late:?}"
    );
    assert!(late.mean_us() >= 8_000, "{late:?}");

    let mut simulated = Runtime::simulated(&site).unwrap();
    simulated.advance(1000.0);
    assert_eq!(simulated.stations[0].scans, 100);
    assert_eq!(
        simulated.stations[0].late.max_us, 0,
        "a time that is moved is never late"
    );
}

#[test]
fn retained_values_last_through_a_warm_restart_and_a_reload() {
    let program = "PROGRAM Count VAR RETAIN kept : DINT; END_VAR VAR lost : DINT; END_VAR
            kept := kept + 1; lost := lost + 1; END_PROGRAM";
    let text = r#"
            [[devices]]
            name = "plc"
            programs = ["count.st"]
            scan = "100ms"
        "#;
    let site = site("retain", &[("count.st", program)], text);
    let mut runtime = Runtime::simulated(&site).unwrap();
    let value = |runtime: &Runtime, name: &str| runtime.watch(Some(0), name);
    runtime.advance(1000.0);
    assert_eq!(value(&runtime, "Count.kept"), Some(Value::Int(10)));
    runtime.warm_restart(0);
    assert_eq!(value(&runtime, "Count.kept"), Some(Value::Int(10)));
    assert_eq!(value(&runtime, "Count.lost"), Some(Value::Int(0)));
    runtime.advance(500.0);
    runtime.reload(0).unwrap();
    assert_eq!(value(&runtime, "Count.kept"), Some(Value::Int(15)));
    assert_eq!(value(&runtime, "Count.lost"), Some(Value::Int(0)));
    runtime.restart(0, true);
    assert_eq!(value(&runtime, "Count.kept"), Some(Value::Int(0)));
}

#[test]
fn simulated_time_scans_when_it_is_moved() {
    let text = r#"
            [[devices]]
            name = "plc"
            programs = ["count.st"]
            scan = "100ms"
        "#;
    let site = site("simulated", &[("count.st", COUNT)], text);
    let mut runtime = Runtime::simulated(&site).unwrap();
    std::thread::sleep(Duration::from_millis(5));
    runtime.step();
    assert_eq!((runtime.sim_ms(), runtime.stations[0].scans), (0.0, 0));
    runtime.advance(1000.0);
    assert_eq!((runtime.sim_ms(), runtime.stations[0].scans), (1000.0, 10));
    // However the time is cut, a scan runs at its own moment.
    for _ in 0..1000 {
        runtime.advance(1.0);
    }
    assert_eq!((runtime.sim_ms(), runtime.stations[0].scans), (2000.0, 20));
    assert_eq!(runtime.watch(Some(0), "Count.n"), Some(Value::Int(20)));

    let mut real = Runtime::build(&site).unwrap();
    real.advance(1000.0);
    assert_eq!(real.stations[0].scans, 0, "the host's time takes no orders");
}

#[test]
fn simulated_time_keeps_the_time_of_the_hardware() {
    let site = site("simulated-hardware", &[("count.st", COUNT)], SLOW);
    let mut runtime = Runtime::simulated(&site).unwrap();
    let ticks = runtime.stations[0].scans();
    runtime.advance(600.0);
    // Scans of 54 ms from 0: the twelfth starts at 594 ms and has not ended.
    assert_eq!(runtime.stations[0].scans, 12);
    assert_eq!(*ticks.borrow(), 11);
}

const ARRAYS: &str = r#"
        [points]
        total = { address = 40001, type = "float32" }
        cells = { address = 40101, type = "uint16", scale = 0.001, unit = "V", count = 4 }
        temps = { address = 40201, type = "int16", count = [2, 3], stride = [10, 2], first = 0 }
        status = { address = 40301, type = "uint16", count = 3 }
        names = { address = 40401, type = "string", length = 4, count = 2 }

        [bits]
        fault = { source = "status", bits = 0, alarm = true }
    "#;

#[test]
fn a_program_sees_the_arrays_of_its_map_and_of_its_memory() {
    let program = "PROGRAM Main
            VAR
                i, j : INT;
                done : BOOL;
                copy : ARRAY[1..4] OF LREAL;
                log AT %MW500 : ARRAY[0..3] OF INT := [7, 8, 9];
                wide AT %MD300 : ARRAY[1..2] OF REAL;
                flags AT %MX700.14 : ARRAY[0..3] OF BOOL;
                outs AT %QX1.0 : ARRAY[0..9] OF BOOL;
            END_VAR
            IF NOT done THEN
                FOR i := 1 TO 4 DO
                    cells[i] := cells[i] + INT_TO_LREAL(i) / 10.0;
                END_FOR;
                copy := cells;
                total := copy[1] + copy[2] + copy[3] + copy[4];
                done := TRUE;
            END_IF;
            FOR i := 0 TO 1 DO
                FOR j := 0 TO 2 DO
                    temps[i, j] := i * 10 + j;
                END_FOR;
            END_FOR;
            status[2] := 1;
            fault[3] := fault[2];
            names[2] := 'AB';
            log[3] := log[0] + log[1];
            wide[2] := 1.5;
            flags[1] := TRUE;
            flags[2] := flags[1];
            outs[9] := TRUE;
            END_PROGRAM";
    let reader = "PROGRAM Reader VAR seen : LREAL; END_VAR
            seen := PLC.cells[2] + INT_TO_LREAL(PLC.temps[1, 2]);
            END_PROGRAM";
    let text = r#"
            [[devices]]
            name = "plc"
            maps = ["map.toml"]
            programs = ["main.st"]
            scan = "100ms"
            initial = { cells = 3.0 }
            access = { cells = "read-write" }

            [[devices]]
            name = "reader"
            programs = ["reader.st"]
            scan = "100ms"
        "#;
    let files = [
        ("map.toml", ARRAYS),
        ("main.st", program),
        ("reader.st", reader),
    ];
    let mut runtime = Runtime::simulated(&site("arrays", &files, text)).unwrap();
    runtime.advance(100.0);
    let device = runtime.stations[0].device.clone();
    assert_eq!(device.tags().len(), 1 + 4 + 6 + 3 + 2 + 3);
    let get = |name: &str| device.image().scalar(device.tag(name).unwrap());
    let near = |name: &str, value: f64| match get(name) {
        Scalar::Number(x) => (x - value).abs() < 1e-9,
        Scalar::Text(_) => false,
    };
    let holding = |register, count| device.image().words(Area::HoldingRegister, register, count);
    assert_eq!(holding(101, 4), [3100, 3200, 3300, 3400]);
    assert!(near("cells[3]", 3.3) && near("total", 13.0));
    // The second row of temps is 10 registers after the first, its values 2 apart.
    assert!(near("temps[1,2]", 12.0));
    assert_eq!(holding(211, 5), [10, 0, 11, 0, 12]);
    assert_eq!(holding(301, 3), [0, 1, 1]);
    assert!(near("fault[2]", 1.0));
    assert_eq!(get("names[2]"), Scalar::Text("AB".into()));
    assert_eq!(holding(500, 4), [7, 8, 9, 15]);
    assert_eq!(holding(600, 4), [0, 0, 0x3FC0, 0]);
    assert_eq!(holding(700, 2), [0x8000, 0x0001]);
    assert_eq!(device.image().words(Area::Coil, 8, 10)[9], 1);
    // A master writes an element as any other value; the other device reads two of them.
    assert_eq!(device.write(Area::HoldingRegister, 102, &[4000]), Ok(()));
    runtime.advance(100.0);
    match runtime.watch(Some(1), "Reader.seen") {
        Some(Value::Real(seen)) => assert!((seen - 16.0).abs() < 1e-9, "{seen}"),
        other => panic!("{other:?}"),
    }

    let refused = |declaration: &str| {
        let program = format!("PROGRAM Main VAR {declaration} END_VAR END_PROGRAM");
        let files = [
            ("map.toml", ARRAYS),
            ("main.st", program.as_str()),
            ("reader.st", reader),
        ];
        let error = Runtime::simulated(&site("arrays-refused", &files, text)).unwrap_err();
        format!("{error:#}")
    };
    assert!(refused("a AT %MW10 : ARRAY[0..3] OF REAL;").contains("does not fit"));
    assert!(refused("a AT %MW65530 : ARRAY[0..9] OF INT;").contains("past the end"));
    assert!(refused("a AT %MX10.0 : ARRAY[0..3] OF INT;").contains("a bit holds a BOOL"));
}

#[test]
fn a_program_sees_the_bytes_of_its_map_as_short_integers() {
    let map = r#"
            [points]
            steps = { address = 40001, type = "uint8", initial = 250 }
            trim = { address = 40002, type = "int8", access = "read-write" }
            sum = { address = 40003, type = "int16" }
        "#;
    // steps is a USINT and goes round at 256, as on a controller; trim is a SINT.
    let program = "PROGRAM Main
            steps := steps + 4;
            sum := trim + USINT_TO_INT(steps);
            END_PROGRAM";
    let text = r#"
            [[devices]]
            name = "plc"
            maps = ["map.toml"]
            programs = ["main.st"]
            scan = "100ms"
        "#;
    let site = site("bytes", &[("map.toml", map), ("main.st", program)], text);
    let mut runtime = Runtime::simulated(&site).unwrap();
    let device = runtime.stations[0].device.clone();
    let holding = Area::HoldingRegister;
    runtime.advance(100.0);
    assert_eq!(device.read(holding, 1, 3), Ok(vec![254, 0, 254]));
    assert_eq!(device.write(holding, 2, &[0xFFFD]), Ok(()));
    runtime.advance(100.0);
    assert_eq!(device.read(holding, 1, 3), Ok(vec![2, 0xFFFD, 0xFFFF]));
}

#[test]
fn a_task_waits_for_the_edge_of_a_point_that_a_master_writes() {
    let program = "PROGRAM Count VAR n : DINT; END_VAR n := n + 1; END_PROGRAM
            CONFIGURATION plant
                TASK OnStart(SINGLE := startCmd, PRIORITY := 1);
                TASK OnWorld(SINGLE := alarm, INTERVAL := T#500ms, PRIORITY := 2);
                TASK Slow(INTERVAL := T#200ms, PRIORITY := 3);
                PROGRAM edges WITH OnStart : Count;
                PROGRAM both WITH OnWorld : Count;
                PROGRAM slow WITH Slow : Count;
            END_CONFIGURATION";
    let map = r#"
            [points]
            startCmd = { address = 17, type = "bool", access = "read-write" }
        "#;
    let text = r#"
            [world]
            programs = ["world.st"]
            scan = "100ms"

            [[devices]]
            name = "plc"
            maps = ["map.toml"]
            programs = ["count.st"]
            scan = "100ms"
        "#;
    let world = "VAR_GLOBAL alarm : BOOL; END_VAR PROGRAM World END_PROGRAM";
    let files = [
        ("count.st", program),
        ("map.toml", map),
        ("world.st", world),
    ];
    let mut runtime = Runtime::simulated(&site("event", &files, text)).unwrap();
    let device = runtime.stations[0].device.clone();
    let counts = |runtime: &Runtime| {
        ["edges.n", "both.n", "slow.n"].map(|name| match runtime.watch(Some(0), name) {
            Some(Value::Int(n)) => n,
            other => panic!("{name}: {other:?}"),
        })
    };
    let start = |on: u16| device.write(Area::Coil, 17, &[on]).unwrap();
    runtime.advance(1000.0);
    assert_eq!(counts(&runtime), [0, 2, 5]);
    start(1);
    runtime.poke(None, "alarm", Value::Bool(true)).unwrap();
    runtime.advance(1000.0);
    assert_eq!(counts(&runtime), [1, 3, 10], "an edge runs a program once");
    start(0);
    runtime.advance(100.0);
    start(1);
    runtime.advance(900.0);
    assert_eq!(counts(&runtime), [2, 3, 15]);
    // A restart forgets what the variable was: it is on, and that is an edge again.
    runtime.restart(0, true);
    runtime.advance(1000.0);
    assert_eq!(counts(&runtime), [1, 1, 5]);
}

#[test]
fn a_task_of_a_higher_priority_interrupts_a_long_program_when_its_time_comes() {
    let program = "VAR_GLOBAL turns, ticks, seen : DINT; END_VAR
            PROGRAM Long VAR i : INT; END_VAR
                FOR i := 1 TO 100 DO turns := turns + 1; END_FOR;
            END_PROGRAM
            PROGRAM Tick
                ticks := ticks + 1;
                IF ticks = 2 THEN seen := turns; END_IF;
                IF ticks = 3 THEN ticks := ticks / 0; END_IF;
            END_PROGRAM
            CONFIGURATION plant
                TASK Slow(INTERVAL := T#2s, PRIORITY := 9);
                TASK Fast(INTERVAL := T#100ms, PRIORITY := 0);
                PROGRAM long WITH Slow : Long;
                PROGRAM tick WITH Fast : Tick;
            END_CONFIGURATION";
    let text = r#"
            [[devices]]
            name = "plc"
            programs = ["tasks.st"]
            on_fault = "continue"
            overrides = { hardware = { bit = "1ms", word = "1ms" } }
        "#;
    let mut runtime =
        Runtime::simulated(&site("interrupts", &[("tasks.st", program)], text)).unwrap();
    runtime.advance(1000.0);
    let int = |name: &str| match runtime.watch(Some(0), name) {
        Some(Value::Int(n)) => n,
        other => panic!("{name}: {other:?}"),
    };
    // The fast task ran in the middle of the long program, a hundred milliseconds of
    // instructions into it, and its fault did not stop the long one.
    assert_eq!(int("turns"), 100);
    assert!((1..100).contains(&int("seen")), "{}", int("seen"));
    assert!(int("ticks") >= 3);
    assert!(
        runtime.stations[0]
            .fault
            .as_deref()
            .is_some_and(|fault| fault.contains("division by zero"))
    );
}

#[test]
fn resources_and_function_blocks_run_at_tasks_of_their_own() {
    let program = "FUNCTION_BLOCK Tally
                VAR_OUTPUT n : INT; END_VAR
                n := n + 1;
            END_FUNCTION_BLOCK
            PROGRAM Main
                VAR own, quick : Tally; END_VAR
                own();
            END_PROGRAM
            CONFIGURATION plant
                RESOURCE left ON PLC
                    TASK Cyclic(INTERVAL := T#500ms, PRIORITY := 2);
                    TASK Fast(INTERVAL := T#100ms, PRIORITY := 1);
                    PROGRAM main WITH Cyclic : Main(quick WITH Fast);
                END_RESOURCE
                RESOURCE right ON PLC
                    TASK Cyclic(INTERVAL := T#250ms, PRIORITY := 2);
                    PROGRAM main WITH Cyclic : Main;
                END_RESOURCE
            END_CONFIGURATION";
    let text = r#"
            [[devices]]
            name = "plc"
            programs = ["tasks.st"]
            scan = "50ms"
        "#;
    let mut runtime =
        Runtime::simulated(&site("resources", &[("tasks.st", program)], text)).unwrap();
    runtime.advance(1000.0);
    let seen = [
        "left.main.own.n",
        "left.main.quick.n",
        "right.main.own.n",
        "right.main.quick.n",
    ]
    .map(|name| runtime.watch(Some(0), name));
    assert_eq!(seen, [2, 10, 4, 0].map(|n| Some(Value::Int(n))));
}

#[test]
fn a_device_reaches_the_members_of_the_worlds_structures_and_blocks_by_name() {
    let world = "TYPE
                Log : STRUCT last : ARRAY[1..2] OF INT; END_STRUCT;
                Pair : STRUCT a : INT; b : REAL; log : Log; END_STRUCT;
            END_TYPE
            VAR_GLOBAL shared : Pair := (a := 5, b := 2.5); beat : TON; END_VAR
            PROGRAM World shared.a := shared.a + 1; beat(IN := TRUE, PT := T#300ms); END_PROGRAM";
    // The device knows nothing of Pair: it names the members.
    let main = "PROGRAM Main VAR seen : INT; done : BOOL; END_VAR
            seen := shared.a; shared.b := 7.5; shared.log.last[2] := 3; done := beat.Q;
            END_PROGRAM";
    let text = r#"
            [world]
            programs = ["world.st"]
            scan = "100ms"

            [[devices]]
            name = "plc"
            programs = ["main.st"]
            scan = "100ms"
        "#;
    let files = [("world.st", world), ("main.st", main)];
    let mut runtime = Runtime::simulated(&site("world-members", &files, text)).unwrap();
    runtime.advance(1000.0);
    match runtime.watch(Some(0), "Main.seen") {
        Some(Value::Int(seen)) => assert!(seen > 5, "{seen}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(runtime.watch(None, "shared.b"), Some(Value::Real(7.5)));
    assert_eq!(
        runtime.watch(None, "shared.log.last[2]"),
        Some(Value::Int(3))
    );
    assert_eq!(runtime.watch(Some(0), "Main.done"), Some(Value::Bool(true)));
}

#[test]
fn a_heartbeat_keeps_its_period_whatever_the_scans_do() {
    let program = "PROGRAM Main VAR beat : HeartbeatCounter; END_VAR beat(); END_PROGRAM";
    let text = r#"
            [[devices]]
            name = "plc"
            programs = ["lib:control", "main.st"]
            scan = "100ms"
            overrides = { timing = { scan_jitter = "7ms" } }
        "#;
    let site = site("heartbeat", &[("main.st", program)], text);
    let mut runtime = Runtime::simulated(&site).unwrap();
    runtime.advance(500_500.0);
    // One a second from the first scan on. A timer restarted at each count is up to a scan
    // late every time: 17 counts short by now.
    assert_eq!(
        runtime.watch(Some(0), "Main.beat.COUNT"),
        Some(Value::Int(500))
    );
}

const LIBRARY: &str = r#"
        [[devices]]
        name = "plc"
        programs = ["lib:control", "main.st"]
        scan = "100ms"
    "#;

fn real(runtime: &Runtime, path: &str) -> f64 {
    match runtime.watch(Some(0), path) {
        Some(Value::Real(value)) => value,
        other => panic!("{path}: {other:?}"),
    }
}

fn flag(runtime: &Runtime, path: &str) -> bool {
    match runtime.watch(Some(0), path) {
        Some(Value::Bool(value)) => value,
        other => panic!("{path}: {other:?}"),
    }
}

#[test]
fn a_controller_brings_its_value_to_the_setpoint() {
    // A process that gives 2 units for a unit of the output, 5 s behind.
    let program = "
            PROGRAM Main
            VAR
                sp : LREAL := 50.0;
                manual : BOOL;
                pid : Pid;
                process : FirstOrderLag;
            END_VAR
            pid(SP := sp, PV := process.OUT, KP := 0.4, TI := 5.0, TD := 0.5, MANUAL := manual,
                MANUAL_OUT := 10.0);
            process(IN := pid.OUT * 2.0, TAU := 5.0);
            END_PROGRAM";
    let mut runtime = Runtime::simulated(&site("pid", &[("main.st", program)], LIBRARY)).unwrap();
    let close = |runtime: &Runtime, path: &str, wanted: f64| {
        let value = real(runtime, path);
        assert!(
            (value - wanted).abs() < 0.5,
            "{path} is {value}, not {wanted}"
        );
    };
    runtime.advance(60_000.0);
    close(&runtime, "Main.process.OUT", 50.0);
    close(&runtime, "Main.pid.OUT", 25.0);
    assert!(!flag(&runtime, "Main.pid.AT_LIMIT"));

    // A setpoint the process cannot reach: the output stays at its limit, and leaves it as
    // soon as the setpoint is back. An integral that wound up for these two minutes would
    // hold it there for four more.
    runtime
        .poke(Some(0), "Main.sp", Value::Real(500.0))
        .unwrap();
    runtime.advance(120_000.0);
    close(&runtime, "Main.pid.OUT", 100.0);
    close(&runtime, "Main.process.OUT", 200.0);
    assert!(flag(&runtime, "Main.pid.AT_LIMIT"));
    runtime.poke(Some(0), "Main.sp", Value::Real(50.0)).unwrap();
    runtime.advance(60_000.0);
    close(&runtime, "Main.process.OUT", 50.0);

    // By hand, and back: the output goes on from where the hand left it.
    runtime
        .poke(Some(0), "Main.manual", Value::Bool(true))
        .unwrap();
    runtime.advance(60_000.0);
    close(&runtime, "Main.pid.OUT", 10.0);
    close(&runtime, "Main.process.OUT", 20.0);
    runtime
        .poke(Some(0), "Main.manual", Value::Bool(false))
        .unwrap();
    runtime.advance(100.0);
    close(&runtime, "Main.pid.OUT", 10.0);
    runtime.advance(60_000.0);
    close(&runtime, "Main.process.OUT", 50.0);
}

#[test]
fn a_tank_fills_and_drains_between_two_levels() {
    // 6 units a second flow in; the drain takes 16 while it is on.
    let program = "
            PROGRAM Main
            VAR
                inflow : LREAL := 360.0;
                temperature : LREAL := 20.0;
                empty : BOOL;
                tank : Integrator;
                drain : Hysteresis;
                heater : Hysteresis;
            END_VAR
            tank(IN := inflow - SEL(drain.OUT, 0.0, 960.0), GAIN := 1.0 / 60.0, LOW := 0.0,
                 HIGH := 100.0, RESET := empty, INITIAL := 50.0);
            drain(IN := tank.OUT, ON_AT := 80.0, OFF_AT := 20.0);
            heater(IN := temperature, ON_AT := 18.0, OFF_AT := 22.0);
            END_PROGRAM";
    let mut runtime = Runtime::simulated(&site("tank", &[("main.st", program)], LIBRARY)).unwrap();
    runtime.advance(100.0);
    assert!((real(&runtime, "Main.tank.OUT") - 50.0).abs() < 1.0);
    let (mut low, mut high, mut turns) = (f64::MAX, f64::MIN, 0);
    let mut draining = false;
    for _ in 0..500 {
        runtime.advance(100.0);
        let level = real(&runtime, "Main.tank.OUT");
        low = low.min(level);
        high = high.max(level);
        if flag(&runtime, "Main.drain.OUT") != draining {
            draining = !draining;
            turns += 1;
        }
    }
    // A scan past each level at the most: 1 unit down, 0.6 up.
    assert!((18.9..=20.0).contains(&low), "{low}");
    assert!((80.0..=80.7).contains(&high), "{high}");
    // 5 s up to 80 at first, then 6 s down and 10 s up, time after time: in 50 s the drain
    // goes on three times and off three times.
    assert_eq!(turns, 6);

    // The limits hold, and a reset takes the value back.
    runtime
        .poke(Some(0), "Main.inflow", Value::Real(-60_000.0))
        .unwrap();
    runtime.advance(1_000.0);
    assert_eq!(real(&runtime, "Main.tank.OUT"), 0.0);
    runtime
        .poke(Some(0), "Main.empty", Value::Bool(true))
        .unwrap();
    runtime.advance(100.0);
    assert_eq!(real(&runtime, "Main.tank.OUT"), 50.0);

    // On while it is cold: between the two values the heater stays as it was.
    let mut heater = |temperature: f64| {
        runtime
            .poke(Some(0), "Main.temperature", Value::Real(temperature))
            .unwrap();
        runtime.advance(100.0);
        flag(&runtime, "Main.heater.OUT")
    };
    assert!(!heater(20.0));
    assert!(heater(17.5));
    assert!(heater(20.0));
    assert!(!heater(22.0));
    assert!(!heater(20.0));
}
