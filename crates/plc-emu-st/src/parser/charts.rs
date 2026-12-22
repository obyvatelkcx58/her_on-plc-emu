use crate::{
    Error, Pos,
    ast::{Access, Expr, Stmt, TypeRef, Unit, VarBlock, VarClass, VarDecl},
    chart::{self, Chart},
    il,
    lexer::Tok,
    parser::Parser,
};

impl<'a> Parser<'a> {
    /// Whether a step or a transition of a chart begins here, or one of its actions.
    pub(super) fn chart_ahead(&self) -> bool {
        ["INITIAL_STEP", "STEP", "TRANSITION", "ACTION"]
            .iter()
            .any(|word| self.is_clause(word))
            || (self.is_word("TRANSITION") && *self.peek_at(1) == Tok::LParen)
    }

    /// A chart: its steps, transitions and actions, made into statements; its variables go to
    /// `blocks`. What its transitions and actions say may be in IL.
    pub(super) fn chart(
        &mut self,
        unit: &Unit,
        blocks: &mut Vec<VarBlock>,
    ) -> Result<Vec<Stmt>, Error> {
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
}
