use std::collections::{HashMap, HashSet};

use plc_emu_st::jumps;
use roxmltree::Node;

use crate::{Edge, Element, Kind, Link, Result, element};

/// An expression, and the condition it is only meaningful under: the `EN` of a function.
#[derive(Debug, Clone)]
pub(crate) struct Expr {
    pub(crate) text: String,
    pub(crate) guard: Option<String>,
}

impl Expr {
    fn plain(text: impl Into<String>) -> Expr {
        Expr {
            text: text.into(),
            guard: None,
        }
    }
}

pub(crate) fn both(a: Option<String>, b: Option<String>) -> Option<String> {
    match (a, b) {
        (Some(a), Some(b)) if a == b => Some(a),
        (Some(a), Some(b)) => Some(format!("({a}) AND ({b})")),
        (a, b) => a.or(b),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Busy,
    Done,
}

#[derive(Debug, Default)]
pub(crate) struct Converted {
    pub(crate) statements: Vec<String>,
    pub(crate) hidden: Vec<(String, String)>,
    pub(crate) warnings: Vec<String>,
}

pub(crate) struct Network<'a> {
    pou: &'a str,
    /// Keeps the hidden names of the bodies of one POU apart.
    scope: &'a str,
    in_function: bool,
    elements: HashMap<u32, Element>,
    connectors: HashMap<String, u32>,
    state: HashMap<u32, State>,
    /// What a coil passes on: the power that came to it.
    passed: HashMap<u32, Expr>,
    edges: HashSet<String>,
    /// What is read from outside of the network: the conditions of a chart.
    pub(crate) wanted: HashSet<u32>,
    out: Converted,
}

pub(crate) fn graphical(
    body: Node<'_, '_>,
    pou: &str,
    scope: &str,
    in_function: bool,
) -> Result<Converted> {
    let nodes = body.children().filter(|n| n.is_element());
    let mut network = network(nodes, pou, scope, in_function)?;
    network.run()?;
    Ok(network.finish())
}

pub(crate) fn network<'a, 'x, 'i: 'x>(
    nodes: impl Iterator<Item = Node<'x, 'i>>,
    pou: &'a str,
    scope: &'a str,
    in_function: bool,
) -> Result<Network<'a>> {
    let mut network = Network {
        pou,
        scope,
        in_function,
        elements: HashMap::new(),
        connectors: HashMap::new(),
        state: HashMap::new(),
        passed: HashMap::new(),
        edges: HashSet::new(),
        wanted: HashSet::new(),
        out: Converted::default(),
    };
    for node in nodes {
        if let Some((id, element)) = element(node) {
            if element.kind == Kind::Connector {
                network.connectors.insert(element.label.clone(), id);
            }
            if element.kind == Kind::Unsupported {
                network.out.warnings.push(format!(
                    "{pou}, line {}: <{}> is not supported and was left out",
                    element.line, element.tag
                ));
            }
            if network.elements.insert(id, element).is_some() {
                return Err(format!("{pou}: two elements have the local id {id}"));
            }
        }
    }
    Ok(network)
}

/// The arguments of a call, name and value each, and the condition its `EN` puts on it.
type Arguments = (Vec<(String, String)>, Option<String>);

