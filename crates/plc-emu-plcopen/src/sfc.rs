//! Sequential function charts: steps, transitions and actions to statements.
//!
//! A macro step stands for the chart inside it: what leads to it enters the one step there that
//! follows nothing, and what follows it waits for the one step there that nothing follows.

use std::collections::{BTreeMap, HashMap, HashSet};

use plc_emu_st::{il::Exit, lexer::tokens, parser::is_name};
use roxmltree::{Node, NodeId};

use super::{
    Converted, Link, Result, attr, both, child, children, first_element, flag, graphical,
    instructions, line, links, named, negate, network, text_of, time_literal,
};

/// The elements of a chart; everything else on it is LD or FBD that feeds its conditions.
const TAGS: [&str; 9] = [
    "step",
    "macroStep",
    "jumpStep",
    "transition",
    "selectionDivergence",
    "selectionConvergence",
    "simultaneousDivergence",
    "simultaneousConvergence",
    "actionBlock",
];

/// The type of the variables that stand for the steps of `pou`.
pub(super) fn step_type(pou: &str) -> String {
    format!("{pou}_STEP")
}

/// An element: the chart it is on, for a macro step has one of its own, and its local id there.
type Key = (Option<NodeId>, u32);

/// The elements of one chart that are LD or FBD, and what goes into their hidden names.
type Drawn<'a, 'i> = (Option<NodeId>, String, Vec<Node<'a, 'i>>);

struct Transition<'a, 'i> {
    id: u32,
    /// The variable that says it fires.
    flag: String,
    node: Node<'a, 'i>,
    rank: (u32, f64),
    /// The steps that must all be active for it to fire.
    from: Vec<String>,
    to: Vec<String>,
}

/// What one step asks of an action.
struct Association {
    step: String,
    qualifier: String,
    duration: String,
}

enum Work {
    Variable(String),
    Body(Vec<String>),
}

struct Action {
    work: Work,
    associations: Vec<Association>,
}

struct Chart<'a, 'i> {
    pou: &'a str,
    /// The POU itself, for the types of its variables.
    node: Node<'a, 'i>,
    nodes: HashMap<Key, Node<'a, 'i>>,
    out: Converted,
}

pub(super) fn convert<'a, 'i>(
    pou: Node<'a, 'i>,
    body: Node<'a, 'i>,
    name: &'a str,
    kind: &str,
) -> Result<Converted> {
    if kind == "function" {
        return Err(format!(
            "{name}: a function keeps nothing from one call to the next, so it cannot be a chart"
        ));
    }
    let mut drawn = Vec::new();
    let mut others = Vec::new();
    gather(body, name, &mut drawn, &mut others)?;
    let mut chart = Chart {
        pou: name,
        node: pou,
        nodes: HashMap::new(),
        out: Converted::default(),
    };
    for node in &drawn {
        if chart.nodes.insert(key(*node)?, *node).is_some() {
            return Err(format!(
                "{name}, line {}: two elements have the same local id",
                line(*node)
            ));
        }
    }
    let of = |tag: &'static str| drawn.iter().filter(move |n| n.tag_name().name() == tag);

    let mut steps = Vec::new();
    let mut initial = Vec::new();
    let mut seen = HashSet::new();
    for step in of("step") {
        let step_name = named(*step)?;
        if !is_name(&step_name) {
            return Err(format!(
                "{name}, line {}: {step_name:?} cannot be the name of a step",
                line(*step)
            ));
        }
        if !seen.insert(step_name.to_uppercase()) {
            return Err(format!("{name}: two steps are named {step_name}"));
        }
        // The first step of a macro step waits until something leads there.
        if flag(*step, "initialStep") && step.parent() == Some(body) {
            initial.push(step_name.clone());
        }
        steps.push(step_name);
    }
    if initial.is_empty() {
        return Err(format!("{name}: no step is the initial one"));
    }

    let transitions = chart.transitions(&drawn, &steps)?;
    let mut lines = vec!["_sfc_passed := EMU_TIME() - _sfc_last;".to_owned()];
    lines.push("_sfc_last := EMU_TIME();".into());
    for step in &steps {
        lines.push(format!(
            "IF {step}.X THEN {step}.T := {step}.T + _sfc_passed; END_IF;"
        ));
    }
    chart.out.statements.extend(lines);
    chart.decide(pou, &transitions, &others)?;
    chart.change(&steps, &initial, &transitions);
    let mut blocks: Vec<Node> = of("actionBlock").copied().collect();
    blocks.sort_by(|a, b| {
        place(*a, "y")
            .total_cmp(&place(*b, "y"))
            .then(place(*a, "x").total_cmp(&place(*b, "x")))
    });
    let actions = chart.actions(pou, &blocks)?;
    for (index, action) in actions.iter().enumerate() {
        chart.act(index + 1, action)?;
    }

    for step in &steps {
        chart.hide(step.clone(), &step_type(name));
        chart.hide(format!("_sfc_in_{step}"), "BOOL");
        chart.hide(format!("_sfc_out_{step}"), "BOOL");
    }
    for transition in &transitions {
        chart.hide(transition.flag.clone(), "BOOL");
    }
    chart.hide("_sfc_started".into(), "BOOL");
    chart.hide("_sfc_last".into(), "TIME");
    chart.hide("_sfc_passed".into(), "TIME");
    Ok(chart.out)
}

