use crate::{Pos, ast::Expr};

/// A label of a `CASE` arm.
#[derive(Debug, Clone, PartialEq)]
pub enum CaseLabel {
    /// `5:`
    One(Expr),
    /// `1..5:`
    Range(Expr, Expr),
}

/// A statement.
#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    /// `place := value;`
    Assign(Expr, Expr, Pos),
    /// `reference REF= variable;`
    Refer(Expr, Expr, Pos),
    /// `reference ?= other;`: `NULL` when what the other refers to is of another type.
    Attempt(Expr, Expr, Pos),
    /// `callee(args);`: the expression is an [`Expr::Call`].
    Call(Expr, Pos),
    /// `IF`: the arms with their conditions, then the `ELSE` statements.
    If(Vec<(Expr, Vec<Stmt>)>, Vec<Stmt>),
    /// `CASE`: the selector, the arms with their labels, then the `ELSE` statements.
    Case(Expr, Vec<(Vec<CaseLabel>, Vec<Stmt>)>, Vec<Stmt>, Pos),
    /// `FOR var := from TO to BY by DO`.
    For {
        /// The control variable.
        var: Expr,
        /// Its first value.
        from: Expr,
        /// Its last value.
        to: Expr,
        /// The step, 1 when left out.
        by: Option<Expr>,
        /// The statements.
        body: Vec<Stmt>,
        /// Where it is.
        pos: Pos,
    },
    /// `WHILE cond DO`.
    While(Expr, Vec<Stmt>, Pos),
    /// `REPEAT ... UNTIL cond`.
    Repeat(Vec<Stmt>, Expr, Pos),
    /// `EXIT;`
    Exit(Pos),
    /// `CONTINUE;`
    Continue(Pos),
    /// `RETURN;`
    Return(Pos),
}
