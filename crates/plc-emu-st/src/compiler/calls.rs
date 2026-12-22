use crate::{
    Error, Pos,
    ast::{Access, Arg, BinOp, Expr, PouKind, Side, VarClass},
    builtins::{Builtin, Operation},
    code::{Assert, Bound, Call, Callee, Check, Ir, Pass, Place, Step, Stmt},
    compiler::{Compiler, Object, fold, is_indirect, sample},
    parser::dotted,
    value::{self, Type, Value},
    visitor::Visitor,
};

impl<'u, 'r> Compiler<'u, 'r> {
    /// The type of what a function or a method gives.
    fn result(&self, index: usize, pos: Pos) -> Result<Type, Error> {
        let pou = &self.code.pous[index];
        let ty = pou.ret.map(|slot| pou.vars[slot as usize].ty.clone());
        ty.ok_or_else(|| {
            let problem = "has no result: call it in a statement of its own";
            self.error(pos, format!("{} {problem}", pou.label))
        })
    }

    /// The call of a function that the sources declare, and its number, if `name` is one.
    pub(super) fn function_call(
        &mut self,
        name: &str,
        args: &[Arg],
        pos: Pos,
    ) -> Result<Option<(usize, Call)>, Error> {
        self.unambiguous(name, pos)?;
        let Some(index) = self.find_pou(name) else {
            return Ok(None);
        };
        if self.code.pous[index].kind != PouKind::Function {
            return Err(self.error(pos, format!("{name} is not a function")));
        }
        if let Some(current) = self.current {
            self.calls.insert((current, index));
        }
        let call = self.call(Callee::Function(index), name, args, pos)?;
        Ok(Some((index, call)))
    }

    pub(super) fn call_expr(
        &mut self,
        callee: &Expr,
        args: &[Arg],
        pos: Pos,
    ) -> Result<(Ir, Option<Type>), Error> {
        let no_value = "a function block has no value: call it in a statement of its own, then read its outputs";
        if let Some(call) = self.method_call(callee, args, pos)? {
            let method = match &call.callee {
                Callee::Method(_, Bound::To(method) | Bound::Name(_, method)) => *method,
                Callee::StdMethod(..) => return Ok((Ir::Call(Box::new(call)), Some(Type::Bool))),
                _ => return Err(self.error(pos, no_value)),
            };
            let ty = self.result(method, pos)?;
            return Ok((Ir::Call(Box::new(call)), Some(ty)));
        }
        let Some(name) = dotted(callee) else {
            return Err(self.error(pos, no_value));
        };
        if let Some((function, call)) = self.function_call(&name, args, pos)? {
            let ty = self.result(function, pos)?;
            return Ok((Ir::Call(Box::new(call)), Some(ty)));
        }
        if name.contains('.') {
            let first = name.split('.').next().unwrap_or_default();
            if self.lookup(first, pos).is_some() {
                return Err(self.error(pos, format!("{name} is not a method")));
            }
            return Err(self.error(pos, format!("{name} is not a function")));
        }
        if let Some(result) = self.of_variables(&name, args, pos)? {
            return Ok(result);
        }
        if let Some((kind, op)) = Operation::function(&name) {
            let [
                Arg {
                    output: false,
                    value: Some(value),
                    ..
                },
            ] = args
            else {
                return Err(self.error(
                    pos,
                    format!("{name} takes a {} and nothing else", kind.name()),
                ));
            };
            let (place, _) = self.place(value)?;
            if place.ty != Type::StdFb(kind) {
                return Err(self.error(
                    value.pos(),
                    format!(
                        "{name} takes a {}, not {}",
                        kind.name(),
                        self.name_of(&place.ty)
                    ),
                ));
            }
            let call = Call::new(Callee::StdMethod(kind, op, place), pos);
            return Ok((Ir::Call(Box::new(call)), Some(Type::Bool)));
        }
        if let Some(result) = self.truncation(&name, args, pos)? {
            return Ok(result);
        }
        // INT_TO_REAL(x), TO_REAL(x)
        let elementary = |name: &str| Type::elementary(name);
        let (from, to) = match name.split_once("_TO_") {
            Some((from, to)) if elementary(from).is_some() => (elementary(from), elementary(to)),
            _ => (None, name.strip_prefix("TO_").and_then(elementary)),
        };
        if let Some(to) = to {
            let [
                Arg {
                    output: false,
                    value: Some(value),
                    ..
                },
            ] = args
            else {
                return Err(self.error(pos, format!("{name} takes one argument")));
            };
            let (operand, ty) = self.visit_expr(value)?;
            if let (Some(from), Some(ty)) = (&from, &ty)
                && !self.assignable(from, ty)
            {
                let problem = format!(
                    "{name} takes {}, not {}",
                    self.name_of(from),
                    self.name_of(ty)
                );
                return Err(self.error(value.pos(), problem));
            }
            // Whether a string is of the type only its text tells.
            let is_string = matches!(ty, Some(Type::Str(_) | Type::Char(_)));
            if let Some(sample) = sample(&operand, ty.as_ref()).filter(|_| !is_string) {
                let ty_name = self.type_name(&operand, ty.as_ref());
                if ty.as_ref().is_some_and(|ty| !ty.is_elementary())
                    || value::convert(&to, sample).is_err()
                {
                    let problem = format!("{ty_name} does not convert to {}", self.name_of(&to));
                    return Err(self.error(value.pos(), problem));
                }
            }
            let from = match (&to, from.or(ty)) {
                // A literal such as 1.5 is the REAL or the LREAL that has the bits asked for.
                (Type::Int { bits: 32, .. }, Some(Type::LReal))
                    if matches!(value, Expr::Lit(..)) =>
                {
                    Some(Type::Real)
                }
                (_, from) => from.map(|from| from.unlimited()),
            };
            let ir = Self::converted(operand, from.as_ref(), &to, pos);
            return Ok((fold(&ir).map_or(ir, Ir::Const), Some(to)));
        }
        if let Some(function) = Builtin::lookup(&name).or_else(|| Builtin::newer(&name)) {
            return self.builtin_call(function, &name, args, None, pos);
        }
        if let Some((function, of)) = Builtin::typed(&name) {
            return self.builtin_call(function, &name, args, Some(of), pos);
        }
        match self.lookup(&name, pos) {
            Some(found) if matches!(found.place.ty, Type::Fb(_) | Type::StdFb(_)) => {
                Err(self.error(pos, no_value))
            }
            _ => Err(self.error(pos, format!("{name} is not a function"))),
        }
    }

