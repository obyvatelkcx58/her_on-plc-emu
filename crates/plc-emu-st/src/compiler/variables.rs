use std::collections::HashMap;

use crate::{
    Error, Pos,
    ast::{self, Access, At, Edge, Expr, Init, PouKind, Scope, VarBlock, VarClass, VarDecl},
    builtins::StdFb,
    code::Var,
    compiler::{Compiler, LinkExpr, Stage},
    value::{Type, Value},
};

impl<'u, 'r> Compiler<'u, 'r> {
    pub fn variable(
        &mut self,
        decl: &'u VarDecl,
        class: VarClass,
        constant: bool,
    ) -> Result<(Var, Option<&'u Expr>), Error> {
        let ty = self.resolve_type(&decl.ty)?;
        let open_inside = |ty: &Type| match ty {
            Type::Open { elem, .. } | Type::Ref(elem) | Type::Alias(elem) => {
                matches!(**elem, Type::Open { .. })
            }
            Type::Array { elem, .. } => matches!(**elem, Type::Open { .. }),
            _ => false,
        };
        if open_inside(&ty)
            || (matches!(ty, Type::Open { .. })
                && !matches!(class, VarClass::Input | VarClass::InOut))
        {
            return Err(self.error(
                decl.pos,
                "ARRAY[*] is for a VAR_IN_OUT or a VAR_INPUT: it takes whatever array the call \
                 passes",
            ));
        }
        if decl.edge.is_some() && (class != VarClass::Input || ty != Type::Bool) {
            return Err(self.error(decl.pos, "R_EDGE and F_EDGE are for an input of type BOOL"));
        }
        if constant && self.holds_blocks(&ty) {
            return Err(self.error(
                decl.pos,
                "a function block is not a constant: what it keeps changes with its calls",
            ));
        }
        if class != VarClass::InOut
            && let Some(index) = self.abstract_in(&ty)
        {
            return Err(self.error(
                decl.pos,
                format!(
                    "{} is ABSTRACT: only what extends it makes a variable",
                    self.code.pous[index].label
                ),
            ));
        }
        let mut link = None;
        let init = match &decl.init {
            Some(Init::Value(expr)) if ty.is_reference() => {
                if self.is_null(expr) || matches!(expr, Expr::Lit(Value::Int(0), _)) {
                    Some(Value::Ref(None))
                } else {
                    link = Some(expr);
                    None
                }
            }
            Some(init) => Some(self.init_value(&ty, init, decl.pos)?),
            None if ty.is_reference() => None,
            None => self.declared_default(&decl.ty)?,
        };
        let (ext, open) = match &decl.at {
            Some(At::Direct(direct)) => {
                let (id, _) = self
                    .resolver
                    .direct(direct, Some(&ty))
                    .map_err(|message| self.error(decl.pos, format!("{direct}: {message}")))?;
                if let Some(value) = &init {
                    self.code.located.push((id, value.clone()));
                }
                self.code
                    .names
                    .entry(id)
                    .or_insert_with(|| direct.to_string());
                (Some(id), None)
            }
            Some(At::Open(location)) => (None, Some(*location)),
            Some(At::Within(_)) | None => (None, None),
        };
        Ok((
            Var {
                name: decl.name.clone(),
                label: decl.label.clone(),
                ty,
                class,
                constant,
                init,
                ext,
                open,
                retain: None,
                access: Access::Public,
                owner: None,
                offset: 0,
                edge: None,
            },
            link,
        ))
    }

    pub fn declare_global(
        &mut self,
        decl: &'u VarDecl,
        block: &VarBlock,
        overrides: &mut HashMap<String, (Value, bool)>,
    ) -> Result<(), Error> {
        let others = self.resource_index.get(&decl.name);
        let is_taken = |(of, _): &(usize, u32)| self.within.is_none_or(|within| within == *of);
        if self.global_index.contains_key(&decl.name)
            || others.is_some_and(|others| others.iter().any(is_taken))
        {
            return Err(self.error(decl.pos, format!("{} is declared twice", decl.label)));
        }
        let other = others.map(|others| others[0]);
        let (mut var, link) = self.variable(decl, VarClass::Global, block.constant)?;
        var.retain = block.retain;
        if let Some((of, slot)) = other
            && let there = &self.code.globals[slot as usize].ty
            && *there != var.ty
        {
            return Err(self.error(
                decl.pos,
                format!(
                    "{} is {}, and {} in {}: a name that several resources have is of one type",
                    decl.label,
                    self.name_of(&var.ty),
                    self.name_of(there),
                    self.resources[of]
                ),
            ));
        }
        if let Some(within) = self.within.filter(|_| self.repeated.contains(&decl.name)) {
            let resource = &self.resources[within];
            var.name = format!("{}.{}", resource.to_uppercase(), var.name);
            var.label = format!("{resource}.{}", var.label);
        }
        if var.open.is_some() {
            return Err(self.error(
                decl.pos,
                "AT %I* is for a variable of a program or a function block, which VAR_CONFIG \
                 gives an address",
            ));
        }
        if let Some((value, used)) = overrides.get_mut(&var.name) {
            *used = true;
            let value = var.ty.coerce(value.clone());
            var.init =
                Some(value.map_err(|message| {
                    self.error(decl.pos, format!("{}: {message}", decl.label))
                })?);
        }
        let slot = self.code.globals.len() as u32;
        if let Some(expr) = link {
            self.link_exprs.push(LinkExpr {
                owner: None,
                slot,
                expr,
                file: self.file.clone(),
                scope: Scope::default(),
                within: self.within,
            });
        }
        match self.within {
            Some(within) => { self.resource_index.entry(decl.name.clone()) }
                .or_default()
                .push((within, slot)),
            None => {
                self.global_index.insert(decl.name.clone(), slot);
            }
        }
        self.code.globals.push(var);
        Ok(())
    }

