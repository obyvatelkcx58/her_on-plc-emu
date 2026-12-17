//! Structured Text tokens to a syntax tree.

use std::collections::HashMap;

use crate::{
    Error, Pos,
    ast::{
        Access, AccessPath, Arg, ArrayInit, At, BinOp, CaseLabel, Edge, Expr, Init, Instance,
        Language, Named, Pou, PouKind, Resource, Scope, Setting, Side, Source, Stmt, Task,
        TypeDecl, TypeKind, TypeRef, UnOp, Unit, VarBlock, VarClass, VarDecl,
    },
    chart::{self, Chart},
    il,
    lexer::{Tok, tokens},
    names::{self, Names},
    value::{self, Type, Value},
};

/// Words a name cannot be. Those of the third edition of the standard are not among them: `class`
/// or `final` may well be a variable of an older program, so they count where they can mean
/// nothing else.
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

/// Whether `text` can be the name of a variable: one word, and not one of the language's own.
pub fn is_name(text: &str) -> bool {
    let is_word = |word: &str| text.to_uppercase() == word && !RESERVED.contains(&word);
    match tokens(text, "").as_deref() {
        Ok([(Tok::Word(word), _), (Tok::Eof, _)]) => is_word(word),
        _ => false,
    }
}

/// Words that end a list of statements.
const BLOCK_ENDS: [&str; 18] = [
    "END_PROGRAM",
    "END_FUNCTION_BLOCK",
    "END_FUNCTION",
    "END_METHOD",
    "END_PROPERTY",
    "END_STEP",
    "END_TRANSITION",
    "END_ACTION",
    "END_CLASS",
    "END_NAMESPACE",
    "END_IF",
    "ELSIF",
    "ELSE",
    "END_CASE",
    "END_FOR",
    "END_WHILE",
    "UNTIL",
    "END_REPEAT",
];

/// Words that begin a method, a side of a property or an action.
const MEMBERS: [&str; 5] = [
    "METHOD",
    "PROPERTY_GET",
    "PROPERTY_SET",
    "PROPERTY",
    "ACTION",
];

/// Reads a source file: its types, global variables, programs, function blocks, functions,
/// classes, interfaces and configuration. `file` names it in errors.
///
/// A file of statements alone, with or without `VAR` blocks before them, is a program named
/// after the file: the way some vendors keep a section of code, its variables declared
/// elsewhere.
pub fn parse(source: &str, file: &str) -> Result<Unit, Error> {
    Parser::new(source, file)?.unit()
}

/// Reads one expression, such as a contact's variable in a ladder diagram.
pub fn parse_expr(source: &str, file: &str) -> Result<Expr, Error> {
    let mut parser = Parser::new(source, file)?;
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
    /// The namespace being read, and those it uses.
    scope: Scope,
    /// The conditions of the `ASSERT`s read, as the source writes them.
    asserts: Vec<(Pos, String)>,
}

