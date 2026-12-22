use std::collections::HashSet;

use crate::{
    Error, Pos,
    ast::{PouKind, VarClass},
    code::{Base, Place, Pou, Root, Step, Var},
    compiler::{Binding, Compiler, blocks_in},
    value::Type,
};

impl<'u, 'r> Compiler<'u, 'r> {
    pub(super) fn external(&mut self, name: &str) -> Option<(u32, Type)> {
        if let Some(known) = self.externals.get(name) {
            return known.clone();
        }
        let found = self.resolver.name(name);
        if let Some((id, _)) = &found {
            self.code
                .names
                .entry(*id)
                .or_insert_with(|| name.to_owned());
        }
        self.externals.insert(name.to_owned(), found.clone());
        found
    }

    /// The place of a variable that lives at `base`.
    fn var_place(var: &Var, root: Root, pos: Pos) -> Place {
        let mut place = Place::new(Base::Cell(root, var.offset), var.ty.clone(), pos);
        if let Some(id) = var.ext {
            place.base = Base::Ext(id);
            return place;
        }
        if var.is_linked() {
            place.base = Base::Cell(root, var.offset - 1);
            place.steps.push(Step::Home);
        }
        if var.open.is_some() {
            place.steps.push(Step::Through);
        }
        if let Type::Alias(to) = &var.ty {
            place.steps.push(Step::Through);
            place.ty = (**to).clone();
        }
        place
    }

    fn binding(var: &Var, root: Root, pos: Pos) -> Binding {
        let fold = var.constant && var.is_own() && var.ty.is_elementary() && !var.ty.is_reference();
        Binding {
            place: Self::var_place(var, root, pos),
            constant: var.constant,
            value: fold.then(|| var.init.clone().unwrap_or_else(|| var.ty.zero())),
        }
    }

    /// What variable `slot` of a POU stands for in its own code: the edge that an input of
    /// `R_EDGE` or `F_EDGE` sees, or the variable.
    fn bound(pou: &Pou, slot: u32, root: Root, pos: Pos) -> Binding {
        let var = &pou.vars[slot as usize];
        let seen = var.edge.map(|edge| &pou.vars[edge as usize]);
        let Some((seen, Type::StdFb(kind))) = seen.map(|seen| (seen, &seen.ty)) else {
            return Self::binding(var, root, pos);
        };
        let Some(output) = kind.field("Q") else {
            return Self::binding(var, root, pos);
        };
        let mut binding = Self::binding(seen, root, pos);
        binding.place.steps.push(Step::Field(output));
        binding.place.ty = Type::Bool;
        binding.constant = true;
        binding
    }

    /// What a name is: a variable of the POU being compiled, of the block a method is of, a
    /// global one, or the host's. The error says why it may not be reached.
    pub fn lookup(&mut self, name: &str, pos: Pos) -> Option<Binding> {
        if let Some(current) = self.current {
            let pou = &self.code.pous[current];
            let own = match pou.kind {
                PouKind::Function | PouKind::Method => Root::Frame,
                _ => Root::This,
            };
            if let Some(&slot) = pou.slots.get(name) {
                return Some(Self::bound(pou, slot, own, pos));
            }
            if pou.kind == PouKind::Method
                && let Some(owner) = pou.owner
            {
                let owner = &self.code.pous[owner];
                if let Some(&slot) = owner.slots.get(name) {
                    return Some(Self::bound(owner, slot, Root::This, pos));
                }
            }
        }
        let read_only = self.is_read_only(name);
        if let Some(&slot) = self.global_index.get(name) {
            self.used(name, slot, pos);
            let mut found = Self::binding(&self.code.globals[slot as usize], Root::Global, pos);
            found.constant |= read_only;
            return Some(found);
        }
        if let Some(mut found) = self.of_resource(name, pos) {
            found.constant |= read_only;
            return Some(found);
        }
        if let Some((at, pou)) = self.instance(name) {
            return Some(Binding {
                place: Place::new(Base::Cell(Root::Global, at), Type::Fb(pou), pos),
                constant: false,
                value: None,
            });
        }
        let (id, ty) = self.external(name)?;
        Some(Binding {
            place: Place::new(Base::Ext(id), ty, pos),
            constant: read_only,
            value: None,
        })
    }

    /// The global variable of a resource that a name stands for: in what the configuration says
    /// of a resource, its own; in a program, that of the resource in which it runs.
    fn of_resource(&mut self, name: &str, pos: Pos) -> Option<Binding> {
        let found = self.resource_index.get(name)?;
        let own = |slot: u32| Self::binding(&self.code.globals[slot as usize], Root::Global, pos);
        if let Some(within) = self.within {
            return { found.iter() }
                .find(|(of, _)| *of == within)
                .map(|(_, slot)| own(*slot));
        }
        let slot = found[0].1;
        let mut binding = own(slot);
        if let Some(number) = { self.repeated.iter() }.position(|known| known == name) {
            let alike = { found.iter() }.all(|(_, slot)| own(*slot).value == binding.value);
            binding.value = binding.value.filter(|_| alike);
            if self.current.is_none() && binding.value.is_none() {
                return None;
            }
            // The steps of one that is elsewhere, or at an address, are for its own cells.
            let ty = &self.code.globals[slot as usize].ty;
            binding.place.base = Base::Own(number);
            binding.place.steps = vec![Step::Through; usize::from(matches!(ty, Type::Alias(_)))];
        }
        self.used(name, slot, pos);
        Some(binding)
    }

