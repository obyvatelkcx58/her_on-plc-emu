//! Programs compiled, and run a scan at a time.

use std::collections::HashMap;

use crate::{
    Direct, Error, Pos,
    ast::{
        self, Arg, ArrayInit, BinOp, CaseLabel, Expr, Init, PouKind, TypeDecl, TypeRef, UnOp, Unit,
        VarBlock, VarClass, VarDecl,
    },
    builtins::{self, Builtin, StdFb},
    value::{self, Type, Value},
};

/// How deep calls may nest.
const DEPTH_LIMIT: u32 = 64;
/// How many loop turns and calls one scan may take before it counts as stuck.
const DEFAULT_BUDGET: u64 = 5_000_000;
/// The instructions a standard function block's body counts for.
const STD_FB_INSTRUCTIONS: u64 = 4;
/// How many variables [`Machine::variables`] lists at most.
const WATCH_LIMIT: usize = 50_000;

/// Says, while a machine is built, what the names a program does not declare are.
pub trait Resolver {
    /// What `name`, in upper case, is outside the program: its number, for [`Host`], and its
    /// type, which is elementary or an array of elementary values.
    fn name(&mut self, name: &str) -> Option<(u32, Type)>;

    /// What a direct address is: its number and type. `ty` is the type the program declares
    /// it with (`x AT %MW10 : REAL`), if it does. The error says why the address is no good.
    fn direct(&mut self, address: &Direct, ty: Option<&Type>) -> Result<(u32, Type), String>;
}

/// What a running program reaches outside itself.
pub trait Host {
    /// The value of what [`Resolver`] numbered `id`; `path` leads to an element of an array.
    fn load(&mut self, id: u32, path: &[usize]) -> Value;

    /// Stores `value` there.
    fn store(&mut self, id: u32, path: &[usize], value: Value);

    /// The time, in milliseconds from any fixed moment: timers and `EMU_DT()` go by it.
    fn now_ms(&mut self) -> i64;

    /// The wall clock, in milliseconds since 1970.
    fn unix_ms(&mut self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as i64)
    }

    /// Takes a line a program logs with `EMU_LOG`.
    fn log(&mut self, text: &str) {
        let _ = text;
    }

    /// The seconds since a client last asked the device anything.
    fn idle(&mut self) -> f64 {
        0.0
    }
}

/// A host with nothing behind it, and a clock that stands still until `now_ms` is changed.
#[derive(Debug, Default)]
pub struct NoHost {
    /// What the clock shows.
    pub now_ms: i64,
    /// What programs logged.
    pub log: Vec<String>,
}

impl Resolver for NoHost {
    fn name(&mut self, _: &str) -> Option<(u32, Type)> {
        None
    }

    fn direct(&mut self, _: &Direct, _: Option<&Type>) -> Result<(u32, Type), String> {
        Err("there is no device behind this program for a direct address".into())
    }
}

impl Host for NoHost {
    fn load(&mut self, _: u32, _: &[usize]) -> Value {
        Value::default()
    }

    fn store(&mut self, _: u32, _: &[usize], _: Value) {}

    fn now_ms(&mut self) -> i64 {
        self.now_ms
    }

    fn unix_ms(&mut self) -> i64 {
        self.now_ms
    }

    fn log(&mut self, text: &str) {
        self.log.push(text.to_owned());
    }
}

/// A program a machine runs.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgramInfo {
    /// The instance's name: the configuration's, or the program's own.
    pub name: String,
    /// The `PROGRAM` it is an instance of.
    pub program: String,
    /// How often its task runs, if a configuration says.
    pub interval_ms: Option<i64>,
    /// The priority of its task, if the task states one: 0 is the highest.
    pub priority: Option<i64>,
    /// Whether its task has a `SINGLE` variable, whose rising edge runs it.
    pub event: bool,
}

/// What the `SINGLE` variable of a program's task says in a scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// The task has none: its interval alone counts.
    None,
    /// It is off: the program runs at the interval of its task, if that has one.
    Off,
    /// It came on since the scan before: the program runs.
    Rose,
    /// It is still on: the program waits.
    On,
}

#[derive(Debug, Clone)]
struct Var {
    name: String,
    label: String,
    ty: Type,
    class: VarClass,
    constant: bool,
    /// The initial value the declaration gives.
    init: Option<Value>,
    /// The host's number for it, when it is located (`AT %MW10`).
    ext: Option<u32>,
    /// Declared `RETAIN` or `PERSISTENT`.
    retain: bool,
}

#[derive(Debug)]
struct Pou {
    label: String,
    kind: PouKind,
    file: String,
    pos: Pos,
    vars: Vec<Var>,
    slots: HashMap<String, u32>,
    /// Inputs, in-outs and outputs as declared: what arguments without names go to.
    params: Vec<u32>,
    /// `VAR_TEMP`: set anew at each call.
    temps: Vec<u32>,
    /// A function's result.
    ret: Option<u32>,
    /// The variables' values before the first call.
    frame: Vec<Value>,
    body: Vec<Stmt>,
}

#[derive(Debug)]
struct Struct {
    fields: Vec<Var>,
}

#[derive(Debug, Default)]
struct Code {
    pous: Vec<Pou>,
    structs: Vec<Struct>,
    enums: Vec<Vec<(String, i64)>>,
    globals: Vec<Var>,
    /// Initial values of located variables, for the host to take at a cold start.
    located: Vec<(u32, Value)>,
}

#[derive(Debug, Clone, Copy)]
enum Base {
    Local(u32),
    Global(u32),
    Ext(u32),
}

#[derive(Debug, Clone)]
enum Step {
    Field(u32),
    Index { low: i64, len: usize, index: Ir },
}

/// Where a value lives: a variable, then the way into it.
#[derive(Debug, Clone)]
struct Place {
    base: Base,
    steps: Vec<Step>,
    /// One bit of the integer there.
    bit: Option<u8>,
    /// The type of what is there, the integer's when `bit` picks one of its bits.
    ty: Type,
    pos: Pos,
}

impl Place {
    fn value_type(&self) -> Type {
        if self.bit.is_some() {
            Type::Bool
        } else {
            self.ty.clone()
        }
    }
}

#[derive(Debug, Clone)]
enum Ir {
    Const(Value),
    Load(Box<Place>),
    Unary(UnOp, Box<Ir>, Option<(u8, bool)>, Pos),
    Binary(BinOp, Box<Ir>, Box<Ir>, Pos),
    Convert(Type, Box<Ir>, Pos),
    Builtin(Box<BuiltinCall>),
    Call(Box<Call>),
}

#[derive(Debug, Clone)]
struct BuiltinCall {
    function: Builtin,
    args: Vec<Ir>,
    width: Option<(u8, bool)>,
    en: Option<Ir>,
    eno: Option<Place>,
    /// Where the parts of its value go: `YEAR => y` of `SPLIT_DATE`.
    outs: Vec<(usize, Place)>,
    pos: Pos,
}

#[derive(Debug, Clone, Copy)]
enum Target {
    Function(usize),
    Block(usize),
    Std(StdFb),
}

/// A call of a function or a function block of the program, or of a standard function block.
#[derive(Debug, Clone)]
struct Call {
    target: Target,
    instance: Option<Place>,
    inputs: Vec<(u32, Ir)>,
    in_outs: Vec<(u32, Place)>,
    outputs: Vec<(u32, Place)>,
    en: Option<Ir>,
    eno: Option<Place>,
    pos: Pos,
}

/// The values of a branch of CASE, as ranges, and its statements.
type CaseBranch = (Vec<(i64, i64)>, Vec<Stmt>);

#[derive(Debug, Clone)]
enum Stmt {
    Assign(Place, Ir),
    Invoke(Call),
    Eval(Ir),
    If(Vec<(Ir, Vec<Stmt>)>, Vec<Stmt>),
    Case(Ir, Vec<CaseBranch>, Vec<Stmt>, Pos),
    For {
        var: Place,
        from: Ir,
        to: Ir,
        by: Option<Ir>,
        body: Vec<Stmt>,
        pos: Pos,
    },
    While(Ir, Vec<Stmt>, Pos),
    Repeat(Vec<Stmt>, Ir, Pos),
    Exit,
    Continue,
    Return,
}

// ------------------------------------------------------------------------------------------
// Compiling
// ------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Todo,
    Busy,
    Done,
}

struct Binding {
    base: Base,
    ty: Type,
    constant: bool,
    /// The value of a constant that can be folded into the code.
    value: Option<Value>,
}

struct Compiler<'u, 'r> {
    code: Code,
    asts: Vec<(&'u ast::Pou, &'u str)>,
    stages: Vec<Stage>,
    types: HashMap<String, Type>,
    /// Structures and aliases declared but not looked into yet.
    pending: HashMap<String, (&'u TypeDecl, &'u str)>,
    pou_index: HashMap<String, usize>,
    global_index: HashMap<String, u32>,
    enum_values: HashMap<String, i64>,
    externals: HashMap<String, Option<(u32, Type)>>,
    resolver: &'r mut dyn Resolver,
    /// The program, function block or function being compiled.
    current: Option<usize>,
    /// The function blocks whose variables are being given their first values, outermost first.
    building: Vec<usize>,
    file: String,
}

/// The value of an expression that needs nothing but itself.
fn fold(ir: &Ir) -> Option<Value> {
    match ir {
        Ir::Const(value) => Some(value.clone()),
        Ir::Unary(op, operand, width, _) => value::unary(*op, fold(operand)?, *width).ok(),
        Ir::Binary(op, left, right, _) => value::binary(*op, fold(left)?, fold(right)?).ok(),
        Ir::Convert(to, operand, _) => value::convert(to, fold(operand)?).ok(),
        Ir::Builtin(call) if call.function.is_pure() && call.en.is_none() && call.eno.is_none() => {
            let args: Option<Vec<Value>> = call.args.iter().map(fold).collect();
            builtins::pure(call.function, &args?, call.width).ok()
        }
        _ => None,
    }
}

fn int_width(ty: &Option<Type>) -> Option<(u8, bool)> {
    match ty {
        Some(Type::Int { bits, signed }) => Some((*bits, *signed)),
        _ => None,
    }
}

