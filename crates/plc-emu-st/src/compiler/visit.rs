use crate::{
    Error, Pos,
    ast::{self, Arg, BinOp, CaseLabel, Expr, PouKind, Side, UnOp},
    code::{Callee, Ir, Move, Step, Stmt},
    compiler::{Compiler, binary_type, fold, int_width, of_this, result_type, rounded, sample},
    parser::dotted,
    value::{self, Type, Value},
    visitor::Visitor,
};

impl<'u, 'r> Compiler<'u, 'r> {
    /// The statements of a loop.
    fn repeated(&mut self, body: &[ast::Stmt]) -> Result<Vec<Stmt>, Error> {
        self.loops += 1;
        let body = self.stmts(body);
        self.loops -= 1;
        body
    }

    fn in_loop(&self, word: &str, pos: Pos) -> Result<(), Error> {
        match self.loops {
            0 => Err(self.error(pos, format!("{word} is for the statements of a loop"))),
            _ => Ok(()),
        }
    }

    pub fn stmts(&mut self, list: &[ast::Stmt]) -> Result<Vec<Stmt>, Error> {
        list.iter().map(|stmt| self.visit_stmt(stmt)).collect()
    }
}

/// Compiles a statement, or an expression together with its type as far as the program tells.
impl Visitor for Compiler<'_, '_> {
    type StmtOutput = Result<Stmt, Error>;
    type ExprOutput = Result<(Ir, Option<Type>), Error>;

    // ------------------------------------------------------------------------- statements

    fn visit_assign(&mut self, target: &Expr, value: &Expr, pos: Pos) -> Self::StmtOutput {
        let setter = match target {
            Expr::Name(name, at) => self.property(None, name, Side::Set, *at)?,
            Expr::Member(base, name, at) => self.property(Some(base), name, Side::Set, *at)?,
            _ => None,
        };
        if let Some(callee) = setter {
            let arg = Arg {
                name: None,
                output: false,
                negated: false,
                value: Some(value.clone()),
                pos,
            };
            return match self.method_call(&callee, &[arg], pos)? {
                Some(call) => Ok(Stmt::Invoke(call)),
                None => Err(self.error(pos, "this property cannot be set here")),
            };
        }
        let place = self.target(target)?;
        let ir = self.value_for(&place.value_type(), value, pos)?;
        Ok(Stmt::Assign(place, ir))
    }

    fn visit_refer(&mut self, target: &Expr, value: &Expr, pos: Pos) -> Self::StmtOutput {
        let mut place = self.target(target)?;
        if matches!(place.steps.last(), Some(Step::Through)) {
            place.steps.pop();
            place.ty = Type::Alias(Box::new(place.ty));
        }
        let (Type::Alias(to) | Type::Ref(to)) = place.ty.clone() else {
            return Err(self.error(pos, "REF= sets a REFERENCE TO"));
        };
        let (source, constant) = self.place(value)?;
        if constant {
            return Err(self.error(value.pos(), "a constant has no reference"));
        }
        if source.part.is_some() {
            return Err(self.error(value.pos(), "a part of a value has no reference"));
        }
        if !self.refers_alike(&to, &source.ty) {
            return Err(self.error(pos, self.mismatch(&source.ty, &place.ty)));
        }
        Ok(Stmt::Assign(place, Ir::Refer(Box::new(source))))
    }

    fn visit_attempt(&mut self, target: &Expr, value: &Expr, pos: Pos) -> Self::StmtOutput {
        let place = self.target(target)?;
        let into = match &place.ty {
            Type::Ref(to) => match **to {
                Type::Fb(class) => Some(class),
                _ => None,
            },
            Type::Interface(interface) => Some(*interface),
            _ => None,
        };
        let Some(into) = into else {
            return Err(self.error(
                pos,
                format!(
                    "?= sets a reference to a function block or an interface, not {}",
                    self.name_of(&place.ty)
                ),
            ));
        };
        let ir = match self.instance_of(value)? {
            Some(place) => Ir::Refer(Box::new(place)),
            None => {
                let (ir, ty) = self.visit_expr(value)?;
                if ty.as_ref().is_some_and(|ty| !ty.is_reference()) {
                    return Err(self.error(pos, "?= takes a reference, an interface or an object"));
                }
                ir
            }
        };
        Ok(Stmt::Assign(place, Ir::Attempt(Box::new(ir), into)))
    }

