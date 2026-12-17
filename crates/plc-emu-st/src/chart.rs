//! Charts written as text: `INITIAL_STEP`, `STEP`, `TRANSITION` and `ACTION`, made into the
//! statements that run them.
//!
//! Each scan adds the time passed to the active steps, decides which transitions fire, leaves
//! the steps before those and enters the ones after them, then runs the actions as their
//! qualifiers say. A step is a variable of the block, with `X` and `T`; what else the chart
//! keeps is hidden.

use std::collections::HashSet;

use crate::{
    Error, Pos,
    ast::{Arg, BinOp, Expr, Stmt, TypeRef, UnOp, VarDecl},
    value::Value,
};

/// The qualifiers of an action in a step.
pub(crate) const QUALIFIERS: [&str; 11] =
    ["N", "R", "S", "P", "P0", "P1", "L", "D", "SD", "DS", "SL"];

/// The qualifiers that take a duration.
pub(crate) const TIMED: [&str; 5] = ["L", "D", "SD", "DS", "SL"];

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

/// The statements that run `chart`, and the variables they need: its steps, then the hidden
/// ones.
pub(crate) fn build(
    chart: &Chart,
    file: &str,
    pos: Pos,
) -> Result<(Vec<Stmt>, Vec<VarDecl>), Error> {
    let mut steps = HashSet::new();
    for step in &chart.steps {
        if !steps.insert(step.name.as_str()) {
            return Err(Error::new(
                file,
                step.pos,
                format!("two steps are named {}", step.label),
            ));
        }
    }
    if !chart.steps.iter().any(|step| step.initial) {
        return Err(Error::new(file, pos, "a chart needs an INITIAL_STEP"));
    }
    for transition in &chart.transitions {
        for (step, at) in transition.from.iter().chain(&transition.to) {
            if !steps.contains(step.as_str()) {
                return Err(Error::new(
                    file,
                    *at,
                    format!("{step} is no step of this chart"),
                ));
            }
        }
    }
    let mut actions = HashSet::new();
    for action in &chart.actions {
        if !actions.insert(action.name.as_str()) {
            return Err(Error::new(
                file,
                action.pos,
                format!("two actions are named {}", action.name),
            ));
        }
    }
    let mut make = Make {
        pos,
        out: Vec::new(),
        vars: { chart.steps.iter() }
            .map(|step| VarDecl {
                name: step.name.clone(),
                label: step.label.clone(),
                ty: TypeRef::Named("SFC STEP".into(), step.pos),
                init: None,
                at: None,
                edge: None,
                pos: step.pos,
            })
            .collect(),
    };
    make.time(chart);
    let flags = make.decide(chart);
    make.change(chart, &flags);
    make.act(chart);
    Ok((make.out, make.vars))
}

struct Make {
    pos: Pos,
    out: Vec<Stmt>,
    vars: Vec<VarDecl>,
}

impl Make {
    fn hide(&mut self, name: &str, ty: &str) {
        self.vars.push(VarDecl {
            name: name.to_owned(),
            label: name.to_owned(),
            ty: TypeRef::Named(ty.into(), self.pos),
            init: None,
            at: None,
            edge: None,
            pos: self.pos,
        });
    }

    fn name(&self, name: &str) -> Expr {
        Expr::Name(name.to_owned(), self.pos)
    }

    fn field(&self, name: &str, field: &str) -> Expr {
        Expr::Member(Box::new(self.name(name)), field.to_owned(), self.pos)
    }

    fn lit(&self, value: Value) -> Expr {
        Expr::Lit(value, self.pos)
    }

    fn binary(&self, op: BinOp, left: Expr, right: Expr) -> Expr {
        Expr::Binary(op, Box::new(left), Box::new(right), self.pos)
    }

    fn not(&self, operand: Expr) -> Expr {
        Expr::Unary(UnOp::Not, Box::new(operand), self.pos)
    }

    /// The terms joined by `op`; `empty` when there are none.
    fn join(&self, op: BinOp, terms: Vec<Expr>, empty: bool) -> Expr {
        let mut terms = terms.into_iter();
        let Some(first) = terms.next() else {
            return self.lit(Value::Bool(empty));
        };
        terms.fold(first, |all, term| self.binary(op, all, term))
    }

    fn assign(&self, target: Expr, value: Expr) -> Stmt {
        Stmt::Assign(target, value, self.pos)
    }