/// The type of `left op right`, as far as the operands' types tell. A literal has none and
/// takes the other operand's.
pub(crate) fn binary_type(op: BinOp, left: Option<Type>, right: Option<Type>) -> Option<Type> {
    use BinOp::{Eq, Ge, Gt, Le, Lt, Ne, Pow};
    match op {
        Eq | Ne | Lt | Le | Gt | Ge => return Some(Type::Bool),
        Pow => return Some(Type::LReal),
        _ => {}
    }
    match (left, right) {
        (Some(Type::Time), Some(Type::Time)) if op == BinOp::Div => Some(Type::LReal),
        (Some(Type::Date), Some(Type::Date))
        | (Some(Type::Tod), Some(Type::Tod))
        | (Some(Type::Dt), Some(Type::Dt)) => Some(Type::Time),
        (Some(ty @ (Type::Tod | Type::Dt)), _) => Some(ty),
        (Some(Type::Time), _) | (_, Some(Type::Time)) => Some(Type::Time),
        (Some(Type::LReal), _) | (_, Some(Type::LReal)) => Some(Type::LReal),
        (Some(Type::Real), _) | (_, Some(Type::Real)) => Some(Type::Real),
        (
            Some(Type::Int {
                bits: a,
                signed: sa,
            }),
            Some(Type::Int {
                bits: b,
                signed: sb,
            }),
        ) => Some(if b > a {
            Type::Int {
                bits: b,
                signed: sb,
            }
        } else {
            Type::Int {
                bits: a,
                signed: sa,
            }
        }),
        (Some(ty @ (Type::Int { .. } | Type::Bool)), None)
        | (None, Some(ty @ (Type::Int { .. } | Type::Bool))) => Some(ty),
        (Some(Type::Bool), Some(Type::Bool)) => Some(Type::Bool),
        _ => None,
    }
}

/// Whether a value of type `from` may be stored in a variable of type `to`. Numbers,
/// conditions and durations convert; the rest must match.
fn assignable(to: &Type, from: &Type) -> bool {
    let number = |ty: &Type| {
        matches!(
            ty,
            Type::Int { .. } | Type::Real | Type::LReal | Type::Enum(_)
        )
    };
    match (to, from) {
        (Type::Bool, Type::Bool | Type::Int { .. } | Type::Enum(_)) => true,
        (to, Type::Bool) if number(to) => true,
        (Type::Time, Type::Time) => true,
        (Type::Date, Type::Date) | (Type::Tod, Type::Tod) | (Type::Dt, Type::Dt) => true,
        (Type::Time, from) | (from, Type::Time) if number(from) => true,
        (to, from) if number(to) && number(from) => true,
        (Type::Str, Type::Str) => true,
        (
            Type::Array {
                len: a, elem: to, ..
            },
            Type::Array {
                len: b, elem: from, ..
            },
        ) => a == b && assignable(to, from),
        (Type::Struct(a), Type::Struct(b)) | (Type::Fb(a), Type::Fb(b)) => a == b,
        (Type::StdFb(a), Type::StdFb(b)) => a == b,
        _ => false,
    }
}