    fn visit_call_stmt(&mut self, call: &Expr, pos: Pos) -> Self::StmtOutput {
        let Expr::Call(callee, args, _) = call else {
            return Err(self.error(pos, "this is not a call"));
        };
        let own = |c: &Self, word: &str| {
            matches!(&**callee, Expr::Name(name, _) if name.ends_with(word))
                && c.find_pou(dotted(callee).as_deref().unwrap_or_default())
                    .is_none()
        };
        if own(self, "ASSERT") && matches!(&**callee, Expr::Name(name, _) if name == "ASSERT") {
            return self.assertion(args, pos);
        }
        // STRING_TO_ARRAY_OF_BYTE(text, bytes): the bytes of the text into the array.
        if own(self, "_TO_ARRAY_OF_BYTE")
            && let [text, into] = args.as_slice()
            && let (None, Some(bytes)) = (&into.name, &into.value)
        {
            let place = self.target(bytes)?;
            let call = Expr::Call(callee.clone(), vec![text.clone()], pos);
            let is_bytes = matches!(&place.ty, Type::Array { elem, .. }
                if matches!(**elem, Type::Int { bits: 8, .. }));
            if !is_bytes {
                return Err(self.error(
                    bytes.pos(),
                    format!("{} is not an array of bytes", self.name_of(&place.ty)),
                ));
            }
            let ir = self.value_for(&place.ty.clone(), &call, pos)?;
            return Ok(Stmt::Assign(place, ir));
        }
        if of_this(callee, "SUPER") && self.lookup("SUPER", pos).is_none() {
            let Some(class) = self.context_class() else {
                return Err(self.error(pos, "SUPER is for the code of a function block or a class"));
            };
            let base = self.code.pous[class].base;
            let Some(base) = base.filter(|base| {
                self.code.pous[*base].kind == PouKind::FunctionBlock
                    && self.code.pous[class].kind == PouKind::FunctionBlock
            }) else {
                return Err(self.error(
                    pos,
                    format!(
                        "SUPER(): {} extends no function block",
                        self.code.pous[class].label
                    ),
                ));
            };
            return Ok(Stmt::Invoke(self.call(
                Callee::Super(base),
                "SUPER",
                args,
                pos,
            )?));
        }
        if let Some(call) = self.method_call(callee, args, pos)? {
            return Ok(Stmt::Invoke(call));
        }
        let function = dotted(callee).filter(|name| {
            let first = name.split('.').next().unwrap_or_default();
            name.contains('.') && self.lookup(first, pos).is_none() && self.find_pou(name).is_some()
        });
        let instance = function.is_none()
            && match &**callee {
                Expr::Name(name, at) => self
                    .lookup(name, *at)
                    .is_some_and(|found| matches!(found.place.ty, Type::Fb(_) | Type::StdFb(_))),
                Expr::Member(..) | Expr::Index(..) | Expr::Deref(..) => true,
                _ => false,
            };
        if !instance {
            // A function may have no result.
            if let Some(name) = dotted(callee)
                && let Some((_, call)) = self.function_call(&name, args, pos)?
            {
                return Ok(Stmt::Eval(Ir::Call(Box::new(call))));
            }
            return Ok(Stmt::Eval(self.call_expr(callee, args, pos)?.0));
        }
        let (place, _) = self.place(callee)?;
        let target = match &place.ty {
            Type::Fb(index) if self.code.pous[*index].kind == PouKind::Class => {
                return Err(self.error(
                    pos,
                    "a class has no statements of its own: call its methods",
                ));
            }
            Type::Fb(_) => Callee::Block(place),
            Type::StdFb(kind) => Callee::Std(*kind, place),
            other => {
                return Err(self.error(pos, format!("{} cannot be called", self.name_of(other))));
            }
        };
        Ok(Stmt::Invoke(self.call(
            target,
            "the function block",
            args,
            pos,
        )?))
    }

    fn visit_if(
        &mut self,
        arms: &[(Expr, Vec<ast::Stmt>)],
        otherwise: &[ast::Stmt],
    ) -> Self::StmtOutput {
        let mut compiled = Vec::with_capacity(arms.len());
        for (condition, body) in arms {
            compiled.push((self.condition(condition)?, self.stmts(body)?));
        }
        Ok(Stmt::If(compiled, self.stmts(otherwise)?))
    }

