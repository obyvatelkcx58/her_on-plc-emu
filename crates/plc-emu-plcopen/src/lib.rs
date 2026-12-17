//! PLCopen XML to Structured Text.
//!
//! PLCopen XML (TC6 XML, IEC 61131-10) is the file format most IEC 61131-3 tools export a
//! project to: Beremiz and OpenPLC Editor keep projects in it, CODESYS, TwinCAT and others
//! export to it. This crate turns one into Structured Text that `plc-emu-st` runs:
//!
//! - data types, pointers among them, global variables, and the configuration (resources,
//!   tasks, program instances, access paths and `VAR_CONFIG`);
//! - POUs with an ST body, as they are;
//! - POUs drawn in ladder diagram (LD) or function block diagram (FBD): every rung or network
//!   becomes statements. A contact is an `AND` of the power that comes to it, parallel branches
//!   an `OR`; a coil an assignment (`S` and `R` coils an `IF`); a function an expression; a
//!   function block a call; edges a hidden `R_TRIG` or `F_TRIG`. Elements are evaluated in
//!   their execution order where the file gives one, and otherwise top to bottom, left to
//!   right, each after what it reads. A loop reads the value of the previous scan. A jump goes
//!   to its label, forwards or backwards, as [`plc_emu_st::jumps`] says;
//! - programs and function blocks drawn as a sequential function chart (SFC): every step
//!   becomes a variable of its name with `X`, whether it is active, and `T`, for how long it
//!   has been. In a scan the transitions are decided first, all on the steps that were active,
//!   then the steps change, then the actions run. Among alternatives the transition with the
//!   lowest `priority` wins, then the leftmost. A macro step runs the chart inside it.
//!   Conditions are inline ST or IL, named transitions or LD and FBD elements on the chart;
//!   actions take every qualifier of the standard (`N`, `R`, `S`, `L`, `D`, `P`, `SD`, `DS`,
//!   `SL`, `P1`, `P0`) and are a boolean variable or a body in ST, IL, LD or FBD. A body runs
//!   while its action is on, with no extra scan after it goes off;
//! - POUs in instruction list (IL), as [`plc_emu_st::il`] converts them. A transition in IL
//!   takes the current result at its end, unless it stores to its own name.
//!
//! A chart that is not drawn right is not converted, nor is IL with a mistake in it: such a POU
//! is kept with its interface and an empty body, and a warning says so.
//!
//! ```
//! let xml = r#"<project xmlns="http://www.plcopen.org/xml/tc6_0201"><types><dataTypes/><pous>
//!   <pou name="Main" pouType="program">
//!     <interface><localVars><variable name="n"><type><INT/></type></variable></localVars></interface>
//!     <body><ST><xhtml:p xmlns:xhtml="http://www.w3.org/1999/xhtml">n := n + 1;</xhtml:p></ST></body>
//!   </pou></pous></types></project>"#;
//! let converted = plc_emu_plcopen::to_st(xml, "main.xml").unwrap();
//! assert!(converted.st.contains("PROGRAM Main"));
//! assert!(converted.st.contains("n := n + 1;"));
//! ```

use std::collections::{HashMap, HashSet};

use plc_emu_st::{
    il::{self, Exit},
    jumps,
};
use roxmltree::{Document, Node};

mod sfc;

/// The Structured Text a PLCopen file comes to, and what could not be converted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversion {
    /// The program text.
    pub st: String,
    /// What was left out or changed, for people.
    pub warnings: Vec<String>,
}

/// Why a file could not be converted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// The file.
    pub file: String,
    /// What is wrong, and where.
    pub message: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.file, self.message)
    }
}

impl std::error::Error for Error {}

type Result<T> = std::result::Result<T, String>;

