//! What the program has built in is what the repository holds: a vendor for each file of
//! `vendors`, a library for each file of `st`. Each one is named by hand where it is built in,
//! and a file that is only put in its folder is not.

use std::{collections::BTreeSet, path::Path, process::Command};

/// The files of the repository's `folder`, by their names without the extension.
fn files(folder: &str) -> BTreeSet<String> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(folder);
    let entries = std::fs::read_dir(&folder);
    let entries = entries.unwrap_or_else(|error| panic!("{}: {error}", folder.display()));
    let name = |entry: std::io::Result<std::fs::DirEntry>| {
        let path = entry.expect("a directory entry").path();
        let name = path.file_stem().and_then(|name| name.to_str());
        name.expect("a name").to_owned()
    };
    entries.map(name).collect()
}

/// What `plc-emu` lists for `command`: the first word of each line that is not indented.
fn listed(command: &str) -> BTreeSet<String> {
    let output = Command::new(env!("CARGO_BIN_EXE_plc-emu"))
        .arg(command)
        .output()
        .expect("the program");
    assert!(output.status.success(), "plc-emu {command}");
    let text = String::from_utf8(output.stdout).expect("text");
    let names = text.lines().filter(|line| !line.starts_with(' '));
    let names = names.filter_map(|line| line.split_whitespace().next());
    names.map(str::to_owned).collect()
}

#[test]
fn what_is_built_in_is_what_the_repository_holds() {
    assert_eq!(listed("vendors"), files("vendors"));
    let libraries = files("resources/st")
        .into_iter()
        .map(|name| format!("lib:{name}"));
    assert_eq!(listed("libraries"), libraries.collect());
}
