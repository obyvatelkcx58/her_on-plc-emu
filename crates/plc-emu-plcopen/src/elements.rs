use roxmltree::Node;

use crate::{attr, child, children, flag, line, text_of};

/// A connection into a pin: the element it comes from, and which of its outputs.
#[derive(Debug, Clone)]
pub(crate) struct Link {
    pub(crate) from: u32,
    pub(crate) output: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct Pin {
    pub(crate) name: String,
    pub(crate) negated: bool,
    pub(crate) edge: Edge,
    pub(crate) links: Vec<Link>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edge {
    None,
    Rising,
    Falling,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    LeftRail,
    RightRail,
    Contact,
    Coil,
    Block,
    InVariable,
    OutVariable,
    InOutVariable,
    Connector,
    Continuation,
    Return,
    Jump,
    Label,
    Unsupported,
}

#[derive(Debug, Clone)]
pub(crate) struct Element {
    pub(crate) kind: Kind,
    pub(crate) tag: String,
    pub(crate) order: u32,
    pub(crate) y: f64,
    pub(crate) x: f64,
    /// The variable of a contact or a coil, or the expression of a variable element.
    pub(crate) text: String,
    pub(crate) negated: bool,
    pub(crate) negated_out: bool,
    pub(crate) edge: Edge,
    pub(crate) storage: String,
    pub(crate) inputs: Vec<Link>,
    /// Of a block: its name, instance, input, in-out and output pins.
    pub(crate) type_name: String,
    pub(crate) instance: Option<String>,
    pub(crate) pins_in: Vec<Pin>,
    pub(crate) pins_in_out: Vec<Pin>,
    pub(crate) pins_out: Vec<(String, bool)>,
    /// Of a connector, a continuation, a jump or a label.
    pub(crate) label: String,
    pub(crate) line: u32,
}

pub(crate) fn links(point: Option<Node<'_, '_>>) -> Vec<Link> {
    let Some(point) = point else {
        return Vec::new();
    };
    children(point, "connection")
        .filter_map(|c| {
            let from = attr(c, "refLocalId")?.parse().ok()?;
            let output = attr(c, "formalParameter")
                .filter(|p| !p.is_empty())
                .map(str::to_owned);
            Some(Link { from, output })
        })
        .collect()
}

fn edge_of(node: Node<'_, '_>) -> Edge {
    match attr(node, "edge") {
        Some("rising") => Edge::Rising,
        Some("falling") => Edge::Falling,
        _ => Edge::None,
    }
}

fn pins(block: Node<'_, '_>, list: &str) -> Vec<Pin> {
    let Some(list) = child(block, list) else {
        return Vec::new();
    };
    children(list, "variable")
        .map(|v| Pin {
            name: attr(v, "formalParameter").unwrap_or("").to_owned(),
            negated: flag(v, "negated"),
            edge: edge_of(v),
            links: links(child(v, "connectionPointIn")),
        })
        .collect()
}

pub(crate) fn element(node: Node<'_, '_>) -> Option<(u32, Element)> {
    let tag = node.tag_name().name();
    let kind = match tag {
        "leftPowerRail" => Kind::LeftRail,
        "rightPowerRail" => Kind::RightRail,
        "contact" => Kind::Contact,
        "coil" => Kind::Coil,
        "block" => Kind::Block,
        "inVariable" => Kind::InVariable,
        "outVariable" => Kind::OutVariable,
        "inOutVariable" => Kind::InOutVariable,
        "connector" => Kind::Connector,
        "continuation" => Kind::Continuation,
        "return" => Kind::Return,
        "jump" => Kind::Jump,
        "label" => Kind::Label,
        "comment" | "error" | "actionBlock" => return None,
        _ => Kind::Unsupported,
    };
    let id = attr(node, "localId")?.parse().ok()?;
    let position = child(node, "position");
    let coordinate = |name| {
        position
            .and_then(|p| attr(p, name))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0)
    };
    let text = child(node, "variable")
        .or_else(|| child(node, "expression"))
        .map(text_of)
        .unwrap_or_default();
    let element = Element {
        kind,
        tag: tag.to_owned(),
        order: attr(node, "executionOrderId")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        y: coordinate("y"),
        x: coordinate("x"),
        text: text.trim().to_owned(),
        negated: flag(node, "negated") || flag(node, "negatedIn"),
        negated_out: flag(node, "negatedOut"),
        edge: edge_of(node),
        storage: attr(node, "storage").unwrap_or("none").to_owned(),
        inputs: links(child(node, "connectionPointIn")),
        type_name: attr(node, "typeName").unwrap_or("").to_owned(),
        instance: attr(node, "instanceName")
            .filter(|i| !i.is_empty())
            .map(str::to_owned),
        pins_in: pins(node, "inputVariables"),
        pins_in_out: pins(node, "inOutVariables"),
        pins_out: child(node, "outputVariables")
            .map(|list| {
                children(list, "variable")
                    .map(|v| {
                        (
                            attr(v, "formalParameter").unwrap_or("").to_owned(),
                            flag(v, "negated"),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default(),
        label: attr(node, "label")
            .or(attr(node, "name"))
            .unwrap_or("")
            .to_owned(),
        line: line(node),
    };
    Some((id, element))
}
