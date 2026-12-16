//! Structured Text tokens to a syntax tree.

use std::collections::HashMap;

use crate::{
    Error, Pos,
    ast::{
        Arg, ArrayInit, BinOp, CaseLabel, Expr, Init, Instance, Pou, PouKind, Stmt, Task, TypeDecl,
        TypeRef, UnOp, Unit, VarBlock, VarClass, VarDecl,
    },
    il,
    lexer::{Tok, tokens},
    value::{Type, Value},
};

/// Words a name cannot be.
const RESERVED: [&str; 58] = [
    "PROGRAM",
    "END_PROGRAM",
    "FUNCTION",
    "END_FUNCTION",
    "FUNCTION_BLOCK",
    "END_FUNCTION_BLOCK",
    "VAR",
    "VAR_INPUT",
    "VAR_OUTPUT",
    "VAR_IN_OUT",
    "VAR_TEMP",
    "VAR_EXTERNAL",
    "VAR_GLOBAL",
    "VAR_ACCESS",
    "VAR_CONFIG",
    "END_VAR",
    "TYPE",
    "END_TYPE",
    "STRUCT",
    "END_STRUCT",
    "IF",
    "THEN",
    "ELSIF",
    "ELSE",
    "END_IF",
    "CASE",
    "OF",
    "END_CASE",
    "FOR",
    "TO",
    "BY",
    "DO",
    "END_FOR",
    "WHILE",
    "END_WHILE",
    "REPEAT",
    "UNTIL",
    "END_REPEAT",
    "EXIT",
    "CONTINUE",
    "RETURN",
    "AND",
    "OR",
    "XOR",
    "NOT",
    "MOD",
    "TRUE",
    "FALSE",
    "ARRAY",
    "AT",
    "CONSTANT",
    "RETAIN",
    "CONFIGURATION",
    "END_CONFIGURATION",
    "RESOURCE",
    "END_RESOURCE",
    "TASK",
    "WITH",
];

/// Words that end a list of statements.
const BLOCK_ENDS: [&str; 11] = [
    "END_PROGRAM",
    "END_FUNCTION_BLOCK",
    "END_FUNCTION",
    "END_IF",
    "ELSIF",
    "ELSE",
    "END_CASE",
    "END_FOR",
    "END_WHILE",
    "UNTIL",
    "END_REPEAT",
];

/// Reads a source file: its types, global variables, programs, function blocks, functions and
/// configuration. `file` names it in errors.
///
/// A file of statements alone, with or without `VAR` blocks before them, is a program named
/// after the file: the way some vendors keep a section of code, its variables declared
/// elsewhere.
pub fn parse(source: &str, file: &str) -> Result<Unit, Error> {
    let mut parser = Parser {
        toks: tokens(source, file)?,
        at: 0,
        file,
        lines: source.split('\n').collect(),
        in_case: 0,
    };
    parser.unit()
}

/// Reads one expression, such as a contact's variable in a ladder diagram.
pub fn parse_expr(source: &str, file: &str) -> Result<Expr, Error> {
    let mut parser = Parser {
        toks: tokens(source, file)?,
        at: 0,
        file,
        lines: source.split('\n').collect(),
        in_case: 0,
    };
    let expr = parser.expr()?;
    match parser.peek() {
        Tok::Eof => Ok(expr),
        other => Err(parser.error(format!(
            "unexpected {} after the expression",
            other.describe()
        ))),
    }
}

struct Parser<'a> {
    toks: Vec<(Tok, Pos)>,
    at: usize,
    file: &'a str,
    lines: Vec<&'a str>,
    /// How many `CASE` statements enclose the one being read: inside one, a statement may turn
    /// out to be the label of the next arm.
    in_case: u32,
}

