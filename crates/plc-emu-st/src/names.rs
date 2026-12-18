//! What the names in a body mean, as far as its file tells: the conversions from and to
//! Instruction List have to know some types before a program is built.

use crate::{
    Pos,
    ast::{Expr, Pou, Scope, TypeDecl, TypeKind, TypeRef, Unit, VarBlock, VarDecl},
    builtins::StdFb,
    parser::dotted,
};

/// What a body sees.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Names<'a> {
    pub unit: &'a Unit,
    pub scope: &'a Scope,
    /// The name of the function or the method the body is of, and the type of its result.
    pub result: Option<(&'a str, &'a TypeRef)>,
    /// Its variables.
    pub own: &'a [VarBlock],
    /// The function block or the class a method is of.
    pub class: Option<&'a Pou>,
}

impl<'a> Names<'a> {
    /// The variable `name` means, and whether it is a constant.
    pub fn var(&self, name: &str) -> Option<(&'a VarDecl, bool)> {
        let outer = self.class.map_or(&[][..], |class| &class.blocks);
        let resources = self.unit.resources.iter().flat_map(|found| &found.globals);
        { self.own.iter().chain(outer).chain(&self.unit.globals) }
            .chain(resources)
            .flat_map(|block| block.vars.iter().map(|var| (var, block.constant)))
            .find(|(var, _)| var.name == name)
    }