impl Network<'_> {
    /// Emits everything the network does: coils, written variables, function blocks, returns.
    pub(crate) fn run(&mut self) -> Result<()> {
        // A jump or a label without an order has only its place to go by.
        let leads = |e: &Element| matches!(e.kind, Kind::Jump | Kind::Label);
        let ordered = self.elements.values().any(|e| e.order > 0)
            && !self.elements.values().any(|e| leads(e) && e.order == 0);
        let mut sinks: Vec<(u32, &Element)> = self
            .elements
            .iter()
            .filter(|(_, e)| match e.kind {
                Kind::Coil | Kind::OutVariable | Kind::Return => true,
                Kind::Jump | Kind::Label => true,
                Kind::InOutVariable => !e.inputs.is_empty(),
                Kind::Block => e.instance.is_some(),
                _ => false,
            })
            .map(|(id, e)| (*id, e))
            .collect();
        sinks.sort_by(|(a_id, a), (b_id, b)| {
            let key = |e: &Element| {
                if ordered {
                    (e.order == 0, e.order)
                } else {
                    (false, 0)
                }
            };
            key(a)
                .cmp(&key(b))
                .then(a.y.total_cmp(&b.y))
                .then(a.x.total_cmp(&b.x))
                .then(a_id.cmp(b_id))
        });
        // The part each label begins: a new one begins after a jump, too.
        let mut labels = HashMap::new();
        let mut part = 0;
        for (_, element) in sinks.iter().filter(|(_, e)| leads(e)) {
            part += 1;
            if element.kind == Kind::Label {
                labels.insert(element.label.to_uppercase(), part);
            }
        }
        let sinks: Vec<u32> = sinks.into_iter().map(|(id, _)| id).collect();
        let next = format!("_ld_{}at", self.scope);
        let mut parts = Vec::new();
        let mut made = Vec::new();
        for id in sinks {
            let element = self.element(id)?;
            let (kind, line) = (element.kind, element.line);
            if kind == Kind::Jump {
                let (label, inputs) = (element.label.clone(), element.inputs.clone());
                match labels.get(&label.to_uppercase()) {
                    Some(to) => {
                        let power = self.input(&inputs)?;
                        let steps = jumps::jump(&next, parts.len(), *to).join(" ");
                        let statement = format!("IF {} THEN {steps} END_IF;", power.text);
                        self.emit(power.guard, vec![statement]);
                        made.push((parts.len(), *to));
                    }
                    None => self.out.warnings.push(format!(
                        "{}, line {line}: a jump to {label:?}, which no label is named, was left \
                         out",
                        self.pou
                    )),
                }
            }
            if matches!(kind, Kind::Jump | Kind::Label) {
                parts.push(self.part());
            } else {
                self.ensure(id)?;
            }
        }
        parts.push(self.part());
        let lines = jumps::arrange(&next, parts, &made);
        self.out.statements = lines.into_iter().map(|(_, line)| line).collect();
        if !made.is_empty() {
            self.out.hidden.push((next, "INT".into()));
        }
        Ok(())
    }

    /// The statements since the last jump or label.
    fn part(&mut self) -> Vec<jumps::Line> {
        let statements = std::mem::take(&mut self.out.statements);
        statements.into_iter().map(|line| (0, line)).collect()
    }

    pub(crate) fn finish(mut self) -> Converted {
        for (id, element) in &self.elements {
            if element.kind == Kind::Block && element.instance.is_none() && !self.used(*id) {
                self.out.warnings.push(format!(
                    "{}, line {}: the result of {} is not used, so it is not computed",
                    self.pou, element.line, element.type_name
                ));
            }
        }
        self.out
    }

    fn element(&self, id: u32) -> Result<&Element> {
        self.elements
            .get(&id)
            .ok_or_else(|| format!("{}: nothing has the local id {id}", self.pou))
    }

    fn used(&self, id: u32) -> bool {
        self.wanted.contains(&id)
            || self.elements.values().any(|e| {
                e.inputs
                    .iter()
                    .chain(
                        e.pins_in
                            .iter()
                            .chain(&e.pins_in_out)
                            .flat_map(|p| &p.links),
                    )
                    .any(|l| l.from == id)
            })
    }

    fn emit(&mut self, guard: Option<String>, statements: Vec<String>) {
        match guard {
            None => self.out.statements.extend(statements),
            Some(guard) => {
                self.out.statements.push(format!("IF {guard} THEN"));
                self.out
                    .statements
                    .extend(statements.into_iter().map(|s| format!("    {s}")));
                self.out.statements.push("END_IF;".into());
            }
        }
    }

    /// A hidden `R_TRIG` or `F_TRIG`, fed `clock` once a scan; its output.
    fn edge(&mut self, key: String, edge: Edge, clock: &Expr) -> String {
        let instance = format!("_edge_{}{key}", self.scope);
        if self.edges.insert(instance.clone()) {
            if self.in_function {
                self.out.warnings.push(format!(
                    "{}: an edge in a function cannot be detected, since a function keeps \
                     nothing from one call to the next",
                    self.pou
                ));
            }
            let kind = if edge == Edge::Rising {
                "R_TRIG"
            } else {
                "F_TRIG"
            };
            self.out.hidden.push((instance.clone(), kind.to_owned()));
            self.emit(
                clock.guard.clone(),
                vec![format!("{instance}(CLK := {});", clock.text)],
            );
        }
        format!("{instance}.Q")
    }

    /// The power or value that comes through `links`: the `OR` of them, in a ladder.
    pub(crate) fn input(&mut self, links: &[Link]) -> Result<Expr> {
        match links {
            [] => Ok(Expr::plain("FALSE")),
            [one] => self.source(one),
            many => {
                let mut texts = Vec::new();
                let mut guard = None;
                for link in many {
                    let expr = self.source(link)?;
                    guard = both(guard, expr.guard);
                    texts.push(expr.text);
                }
                Ok(Expr {
                    text: format!("({})", texts.join(" OR ")),
                    guard,
                })
            }
        }
    }

    /// What the element a link starts at gives.
    fn source(&mut self, link: &Link) -> Result<Expr> {
        let element = self.element(link.from)?.clone();
        match element.kind {
            Kind::LeftRail => Ok(Expr::plain("TRUE")),
            Kind::Contact => {
                let power = self.input(&element.inputs)?;
                let mut term = match element.edge {
                    Edge::None => element.text.clone(),
                    edge => self.edge(
                        link.from.to_string(),
                        edge,
                        &Expr::plain(element.text.clone()),
                    ),
                };
                if element.negated {
                    term = format!("NOT {term}");
                }
                let text = if power.text == "TRUE" {
                    term
                } else {
                    format!("({} AND {term})", power.text)
                };
                Ok(Expr {
                    text,
                    guard: power.guard,
                })
            }
            Kind::Coil => {
                self.ensure(link.from)?;
                match self.passed.get(&link.from) {
                    Some(expr) => Ok(expr.clone()),
                    // In a loop back to itself: what it has, from the scan before.
                    None => Ok(Expr::plain(element.text.clone())),
                }
            }
            Kind::InVariable => Ok(Expr::plain(negate(&element.text, element.negated))),
            Kind::InOutVariable => {
                if !element.inputs.is_empty() {
                    self.ensure(link.from)?;
                }
                Ok(Expr::plain(negate(&element.text, element.negated_out)))
            }
            Kind::Continuation => {
                let connector = *self.connectors.get(&element.label).ok_or_else(|| {
                    format!("{}: no connector is named {}", self.pou, element.label)
                })?;
                let inputs = self.element(connector)?.inputs.clone();
                self.input(&inputs)
            }
            Kind::Block => self.block_output(link.from, &element, link.output.as_deref()),
            other => Err(format!(
                "{}, line {}: a {other:?} gives nothing to connect to",
                self.pou, element.line
            )),
        }
    }

    fn block_output(&mut self, id: u32, block: &Element, output: Option<&str>) -> Result<Expr> {
        let output = output
            .map(str::to_owned)
            .or_else(|| {
                block
                    .pins_out
                    .iter()
                    .find(|(name, _)| name != "ENO")
                    .map(|(name, _)| name.clone())
            })
            .unwrap_or_else(|| "OUT".into());
        let negated = block
            .pins_out
            .iter()
            .any(|(name, negated)| *name == output && *negated);
        let en = block
            .pins_in
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case("EN"))
            .cloned();
        if output.eq_ignore_ascii_case("ENO") {
            if let Some(instance) = &block.instance {
                self.ensure(id)?;
                return Ok(Expr::plain(negate(&format!("{instance}.ENO"), negated)));
            }
            return match en {
                Some(en) if !en.links.is_empty() => {
                    let en = self.input(&en.links)?;
                    Ok(Expr {
                        text: negate(&en.text, negated),
                        guard: en.guard,
                    })
                }
                _ => Ok(Expr::plain(negate("TRUE", negated))),
            };
        }
        if let Some(instance) = &block.instance {
            self.ensure(id)?;
            return Ok(Expr::plain(negate(
                &format!("{instance}.{output}"),
                negated,
            )));
        }
        // A function: an expression, only meaningful when its EN is on.
        let (args, guard) = self.arguments(id, block)?;
        let text = if block.type_name.eq_ignore_ascii_case("MOVE") && args.len() == 1 {
            args[0].1.clone()
        } else {
            let list: Vec<String> = args
                .iter()
                .map(|(name, value)| {
                    if name.is_empty() {
                        value.clone()
                    } else {
                        format!("{name} := {value}")
                    }
                })
                .collect();
            format!("{}({})", block.type_name, list.join(", "))
        };
        Ok(Expr {
            text: negate(&text, negated),
            guard,
        })
    }

    /// The arguments of a block's call, with what its `EN` and its inputs depend on.
    fn arguments(&mut self, id: u32, block: &Element) -> Result<Arguments> {
        let mut guard = None;
        let mut args = Vec::new();
        for pin in block.pins_in.iter().chain(&block.pins_in_out) {
            if pin.links.is_empty() {
                continue;
            }
            let value = self.input(&pin.links)?;
            if pin.name.eq_ignore_ascii_case("EN") {
                if value.text != "TRUE" {
                    guard = both(guard, Some(value.text));
                }
                guard = both(guard, value.guard);
                continue;
            }
            guard = both(guard, value.guard.clone());
            let mut text = value.text.clone();
            if pin.edge != Edge::None {
                text = self.edge(format!("{id}_{}", pin.name), pin.edge, &value);
            }
            args.push((pin.name.clone(), negate(&text, pin.negated)));
        }
        Ok((args, guard))
    }

    /// Emits the statement of a coil, a variable that is written, a function block or a
    /// return, after what it reads.
    fn ensure(&mut self, id: u32) -> Result<()> {
        if self.state.contains_key(&id) {
            return Ok(());
        }
        self.state.insert(id, State::Busy);
        let element = self.element(id)?.clone();
        match element.kind {
            Kind::Coil => {
                let power = self.input(&element.inputs)?;
                let target = &element.text;
                let statements = match (element.storage.as_str(), element.edge) {
                    ("set" | "S", _) => {
                        vec![format!("IF {} THEN {target} := TRUE; END_IF;", power.text)]
                    }
                    ("reset" | "R", _) => {
                        vec![format!("IF {} THEN {target} := FALSE; END_IF;", power.text)]
                    }
                    (_, Edge::None) => vec![format!(
                        "{target} := {};",
                        negate(&power.text, element.negated)
                    )],
                    (_, edge) => {
                        let pulse = self.edge(id.to_string(), edge, &power);
                        vec![format!("{target} := {};", negate(&pulse, element.negated))]
                    }
                };
                self.emit(power.guard.clone(), statements);
                self.passed.insert(id, power);
            }
            Kind::OutVariable | Kind::InOutVariable => {
                let value = self.input(&element.inputs)?;
                let statement = format!(
                    "{} := {};",
                    element.text,
                    negate(&value.text, element.negated)
                );
                self.emit(value.guard, vec![statement]);
            }
            Kind::Return => {
                let value = self.input(&element.inputs)?;
                let statement = format!("IF {} THEN RETURN; END_IF;", value.text);
                self.emit(value.guard, vec![statement]);
            }
            Kind::Block => {
                if let Some(instance) = element.instance.clone() {
                    let (args, guard) = self.arguments(id, &element)?;
                    let list: Vec<String> = args
                        .iter()
                        .map(|(name, value)| format!("{name} := {value}"))
                        .collect();
                    self.emit(guard, vec![format!("{instance}({});", list.join(", "))]);
                }
            }
            _ => {}
        }
        self.state.insert(id, State::Done);
        Ok(())
    }
}

pub(crate) fn negate(text: &str, negated: bool) -> String {
    if negated {
        format!("NOT ({text})")
    } else {
        text.to_owned()
    }
}
