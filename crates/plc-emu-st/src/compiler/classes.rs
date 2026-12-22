use std::collections::HashMap;

use crate::{
    Error,
    ast::{self, Access, PouKind, Scope, VarClass},
    compiler::{Compiler, Stage},
    value::Type,
};

/// Methods that a controller calls by itself, when an instance is made or goes: the emulator
/// does not.
pub(super) const CALLED_BY_THE_CONTROLLER: [&str; 3] = ["FB_INIT", "FB_EXIT", "FB_REINIT"];

impl<'u, 'r> Compiler<'u, 'r> {
    /// Finds what each function block, class and interface extends and implements.
    pub fn resolve_bases(&mut self) -> Result<(), Error> {
        for index in 0..self.code.pous.len() {
            let (ast, file) = self.asts[index];
            if ast.extends.is_empty() && ast.implements.is_empty() {
                continue;
            }
            self.file = file.to_owned();
            self.scope = ast.scope.clone();
            let kind = ast.kind;
            let found = |names: &[ast::Named], c: &mut Self| -> Result<Vec<usize>, Error> {
                let mut out = Vec::new();
                for (name, pos) in names {
                    c.unambiguous(name, *pos)?;
                    match c.find_pou(name) {
                        Some(other) => out.push(other),
                        None => return Err(c.error(*pos, format!("{name} is not declared"))),
                    }
                }
                Ok(out)
            };
            let extends = found(&ast.extends, self)?;
            let implements = found(&ast.implements, self)?;
            for (&other, (name, pos)) in extends.iter().zip(&ast.extends) {
                let other_kind = self.code.pous[other].kind;
                let fits = match kind {
                    PouKind::FunctionBlock => {
                        matches!(other_kind, PouKind::FunctionBlock | PouKind::Class)
                    }
                    PouKind::Class => other_kind == PouKind::Class,
                    PouKind::Interface => other_kind == PouKind::Interface,
                    _ => false,
                };
                if !fits {
                    return Err(self.error(
                        *pos,
                        match kind {
                            PouKind::Interface => format!("{name} is not an interface"),
                            PouKind::Class => format!("{name} is not a class"),
                            PouKind::FunctionBlock => {
                                format!("{name} is neither a function block nor a class")
                            }
                            _ => "only a function block, a class or an interface extends \
                                  another"
                                .to_owned(),
                        },
                    ));
                }
                if self.code.pous[other].is_final {
                    return Err(self.error(*pos, format!("{name} is FINAL: nothing extends it")));
                }
            }
            if extends.len() > 1 && kind != PouKind::Interface {
                return Err(self.error(ast.pos, "a block extends one other at most"));
            }
            for (&other, (name, pos)) in implements.iter().zip(&ast.implements) {
                if self.code.pous[other].kind != PouKind::Interface {
                    return Err(self.error(*pos, format!("{name} is not an interface")));
                }
                if !matches!(kind, PouKind::FunctionBlock | PouKind::Class) {
                    return Err(self.error(*pos, "only a function block or a class implements"));
                }
            }
            let pou = &mut self.code.pous[index];
            if kind == PouKind::Interface {
                pou.interfaces = extends;
            } else {
                pou.base = extends.first().copied();
                pou.interfaces = implements;
            }
        }
        self.scope = Scope::default();
        // Nothing extends itself, however far round.
        for index in 0..self.code.pous.len() {
            let mut seen = vec![index];
            let mut todo: Vec<usize> = self.parents(index);
            while let Some(next) = todo.pop() {
                if next == index {
                    let (ast, file) = self.asts[index];
                    self.file = file.to_owned();
                    return Err(self.error(ast.pos, format!("{} extends itself", ast.label)));
                }
                if !seen.contains(&next) {
                    seen.push(next);
                    todo.extend(self.parents(next));
                }
            }
        }
        Ok(())
    }

    fn parents(&self, index: usize) -> Vec<usize> {
        let pou = &self.code.pous[index];
        let mut out: Vec<usize> = pou.base.into_iter().collect();
        out.extend(&pou.interfaces);
        out
    }

    /// What a method takes and gives: its parameters, and the type of its result.
    fn signature(&self, method: usize) -> (Vec<(String, VarClass, Type)>, Option<Type>) {
        let pou = &self.code.pous[method];
        let params = pou.params.iter().map(|&slot| {
            let var = &pou.vars[slot as usize];
            (var.name.clone(), var.class, var.ty.clone())
        });
        let ret = pou.ret.map(|slot| pou.vars[slot as usize].ty.clone());
        (params.collect(), ret)
    }