/// Converts the PLCopen XML `xml`; `file` names it in messages.
pub fn to_st(xml: &str, file: &str) -> std::result::Result<Conversion, Error> {
    let error = |message: String| Error {
        file: file.to_owned(),
        message,
    };
    let document = Document::parse(xml).map_err(|e| error(e.to_string()))?;
    let project = document.root_element();
    if project.tag_name().name() != "project" {
        return Err(error(
            "this is not a PLCopen XML project: its root is not <project>".into(),
        ));
    }
    let mut out = Output::default();
    out.line(&format!("(* Converted from {file} by plc-emu. *)"));
    if let Some(types) = child(project, "types") {
        if let Some(data_types) = child(types, "dataTypes") {
            data_type_block(&mut out, data_types).map_err(error)?;
        }
        if let Some(pous) = child(types, "pous") {
            for pou in children(pous, "pou") {
                convert_pou(&mut out, pou).map_err(error)?;
            }
        }
    }
    if let Some(instances) = child(project, "instances")
        && let Some(configurations) = child(instances, "configurations")
    {
        for configuration in children(configurations, "configuration") {
            convert_configuration(&mut out, configuration).map_err(error)?;
        }
    }
    Ok(Conversion {
        st: out.text,
        warnings: out.warnings,
    })
}

// ------------------------------------------------------------------------------------ helpers

#[derive(Debug, Default)]
struct Output {
    text: String,
    warnings: Vec<String>,
    globals: HashSet<String>,
}

impl Output {
    fn line(&mut self, line: &str) {
        self.text.push_str(line);
        self.text.push('\n');
    }
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children()
        .find(|n| n.is_element() && n.tag_name().name() == name)
}

fn children<'a, 'i: 'a>(
    node: Node<'a, 'i>,
    name: &'a str,
) -> impl Iterator<Item = Node<'a, 'i>> + 'a {
    node.children()
        .filter(move |n| n.is_element() && n.tag_name().name() == name)
}

fn first_element<'a, 'i>(node: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.is_element())
}

/// The text inside a node, CDATA and markup of `xhtml:p` included.
fn text_of(node: Node<'_, '_>) -> String {
    node.descendants()
        .filter(|n| n.is_text())
        .map(|n| n.text().unwrap_or(""))
        .collect()
}

fn attr<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attribute(name)
}

fn flag(node: Node<'_, '_>, name: &str) -> bool {
    matches!(node.attribute(name), Some("true" | "1"))
}

fn named(node: Node<'_, '_>) -> Result<String> {
    attr(node, "name").map(str::to_owned).ok_or_else(|| {
        format!(
            "line {}: a <{}> without a name",
            line(node),
            node.tag_name().name()
        )
    })
}

fn line(node: Node<'_, '_>) -> u32 {
    node.document().text_pos_at(node.range().start).row
}

// -------------------------------------------------------------------------- types and values

/// The ST spelling of the type in `node`, a `<type>` or `<baseType>`.
fn type_text(node: Node<'_, '_>) -> Result<String> {
    let inner = first_element(node).ok_or_else(|| format!("line {}: an empty type", line(node)))?;
    let name = inner.tag_name().name();
    Ok(match name {
        "BOOL" | "SINT" | "INT" | "DINT" | "LINT" | "USINT" | "UINT" | "UDINT" | "ULINT"
        | "REAL" | "LREAL" | "TIME" | "LTIME" | "BYTE" | "WORD" | "DWORD" | "LWORD" | "DATE"
        | "TOD" | "DT" | "LDATE" | "LTOD" | "LDT" | "CHAR" | "WCHAR" => name.to_owned(),
        "string" | "wstring" => {
            let base = if name == "string" {
                "STRING"
            } else {
                "WSTRING"
            };
            match attr(inner, "length") {
                Some(length) => format!("{base}[{length}]"),
                None => base.to_owned(),
            }
        }
        "derived" => named(inner)?,
        "array" => {
            let bounds: Vec<String> = children(inner, "dimension")
                .map(|d| {
                    format!(
                        "{}..{}",
                        attr(d, "lower").unwrap_or("0"),
                        attr(d, "upper").unwrap_or("0")
                    )
                })
                .collect();
            let base = child(inner, "baseType").ok_or("an array without a base type")?;
            format!("ARRAY [{}] OF {}", bounds.join(", "), type_text(base)?)
        }
        "subrangeSigned" | "subrangeUnsigned" => {
            let range = child(inner, "range").ok_or("a subrange without a range")?;
            let base = child(inner, "baseType").ok_or("a subrange without a base type")?;
            format!(
                "{}({}..{})",
                type_text(base)?,
                attr(range, "lower").unwrap_or("0"),
                attr(range, "upper").unwrap_or("0")
            )
        }
        "enum" => {
            let values = child(inner, "values").ok_or("an enumeration without values")?;
            let names: Vec<String> = children(values, "value")
                .map(named)
                .collect::<Result<_>>()?;
            format!("({})", names.join(", "))
        }
        "struct" => {
            let mut text = String::from("STRUCT\n");
            for member in children(inner, "variable") {
                text.push_str(&format!("        {};\n", declaration(member, true)?));
            }
            text.push_str("    END_STRUCT");
            text
        }
        "pointer" => {
            let base = child(inner, "baseType").ok_or("a pointer without a base type")?;
            format!("POINTER TO {}", type_text(base)?)
        }
        other => return Err(format!("line {}: unknown type <{other}>", line(inner))),
    })
}

