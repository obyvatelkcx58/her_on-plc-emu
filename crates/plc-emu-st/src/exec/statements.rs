use crate::{
    Error, Pos,
    code::{Assert, Check, Stmt},
    exec::{Exec, Fault, Flow},
    value::{self, Value},
};

impl<'a> Exec<'a> {
    pub(super) fn block(&mut self, stmts: &[Stmt]) -> Result<Flow, Fault> {
        let interrupted = self
            .program
            .filter(|program| !self.code.programs[*program].interrupts.is_empty());
        for stmt in stmts {
            if let Some(program) = interrupted {
                self.interrupt(program)?;
            }
            match self.stmt(stmt)? {
                Flow::Next => {}
                other => return Ok(other),
            }
        }
        Ok(Flow::Next)
    }

    fn stmt(&mut self, stmt: &Stmt) -> Result<Flow, Fault> {
        match stmt {
            Stmt::Assign(place, ir) => {
                let value = self.eval(ir)?;
                self.store(place, value)?;
            }
            Stmt::Invoke(call) => {
                self.call(call)?;
            }
            Stmt::Eval(ir) => {
                self.eval(ir)?;
            }
            Stmt::If(arms, otherwise) => {
                for (condition, body) in arms {
                    self.count.bit += 1;
                    if self.truth(condition, Pos::default())? {
                        return self.block(body);
                    }
                }
                return self.block(otherwise);
            }
            Stmt::Case(selector, arms, otherwise, pos) => {
                let selector = self.eval(selector)?;
                for (labels, body) in arms {
                    self.count.word += 1;
                    for (low, high) in labels {
                        match value::within(&selector, low, high) {
                            Some(true) => return self.block(body),
                            Some(false) => {}
                            None => {
                                let kind = selector.kind();
                                let problem = format!("CASE has no labels for {kind}");
                                return Err(Fault::new(*pos, problem));
                            }
                        }
                    }
                }
                return self.block(otherwise);
            }
            Stmt::For {
                var,
                from,
                to,
                by,
                body,
                pos,
            } => {
                let integer = |value: Value| {
                    value::exact(&value).ok_or_else(|| Fault::new(*pos, "FOR counts with integers"))
                };
                let from = self.eval(from)?;
                let to = integer(self.eval(to)?)?;
                let by = match by {
                    Some(by) => integer(self.eval(by)?)?,
                    None => 1,
                };
                if by == 0 {
                    return Err(Fault::new(*pos, "FOR ... BY 0 never ends"));
                }
                self.store(var, from)?;
                let limits = var.value_type().limits().unwrap_or((i128::MIN, i128::MAX));
                loop {
                    let at = integer(self.load(var)?)?;
                    // The comparison with the end, the jump, the step.
                    self.count.word += 2;
                    self.count.bit += 1;
                    if (by > 0 && at > to) || (by < 0 && at < to) {
                        break;
                    }
                    self.tick(*pos)?;
                    match self.block(body)? {
                        Flow::Exit => break,
                        Flow::Return => return Ok(Flow::Return),
                        Flow::Next | Flow::Continue => {}
                    }
                    let next = integer(self.load(var)?)? + by;
                    // Past the last value of its type there is none to store: the loop is over.
                    if (by > 0 && next > to.max(limits.1)) || (by < 0 && next < to.min(limits.0)) {
                        break;
                    }
                    self.store(var, value::whole(next))?;
                }
            }
            Stmt::While(condition, body, pos) => {
                while self.truth(condition, *pos)? {
                    self.count.bit += 1;
                    self.tick(*pos)?;
                    match self.block(body)? {
                        Flow::Exit => break,
                        Flow::Return => return Ok(Flow::Return),
                        Flow::Next | Flow::Continue => {}
                    }
                }
            }
            Stmt::Repeat(body, condition, pos) => loop {
                self.count.bit += 1;
                self.tick(*pos)?;
                match self.block(body)? {
                    Flow::Exit => break,
                    Flow::Return => return Ok(Flow::Return),
                    Flow::Next | Flow::Continue => {}
                }
                if self.truth(condition, *pos)? {
                    break;
                }
            },
            Stmt::Exit => return Ok(Flow::Exit),
            Stmt::Continue => return Ok(Flow::Continue),
            Stmt::Return => return Ok(Flow::Return),
            Stmt::Assert(assert) => self.assert(assert)?,
        }
        Ok(Flow::Next)
    }

    /// An `ASSERT`: the host hears of it when it fails, and the program goes on.
    fn assert(&mut self, assert: &Assert) -> Result<(), Fault> {
        self.count.bit += 1;
        let failed = match &assert.check {
            Check::Holds(condition) => (!self.truth(condition, assert.pos)?)
                .then(|| format!("ASSERT {} failed", assert.text)),
            Check::Compare(op, left, right) => {
                let (left, right) = (self.eval(left)?, self.eval(right)?);
                let holds = value::binary(*op, left.clone(), right.clone())
                    .map_err(|message| Fault::new(assert.pos, message))?;
                (holds != Value::Bool(true)).then(|| {
                    format!(
                        "ASSERT {} failed: {left} {} {right}",
                        assert.text,
                        op.symbol()
                    )
                })
            }
        };
        if let Some(message) = failed {
            self.host
                .assertion(&Error::new(&assert.file, assert.pos, message));
        }
        Ok(())
    }
}
