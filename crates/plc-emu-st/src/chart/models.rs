use crate::{
    Pos,
    ast::{Expr, Stmt},
};

/// A chart as the source writes it.
#[derive(Default)]
pub(crate) struct Chart {
    pub steps: Vec<Step>,
    pub transitions: Vec<Transition>,
    pub actions: Vec<Action>,
}

pub(crate) struct Step {
    pub name: String,
    pub label: String,
    pub initial: bool,
    pub associations: Vec<Association>,
    pub pos: Pos,
}

/// `action(qualifier, duration)` in a step: what the step asks of an action.
pub(crate) struct Association {
    pub action: String,
    pub qualifier: String,
    pub duration: Option<Expr>,
    pub pos: Pos,
}

pub(crate) struct Transition {
    pub priority: Option<i64>,
    pub from: Vec<(String, Pos)>,
    pub to: Vec<(String, Pos)>,
    /// What works the condition out, where it is written in IL.
    pub before: Vec<Stmt>,
    pub condition: Expr,
}

pub(crate) struct Action {
    pub name: String,
    pub body: Vec<Stmt>,
    pub pos: Pos,
}