impl<'a, 'i> Chart<'a, 'i> {
    fn hide(&mut self, name: String, kind: &str) {
        self.out.hidden.push((name, kind.to_owned()));
    }

    fn push(&mut self, statement: String) {
        self.out.statements.push(statement);
    }

    /// The element `link` starts at, on the chart that `near` is on.
    fn source(&self, near: Node<'a, 'i>, link: &Link) -> Result<Node<'a, 'i>> {
        let id = link.from;
        self.nodes
            .get(&(chart_of(near), id))
            .copied()
            .ok_or_else(|| format!("{}: no step or transition has the local id {id}", self.pou))
    }

    /// The step that a step or a macro step is entered at, or left at.
    fn step(&self, node: Node<'a, 'i>, entered: bool) -> Result<Node<'a, 'i>> {
        if node.tag_name().name() != "macroStep" {
            return Ok(node);
        }
        let inside: Vec<Node> = inside(node)
            .into_iter()
            .flat_map(|n| n.children())
            .collect();
        let followed: HashSet<u32> = inside
            .iter()
            .filter(|n| n.tag_name().name() != "actionBlock")
            .flat_map(|n| inputs(*n))
            .map(|link| link.from)
            .collect();
        let mut ends = Vec::new();
        for step in inside {
            if matches!(step.tag_name().name(), "step" | "macroStep")
                && (if entered {
                    inputs(step).is_empty()
                } else {
                    !followed.contains(&id(step)?)
                })
            {
                ends.push(step);
            }
        }
        match ends[..] {
            [step] => self.step(step, entered),
            _ => Err(format!(
                "{}, line {}: a macro step needs one step that {}, and has {}",
                self.pou,
                line(node),
                if entered {
                    "follows nothing"
                } else {
                    "nothing follows"
                },
                ends.len()
            )),
        }
    }

    /// The elements tagged `wanted` that lead to `node`, through the lines tagged `through`.
    fn before(
        &self,
        node: Node<'a, 'i>,
        wanted: &str,
        through: [&str; 2],
        passed: &mut HashSet<Key>,
    ) -> Result<Vec<Node<'a, 'i>>> {
        let mut found = Vec::new();
        for link in inputs(node) {
            let source = self.source(node, &link)?;
            let tag = source.tag_name().name();
            if tag == wanted {
                found.push(source);
            } else if tag == "macroStep" && wanted == "step" {
                found.push(self.step(source, false)?);
            } else if through.contains(&tag) {
                if passed.insert(key(source)?) {
                    found.extend(self.before(source, wanted, through, passed)?);
                }
            } else {
                return Err(format!(
                    "{}, line {}: a <{}> cannot follow a <{tag}> here: steps and transitions \
                     take turns",
                    self.pou,
                    line(node),
                    node.tag_name().name()
                ));
            }
        }
        Ok(found)
    }

