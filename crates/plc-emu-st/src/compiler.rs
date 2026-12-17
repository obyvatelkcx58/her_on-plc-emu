//! Programs compiled: their names to cells of the memory, their statements to the code a machine
//! runs.

use std::collections::{HashMap, HashSet};

use crate::{
    Error, Pos,
    ast::{
        self, Access, Arg, ArrayInit, At, BinOp, CaseLabel, Edge, Expr, Init, PouKind, Resource,
        Scope, Side, TypeKind, TypeRef, UnOp, Unit, VarBlock, VarClass, VarDecl,
    },
    builtins::{self, Builtin, Operation, StdFb},
    code::{
        Assert, Base, Bound, BuiltinCall, Call, Callee, Check, Code, Ir, Leaf, Link, Move, Part,
        Pass, Place, Pou, Precision, Program, Root, Shared, Step, Stmt, Struct, Var,
    },
    exec::{Exec, Fault},
    machine::{Instructions, NoHost, ProgramInfo, Resolver},
    parser::dotted,
    value::{self, Address, Coding, Declared, Reference, Text, Type, Value},
    visitor::Visitor,
};

/// Names that came with version 0.10 or later: a program's own declarations of the same names
/// take their place, as they did before.
pub(crate) fn is_newer(name: &str) -> bool {
    matches!(
        name,
        "CHAR" | "WCHAR" | "RTC" | "SEMA" | "USTRING" | "UCHAR" | "MUTEX"
    ) || (name.contains('_')
        && StdFb::lookup(name).is_some_and(|kind| !matches!(kind, StdFb::RTrig | StdFb::FTrig)))
}

/// A value of type `ty` made of `value`: so many of it in an array.
fn filled(ty: &Type, value: Value) -> Value {
    match ty {
        Type::Array { len, elem, .. } => Value::Array(vec![filled(elem, value); *len]),
        _ => value,
    }
}

/// `value` with nothing but zeros in it: what a structure with `OVERLAP` starts from.
fn zeros(value: Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.into_iter().map(zeros).collect()),
        Value::Record(members) => Value::Record(members.into_iter().map(zeros).collect()),
        Value::Bool(_) => Value::Bool(false),
        Value::Int(_) | Value::Big(_) => Value::Int(0),
        Value::Real(_) => Value::Real(0.0),
        Value::Time(_) => Value::Time(0),
        Value::LTime(_) => Value::LTime(0),
        Value::Date(_) => Value::Date(0),
        Value::Tod(_) => Value::Tod(0),
        Value::LTod(_) => Value::LTod(0),
        Value::Dt(_) => Value::Dt(0),
        Value::LDt(_) => Value::LDt(0),
        Value::Str(_) => Value::Str("\0".into()),
        Value::Ref(_) => Value::Ref(None),
    }
}

/// The bits and the sign `TO_BIG_ENDIAN` swaps the bytes of, in a value of this type.
fn byte_width(ty: &Type) -> Option<(u8, bool)> {
    match ty {
        Type::Int { bits, signed, .. } => Some((*bits, *signed)),
        Type::Real => Some((32, true)),
        Type::LReal => Some((64, true)),
        Type::Array { elem, .. } => byte_width(elem),
        _ => None,
    }
}

/// Methods that a controller calls by itself, when an instance is made or goes: the emulator
/// does not.
const CALLED_BY_THE_CONTROLLER: [&str; 3] = ["FB_INIT", "FB_EXIT", "FB_REINIT"];

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Stage {
    Todo,
    Busy,
    Done,
}

/// A variable a name stands for.
pub(crate) struct Binding {
    pub place: Place,
    pub constant: bool,
    /// The value of a constant that can be folded into the code.
    pub value: Option<Value>,
}

/// What the object of a call or of a member is.
enum Object {
    /// The one whose statements run: `THIS`.
    This(usize),
    /// The same, as the block it extends sees it: `SUPER`.
    Super(usize),
    /// What is at a place, and whether it is a constant.
    Place(Place, bool),
    /// Not an object: the name of a namespace, or of nothing.
    None,
}

/// A type that gives names to values: an enumeration, or one such as `DWORD (RED := 16#FF0000)`.
struct Naming {
    /// Its full name.
    full: String,
    /// The type of its variables.
    ty: Type,
    /// The integer type its values are kept in.
    kept: Type,
    values: Vec<(String, Value)>,
}

impl Naming {
    fn value(&self, name: &str) -> Option<&Value> {
        let found = self.values.iter().find(|(known, _)| known == name);
        found.map(|(_, value)| value)
    }
}

/// The number of the type that gives the values of `ty` names, if one does.
fn naming_of(ty: &Type) -> Option<usize> {
    match ty {
        Type::Enum(index) => Some(*index),
        Type::Int { declared, .. } => declared.names,
        _ => None,
    }
}

/// Where the members of a structure are on a controller.
struct Layout {
    /// The first bit of each from its start, and how many it has.
    members: Vec<(usize, usize)>,
    /// The bytes it takes, and those it is aligned to.
    size: usize,
    align: usize,
}

/// What a task says: its interval in milliseconds, its priority, and its `SINGLE` variable.
type TaskOf = (Option<i64>, Option<i64>, Option<Place>);

/// A variable `AT %I*` of the program instances, or of the global variables.
struct OpenVar {
    name: String,
    area: char,
    cell: usize,
    /// The initial value its declaration gives.
    init: Option<Value>,
}

pub(crate) struct Compiler<'u, 'r> {
    pub code: Code,
    /// The syntax of each POU of `code`, and its file.
    pub asts: Vec<(&'u ast::Pou, &'u str)>,
    pub stages: Vec<Stage>,
    pub types: HashMap<String, Type>,
    /// Structures and aliases declared but not looked into yet.
    pub pending: HashMap<String, (&'u ast::TypeDecl, &'u str)>,
    /// Programs, function blocks, functions, classes and interfaces by their full names.
    pub pou_index: HashMap<String, usize>,
    pub global_index: HashMap<String, u32>,
    /// The resources of the configuration, by their names.
    resources: Vec<String>,
    /// The global variables of the resources by name: the resource and the number of each.
    resource_index: HashMap<String, Vec<(usize, u32)>>,
    /// The names that more than one resource has a global variable of.
    repeated: Vec<String>,
    /// The first of the cells for [`Base::Own`]: as many for each resource as there are such
    /// names.
    owns: usize,
    /// The resource that the configuration says something of.
    within: Option<usize>,
    /// What the code of each POU names of the global variables of resources, with the place where
    /// it does; and the functions it calls and the blocks that are global variables.
    uses: Vec<(usize, String, Error)>,
    calls: HashSet<(usize, usize)>,
    /// The types that give names to values: [`Type::Enum`] and [`Declared::names`] have their
    /// numbers.
    namings: Vec<Naming>,
    /// Those that have a value of a name.
    named: HashMap<String, Vec<usize>>,
    /// The values variables of a declared type start with, where the type says: by its full
    /// name.
    type_defaults: HashMap<String, Value>,
    /// What is declared `INTERNAL`, by full names.
    internal: Vec<String>,
    /// The global variables that a POU declares `VAR_EXTERNAL CONSTANT`: it may not change them.
    read_only: HashSet<(usize, String)>,
    /// The conditions of the `ASSERT`s as the source writes them: by file, line and column.
    assert_texts: HashMap<(String, u32, u32), String>,
    externals: HashMap<String, Option<(u32, Type)>>,
    pub resolver: &'r mut dyn Resolver,
    /// The POU being compiled.
    pub current: Option<usize>,
    /// The names what is being compiled sees.
    pub scope: Scope,
    /// The structures and function blocks whose first values are being worked out, outermost
    /// first.
    building: Vec<Type>,
    /// How many loops are around the statement being compiled.
    loops: usize,
    pub file: String,
    /// Initial values that refer to variables: what they refer to is worked out once
    /// everything is declared.
    link_exprs: Vec<LinkExpr<'u>>,
    /// The structures and the POUs whose cells are being counted.
    sizing: (Vec<Stage>, Vec<Stage>),
    /// The program instances by resource and name, with their first cells and programs, while the
    /// paths of a configuration are compiled.
    outside: HashMap<(Option<usize>, String), (usize, usize)>,
}

/// The initial value of a reference: of variable `slot` of a POU, or of a global one.
struct LinkExpr<'u> {
    owner: Option<usize>,
    slot: u32,
    expr: &'u Expr,
    file: String,
    scope: Scope,
    within: Option<usize>,
}

/// The value of an expression that needs nothing but itself.
pub(crate) fn fold(ir: &Ir) -> Option<Value> {
    match ir {
        Ir::Const(value) => Some(value.clone()),
        Ir::Unary(op, operand, width, _) => value::unary(*op, fold(operand)?, *width).ok(),
        Ir::Binary(op, left, right, _) => value::binary(*op, fold(left)?, fold(right)?).ok(),
        Ir::Convert(to, operand, _) => value::convert(to, fold(operand)?).ok(),
        Ir::Real(precision, operand) => Some(value::real(*precision, fold(operand)?)),
        Ir::Transfer(types, operand, _) => value::transfer(&types.0, &types.1, fold(operand)?).ok(),
        Ir::Builtin(call) if call.function.is_pure() && call.en.is_none() && call.eno.is_none() => {
            let args: Option<Vec<Value>> = call.args.iter().map(fold).collect();
            builtins::pure(call.function, &args?, call.width).ok()
        }
        _ => None,
    }
}

fn int_width(ty: Option<&Type>) -> Option<(u8, bool)> {
    match ty {
        Some(Type::Int { bits, signed, .. }) => Some((*bits, *signed)),
        _ => None,
    }
}

/// What `op` makes of an operand of type `ty`: logic leaves a bit string one, arithmetic gives a
/// number.
fn result_type(op: BinOp, ty: Type) -> Type {
    match ty {
        Type::Int { bits, signed, .. } if !matches!(op, BinOp::And | BinOp::Or | BinOp::Xor) => {
            Type::int(bits, signed)
        }
        other => other.unlimited(),
    }
}

/// The type of `left op right`, as far as the operands' types tell. A literal has none and
/// takes the other operand's.
pub(crate) fn binary_type(op: BinOp, left: Option<Type>, right: Option<Type>) -> Option<Type> {
    use BinOp::{Eq, Ge, Gt, Le, Lt, Ne, Pow};
    match op {
        Eq | Ne | Lt | Le | Gt | Ge => return Some(Type::Bool),
        Pow => return Some(real_type(left.as_ref())),
        _ => {}
    }
    match (left, right) {
        (Some(Type::Time | Type::LTime), Some(Type::Time | Type::LTime)) if op == BinOp::Div => {
            Some(Type::LReal)
        }
        (Some(Type::Date), Some(Type::Date))
        | (Some(Type::Tod), Some(Type::Tod))
        | (Some(Type::Dt), Some(Type::Dt)) => Some(Type::Time),
        (Some(Type::Tod | Type::LTod), Some(Type::Tod | Type::LTod))
        | (Some(Type::Dt | Type::LDt), Some(Type::Dt | Type::LDt)) => Some(Type::LTime),
        (Some(Type::Tod), Some(Type::LTime)) => Some(Type::LTod),
        (Some(Type::Dt), Some(Type::LTime)) => Some(Type::LDt),
        (Some(ty @ (Type::Tod | Type::Dt | Type::LTod | Type::LDt)), _) => Some(ty),
        (Some(Type::LTime), _) | (_, Some(Type::LTime)) => Some(Type::LTime),
        (Some(Type::Time), _) | (_, Some(Type::Time)) => Some(Type::Time),
        (Some(Type::LReal), _) | (_, Some(Type::LReal)) => Some(Type::LReal),
        (Some(Type::Real), _) | (_, Some(Type::Real)) => Some(Type::Real),
        (Some(left @ Type::Int { .. }), Some(right @ Type::Int { .. })) => {
            let width = |ty: &Type| int_width(Some(ty)).map(|(bits, _)| bits);
            let wider = if width(&right) > width(&left) {
                right
            } else {
                left
            };
            Some(result_type(op, wider))
        }
        (Some(ty @ (Type::Int { .. } | Type::Bool)), None)
        | (None, Some(ty @ (Type::Int { .. } | Type::Bool))) => Some(result_type(op, ty)),
        (Some(Type::Bool), Some(Type::Bool)) => Some(Type::Bool),
        _ => None,
    }
}

/// The type of what a function of real numbers makes of one of type `ty`.
fn real_type(ty: Option<&Type>) -> Type {
    match ty {
        Some(Type::Real) => Type::Real,
        _ => Type::LReal,
    }
}

/// Whether an expression is made of numbers alone, none of which says its type: it takes that of
/// what stands beside it.
fn is_literal(expr: &Expr) -> bool {
    match expr {
        Expr::Lit(Value::Int(_) | Value::Big(_) | Value::Real(_), _) => true,
        Expr::Unary(UnOp::Neg, operand, _) => is_literal(operand),
        Expr::Binary(_, left, right, _) => is_literal(left) && is_literal(right),
        _ => false,
    }
}

/// What is worked out for a result of type `ty`, as that type has it.
fn rounded(ir: Ir, ty: Option<&Type>) -> Ir {
    match ty {
        Some(Type::Real) => Ir::Real(Precision::Single, Box::new(ir)),
        _ => ir,
    }
}

/// A value to try an operation with before the program runs: one of the type of an expression, or
/// of the kind of a literal, by which a division is none by zero. `None` when its type is not known
/// here.
fn sample(ir: &Ir, ty: Option<&Type>) -> Option<Value> {
    let value = match (ty, ir) {
        (Some(Type::Array { elem, .. }), _) => Value::Array(vec![elem.zero()]),
        (Some(ty), _) => ty.zero(),
        (None, Ir::Const(value)) => value.clone(),
        _ => return None,
    };
    Some(match value {
        Value::Int(_) | Value::Big(_) => Value::Int(1),
        Value::Real(_) => Value::Real(1.0),
        Value::Time(_) => Value::Time(1),
        Value::LTime(_) => Value::LTime(1),
        other => other,
    })
}

/// Whether a place reaches its variable through a reference: what is there may be of a block
/// that extends the one it is declared with.
fn is_indirect(place: &Place) -> bool {
    matches!(place.base, Base::Deref(_))
        || place
            .steps
            .iter()
            .any(|step| !matches!(step, Step::Field(_) | Step::Index { .. }))
}

/// What a message calls a part of an integer.
fn part_name(width: u8) -> &'static str {
    match width {
        1 => "bit",
        8 => "byte",
        16 => "word",
        _ => "double word",
    }
}

fn of_this(expr: &Expr, word: &str) -> bool {
    match expr {
        Expr::Name(name, _) => name == word,
        Expr::Deref(inner, _) => matches!(&**inner, Expr::Name(name, _) if name == word),
        _ => false,
    }
}