    /// The inputs that a call of a standard function by names leaves out, each with its rank: they
    /// have the initial value of their type, which is that of those it gives.
    pub(super) fn left_out(
        &mut self,
        function: Builtin,
        name: &str,
        args: &[Arg],
        pos: Pos,
    ) -> Result<Vec<(u32, Expr)>, Error> {
        let names = function.inputs(function.arity().0);
        let given: Vec<(&str, &Expr)> = { args.iter() }
            .filter(|arg| !arg.output)
            .filter_map(|arg| Some((arg.name.as_deref()?, arg.value.as_ref()?)))
            .filter(|(name, _)| *name != "EN")
            .collect();
        let by_name = args.iter().all(|arg| arg.name.is_some());
        if !by_name || given.is_empty() || given.len() >= names.len() {
            return Ok(Vec::new());
        }
        if let Some((other, value)) =
            { given.iter() }.find(|(it, _)| !names.iter().any(|n| n == it))
        {
            return Err(self.error(value.pos(), format!("{name} has no parameter {other}")));
        }
        let is_operand =
            |name: &str| name.starts_with("IN") || matches!(name, "MN" | "MX" | "X" | "Y");
        let mut zero = Value::Int(0);
        if let Some((_, value)) = given.iter().find(|(name, _)| is_operand(name))
            && let Some(ty) = self.visit_expr(value)?.1
        {
            zero = ty.unlimited().zero();
        }
        Ok({ names.iter() }
            .filter(|name| !given.iter().any(|(known, _)| known == name))
            .map(|name| {
                let value = match name.as_str() {
                    "G" => Value::Bool(false),
                    name if is_operand(name) => zero.clone(),
                    _ => Value::Int(0),
                };
                let rank = Builtin::rank(name).unwrap_or_default();
                (rank, Expr::Lit(value, pos))
            })
            .collect())
    }

    /// Whether no parameter is named twice in the arguments of a call.
    pub(super) fn given_once(&self, args: &[Arg], name: &str) -> Result<(), Error> {
        for (at, arg) in args.iter().enumerate() {
            if let Some(parameter) = &arg.name
                && { args[..at].iter() }.any(|other| other.name.as_ref() == Some(parameter))
            {
                let problem = format!("{name} is given {parameter} twice");
                return Err(self.error(arg.pos, problem));
            }
        }
        Ok(())
    }

