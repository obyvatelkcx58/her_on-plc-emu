use crate::{
    Error, Pos,
    ast::{BinOp, Expr, UnOp},
    builtins::{self},
    code::{Ir, Precision},
    compiler::Compiler,
    value::{self, Type, Value},
    visitor::Visitor,
};

/// The value of an expression that needs nothing but itself.
pub(crate) fn fold(ir: &Ir) -> Option<Value> {
    match ir {
        Ir::Const(value) => Some(value.clone()),
        Ir::Unary(op, operand, width, _) => value::unary(*op, fold(operand)?, *width).ok(),
        Ir::Binary(op, left, right, _) => value::binary(*op, fold(left)?, fold(right)?).ok(),
        Ir::Convert(to, operand, _) => value::convert(to, fold(operand)?).ok(),
        Ir::Real(precision, operand) => Some(value::real(*precision, fold(operand)?)),
        Ir::Transfer(types, operand, _) => value::transfer(&types.0, &types.1, fold(operand)?).ok(),
        Ir::Builtin(call) if call.function.is_pure() && call.en.is_none() && call.eno.is_none() => {
            let args: Option<Vec<Value>> = call.args.iter().map(fold).collect();
            builtins::pure(call.function, &args?, call.width).ok()
        }
        _ => None,
    }
}

pub(super) fn int_width(ty: Option<&Type>) -> Option<(u8, bool)> {
    match ty {
        Some(Type::Int { bits, signed, .. }) => Some((*bits, *signed)),
        _ => None,
    }
}

/// What `op` makes of an operand of type `ty`: logic leaves a bit string one, arithmetic gives a
/// number.
pub(super) fn result_type(op: BinOp, ty: Type) -> Type {
    match ty {
        Type::Int { bits, signed, .. } if !matches!(op, BinOp::And | BinOp::Or | BinOp::Xor) => {
            Type::int(bits, signed)
        }
        other => other.unlimited(),
    }
}

/// The type of `left op right`, as far as the operands' types tell. A literal has none and
/// takes the other operand's.
pub(crate) fn binary_type(op: BinOp, left: Option<Type>, right: Option<Type>) -> Option<Type> {
    use BinOp::{Eq, Ge, Gt, Le, Lt, Ne, Pow};
    match op {
        Eq | Ne | Lt | Le | Gt | Ge => return Some(Type::Bool),
        Pow => return Some(real_type(left.as_ref())),
        _ => {}
    }
    match (left, right) {
        (Some(Type::Time | Type::LTime), Some(Type::Time | Type::LTime)) if op == BinOp::Div => {
            Some(Type::LReal)
        }
        (Some(Type::Date), Some(Type::Date))
        | (Some(Type::Tod), Some(Type::Tod))
        | (Some(Type::Dt), Some(Type::Dt)) => Some(Type::Time),
        (Some(Type::Tod | Type::LTod), Some(Type::Tod | Type::LTod))
        | (Some(Type::Dt | Type::LDt), Some(Type::Dt | Type::LDt)) => Some(Type::LTime),
        (Some(Type::Tod), Some(Type::LTime)) => Some(Type::LTod),
        (Some(Type::Dt), Some(Type::LTime)) => Some(Type::LDt),
        (Some(ty @ (Type::Tod | Type::Dt | Type::LTod | Type::LDt)), _) => Some(ty),
        (Some(Type::LTime), _) | (_, Some(Type::LTime)) => Some(Type::LTime),
        (Some(Type::Time), _) | (_, Some(Type::Time)) => Some(Type::Time),
        (Some(Type::LReal), _) | (_, Some(Type::LReal)) => Some(Type::LReal),
        (Some(Type::Real), _) | (_, Some(Type::Real)) => Some(Type::Real),
        (Some(left @ Type::Int { .. }), Some(right @ Type::Int { .. })) => {
            let width = |ty: &Type| int_width(Some(ty)).map(|(bits, _)| bits);
            let wider = if width(&right) > width(&left) {
                right
            } else {
                left
            };
            Some(result_type(op, wider))
        }
        (Some(ty @ (Type::Int { .. } | Type::Bool)), None)
        | (None, Some(ty @ (Type::Int { .. } | Type::Bool))) => Some(result_type(op, ty)),
        (Some(Type::Bool), Some(Type::Bool)) => Some(Type::Bool),
        _ => None,
    }
}

/// The type of what a function of real numbers makes of one of type `ty`.
pub(super) fn real_type(ty: Option<&Type>) -> Type {
    match ty {
        Some(Type::Real) => Type::Real,
        _ => Type::LReal,
    }
}

/// Whether an expression is made of numbers alone, none of which says its type: it takes that of
/// what stands beside it.
pub(super) fn is_literal(expr: &Expr) -> bool {
    match expr {
        Expr::Lit(Value::Int(_) | Value::Big(_) | Value::Real(_), _) => true,
        Expr::Unary(UnOp::Neg, operand, _) => is_literal(operand),
        Expr::Binary(_, left, right, _) => is_literal(left) && is_literal(right),
        _ => false,
    }
}

/// What is worked out for a result of type `ty`, as that type has it.
pub(super) fn rounded(ir: Ir, ty: Option<&Type>) -> Ir {
    match ty {
        Some(Type::Real) => Ir::Real(Precision::Single, Box::new(ir)),
        _ => ir,
    }
}

