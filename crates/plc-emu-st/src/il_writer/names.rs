use crate::{
    Pos,
    ast::{BinOp, Expr, TypeRef},
    builtins::Builtin,
    il_writer::{IlWriter, integer},
    names::{self},
    value::{Type, Value},
};

impl<'a> IlWriter<'a> {
    pub(super) fn text(&self, expr: &Expr) -> String {
        expr.text(&|name, pos| self.word(name, pos))
    }

    /// A name as the file spells it at `pos`, or right after a dot or a `NOT` there.
    pub(super) fn word(&self, name: &str, pos: Pos) -> String {
        { self.spelled.range(pos..).take(2) }
            .map(|(_, word)| word)
            .find(|word| word.to_uppercase() == name)
            .map_or_else(|| name.to_owned(), String::clone)
    }

    /// The type of the value of `expr`, where the file says it and it has a name.
    pub(super) fn type_of(&self, expr: &Expr) -> Option<String> {
        if let Some(ty) = self.names.type_of(expr) {
            let pos = match &ty {
                TypeRef::Named(_, pos) => *pos,
                _ => Pos::default(),
            };
            return names::named(&ty).map(|name| self.word(name, pos));
        }
        match expr {
            Expr::Call(callee, ..) => {
                let Expr::Name(name, _) = &**callee else {
                    return None;
                };
                let (_, to) = name.rsplit_once("_TO_")?;
                Type::elementary(to).map(|_| to.to_owned())
            }
            // An integer on one of its type, or on a number, is of its type.
            Expr::Binary(
                BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod,
                left,
                right,
                _,
            ) => {
                let number = |expr: &Expr| matches!(expr, Expr::Lit(Value::Int(_), _));
                let (of_left, of_right) = (self.type_of(left), self.type_of(right));
                let ty = if of_left == of_right || number(right) {
                    of_left?
                } else if number(left) {
                    of_right?
                } else {
                    return None;
                };
                let known = Type::elementary(&ty.to_uppercase());
                matches!(known, Some(Type::Int { .. })).then_some(ty)
            }
            _ => None,
        }
    }

    /// The lowest and the highest value of the integer variable `var`, where the file says them.
    pub(super) fn limits(&self, var: &Expr) -> Option<(i128, i128)> {
        match self.names.plain(self.names.type_of(var)?) {
            TypeRef::Named(name, _) => Type::elementary(&name)?.limits(),
            TypeRef::Subrange(_, low, high, _) => integer(&low).zip(integer(&high)),
            _ => None,
        }
    }

    /// Whether `expr` is a constant: a literal, or a variable declared `CONSTANT`.
    pub(super) fn is_constant(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Lit(..) | Expr::Typed(..) | Expr::EnumValue(..) => true,
            Expr::Name(name, _) => self.names.var(name).is_some_and(|(_, constant)| constant),
            _ => false,
        }
    }

    /// Whether working `expr` out once more gives the same and changes nothing: it calls no
    /// function but a standard one whose value depends on its arguments alone.
    pub(super) fn is_pure(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Lit(..)
            | Expr::Typed(..)
            | Expr::Name(..)
            | Expr::Direct(..)
            | Expr::EnumValue(..) => true,
            Expr::Member(base, ..)
            | Expr::Part(base, ..)
            | Expr::Deref(base, _)
            | Expr::Unary(_, base, _) => self.is_pure(base),
            Expr::Index(base, indices, _) => {
                self.is_pure(base) && indices.iter().all(|index| self.is_pure(index))
            }
            Expr::Binary(_, left, right, _) => self.is_pure(left) && self.is_pure(right),
            Expr::Call(callee, args, _) => {
                let Expr::Name(name, _) = &**callee else {
                    return false;
                };
                let standard = name.contains("_TO_")
                    || name.starts_with("TO_")
                    || Builtin::lookup(name).is_some_and(Builtin::is_pure);
                standard
                    && self.names.pou(name).is_none()
                    && args.iter().all(|arg| {
                        !arg.output && arg.value.as_ref().is_some_and(|value| self.is_pure(value))
                    })
            }
        }
    }
}
