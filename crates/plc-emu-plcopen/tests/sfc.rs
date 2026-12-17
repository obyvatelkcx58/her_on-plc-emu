//! Sequential function charts, converted and run.

use plc_emu_plcopen::Conversion;
use plc_emu_st::{Machine, NoHost, Value, parse, to_il};

const BATCH: &str = include_str!("fixtures/batch.xml");

/// A chart that runs, a scan a second, and beside it the same one in Instruction List.
struct Chart {
    machine: Machine,
    listed: Machine,
    now_ms: i64,
}

fn build(source: &str) -> Machine {
    let unit = parse(source, "chart.st").unwrap_or_else(|e| panic!("{e}\n{source}"));
    let machine = Machine::build(&[&unit], &[], &mut NoHost::default());
    machine.unwrap_or_else(|e| panic!("{e}\n{source}"))
}

impl Chart {
    fn of(xml: &str) -> (Chart, Conversion) {
        let converted = plc_emu_plcopen::to_st(xml, "chart.xml").unwrap();
        let list = to_il::convert(&converted.st, "chart.st").unwrap();
        assert_eq!(list.warnings, Vec::<String>::new(), "{}", converted.st);
        let chart = Chart {
            machine: build(&converted.st),
            listed: build(&list.il),
            now_ms: 0,
        };
        (chart, converted)
    }

    fn scan(&mut self) {
        let mut host = NoHost {
            now_ms: self.now_ms,
            ..NoHost::default()
        };
        self.machine.run(0, &mut host).unwrap();
        self.listed.run(0, &mut host).unwrap();
        for (name, value) in self.machine.variables() {
            assert_eq!(self.listed.watch(&name), Some(value), "{name} in IL");
        }
        self.now_ms += 1000;
    }

    fn set(&mut self, path: &str, value: Value) {
        self.machine.poke(path, value.clone()).unwrap();
        self.listed.poke(path, value).unwrap();
    }

    fn on(&self, path: &str) -> bool {
        self.machine.watch(path) == Some(Value::Bool(true))
    }

    /// The steps that are active, of those named.
    fn active<'a>(&self, program: &str, steps: &[&'a str]) -> Vec<&'a str> {
        steps
            .iter()
            .copied()
            .filter(|step| self.on(&format!("{program}.{step}.X")))
            .collect()
    }
}

const STEPS: [&str; 5] = ["Idle", "Fill", "Heat", "Stir", "Drain"];

#[test]
fn a_batch_goes_through_its_steps() {
    let (mut chart, converted) = Chart::of(BATCH);
    assert_eq!(converted.warnings, Vec::<String>::new(), "{}", converted.st);

    chart.scan();
    assert_eq!(chart.active("Batch1", &STEPS), ["Idle"]);
    assert!(!chart.on("Batch1.Inlet"));

    // The edge of Start, read by a contact on the chart, begins the batch.
    chart.set("Batch1.Start", Value::Bool(true));
    chart.scan();
    assert_eq!(chart.active("Batch1", &STEPS), ["Fill"]);
    assert!(chart.on("Batch1.Inlet"));
    chart.scan();
    assert_eq!(
        chart.machine.watch("Batch1.Fill.T"),
        Some(Value::Time(1000))
    );

    // Full: the inlet closes, and two branches run at once.
    chart.set("Batch1.Level", Value::Real(85.0));
    chart.scan();
    assert_eq!(chart.active("Batch1", &STEPS), ["Heat", "Stir"]);
    assert!(!chart.on("Batch1.Inlet") && chart.on("Batch1.Heater") && chart.on("Batch1.Stirrer"));

    // The stirrer is limited to three seconds; warm or not, the branches wait for five.
    chart.set("Batch1.Temperature", Value::Real(65.0));
    let mut stirring = Vec::new();
    for _ in 0..4 {
        chart.scan();
        stirring.push(chart.on("Batch1.Stirrer"));
    }
    assert_eq!(stirring, [true, true, false, false]);
    assert_eq!(chart.active("Batch1", &STEPS), ["Heat", "Stir"]);
    chart.scan();
    assert_eq!(chart.active("Batch1", &STEPS), ["Drain"]);
    assert!(chart.on("Batch1.Outlet") && !chart.on("Batch1.Heater"));
    assert_eq!(chart.machine.watch("Batch1.Batches"), Some(Value::Int(0)));

    // Empty: the batch is counted as the last step is left. Start, still pressed, has no edge.
    chart.set("Batch1.Level", Value::Real(0.5));
    chart.scan();
    assert_eq!(chart.active("Batch1", &STEPS), ["Idle"]);
    assert_eq!(chart.machine.watch("Batch1.Batches"), Some(Value::Int(1)));
    chart.scan();
    assert_eq!(chart.active("Batch1", &STEPS), ["Idle"]);
    assert_eq!(chart.machine.watch("Batch1.Batches"), Some(Value::Int(1)));
    assert_eq!(
        chart.machine.watch("Batch1.Opened"),
        Some(Value::Int(1)),
        "an action in ladder, with an edge of its own"
    );
}