    /// The transitions in the order they are decided in.
    fn transitions(
        &self,
        drawn: &[Node<'a, 'i>],
        steps: &[String],
    ) -> Result<Vec<Transition<'a, 'i>>> {
        let mut leads: HashMap<Key, Vec<String>> = HashMap::new();
        for node in drawn {
            let target = match node.tag_name().name() {
                "step" | "macroStep" => named(self.step(*node, true)?)?,
                "jumpStep" => {
                    let target = attr(*node, "targetName").unwrap_or("");
                    steps
                        .iter()
                        .find(|s| s.eq_ignore_ascii_case(target))
                        .cloned()
                        .ok_or_else(|| {
                            format!(
                                "{}, line {}: a jump to {target:?}, which is no step",
                                self.pou,
                                line(*node)
                            )
                        })?
                }
                _ => continue,
            };
            for transition in self.before(
                *node,
                "transition",
                ["selectionConvergence", "simultaneousDivergence"],
                &mut HashSet::new(),
            )? {
                let to = leads.entry(key(transition)?).or_default();
                if !to.contains(&target) {
                    to.push(target.clone());
                }
            }
        }
        let mut transitions = Vec::new();
        for node in drawn.iter().filter(|n| n.tag_name().name() == "transition") {
            let id = id(*node)?;
            let mut from = Vec::new();
            for step in self.before(
                *node,
                "step",
                ["selectionDivergence", "simultaneousConvergence"],
                &mut HashSet::new(),
            )? {
                from.push(named(step)?);
            }
            if from.is_empty() {
                return Err(format!(
                    "{}, line {}: a transition follows no step",
                    self.pou,
                    line(*node)
                ));
            }
            // A tool that has no priority to write may write 0.
            let priority = attr(*node, "priority")
                .and_then(|p| p.parse().ok())
                .filter(|p| *p > 0)
                .unwrap_or(u32::MAX);
            transitions.push(Transition {
                id,
                flag: format!("_sfc_{}t{id}", scope(*node)),
                node: *node,
                rank: (priority, place(*node, "x")),
                from,
                to: leads.remove(&key(*node)?).unwrap_or_default(),
            });
        }
        transitions.sort_by(|a, b| {
            a.rank
                .0
                .cmp(&b.rank.0)
                .then(a.rank.1.total_cmp(&b.rank.1))
                .then(a.id.cmp(&b.id))
        });
        Ok(transitions)
    }

