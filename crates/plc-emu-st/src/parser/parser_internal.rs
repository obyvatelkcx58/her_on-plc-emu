use crate::{
    Error, Pos,
    ast::{Expr, Named, Scope, Unit},
    lexer::{Tok, tokens},
};

/// Words a name cannot be. Those of the third edition of the standard are not among them: `class`
/// or `final` may well be a variable of an older program, so they count where they can mean
/// nothing else.
pub(super) const RESERVED: [&str; 58] = [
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
pub(super) const BLOCK_ENDS: [&str; 18] = [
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
pub(super) const MEMBERS: [&str; 5] = [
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

pub(super) struct Parser<'a> {
    pub(super) toks: Vec<(Tok, Pos)>,
    pub(super) at: usize,
    pub(super) file: &'a str,
    pub(super) lines: Vec<&'a str>,
    /// How many `CASE` statements enclose the one being read: inside one, a statement may turn
    /// out to be the label of the next arm.
    pub(super) in_case: u32,
    /// The namespace being read, and those it uses.
    pub(super) scope: Scope,
    /// The conditions of the `ASSERT`s read, as the source writes them.
    pub(super) asserts: Vec<(Pos, String)>,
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

    pub(super) fn peek(&self) -> &Tok {
        &self.toks[self.at].0
    }

    pub(super) fn peek_at(&self, ahead: usize) -> &Tok {
        &self.toks[(self.at + ahead).min(self.toks.len() - 1)].0
    }

    pub(super) fn pos(&self) -> Pos {
        self.toks[self.at].1
    }

    pub(super) fn next(&mut self) -> Tok {
        let tok = self.toks[self.at].0.clone();
        if self.at + 1 < self.toks.len() {
            self.at += 1;
        }
        tok
    }

    pub(super) fn error(&self, message: impl Into<String>) -> Error {
        Error::new(self.file, self.pos(), message)
    }

    pub(super) fn is_word(&self, word: &str) -> bool {
        matches!(self.peek(), Tok::Word(w) if w == word)
    }

    pub(super) fn eat_word(&mut self, word: &str) -> bool {
        let found = self.is_word(word);
        if found {
            self.next();
        }
        found
    }

    pub(super) fn expect_word(&mut self, word: &str) -> Result<(), Error> {
        if self.eat_word(word) {
            Ok(())
        } else {
            Err(self.error(format!("expected {word}, found {}", self.peek().describe())))
        }
    }

    pub(super) fn eat(&mut self, tok: &Tok) -> bool {
        let found = self.peek() == tok;
        if found {
            self.next();
        }
        found
    }

    pub(super) fn expect(&mut self, tok: Tok) -> Result<(), Error> {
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
    pub(super) fn name(&mut self) -> Result<(String, String, Pos), Error> {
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
    pub(super) fn in_a_base(&self) -> bool {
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
    pub(super) fn is_clause(&self, word: &str) -> bool {
        self.is_word(word)
            && matches!(self.peek_at(1), Tok::Word(next) if !RESERVED.contains(&next.as_str()))
    }

    pub(super) fn eat_clause(&mut self, word: &str) -> bool {
        let found = self.is_clause(word);
        if found {
            self.next();
        }
        found
    }

    /// A name with those of its namespaces before it, `PLANT.PUMPS.MOTOR`, and where it is.
    pub(super) fn full_name(&mut self) -> Result<Named, Error> {
        let (mut name, _, pos) = self.name()?;
        while matches!((self.peek(), self.peek_at(1)), (Tok::Dot, Tok::Word(_))) {
            self.next();
            name.push('.');
            name.push_str(&self.name()?.0);
        }
        Ok((name, pos))
    }

    pub(super) fn full_names(&mut self) -> Result<Vec<Named>, Error> {
        let mut names = vec![self.full_name()?];
        while self.eat(&Tok::Comma) {
            names.push(self.full_name()?);
        }
        Ok(names)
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