/// A value to try an operation with before the program runs: one of the type of an expression, or
/// of the kind of a literal, by which a division is none by zero. `None` when its type is not known
/// here.
pub(super) fn sample(ir: &Ir, ty: Option<&Type>) -> Option<Value> {
    let value = match (ty, ir) {
        (Some(Type::Array { elem, .. }), _) => Value::Array(vec![elem.zero()]),
        (Some(ty), _) => ty.zero(),
        (None, Ir::Const(value)) => value.clone(),
        _ => return None,
    };
    Some(match value {
        Value::Int(_) | Value::Big(_) => Value::Int(1),
        Value::Real(_) => Value::Real(1.0),
        Value::Time(_) => Value::Time(1),
        Value::LTime(_) => Value::LTime(1),
        other => other,
    })
}

impl<'u, 'r> Compiler<'u, 'r> {
    /// Whether two values compare, and may stand for one another: one of them goes into a variable
    /// of the other's type.
    pub(super) fn alike(&self, a: (&Ir, Option<&Type>), b: (&Ir, Option<&Type>)) -> bool {
        let known = |(ir, ty): (&Ir, Option<&Type>)| match (ty, ir) {
            (Some(ty), _) => Some(ty.clone()),
            (None, Ir::Const(Value::Int(_))) => Some(Type::LINT),
            _ => None,
        };
        let is_null = |(ir, ty): (&Ir, Option<&Type>)| {
            ty.is_none() && matches!(ir, Ir::Const(Value::Ref(None)))
        };
        match (known(a), known(b)) {
            (Some(a), Some(b)) => self.assignable(&a, &b) || self.assignable(&b, &a),
            (Some(ty), None) if is_null(b) => ty.is_reference(),
            (None, Some(ty)) if is_null(a) => ty.is_reference(),
            _ => true,
        }
    }

    /// The type of what is one of type `a` or one of type `b`.
    pub(super) fn common(&self, a: Type, b: Type) -> Type {
        let number = |ty: &Type| matches!(ty, Type::Int { .. } | Type::Real | Type::LReal);
        match (&a, &b) {
            (Type::Time, Type::LTime) | (Type::Tod, Type::LTod) | (Type::Dt, Type::LDt) => b,
            _ if number(&a) && number(&b) => {
                binary_type(BinOp::And, Some(a), Some(b.clone())).unwrap_or(b)
            }
            _ if self.assignable(&a, &b) => a,
            _ => b,
        }
    }

    /// The two sides of `left op right`, with their types. An operator that has no meaning for
    /// them is refused.
    pub(super) fn operands(
        &mut self,
        op: BinOp,
        left: &Expr,
        right: &Expr,
        pos: Pos,
    ) -> Result<[(Ir, Option<Type>); 2], Error> {
        use BinOp::{Eq, Ge, Gt, Le, Lt, Ne};
        let literals = [left, right].map(is_literal);
        let (mut left, mut right) = (self.visit_expr(left)?, self.visit_expr(right)?);
        let is_ref = |ty: &Option<Type>| ty.as_ref().is_some_and(Type::is_reference);
        match (&left.1, &right.1) {
            (Some(Type::Real), Some(Type::LReal)) if literals[1] => {
                Self::beside_a_real(&mut right.0, &mut right.1);
            }
            (Some(Type::LReal), Some(Type::Real)) if literals[0] => {
                Self::beside_a_real(&mut left.0, &mut left.1);
            }
            _ => {}
        }
        // 0 stands for NULL beside a reference.
        let zero = |ir: &Ir| matches!(ir, Ir::Const(Value::Int(0)));
        if matches!(op, Eq | Ne) && is_ref(&left.1) && zero(&right.0) {
            right.0 = Ir::Const(Value::Ref(None));
        }
        if matches!(op, Eq | Ne) && is_ref(&right.1) && zero(&left.0) {
            left.0 = Ir::Const(Value::Ref(None));
        }
        let [a, b] = [&left, &right].map(|(ir, ty)| (ir, ty.as_ref()));
        // Pointers into one array have an order, and one moves along it.
        let has_pointer = is_ref(&left.1) && !matches!(op, Eq | Ne);
        let fits = match (sample(a.0, a.1), sample(b.0, b.1)) {
            (Some(x), Some(y)) if !has_pointer => value::binary(op, x, y).is_ok(),
            _ => true,
        };
        let compares = matches!(op, Eq | Ne | Lt | Le | Gt | Ge);
        if !fits || (compares && !self.alike(a, b)) {
            let [a, b] = [a, b].map(|(ir, ty)| self.type_name(ir, ty));
            return Err(self.error(pos, format!("{a} {} {b} makes no sense", op.symbol())));
        }
        Ok([left, right])
    }

    /// A literal beside a `REAL` is one too, and not the `LREAL` that comes nearest to it.
    pub(super) fn beside_a_real(ir: &mut Ir, ty: &mut Option<Type>) {
        if let Some(value) = fold(ir) {
            *ir = Ir::Const(value::real(Precision::Single, value));
            *ty = Some(Type::Real);
        }
    }

    /// A condition: a `BOOL`, or a number, which is one when it is not 0.
    pub(super) fn condition(&mut self, expr: &Expr) -> Result<Ir, Error> {
        let (ir, ty) = self.visit_expr(expr)?;
        match sample(&ir, ty.as_ref()) {
            Some(value) if value.as_bool().is_none() => {
                let name = self.type_name(&ir, ty.as_ref());
                Err(self.error(expr.pos(), format!("a condition is a BOOL, not {name}")))
            }
            _ => Ok(ir),
        }
    }

    /// The start, the end or the step of a `FOR`.
    pub(super) fn counted(&mut self, expr: &Expr) -> Result<Ir, Error> {
        let (ir, ty) = self.visit_expr(expr)?;
        match sample(&ir, ty.as_ref()) {
            Some(value) if value::exact(&value).is_none() => {
                let name = self.type_name(&ir, ty.as_ref());
                Err(self.error(expr.pos(), format!("FOR counts with integers, not {name}")))
            }
            _ => Ok(ir),
        }
    }
}