    /// The callee of the side of property `name` of the class that `base` is of, or of the
    /// running one, if it has such a property.
    pub(super) fn property(
        &mut self,
        base: Option<&Expr>,
        name: &str,
        side: Side,
        pos: Pos,
    ) -> Result<Option<Expr>, Error> {
        let class = match base {
            None if self.lookup(name, pos).is_some() => return Ok(None),
            None => self.context_class(),
            Some(base) => match self.object(base)? {
                Object::This(class) | Object::Super(class) => Some(class),
                Object::Place(place, _) => match place.ty {
                    Type::Fb(class) | Type::Interface(class) => Some(class),
                    _ => None,
                },
                Object::None => None,
            },
        };
        let Some(class) = class else {
            return Ok(None);
        };
        let methods = &self.code.pous[class].methods;
        let key = side.of(name);
        if !methods.contains_key(&key) {
            let (other, says) = match side {
                Side::Get => (Side::Set, "is only set: it has no PROPERTY_GET"),
                Side::Set => (Side::Get, "is only read: it has no PROPERTY_SET"),
            };
            return match methods.get(&other.of(name)) {
                Some(&method) => {
                    let label = &self.code.pous[method].label;
                    Err(self.error(pos, format!("{label} {says}")))
                }
                None => Ok(None),
            };
        }
        Ok(Some(match base {
            None => Expr::Name(key, pos),
            Some(base) => Expr::Member(Box::new(base.clone()), key, pos),
        }))
    }

    /// `ASSERT(condition)`: a check that tells the host when it fails, and lets the program go
    /// on.
    pub(super) fn assertion(&mut self, args: &[Arg], pos: Pos) -> Result<Stmt, Error> {
        let condition = match args {
            [arg] if !arg.output && arg.name.as_deref().is_none_or(|name| name == "IN") => {
                arg.value.as_ref()
            }
            _ => None,
        };
        let Some(condition) = condition else {
            return Err(self.error(pos, "ASSERT takes one condition, as ASSERT(n < 10)"));
        };
        let check = match condition {
            Expr::Binary(
                op @ (BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge),
                left,
                right,
                pos,
            ) => {
                let [(left, _), (right, _)] = self.operands(*op, left, right, *pos)?;
                Check::Compare(*op, left, right)
            }
            _ => Check::Holds(self.condition(condition)?),
        };
        let text = {
            self.assert_texts
                .get(&(self.file.clone(), pos.line, pos.col))
        }
        .cloned()
        .unwrap_or_else(|| condition.to_string());
        Ok(Stmt::Assert(Box::new(Assert {
            check,
            text,
            file: self.file.clone(),
            pos,
        })))
    }

    /// The call of a method that `callee` names, if it names one.
    pub(super) fn method_call(
        &mut self,
        callee: &Expr,
        args: &[Arg],
        pos: Pos,
    ) -> Result<Option<Call>, Error> {
        let (object, class, name) = match callee {
            Expr::Name(name, at) => {
                let Some(class) = self.context_class() else {
                    return Ok(None);
                };
                if self.lookup(name, *at).is_some()
                    || !self.code.pous[class].methods.contains_key(name)
                {
                    return Ok(None);
                }
                (None, class, name)
            }
            Expr::Member(base, name, _) => match self.object(base)? {
                Object::This(class) => (None, class, name),
                Object::Super(parent) => {
                    let Some(&method) = self.code.pous[parent].methods.get(name) else {
                        return Err(self.error(
                            pos,
                            format!("{} has no method {name}", self.code.pous[parent].label),
                        ));
                    };
                    let label = self.code.pous[method].label.clone();
                    if self.code.pous[method].is_abstract {
                        return Err(self.error(
                            pos,
                            format!("{label} of {} is ABSTRACT", self.code.pous[parent].label),
                        ));
                    }
                    let found = &self.code.pous[method];
                    self.reach(found.access, found.owner, &label, pos)?;
                    let callee = Callee::Method(None, Bound::To(method));
                    return self.call(callee, &label, args, pos).map(Some);
                }
                Object::Place(mut place, _) => match &place.ty {
                    Type::Fb(class) => {
                        let class = *class;
                        if !self.code.pous[class].methods.contains_key(name) {
                            return Ok(None);
                        }
                        (Some(place), class, name)
                    }
                    Type::Interface(interface) => {
                        let interface = *interface;
                        if !self.code.pous[interface].methods.contains_key(name) {
                            return Err(self.error(
                                pos,
                                format!("{} has no method {name}", self.code.pous[interface].label),
                            ));
                        }
                        place.steps.push(Step::Follow);
                        (Some(place), interface, name)
                    }
                    Type::StdFb(kind) => {
                        let kind = *kind;
                        let Some(op) = kind.method(name) else {
                            return Ok(None);
                        };
                        if !args.is_empty() {
                            return Err(self.error(pos, format!("{name} takes no arguments")));
                        }
                        return Ok(Some(Call::new(Callee::StdMethod(kind, op, place), pos)));
                    }
                    _ => return Ok(None),
                },
                Object::None => return Ok(None),
            },
            _ => return Ok(None),
        };
        let method = self.code.pous[class].methods[name];
        let pou = &self.code.pous[method];
        let label = pou.label.clone();
        let (access, owner) = (pou.access, pou.owner);
        self.reach(access, owner, &label, pos)?;
        let fixed = object.as_ref().is_some_and(|place| !is_indirect(place))
            || self.code.pous[class].is_final
            || self.code.pous[method].is_final
            || access == Access::Private;
        let bound = if fixed {
            if self.code.pous[method].is_abstract {
                return Err(self.error(pos, format!("{label} is ABSTRACT")));
            }
            Bound::To(method)
        } else {
            Bound::Name(name.clone(), method)
        };
        self.call(Callee::Method(object, bound), &label, args, pos)
            .map(Some)
    }

