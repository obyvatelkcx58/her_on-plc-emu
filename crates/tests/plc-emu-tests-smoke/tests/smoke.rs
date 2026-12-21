//! Smoke tests: the emulator as a program, under the name of this crate. It says what it is, reads
//! a site and says what is wrong with one, and runs a site until it is told to stop.

use std::process::Command;

use googletest::prelude::*;

const PROGRAM: &str = env!("CARGO_BIN_EXE_plc-emu-tests-smoke");

/// What the program gives for `arguments`: whether it ended well, what it printed, and what it
/// said was wrong.
fn program(arguments: &[&str]) -> (bool, String, String) {
    let output = Command::new(PROGRAM).args(arguments).output();
    let output = output.expect("the program");
    let text = |bytes| String::from_utf8(bytes).expect("text");
    let well = output.status.success();
    (well, text(output.stdout), text(output.stderr))
}

#[test]
fn it_says_its_name_and_the_version_of_the_engine() {
    // The crates of the workspace have one version, the engine's.
    let version = env!("CARGO_PKG_VERSION");
    let (well, said, _) = program(&["--version"]);
    assert!(well);
    assert_eq!(
        said,
        format!("plc-emu-tests-smoke {version} (plc-emu {version})\n")
    );
}

#[gtest]
fn help_cli_command() {
    let (well, said, _) = program(&["--help"]);
    assert!(well);
    println!("{}", said);
    expect_that!(
        said,
        contains_substring("Usage: plc-emu-tests-smoke <COMMAND>")
    );
}

#[test]
fn it_checks_a_site_and_says_what_is_wrong_with_one() {
    let site = plc_emu_tests::TestSite::copy("check");
    let path = site.file("site.toml");
    let path = path.to_str().expect("a path");
    let (well, said, wrong) = program(&["check", path]);
    assert!(well, "{wrong}");
    let builds = "2 devices, every map and program builds";
    assert!(said.contains(builds), "{said}");

    // A name that no map and no program has: it says which, and where.
    let file = site.file("thermostat.st");
    let text = std::fs::read_to_string(&file).expect("the program");
    let line = text.lines().position(|line| line.contains("< setpoint"));
    let place = format!("thermostat.st:{}:", line.expect("the comparison") + 1);
    std::fs::write(&file, text.replace("< setpoint", "< setpiont")).expect("the program");
    let (well, _, wrong) = program(&["check", path]);
    assert!(!well);
    assert!(
        wrong.contains(&place) && wrong.contains("SETPIONT is not declared"),
        "{wrong}"
    );
}

/// A site in a process, and the signal that stops it.
#[cfg(unix)]
mod running {
    use std::{
        io::{Read as _, Write as _},
        net::TcpStream,
        path::Path,
    };

    use plc_emu_tests::{PATIENCE, Process, TestSite, ask};
    use serde_json::{Value as Json, json};

    use super::PROGRAM;

    #[test]
    fn it_runs_a_site_until_it_is_told_to_stop() {
        let site = TestSite::copy("run");
        let line = site.file("line");
        let process = Process::run(Path::new(PROGRAM), &site.file("site.toml"));

        let (status, health) = ask(process.http, "GET", "/api/health", &Json::Null);
        assert_eq!(status, 200);
        assert_eq!(
            (&health["site"], &health["devices"]),
            (&json!("tests"), &json!(2))
        );
        assert!(line.is_symlink(), "the serial line");

        // Asked by hand: function 3 of unit 1, the two words from 40001 on. They are the
        // temperature of the controller, 19.5, the low word first as its vendor has it.
        let mut master = TcpStream::connect(process.address("controller")).expect("Modbus TCP");
        let timed = master.set_read_timeout(Some(PATIENCE));
        timed.expect("a time to wait");
        let read = [0, 1, 0, 0, 0, 6, 1, 3, 0, 0, 0, 2];
        master.write_all(&read).expect("a request");
        let mut answer = [0; 13];
        master.read_exact(&mut answer).expect("an answer");
        assert_eq!(answer, [0, 1, 0, 0, 0, 7, 1, 3, 4, 0x00, 0x00, 0x41, 0x9C]);
        drop(master);

        let printed = process.stop();
        assert!(
            printed.iter().any(|line| line == "stopping"),
            "{printed:#?}"
        );
        assert!(!line.is_symlink(), "the serial line is left");
    }
}
