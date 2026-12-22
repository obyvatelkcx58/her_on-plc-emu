use super::*;
use crate::{machine::NoHost, parser::parse};

const VARS: &str = "VAR a, b, c, d : BOOL; i, j, n : INT; x, y : REAL; t : TON; up : CTU; \
                        s : STRING; pt : TIME; END_VAR";

/// The IL of the statements `st` of a program.
fn il(st: &str) -> String {
    let source = format!("PROGRAM P\n{VARS}\n{st}\nEND_PROGRAM\n");
    let converted = convert(&source, "test.st").unwrap_or_else(|e| panic!("{e}\n{st}"));
    assert_eq!(converted.warnings, Vec::<String>::new(), "{st}");
    { converted.il.strip_prefix(&format!("PROGRAM P\n{VARS}\n")) }
        .and_then(|il| il.strip_suffix("\nEND_PROGRAM\n"))
        .unwrap_or_else(|| panic!("{}", converted.il))
        .to_owned()
}

/// Runs `st` and its IL as many scans and checks that they end alike; the conversion.
fn alike(st: &str, scans: usize) -> Conversion {
    let converted = convert(st, "test.st").unwrap_or_else(|e| panic!("{e}"));
    let run = |source: &str| {
        let unit = parse(source, "test.st").unwrap_or_else(|e| panic!("{e}\n{source}"));
        let mut machine = build(&unit).unwrap_or_else(|e| panic!("{e}\n{source}"));
        for _ in 0..scans {
            { machine.scan(&mut NoHost::default()) }.unwrap_or_else(|e| panic!("{e}\n{source}"));
        }
        machine.variables()
    };
    let (before, mut after) = (run(st), run(&converted.il));
    after.retain(|(name, _)| before.iter().any(|(known, _)| known == name));
    assert_eq!(before, after, "\n{}", converted.il);
    converted
}

#[test]
fn expressions() {
    for (st, expected) in [
        (
            "d := (a OR b) AND NOT c;",
            "LD     a\nOR     b\nANDN   c\nST     d",
        ),
        ("b := NOT (a AND c);", "LD     a\nAND    c\nSTN    b"),
        (
            "n := i - (j - n) * 2;",
            "LD     i\nSUB(\n    LD     j\n    SUB    n\n    MUL    2\n)\nST     n",
        ),
        (
            "a := i > 16#A AND NOT (j = 0 OR b);",
            "LD     i\nGT     10\nANDN(\n    LD     j\n    EQ     0\n    OR     b\n)\n\
                 ST     a",
        ),
        (
            "y := -(x + 2.0) * x;",
            "LD     x\nADD    2.0\nMUL    -1\nMUL    x\nST     y",
        ),
        ("y := x ** 2.0;", "LD     x\nEXPT   2.0\nST     y"),
        ("n := MAX(i, j, 5);", "LD     i\nMAX    j, 5\nST     n"),
        (
            "n := ADD(i, j, 1);",
            "LD     i\nADD    j\nADD    1\nST     n",
        ),
        (
            "a := GT(IN1 := i, IN2 := j);",
            "LD     i\nGT     j\nST     a",
        ),
        (
            "s := CONCAT('it$'s ', INT_TO_STRING(i));",
            "CONCAT(\n    IN1 := 'it$'s ',\n    IN2 := (\n        LD     i\n        \
                 INT_TO_STRING\n    )\n)\nST     s",
        ),
    ] {
        assert_eq!(il(st), expected, "{st}");
    }
}

