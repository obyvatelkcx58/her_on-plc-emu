use crate::{
    Error, Pos,
    ast::{self, Expr, PouKind, Unit, VarClass},
    code::{Base, Code, Ir, Place, Root, Shared, Step},
    compiler::{Compiler, OpenVar, fixed_cell},
    value::{Address, Reference, Type, Value},
    visitor::Visitor,
};

/// The first two names of a path.
fn front(path: &Expr) -> Option<(&str, &str)> {
    match path {
        Expr::Member(base, field, _) => match &**base {
            Expr::Name(name, _) => Some((name, field)),
            base => front(base),
        },
        Expr::Index(base, ..) | Expr::Part(base, ..) => front(base),
        _ => None,
    }
}

/// A path without the name in front.
fn without_front(path: &Expr) -> Expr {
    let rest = |base: &Expr| Box::new(without_front(base));
    match path {
        Expr::Member(base, field, pos) if matches!(**base, Expr::Name(..)) => {
            Expr::Name(field.clone(), *pos)
        }
        Expr::Member(base, field, pos) => Expr::Member(rest(base), field.clone(), *pos),
        Expr::Index(base, indices, pos) => Expr::Index(rest(base), indices.clone(), *pos),
        Expr::Part(base, width, index, pos) => Expr::Part(rest(base), *width, *index, *pos),
        other => other.clone(),
    }
}

