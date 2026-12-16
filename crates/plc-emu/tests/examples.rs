//! The scenarios of the example sites (`examples/*/tests`), run as a test: each starts its site on
//! free ports, all at once, and every step of every one must hold. So it must with the devices on
//! serial lines in place of their addresses.

use std::path::{Path, PathBuf};

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        .map(|entry| entry.expect("a directory entry").path())
        .collect();
    files.sort();
    files
}

/// Runs the scenarios of the sites under `examples`, and says what did not hold.
fn failures(examples: &Path) -> Vec<String> {
    let tests = files(examples)
        .into_iter()
        .map(|example| example.join("tests"));
    let scenarios: Vec<PathBuf> = tests
        .filter(|tests| tests.is_dir())
        .flat_map(|tests| files(&tests))
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
        .collect();
    assert!(
        !scenarios.is_empty(),
        "no scenarios in {}",
        examples.display()
    );
    let runs: Vec<_> = scenarios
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
    failures
}

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

#[test]
fn the_examples_behave() {
    let failures = failures(&examples());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Copies a directory, with a serial port for each address of a site: `listen = "127.0.0.1:5020"`
/// becomes `serial = { port = "pty:5020" }`.
#[cfg(unix)]
fn on_serial_lines(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a directory");
    for file in files(from) {
        let copy = to.join(file.file_name().expect("a name"));
        if file.is_dir() {
            on_serial_lines(&file, &copy);
            continue;
        }
        let mut text = std::fs::read_to_string(&file).expect("a text file");
        if file.ends_with("site.toml") {
            let lines = text.lines().map(|line| {
                let port = line.strip_prefix("listen = \"127.0.0.1:");
                match port.and_then(|port| port.strip_suffix('"')) {
                    Some(port) => format!("serial = {{ port = \"pty:{port}\" }}\n"),
                    None => format!("{line}\n"),
                }
            });
            text = lines.collect();
            assert!(!text.contains("\nlisten") && text.contains("\nserial"));
        }
        std::fs::write(copy, text).expect("a copy");
    }
}

#[cfg(unix)]
#[test]
fn the_examples_behave_on_serial_lines() {
    let dir = std::env::temp_dir().join(format!("plc-emu-examples-{}", std::process::id()));
    on_serial_lines(&examples(), &dir);
    let failures = failures(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