impl<'u> Compiler<'u, '_> {
    fn error(&self, pos: Pos, message: impl Into<String>) -> Error {
        Error::new(&self.file, pos, message)
    }

    // -------------------------------------------------------------------------- declarations

    fn declare_enum(
        &mut self,
        name: &str,
        values: &[(String, Option<Expr>)],
        pos: Pos,
    ) -> Result<(), Error> {
        let mut next = 0i64;
        let mut list = Vec::new();
        for (value, number) in values {
            if let Some(number) = number {
                next = self.const_int(number)?;
            }
            if self
                .enum_values
                .insert(value.clone(), next)
                .is_some_and(|other| other != next)
            {
                return Err(self.error(
                    pos,
                    format!("{value} is a different number in another enumeration"),
                ));
            }
            list.push((value.clone(), next));
            next += 1;
        }
        self.types
            .insert(name.to_owned(), Type::Enum(self.code.enums.len()));
        self.code.enums.push(list);
        Ok(())
    }

    fn declare_type(&mut self, decl: &TypeDecl) -> Result<Type, Error> {
        match decl {
            TypeDecl::Struct { name, fields, .. } => {
                let index = self.code.structs.len();
                self.code.structs.push(Struct { fields: Vec::new() });
                self.types.insert(name.clone(), Type::Struct(index));
                let mut vars: Vec<Var> = Vec::new();
                for field in fields {
                    if vars.iter().any(|var| var.name == field.name) {
                        return Err(
                            self.error(field.pos, format!("{} is declared twice", field.label))
                        );
                    }
                    if field.at.is_some() {
                        return Err(self.error(
                            field.pos,
                            "a member of a structure has no address of its own",
                        ));
                    }
                    vars.push(self.variable(field, VarClass::Local, false)?);
                }
                self.code.structs[index].fields = vars;
                Ok(Type::Struct(index))
            }
            TypeDecl::Alias { name, ty, .. } => {
                let ty = self.resolve_type(ty)?;
                self.types.insert(name.clone(), ty.clone());
                Ok(ty)
            }
            TypeDecl::Enum { pos, .. } => {
                Err(self.error(*pos, "this enumeration is already declared"))
            }
        }
    }

    fn named_type(&mut self, name: &str, pos: Pos) -> Result<Type, Error> {
        if let Some(ty) = Type::elementary(name) {
            return Ok(ty);
        }
        if let Some(ty) = self.types.get(name) {
            return Ok(ty.clone());
        }
        if let Some((decl, file)) = self.pending.remove(name) {
            // A type sees no program's variables, and its errors are its own file's.
            let file = std::mem::replace(&mut self.file, file.to_owned());
            let current = self.current.take();
            let result = self.declare_type(decl);
            self.file = file;
            self.current = current;
            return result;
        }
        if let Some(&index) = self.pou_index.get(name) {
            return match self.code.pous[index].kind {
                PouKind::FunctionBlock => Ok(Type::Fb(index)),
                _ => Err(self.error(
                    pos,
                    format!("{name} is not a type: only a function block makes a variable"),
                )),
            };
        }
        if let Some(kind) = StdFb::lookup(name) {
            return Ok(Type::StdFb(kind));
        }
        Err(self.error(pos, format!("{name} is not a type")))
    }

    fn resolve_type(&mut self, ty: &TypeRef) -> Result<Type, Error> {
        match ty {
            TypeRef::Named(name, pos) => self.named_type(name, *pos),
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
        }
    }

    fn variable(&mut self, decl: &VarDecl, class: VarClass, constant: bool) -> Result<Var, Error> {
        let ty = self.resolve_type(&decl.ty)?;
        let init = match &decl.init {
            Some(init) => Some(self.init_value(&ty, init, decl.pos)?),
            None => None,
        };
        let ext = match &decl.at {
            Some(direct) => {
                let (id, _) = self
                    .resolver
                    .direct(direct, Some(&ty))
                    .map_err(|message| self.error(decl.pos, format!("{direct}: {message}")))?;
                if let Some(value) = &init {
                    self.code.located.push((id, value.clone()));
                }
                Some(id)
            }
            None => None,
        };
        Ok(Var {
            name: decl.name.clone(),
            label: decl.label.clone(),
            ty,
            class,
            constant,
            init,
            ext,
            retain: false,
        })
    }

    fn declare_global(
        &mut self,
        decl: &VarDecl,
        block: &VarBlock,
        overrides: &mut HashMap<String, (Value, bool)>,
    ) -> Result<(), Error> {
        if self.global_index.contains_key(&decl.name) {
            return Err(self.error(decl.pos, format!("{} is declared twice", decl.label)));
        }
        let mut var = self.variable(decl, VarClass::Global, block.constant)?;
        var.retain = block.retain;
        if let Some((value, used)) = overrides.get_mut(&decl.name) {
            *used = true;
            let value = var.ty.coerce(value.clone());
            var.init =
                Some(value.map_err(|message| {
                    self.error(decl.pos, format!("{}: {message}", decl.label))
                })?);
        }
        self.global_index
            .insert(decl.name.clone(), self.code.globals.len() as u32);
        self.code.globals.push(var);
        Ok(())
    }

    /// Declares the variables of a program, function block or function, once.
    fn ensure_pou(&mut self, index: usize, pos: Pos) -> Result<(), Error> {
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
        let result = self.declare_vars(index, ast);
        self.file = file;
        self.current = current;
        result?;
        self.stages[index] = Stage::Done;
        Ok(())
    }

    fn declare_vars(&mut self, index: usize, ast: &ast::Pou) -> Result<(), Error> {
        if let Some(ret) = &ast.ret {
            let ty = self.resolve_type(ret)?;
            let result = Var {
                name: ast.name.clone(),
                label: ast.label.clone(),
                ty,
                class: VarClass::Local,
                constant: false,
                init: None,
                ext: None,
                retain: false,
            };
            self.push_var(index, result, ast.pos)?;
            self.code.pous[index].ret = Some(0);
        }
        for block in &ast.blocks {
            for decl in &block.vars {
                if block.class == VarClass::External {
                    // A global variable declared elsewhere, or something of the host's.
                    if !self.global_index.contains_key(&decl.name)
                        && self.external(&decl.name).is_none()
                    {
                        return Err(self.error(
                            decl.pos,
                            format!(
                                "VAR_EXTERNAL {}: there is no such global variable",
                                decl.label
                            ),
                        ));
                    }
                    continue;
                }
                let mut var = self.variable(decl, block.class, block.constant)?;
                var.retain = block.retain;
                self.push_var(index, var, decl.pos)?;
            }
        }
        Ok(())
    }

    fn push_var(&mut self, index: usize, var: Var, pos: Pos) -> Result<(), Error> {
        let pou = &mut self.code.pous[index];
        let slot = pou.vars.len() as u32;
        if pou.slots.insert(var.name.clone(), slot).is_some() {
            return Err(Error::new(
                &self.file,
                pos,
                format!("{} is declared twice", var.label),
            ));
        }
        match var.class {
            VarClass::Input | VarClass::InOut | VarClass::Output => pou.params.push(slot),
            VarClass::Temp => pou.temps.push(slot),
            _ => {}
        }
        pou.vars.push(var);
        Ok(())
    }

    // ------------------------------------------------------------------------ initial values

    fn const_value(&mut self, expr: &Expr) -> Result<Value, Error> {
        let (ir, _) = self.expr(expr)?;
        fold(&ir).ok_or_else(|| self.error(expr.pos(), "this must be a constant"))
    }

    /// `value` of the enumeration `name`.
    fn enum_value(&self, name: &str, value: &str, pos: Pos) -> Result<(Ir, Option<Type>), Error> {
        let Some(Type::Enum(index)) = self.types.get(name) else {
            return Err(self.error(pos, format!("{name} is not an enumeration")));
        };
        match self.code.enums[*index]
            .iter()
            .find(|(known, _)| known == value)
        {
            Some((_, number)) => Ok((Ir::Const(Value::Int(*number)), Some(Type::Enum(*index)))),
            None => Err(self.error(pos, format!("{name} has no value {value}"))),
        }
    }

    fn const_int(&mut self, expr: &Expr) -> Result<i64, Error> {
        match self.const_value(expr)? {
            Value::Int(n) => Ok(n),
            other => Err(self.error(
                expr.pos(),
                format!("this must be an integer, not {}", other.kind()),
            )),
        }
    }

    /// The value a variable of this type has before anything is stored in it.
    fn default_value(&mut self, ty: &Type, depth: u32, pos: Pos) -> Result<Value, Error> {
        if depth > 32 {
            return Err(self.error(pos, "this type contains itself"));
        }
        Ok(match ty {
            Type::Enum(index) => Value::Int(
                self.code.enums[*index]
                    .first()
                    .map_or(0, |(_, number)| *number),
            ),
            Type::Array { len, elem, .. } => {
                Value::Array(vec![self.default_value(elem, depth + 1, pos)?; *len])
            }
            Type::Struct(index) => {
                let fields = self.code.structs[*index].fields.clone();
                let mut members = Vec::with_capacity(fields.len());
                for field in &fields {
                    members.push(match &field.init {
                        Some(value) => value.clone(),
                        None => self.default_value(&field.ty, depth + 1, pos)?,
                    });
                }
                Value::Record(members)
            }
            Type::Fb(index) => Value::Record(self.frame(*index, depth + 1, pos)?),
            Type::StdFb(kind) => {
                Value::Record(kind.fields().iter().map(|field| field.ty.zero()).collect())
            }
            elementary => elementary.zero(),
        })
    }

    /// The variables of a program, function block or function before its first call.
    fn frame(&mut self, index: usize, depth: u32, pos: Pos) -> Result<Vec<Value>, Error> {
        self.ensure_pou(index, pos)?;
        if self.building.contains(&index) {
            return Err(self.error(
                pos,
                format!("{} contains itself", self.code.pous[index].label),
            ));
        }
        self.building.push(index);
        let vars = self.code.pous[index].vars.clone();
        let mut frame = Vec::with_capacity(vars.len());
        for var in &vars {
            frame.push(match &var.init {
                Some(value) => value.clone(),
                None => self.default_value(&var.ty, depth, pos)?,
            });
        }
        self.building.pop();
        Ok(frame)
    }

    /// The member `name` of a structure or a function block: its place among the members, and
    /// its type.
    fn member(&mut self, ty: &Type, name: &str, pos: Pos) -> Result<Option<(usize, Type)>, Error> {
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
            Type::StdFb(kind) => {
                let fields = kind.fields();
                fields
                    .iter()
                    .position(|field| field.name == name)
                    .map(|at| (at, fields[at].ty.clone()))
            }
            _ => None,
        })
    }

    fn init_value(&mut self, ty: &Type, init: &Init, pos: Pos) -> Result<Value, Error> {
        match init {
            Init::Value(expr) => {
                let value = self.const_value(expr)?;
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
                        format!("[ ] is the initial value of an array, not of {}", ty.name()),
                    ));
                }
                let total: usize = dims.iter().product();
                let mut flat = Vec::new();
                self.init_items(elem, items, &mut flat, total, pos)?;
                let default = self.default_value(elem, 0, pos)?;
                flat.resize(total, default);
                for len in dims[1..].iter().rev() {
                    flat = flat
                        .chunks(*len)
                        .map(|row| Value::Array(row.to_vec()))
                        .collect();
                }
                Ok(Value::Array(flat))
            }
            Init::Struct(fields) => {
                let Value::Record(mut members) = self.default_value(ty, 0, pos)? else {
                    return Err(self.error(
                        pos,
                        format!(
                            "(name := value) is the initial value of a structure, not of {}",
                            ty.name()
                        ),
                    ));
                };
                for (name, init, at) in fields {
                    let Some((index, member)) = self.member(ty, name, *at)? else {
                        return Err(self.error(*at, format!("there is no {name} in it")));
                    };
                    members[index] = self.init_value(&member, init, *at)?;
                }
                Ok(Value::Record(members))
            }
        }
    }

    fn init_items(
        &mut self,
        elem: &Type,
        items: &[ArrayInit],
        flat: &mut Vec<Value>,
        room: usize,
        pos: Pos,
    ) -> Result<(), Error> {
        for item in items {
            match item {
                // Rows of a table written as arrays in an array.
                ArrayInit::One(Init::Array(row)) => self.init_items(elem, row, flat, room, pos)?,
                ArrayInit::One(init) => flat.push(self.init_value(elem, init, pos)?),
                ArrayInit::Repeat(count, group) => {
                    let count = self.const_int(count)?;
                    let mut once = Vec::new();
                    if group.is_empty() {
                        once.push(self.default_value(elem, 0, pos)?);
                    } else {
                        self.init_items(elem, group, &mut once, room, pos)?;
                    }
                    for _ in 0..count.max(0) {
                        flat.extend(once.iter().cloned());
                        if flat.len() > room {
                            break;
                        }
                    }
                }
            }
            if flat.len() > room {
                return Err(self.error(pos, format!("more than the {room} values the array holds")));
            }
        }
        Ok(())
    }

    // ---------------------------------------------------------------------------- expressions

    fn external(&mut self, name: &str) -> Option<(u32, Type)> {
        if let Some(known) = self.externals.get(name) {
            return known.clone();
        }
        let found = self.resolver.name(name);
        self.externals.insert(name.to_owned(), found.clone());
        found
    }

    /// What a name is: a variable of the program being compiled, a global one, or the host's.
    fn lookup(&mut self, name: &str) -> Option<Binding> {
        let binding = |var: &Var, base: Base| Binding {
            base: var.ext.map_or(base, Base::Ext),
            ty: var.ty.clone(),
            constant: var.constant,
            value: (var.constant && var.ext.is_none() && var.ty.is_elementary())
                .then(|| var.init.clone().unwrap_or_else(|| var.ty.zero())),
        };
        if let Some(current) = self.current {
            let pou = &self.code.pous[current];
            if let Some(&slot) = pou.slots.get(name) {
                return Some(binding(&pou.vars[slot as usize], Base::Local(slot)));
            }
        }
        if let Some(&slot) = self.global_index.get(name) {
            return Some(binding(
                &self.code.globals[slot as usize],
                Base::Global(slot),
            ));
        }
        let (id, ty) = self.external(name)?;
        Some(Binding {
            base: Base::Ext(id),
            ty,
            constant: false,
            value: None,
        })
    }

    /// Where an expression that names a variable lives, and whether it is a constant.
    fn place(&mut self, expr: &Expr) -> Result<(Place, bool), Error> {
        match expr {
            Expr::Name(name, pos) => match self.lookup(name) {
                Some(found) => Ok((
                    Place {
                        base: found.base,
                        steps: Vec::new(),
                        bit: None,
                        ty: found.ty,
                        pos: *pos,
                    },
                    found.constant,
                )),
                None => Err(self.error(*pos, format!("{name} is not declared"))),
            },
            Expr::Direct(direct, pos) => {
                let (id, ty) = self
                    .resolver
                    .direct(direct, None)
                    .map_err(|message| self.error(*pos, format!("{direct}: {message}")))?;
                Ok((
                    Place {
                        base: Base::Ext(id),
                        steps: Vec::new(),
                        bit: None,
                        ty,
                        pos: *pos,
                    },
                    false,
                ))
            }
            Expr::Member(base, field, pos) => {
                // A name of the host's with a dot in it, such as MOTOR.SPEED.
                if let Expr::Name(name, _) = &**base
                    && self.lookup(name).is_none()
                    && let Some(found) = self.lookup(&format!("{name}.{field}"))
                {
                    return Ok((
                        Place {
                            base: found.base,
                            steps: Vec::new(),
                            bit: None,
                            ty: found.ty,
                            pos: *pos,
                        },
                        false,
                    ));
                }
                let (mut place, constant) = self.place(base)?;
                let member = if place.bit.is_some() {
                    None
                } else {
                    self.member(&place.ty, field, *pos)?
                };
                let Some((index, ty)) = member else {
                    return Err(self.error(*pos, format!("there is no {field} in it")));
                };
                place.steps.push(Step::Field(index as u32));
                place.ty = ty;
                place.pos = *pos;
                Ok((place, constant))
            }
            Expr::Bit(base, bit, pos) => {
                let (mut place, constant) = self.place(base)?;
                match place.ty {
                    Type::Int { bits, .. } if *bit < bits && place.bit.is_none() => {
                        place.bit = Some(*bit);
                        place.pos = *pos;
                        Ok((place, constant))
                    }
                    _ => Err(self.error(
                        *pos,
                        format!("{} has no bit {bit}", place.value_type().name()),
                    )),
                }
            }
            Expr::Index(base, indices, pos) => {
                let (mut place, constant) = self.place(base)?;
                for index in indices {
                    let Type::Array { low, len, elem } = place.ty.clone() else {
                        return Err(self.error(
                            *pos,
                            format!("{} has no elements", place.value_type().name()),
                        ));
                    };
                    if place.bit.is_some() {
                        return Err(self.error(*pos, "a bit has no elements"));
                    }
                    let (index, _) = self.expr(index)?;
                    place.steps.push(Step::Index { low, len, index });
                    place.ty = *elem;
                }
                place.pos = *pos;
                Ok((place, constant))
            }
            other => Err(self.error(other.pos(), "this is not a variable")),
        }
    }

    /// A place that may be assigned.
    fn target(&mut self, expr: &Expr) -> Result<Place, Error> {
        let (place, constant) = self.place(expr)?;
        if constant {
            return Err(self.error(expr.pos(), "a constant cannot be changed"));
        }
        Ok(place)
    }

    /// An expression compiled, and its type as far as the program tells.
    fn expr(&mut self, expr: &Expr) -> Result<(Ir, Option<Type>), Error> {
        match expr {
            Expr::Lit(value, _) => {
                let ty = match value {
                    Value::Bool(_) => Some(Type::Bool),
                    Value::Real(_) => Some(Type::LReal),
                    Value::Time(_) => Some(Type::Time),
                    Value::Date(_) => Some(Type::Date),
                    Value::Tod(_) => Some(Type::Tod),
                    Value::Dt(_) => Some(Type::Dt),
                    Value::Str(_) => Some(Type::Str),
                    _ => None,
                };
                Ok((Ir::Const(value.clone()), ty))
            }
            Expr::Name(name, pos) => {
                if let Some(found) = self.lookup(name) {
                    let ty = found.ty.clone();
                    let ir = match found.value {
                        Some(value) => Ir::Const(value),
                        None => Ir::Load(Box::new(Place {
                            base: found.base,
                            steps: Vec::new(),
                            bit: None,
                            ty: found.ty,
                            pos: *pos,
                        })),
                    };
                    return Ok((ir, Some(ty)));
                }
                match self.enum_values.get(name) {
                    Some(number) => Ok((Ir::Const(Value::Int(*number)), None)),
                    None => Err(self.error(*pos, format!("{name} is not declared"))),
                }
            }
            Expr::Member(base, value, pos)
                if matches!(&**base, Expr::Name(name, _)
                    if matches!(self.types.get(name), Some(Type::Enum(_))) && self.lookup(name).is_none()) =>
            {
                // A value named with its enumeration: Mode.RUN
                let Expr::Name(name, _) = &**base else {
                    return Err(self.error(*pos, "not an enumeration"));
                };
                self.enum_value(name, value, *pos)
            }
            Expr::EnumValue(name, value, pos) => self.enum_value(name, value, *pos),
            Expr::Direct(..) | Expr::Member(..) | Expr::Bit(..) | Expr::Index(..) => {
                let (place, _) = self.place(expr)?;
                let ty = place.value_type();
                Ok((Ir::Load(Box::new(place)), Some(ty)))
            }
            Expr::Unary(op, operand, pos) => {
                let (operand, ty) = self.expr(operand)?;
                let width = if *op == UnOp::Not {
                    int_width(&ty)
                } else {
                    None
                };
                let ir = Ir::Unary(*op, Box::new(operand), width, *pos);
                Ok((fold(&ir).map_or(ir, Ir::Const), ty))
            }
            Expr::Binary(op, left, right, pos) => {
                let (left, left_type) = self.expr(left)?;
                let (right, right_type) = self.expr(right)?;
                let ir = Ir::Binary(*op, Box::new(left), Box::new(right), *pos);
                Ok((
                    fold(&ir).map_or(ir, Ir::Const),
                    binary_type(*op, left_type, right_type),
                ))
            }
            Expr::Call(callee, args, pos) => self.call_expr(callee, args, *pos),
        }
    }

    fn call_expr(
        &mut self,
        callee: &Expr,
        args: &[Arg],
        pos: Pos,
    ) -> Result<(Ir, Option<Type>), Error> {
        let no_value = "a function block has no value: call it in a statement of its own, then read its outputs";
        let Expr::Name(name, _) = callee else {
            return Err(self.error(pos, no_value));
        };
        if let Some(&index) = self.pou_index.get(name) {
            if self.code.pous[index].kind != PouKind::Function {
                return Err(self.error(pos, format!("{name} is not a function")));
            }
            let call = self.call(Target::Function(index), None, name, args, pos)?;
            let ty = self.code.pous[index]
                .vars
                .first()
                .map(|result| result.ty.clone());
            return Ok((Ir::Call(Box::new(call)), ty));
        }
        // INT_TO_REAL(x), TO_REAL(x)
        let to = match name.split_once("_TO_") {
            Some((from, to)) if Type::elementary(from).is_some() => Type::elementary(to),
            _ => name.strip_prefix("TO_").and_then(Type::elementary),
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
            let (operand, _) = self.expr(value)?;
            let ir = Ir::Convert(to.clone(), Box::new(operand), pos);
            return Ok((fold(&ir).map_or(ir, Ir::Const), Some(to)));
        }
        if let Some(function) = Builtin::lookup(name) {
            return self.builtin_call(function, name, args, pos);
        }
        match self.lookup(name) {
            Some(found) if matches!(found.ty, Type::Fb(_) | Type::StdFb(_)) => {
                Err(self.error(pos, no_value))
            }
            _ => Err(self.error(pos, format!("{name} is not a function"))),
        }
    }

    fn builtin_call(
        &mut self,
        function: Builtin,
        name: &str,
        args: &[Arg],
        pos: Pos,
    ) -> Result<(Ir, Option<Type>), Error> {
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
                    en = Some(self.expr(value)?.0);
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
        let mut irs = Vec::with_capacity(ordered.len());
        let mut types = Vec::with_capacity(ordered.len());
        for (_, value) in ordered {
            let (ir, ty) = self.expr(value)?;
            irs.push(ir);
            types.push(ty);
        }
        use Builtin::*;
        let first = types.first().cloned().flatten();
        let ty = match function {
            Gt | Ge | Eq | Le | Lt | Ne | EmuLog => Some(Type::Bool),
            Len | Find => Some(Type::INT),
            Concat | Left | Right | Mid | Insert | Delete | Replace => Some(Type::Str),
            ConcatDate => Some(Type::Date),
            ConcatTod => Some(Type::Tod),
            ConcatDateTod | ConcatDt => Some(Type::Dt),
            DayOfWeek => Some(Type::INT),
            SplitDate | SplitTod | SplitDt => None,
            // BCD_TO_INT, WORD_BCD_TO_UINT: the type after _TO_.
            FromBcd => name
                .rsplit_once("_TO_")
                .and_then(|(_, to)| Type::elementary(to)),
            // INT_TO_BCD_WORD; INT_TO_BCD, the bits of its argument's width.
            ToBcd => name
                .split_once("_TO_BCD_")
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
            Sqrt | Ln | Log | Exp | Sin | Cos | Tan | Asin | Acos | Atan | Atan2 | Expt | EmuDt
            | EmuRandom | EmuIdle => Some(Type::LReal),
            EmuTime => Some(Type::Time),
            Abs | Move | Not | Shl | Shr | Rol | Ror => first.clone(),
            Limit | Sel | Mux => types.get(1).cloned().flatten(),
            Min | Max | Add | Mul | Sub | Div | Mod | And | Or | Xor => {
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
        let pure = en.is_none() && eno.is_none() && outs.is_empty();
        let ir = Ir::Builtin(Box::new(BuiltinCall {
            function,
            args: irs,
            width: int_width(&first),
            en,
            eno,
            outs,
            pos,
        }));
        Ok((
            if pure {
                fold(&ir).map_or(ir, Ir::Const)
            } else {
                ir
            },
            ty,
        ))
    }

    /// A call of a function or a function block: each argument to the parameter it is for.
    fn call(
        &mut self,
        target: Target,
        instance: Option<Place>,
        name: &str,
        args: &[Arg],
        pos: Pos,
    ) -> Result<Call, Error> {
        let (params, vars): (Vec<u32>, Vec<(String, VarClass, Type)>) = match target {
            Target::Function(index) | Target::Block(index) => {
                self.ensure_pou(index, pos)?;
                let pou = &self.code.pous[index];
                let vars = pou
                    .vars
                    .iter()
                    .map(|var| (var.name.clone(), var.class, var.ty.clone()));
                (pou.params.clone(), vars.collect())
            }
            Target::Std(kind) => {
                let fields = kind.fields();
                let params = (0..fields.len()).filter(|at| fields[*at].class != VarClass::Local);
                (
                    params.map(|at| at as u32).collect(),
                    fields
                        .iter()
                        .map(|field| (field.name.to_owned(), field.class, field.ty.clone()))
                        .collect(),
                )
            }
        };
        let mut call = Call {
            target,
            instance,
            inputs: Vec::new(),
            in_outs: Vec::new(),
            outputs: Vec::new(),
            en: None,
            eno: None,
            pos,
        };
        let mut next = 0;
        for arg in args {
            let slot = match &arg.name {
                None => {
                    let Some(&slot) = params.get(next) else {
                        return Err(
                            self.error(arg.pos, format!("{name} takes {} arguments", params.len()))
                        );
                    };
                    next += 1;
                    slot
                }
                Some(parameter) => match vars.iter().position(|(known, ..)| known == parameter) {
                    Some(slot) => slot as u32,
                    // Every block has EN and ENO, declared or not.
                    None if parameter == "EN" && !arg.output => {
                        if let Some(value) = &arg.value {
                            call.en = Some(self.expr(value)?.0);
                        }
                        continue;
                    }
                    None if parameter == "ENO" && arg.output => {
                        if let Some(value) = &arg.value {
                            call.eno = Some(self.target(value)?);
                        }
                        continue;
                    }
                    None => {
                        return Err(
                            self.error(arg.pos, format!("{name} has no parameter {parameter}"))
                        );
                    }
                },
            };
            let (parameter, class, ty) = &vars[slot as usize];
            let output = arg.output || (arg.name.is_none() && *class == VarClass::Output);
            // A value of the wrong type is refused here rather than when the program runs: a
            // local instance that hides a global of the same name, `gain(K := GAIN)`, is
            // the usual case.
            let mismatch = |from: &Type, to: &Type| {
                format!(
                    "{parameter}: {} does not go into {}",
                    from.name(),
                    to.name()
                )
            };
            match &arg.value {
                None => {}
                Some(value) if output => {
                    let place = self.target(value)?;
                    if !assignable(&place.value_type(), ty) {
                        return Err(self.error(arg.pos, mismatch(ty, &place.value_type())));
                    }
                    call.outputs.push((slot, place));
                }
                Some(value) if *class == VarClass::InOut => {
                    call.in_outs.push((slot, self.target(value)?))
                }
                Some(value) => {
                    let (ir, from) = self.expr(value)?;
                    if let Some(from) = &from
                        && !assignable(ty, from)
                    {
                        return Err(self.error(arg.pos, mismatch(from, ty)));
                    }
                    call.inputs.push((slot, ir));
                }
            }
        }
        Ok(call)
    }

    // ----------------------------------------------------------------------------- statements

    fn stmts(&mut self, list: &[ast::Stmt]) -> Result<Vec<Stmt>, Error> {
        list.iter().map(|stmt| self.stmt(stmt)).collect()
    }

    fn stmt(&mut self, stmt: &ast::Stmt) -> Result<Stmt, Error> {
        Ok(match stmt {
            ast::Stmt::Assign(target, value, pos) => {
                let place = self.target(target)?;
                let (ir, ty) = self.expr(value)?;
                if let Some(ty) = &ty
                    && !assignable(&place.value_type(), ty)
                {
                    return Err(self.error(
                        *pos,
                        format!(
                            "{} does not go into {}",
                            ty.name(),
                            place.value_type().name()
                        ),
                    ));
                }
                Stmt::Assign(place, ir)
            }
            ast::Stmt::Call(call, pos) => {
                let Expr::Call(callee, args, _) = call else {
                    return Err(self.error(*pos, "this is not a call"));
                };
                let instance = match &**callee {
                    Expr::Name(name, _) => self
                        .lookup(name)
                        .is_some_and(|found| matches!(found.ty, Type::Fb(_) | Type::StdFb(_))),
                    Expr::Member(..) | Expr::Index(..) => true,
                    _ => false,
                };
                if !instance {
                    return Ok(Stmt::Eval(self.call_expr(callee, args, *pos)?.0));
                }
                let (place, _) = self.place(callee)?;
                let target = match &place.ty {
                    Type::Fb(index) => Target::Block(*index),
                    Type::StdFb(kind) => Target::Std(*kind),
                    other => {
                        return Err(self.error(*pos, format!("{} cannot be called", other.name())));
                    }
                };
                Stmt::Invoke(self.call(target, Some(place), "the function block", args, *pos)?)
            }
            ast::Stmt::If(arms, otherwise) => {
                let mut compiled = Vec::with_capacity(arms.len());
                for (condition, body) in arms {
                    compiled.push((self.expr(condition)?.0, self.stmts(body)?));
                }
                Stmt::If(compiled, self.stmts(otherwise)?)
            }
            ast::Stmt::Case(selector, arms, otherwise, pos) => {
                let selector = self.expr(selector)?.0;
                let mut compiled = Vec::with_capacity(arms.len());
                for (labels, body) in arms {
                    let mut ranges = Vec::with_capacity(labels.len());
                    for label in labels {
                        ranges.push(match label {
                            CaseLabel::One(value) => {
                                let value = self.const_int(value)?;
                                (value, value)
                            }
                            CaseLabel::Range(low, high) => {
                                (self.const_int(low)?, self.const_int(high)?)
                            }
                        });
                    }
                    compiled.push((ranges, self.stmts(body)?));
                }
                Stmt::Case(selector, compiled, self.stmts(otherwise)?, *pos)
            }
            ast::Stmt::For {
                var,
                from,
                to,
                by,
                body,
                pos,
            } => {
                let var = self.target(var)?;
                if !matches!(var.value_type(), Type::Int { .. }) {
                    return Err(self.error(*pos, "FOR counts with an integer variable"));
                }
                let by = match by {
                    Some(by) => Some(self.expr(by)?.0),
                    None => None,
                };
                Stmt::For {
                    var,
                    from: self.expr(from)?.0,
                    to: self.expr(to)?.0,
                    by,
                    body: self.stmts(body)?,
                    pos: *pos,
                }
            }
            ast::Stmt::While(condition, body, pos) => {
                Stmt::While(self.expr(condition)?.0, self.stmts(body)?, *pos)
            }
            ast::Stmt::Repeat(body, condition, pos) => {
                Stmt::Repeat(self.stmts(body)?, self.expr(condition)?.0, *pos)
            }
            ast::Stmt::Exit(_) => Stmt::Exit,
            ast::Stmt::Continue(_) => Stmt::Continue,
            ast::Stmt::Return(_) => Stmt::Return,
        })
    }
}

// ------------------------------------------------------------------------------------------
// Running
// ------------------------------------------------------------------------------------------

/// What stopped a program.
struct Fault {
    pos: Pos,
    message: String,
    file: Option<String>,
}

impl Fault {
    fn new(pos: Pos, message: impl Into<String>) -> Fault {
        Fault {
            pos,
            message: message.into(),
            file: None,
        }
    }

    fn missing(pos: Pos) -> Fault {
        Fault::new(
            pos,
            "this variable is not there: a function block called from inside itself?",
        )
    }
}

enum Flow {
    Next,
    Exit,
    Continue,
    Return,
}

fn walk<'v>(mut value: &'v Value, path: &[usize]) -> Option<&'v Value> {
    for &index in path {
        value = match value {
            Value::Array(items) | Value::Record(items) => items.get(index)?,
            _ => return None,
        };
    }
    Some(value)
}