    /// Which transitions fire in this scan: one flag each.
    fn decide(
        &mut self,
        pou: Node<'a, 'i>,
        transitions: &[Transition<'a, 'i>],
        others: &[Drawn<'a, 'i>],
    ) -> Result<()> {
        let mut networks = HashMap::new();
        for (chart, scope, nodes) in others {
            let mut network = network(nodes.iter().copied(), self.pou, scope, false)?;
            network.run()?;
            networks.insert(*chart, network);
        }
        let mut conditions = Vec::new();
        let mut converted: HashSet<String> = HashSet::new();
        for transition in transitions {
            let at = line(transition.node);
            let condition = child(transition.node, "condition");
            let negated = condition.is_some_and(|c| flag(c, "negated"));
            let content = condition.and_then(first_element).filter(|c| !is_blank(*c));
            // The statements to run before the condition, only where the transition can fire.
            let mut first = Vec::new();
            let text = match content.map(|c| (c.tag_name().name(), c)) {
                Some(("inline", inline)) => match first_element(inline) {
                    Some(st) if st.tag_name().name() == "ST" => expression(&text_of(st)),
                    Some(list) if list.tag_name().name() == "IL" => {
                        let name = format!("{}_is", transition.flag);
                        self.hide(name.clone(), "BOOL");
                        first = self.condition(list, &name)?;
                        name
                    }
                    _ => {
                        return Err(format!(
                            "{}, line {at}: an inline condition must be ST or IL",
                            self.pou
                        ));
                    }
                },
                Some(("reference", reference)) => {
                    let name = named(reference)?;
                    let body = definition(pou, "transitions", "transition", &name);
                    match body.map(|b| (b.tag_name().name(), b)) {
                        // Not a transition of the POU: a variable.
                        None => name,
                        Some(("ST", st)) => {
                            let text = text_of(st);
                            match single(&text, &name) {
                                Some(text) => text,
                                None => {
                                    if converted.insert(name.to_uppercase()) {
                                        self.hide(name.clone(), "BOOL");
                                    }
                                    first.push(text);
                                    name
                                }
                            }
                        }
                        Some(("LD" | "FBD", graphic)) => {
                            if converted.insert(name.to_uppercase()) {
                                self.hide(name.clone(), "BOOL");
                                let body = self.drawn(graphic, &format!("{name}_"))?;
                                self.out.statements.extend(body);
                            }
                            name
                        }
                        Some(("IL", list)) => {
                            // Its body goes before every use; its variables are declared once.
                            let known = self.out.hidden.len();
                            first = self.condition(list, &name)?;
                            if converted.insert(name.to_uppercase()) {
                                self.hide(name.clone(), "BOOL");
                            } else {
                                self.out.hidden.truncate(known);
                            }
                            name
                        }
                        Some((other, _)) => {
                            return Err(format!(
                                "{}: transition {name} is in {other}, which is not supported",
                                self.pou
                            ));
                        }
                    }
                }
                Some(("connectionPointIn" | "connection", _)) => {
                    let point = condition.and_then(|c| child(c, "connectionPointIn"));
                    let links = links(point.or(condition));
                    let network = networks
                        .get_mut(&chart_of(transition.node))
                        .ok_or_else(|| format!("{}, line {at}: no chart", self.pou))?;
                    network.wanted.extend(links.iter().map(|l| l.from));
                    let value = network.input(&links)?;
                    both(value.guard, Some(value.text)).unwrap_or_default()
                }
                _ => {
                    self.out.warnings.push(format!(
                        "{}, line {at}: a transition has no condition, so it never fires",
                        self.pou
                    ));
                    conditions.push(("FALSE".into(), first));
                    continue;
                }
            };
            conditions.push((negate(&text, negated), first));
        }
        for network in others
            .iter()
            .filter_map(|(chart, ..)| networks.remove(chart))
        {
            let chart = network.finish();
            self.out.warnings.extend(chart.warnings);
            self.out.hidden.extend(chart.hidden);
            self.out.statements.extend(chart.statements);
        }

        for (index, (transition, (condition, first))) in
            transitions.iter().zip(conditions).enumerate()
        {
            let mut enabled: Vec<String> =
                transition.from.iter().map(|s| format!("{s}.X")).collect();
            for earlier in &transitions[..index] {
                if earlier.from.iter().any(|s| transition.from.contains(s)) {
                    enabled.push(format!("NOT {}", earlier.flag));
                }
            }
            let flag = &transition.flag;
            self.push(format!("{flag} := FALSE;"));
            self.push(format!("IF {} THEN", enabled.join(" AND ")));
            self.out.statements.extend(first);
            self.push(format!("    {flag} := {condition};"));
            self.push("END_IF;".into());
        }
        Ok(())
    }

    /// Leaves the steps before the transitions that fire, then enters the ones after them.
    fn change(&mut self, steps: &[String], initial: &[String], transitions: &[Transition<'a, 'i>]) {
        let fired = |of: &dyn Fn(&Transition<'a, 'i>) -> bool| {
            let flags: Vec<&str> = transitions
                .iter()
                .filter(|t| of(t))
                .map(|t| t.flag.as_str())
                .collect();
            if flags.is_empty() {
                "FALSE".to_owned()
            } else {
                flags.join(" OR ")
            }
        };
        let mut lines = Vec::new();
        for step in steps {
            let mut entered = fired(&|t| t.to.contains(step));
            if initial.contains(step) {
                entered.push_str(" OR NOT _sfc_started");
            }
            lines.push(format!("_sfc_in_{step} := {entered};"));
            lines.push(format!(
                "_sfc_out_{step} := {};",
                fired(&|t| t.from.contains(step))
            ));
            lines.push(format!(
                "IF _sfc_out_{step} THEN {step}.X := FALSE; END_IF;"
            ));
            lines.push(format!(
                "IF _sfc_in_{step} THEN {step}.X := TRUE; {step}.T := T#0s; END_IF;"
            ));
        }
        lines.push("_sfc_started := TRUE;".into());
        self.out.statements.extend(lines);
    }