    /// Notes what the code being compiled names of the global variables, for
    /// [`Compiler::check_uses`].
    pub(super) fn used(&mut self, name: &str, slot: u32, pos: Pos) {
        let Some(current) = self.current.filter(|_| self.resources.len() > 1) else {
            return;
        };
        let mut blocks = Vec::new();
        blocks_in(
            &self.code,
            &self.code.globals[slot as usize].ty,
            &mut blocks,
        );
        self.calls
            .extend(blocks.into_iter().map(|block| (current, block)));
        if self.resource_index.contains_key(name) {
            let place = self.error(pos, "");
            self.uses.push((current, name.to_owned(), place));
        }
    }

    /// The programs of a resource use its own global variables and those of the configuration, not
    /// those of another resource. When there is one alone, a program outside of it may use them
    /// too.
    pub(super) fn check_uses(&self) -> Result<(), Error> {
        for program in { self.code.programs.iter() }.filter(|program| !program.is_block) {
            let mut reached = HashSet::new();
            let mut todo = vec![program.pou];
            while let Some(pou) = todo.pop() {
                if reached.insert(pou) {
                    let found = &self.code.pous[pou];
                    todo.extend(found.base.iter().chain(found.methods.values()));
                    let calls = self.calls.iter().filter(|(by, _)| *by == pou);
                    todo.extend(calls.map(|(_, called)| called));
                    for var in &found.vars {
                        blocks_in(&self.code, &var.ty, &mut todo);
                    }
                }
            }
            let uses = self.uses.iter().filter(|(pou, ..)| reached.contains(pou));
            for (_, name, place) in uses {
                let found = &self.resource_index[name];
                let is_there = match program.resource {
                    Some(resource) => found.iter().any(|(of, _)| *of == resource),
                    None => found.len() == 1,
                };
                if !is_there {
                    let (of, slot) = found[0];
                    let wrong = format!(
                        "{} of {} is for the programs of that resource: {} runs {}",
                        self.code.globals[slot as usize].label,
                        self.resources[of],
                        program.info.name,
                        match program.resource {
                            Some(resource) => format!("in {}", self.resources[resource]),
                            None => "outside of it".to_owned(),
                        }
                    );
                    return Err(Error::new(&place.file, place.pos, wrong));
                }
            }
        }
        Ok(())
    }

    /// The program instance that a path of the configuration names: of the resource it begins
    /// with, or the only one of that name.
    fn instance(&self, name: &str) -> Option<(usize, usize)> {
        let of = |resource: Option<usize>| self.outside.get(&(resource, name.to_owned())).copied();
        if self.within.is_some() || self.outside.is_empty() {
            return of(self.within);
        }
        let mut found = (0..self.resources.len()).filter_map(|resource| of(Some(resource)));
        of(None).or_else(|| found.next().filter(|_| found.next().is_none()))
    }

    /// Why a name stands for nothing.
    pub(super) fn unknown(&self, name: &str, pos: Pos) -> Error {
        let first = name.split('.').next().unwrap_or(name);
        let found: Vec<&str> = { 0..self.resources.len() }
            .filter(|resource| self.is_in(Some(*resource), first))
            .map(|resource| self.resources[resource].as_str())
            .collect();
        self.error(
            pos,
            match (self.within, found.as_slice()) {
                (_, []) => format!("{name} is not declared"),
                (Some(within), _) => format!("{} has no {first}", self.resources[within]),
                (None, found) => format!(
                    "{first} is not the same in {}: say which, as {}.{first}",
                    found.join(" and in "),
                    found[0]
                ),
            },
        )
    }

    /// Whether the code being compiled may not change the global variable of this name.
    fn is_read_only(&self, name: &str) -> bool {
        let Some(current) = self.current.filter(|_| !self.read_only.is_empty()) else {
            return false;
        };
        let owner = self.code.pous[current].owner;
        { [Some(current), owner].into_iter().flatten() }
            .any(|pou| self.read_only.contains(&(pou, name.to_owned())))
    }

    /// The variable of the block whose code is being compiled that a name stands for, if it
    /// stands for one it may not reach.
    pub(super) fn hidden(&self, name: &str, pos: Pos) -> Result<(), Error> {
        let Some(class) = self.context_class() else {
            return Ok(());
        };
        let current = self.current.and_then(|current| {
            let pou = &self.code.pous[current];
            pou.slots
                .get(name)
                .map(|slot| &pou.vars[*slot as usize])
                .filter(|_| pou.kind != PouKind::Method)
        });
        let of_class = || {
            let pou = &self.code.pous[class];
            pou.slots.get(name).map(|slot| &pou.vars[*slot as usize])
        };
        let own_method_var = self.current.is_some_and(|current| {
            let pou = &self.code.pous[current];
            pou.kind == PouKind::Method && pou.slots.contains_key(name)
        });
        if own_method_var {
            return Ok(());
        }
        match current.or_else(of_class) {
            Some(var)
                if current.is_none() && matches!(var.class, VarClass::InOut | VarClass::Temp) =>
            {
                let why = "is for the statements of its block: a method has parameters of its own";
                Err(self.error(pos, format!("{} {why}", var.label)))
            }
            Some(var) => self.reach(var.access, var.owner, &var.label, pos),
            None => Ok(()),
        }
    }
}
