use super::*;
use crate::{
    Pos,
    ast::{
        Access, At, CaseLabel, Expr, Init, Language, Named, Pou, PouKind, Source, Stmt, Task,
        TypeRef, UnOp, VarClass,
    },
};

fn body(source: &str) -> Vec<Stmt> {
    let unit = parse(&format!("PROGRAM P\n{source}\nEND_PROGRAM"), "t.st").unwrap();
    unit.pous.into_iter().next().unwrap().body
}

fn shape(expr: &Expr) -> String {
    match expr {
        Expr::Lit(value, _) => value.to_string(),
        Expr::Typed(ty, value, _) => format!("{ty}#{value}"),
        Expr::Name(name, _) => name.clone(),
        Expr::Direct(direct, _) => direct.to_string(),
        Expr::Member(base, name, _) => format!("{}.{name}", shape(base)),
        Expr::EnumValue(ty, value, _) => format!("{ty}#{value}"),
        Expr::Part(base, 1, bit, _) => format!("{}.{bit}", shape(base)),
        Expr::Part(base, bits, part, _) => format!("{}.{bits}x{part}", shape(base)),
        Expr::Deref(base, _) => format!("{}^", shape(base)),
        Expr::Index(base, indices, _) => {
            format!(
                "{}[{}]",
                shape(base),
                indices.iter().map(shape).collect::<Vec<_>>().join(",")
            )
        }
        Expr::Unary(UnOp::Neg, operand, _) => format!("(-{})", shape(operand)),
        Expr::Unary(UnOp::Not, operand, _) => format!("(NOT {})", shape(operand)),
        Expr::Binary(op, left, right, _) => {
            format!("({} {} {})", shape(left), op.symbol(), shape(right))
        }
        Expr::Call(callee, args, _) => {
            let args: Vec<String> = args
                .iter()
                .map(|arg| {
                    let value = arg.value.as_ref().map(shape).unwrap_or_default();
                    match (&arg.name, arg.output) {
                        (Some(name), true) => format!("{name}=>{value}"),
                        (Some(name), false) => format!("{name}:={value}"),
                        (None, _) => value,
                    }
                })
                .collect();
            format!("{}({})", shape(callee), args.join(","))
        }
    }
}

fn expr(source: &str) -> String {
    shape(&parse_expr(source, "t.st").unwrap())
}

#[test]
fn operators_bind_as_the_standard_says() {
    assert_eq!(expr("a + b * c"), "(A + (B * C))");
    assert_eq!(expr("a OR b AND c XOR d"), "(A OR ((B AND C) XOR D))");
    assert_eq!(expr("a = b AND c < d"), "((A = B) AND (C < D))");
    assert_eq!(expr("NOT a AND b"), "((NOT A) AND B)");
    assert_eq!(expr("-2 ** 2"), "(-2 ** 2)");
    assert_eq!(expr("-a ** 2 ** b"), "(((-A) ** 2) ** B)");
    assert_eq!(expr("2 ** -1 * a"), "((2 ** -1) * A)");
    assert_eq!(expr("a - -1"), "(A - -1)");
    assert_eq!(expr("a MOD 3 = 0"), "((A MOD 3) = 0)");
    assert_eq!(expr("(a + b) * c"), "((A + B) * C)");
    assert_eq!(expr("x & y"), "(X AND Y)");
}

#[test]
fn places_and_calls() {
    assert_eq!(expr("m.speed[i + 1, 2].3"), "M.SPEED[(I + 1),2].3");
    assert_eq!(expr("%MW100 + %QX0.1"), "(%MW100 + %QX0.1)");
    assert_eq!(
        expr("LIMIT(MN := 0, IN := x, MX := 9)"),
        "LIMIT(MN:=0,IN:=X,MX:=9)"
    );
    assert_eq!(
        expr("INT#-5 + REAL#2 + BOOL#1"),
        "((INT#-5 + REAL#2) + BOOL#TRUE)"
    );
    assert_eq!(expr("T#1s500ms"), "T#1500ms");
    assert!(parse_expr("a +", "t.st").is_err());
    assert!(parse_expr("w.%X64", "t.st").is_err());
    assert!(parse_expr("a b", "t.st").is_err());
    assert!(parse_expr("IF", "t.st").is_err());
}

