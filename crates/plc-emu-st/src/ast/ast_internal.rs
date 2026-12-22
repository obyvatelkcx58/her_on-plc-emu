use crate::{
    Pos,
    ast::{Access, AccessPath, Resource, Setting, Stmt, TypeDecl, TypeRef, VarBlock},
};

/// What a program organization unit is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PouKind {
    /// `PROGRAM`.
    Program,
    /// `FUNCTION_BLOCK`.
    FunctionBlock,
    /// `FUNCTION`.
    Function,
    /// `CLASS`: a function block without statements of its own.
    Class,
    /// `INTERFACE`: methods without statements.
    Interface,
    /// `METHOD` of a function block, a class or an interface, or one side of a property.
    Method,
}

/// The sides of a property.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// `PROPERTY_GET`: a method that gives its value.
    Get,
    /// `PROPERTY_SET`: a method that takes its value, as an input of the property's name.
    Set,
}

impl Side {
    /// The name a property's side is found by among the methods of its block: one no program
    /// can write.
    pub fn of(self, property: &str) -> String {
        match self {
            Side::Get => format!("GET {property}"),
            Side::Set => format!("SET {property}"),
        }
    }
}

/// A name of a function block, a class or an interface, and where it stands.
pub type Named = (String, Pos);

/// What the statements of a body are written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Language {
    /// Structured Text.
    #[default]
    St,
    /// Instruction List.
    Il,
    /// A sequential function chart written as text: steps, transitions and actions.
    Chart,
}

/// Where the statements of a program, a function block, a function or a method are in its
/// source file. Each place is that of a token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Source {
    /// The first one after its variables: where another `VAR` block of its own would go.
    pub head: Pos,
    /// The first one of its statements.
    pub from: Pos,
    /// The first one after them, such as `END_PROGRAM` or `METHOD`; `from` when it has none.
    pub to: Pos,
    /// What they are written in.
    pub language: Language,
}

/// The names a declaration sees besides those of its own.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Scope {
    /// The namespace it is in, such as `PLANT.PUMPS`; empty outside of any.
    pub namespace: String,
    /// `USING`: the namespaces whose names it uses as its own.
    pub using: Vec<Named>,
}

impl Scope {
    /// The full names `name` may stand for, the nearest first.
    pub(crate) fn names(&self, name: &str) -> Vec<String> {
        let mut out = self.own(name);
        out.extend(self.used(name));
        out
    }

    /// Those in the namespaces around, and outside of any.
    pub(crate) fn own(&self, name: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut namespace = self.namespace.as_str();
        while !namespace.is_empty() {
            out.push(format!("{namespace}.{name}"));
            namespace = namespace.rsplit_once('.').map_or("", |(outer, _)| outer);
        }
        out.push(name.to_owned());
        out
    }

    /// Those that `USING` brings in.
    pub(crate) fn used(&self, name: &str) -> impl Iterator<Item = String> {
        { self.using.iter() }.map(move |(using, _)| format!("{using}.{name}"))
    }
}

/// A program, a function block, a function, a class, an interface or a method.
#[derive(Debug, Clone, PartialEq)]
pub struct Pou {
    /// What it is.
    pub kind: PouKind,
    /// Its name, after that of its namespace: `PLANT.MOTOR`.
    pub name: String,
    /// Its name as the source spells it.
    pub label: String,
    /// The type of the result of a function or a method, if it has one.
    pub ret: Option<TypeRef>,
    /// Its variables.
    pub blocks: Vec<VarBlock>,
    /// Its statements.
    pub body: Vec<Stmt>,
    /// Where they are in the source.
    pub source: Source,
    /// Where it is declared.
    pub pos: Pos,
    /// The names it sees.
    pub scope: Scope,
    /// `EXTENDS`: one function block or class; an interface may extend several.
    pub extends: Vec<Named>,
    /// `IMPLEMENTS`: its interfaces.
    pub implements: Vec<Named>,
    /// Its methods.
    pub methods: Vec<Pou>,
    /// `VAR_ACCESS` of a program.
    pub shared: Vec<AccessPath>,
    /// Who may call a method.
    pub access: Access,
    /// `FINAL`: nothing extends it, or overrides it.
    pub is_final: bool,
    /// `ABSTRACT`: made to be extended, or overridden.
    pub is_abstract: bool,
    /// `OVERRIDE`: the method takes the place of one of the block or class extended.
    pub is_override: bool,
    /// Which side of a property a method is, if it is one.
    pub side: Option<Side>,
}

impl Pou {
    /// What a method is found by among those of its block.
    pub fn key(&self) -> String {
        match self.side {
            Some(side) => side.of(&self.name),
            None => self.name.clone(),
        }
    }
}

/// One source file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Unit {
    /// Its name, for errors.
    pub file: String,
    /// The types it declares.
    pub types: Vec<TypeDecl>,
    /// Its `VAR_GLOBAL` blocks, those of its configurations among them.
    pub globals: Vec<VarBlock>,
    /// Its programs, function blocks, functions, classes and interfaces.
    pub pous: Vec<Pou>,
    /// The names of its configurations: a path may begin with one.
    pub configurations: Vec<String>,
    /// The resources of its configurations.
    pub resources: Vec<Resource>,
    /// `VAR_ACCESS` of its configuration.
    pub access: Vec<AccessPath>,
    /// `VAR_CONFIG` of its configuration.
    pub settings: Vec<Setting>,
    /// What it declares `INTERNAL`, by full names: namespaces, types, functions, function blocks,
    /// classes and interfaces. They are for the namespace around them alone.
    pub internal: Vec<String>,
    /// The conditions of its `ASSERT`s as the source writes them, by where each `ASSERT` is.
    pub asserts: Vec<(Pos, String)>,
}