    /// The statements of a condition in IL, which leave it in `name`.
    fn condition(&mut self, list: Node<'a, 'i>, name: &str) -> Result<Vec<String>> {
        let scope = format!("{}_", name.trim_start_matches('_'));
        self.listed(list, &scope, Exit::Into(name))
    }

    /// The statements of an IL body of the chart's own.
    fn listed(&mut self, list: Node<'a, 'i>, scope: &str, exit: Exit<'_>) -> Result<Vec<String>> {
        let converted = instructions(self.node, list, scope, exit)?;
        self.out.hidden.extend(converted.hidden);
        Ok(converted.statements)
    }

    /// The statements of an LD or FBD body of the chart's own.
    fn drawn(&mut self, graphic: Node<'a, 'i>, scope: &str) -> Result<Vec<String>> {
        let converted = graphical(graphic, self.pou, scope, false)?;
        self.out.warnings.extend(converted.warnings);
        self.out.hidden.extend(converted.hidden);
        Ok(converted.statements)
    }

    fn body(&mut self, body: Node<'a, 'i>, scope: &str, what: &str) -> Result<Work> {
        let statements = match body.tag_name().name() {
            "ST" => vec![text_of(body).trim_matches('\n').to_owned()],
            "LD" | "FBD" => self.drawn(body, scope)?,
            "IL" => self.listed(body, scope, Exit::Body)?,
            other => {
                return Err(format!(
                    "{}: {what} is in {other}, which is not supported",
                    self.pou
                ));
            }
        };
        let returns = statements.iter().any(|s| {
            s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|word| word.eq_ignore_ascii_case("RETURN"))
        });
        if returns {
            self.out.warnings.push(format!(
                "{}: RETURN in {what} ends the scan of the whole chart, not only of the action",
                self.pou
            ));
        }
        Ok(Work::Body(statements))
    }

    /// What the action blocks control, each action once, in the order of the chart.
    fn actions(&mut self, pou: Node<'a, 'i>, blocks: &[Node<'a, 'i>]) -> Result<Vec<Action>> {
        let mut actions: Vec<Action> = Vec::new();
        let mut known: BTreeMap<String, usize> = BTreeMap::new();
        for block in blocks {
            let mut steps = Vec::new();
            for link in inputs(*block) {
                let step = self.source(*block, &link)?;
                if step.tag_name().name() != "step" {
                    return Err(format!(
                        "{}, line {}: an action block must be connected to a step",
                        self.pou,
                        line(*block)
                    ));
                }
                steps.push(named(step)?);
            }
            for action in children(*block, "action") {
                let at = line(action);
                let index = if let Some(reference) = child(action, "reference") {
                    let name = named(reference)?;
                    match known.get(&name.to_uppercase()) {
                        Some(index) => *index,
                        None => {
                            let work = match definition(pou, "actions", "action", &name) {
                                Some(body) => {
                                    self.body(body, &format!("{name}_"), &format!("action {name}"))?
                                }
                                None => Work::Variable(name.clone()),
                            };
                            known.insert(name.to_uppercase(), actions.len());
                            actions.push(Action {
                                work,
                                associations: Vec::new(),
                            });
                            actions.len() - 1
                        }
                    }
                } else if let Some(body) = child(action, "inline").and_then(first_element) {
                    let scope = format!("a{}_", actions.len() + 1);
                    let work =
                        self.body(body, &scope, &format!("the inline action of line {at}"))?;
                    actions.push(Action {
                        work,
                        associations: Vec::new(),
                    });
                    actions.len() - 1
                } else {
                    self.out.warnings.push(format!(
                        "{}, line {at}: an action that names nothing was left out",
                        self.pou
                    ));
                    continue;
                };
                let qualifier = attr(action, "qualifier").unwrap_or("N").to_uppercase();
                let duration = attr(action, "duration").unwrap_or("").trim();
                if duration.is_empty()
                    && matches!(qualifier.as_str(), "L" | "D" | "SD" | "DS" | "SL")
                {
                    return Err(format!(
                        "{}, line {at}: an action with the qualifier {qualifier} needs a duration",
                        self.pou
                    ));
                }
                for step in &steps {
                    actions[index].associations.push(Association {
                        step: step.clone(),
                        qualifier: qualifier.clone(),
                        duration: time_literal(duration),
                    });
                }
            }
        }
        if let Some(defined) = child(pou, "actions") {
            for action in children(defined, "action") {
                let name = named(action)?;
                if !known.contains_key(&name.to_uppercase()) {
                    self.out.warnings.push(format!(
                        "{}: action {name} is in no action block, so it was left out",
                        self.pou
                    ));
                }
            }
        }
        Ok(actions)
    }

    /// The action control of the standard, and what the action does while it is on.
    fn act(&mut self, number: usize, action: &Action) -> Result<()> {
        let stored = format!("_sfc_a{number}_stored");
        let mut on = Vec::new();
        let mut set = Vec::new();
        let mut resets = Vec::new();
        let mut timed = Vec::new();
        for (index, association) in action.associations.iter().enumerate() {
            let Association {
                step,
                qualifier,
                duration,
            } = association;
            match qualifier.as_str() {
                "" | "N" => on.push(format!("{step}.X")),
                "L" => on.push(format!("({step}.X AND {step}.T < {duration})")),
                "D" => on.push(format!("({step}.X AND {step}.T >= {duration})")),
                "P" | "P1" => on.push(format!("_sfc_in_{step}")),
                "P0" => on.push(format!("_sfc_out_{step}")),
                "S" => set.push(format!("{step}.X")),
                "DS" => set.push(format!("({step}.X AND {step}.T >= {duration})")),
                "R" => resets.push(format!("{step}.X")),
                "SD" | "SL" => {
                    let latch = format!("_sfc_a{number}_{index}_on");
                    let timer = format!("_sfc_a{number}_{index}_time");
                    self.hide(latch.clone(), "BOOL");
                    self.hide(timer.clone(), "TON");
                    self.push(format!("IF {step}.X THEN {latch} := TRUE; END_IF;"));
                    on.push(if qualifier == "SD" {
                        format!("{timer}.Q")
                    } else {
                        format!("({latch} AND NOT {timer}.Q)")
                    });
                    timed.push((latch, timer, duration));
                }
                other => {
                    return Err(format!(
                        "{}: {other:?} is not a qualifier of an action",
                        self.pou
                    ));
                }
            }
        }
        if !set.is_empty() {
            self.hide(stored.clone(), "BOOL");
            self.push(format!(
                "IF {} THEN {stored} := TRUE; END_IF;",
                set.join(" OR ")
            ));
            on.push(stored.clone());
        }
        if !resets.is_empty() {
            let cleared: Vec<String> = timed
                .iter()
                .map(|(latch, _, _)| latch)
                .chain((!set.is_empty()).then_some(&stored))
                .map(|latch| format!(" {latch} := FALSE;"))
                .collect();
            if !cleared.is_empty() {
                self.push(format!(
                    "IF {} THEN{} END_IF;",
                    resets.join(" OR "),
                    cleared.concat()
                ));
            }
        }
        for (latch, timer, duration) in &timed {
            self.push(format!("{timer}(IN := {latch}, PT := {duration});"));
        }
        let mut control = if on.is_empty() {
            "FALSE".to_owned()
        } else {
            on.join(" OR ")
        };
        if !resets.is_empty() {
            control = format!("({control}) AND NOT ({})", resets.join(" OR "));
        }
        match &action.work {
            Work::Variable(name) => self.push(format!("{name} := {control};")),
            Work::Body(statements) => {
                self.push(format!("IF {control} THEN"));
                self.out.statements.extend(statements.iter().cloned());
                self.push("END_IF;".into());
            }
        }
        Ok(())
    }
}

