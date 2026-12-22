use crate::{
    ast::{Arg, Expr, PouKind, Stmt, UnOp, VarClass},
    builtins::StdFb,
    il,
    il_writer::{Done, IlWriter, is_operand},
    names::{self},
    value::Value,
    visitor::Visitor,
};

impl<'a> IlWriter<'a> {
    pub(super) fn stmts(&mut self, stmts: &[Stmt]) -> Done {
        stmts.iter().try_for_each(|stmt| self.visit_stmt(stmt))
    }

    /// The labels of one more statement: `while3`, `while3_end`.
    pub(super) fn labels<const N: usize>(&mut self, of: &str, parts: [&str; N]) -> [String; N] {
        self.number += 1;
        parts.map(|part| format!("{of}{}{part}", self.number))
    }

    /// The statements of a loop whose `CONTINUE` goes to `next` and whose `EXIT` to `end`.
    pub(super) fn looping(&mut self, next: &str, end: &str, body: &[Stmt]) -> Done {
        self.loops.push((next.to_owned(), end.to_owned()));
        let done = self.stmts(body);
        self.loops.pop();
        done
    }

    /// Where `EXIT` goes, or `CONTINUE`.
    pub(super) fn way_out(&self, exit: bool) -> Done<String> {
        let (next, end) = { self.loops.last() }.ok_or("EXIT or CONTINUE is in no loop")?;
        Ok(if exit { end } else { next }.clone())
    }

    /// A call of a function block or a method.
    pub(super) fn cal(&mut self, op: &str, callee: &Expr, args: &[Arg]) -> Done {
        let target = self.text(callee);
        let base = matches!(callee, Expr::Name(name, _) if name == "SUPER");
        if args.is_empty() && !base {
            self.op(op, &target);
            return Ok(());
        }
        let params = self.params(callee, args)?;
        self.calling(format!("{op:<6} {target}("), params);
        Ok(())
    }

    /// Whether `callee` is a function block or a method, not a function.
    pub(super) fn is_block(&self, callee: &Expr) -> bool {
        match callee {
            Expr::Name(name, _) => name == "SUPER" || self.names.var(name).is_some(),
            Expr::Member(..) => {
                !{ self.names.called(callee) }.is_some_and(|pou| pou.kind == PouKind::Function)
            }
            Expr::Index(..) | Expr::Deref(..) => true,
            _ => false,
        }
    }

    /// `counter(CU := up)` as `CU counter`, the call of a standard function block by the one
    /// input it gives: the input and its value.
    pub(super) fn input<'e>(&self, callee: &Expr, args: &'e [Arg]) -> Option<(String, &'e Expr)> {
        let (Expr::Name(name, _), [arg]) = (callee, args) else {
            return None;
        };
        let ty = names::named(&self.names.var(name)?.0.ty)?;
        let (input, value) = (arg.name.as_ref()?, arg.value.as_ref()?);
        let takes = { StdFb::lookup(ty)?.fields().iter() }
            .any(|field| field.name == input && field.class == VarClass::Input);
        (takes && il::INPUTS.contains(&input.as_str())).then(|| (input.clone(), value))
    }

    /// `IF c THEN x := TRUE; END_IF;` as one instruction on the current result, `S x`: an `IF`
    /// of one statement that sets or resets a variable, calls a function block, returns or
    /// leaves a loop. Whether it was one.
    pub(super) fn at_once(&mut self, condition: &Expr, single: &Stmt) -> Done<bool> {
        match single {
            Stmt::Assign(target, Expr::Lit(Value::Bool(set), _), _) if is_operand(target) => {
                self.visit_expr(condition)?;
                self.op(if *set { "S" } else { "R" }, &self.text(target));
            }
            Stmt::Call(Expr::Call(callee, args, _), _) if self.is_block(callee) => {
                let itself = self.condition(condition)?;
                self.cal(if itself { "CALC" } else { "CALCN" }, callee, args)?;
            }
            Stmt::Return(_) => {
                let itself = self.condition(condition)?;
                self.op(if itself { "RETC" } else { "RETCN" }, "");
            }
            Stmt::Exit(_) | Stmt::Continue(_) => {
                let to = self.way_out(matches!(single, Stmt::Exit(_)))?;
                self.jump_if(condition, true, &to)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Leaves a condition, or what it is the opposite of, in the current result: whether it is
    /// the condition itself.
    fn condition(&mut self, condition: &Expr) -> Done<bool> {
        let (condition, itself) = match condition {
            Expr::Unary(UnOp::Not, opposite, _) => (&**opposite, false),
            _ => (condition, true),
        };
        self.visit_expr(condition).map(|()| itself)
    }

    /// A jump to `to` when the condition is `holds`.
    pub(super) fn jump_if(&mut self, condition: &Expr, holds: bool, to: &str) -> Done {
        let itself = self.condition(condition)?;
        self.jump(if itself == holds { "JMPC" } else { "JMPCN" }, to);
        Ok(())
    }

    /// What has the value of `value` from now on: a constant itself, else a variable for it.
    pub(super) fn kept(&mut self, value: &Expr, ty: Option<String>, name: &str) -> Done<Expr> {
        if self.is_constant(value) {
            return Ok(value.clone());
        }
        let Some(ty) = ty else {
            let value = self.text(value);
            return Err(format!(
                "the type of {value} is not known here, for a variable that keeps it"
            ));
        };
        let mut name = name.to_owned();
        while self.names.var(&name.to_uppercase()).is_some() {
            name.push('_');
        }
        self.temps.push((name.clone(), ty));
        let kept = Expr::Name(name, value.pos());
        self.visit_assign(&kept, value, value.pos())?;
        Ok(kept)
    }
}