/// The ST spelling of the initial value in `node`, an `<initialValue>` or a `<value>`.
fn value_text(node: Node<'_, '_>) -> Result<String> {
    let inner =
        first_element(node).ok_or_else(|| format!("line {}: an empty value", line(node)))?;
    Ok(match inner.tag_name().name() {
        "simpleValue" => attr(inner, "value").unwrap_or("").to_owned(),
        "arrayValue" => {
            let mut items = Vec::new();
            for value in children(inner, "value") {
                let item = value_text(value)?;
                match attr(value, "repetitionValue") {
                    Some(times) => items.push(format!("{times}({item})")),
                    None => items.push(item),
                }
            }
            format!("[{}]", items.join(", "))
        }
        "structValue" => {
            let mut members = Vec::new();
            for value in children(inner, "value") {
                let member = attr(value, "member").ok_or("a structure value without a member")?;
                members.push(format!("{member} := {}", value_text(value)?));
            }
            format!("({})", members.join(", "))
        }
        other => return Err(format!("line {}: unknown value <{other}>", line(inner))),
    })
}

/// `name [AT address] : type [:= value]`, from a `<variable>`; `starts` is whether it has an
/// initial value of its own.
fn declaration(variable: Node<'_, '_>, starts: bool) -> Result<String> {
    let name = named(variable)?;
    let ty = child(variable, "type").ok_or_else(|| format!("{name} has no type"))?;
    let mut text = name;
    if let Some(address) = attr(variable, "address") {
        text.push_str(&format!(" AT {address}"));
    }
    text.push_str(&format!(" : {}", type_text(ty)?));
    if starts && let Some(init) = child(variable, "initialValue") {
        text.push_str(&format!(" := {}", value_text(init)?));
    }
    Ok(text)
}

fn data_type_block(out: &mut Output, data_types: Node<'_, '_>) -> Result<()> {
    let types: Vec<Node> = children(data_types, "dataType").collect();
    if types.is_empty() {
        return Ok(());
    }
    out.line("TYPE");
    for data_type in types {
        let name = named(data_type)?;
        let base =
            child(data_type, "baseType").ok_or_else(|| format!("type {name} has no base type"))?;
        let mut text = format!("    {name} : {}", type_text(base)?);
        if let Some(init) = child(data_type, "initialValue") {
            text.push_str(&format!(" := {}", value_text(init)?));
        }
        text.push(';');
        out.line(&text);
    }
    out.line("END_TYPE");
    out.line("");
    Ok(())
}

/// The `VAR` blocks of an `<interface>` or a list of `<globalVars>`.
fn var_blocks(out: &mut Output, holder: Node<'_, '_>, pou: &str) -> Result<()> {
    for block in holder.children().filter(|n| n.is_element()) {
        let keyword = match block.tag_name().name() {
            "inputVars" => "VAR_INPUT",
            "outputVars" => "VAR_OUTPUT",
            "inOutVars" => "VAR_IN_OUT",
            "localVars" => "VAR",
            "tempVars" => "VAR_TEMP",
            "externalVars" => "VAR_EXTERNAL",
            "globalVars" => "VAR_GLOBAL",
            // Those of a configuration are its access paths, which convert_configuration
            // writes; those of a POU name no variable they lead to.
            "accessVars" if holder.tag_name().name() == "configuration" => continue,
            "accessVars" => {
                out.warnings.push(format!(
                    "{pou}: VAR_ACCESS was left out: the file does not say what its names lead to"
                ));
                continue;
            }
            _ => continue,
        };
        let mut head = keyword.to_owned();
        for word in ["CONSTANT", "RETAIN", "PERSISTENT"] {
            if flag(block, &word.to_lowercase()) {
                head.push_str(&format!(" {word}"));
            }
        }
        if flag(block, "nonretain") {
            head.push_str(" NON_RETAIN");
        }
        let mut lines = Vec::new();
        for variable in children(block, "variable") {
            if keyword == "VAR_GLOBAL" {
                let name = named(variable)?.to_uppercase();
                if !out.globals.insert(name.clone()) {
                    out.warnings.push(format!(
                        "{pou}: the global variable {} is declared again: the first one counts",
                        named(variable)?
                    ));
                    continue;
                }
            }
            // The initial value of an external variable is that of the global one.
            let line = declaration(variable, keyword != "VAR_EXTERNAL")?;
            lines.push(format!("    {line};"));
        }
        if lines.is_empty() && keyword == "VAR_GLOBAL" {
            continue;
        }
        out.line(&head);
        for line in lines {
            out.line(&line);
        }
        out.line("END_VAR");
    }
    Ok(())
}