impl<'u, 'r> Compiler<'u, 'r> {
    pub fn new(resolver: &'r mut dyn Resolver) -> Compiler<'u, 'r> {
        Compiler {
            code: Code::default(),
            asts: Vec::new(),
            stages: Vec::new(),
            types: HashMap::new(),
            pending: HashMap::new(),
            pou_index: HashMap::new(),
            global_index: HashMap::new(),
            resources: Vec::new(),
            resource_index: HashMap::new(),
            repeated: Vec::new(),
            owns: 0,
            within: None,
            uses: Vec::new(),
            calls: HashSet::new(),
            namings: Vec::new(),
            named: HashMap::new(),
            type_defaults: HashMap::new(),
            internal: Vec::new(),
            read_only: HashSet::new(),
            assert_texts: HashMap::new(),
            externals: HashMap::new(),
            resolver,
            current: None,
            scope: Scope::default(),
            building: Vec::new(),
            loops: 0,
            file: String::new(),
            link_exprs: Vec::new(),
            sizing: (Vec::new(), Vec::new()),
            outside: HashMap::new(),
        }
    }

    pub fn error(&self, pos: Pos, message: impl Into<String>) -> Error {
        Error::new(&self.file, pos, message)
    }

    // ------------------------------------------------------------------------------- names

