//! Jumps in Structured Text, which has none: what IL and ladder diagrams are converted with.
//!
//! The statements are cut into parts: one begins at every label, and one after every jump. A
//! hidden number says which part runs next. A part that a jump can skip runs only when its turn
//! has come; a jump backwards goes round a `WHILE`.

/// A statement, and the line of the source it comes from.
pub type Line = (u32, String);

/// The statements of a jump from the part `from` to the part `to`; `next` is the hidden number.
pub fn jump(next: &str, from: usize, to: usize) -> Vec<String> {
    let mut steps = vec![format!("{next} := {to};")];
    if to <= from {
        steps.push("CONTINUE;".into());
    }
    steps
}

/// The parts one after the other, with what the `jumps` between them need: from which part, and
/// to which.
pub fn arrange(next: &str, parts: Vec<Vec<Line>>, jumps: &[(usize, usize)]) -> Vec<Line> {
    let first = parts.iter().flatten().next().map_or(1, |(line, _)| *line);
    let last = parts.iter().flatten().last().map_or(1, |(line, _)| *line);
    let mut lines = Vec::new();
    for (index, part) in parts.into_iter().enumerate() {
        let skipped = jumps
            .iter()
            .any(|(from, to)| *to > index && (*from < index || to <= from));
        if !skipped || part.is_empty() {
            lines.extend(part);
            continue;
        }
        let (start, end) = (part[0].0, part[part.len() - 1].0);
        lines.push((start, format!("IF {next} <= {index} THEN")));
        lines.extend(part.into_iter().map(|(at, s)| (at, format!("    {s}"))));
        lines.push((end, "END_IF;".into()));
    }
    if jumps.is_empty() {
        return lines;
    }
    if jumps.iter().any(|(from, to)| to <= from) {
        for (_, line) in &mut lines {
            line.insert_str(0, "    ");
        }
        lines.insert(0, (first, "WHILE TRUE DO".into()));
        lines.push((last, "    EXIT;".into()));
        lines.push((last, "END_WHILE;".into()));
    }
    lines.insert(0, (first, format!("{next} := 0;")));
    lines
}
