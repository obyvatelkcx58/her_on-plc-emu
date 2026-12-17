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
        warnings.contains("the result of ABS is not used"),
        "{warnings}"
    );
}

#[test]
fn pointers_access_paths_and_the_settings_of_a_configuration() {
    let xml = r#"<project><types><pous>
      <pou name="Main" pouType="program"><interface><localVars>
        <variable name="n"><type><INT/></type></variable>
        <variable name="limit"><type><INT/></type></variable>
        <variable name="p"><type><pointer><baseType><INT/></baseType></pointer></type></variable>
      </localVars></interface>
      <body><ST><p>p := ADR(n); p^ := p^ + 1;</p></ST></body></pou></pous></types>
      <instances><configurations><configuration name="Plant">
        <resource name="Cpu"><task name="Cyclic" interval="T#100ms" priority="1">
          <pouInstance name="main" typeName="Main"/></task></resource>
        <accessVars><accessVariable alias="Count" instancePathAndName="Cpu.main.n"
          direction="readOnly"><type><INT/></type></accessVariable></accessVars>
        <configVars><configVariable instancePathAndName="Cpu.main.limit"><type><INT/></type>
          <initialValue><simpleValue value="7"/></initialValue></configVariable></configVars>
      </configuration></configurations></instances></project>"#;
    let converted = plc_emu_plcopen::to_st(xml, "plant.xml").unwrap();
    assert_eq!(converted.warnings, Vec::<String>::new(), "{}", converted.st);
    let unit = parse(&converted.st, "plant.st").unwrap_or_else(|e| panic!("{e}\n{}", converted.st));
    let mut machine = Machine::build(&[&unit], &[], &mut NoHost::default())
        .unwrap_or_else(|e| panic!("{e}\n{}", converted.st));
    run(&mut machine, 0, 0);
    run(&mut machine, 0, 100);
    assert_eq!(machine.watch("Count"), Some(Value::Int(2)));
    assert_eq!(machine.watch("main.limit"), Some(Value::Int(7)));
    assert!(
        machine.poke("Count", Value::Int(5)).is_err(),
        "Count is READ_ONLY"
    );
}

#[test]
fn each_resource_has_its_own_variables_tasks_and_programs() {
    let resource = |name: &str, step: u32, interval: &str| {
        format!(
            r#"<resource name="{name}"><task name="Cyclic" interval="{interval}" priority="1">
              <pouInstance name="main" typeName="Main"/></task>
              <globalVars persistent="true"><variable name="step"><type><INT/></type>
                <initialValue><simpleValue value="{step}"/></initialValue></variable></globalVars>
              </resource>"#
        )
    };
    let xml = format!(
        r#"<project><types><pous>
          <pou name="Main" pouType="program"><interface>
            <localVars><variable name="n"><type><INT/></type></variable></localVars>
            <externalVars><variable name="step"><type><INT/></type></variable></externalVars>
            </interface><body><ST><p>n := n + step;</p></ST></body></pou></pous></types>
          <instances><configurations><configuration name="Plant">{}{}
          </configuration></configurations></instances></project>"#,
        resource("Left", 1, "T#100ms"),
        resource("Right", 10, "T#500ms"),
    );
    let converted = plc_emu_plcopen::to_st(&xml, "plant.xml").unwrap();
    assert_eq!(converted.warnings, Vec::<String>::new(), "{}", converted.st);
    assert!(converted.st.contains("VAR_GLOBAL PERSISTENT"));
    let unit = parse(&converted.st, "plant.st").unwrap_or_else(|e| panic!("{e}\n{}", converted.st));
    let mut machine = Machine::build(&[&unit], &[], &mut NoHost::default())
        .unwrap_or_else(|e| panic!("{e}\n{}", converted.st));
    let programs: Vec<(String, Option<i64>)> = { machine.programs().into_iter() }
        .map(|program| (program.name, program.interval_ms))
        .collect();
    assert_eq!(
        programs,
        [
            ("Left.main".to_owned(), Some(100)),
            ("Right.main".to_owned(), Some(500))
        ]
    );
    for index in [0, 0, 1] {
        run(&mut machine, index, 0);
    }
    assert_eq!(machine.watch("Left.main.n"), Some(Value::Int(2)));
    assert_eq!(machine.watch("Right.main.n"), Some(Value::Int(10)));
    assert_eq!(machine.watch("Right.step"), Some(Value::Int(10)));
}