    /// The full names `name` may stand for where the code being compiled is, the nearest first.
    fn full_names(&self, name: &str) -> Vec<String> {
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
    fn unambiguous(&self, name: &str, pos: Pos) -> Result<(), Error> {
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
    fn find_naming(&self, name: &str) -> Option<usize> {
        let names = self.full_names(name);
        names
            .iter()
            .find_map(|full| naming_of(self.types.get(full)?))
    }

    /// The value a name stands for that a type gives it: the types that the code being compiled
    /// may name without their namespaces come first, and all of them have to agree.
    fn named_value(&self, name: &str, pos: Pos) -> Result<Option<Value>, Error> {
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
    fn value_named_by(&mut self, ty: &Type, expr: &Expr) -> Option<Value> {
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
    fn name_of(&self, ty: &Type) -> String {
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

    fn mismatch(&self, from: &Type, to: &Type) -> String {
        format!(
            "{} does not go into {}",
            self.name_of(from),
            self.name_of(to)
        )
    }

    /// What a message calls the type of an expression.
    fn type_name(&self, ir: &Ir, ty: Option<&Type>) -> String {
        match (ty, ir) {
            (Some(ty), _) => self.name_of(ty),
            (None, Ir::Const(Value::Ref(None))) => "NULL".to_owned(),
            (None, Ir::Const(value)) => value.kind().to_owned(),
            _ => "a number".to_owned(),
        }
    }

    fn reach(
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

    // -------------------------------------------------------------------------- declarations

    pub fn declare_enum(
        &mut self,
        name: &str,
        values: &[(String, Option<Expr>)],
        base: Option<&TypeRef>,
        default: Option<&Expr>,
        pos: Pos,
    ) -> Result<(), Error> {
        let kept = match base {
            Some(base) => self.resolve_type(base)?,
            None => Type::INT,
        };
        if !matches!(kept, Type::Int { .. }) {
            return Err(self.error(
                pos,
                "the values of an enumeration are kept in an integer type",
            ));
        }
        let index = self.namings.len();
        self.namings.push(Naming {
            full: name.to_owned(),
            ty: Type::Enum(index),
            kept,
            values: Vec::new(),
        });
        self.types.insert(name.to_owned(), Type::Enum(index));
        let mut next = 0i64;
        for (value, number) in values {
            let at = number.as_ref().map_or(pos, Expr::pos);
            if let Some(number) = number {
                next = self.const_int(number)?;
            }
            self.name_value(index, value, Value::Int(next), at)?;
            next += 1;
        }
        if let Some(default) = default {
            let value = match self.value_named_by(&Type::Enum(index), default) {
                Some(value) => value,
                None => Value::Int(self.const_int(default)?),
            };
            self.type_defaults.insert(name.to_owned(), value);
        }
        Ok(())
    }

    /// Gives a value of a type with names one of them.
    fn name_value(
        &mut self,
        index: usize,
        name: &str,
        value: Value,
        pos: Pos,
    ) -> Result<(), Error> {
        let naming = &mut self.namings[index];
        let problem = if naming.value(name).is_some() {
            format!("{} has {name} twice", naming.full)
        } else if { naming.kept.limits().zip(value::exact(&value)) }
            .is_some_and(|((low, high), n)| !(low..=high).contains(&n))
        {
            format!("{name}: {} has no value {value}", naming.kept.name())
        } else {
            naming.values.push((name.to_owned(), value));
            self.named.entry(name.to_owned()).or_default().push(index);
            return Ok(());
        };
        Err(self.error(pos, problem))
    }

    fn declare_type(&mut self, decl: &'u ast::TypeDecl) -> Result<Type, Error> {
        match &decl.kind {
            TypeKind::Struct(fields) | TypeKind::Overlap(fields) => {
                let index = self.code.structs.len();
                let overlap = matches!(decl.kind, TypeKind::Overlap(_));
                let within = fields.iter().map(|field| match field.at {
                    Some(At::Within(bits)) => Some(bits),
                    _ => None,
                });
                self.code.structs.push(Struct {
                    name: decl.name.clone(),
                    file: self.file.clone(),
                    pos: decl.pos,
                    fields: Vec::new(),
                    size: 0,
                    within: within.collect(),
                    overlap,
                    leaves: Vec::new(),
                });
                self.types.insert(decl.name.clone(), Type::Struct(index));
                let mut vars: Vec<Var> = Vec::new();
                for field in fields {
                    if vars.iter().any(|var| var.name == field.name) {
                        return Err(
                            self.error(field.pos, format!("{} is declared twice", field.label))
                        );
                    }
                    if overlap && field.init.is_some() {
                        return Err(self.error(
                            field.pos,
                            "a structure with OVERLAP starts from zeros: its members take no \
                             initial values",
                        ));
                    }
                    if field.edge.is_some() {
                        return Err(self.error(
                            field.pos,
                            "R_EDGE and F_EDGE are for an input of a function block",
                        ));
                    }
                    let (var, link) = self.variable(field, VarClass::Local, false)?;
                    if link.is_some() {
                        return Err(self.error(
                            field.pos,
                            "a member of a structure takes no reference as its initial value: \
                             the variable of the structure may",
                        ));
                    }
                    vars.push(var);
                }
                self.code.structs[index].fields = vars;
                Ok(Type::Struct(index))
            }
            TypeKind::Alias(ty, init) => {
                let resolved = self.resolve_type(ty)?;
                self.types.insert(decl.name.clone(), resolved.clone());
                let default = match init {
                    Some(init) => Some(self.init_value(&resolved, init, decl.pos)?),
                    None => self.declared_default(ty)?,
                };
                if let Some(value) = default {
                    self.type_defaults.insert(decl.name.clone(), value);
                }
                Ok(resolved)
            }
            TypeKind::Named(ty, values, default) => {
                let kept = self.resolve_type(ty)?;
                let index = self.namings.len();
                let Type::Int {
                    bits,
                    signed,
                    declared,
                } = &kept
                else {
                    return Err(self.error(
                        decl.pos,
                        format!(
                            "names are given to the values of an integer type, not of {}",
                            self.name_of(&kept)
                        ),
                    ));
                };
                let ty = Type::Int {
                    bits: *bits,
                    signed: *signed,
                    declared: Declared {
                        names: Some(index),
                        ..declared.clone()
                    },
                };
                self.types.insert(decl.name.clone(), ty.clone());
                self.namings.push(Naming {
                    full: decl.name.clone(),
                    ty: ty.clone(),
                    kept,
                    values: Vec::new(),
                });
                for (value, expr) in values {
                    let number = value::whole(self.const_whole(expr, &ty)?);
                    self.name_value(index, value, number, expr.pos())?;
                }
                let default = match default {
                    Some(expr) => {
                        Some(self.init_value(&ty, &Init::Value(expr.clone()), expr.pos())?)
                    }
                    None => { self.namings[index].values.first() }.map(|(_, value)| value.clone()),
                };
                if let Some(value) = default {
                    self.type_defaults.insert(decl.name.clone(), value);
                }
                Ok(ty)
            }
            TypeKind::Enum { .. } => {
                Err(self.error(decl.pos, "this enumeration is already declared"))
            }
        }
    }

    /// The value a variable of a declared type starts with, where its type says one: `TYPE
    /// Level : INT := 5; END_TYPE`, and the elements of an array of it.
    fn declared_default(&mut self, ty: &TypeRef) -> Result<Option<Value>, Error> {
        match ty {
            TypeRef::Named(name, pos) => {
                self.named_type(name, *pos)?;
                for full in self.full_names(name) {
                    if let Some(value) = self.type_defaults.get(&full) {
                        return Ok(Some(value.clone()));
                    }
                    if self.types.contains_key(&full) {
                        break;
                    }
                }
                Ok(None)
            }
            TypeRef::Array(_, elem) => match self.declared_default(elem)? {
                Some(value) => Ok(Some(filled(&self.resolve_type(ty)?, value))),
                None => Ok(None),
            },
            _ => Ok(None),
        }
    }

    pub fn named_type(&mut self, name: &str, pos: Pos) -> Result<Type, Error> {
        if !is_newer(name)
            && let Some(ty) = Type::elementary(name)
        {
            return Ok(ty);
        }
        self.unambiguous(name, pos)?;
        for full in self.full_names(name) {
            if let Some(ty) = self.types.get(&full) {
                return Ok(ty.clone());
            }
            if let Some((decl, file)) = self.pending.remove(&full) {
                // A type sees no program's variables, and its errors are its own file's.
                let file = std::mem::replace(&mut self.file, file.to_owned());
                let current = self.current.take();
                let within = self.within.take();
                let scope = std::mem::replace(&mut self.scope, decl.scope.clone());
                let result = self.declare_type(decl);
                self.file = file;
                self.current = current;
                self.within = within;
                self.scope = scope;
                return result;
            }
            if let Some(&index) = self.pou_index.get(&full) {
                return match self.code.pous[index].kind {
                    PouKind::FunctionBlock | PouKind::Class => Ok(Type::Fb(index)),
                    PouKind::Interface => Ok(Type::Interface(index)),
                    _ => Err(self.error(
                        pos,
                        format!(
                            "{name} is not a type: only a function block or a class makes a \
                             variable"
                        ),
                    )),
                };
            }
        }
        if let Some(ty) = Type::elementary(name) {
            return Ok(ty);
        }
        if let Some(kind) = StdFb::lookup(name) {
            return Ok(Type::StdFb(kind));
        }
        Err(self.error(pos, format!("{name} is not a type")))
    }

    pub fn resolve_type(&mut self, ty: &TypeRef) -> Result<Type, Error> {
        match ty {
            TypeRef::Named(name, pos) => self.named_type(name, *pos),
            TypeRef::Sized(name, length, pos) => match self.named_type(name, *pos)? {
                Type::Str(text) => {
                    let room = self.const_int(length)?;
                    let limit = i64::from(value::STRING_LIMIT);
                    if !(1..=limit).contains(&room) {
                        return Err(self.error(
                            length.pos(),
                            format!("a string holds 1 to {limit} characters, not {room}"),
                        ));
                    }
                    Ok(Type::Str(Text {
                        max: Some(room as u32),
                        ..text
                    }))
                }
                other => Err(self.error(
                    *pos,
                    format!("{} has no length: a string has", self.name_of(&other)),
                )),
            },
            TypeRef::Subrange(name, low, high, pos) => {
                let base = self.named_type(name, *pos)?;
                let (
                    Some((least, most)),
                    Type::Int {
                        bits,
                        signed,
                        declared,
                    },
                ) = (base.limits(), &base)
                else {
                    return Err(self.error(
                        *pos,
                        format!(
                            "a subrange is of an integer type, not of {}",
                            self.name_of(&base)
                        ),
                    ));
                };
                let (first, last) = (
                    self.const_whole(low, &base)?,
                    self.const_whole(high, &base)?,
                );
                if last < first || first < least || last > most {
                    return Err(self.error(
                        low.pos(),
                        format!("{} has no subrange {first}..{last}", self.name_of(&base)),
                    ));
                }
                Ok(Type::Int {
                    bits: *bits,
                    signed: *signed,
                    declared: Declared {
                        range: Some(Box::new((first, last))),
                        ..declared.clone()
                    },
                })
            }
            TypeRef::Array(dims, elem) => {
                let mut ty = self.resolve_type(elem)?;
                for (low, high) in dims.iter().rev() {
                    let (first, last) = (self.const_int(low)?, self.const_int(high)?);
                    if last < first || last - first >= 1_000_000 {
                        return Err(self.error(
                            low.pos(),
                            format!("an array cannot run from {first} to {last}"),
                        ));
                    }
                    ty = Type::Array {
                        low: first,
                        len: (last - first + 1) as usize,
                        elem: Box::new(ty),
                    };
                }
                Ok(ty)
            }
            TypeRef::Open(dims, elem) => Ok(Type::Open {
                dims: *dims,
                elem: Box::new(self.resolve_type(elem)?),
            }),
            TypeRef::Ref(to) => Ok(Type::Ref(Box::new(self.resolve_type(to)?))),
            TypeRef::Alias(to) => Ok(Type::Alias(Box::new(self.resolve_type(to)?))),
        }
    }

    /// The function block or class that cannot be made a variable of, inside `ty`.
    fn abstract_in(&self, ty: &Type) -> Option<usize> {
        match ty {
            Type::Fb(index) if self.code.pous[*index].is_abstract => Some(*index),
            Type::Array { elem, .. } => self.abstract_in(elem),
            _ => None,
        }
    }

    /// Whether a value of type `ty` is, or has in it, a function block.
    fn holds_blocks(&self, ty: &Type) -> bool {
        self.holds(ty, &|ty, _| matches!(ty, Type::Fb(_) | Type::StdFb(_)))
    }

    /// Whether a value of type `ty` has a variable `AT %I*` in it: what is at its address is not
    /// in the value.
    fn holds_open(&self, ty: &Type) -> bool {
        self.holds(ty, &|_, vars| vars.iter().any(|var| var.open.is_some()))
    }

    /// Whether `wanted` says yes to a composite type and its variables, or to one inside it. The
    /// types may stand in a circle still: that is told where they get their values.
    fn holds(&self, ty: &Type, wanted: &dyn Fn(&Type, &[Var]) -> bool) -> bool {
        let mut types: Vec<&Type> = vec![ty];
        let mut at = 0;
        while let Some(&ty) = types.get(at) {
            let mut inner: Vec<&Type> = Vec::new();
            let vars = match ty {
                Type::Struct(index) => &self.code.structs[*index].fields[..],
                Type::Fb(index) => &self.code.pous[*index].vars[..],
                Type::Array { elem, .. } => {
                    inner.push(elem);
                    &[]
                }
                _ => &[],
            };
            if wanted(ty, vars) {
                return true;
            }
            inner.extend(vars.iter().map(|var| &var.ty));
            for ty in inner {
                if !ty.is_elementary() && !types.contains(&ty) {
                    types.push(ty);
                }
            }
            at += 1;
        }
        false
    }

    fn is_null(&mut self, expr: &Expr) -> bool {
        matches!(expr, Expr::Name(name, _) if name == "NULL" && self.lookup("NULL", expr.pos()).is_none())
    }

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
    fn check_external(&mut self, decl: &VarDecl) -> Result<(), Error> {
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

    // ------------------------------------------------------------- classes and their methods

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

    // ------------------------------------------------------------------------ initial values

    pub fn const_value(&mut self, expr: &Expr) -> Result<Value, Error> {
        let (ir, _) = self.visit_expr(expr)?;
        fold(&ir).ok_or_else(|| self.error(expr.pos(), "this must be a constant"))
    }

    /// `value` of the enumeration `name`, or of another type with names for its values.
    fn enum_value(
        &mut self,
        name: &str,
        value: &str,
        pos: Pos,
    ) -> Result<(Ir, Option<Type>), Error> {
        self.unambiguous(name, pos)?;
        if self.find_naming(name).is_none() {
            // A type not looked into yet.
            let _ = self.named_type(name, pos);
        }
        let Some(index) = self.find_naming(name) else {
            return Err(self.error(pos, format!("{name} is not an enumeration")));
        };
        let naming = &self.namings[index];
        match naming.value(value) {
            Some(number) => Ok((Ir::Const(number.clone()), Some(naming.ty.clone()))),
            None => Err(self.error(pos, format!("{name} has no value {value}"))),
        }
    }

    pub fn const_int(&mut self, expr: &Expr) -> Result<i64, Error> {
        match self.const_value(expr)? {
            Value::Int(n) => Ok(n),
            Value::Big(n) => Err(self.error(expr.pos(), format!("{n} is too large here"))),
            other => Err(self.error(
                expr.pos(),
                format!("this must be an integer, not {}", other.kind()),
            )),
        }
    }

    /// An integer constant of any size, of type `ty`.
    fn const_whole(&mut self, expr: &Expr, ty: &Type) -> Result<i128, Error> {
        let value = match self.value_named_by(ty, expr) {
            Some(value) => value,
            None => self.const_value(expr)?,
        };
        value::exact(&value).ok_or_else(|| {
            self.error(
                expr.pos(),
                format!("this must be an integer, not {}", value.kind()),
            )
        })
    }

    /// A label of a `CASE` that chooses by a value of type `ty`.
    fn label(&mut self, expr: &Expr, ty: &Type) -> Result<Value, Error> {
        if matches!(ty, Type::Int { .. } | Type::Enum(_)) {
            return self.const_whole(expr, ty).map(value::whole);
        }
        let pos = expr.pos();
        let ir = self.value_for(ty, expr, pos)?;
        let value = fold(&ir).ok_or_else(|| self.error(pos, "this must be a constant"))?;
        ty.coerce(value).map_err(|message| self.error(pos, message))
    }

    /// The value a variable of this type has before anything is stored in it.
    pub fn default_value(&mut self, ty: &Type, pos: Pos) -> Result<Value, Error> {
        Ok(match ty {
            Type::Enum(index) => { self.namings[*index].values.first() }
                .map_or(Value::Int(0), |(_, value)| value.clone()),
            Type::Array { len, elem, .. } => {
                Value::Array(vec![self.default_value(elem, pos)?; *len])
            }
            Type::Struct(index) => {
                let found = &self.code.structs[*index];
                if self.building.contains(ty) {
                    return Err(self.error(pos, format!("{} contains itself", found.name)));
                }
                let (fields, overlap) = (found.fields.clone(), found.overlap);
                self.building.push(ty.clone());
                let mut members = Vec::with_capacity(fields.len());
                for field in &fields {
                    let value = match &field.init {
                        Some(value) => value.clone(),
                        None => self.default_value(&field.ty, pos)?,
                    };
                    members.push(if overlap { zeros(value) } else { value });
                }
                self.building.pop();
                Value::Record(members)
            }
            Type::Fb(index) => Value::Record(self.frame(*index, pos)?),
            Type::StdFb(kind) => {
                Value::Record(kind.fields().iter().map(|field| field.ty.zero()).collect())
            }
            elementary => elementary.zero(),
        })
    }

    /// The variables of a POU before its first call.
    pub fn frame(&mut self, index: usize, pos: Pos) -> Result<Vec<Value>, Error> {
        self.ensure_pou(index, pos)?;
        if self.building.contains(&Type::Fb(index)) {
            return Err(self.error(
                pos,
                format!("{} contains itself", self.code.pous[index].label),
            ));
        }
        self.building.push(Type::Fb(index));
        let vars = self.code.pous[index].vars.clone();
        let mut frame = Vec::with_capacity(vars.len());
        for var in &vars {
            frame.push(match &var.init {
                Some(value) => value.clone(),
                None => self.default_value(&var.ty, pos)?,
            });
        }
        self.building.pop();
        Ok(frame)
    }

    /// The member `name` of a structure or a function block: its place among the members, and
    /// its type.
    fn member_index(
        &mut self,
        ty: &Type,
        name: &str,
        pos: Pos,
    ) -> Result<Option<(usize, Type)>, Error> {
        Ok(match ty {
            Type::Struct(index) => {
                let fields = &self.code.structs[*index].fields;
                fields
                    .iter()
                    .position(|field| field.name == name)
                    .map(|at| (at, fields[at].ty.clone()))
            }
            Type::Fb(index) => {
                self.ensure_pou(*index, pos)?;
                let pou = &self.code.pous[*index];
                pou.slots
                    .get(name)
                    .map(|slot| (*slot as usize, pou.vars[*slot as usize].ty.clone()))
            }
            Type::StdFb(kind) => kind
                .field(name)
                .map(|at| (at, kind.fields()[at].ty.clone())),
            _ => None,
        })
    }

    fn init_value(&mut self, ty: &Type, init: &Init, pos: Pos) -> Result<Value, Error> {
        match init {
            Init::Value(expr) => {
                let value = match self.value_named_by(ty, expr) {
                    Some(value) => value,
                    None => self.const_value(expr)?,
                };
                ty.coerce(value)
                    .map_err(|message| self.error(expr.pos(), message))
            }
            Init::Array(items) => {
                // The dimensions, outermost first, and what an element is.
                let mut dims = Vec::new();
                let mut elem = ty;
                while let Type::Array {
                    len, elem: inner, ..
                } = elem
                {
                    dims.push(*len);
                    elem = inner;
                }
                if dims.is_empty() {
                    return Err(self.error(
                        pos,
                        format!(
                            "[ ] is the initial value of an array, not of {}",
                            self.name_of(ty)
                        ),
                    ));
                }
                let mut flat = self.init_row(elem, items, &dims, pos)?;
                for len in dims[1..].iter().rev() {
                    flat = flat
                        .chunks(*len)
                        .map(|row| Value::Array(row.to_vec()))
                        .collect();
                }
                Ok(Value::Array(flat))
            }
            Init::Struct(_) if matches!(ty, Type::Struct(index) if self.code.structs[*index].overlap) => {
                Err(self.error(
                    pos,
                    "a structure with OVERLAP starts from zeros: it takes no initial value",
                ))
            }
            Init::Struct(fields) => {
                let Value::Record(mut members) = self.default_value(ty, pos)? else {
                    return Err(self.error(
                        pos,
                        format!(
                            "(name := value) is the initial value of a structure, not of {}",
                            self.name_of(ty)
                        ),
                    ));
                };
                for (name, init, at) in fields {
                    let Some((index, member)) = self.member_index(ty, name, *at)? else {
                        return Err(self.error(*at, format!("there is no {name} in it")));
                    };
                    members[index] = self.init_value(&member, init, *at)?;
                }
                Ok(Value::Record(members))
            }
        }
    }

    /// The elements of an array of these dimensions, one after another: too few values are filled
    /// up, and the last ones of too many are left out.
    fn init_row(
        &mut self,
        elem: &Type,
        items: &[ArrayInit],
        dims: &[usize],
        pos: Pos,
    ) -> Result<Vec<Value>, Error> {
        let mut flat = Vec::new();
        self.init_items(elem, items, &mut flat, dims, pos)?;
        let default = self.default_value(elem, pos)?;
        flat.resize(dims.iter().product(), default);
        Ok(flat)
    }

    fn init_items(
        &mut self,
        elem: &Type,
        items: &[ArrayInit],
        flat: &mut Vec<Value>,
        dims: &[usize],
        pos: Pos,
    ) -> Result<(), Error> {
        let room = dims.iter().product();
        for item in items {
            match item {
                // Rows of a table written as arrays in an array.
                ArrayInit::One(Init::Array(row)) if dims.len() > 1 => {
                    flat.extend(self.init_row(elem, row, &dims[1..], pos)?);
                }
                // N(7) with a constant N: 7, so many times over.
                ArrayInit::One(Init::Value(Expr::Call(count, group, at)))
                    if matches!(&**count, Expr::Name(name, at)
                        if self.lookup(name, *at).is_some_and(|found| found.value.is_some())) =>
                {
                    let count = self.const_int(count)?;
                    let mut once = Vec::new();
                    for arg in group {
                        match (&arg.name, &arg.value) {
                            (None, Some(value)) if !arg.output => once.push(self.init_value(
                                elem,
                                &Init::Value(value.clone()),
                                arg.pos,
                            )?),
                            _ => {
                                return Err(self.error(*at, "N(...) repeats values, so many times"));
                            }
                        }
                    }
                    Self::repeat(flat, &once, count, room);
                }
                ArrayInit::One(init) => flat.push(self.init_value(elem, init, pos)?),
                ArrayInit::Repeat(count, group) => {
                    let count = self.const_int(count)?;
                    let mut once = Vec::new();
                    if group.is_empty() {
                        once.push(self.default_value(elem, pos)?);
                    } else {
                        self.init_items(elem, group, &mut once, dims, pos)?;
                    }
                    Self::repeat(flat, &once, count, room);
                }
            }
        }
        Ok(())
    }

    /// `once` added to `flat` `count` times, or until it has more than `room`.
    fn repeat(flat: &mut Vec<Value>, once: &[Value], count: i64, room: usize) {
        for _ in 0..count.max(0) {
            flat.extend(once.iter().cloned());
            if flat.len() > room {
                break;
            }
        }
    }

    // --------------------------------------------------------------------------------- cells

    /// Gives the variables of every structure and POU their cells, and the global ones theirs
    /// from the first cell of the memory on: how many cells the global ones take.
    pub fn lay_out(&mut self) -> Result<usize, Error> {
        self.sizing = (
            vec![Stage::Todo; self.code.structs.len()],
            vec![Stage::Todo; self.code.pous.len()],
        );
        for index in 0..self.code.structs.len() {
            self.measure(&Type::Struct(index))?;
        }
        for index in 0..self.code.pous.len() {
            self.measure(&Type::Fb(index))?;
        }
        let mut globals = std::mem::take(&mut self.code.globals);
        let size = self.place_vars(&mut globals, 0);
        self.code.globals = globals;
        self.owns = size?;
        Ok(self.own(Some(self.resources.len())))
    }

    /// The first of the cells for [`Base::Own`] that a resource has.
    fn own(&self, resource: Option<usize>) -> usize {
        self.owns + resource.unwrap_or(0) * self.repeated.len()
    }

    fn measure(&mut self, ty: &Type) -> Result<usize, Error> {
        Ok(match ty {
            Type::Array { len, elem, .. } => len * self.measure(elem)?,
            Type::Struct(index) => match self.sizing.0[*index] {
                Stage::Done => self.code.structs[*index].size,
                Stage::Busy => {
                    let found = &self.code.structs[*index];
                    let message = format!("{} contains itself", found.name);
                    return Err(Error::new(&found.file, found.pos, message));
                }
                Stage::Todo => {
                    self.sizing.0[*index] = Stage::Busy;
                    let mut fields = std::mem::take(&mut self.code.structs[*index].fields);
                    let size = self.place_vars(&mut fields, 0);
                    self.code.structs[*index].fields = fields;
                    self.code.structs[*index].size = size?.max(1);
                    self.sizing.0[*index] = Stage::Done;
                    self.code.structs[*index].size
                }
            },
            Type::Fb(index) => match self.sizing.1[*index] {
                Stage::Done => self.code.pous[*index].size,
                Stage::Busy => {
                    let pou = &self.code.pous[*index];
                    return Err(Error::new(
                        &pou.file,
                        pou.pos,
                        format!("{} contains itself", pou.label),
                    ));
                }
                Stage::Todo => {
                    self.sizing.1[*index] = Stage::Busy;
                    let mut vars = std::mem::take(&mut self.code.pous[*index].vars);
                    let size = self.place_vars(&mut vars, 0);
                    self.code.pous[*index].vars = vars;
                    // A cell even for a block without variables: two of them are two objects.
                    self.code.pous[*index].size = size?.max(1);
                    self.sizing.1[*index] = Stage::Done;
                    self.code.pous[*index].size
                }
            },
            other => self.code.size(other),
        })
    }

    /// Puts variables one after another from a cell on: the cell after the last one.
    fn place_vars(&mut self, vars: &mut [Var], mut at: usize) -> Result<usize, Error> {
        for var in vars {
            at += usize::from(var.is_linked());
            var.offset = at;
            at += self.measure(&var.ty)?;
        }
        Ok(at)
    }

    /// The cells of a POU's variables before its first call.
    pub fn template(&mut self, index: usize) -> Result<Vec<Value>, Error> {
        let pos = self.code.pous[index].pos;
        let values = self.frame(index, pos)?;
        let mut cells = vec![Value::Bool(false); self.code.pous[index].size];
        let pou = &self.code.pous[index];
        self.code.spread_vars(&pou.vars, values, &mut cells, 0);
        Ok(cells)
    }

    // ---------------------------------------------------------------------------- expressions

    fn external(&mut self, name: &str) -> Option<(u32, Type)> {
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
    fn used(&mut self, name: &str, slot: u32, pos: Pos) {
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
    fn check_uses(&self) -> Result<(), Error> {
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
    fn unknown(&self, name: &str, pos: Pos) -> Error {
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
    fn hidden(&self, name: &str, pos: Pos) -> Result<(), Error> {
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

    /// Where an expression that names a variable lives, and whether it is a constant.
    pub fn place(&mut self, expr: &Expr) -> Result<(Place, bool), Error> {
        match expr {
            Expr::Name(name, pos) => match self.lookup(name, *pos) {
                Some(found) => {
                    self.hidden(name, *pos)?;
                    Ok((found.place, found.constant))
                }
                None => Err(self.unknown(name, *pos)),
            },
            Expr::Direct(direct, pos) => {
                // VAR AT %MW6 : INT; END_VAR: the address is the variable's name.
                if let Some(found) = self.lookup(&direct.to_string(), *pos) {
                    return Ok((found.place, found.constant));
                }
                let (id, ty) = self
                    .resolver
                    .direct(direct, None)
                    .map_err(|message| self.error(*pos, format!("{direct}: {message}")))?;
                self.code
                    .names
                    .entry(id)
                    .or_insert_with(|| direct.to_string());
                Ok((Place::new(Base::Ext(id), ty, *pos), false))
            }
            Expr::Member(base, field, pos) => {
                // A name of the host's with dots in it, such as MOTOR.SPEED or TANK.PUMP.Q.
                if let Some(name) = dotted(expr)
                    && let Some((first, _)) = name.split_once('.')
                    && self.lookup(first, *pos).is_none()
                    && let Some(found) = self.lookup(&name, *pos)
                {
                    return Ok((found.place, false));
                }
                let (mut place, constant) = match self.object(base)? {
                    Object::This(class) | Object::Super(class) => {
                        let place = Place::new(Base::Object, Type::Fb(class), *pos);
                        (place, false)
                    }
                    Object::Place(place, constant) => (place, constant),
                    Object::None => {
                        let name = dotted(base).unwrap_or_default();
                        return Err(self.unknown(&name, base.pos()));
                    }
                };
                let itself = self.member(&mut place, field, *pos)?;
                // What a member refers to is not of what it is a member of.
                let elsewhere = matches!(place.steps.last(), Some(Step::Through));
                Ok((place, itself || (constant && !elsewhere)))
            }
            Expr::Part(base, width, index, pos) => {
                let (mut place, constant) = self.place(base)?;
                let (from, room) = match (&place.part, &place.ty) {
                    (Some(Part::Bits { from, width }), _) => (*from, *width),
                    (None, Type::Int { bits, .. }) => (0, *bits),
                    _ => (0, 0),
                };
                let fits = u16::from(*index + 1) * u16::from(*width) <= u16::from(room);
                if !fits {
                    return Err(self.error(
                        *pos,
                        format!(
                            "{} has no {} {index}",
                            self.name_of(&place.value_type()),
                            part_name(*width)
                        ),
                    ));
                }
                place.part = Some(Part::Bits {
                    from: from + index * width,
                    width: *width,
                });
                place.pos = *pos;
                Ok((place, constant))
            }
            Expr::Index(base, indices, pos) => {
                let (mut place, constant) = self.place(base)?;
                if let Type::Open { dims, elem } = place.ty.clone() {
                    if indices.len() != dims {
                        return Err(self.error(
                            *pos,
                            format!("this ARRAY[*] takes {dims} indices, not {}", indices.len()),
                        ));
                    }
                    let mut irs = Vec::with_capacity(dims);
                    for index in indices {
                        irs.push(self.subscript(index, i64::MIN, i64::MAX)?);
                    }
                    let size = self.code.size(&elem);
                    place.steps.push(Step::Open { size, indices: irs });
                    place.ty = *elem;
                    place.pos = *pos;
                    return Ok((place, constant));
                }
                for index in indices {
                    match place.value_type() {
                        Type::Str(text) => {
                            let room = text.max.map_or(i64::MAX, i64::from);
                            let index = self.subscript(index, 1, room)?;
                            place.part = Some(Part::Char(Box::new(index)));
                        }
                        Type::Array { low, len, elem } => {
                            let index = self.subscript(index, low, low + len as i64 - 1)?;
                            let size = self.code.size(&elem);
                            place.steps.push(Step::Index {
                                low,
                                len,
                                size,
                                index,
                            });
                            place.ty = *elem;
                        }
                        Type::Ref(to) => {
                            let index = self.subscript(index, i64::MIN, i64::MAX)?;
                            let size = self.code.size(&to);
                            place.steps.push(Step::Nth { size, index });
                            place.ty = *to;
                        }
                        _ => {
                            return Err(self.error(
                                *pos,
                                format!("{} has no elements", self.name_of(&place.value_type())),
                            ));
                        }
                    }
                }
                place.pos = *pos;
                Ok((place, constant))
            }
            Expr::Deref(base, pos) => {
                if let Some(class) = self.this_class(base) {
                    return Ok((Place::new(Base::Object, Type::Fb(class), *pos), false));
                }
                let follows = matches!(
                    &**base,
                    Expr::Name(..) | Expr::Member(..) | Expr::Index(..) | Expr::Deref(..)
                );
                let mut place = if follows {
                    let (mut place, _) = self.place(base)?;
                    place.steps.push(Step::Follow);
                    place
                } else {
                    let (ir, ty) = self.visit_expr(base)?;
                    let mut place = Place::new(Base::Deref(Box::new(ir)), Type::Bool, *pos);
                    place.ty = ty.unwrap_or(Type::Bool);
                    place
                };
                place.ty = match &place.ty {
                    Type::Ref(to) => (**to).clone(),
                    Type::Interface(_) => {
                        return Err(self.error(
                            *pos,
                            "an interface is used through its methods, not followed with ^",
                        ));
                    }
                    other => {
                        return Err(self.error(
                            *pos,
                            format!("{} is not a reference: ^ follows one", self.name_of(other)),
                        ));
                    }
                };
                place.pos = *pos;
                Ok((place, false))
            }
            other => Err(self.error(other.pos(), "this is not a variable")),
        }
    }

    /// The class of the object whose code runs, if `expr` is `THIS` and names no variable.
    fn this_class(&mut self, expr: &Expr) -> Option<usize> {
        let Expr::Name(name, pos) = expr else {
            return None;
        };
        if name != "THIS" || self.lookup(name, *pos).is_some() {
            return None;
        }
        self.context_class()
    }

    /// What `base` is, before a dot.
    fn object(&mut self, base: &Expr) -> Result<Object, Error> {
        for (word, is_super) in [("THIS", false), ("SUPER", true)] {
            if !of_this(base, word) {
                continue;
            }
            if self.lookup(word, base.pos()).is_some() {
                break;
            }
            let Some(class) = self.context_class() else {
                return Err(self.error(
                    base.pos(),
                    format!("{word} is for the code of a function block or a class"),
                ));
            };
            if !is_super {
                return Ok(Object::This(class));
            }
            return match self.code.pous[class].base {
                Some(parent) => Ok(Object::Super(parent)),
                None => Err(self.error(
                    base.pos(),
                    format!("SUPER: {} extends nothing", self.code.pous[class].label),
                )),
            };
        }
        if let Some(name) = dotted(base) {
            let first = name.split('.').next().unwrap_or_default();
            if self.lookup(first, base.pos()).is_none() && self.lookup(&name, base.pos()).is_none()
            {
                return Ok(Object::None);
            }
        }
        let (place, constant) = self.place(base)?;
        Ok(Object::Place(place, constant))
    }

    /// Moves a place to its member `name`: whether that one is declared a constant.
    fn member(&mut self, place: &mut Place, field: &str, pos: Pos) -> Result<bool, Error> {
        let missing = || format!("there is no {field} in it");
        if place.part.is_some() {
            return Err(self.error(pos, missing()));
        }
        match place.ty.clone() {
            Type::Struct(index) => {
                let fields = &self.code.structs[index].fields;
                let Some(var) = fields.iter().find(|var| var.name == field) else {
                    return Err(self.error(pos, missing()));
                };
                place.steps.push(Step::Field(var.offset));
                if var.open.is_some() {
                    place.steps.push(Step::Through);
                }
                place.ty = var.ty.clone();
                if let Type::Alias(to) = &var.ty {
                    place.steps.push(Step::Through);
                    place.ty = (**to).clone();
                }
            }
            Type::Fb(index) => {
                let pou = &self.code.pous[index];
                let Some(&slot) = pou.slots.get(field) else {
                    return Err(self.error(pos, missing()));
                };
                let var = pou.vars[slot as usize].clone();
                self.reach(var.access, var.owner, &var.label, pos)?;
                if let Some(id) = var.ext {
                    // Every instance has it at the same address.
                    *place = Place::new(Base::Ext(id), var.ty, pos);
                    return Ok(var.constant);
                }
                if var.is_linked() {
                    place.steps.push(Step::Field(var.offset - 1));
                    place.steps.push(Step::Home);
                } else {
                    place.steps.push(Step::Field(var.offset));
                }
                if var.open.is_some() {
                    place.steps.push(Step::Through);
                }
                place.ty = var.ty.clone();
                if let Type::Alias(to) = &var.ty {
                    place.steps.push(Step::Through);
                    place.ty = (**to).clone();
                }
                place.pos = pos;
                return Ok(var.constant);
            }
            Type::StdFb(kind) => {
                let Some(at) = kind.field(field) else {
                    return Err(self.error(pos, missing()));
                };
                place.steps.push(Step::Field(at));
                place.ty = kind.fields()[at].ty.clone();
            }
            _ => return Err(self.error(pos, missing())),
        }
        place.pos = pos;
        Ok(false)
    }

    /// Whether what is at a place can be read as one value.
    fn is_value(&self, ty: &Type, pos: Pos) -> Result<(), Error> {
        if matches!(ty, Type::Open { .. }) {
            return Err(self.error(
                pos,
                "an ARRAY[*] is used element by element: it is the caller's array",
            ));
        }
        if self.holds_open(ty) {
            return Err(self.error(
                pos,
                "what has a variable AT %I* in it is used member by member: each is at an \
                 address of its own",
            ));
        }
        Ok(())
    }

    /// A place that may be assigned.
    pub fn target(&mut self, expr: &Expr) -> Result<Place, Error> {
        let (place, constant) = self.place(expr)?;
        if constant {
            return Err(self.error(expr.pos(), "a constant cannot be changed"));
        }
        if matches!(place.ty, Type::Open { .. }) {
            return Err(self.error(
                expr.pos(),
                "an ARRAY[*] is used element by element: it is the caller's array",
            ));
        }
        if place
            .steps
            .iter()
            .any(|step| matches!(step, Step::Open { .. }))
            && self.is_open_input(expr)
        {
            return Err(self.error(
                expr.pos(),
                "an ARRAY[*] input is read, not written: VAR_IN_OUT is for one that is",
            ));
        }
        Ok(place)
    }

    /// Whether `expr` is an element of an `ARRAY[*]` that is an input.
    fn is_open_input(&mut self, expr: &Expr) -> bool {
        let mut at = expr;
        while let Expr::Index(base, _, _) | Expr::Member(base, _, _) = at {
            at = base;
        }
        let Expr::Name(name, _) = at else {
            return false;
        };
        let Some(current) = self.current else {
            return false;
        };
        let pou = &self.code.pous[current];
        pou.slots.get(name).is_some_and(|slot| {
            let var = &pou.vars[*slot as usize];
            var.class == VarClass::Input && matches!(var.ty, Type::Open { .. })
        })
    }

    /// Whether a value of type `from` may be stored in a variable of type `to`. Numbers,
    /// conditions and durations convert; the rest must match. A reference to a block goes into
    /// one to a block it extends, and into an interface it implements.
    pub fn assignable(&self, to: &Type, from: &Type) -> bool {
        let number = |ty: &Type| {
            matches!(
                ty,
                Type::Int { .. } | Type::Real | Type::LReal | Type::Enum(_)
            )
        };
        let time = |ty: &Type| matches!(ty, Type::Time | Type::LTime);
        match (to, from) {
            (Type::Bool, Type::Bool | Type::Int { .. } | Type::Enum(_)) => true,
            (to, Type::Bool) if number(to) => true,
            (to, from) if time(to) && time(from) => true,
            (Type::Date, Type::Date)
            | (Type::Tod | Type::LTod, Type::Tod | Type::LTod)
            | (Type::Dt | Type::LDt, Type::Dt | Type::LDt) => true,
            (to, from) if (time(to) && number(from)) || (number(to) && time(from)) => true,
            (Type::Enum(to), Type::Enum(from)) => to == from,
            (to, from) if number(to) && number(from) => true,
            (Type::Str(_), Type::Str(_) | Type::Char(_)) | (Type::Char(_), Type::Char(_)) => true,
            (
                Type::Array {
                    len: a, elem: to, ..
                },
                Type::Array {
                    len: b, elem: from, ..
                },
            ) => a == b && self.assignable(to, from),
            (Type::Struct(a), Type::Struct(b)) | (Type::Fb(a), Type::Fb(b)) => a == b,
            (Type::StdFb(a), Type::StdFb(b)) => a == b,
            (Type::Ref(to), Type::Ref(from)) => self.refers_alike(to, from),
            (Type::Alias(to), Type::Ref(from)) => self.refers_alike(to, from),
            (Type::Interface(i), Type::Interface(j)) => self.code.is_a(*j, *i),
            (Type::Interface(i), Type::Ref(from)) => {
                matches!(**from, Type::Fb(class) if self.code.is_a(class, *i))
            }
            _ => false,
        }
    }

    /// Whether a reference to `from` may stand for one to `to`.
    fn refers_alike(&self, to: &Type, from: &Type) -> bool {
        match (to, from) {
            (Type::Fb(a), Type::Fb(b)) => self.code.is_a(*b, *a),
            (to, Type::Array { elem, .. }) if !matches!(to, Type::Array { .. }) => {
                self.refers_alike(to, elem)
            }
            (to, from) => to == from,
        }
    }

    /// `value` compiled to go into a variable of type `to`, the error at `pos` if it does not:
    /// an instance into an interface, `NULL` and 0 into a reference.
    pub fn value_for(&mut self, to: &Type, value: &Expr, pos: Pos) -> Result<Ir, Error> {
        let null = self.is_null(value);
        if to.is_reference() && (null || matches!(value, Expr::Lit(Value::Int(0), _))) {
            return Ok(Ir::Const(Value::Ref(None)));
        }
        if null {
            return Err(self.error(
                pos,
                format!(
                    "NULL goes into a reference or an interface, not into {}",
                    self.name_of(to)
                ),
            ));
        }
        if let Type::Interface(interface) = to
            && let Some(place) = self.instance_of(value)?
        {
            let Type::Fb(class) = place.ty else {
                return Err(self.error(pos, "this is not an object"));
            };
            if !self.code.is_a(class, *interface) {
                return Err(self.error(
                    pos,
                    format!(
                        "{} does not implement {}",
                        self.code.pous[class].label, self.code.pous[*interface].label
                    ),
                ));
            }
            return Ok(Ir::Refer(Box::new(place)));
        }
        if let Some(value) = self.value_named_by(to, value) {
            return Ok(Ir::Const(value));
        }
        let (mut ir, ty) = self.visit_expr(value)?;
        if let Some(ty) = &ty
            && !self.assignable(to, ty)
        {
            return Err(self.error(pos, self.mismatch(ty, to)));
        }
        // What is outside of a subrange is told here where it is a constant, and so is a literal
        // of another kind.
        if (to.is_limited() || ty.is_none())
            && let Ir::Const(value) = &ir
        {
            { to.coerce(value.clone()) }.map_err(|message| self.error(pos, message))?;
        }
        // The bytes of a string, as many as the array they go into holds.
        if let (Type::Array { len, .. }, Ir::Builtin(call)) = (to, &mut ir)
            && matches!(call.function, Builtin::ToBytes(_))
            && call.args.len() == 1
        {
            call.args.push(Ir::Const(Value::Int(*len as i64)));
        }
        // A reference to an array, as a pointer to its first element.
        if let (Type::Ref(elem) | Type::Alias(elem), Some(Type::Ref(from))) = (to, &ty)
            && !matches!(**elem, Type::Array { .. })
        {
            let mut dims = 0;
            let mut at = &**from;
            while let Type::Array { elem, .. } = at {
                dims += 1;
                at = elem;
            }
            if dims > 0 {
                return Ok(Ir::First(Box::new(ir), dims));
            }
        }
        Ok(ir)
    }

    /// The place of the function block or class instance `expr` names, if it names one.
    fn instance_of(&mut self, expr: &Expr) -> Result<Option<Place>, Error> {
        if let Some(class) = self.this_class(expr) {
            return Ok(Some(Place::new(Base::Object, Type::Fb(class), expr.pos())));
        }
        let named = matches!(
            expr,
            Expr::Name(..) | Expr::Member(..) | Expr::Index(..) | Expr::Deref(..)
        );
        if !named {
            return Ok(None);
        }
        if let Expr::Name(name, pos) = expr
            && self.lookup(name, *pos).is_none()
        {
            return Ok(None);
        }
        let (place, _) = self.place(expr)?;
        Ok(matches!(place.ty, Type::Fb(_)).then_some(place))
    }

    /// The size of a value of type `ty` on a controller, in bytes, and the bytes it is aligned
    /// to.
    fn bytes(&self, ty: &Type, pos: Pos) -> Result<(usize, usize), Error> {
        if let Some(size) = ty.bytes() {
            let align = match ty {
                Type::Str(text) if text.coding == Coding::Utf16 => 2,
                Type::Str(_) => 1,
                _ => size,
            };
            return Ok((size, align));
        }
        Ok(match ty {
            Type::Enum(index) => self.bytes(&self.namings[*index].kept, pos)?,
            Type::Array { len, elem, .. } => {
                let (size, align) = self.bytes(elem, pos)?;
                (len * size, align)
            }
            Type::Struct(index) => {
                let layout = self.layout(*index, pos)?;
                (layout.size, layout.align)
            }
            Type::Str(_) => {
                return Err(self.error(
                    pos,
                    format!(
                        "the size of {} without a length is the controller's: the emulator \
                         keeps its text, not its bytes",
                        self.name_of(ty)
                    ),
                ));
            }
            _ => {
                return Err(self.error(
                    pos,
                    format!(
                        "the size of {} is the controller's: the emulator keeps its values, not \
                         its bytes",
                        self.name_of(ty)
                    ),
                ));
            }
        })
    }

    /// Where the members of a structure are on a controller: at the places its declaration gives
    /// them; otherwise one after another, or with `OVERLAP` all at its start.
    fn layout(&self, index: usize, pos: Pos) -> Result<Layout, Error> {
        let found = &self.code.structs[index];
        let is_placed = found.overlap || found.within.iter().any(Option::is_some);
        let mut layout = Layout {
            members: Vec::with_capacity(found.fields.len()),
            size: 0,
            align: 1,
        };
        for (field, within) in found.fields.iter().zip(&found.within) {
            let (size, align) = self.bytes(&field.ty, pos)?;
            let bits = match (&field.ty, within) {
                (Type::Bool, Some(_)) => 1,
                _ => size * 8,
            };
            let first = match within {
                Some(within) => *within as usize,
                None if found.overlap => 0,
                None => layout.size.next_multiple_of(align) * 8,
            };
            layout.members.push((first, bits));
            layout.size = layout.size.max((first + bits).div_ceil(8));
            if !is_placed {
                layout.align = layout.align.max(align);
            }
        }
        layout.size = layout.size.next_multiple_of(layout.align);
        Ok(layout)
    }

    /// The single values in a value of type `ty` that begins at a cell and at a bit of a
    /// structure with `OVERLAP`.
    fn leaves(
        &self,
        ty: &Type,
        cell: usize,
        (bit, bits): (usize, usize),
        pos: Pos,
        out: &mut Vec<Leaf>,
    ) -> Result<(), Error> {
        match ty {
            Type::Enum(index) => {
                self.leaves(&self.namings[*index].kept, cell, (bit, bits), pos, out)?;
            }
            Type::Array { len, elem, .. } => {
                let (size, cells) = (self.bytes(elem, pos)?.0 * 8, self.code.size(elem));
                for number in 0..*len {
                    let bit = bit + number * size;
                    self.leaves(elem, cell + number * cells, (bit, size), pos, out)?;
                }
            }
            Type::Struct(index) => {
                let members = self.layout(*index, pos)?.members;
                for (field, (at, bits)) in self.code.structs[*index].fields.iter().zip(members) {
                    if field.open.is_some() {
                        return Err(self.error(pos, "a member AT %I* shares no bytes: OVERLAP"));
                    }
                    self.leaves(&field.ty, cell + field.offset, (bit + at, bits), pos, out)?;
                }
            }
            _ if ty.is_reference() || matches!(ty, Type::Str(_)) || ty.bytes().is_none() => {
                return Err(self.error(
                    pos,
                    format!(
                        "{} shares its bytes with nothing: OVERLAP",
                        self.name_of(ty)
                    ),
                ));
            }
            _ => out.push(Leaf {
                cell,
                ty: ty.unlimited(),
                bit,
                bits,
            }),
        }
        Ok(())
    }

    /// Finds what shares its bytes in the structures with `OVERLAP`, and whether the members of
    /// the others keep to their own.
    pub fn share_bytes(&mut self) -> Result<(), Error> {
        for index in 0..self.code.structs.len() {
            let found = &self.code.structs[index];
            self.file = found.file.clone();
            if found.overlap {
                let mut leaves = Vec::new();
                self.leaves(&Type::Struct(index), 0, (0, 0), found.pos, &mut leaves)?;
                self.code.structs[index].leaves = leaves;
                continue;
            }
            // A member whose size is the controller's may be as long as it likes.
            let Ok(layout) = self.layout(index, found.pos) else {
                continue;
            };
            let mut members: Vec<((usize, usize), &Var)> =
                layout.members.into_iter().zip(&found.fields).collect();
            members.sort_by_key(|((bit, _), _)| *bit);
            for pair in members.windows(2) {
                let (((bit, bits), first), ((next, _), second)) = (pair[0], pair[1]);
                if bit + bits > next {
                    return Err(self.error(
                        found.pos,
                        format!(
                            "{}: {} and {} share bytes, which STRUCT OVERLAP allows",
                            found.name, first.label, second.label
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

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
    fn function_call(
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

    fn call_expr(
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

    /// `operand`, of type `from` where that is known, converted to `to`.
    fn converted(operand: Ir, from: Option<&Type>, to: &Type, pos: Pos) -> Ir {
        let operand = Box::new(operand);
        match (from, to) {
            (Some(from), to) if value::copies_bits(from, to) => {
                Ir::Transfer(Box::new((from.clone(), to.clone())), operand, pos)
            }
            (Some(Type::Real), Type::Str(_)) => {
                let decimal = Ir::Real(Precision::Decimal, operand);
                Ir::Convert(to.clone(), Box::new(decimal), pos)
            }
            // The lowest bit of a bit string; a number is true when it is not 0.
            (Some(Type::Int { declared, .. }), Type::Bool) if declared.is_word => {
                let one = Box::new(Ir::Const(Value::Int(1)));
                let lowest = Ir::Binary(BinOp::And, operand, one, pos);
                Ir::Convert(Type::Bool, Box::new(lowest), pos)
            }
            (Some(Type::Real | Type::LReal), Type::Bool) => {
                let zero = Box::new(Ir::Const(Value::Int(0)));
                Ir::Binary(BinOp::Ne, operand, zero, pos)
            }
            // A character as a number is its code.
            (Some(Type::Char(_)), to) if !matches!(to, Type::Str(_) | Type::Char(_)) => {
                let code =
                    Ir::Builtin(Box::new(BuiltinCall::new(Builtin::CharCode, *operand, pos)));
                Ir::Convert(to.clone(), Box::new(code), pos)
            }
            _ => Ir::Convert(to.clone(), operand, pos),
        }
    }

    /// `TRUNC_INT(x)` and `REAL_TRUNC_INT(x)`: `x` without its fraction, as an `INT`.
    fn truncation(
        &mut self,
        name: &str,
        args: &[Arg],
        pos: Pos,
    ) -> Result<Option<(Ir, Option<Type>)>, Error> {
        let Some((from, to)) = name.split_once("TRUNC_") else {
            return Ok(None);
        };
        let from = match from.strip_suffix('_').map(Type::elementary) {
            None if from.is_empty() => None,
            Some(Some(ty @ (Type::Real | Type::LReal))) => Some(ty),
            _ => return Ok(None),
        };
        let Some(to @ Type::Int { .. }) = Type::elementary(to) else {
            return Ok(None);
        };
        let value = match args {
            [arg] if !arg.output && arg.name.as_deref().is_none_or(|name| name == "IN") => {
                arg.value.as_ref()
            }
            _ => None,
        };
        let Some(value) = value else {
            return Err(self.error(pos, format!("{name} takes one argument")));
        };
        let operand = match &from {
            Some(ty) => self.value_for(ty, value, value.pos())?,
            None => self.visit_expr(value)?.0,
        };
        let truncated = Ir::Builtin(Box::new(BuiltinCall::new(Builtin::Trunc, operand, pos)));
        let ir = Ir::Convert(to.clone(), Box::new(truncated), pos);
        Ok(Some((fold(&ir).map_or(ir, Ir::Const), Some(to))))
    }

    /// `REF`, `ADR`, `SIZEOF`, `LOWER_BOUND`, `UPPER_BOUND`, `__ISVALIDREF`, `LEN_MAX`: what
    /// takes a variable rather than its value.
    fn of_variables(
        &mut self,
        name: &str,
        args: &[Arg],
        pos: Pos,
    ) -> Result<Option<(Ir, Option<Type>)>, Error> {
        let takes = match name {
            "REF" | "ADR" | "SIZEOF" | "__ISVALIDREF" | "LEN_MAX" => 1,
            "LOWER_BOUND" | "UPPER_BOUND" => 2,
            _ => return Ok(None),
        };
        let values: Vec<&Expr> = args
            .iter()
            .filter(|arg| !arg.output)
            .filter_map(|arg| arg.value.as_ref())
            .collect();
        if values.len() != takes || args.len() != takes {
            return Err(self.error(pos, format!("{name} takes {takes} arguments")));
        }
        let of = values[0];
        Ok(Some(match name {
            "REF" | "ADR" => {
                if let Some(class) = self.this_class(of) {
                    let place = Place::new(Base::Object, Type::Fb(class), pos);
                    let ty = Type::Ref(Box::new(place.ty.clone()));
                    return Ok(Some((Ir::Refer(Box::new(place)), Some(ty))));
                }
                let (place, constant) = self.place(of)?;
                if constant {
                    return Err(self.error(of.pos(), "a constant has no reference"));
                }
                if place.part.is_some() {
                    return Err(self.error(of.pos(), "a part of a value has no reference"));
                }
                if matches!(place.ty, Type::Open { .. }) {
                    return Err(self.error(
                        of.pos(),
                        "an ARRAY[*] is the caller's array: refer to an element of it",
                    ));
                }
                let ty = Type::Ref(Box::new(place.ty.clone()));
                (Ir::Refer(Box::new(place)), Some(ty))
            }
            "SIZEOF" => {
                let ty = match of {
                    Expr::Name(name, at) if self.lookup(name, *at).is_none() => {
                        self.named_type(name, *at)?
                    }
                    _ => {
                        let (place, _) = self.place(of)?;
                        place.value_type()
                    }
                };
                let (size, _) = self.bytes(&ty, of.pos())?;
                (Ir::Const(Value::Int(size as i64)), Some(Type::UDINT))
            }
            "LEN_MAX" => {
                let named = matches!(
                    of,
                    Expr::Name(..) | Expr::Member(..) | Expr::Index(..) | Expr::Deref(..)
                );
                let ty = if named {
                    self.place(of)?.0.value_type()
                } else {
                    self.visit_expr(of)?.1.unwrap_or(Type::STRING)
                };
                let Type::Str(text) = ty else {
                    return Err(self.error(
                        of.pos(),
                        format!("LEN_MAX takes a string, not {}", self.name_of(&ty)),
                    ));
                };
                let room = text.max.unwrap_or(value::STRING_LIMIT);
                (Ir::Const(Value::Int(i64::from(room))), Some(Type::INT))
            }
            "__ISVALIDREF" => {
                let (mut place, _) = self.place(of)?;
                if matches!(place.steps.last(), Some(Step::Through)) {
                    place.steps.pop();
                    place.ty = Type::Alias(Box::new(place.ty));
                }
                if !place.ty.is_reference() {
                    return Err(self.error(
                        of.pos(),
                        format!("{} is not a reference", self.name_of(&place.ty)),
                    ));
                }
                (
                    Ir::Valid(Box::new(Ir::Load(Box::new(place)))),
                    Some(Type::Bool),
                )
            }
            _ => {
                let (place, _) = self.place(of)?;
                let dimension = self.const_int(values[1])?;
                let last = name == "UPPER_BOUND";
                let bad = |c: &Self| {
                    c.error(
                        values[1].pos(),
                        format!("the array has no dimension {dimension}"),
                    )
                };
                if let Type::Open { dims, .. } = &place.ty {
                    if dimension < 1 || dimension as usize > *dims {
                        return Err(bad(self));
                    }
                    let ir = Ir::Bound {
                        of: Box::new(place),
                        dimension: dimension as usize - 1,
                        last,
                    };
                    (ir, Some(Type::DINT))
                } else {
                    let mut ty = &place.ty;
                    for _ in 1..dimension.max(1) {
                        match ty {
                            Type::Array { elem, .. } => ty = elem,
                            _ => return Err(bad(self)),
                        }
                    }
                    let Type::Array { low, len, .. } = ty else {
                        return Err(if dimension < 1 {
                            bad(self)
                        } else {
                            self.error(
                                of.pos(),
                                format!("{} is not an array", self.name_of(&place.ty)),
                            )
                        });
                    };
                    let bound = if last { low + *len as i64 - 1 } else { *low };
                    if dimension < 1 {
                        return Err(bad(self));
                    }
                    (Ir::Const(Value::Int(bound)), Some(Type::DINT))
                }
            }
        }))
    }

    /// A call of a standard function; `typed` is the type that a name such as `ADD_INT` gives
    /// its arguments and its result.
    fn builtin_call(
        &mut self,
        function: Builtin,
        name: &str,
        args: &[Arg],
        typed: Option<Type>,
        pos: Pos,
    ) -> Result<(Ir, Option<Type>), Error> {
        self.given_once(args, name)?;
        // Arguments by name fall into the order the positional ones have.
        let mut ordered: Vec<(u32, &Expr)> = Vec::new();
        let (mut en, mut eno) = (None, None);
        let mut outs = Vec::new();
        for (at, arg) in args.iter().enumerate() {
            let part = arg
                .name
                .as_ref()
                .filter(|_| arg.output)
                .and_then(|name| function.outputs().iter().position(|output| output == name));
            match (&arg.name, &arg.value) {
                (_, value) if part.is_some() => {
                    if let (Some(part), Some(value)) = (part, value) {
                        outs.push((part, self.target(value)?));
                    }
                }
                (None, Some(value)) => ordered.push((at as u32, value)),
                (Some(parameter), Some(value)) if parameter == "EN" && !arg.output => {
                    en = Some(self.condition(value)?);
                }
                (Some(parameter), value) if parameter == "ENO" && arg.output => {
                    eno = match value {
                        Some(value) => Some(self.target(value)?),
                        None => None,
                    };
                }
                (Some(parameter), Some(value)) if !arg.output => match Builtin::rank(parameter) {
                    Some(rank) => ordered.push((rank, value)),
                    None => {
                        return Err(
                            self.error(arg.pos, format!("{name} has no parameter {parameter}"))
                        );
                    }
                },
                (parameter, _) => {
                    let parameter = parameter.as_deref().unwrap_or("it");
                    return Err(self.error(arg.pos, format!("{name} has no output {parameter}")));
                }
            }
        }
        let left_out = self.left_out(function, name, args, pos)?;
        ordered.extend(left_out.iter().map(|(rank, value)| (*rank, value)));
        ordered.sort_by_key(|(rank, _)| *rank);
        let (fewest, most) = function.arity();
        if ordered.len() < fewest || ordered.len() > most {
            let takes = match (fewest, most) {
                (fewest, most) if fewest == most => format!("{fewest}"),
                (fewest, usize::MAX) => format!("at least {fewest}"),
                (fewest, most) => format!("{fewest} to {most}"),
            };
            return Err(self.error(
                pos,
                format!("{name} takes {takes} arguments, not {}", ordered.len()),
            ));
        }
        let literals: Vec<bool> = ordered.iter().map(|(_, value)| is_literal(value)).collect();
        let mut irs = Vec::with_capacity(ordered.len());
        let mut types = Vec::with_capacity(ordered.len());
        for (at, (_, value)) in ordered.into_iter().enumerate() {
            match &typed {
                Some(ty) if function.is_of_type(at) => {
                    irs.push(self.value_for(ty, value, value.pos())?);
                    types.push(Some(ty.clone()));
                }
                _ => {
                    let (ir, ty) = self.visit_expr(value)?;
                    irs.push(ir);
                    types.push(ty);
                }
            }
        }
        let has = |ty: Type| {
            { types.iter().zip(&literals) }
                .any(|(of, is_literal)| !is_literal && *of == Some(ty.clone()))
        };
        if has(Type::Real) && !has(Type::LReal) {
            for at in 0..irs.len() {
                if literals[at] && types[at] == Some(Type::LReal) {
                    Self::beside_a_real(&mut irs[at], &mut types[at]);
                }
            }
        }
        use Builtin::*;
        let first = types.first().cloned().flatten();
        let coding = match &first {
            Some(Type::Str(text) | Type::Char(text)) => text.coding,
            _ => Coding::Byte,
        };
        let function = match function {
            LenCodeUnit(_) => LenCodeUnit(coding),
            other => other,
        };
        // BIG_ENDIAN_TO_INT, WORD_BCD_TO_UINT: the type after _TO_.
        let after_to = || {
            name.rsplit_once("_TO_")
                .and_then(|(_, to)| Type::elementary(to))
        };
        let width = match function {
            Swap => match first.as_ref().and_then(byte_width) {
                Some(width) => Some(width),
                None => {
                    return Err(self.error(
                        pos,
                        format!(
                            "{name} turns the bytes of a value of a known type round: a \
                             variable, or a literal such as INT#16#1234"
                        ),
                    ));
                }
            },
            _ => int_width(first.as_ref()),
        };
        self.tried(function, name, &irs, &types, width, pos)?;
        let ty = match function {
            Gt | Ge | Eq | Le | Lt | Ne | EmuLog | IsValid | IsValidBcd => Some(Type::Bool),
            Len | Find => Some(Type::INT),
            LenCodeUnit(_) => Some(Type::DINT),
            Concat | Left | Right | Mid | Insert | Delete | Replace => {
                Some(Type::Str(Text { max: None, coding }))
            }
            FromBytes(coding) => Some(Type::Str(Text { max: None, coding })),
            ToBytes(_) => None,
            ConcatDate => Some(Type::Date),
            ConcatTod => Some(Type::Tod),
            ConcatLtod => Some(Type::LTod),
            ConcatDateTod | ConcatDt => Some(Type::Dt),
            ConcatDateLtod | ConcatLdt => Some(Type::LDt),
            DayOfWeek => Some(Type::INT),
            CharCode => Some(Type::UDINT),
            SplitDate | SplitTod | SplitDt => None,
            FromBcd => after_to(),
            Swap => after_to().or_else(|| first.clone()),
            Move if name.contains("ENDIAN") => after_to().or_else(|| first.clone()),
            // INT_TO_BCD_WORD, TO_BCD_WORD; INT_TO_BCD, the bits of its argument's width.
            ToBcd => name
                .rsplit_once("TO_BCD_")
                .and_then(|(_, to)| Type::elementary(to))
                .or_else(|| match &first {
                    Some(Type::Int { bits, .. }) => Type::elementary(match bits {
                        8 => "BYTE",
                        16 => "WORD",
                        32 => "DWORD",
                        _ => "LWORD",
                    }),
                    _ => None,
                }),
            Sqrt | Ln | Log | Exp | Sin | Cos | Tan | Asin | Acos | Atan | Expt => {
                Some(real_type(first.as_ref()))
            }
            Atan2 => {
                let second = types.get(1).cloned().flatten();
                let both = binary_type(BinOp::Add, first.clone(), second);
                Some(real_type(both.as_ref()))
            }
            EmuDt | EmuRandom | EmuIdle => Some(Type::LReal),
            EmuTime => Some(Type::Time),
            Abs | Move | Not | Shl | Shr | Rol | Ror => first.clone(),
            Min | Max | Limit | Sel | Mux => {
                let given = types
                    .iter()
                    .skip(usize::from(matches!(function, Sel | Mux)));
                given.flatten().cloned().reduce(|a, b| self.common(a, b))
            }
            Add | Mul | Sub | Div | Mod | And | Or | Xor => {
                let op = match function {
                    And | Or | Xor => BinOp::And,
                    _ => BinOp::Add,
                };
                types
                    .iter()
                    .skip(1)
                    .fold(first.clone(), |all, ty| binary_type(op, all, ty.clone()))
            }
            Trunc | Round | Floor | Ceil | EmuUnix => None,
        };
        if function == EmuLog {
            for (ir, ty) in irs.iter_mut().zip(&types) {
                if *ty == Some(Type::Real) {
                    let value = std::mem::replace(ir, Ir::This);
                    *ir = Ir::Real(Precision::Decimal, Box::new(value));
                }
            }
        }
        let pure = en.is_none() && eno.is_none() && outs.is_empty();
        let otherwise = ty
            .as_ref()
            .map_or(Value::Int(0), |ty| ty.unlimited().zero());
        let ir = Ir::Builtin(Box::new(BuiltinCall {
            function,
            args: irs,
            width,
            en,
            eno,
            outs,
            otherwise,
            pos,
        }));
        // An integer among the real numbers that it chooses from is one too.
        let chooses = matches!(function, Min | Max | Limit | Sel | Mux);
        let ir = match &ty {
            Some(Type::LReal) if chooses => Ir::Real(Precision::Double, Box::new(ir)),
            ty => rounded(ir, ty.as_ref()),
        };
        let (ir, ty) = match typed {
            Some(of) if !function.is_comparison() => {
                (Ir::Convert(of.clone(), Box::new(ir), pos), Some(of))
            }
            _ => (ir, ty),
        };
        Ok((
            if pure {
                fold(&ir).map_or(ir, Ir::Const)
            } else {
                ir
            },
            ty,
        ))
    }

    /// Refuses the arguments of a standard function that its run would fail with, whatever their
    /// values.
    fn tried(
        &self,
        function: Builtin,
        name: &str,
        args: &[Ir],
        types: &[Option<Type>],
        width: Option<(u8, bool)>,
        pos: Pos,
    ) -> Result<(), Error> {
        use Builtin::*;
        // Those of which it compares two, or gives one.
        let alike = match function {
            Gt | Ge | Eq | Le | Lt | Ne | Min | Max | Limit => 0,
            Sel | Mux => 1,
            _ => args.len(),
        };
        for at in alike + 1..args.len() {
            let [a, b] = [at - 1, at].map(|at| (&args[at], types[at].as_ref()));
            if !self.alike(a, b) {
                let [a, b] = [a, b].map(|(ir, ty)| self.type_name(ir, ty));
                let problem = format!("{name} takes values of one type, not {a} and {b}");
                return Err(self.error(pos, problem));
            }
        }
        let samples: Option<Vec<Value>> = { args.iter().zip(types) }
            .map(|(ir, ty)| sample(ir, ty.as_ref()))
            .collect();
        let Some(mut samples) = samples.filter(|samples| {
            let has_reference = samples.iter().any(|value| matches!(value, Value::Ref(_)));
            !has_reference && (function.is_pure() || matches!(function, ToBytes(_)))
        }) else {
            return Ok(());
        };
        // The first input, and a year that the nanoseconds reach.
        if let Some(Value::Int(first)) = samples.first_mut() {
            match function {
                Mux => *first = 0,
                ConcatLdt => *first = 1970,
                _ => {}
            }
        }
        match builtins::pure(function, &samples, width) {
            Ok(_) => Ok(()),
            Err(message) => Err(self.error(pos, message)),
        }
    }

    /// Whether two values compare, and may stand for one another: one of them goes into a variable
    /// of the other's type.
    fn alike(&self, a: (&Ir, Option<&Type>), b: (&Ir, Option<&Type>)) -> bool {
        let known = |(ir, ty): (&Ir, Option<&Type>)| match (ty, ir) {
            (Some(ty), _) => Some(ty.clone()),
            (None, Ir::Const(Value::Int(_))) => Some(Type::LINT),
            _ => None,
        };
        let is_null = |(ir, ty): (&Ir, Option<&Type>)| {
            ty.is_none() && matches!(ir, Ir::Const(Value::Ref(None)))
        };
        match (known(a), known(b)) {
            (Some(a), Some(b)) => self.assignable(&a, &b) || self.assignable(&b, &a),
            (Some(ty), None) if is_null(b) => ty.is_reference(),
            (None, Some(ty)) if is_null(a) => ty.is_reference(),
            _ => true,
        }
    }

    /// The type of what is one of type `a` or one of type `b`.
    fn common(&self, a: Type, b: Type) -> Type {
        let number = |ty: &Type| matches!(ty, Type::Int { .. } | Type::Real | Type::LReal);
        match (&a, &b) {
            (Type::Time, Type::LTime) | (Type::Tod, Type::LTod) | (Type::Dt, Type::LDt) => b,
            _ if number(&a) && number(&b) => {
                binary_type(BinOp::And, Some(a), Some(b.clone())).unwrap_or(b)
            }
            _ if self.assignable(&a, &b) => a,
            _ => b,
        }
    }

    /// The two sides of `left op right`, with their types. An operator that has no meaning for
    /// them is refused.
    fn operands(
        &mut self,
        op: BinOp,
        left: &Expr,
        right: &Expr,
        pos: Pos,
    ) -> Result<[(Ir, Option<Type>); 2], Error> {
        use BinOp::{Eq, Ge, Gt, Le, Lt, Ne};
        let literals = [left, right].map(is_literal);
        let (mut left, mut right) = (self.visit_expr(left)?, self.visit_expr(right)?);
        let is_ref = |ty: &Option<Type>| ty.as_ref().is_some_and(Type::is_reference);
        match (&left.1, &right.1) {
            (Some(Type::Real), Some(Type::LReal)) if literals[1] => {
                Self::beside_a_real(&mut right.0, &mut right.1);
            }
            (Some(Type::LReal), Some(Type::Real)) if literals[0] => {
                Self::beside_a_real(&mut left.0, &mut left.1);
            }
            _ => {}
        }
        // 0 stands for NULL beside a reference.
        let zero = |ir: &Ir| matches!(ir, Ir::Const(Value::Int(0)));
        if matches!(op, Eq | Ne) && is_ref(&left.1) && zero(&right.0) {
            right.0 = Ir::Const(Value::Ref(None));
        }
        if matches!(op, Eq | Ne) && is_ref(&right.1) && zero(&left.0) {
            left.0 = Ir::Const(Value::Ref(None));
        }
        let [a, b] = [&left, &right].map(|(ir, ty)| (ir, ty.as_ref()));
        // Pointers into one array have an order, and one moves along it.
        let has_pointer = is_ref(&left.1) && !matches!(op, Eq | Ne);
        let fits = match (sample(a.0, a.1), sample(b.0, b.1)) {
            (Some(x), Some(y)) if !has_pointer => value::binary(op, x, y).is_ok(),
            _ => true,
        };
        let compares = matches!(op, Eq | Ne | Lt | Le | Gt | Ge);
        if !fits || (compares && !self.alike(a, b)) {
            let [a, b] = [a, b].map(|(ir, ty)| self.type_name(ir, ty));
            return Err(self.error(pos, format!("{a} {} {b} makes no sense", op.symbol())));
        }
        Ok([left, right])
    }

    /// A literal beside a `REAL` is one too, and not the `LREAL` that comes nearest to it.
    fn beside_a_real(ir: &mut Ir, ty: &mut Option<Type>) {
        if let Some(value) = fold(ir) {
            *ir = Ir::Const(value::real(Precision::Single, value));
            *ty = Some(Type::Real);
        }
    }

    /// A condition: a `BOOL`, or a number, which is one when it is not 0.
    fn condition(&mut self, expr: &Expr) -> Result<Ir, Error> {
        let (ir, ty) = self.visit_expr(expr)?;
        match sample(&ir, ty.as_ref()) {
            Some(value) if value.as_bool().is_none() => {
                let name = self.type_name(&ir, ty.as_ref());
                Err(self.error(expr.pos(), format!("a condition is a BOOL, not {name}")))
            }
            _ => Ok(ir),
        }
    }

    /// The start, the end or the step of a `FOR`.
    fn counted(&mut self, expr: &Expr) -> Result<Ir, Error> {
        let (ir, ty) = self.visit_expr(expr)?;
        match sample(&ir, ty.as_ref()) {
            Some(value) if value::exact(&value).is_none() => {
                let name = self.type_name(&ir, ty.as_ref());
                Err(self.error(expr.pos(), format!("FOR counts with integers, not {name}")))
            }
            _ => Ok(ir),
        }
    }

    /// The inputs that a call of a standard function by names leaves out, each with its rank: they
    /// have the initial value of their type, which is that of those it gives.
    fn left_out(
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
    fn given_once(&self, args: &[Arg], name: &str) -> Result<(), Error> {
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
    fn property(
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
    fn assertion(&mut self, args: &[Arg], pos: Pos) -> Result<Stmt, Error> {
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
    fn method_call(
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

    // ----------------------------------------------------------------------------- statements

    /// The statements of a loop.
    fn repeated(&mut self, body: &[ast::Stmt]) -> Result<Vec<Stmt>, Error> {
        self.loops += 1;
        let body = self.stmts(body);
        self.loops -= 1;
        body
    }

    fn in_loop(&self, word: &str, pos: Pos) -> Result<(), Error> {
        match self.loops {
            0 => Err(self.error(pos, format!("{word} is for the statements of a loop"))),
            _ => Ok(()),
        }
    }

    pub fn stmts(&mut self, list: &[ast::Stmt]) -> Result<Vec<Stmt>, Error> {
        list.iter().map(|stmt| self.visit_stmt(stmt)).collect()
    }

    // ---------------------------------------------------------------- initial references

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

/// Compiles a statement, or an expression together with its type as far as the program tells.
impl Visitor for Compiler<'_, '_> {
    type StmtOutput = Result<Stmt, Error>;
    type ExprOutput = Result<(Ir, Option<Type>), Error>;

    // ------------------------------------------------------------------------- statements

    fn visit_assign(&mut self, target: &Expr, value: &Expr, pos: Pos) -> Self::StmtOutput {
        let setter = match target {
            Expr::Name(name, at) => self.property(None, name, Side::Set, *at)?,
            Expr::Member(base, name, at) => self.property(Some(base), name, Side::Set, *at)?,
            _ => None,
        };
        if let Some(callee) = setter {
            let arg = Arg {
                name: None,
                output: false,
                negated: false,
                value: Some(value.clone()),
                pos,
            };
            return match self.method_call(&callee, &[arg], pos)? {
                Some(call) => Ok(Stmt::Invoke(call)),
                None => Err(self.error(pos, "this property cannot be set here")),
            };
        }
        let place = self.target(target)?;
        let ir = self.value_for(&place.value_type(), value, pos)?;
        Ok(Stmt::Assign(place, ir))
    }

    fn visit_refer(&mut self, target: &Expr, value: &Expr, pos: Pos) -> Self::StmtOutput {
        let mut place = self.target(target)?;
        if matches!(place.steps.last(), Some(Step::Through)) {
            place.steps.pop();
            place.ty = Type::Alias(Box::new(place.ty));
        }
        let (Type::Alias(to) | Type::Ref(to)) = place.ty.clone() else {
            return Err(self.error(pos, "REF= sets a REFERENCE TO"));
        };
        let (source, constant) = self.place(value)?;
        if constant {
            return Err(self.error(value.pos(), "a constant has no reference"));
        }
        if source.part.is_some() {
            return Err(self.error(value.pos(), "a part of a value has no reference"));
        }
        if !self.refers_alike(&to, &source.ty) {
            return Err(self.error(pos, self.mismatch(&source.ty, &place.ty)));
        }
        Ok(Stmt::Assign(place, Ir::Refer(Box::new(source))))
    }

    fn visit_attempt(&mut self, target: &Expr, value: &Expr, pos: Pos) -> Self::StmtOutput {
        let place = self.target(target)?;
        let into = match &place.ty {
            Type::Ref(to) => match **to {
                Type::Fb(class) => Some(class),
                _ => None,
            },
            Type::Interface(interface) => Some(*interface),
            _ => None,
        };
        let Some(into) = into else {
            return Err(self.error(
                pos,
                format!(
                    "?= sets a reference to a function block or an interface, not {}",
                    self.name_of(&place.ty)
                ),
            ));
        };
        let ir = match self.instance_of(value)? {
            Some(place) => Ir::Refer(Box::new(place)),
            None => {
                let (ir, ty) = self.visit_expr(value)?;
                if ty.as_ref().is_some_and(|ty| !ty.is_reference()) {
                    return Err(self.error(pos, "?= takes a reference, an interface or an object"));
                }
                ir
            }
        };
        Ok(Stmt::Assign(place, Ir::Attempt(Box::new(ir), into)))
    }

    fn visit_call_stmt(&mut self, call: &Expr, pos: Pos) -> Self::StmtOutput {
        let Expr::Call(callee, args, _) = call else {
            return Err(self.error(pos, "this is not a call"));
        };
        let own = |c: &Self, word: &str| {
            matches!(&**callee, Expr::Name(name, _) if name.ends_with(word))
                && c.find_pou(dotted(callee).as_deref().unwrap_or_default())
                    .is_none()
        };
        if own(self, "ASSERT") && matches!(&**callee, Expr::Name(name, _) if name == "ASSERT") {
            return self.assertion(args, pos);
        }
        // STRING_TO_ARRAY_OF_BYTE(text, bytes): the bytes of the text into the array.
        if own(self, "_TO_ARRAY_OF_BYTE")
            && let [text, into] = args.as_slice()
            && let (None, Some(bytes)) = (&into.name, &into.value)
        {
            let place = self.target(bytes)?;
            let call = Expr::Call(callee.clone(), vec![text.clone()], pos);
            let is_bytes = matches!(&place.ty, Type::Array { elem, .. }
                if matches!(**elem, Type::Int { bits: 8, .. }));
            if !is_bytes {
                return Err(self.error(
                    bytes.pos(),
                    format!("{} is not an array of bytes", self.name_of(&place.ty)),
                ));
            }
            let ir = self.value_for(&place.ty.clone(), &call, pos)?;
            return Ok(Stmt::Assign(place, ir));
        }
        if of_this(callee, "SUPER") && self.lookup("SUPER", pos).is_none() {
            let Some(class) = self.context_class() else {
                return Err(self.error(pos, "SUPER is for the code of a function block or a class"));
            };
            let base = self.code.pous[class].base;
            let Some(base) = base.filter(|base| {
                self.code.pous[*base].kind == PouKind::FunctionBlock
                    && self.code.pous[class].kind == PouKind::FunctionBlock
            }) else {
                return Err(self.error(
                    pos,
                    format!(
                        "SUPER(): {} extends no function block",
                        self.code.pous[class].label
                    ),
                ));
            };
            return Ok(Stmt::Invoke(self.call(
                Callee::Super(base),
                "SUPER",
                args,
                pos,
            )?));
        }
        if let Some(call) = self.method_call(callee, args, pos)? {
            return Ok(Stmt::Invoke(call));
        }
        let function = dotted(callee).filter(|name| {
            let first = name.split('.').next().unwrap_or_default();
            name.contains('.') && self.lookup(first, pos).is_none() && self.find_pou(name).is_some()
        });
        let instance = function.is_none()
            && match &**callee {
                Expr::Name(name, at) => self
                    .lookup(name, *at)
                    .is_some_and(|found| matches!(found.place.ty, Type::Fb(_) | Type::StdFb(_))),
                Expr::Member(..) | Expr::Index(..) | Expr::Deref(..) => true,
                _ => false,
            };
        if !instance {
            // A function may have no result.
            if let Some(name) = dotted(callee)
                && let Some((_, call)) = self.function_call(&name, args, pos)?
            {
                return Ok(Stmt::Eval(Ir::Call(Box::new(call))));
            }
            return Ok(Stmt::Eval(self.call_expr(callee, args, pos)?.0));
        }
        let (place, _) = self.place(callee)?;
        let target = match &place.ty {
            Type::Fb(index) if self.code.pous[*index].kind == PouKind::Class => {
                return Err(self.error(
                    pos,
                    "a class has no statements of its own: call its methods",
                ));
            }
            Type::Fb(_) => Callee::Block(place),
            Type::StdFb(kind) => Callee::Std(*kind, place),
            other => {
                return Err(self.error(pos, format!("{} cannot be called", self.name_of(other))));
            }
        };
        Ok(Stmt::Invoke(self.call(
            target,
            "the function block",
            args,
            pos,
        )?))
    }

    fn visit_if(
        &mut self,
        arms: &[(Expr, Vec<ast::Stmt>)],
        otherwise: &[ast::Stmt],
    ) -> Self::StmtOutput {
        let mut compiled = Vec::with_capacity(arms.len());
        for (condition, body) in arms {
            compiled.push((self.condition(condition)?, self.stmts(body)?));
        }
        Ok(Stmt::If(compiled, self.stmts(otherwise)?))
    }

    fn visit_case(
        &mut self,
        selector: &Expr,
        arms: &[(Vec<CaseLabel>, Vec<ast::Stmt>)],
        otherwise: &[ast::Stmt],
        pos: Pos,
    ) -> Self::StmtOutput {
        let (selector, ty) = self.visit_expr(selector)?;
        let ty = ty.unwrap_or(Type::LINT);
        if !ty.is_elementary() || ty.is_reference() {
            return Err(self.error(
                pos,
                format!("CASE chooses by a value, not by {}", self.name_of(&ty)),
            ));
        }
        let mut compiled = Vec::with_capacity(arms.len());
        for (labels, body) in arms {
            let mut ranges = Vec::with_capacity(labels.len());
            for label in labels {
                ranges.push(match label {
                    CaseLabel::One(value) => {
                        let value = self.label(value, &ty)?;
                        (value.clone(), value)
                    }
                    CaseLabel::Range(low, high) => (self.label(low, &ty)?, self.label(high, &ty)?),
                });
            }
            compiled.push((ranges, self.stmts(body)?));
        }
        Ok(Stmt::Case(selector, compiled, self.stmts(otherwise)?, pos))
    }

    fn visit_for(
        &mut self,
        var: &Expr,
        from: &Expr,
        to: &Expr,
        by: Option<&Expr>,
        body: &[ast::Stmt],
        pos: Pos,
    ) -> Self::StmtOutput {
        let var = self.target(var)?;
        if !matches!(var.value_type(), Type::Int { .. }) {
            return Err(self.error(pos, "FOR counts with an integer variable"));
        }
        let by = match by {
            Some(by) => Some(self.counted(by)?),
            None => None,
        };
        Ok(Stmt::For {
            var,
            from: self.counted(from)?,
            to: self.counted(to)?,
            by,
            body: self.repeated(body)?,
            pos,
        })
    }

    fn visit_while(&mut self, condition: &Expr, body: &[ast::Stmt], pos: Pos) -> Self::StmtOutput {
        Ok(Stmt::While(
            self.condition(condition)?,
            self.repeated(body)?,
            pos,
        ))
    }

    fn visit_repeat(&mut self, body: &[ast::Stmt], condition: &Expr, pos: Pos) -> Self::StmtOutput {
        Ok(Stmt::Repeat(
            self.repeated(body)?,
            self.condition(condition)?,
            pos,
        ))
    }

    fn visit_exit(&mut self, pos: Pos) -> Self::StmtOutput {
        self.in_loop("EXIT", pos).map(|()| Stmt::Exit)
    }

    fn visit_continue(&mut self, pos: Pos) -> Self::StmtOutput {
        self.in_loop("CONTINUE", pos).map(|()| Stmt::Continue)
    }

    fn visit_return(&mut self, _: Pos) -> Self::StmtOutput {
        Ok(Stmt::Return)
    }

    // ------------------------------------------------------------------------ expressions

    fn visit_operand(&mut self, expr: &Expr) -> Self::ExprOutput {
        let (place, _) = self.place(expr)?;
        let ty = place.value_type();
        self.is_value(&ty, expr.pos())?;
        Ok((Ir::Load(Box::new(place)), Some(ty)))
    }

    fn visit_literal(&mut self, _: &Expr, value: &Value) -> Self::ExprOutput {
        let ty = match value {
            Value::Bool(_) => Some(Type::Bool),
            Value::Big(_) => Some(Type::ULINT),
            Value::Real(_) => Some(Type::LReal),
            Value::Time(_) => Some(Type::Time),
            Value::LTime(_) => Some(Type::LTime),
            Value::Date(_) => Some(Type::Date),
            Value::Tod(_) => Some(Type::Tod),
            Value::LTod(_) => Some(Type::LTod),
            Value::Dt(_) => Some(Type::Dt),
            Value::LDt(_) => Some(Type::LDt),
            Value::Str(s) if s.chars().count() == 1 => Some(Type::CHAR),
            Value::Str(_) => Some(Type::STRING),
            _ => None,
        };
        Ok((Ir::Const(value.clone()), ty))
    }

    fn visit_typed(&mut self, _: &Expr, ty: &str, value: &Value) -> Self::ExprOutput {
        Ok((Ir::Const(value.clone()), Type::elementary(ty)))
    }

    fn visit_name(&mut self, expr: &Expr, name: &str) -> Self::ExprOutput {
        let pos = expr.pos();
        if let Some(found) = self.lookup(name, pos) {
            self.hidden(name, pos)?;
            let ty = found.place.value_type();
            self.is_value(&ty, pos)?;
            let ir = match found.value {
                Some(value) => Ir::Const(value),
                None => Ir::Load(Box::new(found.place)),
            };
            return Ok((ir, Some(ty)));
        }
        if name == "NULL" {
            return Ok((Ir::Const(Value::Ref(None)), None));
        }
        if name == "THIS"
            && let Some(class) = self.context_class()
        {
            return Ok((Ir::This, Some(Type::Ref(Box::new(Type::Fb(class))))));
        }
        if let Some(callee) = self.property(None, name, Side::Get, pos)? {
            return self.call_expr(&callee, &[], pos);
        }
        match self.named_value(name, pos)? {
            Some(value) => Ok((Ir::Const(value), None)),
            None => Err(self.error(pos, format!("{name} is not declared"))),
        }
    }

    fn visit_enum_value(&mut self, expr: &Expr, ty: &str, value: &str) -> Self::ExprOutput {
        self.enum_value(ty, value, expr.pos())
    }

    fn visit_member(&mut self, expr: &Expr, base: &Expr, field: &str) -> Self::ExprOutput {
        let pos = expr.pos();
        // A value named with its enumeration: Mode.RUN
        if let Expr::Name(name, _) = base
            && self.find_naming(name).is_some()
            && self.lookup(name, pos).is_none()
        {
            return self.enum_value(name, field, pos);
        }
        if let Some(callee) = self.property(Some(base), field, Side::Get, pos)? {
            return self.call_expr(&callee, &[], pos);
        }
        self.visit_operand(expr)
    }

    fn visit_unary(&mut self, expr: &Expr, op: UnOp, operand: &Expr) -> Self::ExprOutput {
        let (operand, ty) = self.visit_expr(operand)?;
        let (like, width) = match op {
            UnOp::Not => (BinOp::And, int_width(ty.as_ref())),
            UnOp::Neg => (BinOp::Sub, None),
        };
        if let Some(value) = sample(&operand, ty.as_ref()) {
            { value::unary(op, value, width) }
                .map_err(|message| self.error(expr.pos(), message))?;
        }
        let ir = Ir::Unary(op, Box::new(operand), width, expr.pos());
        let ty = ty.map(|ty| result_type(like, ty));
        Ok((fold(&ir).map_or(ir, Ir::Const), ty))
    }

    fn visit_binary(
        &mut self,
        expr: &Expr,
        op: BinOp,
        left: &Expr,
        right: &Expr,
    ) -> Self::ExprOutput {
        let pos = expr.pos();
        let [(left, left_type), (right, right_type)] = self.operands(op, left, right, pos)?;
        // A pointer so many bytes on, or back; one to an array, from its first element.
        if let (BinOp::Add | BinOp::Sub, Some(Type::Ref(to))) = (op, &left_type)
            && matches!(right_type, Some(Type::Int { .. }) | None)
        {
            let (mut to, mut dims) = (&**to, 0);
            while let Type::Array { elem, .. } = to {
                (to, dims) = (elem, dims + 1);
            }
            let stride = (self.bytes(to, pos)?.0, self.code.size(to));
            let pointer = if dims > 0 {
                Ir::First(Box::new(left), dims)
            } else {
                left
            };
            let ty = Type::Ref(Box::new(to.clone()));
            let ir = Ir::Move(Box::new(Move {
                pointer,
                bytes: right,
                back: op == BinOp::Sub,
                stride,
                pos,
            }));
            return Ok((ir, Some(ty)));
        }
        let ty = binary_type(op, left_type, right_type);
        let ir = rounded(
            Ir::Binary(op, Box::new(left), Box::new(right), pos),
            ty.as_ref(),
        );
        Ok((fold(&ir).map_or(ir, Ir::Const), ty))
    }

    fn visit_call(&mut self, expr: &Expr, callee: &Expr, args: &[Arg]) -> Self::ExprOutput {
        self.call_expr(callee, args, expr.pos())
    }
}

/// Of the types in `ty`, the function blocks.
fn blocks_in(code: &Code, ty: &Type, out: &mut Vec<usize>) {
    match ty {
        Type::Array { elem, .. } => blocks_in(code, elem, out),
        Type::Struct(index) => {
            for field in &code.structs[*index].fields {
                blocks_in(code, &field.ty, out);
            }
        }
        Type::Fb(index) => out.push(*index),
        _ => {}
    }
}

/// The structures with `OVERLAP` in variables of what begins at cell `base`, but for those in
/// another such one: the first cell of each, and its number.
fn overlaps_in_vars(code: &Code, vars: &[Var], base: usize, out: &mut Vec<(usize, usize)>) {
    for var in vars.iter().filter(|var| var.is_own()) {
        overlaps_in(code, &var.ty, base + var.offset, out);
    }
}

fn overlaps_in(code: &Code, ty: &Type, at: usize, out: &mut Vec<(usize, usize)>) {
    match ty {
        Type::Array { len, elem, .. } if !elem.is_elementary() => {
            let size = code.size(elem);
            for number in 0..*len {
                overlaps_in(code, elem, at + number * size, out);
            }
        }
        Type::Struct(index) if code.structs[*index].overlap => out.push((at, *index)),
        Type::Struct(index) => overlaps_in_vars(code, &code.structs[*index].fields, at, out),
        Type::Fb(index) => overlaps_in_vars(code, &code.pous[*index].vars, at, out),
        _ => {}
    }
}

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

/// What the sources make: the code, and the cells of the memory before the first scan.
pub(crate) fn compile(
    units: &[&Unit],
    overrides: &[(String, Value)],
    resolver: &mut dyn Resolver,
) -> Result<(Code, Vec<Value>), Error> {
    let mut compiler = Compiler::new(resolver);
    let c = &mut compiler;
    c.internal = units
        .iter()
        .flat_map(|unit| unit.internal.clone())
        .collect();
    for unit in units {
        for (pos, text) in &unit.asserts {
            let at = (unit.file.clone(), pos.line, pos.col);
            c.assert_texts.insert(at, text.clone());
        }
    }
    c.register(units)?;
    let declared = c.declare_types(units)?;
    c.resolve_bases()?;
    c.declare_globals(units, overrides)?;

    // Every type and every variable, used or not, so that a mistake in one shows.
    for (name, pos, file, scope) in declared {
        c.file = file;
        c.scope = scope;
        c.named_type(&name, pos)?;
    }
    c.scope = Scope::default();
    for index in 0..c.code.pous.len() {
        c.ensure_pou(index, c.code.pous[index].pos)?;
    }
    for index in 0..c.code.pous.len() {
        c.file = c.code.pous[index].file.clone();
        c.frame(index, c.code.pous[index].pos)?;
    }
    c.method_tables()?;
    let globals = c.lay_out()?;
    c.share_bytes()?;
    for pou in &mut c.code.pous {
        let vars = &pou.vars;
        pou.edges = { vars.iter() }
            .filter_map(|var| {
                let seen = &vars[var.edge? as usize];
                match seen.ty {
                    Type::StdFb(kind) => Some((var.offset, seen.offset, kind)),
                    _ => None,
                }
            })
            .collect();
    }
    for index in 0..c.code.pous.len() {
        c.file = c.code.pous[index].file.clone();
        c.code.pous[index].frame = c.template(index)?;
    }

    // The statements.
    for index in 0..c.code.pous.len() {
        let (ast, file) = c.asts[index];
        c.file = file.to_owned();
        c.current = Some(index);
        c.scope = c.scope_of(index);
        c.code.pous[index].body = c.stmts(&ast.body)?;
    }
    c.current = None;
    c.scope = Scope::default();
    let global_links = c.compile_links()?;

    let memory = c.programs(units, globals)?;
    c.check_uses()?;
    let mut cells = vec![Value::Bool(false); memory];
    for index in 0..c.code.globals.len() {
        let var = c.code.globals[index].clone();
        let value = match var.init {
            Some(value) => value,
            None => c.default_value(&var.ty, Pos::default())?,
        };
        c.code.spread(&var.ty, value, &mut cells, var.offset);
    }
    for (number, name) in c.repeated.iter().enumerate() {
        for &(resource, slot) in &c.resource_index[name] {
            let var = &c.code.globals[slot as usize];
            let (to, range) = match var.ext {
                Some(id) => (Address::Host(id, Vec::new()), (0, 1)),
                None => {
                    let range = (var.offset, var.offset + c.code.size(&var.ty));
                    (Address::Cell(var.offset), range)
                }
            };
            cells[c.own(Some(resource)) + number] = Value::Ref(Some(Box::new(Reference {
                to,
                call: 0,
                class: None,
                range,
                bounds: Vec::new(),
            })));
        }
    }
    let instances = || c.code.programs.iter().filter(|program| !program.is_block);
    for program in instances() {
        let frame = &c.code.pous[program.pou].frame;
        cells[program.at..program.at + frame.len()].clone_from_slice(frame);
    }
    if c.code.structs.iter().any(|found| found.overlap) {
        let mut overlaps = Vec::new();
        overlaps_in_vars(&c.code, &c.code.globals, 0, &mut overlaps);
        for program in instances() {
            let vars = &c.code.pous[program.pou].vars;
            overlaps_in_vars(&c.code, vars, program.at, &mut overlaps);
        }
        overlaps.sort_unstable();
        c.code.overlaps = overlaps;
        for index in 0..c.code.pous.len() {
            let mut overlaps = Vec::new();
            overlaps_in_vars(&c.code, &c.code.pous[index].vars, 0, &mut overlaps);
            c.code.pous[index].overlaps = overlaps;
        }
    }
    let open = c.open_vars(&cells)?;
    let settings = c.configuration(units, &open)?;
    c.check_open(&settings, &open)?;

    let code = compiler.code;
    let (mut host, mut rng, mut count, mut calls) =
        (NoHost::default(), 0, Instructions::default(), 0);
    let mut states = Vec::new();
    let mut exec = Exec::new(
        &code,
        &mut cells,
        &mut host,
        &mut rng,
        &mut count,
        &mut states,
        &mut calls,
        u64::MAX,
    );
    fn fault(file: &str) -> impl Fn(Fault) -> Error + '_ {
        move |fault| Error::new(file, fault.pos, fault.message)
    }
    for (link, file, own) in &global_links {
        exec.own = *own;
        exec.link(link, 0, 0).map_err(fault(file))?;
    }
    for program in { code.programs.iter() }.filter(|program| !program.is_block) {
        exec.own = program.own;
        let file = &code.pous[program.pou].file;
        for link in &code.pous[program.pou].links {
            exec.link(link, program.at, program.at)
                .map_err(fault(file))?;
        }
    }
    for (place, value, file) in settings {
        exec.set(&place, value).map_err(fault(&file))?;
    }
    Ok((code, cells))
}

impl<'u> Compiler<'u, '_> {
    /// Programs, function blocks, functions, classes, interfaces and methods by name, so that
    /// anything can refer to them.
    fn register(&mut self, units: &[&'u Unit]) -> Result<(), Error> {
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
    fn declare_types(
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
    fn resource(&self, name: &str) -> Option<usize> {
        let known = |known: &String| known.eq_ignore_ascii_case(name);
        self.resources.iter().position(known)
    }

    /// Global variables: constants of one value first, since array bounds and initial values
    /// lean on them.
    fn declare_globals(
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

    /// What the initial values of references refer to: those of the global variables, with
    /// their files and the first cell for [`Base::Own`] of their resource, and those of each POU
    /// into it, the ones of the blocks it extends and holds among them.
    fn compile_links(&mut self) -> Result<Vec<(Link, String, usize)>, Error> {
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

    /// A program instance, or a function block, that a task runs.
    fn program(
        &self,
        name: String,
        pou: usize,
        at: usize,
        call: Call,
        (interval_ms, priority, single): TaskOf,
    ) -> Program {
        Program {
            info: ProgramInfo {
                name,
                program: self.code.pous[pou].label.clone(),
                interval_ms,
                priority,
                event: single.is_some(),
            },
            pou,
            at,
            call,
            is_block: false,
            keeps: false,
            single,
            interrupts: Vec::new(),
            resource: self.within,
            own: self.own(self.within),
        }
    }

    /// What a configuration says of the task of this name: one of the same resource, or one
    /// outside of the resources.
    fn task(
        &mut self,
        units: &[&'u Unit],
        of: &'u Resource,
        name: &str,
        pos: Pos,
    ) -> Result<TaskOf, Error> {
        let others = units
            .iter()
            .flat_map(|unit| &unit.resources)
            .filter(|other| other.name.is_empty() || other.name.eq_ignore_ascii_case(&of.name));
        let mut tasks = std::iter::once(of)
            .chain(others)
            .flat_map(|found| &found.tasks);
        let Some(task) = tasks.find(|known| known.name == name) else {
            return Err(self.error(pos, format!("there is no task {name}")));
        };
        let single = match &task.single {
            None | Some(Expr::Lit(Value::Bool(false), _)) => None,
            Some(expr) => {
                let (place, _) = self.place(expr)?;
                if place.value_type() != Type::Bool || !place.is_steady() {
                    return Err(self.error(expr.pos(), "SINGLE takes a variable of type BOOL"));
                }
                Some(place)
            }
        };
        Ok((task.interval_ms, task.priority, single))
    }

    /// `block WITH task` of a program instance whose variables begin at cell `at`: the task runs
    /// the function block's statements, and a program that calls it only passes its values.
    fn task_block(
        &mut self,
        instance: &str,
        pou: usize,
        at: usize,
        block: &Expr,
        task: TaskOf,
    ) -> Result<Program, Error> {
        let (place, _) = self.place_in(pou, at, block)?;
        let (Some(cell), Type::Fb(index)) = (fixed_cell(&place), &place.ty) else {
            return Err(self.error(
                block.pos(),
                format!("{block} WITH: a task runs a function block of the program"),
            ));
        };
        let index = *index;
        let vars = || self.code.pous.iter().flat_map(|pou| &pou.vars);
        let path = block.text(&|name, _| {
            let mut known = self.code.pous[pou].vars.iter().chain(vars());
            let known = known.find(|var| var.name == name);
            known.map_or(name, |var| var.label.as_str()).to_owned()
        });
        let home = Place::new(Base::Cell(Root::Global, cell), place.ty, block.pos());
        let call = Call::new(Callee::Block(home), block.pos());
        Ok(Program {
            is_block: true,
            ..self.program(format!("{instance}.{path}"), index, cell, call, task)
        })
    }

    /// An index: an integer, which lies from `low` to `high` if it is a constant.
    fn subscript(&mut self, index: &Expr, low: i64, high: i64) -> Result<Ir, Error> {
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
    fn place_in(&mut self, pou: usize, at: usize, path: &Expr) -> Result<(Place, bool), Error> {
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

    /// The program instances: of the configuration, or else one of every program. Their
    /// variables come after the global ones, from cell `at` on: the cells of the memory.
    fn programs(&mut self, units: &[&'u Unit], mut at: usize) -> Result<usize, Error> {
        let mut programs: Vec<Program> = Vec::new();
        let mut named: HashMap<String, HashSet<Option<usize>>> = HashMap::new();
        for found in units.iter().flat_map(|unit| &unit.resources) {
            for instance in &found.instances {
                let name = instance.name.to_uppercase();
                named
                    .entry(name)
                    .or_default()
                    .insert(self.resource(&found.name));
            }
        }
        let placed = units.iter().flat_map(|unit| {
            let of_resource =
                |found: &'u Resource| found.instances.iter().map(move |at| (found, at));
            { unit.resources.iter().flat_map(of_resource) }.map(|found| (*unit, found))
        });
        for (unit, (found, instance)) in placed {
            self.file = unit.file.clone();
            self.within = self.resource(&found.name);
            // Where resources have programs of the same name, theirs is in front of it.
            let others = &named[&instance.name.to_uppercase()];
            let name = match self.within.filter(|_| others.len() > 1) {
                Some(within) => format!("{}.{}", self.resources[within], instance.name),
                None => instance.name.clone(),
            };
            if programs
                .iter()
                .any(|known| known.info.name.eq_ignore_ascii_case(&name))
            {
                let problem = format!("the program {name} is declared twice");
                return Err(self.error(instance.pos, problem));
            }
            let Some(&pou) = self
                .pou_index
                .get(&instance.program)
                .filter(|pou| self.code.pous[**pou].kind == PouKind::Program)
            else {
                return Err(self.error(
                    instance.pos,
                    format!("there is no program {}", instance.program),
                ));
            };
            let task = match &instance.task {
                Some(task) => self.task(units, found, task, instance.pos)?,
                None => (None, None, None),
            };
            let home = Place::new(Base::Cell(Root::Global, at), Type::Fb(pou), instance.pos);
            let call = self.call(
                Callee::Block(home),
                &instance.name,
                &instance.args,
                instance.pos,
            )?;
            let mut program = self.program(name.clone(), pou, at, call, task);
            program.keeps = instance.retain == Some(true);
            programs.push(program);
            for (block, task) in &instance.blocks {
                let task = self.task(units, found, task, instance.pos)?;
                programs.push(self.task_block(&name, pou, at, block, task)?);
            }
            at += self.code.pous[pou].size;
        }
        self.within = None;
        if programs.is_empty() {
            for pou in 0..self.code.pous.len() {
                let found = &self.code.pous[pou];
                if found.kind != PouKind::Program {
                    continue;
                }
                let home = Place::new(Base::Cell(Root::Global, at), Type::Fb(pou), found.pos);
                let call = Call::new(Callee::Block(home), found.pos);
                programs.push(self.program(found.label.clone(), pou, at, call, (None, None, None)));
                at += found.size;
            }
        }
        // Of the programs due in a scan, those of one resource after those of another, the one of
        // the highest priority runs first; those of the same priority, and after them those of
        // none, in the order they are declared.
        let rank = |program: &Program| program.info.priority.unwrap_or(i64::MAX);
        programs.sort_by_key(|program| (program.resource, rank(program)));
        for index in 0..programs.len() {
            programs[index].interrupts = (0..programs.len())
                .filter(|&other| {
                    let task = &programs[other];
                    task.resource == programs[index].resource
                        && rank(task) < rank(&programs[index])
                        && (task.single.is_some() || task.info.interval_ms.is_some())
                })
                .collect();
        }
        self.code.programs = programs;
        self.code.memory = at;
        Ok(at)
    }

    /// `VAR_CONFIG` and `VAR_ACCESS`: the values and addresses the first gives, to be set in
    /// the memory, with their files.
    fn configuration(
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
    fn is_in(&self, resource: Option<usize>, name: &str) -> bool {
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
    fn open_vars(&mut self, cells: &[Value]) -> Result<Vec<OpenVar>, Error> {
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
    fn check_open(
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

/// The cell of a place of the memory that is the same whenever it is asked for.
fn fixed_cell(place: &Place) -> Option<usize> {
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