    /// The methods of every class, function block, program and interface, those it inherits
    /// among them, and whether they fit what they override and what they implement.
    pub fn method_tables(&mut self) -> Result<(), Error> {
        let mut stages = vec![Stage::Todo; self.code.pous.len()];
        for index in 0..self.code.pous.len() {
            self.method_table(index, &mut stages)?;
        }
        for index in 0..self.code.pous.len() {
            let pou = &self.code.pous[index];
            if !matches!(pou.kind, PouKind::FunctionBlock | PouKind::Class) {
                continue;
            }
            let (ast, file) = self.asts[index];
            self.file = file.to_owned();
            if !pou.is_abstract {
                let mut open: Vec<&str> = pou
                    .methods
                    .values()
                    .filter(|&&method| self.code.pous[method].is_abstract)
                    .map(|&method| self.code.pous[method].label.as_str())
                    .collect();
                open.sort_unstable();
                if !open.is_empty() {
                    return Err(self.error(
                        ast.pos,
                        format!(
                            "{} leaves {} without statements: declare it ABSTRACT, or give them \
                             some",
                            pou.label,
                            open.join(", ")
                        ),
                    ));
                }
            }
            for &interface in &pou.interfaces {
                let mut wanted: Vec<(&String, &usize)> =
                    self.code.pous[interface].methods.iter().collect();
                wanted.sort();
                for (name, &method) in wanted {
                    let label = &self.code.pous[method].label;
                    let Some(&own) = pou.methods.get(name) else {
                        if pou.is_abstract {
                            continue;
                        }
                        return Err(self.error(
                            ast.pos,
                            format!(
                                "{} has no method {label} of {}",
                                pou.label, self.code.pous[interface].label
                            ),
                        ));
                    };
                    if self.signature(own) != self.signature(method) {
                        return Err(self.error(
                            self.code.pous[own].pos,
                            format!(
                                "{label} does not take and give what {} says it does",
                                self.code.pous[interface].label
                            ),
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    fn method_table(&mut self, index: usize, stages: &mut [Stage]) -> Result<(), Error> {
        if stages[index] == Stage::Done {
            return Ok(());
        }
        stages[index] = Stage::Done;
        let mut table: HashMap<String, usize> = HashMap::new();
        for parent in self.parents(index) {
            let pou = &self.code.pous[index];
            if pou.kind != PouKind::Interface && Some(parent) != pou.base {
                continue;
            }
            self.method_table(parent, stages)?;
            table.extend(self.code.pous[parent].methods.clone());
        }
        let own: Vec<usize> = (0..self.code.pous.len())
            .filter(|&method| {
                let pou = &self.code.pous[method];
                pou.kind == PouKind::Method && pou.owner == Some(index)
            })
            .collect();
        for method in own {
            let (ast, file) = self.asts[method];
            self.file = file.to_owned();
            let name = ast.key();
            if ast.side.is_some() && self.code.pous[index].slots.contains_key(&ast.name) {
                return Err(self.error(
                    ast.pos,
                    format!(
                        "{} is a variable of {} and a property: a property takes a name of its own",
                        ast.label, self.code.pous[index].label
                    ),
                ));
            }
            if ast.is_abstract && !ast.body.is_empty() {
                return Err(self.error(
                    ast.pos,
                    format!("{} is ABSTRACT: it has no statements", ast.label),
                ));
            }
            // One that is PRIVATE to the block extended is not overridden: this is another.
            let inherited = table.get(&name).filter(|&&method| {
                let method = &self.code.pous[method];
                method.access != Access::Private
            });
            match inherited {
                Some(&overridden) => {
                    let base = &self.code.pous[overridden];
                    if base.is_final {
                        return Err(self.error(
                            ast.pos,
                            format!("{} is FINAL: nothing overrides it", ast.label),
                        ));
                    }
                    // Vendors whose function blocks have methods do not have the word.
                    let says_so = ast.is_override || base.is_abstract;
                    if !says_so && self.code.pous[index].kind == PouKind::Class {
                        return Err(self.error(
                            ast.pos,
                            format!("{} is in what it extends: say OVERRIDE", ast.label),
                        ));
                    }
                    if self.signature(overridden) != self.signature(method) {
                        return Err(self.error(
                            ast.pos,
                            format!(
                                "{} does not take and give what the one it overrides does",
                                ast.label
                            ),
                        ));
                    }
                    if base.access != self.code.pous[method].access {
                        return Err(self.error(
                            ast.pos,
                            format!(
                                "{} is {} in what it extends, and stays so",
                                ast.label,
                                base.access.word()
                            ),
                        ));
                    }
                }
                None if ast.is_override => {
                    return Err(self.error(
                        ast.pos,
                        format!(
                            "{} overrides nothing: no block it extends has it",
                            ast.label
                        ),
                    ));
                }
                None => {}
            }
            table.insert(name, method);
        }
        self.code.pous[index].methods = table;
        Ok(())
    }
}