/// A project of one function and one program, whose body is `il`.
fn listed(il: &str) -> plc_emu_plcopen::Conversion {
    let variable =
        |name: &str, ty: &str| format!(r#"<variable name="{name}"><type>{ty}</type></variable>"#);
    let xml = format!(
        r#"<project><types><pous>
        <pou name="Twice" pouType="function"><interface><returnType><INT/></returnType>
          <inputVars>{}</inputVars></interface>
          <body><IL><p>LD x
ADD x
ST Twice</p></IL></body></pou>
        <pou name="Main" pouType="program"><interface><localVars>{}{}{}</localVars></interface>
          <body><IL>
            <p><![CDATA[{il}]]></p></IL></body></pou></pous></types></project>"#,
        variable("x", "<INT/>"),
        variable("n", "<INT/>"),
        variable("twice2", "<INT/>"),
        variable("Timer", r#"<derived name="TON"/>"#),
    );
    plc_emu_plcopen::to_st(&xml, "list.xml").unwrap()
}

#[test]
fn an_instruction_list_runs() {
    let converted = listed(
        "LD n (* counts to 3 *)\nGE 3\nJMPC done\nLD n\nADD 1\nST n\nTwice\nST twice2\n\
         RET\ndone: CAL Timer(IN := TRUE, PT := T#1s)",
    );
    assert_eq!(converted.warnings, Vec::<String>::new(), "{}", converted.st);
    let unit = parse(&converted.st, "list.st").unwrap_or_else(|e| panic!("{e}\n{}", converted.st));
    let mut machine = Machine::build(&[&unit], &[], &mut NoHost::default())
        .unwrap_or_else(|e| panic!("{e}\n{}", converted.st));
    for scan in 0..5 {
        run(&mut machine, 0, scan * 1000);
    }
    assert_eq!(machine.watch("Main.n"), Some(Value::Int(3)));
    assert_eq!(machine.watch("Main.twice2"), Some(Value::Int(6)));
    assert_eq!(machine.watch("Main.Timer.Q"), Some(Value::Bool(true)));
}

#[test]
fn a_ladder_jumps_to_its_labels() {
    let coil = |id: u32, y: u32, from: u32, name: &str| {
        format!(
            r#"<coil localId="{id}"><position x="300" y="{y}"/><connectionPointIn>
            <connection refLocalId="{from}"/></connectionPointIn><variable>{name}</variable></coil>"#
        )
    };
    let contact = |id: u32, y: u32, name: &str| {
        format!(
            r#"<contact localId="{id}"><position x="100" y="{y}"/><connectionPointIn>
            <connection refLocalId="1"/></connectionPointIn><variable>{name}</variable></contact>"#
        )
    };
    let jump = |id: u32, y: u32, from: u32, label: &str| {
        format!(
            r#"<jump localId="{id}" label="{label}"><position x="300" y="{y}"/><connectionPointIn>
            <connection refLocalId="{from}"/></connectionPointIn></jump>"#
        )
    };
    let label = |id: u32, y: u32, name: &str| {
        format!(r#"<label localId="{id}" label="{name}"><position x="10" y="{y}"/></label>"#)
    };
    let names = ["skip", "in", "one", "two", "again", "nowhere"];
    let project = |rungs: &[String]| {
        let variables: String = names
            .iter()
            .map(|n| format!(r#"<variable name="{n}"><type><BOOL/></type></variable>"#))
            .collect();
        format!(
            r#"<project><types><pous><pou name="Main" pouType="program">
            <interface><localVars>{variables}</localVars></interface><body><LD>
            <leftPowerRail localId="1"><position x="0" y="0"/></leftPowerRail>{}
            </LD></body></pou></pous></types></project>"#,
            rungs.concat()
        )
    };
    let build = |xml: &str| {
        let converted = plc_emu_plcopen::to_st(xml, "jump.xml").unwrap();
        let unit =
            parse(&converted.st, "jump.st").unwrap_or_else(|e| panic!("{e}\n{}", converted.st));
        let machine = Machine::build(&[&unit], &[], &mut NoHost::default())
            .unwrap_or_else(|e| panic!("{e}\n{}", converted.st));
        (machine, converted)
    };

    // Forwards: the rung between the jump and the label keeps what it had.
    let (mut machine, converted) = build(&project(&[
        contact(2, 10, "skip"),
        jump(3, 10, 2, "End"),
        contact(4, 20, "in"),
        coil(5, 20, 4, "one"),
        label(6, 30, "end"),
        contact(7, 30, "in"),
        coil(8, 30, 7, "two"),
    ]));
    assert_eq!(converted.warnings, Vec::<String>::new());
    set(&mut machine, "Main.in", true);
    set(&mut machine, "Main.skip", true);
    run(&mut machine, 0, 0);
    let on = |machine: &Machine, path: &str| machine.watch(path) == Some(Value::Bool(true));
    assert!(!on(&machine, "Main.one") && on(&machine, "Main.two"));
    set(&mut machine, "Main.skip", false);
    run(&mut machine, 0, 50);
    assert!(on(&machine, "Main.one"));

    // Backwards: the rungs run twice in the scan, until `again` goes off.
    let (mut machine, _) = build(&project(&[
        label(2, 10, "top"),
        contact(3, 10, "one"),
        coil(4, 10, 3, "two"),
        contact(5, 20, "in"),
        coil(6, 20, 5, "one"),
        contact(7, 30, "again"),
        contact(8, 40, "nowhere"),
        coil(9, 35, 8, "again"),
        jump(10, 30, 7, "top"),
    ]));
    set(&mut machine, "Main.in", true);
    run(&mut machine, 0, 0);
    assert!(!on(&machine, "Main.two"), "one pass sees the old value");
    let mut host = NoHost::default();
    set(&mut machine, "Main.again", true);
    machine.set_budget(1000);
    assert!(
        machine.run(0, &mut host).is_err(),
        "a loop that never stops is stopped"
    );
    assert!(on(&machine, "Main.two"), "the second pass sees the new one");

    let (_, converted) = build(&project(&[contact(2, 10, "in"), jump(3, 10, 2, "Gone")]));
    assert!(
        converted.warnings[0].contains("a jump to \"Gone\", which no label is named"),
        "{:?}",
        converted.warnings
    );
}

#[test]
fn a_mistake_in_an_instruction_list_leaves_the_program_empty() {
    let converted = listed("LD n\nJMP nowhere");
    assert_eq!(
        converted.warnings,
        ["Main, line 10: there is no label nowhere; Main was left empty"]
    );
    parse(&converted.st, "list.st").unwrap_or_else(|e| panic!("{e}\n{}", converted.st));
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
