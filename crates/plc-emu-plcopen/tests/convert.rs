//! A project drawn in ladder and function block diagram, converted and run.

use plc_emu_st::{Machine, NoHost, Value, parse};

const PUMP: &str = include_str!("fixtures/pump.xml");

fn machine() -> (Machine, plc_emu_plcopen::Conversion) {
    let converted = plc_emu_plcopen::to_st(PUMP, "pump.xml").unwrap();
    let unit = parse(&converted.st, "pump.st").unwrap_or_else(|e| panic!("{e}\n{}", converted.st));
    let machine = Machine::build(&[&unit], &[], &mut NoHost::default())
        .unwrap_or_else(|e| panic!("{e}\n{}", converted.st));
    (machine, converted)
}

/// Runs program `index` once at `ms`.
fn run(machine: &mut Machine, index: usize, ms: i64) {
    let mut host = NoHost {
        now_ms: ms,
        ..NoHost::default()
    };
    machine.run(index, &mut host).unwrap();
}

fn set(machine: &mut Machine, path: &str, value: bool) {
    machine.poke(path, Value::Bool(value)).unwrap();
}

#[test]
fn the_configuration_and_the_warnings() {
    let (machine, converted) = machine();
    let programs = machine.programs();
    assert_eq!(programs.len(), 2);
    assert_eq!(
        (programs[0].name.as_str(), programs[0].interval_ms),
        ("Motor1", Some(50))
    );
    assert_eq!(
        (programs[1].name.as_str(), programs[1].interval_ms),
        ("Tank1", Some(200))
    );
    assert_eq!(machine.watch("Pumps"), Some(Value::Int(2)));
    assert_eq!(
        machine.watch("Motor1.Selected"),
        Some(Value::Int(2)),
        "Auto is the third value"
    );
    let warnings = converted.warnings.join("\n");
    assert!(
        warnings.contains("Unused: instruction list (IL) is not supported"),
        "{warnings}"
    );
    assert!(
        warnings.contains("the result of ABS is not used"),
        "{warnings}"
    );
}

#[test]
fn a_ladder_seals_in_counts_edges_and_latches() {
    let (mut machine, _) = machine();
    // Start seals the motor in; Stop drops it.
    set(&mut machine, "Motor1.Start", true);
    run(&mut machine, 0, 0);
    set(&mut machine, "Motor1.Start", false);
    run(&mut machine, 0, 50);
    assert_eq!(machine.watch("Motor1.Running"), Some(Value::Bool(true)));
    // Two seconds after it runs, it is ready.
    run(&mut machine, 0, 1000);
    assert_eq!(machine.watch("Motor1.Ready"), Some(Value::Bool(false)));
    run(&mut machine, 0, 2100);
    assert_eq!(machine.watch("Motor1.Ready"), Some(Value::Bool(true)));
    set(&mut machine, "Motor1.Stop", true);
    run(&mut machine, 0, 2150);
    assert_eq!(machine.watch("Motor1.Running"), Some(Value::Bool(false)));
    run(&mut machine, 0, 2200);
    assert_eq!(machine.watch("Motor1.Ready"), Some(Value::Bool(false)));

    // A button held for three scans counts once; pressed again, twice.
    for (at, pressed) in [
        (0, true),
        (1, true),
        (2, true),
        (3, false),
        (4, true),
        (5, false),
    ] {
        set(&mut machine, "Motor1.Button", pressed);
        run(&mut machine, 0, 3000 + at * 50);
    }
    assert_eq!(machine.watch("Motor1.Presses"), Some(Value::Int(2)));

    // A fault latches the alarm until it is acknowledged.
    set(&mut machine, "Motor1.Fault", true);
    run(&mut machine, 0, 4000);
    set(&mut machine, "Motor1.Fault", false);
    run(&mut machine, 0, 4050);
    assert_eq!(machine.watch("Motor1.Alarm"), Some(Value::Bool(true)));
    set(&mut machine, "Motor1.Ack", true);
    run(&mut machine, 0, 4100);
    assert_eq!(machine.watch("Motor1.Alarm"), Some(Value::Bool(false)));
}

#[test]
fn a_diagram_with_loops_connectors_and_functions() {
    let (mut machine, _) = machine();
    for scan in 0..4 {
        set(&mut machine, "Tank1.Fill", scan % 2 == 0);
        run(&mut machine, 1, scan * 200);
    }
    // Two rising edges of Fill counted; the counter resets itself the scan after it reaches 3.
    assert_eq!(machine.watch("Tank1.Batches"), Some(Value::Int(2)));
    // The third edge reaches 3; the scan after, Q of the scan before resets it; then it counts.
    let mut seen = Vec::new();
    for scan in 4..8 {
        set(&mut machine, "Tank1.Fill", scan % 2 == 0);
        run(&mut machine, 1, scan * 200);
        seen.push(machine.watch("Tank1.Batches").unwrap());
    }
    assert_eq!(seen, [3, 0, 1, 1].map(Value::Int));
    assert_eq!(
        machine.watch("Tank1.Level[2]"),
        Some(Value::Real(12.300000190734863))
    );
    assert_eq!(machine.watch("Tank1.Total"), Some(Value::Int(8)));
}
