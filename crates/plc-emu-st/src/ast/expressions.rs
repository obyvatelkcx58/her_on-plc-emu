use std::fmt;

use crate::{Direct, Pos, value::Value};

/// A one-operand operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    /// `-`
    Neg,
    /// `NOT`
    Not,
}

/// A two-operand operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    /// `+`
    Add,
    /// `-`
    Sub,
    /// `*`
    Mul,
    /// `/`
    Div,
    /// `MOD`
    Mod,
    /// `**`
    Pow,
    /// `=`
    Eq,
    /// `<>`
    Ne,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
    /// `AND`, `&`
    And,
    /// `OR`
    Or,
    /// `XOR`
    Xor,
}

impl BinOp {
    /// How the source writes it.
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Mod => "MOD",
            BinOp::Pow => "**",
            BinOp::Eq => "=",
            BinOp::Ne => "<>",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::And => "AND",
            BinOp::Or => "OR",
            BinOp::Xor => "XOR",
        }
    }
}

/// An expression.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// A literal.
    Lit(Value, Pos),
    /// `WORD#16#FF`: a literal of a type.
    Typed(String, Value, Pos),
    /// A name: a variable, a constant, an enumeration value.
    Name(String, Pos),
    /// A direct address: `%MW100`.
    Direct(Direct, Pos),
    /// `base.name`
    Member(Box<Expr>, String, Pos),
    /// `Mode#RUN`: a value of an enumeration, named with its type.
    EnumValue(String, String, Pos),
    /// `base.3`, `base.%X3`, `base.%B1`: a part of an integer, so many bits wide, the first such
    /// part being 0.
    Part(Box<Expr>, u8, u8, Pos),
    /// `base[i, j]`: an element of an array, or a character of a string.
    Index(Box<Expr>, Vec<Expr>, Pos),
    /// `base^`: what a reference refers to.
    Deref(Box<Expr>, Pos),
    /// `-x`, `NOT x`
    Unary(UnOp, Box<Expr>, Pos),
    /// `a + b`
    Binary(BinOp, Box<Expr>, Box<Expr>, Pos),
    /// `callee(args)`: a function, a function block instance or a method.
    Call(Box<Expr>, Vec<Arg>, Pos),
}

impl Expr {
    /// Where it starts.
    pub fn pos(&self) -> Pos {
        match self {
            Expr::Lit(_, pos)
            | Expr::Typed(_, _, pos)
            | Expr::Name(_, pos)
            | Expr::Direct(_, pos)
            | Expr::Member(_, _, pos)
            | Expr::EnumValue(_, _, pos)
            | Expr::Part(_, _, _, pos)
            | Expr::Index(_, _, pos)
            | Expr::Deref(_, pos)
            | Expr::Unary(_, _, pos)
            | Expr::Binary(_, _, _, pos)
            | Expr::Call(_, _, pos) => *pos,
        }
    }
}

impl Expr {
    /// The expression in Structured Text, with brackets round what is inside: the parser reads
    /// it back to the same expression. `name` spells each name, given its place, or that of the
    /// dot or the `NOT` before it.
    pub(crate) fn text(&self, name: &dyn Fn(&str, Pos) -> String) -> String {
        let inner = |expr: &Expr| match expr {
            Expr::Binary(..) | Expr::Unary(..) => format!("({})", expr.text(name)),
            _ => expr.text(name),
        };
        let list = |exprs: &[Expr]| {
            let texts: Vec<String> = exprs.iter().map(|expr| expr.text(name)).collect();
            texts.join(", ")
        };
        match self {
            Expr::Lit(value, _) => literal(value),
            Expr::Typed(ty, value, pos) => format!("{}#{}", name(ty, *pos), literal(value)),
            Expr::Name(word, pos) => name(word, *pos),
            Expr::Direct(direct, _) => direct.to_string(),
            Expr::EnumValue(ty, value, pos) => {
                format!("{}#{}", name(ty, *pos), name(value, *pos))
            }
            Expr::Member(base, member, pos) => format!("{}.{}", inner(base), name(member, *pos)),
            Expr::Part(base, width, index, _) => {
                let size = match width {
                    1 => 'X',
                    8 => 'B',
                    16 => 'W',
                    _ => 'D',
                };
                format!("{}.%{size}{index}", inner(base))
            }
            Expr::Index(base, indices, _) => format!("{}[{}]", inner(base), list(indices)),
            Expr::Deref(base, _) => format!("{}^", inner(base)),
            Expr::Unary(UnOp::Neg, operand, _) => format!("-{}", inner(operand)),
            Expr::Unary(UnOp::Not, operand, _) => format!("NOT {}", inner(operand)),
            Expr::Binary(op, left, right, _) => {
                format!("{} {} {}", inner(left), op.symbol(), inner(right))
            }
            Expr::Call(callee, args, _) => {
                let args: Vec<String> = { args.iter() }
                    .map(|arg| {
                        let value = arg.value.as_ref().map(|value| value.text(name));
                        let value = value.unwrap_or_default();
                        match &arg.name {
                            None => value,
                            Some(parameter) if arg.output => {
                                let not = if arg.negated { "NOT " } else { "" };
                                format!("{not}{} => {value}", name(parameter, arg.pos))
                            }
                            Some(parameter) => format!("{} := {value}", name(parameter, arg.pos)),
                        }
                    })
                    .collect();
                format!("{}({})", callee.text(name), args.join(", "))
            }
        }
    }
}

/// A literal in Structured Text: a real number with its point, a text in its quotes.
fn literal(value: &Value) -> String {
    match value {
        Value::Real(x) => format!("{x:?}"),
        Value::Str(text) => {
            let mut out = String::from("'");
            for c in text.chars() {
                match c {
                    '$' | '\'' => out.extend(['$', c]),
                    '\n' => out.push_str("$N"),
                    c if c.is_control() => out.push_str(&format!("${{{:X}}}", u32::from(c))),
                    c => out.push(c),
                }
            }
            out + "'"
        }
        value => value.to_string(),
    }
}

/// The expression as the source would write it, with brackets round what is inside: what a
/// failed `ASSERT` reports.
impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text(&|name, _| name.to_owned()))
    }
}

/// An argument of a call: `expr`, `name := expr`, `name => variable` or `NOT name => variable`.
#[derive(Debug, Clone, PartialEq)]
pub struct Arg {
    /// The parameter's name, when the call gives it.
    pub name: Option<String>,
    /// `=>`: the parameter is an output.
    pub output: bool,
    /// `NOT name => variable`: the variable takes the opposite of the output.
    pub negated: bool,
    /// The value, or the variable an output goes to; an output may be left unconnected.
    pub value: Option<Expr>,
    /// Where it is.
    pub pos: Pos,
}
