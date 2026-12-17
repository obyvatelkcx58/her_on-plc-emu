//! Instruction List (IL) to Structured Text.
//!
//! IL works on one value, the current result: `LD` sets it, `AND`, `ADD` or `GT` work on it,
//! `ST` stores it. Here it is an expression that grows until an instruction stores it, calls or
//! jumps on it:
//!
//! ```
//! use plc_emu_st::il::Exit;
//!
//! let il = "LD Start\nOR Running\nANDN Stop\nST Running";
//! let body = plc_emu_st::il::to_st(il, "motor.il", "", Exit::Program, &|_| None).unwrap();
//! assert_eq!(body.text(), "Running := (Start OR Running) AND NOT Stop;");
//! ```
//!
//! What it takes: the operators of the standard with their modifiers `N`, `C` and `(`, `ST?`
//! among them; function blocks called with `CAL` or by an input (`CU Counter`); functions and
//! methods (`Pump.Start 5`) called with operands or with named parameters; labels, jumps forwards
//! and backwards, and returns. Every instruction has a line of its own.
//!
//! A result that is used again after it was stored is kept in a hidden variable of its type,
//! `_il_int`: what it was computed from, or the place it was stored in, may have changed. One
//! whose type is not known here, for it comes from a register map, cannot be kept: to use it
//! after a call or at a label is an error, which says to store it in a variable first.
//!
//! Jumps become a hidden number, `_il_at`, as [`crate::jumps`] says.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::{
    Error, Pos,
    ast::BinOp,
    builtins::StdFb,
    compiler::binary_type,
    jumps::{self, Line},
    lexer::comment_end,
    value::Type,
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

/// The statements an IL body comes to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Body {
    /// Each with the line of the source it comes from, from 1.
    pub statements: Vec<Line>,
    /// The hidden variables they need: name and type.
    pub hidden: Vec<(String, String)>,
}

impl Body {
    /// The statements, one a line.
    pub fn text(&self) -> String {
        let lines: Vec<&str> = self.statements.iter().map(|(_, s)| s.as_str()).collect();
        lines.join("\n")
    }
}

/// Where a body ends, and what its `RET` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit<'a> {
    /// The body is that of a program, a function block or a function, which `RET` leaves.
    Program,
    /// Other statements follow the body: `RET` goes on with them.
    Body,
    /// As [`Exit::Body`], and the current result at the end goes into this variable, unless the
    /// body stores into it itself: a transition of a chart.
    Into(&'a str),
}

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

/// The type of the current result at each label it is still needed at.
type Kinds = BTreeMap<usize, Kind>;

/// What is wrong, and where.
type Fault = (Pos, String);
type Result<T, E = Fault> = std::result::Result<T, E>;

fn start_of(line: u32) -> Pos {
    Pos { line, col: 1 }
}

/// On what an instruction depends: nothing, the current result, or its opposite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum When {
    Always,
    True,
    False,
}

#[derive(Debug, Clone)]
enum Operand {
    Text(String),
    /// `AND( ... )`: the result of the instructions inside.
    Group(Vec<Instruction>),
}

/// `IN := x` of a call: what stands before the value, and the value.
type Parameter = (String, Operand);

#[derive(Debug, Clone)]
enum Op {
    Load {
        negated: bool,
        value: Operand,
    },
    Store {
        negated: bool,
        target: String,
    },
    /// `ST?`: a reference to an object stored as one to what the object is, or `NULL`.
    Attempt(String),
    /// `S` is true, `R` false.
    Latch(bool, String),
    Not,
    Binary {
        op: BinOp,
        negated: bool,
        value: Operand,
    },
    /// `LIMIT 0, 100`: the current result is the first argument.
    Function(String, Vec<String>),
    /// `LIMIT(MN := 0, IN := x, MX := 100)`
    Formal(String, Vec<Parameter>),
    Call(When, String, Vec<Parameter>),
    /// `CU Counter`: a call that gives one input the current result.
    Input(String, String),
    Jump(When, String),
    Return(When),
}

impl Op {
    /// Whether what comes after it runs only by a jump.
    fn leaves(&self) -> bool {
        matches!(self, Op::Jump(When::Always, _) | Op::Return(When::Always))
    }
}

#[derive(Debug, Clone)]
struct Instruction {
    line: u32,
    op: Op,
}

/// The operator `word` is, and whether it has the modifier `N`.
fn binary(word: &str) -> Option<(BinOp, bool)> {
    let find = |word: &str| BINARY.iter().find(|(il, _)| *il == word).map(|(_, op)| *op);
    find(word).map(|op| (op, false)).or_else(|| {
        let op = find(word.strip_suffix('N')?)?;
        is_logic(op).then_some((op, true))
    })
}

fn is_logic(op: BinOp) -> bool {
    matches!(op, BinOp::And | BinOp::Or | BinOp::Xor)
}

fn is_comparison(op: BinOp) -> bool {
    matches!(
        op,
        BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
    )
}

// ------------------------------------------------------------------------------------ reading

