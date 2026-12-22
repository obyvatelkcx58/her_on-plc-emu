use std::collections::HashMap;

use crate::{
    Error, Pos,
    ast::{self, Init, PouKind, Scope, Side, TypeKind, TypeRef, Unit, VarBlock},
    builtins::{Builtin, StdFb},
    code::Pou,
    compiler::{CALLED_BY_THE_CONTROLLER, Compiler, Stage, is_newer},
    value::{Type, Value},
};

impl<'u> Compiler<'u, '_> {
    /// Programs, function blocks, functions, classes, interfaces and methods by name, so that
    /// anything can refer to them.
    pub(super) fn register(&mut self, units: &[&'u Unit]) -> Result<(), Error> {
        let taken = |name: &str| {
            (!is_newer(name) && (Type::elementary(name).is_some() || StdFb::lookup(name).is_some()))
                || Builtin::lookup(name).is_some()
        };
        for unit in units {
            self.file = unit.file.clone();
            for pou in &unit.pous {
                if taken(&pou.name)
                    || self
                        .pou_index
                        .insert(pou.name.clone(), self.code.pous.len())
                        .is_some()
                {
                    return Err(self.error(pou.pos, format!("the name {} is taken", pou.label)));
                }
                let owner = self.push_pou(pou, &unit.file, None);
                for (at, method) in pou.methods.iter().enumerate() {
                    if CALLED_BY_THE_CONTROLLER.contains(&method.name.as_str()) {
                        return Err(self.error(
                            method.pos,
                            format!(
                                "a controller calls {} as it makes an instance or lets it go, \
                                 which the emulator does not: give the variables initial values",
                                method.label
                            ),
                        ));
                    }
                    if pou.methods[..at]
                        .iter()
                        .any(|other| other.key() == method.key())
                    {
                        let what = match method.side {
                            Some(Side::Get) => "PROPERTY_GET",
                            Some(Side::Set) => "PROPERTY_SET",
                            None => "the method",
                        };
                        return Err(self.error(
                            method.pos,
                            format!("{what} {} is declared twice", method.label),
                        ));
                    }
                    self.push_pou(method, &unit.file, Some(owner));
                }
            }
        }
        Ok(())
    }

    fn push_pou(&mut self, ast: &'u ast::Pou, file: &'u str, owner: Option<usize>) -> usize {
        let index = self.code.pous.len();
        let (label, in_interface) = match owner {
            Some(owner) => (
                format!("{}.{}", self.code.pous[owner].label, ast.label),
                self.code.pous[owner].kind == PouKind::Interface,
            ),
            None => (ast.label.clone(), false),
        };
        self.code.pous.push(Pou {
            label,
            kind: ast.kind,
            file: file.to_owned(),
            pos: ast.pos,
            vars: Vec::new(),
            slots: HashMap::new(),
            params: Vec::new(),
            temps: Vec::new(),
            ret: None,
            frame: Vec::new(),
            links: Vec::new(),
            temp_links: Vec::new(),
            body: Vec::new(),
            base: None,
            interfaces: Vec::new(),
            methods: HashMap::new(),
            owner,
            access: ast.access,
            is_final: ast.is_final,
            is_abstract: ast.is_abstract || in_interface,
            namespace: ast.scope.namespace.clone(),
            size: 0,
            edges: Vec::new(),
            overlaps: Vec::new(),
        });
        self.asts.push((ast, file));
        self.stages.push(Stage::Todo);
        index
    }

    /// Types by name. Enumerations at once: they lean on nothing.
    pub(super) fn declare_types(
        &mut self,
        units: &[&'u Unit],
    ) -> Result<Vec<(String, Pos, String, Scope)>, Error> {
        let mut declared: Vec<(String, Pos, String, Scope)> = Vec::new();
        for unit in units {
            self.file = unit.file.clone();
            for decl in &unit.types {
                let name = &decl.name;
                let taken = (!is_newer(name)
                    && (Type::elementary(name).is_some() || StdFb::lookup(name).is_some()))
                    || self.pou_index.contains_key(name)
                    || declared.iter().any(|(known, ..)| known == name);
                if taken {
                    return Err(self.error(decl.pos, format!("the name {name} is taken")));
                }
                declared.push((
                    name.clone(),
                    decl.pos,
                    unit.file.clone(),
                    decl.scope.clone(),
                ));
                match &decl.kind {
                    TypeKind::Enum {
                        values,
                        base,
                        default,
                    } => {
                        self.scope = decl.scope.clone();
                        self.declare_enum(name, values, base.as_ref(), default.as_ref(), decl.pos)?;
                    }
                    _ => {
                        self.pending
                            .insert(name.clone(), (decl, unit.file.as_str()));
                    }
                }
            }
        }
        self.scope = Scope::default();
        Ok(declared)
    }

    /// The resource of this name; `None` is for what a configuration has outside of them.
    pub(super) fn resource(&self, name: &str) -> Option<usize> {
        let known = |known: &String| known.eq_ignore_ascii_case(name);
        self.resources.iter().position(known)
    }

    /// Global variables: constants of one value first, since array bounds and initial values
    /// lean on them.
    pub(super) fn declare_globals(
        &mut self,
        units: &[&'u Unit],
        overrides: &[(String, Value)],
    ) -> Result<(), Error> {
        let mut blocks: Vec<(&'u Unit, Option<usize>, &'u VarBlock)> = Vec::new();
        for unit in units {
            blocks.extend(unit.globals.iter().map(|block| (*unit, None, block)));
        }
        for unit in units {
            for found in &unit.resources {
                if !found.name.is_empty() && self.resource(&found.name).is_none() {
                    self.resources.push(found.name.clone());
                }
                let within = self.resource(&found.name);
                blocks.extend(found.globals.iter().map(|block| (*unit, within, block)));
            }
        }
        let mut first: HashMap<&str, Option<usize>> = HashMap::new();
        for (_, within, block) in blocks.iter().filter(|(_, within, _)| within.is_some()) {
            for decl in &block.vars {
                if *first.entry(&decl.name).or_insert(*within) != *within
                    && !self.repeated.contains(&decl.name)
                {
                    self.repeated.push(decl.name.clone());
                }
            }
        }
        let mut overrides: HashMap<String, (Value, bool)> = overrides
            .iter()
            .map(|(name, value)| (name.to_uppercase(), (value.clone(), false)))
            .collect();
        for simple in [true, false] {
            for (unit, within, block) in &blocks {
                self.file = unit.file.clone();
                self.within = *within;
                for decl in &block.vars {
                    let is_simple = block.constant
                        && matches!(&decl.ty, TypeRef::Named(name, _) if Type::elementary(name).is_some())
                        && matches!(&decl.init, None | Some(Init::Value(_)));
                    if is_simple == simple {
                        self.declare_global(decl, block, &mut overrides)?;
                    }
                }
            }
        }
        for unit in units {
            self.file = unit.file.clone();
            for found in &unit.resources {
                self.within = self.resource(&found.name);
                for decl in found.externals.iter().flat_map(|block| &block.vars) {
                    self.check_external(decl)?;
                }
            }
        }
        self.within = None;
        let mut unused: Vec<&str> = overrides
            .iter()
            .filter(|(_, (_, used))| !used)
            .map(|(name, _)| name.as_str())
            .collect();
        unused.sort_unstable();
        if let Some(name) = unused.first() {
            return Err(Error::new(
                "",
                Pos::default(),
                format!("there is no global variable {name} to set"),
            ));
        }
        Ok(())
    }
}
