use std::collections::HashMap;

use crate::{
    Pos, ProgramInfo,
    ast::{Access, PouKind, VarClass},
    builtins::StdFb,
    code::{Call, Place, Stmt},
    value::{self, Type, Value},
};

#[derive(Debug, Clone)]
pub(crate) struct Var {
    pub name: String,
    pub label: String,
    pub ty: Type,
    pub class: VarClass,
    pub constant: bool,
    /// The initial value the declaration gives.
    pub init: Option<Value>,
    /// The host's number for it, when it is located (`AT %MW10`).
    pub ext: Option<u32>,
    /// `AT %I*`, the area: its cell refers to the address that `VAR_CONFIG` gives the instance.
    pub open: Option<char>,
    /// Declared `RETAIN` or `PERSISTENT`, or `NON_RETAIN`; where it says neither, it does as what
    /// it is a variable of.
    pub retain: Option<bool>,
    pub access: Access,
    /// The function block or class that declares it.
    pub owner: Option<usize>,
    /// Its first cell, from that of what it is a variable of. Before the one of a `VAR_IN_OUT`
    /// is the cell that links it to its argument.
    pub offset: usize,
    /// For an input of `R_EDGE` or `F_EDGE`, the variable that sees its edge.
    pub edge: Option<u32>,
}

impl Var {
    /// A variable whose value is in the machine's memory, not at an address of the host's.
    pub fn is_own(&self) -> bool {
        self.ext.is_none() && self.open.is_none()
    }

    /// Whether a cell before its value links it to its argument.
    pub fn is_linked(&self) -> bool {
        self.class == VarClass::InOut && !matches!(self.ty, Type::Open { .. })
    }

    /// Whether the emulator made it, for a chart or for an edge: no program can name it, and
    /// it is not listed with the others.
    pub fn is_hidden(&self) -> bool {
        self.name.contains(' ')
    }
}

#[derive(Debug)]
pub(crate) struct Pou {
    pub label: String,
    pub kind: PouKind,
    pub file: String,
    pub pos: Pos,
    pub vars: Vec<Var>,
    pub slots: HashMap<String, u32>,
    /// Inputs, in-outs and outputs as declared: what arguments without names go to.
    pub params: Vec<u32>,
    /// `VAR_TEMP`: set anew at each call.
    pub temps: Vec<u32>,
    /// The result of a function or a method.
    pub ret: Option<u32>,
    /// The cells of its variables before the first call.
    pub frame: Vec<Value>,
    /// The references its variables, and those of the function blocks among them, take as
    /// their initial values.
    pub links: Vec<Link>,
    /// Those of them in its `VAR_TEMP`, which a block makes anew at each call.
    pub temp_links: Vec<Link>,
    pub body: Vec<Stmt>,
    /// The function block or class it extends.
    pub base: Option<usize>,
    /// The interfaces it implements, or extends when it is one.
    pub interfaces: Vec<usize>,
    /// Its methods by name, those it inherits among them.
    pub methods: HashMap<String, usize>,
    /// The function block, class or interface a method is of.
    pub owner: Option<usize>,
    pub access: Access,
    pub is_final: bool,
    pub is_abstract: bool,
    /// The namespace it is in.
    pub namespace: String,
    /// How many cells its variables take.
    pub size: usize,
    /// Its inputs of `R_EDGE` and `F_EDGE`: the cell of each, the first of the block that sees
    /// its edge, and that block.
    pub edges: Vec<(usize, usize, StdFb)>,
    /// The structures with `OVERLAP` in its variables, as those of [`Code::overlaps`].
    pub overlaps: Vec<(usize, usize)>,
}

#[derive(Debug)]
pub(crate) struct Struct {
    pub name: String,
    pub file: String,
    pub pos: Pos,
    pub fields: Vec<Var>,
    pub size: usize,
    /// Where the declaration says its members are, in bits from its start: `AT %B2`.
    pub within: Vec<Option<u32>>,
    /// `OVERLAP`: its members share the bytes they have in common.
    pub overlap: bool,
    /// The single values in one with `OVERLAP`.
    pub leaves: Vec<Leaf>,
}

/// A single value in a structure whose members share their bytes. Each has a cell of its own, and
/// a store into one goes into the others it shares bits with.
#[derive(Debug, Clone)]
pub(crate) struct Leaf {
    /// Its cell, from the first one of the structure.
    pub cell: usize,
    pub ty: Type,
    /// Its first bit, from the start of the structure, and how many it takes.
    pub bit: usize,
    pub bits: usize,
}