#[test]
fn statements() {
    for (st, expected) in [
        (
            "t(IN := a, PT := T#1s, Q => b);",
            "CAL    t(\n    IN := a,\n    PT := T#1000ms,\n    Q => b\n)",
        ),
        (
            "t(in := a, PT := pt);",
            "CAL    t(\n    in := a,\n    PT := pt\n)",
        ),
        ("up(CU := a AND b);", "LD     a\nAND    b\nCU     up"),
        ("IF a THEN b := TRUE; END_IF;", "LD     a\nS      b"),
        (
            "IF NOT a THEN t(IN := b); END_IF;",
            "LD     a\nCALCN  t(\n    IN := b\n)",
        ),
        (
            "IF a THEN RETURN; END_IF; n := 1;",
            "LD     a\nRETC\nLD     1\nST     n",
        ),
        (
            "IF a THEN n := 1; ELSIF b THEN n := 2; ELSE n := 3; END_IF;",
            "LD     a\nJMPCN  if1_2\nLD     1\nST     n\nJMP    if1_end\nif1_2:\nLD     b\n\
                 JMPCN  if1_else\nLD     2\nST     n\nJMP    if1_end\nif1_else:\nLD     3\n\
                 ST     n\nif1_end:",
        ),
        (
            "CASE i OF 1: n := 1; 2..4: n := 2; END_CASE;",
            "LD     i\nEQ     1\nJMPC   case1_1\nLD     i\nGE     2\nAND(\n    LD     i\n    \
                 LE     4\n)\nJMPC   case1_2\nJMP    case1_end\ncase1_1:\nLD     1\nST     n\n\
                 JMP    case1_end\ncase1_2:\nLD     2\nST     n\ncase1_end:",
        ),
        (
            "WHILE i < 10 DO i := i + 1; IF i = j THEN EXIT; END_IF; END_WHILE;",
            "while1:\nLD     i\nLT     10\nJMPCN  while1_end\nLD     i\nADD    1\nST     i\n\
                 LD     i\nEQ     j\nJMPC   while1_end\nJMP    while1\nwhile1_end:",
        ),
        (
            "FOR i := 10 TO 1 BY -1 DO n := n + i; END_FOR;",
            "LD     10\nST     i\nfor1:\nLD     i\nLT     1\nJMPC   for1_end\nLD     n\n\
                 ADD    i\nST     n\nLD     i\nADD    -1\nST     i\nJMP    for1\nfor1_end:",
        ),
        (
            "FOR i := 1 TO j DO n := i; END_FOR;",
            "VAR\n    _for1_to : INT;\nEND_VAR\nLD     j\nST     _for1_to\nLD     1\n\
                 ST     i\nfor1:\nLD     i\nGT     _for1_to\nJMPC   for1_end\nLD     i\n\
                 ST     n\nLD     i\nGE     32767\nJMPC   for1_end\nLD     i\nADD    1\n\
                 ST     i\nJMP    for1\nfor1_end:",
        ),
    ] {
        assert_eq!(il(st), expected, "{st}");
    }
}

#[test]
fn only_bodies_change() {
    let st = "(* a motor *)\nPROGRAM P\n  VAR i : INT; (* a count *) END_VAR\n  \
                  i := i + 1; // up\n  IF i > 9 THEN\n    i := 0;\n  END_IF;\nEND_PROGRAM\n\
                  FUNCTION F : INT VAR_INPUT x : INT; END_VAR F := x; END_FUNCTION\n\
                  PROGRAM Q\nVAR i : INT; END_VAR\nLD 1\nST i\nEND_PROGRAM\n";
    let il = "(* a motor *)\nPROGRAM P\n  VAR i : INT; (* a count *) END_VAR\n  \
                  LD     i\n  ADD    1\n  ST     i\n  LD     i\n  GT     9\n  JMPCN  if1_end\n  \
                  LD     0\n  ST     i\n  if1_end:\nEND_PROGRAM\n\
                  FUNCTION F : INT VAR_INPUT x : INT; END_VAR \nLD     x\nST     F\nEND_FUNCTION\n\
                  PROGRAM Q\nVAR i : INT; END_VAR\nLD 1\nST i\nEND_PROGRAM\n";
    let converted = convert(st, "test.st").unwrap();
    assert_eq!(converted.il, il);
    assert_eq!(converted.warnings, Vec::<String>::new());
    assert_eq!(convert(il, "test.st").unwrap().il, il);
}

#[test]
fn what_il_cannot_say_stays_structured_text() {
    let st = "PROGRAM P\nVAR r : REFERENCE TO INT; i : INT; END_VAR\nr REF= i;\ni := 1;\n\
                  END_PROGRAM\n";
    let converted = convert(st, "test.st").unwrap();
    assert_eq!(converted.il, st);
    assert_eq!(
        converted.warnings,
        ["test.st:1:1: P stays Structured Text: IL has no instruction for REF="]
    );
}

#[test]
fn methods_and_attempts() {
    let st = "FUNCTION_BLOCK Fb\nVAR n : INT; END_VAR\nMETHOD Get : INT\nGet := n + 1;\n\
                  END_METHOD\nMETHOD Put : INT\nVAR_INPUT a, b : INT; END_VAR\nn := a + b;\n\
                  Put := n;\nEND_METHOD\nEND_FUNCTION_BLOCK\n\
                  PROGRAM P\nVAR fb : Fb; i, j, k : INT; r, q : REF_TO Fb; same : BOOL; END_VAR\n\
                  i := fb.Get() + 1;\nj := fb.Put(i, 2);\nk := fb.Put(1, i * 2);\nfb.Put(3, i);\n\
                  r := REF(fb);\nq ?= r;\nsame := q = r;\nEND_PROGRAM\n";
    let converted = alike(st, 2);
    assert_eq!(converted.warnings, Vec::<String>::new());
    for il in [
        "fb.Get()\nADD    1\nST     i\n",
        "LD     i\nfb.Put 2\nST     j\n",
        "fb.Put(\n    a := 1,\n    b := (\n        LD     i\n        MUL    2\n    )\n)\nST     k\n",
        "CAL    fb.Put(3, i)\n",
        "ST?    q\n",
    ] {
        assert!(converted.il.contains(il), "{il}\n{}", converted.il);
    }
}

