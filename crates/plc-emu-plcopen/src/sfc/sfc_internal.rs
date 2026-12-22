use std::collections::{HashMap, HashSet};

use plc_emu_st::{lexer::tokens, parser::is_name};
use roxmltree::{Node, NodeId};

use crate::{
    Converted, Link, Result, attr, child, children, first_element, flag, line, links, named,
    sfc::{Drawn, Key},
    text_of,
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
pub(crate) fn step_type(pou: &str) -> String {
    format!("{pou}_STEP")
}

pub(super) struct Chart<'a, 'i> {
    pub(super) pou: &'a str,
    /// The POU itself, for the types of its variables.
    pub(super) node: Node<'a, 'i>,
    nodes: HashMap<Key, Node<'a, 'i>>,
    pub(super) out: Converted,
}

pub(crate) fn convert<'a, 'i>(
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
    pub(super) fn hide(&mut self, name: String, kind: &str) {
        self.out.hidden.push((name, kind.to_owned()));
    }

    pub(super) fn push(&mut self, statement: String) {
        self.out.statements.push(statement);
    }

    /// The element `link` starts at, on the chart that `near` is on.
    pub(super) fn source(&self, near: Node<'a, 'i>, link: &Link) -> Result<Node<'a, 'i>> {
        let id = link.from;
        self.nodes
            .get(&(chart_of(near), id))
            .copied()
            .ok_or_else(|| format!("{}: no step or transition has the local id {id}", self.pou))
    }

    /// The step that a step or a macro step is entered at, or left at.
    pub(super) fn step(&self, node: Node<'a, 'i>, entered: bool) -> Result<Node<'a, 'i>> {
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
    pub(super) fn before(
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
pub(super) fn scope(node: Node<'_, '_>) -> String {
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

pub(super) fn chart_of(node: Node<'_, '_>) -> Option<NodeId> {
    node.parent().map(|chart| chart.id())
}

pub(super) fn key(node: Node<'_, '_>) -> Result<Key> {
    Ok((chart_of(node), id(node)?))
}

pub(super) fn id(node: Node<'_, '_>) -> Result<u32> {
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

pub(super) fn place(node: Node<'_, '_>, axis: &str) -> f64 {
    child(node, "position")
        .and_then(|p| attr(p, axis))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0)
}

/// Every connection into `node`; a convergence has several points.
pub(super) fn inputs(node: Node<'_, '_>) -> Vec<Link> {
    children(node, "connectionPointIn")
        .flat_map(|point| links(Some(point)))
        .collect()
}

/// The body, in its language, of the action or the transition `name` of the POU.
pub(super) fn definition<'a, 'i>(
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
pub(super) fn is_blank(content: Node<'_, '_>) -> bool {
    match content.tag_name().name() {
        "inline" => tokens(&text_of(content), "").is_ok_and(|tokens| tokens.len() == 1),
        "reference" => attr(content, "name") == Some(""),
        _ => false,
    }
}

/// A condition as tools write it, `:= a AND b;` or `a AND b`, without the comments that would
/// run into what follows it.
pub(super) fn expression(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect();
    let text = lines.join("\n");
    let text = text.trim().trim_end_matches(';').trim_end();
    text.strip_prefix(":=").unwrap_or(text).trim().to_owned()
}

/// The condition of a transition's ST body, unless it takes several statements.
pub(super) fn single(text: &str, name: &str) -> Option<String> {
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
