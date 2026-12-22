use std::collections::{BTreeMap, HashMap};

use crate::{
    Error, Pos,
    ast::BinOp,
    il::{
        Body, Exit, Fault, Flow, Instruction, Kinds, Op, Reader, Result, When, Writer, live,
        reached, unknown, without_comments,
    },
};

/// The operators that take the current result and an operand.
const BINARY: [(&str, BinOp); 15] = [
    ("&", BinOp::And),
    ("ADD", BinOp::Add),
    ("AND", BinOp::And),
    ("DIV", BinOp::Div),
    ("EQ", BinOp::Eq),
    ("GE", BinOp::Ge),
    ("GT", BinOp::Gt),
    ("LE", BinOp::Le),
    ("LT", BinOp::Lt),
    ("MOD", BinOp::Mod),
    ("MUL", BinOp::Mul),
    ("NE", BinOp::Ne),
    ("OR", BinOp::Or),
    ("SUB", BinOp::Sub),
    ("XOR", BinOp::Xor),
];

/// The other operators.
const OTHERS: [&str; 16] = [
    "CAL", "CALC", "CALCN", "JMP", "JMPC", "JMPCN", "LD", "LDN", "NOT", "R", "RET", "RETC",
    "RETCN", "S", "ST", "STN",
];

/// The inputs of the standard function blocks that are operators: `CU Counter`.
pub(crate) const INPUTS: [&str; 8] = ["CD", "CLK", "CU", "IN", "PT", "PV", "R1", "S1"];

/// Whether `word`, in upper case, is an operator of IL that a body may begin with.
pub(crate) fn is_operator(word: &str) -> bool {
    OTHERS.contains(&word) || INPUTS.contains(&word) || binary(word).is_some()
}

/// Converts the IL in `source`.
///
/// `file` names it in errors, and `scope` goes into the names of the hidden variables, to keep
/// those of several bodies of one program apart. `types` gives the type of a variable, `LEVEL` or
/// `PUMP.SPEED[1]`, or of the result of a function or a method, by its name in upper case, where it
/// is known.
pub fn to_st(
    source: &str,
    file: &str,
    scope: &str,
    exit: Exit<'_>,
    types: &dyn Fn(&str) -> Option<String>,
) -> Result<Body, Error> {
    let error = |(pos, message): Fault| Error::new(file, pos, message);
    let mut reader = Reader {
        chars: without_comments(source),
        at: 0,
        line: 1,
        labels: HashMap::new(),
        types,
    };
    let mut code = reader.instructions(None).map_err(error)?;
    // A return at the end says nothing: the body ends there.
    while matches!(code.last(), Some(last) if matches!(last.op, Op::Return(When::Always))) {
        code.pop();
    }
    let end = code.len();
    if let Exit::Into(name) = exit {
        let stores = |instruction: &Instruction| match &instruction.op {
            Op::Store { target, .. } => target.eq_ignore_ascii_case(name),
            _ => false,
        };
        if !code.iter().any(stores) {
            code.push(Instruction {
                line: reader.line,
                op: Op::Store {
                    negated: false,
                    target: name.to_owned(),
                },
            });
        }
    }
    let mut targets = HashMap::new();
    for (at, instruction) in code.iter_mut().enumerate() {
        match &instruction.op {
            Op::Return(when) if exit != Exit::Program => {
                instruction.op = Op::Jump(*when, String::new());
                targets.insert(at, end);
            }
            Op::Jump(_, label) => {
                let Some(to) = reader.labels.get(&label.to_uppercase()) else {
                    return Err(error((
                        start_of(instruction.line),
                        format!("there is no label {label}"),
                    )));
                };
                targets.insert(at, end.min(*to));
            }
            _ => {}
        }
    }
    let reached = reached(&code, &targets);
    targets.retain(|from, _| reached[*from]);
    let flow = Flow {
        live: live(&code, &targets),
        code,
        reached,
        targets,
    };
    // What comes to a label may depend on what comes to another one: again until it settles.
    let mut known = Kinds::new();
    for _ in 0..flow.code.len() + 2 {
        let writer = Writer {
            scope,
            types,
            known: &known,
            line: 1,
            out: Vec::new(),
            result: None,
            kept: BTreeMap::new(),
            joins: BTreeMap::new(),
        };
        let (body, kinds) = writer.body(&flow).map_err(error)?;
        if kinds == known {
            return Ok(body);
        }
        known = kinds;
    }
    let line = known.keys().next().map_or(1, |at| flow.code[*at].line);
    Err(error((start_of(line), unknown("comes to this label"))))
}

pub(super) fn start_of(line: u32) -> Pos {
    Pos { line, col: 1 }
}

/// The operator `word` is, and whether it has the modifier `N`.
pub(super) fn binary(word: &str) -> Option<(BinOp, bool)> {
    let find = |word: &str| BINARY.iter().find(|(il, _)| *il == word).map(|(_, op)| *op);
    find(word).map(|op| (op, false)).or_else(|| {
        let op = find(word.strip_suffix('N')?)?;
        is_logic(op).then_some((op, true))
    })
}

pub(super) fn is_logic(op: BinOp) -> bool {
    matches!(op, BinOp::And | BinOp::Or | BinOp::Xor)
}

pub(super) fn is_comparison(op: BinOp) -> bool {
    matches!(
        op,
        BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
    )
}