#[test]
fn il_runs_as_structured_text_does() {
    let st = "FUNCTION Twice : INT
VAR_INPUT n : INT; END_VAR
Twice := n * 2;
END_FUNCTION

FUNCTION Split : BOOL
VAR_INPUT n, parts : INT; END_VAR
VAR_OUTPUT part : INT; END_VAR
VAR_IN_OUT calls : INT; END_VAR
part := n / parts;
calls := calls + 1;
Split := n MOD parts = 0;
END_FUNCTION

FUNCTION_BLOCK Counter
VAR_INPUT step : INT; END_VAR
VAR_OUTPUT total : INT; END_VAR
IF step > 0 THEN
    total := total + step;
ELSE
    total := total - 1;
END_IF;
METHOD Clear
IF total > 0 THEN
    total := 0;
ELSE
    total := 1;
END_IF;
END_METHOD
END_FUNCTION_BLOCK

PROGRAM P
VAR
    i, j, n, sum, odd, kind, last, part, calls : INT;
    seen : ARRAY[0..9] OF INT;
    done, flag, even : BOOL;
    c : Counter;
    up : CTU;
    x : REAL;
    span : TIME;
    bits : WORD;
END_VAR
n := n + 1;
sum := 0;
FOR i := 0 TO 9 DO
    IF i MOD 2 = 0 THEN
        CONTINUE;
    END_IF;
    seen[i] := seen[i] + i;
    sum := sum + i;
END_FOR;
last := n MOD 7;
FOR i := last TO 0 BY -2 DO
    sum := sum + Twice(i);
END_FOR;
j := 0;
WHILE j < 100 DO
    j := j + n;
    IF j > 50 THEN
        EXIT;
    END_IF;
END_WHILE;
REPEAT
    odd := odd + 1;
    FOR i := 1 TO 3 DO
        IF i = 2 THEN
            EXIT;
        END_IF;
    END_FOR;
UNTIL odd MOD 3 = 0
END_REPEAT;
CASE n MOD 5 OF
    0: kind := 10;
    1, 2: kind := 20;
    3..4: kind := 30;
ELSE
    kind := -1;
END_CASE;
IF kind = 10 THEN
    flag := TRUE;
ELSIF kind = 20 AND NOT flag THEN
    flag := FALSE;
    done := TRUE;
ELSE
    done := NOT done;
END_IF;
c(step := Twice(n) - 3);
IF c.total > 20 THEN
    c.Clear();
END_IF;
up(CU := flag, PV := 3);
even := Split(n + 1, 2, part, calls);
Split(n, n + 1, part, calls);
Split(n, 3, part, calls);
x := INT_TO_REAL(sum) / 2.0 + EXPT(-2.0, INT_TO_REAL(n MOD 3)) - (-3.0) ** 2 + (-x) / 4.0;
span := -(span + T#1s500ms);
bits := SHL(bits OR 16#0101, n MOD 4) XOR NOT bits;
bits.3 := n > 2;
IF sum > 1000 THEN
    RETURN;
END_IF;
sum := LIMIT(-5, sum - n, 40);
END_PROGRAM
";
    for scans in [1, 2, 5, 8, 20] {
        let converted = alike(st, scans);
        assert_eq!(converted.warnings, Vec::<String>::new());
        let left = { converted.il.lines() }.find(|line| {
            let first = line.split_whitespace().next().unwrap_or_default();
            let statement = ["IF", "FOR", "CASE", "WHILE", "REPEAT"].contains(&first);
            statement || (line.ends_with(';') && !line.contains(" : "))
        });
        assert_eq!(left, None, "{}", converted.il);
    }
}

#[test]
fn loops_keep_what_they_start_with() {
    let st = "FUNCTION Next : INT
VAR_IN_OUT n : INT; END_VAR
n := n + 1;
Next := n;
END_FUNCTION

PROGRAM P
VAR i, k, stepping, sum, hits : INT; END_VAR
stepping := stepping - 1;
IF stepping < -3 OR stepping = 0 THEN
    stepping := 2;
END_IF;
k := k + 3;
FOR i := Next(k) TO k - 6 BY stepping DO
    sum := sum + i;
    k := k - 1;
END_FOR;
CASE Next(k) MOD 4 OF
    0, 1: hits := hits + 1;
    2: hits := hits + 10;
END_CASE;
END_PROGRAM
";
    for scans in [1, 3, 6, 10] {
        let converted = alike(st, scans);
        assert_eq!(converted.warnings, Vec::<String>::new());
        for temp in ["_for2_from", "_for2_to", "_for2_by", "_case3"] {
            let var = format!("    {temp} : INT;\n");
            assert!(converted.il.contains(&var), "{}", converted.il);
        }
    }
}