fn walk_mut<'v>(value: &'v mut Value, path: &[usize]) -> Option<&'v mut Value> {
    let mut value = value;
    for &index in path {
        value = match value {
            Value::Array(items) | Value::Record(items) => items.get_mut(index)?,
            _ => return None,
        };
    }
    Some(value)
}

/// The variable a place leads to, among the program's own or the global ones.
fn cell<'v>(
    globals: &'v mut [Value],
    frame: &'v mut [Value],
    base: Base,
    path: &[usize],
) -> Option<&'v mut Value> {
    let root = match base {
        Base::Local(slot) => frame.get_mut(slot as usize)?,
        Base::Global(slot) => globals.get_mut(slot as usize)?,
        Base::Ext(_) => return None,
    };
    walk_mut(root, path)
}

/// A number from 0 up to 1, and the generator's next state.
fn random(state: &mut u64) -> f64 {
    let mut x = *state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
}

/// The instructions of a scan, counted as a controller's data sheet counts them: each load,
/// store, operation, call and jump of the program, by what it works on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Instructions {
    /// On bits: loads and stores of `BOOL` values, logic on them, conditional jumps.
    pub bit: u64,
    /// On words: loads and stores of other values, integer arithmetic and comparisons, calls,
    /// the steps of loops.
    pub word: u64,
    /// In floating point: arithmetic, comparisons and conversions of `REAL` and `LREAL` values.
    pub float: u64,
}