    fn visit_case(
        &mut self,
        selector: &Expr,
        arms: &[(Vec<CaseLabel>, Vec<ast::Stmt>)],
        otherwise: &[ast::Stmt],
        pos: Pos,
    ) -> Self::StmtOutput {
        let (selector, ty) = self.visit_expr(selector)?;
        let ty = ty.unwrap_or(Type::LINT);
        if !ty.is_elementary() || ty.is_reference() {
            return Err(self.error(
                pos,
                format!("CASE chooses by a value, not by {}", self.name_of(&ty)),
            ));
        }
        let mut compiled = Vec::with_capacity(arms.len());
        for (labels, body) in arms {
            let mut ranges = Vec::with_capacity(labels.len());
            for label in labels {
                ranges.push(match label {
                    CaseLabel::One(value) => {
                        let value = self.label(value, &ty)?;
                        (value.clone(), value)
                    }
                    CaseLabel::Range(low, high) => (self.label(low, &ty)?, self.label(high, &ty)?),
                });
            }
            compiled.push((ranges, self.stmts(body)?));
        }
        Ok(Stmt::Case(selector, compiled, self.stmts(otherwise)?, pos))
    }

    fn visit_for(
        &mut self,
        var: &Expr,
        from: &Expr,
        to: &Expr,
        by: Option<&Expr>,
        body: &[ast::Stmt],
        pos: Pos,
    ) -> Self::StmtOutput {
        let var = self.target(var)?;
        if !matches!(var.value_type(), Type::Int { .. }) {
            return Err(self.error(pos, "FOR counts with an integer variable"));
        }
        let by = match by {
            Some(by) => Some(self.counted(by)?),
            None => None,
        };
        Ok(Stmt::For {
            var,
            from: self.counted(from)?,
            to: self.counted(to)?,
            by,
            body: self.repeated(body)?,
            pos,
        })
    }

    fn visit_while(&mut self, condition: &Expr, body: &[ast::Stmt], pos: Pos) -> Self::StmtOutput {
        Ok(Stmt::While(
            self.condition(condition)?,
            self.repeated(body)?,
            pos,
        ))
    }

    fn visit_repeat(&mut self, body: &[ast::Stmt], condition: &Expr, pos: Pos) -> Self::StmtOutput {
        Ok(Stmt::Repeat(
            self.repeated(body)?,
            self.condition(condition)?,
            pos,
        ))
    }

    fn visit_exit(&mut self, pos: Pos) -> Self::StmtOutput {
        self.in_loop("EXIT", pos).map(|()| Stmt::Exit)
    }

    fn visit_continue(&mut self, pos: Pos) -> Self::StmtOutput {
        self.in_loop("CONTINUE", pos).map(|()| Stmt::Continue)
    }

    fn visit_return(&mut self, _: Pos) -> Self::StmtOutput {
        Ok(Stmt::Return)
    }

    // ------------------------------------------------------------------------ expressions

    fn visit_operand(&mut self, expr: &Expr) -> Self::ExprOutput {
        let (place, _) = self.place(expr)?;
        let ty = place.value_type();
        self.is_value(&ty, expr.pos())?;
        Ok((Ir::Load(Box::new(place)), Some(ty)))
    }

    fn visit_literal(&mut self, _: &Expr, value: &Value) -> Self::ExprOutput {
        let ty = match value {
            Value::Bool(_) => Some(Type::Bool),
            Value::Big(_) => Some(Type::ULINT),
            Value::Real(_) => Some(Type::LReal),
            Value::Time(_) => Some(Type::Time),
            Value::LTime(_) => Some(Type::LTime),
            Value::Date(_) => Some(Type::Date),
            Value::Tod(_) => Some(Type::Tod),
            Value::LTod(_) => Some(Type::LTod),
            Value::Dt(_) => Some(Type::Dt),
            Value::LDt(_) => Some(Type::LDt),
            Value::Str(s) if s.chars().count() == 1 => Some(Type::CHAR),
            Value::Str(_) => Some(Type::STRING),
            _ => None,
        };
        Ok((Ir::Const(value.clone()), ty))
    }

    fn visit_typed(&mut self, _: &Expr, ty: &str, value: &Value) -> Self::ExprOutput {
        Ok((Ir::Const(value.clone()), Type::elementary(ty)))
    }