    fn when(&self, condition: Expr, then: Vec<Stmt>) -> Stmt {
        Stmt::If(vec![(condition, then)], Vec::new())
    }

    fn now(&self) -> Expr {
        Expr::Call(Box::new(self.name("EMU_TIME")), Vec::new(), self.pos)
    }

    /// The time each active step has been active.
    fn time(&mut self, chart: &Chart) {
        self.hide("SFC LAST", "TIME");
        self.hide("SFC PASSED", "TIME");
        let passed = self.binary(BinOp::Sub, self.now(), self.name("SFC LAST"));
        self.out.push(self.assign(self.name("SFC PASSED"), passed));
        self.out
            .push(self.assign(self.name("SFC LAST"), self.now()));
        for step in &chart.steps {
            let longer = self.binary(
                BinOp::Add,
                self.field(&step.name, "T"),
                self.name("SFC PASSED"),
            );
            let add = self.assign(self.field(&step.name, "T"), longer);
            self.out
                .push(self.when(self.field(&step.name, "X"), vec![add]));
        }
    }

    /// Which transitions fire in this scan: a flag each, in the order of the chart. Of those
    /// that leave the same step, the first by priority, then by the order of the chart, wins.
    fn decide(&mut self, chart: &Chart) -> Vec<String> {
        let transitions = &chart.transitions;
        let flags: Vec<String> = (1..=transitions.len())
            .map(|number| format!("TRANSITION {number}"))
            .collect();
        let mut order: Vec<usize> = (0..transitions.len()).collect();
        order.sort_by_key(|at| transitions[*at].priority.unwrap_or(i64::MAX));
        for (rank, at) in order.iter().enumerate() {
            let transition = &transitions[*at];
            let mut enabled: Vec<Expr> = { transition.from.iter() }
                .map(|(step, _)| self.field(step, "X"))
                .collect();
            for earlier in &order[..rank] {
                let shares = { transitions[*earlier].from.iter() }
                    .any(|(step, _)| transition.from.iter().any(|(from, _)| from == step));
                if shares {
                    enabled.push(self.not(self.name(&flags[*earlier])));
                }
            }
            let flag = &flags[*at];
            self.hide(flag, "BOOL");
            self.out
                .push(self.assign(self.name(flag), self.lit(Value::Bool(false))));
            let mut fires = transition.before.clone();
            fires.push(self.assign(self.name(flag), transition.condition.clone()));
            let enabled = self.join(BinOp::And, enabled, true);
            self.out.push(self.when(enabled, fires));
        }
        flags
    }

    /// Leaves the steps before the transitions that fire, then enters the ones after them; the
    /// initial steps are entered in the first scan.
    fn change(&mut self, chart: &Chart, flags: &[String]) {
        self.hide("SFC STARTED", "BOOL");
        for step in &chart.steps {
            let fired = |of: &dyn Fn(&Transition) -> &[(String, Pos)]| {
                { chart.transitions.iter().zip(flags) }
                    .filter(|(transition, _)| of(transition).iter().any(|(s, _)| *s == step.name))
                    .map(|(_, flag)| self.name(flag))
                    .collect::<Vec<_>>()
            };
            let mut entered = fired(&|transition| &transition.to);
            if step.initial {
                entered.push(self.not(self.name("SFC STARTED")));
            }
            let left = fired(&|transition| &transition.from);
            let (into, out) = (format!("{} IN", step.name), format!("{} OUT", step.name));
            self.hide(&into, "BOOL");
            self.hide(&out, "BOOL");
            let entered = self.join(BinOp::Or, entered, false);
            let left = self.join(BinOp::Or, left, false);
            self.out.push(self.assign(self.name(&into), entered));
            self.out.push(self.assign(self.name(&out), left));
            let off = self.assign(self.field(&step.name, "X"), self.lit(Value::Bool(false)));
            self.out.push(self.when(self.name(&out), vec![off]));
            let on = vec![
                self.assign(self.field(&step.name, "X"), self.lit(Value::Bool(true))),
                self.assign(self.field(&step.name, "T"), self.lit(Value::Time(0))),
            ];
            self.out.push(self.when(self.name(&into), on));
        }
        self.out
            .push(self.assign(self.name("SFC STARTED"), self.lit(Value::Bool(true))));
    }