    /// A call of a function, a method or a function block: each argument to the parameter it is
    /// for.
    pub fn call(
        &mut self,
        callee: Callee,
        name: &str,
        args: &[Arg],
        pos: Pos,
    ) -> Result<Call, Error> {
        let (params, vars, by_position): (Vec<u32>, Vec<(String, VarClass, Type)>, bool) =
            match &callee {
                Callee::Std(kind, _) => {
                    let fields = kind.fields();
                    let params =
                        (0..fields.len()).filter(|at| fields[*at].class != VarClass::Local);
                    (
                        params.map(|at| at as u32).collect(),
                        fields
                            .iter()
                            .map(|field| (field.name.to_owned(), field.class, field.ty.clone()))
                            .collect(),
                        false,
                    )
                }
                other => {
                    let (index, by_position) = match other {
                        Callee::Function(index) | Callee::Super(index) => (*index, false),
                        Callee::Block(place) => match place.ty {
                            Type::Fb(index) => (index, false),
                            _ => return Err(self.error(pos, "this cannot be called")),
                        },
                        Callee::Method(_, Bound::To(index) | Bound::Name(_, index)) => {
                            (*index, true)
                        }
                        Callee::Std(..) | Callee::StdMethod(..) => {
                            return Err(self.error(pos, "this cannot be called"));
                        }
                    };
                    self.ensure_pou(index, pos)?;
                    let pou = &self.code.pous[index];
                    let vars = pou
                        .vars
                        .iter()
                        .map(|var| (var.name.clone(), var.class, var.ty.clone()));
                    (pou.params.clone(), vars.collect(), by_position)
                }
            };
        self.given_once(args, name)?;
        // EN and ENO have no place among the arguments by order.
        let order = params.iter().copied();
        let order: Vec<u32> = order
            .filter(|slot| !matches!(vars[*slot as usize].0.as_str(), "EN" | "ENO"))
            .collect();
        let mut call = Call::new(callee, pos);
        let mut next = 0;
        let mut given = Vec::with_capacity(args.len());
        for arg in args {
            let slot = match &arg.name {
                None => {
                    let Some(&slot) = order.get(next) else {
                        return Err(
                            self.error(arg.pos, format!("{name} takes {} arguments", order.len()))
                        );
                    };
                    next += 1;
                    slot
                }
                Some(parameter) => match match &call.callee {
                    Callee::Std(kind, _) => kind.field(parameter),
                    _ => vars.iter().position(|(known, ..)| known == parameter),
                } {
                    Some(slot) if !by_position || params.contains(&(slot as u32)) => slot as u32,
                    // Every block has EN and ENO, declared or not.
                    _ if parameter == "EN" && !arg.output => {
                        if let Some(value) = &arg.value {
                            call.en = Some(self.condition(value)?);
                        }
                        continue;
                    }
                    _ if parameter == "ENO" && arg.output => {
                        if let Some(value) = &arg.value {
                            call.eno = Some(self.target(value)?);
                        }
                        continue;
                    }
                    _ => {
                        return Err(
                            self.error(arg.pos, format!("{name} has no parameter {parameter}"))
                        );
                    }
                },
            };
            let (parameter, class, ty) = &vars[slot as usize];
            let (parameter, class, ty) = (parameter.clone(), *class, ty.clone());
            if given.contains(&slot) {
                return Err(self.error(arg.pos, format!("{name} is given {parameter} twice")));
            }
            if arg.value.is_some() || class != VarClass::InOut {
                given.push(slot);
            }
            let number = if by_position {
                params.iter().position(|known| *known == slot).unwrap_or(0) as u32
            } else {
                slot
            };
            let output = arg.output || (arg.name.is_none() && class == VarClass::Output);
            // A value of the wrong type is refused here rather than when the program runs: a
            // local instance that hides a global of the same name, `gain(K := GAIN)`, is
            // the usual case.
            match &arg.value {
                None => {}
                Some(value) if output => {
                    let place = self.target(value)?;
                    if arg.negated && ty != Type::Bool {
                        return Err(self.error(
                            arg.pos,
                            format!(
                                "NOT {parameter} => takes a BOOL output, not {}",
                                self.name_of(&ty)
                            ),
                        ));
                    }
                    if !self.assignable(&place.value_type(), &ty) {
                        let why = self.mismatch(&ty, &place.value_type());
                        return Err(self.error(arg.pos, format!("{parameter}: {why}")));
                    }
                    call.outputs.push((number, place, arg.negated));
                }
                Some(value) if class == VarClass::InOut => {
                    let pass = self.in_out(&ty, value, arg.pos)?;
                    call.in_outs.push((number, pass.0, pass.1));
                }
                Some(value) if matches!(ty, Type::Open { .. }) => {
                    let pass = self.in_out(&ty, value, arg.pos)?;
                    call.in_outs.push((number, pass.0, pass.1));
                }
                Some(value) => {
                    let ir = match self.value_for(&ty, value, arg.pos) {
                        Ok(ir) => ir,
                        Err(error) if error.message.contains(" does not go into ") => {
                            let why = format!("{parameter}: {}", error.message);
                            return Err(self.error(arg.pos, why));
                        }
                        Err(error) => return Err(error),
                    };
                    call.inputs.push((number, ir));
                }
            }
        }
        let is_whole = match &call.callee {
            Callee::Super(_) => {
                if !(call.inputs.is_empty() && call.in_outs.is_empty() && call.outputs.is_empty()) {
                    return Err(self.error(
                        pos,
                        "SUPER() takes no arguments: the block's inputs are its own",
                    ));
                }
                true
            }
            // A task calls a program, with what the configuration says.
            Callee::Block(place) => matches!(place.ty, Type::Fb(index)
                if self.code.pous[index].kind == PouKind::Program),
            _ => false,
        };
        let by_order = !args.is_empty() && args.iter().all(|arg| arg.name.is_none());
        let left_out = order.iter().find(|slot| {
            let (_, class, ty) = &vars[**slot as usize];
            let needed = match class {
                VarClass::InOut => true,
                VarClass::Input => by_order || matches!(ty, Type::Open { .. }),
                _ => false,
            };
            needed && !given.contains(slot)
        });
        if let Some(slot) = left_out.filter(|_| !is_whole) {
            let (parameter, class, _) = &vars[*slot as usize];
            let why = match class {
                VarClass::InOut => "a VAR_IN_OUT is a variable of the caller",
                _ => "a call without names gives every input",
            };
            return Err(self.error(pos, format!("{name} needs {parameter}: {why}")));
        }
        Ok(call)
    }

