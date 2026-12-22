use crate::{
    code::{Base, Place, Root, Step},
    machine::{LINKS_DEEP, Machine, Targets, WATCH_LIMIT, is_portable},
    value::{Address, Type, Value},
};

impl Machine {
    /// The first cell of a variable of what begins at `base`: of what it is linked to, for a
    /// `VAR_IN_OUT` linked to a variable that stays.
    pub(super) fn home(&self, var: &crate::code::Var, base: usize) -> usize {
        let at = base + var.offset;
        if !var.is_linked() {
            return at;
        }
        match self.cells.get(at - 1) {
            Some(Value::Ref(Some(reference))) => match reference.to {
                Address::Cell(cell) if reference.call == 0 && cell < self.code.memory => cell,
                _ => at,
            },
            _ => at,
        }
    }

    /// The variables in a value of type `ty` at cell `at`, one by one, named from `name`.
    /// References are shown as the names of what they refer to when `targets` is there, and
    /// left out otherwise.
    pub(super) fn flatten(
        &self,
        name: &str,
        ty: &Type,
        at: usize,
        mut targets: Option<&mut Option<Targets>>,
        depth: u32,
        out: &mut Vec<(String, Value)>,
    ) {
        if out.len() >= WATCH_LIMIT || depth > LINKS_DEEP {
            return;
        }
        match ty {
            Type::Array { low, len, elem } => {
                let size = self.code.size(elem);
                for number in 0..*len {
                    let name = format!("{name}[{}]", low + number as i64);
                    let targets = targets.as_deref_mut();
                    self.flatten(&name, elem, at + number * size, targets, depth, out);
                }
            }
            Type::Struct(index) => {
                for field in &self.code.structs[*index].fields {
                    let name = format!("{name}.{}", field.label);
                    let targets = targets.as_deref_mut();
                    self.flatten(&name, &field.ty, at + field.offset, targets, depth, out);
                }
            }
            Type::Fb(index) => {
                for var in &self.code.pous[*index].vars {
                    if var.is_own() && !var.is_hidden() {
                        let name = format!("{name}.{}", var.label);
                        let home = self.home(var, at);
                        let depth = depth + u32::from(home != at + var.offset);
                        let targets = targets.as_deref_mut();
                        self.flatten(&name, &var.ty, home, targets, depth, out);
                    }
                }
            }
            Type::StdFb(kind) => {
                for (number, field) in kind.fields().iter().enumerate() {
                    let value = self.cells.get(at + number).cloned().unwrap_or_default();
                    out.push((format!("{name}.{}", field.name), value));
                }
            }
            ty if ty.is_reference() => {
                if let Some(targets) = targets {
                    let value = self.cells.get(at).cloned().unwrap_or_default();
                    let shown = self.target(&value, ty, targets);
                    out.push((name.to_owned(), Value::Str(shown)));
                }
            }
            _ => out.push((
                name.to_owned(),
                self.cells.get(at).cloned().unwrap_or_default(),
            )),
        }
    }

    /// What a reference refers to, by name.
    fn target(&self, value: &Value, ty: &Type, targets: &mut Option<Targets>) -> String {
        let Value::Ref(Some(reference)) = value else {
            return "NULL".into();
        };
        match &reference.to {
            Address::Host(id, path) => {
                let name = self.code.names.get(id).cloned().unwrap_or_default();
                match path.as_slice() {
                    [] => name,
                    path => {
                        let path: Vec<String> = path.iter().map(usize::to_string).collect();
                        format!("{name}[{}]", path.join(","))
                    }
                }
            }
            Address::Cell(cell) if reference.call != 0 || *cell >= self.code.memory => {
                "a variable of a call that has ended".into()
            }
            Address::Cell(cell) => {
                let targets = targets.get_or_insert_with(|| self.targets());
                let class = |ty: &Type| match ty {
                    Type::Fb(class) => Some(*class),
                    _ => None,
                };
                let fits = |(_, found): &&(String, Type)| match ty {
                    Type::Interface(interface) => {
                        class(found).is_some_and(|found| self.code.is_a(found, *interface))
                    }
                    Type::Ref(to) | Type::Alias(to) => match (class(to), class(found)) {
                        (Some(to), Some(found)) => self.code.is_a(found, to),
                        _ => found == &**to,
                    },
                    _ => false,
                };
                let names = targets.get(cell).map(Vec::as_slice).unwrap_or_default();
                { names.iter().find(fits).or(names.first()) }
                    .map_or_else(|| format!("cell {cell}"), |(name, _)| name.clone())
            }
        }
    }