impl Parser<'_> {
    fn peek(&self) -> &Tok {
        &self.toks[self.at].0
    }

    fn peek_at(&self, ahead: usize) -> &Tok {
        &self.toks[(self.at + ahead).min(self.toks.len() - 1)].0
    }

    fn pos(&self) -> Pos {
        self.toks[self.at].1
    }

    fn next(&mut self) -> Tok {
        let tok = self.toks[self.at].0.clone();
        if self.at + 1 < self.toks.len() {
            self.at += 1;
        }
        tok
    }

    fn error(&self, message: impl Into<String>) -> Error {
        Error::new(self.file, self.pos(), message)
    }

    fn is_word(&self, word: &str) -> bool {
        matches!(self.peek(), Tok::Word(w) if w == word)
    }

    fn eat_word(&mut self, word: &str) -> bool {
        let found = self.is_word(word);
        if found {
            self.next();
        }
        found
    }

    fn expect_word(&mut self, word: &str) -> Result<(), Error> {
        if self.eat_word(word) {
            Ok(())
        } else {
            Err(self.error(format!("expected {word}, found {}", self.peek().describe())))
        }
    }

    fn eat(&mut self, tok: &Tok) -> bool {
        let found = self.peek() == tok;
        if found {
            self.next();
        }
        found
    }

    fn expect(&mut self, tok: Tok) -> Result<(), Error> {
        if self.eat(&tok) {
            Ok(())
        } else {
            Err(self.error(format!(
                "expected {}, found {}",
                tok.describe(),
                self.peek().describe()
            )))
        }
    }

    /// A word as the source spells it: the lexer keeps the upper case only.
    fn label(&self, pos: Pos, upper: &str) -> String {
        let spelled: String = self
            .lines
            .get(pos.line as usize - 1)
            .map(|line| {
                line.chars()
                    .skip(pos.col as usize - 1)
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect()
            })
            .unwrap_or_default();
        if spelled.to_uppercase() == upper {
            spelled
        } else {
            upper.to_owned()
        }
    }

    /// A name: in upper case, as spelled, and where.
    fn name(&mut self) -> Result<(String, String, Pos), Error> {
        let pos = self.pos();
        match self.peek() {
            Tok::Word(word) if !RESERVED.contains(&word.as_str()) => {
                let word = word.clone();
                self.next();
                let label = self.label(pos, &word);
                Ok((word, label, pos))
            }
            other => Err(self.error(format!("expected a name, found {}", other.describe()))),
        }
    }

    fn unit(&mut self) -> Result<Unit, Error> {
        let mut unit = Unit {
            file: self.file.to_owned(),
            ..Unit::default()
        };
        loop {
            let word = match self.peek() {
                Tok::Eof => return Ok(unit),
                Tok::Semi => {
                    self.next();
                    continue;
                }
                Tok::Word(word) => word.clone(),
                _ => String::new(),
            };
            match word.as_str() {
                "PROGRAM" | "FUNCTION_BLOCK" | "FUNCTION" => {
                    let pou = self.pou(&mut unit)?;
                    unit.pous.push(pou);
                }
                "TYPE" => self.types(&mut unit)?,
                "VAR_GLOBAL" => {
                    let block = self.var_block()?;
                    unit.globals.push(block);
                }
                "CONFIGURATION" => self.configuration(&mut unit)?,
                "INTERFACE" | "METHOD" | "PROPERTY" | "CLASS" | "NAMESPACE" | "ACTION" => {
                    return Err(self.error(format!(
                        "{word} is not supported: programs, function blocks and functions are"
                    )));
                }
                _ => {
                    let pou = self.bare(&mut unit)?;
                    unit.pous.push(pou);
                }
            }
        }
    }

    /// Statements without a `PROGRAM` around them: a program named after the file.
    fn bare(&mut self, unit: &mut Unit) -> Result<Pou, Error> {
        let pos = self.pos();
        let stem = std::path::Path::new(self.file)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut label: String = stem
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '_' })
            .collect();
        if label.is_empty() || label.starts_with(|c: char| c.is_ascii_digit()) {
            label.insert_str(0, "PROGRAM_");
        }
        let mut blocks = self.var_blocks(unit)?;
        let body = self.body(unit, None, &mut blocks)?;
        match self.peek() {
            Tok::Eof => {}
            other => return Err(self.error(format!("unexpected {}", other.describe()))),
        }
        Ok(Pou {
            kind: PouKind::Program,
            name: label.to_uppercase(),
            label,
            ret: None,
            blocks,
            body,
            pos,
        })
    }

    fn pou(&mut self, unit: &mut Unit) -> Result<Pou, Error> {
        let pos = self.pos();
        let (kind, end) = match self.next() {
            Tok::Word(word) if word == "PROGRAM" => (PouKind::Program, "END_PROGRAM"),
            Tok::Word(word) if word == "FUNCTION_BLOCK" => {
                (PouKind::FunctionBlock, "END_FUNCTION_BLOCK")
            }
            _ => (PouKind::Function, "END_FUNCTION"),
        };
        let (name, label, _) = self.name()?;
        if self.is_word("EXTENDS") || self.is_word("IMPLEMENTS") {
            return Err(self.error("EXTENDS and IMPLEMENTS are not supported"));
        }
        let ret = if kind == PouKind::Function {
            self.expect(Tok::Colon)?;
            Some(self.type_ref()?)
        } else {
            None
        };
        self.eat(&Tok::Semi);
        let mut blocks = self.var_blocks(unit)?;
        // Siemens SCL puts BEGIN between the variables and the statements.
        self.eat_word("BEGIN");
        let result = ret.as_ref().map(|ty| (name.as_str(), ty));
        let body = self.body(unit, result, &mut blocks)?;
        self.expect_word(end)?;
        self.eat(&Tok::Semi);
        Ok(Pou {
            kind,
            name,
            label,
            ret,
            blocks,
            body,
            pos,
        })
    }

    /// The statements of a program, function block or function, which may be in IL; `result` is
    /// the name of a function and the type of its result.
    fn body(
        &mut self,
        unit: &Unit,
        result: Option<(&str, &TypeRef)>,
        blocks: &mut Vec<VarBlock>,
    ) -> Result<Vec<Stmt>, Error> {
        // `LD x` begins no statement of ST, and `label: LD x` no declaration out of its place.
        let mut ahead = 0;
        while matches!(
            (self.peek_at(ahead), self.peek_at(ahead + 1)),
            (Tok::Word(_), Tok::Colon)
        ) {
            ahead += 2;
        }
        let is_il = match (self.peek_at(ahead), self.peek_at(ahead + 1)) {
            (Tok::Word(_), Tok::LParen) => ahead > 0,
            (Tok::Word(word), next) => {
                il::is_operator(word)
                    && !matches!(next, Tok::Assign | Tok::Dot | Tok::LBracket | Tok::Semi)
            }
            _ => false,
        };
        if !is_il {
            return self.stmts();
        }
        let from = self.at;
        let start = self.pos();
        while !matches!(self.peek(), Tok::Eof)
            && !matches!(self.peek(), Tok::Word(word) if BLOCK_ENDS.contains(&word.as_str()))
        {
            self.next();
        }
        let end = self.pos();
        let lines = self.lines[start.line as usize - 1..end.line as usize].iter();
        let mut source: Vec<String> = lines.map(|line| (*line).to_owned()).collect();
        if !matches!(self.peek(), Tok::Eof)
            && let Some(last) = source.last_mut()
        {
            *last = last.chars().take(end.col as usize - 1).collect();
        }
        source[0] = source[0].chars().skip(start.col as usize - 1).collect();

        let types = |name: &str| {
            let variable = blocks.iter().chain(&unit.globals).find_map(|block| {
                let found = block.vars.iter().find(|var| var.name == name);
                found.map(|var| &var.ty)
            });
            let own = || result.filter(|(own, _)| *own == name).map(|(_, ty)| ty);
            let function = || {
                let found = unit.pous.iter().find(|pou| pou.name == name);
                found.and_then(|pou| pou.ret.as_ref())
            };
            match variable.or_else(own).or_else(function)? {
                TypeRef::Named(ty, _) => Some(ty.clone()),
                TypeRef::Array(_, of) => match &**of {
                    TypeRef::Named(ty, _) => Some(format!("ARRAY [] OF {ty}")),
                    TypeRef::Array(..) => None,
                },
            }
        };
        let first = start.line - 1;
        let converted = il::to_st(&source.join("\n"), self.file, "", il::Exit::Program, &types)
            .map_err(|e| self.moved(e, |line| first + line))?;
        let mut text = String::from("VAR\n");
        for (name, ty) in &converted.hidden {
            text.push_str(&format!("{name} : {ty};\n"));
        }
        text.push_str("END_VAR\n");
        let head = converted.hidden.len() + 2;
        text.push_str(&converted.text());
        // Every statement is a line of its own, at the place of its instruction. A word in it is
        // where the instructions up to that one have it last, and what is not a word is where
        // the word before it is.
        let place = |line: u32| {
            let at = (line as usize).saturating_sub(head + 1);
            first + converted.statements.get(at).map_or(1, |(line, _)| *line)
        };
        let mut words: HashMap<&str, Vec<Pos>> = HashMap::new();
        for (tok, pos) in &self.toks[from..self.at] {
            if let Tok::Word(word) = tok {
                words.entry(word).or_default().push(*pos);
            }
        }
        let mut toks = tokens(&text, self.file).map_err(|e| self.moved(e, place))?;
        let mut last = (0, Pos::default());
        for (tok, pos) in &mut toks {
            let line = place(pos.line);
            let word = match tok {
                Tok::Word(word) => words.get(word.as_str()),
                _ => None,
            };
            let before = word.and_then(|all| {
                let until = all.partition_point(|at| at.line <= line);
                all[..until].last()
            });
            if let Some(found) = before {
                last = (pos.line, *found);
            } else if last.0 != pos.line {
                last = (pos.line, Pos { line, col: 1 });
            }
            *pos = last.1;
        }
        let mut inner = Parser {
            toks,
            at: 0,
            file: self.file,
            lines: Vec::new(),
            in_case: 0,
        };
        blocks.push(inner.var_block()?);
        let body = inner.stmts()?;
        match inner.peek() {
            Tok::Eof => Ok(body),
            other => Err(inner.error(format!("unexpected {}", other.describe()))),
        }
    }

    /// `error` with its line where `place` puts it.
    fn moved(&self, error: Error, place: impl Fn(u32) -> u32) -> Error {
        let line = place(error.pos.line);
        Error::new(self.file, Pos { line, col: 1 }, error.message)
    }

    /// The `VAR` blocks at the head of a program; its `VAR_GLOBAL` ones go to the unit.
    fn var_blocks(&mut self, unit: &mut Unit) -> Result<Vec<VarBlock>, Error> {
        let mut blocks = Vec::new();
        while let Tok::Word(word) = self.peek() {
            if !word.starts_with("VAR") || !RESERVED.contains(&word.as_str()) {
                break;
            }
            let block = self.var_block()?;
            if block.class == VarClass::Global {
                unit.globals.push(block);
            } else {
                blocks.push(block);
            }
        }
        Ok(blocks)
    }

    fn var_block(&mut self) -> Result<VarBlock, Error> {
        let class = match self.next() {
            Tok::Word(word) => match word.as_str() {
                "VAR" => VarClass::Local,
                "VAR_INPUT" => VarClass::Input,
                "VAR_OUTPUT" => VarClass::Output,
                "VAR_IN_OUT" => VarClass::InOut,
                "VAR_TEMP" => VarClass::Temp,
                "VAR_EXTERNAL" => VarClass::External,
                "VAR_GLOBAL" => VarClass::Global,
                other => return Err(self.error(format!("{other} blocks are not supported"))),
            },
            other => return Err(self.error(format!("expected VAR, found {}", other.describe()))),
        };
        let (mut constant, mut retain) = (false, false);
        loop {
            if self.eat_word("CONSTANT") {
                constant = true;
            } else if self.eat_word("RETAIN") || self.eat_word("PERSISTENT") {
                retain = true;
            } else if !self.eat_word("NON_RETAIN") {
                break;
            }
        }
        let mut vars = Vec::new();
        while !self.eat_word("END_VAR") {
            if matches!(self.peek(), Tok::Eof) {
                return Err(self.error("END_VAR is missing"));
            }
            vars.extend(self.var_decls()?);
        }
        Ok(VarBlock {
            class,
            constant,
            retain,
            vars,
        })
    }

    /// `a, b : INT := 5;` or `c AT %MW10 : INT;`
    fn var_decls(&mut self) -> Result<Vec<VarDecl>, Error> {
        let mut names = vec![self.name()?];
        while self.eat(&Tok::Comma) {
            names.push(self.name()?);
        }
        let at = if self.eat_word("AT") {
            match self.next() {
                Tok::Direct(direct) => Some(direct),
                other => {
                    return Err(self.error(format!(
                        "AT takes a direct address such as %MW100, not {}",
                        other.describe()
                    )));
                }
            }
        } else {
            None
        };
        if at.is_some() && names.len() > 1 {
            return Err(self.error("one address cannot hold several variables"));
        }
        self.expect(Tok::Colon)?;
        let ty = self.type_ref()?;
        // The edge qualifiers of counter inputs.
        let _ = self.eat_word("R_EDGE") || self.eat_word("F_EDGE");
        let init = if self.eat(&Tok::Assign) {
            Some(self.init()?)
        } else {
            None
        };
        self.expect(Tok::Semi)?;
        Ok(names
            .into_iter()
            .map(|(name, label, pos)| VarDecl {
                name,
                label,
                ty: ty.clone(),
                init: init.clone(),
                at,
                pos,
            })
            .collect())
    }

    fn type_ref(&mut self) -> Result<TypeRef, Error> {
        if self.eat_word("ARRAY") {
            self.expect(Tok::LBracket)?;
            let mut dims = Vec::new();
            loop {
                let low = self.expr()?;
                self.expect(Tok::DotDot)?;
                dims.push((low, self.expr()?));
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            self.expect(Tok::RBracket)?;
            self.expect_word("OF")?;
            return Ok(TypeRef::Array(dims, Box::new(self.type_ref()?)));
        }
        if self.is_word("POINTER") || self.is_word("REFERENCE") || self.is_word("REF_TO") {
            return Err(self.error("pointers and references are not supported"));
        }
        let (name, _, pos) = self.name()?;
        // STRING[80] and STRING(80) say a length, INT(0..100) a range: neither changes the type.
        if self.eat(&Tok::LBracket) {
            self.expr()?;
            self.expect(Tok::RBracket)?;
        } else if self.eat(&Tok::LParen) {
            self.expr()?;
            if self.eat(&Tok::DotDot) {
                self.expr()?;
            }
            self.expect(Tok::RParen)?;
        }
        Ok(TypeRef::Named(name, pos))
    }

    fn init(&mut self) -> Result<Init, Error> {
        if self.eat(&Tok::LBracket) {
            return Ok(Init::Array(self.array_items(&Tok::RBracket)?));
        }
        let fields = matches!(self.peek(), Tok::LParen)
            && matches!(self.peek_at(1), Tok::Word(_))
            && matches!(self.peek_at(2), Tok::Assign);
        if fields {
            self.next();
            let mut fields = Vec::new();
            loop {
                let (name, _, pos) = self.name()?;
                self.expect(Tok::Assign)?;
                fields.push((name, self.init()?, pos));
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            self.expect(Tok::RParen)?;
            return Ok(Init::Struct(fields));
        }
        Ok(Init::Value(self.expr()?))
    }

    fn array_items(&mut self, close: &Tok) -> Result<Vec<ArrayInit>, Error> {
        let mut items = Vec::new();
        if self.eat(close) {
            return Ok(items);
        }
        loop {
            // 3(0): the items in the brackets, three times over.
            if let (Tok::Int(count), Tok::LParen) = (self.peek(), self.peek_at(1)) {
                let count = Expr::Lit(Value::Int(*count), self.pos());
                self.next();
                self.next();
                items.push(ArrayInit::Repeat(count, self.array_items(&Tok::RParen)?));
            } else {
                items.push(ArrayInit::One(self.init()?));
            }
            if self.eat(close) {
                return Ok(items);
            }
            self.expect(Tok::Comma)?;
        }
    }

    fn types(&mut self, unit: &mut Unit) -> Result<(), Error> {
        self.next();
        while !self.eat_word("END_TYPE") {
            let (name, _, pos) = self.name()?;
            self.expect(Tok::Colon)?;
            if self.eat_word("STRUCT") {
                let mut fields = Vec::new();
                while !self.eat_word("END_STRUCT") {
                    if matches!(self.peek(), Tok::Eof) {
                        return Err(self.error("END_STRUCT is missing"));
                    }
                    fields.extend(self.var_decls()?);
                }
                unit.types.push(TypeDecl::Struct { name, fields, pos });
            } else if self.eat(&Tok::LParen) {
                let mut values = Vec::new();
                loop {
                    let (value, _, _) = self.name()?;
                    let number = if self.eat(&Tok::Assign) {
                        Some(self.expr()?)
                    } else {
                        None
                    };
                    values.push((value, number));
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(Tok::RParen)?;
                // A base type and a default may follow; neither changes anything here.
                if matches!(self.peek(), Tok::Word(_)) && !self.is_word("END_TYPE") {
                    self.next();
                }
                if self.eat(&Tok::Assign) {
                    self.expr()?;
                }
                unit.types.push(TypeDecl::Enum { name, values, pos });
            } else {
                let ty = self.type_ref()?;
                if self.eat(&Tok::Assign) {
                    self.init()?;
                }
                unit.types.push(TypeDecl::Alias { name, ty, pos });
            }
            self.eat(&Tok::Semi);
        }
        self.eat(&Tok::Semi);
        Ok(())
    }

    /// `CONFIGURATION`: its global variables, its tasks and the programs they run. Resources
    /// only group them.
    fn configuration(&mut self, unit: &mut Unit) -> Result<(), Error> {
        self.next();
        self.name()?;
        loop {
            let word = match self.peek() {
                Tok::Semi => {
                    self.next();
                    continue;
                }
                Tok::Word(word) => word.clone(),
                other => {
                    return Err(self.error(format!(
                        "unexpected {} in a CONFIGURATION",
                        other.describe()
                    )));
                }
            };
            match word.as_str() {
                "END_CONFIGURATION" => {
                    self.next();
                    return Ok(());
                }
                "VAR_GLOBAL" => {
                    let block = self.var_block()?;
                    unit.globals.push(block);
                }
                "VAR_ACCESS" | "VAR_CONFIG" => {
                    while !self.eat_word("END_VAR") {
                        if matches!(self.next(), Tok::Eof) {
                            return Err(self.error("END_VAR is missing"));
                        }
                    }
                }
                "RESOURCE" => {
                    self.next();
                    self.name()?;
                    if self.eat_word("ON") {
                        self.name()?;
                    }
                }
                "END_RESOURCE" => {
                    self.next();
                }
                "TASK" => {
                    self.next();
                    let (name, _, _) = self.name()?;
                    let mut interval_ms = None;
                    let mut priority = None;
                    let mut single = None;
                    if self.eat(&Tok::LParen) {
                        loop {
                            let (key, _, _) = self.name()?;
                            self.expect(Tok::Assign)?;
                            match (key.as_str(), self.peek()) {
                                ("INTERVAL", Tok::Time(ms)) => {
                                    interval_ms = Some(*ms);
                                    self.next();
                                }
                                ("PRIORITY", Tok::Int(value)) => {
                                    priority = Some(*value);
                                    self.next();
                                }
                                ("SINGLE", _) => single = Some(self.expr()?),
                                _ => {
                                    self.expr()?;
                                }
                            }
                            if !self.eat(&Tok::Comma) {
                                break;
                            }
                        }
                        self.expect(Tok::RParen)?;
                    }
                    self.expect(Tok::Semi)?;
                    unit.tasks.push(Task {
                        name,
                        interval_ms,
                        priority,
                        single,
                    });
                }
                "PROGRAM" => {
                    self.next();
                    let (_, label, pos) = self.name()?;
                    let task = if self.eat_word("WITH") {
                        Some(self.name()?.0)
                    } else {
                        None
                    };
                    self.expect(Tok::Colon)?;
                    let (program, _, _) = self.name()?;
                    // What the instance's parameters are wired to is not the emulator's business.
                    if self.eat(&Tok::LParen) {
                        let mut depth = 1;
                        while depth > 0 {
                            match self.next() {
                                Tok::LParen => depth += 1,
                                Tok::RParen => depth -= 1,
                                Tok::Eof => return Err(self.error(") is missing")),
                                _ => {}
                            }
                        }
                    }
                    self.expect(Tok::Semi)?;
                    unit.instances.push(Instance {
                        name: label,
                        task,
                        program,
                        pos,
                    });
                }
                other => return Err(self.error(format!("unexpected {other} in a CONFIGURATION"))),
            }
        }
    }

    fn stmts(&mut self) -> Result<Vec<Stmt>, Error> {
        let mut out = Vec::new();
        loop {
            match self.peek() {
                Tok::Eof => break,
                Tok::Semi => {
                    self.next();
                    continue;
                }
                Tok::Word(word) if BLOCK_ENDS.contains(&word.as_str()) => break,
                _ => {}
            }
            if self.in_case > 0 && self.label_ahead() {
                break;
            }
            out.push(self.stmt()?);
        }
        Ok(out)
    }

    /// Whether what follows is the label of a `CASE` arm, not a statement: a `:` comes before
    /// any `:=` or `;`.
    fn label_ahead(&self) -> bool {
        const STATEMENTS: [&str; 8] = [
            "IF", "CASE", "FOR", "WHILE", "REPEAT", "EXIT", "CONTINUE", "RETURN",
        ];
        if matches!(self.peek(), Tok::Word(word) if STATEMENTS.contains(&word.as_str())) {
            return false;
        }
        let mut depth = 0;
        for (tok, _) in &self.toks[self.at..] {
            match tok {
                Tok::LParen | Tok::LBracket => depth += 1,
                Tok::RParen | Tok::RBracket => depth -= 1,
                Tok::Colon if depth == 0 => return true,
                Tok::Assign | Tok::Semi | Tok::Eof if depth == 0 => return false,
                _ => {}
            }
        }
        false
    }

    fn stmt(&mut self) -> Result<Stmt, Error> {
        let pos = self.pos();
        let word = match self.peek() {
            Tok::Word(word) => word.clone(),
            _ => String::new(),
        };
        match word.as_str() {
            "IF" => {
                self.next();
                let mut arms = Vec::new();
                let mut otherwise = Vec::new();
                loop {
                    let condition = self.expr()?;
                    self.expect_word("THEN")?;
                    arms.push((condition, self.stmts()?));
                    if self.eat_word("ELSIF") {
                        continue;
                    }
                    if self.eat_word("ELSE") {
                        otherwise = self.stmts()?;
                    }
                    self.expect_word("END_IF")?;
                    break;
                }
                self.eat(&Tok::Semi);
                Ok(Stmt::If(arms, otherwise))
            }
            "CASE" => {
                self.next();
                let selector = self.expr()?;
                self.expect_word("OF")?;
                self.in_case += 1;
                let mut arms = Vec::new();
                let mut otherwise = Vec::new();
                loop {
                    if self.eat_word("END_CASE") {
                        break;
                    }
                    if self.eat_word("ELSE") {
                        self.eat(&Tok::Colon);
                        otherwise = self.stmts()?;
                        self.expect_word("END_CASE")?;
                        break;
                    }
                    let mut labels = Vec::new();
                    loop {
                        let low = self.expr()?;
                        labels.push(if self.eat(&Tok::DotDot) {
                            CaseLabel::Range(low, self.expr()?)
                        } else {
                            CaseLabel::One(low)
                        });
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                    self.expect(Tok::Colon)?;
                    arms.push((labels, self.stmts()?));
                }
                self.in_case -= 1;
                self.eat(&Tok::Semi);
                Ok(Stmt::Case(selector, arms, otherwise, pos))
            }
            "FOR" => {
                self.next();
                let var = self.postfix()?;
                self.expect(Tok::Assign)?;
                let from = self.expr()?;
                self.expect_word("TO")?;
                let to = self.expr()?;
                let by = if self.eat_word("BY") {
                    Some(self.expr()?)
                } else {
                    None
                };
                self.expect_word("DO")?;
                let body = self.stmts()?;
                self.expect_word("END_FOR")?;
                self.eat(&Tok::Semi);
                Ok(Stmt::For {
                    var,
                    from,
                    to,
                    by,
                    body,
                    pos,
                })
            }
            "WHILE" => {
                self.next();
                let condition = self.expr()?;
                self.expect_word("DO")?;
                let body = self.stmts()?;
                self.expect_word("END_WHILE")?;
                self.eat(&Tok::Semi);
                Ok(Stmt::While(condition, body, pos))
            }
            "REPEAT" => {
                self.next();
                let body = self.stmts()?;
                self.expect_word("UNTIL")?;
                let condition = self.expr()?;
                self.eat(&Tok::Semi);
                self.expect_word("END_REPEAT")?;
                self.eat(&Tok::Semi);
                Ok(Stmt::Repeat(body, condition, pos))
            }
            "EXIT" | "CONTINUE" | "RETURN" => {
                self.next();
                self.expect(Tok::Semi)?;
                Ok(match word.as_str() {
                    "EXIT" => Stmt::Exit(pos),
                    "CONTINUE" => Stmt::Continue(pos),
                    _ => Stmt::Return(pos),
                })
            }
            _ => {
                let target = self.postfix()?;
                if self.eat(&Tok::Assign) {
                    let value = self.expr()?;
                    self.expect(Tok::Semi)?;
                    return Ok(Stmt::Assign(target, value, pos));
                }
                if matches!(target, Expr::Call(..)) {
                    self.expect(Tok::Semi)?;
                    return Ok(Stmt::Call(target, pos));
                }
                Err(self.error(format!(
                    "expected := or a call, found {}",
                    self.peek().describe()
                )))
            }
        }
    }

    fn expr(&mut self) -> Result<Expr, Error> {
        self.binary(0)
    }

    /// The operator at the head, if it binds at `level`: `OR` loosest, `*` tightest.
    fn operator(&self, level: usize) -> Option<BinOp> {
        let word = match self.peek() {
            Tok::Word(word) => word.as_str(),
            _ => "",
        };
        Some(match (level, self.peek(), word) {
            (0, _, "OR") => BinOp::Or,
            (1, _, "XOR") => BinOp::Xor,
            (2, _, "AND") | (2, Tok::Amp, _) => BinOp::And,
            (3, Tok::Eq, _) => BinOp::Eq,
            (3, Tok::Ne, _) => BinOp::Ne,
            (4, Tok::Lt, _) => BinOp::Lt,
            (4, Tok::Le, _) => BinOp::Le,
            (4, Tok::Gt, _) => BinOp::Gt,
            (4, Tok::Ge, _) => BinOp::Ge,
            (5, Tok::Plus, _) => BinOp::Add,
            (5, Tok::Minus, _) => BinOp::Sub,
            (6, Tok::Star, _) => BinOp::Mul,
            (6, Tok::Slash, _) => BinOp::Div,
            (6, _, "MOD") => BinOp::Mod,
            _ => return None,
        })
    }

    fn binary(&mut self, level: usize) -> Result<Expr, Error> {
        if level > 6 {
            return self.unary();
        }
        let mut left = self.binary(level + 1)?;
        while let Some(op) = self.operator(level) {
            let pos = self.pos();
            self.next();
            let right = self.binary(level + 1)?;
            left = Expr::Binary(op, Box::new(left), Box::new(right), pos);
        }
        Ok(left)
    }

    fn negated(operand: Expr, pos: Pos) -> Expr {
        match operand {
            Expr::Lit(Value::Int(n), _) => Expr::Lit(Value::Int(n.wrapping_neg()), pos),
            Expr::Lit(Value::Real(x), _) => Expr::Lit(Value::Real(-x), pos),
            Expr::Lit(Value::Time(ms), _) => Expr::Lit(Value::Time(ms.wrapping_neg()), pos),
            other => Expr::Unary(UnOp::Neg, Box::new(other), pos),
        }
    }

    fn unary(&mut self) -> Result<Expr, Error> {
        let pos = self.pos();
        if self.eat(&Tok::Minus) {
            return Ok(Self::negated(self.unary()?, pos));
        }
        if self.eat(&Tok::Plus) {
            return self.unary();
        }
        if self.eat_word("NOT") {
            return Ok(Expr::Unary(UnOp::Not, Box::new(self.unary()?), pos));
        }
        // ** binds tighter than a sign: -2 ** 2 is -4.
        let mut base = self.postfix()?;
        while matches!(self.peek(), Tok::Power) {
            let pos = self.pos();
            self.next();
            let sign = self.pos();
            let exponent = if self.eat(&Tok::Minus) {
                Self::negated(self.postfix()?, sign)
            } else {
                self.postfix()?
            };
            base = Expr::Binary(BinOp::Pow, Box::new(base), Box::new(exponent), pos);
        }
        Ok(base)
    }

    fn postfix(&mut self) -> Result<Expr, Error> {
        let mut expr = self.primary()?;
        loop {
            let pos = self.pos();
            match self.peek() {
                Tok::Dot => {
                    self.next();
                    expr = match self.next() {
                        Tok::Word(name) => Expr::Member(Box::new(expr), name, pos),
                        Tok::Int(bit) if (0..64).contains(&bit) => {
                            Expr::Bit(Box::new(expr), bit as u8, pos)
                        }
                        other => {
                            return Err(Error::new(
                                self.file,
                                pos,
                                format!(
                                    "expected a member or a bit number after the dot, found {}",
                                    other.describe()
                                ),
                            ));
                        }
                    };
                }
                Tok::LBracket => {
                    self.next();
                    let mut indices = vec![self.expr()?];
                    while self.eat(&Tok::Comma) {
                        indices.push(self.expr()?);
                    }
                    self.expect(Tok::RBracket)?;
                    expr = Expr::Index(Box::new(expr), indices, pos);
                }
                Tok::LParen
                    if matches!(expr, Expr::Name(..) | Expr::Member(..) | Expr::Index(..)) =>
                {
                    self.next();
                    expr = Expr::Call(Box::new(expr), self.args()?, pos);
                }
                _ => return Ok(expr),
            }
        }
    }

    fn args(&mut self) -> Result<Vec<Arg>, Error> {
        let mut args = Vec::new();
        if self.eat(&Tok::RParen) {
            return Ok(args);
        }
        loop {
            let pos = self.pos();
            let named = matches!(self.peek(), Tok::Word(_))
                && matches!(self.peek_at(1), Tok::Assign | Tok::Arrow);
            if named {
                let name = match self.next() {
                    Tok::Word(name) => name,
                    _ => String::new(),
                };
                let output = matches!(self.next(), Tok::Arrow);
                // An output may be left unconnected: Q => , or Q => )
                let value = if output && matches!(self.peek(), Tok::Comma | Tok::RParen) {
                    None
                } else {
                    Some(self.expr()?)
                };
                args.push(Arg {
                    name: Some(name),
                    output,
                    value,
                    pos,
                });
            } else {
                args.push(Arg {
                    name: None,
                    output: false,
                    value: Some(self.expr()?),
                    pos,
                });
            }
            if self.eat(&Tok::RParen) {
                return Ok(args);
            }
            self.expect(Tok::Comma)?;
        }
    }

    fn primary(&mut self) -> Result<Expr, Error> {
        let pos = self.pos();
        let found = |tok: &Tok| {
            Error::new(
                self.file,
                pos,
                format!("expected a value, found {}", tok.describe()),
            )
        };
        match self.next() {
            Tok::Int(n) => Ok(Expr::Lit(Value::Int(n), pos)),
            Tok::Real(x) => Ok(Expr::Lit(Value::Real(x), pos)),
            Tok::Str(s) => Ok(Expr::Lit(Value::Str(s), pos)),
            Tok::Time(ms) => Ok(Expr::Lit(Value::Time(ms), pos)),
            Tok::Date(value) => Ok(Expr::Lit(value, pos)),
            Tok::Direct(direct) => Ok(Expr::Direct(direct, pos)),
            Tok::Typed(name) if Type::elementary(&name).is_none() => match self.next() {
                Tok::Word(value) => Ok(Expr::EnumValue(name, value, pos)),
                other => Err(found(&other)),
            },
            Tok::Typed(name) => {
                let negative = self.eat(&Tok::Minus);
                let value = match self.next() {
                    Tok::Int(n) => Value::Int(if negative { n.wrapping_neg() } else { n }),
                    Tok::Real(x) => Value::Real(if negative { -x } else { x }),
                    Tok::Str(s) => Value::Str(s),
                    Tok::Word(word) if word == "TRUE" => Value::Bool(true),
                    Tok::Word(word) if word == "FALSE" => Value::Bool(false),
                    other => return Err(found(&other)),
                };
                let ty = Type::elementary(&name)
                    .ok_or_else(|| Error::new(self.file, pos, format!("{name} is not a type")))?;
                let value = ty
                    .coerce(value)
                    .map_err(|message| Error::new(self.file, pos, message))?;
                Ok(Expr::Lit(value, pos))
            }
            Tok::LParen => {
                let inner = self.expr()?;
                self.expect(Tok::RParen)?;
                Ok(inner)
            }
            Tok::Word(word) => match word.as_str() {
                "TRUE" => Ok(Expr::Lit(Value::Bool(true), pos)),
                "FALSE" => Ok(Expr::Lit(Value::Bool(false), pos)),
                // The operators written as functions: AND(a, b, c).
                "AND" | "OR" | "XOR" | "MOD" if matches!(self.peek(), Tok::LParen) => {
                    Ok(Expr::Name(word, pos))
                }
                reserved if RESERVED.contains(&reserved) => Err(found(&Tok::Word(word))),
                _ => Ok(Expr::Name(word, pos)),
            },
            other => Err(found(&other)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(source: &str) -> Vec<Stmt> {
        let unit = parse(&format!("PROGRAM P\n{source}\nEND_PROGRAM"), "t.st").unwrap();
        unit.pous.into_iter().next().unwrap().body
    }

    fn shape(expr: &Expr) -> String {
        match expr {
            Expr::Lit(value, _) => value.to_string(),
            Expr::Name(name, _) => name.clone(),
            Expr::Direct(direct, _) => direct.to_string(),
            Expr::Member(base, name, _) => format!("{}.{name}", shape(base)),
            Expr::EnumValue(ty, value, _) => format!("{ty}#{value}"),
            Expr::Bit(base, bit, _) => format!("{}.{bit}", shape(base)),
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
        assert_eq!(expr("-2 ** 2"), "(-(2 ** 2))");
        assert_eq!(expr("2 ** -1"), "(2 ** -1)");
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
        assert_eq!(expr("INT#-5 + REAL#2 + BOOL#1"), "((-5 + 2) + TRUE)");
        assert_eq!(expr("T#1s500ms"), "T#1500ms");
        assert!(parse_expr("a +", "t.st").is_err());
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
        assert_eq!(
            vars[0].at.map(|at| at.to_string()).as_deref(),
            Some("%MW100")
        );
        let Some(Init::Array(items)) = &vars[1].init else {
            panic!()
        };
        assert_eq!(items.len(), 4);
        assert!(matches!(&vars[2].init, Some(Init::Struct(fields)) if fields.len() == 2));
        assert_eq!(main.blocks[1].class, VarClass::External);
        assert_eq!(
            unit.tasks,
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
        assert_eq!(unit.instances[0].name, "inst0");
        assert_eq!(unit.instances[0].program, "MAIN");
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
        assert!(parse("FUNCTION_BLOCK A EXTENDS B END_FUNCTION_BLOCK", "p.st").is_err());
        assert!(
            parse(
                "PROGRAM P VAR p : POINTER TO INT; END_VAR END_PROGRAM",
                "p.st"
            )
            .is_err()
        );
    }
}
