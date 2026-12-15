//! The scenarios of the example sites (`examples/*/tests`), run as a test: each starts its site on
//! free ports, all at once, and every step of every one must hold.

use std::path::{Path, PathBuf};

fn scenarios(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        .map(|entry| entry.expect("a directory entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
        .collect();
    files.sort();
    files
}

#[test]
fn the_examples_behave() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut files = Vec::new();
    for entry in std::fs::read_dir(&examples).expect("the examples") {
        let tests = entry.expect("a directory entry").path().join("tests");
        if tests.is_dir() {
            files.extend(scenarios(&tests));
        }
    }
    assert!(!files.is_empty(), "no scenarios in {}", examples.display());
    let runs: Vec<_> = files
        .into_iter()
        .map(|path| {
            std::thread::spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .expect("a runtime");
                let outcome = runtime.block_on(plc_emu::scenario::run(&path));
                (path, outcome)
            })
        })
        .collect();
    let mut failures = Vec::new();
    for run in runs {
        let (path, outcome) = run.join().expect("a scenario's thread");
        match outcome {
            Ok(outcome) => failures.extend(outcome.failed),
            Err(error) => failures.push(format!("{}: {error:#}", path.display())),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