    /// Every variable of the memory, by the first cell of it.
    fn targets(&self) -> Targets {
        let mut out = Targets::new();
        for var in &self.code.globals {
            if var.is_own() {
                self.mark(&var.label, &var.ty, var.offset, &mut out);
            }
        }
        for program in self.instances() {
            let ty = Type::Fb(program.pou);
            self.mark(&program.info.name, &ty, program.at, &mut out);
        }
        out
    }

    fn mark(&self, name: &str, ty: &Type, at: usize, out: &mut Targets) {
        out.entry(at)
            .or_default()
            .push((name.to_owned(), ty.clone()));
        match ty {
            Type::Array { low, len, elem } => {
                let size = self.code.size(elem);
                for number in 0..*len {
                    let name = format!("{name}[{}]", low + number as i64);
                    self.mark(&name, elem, at + number * size, out);
                }
            }
            Type::Struct(index) => {
                for field in &self.code.structs[*index].fields {
                    self.mark(
                        &format!("{name}.{}", field.label),
                        &field.ty,
                        at + field.offset,
                        out,
                    );
                }
            }
            Type::Fb(index) => {
                for var in &self.code.pous[*index].vars {
                    if var.is_own() && !var.is_hidden() {
                        self.mark(
                            &format!("{name}.{}", var.label),
                            &var.ty,
                            at + var.offset,
                            out,
                        );
                    }
                }
            }
            _ => {}
        }
    }