impl Instructions {
    /// A load or a store of `value`: a move of a bit or of a word, whatever the word holds.
    fn moved(&mut self, value: &Value) {
        match value {
            Value::Bool(_) => self.bit += 1,
            _ => self.word += 1,
        }
    }

    /// An operation on `value`.
    fn worked(&mut self, value: &Value) {
        match value {
            Value::Bool(_) => self.bit += 1,
            Value::Real(_) => self.float += 1,
            _ => self.word += 1,
        }
    }

    /// All of them.
    pub fn total(&self) -> u64 {
        self.bit + self.word + self.float
    }
}

struct Exec<'a> {
    code: &'a Code,
    globals: &'a mut Vec<Value>,
    host: &'a mut dyn Host,
    rng: &'a mut u64,
    /// The time of this scan: it stands still while the scan runs.
    now_ms: i64,
    /// The seconds since the program's previous scan.
    dt: f64,
    budget: u64,
    depth: u32,
    count: &'a mut Instructions,
}

impl Exec<'_> {
    fn tick(&mut self, pos: Pos) -> Result<(), Fault> {
        if self.budget == 0 {
            return Err(Fault::new(
                pos,
                "the scan does not end: a loop that never stops?",
            ));
        }
        self.budget -= 1;
        Ok(())
    }

    fn path(&mut self, place: &Place, frame: &mut [Value]) -> Result<Vec<usize>, Fault> {
        let mut path = Vec::with_capacity(place.steps.len());
        for step in &place.steps {
            match step {
                Step::Field(index) => path.push(*index as usize),
                Step::Index { low, len, index } => {
                    let Some(index) = self.eval(index, frame)?.as_i64() else {
                        return Err(Fault::new(place.pos, "an index is an integer"));
                    };
                    let offset = index.wrapping_sub(*low);
                    if offset < 0 || offset >= *len as i64 {
                        let last = low + *len as i64 - 1;
                        return Err(Fault::new(
                            place.pos,
                            format!("index {index} is outside {low}..{last}"),
                        ));
                    }
                    path.push(offset as usize);
                }
            }
        }
        Ok(path)
    }

    /// What is at a place, a whole integer even when the place is one of its bits.
    fn peek(&mut self, place: &Place, path: &[usize], frame: &[Value]) -> Result<Value, Fault> {
        let found = match place.base {
            Base::Ext(id) => {
                let value = self.host.load(id, path);
                return place
                    .ty
                    .coerce(value)
                    .map_err(|message| Fault::new(place.pos, message));
            }
            Base::Local(slot) => frame.get(slot as usize).and_then(|root| walk(root, path)),
            Base::Global(slot) => self
                .globals
                .get(slot as usize)
                .and_then(|root| walk(root, path)),
        };
        found.cloned().ok_or_else(|| Fault::missing(place.pos))
    }

    fn load(&mut self, place: &Place, frame: &mut [Value]) -> Result<Value, Fault> {
        let path = self.path(place, frame)?;
        let value = self.peek(place, &path, frame)?;
        self.count.moved(&value);
        match (place.bit, value) {
            (None, value) => Ok(value),
            (Some(bit), Value::Int(word)) => Ok(Value::Bool(word >> bit & 1 == 1)),
            (Some(_), other) => Err(Fault::new(
                place.pos,
                format!("{} has no bits", other.kind()),
            )),
        }
    }

    fn store(&mut self, place: &Place, value: Value, frame: &mut [Value]) -> Result<(), Fault> {
        let path = self.path(place, frame)?;
        let value = match place.bit {
            None => value,
            Some(bit) => {
                let Some(on) = value.as_bool() else {
                    return Err(Fault::new(
                        place.pos,
                        format!("{} does not go into a bit", value.kind()),
                    ));
                };
                let word = self.peek(place, &path, frame)?.as_i64().unwrap_or(0);
                Value::Int(if on {
                    word | 1 << bit
                } else {
                    word & !(1 << bit)
                })
            }
        };
        let value = place
            .ty
            .coerce(value)
            .map_err(|message| Fault::new(place.pos, message))?;
        self.count.moved(&value);
        match place.base {
            Base::Ext(id) => self.host.store(id, &path, value),
            base => {
                *cell(self.globals, frame, base, &path)
                    .ok_or_else(|| Fault::missing(place.pos))? = value;
            }
        }
        Ok(())
    }

    fn truth(&mut self, ir: &Ir, frame: &mut [Value], pos: Pos) -> Result<bool, Fault> {
        let value = self.eval(ir, frame)?;
        value
            .as_bool()
            .ok_or_else(|| Fault::new(pos, format!("a condition is a BOOL, not {}", value.kind())))
    }

    fn eval(&mut self, ir: &Ir, frame: &mut [Value]) -> Result<Value, Fault> {
        match ir {
            Ir::Const(value) => Ok(value.clone()),
            Ir::Load(place) => self.load(place, frame),
            Ir::Unary(op, operand, width, pos) => {
                let operand = self.eval(operand, frame)?;
                self.count.worked(&operand);
                value::unary(*op, operand, *width).map_err(|message| Fault::new(*pos, message))
            }
            Ir::Binary(op, left, right, pos) => {
                let left = self.eval(left, frame)?;
                self.count.worked(&left);
                // What the left side settles, the right side is not asked.
                match (op, &left) {
                    (BinOp::And, Value::Bool(false)) => return Ok(Value::Bool(false)),
                    (BinOp::Or, Value::Bool(true)) => return Ok(Value::Bool(true)),
                    _ => {}
                }
                let right = self.eval(right, frame)?;
                if matches!(right, Value::Real(_))
                    && !matches!(left, Value::Real(_) | Value::Bool(_))
                {
                    // Integer and floating point meet in floating point.
                    self.count.word = self.count.word.saturating_sub(1);
                    self.count.float += 1;
                }
                value::binary(*op, left, right).map_err(|message| Fault::new(*pos, message))
            }
            Ir::Convert(to, operand, pos) => {
                let operand = self.eval(operand, frame)?;
                match (to, &operand) {
                    (Type::Real | Type::LReal, _) | (_, Value::Real(_)) => self.count.float += 1,
                    _ => self.count.word += 1,
                }
                value::convert(to, operand).map_err(|message| Fault::new(*pos, message))
            }
            Ir::Builtin(call) => self.builtin(call, frame),
            Ir::Call(call) => Ok(self.call(call, frame)?.unwrap_or_default()),
        }
    }

    /// `EN` and `ENO` of a call: whether the call is to run.
    fn enabled(
        &mut self,
        en: &Option<Ir>,
        eno: &Option<Place>,
        pos: Pos,
        frame: &mut [Value],
    ) -> Result<bool, Fault> {
        let enabled = match en {
            Some(en) => self.truth(en, frame, pos)?,
            None => true,
        };
        if let Some(eno) = eno {
            self.store(eno, Value::Bool(enabled), frame)?;
        }
        Ok(enabled)
    }

    fn builtin(&mut self, call: &BuiltinCall, frame: &mut [Value]) -> Result<Value, Fault> {
        if !self.enabled(&call.en, &call.eno, call.pos, frame)? {
            return Ok(Value::Int(0));
        }
        let mut args = Vec::with_capacity(call.args.len());
        for arg in &call.args {
            args.push(self.eval(arg, frame)?);
        }
        let result = self.builtin_value(call, &args)?;
        self.count.worked(&result);
        if let Value::Array(parts) = &result {
            for (part, place) in &call.outs {
                self.store(place, parts[*part].clone(), frame)?;
            }
        }
        Ok(result)
    }

    fn builtin_value(&mut self, call: &BuiltinCall, args: &[Value]) -> Result<Value, Fault> {
        Ok(match call.function {
            Builtin::EmuDt => Value::Real(self.dt),
            Builtin::EmuTime => Value::Time(self.now_ms),
            Builtin::EmuUnix => Value::Int(self.host.unix_ms().div_euclid(1000)),
            Builtin::EmuRandom => Value::Real(random(self.rng)),
            Builtin::EmuIdle => Value::Real(self.host.idle()),
            Builtin::EmuLog => {
                let text: Vec<String> = args.iter().map(Value::to_string).collect();
                self.host.log(&text.join(" "));
                Value::Bool(true)
            }
            function => builtins::pure(function, args, call.width)
                .map_err(|message| Fault::new(call.pos, message))?,
        })
    }

    /// Calls a function or a function block: arguments in, the body, outputs out. A function
    /// block's variables are taken out of where they live for the call, and put back after it.
    fn call(&mut self, call: &Call, frame: &mut [Value]) -> Result<Option<Value>, Fault> {
        if !self.enabled(&call.en, &call.eno, call.pos, frame)? {
            return Ok(None);
        }
        let mut arguments = Vec::with_capacity(call.inputs.len() + call.in_outs.len());
        for (slot, ir) in &call.inputs {
            arguments.push((*slot, self.eval(ir, frame)?));
        }
        for (slot, place) in &call.in_outs {
            arguments.push((*slot, self.load(place, frame)?));
        }
        // The call, and each argument stored in the callee.
        self.count.word += 1;
        for (_, value) in &arguments {
            self.count.moved(value);
        }
        let home = match &call.instance {
            Some(place) => Some((place.base, self.path(place, frame)?)),
            None => None,
        };
        let code = self.code;
        let mut vars = match (&call.target, &home) {
            (Target::Function(index), _) => code.pous[*index].frame.clone(),
            (_, Some((base, path))) => {
                let slot = cell(self.globals, frame, *base, path)
                    .ok_or_else(|| Fault::missing(call.pos))?;
                match std::mem::take(slot) {
                    Value::Record(vars) => vars,
                    other => {
                        *slot = other;
                        return Err(Fault::missing(call.pos));
                    }
                }
            }
            (_, None) => return Err(Fault::missing(call.pos)),
        };
        let result = self.run_callee(call, &mut vars, arguments);
        let outputs: Vec<Value> = call
            .outputs
            .iter()
            .chain(&call.in_outs)
            .map(|(slot, _)| vars.get(*slot as usize).cloned().unwrap_or_default())
            .collect();
        let returned = match call.target {
            Target::Function(index) => code.pous[index]
                .ret
                .and_then(|slot| vars.get(slot as usize).cloned()),
            _ => None,
        };
        if let Some((base, path)) = &home
            && let Some(slot) = cell(self.globals, frame, *base, path)
        {
            *slot = Value::Record(vars);
        }
        result?;
        for ((_, place), value) in call.outputs.iter().chain(&call.in_outs).zip(outputs) {
            // Loaded from the callee, then stored where the caller wants it.
            self.count.moved(&value);
            self.store(place, value, frame)?;
        }
        Ok(returned)
    }

    fn run_callee(
        &mut self,
        call: &Call,
        vars: &mut [Value],
        arguments: Vec<(u32, Value)>,
    ) -> Result<(), Fault> {
        let code = self.code;
        let bad = |name: &str, message: String| Fault::new(call.pos, format!("{name}: {message}"));
        match call.target {
            Target::Function(index) | Target::Block(index) => {
                let pou = &code.pous[index];
                for (slot, value) in arguments {
                    let var = &pou.vars[slot as usize];
                    vars[slot as usize] = var
                        .ty
                        .coerce(value)
                        .map_err(|message| bad(&var.label, message))?;
                }
                self.run_pou(index, vars)
            }
            Target::Std(kind) => {
                let fields = kind.fields();
                for (slot, value) in arguments {
                    let field = &fields[slot as usize];
                    vars[slot as usize] = field
                        .ty
                        .coerce(value)
                        .map_err(|message| bad(field.name, message))?;
                }
                builtins::step(kind, vars, self.now_ms);
                // The body of a timer, a counter, an edge or a flip-flop: a few instructions.
                self.count.word += STD_FB_INSTRUCTIONS;
                Ok(())
            }
        }
    }

    fn run_pou(&mut self, index: usize, frame: &mut [Value]) -> Result<(), Fault> {
        let code = self.code;
        let pou = &code.pous[index];
        if self.depth >= DEPTH_LIMIT {
            return Err(Fault::new(
                pou.pos,
                "calls nest too deep: does a function call itself?",
            ));
        }
        self.tick(pou.pos)?;
        self.depth += 1;
        for &slot in &pou.temps {
            frame[slot as usize] = pou.frame[slot as usize].clone();
        }
        let result = self.block(&pou.body, frame);
        self.depth -= 1;
        match result {
            Ok(_) => Ok(()),
            Err(mut fault) => {
                fault.file.get_or_insert_with(|| pou.file.clone());
                Err(fault)
            }
        }
    }

    fn block(&mut self, stmts: &[Stmt], frame: &mut [Value]) -> Result<Flow, Fault> {
        for stmt in stmts {
            match self.stmt(stmt, frame)? {
                Flow::Next => {}
                other => return Ok(other),
            }
        }
        Ok(Flow::Next)
    }

    fn stmt(&mut self, stmt: &Stmt, frame: &mut [Value]) -> Result<Flow, Fault> {
        match stmt {
            Stmt::Assign(place, ir) => {
                let value = self.eval(ir, frame)?;
                self.store(place, value, frame)?;
            }
            Stmt::Invoke(call) => {
                self.call(call, frame)?;
            }
            Stmt::Eval(ir) => {
                self.eval(ir, frame)?;
            }
            Stmt::If(arms, otherwise) => {
                for (condition, body) in arms {
                    self.count.bit += 1;
                    if self.truth(condition, frame, Pos::default())? {
                        return self.block(body, frame);
                    }
                }
                return self.block(otherwise, frame);
            }
            Stmt::Case(selector, arms, otherwise, pos) => {
                let Some(selector) = self.eval(selector, frame)?.as_i64() else {
                    return Err(Fault::new(*pos, "CASE chooses by an integer"));
                };
                for (labels, body) in arms {
                    self.count.word += 1;
                    if labels
                        .iter()
                        .any(|(low, high)| (*low..=*high).contains(&selector))
                    {
                        return self.block(body, frame);
                    }
                }
                return self.block(otherwise, frame);
            }
            Stmt::For {
                var,
                from,
                to,
                by,
                body,
                pos,
            } => {
                let integer = |value: Value| {
                    value
                        .as_i64()
                        .ok_or_else(|| Fault::new(*pos, "FOR counts with integers"))
                };
                let from = self.eval(from, frame)?;
                let to = integer(self.eval(to, frame)?)?;
                let by = match by {
                    Some(by) => integer(self.eval(by, frame)?)?,
                    None => 1,
                };
                if by == 0 {
                    return Err(Fault::new(*pos, "FOR ... BY 0 never ends"));
                }
                self.store(var, from, frame)?;
                loop {
                    let at = integer(self.load(var, frame)?)?;
                    // The comparison with the end, the jump, the step.
                    self.count.word += 2;
                    self.count.bit += 1;
                    if (by > 0 && at > to) || (by < 0 && at < to) {
                        break;
                    }
                    self.tick(*pos)?;
                    match self.block(body, frame)? {
                        Flow::Exit => break,
                        Flow::Return => return Ok(Flow::Return),
                        Flow::Next | Flow::Continue => {}
                    }
                    let at = integer(self.load(var, frame)?)?;
                    self.store(var, Value::Int(at.wrapping_add(by)), frame)?;
                }
            }
            Stmt::While(condition, body, pos) => {
                while self.truth(condition, frame, *pos)? {
                    self.count.bit += 1;
                    self.tick(*pos)?;
                    match self.block(body, frame)? {
                        Flow::Exit => break,
                        Flow::Return => return Ok(Flow::Return),
                        Flow::Next | Flow::Continue => {}
                    }
                }
            }
            Stmt::Repeat(body, condition, pos) => loop {
                self.count.bit += 1;
                self.tick(*pos)?;
                match self.block(body, frame)? {
                    Flow::Exit => break,
                    Flow::Return => return Ok(Flow::Return),
                    Flow::Next | Flow::Continue => {}
                }
                if self.truth(condition, frame, *pos)? {
                    break;
                }
            },
            Stmt::Exit => return Ok(Flow::Exit),
            Stmt::Continue => return Ok(Flow::Continue),
            Stmt::Return => return Ok(Flow::Return),
        }
        Ok(Flow::Next)
    }
}