/// A reference that a variable takes as its initial value.
#[derive(Debug, Clone)]
pub(crate) struct Link {
    /// Its cell, from the first one of what it is a variable of.
    pub cell: usize,
    /// The first cell of the function block whose variable it is, from the same one; `None`
    /// for a variable of a method, whose object is the one the method is called on.
    pub this: Option<usize>,
    /// What it refers to.
    pub place: Place,
}

#[derive(Debug, Default)]
pub(crate) struct Code {
    pub pous: Vec<Pou>,
    pub structs: Vec<Struct>,
    pub globals: Vec<Var>,
    pub programs: Vec<Program>,
    /// The names `VAR_ACCESS` gives variables.
    pub shared: Vec<Shared>,
    /// Initial values of located variables, for the host to take at a cold start.
    pub located: Vec<(u32, Value)>,
    /// What the program calls the numbers of the host's.
    pub names: HashMap<u32, String>,
    /// The cells of the global variables and the programs.
    pub memory: usize,
    /// The structures with `OVERLAP` in the memory that are in no other such one: the first cell
    /// of each, in order, and its number.
    pub overlaps: Vec<(usize, usize)>,
}

/// A program instance.
#[derive(Debug)]
pub(crate) struct Program {
    pub info: ProgramInfo,
    pub pou: usize,
    /// The first cell of its variables.
    pub at: usize,
    /// The call its task makes.
    pub call: Call,
    /// Whether it is a function block that a task of its own runs: its variables are those of
    /// the program it is in.
    pub is_block: bool,
    /// Whether its variables that say neither `RETAIN` nor `NON_RETAIN` keep their values through
    /// a warm restart.
    pub keeps: bool,
    /// `SINGLE` of its task.
    pub single: Option<Place>,
    /// The programs whose tasks may interrupt it: of a higher priority, run by an interval or
    /// by an edge, in the same resource.
    pub interrupts: Vec<usize>,
    /// The resource it runs in, if it runs in one.
    pub resource: Option<usize>,
    /// The first of that resource's cells for [`Base::Own`](crate::code::Base::Own).
    pub own: usize,
}

/// A name that `VAR_ACCESS` gives a variable.
#[derive(Debug)]
pub(crate) struct Shared {
    pub label: String,
    pub place: Place,
    pub writable: bool,
}

impl Code {
    /// The cell, from the first of a value of type `ty`, and the type of its member `field`, as
    /// another machine sees it: a field of a structure, or a public variable of a block that is
    /// its own.
    pub fn member(&self, ty: &Type, field: &str) -> Option<(usize, Type)> {
        match ty {
            Type::Struct(index) => {
                let fields = &self.structs[*index].fields;
                let var = fields.iter().find(|var| var.name == field)?;
                Some((var.offset, var.ty.clone()))
            }
            Type::Fb(index) => {
                let pou = &self.pous[*index];
                let var = &pou.vars[*pou.slots.get(field)? as usize];
                let seen = var.is_own() && !var.is_linked() && var.access == Access::Public;
                seen.then(|| (var.offset, var.ty.clone()))
            }
            Type::StdFb(kind) => {
                let at = kind.field(field)?;
                Some((at, kind.fields()[at].ty.clone()))
            }
            _ => None,
        }
    }

    /// How many cells a value of this type takes.
    pub fn size(&self, ty: &Type) -> usize {
        match ty {
            Type::Array { len, elem, .. } => len * self.size(elem),
            Type::Struct(index) => self.structs[*index].size,
            Type::Fb(index) => self.pous[*index].size,
            Type::StdFb(kind) => kind.fields().len(),
            _ => 1,
        }
    }

    /// Puts a value into the cells from `at` on.
    pub fn spread(&self, ty: &Type, value: Value, cells: &mut [Value], at: usize) {
        match (ty, value) {
            (Type::Array { elem, .. }, Value::Array(items)) => {
                let size = self.size(elem);
                for (number, item) in items.into_iter().enumerate() {
                    self.spread(elem, item, cells, at + number * size);
                }
            }
            (Type::Struct(index), Value::Record(members)) => {
                self.spread_vars(&self.structs[*index].fields, members, cells, at);
            }
            (Type::Fb(index), Value::Record(members)) => {
                self.spread_vars(&self.pous[*index].vars, members, cells, at);
            }
            (Type::StdFb(_), Value::Record(members)) => {
                for (cell, member) in cells[at..].iter_mut().zip(members) {
                    *cell = member;
                }
            }
            (_, value) => cells[at] = value,
        }
    }

