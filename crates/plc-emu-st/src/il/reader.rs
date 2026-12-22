use std::collections::HashMap;

use crate::{
    Pos,
    builtins::StdFb,
    il::{
        INPUTS, Instruction, Op, Operand, Parameter, Result, When, binary, is_operator, start_of,
    },
    lexer::comment_end,
};

/// The source with blanks for its comments and pragmas, its lines where they were.
pub(super) fn without_comments(source: &str) -> Vec<char> {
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

pub(super) struct Reader<'a> {
    pub(super) chars: Vec<char>,
    pub(super) at: usize,
    pub(super) line: u32,
    /// The instruction each label stands before, by its name in upper case.
    pub(super) labels: HashMap<String, usize>,
    pub(super) types: &'a dyn Fn(&str) -> Option<String>,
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
    pub(super) fn instructions(&mut self, group: Option<u32>) -> Result<Vec<Instruction>> {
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