    /// How an argument goes to a `VAR_IN_OUT`, or to an `ARRAY[*]`.
    fn in_out(&mut self, ty: &Type, value: &Expr, pos: Pos) -> Result<(Place, Pass), Error> {
        if let Type::Open { dims, elem } = ty {
            let (place, _) = self.place(value)?;
            if let Type::Open {
                dims: theirs,
                elem: of,
            } = &place.ty
            {
                if theirs != dims || of != elem {
                    return Err(self.error(pos, self.mismatch(&place.ty, ty)));
                }
                return Ok((place, Pass::Open(None)));
            }
            let mut bounds = Vec::new();
            let mut at = &place.ty;
            while let Type::Array { low, len, elem } = at
                && bounds.len() < *dims
            {
                bounds.push((*low, *len));
                at = elem;
            }
            if bounds.len() != *dims || at != &**elem {
                return Err(self.error(pos, self.mismatch(&place.ty, ty)));
            }
            return Ok((place, Pass::Open(Some(bounds))));
        }
        let place = self.target(value)?;
        let linked = place.part.is_none()
            && match (ty, &place.ty) {
                (Type::Fb(a), Type::Fb(b)) => self.code.is_a(*b, *a),
                (to, from) => to == from && to.limits_alike(from),
            };
        Ok((place, if linked { Pass::Link } else { Pass::Copy }))
    }
}