// ------------------------------------------------------------------------------------ POUs

fn convert_pou(out: &mut Output, pou: Node<'_, '_>) -> Result<()> {
    let name = named(pou)?;
    let kind = attr(pou, "pouType").unwrap_or("program");
    let interface = child(pou, "interface");
    let (head, end) = match kind {
        "function" => {
            let ret = interface
                .and_then(|i| child(i, "returnType"))
                .ok_or_else(|| format!("function {name} has no return type"))?;
            (
                format!("FUNCTION {name} : {}", type_text(ret)?),
                "END_FUNCTION",
            )
        }
        "functionBlock" => (format!("FUNCTION_BLOCK {name}"), "END_FUNCTION_BLOCK"),
        "program" => (format!("PROGRAM {name}"), "END_PROGRAM"),
        other => return Err(format!("POU {name}: unknown type {other}")),
    };
    let body_node = child(pou, "body").and_then(first_element);
    let language = body_node.map(|b| b.tag_name().name()).unwrap_or("none");
    let (body, hidden) = match (language, body_node) {
        ("ST", Some(st)) => (text_of(st), Vec::new()),
        ("LD" | "FBD", Some(graphic)) => {
            let converted = graphical(graphic, &name, "", kind == "function")?;
            out.warnings.extend(converted.warnings);
            (converted.statements.join("\n"), converted.hidden)
        }
        ("IL", Some(list)) => match instructions(pou, list, "", Exit::Program) {
            Ok(converted) => (converted.statements.join("\n"), converted.hidden),
            Err(why) => {
                out.warnings.push(format!("{why}; {name} was left empty"));
                (String::new(), Vec::new())
            }
        },
        ("SFC", Some(chart)) => match sfc::convert(pou, chart, &name, kind) {
            Ok(converted) => {
                out.warnings.extend(converted.warnings);
                out.line("TYPE");
                out.line(&format!("    {} : STRUCT", sfc::step_type(&name)));
                out.line("        X : BOOL;");
                out.line("        T : TIME;");
                out.line("    END_STRUCT;");
                out.line("END_TYPE");
                (converted.statements.join("\n"), converted.hidden)
            }
            Err(why) => {
                out.warnings
                    .push(format!("{why}; the chart of {name} was left empty"));
                (String::new(), Vec::new())
            }
        },
        (other, _) => {
            let what = if other == "none" { "no body" } else { other };
            out.warnings.push(format!(
                "{name}: {what} is not supported; it was left empty"
            ));
            (String::new(), Vec::new())
        }
    };
    if language != "SFC" && child(pou, "actions").is_some_and(|a| first_element(a).is_some()) {
        out.warnings.push(format!(
            "{name}: actions are not supported and were left out"
        ));
    }
    out.line(&format!(
        "(* {name}, {} *)",
        if language == "none" {
            "empty"
        } else {
            language
        }
    ));
    out.line(&head);
    if let Some(interface) = interface {
        var_blocks(out, interface, &name)?;
    }
    if !hidden.is_empty() {
        out.line("VAR");
        for (instance, kind) in hidden {
            out.line(&format!("    {instance} : {kind};"));
        }
        out.line("END_VAR");
    }
    let body = body.trim_matches('\n');
    if !body.trim().is_empty() {
        out.line(body);
    }
    out.line(end);
    out.line("");
    Ok(())
}

