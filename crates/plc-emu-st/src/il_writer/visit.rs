use std::cmp::Ordering;

use crate::{
    Pos,
    ast::{Arg, BinOp, CaseLabel, Expr, Stmt, UnOp},
    il,
    il_writer::{Done, IlWriter, binary, integer, is_extensible, is_operand, operator},
    value::{self, Value},
    visitor::Visitor,
};

impl Visitor for IlWriter<'_> {
    type StmtOutput = Done;
    type ExprOutput = Done;

    // ------------------------------------------------------------------------- statements

    fn visit_assign(&mut self, target: &Expr, value: &Expr, _: Pos) -> Done {
        let place = self.text(target);
        if !is_operand(target) {
            return Err(format!("IL stores into no {place}"));
        }
        match value {
            Expr::Unary(UnOp::Not, opposite, _) if !is_operand(opposite) => {
                self.visit_expr(opposite)?;
                self.op("STN", &place);
            }
            _ => {
                self.visit_expr(value)?;
                self.op("ST", &place);
            }
        }
        Ok(())
    }

    fn visit_refer(&mut self, _: &Expr, _: &Expr, _: Pos) -> Done {
        Err("IL has no instruction for REF=".into())
    }

    fn visit_attempt(&mut self, target: &Expr, value: &Expr, _: Pos) -> Done {
        self.visit_expr(value)?;
        self.op("ST?", &self.text(target));
        Ok(())
    }

    /// A call for what it does. A function is called as it is for its value: the result that
    /// nothing uses is a statement of its own when IL is read.
    fn visit_call_stmt(&mut self, call: &Expr, _: Pos) -> Done {
        let Expr::Call(callee, args, _) = call else {
            return Err(format!("{} is not a call", self.text(call)));
        };
        if !self.is_block(callee) {
            return self.visit_expr(call);
        }
        if let Some((input, value)) = self.input(callee, args) {
            self.visit_expr(value)?;
            self.op(&input, &self.text(callee));
            return Ok(());
        }
        self.cal("CAL", callee, args)
    }

    /// `IF`: a jump past each arm whose condition does not hold, and from its end past the rest.
    fn visit_if(&mut self, arms: &[(Expr, Vec<Stmt>)], otherwise: &[Stmt]) -> Done {
        if let ([(condition, body)], []) = (arms, otherwise)
            && let [single] = body.as_slice()
            && self.at_once(condition, single)?
        {
            return Ok(());
        }
        let [arm, other, end] = self.labels("if", ["_", "_else", "_end"]);
        for (at, (condition, body)) in arms.iter().enumerate() {
            let next = match at + 1 < arms.len() {
                true => format!("{arm}{}", at + 2),
                false if otherwise.is_empty() => end.clone(),
                false => other.clone(),
            };
            self.jump_if(condition, false, &next)?;
            self.stmts(body)?;
            if next != end {
                self.jump("JMP", &end);
                self.label(&next);
            }
        }
        self.stmts(otherwise)?;
        self.label(&end);
        Ok(())
    }

    /// `CASE`: the selector compared with one label after the other, each a jump to its arm.
    fn visit_case(
        &mut self,
        selector: &Expr,
        arms: &[(Vec<CaseLabel>, Vec<Stmt>)],
        otherwise: &[Stmt],
        _: Pos,
    ) -> Done {
        let [arm, other, end] = self.labels("case", ["_", "_else", "_end"]);
        let selector = match self.is_pure(selector) {
            true => selector.clone(),
            false => {
                let ty = self.type_of(selector);
                self.kept(selector, ty, &format!("_case{}", self.number))?
            }
        };
        for (at, (labels, _)) in arms.iter().enumerate() {
            for label in labels {
                let chosen = match label {
                    CaseLabel::One(value) => binary(BinOp::Eq, &selector, value),
                    CaseLabel::Range(low, high) => binary(
                        BinOp::And,
                        &binary(BinOp::Ge, &selector, low),
                        &binary(BinOp::Le, &selector, high),
                    ),
                };
                self.jump_if(&chosen, true, &format!("{arm}{}", at + 1))?;
            }
        }
        self.jump("JMP", if otherwise.is_empty() { &end } else { &other });
        for (at, (_, body)) in arms.iter().enumerate() {
            self.label(&format!("{arm}{}", at + 1));
            self.stmts(body)?;
            self.jump("JMP", &end);
        }
        if !otherwise.is_empty() {
            self.label(&other);
            self.stmts(otherwise)?;
        }
        self.label(&end);
        Ok(())
    }

    /// `FOR`: the counter compared with the end before every turn, and moved by the step after
    /// it. The end and the step are what they are when the loop starts.
    fn visit_for(
        &mut self,
        var: &Expr,
        from: &Expr,
        to: &Expr,
        by: Option<&Expr>,
        body: &[Stmt],
        pos: Pos,
    ) -> Done {
        let [top, next, end] = self.labels("for", ["", "_next", "_end"]);
        let number = self.number;
        let one = Expr::Lit(Value::Int(1), var.pos());
        let by = by.unwrap_or(&one);
        // A FOR works out its start, its end and its step, in this order, and then sets the
        // counter. The start has a variable too when one of them may change what another reads.
        let constant = self.is_constant(to) && self.is_constant(by);
        let pure = [from, to, by].iter().all(|value| self.is_pure(value));
        let from = match constant || pure {
            true => from.clone(),
            false => {
                let ty = self.type_of(var);
                self.kept(from, ty, &format!("_for{number}_from"))?
            }
        };
        let ty = self.type_of(to).or_else(|| self.type_of(var));
        let to = self.kept(to, ty, &format!("_for{number}_to"))?;
        let ty = self.type_of(by).or_else(|| self.type_of(var));
        let by = self.kept(by, ty, &format!("_for{number}_by"))?;
        let sign = integer(&by).map(|by| by.cmp(&0));
        if sign == Some(Ordering::Equal) {
            return Err("FOR ... BY 0 never ends".into());
        }
        let beyond = |up: &Expr, down: &Expr| match sign {
            Some(Ordering::Greater) => binary(BinOp::Gt, var, up),
            Some(_) => binary(BinOp::Lt, var, down),
            // by > 0 AND var > up OR by < 0 AND var < down
            None => {
                let zero = Expr::Lit(Value::Int(0), var.pos());
                let [up, down] = [(BinOp::Gt, up), (BinOp::Lt, down)].map(|(op, end)| {
                    binary(BinOp::And, &binary(op, &by, &zero), &binary(op, var, end))
                });
                binary(BinOp::Or, &up, &down)
            }
        };
        let past = beyond(&to, &to);
        // A step that the type of the counter has no value for is not taken: the loop is over.
        // Constants show whether there is one.
        let Some((low, high)) = self.limits(var) else {
            let var = self.text(var);
            return Err(format!(
                "the type of {var} is not known here, for the end of its FOR"
            ));
        };
        let fits = |n: i128| (low..=high).contains(&n);
        let literal = |n: i128| Expr::Lit(value::whole(n), var.pos());
        let last = match (integer(&to), integer(&by)) {
            (Some(to), Some(by)) if fits(to + by) || !fits(to) => None,
            (_, Some(by)) if by > 0 => {
                let from = literal((high - by + 1).max(low));
                Some(binary(BinOp::Ge, var, &from))
            }
            (_, Some(by)) => {
                let from = literal((low - by - 1).min(high));
                Some(binary(BinOp::Le, var, &from))
            }
            (_, None) => {
                let [up, down] = [high, low].map(|end| binary(BinOp::Sub, &literal(end), &by));
                Some(beyond(&up, &down))
            }
        };
        self.visit_assign(var, &from, pos)?;
        self.label(&top);
        self.jump_if(&past, true, &end)?;
        self.looping(&next, &end, body)?;
        self.label(&next);
        if let Some(last) = last {
            self.jump_if(&last, true, &end)?;
        }
        self.visit_assign(var, &binary(BinOp::Add, var, &by), pos)?;
        self.jump("JMP", &top);
        self.label(&end);
        Ok(())
    }

    fn visit_while(&mut self, condition: &Expr, body: &[Stmt], _: Pos) -> Done {
        let [top, end] = self.labels("while", ["", "_end"]);
        self.label(&top);
        self.jump_if(condition, false, &end)?;
        self.looping(&top, &end, body)?;
        self.jump("JMP", &top);
        self.label(&end);
        Ok(())
    }

    fn visit_repeat(&mut self, body: &[Stmt], condition: &Expr, _: Pos) -> Done {
        let [top, next, end] = self.labels("repeat", ["", "_next", "_end"]);
        self.label(&top);
        self.looping(&next, &end, body)?;
        self.label(&next);
        self.jump_if(condition, false, &top)?;
        self.label(&end);
        Ok(())
    }

    fn visit_exit(&mut self, _: Pos) -> Done {
        let to = self.way_out(true)?;
        self.jump("JMP", &to);
        Ok(())
    }

    fn visit_continue(&mut self, _: Pos) -> Done {
        let to = self.way_out(false)?;
        self.jump("JMP", &to);
        Ok(())
    }

    fn visit_return(&mut self, _: Pos) -> Done {
        self.op("RET", "");
        Ok(())
    }

    // ------------------------------------------------------------------------ expressions

    fn visit_operand(&mut self, expr: &Expr) -> Done {
        if is_operand(expr) {
            self.op("LD", &self.text(expr));
        } else {
            self.fragment(expr, "IL takes no part of what a call gives");
        }
        Ok(())
    }

    fn visit_unary(&mut self, _: &Expr, op: UnOp, operand: &Expr) -> Done {
        match op {
            UnOp::Not if is_operand(operand) => self.op("LDN", &self.text(operand)),
            UnOp::Not => {
                self.visit_expr(operand)?;
                self.op("NOT", "");
            }
            UnOp::Neg => {
                self.visit_expr(operand)?;
                self.op("MUL", "-1");
            }
        }
        Ok(())
    }

    fn visit_binary(&mut self, expr: &Expr, op: BinOp, left: &Expr, right: &Expr) -> Done {
        // EXPT is a function, and takes no operand in parentheses.
        if op == BinOp::Pow && !is_operand(right) {
            let args = [left, right].map(|value| Arg {
                name: None,
                output: false,
                negated: false,
                value: Some(value.clone()),
                pos: expr.pos(),
            });
            let params = self.params(&Expr::Name("EXPT".into(), expr.pos()), &args)?;
            self.calling("EXPT(".into(), params);
            return Ok(());
        }
        self.visit_expr(left)?;
        self.apply(op, right)
    }

    /// A call of a function or a method for its value.
    fn visit_call(&mut self, expr: &Expr, callee: &Expr, args: &[Arg]) -> Done {
        if !is_operand(callee) {
            self.fragment(expr, "IL calls no method of what a call gives");
            return Ok(());
        }
        let name = self.text(callee);
        let upper = match callee {
            Expr::Name(upper, _) => upper.as_str(),
            _ => "",
        };
        let values: Vec<&Expr> = args.iter().filter_map(|arg| arg.value.as_ref()).collect();
        let positional = args.iter().all(|arg| arg.name.is_none());
        // ADD(IN1 := a, IN2 := b) is a + b too.
        let in_order = { args.iter().enumerate() }.all(|(at, arg)| match &arg.name {
            Some(name) => upper == "NOT" || *name == format!("IN{}", at + 1),
            None => true,
        });
        match (operator(upper), values.as_slice()) {
            (Some(op), [first, rest @ ..])
                if in_order && (rest.len() == 1 || (is_extensible(op) && !rest.is_empty())) =>
            {
                self.visit_expr(first)?;
                rest.iter().try_for_each(|value| self.apply(op, value))?;
            }
            (None, [value]) if upper == "NOT" && in_order => {
                self.visit_expr(value)?;
                self.op("NOT", "");
            }
            _ if il::is_operator(upper) => {
                self.fragment(expr, &format!("{name} is an instruction of IL"));
            }
            (_, [first, rest @ ..]) if positional && rest.iter().all(|value| is_operand(value)) => {
                self.visit_expr(first)?;
                let rest: Vec<String> = rest.iter().map(|value| self.text(value)).collect();
                self.op(&name, &rest.join(", "));
            }
            _ => {
                let params = self.params(callee, args)?;
                self.calling(format!("{name}("), params);
            }
        }
        Ok(())
    }
}
