//! The visitor of the syntax tree.
//!
//! What goes through the statements and the expressions of a body is a [`Visitor`], with a method
//! for each kind of them: the compiler is one, the writer of Instruction List another.
//! [`Visitor::visit_stmt`] and [`Visitor::visit_expr`] call the method for what is there, and that
//! method visits what is inside, in the order it needs: the condition of a `WHILE` before its
//! statements, that of a `REPEAT` after them.
//!
//! One's own converts a program to any other language: it takes the tree that [`crate::parse`]
//! gives, the body of each [`crate::ast::Pou`], and `tests/visitor.rs` has one that writes C. A
//! body in Instruction List is the same tree. The declarations are fields of the tree to read as
//! they are, and no visitor goes through them.

use crate::{
    Pos,
    ast::{Arg, BinOp, CaseLabel, Expr, Stmt, UnOp},
    value::Value,
};

/// Goes through the tree of a body. A method for a kind of statement takes its parts and where it
/// is; one for a kind of expression takes the expression, which knows where it is, and its parts.
pub trait Visitor {
    /// What a statement comes to.
    type StmtOutput;
    /// What an expression comes to.
    type ExprOutput;

    // ------------------------------------------------------------------------- statements

    /// Any statement, by the method for its kind.
    fn visit_stmt(&mut self, stmt: &Stmt) -> Self::StmtOutput {
        match stmt {
            Stmt::Assign(target, value, pos) => self.visit_assign(target, value, *pos),
            Stmt::Refer(target, value, pos) => self.visit_refer(target, value, *pos),
            Stmt::Attempt(target, value, pos) => self.visit_attempt(target, value, *pos),
            Stmt::Call(call, pos) => self.visit_call_stmt(call, *pos),
            Stmt::If(arms, otherwise) => self.visit_if(arms, otherwise),
            Stmt::Case(selector, arms, otherwise, pos) => {
                self.visit_case(selector, arms, otherwise, *pos)
            }
            Stmt::For {
                var,
                from,
                to,
                by,
                body,
                pos,
            } => self.visit_for(var, from, to, by.as_ref(), body, *pos),
            Stmt::While(condition, body, pos) => self.visit_while(condition, body, *pos),
            Stmt::Repeat(body, condition, pos) => self.visit_repeat(body, condition, *pos),
            Stmt::Exit(pos) => self.visit_exit(*pos),
            Stmt::Continue(pos) => self.visit_continue(*pos),
            Stmt::Return(pos) => self.visit_return(*pos),
        }
    }

    /// `target := value;`
    fn visit_assign(&mut self, target: &Expr, value: &Expr, pos: Pos) -> Self::StmtOutput;

    /// `target REF= value;`
    fn visit_refer(&mut self, target: &Expr, value: &Expr, pos: Pos) -> Self::StmtOutput;

    /// `target ?= value;`
    fn visit_attempt(&mut self, target: &Expr, value: &Expr, pos: Pos) -> Self::StmtOutput;

    /// A call for what it does: [`Visitor::visit_call`] is for one that gives a value.
    fn visit_call_stmt(&mut self, call: &Expr, pos: Pos) -> Self::StmtOutput;

    /// `IF`: the arms with their conditions, then the `ELSE` statements.
    fn visit_if(&mut self, arms: &[(Expr, Vec<Stmt>)], otherwise: &[Stmt]) -> Self::StmtOutput;

    /// `CASE`: the selector, the arms with their labels, then the `ELSE` statements.
    fn visit_case(
        &mut self,
        selector: &Expr,
        arms: &[(Vec<CaseLabel>, Vec<Stmt>)],
        otherwise: &[Stmt],
        pos: Pos,
    ) -> Self::StmtOutput;

    /// `FOR var := from TO to BY by DO`: the step is 1 when left out.
    fn visit_for(
        &mut self,
        var: &Expr,
        from: &Expr,
        to: &Expr,
        by: Option<&Expr>,
        body: &[Stmt],
        pos: Pos,
    ) -> Self::StmtOutput;

    /// `WHILE condition DO`
    fn visit_while(&mut self, condition: &Expr, body: &[Stmt], pos: Pos) -> Self::StmtOutput;

    /// `REPEAT ... UNTIL condition`
    fn visit_repeat(&mut self, body: &[Stmt], condition: &Expr, pos: Pos) -> Self::StmtOutput;

    /// `EXIT;`
    fn visit_exit(&mut self, pos: Pos) -> Self::StmtOutput;

    /// `CONTINUE;`
    fn visit_continue(&mut self, pos: Pos) -> Self::StmtOutput;

    /// `RETURN;`
    fn visit_return(&mut self, pos: Pos) -> Self::StmtOutput;

    // ------------------------------------------------------------------------ expressions

    /// Any expression, by the method for its kind.
    fn visit_expr(&mut self, expr: &Expr) -> Self::ExprOutput {
        match expr {
            Expr::Lit(value, _) => self.visit_literal(expr, value),
            Expr::Typed(ty, value, _) => self.visit_typed(expr, ty, value),
            Expr::Name(name, _) => self.visit_name(expr, name),
            Expr::EnumValue(ty, value, _) => self.visit_enum_value(expr, ty, value),
            Expr::Member(base, field, _) => self.visit_member(expr, base, field),
            Expr::Direct(..) | Expr::Part(..) | Expr::Index(..) | Expr::Deref(..) => {
                self.visit_operand(expr)
            }
            Expr::Unary(op, operand, _) => self.visit_unary(expr, *op, operand),
            Expr::Binary(op, left, right, _) => self.visit_binary(expr, *op, left, right),
            Expr::Call(callee, args, _) => self.visit_call(expr, callee, args),
        }
    }

    /// What is no operation and no call: a literal, a variable, or a part of one. The five kinds
    /// after it are operands too, and come here unless the visitor has a method for them.
    fn visit_operand(&mut self, expr: &Expr) -> Self::ExprOutput;

    /// `42`, `'text'`, `T#5s`
    fn visit_literal(&mut self, expr: &Expr, _value: &Value) -> Self::ExprOutput {
        self.visit_operand(expr)
    }

    /// `WORD#16#FF`
    fn visit_typed(&mut self, expr: &Expr, _ty: &str, _value: &Value) -> Self::ExprOutput {
        self.visit_operand(expr)
    }

    /// A variable, a constant or a value of an enumeration, by its name alone.
    fn visit_name(&mut self, expr: &Expr, _name: &str) -> Self::ExprOutput {
        self.visit_operand(expr)
    }

    /// `Mode#RUN`
    fn visit_enum_value(&mut self, expr: &Expr, _ty: &str, _value: &str) -> Self::ExprOutput {
        self.visit_operand(expr)
    }

    /// `base.field`
    fn visit_member(&mut self, expr: &Expr, _base: &Expr, _field: &str) -> Self::ExprOutput {
        self.visit_operand(expr)
    }

    /// `-operand`, `NOT operand`
    fn visit_unary(&mut self, expr: &Expr, op: UnOp, operand: &Expr) -> Self::ExprOutput;

    /// `left + right`
    fn visit_binary(
        &mut self,
        expr: &Expr,
        op: BinOp,
        left: &Expr,
        right: &Expr,
    ) -> Self::ExprOutput;

    /// `callee(args)`: a function, or a function block or a method.
    fn visit_call(&mut self, expr: &Expr, callee: &Expr, args: &[Arg]) -> Self::ExprOutput;
}
