use crate::{
    Error, Pos,
    ast::{Access, Expr, PouKind},
    code::Ir,
    compiler::{Compiler, Naming, naming_of},
    value::{Type, Value},
};

impl<'u, 'r> Compiler<'u, 'r> {
    /// The full names `name` may stand for where the code being compiled is, the nearest first.
    pub(super) fn full_names(&self, name: &str) -> Vec<String> {
        let mut out = self.scope.names(name);
        out.retain(|full| self.may_see(full));
        out
    }

    /// Whether the code being compiled may see what has this full name: what is `INTERNAL`, or in
    /// a namespace that is, is for the namespace around it alone.
    fn may_see(&self, full: &str) -> bool {
        let here = &self.scope.namespace;
        self.internal.iter().all(|internal| {
            let inside = { full.strip_prefix(internal.as_str()) }
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'));
            let around = internal.rsplit_once('.').map_or("", |(around, _)| around);
            !inside
                || around.is_empty()
                || here == around
                || here
                    .strip_prefix(around)
                    .is_some_and(|rest| rest.starts_with('.'))
        })
    }

    /// The program, function block, function, class or interface `name` stands for.
    pub fn find_pou(&self, name: &str) -> Option<usize> {
        if self.scope.namespace.is_empty() && self.scope.using.is_empty() {
            return { self.pou_index.get(name).copied() }.filter(|_| self.may_see(name));
        }
        let names = self.full_names(name);
        names
            .iter()
            .find_map(|full| self.pou_index.get(full).copied())
    }

    /// Refuses a name that `USING` brings in from more than one namespace, and that is none of
    /// those around: the program has to say which it means.
    pub(super) fn unambiguous(&self, name: &str, pos: Pos) -> Result<(), Error> {
        if self.scope.using.len() < 2 {
            return Ok(());
        }
        let known = |full: &String| {
            self.may_see(full)
                && (self.pou_index.contains_key(full)
                    || self.types.contains_key(full)
                    || self.pending.contains_key(full))
        };
        let mut used: Vec<String> = self.scope.used(name).filter(known).collect();
        used.sort();
        used.dedup();
        if used.len() < 2 || self.scope.own(name).iter().any(known) {
            return Ok(());
        }
        Err(self.error(pos, format!("{name} is {}: say which", used.join(" and "))))
    }

    /// The type `name` stands for that gives names to values, if it is one.
    pub(super) fn find_naming(&self, name: &str) -> Option<usize> {
        let names = self.full_names(name);
        names
            .iter()
            .find_map(|full| naming_of(self.types.get(full)?))
    }

    /// The value a name stands for that a type gives it: the types that the code being compiled
    /// may name without their namespaces come first, and all of them have to agree.
    pub(super) fn named_value(&self, name: &str, pos: Pos) -> Result<Option<Value>, Error> {
        let all: Vec<&Naming> = { self.named.get(name).into_iter().flatten() }
            .map(|index| &self.namings[*index])
            .collect();
        let is_near = |naming: &&Naming| {
            let bare = naming.full.rsplit('.').next().unwrap_or_default();
            self.full_names(bare).contains(&naming.full)
        };
        let near: Vec<&Naming> = all.iter().copied().filter(is_near).collect();
        let found = if near.is_empty() { all } else { near };
        let value = found.first().and_then(|naming| naming.value(name));
        if found.iter().any(|naming| naming.value(name) != value) {
            let types: Vec<&str> = found.iter().map(|naming| naming.full.as_str()).collect();
            return Err(self.error(
                pos,
                format!(
                    "{name} is a value of {}: say which, as {}#{name}",
                    types.join(" and of "),
                    types[0]
                ),
            ));
        }
        Ok(value.cloned())
    }

    /// The value that `ty` gives the name `expr` is, if it does and no variable has the name.
    pub(super) fn value_named_by(&mut self, ty: &Type, expr: &Expr) -> Option<Value> {
        let Expr::Name(name, pos) = expr else {
            return None;
        };
        let value = self.namings[naming_of(ty)?].value(name).cloned()?;
        self.lookup(name, *pos).is_none().then_some(value)
    }

    /// The function block, class or program whose variables the code being compiled sees as
    /// its own: a method's is that of its block.
    pub fn context_class(&self) -> Option<usize> {
        let current = self.current?;
        let pou = &self.code.pous[current];
        match pou.kind {
            PouKind::Method => pou.owner,
            PouKind::FunctionBlock | PouKind::Class | PouKind::Program => Some(current),
            _ => None,
        }
    }

    /// Whether the code being compiled may reach a variable or a method `access` makes of
    /// `owner`.
    fn may_reach(&self, access: Access, owner: Option<usize>) -> bool {
        let Some(owner) = owner else {
            return true;
        };
        match access {
            Access::Public => true,
            Access::Private => self.context_class() == Some(owner),
            Access::Protected => self
                .context_class()
                .is_some_and(|class| self.code.is_a(class, owner)),
            Access::Internal => self.scope.namespace == self.code.pous[owner].namespace,
        }
    }

    /// What a message calls a type: by its name, if the program declares it.
    pub(super) fn name_of(&self, ty: &Type) -> String {
        match ty {
            Type::Struct(index) => self.code.structs[*index].name.clone(),
            Type::Enum(index) => self.namings[*index].full.clone(),
            Type::Fb(index) | Type::Interface(index) => self.code.pous[*index].label.clone(),
            Type::Ref(to) => format!("REF_TO {}", self.name_of(to)),
            Type::Alias(to) => format!("REFERENCE TO {}", self.name_of(to)),
            Type::Open { elem, .. } => format!("ARRAY[*] OF {}", self.name_of(elem)),
            Type::Array { low, len, elem } => {
                let high = low + *len as i64 - 1;
                format!("ARRAY[{low}..{high}] OF {}", self.name_of(elem))
            }
            _ => ty.name(),
        }
    }

    pub(super) fn mismatch(&self, from: &Type, to: &Type) -> String {
        format!(
            "{} does not go into {}",
            self.name_of(from),
            self.name_of(to)
        )
    }

    /// What a message calls the type of an expression.
    pub(super) fn type_name(&self, ir: &Ir, ty: Option<&Type>) -> String {
        match (ty, ir) {
            (Some(ty), _) => self.name_of(ty),
            (None, Ir::Const(Value::Ref(None))) => "NULL".to_owned(),
            (None, Ir::Const(value)) => value.kind().to_owned(),
            _ => "a number".to_owned(),
        }
    }

    pub(super) fn reach(
        &self,
        access: Access,
        owner: Option<usize>,
        what: &str,
        pos: Pos,
    ) -> Result<(), Error> {
        if self.may_reach(access, owner) {
            return Ok(());
        }
        let owner = owner.map_or("", |owner| self.code.pous[owner].label.as_str());
        let access = access.word();
        Err(self.error(pos, format!("{what} is {access} to {owner}")))
    }
}