/// The statements of the instruction list in `list`, a body of `pou` or a part of it.
fn instructions(
    pou: Node<'_, '_>,
    list: Node<'_, '_>,
    scope: &str,
    exit: Exit<'_>,
) -> Result<Converted> {
    let name = named(pou)?;
    let is = |node: Node<'_, '_>, name: &str| {
        attr(node, "name").is_some_and(|known| known.eq_ignore_ascii_case(name))
    };
    let types = |name: &str| {
        let variable = child(pou, "interface")?
            .children()
            .flat_map(|block| children(block, "variable"))
            .find(|variable| is(*variable, name))
            .and_then(|variable| child(variable, "type"));
        let result = || {
            children(pou.parent()?, "pou")
                .find(|other| is(*other, name))
                .and_then(|function| child(child(function, "interface")?, "returnType"))
        };
        type_text(variable.or_else(result)?).ok()
    };
    let body = il::to_st(&text_of(list), &name, scope, exit, &types).map_err(|error| {
        let start = list.descendants().find(|n| n.is_text()).unwrap_or(list);
        let at = start.document().text_pos_at(start.range().start).row;
        format!(
            "{name}, line {}: {}",
            at + error.pos.line - 1,
            error.message
        )
    })?;
    Ok(Converted {
        statements: body.statements.into_iter().map(|(_, s)| s).collect(),
        hidden: body.hidden,
        warnings: Vec::new(),
    })
}

fn convert_configuration(out: &mut Output, configuration: Node<'_, '_>) -> Result<()> {
    let name = named(configuration)?;
    out.line(&format!("CONFIGURATION {name}"));
    var_blocks(out, configuration, &name)?;
    let globals = out.globals.clone();
    for resource in children(configuration, "resource") {
        // Each resource has global variables of its own.
        out.globals.clone_from(&globals);
        let resource_name = named(resource)?;
        out.line(&format!("RESOURCE {resource_name} ON PLC"));
        var_blocks(out, resource, &resource_name)?;
        for task in children(resource, "task") {
            let task_name = named(task)?;
            let mut settings = Vec::new();
            if let Some(interval) = attr(task, "interval") {
                settings.push(format!("INTERVAL := {}", time_literal(interval)));
            }
            if let Some(priority) = attr(task, "priority") {
                settings.push(format!("PRIORITY := {priority}"));
            }
            if let Some(single) = attr(task, "single").filter(|s| !s.trim().is_empty()) {
                settings.push(format!("SINGLE := {}", single.trim()));
            }
            out.line(&format!("    TASK {task_name}({});", settings.join(", ")));
            for instance in children(task, "pouInstance") {
                let type_name =
                    attr(instance, "typeName").ok_or("a program instance without a type")?;
                out.line(&format!(
                    "    PROGRAM {} WITH {task_name} : {type_name};",
                    named(instance)?
                ));
            }
        }
        for instance in children(resource, "pouInstance") {
            let type_name =
                attr(instance, "typeName").ok_or("a program instance without a type")?;
            out.line(&format!("    PROGRAM {} : {type_name};", named(instance)?));
        }
        out.line("END_RESOURCE");
    }
    if let Some(paths) = child(configuration, "accessVars") {
        out.line("VAR_ACCESS");
        for path in children(paths, "accessVariable") {
            let alias = attr(path, "alias").ok_or("an access path without an alias")?;
            let to = attr(path, "instancePathAndName")
                .ok_or_else(|| format!("the access path {alias} leads nowhere"))?;
            let ty = child(path, "type")
                .ok_or_else(|| format!("the access path {alias} has no type"))?;
            let direction = match attr(path, "direction") {
                Some("readWrite") => " READ_WRITE",
                Some("readOnly") => " READ_ONLY",
                _ => "",
            };
            out.line(&format!(
                "    {alias} : {to} : {}{direction};",
                type_text(ty)?
            ));
        }
        out.line("END_VAR");
    }
    if let Some(settings) = child(configuration, "configVars") {
        out.line("VAR_CONFIG");
        for setting in children(settings, "configVariable") {
            let path = attr(setting, "instancePathAndName")
                .ok_or("a variable of VAR_CONFIG without its path")?;
            let mut text = format!("    {path}");
            if let Some(address) = attr(setting, "address") {
                text.push_str(&format!(" AT {address}"));
            }
            let ty = child(setting, "type").ok_or_else(|| format!("{path} has no type"))?;
            text.push_str(&format!(" : {}", type_text(ty)?));
            if let Some(init) = child(setting, "initialValue") {
                text.push_str(&format!(" := {}", value_text(init)?));
            }
            text.push(';');
            out.line(&text);
        }
        out.line("END_VAR");
    }
    out.line("END_CONFIGURATION");
    out.line("");
    Ok(())
}