    /// The global variables with their values, named as [`Machine::variables`] names them.
    /// References are left out: they mean something only in this machine.
    pub fn global_variables(&self) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        for var in &self.code.globals {
            if var.is_own() {
                self.flatten(&var.label, &var.ty, var.offset, None, 0, &mut out);
            }
        }
        out
    }

    /// Every variable with its value: global ones by name, a program's as `Program.name`,
    /// members and elements as `Program.timer.Q` and `Program.table[3]`, and last the names
    /// `VAR_ACCESS` gives. A reference is shown as the name of what it refers to, or `NULL`.
    /// Variables located at direct addresses are the host's and are not listed.
    pub fn variables(&self) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        let mut targets = None;
        for var in &self.code.globals {
            if var.is_own() {
                let targets = Some(&mut targets);
                self.flatten(&var.label, &var.ty, var.offset, targets, 0, &mut out);
            }
        }
        for program in self.instances() {
            for var in &self.code.pous[program.pou].vars {
                if var.is_own() && !var.is_hidden() {
                    let name = format!("{}.{}", program.info.name, var.label);
                    let at = self.home(var, program.at);
                    let targets = Some(&mut targets);
                    self.flatten(&name, &var.ty, at, targets, 0, &mut out);
                }
            }
        }
        for shared in &self.code.shared {
            if let Some(at) = self.fixed(&shared.place) {
                let Some(part) = &shared.place.part else {
                    let targets = Some(&mut targets);
                    self.flatten(&shared.label, &shared.place.ty, at, targets, 0, &mut out);
                    continue;
                };
                // A string may have no such character now.
                let whole = self.cells.get(at).cloned().unwrap_or_default();
                let value = part.of(&whole, part.number());
                let value = value.unwrap_or_else(|_| Value::Str(String::new()));
                out.push((shared.label.clone(), value));
            }
        }
        out
    }

    /// The value of one variable, named as [`Machine::variables`] names it, in any case.
    pub fn watch(&self, path: &str) -> Option<Value> {
        self.variables()
            .into_iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(path))
            .map(|(_, value)| value)
    }

    /// The cell of a place that is the same whenever it is asked for, and in the memory.
    fn fixed(&self, place: &Place) -> Option<usize> {
        let Base::Cell(Root::Global, mut at) = place.base else {
            return None;
        };
        for step in &place.steps {
            match step {
                Step::Field(offset) => at += offset,
                Step::Index {
                    low,
                    len,
                    size,
                    index: crate::code::Ir::Const(index),
                } => {
                    let offset = index.as_i64()?.checked_sub(*low)?;
                    if offset < 0 || offset >= *len as i64 {
                        return None;
                    }
                    at += offset as usize * size;
                }
                Step::Home => match self.cells.get(at)? {
                    Value::Ref(Some(reference)) => match reference.to {
                        Address::Cell(cell) if reference.call == 0 => at = cell,
                        _ => return None,
                    },
                    _ => at += 1,
                },
                _ => return None,
            }
        }
        (at < self.cells.len()).then_some(at)
    }

    /// The cell and type of the variable named `wanted`, inside a value of type `ty` at `at`
    /// named `name`.
    fn find(&self, name: &str, ty: &Type, at: usize, wanted: &str) -> Option<(usize, Type)> {
        if name.eq_ignore_ascii_case(wanted) {
            return ty.is_elementary().then(|| (at, ty.clone()));
        }
        // Only into what the wanted name goes on from.
        let goes_on = wanted.len() > name.len()
            && wanted.is_char_boundary(name.len())
            && wanted[..name.len()].eq_ignore_ascii_case(name)
            && matches!(wanted.as_bytes()[name.len()], b'.' | b'[');
        if !goes_on {
            return None;
        }
        match ty {
            Type::Array { low, len, elem } => {
                let size = self.code.size(elem);
                (0..*len).find_map(|number| {
                    let name = format!("{name}[{}]", low + number as i64);
                    self.find(&name, elem, at + number * size, wanted)
                })
            }
            Type::Struct(index) => self.code.structs[*index].fields.iter().find_map(|field| {
                let name = format!("{name}.{}", field.label);
                self.find(&name, &field.ty, at + field.offset, wanted)
            }),
            Type::Fb(index) => { self.code.pous[*index].vars.iter() }
                .filter(|var| var.is_own() && !var.is_hidden())
                .find_map(|var| {
                    let name = format!("{name}.{}", var.label);
                    self.find(&name, &var.ty, self.home(var, at), wanted)
                }),
            Type::StdFb(kind) => {
                { kind.fields().iter().enumerate() }.find_map(|(number, field)| {
                    let name = format!("{name}.{}", field.name);
                    self.find(&name, &field.ty, at + number, wanted)
                })
            }
            _ => None,
        }
    }

    /// Stores a value in one variable, named as [`Machine::variables`] names it. The program
    /// may well overwrite it at its next scan.
    pub fn poke(&mut self, path: &str, value: Value) -> Result<(), String> {
        let mut found = None;
        for var in &self.code.globals {
            if found.is_none() && var.is_own() {
                found = self.find(&var.label, &var.ty, var.offset, path);
            }
        }
        for program in self.instances() {
            for var in &self.code.pous[program.pou].vars {
                if found.is_none() && var.is_own() && !var.is_hidden() {
                    let name = format!("{}.{}", program.info.name, var.label);
                    found = self.find(&name, &var.ty, self.home(var, program.at), path);
                }
            }
        }
        for shared in &self.code.shared {
            if found.is_none() && shared.label.eq_ignore_ascii_case(path) {
                if !shared.writable {
                    return Err(format!("{} is READ_ONLY", shared.label));
                }
                let place = &shared.place;
                let Some(at) = self.fixed(place) else {
                    return Err(format!("{} is not a variable of the memory", shared.label));
                };
                if let Some(part) = &place.part {
                    let value = place.value_type().coerce(value)?;
                    let whole = self.cells[at].clone();
                    let whole = part.put(&place.ty, whole, part.number(), value)?;
                    self.put(at, place.ty.coerce(whole)?);
                    return Ok(());
                }
                found = Some((at, place.ty.clone()));
            }
        }
        let Some((at, ty)) = found else {
            return Err(format!("there is no variable {path}"));
        };
        if ty.is_reference() {
            return Err(format!(
                "{path} is a reference: the program sets what it refers to"
            ));
        }
        self.put(at, ty.coerce(value)?);
        Ok(())
    }

    /// Stores a value in a cell, and what shares its bytes takes it.
    fn put(&mut self, at: usize, value: Value) {
        self.cells[at] = value;
        self.code
            .share(&self.code.overlaps, 0, &mut self.cells, at, 1);
    }

    /// The global variables other machines may share: name as spelled, and type. Where several
    /// resources have one of the same name, that of the resource is in front, `Cpu1.own`.
    pub fn globals(&self) -> Vec<(String, Type)> {
        { self.code.globals.iter() }
            .filter(|var| var.is_own() && is_portable(&var.ty))
            .map(|var| (var.label.clone(), var.ty.clone()))
            .collect()
    }

    /// Where the global variable `name`, in upper case, or a member of one (`PUMP.SPEED`) is,
    /// and its type, if another machine may share it: one of elementary values, or an array of
    /// them.
    pub fn global(&self, name: &str) -> Option<(usize, Type)> {
        let mut globals = self.code.globals.iter().filter(|var| var.is_own());
        let (var, rest) = globals.find_map(|var| {
            let rest = name.strip_prefix(&var.name)?;
            (rest.is_empty() || rest.starts_with('.')).then_some((var, rest))
        })?;
        let (mut at, mut ty) = (var.offset, var.ty.clone());
        for field in rest.split('.').skip(1) {
            let (offset, inner) = self.code.member(&ty, field)?;
            at += offset;
            ty = inner;
        }
        is_portable(&ty).then_some((at, ty))
    }

    /// The cell and type of the element `path` leads to, in what [`Machine::global`] found.
    fn global_cell<'t>(
        &self,
        at: usize,
        ty: &'t Type,
        path: &[usize],
    ) -> Option<(usize, &'t Type)> {
        let (mut at, mut ty) = (at, ty);
        for &number in path {
            let Type::Array { len, elem, .. } = ty else {
                return None;
            };
            if number >= *len {
                return None;
            }
            at += number * self.code.size(elem);
            ty = elem;
        }
        Some((at, ty))
    }

    /// The value of what [`Machine::global`] found at `at`, of type `ty`, or of the element of
    /// it `path` leads to.
    pub fn load_global(&self, at: usize, ty: &Type, path: &[usize]) -> Value {
        match self.global_cell(at, ty, path) {
            Some((at, ty @ Type::Array { .. })) => self.code.gather(ty, &self.cells, at),
            Some((at, _)) => self.cells.get(at).cloned().unwrap_or_default(),
            None => Value::default(),
        }
    }

    /// Stores a value in what [`Machine::global`] found at `at`, of type `ty`, or in the element
    /// of it `path` leads to. What does not fit the variable's type is dropped.
    pub fn store_global(&mut self, at: usize, ty: &Type, path: &[usize], value: Value) {
        let Some((at, ty)) = self.global_cell(at, ty, path) else {
            return;
        };
        let ty = ty.clone();
        if let Ok(value) = ty.coerce(value) {
            match ty {
                Type::Array { .. } => {
                    let size = self.code.size(&ty);
                    self.code.spread(&ty, value, &mut self.cells, at);
                    self.code
                        .share(&self.code.overlaps, 0, &mut self.cells, at, size);
                }
                _ => self.put(at, value),
            }
        }
    }
}