// ------------------------------------------------------------------------------------------
// The machine
// ------------------------------------------------------------------------------------------

#[derive(Debug)]
struct Program {
    info: ProgramInfo,
    pou: usize,
    frame: Vec<Value>,
    last_ms: Option<i64>,
    single: Option<Place>,
    /// What `single` was in the scan before.
    was_on: bool,
}

/// Programs ready to run, with their variables.
#[derive(Debug)]
pub struct Machine {
    code: Code,
    globals: Vec<Value>,
    initial: Vec<Value>,
    programs: Vec<Program>,
    rng: u64,
    budget: u64,
    count: Instructions,
}

impl Machine {
    /// Compiles source files into one machine.
    ///
    /// `overrides` replace the initial values of global variables, by name: the way a site
    /// sets a program's parameters without editing it. `resolver` says what the names the
    /// programs do not declare are, and their direct addresses.
    ///
    /// The machine runs the program instances of a `CONFIGURATION`, if the sources have one,
    /// and each `PROGRAM` otherwise.
    pub fn build(
        units: &[&Unit],
        overrides: &[(String, Value)],
        resolver: &mut dyn Resolver,
    ) -> Result<Machine, Error> {
        let mut compiler = Compiler {
            code: Code::default(),
            asts: Vec::new(),
            stages: Vec::new(),
            types: HashMap::new(),
            pending: HashMap::new(),
            pou_index: HashMap::new(),
            global_index: HashMap::new(),
            enum_values: HashMap::new(),
            externals: HashMap::new(),
            resolver,
            current: None,
            building: Vec::new(),
            file: String::new(),
        };
        let c = &mut compiler;

        // Programs, function blocks and functions by name, so that anything can refer to them.
        for unit in units {
            c.file = unit.file.clone();
            for pou in &unit.pous {
                let taken = Type::elementary(&pou.name).is_some()
                    || StdFb::lookup(&pou.name).is_some()
                    || Builtin::lookup(&pou.name).is_some();
                if taken
                    || c.pou_index
                        .insert(pou.name.clone(), c.code.pous.len())
                        .is_some()
                {
                    return Err(c.error(pou.pos, format!("the name {} is taken", pou.label)));
                }
                c.code.pous.push(Pou {
                    label: pou.label.clone(),
                    kind: pou.kind,
                    file: unit.file.clone(),
                    pos: pou.pos,
                    vars: Vec::new(),
                    slots: HashMap::new(),
                    params: Vec::new(),
                    temps: Vec::new(),
                    ret: None,
                    frame: Vec::new(),
                    body: Vec::new(),
                });
                c.asts.push((pou, unit.file.as_str()));
                c.stages.push(Stage::Todo);
            }
        }

        // Types by name. Enumerations at once: they lean on nothing.
        let mut declared: Vec<(&str, Pos, &str)> = Vec::new();
        for unit in units {
            c.file = unit.file.clone();
            for decl in &unit.types {
                let (name, pos) = match decl {
                    TypeDecl::Struct { name, pos, .. }
                    | TypeDecl::Enum { name, pos, .. }
                    | TypeDecl::Alias { name, pos, .. } => (name, *pos),
                };
                let taken = Type::elementary(name).is_some()
                    || StdFb::lookup(name).is_some()
                    || c.pou_index.contains_key(name)
                    || declared.iter().any(|(known, _, _)| known == name);
                if taken {
                    return Err(c.error(pos, format!("the name {name} is taken")));
                }
                declared.push((name, pos, &unit.file));
                match decl {
                    TypeDecl::Enum { values, .. } => c.declare_enum(name, values, pos)?,
                    _ => {
                        c.pending.insert(name.clone(), (decl, unit.file.as_str()));
                    }
                }
            }
        }

        // Global variables: constants of one value first, since array bounds and initial
        // values lean on them.
        let mut overrides: HashMap<String, (Value, bool)> = overrides
            .iter()
            .map(|(name, value)| (name.to_uppercase(), (value.clone(), false)))
            .collect();
        for simple in [true, false] {
            for unit in units {
                c.file = unit.file.clone();
                for block in &unit.globals {
                    for decl in &block.vars {
                        let is_simple = block.constant
                            && matches!(&decl.ty, TypeRef::Named(name, _) if Type::elementary(name).is_some())
                            && matches!(&decl.init, None | Some(Init::Value(_)));
                        if is_simple == simple {
                            c.declare_global(decl, block, &mut overrides)?;
                        }
                    }
                }
            }
        }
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

        // Every type and every variable, used or not, so that a mistake in one shows.
        for (name, pos, file) in declared {
            c.file = file.to_owned();
            c.named_type(name, pos)?;
        }
        for index in 0..c.code.pous.len() {
            c.ensure_pou(index, c.code.pous[index].pos)?;
        }
        for index in 0..c.code.pous.len() {
            c.file = c.code.pous[index].file.clone();
            c.code.pous[index].frame = c.frame(index, 0, c.code.pous[index].pos)?;
        }

        // The statements.
        for index in 0..c.code.pous.len() {
            let (ast, file) = c.asts[index];
            c.file = file.to_owned();
            c.current = Some(index);
            c.code.pous[index].body = c.stmts(&ast.body)?;
        }
        c.current = None;

        let mut globals = Vec::with_capacity(c.code.globals.len());
        for index in 0..c.code.globals.len() {
            let var = c.code.globals[index].clone();
            globals.push(match var.init {
                Some(value) => value,
                None => c.default_value(&var.ty, 0, Pos::default())?,
            });
        }

        // What runs: the instances of the configuration, or else every program.
        let mut programs = Vec::new();
        for unit in units {
            c.file = unit.file.clone();
            for instance in &unit.instances {
                let Some(&pou) = c
                    .pou_index
                    .get(&instance.program)
                    .filter(|pou| c.code.pous[**pou].kind == PouKind::Program)
                else {
                    return Err(c.error(
                        instance.pos,
                        format!("there is no program {}", instance.program),
                    ));
                };
                let (interval_ms, priority, single) = match &instance.task {
                    None => (None, None, None),
                    Some(task) => match units
                        .iter()
                        .flat_map(|unit| &unit.tasks)
                        .find(|known| known.name == *task)
                    {
                        Some(task) => (task.interval_ms, task.priority, task.single.as_ref()),
                        None => {
                            return Err(c.error(instance.pos, format!("there is no task {task}")));
                        }
                    },
                };
                let single = match single {
                    None | Some(Expr::Lit(Value::Bool(false), _)) => None,
                    Some(expr) => {
                        let (place, _) = c.place(expr)?;
                        let fixed = |step: &Step| matches!(step, Step::Field(_));
                        if place.value_type() != Type::Bool || !place.steps.iter().all(fixed) {
                            return Err(c.error(expr.pos(), "SINGLE takes a variable of type BOOL"));
                        }
                        Some(place)
                    }
                };
                programs.push(Program {
                    info: ProgramInfo {
                        name: instance.name.clone(),
                        program: c.code.pous[pou].label.clone(),
                        interval_ms,
                        priority,
                        event: single.is_some(),
                    },
                    pou,
                    frame: c.code.pous[pou].frame.clone(),
                    last_ms: None,
                    single,
                    was_on: false,
                });
            }
        }
        if programs.is_empty() {
            for (pou, code) in c.code.pous.iter().enumerate() {
                if code.kind == PouKind::Program {
                    programs.push(Program {
                        info: ProgramInfo {
                            name: code.label.clone(),
                            program: code.label.clone(),
                            interval_ms: None,
                            priority: None,
                            event: false,
                        },
                        pou,
                        frame: code.frame.clone(),
                        last_ms: None,
                        single: None,
                        was_on: false,
                    });
                }
            }
        }
        // Of the programs due in a scan, the one of the highest priority runs first; those of
        // the same priority, and after them those of none, in the order they are declared.
        programs.sort_by_key(|program| program.info.priority.unwrap_or(i64::MAX));

        Ok(Machine {
            code: compiler.code,
            initial: globals.clone(),
            globals,
            programs,
            rng: 0x9E37_79B9_7F4A_7C15,
            budget: DEFAULT_BUDGET,
            count: Instructions::default(),
        })
    }

