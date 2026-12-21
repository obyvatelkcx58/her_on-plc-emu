//! End-to-end tests: the program runs the site of the tests, and `modbusctl`, a Modbus master that
//! shares no code with the emulator, asks it by Modbus TCP and on its serial line. Unit 1 is the
//! controller, which has memory around its map and gives the low word of a value first; unit 2 is
//! the instrument, which has nothing but its map and gives the high word first.
//!
//! `make test-e2e` builds `modbusctl` and runs them; `MODBUSCTL` names another one to run.

#![cfg(unix)]

use std::{
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use plc_emu_tests::{PATIENCE, Process, TestSite, ask};
use serde_json::{Value as Json, json};

/// How `modbusctl` ends: well, without an answer, with a Modbus exception, and with the answers
/// of some of the units it asked only.
const WELL: i32 = 0;
const SILENCE: i32 = 5;
const EXCEPTION: i32 = 6;
const PARTLY: i32 = 7;

/// Where `modbusctl` is: what `MODBUSCTL` names, or what `make modbusctl` builds.
fn modbusctl() -> PathBuf {
    if let Some(named) = std::env::var_os("MODBUSCTL") {
        return named.into();
    }
    let built = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../deps/otfabric/modbusctl/bin/modbusctl");
    assert!(
        built.is_file(),
        "modbusctl is not built: make modbusctl, or name one with MODBUSCTL"
    );
    built
}

/// The site of the tests in a process of its own, for the test `name`: its files, and the process.
fn site(name: &str) -> (TestSite, Process) {
    let files = TestSite::copy(name);
    let program = Path::new(env!("CARGO_BIN_EXE_plc-emu-tests-e2e"));
    let process = Process::run(program, &files.file("site.toml"));
    (files, process)
}

fn until(what: &str, holds: impl Fn() -> bool) {
    let begun = Instant::now();
    while !holds() {
        assert!(begun.elapsed() < PATIENCE, "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// `modbusctl` at one of the ways into a site.
struct Master {
    /// Its options that say where the site is.
    way: Vec<String>,
}

impl Master {
    /// At the address where the devices of `site` answer Modbus TCP.
    fn network(site: &Process) -> Master {
        let url = format!("--url=tcp://{}", site.address("controller"));
        Master { way: vec![url] }
    }

    /// On the serial line of the site whose files are `files`, with the settings it gives it.
    fn line(files: &TestSite) -> Master {
        let url = format!("--url=rtu://{}", files.file("line").display());
        let settings = ["--baud=19200", "--parity=even", "--stop-bits=1"];
        let way = std::iter::once(url).chain(settings.map(str::to_owned));
        Master { way: way.collect() }
    }

    /// What `modbusctl client` gives for `command`: how it ended, and the JSON it printed.
    fn ask(&self, command: &str) -> (i32, Json) {
        let output = Command::new(modbusctl())
            .arg("client")
            .args(command.split_whitespace())
            .args(&self.way)
            .arg("--format=json")
            .output()
            .expect("modbusctl");
        let printed = String::from_utf8_lossy(&output.stdout);
        let told = serde_json::from_str(printed.trim()).unwrap_or_else(|_| {
            let wrong = String::from_utf8_lossy(&output.stderr);
            panic!("modbusctl client {command}: {printed}{wrong}")
        });
        (output.status.code().expect("how it ended"), told)
    }

    /// The value that the registers of `read` hold, taken as its codec says.
    fn value(&self, read: &str) -> Json {
        let (ended, told) = self.ask(&format!("decode {read}"));
        assert_eq!(ended, WELL, "{told}");
        told["values"][0].clone()
    }

    /// The bits of `read`.
    fn bits(&self, read: &str) -> Json {
        let (ended, told) = self.ask(&format!("poll {read} --polls=1"));
        assert_eq!(ended, WELL, "{told}");
        told["values"].clone()
    }

    /// Writes as `write` says: how it ended, and what the device answered.
    fn write(&self, write: &str) -> (i32, Json) {
        self.ask(&format!("write {write} --yes"))
    }

    /// The Modbus exception that `command` ends with.
    fn refused(&self, command: &str) -> String {
        let (ended, told) = self.ask(command);
        assert_eq!(ended, EXCEPTION, "{told}");
        told["error"]["message"]
            .as_str()
            .expect("a text")
            .to_owned()
    }
}

#[test]
#[ignore = "needs modbusctl: make test-e2e"]
fn a_master_reads_each_type_in_the_word_order_of_its_vendor() {
    let (_files, site) = site("types");
    let master = Master::network(&site);

    // The same 19.5 °C, and the bytes each sends for it.
    let (_, low_first) = master.ask("decode --unit 1 --start 0 --codec float32/layout:2143");
    assert_eq!(low_first["values"][0], 19.5);
    assert_eq!(low_first["raw_data_hex"], "00 00 41 9C");
    let (_, high_first) = master.ask("decode --unit 2 --start 0 --codec float32/layout:4321");
    assert_eq!(high_first["values"][0], 19.5);
    assert_eq!(high_first["raw_data_hex"], "41 9C 00 00");

    for (unit, two_words, four_words) in [(1, "2143", "21436587"), (2, "4321", "87654321")] {
        let read = |what: &str| master.value(&format!("--unit {unit} {what}"));
        let setpoint = format!("--start 2 --codec float32/layout:{two_words}");
        assert_eq!(read(&setpoint), 21.0, "unit {unit}");
        // A tenth of a percent in each count.
        let humidity = read("--start 7 --codec int16/layout:21");
        assert_eq!(humidity, 455, "unit {unit}");
        // Eight characters in four registers, the unused ones empty.
        let model = read("--start 10 --codec ascii/registers:4");
        assert_eq!(model, "TH-100\0\0", "unit {unit}");
        // An input register: function 4.
        let energy = format!("--function 4 --start 100 --codec float64/layout:{four_words}");
        assert_eq!(read(&energy), 1234.5, "unit {unit}");

        // The program counts its scans: the two words change together.
        let scans = || read(&format!("--start 4 --codec uint32/layout:{two_words}")).as_u64();
        let before = scans().expect("a count");
        until("more scans", || scans() > Some(before));

        let bits = |what: &str| master.bits(&format!("--unit {unit} {what}"));
        assert_eq!(
            bits("--function 1 --start 0 --count 2"),
            json!([false, false])
        );
        assert_eq!(bits("--function 2 --start 10 --count 1"), json!([false]));
    }

    // In the controller functions 3 and 4 read the same words; in the instrument a holding
    // register and an input register are apart.
    let shared = master.value("--unit 1 --start 100 --codec float64/layout:21436587");
    assert_eq!(shared, 1234.5);
    let apart = master.refused("decode --unit 2 --start 100 --codec float64/layout:87654321");
    assert!(apart.ends_with("Illegal Data Address (0x02)"), "{apart}");
}

#[test]
#[ignore = "needs modbusctl: make test-e2e"]
fn a_master_writes_and_the_program_answers() {
    let (_files, site) = site("writes");
    let master = Master::network(&site);
    let coils = || master.bits("--unit 2 --function 1 --start 0 --count 2");
    let starts = || master.value("--unit 2 --start 6 --codec uint16/layout:21");
    let setpoint = |to: &str| {
        let write = format!("--unit 2 --start 2 --codec float32/layout:4321 --values {to}");
        master.write(&write)
    };

    // Enabled, coil 1: the room is at 19.5 °C and the setpoint at 21, so the heating, coil 2,
    // starts.
    let (ended, told) = master.write("--unit 2 --function 5 --start 0 --values on");
    assert_eq!(ended, WELL, "{told}");
    until("the heating starts", || coils() == json!([true, true]));
    assert_eq!(starts(), 1);

    // A setpoint below the room's temperature stops it, and one above starts it again.
    let (ended, told) = setpoint("18");
    assert_eq!(ended, WELL, "{told}");
    until("the heating stops", || coils() == json!([true, false]));
    let (ended, told) = setpoint("25.5");
    assert_eq!(ended, WELL, "{told}");
    until("the heating starts again", || {
        coils() == json!([true, true])
    });
    assert_eq!(starts(), 2);

    // The REST API has what the master wrote.
    let path = "/api/devices/instrument/points";
    let (status, points) = ask(site.http, "GET", path, &Json::Null);
    assert_eq!(status, 200, "{points}");
    let points = points.as_array().expect("points");
    let written = points.iter().find(|point| point["name"] == "setpoint");
    assert_eq!(written.expect("the setpoint")["value"], 25.5);
}

#[test]
#[ignore = "needs modbusctl: make test-e2e"]
fn an_instrument_refuses_what_a_controller_takes() {
    let (_files, site) = site("strict");
    let master = Master::network(&site);

    // A register that no map has: the controller has memory there.
    let memory = master.value("--unit 1 --start 500 --codec uint16/layout:21");
    assert_eq!(memory, 0);
    let nothing = master.refused("decode --unit 2 --start 500 --codec uint16/layout:21");
    assert!(
        nothing.ends_with("Illegal Data Address (0x02)"),
        "{nothing}"
    );

    // A setpoint above its range, 5 to 30.
    let (ended, told) =
        master.write("--unit 1 --start 2 --codec float32/layout:2143 --values 99.5");
    assert_eq!(ended, WELL, "{told}");
    let taken = master.value("--unit 1 --start 2 --codec float32/layout:2143");
    assert_eq!(taken, 99.5);
    let range = "write --unit 2 --start 2 --codec float32/layout:4321 --values 99.5 --yes";
    let range = master.refused(range);
    assert!(range.ends_with("Illegal Data Value (0x03)"), "{range}");
    let kept = master.value("--unit 2 --start 2 --codec float32/layout:4321");
    assert_eq!(kept, 21.0);

    // The temperature, which the map lets a master read only.
    let (ended, told) = master.write("--unit 1 --start 0 --codec float32/layout:2143 --values 30");
    assert_eq!(ended, WELL, "{told}");
    let taken = master.value("--unit 1 --start 0 --codec float32/layout:2143");
    assert_eq!(taken, 30.0);
    let read_only = "write --unit 2 --start 0 --codec float32/layout:4321 --values 30 --yes";
    let read_only = master.refused(read_only);
    assert!(
        read_only.ends_with("Illegal Data Address (0x02)"),
        "{read_only}"
    );
    let kept = master.value("--unit 2 --start 0 --codec float32/layout:4321");
    assert_eq!(kept, 19.5);

    // The controller says what it is, function 43, and the instrument has no such function.
    let (ended, told) = master.ask("identify --unit 1-2");
    assert_eq!(ended, PARTLY, "{told}");
    let objects = told["units"][0]["objects"].as_array().expect("objects");
    let objects: Vec<&Json> = objects.iter().map(|object| &object["value"]).collect();
    assert_eq!(objects, ["Schneider Electric", "BMX P34 2020", "v2.70"]);
    let unknown = told["units"][1]["error"]["message"].as_str();
    let unknown = unknown.expect("a text");
    assert!(unknown.ends_with("Illegal Function (0x01)"), "{unknown}");
}

#[test]
#[ignore = "needs modbusctl: make test-e2e"]
fn the_serial_line_carries_what_the_network_does() {
    let (files, site) = site("line");
    let line = Master::line(&files);
    let network = Master::network(&site);

    // Both devices are on the one line, each with its unit id and its order of words.
    let controller = line.value("--unit 1 --start 0 --codec float32/layout:2143");
    assert_eq!(controller, 19.5);
    let instrument = line.value("--unit 2 --start 0 --codec float32/layout:4321");
    assert_eq!(instrument, 19.5);
    let (ended, told) = line.ask("identify --unit 1");
    assert_eq!(ended, WELL, "{told}");
    assert_eq!(told["units"][0]["objects"][1]["value"], "BMX P34 2020");

    // What is written on the line, the program works on, and the network shows.
    let coils = "--unit 2 --function 1 --start 0 --count 2";
    let (ended, told) = line.write("--unit 2 --function 5 --start 0 --values on");
    assert_eq!(ended, WELL, "{told}");
    until("the heating starts", || {
        network.bits(coils) == json!([true, true])
    });
    assert_eq!(line.bits(coils), json!([true, true]));

    // An exception comes back on the line as it does on the network.
    let nothing = line.refused("decode --unit 2 --start 500 --codec uint16/layout:21");
    assert!(
        nothing.ends_with("Illegal Data Address (0x02)"),
        "{nothing}"
    );

    // No device of the line has unit id 9: nothing answers.
    let (ended, told) =
        line.ask("decode --unit 9 --start 0 --codec uint16/layout:21 --timeout 300");
    assert_eq!(ended, SILENCE, "{told}");
}