    /// Declares the variables of a POU, once: those of the block it extends first.
    pub fn ensure_pou(&mut self, index: usize, pos: Pos) -> Result<(), Error> {
        match self.stages[index] {
            Stage::Done => return Ok(()),
            Stage::Busy => {
                return Err(self.error(
                    pos,
                    format!("{} contains itself", self.code.pous[index].label),
                ));
            }
            Stage::Todo => {}
        }
        self.stages[index] = Stage::Busy;
        let (ast, file) = self.asts[index];
        let file = std::mem::replace(&mut self.file, file.to_owned());
        let current = self.current.replace(index);
        let within = self.within.take();
        let scope = self.scope_of(index);
        let scope = std::mem::replace(&mut self.scope, scope);
        let result = self.declare_vars(index, ast);
        self.file = file;
        self.current = current;
        self.within = within;
        self.scope = scope;
        result?;
        self.stages[index] = Stage::Done;
        Ok(())
    }

    /// The names a POU sees: a method those of its block.
    pub fn scope_of(&self, index: usize) -> Scope {
        let pou = &self.code.pous[index];
        let of = match (pou.kind, pou.owner) {
            (PouKind::Method, Some(owner)) => owner,
            _ => index,
        };
        self.asts[of].0.scope.clone()
    }

    fn declare_vars(&mut self, index: usize, ast: &'u ast::Pou) -> Result<(), Error> {
        if let Some(base) = self.code.pous[index].base {
            self.ensure_pou(base, ast.pos)?;
            for var in self.code.pous[base].vars.clone() {
                self.push_var(index, var, ast.pos)?;
            }
        }
        if ast.kind == PouKind::Interface && !ast.blocks.is_empty() {
            return Err(self.error(ast.pos, "an interface has methods, not variables"));
        }
        if let Some(ret) = &ast.ret {
            let ty = self.resolve_type(ret)?;
            let init = self.declared_default(ret)?;
            let bare = ast.name.rsplit('.').next().unwrap_or(&ast.name);
            let label = ast.label.clone();
            let result = Var {
                name: bare.to_owned(),
                label,
                ty,
                class: VarClass::Local,
                constant: false,
                init,
                ext: None,
                open: None,
                retain: None,
                access: Access::Public,
                owner: None,
                offset: 0,
                edge: None,
            };
            self.push_var(index, result, ast.pos)?;
            self.code.pous[index].ret = Some(0);
        }
        let of_class = matches!(
            ast.kind,
            PouKind::FunctionBlock | PouKind::Class | PouKind::Program
        );
        for block in &ast.blocks {
            let problem = match (ast.kind, block.class) {
                (PouKind::Function | PouKind::Method, _) if block.retain.is_some() => {
                    "RETAIN is for what keeps its value: a function or a method begins anew at \
                     each call"
                }
                (
                    PouKind::Class,
                    VarClass::Input | VarClass::Output | VarClass::InOut | VarClass::Temp,
                ) => "a class has VAR and VAR_EXTERNAL only: its methods have the parameters",
                _ => "",
            };
            if let Some(decl) = block.vars.first().filter(|_| !problem.is_empty()) {
                return Err(self.error(decl.pos, problem));
            }
            for decl in &block.vars {
                if block.class == VarClass::External {
                    self.declare_external(index, decl, block.constant)?;
                    continue;
                }
                let (mut var, link) = self.variable(decl, block.class, block.constant)?;
                var.retain = block.retain;
                var.access = block.access;
                if of_class {
                    var.owner = Some(index);
                }
                let parameter = matches!(block.class, VarClass::Input | VarClass::InOut);
                if (var.open.is_some() && block.class == VarClass::Output)
                    || ((var.open.is_some() || self.holds_open(&var.ty))
                        && (!of_class || parameter || block.class == VarClass::Temp))
                {
                    return Err(self.error(
                        decl.pos,
                        "AT %I* is for a variable of a program or a function block, which \
                         VAR_CONFIG gives an address: not for one that a call passes, or that \
                         goes with it",
                    ));
                }
                if let Some(expr) = link {
                    let slot = self.code.pous[index].vars.len() as u32;
                    self.link_exprs.push(LinkExpr {
                        owner: Some(index),
                        slot,
                        expr,
                        file: self.file.clone(),
                        scope: self.scope.clone(),
                        within: None,
                    });
                }
                let Some(edge) = decl.edge else {
                    self.push_var(index, var, decl.pos)?;
                    continue;
                };
                if !of_class {
                    return Err(self.error(
                        decl.pos,
                        "R_EDGE and F_EDGE are for the inputs of a function block or a program: \
                         a function or a method remembers nothing of the call before",
                    ));
                }
                var.edge = Some(self.code.pous[index].vars.len() as u32 + 1);
                let (kind, init) = match edge {
                    Edge::Rising => (StdFb::RTrig, None),
                    // A falling edge comes after the input was on, not at the first call.
                    Edge::Falling => (
                        StdFb::FTrig,
                        Some(Value::Record(vec![
                            Value::Bool(false),
                            Value::Bool(false),
                            Value::Bool(true),
                        ])),
                    ),
                };
                let seen = Var {
                    name: format!("{} EDGE", var.name),
                    label: format!("{} EDGE", var.label),
                    ty: Type::StdFb(kind),
                    class: VarClass::Local,
                    constant: false,
                    init,
                    ext: None,
                    open: None,
                    retain: var.retain,
                    access: Access::Private,
                    owner: var.owner,
                    offset: 0,
                    edge: None,
                };
                self.push_var(index, var, decl.pos)?;
                self.push_var(index, seen, decl.pos)?;
            }
        }
        Ok(())
    }

