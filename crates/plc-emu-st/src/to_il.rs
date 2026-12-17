//! Structured Text to Instruction List.
//!
//! [`convert`] reads a file as any program is read, into tokens and then into a tree. A visitor
//! goes through the tree of each body in Structured Text, a program's, a function block's, a
//! function's or a method's, and writes the instructions that do the same, which take the place
//! of the body. Declarations, charts and bodies in IL already stay as they are written.
//!
//! ```
//! let st = "PROGRAM Motor\nVAR start, stop, running : BOOL; END_VAR\n\
//!           running := (start OR running) AND NOT stop;\nEND_PROGRAM\n";
//! let converted = plc_emu_st::to_il::convert(st, "motor.st").unwrap();
//! assert_eq!(
//!     converted.il,
//!     "PROGRAM Motor\nVAR start, stop, running : BOOL; END_VAR\n\
//!      LD     start\nOR     running\nANDN   stop\nST     running\nEND_PROGRAM\n"
//! );
//! ```
//!
//! An expression is worked out in the current result, with parentheses where its order needs
//! them. `IF`, `CASE` and the loops become jumps to labels, `EXIT` and `CONTINUE` too; a `FOR`
//! keeps its end and its step in variables of its own, unless they are constants, and is over at
//! the last value of its counter's type, where one more step would wrap around. A function block is
//! called with `CAL`, or by its input (`CU counter`); a function or a method with its operands, or
//! with named parameters, one a line, when one of them has to be worked out first.
//!
//! The IL does what the body did, and is no copy of its text: the comments inside the body are
//! left out, and its literals are written anew, `16#FF` as `255`.
//!
//! What IL has no instruction for stays Structured Text, with a warning: a body with `REF=` as it
//! is, and a part of what a call gives (`f(x).y`) as the operand of an `LD`, which the emulator
//! reads and other tools may not. So does a body whose IL would not read back, or would not build
//! where the Structured Text does.

use std::collections::BTreeMap;

use crate::{
    Error, Pos,
    ast::{Language, Pou, Unit},
    il_writer::{Body, IlWriter},
    lexer::{self, Tok},
    machine::{Machine, NoHost},
    parser::parse,
};

/// A file with its bodies in IL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversion {
    /// The text of the file.
    pub il: String,
    /// What stayed Structured Text, and why, for people.
    pub warnings: Vec<String>,
}

/// Converts the bodies in Structured Text of the file `source`; `file` names it in messages.
pub fn convert(source: &str, file: &str) -> Result<Conversion, Error> {
    let unit = parse(source, file)?;
    let spelled = spelling(source, file)?;
    let builds = build(&unit).is_ok();
    let mut bodies: Vec<(&Pou, Option<&Pou>)> = Vec::new();
    for pou in &unit.pous {
        bodies.push((pou, None));
        bodies.extend(pou.methods.iter().map(|method| (method, Some(pou))));
    }
    let (mut edits, mut warnings) = (Vec::new(), Vec::new());
    for (pou, class) in bodies {
        let mut warn = |pos: Pos, what: String| {
            warnings.push(format!("{file}:{}:{}: {what}", pos.line, pos.col));
        };
        if pou.source.from == pou.source.to || pou.source.language == Language::Il {
            continue;
        }
        if pou.source.language == Language::Chart {
            warn(pou.pos, format!("{} is a chart, and stays one", pou.label));
            continue;
        }
        let done = edits.len();
        let body = IlWriter::new(&unit, &spelled, pou, class).body(&pou.body);
        let converted = body.and_then(|body| {
            edits.extend(in_place(source, pou, &body));
            let il = parse(&apply(source, &edits), file)
                .map_err(|error| format!("its IL does not read back: {}", error.message))?;
            if builds {
                build(&il).map_err(|error| format!("its IL does not build: {}", error.message))?;
            }
            Ok(body.warnings)
        });
        match converted {
            Ok(warnings) => warnings.into_iter().for_each(|(pos, what)| warn(pos, what)),
            Err(why) => {
                edits.truncate(done);
                let what = format!("{} stays Structured Text: {why}", pou.label);
                warn(pou.pos, what);
            }
        }
    }
    Ok(Conversion {
        il: apply(source, &edits),
        warnings,
    })
}