    /// The actions, in the order the steps first name them: the action control of the
    /// standard, then what the action does while it is on. One that no action declares is a
    /// variable, on while the action is.
    fn act(&mut self, chart: &Chart) {
        let mut named: Vec<(&str, Pos)> = Vec::new();
        for association in chart.steps.iter().flat_map(|step| &step.associations) {
            if !named
                .iter()
                .any(|(action, _)| *action == association.action)
            {
                named.push((&association.action, association.pos));
            }
        }
        for (action, first) in named {
            let mut on = Vec::new();
            let mut set = Vec::new();
            let mut resets = Vec::new();
            let mut timed = Vec::new();
            let associations = { chart.steps.iter() }
                .flat_map(|step| step.associations.iter().map(move |a| (step, a)))
                .filter(|(_, association)| association.action == action);
            for (index, (step, association)) in associations.enumerate() {
                let active = self.field(&step.name, "X");
                let duration = association
                    .duration
                    .clone()
                    .unwrap_or(self.lit(Value::Time(0)));
                let after = |make: &Self, op| {
                    let elapsed = make.binary(op, make.field(&step.name, "T"), duration.clone());
                    make.binary(BinOp::And, make.field(&step.name, "X"), elapsed)
                };
                match association.qualifier.as_str() {
                    "L" => on.push(after(self, BinOp::Lt)),
                    "D" => on.push(after(self, BinOp::Ge)),
                    "P" | "P1" => on.push(self.name(&format!("{} IN", step.name))),
                    "P0" => on.push(self.name(&format!("{} OUT", step.name))),
                    "S" => set.push(active),
                    "DS" => set.push(after(self, BinOp::Ge)),
                    "R" => resets.push(active),
                    qualifier @ ("SD" | "SL") => {
                        let latch = format!("{action} {index} ON");
                        let timer = format!("{action} {index} TIME");
                        self.hide(&latch, "BOOL");
                        self.hide(&timer, "TON");
                        let hold = self.assign(self.name(&latch), self.lit(Value::Bool(true)));
                        self.out.push(self.when(active, vec![hold]));
                        on.push(if qualifier == "SD" {
                            self.field(&timer, "Q")
                        } else {
                            self.binary(
                                BinOp::And,
                                self.name(&latch),
                                self.not(self.field(&timer, "Q")),
                            )
                        });
                        timed.push((latch, timer, duration));
                    }
                    _ => on.push(active),
                }
            }
            let stored = format!("{action} STORED");
            let stores = !set.is_empty();
            if stores {
                self.hide(&stored, "BOOL");
                let keep = self.assign(self.name(&stored), self.lit(Value::Bool(true)));
                let set = self.join(BinOp::Or, set, false);
                self.out.push(self.when(set, vec![keep]));
                on.push(self.name(&stored));
            }
            let mut cleared: Vec<Stmt> = { timed.iter() }
                .map(|(latch, ..)| self.assign(self.name(latch), self.lit(Value::Bool(false))))
                .collect();
            if stores {
                cleared.push(self.assign(self.name(&stored), self.lit(Value::Bool(false))));
            }
            if !resets.is_empty() && !cleared.is_empty() {
                let reset = self.join(BinOp::Or, resets.clone(), false);
                self.out.push(self.when(reset, cleared));
            }
            for (latch, timer, duration) in timed {
                let arg = |name: &str, value: Expr| Arg {
                    name: Some(name.into()),
                    output: false,
                    negated: false,
                    value: Some(value),
                    pos: self.pos,
                };
                let args = vec![arg("IN", self.name(&latch)), arg("PT", duration)];
                let call = Expr::Call(Box::new(self.name(&timer)), args, self.pos);
                self.out.push(Stmt::Call(call, self.pos));
            }
            let mut control = self.join(BinOp::Or, on, false);
            if !resets.is_empty() {
                let reset = self.join(BinOp::Or, resets, false);
                control = self.binary(BinOp::And, control, self.not(reset));
            }
            match chart
                .actions
                .iter()
                .find(|declared| declared.name == action)
            {
                Some(declared) => self.out.push(self.when(control, declared.body.clone())),
                None => {
                    let variable = Expr::Name(action.to_owned(), first);
                    self.out.push(Stmt::Assign(variable, control, first));
                }
            }
        }
    }
}