/// The source with blanks for its comments and pragmas, its lines where they were.
fn without_comments(source: &str) -> Vec<char> {
    let mut chars: Vec<char> = source.chars().collect();
    let mut at = 0;
    while at < chars.len() {
        let end = match (chars[at], chars.get(at + 1)) {
            (quote @ ('\'' | '"'), _) => {
                at += 1;
                while at < chars.len() && chars[at] != quote && chars[at] != '\n' {
                    at += if chars[at] == '$' { 2 } else { 1 };
                }
                at += 1;
                continue;
            }
            ('(', Some('*')) => comment_end(&chars, at, ['(', '*'], ['*', ')']),
            ('/', Some('*')) => comment_end(&chars, at, ['/', '*'], ['*', '/']),
            ('/', Some('/')) => { chars[at..].iter() }
                .position(|c| *c == '\n')
                .map(|len| at + len),
            ('{', _) => { chars[at..].iter() }
                .position(|c| *c == '}')
                .map(|len| at + len + 1),
            _ => {
                at += 1;
                continue;
            }
        };
        let end = end.unwrap_or(chars.len());
        for c in &mut chars[at..end] {
            if *c != '\n' {
                *c = ' ';
            }
        }
        at = end;
    }
    chars
}

struct Reader<'a> {
    chars: Vec<char>,
    at: usize,
    line: u32,
    /// The instruction each label stands before, by its name in upper case.
    labels: HashMap<String, usize>,
    types: &'a dyn Fn(&str) -> Option<String>,
}