    fn visit_name(&mut self, expr: &Expr, name: &str) -> Self::ExprOutput {
        let pos = expr.pos();
        if let Some(found) = self.lookup(name, pos) {
            self.hidden(name, pos)?;
            let ty = found.place.value_type();
            self.is_value(&ty, pos)?;
            let ir = match found.value {
                Some(value) => Ir::Const(value),
                None => Ir::Load(Box::new(found.place)),
            };
            return Ok((ir, Some(ty)));
        }
        if name == "NULL" {
            return Ok((Ir::Const(Value::Ref(None)), None));
        }
        if name == "THIS"
            && let Some(class) = self.context_class()
        {
            return Ok((Ir::This, Some(Type::Ref(Box::new(Type::Fb(class))))));
        }
        if let Some(callee) = self.property(None, name, Side::Get, pos)? {
            return self.call_expr(&callee, &[], pos);
        }
        match self.named_value(name, pos)? {
            Some(value) => Ok((Ir::Const(value), None)),
            None => Err(self.error(pos, format!("{name} is not declared"))),
        }
    }

    fn visit_enum_value(&mut self, expr: &Expr, ty: &str, value: &str) -> Self::ExprOutput {
        self.enum_value(ty, value, expr.pos())
    }

    fn visit_member(&mut self, expr: &Expr, base: &Expr, field: &str) -> Self::ExprOutput {
        let pos = expr.pos();
        // A value named with its enumeration: Mode.RUN
        if let Expr::Name(name, _) = base
            && self.find_naming(name).is_some()
            && self.lookup(name, pos).is_none()
        {
            return self.enum_value(name, field, pos);
        }
        if let Some(callee) = self.property(Some(base), field, Side::Get, pos)? {
            return self.call_expr(&callee, &[], pos);
        }
        self.visit_operand(expr)
    }

    fn visit_unary(&mut self, expr: &Expr, op: UnOp, operand: &Expr) -> Self::ExprOutput {
        let (operand, ty) = self.visit_expr(operand)?;
        let (like, width) = match op {
            UnOp::Not => (BinOp::And, int_width(ty.as_ref())),
            UnOp::Neg => (BinOp::Sub, None),
        };
        if let Some(value) = sample(&operand, ty.as_ref()) {
            { value::unary(op, value, width) }
                .map_err(|message| self.error(expr.pos(), message))?;
        }
        let ir = Ir::Unary(op, Box::new(operand), width, expr.pos());
        let ty = ty.map(|ty| result_type(like, ty));
        Ok((fold(&ir).map_or(ir, Ir::Const), ty))
    }

    fn visit_binary(
        &mut self,
        expr: &Expr,
        op: BinOp,
        left: &Expr,
        right: &Expr,
    ) -> Self::ExprOutput {
        let pos = expr.pos();
        let [(left, left_type), (right, right_type)] = self.operands(op, left, right, pos)?;
        // A pointer so many bytes on, or back; one to an array, from its first element.
        if let (BinOp::Add | BinOp::Sub, Some(Type::Ref(to))) = (op, &left_type)
            && matches!(right_type, Some(Type::Int { .. }) | None)
        {
            let (mut to, mut dims) = (&**to, 0);
            while let Type::Array { elem, .. } = to {
                (to, dims) = (elem, dims + 1);
            }
            let stride = (self.bytes(to, pos)?.0, self.code.size(to));
            let pointer = if dims > 0 {
                Ir::First(Box::new(left), dims)
            } else {
                left
            };
            let ty = Type::Ref(Box::new(to.clone()));
            let ir = Ir::Move(Box::new(Move {
                pointer,
                bytes: right,
                back: op == BinOp::Sub,
                stride,
                pos,
            }));
            return Ok((ir, Some(ty)));
        }
        let ty = binary_type(op, left_type, right_type);
        let ir = rounded(
            Ir::Binary(op, Box::new(left), Box::new(right), pos),
            ty.as_ref(),
        );
        Ok((fold(&ir).map_or(ir, Ir::Const), ty))
    }

    fn visit_call(&mut self, expr: &Expr, callee: &Expr, args: &[Arg]) -> Self::ExprOutput {
        self.call_expr(callee, args, expr.pos())
    }
}