/// `T#100ms` stays as it is; an ISO 8601 duration such as `PT0.1S` becomes `T#100ms`.
fn time_literal(text: &str) -> String {
    let upper = text.trim().to_uppercase();
    if let Some(iso) = upper
        .strip_prefix("PT")
        .filter(|iso| iso.starts_with(|c: char| c.is_ascii_digit()))
    {
        let mut ms = 0.0;
        let mut number = String::new();
        for c in iso.chars() {
            if c.is_ascii_digit() || c == '.' {
                number.push(c);
                continue;
            }
            let n: f64 = number.parse().unwrap_or(0.0);
            number.clear();
            ms += n * match c {
                'H' => 3_600_000.0,
                'M' => 60_000.0,
                'S' => 1000.0,
                _ => 0.0,
            };
        }
        return format!("T#{}ms", ms.round() as i64);
    }
    text.trim().to_owned()
}

// ----------------------------------------------------------------------- LD and FBD networks

/// A connection into a pin: the element it comes from, and which of its outputs.
#[derive(Debug, Clone)]
struct Link {
    from: u32,
    output: Option<String>,
}

#[derive(Debug, Clone)]
struct Pin {
    name: String,
    negated: bool,
    edge: Edge,
    links: Vec<Link>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edge {
    None,
    Rising,
    Falling,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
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
struct Element {
    kind: Kind,
    tag: String,
    order: u32,
    y: f64,
    x: f64,
    /// The variable of a contact or a coil, or the expression of a variable element.
    text: String,
    negated: bool,
    negated_out: bool,
    edge: Edge,
    storage: String,
    inputs: Vec<Link>,
    /// Of a block: its name, instance, input, in-out and output pins.
    type_name: String,
    instance: Option<String>,
    pins_in: Vec<Pin>,
    pins_in_out: Vec<Pin>,
    pins_out: Vec<(String, bool)>,
    /// Of a connector, a continuation, a jump or a label.
    label: String,
    line: u32,
}

fn links(point: Option<Node<'_, '_>>) -> Vec<Link> {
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

fn element(node: Node<'_, '_>) -> Option<(u32, Element)> {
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

/// An expression, and the condition it is only meaningful under: the `EN` of a function.
#[derive(Debug, Clone)]
struct Expr {
    text: String,
    guard: Option<String>,
}

impl Expr {
    fn plain(text: impl Into<String>) -> Expr {
        Expr {
            text: text.into(),
            guard: None,
        }
    }
}

fn both(a: Option<String>, b: Option<String>) -> Option<String> {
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
struct Converted {
    statements: Vec<String>,
    hidden: Vec<(String, String)>,
    warnings: Vec<String>,
}

struct Network<'a> {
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
    wanted: HashSet<u32>,
    out: Converted,
}

fn graphical(body: Node<'_, '_>, pou: &str, scope: &str, in_function: bool) -> Result<Converted> {
    let nodes = body.children().filter(|n| n.is_element());
    let mut network = network(nodes, pou, scope, in_function)?;
    network.run()?;
    Ok(network.finish())
}

fn network<'a, 'x, 'i: 'x>(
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
    fn run(&mut self) -> Result<()> {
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

    fn finish(mut self) -> Converted {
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
    fn input(&mut self, links: &[Link]) -> Result<Expr> {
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

fn negate(text: &str, negated: bool) -> String {
    if negated {
        format!("NOT ({text})")
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_durations() {
        assert_eq!(time_literal("T#100ms"), "T#100ms");
        assert_eq!(time_literal("PT0.1S"), "T#100ms");
        assert_eq!(time_literal("PT1M30S"), "T#90000ms");
    }

    #[test]
    fn not_a_project() {
        let error = to_st("<html/>", "page.xml").unwrap_err();
        assert!(error.to_string().contains("not a PLCopen"), "{error}");
        assert!(to_st("<project", "broken.xml").is_err());
    }
}