impl Reader<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn starts(&self, text: &str) -> bool {
        text.chars()
            .enumerate()
            .all(|(ahead, c)| self.chars.get(self.at + ahead) == Some(&c))
    }

    fn bump(&mut self) {
        if self.peek() == Some('\n') {
            self.line += 1;
        }
        self.at += 1;
    }

    fn skip(&mut self, over_lines: bool) {
        while self
            .peek()
            .is_some_and(|c| c.is_whitespace() && (over_lines || c != '\n'))
        {
            self.bump();
        }
    }

    fn eat(&mut self, c: char) -> bool {
        let found = self.peek() == Some(c);
        if found {
            self.bump();
        }
        found
    }

    fn fault<T>(&self, message: impl Into<String>) -> Result<T> {
        Err((start_of(self.line), message.into()))
    }

    fn word(&mut self) -> String {
        let mut word = String::new();
        while let Some(c) = self
            .peek()
            .filter(|c| c.is_alphanumeric() || "_&".contains(*c))
        {
            word.push(c);
            self.bump();
        }
        word
    }

    /// The name an instruction begins with: an operator, a label, a function, or the method of an
    /// object: `PUMPS[1].Start`.
    fn head(&mut self) -> String {
        let mut head = self.word();
        while !head.is_empty() {
            let next = self.chars.get(self.at + 1);
            match self.peek() {
                Some('.') if next.is_some_and(|c| c.is_alphabetic() || *c == '_') => {
                    self.bump();
                    head = format!("{head}.{}", self.word());
                }
                Some('[') => {
                    self.bump();
                    head = format!("{head}[{}]", self.until(&[']']));
                    self.eat(']');
                }
                Some('^') => {
                    self.bump();
                    head.push('^');
                }
                _ => break,
            }
        }
        head
    }

    /// The text up to one of `ends` outside of brackets and strings, its blanks made single.
    fn until(&mut self, ends: &[char]) -> String {
        let mut text = String::new();
        let mut depth = 0;
        let mut quote = None;
        while let Some(c) = self.peek() {
            match quote {
                Some(_) if c == '$' => {
                    text.push(c);
                    self.bump();
                }
                Some(q) if c == q => quote = None,
                Some(_) => {}
                None if depth <= 0 && ends.contains(&c) => break,
                None => match c {
                    '\'' | '"' => quote = Some(c),
                    '(' | '[' => depth += 1,
                    ')' | ']' => depth -= 1,
                    _ => {}
                },
            }
            let blank = quote.is_none() && c.is_whitespace();
            if !blank {
                text.extend(self.peek());
            } else if !text.ends_with(' ') {
                text.push(' ');
            }
            self.bump();
        }
        text.trim().to_owned()
    }

    /// Whether an instruction comes next, and not an operand: a variable may be named `S`. A
    /// function called with named parameters, `LIMIT(`, is one.
    fn instruction_ahead(&mut self) -> bool {
        let (at, line) = (self.at, self.line);
        self.skip(true);
        let word = self.word().to_uppercase();
        self.skip(false);
        let alone = matches!(self.peek(), None | Some('\n' | ')' | ','));
        let call = !word.is_empty() && self.peek() == Some('(');
        let found = call || (is_operator(&word) && !alone && !self.starts(":="));
        (self.at, self.line) = (at, line);
        found
    }

    /// The instructions up to the end, or up to the `)` of the group that begins in the line
    /// `group`.
    fn instructions(&mut self, group: Option<u32>) -> Result<Vec<Instruction>> {
        let mut code = Vec::new();
        loop {
            self.skip(true);
            match (self.peek(), group) {
                (None, Some(line)) => {
                    return Err((start_of(line), "this ( is never closed".into()));
                }
                (None, None) => return Ok(code),
                (Some(')'), Some(_)) => {
                    self.bump();
                    return Ok(code);
                }
                _ => {}
            }
            let line = self.line;
            let word = self.head();
            if word.is_empty() {
                let found = self.until(&['\n']);
                return Err((
                    start_of(line),
                    format!("expected an instruction, found {found}"),
                ));
            }
            self.skip(false);
            if self.starts(":=") {
                return Err((
                    start_of(line),
                    format!("{word} := is not an instruction of IL"),
                ));
            }
            if self.eat(':') {
                if word.contains(['.', '[', '^']) {
                    return Err((start_of(line), format!("{word} is no name for a label")));
                }
                if group.is_some() {
                    return Err((
                        start_of(line),
                        format!("the label {word} is inside parentheses"),
                    ));
                }
                if self
                    .labels
                    .insert(word.to_uppercase(), code.len())
                    .is_some()
                {
                    return Err((start_of(line), format!("two labels are named {word}")));
                }
                continue;
            }
            let op = self.operation(&word)?;
            let simple = matches!(
                op,
                Op::Load { .. } | Op::Not | Op::Binary { .. } | Op::Function(..) | Op::Formal(..)
            );
            if group.is_some() && !simple {
                return Err((
                    start_of(line),
                    format!("{word} cannot be inside parentheses"),
                ));
            }
            code.push(Instruction { line, op });
        }
    }

    fn operation(&mut self, word: &str) -> Result<Op> {
        let name = word.to_uppercase();
        let when = match name.as_str() {
            "CALC" | "JMPC" | "RETC" => When::True,
            "CALCN" | "JMPCN" | "RETCN" => When::False,
            _ => When::Always,
        };
        if let Some((op, negated)) = binary(&name) {
            let value = self.operand(word)?;
            return Ok(Op::Binary { op, negated, value });
        }
        Ok(match name.as_str() {
            "LD" | "LDN" => {
                let value = self.operand(word)?;
                match value {
                    Operand::Text(block) if name == "LD" && self.takes(&block, "LD") => {
                        Op::Input(block, "LD".into())
                    }
                    value => Op::Load {
                        negated: name == "LDN",
                        value,
                    },
                }
            }
            "ST" if self.eat('?') => Op::Attempt(self.name(word)?),
            "ST" | "STN" => Op::Store {
                negated: name == "STN",
                target: self.name(word)?,
            },
            "S" | "R" => {
                let target = self.name(word)?;
                if self.takes(&target, &name) {
                    Op::Input(target, name)
                } else {
                    Op::Latch(name == "S", target)
                }
            }
            "NOT" => Op::Not,
            "CAL" | "CALC" | "CALCN" => {
                let start = self.at;
                let block = self.until(&['(', ')', '\n']);
                if block.is_empty() {
                    return self.fault(format!("{word} takes a function block"));
                }
                self.alone(start)?;
                let parameters = if self.eat('(') {
                    self.parameters()?
                } else {
                    Vec::new()
                };
                Op::Call(when, block, parameters)
            }
            "JMP" | "JMPC" | "JMPCN" => Op::Jump(when, self.name(word)?),
            "RET" | "RETC" | "RETCN" => Op::Return(when),
            input if INPUTS.contains(&input) => Op::Input(self.name(word)?, name),
            _ if self.eat('(') => Op::Formal(word.to_owned(), self.parameters()?),
            _ => {
                let mut arguments = Vec::new();
                loop {
                    let start = self.at;
                    let argument = self.until(&[',', ')', '\n']);
                    let more = self.eat(',');
                    if argument.is_empty() && (more || !arguments.is_empty()) {
                        return self.fault(format!("an operand of {word} is missing"));
                    }
                    if !argument.is_empty() {
                        self.alone(start)?;
                        arguments.push(argument);
                    }
                    if !more {
                        break;
                    }
                    self.skip(true);
                }
                Op::Function(word.to_owned(), arguments)
            }
        })
    }

    /// Whether `block` is a standard function block with the input `input`.
    fn takes(&self, block: &str, input: &str) -> bool {
        (self.types)(&block.to_uppercase())
            .and_then(|ty| StdFb::lookup(&ty.to_uppercase()))
            .is_some_and(|kind| kind.fields().iter().any(|field| field.name == input))
    }

    fn name(&mut self, word: &str) -> Result<String> {
        let start = self.at;
        match self.until(&[')', '\n']) {
            name if name.is_empty() => self.fault(format!("{word} takes an operand")),
            name => self.alone(start).map(|()| name),
        }
    }

    /// Whether the text read since `start` is one operand: `LD a AND b` is two instructions,
    /// and the second one belongs in a line of its own.
    fn alone(&self, start: usize) -> Result<()> {
        let in_word = |c: char| c.is_alphanumeric() || c == '_';
        let (mut depth, mut quote, mut before) = (0, None, None);
        let mut at = start;
        while at < self.at {
            let c = self.chars[at];
            match quote {
                Some(_) if c == '$' => at += 1,
                Some(q) if c == q => quote = None,
                Some(_) => {}
                None if depth == 0
                    && at > start
                    && self.chars[at - 1].is_whitespace()
                    && (in_word(c) || "%'\"".contains(c))
                    && before.is_some_and(|c| in_word(c) || "])^'\"".contains(c)) =>
                {
                    let line = self.chars[..at].iter().rposition(|c| *c == '\n');
                    let col = (at - line.map_or(0, |end| end + 1)) as u32 + 1;
                    let word: String = { self.chars[at..self.at].iter() }
                        .take_while(|c| !c.is_whitespace())
                        .collect();
                    let pos = Pos {
                        line: self.line,
                        col,
                    };
                    return Err((pos, format!("{word} belongs in a line of its own")));
                }
                None => match c {
                    '\'' | '"' => quote = Some(c),
                    '(' | '[' => depth += 1,
                    ')' | ']' => depth -= 1,
                    _ => {}
                },
            }
            if !c.is_whitespace() {
                before = Some(c);
            }
            at += 1;
        }
        Ok(())
    }

    fn operand(&mut self, word: &str) -> Result<Operand> {
        if self.eat('(') {
            return self.group();
        }
        self.name(word).map(Operand::Text)
    }

    /// What follows a `(`, which may begin with an operand instead of `LD`: `AND( a`.
    fn group(&mut self) -> Result<Operand> {
        let open = self.line;
        self.skip(true);
        let line = self.line;
        let mut code = Vec::new();
        if !self.instruction_ahead() {
            let value = Operand::Text(self.name("(")?);
            let negated = false;
            code.push(Instruction {
                line,
                op: Op::Load { negated, value },
            });
        }
        code.extend(self.instructions(Some(open))?);
        Ok(Operand::Group(code))
    }

    /// The parameters of a call, up to its `)`.
    fn parameters(&mut self) -> Result<Vec<Parameter>> {
        let open = self.line;
        let mut parameters = Vec::new();
        loop {
            self.skip(true);
            if self.eat(')') {
                return Ok(parameters);
            }
            let start = (self.at, self.line);
            let name = self.word();
            self.skip(true);
            let head = [":=", "=>"].into_iter().find(|sign| self.starts(sign));
            let head = match head {
                Some(sign) => {
                    self.at += 2;
                    self.skip(true);
                    format!("{name} {sign} ")
                }
                None => {
                    (self.at, self.line) = start;
                    String::new()
                }
            };
            let start = (self.at, self.line);
            let value = if self.eat('(') && self.instruction_ahead() {
                self.group()?
            } else {
                (self.at, self.line) = start;
                Operand::Text(self.until(&[',', ')']))
            };
            parameters.push((head, value));
            self.skip(true);
            if !self.eat(',') && self.peek() != Some(')') {
                return Err((start_of(open), "this ( is never closed".into()));
            }
        }
    }
}

