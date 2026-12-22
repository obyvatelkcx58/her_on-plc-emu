use std::collections::{BTreeMap, HashSet};

use crate::{
    Pos,
    ast::{Pou, Stmt, Unit},
    il_writer::{Body, Done, Item, Params},
    names::Names,
};

// ------------------------------------------------------------------------- the instructions

/// Goes through the tree of one body and writes its instructions.
#[derive(Debug)]
pub struct IlWriter<'a> {
    pub(super) names: Names<'a>,
    /// The words of the file as it spells them, by their places.
    pub(super) spelled: &'a BTreeMap<Pos, String>,
    pub(super) items: Vec<Item>,
    /// How many statements with labels there are so far: each has its number in them.
    pub(super) number: usize,
    /// The labels of the loops around: where `CONTINUE` goes, and where `EXIT` does.
    pub(super) loops: Vec<(String, String)>,
    /// The variables the IL needs: name and type.
    pub(super) temps: Vec<(String, String)>,
    pub(super) warnings: Vec<(Pos, String)>,
}

impl<'a> IlWriter<'a> {
    /// A writer for a body of `pou`, in the file `unit`; `class` is the function block or the
    /// class a method is of.
    pub fn new(
        unit: &'a Unit,
        spelled: &'a BTreeMap<Pos, String>,
        pou: &'a Pou,
        class: Option<&'a Pou>,
    ) -> IlWriter<'a> {
        let names = Names {
            unit,
            scope: &pou.scope,
            result: pou.ret.as_ref().map(|ty| (pou.name.as_str(), ty)),
            own: &pou.blocks,
            class,
        };
        IlWriter {
            names,
            spelled,
            items: Vec::new(),
            number: 0,
            loops: Vec::new(),
            temps: Vec::new(),
            warnings: Vec::new(),
        }
    }

    /// Writes the body that is `stmts`.
    pub fn body(mut self, stmts: &[Stmt]) -> Done<Body> {
        self.stmts(stmts)?;
        self.tidy();
        Ok(Body {
            lines: self.items.iter().map(Item::to_string).collect(),
            vars: self.temps,
            warnings: self.warnings,
        })
    }

    /// Leaves out the jumps that never run or go to what follows, and the labels no jump goes to.
    fn tidy(&mut self) {
        loop {
            let items = std::mem::take(&mut self.items);
            let targets: HashSet<&String> = { items.iter() }
                .filter_map(|item| match item {
                    Item::Jump(_, to) => Some(to),
                    _ => None,
                })
                .collect();
            let needed = |at: usize| match &items[at] {
                Item::Code(..) => true,
                Item::Label(label) => targets.contains(label),
                Item::Jump(op, to) => {
                    let follows = { items[at + 1..].iter() }
                        .take_while(|item| matches!(item, Item::Label(_)))
                        .any(|item| matches!(item, Item::Label(label) if label == to));
                    !(follows && *op == "JMP") && (at == 0 || !items[at - 1].leaves())
                }
            };
            self.items = { (0..items.len()).filter(|at| needed(*at)) }
                .map(|at| items[at].clone())
                .collect();
            if self.items.len() == items.len() {
                return;
            }
        }
    }

    pub(super) fn op(&mut self, op: &str, operand: &str) {
        let code = format!("{op:<6} {operand}");
        self.items.push(Item::Code(0, code.trim_end().to_owned()));
    }

    pub(super) fn label(&mut self, label: &str) {
        self.items.push(Item::Label(label.to_owned()));
    }

    pub(super) fn jump(&mut self, op: &'static str, to: &str) {
        self.items.push(Item::Jump(op, to.to_owned()));
    }

    /// The instructions that `visit` writes, apart from those so far.
    pub(super) fn apart(&mut self, visit: impl FnOnce(&mut Self) -> Done) -> Done<Vec<Item>> {
        let items = std::mem::take(&mut self.items);
        let done = visit(self);
        let apart = std::mem::replace(&mut self.items, items);
        done.map(|()| apart)
    }

    /// A call: its operands on its line, its parameters with names one a line.
    pub(super) fn calling(&mut self, open: String, (named, params): Params) {
        if !named && params.iter().all(|(_, worked)| worked.is_empty()) {
            let texts: Vec<&str> = params.iter().map(|(text, _)| text.as_str()).collect();
            let line = format!("{open}{})", texts.join(", "));
            self.items.push(Item::Code(0, line));
            return;
        }
        self.items.push(Item::Code(0, open));
        let count = params.len();
        for (at, (text, worked)) in params.into_iter().enumerate() {
            let comma = if at + 1 < count { "," } else { "" };
            if worked.is_empty() {
                self.items.push(Item::Code(1, format!("{text}{comma}")));
                continue;
            }
            self.items.push(Item::Code(1, format!("{text}(")));
            self.items
                .extend(worked.into_iter().map(|item| item.deeper(2)));
            self.items.push(Item::Code(1, format!("){comma}")));
        }
        self.items.push(Item::Code(0, ")".into()));
    }
}
