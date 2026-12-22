use crate::{
    Error, Pos,
    ast::{CaseLabel, Expr, Stmt},
    lexer::Tok,
    parser::{BLOCK_ENDS, MEMBERS, Parser},
};

impl<'a> Parser<'a> {
    pub(super) fn stmts(&mut self) -> Result<Vec<Stmt>, Error> {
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
}