// ------------------------------------------------------------------------------- where it goes

/// The instructions of a body, and what can be said of each before it runs. The end is one more.
struct Flow {
    code: Vec<Instruction>,
    /// Where the jumps lead, those that can run.
    targets: HashMap<usize, usize>,
    /// Whether an instruction runs at all.
    reached: Vec<bool>,
    /// Whether the current result is still needed before an instruction.
    live: Vec<bool>,
}

fn reached(code: &[Instruction], targets: &HashMap<usize, usize>) -> Vec<bool> {
    let mut reached = vec![false; code.len() + 1];
    let mut ahead = vec![0];
    while let Some(at) = ahead.pop() {
        if std::mem::replace(&mut reached[at], true) || at == code.len() {
            continue;
        }
        ahead.extend(targets.get(&at));
        if !code[at].op.leaves() {
            ahead.push(at + 1);
        }
    }
    reached
}

fn live(code: &[Instruction], targets: &HashMap<usize, usize>) -> Vec<bool> {
    let mut live = vec![false; code.len() + 1];
    loop {
        let mut changed = false;
        for at in (0..code.len()).rev() {
            let needed = match &code[at].op {
                Op::Load { .. } | Op::Formal(..) | Op::Return(When::Always) => false,
                Op::Jump(When::Always, _) => targets.get(&at).is_some_and(|to| live[*to]),
                Op::Call(When::Always, ..) => live[at + 1],
                _ => true,
            };
            changed |= needed != live[at];
            live[at] = needed;
        }
        if !changed {
            return live;
        }
    }
}

// ------------------------------------------------------------------------------------ writing

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    Known(String),
    /// A number without a type of its own: it takes the type of what it meets.
    Integer,
    Real,
    Unknown,
}

impl Kind {
    /// The type named `name`, as a declaration has it: `STRING[20]` is a `STRING`.
    fn known(name: &str) -> Kind {
        let name = name.split(['[', '(']).next().unwrap_or("").trim();
        let name = name.to_uppercase();
        match Type::elementary(&name) {
            Some(ty) => Kind::Known(ty.name()),
            None if name.is_empty() || name.contains(' ') || name == "ARRAY" => Kind::Unknown,
            None => Kind::Known(name),
        }
    }

    fn is_bool(&self) -> bool {
        *self == Kind::known("BOOL")
    }

    fn is_integer(&self) -> bool {
        let ty = self.declared().and_then(Type::elementary);
        matches!(ty, Some(Type::Int { .. }))
    }

    /// Whether a variable of this type holds what one of the other does: a `WORD`, a `UINT`.
    fn holds(&self, other: &Kind) -> bool {
        let ty = |kind: &Kind| Type::elementary(kind.declared()?);
        self == other || ty(self).is_some_and(|own| Some(own) == ty(other))
    }

    /// The type a hidden variable for such a value is declared with.
    fn declared(&self) -> Option<&str> {
        match self {
            Kind::Known(name) => Some(name),
            Kind::Integer => Some("LINT"),
            Kind::Real => Some("LREAL"),
            Kind::Unknown => None,
        }
    }

