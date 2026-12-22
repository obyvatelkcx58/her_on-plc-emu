use crate::{
    Pos,
    ast::{BinOp, Expr},
    builtins::Builtin,
    value::{self},
};

/// `left op right`
pub(super) fn binary(op: BinOp, left: &Expr, right: &Expr) -> Expr {
    let pos = left.pos();
    Expr::Binary(op, Box::new(left.clone()), Box::new(right.clone()), pos)
}

/// The place of the first word of `expr`: the tree has that of its operator, or of its dot.
pub(super) fn start(expr: &Expr) -> Pos {
    match expr {
        Expr::Member(base, ..)
        | Expr::Part(base, ..)
        | Expr::Index(base, ..)
        | Expr::Deref(base, _)
        | Expr::Call(base, ..)
        | Expr::Binary(_, base, ..) => start(base),
        _ => expr.pos(),
    }
}

/// Whether IL takes `expr` as an operand as it is: a literal, or a variable, an element or a
/// member of one.
pub(super) fn is_operand(expr: &Expr) -> bool {
    match expr {
        Expr::Lit(..)
        | Expr::Typed(..)
        | Expr::Name(..)
        | Expr::Direct(..)
        | Expr::EnumValue(..) => true,
        Expr::Member(base, ..)
        | Expr::Part(base, ..)
        | Expr::Deref(base, _)
        | Expr::Index(base, ..) => is_operand(base),
        Expr::Unary(..) | Expr::Binary(..) | Expr::Call(..) => false,
    }
}

/// The instruction for `op`.
pub(super) fn instruction(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "ADD",
        BinOp::Sub => "SUB",
        BinOp::Mul => "MUL",
        BinOp::Div => "DIV",
        BinOp::Mod => "MOD",
        BinOp::Pow => "EXPT",
        BinOp::Eq => "EQ",
        BinOp::Ne => "NE",
        BinOp::Lt => "LT",
        BinOp::Le => "LE",
        BinOp::Gt => "GT",
        BinOp::Ge => "GE",
        BinOp::And => "AND",
        BinOp::Or => "OR",
        BinOp::Xor => "XOR",
    }
}

/// The operator that the function `name` is: `ADD(a, b)` is `a + b`.
pub(super) fn operator(name: &str) -> Option<BinOp> {
    [
        BinOp::Add,
        BinOp::Sub,
        BinOp::Mul,
        BinOp::Div,
        BinOp::Mod,
        BinOp::Eq,
        BinOp::Ne,
        BinOp::Lt,
        BinOp::Le,
        BinOp::Gt,
        BinOp::Ge,
        BinOp::And,
        BinOp::Or,
        BinOp::Xor,
    ]
    .into_iter()
    .find(|op| instruction(*op) == name)
}

/// Whether the function of `op` takes more than two values, each on the result of those before.
pub(super) fn is_extensible(op: BinOp) -> bool {
    matches!(
        op,
        BinOp::Add | BinOp::Mul | BinOp::And | BinOp::Or | BinOp::Xor
    )
}

/// The value of an integer literal.
pub(super) fn integer(expr: &Expr) -> Option<i128> {
    match expr {
        Expr::Lit(value, _) | Expr::Typed(_, value, _) => value::exact(value),
        _ => None,
    }
}

/// The names of the parameters of a standard function called with `count` values, none of them
/// an output; none when they are not known here, or when IL has an operator of its name.
pub(super) fn standard(name: &str, count: usize) -> Vec<(String, bool)> {
    use Builtin::*;
    let function = Builtin::lookup(name).or_else(|| Some(Builtin::typed(name)?.0));
    let names = match function {
        Some(
            function @ (Limit | Sel | Mux | Min | Max | Expt | Concat | Find | Shl | Shr | Rol
            | Ror | Left | Right | Mid | Delete | Insert | Replace | Atan2),
        ) => function.inputs(count),
        _ => Vec::new(),
    };
    match names.len() == count {
        true => names.into_iter().map(|name| (name, false)).collect(),
        false => Vec::new(),
    }
}