#[test]
fn statements() {
    let stmts = body(
        "IF a THEN x := 1; ELSIF b THEN x := 2; ELSE x := 3; END_IF;
             FOR i := 1 TO 10 BY 2 DO EXIT; END_FOR
             WHILE x < 5 DO x := x + 1; CONTINUE; END_WHILE;
             REPEAT x := x - 1; UNTIL x = 0 END_REPEAT;
             t(IN := a, PT := T#5s, Q => q, ET => );
             RETURN;",
    );
    assert_eq!(stmts.len(), 6);
    let Stmt::If(arms, otherwise) = &stmts[0] else {
        panic!()
    };
    assert_eq!((arms.len(), otherwise.len()), (2, 1));
    let Stmt::For { by, body, .. } = &stmts[1] else {
        panic!()
    };
    assert!(by.is_some() && matches!(body[0], Stmt::Exit(_)));
    let Stmt::Call(call, _) = &stmts[4] else {
        panic!()
    };
    assert_eq!(shape(call), "T(IN:=A,PT:=T#5000ms,Q=>Q,ET=>)");
}

#[test]
fn case_arms_end_where_the_next_label_starts() {
    let stmts = body(
        "CASE state OF
               0: x := 1; y := 2;
               1, 2: IF a THEN x := 3; END_IF;
               3..5, 9: fb(IN := a);
               IDLE: x := 0;
               -1: CASE inner OF 1: x := 7; END_CASE;
             ELSE x := 9;
             END_CASE;
             z := 1;",
    );
    assert_eq!(stmts.len(), 2);
    let Stmt::Case(_, arms, otherwise, _) = &stmts[0] else {
        panic!()
    };
    let sizes: Vec<(usize, usize)> = arms.iter().map(|(l, b)| (l.len(), b.len())).collect();
    assert_eq!(sizes, [(1, 2), (2, 1), (2, 1), (1, 1), (1, 1)]);
    assert!(matches!(arms[2].0[0], CaseLabel::Range(..)));
    assert_eq!(otherwise.len(), 1);
}

#[test]
fn declarations() {
    let unit = parse(
        "TYPE
               Mode : (IDLE, RUN := 5, TRIP);
               Point : STRUCT x : REAL; y : REAL := 1.0; END_STRUCT;
               Curve : ARRAY[1..4] OF Point;
             END_TYPE
             VAR_GLOBAL CONSTANT
               Rated : REAL := 1000.0;
             END_VAR
             FUNCTION Half : REAL
               VAR_INPUT x : REAL; END_VAR
               Half := x / 2.0;
             END_FUNCTION
             FUNCTION_BLOCK Ramp
               VAR_INPUT target, rate : REAL; END_VAR
               VAR_OUTPUT out : REAL; END_VAR
               VAR RETAIN t : TON; END_VAR
               out := target;
             END_FUNCTION_BLOCK
             PROGRAM Main
               VAR
                 speed AT %MW100 : INT := 5;
                 table : ARRAY[0..3, 1..2] OF INT := [1, 2, 3(7), 2(0, 1)];
                 p : Point := (x := 2.0, y := 3.0);
                 name : STRING[20] := 'pump';
                 level : INT(0..100);
               END_VAR
               VAR_EXTERNAL Rated : REAL; END_VAR
               speed := 1;
             END_PROGRAM
             CONFIGURATION Config0
               RESOURCE Res0 ON PLC
                 TASK fast(INTERVAL := T#20ms, PRIORITY := 2);
                 TASK slow(INTERVAL := T#1s);
                 PROGRAM inst0 WITH fast : Main;
               END_RESOURCE
             END_CONFIGURATION",
        "main.st",
    )
    .unwrap();
    assert_eq!(unit.types.len(), 3);
    assert_eq!(unit.globals[0].vars[0].label, "Rated");
    assert!(unit.globals[0].constant);
    let names: Vec<&str> = unit.pous.iter().map(|pou| pou.label.as_str()).collect();
    assert_eq!(names, ["Half", "Ramp", "Main"]);
    let main = &unit.pous[2];
    let vars = &main.blocks[0].vars;
    assert!(matches!(&vars[0].at, Some(At::Direct(at)) if at.to_string() == "%MW100"));
    let Some(Init::Array(items)) = &vars[1].init else {
        panic!()
    };
    assert_eq!(items.len(), 4);
    assert!(matches!(&vars[2].init, Some(Init::Struct(fields)) if fields.len() == 2));
    assert_eq!(main.blocks[1].class, VarClass::External);
    assert_eq!(unit.resources[1].name, "Res0");
    assert_eq!(
        unit.resources[1].tasks,
        [
            Task {
                name: "FAST".into(),
                interval_ms: Some(20),
                priority: Some(2),
                single: None,
            },
            Task {
                name: "SLOW".into(),
                interval_ms: Some(1000),
                priority: None,
                single: None,
            }
        ]
    );
    assert_eq!(unit.resources[1].instances[0].name, "inst0");
    assert_eq!(unit.resources[1].instances[0].program, "MAIN");
}

#[test]
fn statements_alone_are_a_program_named_after_the_file() {
    let unit = parse(
        "%MW10 := %MW11 + 1;\nMotor := Start AND NOT Stop;",
        "sections/pump-1.st",
    )
    .unwrap();
    assert_eq!(unit.pous.len(), 1);
    assert_eq!(
        (unit.pous[0].name.as_str(), unit.pous[0].label.as_str()),
        ("PUMP_1", "pump_1")
    );
    assert_eq!(unit.pous[0].body.len(), 2);
    let unit = parse("VAR n : INT; END_VAR\nn := n + 1;", "count.st").unwrap();
    assert_eq!(unit.pous[0].blocks.len(), 1);
}

#[test]
fn errors_say_where() {
    let error = parse("PROGRAM P\n  x := ;\nEND_PROGRAM", "p.st").unwrap_err();
    assert_eq!(error.to_string(), "p.st:2:8: expected a value, found ;");
    let error = parse("PROGRAM P\n  x := 1\nEND_PROGRAM", "p.st").unwrap_err();
    assert_eq!(error.to_string(), "p.st:3:1: expected ;, found END_PROGRAM");
    let error = parse("PROGRAM P VAR x : INT;\n x := 1; END_PROGRAM", "p.st").unwrap_err();
    assert!(error.message.contains("expected"), "{error}");
    let says = |source: &str, what: &str| {
        let error = parse(source, "p.st").unwrap_err();
        assert!(error.message.contains(what), "{source}: {error}");
    };
    says("METHOD Open END_METHOD", "belongs to a function block");
    says(
        "FUNCTION_BLOCK B PROPERTY Speed : INT END_PROPERTY END_FUNCTION_BLOCK",
        "PROPERTY_GET and PROPERTY_SET",
    );
    says(
        "FUNCTION_BLOCK B METHOD M x := 1; END_FUNCTION_BLOCK",
        "expected END_METHOD, found END_FUNCTION_BLOCK",
    );
    says(
        "NAMESPACE N PROGRAM P END_PROGRAM END_NAMESPACE",
        "expected END_NAMESPACE, found PROGRAM",
    );
}

#[test]
fn classes_and_their_methods() {
    let unit = parse(
        "USING Units;
             NAMESPACE Plant.Pumps
               USING Plant;
               INTERFACE Drive EXTENDS Base, Units.Other
                 METHOD Start : BOOL VAR_INPUT speed : REAL; END_VAR END_METHOD
               END_INTERFACE
               FUNCTION_BLOCK ABSTRACT Motor EXTENDS Machine IMPLEMENTS Drive, Units.Counted
                 VAR PRIVATE speed : REAL; END_VAR
                 VAR private : INT; END_VAR
                 METHOD PUBLIC FINAL OVERRIDE Start : BOOL
                   VAR_INPUT speed : REAL; END_VAR
                   THIS^.speed := speed; Start := TRUE;
                 END_METHOD
                 speed := 0.0;
                 METHOD PROTECTED Stop END_METHOD
               END_FUNCTION_BLOCK
               TYPE Mode : (IDLE, RUN); END_TYPE
             END_NAMESPACE
             CLASS FINAL Counter
               VAR n : INT; END_VAR
               METHOD Up n := n + 1; END_METHOD
             END_CLASS
             FUNCTION Note VAR_INPUT x : INT; END_VAR END_FUNCTION",
        "t.st",
    )
    .unwrap();
    let names: Vec<&str> = unit.pous.iter().map(|pou| pou.name.as_str()).collect();
    assert_eq!(
        names,
        ["PLANT.PUMPS.DRIVE", "PLANT.PUMPS.MOTOR", "COUNTER", "NOTE"]
    );
    assert_eq!(unit.types[0].name, "PLANT.PUMPS.MODE");
    let called = |names: &[Named]| names.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    let drive = &unit.pous[0];
    assert_eq!(called(&drive.extends), ["BASE", "UNITS.OTHER"]);
    assert_eq!(called(&drive.scope.using), ["UNITS", "PLANT"]);
    assert!(drive.methods[0].ret.is_some() && drive.methods[0].body.is_empty());
    let motor = &unit.pous[1];
    assert!(motor.is_abstract && !motor.is_final);
    assert_eq!(called(&motor.implements), ["DRIVE", "UNITS.COUNTED"]);
    assert_eq!(motor.blocks[0].access, Access::Private);
    assert_eq!(motor.blocks[1].vars[0].name, "PRIVATE");
    assert_eq!((motor.methods.len(), motor.body.len()), (2, 1));
    let start = &motor.methods[0];
    assert!(start.is_final && start.is_override && start.access == Access::Public);
    assert_eq!((start.name.as_str(), start.body.len()), ("START", 2));
    assert!(motor.methods[1].ret.is_none());
    let counter = &unit.pous[2];
    assert!(counter.is_final && counter.scope.namespace.is_empty());
    assert_eq!(counter.kind, PouKind::Class);
    assert!(unit.pous[3].ret.is_none());
}

#[test]
fn references() {
    let unit = parse(
        "PROGRAM P
               VAR
                 a : REF_TO INT := REF(x);
                 b : POINTER TO ARRAY[1..3] OF Plant.Motor;
                 c : REFERENCE TO INT REF= x;
                 d : ARRAY[*, *] OF INT;
               END_VAR
               r REF= x; s ?= t; s^ := a^ + b^[1].n; fb^(in := 1); SUPER^(); SUPER.Open();
             END_PROGRAM",
        "t.st",
    )
    .unwrap();
    let pou = &unit.pous[0];
    let types: Vec<&TypeRef> = pou.blocks[0].vars.iter().map(|var| &var.ty).collect();
    assert!(matches!(types[0], TypeRef::Ref(to) if matches!(**to, TypeRef::Named(..))));
    assert!(
        matches!(types[1], TypeRef::Ref(to) if matches!(&**to, TypeRef::Array(_, of)
            if matches!(&**of, TypeRef::Named(name, _) if name == "PLANT.MOTOR")))
    );
    assert!(matches!(types[2], TypeRef::Alias(_)));
    assert!(matches!(types[3], TypeRef::Open(2, _)));
    assert!(matches!(
        &pou.blocks[0].vars[2].init,
        Some(Init::Value(Expr::Call(..)))
    ));
    assert!(matches!(pou.body[0], Stmt::Refer(..)));
    assert!(matches!(pou.body[1], Stmt::Attempt(..)));
    let Stmt::Assign(target, value, _) = &pou.body[2] else {
        panic!()
    };
    assert_eq!(
        (shape(target), shape(value)),
        ("S^".into(), "(A^ + B^[1].N)".into())
    );
    let called: Vec<String> = pou.body[3..]
        .iter()
        .map(|stmt| match stmt {
            Stmt::Call(call, _) => shape(call),
            _ => panic!(),
        })
        .collect();
    assert_eq!(called, ["FB^(IN:=1)", "SUPER^()", "SUPER.OPEN()"]);
    assert_eq!(
        expr("w.%X3 + w.%B1 + w.5 + Plant.Mode#RUN"),
        "(((W.3 + W.8x1) + W.5) + PLANT.MODE#RUN)"
    );
}

#[test]
fn configurations_name_variables_from_outside() {
    let unit = parse(
        "PROGRAM Main VAR_INPUT x : INT; END_VAR VAR v AT %I* : BOOL; END_VAR END_PROGRAM
             CONFIGURATION Plant
               VAR_ACCESS
                 Speed : Res0.m.pump.speed : REAL READ_WRITE;
                 Lamp : Res0.%QX0.1 : BOOL READ_ONLY;
                 Third : m.list[3] : INT;
               END_VAR
               RESOURCE Res0 ON PLC
                 PROGRAM m : Main(x := g, y => %QW3);
               END_RESOURCE
               VAR_CONFIG
                 Res0.m.v AT %IX0.3 : BOOL;
                 Res0.m.pump.limit : REAL := 5.0;
               END_VAR
             END_CONFIGURATION",
        "t.st",
    )
    .unwrap();
    assert_eq!(unit.configurations, ["PLANT"]);
    assert_eq!(unit.resources[1].name, "Res0");
    let paths: Vec<(String, bool)> = { unit.access.iter() }
        .map(|access| (shape(&access.path), access.writable))
        .collect();
    assert_eq!(
        paths,
        [
            ("RES0.M.PUMP.SPEED".into(), true),
            ("%QX0.1".into(), false),
            ("M.LIST[3]".into(), false)
        ]
    );
    assert_eq!(unit.resources[1].instances[0].args.len(), 2);
    assert_eq!(unit.settings[0].at.clone().unwrap().to_string(), "%IX0.3");
    assert!(unit.settings[1].init.is_some() && unit.settings[1].at.is_none());
    let at = &unit.pous[0].blocks[1].vars[0].at;
    assert_eq!(*at, Some(At::Open('I')));
}

#[test]
fn words_of_the_third_edition_stay_names() {
    let unit = parse(
        "class := 1; final := class; method(x := 1); interface := ref; null := this;",
        "t.st",
    )
    .unwrap();
    assert_eq!(unit.pous[0].body.len(), 5);
    parse(
        "FUNCTION_BLOCK final
               VAR using, internal : INT; override AT %MW1 : INT; END_VAR
               using := internal; extends := 1;
             END_FUNCTION_BLOCK",
        "t.st",
    )
    .unwrap();
}

#[test]
fn expressions_print_as_they_read() {
    for source in [
        "a + b * (c - d) / -5",
        "(-2) ** 2 - -x ** 2 + x ** -2 ** (a + 1)",
        "NOT (a AND b) OR NOT NOT c XOR d",
        "2.0 + 1.0E-7 * REAL#3 - LREAL#-1.5 + 1e21",
        "CONCAT('it$'s $$5$N$T', \"wide $0041\", STRING#'${7}')",
        "f(IN := a, OUT => b, NOT Q => c) + g() + h(a, NULL)",
        "p^.q[i - 1, f(j)].3 + w.%B1 + %MW10 + %IX0.1",
        "Mode#RUN = PLANT.Mode#STOP AND t > T#1m30s AND d >= D#2026-12-17",
        "-T#5s + LT#1us + TOD#12:30:15.25 - (dt1 - DT#2026-12-17-01:02:03)",
        "WORD#16#FF OR 18446744073709551615 OR 2#101",
    ] {
        let read = parse_expr(source, "t.st").unwrap();
        let text = read.to_string();
        let again = parse_expr(&text, "t.st").unwrap_or_else(|e| panic!("{e}: {text}"));
        assert_eq!(shape(&again), shape(&read), "{text}");
    }
    assert_eq!(
        parse_expr("(-2.0) ** 2 + f(x := 'a')", "t.st")
            .unwrap()
            .to_string(),
        "(-2.0 ** 2) + F(X := 'a')"
    );
}

#[test]
fn sources_of_bodies() {
    let at = |line, col| Pos { line, col };
    let unit = parse(
        "FUNCTION_BLOCK Fb\nVAR x : INT; END_VAR\nx := 1;\nMETHOD M\nLD 2\nST x\nEND_METHOD\n\
             END_FUNCTION_BLOCK\nPROGRAM P\nVAR y : INT; END_VAR\n\
             LIMIT(MN := 0, IN := y, MX := 9)\nST y\nEND_PROGRAM\nPROGRAM Q\nEND_PROGRAM",
        "t.st",
    )
    .unwrap();
    let source = |pou: &Pou| {
        let Source {
            head,
            from,
            to,
            language,
        } = pou.source;
        (head, from, to, language)
    };
    assert_eq!(
        source(&unit.pous[0]),
        (at(3, 1), at(3, 1), at(4, 1), Language::St)
    );
    assert_eq!(
        source(&unit.pous[0].methods[0]),
        (at(5, 1), at(5, 1), at(7, 1), Language::Il)
    );
    assert_eq!(
        source(&unit.pous[1]),
        (at(11, 1), at(11, 1), at(13, 1), Language::Il)
    );
    let empty = unit.pous[2].source;
    assert_eq!((empty.from, empty.to), (at(15, 1), at(15, 1)));
    assert_eq!(unit.pous[1].body.len(), 1);
}