impl<'a> Parser<'a> {
    fn new(source: &'a str, file: &'a str) -> Result<Parser<'a>, Error> {
        Ok(Parser {
            toks: tokens(source, file)?,
            at: 0,
            file,
            lines: source.split('\n').collect(),
            in_case: 0,
            scope: Scope::default(),
            asserts: Vec::new(),
        })
    }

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

    /// Whether the number that comes next gives its base, `16#FF`, and so its bits; or may do, in
    /// instructions of IL, whose text is not at hand.
    fn in_a_base(&self) -> bool {
        let pos = self.pos();
        let line = (pos.line as usize).checked_sub(1);
        let Some(line) = line.and_then(|at| self.lines.get(at)) else {
            return true;
        };
        { line.chars().skip(pos.col as usize - 1) }
            .find(|c| !c.is_ascii_digit())
            .is_some_and(|c| c == '#')
    }

    /// Whether `word` is here with a name after it: a keyword, not a variable of that name.
    fn is_clause(&self, word: &str) -> bool {
        self.is_word(word)
            && matches!(self.peek_at(1), Tok::Word(next) if !RESERVED.contains(&next.as_str()))
    }

    fn eat_clause(&mut self, word: &str) -> bool {
        let found = self.is_clause(word);
        if found {
            self.next();
        }
        found
    }

    /// A name with those of its namespaces before it, `PLANT.PUMPS.MOTOR`, and where it is.
    fn full_name(&mut self) -> Result<Named, Error> {
        let (mut name, _, pos) = self.name()?;
        while matches!((self.peek(), self.peek_at(1)), (Tok::Dot, Tok::Word(_))) {
            self.next();
            name.push('.');
            name.push_str(&self.name()?.0);
        }
        Ok((name, pos))
    }

    fn full_names(&mut self) -> Result<Vec<Named>, Error> {
        let mut names = vec![self.full_name()?];
        while self.eat(&Tok::Comma) {
            names.push(self.full_name()?);
        }
        Ok(names)
    }

    /// `name` as a name of the namespace being read.
    fn in_namespace(&self, name: &str) -> String {
        match self.scope.namespace.as_str() {
            "" => name.to_owned(),
            namespace => format!("{namespace}.{name}"),
        }
    }

    fn unit(&mut self) -> Result<Unit, Error> {
        let mut unit = Unit {
            file: self.file.to_owned(),
            ..Unit::default()
        };
        loop {
            if self.element(&mut unit)? {
                continue;
            }
            let word = match self.peek() {
                Tok::Eof => {
                    unit.asserts = std::mem::take(&mut self.asserts);
                    return Ok(unit);
                }
                Tok::Word(word) => word.clone(),
                _ => String::new(),
            };
            match word.as_str() {
                "PROGRAM" => {
                    let pou = self.pou(&mut unit, None)?;
                    unit.pous.push(pou);
                }
                "VAR_GLOBAL" => {
                    let block = self.var_block()?;
                    unit.globals.push(block);
                }
                "CONFIGURATION" => self.configuration(&mut unit)?,
                word if MEMBERS.contains(&word) && self.is_clause(word) => {
                    return Err(self.out_of_place(word));
                }
                _ => {
                    let pou = self.bare(&mut unit)?;
                    unit.pous.push(pou);
                }
            }
        }
    }

    /// Reads what may stand in a namespace as well as outside of any; `false` when something else
    /// comes.
    fn element(&mut self, unit: &mut Unit) -> Result<bool, Error> {
        let word = match self.peek() {
            Tok::Semi => {
                self.next();
                return Ok(true);
            }
            Tok::Word(word) => word.clone(),
            _ => return Ok(false),
        };
        match word.as_str() {
            "FUNCTION_BLOCK" | "FUNCTION" => {
                let pou = self.pou(unit, None)?;
                unit.pous.push(pou);
            }
            "CLASS" | "INTERFACE" if self.is_clause(&word) => {
                let pou = self.pou(unit, None)?;
                unit.pous.push(pou);
            }
            "TYPE" => self.types(unit)?,
            "USING" if self.is_clause("USING") => self.using()?,
            "NAMESPACE" if self.is_clause("NAMESPACE") => {
                self.next();
                let internal = self.eat_clause("INTERNAL");
                let (name, _) = self.full_name()?;
                let mut inner = self.scope.clone();
                inner.namespace = self.in_namespace(&name);
                if internal {
                    unit.internal.push(inner.namespace.clone());
                }
                let outer = std::mem::replace(&mut self.scope, inner);
                while self.element(unit)? {}
                if !self.eat_word("END_NAMESPACE") {
                    return Err(self.error(format!(
                        "expected END_NAMESPACE, found {}: a namespace holds types, functions, \
                         function blocks, classes and interfaces",
                        self.peek().describe()
                    )));
                }
                self.scope = outer;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// `USING PLANT, PLANT.PUMPS;`
    fn using(&mut self) -> Result<(), Error> {
        self.next();
        let names = self.full_names()?;
        self.scope.using.extend(names);
        self.expect(Tok::Semi)
    }

    fn out_of_place(&self, word: &str) -> Error {
        self.error(match word {
            "PROPERTY" => {
                "a property is written as its sides, PROPERTY_GET and PROPERTY_SET".into()
            }
            "ACTION" => "an ACTION belongs to a chart, after its steps: a METHOD does the same \
                         elsewhere"
                .into(),
            _ => format!(
                "{word} belongs to a function block, a class or an interface: it is declared \
                 between its variables and its statements, or after these"
            ),
        })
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
        let mut shared = Vec::new();
        let mut blocks = self.var_blocks(unit, &mut shared)?;
        let from = self.pos();
        let (body, language) = if self.chart_ahead() {
            (self.chart(unit, &mut blocks)?, Language::Chart)
        } else {
            self.body(unit, None, None, &mut blocks)?
        };
        match self.peek() {
            Tok::Eof => {}
            other => return Err(self.error(format!("unexpected {}", other.describe()))),
        }
        let mut pou = self.empty_pou(PouKind::Program, pos);
        pou.name = label.to_uppercase();
        pou.label = label;
        pou.blocks = blocks;
        pou.shared = shared;
        pou.body = body;
        pou.source = Source {
            head: from,
            from,
            to: self.pos(),
            language,
        };
        Ok(pou)
    }

    fn empty_pou(&self, kind: PouKind, pos: Pos) -> Pou {
        Pou {
            kind,
            name: String::new(),
            label: String::new(),
            ret: None,
            blocks: Vec::new(),
            body: Vec::new(),
            source: Source::default(),
            pos,
            scope: self.scope.clone(),
            extends: Vec::new(),
            implements: Vec::new(),
            methods: Vec::new(),
            shared: Vec::new(),
            access: Access::Public,
            is_final: false,
            is_abstract: false,
            is_override: false,
            side: None,
        }
    }

    /// A program, a function block, a function, a class, an interface or a method; `class` is the
    /// function block or the class a method is of.
    fn pou(&mut self, unit: &mut Unit, class: Option<&Pou>) -> Result<Pou, Error> {
        let pos = self.pos();
        let word = match self.next() {
            Tok::Word(word) => word,
            _ => String::new(),
        };
        let kind = match word.as_str() {
            "PROGRAM" => PouKind::Program,
            "FUNCTION_BLOCK" => PouKind::FunctionBlock,
            "CLASS" => PouKind::Class,
            "INTERFACE" => PouKind::Interface,
            "METHOD" | "PROPERTY_GET" | "PROPERTY_SET" => PouKind::Method,
            _ => PouKind::Function,
        };
        let mut pou = self.empty_pou(kind, pos);
        pou.side = match word.as_str() {
            "PROPERTY_GET" => Some(Side::Get),
            "PROPERTY_SET" => Some(Side::Set),
            _ => None,
        };
        if matches!(
            kind,
            PouKind::FunctionBlock | PouKind::Class | PouKind::Method
        ) {
            self.modifiers(&mut pou);
        }
        if matches!(kind, PouKind::Function | PouKind::Interface) && self.eat_clause("INTERNAL") {
            pou.access = Access::Internal;
        }
        let (name, label, at) = self.name()?;
        pou.name = if kind == PouKind::Method {
            name.clone()
        } else {
            self.in_namespace(&name)
        };
        if kind != PouKind::Method && pou.access == Access::Internal {
            unit.internal.push(pou.name.clone());
        }
        pou.label = label;
        self.uses(&mut pou)?;
        if self.eat_clause("EXTENDS") {
            pou.extends = self.full_names()?;
        }
        if self.eat_clause("IMPLEMENTS") {
            pou.implements = self.full_names()?;
        }
        let returns = matches!(kind, PouKind::Function | PouKind::Method);
        if returns && self.eat(&Tok::Colon) {
            pou.ret = Some(self.type_ref()?);
            self.uses(&mut pou)?;
        } else if pou.side.is_some() {
            self.expect(Tok::Colon)?;
        }
        self.eat(&Tok::Semi);
        pou.blocks = self.var_blocks(unit, &mut pou.shared)?;
        if !pou.shared.is_empty() && kind != PouKind::Program {
            let pos = pou.shared[0].pos;
            let message = "VAR_ACCESS is for a program or a configuration";
            return Err(Error::new(self.file, pos, message));
        }
        if pou.side == Some(Side::Set)
            && let Some(ty) = pou.ret.take()
        {
            let value = VarDecl {
                name: name.clone(),
                label: pou.label.clone(),
                ty,
                init: None,
                at: None,
                edge: None,
                pos: at,
            };
            pou.blocks.insert(
                0,
                VarBlock {
                    class: VarClass::Input,
                    constant: false,
                    retain: None,
                    access: Access::Public,
                    vars: vec![value],
                },
            );
        }
        pou.source.head = self.pos();
        // Siemens SCL puts BEGIN between the variables and the statements.
        self.eat_word("BEGIN");
        pou.source.from = self.pos();
        pou.source.to = self.pos();
        let mut body = None;
        loop {
            let word = match self.peek() {
                Tok::Word(word) => word.clone(),
                _ => String::new(),
            };
            if MEMBERS.contains(&word.as_str()) && self.is_clause(&word) {
                if returns || matches!(word.as_str(), "PROPERTY" | "ACTION") {
                    return Err(self.out_of_place(&word));
                }
                let method = self.pou(unit, Some(&pou))?;
                pou.methods.push(method);
            } else if body.is_none() && !matches!(kind, PouKind::Class | PouKind::Interface) {
                if self.chart_ahead() {
                    if returns {
                        return Err(self.error(
                            "a function or a method remembers nothing of the call before, so it \
                             cannot be a chart",
                        ));
                    }
                    pou.source.from = self.pos();
                    body = Some(self.chart(unit, &mut pou.blocks)?);
                    pou.source.to = self.pos();
                    pou.source.language = Language::Chart;
                    continue;
                }
                let result = pou.ret.as_ref().map(|ty| (name.as_str(), ty));
                pou.source.from = self.pos();
                let (statements, language) = self.body(unit, result, class, &mut pou.blocks)?;
                body = Some(statements);
                pou.source.to = self.pos();
                pou.source.language = language;
            } else {
                break;
            }
        }
        pou.body = body.unwrap_or_default();
        let end = if pou.side.is_some() {
            "PROPERTY"
        } else {
            &word
        };
        self.expect_word(&format!("END_{end}"))?;
        self.eat(&Tok::Semi);
        Ok(pou)
    }

    /// Whether a step or a transition of a chart begins here, or one of its actions.
    fn chart_ahead(&self) -> bool {
        ["INITIAL_STEP", "STEP", "TRANSITION", "ACTION"]
            .iter()
            .any(|word| self.is_clause(word))
            || (self.is_word("TRANSITION") && *self.peek_at(1) == Tok::LParen)
    }

    /// A chart: its steps, transitions and actions, made into statements; its variables go to
    /// `blocks`. What its transitions and actions say may be in IL.
    fn chart(&mut self, unit: &Unit, blocks: &mut Vec<VarBlock>) -> Result<Vec<Stmt>, Error> {
        let pos = self.pos();
        let mut chart = Chart::default();
        while self.chart_ahead() {
            if self.is_word("TRANSITION") {
                let number = chart.transitions.len() + 1;
                let transition = self.transition(number, unit, blocks)?;
                chart.transitions.push(transition);
            } else if self.eat_word("ACTION") {
                let (name, _, pos) = self.name()?;
                self.eat(&Tok::Colon);
                let scope = format!("{}_", name.to_lowercase());
                let body = if self.instructions_ahead() {
                    self.instructions(unit, None, None, blocks, &scope, il::Exit::Body)?
                } else {
                    self.stmts()?
                };
                self.expect_word("END_ACTION")?;
                self.eat(&Tok::Semi);
                chart.actions.push(chart::Action { name, body, pos });
            } else {
                chart.steps.push(self.step()?);
            }
        }
        let (body, vars) = chart::build(&chart, self.file, pos)?;
        blocks.push(VarBlock {
            class: VarClass::Local,
            constant: false,
            retain: None,
            access: Access::Public,
            vars,
        });
        Ok(body)
    }

    /// `STEP name: action(qualifier); END_STEP`, or `INITIAL_STEP`.
    fn step(&mut self) -> Result<chart::Step, Error> {
        let initial = self.eat_word("INITIAL_STEP");
        if !initial {
            self.expect_word("STEP")?;
        }
        let (name, label, pos) = self.name()?;
        self.eat(&Tok::Colon);
        let mut associations = Vec::new();
        while !self.eat_word("END_STEP") {
            if matches!(self.peek(), Tok::Eof) {
                return Err(self.error("END_STEP is missing"));
            }
            if self.eat(&Tok::Semi) {
                continue;
            }
            associations.push(self.association()?);
        }
        self.eat(&Tok::Semi);
        Ok(chart::Step {
            name,
            label,
            initial,
            associations,
            pos,
        })
    }

    /// `action(qualifier, duration, indicator)` in a step; an indicator only shows what the
    /// action does.
    fn association(&mut self) -> Result<chart::Association, Error> {
        let (action, label, pos) = self.name()?;
        let mut qualifier = "N".to_owned();
        let mut duration = None;
        if self.eat(&Tok::LParen) {
            if !matches!(self.peek(), Tok::RParen | Tok::Comma) {
                let (word, _, at) = self.name()?;
                if !chart::QUALIFIERS.contains(&word.as_str()) {
                    return Err(Error::new(
                        self.file,
                        at,
                        format!(
                            "{word} is not a qualifier of an action: N, R, S, P, P0, P1, L, D, \
                             SD, DS or SL"
                        ),
                    ));
                }
                qualifier = word;
            }
            if chart::TIMED.contains(&qualifier.as_str()) {
                if !self.eat(&Tok::Comma) {
                    return Err(self.error(format!(
                        "the qualifier {qualifier} takes a duration: {label}({qualifier}, T#5s)"
                    )));
                }
                duration = Some(self.expr()?);
            }
            while self.eat(&Tok::Comma) {
                self.name()?;
            }
            self.expect(Tok::RParen)?;
        }
        self.expect(Tok::Semi)?;
        Ok(chart::Association {
            action,
            qualifier,
            duration,
            pos,
        })
    }

    /// `TRANSITION name (PRIORITY := 1) FROM step TO (step, step) := condition; END_TRANSITION`,
    /// its name and its priority left out at will; or, in IL, with `: LD condition`.
    fn transition(
        &mut self,
        number: usize,
        unit: &Unit,
        blocks: &mut Vec<VarBlock>,
    ) -> Result<chart::Transition, Error> {
        self.expect_word("TRANSITION")?;
        if matches!(self.peek(), Tok::Word(word) if word != "FROM") {
            self.name()?;
        }
        let mut priority = None;
        if self.eat(&Tok::LParen) {
            self.expect_word("PRIORITY")?;
            self.expect(Tok::Assign)?;
            priority = match self.next() {
                Tok::Int(n) => Some(n),
                other => {
                    return Err(self.error(format!(
                        "PRIORITY takes an integer, not {}",
                        other.describe()
                    )));
                }
            };
            self.expect(Tok::RParen)?;
        }
        self.expect_word("FROM")?;
        let from = self.chart_steps()?;
        self.expect_word("TO")?;
        let to = self.chart_steps()?;
        let is_il = self.eat(&Tok::Colon);
        if !is_il && !self.eat(&Tok::Assign) {
            return Err(self.error(format!(
                "expected :=, found {}: the condition of a transition is written as := \
                 expression; or in IL as : LD condition",
                self.peek().describe()
            )));
        }
        let pos = self.pos();
        let loads = ["LD", "LDN"].iter().any(|word| self.is_word(word));
        let (before, condition) = if is_il || (loads && self.instructions_ahead()) {
            let scope = format!("transition{number}_");
            let name = format!("_il_{scope}result").to_uppercase();
            blocks.push(VarBlock {
                class: VarClass::Local,
                constant: false,
                retain: None,
                access: Access::Public,
                vars: vec![VarDecl {
                    name: name.clone(),
                    label: name.to_lowercase(),
                    ty: TypeRef::Named("BOOL".into(), pos),
                    init: None,
                    at: None,
                    edge: None,
                    pos,
                }],
            });
            let exit = il::Exit::Into(&name);
            let before = self.instructions(unit, None, None, blocks, &scope, exit)?;
            (before, Expr::Name(name, pos))
        } else {
            let condition = self.expr()?;
            self.expect(Tok::Semi)?;
            (Vec::new(), condition)
        };
        self.expect_word("END_TRANSITION")?;
        self.eat(&Tok::Semi);
        Ok(chart::Transition {
            priority,
            from,
            to,
            before,
            condition,
        })
    }

    /// `step`, or `(step, step)` for several at once.
    fn chart_steps(&mut self) -> Result<Vec<(String, Pos)>, Error> {
        if !self.eat(&Tok::LParen) {
            let (name, _, pos) = self.name()?;
            return Ok(vec![(name, pos)]);
        }
        let mut steps = Vec::new();
        loop {
            let (name, _, pos) = self.name()?;
            steps.push((name, pos));
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect(Tok::RParen)?;
        Ok(steps)
    }

    /// `USING` in the head of a POU: for its own names only.
    fn uses(&mut self, pou: &mut Pou) -> Result<(), Error> {
        let outer = self.scope.using.len();
        while self.is_clause("USING") {
            self.using()?;
        }
        pou.scope.using.extend(self.scope.using.split_off(outer));
        Ok(())
    }

    /// `PUBLIC`, `FINAL`, `ABSTRACT` and the like, before a name.
    fn modifiers(&mut self, pou: &mut Pou) {
        loop {
            if self.eat_clause("FINAL") {
                pou.is_final = true;
            } else if self.eat_clause("ABSTRACT") {
                pou.is_abstract = true;
            } else if self.eat_clause("OVERRIDE") {
                pou.is_override = true;
            } else if let Some(access) = self.access() {
                pou.access = access;
            } else {
                return;
            }
        }
    }

    fn access(&mut self) -> Option<Access> {
        let access = match self.peek() {
            Tok::Word(word) => match word.as_str() {
                "PUBLIC" => Access::Public,
                "PROTECTED" => Access::Protected,
                "PRIVATE" => Access::Private,
                "INTERNAL" => Access::Internal,
                _ => return None,
            },
            _ => return None,
        };
        // VAR private : INT; and VAR private AT %MW1 : INT; declare a variable of that name.
        let before = matches!(self.peek_at(1), Tok::Word(next) if next != "AT");
        before.then(|| {
            self.next();
            access
        })
    }

    /// The statements of a program, function block, function or method, which may be in IL,
    /// and which of the two they are; `result` is the name of a function and the type of its
    /// result, `class` the function block or the class a method is of.
    fn body(
        &mut self,
        unit: &Unit,
        result: Option<(&str, &TypeRef)>,
        class: Option<&Pou>,
        blocks: &mut Vec<VarBlock>,
    ) -> Result<(Vec<Stmt>, Language), Error> {
        if !self.instructions_ahead() {
            return Ok((self.stmts()?, Language::St));
        }
        let body = self.instructions(unit, result, class, blocks, "", il::Exit::Program)?;
        Ok((body, Language::Il))
    }

    /// Whether what follows is IL: `LD x` begins no statement of ST, and `label: LD x` no
    /// declaration out of its place.
    fn instructions_ahead(&self) -> bool {
        let mut ahead = 0;
        while matches!(
            (self.peek_at(ahead), self.peek_at(ahead + 1)),
            (Tok::Word(_), Tok::Colon)
        ) {
            ahead += 2;
        }
        // The method of an object, F.M1 5, is called as a function is.
        let mut name = ahead;
        while matches!(
            (self.peek_at(name), self.peek_at(name + 1)),
            (Tok::Word(_), Tok::Dot)
        ) && matches!(self.peek_at(name + 2), Tok::Word(_))
        {
            name += 2;
        }
        match (self.peek_at(name), self.peek_at(name + 1)) {
            (Tok::Word(word), Tok::LParen) => {
                ahead > 0 || (!RESERVED.contains(&word.as_str()) && self.formal_call_ahead())
            }
            (Tok::Word(_), next) if name > ahead => {
                !matches!(next, Tok::Word(word) if word == "REF")
                    && matches!(
                        next,
                        Tok::Word(_)
                            | Tok::Int(_)
                            | Tok::Real(_)
                            | Tok::Str(_)
                            | Tok::Time(_)
                            | Tok::Typed(_)
                            | Tok::Direct(_)
                    )
            }
            (Tok::Word(word), next) => {
                let refers = matches!(next, Tok::Word(word) if word == "REF")
                    && *self.peek_at(ahead + 2) == Tok::Eq;
                il::is_operator(word)
                    && !refers
                    && !matches!(
                        next,
                        Tok::Assign
                            | Tok::Attempt
                            | Tok::Caret
                            | Tok::Dot
                            | Tok::LBracket
                            | Tok::Semi
                    )
            }
            _ => false,
        }
    }

    /// The instructions of IL up to the end of the body, as statements; the hidden variables
    /// they need go to `blocks`, with `scope` in their names.
    fn instructions(
        &mut self,
        unit: &Unit,
        result: Option<(&str, &TypeRef)>,
        class: Option<&Pou>,
        blocks: &mut Vec<VarBlock>,
        scope: &str,
        exit: il::Exit<'_>,
    ) -> Result<Vec<Stmt>, Error> {
        let from = self.at;
        let start = self.pos();
        while !matches!(self.peek(), Tok::Eof)
            && !matches!(self.peek(), Tok::Word(word) if BLOCK_ENDS.contains(&word.as_str()))
            && !MEMBERS.iter().any(|word| self.is_clause(word))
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

        let names = Names {
            unit,
            scope: &self.scope,
            result,
            own: blocks,
            class,
        };
        let types = |name: &str| {
            let expr = parse_expr(name, self.file).ok()?;
            let ty = { names.type_of(&expr) }.or_else(|| names.called(&expr)?.ret.clone())?;
            names::named(&ty).map(str::to_owned)
        };
        let first = start.line - 1;
        let converted =
            il::to_st(&source.join("\n"), self.file, scope, exit, &types).map_err(|mut e| {
                if e.pos.line == 1 {
                    e.pos.col += start.col - 1;
                }
                e.pos.line += first;
                e
            })?;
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
            scope: self.scope.clone(),
            asserts: Vec::new(),
        };
        blocks.push(inner.var_block()?);
        let body = inner.stmts()?;
        match inner.peek() {
            Tok::Eof => Ok(body),
            other => Err(inner.error(format!("unexpected {}", other.describe()))),
        }
    }

    /// Whether the body begins with a call of a function by IL, `LIMIT(MN := 0, ...)`, and not
    /// of ST: an instruction follows its `)`, where a statement of ST has a `;`.
    fn formal_call_ahead(&self) -> bool {
        let mut depth = 0;
        for (at, (tok, _)) in self.toks[self.at..].iter().enumerate() {
            match tok {
                Tok::LParen => depth += 1,
                Tok::RParen if depth == 1 => {
                    return matches!(self.peek_at(at + 1), Tok::Word(_) | Tok::Eof);
                }
                Tok::RParen => depth -= 1,
                Tok::Eof => return false,
                _ => {}
            }
        }
        false
    }

    /// `error` with its line where `place` puts it.
    fn moved(&self, error: Error, place: impl Fn(u32) -> u32) -> Error {
        let line = place(error.pos.line);
        Error::new(self.file, Pos { line, col: 1 }, error.message)
    }

    /// The `VAR` blocks at the head of a program; its `VAR_GLOBAL` ones go to the unit, and its
    /// `VAR_ACCESS` to `shared`.
    fn var_blocks(
        &mut self,
        unit: &mut Unit,
        shared: &mut Vec<AccessPath>,
    ) -> Result<Vec<VarBlock>, Error> {
        let mut blocks = Vec::new();
        while let Tok::Word(word) = self.peek() {
            if !word.starts_with("VAR") || !RESERVED.contains(&word.as_str()) {
                break;
            }
            if self.eat_word("VAR_ACCESS") {
                while !self.eat_word("END_VAR") {
                    shared.push(self.access_path()?);
                }
                continue;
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
        let (mut constant, mut retain) = (false, None);
        let mut access = Access::Public;
        loop {
            if self.eat_word("CONSTANT") {
                constant = true;
            } else if self.eat_word("RETAIN") || self.eat_word("PERSISTENT") {
                retain = Some(true);
            } else if self.eat_word("NON_RETAIN") {
                retain = Some(false);
            } else if let Some(found) = self.access() {
                access = found;
            } else {
                break;
            }
        }
        let mut vars = Vec::new();
        while !self.eat_word("END_VAR") {
            if matches!(self.peek(), Tok::Eof) {
                return Err(self.error("END_VAR is missing"));
            }
            vars.extend(self.var_decls(false)?);
        }
        Ok(VarBlock {
            class,
            constant,
            retain,
            access,
            vars,
        })
    }

    /// `a, b : INT := 5;`, `c AT %MW10 : INT;` or `AT %MW10 : INT;`, whose name is its address;
    /// `in_struct`, members of a structure, which may say where they are in it: `AT %B2`,
    /// `AT %X3.0`.
    fn var_decls(&mut self, in_struct: bool) -> Result<Vec<VarDecl>, Error> {
        let pos = self.pos();
        let mut names = Vec::new();
        if in_struct || !self.is_word("AT") {
            names.push(self.name()?);
            while self.eat(&Tok::Comma) {
                names.push(self.name()?);
            }
        }
        let at = if self.eat_word("AT") {
            match self.next() {
                Tok::Direct(direct) => {
                    if names.is_empty() {
                        names.push((direct.to_string(), direct.to_string(), pos));
                    }
                    Some(At::Direct(direct))
                }
                Tok::OpenDirect(location) if !names.is_empty() => Some(At::Open(location)),
                Tok::Part(bits, number) if in_struct => {
                    Some(At::Within(self.offset(bits, number)?))
                }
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
        let edge = if self.eat_word("R_EDGE") {
            Some(Edge::Rising)
        } else if self.eat_word("F_EDGE") {
            Some(Edge::Falling)
        } else {
            None
        };
        let init = self.initial()?;
        self.expect(Tok::Semi)?;
        Ok(names
            .into_iter()
            .map(|(name, label, pos)| VarDecl {
                name,
                label,
                ty: ty.clone(),
                init: init.clone(),
                at: at.clone(),
                edge,
                pos,
            })
            .collect())
    }

    /// The bits before the place `%B2`, `%X3.0` in a structure: part `number` of so many bits, or
    /// bit 0 of byte 3.
    fn offset(&mut self, bits: u8, number: u32) -> Result<u32, Error> {
        let bit = match (self.peek(), self.peek_at(1)) {
            (Tok::Dot, Tok::Int(bit @ 0..=7)) if bits == 1 => Some(*bit as u32),
            _ => None,
        };
        let offset = match bit {
            Some(bit) => {
                self.next();
                self.next();
                number.checked_mul(8).and_then(|at| at.checked_add(bit))
            }
            None => number.checked_mul(bits.into()),
        };
        offset.ok_or_else(|| self.error("no structure is as long as that"))
    }

    /// `:= value`, or `REF= variable` of a `REFERENCE TO`, if either comes.
    fn initial(&mut self) -> Result<Option<Init>, Error> {
        if self.eat(&Tok::Assign) {
            return self.init().map(Some);
        }
        let pos = self.pos();
        if !self.eat_refers() {
            return Ok(None);
        }
        let arg = Arg {
            name: None,
            output: false,
            negated: false,
            value: Some(self.expr()?),
            pos,
        };
        let function = Expr::Name("REF".into(), pos);
        Ok(Some(Init::Value(Expr::Call(
            Box::new(function),
            vec![arg],
            pos,
        ))))
    }

    /// `REF=`
    fn eat_refers(&mut self) -> bool {
        let found = self.is_word("REF") && *self.peek_at(1) == Tok::Eq;
        if found {
            self.next();
            self.next();
        }
        found
    }

    fn type_ref(&mut self) -> Result<TypeRef, Error> {
        if self.eat_word("ARRAY") {
            self.expect(Tok::LBracket)?;
            if self.eat(&Tok::Star) {
                let mut count = 1;
                while self.eat(&Tok::Comma) {
                    self.expect(Tok::Star)?;
                    count += 1;
                }
                self.expect(Tok::RBracket)?;
                self.expect_word("OF")?;
                return Ok(TypeRef::Open(count, Box::new(self.type_ref()?)));
            }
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
        if self.eat_word("REF_TO") {
            return Ok(TypeRef::Ref(Box::new(self.type_ref()?)));
        }
        if matches!(self.peek_at(1), Tok::Word(to) if to == "TO") {
            if self.eat_word("POINTER") {
                self.next();
                return Ok(TypeRef::Ref(Box::new(self.type_ref()?)));
            }
            if self.eat_word("REFERENCE") {
                self.next();
                return Ok(TypeRef::Alias(Box::new(self.type_ref()?)));
            }
        }
        let (name, pos) = self.full_name()?;
        // STRING[80] and STRING(80) say a length, INT(0..100) a range.
        let close = match (self.peek(), self.peek_at(1), self.peek_at(2)) {
            (Tok::LBracket, ..) => Tok::RBracket,
            // The names of some of its values follow: DWORD (RED := 16#FF0000).
            (Tok::LParen, Tok::Word(_), Tok::Assign) => return Ok(TypeRef::Named(name, pos)),
            (Tok::LParen, ..) => Tok::RParen,
            _ => return Ok(TypeRef::Named(name, pos)),
        };
        self.next();
        let first = Box::new(self.expr()?);
        let last = if self.eat(&Tok::DotDot) {
            Some(Box::new(self.expr()?))
        } else {
            None
        };
        self.expect(close)?;
        Ok(match last {
            Some(last) => TypeRef::Subrange(name, first, last, pos),
            None => TypeRef::Sized(name, first, pos),
        })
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
            // 3(0), and N(0) with a constant N, which the compiler tells from a call: the items
            // in the brackets, so many times over.
            if let (Tok::Int(count), Tok::LParen) = (self.peek(), self.peek_at(1)) {
                let count = Expr::Lit(Value::Int(*count), self.pos());
                self.next();
                // 50(PT := T#100ms): a structure, so many times over.
                let group = if matches!(
                    (self.peek_at(1), self.peek_at(2)),
                    (Tok::Word(_), Tok::Assign)
                ) {
                    vec![ArrayInit::One(self.init()?)]
                } else {
                    self.next();
                    self.array_items(&Tok::RParen)?
                };
                items.push(ArrayInit::Repeat(count, group));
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
        let internal = self.eat_clause("INTERNAL");
        while !self.eat_word("END_TYPE") {
            let (name, _, pos) = self.name()?;
            let name = self.in_namespace(&name);
            if internal {
                unit.internal.push(name.clone());
            }
            self.expect(Tok::Colon)?;
            let kind = if self.eat_word("STRUCT") {
                let overlap = self.eat_clause("OVERLAP");
                let mut fields = Vec::new();
                while !self.eat_word("END_STRUCT") {
                    if matches!(self.peek(), Tok::Eof) {
                        return Err(self.error("END_STRUCT is missing"));
                    }
                    fields.extend(self.var_decls(true)?);
                }
                if overlap {
                    TypeKind::Overlap(fields)
                } else {
                    TypeKind::Struct(fields)
                }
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
                let base = if matches!(self.peek(), Tok::Word(_)) && !self.is_word("END_TYPE") {
                    Some(self.type_ref()?)
                } else {
                    None
                };
                TypeKind::Enum {
                    values,
                    base,
                    default: self.default_value()?,
                }
            } else {
                let ty = self.type_ref()?;
                if self.eat(&Tok::LParen) {
                    let mut values = Vec::new();
                    loop {
                        let (value, _, _) = self.name()?;
                        self.expect(Tok::Assign)?;
                        values.push((value, self.expr()?));
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                    self.expect(Tok::RParen)?;
                    TypeKind::Named(ty, values, self.default_value()?)
                } else {
                    TypeKind::Alias(ty, self.initial()?)
                }
            };
            unit.types.push(TypeDecl {
                name,
                kind,
                pos,
                scope: self.scope.clone(),
            });
            self.eat(&Tok::Semi);
        }
        self.eat(&Tok::Semi);
        Ok(())
    }

    /// `:= B` after the values of an enumeration.
    fn default_value(&mut self) -> Result<Option<Expr>, Error> {
        if self.eat(&Tok::Assign) {
            self.expr().map(Some)
        } else {
            Ok(None)
        }
    }

    /// `CONFIGURATION`: its global variables, and its resources with theirs, their tasks and the
    /// programs they run.
    fn configuration(&mut self, unit: &mut Unit) -> Result<(), Error> {
        self.next();
        unit.configurations.push(self.name()?.0);
        // What it has outside of any resource comes first.
        let outer = unit.resources.len();
        unit.resources.push(Resource::default());
        let mut at = outer;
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
            let in_resource = at != outer;
            match word.as_str() {
                "END_CONFIGURATION" if !in_resource => {
                    self.next();
                    return Ok(());
                }
                "VAR_GLOBAL" => {
                    let block = self.var_block()?;
                    match in_resource {
                        true => unit.resources[at].globals.push(block),
                        false => unit.globals.push(block),
                    }
                }
                "VAR_EXTERNAL" if in_resource => {
                    let block = self.var_block()?;
                    unit.resources[at].externals.push(block);
                }
                "VAR_ACCESS" => {
                    self.next();
                    while !self.eat_word("END_VAR") {
                        unit.access.push(self.access_path()?);
                    }
                }
                "VAR_CONFIG" => {
                    self.next();
                    while !self.eat_word("END_VAR") {
                        unit.settings.push(self.setting()?);
                    }
                }
                "RESOURCE" if !in_resource => {
                    self.next();
                    let (_, name, pos) = self.name()?;
                    let mut known = unit.resources[outer..].iter();
                    if known.any(|known| known.name.eq_ignore_ascii_case(&name)) {
                        let problem = format!("RESOURCE {name} is declared twice");
                        return Err(Error::new(self.file, pos, problem));
                    }
                    if self.eat_word("ON") {
                        self.name()?;
                    }
                    at = unit.resources.len();
                    unit.resources.push(Resource {
                        name,
                        ..Resource::default()
                    });
                }
                "END_RESOURCE" if in_resource => {
                    self.next();
                    at = outer;
                }
                "TASK" => {
                    self.next();
                    let (name, label, pos) = self.name()?;
                    if { unit.resources[at].tasks.iter() }.any(|known| known.name == name) {
                        let problem = format!("TASK {label} is declared twice");
                        return Err(Error::new(self.file, pos, problem));
                    }
                    let mut interval_ms = None;
                    let mut priority = None;
                    let mut single = None;
                    if self.eat(&Tok::LParen) {
                        loop {
                            let (key, _, _) = self.name()?;
                            self.expect(Tok::Assign)?;
                            match (key.as_str(), self.peek()) {
                                ("INTERVAL", Tok::Time(value)) => {
                                    interval_ms = match Type::Time.coerce(value.clone()) {
                                        Ok(Value::Time(ms)) => Some(ms),
                                        _ => return Err(self.error("INTERVAL takes a duration")),
                                    };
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
                    unit.resources[at].tasks.push(Task {
                        name,
                        interval_ms,
                        priority,
                        single,
                    });
                }
                "PROGRAM" => {
                    self.next();
                    let retain = if self.eat_word("RETAIN") {
                        Some(true)
                    } else {
                        self.eat_clause("NON_RETAIN").then_some(false)
                    };
                    let (_, label, pos) = self.name()?;
                    let task = if self.eat_word("WITH") {
                        Some(self.name()?.0)
                    } else {
                        None
                    };
                    self.expect(Tok::Colon)?;
                    let (program, _, _) = self.name()?;
                    let mut blocks = Vec::new();
                    let args = if self.eat(&Tok::LParen) {
                        self.connections(&mut blocks)?
                    } else {
                        Vec::new()
                    };
                    self.expect(Tok::Semi)?;
                    unit.resources[at].instances.push(Instance {
                        name: label,
                        task,
                        program,
                        args,
                        blocks,
                        retain,
                        pos,
                    });
                }
                other => {
                    let place = ["CONFIGURATION", "RESOURCE"][usize::from(in_resource)];
                    return Err(self.error(format!("unexpected {other} in a {place}")));
                }
            }
        }
    }

    /// What a program instance is connected to, up to the `)`: its arguments, and the function
    /// blocks in it that a task of their own runs, `pump WITH Fast`, which go to `blocks`.
    fn connections(&mut self, blocks: &mut Vec<(Expr, String)>) -> Result<Vec<Arg>, Error> {
        let mut args = Vec::new();
        loop {
            let mut end = 1;
            while matches!(
                (self.peek_at(end), self.peek_at(end + 1)),
                (Tok::Dot, Tok::Word(_))
            ) {
                end += 2;
            }
            if matches!(self.peek_at(end), Tok::Word(with) if with == "WITH") {
                let block = self.postfix()?;
                self.expect_word("WITH")?;
                blocks.push((block, self.name()?.0));
            } else if !matches!(self.peek(), Tok::RParen) {
                args.push(self.arg()?);
            }
            if self.eat(&Tok::RParen) {
                return Ok(args);
            }
            self.expect(Tok::Comma)?;
        }
    }

    /// `name : path : type READ_WRITE;`
    fn access_path(&mut self) -> Result<AccessPath, Error> {
        let (_, label, pos) = self.name()?;
        self.expect(Tok::Colon)?;
        let path = self.path()?;
        self.expect(Tok::Colon)?;
        let ty = self.type_ref()?;
        let writable = self.eat_word("READ_WRITE");
        if !writable {
            self.eat_word("READ_ONLY");
        }
        self.expect(Tok::Semi)?;
        Ok(AccessPath {
            label,
            path,
            ty,
            writable,
            pos,
        })
    }

    /// `path AT %QX0.1 : type := value;`
    fn setting(&mut self) -> Result<Setting, Error> {
        let pos = self.pos();
        let path = self.path()?;
        let at = match (self.eat_word("AT"), self.peek()) {
            (false, _) => None,
            (true, Tok::Direct(direct)) => {
                let direct = direct.clone();
                self.next();
                Some(direct)
            }
            (true, other) => {
                return Err(self.error(format!(
                    "AT takes a direct address such as %MW100 here, not {}",
                    other.describe()
                )));
            }
        };
        let ty = if self.eat(&Tok::Colon) {
            Some(self.type_ref()?)
        } else {
            None
        };
        let init = self.initial()?;
        self.expect(Tok::Semi)?;
        Ok(Setting {
            path,
            at,
            ty,
            init,
            pos,
        })
    }

    /// The way to a variable from outside of its program. The resource that an address is of
    /// makes no difference: every resource runs in one machine.
    fn path(&mut self) -> Result<Expr, Error> {
        if matches!(
            (self.peek(), self.peek_at(1), self.peek_at(2)),
            (Tok::Word(_), Tok::Dot, Tok::Direct(_))
        ) {
            self.next();
            self.next();
        }
        self.postfix()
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
                Tok::Word(word) if MEMBERS.contains(&word.as_str()) && self.is_clause(word) => {
                    break;
                }
                Tok::Word(word) if word != "ACTION" && self.chart_ahead() => {
                    return Err(self.error(
                        "a chart is a body of its own: its steps and transitions do not follow \
                         statements",
                    ));
                }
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
                let first = self.at;
                let target = self.postfix()?;
                if self.eat(&Tok::Assign) {
                    let value = self.expr()?;
                    self.expect(Tok::Semi)?;
                    return Ok(Stmt::Assign(target, value, pos));
                }
                if self.eat(&Tok::Attempt) {
                    let value = self.expr()?;
                    self.expect(Tok::Semi)?;
                    return Ok(Stmt::Attempt(target, value, pos));
                }
                if self.eat_refers() {
                    let value = self.expr()?;
                    self.expect(Tok::Semi)?;
                    return Ok(Stmt::Refer(target, value, pos));
                }
                if matches!(target, Expr::Call(..)) {
                    if word == "ASSERT" {
                        self.keep_assert(first, pos);
                    }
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

    /// The condition of the `ASSERT` whose first token is `first`, as the source writes it,
    /// for the message when it fails.
    fn keep_assert(&mut self, first: usize, pos: Pos) {
        let mut from = first + 2;
        if matches!(&self.toks[from].0, Tok::Word(word) if word == "IN")
            && self.toks[from + 1].0 == Tok::Assign
        {
            from += 2;
        }
        let (start, end) = (self.toks[from].1, self.toks[self.at - 1].1);
        if from >= self.at || start.line < 1 || end.line as usize > self.lines.len() {
            return;
        }
        let mut lines: Vec<String> =
            { self.lines[start.line as usize - 1..end.line as usize].iter() }
                .map(|line| (*line).to_owned())
                .collect();
        if let Some(last) = lines.last_mut() {
            *last = last.chars().take(end.col as usize - 1).collect();
        }
        lines[0] = lines[0].chars().skip(start.col as usize - 1).collect();
        let text = lines.join(" ");
        self.asserts
            .push((pos, text.split_whitespace().collect::<Vec<_>>().join(" ")));
    }

    fn expr(&mut self) -> Result<Expr, Error> {
        self.binary(0)
    }

    /// The operator at the head, if it binds at `level`: `OR` loosest, `**` tightest. A sign and
    /// `NOT` bind tighter than any: `-2 ** 2` is 4.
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
            (7, Tok::Power, _) => BinOp::Pow,
            _ => return None,
        })
    }

    fn binary(&mut self, level: usize) -> Result<Expr, Error> {
        if level > 7 {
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
            Expr::Lit(Value::LTime(ns), _) => Expr::Lit(Value::LTime(ns.wrapping_neg()), pos),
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
        self.postfix()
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
                            Expr::Part(Box::new(expr), 1, bit as u8, pos)
                        }
                        Tok::Part(bits, index) if index < 64 => {
                            Expr::Part(Box::new(expr), bits, index as u8, pos)
                        }
                        // PLANT.MODE#RUN: a value of an enumeration of a namespace.
                        Tok::Typed(ty)
                            if dotted(&expr).is_some() && matches!(self.peek(), Tok::Word(_)) =>
                        {
                            let namespace = dotted(&expr).unwrap_or_default();
                            let (value, _, _) = self.name()?;
                            Expr::EnumValue(format!("{namespace}.{ty}"), value, pos)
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
                Tok::Caret => {
                    self.next();
                    expr = Expr::Deref(Box::new(expr), pos);
                }
                Tok::LParen
                    if matches!(
                        expr,
                        Expr::Name(..) | Expr::Member(..) | Expr::Index(..) | Expr::Deref(..)
                    ) =>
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
            args.push(self.arg()?);
            if self.eat(&Tok::RParen) {
                return Ok(args);
            }
            self.expect(Tok::Comma)?;
        }
    }

    /// `expr`, `name := expr`, `name => variable` or `NOT name => variable`.
    fn arg(&mut self) -> Result<Arg, Error> {
        let pos = self.pos();
        let negated =
            self.is_word("NOT") && matches!(self.peek_at(2), Tok::Arrow) && self.eat_word("NOT");
        let named = matches!(self.peek(), Tok::Word(_))
            && matches!(self.peek_at(1), Tok::Assign | Tok::Arrow);
        if !named {
            return Ok(Arg {
                name: None,
                output: false,
                negated: false,
                value: Some(self.expr()?),
                pos,
            });
        }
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
        Ok(Arg {
            name: Some(name),
            output,
            negated,
            value,
            pos,
        })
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
            Tok::Big(n) => Ok(Expr::Lit(Value::Big(n), pos)),
            Tok::Real(x) => Ok(Expr::Lit(Value::Real(x), pos)),
            Tok::Str(s) => Ok(Expr::Lit(Value::Str(s), pos)),
            Tok::Wide(s) => {
                let ty = if s.chars().count() == 1 {
                    "WCHAR"
                } else {
                    "WSTRING"
                };
                Ok(Expr::Typed(ty.into(), Value::Str(s), pos))
            }
            Tok::Time(value) => Ok(Expr::Lit(value, pos)),
            Tok::Direct(direct) => Ok(Expr::Direct(direct, pos)),
            // Mode#RUN: a value of an enumeration. The rest are literals of elementary types.
            Tok::Typed(name) if matches!(self.peek(), Tok::Word(word) if word != "TRUE" && word != "FALSE") =>
            {
                let (value, _, _) = self.name()?;
                Ok(Expr::EnumValue(name, value, pos))
            }
            Tok::Typed(name) => {
                let name = match (name.as_str(), self.peek()) {
                    ("U", Tok::Str(s) | Tok::Wide(s)) if s.chars().count() == 1 => "UCHAR".into(),
                    ("U", Tok::Str(_) | Tok::Wide(_)) => "USTRING".into(),
                    _ => name,
                };
                let ty = Type::elementary(&name)
                    .ok_or_else(|| Error::new(self.file, pos, format!("{name} is not a type")))?;
                let negative = self.eat(&Tok::Minus);
                let bits = self.in_a_base();
                let value = match self.next() {
                    Tok::Int(n) => Value::Int(if negative { n.wrapping_neg() } else { n }),
                    Tok::Big(n) if !negative => Value::Big(n),
                    Tok::Real(x) => Value::Real(if negative { -x } else { x }),
                    Tok::Str(s) | Tok::Wide(s) => Value::Str(s),
                    Tok::Word(word) if word == "TRUE" => Value::Bool(true),
                    Tok::Word(word) if word == "FALSE" => Value::Bool(false),
                    other => return Err(found(&other)),
                };
                let value = value::literal_of(&ty, value, bits)
                    .map_err(|message| Error::new(self.file, pos, message))?;
                Ok(Expr::Typed(name, value, pos))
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

/// `expr` as a name with those of its namespaces before it, if it is names and dots alone.
pub(crate) fn dotted(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name, _) => Some(name.clone()),
        Expr::Member(base, name, _) => Some(format!("{}.{name}", dotted(base)?)),
        _ => None,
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
}
