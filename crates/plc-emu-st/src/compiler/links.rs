use std::collections::HashMap;

use crate::{
    Error, Pos,
    ast::{Expr, PouKind, Scope, VarClass},
    code::{Base, Ir, Link, Place, Root, Step},
    compiler::{Compiler, blocks_in},
    value::Type,
};

impl<'u, 'r> Compiler<'u, 'r> {
    /// What the initial value of a reference refers to: a variable that stays where it is.
    pub fn link(&mut self, ty: &Type, expr: &Expr) -> Result<Place, Error> {
        let pos = expr.pos();
        let ir = match ty {
            Type::Alias(to) => {
                let Expr::Call(callee, args, _) = expr else {
                    return Err(self.error(pos, "a REFERENCE TO takes REF= variable"));
                };
                let ref_of = matches!(&**callee, Expr::Name(name, _) if name == "REF");
                match (ref_of, args.as_slice()) {
                    (true, [arg]) if arg.name.is_none() => {
                        let source = arg
                            .value
                            .as_ref()
                            .ok_or_else(|| self.error(pos, "REF of what?"))?;
                        let (place, _) = self.place(source)?;
                        if !self.refers_alike(to, &place.ty) {
                            return Err(self.error(pos, self.mismatch(&place.ty, ty)));
                        }
                        Ir::Refer(Box::new(place))
                    }
                    _ => return Err(self.error(pos, "a REFERENCE TO takes REF= variable")),
                }
            }
            _ => self.value_for(ty, expr, pos)?,
        };
        let place = match ir {
            Ir::Refer(place) => *place,
            Ir::First(inner, _) => match *inner {
                Ir::Refer(place) => *place,
                _ => return Err(self.not_fixed(pos)),
            },
            _ => return Err(self.not_fixed(pos)),
        };
        if !place.is_fixed() {
            return Err(self.not_fixed(pos));
        }
        Ok(place)
    }

    fn not_fixed(&self, pos: Pos) -> Error {
        self.error(
            pos,
            "the initial value of a reference is REF() of a variable, at an index that is a \
             constant",
        )
    }
}

impl<'u> Compiler<'u, '_> {
    /// What the initial values of references refer to: those of the global variables, with
    /// their files and the first cell for [`Base::Own`] of their resource, and those of each POU
    /// into it, the ones of the blocks it extends and holds among them.
    pub(super) fn compile_links(&mut self) -> Result<Vec<(Link, String, usize)>, Error> {
        let mut global = Vec::new();
        let count = self.code.pous.len();
        let mut own: Vec<Vec<Link>> = vec![Vec::new(); count];
        let mut temps: Vec<Vec<Link>> = vec![Vec::new(); count];
        for link in std::mem::take(&mut self.link_exprs) {
            self.file = link.file;
            self.scope = link.scope;
            self.current = link.owner;
            self.within = link.within;
            let var = match link.owner {
                Some(owner) => self.code.pous[owner].vars[link.slot as usize].clone(),
                None => self.code.globals[link.slot as usize].clone(),
            };
            let place = self.link(&var.ty, link.expr)?;
            let Some(owner) = link.owner else {
                let made = Link {
                    cell: var.offset,
                    this: None,
                    place,
                };
                global.push((made, self.file.clone(), self.own(self.within)));
                continue;
            };
            let kind = self.code.pous[owner].kind;
            let block = !matches!(kind, PouKind::Function | PouKind::Method);
            let made = Link {
                cell: var.offset,
                this: block.then_some(0),
                place,
            };
            if block && var.class == VarClass::Temp {
                temps[owner].push(made.clone());
            }
            own[owner].push(made);
        }
        self.current = None;
        self.within = None;
        self.scope = Scope::default();
        let mut done = vec![false; count];
        for index in 0..count {
            self.gather_links(index, &own, &temps, &mut done);
        }
        // Those in the function blocks of the global variables.
        let of_resources = self.resource_index.values().flatten();
        let of: HashMap<usize, usize> = { of_resources }
            .map(|(resource, slot)| (*slot as usize, *resource))
            .collect();
        for (slot, var) in self.code.globals.iter().enumerate() {
            if var.is_own() {
                let own = self.own(of.get(&slot).copied());
                let mut nested = Vec::new();
                self.code.links_in(&var.ty, var.offset, &mut nested);
                global.extend(nested.into_iter().map(|link| (link, String::new(), own)));
            }
        }
        Ok(global)
    }

    /// The links of a POU: those of the block it extends, its own, and those of the blocks it
    /// holds, which come first.
    fn gather_links(
        &mut self,
        index: usize,
        own: &[Vec<Link>],
        temps: &[Vec<Link>],
        done: &mut [bool],
    ) {
        if done[index] {
            return;
        }
        done[index] = true;
        let vars = self.code.pous[index].vars.clone();
        let mut inner = Vec::new();
        for var in &vars {
            blocks_in(&self.code, &var.ty, &mut inner);
        }
        for block in inner {
            self.gather_links(block, own, temps, done);
        }
        let mut links = Vec::new();
        let mut temp_links = Vec::new();
        let mut at = Some(index);
        while let Some(pou) = at {
            links.extend(own[pou].iter().cloned());
            temp_links.extend(temps[pou].iter().cloned());
            at = self.code.pous[pou].base;
        }
        let block = !matches!(
            self.code.pous[index].kind,
            PouKind::Function | PouKind::Method
        );
        for var in vars.iter().filter(|var| var.is_own()) {
            let mut nested = Vec::new();
            self.code.links_in(&var.ty, var.offset, &mut nested);
            if block && var.class == VarClass::Temp {
                temp_links.extend(nested.iter().cloned());
            }
            links.extend(nested);
        }
        self.code.pous[index].links = links;
        self.code.pous[index].temp_links = temp_links;
    }
}

/// The cell of a place of the memory that is the same whenever it is asked for.
pub(super) fn fixed_cell(place: &Place) -> Option<usize> {
    let Base::Cell(Root::Global, mut at) = place.base else {
        return None;
    };
    for step in &place.steps {
        match step {
            Step::Field(by) => at += by,
            Step::Index {
                low,
                size,
                index: Ir::Const(index),
                ..
            } => at += usize::try_from(index.as_i64()?.checked_sub(*low)?).ok()? * size,
            _ => return None,
        }
    }
    Some(at)
}
