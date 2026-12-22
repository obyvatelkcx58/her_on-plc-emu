use std::collections::{HashMap, HashSet};

use crate::{
    Error, Pos,
    ast::{self, Scope, Unit},
    builtins::StdFb,
    code::Code,
    compiler::{LinkExpr, Naming, Stage, overlaps_in_vars},
    exec::{Exec, Fault},
    machine::{Instructions, NoHost, Resolver},
    value::{Address, Reference, Type, Value},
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
    pub(super) resources: Vec<String>,
    /// The global variables of the resources by name: the resource and the number of each.
    pub(super) resource_index: HashMap<String, Vec<(usize, u32)>>,
    /// The names that more than one resource has a global variable of.
    pub(super) repeated: Vec<String>,
    /// The first of the cells for [`Base::Own`]: as many for each resource as there are such
    /// names.
    ///
    /// [`Base::Own`]: crate::code::Base::Own
    pub(super) owns: usize,
    /// The resource that the configuration says something of.
    pub(super) within: Option<usize>,
    /// What the code of each POU names of the global variables of resources, with the place where
    /// it does; and the functions it calls and the blocks that are global variables.
    pub(super) uses: Vec<(usize, String, Error)>,
    pub(super) calls: HashSet<(usize, usize)>,
    /// The types that give names to values: [`Type::Enum`] and [`Declared::names`] have their
    /// numbers.
    ///
    /// [`Declared::names`]: crate::value::Declared::names
    pub(super) namings: Vec<Naming>,
    /// Those that have a value of a name.
    pub(super) named: HashMap<String, Vec<usize>>,
    /// The values variables of a declared type start with, where the type says: by its full
    /// name.
    pub(super) type_defaults: HashMap<String, Value>,
    /// What is declared `INTERNAL`, by full names.
    pub(super) internal: Vec<String>,
    /// The global variables that a POU declares `VAR_EXTERNAL CONSTANT`: it may not change them.
    pub(super) read_only: HashSet<(usize, String)>,
    /// The conditions of the `ASSERT`s as the source writes them: by file, line and column.
    pub(super) assert_texts: HashMap<(String, u32, u32), String>,
    pub(super) externals: HashMap<String, Option<(u32, Type)>>,
    pub resolver: &'r mut dyn Resolver,
    /// The POU being compiled.
    pub current: Option<usize>,
    /// The names what is being compiled sees.
    pub scope: Scope,
    /// The structures and function blocks whose first values are being worked out, outermost
    /// first.
    pub(super) building: Vec<Type>,
    /// How many loops are around the statement being compiled.
    pub(super) loops: usize,
    pub file: String,
    /// Initial values that refer to variables: what they refer to is worked out once
    /// everything is declared.
    pub(super) link_exprs: Vec<LinkExpr<'u>>,
    /// The structures and the POUs whose cells are being counted.
    pub(super) sizing: (Vec<Stage>, Vec<Stage>),
    /// The program instances by resource and name, with their first cells and programs, while the
    /// paths of a configuration are compiled.
    pub(super) outside: HashMap<(Option<usize>, String), (usize, usize)>,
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