fn build(unit: &Unit) -> Result<Machine, Error> {
    Machine::build(&[unit], &[], &mut NoHost::default())
}

/// The words of `source` as it spells them, by their places: the tree has them in upper case.
fn spelling(source: &str, file: &str) -> Result<BTreeMap<Pos, String>, Error> {
    let lines: Vec<&str> = source.split('\n').collect();
    let words = lexer::spans(source, file)?.into_iter();
    Ok(words
        .filter(|(tok, ..)| matches!(tok, Tok::Word(_) | Tok::Typed(_)))
        .map(|(_, from, to)| {
            let word = { lines[from.line as usize - 1].chars() }
                .skip(from.col as usize - 1)
                .take((to.col - from.col) as usize)
                .filter(|c| *c != '#')
                .collect();
            (from, word)
        })
        .collect())
}

// -------------------------------------------------------------------- places in the source

/// What takes the place of the bytes from the first to the second of the source.
type Edit = (usize, usize, String);

/// The edits that put the lines of `body` where that of `pou` is, and the variables they need
/// after those it has.
fn in_place(source: &str, pou: &Pou, body: &Body) -> Vec<Edit> {
    let [head, from, to] =
        [pou.source.head, pou.source.from, pou.source.to].map(|pos| offset(source, pos));
    let (open, blanks) = match indent(source, from) {
        Some(blanks) => ("", blanks),
        None => ("\n", ""),
    };
    let lines = body.lines.join(&format!("\n{blanks}"));
    let tail = indent(source, to).unwrap_or_default();
    let mut edits = vec![(from, to, format!("{open}{lines}\n{tail}"))];
    if !body.vars.is_empty() {
        let blanks = indent(source, offset(source, pou.pos)).unwrap_or_default();
        let vars: String = { body.vars.iter() }
            .map(|(name, ty)| format!("{blanks}    {name} : {ty};\n"))
            .collect();
        let (at, open) = match indent(source, head) {
            Some(before) => (head - before.len(), ""),
            None => (head, "\n"),
        };
        let block = format!("{open}{blanks}VAR\n{vars}{blanks}END_VAR\n");
        edits.push((at, at, block));
    }
    edits
}

/// `source` with `edits`.
fn apply(source: &str, edits: &[Edit]) -> String {
    let mut edits: Vec<&Edit> = edits.iter().collect();
    edits.sort();
    let (mut out, mut done) = (String::new(), 0);
    for (from, to, text) in edits {
        out.push_str(&source[done..*from]);
        out.push_str(text);
        done = *to;
    }
    out + &source[done..]
}

/// The byte of `source` at `pos`.
fn offset(source: &str, pos: Pos) -> usize {
    let line: usize = { source.split_inclusive('\n') }
        .take(pos.line as usize - 1)
        .map(str::len)
        .sum();
    let col: usize = { source[line..].chars() }
        .take(pos.col as usize - 1)
        .map(char::len_utf8)
        .sum();
    line + col
}

/// The blanks before the byte `at`, when nothing else is before it on its line.
fn indent(source: &str, at: usize) -> Option<&str> {
    let line = source[..at].rfind('\n').map_or(0, |end| end + 1);
    let before = &source[line..at];
    before.trim().is_empty().then_some(before)
}

#[cfg(test)]
mod tests {
    use super::*;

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
                { machine.scan(&mut NoHost::default()) }
                    .unwrap_or_else(|e| panic!("{e}\n{source}"));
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
                 ST     n\nLD     i\nGT     32766\nJMPC   for1_end\nLD     i\nADD    1\n\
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
}
