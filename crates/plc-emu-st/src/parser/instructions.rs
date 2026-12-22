use std::collections::HashMap;

use crate::{
    Error, Pos,
    ast::{Pou, Stmt, TypeRef, Unit, VarBlock},
    il,
    lexer::{Tok, tokens},
    names::{self, Names},
    parser::{BLOCK_ENDS, MEMBERS, Parser, RESERVED, parse_expr},
};

impl<'a> Parser<'a> {
    /// Whether what follows is IL: `LD x` begins no statement of ST, and `label: LD x` no
    /// declaration out of its place.
    pub(super) fn instructions_ahead(&self) -> bool {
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
    pub(super) fn instructions(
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
}