    /// The type of `self op other`.
    fn meet(self, op: BinOp, other: Kind) -> Kind {
        let ty = |kind: &Kind| match kind {
            Kind::Known(name) => Type::elementary(name),
            Kind::Real => Some(Type::LReal),
            Kind::Integer | Kind::Unknown => None,
        };
        match (&self, &other) {
            _ if is_comparison(op) => Kind::known("BOOL"),
            (Kind::Unknown, _) | (_, Kind::Unknown) => Kind::Unknown,
            (Kind::Integer, Kind::Integer) => Kind::Integer,
            (Kind::Integer | Kind::Real, Kind::Integer | Kind::Real) => Kind::Real,
            // A number does not widen what it meets.
            (Kind::Known(name), Kind::Real) | (Kind::Real, Kind::Known(name)) if name == "REAL" => {
                Kind::known("REAL")
            }
            _ => match binary_type(op, ty(&self), ty(&other)) {
                Some(ty) => Kind::Known(ty.name()),
                None => Kind::Unknown,
            },
        }
    }

    /// The type of the result of a function that gives back one of these.
    fn one_of(kinds: impl IntoIterator<Item = Kind>) -> Kind {
        let kinds = kinds.into_iter();
        kinds
            .reduce(|a, b| if a == b { a } else { a.meet(BinOp::Add, b) })
            .unwrap_or(Kind::Unknown)
    }
}

/// How an expression is made, for the parentheses it needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Operand,
    Call,
    Not,
    Binary(BinOp),
}

/// An expression, such as the current result.
#[derive(Debug, Clone)]
struct Value {
    text: String,
    shape: Shape,
    kind: Kind,
    /// The calls in it: they are made even when nothing uses their result.
    calls: Vec<String>,
}

impl Value {
    fn operand(text: impl Into<String>, kind: Kind) -> Value {
        Value {
            text: text.into(),
            shape: Shape::Operand,
            kind,
            calls: Vec::new(),
        }
    }

    fn negated(self) -> Value {
        let text = match self.shape {
            Shape::Operand | Shape::Call => format!("NOT {}", self.text),
            _ => format!("NOT ({})", self.text),
        };
        Value {
            text,
            shape: Shape::Not,
            ..self
        }
    }

    /// The value where a BOOL is meant: IL writes `1` and `0` for `TRUE` and `FALSE`, and the
    /// bits of a number are not what `NOT 1` should turn over then.
    fn boolean(self) -> Value {
        let text = match self.text.as_str() {
            "1" | "NOT 0" => "TRUE",
            "0" | "NOT 1" => "FALSE",
            _ => return self,
        };
        Value::operand(text, Kind::known("BOOL"))
    }

    /// Its text as an operand of `op`, the first or the second one.
    fn beside(&self, op: BinOp, first: bool) -> String {
        let plain = match self.shape {
            Shape::Operand => first || !self.text.starts_with(['-', '+']),
            Shape::Call => true,
            Shape::Not => is_logic(op),
            Shape::Binary(own) => first && own == op && !is_comparison(op),
        };
        if plain {
            self.text.clone()
        } else {
            format!("({})", self.text)
        }
    }

    fn is_literal(&self) -> bool {
        self.shape == Shape::Operand
            && (self
                .text
                .starts_with(|c: char| c.is_ascii_digit() || "+-'\"".contains(c))
                || prefix(&self.text).is_some()
                || ["TRUE", "FALSE"]
                    .iter()
                    .any(|word| self.text.eq_ignore_ascii_case(word)))
    }

    /// Whether storing in `target` may change it.
    fn leans_on(&self, target: &str) -> bool {
        let area = |text: &str| {
            let at = text.find('%')?;
            text[at..].chars().nth(1).map(|c| c.to_ascii_uppercase())
        };
        match (area(target), area(&self.text)) {
            (Some(a), Some(b)) => a == b,
            (None, None) => {
                let root = target.split(['.', '[']).next().unwrap_or(target).trim();
                self.text
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .any(|word| word.eq_ignore_ascii_case(root))
            }
            // The variable may be declared at that address.
            _ => true,
        }
    }
}

/// What stands before the `#` of a literal such as `T#5s` or `16#FF`, or of a value of an
/// enumeration.
fn prefix(text: &str) -> Option<&str> {
    let (head, _) = text.split_once('#')?;
    (!head.contains(['[', '(', '\'', '"'])).then_some(head.trim_start_matches(['+', '-']))
}

/// Where jumps come together with the current result still needed.
#[derive(Debug)]
struct Join {
    name: String,
    line: u32,
    kinds: Vec<Kind>,
}

impl Join {
    /// The type of the result there: every way to the label has to bring the same.
    fn kind(&self) -> Result<Kind, String> {
        if self.kinds.contains(&Kind::Unknown) {
            return Err(unknown("comes to this label"));
        }
        let mut kinds: Vec<&Kind> = Vec::new();
        for kind in &self.kinds {
            if *kind != Kind::Integer && !kinds.iter().any(|known| known.holds(kind)) {
                kinds.push(kind);
            }
        }
        // A number with a point goes into a REAL as well.
        if kinds.contains(&&Kind::known("REAL")) {
            kinds.retain(|kind| **kind != Kind::Real);
        }
        match kinds[..] {
            [] => Ok(Kind::Integer),
            [kind] => Ok(kind.clone()),
            _ => {
                let names: Vec<&str> = kinds.into_iter().filter_map(Kind::declared).collect();
                Err(format!(
                    "the current result comes to this label as {}",
                    names.join(" and as ")
                ))
            }
        }
    }
}