impl<'u> Compiler<'u, '_> {
    /// An index: an integer, which lies from `low` to `high` if it is a constant.
    pub(super) fn subscript(&mut self, index: &Expr, low: i64, high: i64) -> Result<Ir, Error> {
        let (ir, ty) = self.visit_expr(index)?;
        let whole = match (&ir, &ty) {
            (_, Some(ty)) => matches!(ty, Type::Int { .. } | Type::Enum(_)),
            (Ir::Const(value), None) => matches!(value, Value::Int(_)),
            (_, None) => true,
        };
        if !whole {
            return Err(self.error(index.pos(), "an index is an integer"));
        }
        if let Ir::Const(value) = &ir
            && let Some(number) = value.as_i64()
            && !(low..=high).contains(&number)
        {
            let problem = format!("index {number} is outside {low}..{high}");
            return Err(self.error(index.pos(), problem));
        }
        Ok(ir)
    }

    /// Where a variable is that a path names as program `pou` does, in the instance of it whose
    /// variables begin at cell `at`; and whether it is a constant.
    pub(super) fn place_in(
        &mut self,
        pou: usize,
        at: usize,
        path: &Expr,
    ) -> Result<(Place, bool), Error> {
        let scope = self.scope_of(pou);
        let scope = std::mem::replace(&mut self.scope, scope);
        let current = self.current.replace(pou);
        let found = self.place(path);
        (self.scope, self.current) = (scope, current);
        let (mut place, constant) = found?;
        if let Base::Cell(Root::This, offset) = place.base {
            place.base = Base::Cell(Root::Global, at + offset);
        }
        Ok((place, constant))
    }

    /// `VAR_CONFIG` and `VAR_ACCESS`: the values and addresses the first gives, to be set in
    /// the memory, with their files.
    pub(super) fn configuration(
        &mut self,
        units: &[&'u Unit],
        open: &[OpenVar],
    ) -> Result<Vec<(Place, Value, String)>, Error> {
        self.outside = { self.code.programs.iter() }
            .filter(|program| !program.is_block)
            .map(|program| {
                let name = program.info.name.to_uppercase();
                let name = name.rsplit('.').next().unwrap_or_default().to_owned();
                ((program.resource, name), (program.at, program.pou))
            })
            .collect();
        let configurations: Vec<&String> = { units.iter() }
            .flat_map(|unit| &unit.configurations)
            .collect();
        let mut settings = Vec::new();
        let mut shared: Vec<Shared> = Vec::new();
        for unit in units {
            self.file = unit.file.clone();
            for setting in &unit.settings {
                let path = self.enter(&setting.path, &configurations);
                let (mut place, _) = self.place(&path)?;
                let named_ty = match &setting.ty {
                    Some(ty) => Some(self.resolve_type(ty)?),
                    None => None,
                };
                if let Some(direct) = &setting.at {
                    if matches!(place.steps.last(), Some(Step::Through)) {
                        place.steps.pop();
                    }
                    let var = fixed_cell(&place)
                        .and_then(|cell| open.iter().find(|known| known.cell == cell));
                    let Some(var) = var else {
                        return Err(self.error(
                            setting.pos,
                            "AT in VAR_CONFIG gives an address to a variable declared AT %I*, \
                             %Q* or %M*",
                        ));
                    };
                    if var.area != direct.location {
                        return Err(self.error(
                            setting.pos,
                            format!("{direct} is not in the area of %{}*", var.area),
                        ));
                    }
                    let ty = place.ty.clone();
                    if let Some(named) = &named_ty
                        && *named != ty
                    {
                        return Err(self.error(
                            setting.pos,
                            format!(
                                "the variable is {}, not {}",
                                self.name_of(&ty),
                                self.name_of(named)
                            ),
                        ));
                    }
                    let (id, _) = self.resolver.direct(direct, Some(&ty)).map_err(|message| {
                        self.error(setting.pos, format!("{direct}: {message}"))
                    })?;
                    self.code
                        .names
                        .entry(id)
                        .or_insert_with(|| direct.to_string());
                    let init = match &setting.init {
                        Some(init) => Some(self.init_value(&ty, init, setting.pos)?),
                        None => var.init.clone(),
                    };
                    if let Some(value) = init {
                        self.code.located.push((id, value));
                    }
                    let reference = Reference {
                        to: Address::Host(id, Vec::new()),
                        call: 0,
                        class: None,
                        range: (0, 1),
                        bounds: Vec::new(),
                    };
                    let mut cell = place.clone();
                    cell.ty = Type::Alias(Box::new(ty));
                    settings.push((
                        cell,
                        Value::Ref(Some(Box::new(reference))),
                        self.file.clone(),
                    ));
                    continue;
                }
                if let Some(named) = &named_ty
                    && *named != place.value_type()
                {
                    return Err(self.error(
                        setting.pos,
                        format!(
                            "the variable is {}, not {}",
                            self.name_of(&place.value_type()),
                            self.name_of(named)
                        ),
                    ));
                }
                let Some(init) = &setting.init else {
                    continue;
                };
                if !place.is_steady() {
                    return Err(self.error(
                        setting.pos,
                        "VAR_CONFIG names one variable: its indexes are constants",
                    ));
                }
                let value = self.init_value(&place.value_type(), init, setting.pos)?;
                if let Base::Ext(id) = place.base
                    && place.steps.is_empty()
                    && place.part.is_none()
                {
                    self.code.located.push((id, value));
                    continue;
                }
                settings.push((place, value, self.file.clone()));
            }
            for access in &unit.access {
                let path = self.enter(&access.path, &configurations);
                let found = self.place(&path)?;
                self.share(access, access.label.clone(), found, &mut shared)?;
            }
        }
        self.within = None;
        for index in 0..self.code.programs.len() {
            let program = &self.code.programs[index];
            if program.is_block {
                continue;
            }
            let (pou, at, name) = (program.pou, program.at, program.info.name.clone());
            let (ast, file) = self.asts[pou];
            self.file = file.to_owned();
            for access in &ast.shared {
                let mut first = &access.path;
                while let Expr::Member(base, ..) | Expr::Index(base, ..) | Expr::Part(base, ..) =
                    first
                {
                    first = base;
                }
                let found = &self.code.pous[pou];
                let class = match first {
                    Expr::Name(name, _) => { found.slots.get(name) }
                        .map_or(VarClass::External, |slot| found.vars[*slot as usize].class),
                    _ => VarClass::Local,
                };
                if matches!(class, VarClass::External | VarClass::InOut | VarClass::Temp) {
                    return Err(self.error(
                        access.pos,
                        format!(
                            "{}: VAR_ACCESS of a program is for the variables it keeps",
                            access.label
                        ),
                    ));
                }
                if found.slots.contains_key(&access.label.to_uppercase()) {
                    let problem = format!("{} is declared twice", access.label);
                    return Err(self.error(access.pos, problem));
                }
                let found = self.place_in(pou, at, &access.path)?;
                let label = format!("{name}.{}", access.label);
                self.share(access, label, found, &mut shared)?;
            }
        }
        self.outside.clear();
        self.code.shared = shared;
        Ok(settings)
    }

    /// A path of the configuration from the resource on that it begins with: without the names
    /// of the configuration and the resource, which it may leave out.
    fn enter(&mut self, path: &Expr, configurations: &[&String]) -> Expr {
        let mut path = path.clone();
        self.within = None;
        while let Some((first, second)) = front(&path) {
            let resource = self.resource(first);
            if resource.is_some() && (self.is_in(resource, second) || !self.is_known(first)) {
                self.within = resource;
                return without_front(&path);
            }
            if self.is_known(first) || !configurations.iter().any(|known| *known == first) {
                break;
            }
            path = without_front(&path);
        }
        path
    }

    /// Whether a resource has a program or a global variable of this name.
    pub(super) fn is_in(&self, resource: Option<usize>, name: &str) -> bool {
        let mut globals = self.resource_index.get(name).into_iter().flatten();
        self.outside.contains_key(&(resource, name.to_owned()))
            || globals.any(|(of, _)| Some(*of) == resource)
    }

    /// Whether the configuration, or a resource of it, has a program or a global variable of this
    /// name.
    fn is_known(&self, name: &str) -> bool {
        let mut of_resources = (0..self.resources.len()).map(Some);
        self.global_index.contains_key(name)
            || self.is_in(None, name)
            || of_resources.any(|resource| self.is_in(resource, name))
    }

    /// Gives a variable a name that `VAR_ACCESS` declares, if it is of the type it says.
    fn share(
        &mut self,
        access: &ast::AccessPath,
        label: String,
        (place, constant): (Place, bool),
        shared: &mut Vec<Shared>,
    ) -> Result<(), Error> {
        let (ty, of) = (self.resolve_type(&access.ty)?, place.value_type());
        let problem = if { shared.iter() }.any(|known| known.label.eq_ignore_ascii_case(&label)) {
            "it is declared twice".into()
        } else if of != ty {
            format!(
                "the variable is {}, not {}",
                self.name_of(&of),
                self.name_of(&ty)
            )
        } else if !place.is_steady() {
            "a path names one variable: its indexes are constants".into()
        } else if constant && access.writable {
            "a constant is READ_ONLY".into()
        } else {
            shared.push(Shared {
                label,
                place,
                writable: access.writable,
            });
            return Ok(());
        };
        Err(self.error(access.pos, format!("{}: {problem}", access.label)))
    }

    /// The variables `AT %I*` of the global variables and the program instances, whose cells
    /// have their initial values.
    pub(super) fn open_vars(&mut self, cells: &[Value]) -> Result<Vec<OpenVar>, Error> {
        let mut open = Vec::new();
        for var in &self.code.globals {
            open_in(&self.code, &var.label, &var.ty, var.offset, &mut open);
        }
        for program in { self.code.programs.iter() }.filter(|program| !program.is_block) {
            let ty = Type::Fb(program.pou);
            open_in(&self.code, &program.info.name, &ty, program.at, &mut open);
        }
        for (var, ty) in &mut open {
            // What the variable it is a member of gives it counts as well.
            let held = self.code.gather(ty, cells, var.cell);
            if var.init.is_some() || held != self.default_value(ty, Pos::default())? {
                var.init = Some(held);
            }
        }
        Ok(open.into_iter().map(|(var, _)| var).collect())
    }

    /// Every variable `AT %I*` of the program instances and the global variables has an address,
    /// and none is in the variables of a function or a method.
    pub(super) fn check_open(
        &self,
        settings: &[(Place, Value, String)],
        open: &[OpenVar],
    ) -> Result<(), Error> {
        let given: Vec<usize> = settings
            .iter()
            .filter(|(place, ..)| matches!(place.ty, Type::Alias(_)))
            .filter_map(|(place, ..)| fixed_cell(place))
            .collect();
        if let Some(OpenVar { name, area, .. }) = open.iter().find(|var| !given.contains(&var.cell))
        {
            return Err(Error::new(
                "",
                Pos::default(),
                format!("{name} is declared AT %{area}*: VAR_CONFIG gives it no address"),
            ));
        }
        for pou in &self.code.pous {
            if !matches!(pou.kind, PouKind::Function | PouKind::Method) {
                continue;
            }
            for var in &pou.vars {
                let mut open = Vec::new();
                open_in(&self.code, &var.label, &var.ty, var.offset, &mut open);
                if let Some((OpenVar { name, area, .. }, _)) = open.first() {
                    return Err(Error::new(
                        &pou.file,
                        pou.pos,
                        format!(
                            "{name} is declared AT %{area}*: the variables of a function or a \
                             method have no address"
                        ),
                    ));
                }
            }
        }
        Ok(())
    }
}

/// The variables `AT %I*` in a value of type `ty` at cell `at`, with their types.
fn open_in(code: &Code, name: &str, ty: &Type, at: usize, out: &mut Vec<(OpenVar, Type)>) {
    let vars = match ty {
        Type::Array { low, len, elem } if !elem.is_elementary() => {
            let size = code.size(elem);
            for number in 0..*len {
                let name = format!("{name}[{}]", low + number as i64);
                open_in(code, &name, elem, at + number * size, out);
            }
            return;
        }
        Type::Struct(index) => &code.structs[*index].fields,
        Type::Fb(index) => &code.pous[*index].vars,
        _ => return,
    };
    for var in vars {
        let (name, cell) = (format!("{name}.{}", var.label), at + var.offset);
        if let Some(area) = var.open {
            let found = OpenVar {
                name,
                area,
                cell,
                init: var.init.clone(),
            };
            out.push((found, var.ty.clone()));
        } else if var.is_own() && !var.is_linked() {
            open_in(code, &name, &var.ty, cell, out);
        }
    }
}
