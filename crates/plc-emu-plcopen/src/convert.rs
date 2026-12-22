use std::collections::HashSet;

use plc_emu_st::il::{self, Exit};
use roxmltree::{Document, Node};

use crate::{
    Conversion, Converted, Error, Result, attr, child, children, data_type_block, first_element,
    graphical, named, sfc, text_of, type_text, value_text, var_blocks,
};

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

#[derive(Debug, Default)]
pub(crate) struct Output {
    text: String,
    pub(crate) warnings: Vec<String>,
    pub(crate) globals: HashSet<String>,
}

impl Output {
    pub(crate) fn line(&mut self, line: &str) {
        self.text.push_str(line);
        self.text.push('\n');
    }
}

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
pub(crate) fn instructions(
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
pub(crate) fn time_literal(text: &str) -> String {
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