    /// The programs it runs, in the order [`Machine::scan`] runs them.
    pub fn programs(&self) -> Vec<ProgramInfo> {
        self.programs
            .iter()
            .map(|program| program.info.clone())
            .collect()
    }

    /// What the `SINGLE` variables say at the start of a scan, for each of
    /// [`Machine::programs`]. To be asked once a scan: an edge is seen once.
    pub fn triggers(&mut self, host: &mut dyn Host) -> Vec<Trigger> {
        let globals = &self.globals;
        let trigger = |program: &mut Program| {
            let Some(place) = &program.single else {
                return Trigger::None;
            };
            let fields = place.steps.iter().filter_map(|step| match step {
                Step::Field(index) => Some(*index as usize),
                Step::Index { .. } => None,
            });
            let path: Vec<usize> = fields.collect();
            let value = match place.base {
                Base::Ext(id) => Some(host.load(id, &path)),
                Base::Global(slot) => walk(&globals[slot as usize], &path).cloned(),
                Base::Local(_) => None,
            };
            let on = match (place.bit, value) {
                (Some(bit), Some(Value::Int(word))) => word >> bit & 1 == 1,
                (_, value) => value.and_then(|value| value.as_bool()).unwrap_or(false),
            };
            let was_on = std::mem::replace(&mut program.was_on, on);
            match (was_on, on) {
                (_, false) => Trigger::Off,
                (false, true) => Trigger::Rose,
                (true, true) => Trigger::On,
            }
        };
        self.programs.iter_mut().map(trigger).collect()
    }

