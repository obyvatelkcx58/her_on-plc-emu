use roxmltree::Node;

use crate::{Output, Result, attr, child, children, first_element, flag, line, named};

/// The ST spelling of the type in `node`, a `<type>` or `<baseType>`.
pub(crate) fn type_text(node: Node<'_, '_>) -> Result<String> {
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
pub(crate) fn value_text(node: Node<'_, '_>) -> Result<String> {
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

pub(crate) fn data_type_block(out: &mut Output, data_types: Node<'_, '_>) -> Result<()> {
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
pub(crate) fn var_blocks(out: &mut Output, holder: Node<'_, '_>, pou: &str) -> Result<()> {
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