#[test]
fn the_alternative_of_the_higher_priority_wins() {
    let (mut chart, _) = Chart::of(BATCH);
    chart.scan();
    chart.set("Batch1.Start", Value::Bool(true));
    chart.scan();
    // Full and stopped in the same scan: to stop has the priority 1, although it is drawn to the
    // right of the other.
    chart.set("Batch1.Level", Value::Real(85.0));
    chart.set("Batch1.Stop", Value::Bool(true));
    chart.scan();
    assert_eq!(chart.active("Batch1", &STEPS), ["Drain"]);
}

// ------------------------------------------------------------------------ charts made in a test

fn inputs(from: &[u32]) -> String {
    let connections: String = from
        .iter()
        .map(|id| format!(r#"<connection refLocalId="{id}"/>"#))
        .collect();
    format!("<connectionPointIn>{connections}</connectionPointIn>")
}

fn step(id: u32, name: &str, from: &[u32]) -> String {
    let initial = id == 1;
    format!(
        r#"<step localId="{id}" name="{name}" initialStep="{initial}">{}</step>"#,
        inputs(from)
    )
}

fn transition(id: u32, from: &[u32], condition: &str) -> String {
    format!(
        r#"<transition localId="{id}">{}<condition><inline name=""><ST>
           <p>{condition}</p></ST></inline></condition></transition>"#,
        inputs(from)
    )
}

fn action(id: u32, step: u32, qualifier: &str, name: &str) -> String {
    let (qualifier, duration) = match qualifier.split_once(' ') {
        Some((qualifier, duration)) => (qualifier, format!(r#"duration="{duration}""#)),
        None => (qualifier, String::new()),
    };
    format!(
        r#"<actionBlock localId="{id}">{}<action localId="1" qualifier="{qualifier}" {duration}>
           <reference name="{name}"/></action></actionBlock>"#,
        inputs(&[step])
    )
}

/// A POU `Main` with the BOOL `Out` and the INTs `Go` and `Count`.
fn pou(kind: &str, extra: &str, chart: &[String]) -> String {
    format!(
        r#"<project><types><dataTypes/><pous><pou name="Main" pouType="{kind}">
           <interface><localVars>
             <variable name="Out"><type><BOOL/></type></variable>
             <variable name="Go"><type><INT/></type></variable>
             <variable name="Count"><type><INT/></type></variable>
           </localVars></interface>{extra}
           <body><SFC>{}</SFC></body></pou></pous></types></project>"#,
        chart.concat()
    )
}

/// `A`, `B` and `C` in a ring: `Go` is 1 to go to `B`, 2 to `C` and 3 to `A`.
fn ring() -> Vec<String> {
    vec![
        step(1, "A", &[6]),
        transition(2, &[1], "Go = 1"),
        step(3, "B", &[2]),
        transition(4, &[3], "Go = 2"),
        step(5, "C", &[4]),
        transition(6, &[5], "Go = 3"),
    ]
}

/// The seconds in which `Out` is on: `A` is active at 0, `B` from 1 to 4, `C` at 5 and 6, and
/// `A` again from 7 to 9.
fn on_at(of_b: &str, of_c: Option<&str>) -> Vec<i64> {
    let mut chart = ring();
    chart.push(action(10, 3, of_b, "Out"));
    if let Some(of_c) = of_c {
        chart.push(action(11, 5, of_c, "Out"));
    }
    let (mut chart, converted) = Chart::of(&pou("program", "", &chart));
    assert_eq!(converted.warnings, Vec::<String>::new());
    let mut on = Vec::new();
    for second in 0..10 {
        match second {
            1 => chart.set("Main.Go", Value::Int(1)),
            5 => chart.set("Main.Go", Value::Int(2)),
            7 => chart.set("Main.Go", Value::Int(3)),
            _ => {}
        }
        chart.scan();
        let expected = match second {
            1..=4 => "B",
            5 | 6 => "C",
            _ => "A",
        };
        assert_eq!(chart.active("Main", &["A", "B", "C"]), [expected]);
        if chart.on("Main.Out") {
            on.push(second);
        }
    }
    on
}

#[test]
fn the_qualifiers_of_an_action() {
    assert_eq!(on_at("N", None), [1, 2, 3, 4]);
    assert_eq!(on_at("L T#2s", None), [1, 2], "limited");
    assert_eq!(on_at("D T#2s", None), [3, 4], "delayed");
    assert_eq!(on_at("P", None), [1], "pulse");
    assert_eq!(on_at("P1", None), [1], "pulse on the way in");
    assert_eq!(on_at("P0", None), [5], "pulse on the way out");
    assert_eq!(on_at("S", None), [1, 2, 3, 4, 5, 6, 7, 8, 9], "stored");
    assert_eq!(on_at("S", Some("R")), [1, 2, 3, 4], "stored and reset");
    assert_eq!(
        on_at("SD T#5s", None),
        [6, 7, 8, 9],
        "stored, then delayed: the step may be over by then"
    );
    assert_eq!(on_at("SD T#5s", Some("R")), [0; 0]);
    assert_eq!(
        on_at("DS T#2s", None),
        [3, 4, 5, 6, 7, 8, 9],
        "delayed, then stored"
    );
    assert_eq!(
        on_at("DS T#5s", None),
        [0; 0],
        "the step was over before the delay"
    );
    assert_eq!(on_at("DS T#2s", Some("R")), [3, 4]);
    assert_eq!(
        on_at("SL T#5s", None),
        [1, 2, 3, 4, 5],
        "stored and limited"
    );
    assert_eq!(on_at("SL T#5s", Some("R")), [1, 2, 3, 4]);
    assert_eq!(
        on_at("N", Some("N")),
        [1, 2, 3, 4, 5, 6],
        "two steps share an action"
    );
}

#[test]
fn a_step_that_follows_itself_is_entered_again() {
    let chart = [
        step(1, "A", &[2]),
        transition(2, &[1], "A.T &gt;= T#2s"),
        action(3, 1, "P", "Tick"),
    ];
    let actions = r#"<actions><action name="Tick"><body><ST>
        <p>Count := Count + 1;</p></ST></body></action></actions>"#;
    let (mut chart, converted) = Chart::of(&pou("program", actions, &chart));
    assert_eq!(converted.warnings, Vec::<String>::new());
    let mut counts = Vec::new();
    for _ in 0..6 {
        chart.scan();
        counts.push(chart.machine.watch("Main.Count").unwrap());
    }
    assert_eq!(counts, [1, 1, 2, 2, 3, 3].map(Value::Int));
}

#[test]
fn alternatives_meet_again() {
    // 1 -> (2 | 3) -> a convergence -> 5, the left one first when both hold.
    let chart = [
        step(1, "A", &[]),
        r#"<selectionDivergence localId="10"><connectionPointIn><connection refLocalId="1"/>
           </connectionPointIn></selectionDivergence>"#
            .to_owned(),
        transition(2, &[10], "Go &gt; 0"),
        transition(3, &[10], "Go &gt; 1"),
        r#"<selectionConvergence localId="11">
           <connectionPointIn><connection refLocalId="2"/></connectionPointIn>
           <connectionPointIn><connection refLocalId="3"/></connectionPointIn>
           </selectionConvergence>"#
            .to_owned(),
        step(5, "B", &[11]),
    ];
    let (mut chart, _) = Chart::of(&pou("program", "", &chart));
    chart.scan();
    chart.set("Main.Go", Value::Int(2));
    chart.scan();
    assert_eq!(chart.active("Main", &["A", "B"]), ["B"]);
    assert!(chart.on("Main._sfc_t2") && !chart.on("Main._sfc_t3"));
}

#[test]
fn every_instance_of_a_block_has_steps_of_its_own() {
    let block = pou("functionBlock", "", &ring())
        .replace(r#"name="Main""#, r#"name="Ring""#)
        .replace("<localVars>", "<inputVars>")
        .replace("</localVars>", "</inputVars>")
        .replace(
            "</pous>",
            r#"<pou name="Main" pouType="program"><interface><localVars>
               <variable name="one"><type><derived name="Ring"/></type></variable>
               <variable name="two"><type><derived name="Ring"/></type></variable>
               </localVars></interface>
               <body><ST><p>one(Go := 1); two(Go := 0);</p></ST></body></pou></pous>"#,
        );
    let (mut chart, _) = Chart::of(&block);
    chart.scan();
    chart.scan();
    assert_eq!(chart.active("Main.one", &["A", "B", "C"]), ["B"]);
    assert_eq!(chart.active("Main.two", &["A", "B", "C"]), ["A"]);
}

/// Whether the step after a transition with this `<condition>` is reached, with `Go` at 1 and
/// then at 2.
fn fires(condition: &str, transitions: &str) -> [bool; 2] {
    [1, 2].map(|go| {
        let chart = [
            step(1, "A", &[]),
            format!(
                r#"<transition localId="2">{}{condition}</transition>"#,
                inputs(&[1])
            ),
            step(3, "B", &[2]),
            r#"<inVariable localId="4"><expression>Go = 1</expression></inVariable>"#.to_owned(),
        ];
        let extra = format!("<transitions>{transitions}</transitions>");
        let (mut chart, converted) = Chart::of(&pou("program", &extra, &chart));
        assert_eq!(converted.warnings, Vec::<String>::new());
        chart.set("Main.Go", Value::Int(go));
        chart.set("Main.Out", Value::Bool(go == 1));
        chart.scan();
        chart.scan();
        chart.on("Main.B.X")
    })
}

#[test]
fn the_ways_to_write_a_condition() {
    let inline =
        |text: &str| format!(r#"<condition><inline name=""><ST>{text}</ST></inline></condition>"#);
    let named = r#"<condition><reference name="Ready"/></condition>"#;
    let body = |text: &str| {
        format!(r#"<transition name="Ready"><body><ST>{text}</ST></body></transition>"#)
    };
    let only_at_1 = [true, false];
    assert_eq!(fires(&inline("Go = 1"), ""), only_at_1);
    assert_eq!(fires(&inline(":= Go = 1; // one"), ""), only_at_1);
    assert_eq!(
        fires(
            &inline("Go = 1").replace("<condition>", r#"<condition negated="true">"#),
            ""
        ),
        [false, true]
    );
    assert_eq!(
        fires(r#"<condition><reference name="Out"/></condition>"#, ""),
        only_at_1,
        "a variable"
    );
    assert_eq!(fires(named, &body(":= Go = 1;")), only_at_1);
    assert_eq!(fires(named, &body("Ready := Go = 1;")), only_at_1);
    assert_eq!(fires(named, &body("Go = 1")), only_at_1);
    assert_eq!(
        fires(named, &body("Count := Go * 2; Ready := Count = 2;")),
        only_at_1
    );
    let list = |text: &str| body(text).replace("ST>", "IL>");
    assert_eq!(fires(named, &list("LD Go\nEQ 1")), only_at_1);
    assert_eq!(
        fires(
            named,
            &list("LD Go\nEQ 1\nJMPC yes\nLD FALSE\nST Ready\nRET\nyes: ST Ready")
        ),
        only_at_1
    );
    assert_eq!(
        fires(&inline("LD Go\nEQ 1").replace("ST>", "IL>"), ""),
        only_at_1
    );
    for point in [
        r#"<connectionPointIn><connection refLocalId="4"/></connectionPointIn>"#,
        r#"<connection refLocalId="4"/>"#,
    ] {
        assert_eq!(
            fires(&format!("<condition>{point}</condition>"), ""),
            only_at_1,
            "an element on the chart"
        );
    }
}

/// The warnings of a chart that cannot be converted, whose POU is left empty.
fn refused(xml: &str) -> String {
    let converted = plc_emu_plcopen::to_st(xml, "chart.xml").unwrap();
    assert!(!converted.st.contains("_sfc_"), "{}", converted.st);
    parse(&converted.st, "chart.st").unwrap_or_else(|e| panic!("{e}\n{}", converted.st));
    converted.warnings.join("\n")
}

#[test]
fn an_action_in_instruction_list_returns_to_the_chart() {
    let chart = [
        step(1, "A", &[]),
        transition(2, &[1], "Go = 5"),
        step(3, "B", &[2]),
        action(4, 1, "N", "Counting"),
        action(5, 1, "N", "Out"),
    ];
    let actions = r#"<actions><action name="Counting"><body><IL><p><![CDATA[LD Count
        GE 2
        RETC
        LD Count
        ADD 1
        ST Count]]></p></IL></body></action></actions>"#;
    let (mut chart, converted) = Chart::of(&pou("program", actions, &chart));
    assert_eq!(converted.warnings, Vec::<String>::new());
    for _ in 0..4 {
        chart.set("Main.Out", Value::Bool(false));
        chart.scan();
    }
    assert_eq!(chart.machine.watch("Main.Count"), Some(Value::Int(2)));
    assert!(chart.on("Main.Out"), "the action after it still runs");
}

/// A macro step after `from`, with the chart `inside`.
fn macro_step(id: u32, name: &str, from: &[u32], inside: &[String]) -> String {
    format!(
        r#"<macroStep localId="{id}" name="{name}">{}<body><SFC>{}</SFC></body></macroStep>"#,
        inputs(from),
        inside.concat()
    )
}

#[test]
fn a_macro_step_runs_the_chart_inside_it() {
    // The ids inside are those of the chart outside, the first step of each chart says it is
    // the initial one, and one macro step is inside the other.
    let innermost = [
        step(1, "C", &[]),
        transition(2, &[1], "Go = 3"),
        step(3, "D", &[2]),
    ];
    let inside = [
        step(1, "B", &[]),
        format!(
            r#"<transition localId="2">{}<condition><connectionPointIn>
            <connection refLocalId="9"/></connectionPointIn></condition></transition>"#,
            inputs(&[1])
        ),
        r#"<inVariable localId="9"><expression>Go = 2</expression></inVariable>"#.to_owned(),
        macro_step(3, "Inner", &[2], &innermost),
        action(4, 1, "N", "Out"),
    ];
    let chart = [
        step(1, "A", &[]),
        transition(2, &[1], "Go = 1"),
        macro_step(3, "Outer", &[2], &inside),
        transition(4, &[3], "Go = 4"),
        r#"<jumpStep localId="5" targetName="A"><connectionPointIn>
            <connection refLocalId="4"/></connectionPointIn></jumpStep>"#
            .to_owned(),
    ];
    let (mut chart, converted) = Chart::of(&pou("program", "", &chart));
    assert_eq!(converted.warnings, Vec::<String>::new(), "{}", converted.st);
    let steps = ["A", "B", "C", "D"];
    // Out of turn, 4 leaves the macro step only from its last step.
    for (go, active) in [
        (0, "A"),
        (1, "B"),
        (4, "B"),
        (2, "C"),
        (4, "C"),
        (3, "D"),
        (4, "A"),
        (1, "B"),
    ] {
        chart.set("Main.Go", Value::Int(go));
        chart.scan();
        assert_eq!(chart.active("Main", &steps), [active], "Go = {go}");
        assert_eq!(chart.on("Main.Out"), active == "B");
    }
}

#[test]
fn what_cannot_be_converted_is_said() {
    for (chart, why) in [
        (
            vec![r#"<macroStep localId="1" name="M"/>"#.to_owned()],
            "a macro step has no chart inside; the chart of Main was left empty",
        ),
        (
            vec![step(2, "A", &[]), transition(3, &[2], "TRUE")],
            "no step is the initial one",
        ),
        (
            vec![step(1, "A", &[]), step(2, "B", &[1])],
            "a <step> cannot follow a <step> here",
        ),
        (
            vec![
                step(1, "A", &[]),
                transition(2, &[1], "TRUE"),
                macro_step(3, "M", &[2], &[step(1, "B", &[]), step(2, "C", &[])]),
            ],
            "a macro step needs one step that follows nothing, and has 2",
        ),
        (
            vec![step(1, "A", &[]), transition(2, &[], "TRUE")],
            "a transition follows no step",
        ),
        (
            vec![step(1, "A", &[]), transition(2, &[7], "TRUE")],
            "no step or transition has the local id 7",
        ),
        (
            vec![step(1, "A", &[]), step(2, "a", &[])],
            "two steps are named a",
        ),
        (
            vec![step(1, "not a name", &[])],
            "cannot be the name of a step",
        ),
        (
            vec![step(1, "Exit", &[])],
            "\"Exit\" cannot be the name of a step",
        ),
        (
            vec![step(1, "A", &[]), action(2, 1, "L", "Out")],
            "an action with the qualifier L needs a duration",
        ),
        (
            vec![step(1, "A", &[]), action(2, 1, "Q", "Out")],
            "\"Q\" is not a qualifier of an action",
        ),
        (
            vec![
                step(1, "A", &[]),
                transition(2, &[1], "TRUE"),
                format!(
                    r#"<jumpStep localId="3" targetName="Z">{}</jumpStep>"#,
                    inputs(&[2])
                ),
            ],
            "a jump to \"Z\", which is no step",
        ),
    ] {
        let warnings = refused(&pou("program", "", &chart));
        assert!(warnings.contains(why), "{why}: {warnings}");
    }
    let function = pou("function", "", &[step(1, "A", &[])])
        .replace("<interface>", "<interface><returnType><BOOL/></returnType>");
    assert!(refused(&function).contains("so it cannot be a chart"));
}

#[test]
fn a_step_has_any_name_that_a_variable_may_have() {
    for name in ["Final", "Step", "Füllen"] {
        let chart = [step(1, name, &[]), action(2, 1, "N", "Out")];
        let (mut chart, _) = Chart::of(&pou("program", "", &chart));
        chart.scan();
        assert!(chart.on(&format!("Main.{name}.X")) && chart.on("Main.Out"));
    }
}

#[test]
fn a_transition_without_a_condition_never_fires() {
    let inline = |text: &str| format!(r#"<condition><inline name="">{text}</inline></condition>"#);
    for condition in [
        String::new(),
        r#"<condition negated="true"/>"#.to_owned(),
        r#"<condition><reference name=""/></condition>"#.to_owned(),
        inline("<ST><p> </p></ST>"),
        inline("<ST><p>(* later *)</p></ST>"),
        inline("<IL><p></p></IL>"),
    ] {
        let chart = [
            step(1, "A", &[]),
            format!(
                r#"<transition localId="2">{}{condition}</transition>"#,
                inputs(&[1])
            ),
            step(3, "B", &[2]),
        ];
        let (mut chart, converted) = Chart::of(&pou("program", "", &chart));
        let warnings = converted.warnings.join("\n");
        let said = "a transition has no condition, so it never fires";
        assert!(warnings.contains(said), "{condition}: {warnings}");
        chart.scan();
        chart.scan();
        assert_eq!(chart.active("Main", &["A", "B"]), ["A"]);
    }
}

#[test]
fn what_a_chart_leaves_out_is_said() {
    let chart = [step(1, "A", &[]), action(4, 1, "N", "Out")];
    let actions = r#"<actions><action name="Spare"><body><ST><p>Count := 1;</p></ST></body>
        </action></actions>"#;
    let (_, converted) = Chart::of(&pou("program", actions, &chart));
    let warnings = converted.warnings.join("\n");
    assert!(
        warnings.contains("action Spare is in no action block"),
        "{warnings}"
    );
}