    /// A cold start: gives the host the initial values of the variables declared at direct
    /// addresses (`x AT %MW10 : INT := 5`).
    pub fn start(&self, host: &mut dyn Host) {
        for (id, value) in &self.code.located {
            host.store(*id, &[], value.clone());
        }
    }

    /// Runs one program once. An error stops it where it is; what it stored before stays.
    pub fn run(&mut self, index: usize, host: &mut dyn Host) -> Result<(), Error> {
        let now_ms = host.now_ms();
        let Machine {
            code,
            globals,
            programs,
            rng,
            budget,
            count,
            ..
        } = self;
        let Some(program) = programs.get_mut(index) else {
            return Err(Error::new(
                "",
                Pos::default(),
                format!("there is no program number {index}"),
            ));
        };
        let dt = program
            .last_ms
            .map_or(0.0, |last| (now_ms - last).max(0) as f64 / 1000.0);
        program.last_ms = Some(now_ms);
        let mut frame = std::mem::take(&mut program.frame);
        let mut exec = Exec {
            code,
            globals,
            host,
            rng,
            now_ms,
            dt,
            budget: *budget,
            depth: 0,
            count,
        };
        // The program's own call by its task.
        exec.count.word += 1;
        let result = exec.run_pou(program.pou, &mut frame);
        program.frame = frame;
        result.map_err(|fault| {
            Error::new(
                fault.file.as_deref().unwrap_or(""),
                fault.pos,
                fault.message,
            )
        })
    }

    /// Runs every program once, in order, stopping at the first error.
    pub fn scan(&mut self, host: &mut dyn Host) -> Result<(), Error> {
        for index in 0..self.programs.len() {
            self.run(index, host)?;
        }
        Ok(())
    }

    /// Every variable back to its initial value.
    pub fn reset(&mut self) {
        self.globals = self.initial.clone();
        for program in &mut self.programs {
            program.frame = self.code.pous[program.pou].frame.clone();
            program.last_ms = None;
            program.was_on = false;
        }
    }

    /// A warm restart: the variables of the programs and the global ones declared `RETAIN` or
    /// `PERSISTENT` keep their values, the others take their initial values again.
    pub fn warm_reset(&mut self) {
        let globals = self.code.globals.iter().zip(&mut self.globals);
        for ((var, value), initial) in globals.zip(&self.initial) {
            if !var.retain {
                *value = initial.clone();
            }
        }
        for program in &mut self.programs {
            let pou = &self.code.pous[program.pou];
            for ((var, value), initial) in pou.vars.iter().zip(&mut program.frame).zip(&pou.frame) {
                if !var.retain {
                    *value = initial.clone();
                }
            }
            program.last_ms = None;
            program.was_on = false;
        }
    }

    /// The values a warm restart keeps, by their paths as [`Machine::variables`] gives them:
    /// what [`Machine::poke`] gives back to a machine built anew.
    pub fn retained(&self) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        for (var, value) in self.code.globals.iter().zip(&self.globals) {
            if var.retain && var.ext.is_none() {
                self.flatten(&var.label, &var.ty, value, &mut out);
            }
        }
        for program in &self.programs {
            for (var, value) in self.code.pous[program.pou].vars.iter().zip(&program.frame) {
                if var.retain && var.ext.is_none() {
                    self.flatten(
                        &format!("{}.{}", program.info.name, var.label),
                        &var.ty,
                        value,
                        &mut out,
                    );
                }
            }
        }
        out
    }

    /// The state `EMU_RANDOM()` starts from; machines with the same one draw the same numbers.
    pub fn seed(&mut self, seed: u64) {
        self.rng = seed | 1;
    }

    /// The instructions the programs have run since this was last asked, and a new count.
    pub fn take_instructions(&mut self) -> Instructions {
        std::mem::take(&mut self.count)
    }

    /// How many loop turns and calls a scan may take before it is stopped as stuck.
    pub fn set_budget(&mut self, steps: u64) {
        self.budget = steps;
    }

    fn flatten(&self, name: &str, ty: &Type, value: &Value, out: &mut Vec<(String, Value)>) {
        if out.len() >= WATCH_LIMIT {
            return;
        }
        match (ty, value) {
            (Type::Array { low, elem, .. }, Value::Array(items)) => {
                for (at, item) in items.iter().enumerate() {
                    self.flatten(&format!("{name}[{}]", low + at as i64), elem, item, out);
                }
            }
            (Type::Struct(index), Value::Record(members)) => {
                for (field, member) in self.code.structs[*index].fields.iter().zip(members) {
                    self.flatten(&format!("{name}.{}", field.label), &field.ty, member, out);
                }
            }
            (Type::Fb(index), Value::Record(members)) => {
                for (var, member) in self.code.pous[*index].vars.iter().zip(members) {
                    self.flatten(&format!("{name}.{}", var.label), &var.ty, member, out);
                }
            }
            (Type::StdFb(kind), Value::Record(members)) => {
                for (field, member) in kind.fields().iter().zip(members) {
                    self.flatten(&format!("{name}.{}", field.name), &field.ty, member, out);
                }
            }
            _ => out.push((name.to_owned(), value.clone())),
        }
    }

    /// The global variables with their values, named as [`Machine::variables`] names them.
    pub fn global_variables(&self) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        for (var, value) in self.code.globals.iter().zip(&self.globals) {
            if var.ext.is_none() {
                self.flatten(&var.label, &var.ty, value, &mut out);
            }
        }
        out
    }

    /// Every variable with its value: global ones by name, a program's as `Program.name`,
    /// members and elements as `Program.timer.Q` and `Program.table[3]`. Variables located at
    /// direct addresses are the host's and are not listed.
    pub fn variables(&self) -> Vec<(String, Value)> {
        let mut out = self.global_variables();
        for program in &self.programs {
            for (var, value) in self.code.pous[program.pou].vars.iter().zip(&program.frame) {
                if var.ext.is_none() {
                    self.flatten(
                        &format!("{}.{}", program.info.name, var.label),
                        &var.ty,
                        value,
                        &mut out,
                    );
                }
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

    fn find<'v>(
        code: &Code,
        name: &str,
        ty: &Type,
        value: &'v mut Value,
        wanted: &str,
    ) -> Option<(&'v mut Value, Type)> {
        if name.eq_ignore_ascii_case(wanted) {
            return ty.is_elementary().then(|| (value, ty.clone()));
        }
        // Only into what the wanted name goes on from.
        let goes_on = wanted.len() > name.len()
            && wanted.is_char_boundary(name.len())
            && wanted[..name.len()].eq_ignore_ascii_case(name)
            && matches!(wanted.as_bytes()[name.len()], b'.' | b'[');
        if !goes_on {
            return None;
        }
        match (ty, value) {
            (Type::Array { low, elem, .. }, Value::Array(items)) => {
                items.iter_mut().enumerate().find_map(|(at, item)| {
                    Self::find(
                        code,
                        &format!("{name}[{}]", low + at as i64),
                        elem,
                        item,
                        wanted,
                    )
                })
            }
            (Type::Struct(index), Value::Record(members)) => code.structs[*index]
                .fields
                .iter()
                .zip(members)
                .find_map(|(field, member)| {
                    Self::find(
                        code,
                        &format!("{name}.{}", field.label),
                        &field.ty,
                        member,
                        wanted,
                    )
                }),
            (Type::Fb(index), Value::Record(members)) => code.pous[*index]
                .vars
                .iter()
                .zip(members)
                .find_map(|(var, member)| {
                    Self::find(
                        code,
                        &format!("{name}.{}", var.label),
                        &var.ty,
                        member,
                        wanted,
                    )
                }),
            (Type::StdFb(kind), Value::Record(members)) => kind
                .fields()
                .iter()
                .zip(members)
                .find_map(|(field, member)| {
                    Self::find(
                        code,
                        &format!("{name}.{}", field.name),
                        &field.ty,
                        member,
                        wanted,
                    )
                }),
            _ => None,
        }
    }

    /// Stores a value in one variable, named as [`Machine::variables`] names it. The program
    /// may well overwrite it at its next scan.
    pub fn poke(&mut self, path: &str, value: Value) -> Result<(), String> {
        let Machine {
            code,
            globals,
            programs,
            ..
        } = self;
        let mut found = None;
        for (var, slot) in code.globals.iter().zip(globals.iter_mut()) {
            if found.is_none() && var.ext.is_none() {
                found = Self::find(code, &var.label, &var.ty, slot, path);
            }
        }
        for program in programs.iter_mut() {
            for (var, slot) in code.pous[program.pou]
                .vars
                .iter()
                .zip(program.frame.iter_mut())
            {
                if found.is_none() && var.ext.is_none() {
                    found = Self::find(
                        code,
                        &format!("{}.{}", program.info.name, var.label),
                        &var.ty,
                        slot,
                        path,
                    );
                }
            }
        }
        let Some((slot, ty)) = found else {
            return Err(format!("there is no variable {path}"));
        };
        *slot = ty.coerce(value)?;
        Ok(())
    }

    /// The global variables other machines may share: name as spelled, and type.
    pub fn globals(&self) -> Vec<(String, Type)> {
        self.code
            .globals
            .iter()
            .filter(|var| var.ext.is_none())
            .map(|var| (var.label.clone(), var.ty.clone()))
            .collect()
    }

    /// The number and type of the global variable `name`, in upper case.
    pub fn global(&self, name: &str) -> Option<(usize, Type)> {
        let at = self
            .code
            .globals
            .iter()
            .position(|var| var.name == name && var.ext.is_none())?;
        Some((at, self.code.globals[at].ty.clone()))
    }

    /// The value of a global variable, or of the element of it `path` leads to.
    pub fn load_global(&self, index: usize, path: &[usize]) -> Value {
        self.globals
            .get(index)
            .and_then(|root| walk(root, path))
            .cloned()
            .unwrap_or_default()
    }

    /// Stores a value in a global variable, or in the element of it `path` leads to. What
    /// does not fit the variable's type is dropped.
    pub fn store_global(&mut self, index: usize, path: &[usize], value: Value) {
        let Some(var) = self.code.globals.get(index) else {
            return;
        };
        let mut ty = &var.ty;
        for _ in path {
            match ty {
                Type::Array { elem, .. } => ty = elem,
                _ => return,
            }
        }
        if let (Ok(value), Some(slot)) = (
            ty.coerce(value),
            self.globals
                .get_mut(index)
                .and_then(|root| walk_mut(root, path)),
        ) {
            *slot = value;
        }
    }
}
