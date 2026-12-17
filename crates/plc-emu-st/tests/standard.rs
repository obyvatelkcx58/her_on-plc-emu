//! The languages of IEC 61131-3, chapter by chapter: small programs in `standard/*.st` with what
//! they have to come to, each run as it is written and once more converted to Instruction List.
//!
//! In those files the comments that begin a line say what to check:
//!
//! - `//# what it shows` begins a case: its text goes on to the next one;
//! - `//= P.level = 5` is what a variable is after a scan; `%QX0.1` is one at that address;
//! - `//> 3` runs so many scans, 100 ms apart, instead of one;
//! - `//! level := 'high'; -> STRING` is text that has to be refused when it stands in the place of
//!   this line, before the program runs or while it does, with a message that has `STRING` in it.

use plc_emu_st::{Direct, Host, Machine, Resolver, Type, Value, parse, to_il};

/// A host that has a variable at every direct address, and no others.
#[derive(Default)]
struct Bench {
    cells: Vec<(String, Value)>,
    now_ms: i64,
}

impl Resolver for Bench {
    fn name(&mut self, _: &str) -> Option<(u32, Type)> {
        None
    }

    fn direct(&mut self, address: &Direct, ty: Option<&Type>) -> Result<(u32, Type), String> {
        let ty = ty.cloned().unwrap_or(match address.size {
            Some('X') | None => Type::Bool,
            Some('D') => Type::DINT,
            Some(_) => Type::INT,
        });
        let name = address.to_string();
        let known = self.cells.iter().position(|(known, _)| *known == name);
        let id = known.unwrap_or_else(|| {
            self.cells.push((name, ty.zero()));
            self.cells.len() - 1
        });
        Ok((id as u32, ty))
    }
}

impl Host for Bench {
    fn load(&mut self, id: u32, path: &[usize]) -> Value {
        let whole = &self.cells[id as usize].1;
        let found = path.iter().try_fold(whole, |value, index| match value {
            Value::Array(items) => items.get(*index),
            _ => None,
        });
        found.cloned().unwrap_or_default()
    }

    fn store(&mut self, id: u32, path: &[usize], value: Value) {
        let mut slot = &mut self.cells[id as usize].1;
        for index in path {
            let Value::Array(items) = slot else { return };
            slot = &mut items[*index];
        }
        *slot = value;
    }

    fn now_ms(&mut self) -> i64 {
        self.now_ms
    }
}

/// Builds a program and runs it.
fn run(source: &str, scans: i64) -> Result<(Machine, Bench), String> {
    let mut bench = Bench::default();
    let unit = parse(source, "case.st").map_err(|error| error.to_string())?;
    let machine = Machine::build(&[&unit], &[], &mut bench);
    let mut machine = machine.map_err(|error| error.to_string())?;
    machine.start(&mut bench);
    for scan in 0..scans {
        bench.now_ms = scan * 100;
        machine
            .scan(&mut bench)
            .map_err(|error| error.to_string())?;
    }
    Ok((machine, bench))
}

fn to_list(source: &str) -> Result<String, String> {
    let converted = to_il::convert(source, "case.st").map_err(|error| error.to_string())?;
    Ok(converted.il)
}

/// Runs every case of a chapter, and says all that is wrong.
fn check(chapter: &str) {
    let mut wrong = Vec::new();
    let cases = chapter.split("//# ").skip(1);
    for case in cases {
        let (name, text) = case.split_once('\n').unwrap_or((case, ""));
        let mut scans = 1;
        let (mut wanted, mut refused) = (Vec::new(), Vec::new());
        // The directives are comments of the program: lines stay where they are.
        for (at, line) in text.lines().enumerate() {
            let line = line.trim_start();
            if let Some(count) = line.strip_prefix("//> ") {
                scans = count.trim().parse().unwrap();
            } else if let Some(want) = line.strip_prefix("//= ") {
                let (path, value) = want.split_once(" =").unwrap();
                wanted.push((path, value.trim()));
            } else if let Some(refusal) = line.strip_prefix("//! ") {
                refused.push((at, refusal.split_once(" -> ").unwrap()));
            }
        }
        for as_list in [false, true] {
            let form = ["", ", in IL"][usize::from(as_list)];
            let source = match as_list {
                false => Ok(text.to_owned()),
                true => to_list(text),
            };
            match source.and_then(|source| run(&source, scans)) {
                Err(error) => wrong.push(format!("{name}{form}: {error}")),
                Ok((machine, bench)) => {
                    for (path, want) in &wanted {
                        let at_address = bench.cells.iter().find(|(known, _)| known == path);
                        let found = at_address.map(|(_, value)| value.clone());
                        let found = found.or_else(|| machine.watch(path));
                        let found = found.map_or("not there".into(), |value| value.to_string());
                        if found != *want {
                            wrong.push(format!("{name}{form}: {path} is {found}, not {want}"));
                        }
                    }
                }
            }
        }
        for (at, (instead, why)) in &refused {
            let lines = text.lines().enumerate();
            let source: Vec<&str> = lines
                .map(|(line, text)| if line == *at { *instead } else { text })
                .collect();
            match run(&source.join("\n"), scans) {
                Ok(_) => wrong.push(format!("{name}: {instead} is accepted")),
                Err(error) if !error.contains(why) => {
                    wrong.push(format!("{name}: {instead} -> {error}"));
                }
                Err(_) => {}
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

macro_rules! chapters {
    ($($name:ident),+) => {
        $(
            #[test]
            fn $name() {
                check(include_str!(concat!("standard/", stringify!($name), ".st")));
            }
        )+
    };
}

chapters!(
    literals,
    types,
    variables,
    functions,
    blocks,
    classes,
    charts,
    configurations,
    namespaces,
    lists,
    statements,
    beyond
);