    /// The program, function block, function, class or interface `name` means.
    pub fn pou(&self, name: &str) -> Option<&'a Pou> {
        let find = |full: &String| self.unit.pous.iter().find(|pou| pou.name == *full);
        self.scope.names(name).iter().find_map(find)
    }

    fn declared(&self, name: &str) -> Option<&'a TypeDecl> {
        let find = |full: &String| self.unit.types.iter().find(|ty| ty.name == *full);
        self.scope.names(name).iter().find_map(find)
    }

    /// The function, the method or the function block that `callee` calls.
    pub fn called(&self, callee: &Expr) -> Option<&'a Pou> {
        if let Some(TypeRef::Named(block, _)) = self.type_of(callee) {
            return self.pou(&block);
        }
        self.method(callee).or_else(|| self.pou(&dotted(callee)?))
    }

    /// The method that `callee` calls, if it names one of an object.
    pub fn method(&self, callee: &Expr) -> Option<&'a Pou> {
        let Expr::Member(object, name, _) = callee else {
            return None;
        };
        let class = match &**object {
            Expr::Name(this, _) if this == "THIS" => self.class?,
            Expr::Name(outer, _) if outer == "SUPER" => {
                self.pou(&self.class?.extends.first()?.0)?
            }
            object => match self.plain(self.type_of(object)?) {
                TypeRef::Named(class, _) => self.pou(&class)?,
                _ => return None,
            },
        };
        self.inherited(class, |class| {
            let mut methods = class.methods.iter();
            methods.find(|method| method.name == *name && method.side.is_none())
        })
    }

    /// What a function block or a class extends, the first one first, and itself.
    pub fn line(&self, class: &'a Pou) -> Vec<&'a Pou> {
        let mut line = vec![class];
        while let Some((base, _)) = line[line.len() - 1].extends.first()
            && let Some(base) = self.pou(base)
            && !line.iter().any(|known| std::ptr::eq(*known, base))
        {
            line.push(base);
        }
        line.reverse();
        line
    }

    /// What `find` finds in a class, or else in what it extends.
    fn inherited<T>(&self, class: &'a Pou, find: impl Fn(&'a Pou) -> Option<T>) -> Option<T> {
        let mut line = vec![class];
        let mut at = 0;
        while let Some(&class) = line.get(at) {
            if let Some(found) = find(class) {
                return Some(found);
            }
            for base in class.extends.iter().filter_map(|(name, _)| self.pou(name)) {
                if !line.iter().any(|known| std::ptr::eq(*known, base)) {
                    line.push(base);
                }
            }
            at += 1;
        }
        None
    }

    /// What a type is that only gives another one a name.
    pub fn plain(&self, mut ty: TypeRef) -> TypeRef {
        // As many times as there are types: one more goes round in a circle.
        for _ in 0..=self.unit.types.len() {
            ty = match ty {
                TypeRef::Alias(of) => *of,
                TypeRef::Named(name, pos) => match self.declared(&name).map(|found| &found.kind) {
                    Some(TypeKind::Alias(of, _)) => of.clone(),
                    _ => return TypeRef::Named(name, pos),
                },
                ty => return ty,
            };
        }
        ty
    }

    /// The type of a variable, of a part of one, or of the result of a call.
    pub fn type_of(&self, expr: &Expr) -> Option<TypeRef> {
        let elementary = |name: &str, pos: Pos| Some(TypeRef::Named(name.to_owned(), pos));
        match expr {
            Expr::Name(name, _) => match (self.var(name), self.result) {
                (Some((var, _)), _) => Some(var.ty.clone()),
                (None, Some((own, ty))) if own == name => Some(ty.clone()),
                _ => None,
            },
            Expr::Direct(address, _) => {
                { self.var(&address.to_string()) }.map(|(var, _)| var.ty.clone())
            }
            Expr::Member(base, name, pos) => {
                let this = matches!(&**base, Expr::Name(this, _) if this == "THIS");
                if this {
                    let vars = self.class?.blocks.iter().flat_map(|block| &block.vars);
                    return { vars }
                        .find(|var| var.name == *name)
                        .map(|var| var.ty.clone());
                }
                let TypeRef::Named(of, _) = self.plain(self.type_of(base)?) else {
                    return None;
                };
                let find = |vars: &'a [VarDecl]| vars.iter().find(|var| var.name == *name);
                if let Some(TypeDecl { kind, .. }) = self.declared(&of) {
                    return match kind {
                        TypeKind::Struct(fields) | TypeKind::Overlap(fields) => {
                            find(fields).map(|field| field.ty.clone())
                        }
                        _ => None,
                    };
                }
                if let Some(class) = self.pou(&of) {
                    let own = |class: &'a Pou| class.blocks.iter().find_map(|b| find(&b.vars));
                    return { self.inherited(class, own) }.map(|var| var.ty.clone());
                }
                let field = { StdFb::lookup(&of)?.fields().iter() }.find(|f| f.name == *name)?;
                elementary(&field.ty.name(), *pos)
            }
            Expr::Index(base, indices, pos) => match self.plain(self.type_of(base)?) {
                TypeRef::Array(dims, of) if dims.len() == indices.len() => Some(*of),
                TypeRef::Open(dims, of) if dims == indices.len() => Some(*of),
                TypeRef::Named(text, _) | TypeRef::Sized(text, ..) => match text.as_str() {
                    "STRING" => elementary("CHAR", *pos),
                    "WSTRING" => elementary("WCHAR", *pos),
                    "USTRING" => elementary("UCHAR", *pos),
                    _ => None,
                },
                _ => None,
            },
            Expr::Part(_, width, _, pos) => match width {
                1 => elementary("BOOL", *pos),
                8 => elementary("BYTE", *pos),
                16 => elementary("WORD", *pos),
                _ => elementary("DWORD", *pos),
            },
            Expr::Deref(base, _) => match self.plain(self.type_of(base)?) {
                TypeRef::Ref(to) => Some(*to),
                _ => None,
            },
            Expr::Call(callee, ..) => { self.method(callee) }
                .or_else(|| self.pou(&dotted(callee)?))?
                .ret
                .clone(),
            _ => None,
        }
    }
}

/// The name of a type, where it has one: `STRING` of a `STRING[80]`, which holds what it does.
pub(crate) fn named(ty: &TypeRef) -> Option<&str> {
    match ty {
        TypeRef::Named(name, _) | TypeRef::Sized(name, ..) | TypeRef::Subrange(name, ..) => {
            Some(name)
        }
        _ => None,
    }
}
