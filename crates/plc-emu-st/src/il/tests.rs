use super::*;

fn types(name: &str) -> Option<String> {
    let ty = match name {
        "A" | "B" | "C" | "D" | "E" => "BOOL",
        "I" | "J" | "N" => "INT",
        "X" | "Y" => "REAL",
        "T1" => "TON",
        "C1" => "CTUD",
        "LIST" => "ARRAY [0..9] OF INT",
        "NAME" => "STRING[20]",
        "TICK" => "TIME",
        "TWICE" => "INT",
        "W" => "WORD",
        _ => return None,
    };
    Some(ty.to_owned())
}

fn st(il: &str) -> String {
    to_st(il, "test.il", "", Exit::Program, &types)
        .unwrap_or_else(|e| panic!("{e}\n{il}"))
        .text()
}

fn refused(il: &str) -> String {
    to_st(il, "test.il", "", Exit::Program, &types)
        .unwrap_err()
        .to_string()
}

#[test]
fn expressions() {
    for (il, expected) in [
        ("LD A\nST B", "B := A;"),
        ("ldn a\nstn b", "b := NOT (NOT a);"),
        ("LD A\n& B\nORN C\nST D", "D := (A AND B) OR NOT C;"),
        ("LD A\nAND B\nAND C\nNOT\nST D", "D := NOT (A AND B AND C);"),
        (
            "LD I\nSUB 1\nSUB -2\nMUL J\nST N",
            "N := (I - 1 - (-2)) * J;",
        ),
        ("LD I\nADD J\nGT 10\nST A", "A := (I + J) > 10;"),
        ("LD A\nAND( B\nOR C\n)\nST D", "D := A AND (B OR C);"),
        (
            "LD A\nANDN(\nLD B\nOR( C\nAND D )\n)\nST E",
            "E := A AND NOT (B OR (C AND D));",
        ),
        ("LD I\nSUB( J\nSUB N\n)\nST N", "N := I - (J - N);"),
        ("LD X (* (* a *) ( *) // b\nST Y /* c\n*/", "Y := X;"),
        (
            "LD 'it$'s (* not *) a, b'\nST text",
            "text := 'it$'s (* not *) a, b';",
        ),
    ] {
        assert_eq!(st(il), expected, "{il}");
    }
}

#[test]
fn functions_and_blocks() {
    for (il, expected) in [
        (
            "LD I\nINT_TO_REAL\nMUL 0.5\nST Y",
            "Y := INT_TO_REAL(I) * 0.5;",
        ),
        ("LD A\nSEL I, J\nST N", "N := SEL(A, I, J);"),
        (
            "LIMIT(\n  MN := 0,\n  IN := I,\n  MX := 5\n)\nST N",
            "N := LIMIT(MN := 0, IN := I, MX := 5);",
        ),
        (
            "CAL T1(IN := A, PT := T#5s, Q => B)",
            "T1(IN := A, PT := T#5s, Q => B);",
        ),
        (
            "CAL T1(\nIN := (LD A\nANDN B),\nPT := T#5s)\nLD T1.Q\nST C",
            "T1(IN := A AND NOT B, PT := T#5s);\nC := T1.Q;",
        ),
        ("LD A\nCALCN T1", "IF NOT A THEN T1(); END_IF;"),
        (
            "LD A\nCU C1\nLD B\nLD C1\nLD C\nR C1\nLD D\nR E",
            "C1(CU := A);\nC1(LD := B);\nC1(R := C);\nIF D THEN E := FALSE; END_IF;",
        ),
        // Called for what it does, not for its result.
        ("LD I\nTwice\nLD A\nST B", "Twice(I);\nB := A;"),
    ] {
        assert_eq!(st(il), expected, "{il}");
    }
}

#[test]
fn a_result_used_again_is_kept() {
    for (il, expected) in [
        ("LD A\nST B\nST C", "B := A;\nC := A;"),
        ("LD 1\nST I\nST J", "I := 1;\nJ := 1;"),
        (
            "LD I\nADD 1\nST I\nST J",
            "_il_int := I + 1;\nI := _il_int;\nJ := _il_int;",
        ),
        (
            "LD A\nS B\nR A\nST C",
            "IF A THEN B := TRUE; END_IF;\n_il_bool := A;\n\
                 IF _il_bool THEN A := FALSE; END_IF;\nC := _il_bool;",
        ),
        (
            "LD LIST[2]\nST I\nCAL T1\nST J",
            "I := LIST[2];\n_il_int := LIST[2];\nT1();\nJ := _il_int;",
        ),
        (
            "LD I\nST J\nCAL T1\nADD J\nST J\nST N",
            "J := I;\n_il_int := I;\nT1();\n_il_int := _il_int + J;\nJ := _il_int;\n\
                 N := _il_int;",
        ),
        ("LD p.q\nADD 1\nST I\nST J", "I := p.q + 1;\nJ := I;"),
    ] {
        assert_eq!(st(il), expected, "{il}");
    }
}

