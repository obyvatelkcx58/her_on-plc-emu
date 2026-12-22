use std::collections::BTreeMap;

use crate::{
    Error, Pos,
    ast::{Language, Pou, Unit},
    il_writer::{Body, IlWriter},
    lexer::{self, Tok},
    machine::{Machine, NoHost},
    parser::parse,
};

/// A file with its bodies in IL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversion {
    /// The text of the file.
    pub il: String,
    /// What stayed Structured Text, and why, for people.
    pub warnings: Vec<String>,
}

/// Converts the bodies in Structured Text of the file `source`; `file` names it in messages.
pub fn convert(source: &str, file: &str) -> Result<Conversion, Error> {
    let unit = parse(source, file)?;
    let spelled = spelling(source, file)?;
    let builds = build(&unit).is_ok();
    let mut bodies: Vec<(&Pou, Option<&Pou>)> = Vec::new();
    for pou in &unit.pous {
        bodies.push((pou, None));
        bodies.extend(pou.methods.iter().map(|method| (method, Some(pou))));
    }
    let (mut edits, mut warnings) = (Vec::new(), Vec::new());
    for (pou, class) in bodies {
        let mut warn = |pos: Pos, what: String| {
            warnings.push(format!("{file}:{}:{}: {what}", pos.line, pos.col));
        };
        if pou.source.from == pou.source.to || pou.source.language == Language::Il {
            continue;
        }
        if pou.source.language == Language::Chart {
            warn(pou.pos, format!("{} is a chart, and stays one", pou.label));
            continue;
        }
        let done = edits.len();
        let body = IlWriter::new(&unit, &spelled, pou, class).body(&pou.body);
        let converted = body.and_then(|body| {
            edits.extend(in_place(source, pou, &body));
            let il = parse(&apply(source, &edits), file)
                .map_err(|error| format!("its IL does not read back: {}", error.message))?;
            if builds {
                build(&il).map_err(|error| format!("its IL does not build: {}", error.message))?;
            }
            Ok(body.warnings)
        });
        match converted {
            Ok(warnings) => warnings.into_iter().for_each(|(pos, what)| warn(pos, what)),
            Err(why) => {
                edits.truncate(done);
                let what = format!("{} stays Structured Text: {why}", pou.label);
                warn(pou.pos, what);
            }
        }
    }
    Ok(Conversion {
        il: apply(source, &edits),
        warnings,
    })
}

pub(super) fn build(unit: &Unit) -> Result<Machine, Error> {
    Machine::build(&[unit], &[], &mut NoHost::default())
}

/// The words of `source` as it spells them, by their places: the tree has them in upper case.
fn spelling(source: &str, file: &str) -> Result<BTreeMap<Pos, String>, Error> {
    let lines: Vec<&str> = source.split('\n').collect();
    let words = lexer::spans(source, file)?.into_iter();
    Ok(words
        .filter(|(tok, ..)| matches!(tok, Tok::Word(_) | Tok::Typed(_)))
        .map(|(_, from, to)| {
            let word = { lines[from.line as usize - 1].chars() }
                .skip(from.col as usize - 1)
                .take((to.col - from.col) as usize)
                .filter(|c| *c != '#')
                .collect();
            (from, word)
        })
        .collect())
}

// -------------------------------------------------------------------- places in the source

/// What takes the place of the bytes from the first to the second of the source.
type Edit = (usize, usize, String);

/// The edits that put the lines of `body` where that of `pou` is, and the variables they need
/// after those it has.
fn in_place(source: &str, pou: &Pou, body: &Body) -> Vec<Edit> {
    let [head, from, to] =
        [pou.source.head, pou.source.from, pou.source.to].map(|pos| offset(source, pos));
    let (open, blanks) = match indent(source, from) {
        Some(blanks) => ("", blanks),
        None => ("\n", ""),
    };
    let lines = body.lines.join(&format!("\n{blanks}"));
    let tail = indent(source, to).unwrap_or_default();
    let mut edits = vec![(from, to, format!("{open}{lines}\n{tail}"))];
    if !body.vars.is_empty() {
        let blanks = indent(source, offset(source, pou.pos)).unwrap_or_default();
        let vars: String = { body.vars.iter() }
            .map(|(name, ty)| format!("{blanks}    {name} : {ty};\n"))
            .collect();
        let (at, open) = match indent(source, head) {
            Some(before) => (head - before.len(), ""),
            None => (head, "\n"),
        };
        let block = format!("{open}{blanks}VAR\n{vars}{blanks}END_VAR\n");
        edits.push((at, at, block));
    }
    edits
}

/// `source` with `edits`.
fn apply(source: &str, edits: &[Edit]) -> String {
    let mut edits: Vec<&Edit> = edits.iter().collect();
    edits.sort();
    let (mut out, mut done) = (String::new(), 0);
    for (from, to, text) in edits {
        out.push_str(&source[done..*from]);
        out.push_str(text);
        done = *to;
    }
    out + &source[done..]
}

/// The byte of `source` at `pos`.
fn offset(source: &str, pos: Pos) -> usize {
    let line: usize = { source.split_inclusive('\n') }
        .take(pos.line as usize - 1)
        .map(str::len)
        .sum();
    let col: usize = { source[line..].chars() }
        .take(pos.col as usize - 1)
        .map(char::len_utf8)
        .sum();
    line + col
}

/// The blanks before the byte `at`, when nothing else is before it on its line.
fn indent(source: &str, at: usize) -> Option<&str> {
    let line = source[..at].rfind('\n').map_or(0, |end| end + 1);
    let before = &source[line..at];
    before.trim().is_empty().then_some(before)
}