    /// Puts the values of variables into the cells of what they are variables of.
    pub fn spread_vars(&self, vars: &[Var], values: Vec<Value>, cells: &mut [Value], at: usize) {
        for (var, value) in vars.iter().zip(values) {
            self.spread(&var.ty, value, cells, at + var.offset);
        }
    }

    /// The value in the cells from `at` on.
    pub fn gather(&self, ty: &Type, cells: &[Value], at: usize) -> Value {
        let members = |vars: &[Var]| {
            let value = |var: &Var| self.gather(&var.ty, cells, at + var.offset);
            Value::Record(vars.iter().map(value).collect())
        };
        match ty {
            Type::Array { len, elem, .. } => {
                let size = self.size(elem);
                let item = |number| self.gather(elem, cells, at + number * size);
                Value::Array((0..*len).map(item).collect())
            }
            Type::Struct(index) => members(&self.structs[*index].fields),
            Type::Fb(index) => members(&self.pous[*index].vars),
            Type::StdFb(kind) => Value::Record(cells[at..at + kind.fields().len()].to_vec()),
            _ => cells[at].clone(),
        }
    }

    /// The references that variables take as their initial values inside a value of this
    /// type, with their cells and those of their blocks from `at` on.
    pub fn links_in(&self, ty: &Type, at: usize, out: &mut Vec<Link>) {
        match ty {
            Type::Array { len, elem, .. } if self.has_links(elem) => {
                let size = self.size(elem);
                for number in 0..*len {
                    self.links_in(elem, at + number * size, out);
                }
            }
            Type::Struct(index) => {
                for field in &self.structs[*index].fields {
                    self.links_in(&field.ty, at + field.offset, out);
                }
            }
            Type::Fb(index) => out.extend(self.pous[*index].links.iter().map(|link| Link {
                cell: at + link.cell,
                this: Some(at + link.this.unwrap_or(0)),
                place: link.place.clone(),
            })),
            _ => {}
        }
    }

    fn has_links(&self, ty: &Type) -> bool {
        match ty {
            Type::Array { elem, .. } => self.has_links(elem),
            Type::Struct(index) => self.structs[*index]
                .fields
                .iter()
                .any(|field| self.has_links(&field.ty)),
            Type::Fb(index) => !self.pous[*index].links.is_empty(),
            _ => false,
        }
    }

    /// Gives what was stored in `count` cells from `cell` on to the members of a structure with
    /// `OVERLAP` that share bits with it, if the cells are in one: `overlaps` are those from cell
    /// `base` on.
    pub fn share(
        &self,
        overlaps: &[(usize, usize)],
        base: usize,
        cells: &mut [Value],
        cell: usize,
        count: usize,
    ) {
        let after = overlaps.partition_point(|(start, _)| base + start <= cell);
        let Some(&(start, index)) = after.checked_sub(1).and_then(|at| overlaps.get(at)) else {
            return;
        };
        let (start, shared) = (base + start, &self.structs[index]);
        let stored = cell - start..cell - start + count;
        // One stored as a whole has the same bits in all its members.
        if stored.start >= shared.size || stored.len() >= shared.size {
            return;
        }
        for from in { shared.leaves.iter() }.filter(|leaf| stored.contains(&leaf.cell)) {
            let bits = from.ty.to_bits(&cells[start + from.cell]);
            for to in { shared.leaves.iter() }.filter(|leaf| !stored.contains(&leaf.cell)) {
                let first = from.bit.max(to.bit);
                let last = (from.bit + from.bits).min(to.bit + to.bits);
                if first >= last {
                    continue;
                }
                let common = value::low_bits(last - first);
                let taken = (bits >> (first - from.bit)) & common;
                let at = &mut cells[start + to.cell];
                let kept = to.ty.to_bits(at) & !(common << (first - to.bit));
                *at = to.ty.value_of_bits(kept | taken << (first - to.bit));
            }
        }
    }

    /// Whether `class` is `of`, or extends it, or implements it when that is an interface.
    pub fn is_a(&self, class: usize, of: usize) -> bool {
        let pou = &self.pous[class];
        class == of
            || pou.interfaces.iter().any(|each| self.is_a(*each, of))
            || pou.base.is_some_and(|base| self.is_a(base, of))
    }
}