struct Writer<'a> {
    scope: &'a str,
    types: &'a dyn Fn(&str) -> Option<String>,
    /// As far as they are found out.
    known: &'a Kinds,
    /// Of the instruction being converted.
    line: u32,
    out: Vec<Line>,
    result: Option<Value>,
    /// The hidden variables for results that are used again, with their types.
    kept: BTreeMap<String, String>,
    joins: BTreeMap<usize, Join>,
}

impl Writer<'_> {
    fn fault<T>(&self, message: impl Into<String>) -> Result<T> {
        Err((start_of(self.line), message.into()))
    }

    fn push(&mut self, statement: String) {
        self.out.push((self.line, statement));
    }

    /// The body, and the type of the result at each label it is still needed at.
    fn body(mut self, flow: &Flow) -> Result<(Body, Kinds)> {
        let Flow {
            code,
            targets,
            reached,
            live,
        } = flow;
        // The parts of the body: one begins where a jump leads, and one after every jump.
        let starts: BTreeSet<usize> = [0]
            .into_iter()
            .chain(targets.iter().flat_map(|(from, to)| [from + 1, *to]))
            .filter(|at| *at < code.len())
            .collect();
        let starts: Vec<usize> = starts.into_iter().collect();
        let number = |at: usize| match at {
            at if at == code.len() => starts.len(),
            at => starts.partition_point(|start| *start <= at) - 1,
        };
        let is_label = |at: usize| targets.values().any(|to| *to == at);
        for to in targets.values().filter(|to| live[**to]) {
            if *to == 0 {
                return Err((
                    start_of(code[0].line),
                    "nothing is loaded before this label".into(),
                ));
            }
            self.joins.entry(*to).or_insert(Join {
                name: format!("_il_{}part{}", self.scope, number(*to)),
                line: code[*to].line,
                kinds: Vec::new(),
            });
        }
        let next = format!("_il_{}at", self.scope);

        // Each part after one that leads to it, which says of what type the result is there.
        let mut parts = vec![Vec::new(); starts.len()];
        let mut done = vec![false; starts.len() + 1];
        done[starts.len()] = true;
        let mut ahead = vec![(0, None)];
        while let Some((index, result)) = ahead.pop() {
            if std::mem::replace(&mut done[index], true) {
                continue;
            }
            let start = starts[index];
            let end = starts.get(index + 1).copied().unwrap_or(code.len());
            self.result = match self.joins.get(&start) {
                Some(join) => {
                    let first = || Kind::one_of(join.kinds.iter().cloned());
                    let kind = self.known.get(&start).cloned().unwrap_or_else(first);
                    Some(Value::operand(join.name.clone(), kind))
                }
                None if is_label(start) => None,
                None => result,
            };
            for at in (start..end).filter(|at| reached[*at]) {
                self.line = code[at].line;
                match &code[at].op {
                    Op::Jump(when, _) => {
                        let to = targets[&at];
                        let mut steps = Vec::new();
                        let condition = self.condition(*when, live[at + 1] || live[to])?;
                        if live[to] {
                            steps.push(self.join(to)?);
                        }
                        steps.extend(jumps::jump(&next, index, number(to)));
                        self.when(condition, steps);
                        ahead.push((number(to), None));
                    }
                    Op::Return(when) => {
                        let condition = self.condition(*when, live[at + 1])?;
                        self.when(condition, vec!["RETURN;".into()]);
                    }
                    op => self.operation(op, live[at + 1])?,
                }
            }
            if reached[end - 1] && !code[end - 1].op.leaves() {
                if self.joins.contains_key(&end) {
                    let step = self.join(end)?;
                    self.push(step);
                } else if !live[end] {
                    self.drop_result();
                }
                ahead.push((index + 1, self.result.take()));
            }
            parts[index] = std::mem::take(&mut self.out);
        }

        let jumps: Vec<(usize, usize)> = targets
            .iter()
            .map(|(from, to)| (number(*from), number(*to)))
            .collect();
        let mut hidden = Vec::new();
        let statements = jumps::arrange(&next, parts, &jumps);
        if !jumps.is_empty() {
            hidden.push((next, "INT".to_owned()));
        }
        hidden.extend(self.kept);
        let mut kinds = Kinds::new();
        for (at, join) in self.joins {
            let kind = join
                .kind()
                .map_err(|message| (start_of(join.line), message))?;
            hidden.push((join.name, kind.declared().unwrap_or("").to_owned()));
            kinds.insert(at, kind);
        }
        Ok((Body { statements, hidden }, kinds))
    }

    /// Hands the current result to the label at `to`.
    fn join(&mut self, to: usize) -> Result<String> {
        let value = self.current("the label it comes to")?;
        self.used();
        match self.joins.get_mut(&to) {
            Some(join) => {
                join.kinds.push(value.kind);
                Ok(format!("{} := {};", join.name, value.text))
            }
            None => self.fault("a jump leads nowhere"),
        }
    }

    fn current(&self, what: &str) -> Result<Value> {
        match &self.result {
            Some(value) => Ok(value.clone()),
            None => self.fault(format!("nothing is loaded for {what}")),
        }
    }

    /// The calls in the current result are in a statement now.
    fn used(&mut self) {
        if let Some(value) = &mut self.result {
            value.calls.clear();
        }
    }

    /// Forgets the current result; the calls in it are made all the same.
    fn drop_result(&mut self) {
        if let Some(value) = self.result.take() {
            for call in value.calls {
                self.push(format!("{call};"));
            }
        }
    }

    /// Puts the current result in a hidden variable, where the next statement cannot change it.
    fn keep(&mut self) -> Result<()> {
        let Some(value) = self.result.clone() else {
            return Ok(());
        };
        let hidden = value.shape == Shape::Operand && value.text.starts_with("_il_");
        if hidden || value.is_literal() {
            return Ok(());
        }
        let Some(ty) = value.kind.declared() else {
            return self.fault(unknown("is used again after this instruction"));
        };
        let name = format!("_il_{}{}", self.scope, ty.to_lowercase());
        self.kept.insert(name.clone(), ty.to_owned());
        self.push(format!("{name} := {};", value.text));
        self.result = Some(Value::operand(name, value.kind));
        Ok(())
    }

    /// The condition of a jump, a return or a call; `live` when the result is needed after it.
    fn condition(&mut self, when: When, live: bool) -> Result<Option<String>> {
        if when == When::Always {
            if !live {
                self.drop_result();
            }
            return Ok(None);
        }
        let mut value = self.current("a condition")?.boolean();
        if value.kind.is_integer() {
            value.text = format!("{} <> 0", value.beside(BinOp::Ne, true));
            value.shape = Shape::Binary(BinOp::Ne);
        }
        value.kind = Kind::known("BOOL");
        self.result = Some(value);
        if live {
            self.keep()?;
        }
        let value = self.current("a condition")?;
        self.used();
        Ok(Some(match when {
            When::False => value.negated().text,
            _ => value.text,
        }))
    }

    fn when(&mut self, condition: Option<String>, steps: Vec<String>) {
        match condition {
            Some(condition) => {
                self.push(format!("IF {condition} THEN {} END_IF;", steps.join(" ")))
            }
            None => steps.into_iter().for_each(|step| self.push(step)),
        }
    }

    fn operation(&mut self, op: &Op, live: bool) -> Result<()> {
        match op {
            Op::Load { negated, value } => {
                let value = self.value(value)?;
                self.drop_result();
                self.result = Some(if *negated { value.negated() } else { value });
            }
            Op::Not => {
                let value = self.current("NOT")?;
                self.result = Some(value.negated());
            }
            Op::Binary { op, negated, value } => {
                let mut left = self.current(op.symbol())?;
                let mut right = self.value(value)?;
                if is_logic(*op) && left.kind.is_bool() {
                    right = right.boolean();
                } else if is_logic(*op) && right.kind.is_bool() {
                    left = left.boolean();
                }
                if *negated {
                    right = right.negated();
                }
                self.result = Some(Value {
                    text: format!(
                        "{} {} {}",
                        left.beside(*op, true),
                        op.symbol(),
                        right.beside(*op, false)
                    ),
                    shape: Shape::Binary(*op),
                    kind: left.kind.meet(*op, right.kind),
                    calls: [left.calls, right.calls].concat(),
                });
            }
            Op::Function(name, arguments) => {
                let first = self.result.take();
                let mut texts: Vec<String> = first.iter().map(|v| v.text.clone()).collect();
                texts.extend(arguments.iter().cloned());
                let mut kinds: Vec<Kind> = first.into_iter().map(|v| v.kind).collect();
                kinds.extend(arguments.iter().map(|text| self.kind(text)));
                self.result = Some(self.called(name, &texts, kinds));
            }
            Op::Formal(name, parameters) => {
                let (texts, kinds) = self.arguments(parameters)?;
                self.drop_result();
                self.result = Some(self.called(name, &texts, kinds));
            }
            Op::Store { negated, target } => {
                let value = self.current("ST")?;
                let mut again = None;
                if live && (value.shape != Shape::Operand || value.leans_on(target)) {
                    if value.kind.declared().is_some() || *negated {
                        self.keep()?;
                    } else {
                        // Of a type unknown here: the variable holds the same value now.
                        again = Some(Value::operand(target.clone(), self.kind(target)));
                    }
                }
                let mut value = self.current("ST")?;
                self.used();
                if self.kind(target).is_bool() {
                    value = value.boolean();
                }
                let text = if *negated {
                    value.negated().text
                } else {
                    value.text
                };
                self.push(format!("{target} := {text};"));
                if again.is_some() {
                    self.result = again;
                }
            }
            Op::Attempt(target) => {
                let value = self.current("ST?")?;
                if live && (value.shape != Shape::Operand || value.leans_on(target)) {
                    self.keep()?;
                }
                let value = self.current("ST?")?;
                self.used();
                self.push(format!("{target} ?= {};", value.text));
            }
            Op::Latch(to, target) => {
                let value = self.current("S or R")?;
                let keep = live && (value.shape != Shape::Operand || value.leans_on(target));
                let condition = self.condition(When::True, keep)?;
                let to = if *to { "TRUE" } else { "FALSE" };
                self.when(condition, vec![format!("{target} := {to};")]);
            }
            Op::Call(when, block, parameters) => {
                let (texts, _) = self.arguments(parameters)?;
                if *when == When::Always && live {
                    self.keep()?;
                }
                let condition = self.condition(*when, live)?;
                self.when(condition, vec![format!("{block}({});", texts.join(", "))]);
            }
            Op::Input(block, input) => {
                if live {
                    self.keep()?;
                }
                let value = self.current(input)?;
                self.used();
                self.push(format!("{block}({input} := {});", value.text));
            }
            Op::Jump(..) | Op::Return(_) => {}
        }
        Ok(())
    }

    fn arguments(&mut self, parameters: &[Parameter]) -> Result<(Vec<String>, Vec<Kind>)> {
        let mut texts = Vec::new();
        let mut kinds = Vec::new();
        for (head, value) in parameters {
            let value = self.value(value)?;
            texts.push(format!("{head}{}", value.text));
            kinds.push(value.kind);
        }
        Ok((texts, kinds))
    }

    fn value(&mut self, operand: &Operand) -> Result<Value> {
        match operand {
            Operand::Text(text) => Ok(Value::operand(text.clone(), self.kind(text))),
            Operand::Group(code) => {
                let outer = self.result.take();
                let line = self.line;
                for instruction in code {
                    self.line = instruction.line;
                    self.operation(&instruction.op, true)?;
                }
                self.line = line;
                let value = self.current("the parentheses")?;
                self.result = outer;
                Ok(value)
            }
        }
    }

    fn called(&self, name: &str, arguments: &[String], kinds: Vec<Kind>) -> Value {
        let text = format!("{name}({})", arguments.join(", "));
        let upper = name.to_uppercase();
        let to = upper
            .split_once("_TO_")
            .map(|(_, to)| to)
            .or_else(|| upper.strip_prefix("TO_"))
            .filter(|to| Type::elementary(to).is_some());
        let kind = match (to, upper.as_str()) {
            (Some(to), _) => Kind::known(to),
            (_, "FIND" | "LEN") => Kind::known("INT"),
            (_, "LIMIT" | "MAX" | "MIN") => Kind::one_of(kinds),
            (_, "MUX" | "SEL") => Kind::one_of(kinds.into_iter().skip(1)),
            (
                _,
                "ABS" | "ACOS" | "ASIN" | "ATAN" | "CONCAT" | "COS" | "DELETE" | "EXP" | "INSERT"
                | "LEFT" | "LN" | "LOG" | "MID" | "MOVE" | "REPLACE" | "RIGHT" | "ROL" | "ROR"
                | "SHL" | "SHR" | "SIN" | "SQRT" | "TAN",
            ) => kinds.into_iter().next().unwrap_or(Kind::Unknown),
            _ => (self.types)(&upper).map_or(Kind::Unknown, |ty| Kind::known(&ty)),
        };
        Value {
            calls: vec![text.clone()],
            text,
            shape: Shape::Call,
            kind,
        }
    }

    /// The type of an operand, as far as its spelling and the declarations tell.
    fn kind(&self, operand: &str) -> Kind {
        let text = operand.to_uppercase();
        if text == "TRUE" || text == "FALSE" {
            return Kind::known("BOOL");
        }
        if text.starts_with('\'') {
            return Kind::known("STRING");
        }
        if text.starts_with('"') {
            return Kind::known("WSTRING");
        }
        if let Some(ty) = prefix(&text) {
            return match ty {
                "T" => Kind::known("TIME"),
                "LT" => Kind::known("LTIME"),
                "D" => Kind::known("DATE"),
                "LD" => Kind::known("LDATE"),
                base if base.chars().all(|c| c.is_ascii_digit()) => Kind::Integer,
                ty => Kind::known(ty),
            };
        }
        if text.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '+') {
            return if text.contains(['.', 'E']) {
                Kind::Real
            } else {
                Kind::Integer
            };
        }
        if let Some(ty) = (self.types)(&text) {
            return Kind::known(&ty);
        }
        if let Some(address) = text.strip_prefix('%') {
            return match address.chars().nth(1) {
                Some(size) if size == 'X' || size.is_ascii_digit() => Kind::known("BOOL"),
                _ => Kind::Unknown,
            };
        }
        let declared = |name: &str| (self.types)(name).map(|ty| ty.to_uppercase());
        if let Some((array, rest)) = text.split_once('[') {
            let element = declared(array.trim())
                .filter(|_| rest.find(']') == Some(rest.len() - 1))
                .and_then(|ty| ty.split_once("] OF ").map(|(_, of)| of.to_owned()));
            return element.map_or(Kind::Unknown, |ty| Kind::known(&ty));
        }
        match text.split_once('.') {
            None => Kind::Unknown,
            Some((_, bit)) if bit.chars().all(|c| c.is_ascii_digit()) => Kind::known("BOOL"),
            Some((block, output)) => declared(block)
                .and_then(|ty| StdFb::lookup(&ty))
                .and_then(|kind| kind.fields().iter().find(|field| field.name == output))
                .map_or(Kind::Unknown, |field| Kind::Known(field.ty.name())),
        }
    }
}

fn unknown(what: &str) -> String {
    format!(
        "the current result {what}, but its type is not known here: store it in a variable and \
         load it again"
    )
}

#[cfg(test)]
mod tests {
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
}