    /// `VAR_EXTERNAL` in a POU: a global variable declared elsewhere, or something of the host's.
    fn declare_external(
        &mut self,
        index: usize,
        decl: &VarDecl,
        constant: bool,
    ) -> Result<(), Error> {
        self.check_external(decl)?;
        if constant {
            self.read_only.insert((index, decl.name.clone()));
        }
        Ok(())
    }

    /// What `VAR_EXTERNAL` declares has to be there, and of the type that it says.
    pub(super) fn check_external(&mut self, decl: &VarDecl) -> Result<(), Error> {
        let error = |c: &Self, problem: String| {
            Err(c.error(decl.pos, format!("VAR_EXTERNAL {}: {problem}", decl.label)))
        };
        if decl.init.is_some() {
            return error(self, "its initial value is for VAR_GLOBAL to give".into());
        }
        let of_resource = self.resource_index.get(&decl.name);
        let of_resource = of_resource.filter(|_| self.within.is_none());
        let slot = { self.global_index.get(&decl.name) }
            .or(of_resource.map(|found| &found[0].1))
            .copied();
        if let Some(slot) = slot {
            self.used(&decl.name, slot, decl.pos);
            let (ty, global) = (
                self.resolve_type(&decl.ty)?,
                &self.code.globals[slot as usize],
            );
            if ty != global.ty {
                let (ty, of) = (self.name_of(&ty), self.name_of(&global.ty));
                return error(self, format!("the global variable is {of}, not {ty}"));
            }
        } else if self.external(&decl.name).is_none() {
            return error(self, "there is no such global variable".into());
        }
        Ok(())
    }

    fn push_var(&mut self, index: usize, var: Var, pos: Pos) -> Result<(), Error> {
        let pou = &mut self.code.pous[index];
        let slot = pou.vars.len() as u32;
        if let Some(known) = pou.slots.insert(var.name.clone(), slot) {
            let known = &mut pou.vars[known as usize];
            if known.access != Access::Private || known.owner == Some(index) {
                return Err(Error::new(
                    &self.file,
                    pos,
                    format!("{} is declared twice", var.label),
                ));
            }
            // What is PRIVATE to the block extended is for the methods of that one alone, which
            // find it where it is in their own block.
            known.name.push_str(" PRIVATE");
        }
        match var.class {
            VarClass::Input | VarClass::InOut | VarClass::Output => pou.params.push(slot),
            VarClass::Temp => pou.temps.push(slot),
            _ => {}
        }
        pou.vars.push(var);
        Ok(())
    }
}