/// The elements of the chart `body`, and of the macro steps on it, to `drawn`; the LD and FBD
/// of each to `others`.
fn gather<'a, 'i>(
    body: Node<'a, 'i>,
    pou: &str,
    drawn: &mut Vec<Node<'a, 'i>>,
    others: &mut Vec<Drawn<'a, 'i>>,
) -> Result<()> {
    let (elements, rest): (Vec<Node>, Vec<Node>) = body
        .children()
        .filter(|n| n.is_element())
        .partition(|n| TAGS.contains(&n.tag_name().name()));
    others.push((Some(body.id()), scope(body), rest));
    for element in elements {
        drawn.push(element);
        if element.tag_name().name() == "macroStep" {
            let chart = inside(element).ok_or_else(|| {
                format!(
                    "{pou}, line {}: a macro step has no chart inside",
                    line(element)
                )
            })?;
            gather(chart, pou, drawn, others)?;
        }
    }
    Ok(())
}

/// The chart inside a macro step.
fn inside<'a, 'i>(macro_step: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    child(macro_step, "body")
        .and_then(first_element)
        .filter(|chart| chart.tag_name().name() == "SFC")
}

/// What keeps the hidden names of a chart in a macro step apart from those of the others.
fn scope(node: Node<'_, '_>) -> String {
    let mut macros: Vec<String> = node
        .ancestors()
        .filter(|n| n.tag_name().name() == "macroStep")
        .map(|n| match attr(n, "name").filter(|name| is_name(name)) {
            Some(name) => format!("{name}_"),
            None => format!("m{}_", attr(n, "localId").unwrap_or("")),
        })
        .collect();
    macros.reverse();
    macros.concat()
}