#[test]
fn jumps() {
    assert_eq!(
        st("LD A\nJMPCN over\nLD 1\nST I\nover: LD B\nRETC\nLD 2\nST J"),
        "_il_at := 0;\nIF NOT A THEN _il_at := 2; END_IF;\nIF _il_at <= 1 THEN\n    I := 1;\n\
             END_IF;\nIF B THEN RETURN; END_IF;\nJ := 2;"
    );
    assert_eq!(
        st("LD 0\nST I\nagain: LD I\nADD 1\nST I\nLT 5\nJMPC again"),
        "_il_at := 0;\nWHILE TRUE DO\n    IF _il_at <= 0 THEN\n        I := 0;\n    END_IF;\n    \
             _il_int := I + 1;\n    I := _il_int;\n    \
             IF _il_int < 5 THEN _il_at := 1; CONTINUE; END_IF;\n    EXIT;\nEND_WHILE;"
    );
    let body = to_st(
        "LD A\nJMPC one\nLD 2\nJMP both\none: LD I\nboth: ST N",
        "test.il",
        "act_",
        Exit::Program,
        &types,
    )
    .unwrap();
    assert!(
        body.text().ends_with("N := _il_act_part3;"),
        "{}",
        body.text()
    );
    // A label that only a jump from below leads to, with a number for a REAL on one way.
    let risen = to_st(
        "LD A\nJMPC low\nLD 0\nJMP add\nhigh: ADD 1\nCAL T1\nST Y\nRET\n\
             add: ADD X\nJMP high\nlow: LD X\nJMP high",
        "test.il",
        "",
        Exit::Program,
        &types,
    )
    .unwrap();
    for (name, ty) in [("_il_real", "REAL"), ("_il_part2", "REAL")] {
        let hidden = (name.to_owned(), ty.to_owned());
        assert!(risen.hidden.contains(&hidden), "{risen:?}");
    }
    // What nothing leads to is left out, the loop in it among them.
    assert_eq!(
        st("LD A\nST B\nRET\nloop: ADD 1\nST I\nJMP loop"),
        "B := A;\nRETURN;"
    );
    assert_eq!(
        body.hidden,
        [("_il_act_at", "INT"), ("_il_act_part3", "INT")]
            .map(|(name, ty)| (name.to_owned(), ty.to_owned()))
    );
}

#[test]
fn a_body_among_other_statements() {
    let convert = |il: &str, exit| to_st(il, "test.il", "", exit, &types).unwrap().text();
    assert_eq!(
        convert("LD A\nRETC\nLD 1\nST I\nRET", Exit::Body),
        "_il_at := 0;\nIF A THEN _il_at := 2; END_IF;\nIF _il_at <= 1 THEN\n    I := 1;\nEND_IF;"
    );
    let ready = Exit::Into("Ready");
    assert_eq!(convert("LD A\nAND B", ready), "Ready := A AND B;");
    assert_eq!(convert("LD A\nST ready\nRET", ready), "ready := A;");
    assert_eq!(
        convert("LD A\nRETC\nLD B", ready),
        "_il_at := 0;\n_il_bool := A;\n\
             IF _il_bool THEN _il_part2 := _il_bool; _il_at := 2; END_IF;\n\
             IF _il_at <= 1 THEN\n    _il_part2 := B;\nEND_IF;\nReady := _il_part2;"
    );
}

#[test]
fn numbers_for_conditions_and_the_types_of_results() {
    for (il, expected) in [
        (
            "LD 1\nS A\nLDN 1\nST B",
            "IF TRUE THEN A := TRUE; END_IF;\nB := FALSE;",
        ),
        ("LD A\nANDN 1\nST B", "B := A AND NOT TRUE;"),
        ("LD W\nANDN 1\nST W", "W := W AND NOT 1;"),
        (
            "LD I\nMUL TICK\nST TICK\nST T1.PT",
            "_il_time := I * TICK;\nTICK := _il_time;\nT1.PT := _il_time;",
        ),
        (
            "LD I\nMUL 0.5\nST X\nST Y",
            "_il_lreal := I * 0.5;\nX := _il_lreal;\nY := _il_lreal;",
        ),
        (
            "LD X\nMUL 0.5\nST X\nST Y",
            "_il_real := X * 0.5;\nX := _il_real;\nY := _il_real;",
        ),
        (
            "LD NAME\nCAL T1\nST p",
            "_il_string := NAME;\nT1();\np := _il_string;",
        ),
        (
            "LD LIST[16#02]\nCAL T1\nST I",
            "_il_int := LIST[16#02];\nT1();\nI := _il_int;",
        ),
    ] {
        assert_eq!(st(il), expected, "{il}");
    }
}

#[test]
fn what_is_wrong_is_said_with_its_line() {
    for (il, why) in [
        ("LD A\nJMP x", "test.il:2:1: there is no label x"),
        ("\nST A", "test.il:2:1: nothing is loaded for ST"),
        ("LD A\nAND( B\nOR C", "test.il:2:1: this ( is never closed"),
        (
            "LD A\nCAL T1(IN := A,\nPT := T#1s\nST B",
            "test.il:2:1: this ( is never closed",
        ),
        (
            "again: ST I\nJMP again",
            "nothing is loaded before this label",
        ),
        ("LD p.q\nADD I\nCAL T1\nST J", "its type is not known here"),
        (
            "LD A\nAND( B\nST C\n)",
            "test.il:3:1: ST cannot be inside parentheses",
        ),
        ("LD A\nAND", "AND takes an operand"),
        ("A := B", "A := is not an instruction of IL"),
        ("x: LD A\nx: ST B", "test.il:2:1: two labels are named x"),
        ("LD p.q\nCAL T1\nST I", "its type is not known here"),
        (
            "LD A\nJMPC one\nLD I\nJMP both\none: LD X\nboth: ST N",
            "comes to this label as INT and as REAL",
        ),
    ] {
        let error = refused(il);
        assert!(error.contains(why), "{il}\n{error}");
    }
}