fn chart_of(node: Node<'_, '_>) -> Option<NodeId> {
    node.parent().map(|chart| chart.id())
}

fn key(node: Node<'_, '_>) -> Result<Key> {
    Ok((chart_of(node), id(node)?))
}

fn id(node: Node<'_, '_>) -> Result<u32> {
    attr(node, "localId")
        .and_then(|id| id.parse().ok())
        .ok_or_else(|| {
            format!(
                "line {}: a <{}> without a local id",
                line(node),
                node.tag_name().name()
            )
        })
}

fn place(node: Node<'_, '_>, axis: &str) -> f64 {
    child(node, "position")
        .and_then(|p| attr(p, axis))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0)
}

/// Every connection into `node`; a convergence has several points.
fn inputs(node: Node<'_, '_>) -> Vec<Link> {
    children(node, "connectionPointIn")
        .flat_map(|point| links(Some(point)))
        .collect()
}

/// The body, in its language, of the action or the transition `name` of the POU.
fn definition<'a, 'i>(
    pou: Node<'a, 'i>,
    list: &str,
    tag: &str,
    name: &str,
) -> Option<Node<'a, 'i>> {
    child(pou, list)?
        .children()
        .filter(|n| n.tag_name().name() == tag)
        .find(|n| attr(*n, "name").is_some_and(|n| n.eq_ignore_ascii_case(name)))
        .and_then(|n| child(n, "body"))
        .and_then(first_element)
}

/// Whether a condition is there for its form alone: no text yet, or nothing but a comment.
fn is_blank(content: Node<'_, '_>) -> bool {
    match content.tag_name().name() {
        "inline" => tokens(&text_of(content), "").is_ok_and(|tokens| tokens.len() == 1),
        "reference" => attr(content, "name") == Some(""),
        _ => false,
    }
}

/// A condition as tools write it, `:= a AND b;` or `a AND b`, without the comments that would
/// run into what follows it.
fn expression(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect();
    let text = lines.join("\n");
    let text = text.trim().trim_end_matches(';').trim_end();
    text.strip_prefix(":=").unwrap_or(text).trim().to_owned()
}

/// The condition of a transition's ST body, unless it takes several statements.
fn single(text: &str, name: &str) -> Option<String> {
    let text = text.trim();
    if text.starts_with(":=") {
        return Some(expression(text));
    }
    let assigned = text
        .get(..name.len())
        .filter(|start| start.eq_ignore_ascii_case(name))
        .map(|_| text[name.len()..].trim_start())
        .filter(|rest| rest.starts_with(":="));
    let text = expression(assigned.unwrap_or(text));
    (!text.contains(';')).then_some(text)
}
