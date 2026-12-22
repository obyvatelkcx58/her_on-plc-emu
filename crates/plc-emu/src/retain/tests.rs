use std::sync::{Arc, Mutex};

use anyhow::Result;
use plc_emu_core::Area;
use plc_emu_st::Value;

use super::*;
use crate::{
    launch::{Bind, Running},
    runtime::Runtime,
    site::Site,
};

const SITE: &str = r#"
        [site]
        retain = "state/kept.json"

        [world]
        programs = ["world.st"]
        scan = "100ms"

        [[devices]]
        name = "plc"
        maps = ["map.toml"]
        programs = ["main.st"]
        scan = "100ms"
        initial = { limit = 40 }
    "#;

const MAP: &str = r#"
        [points]
        energy = { address = 30001, type = "float32", retain = true }
        limit = { address = 40001, type = "uint16", access = "read-write", retain = true }
        label = { address = 40010, type = "string", length = 4, access = "read-write", retain = true }
        speed = { address = 40020, type = "uint16", access = "read-write" }
    "#;

const MAIN: &str = "PROGRAM Main
        VAR RETAIN
            starts : INT;
            hours : LREAL;
            hold : TIME := T#1s;
            note : STRING := '5s';
            log : ARRAY[1..3] OF INT;
        END_VAR
        VAR
            scans : INT;
            first : BOOL := TRUE;
        END_VAR
        IF first THEN
            starts := starts + 1;
            first := FALSE;
        END_IF;
        scans := scans + 1;
        hours := hours + 0.5;
        hold := hold + T#100ms;
        log[2] := log[2] + 2;
        energy := energy + 1.5;
        END_PROGRAM";

const WORLD: &str = "VAR_GLOBAL RETAIN
            LEVEL : LREAL := 10.0;
        END_VAR
        PROGRAM World
        LEVEL := LEVEL + 1.0;
        END_PROGRAM";

fn site(name: &str) -> Site {
    let dir = std::env::temp_dir().join(format!("plc-emu-retain-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, text) in [("map.toml", MAP), ("main.st", MAIN), ("world.st", WORLD)] {
        std::fs::write(dir.join(file), text).unwrap();
    }
    Site::parse(SITE, &dir.join("site.toml"), &dir).unwrap()
}

fn start(site: &Site) -> Result<Running> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(Running::start_simulated(site, Bind::Ephemeral))
}

/// The program's variables, the world's level and the device's registers.
fn state(running: &Running) -> (Vec<Option<Value>>, Vec<u16>) {
    let runtime = running.runtime.lock().unwrap();
    let names = ["starts", "hours", "hold", "note", "log[2]", "scans"];
    let mut values: Vec<Option<Value>> = names
        .iter()
        .map(|name| runtime.watch(Some(0), &format!("Main.{name}")))
        .collect();
    values.push(runtime.watch(None, "LEVEL"));
    let device = &runtime.stations[0].device;
    let mut words = device.read(Area::InputRegister, 1, 2).unwrap();
    words.extend(device.read(Area::HoldingRegister, 1, 1).unwrap());
    words.extend(device.read(Area::HoldingRegister, 10, 2).unwrap());
    words.extend(device.read(Area::HoldingRegister, 20, 1).unwrap());
    (values, words)
}

#[test]
fn what_is_kept_comes_back_after_a_stop() {
    let site = site("stop");
    let file = site.retain.clone().unwrap();
    let running = start(&site).unwrap();
    assert!(file.exists(), "the file is written at the start");
    let device = running.devices[0].device.clone();
    device.write(Area::HoldingRegister, 1, &[55]).unwrap();
    device
        .write(Area::HoldingRegister, 10, &[0x5053, 0x3100])
        .unwrap();
    device.write(Area::HoldingRegister, 20, &[7]).unwrap();
    running.advance(1.0);
    let (before, words) = state(&running);
    assert_eq!(before[0], Some(Value::Int(1)));
    assert_eq!(before[3], Some(Value::Str("5s".into())));
    assert_eq!(words[2..], [55, 0x5053, 0x3100, 7]);
    drop(running);

    let text = std::fs::read_to_string(&file).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    let plc = &json["devices"]["plc"];
    assert_eq!(plc["points"]["limit"], 55.0);
    assert_eq!(plc["points"]["label"], "PS1");
    assert_eq!(plc["points"].get("speed"), None);
    assert_eq!(plc["variables"]["Main.note"], "5s");
    assert_eq!(
        plc["variables"]["Main.hold"]["ms"],
        before[2].clone().unwrap().as_f64().unwrap()
    );
    assert_eq!(plc["variables"].get("Main.scans"), None);
    assert_eq!(
        json["world"]["variables"]["LEVEL"],
        before[6].clone().unwrap().as_f64().unwrap()
    );

    // What was kept is back before the first scan; the rest starts anew.
    let running = start(&site).unwrap();
    let (after, again) = state(&running);
    assert_eq!(after[..5], before[..5]);
    assert_eq!(after[5], Some(Value::Int(0)));
    assert_eq!(after[6], before[6]);
    assert_eq!(again[..5], words[..5]);
    assert_eq!(again[5], 0);
    let events = running.runtime.lock().unwrap().events.since(0, 10);
    assert!(events.iter().any(|event| event.source == "plc"
        && event.kind == "retain"
        && event.text == "10 kept values restored"));
    running.advance(0.1);
    let (later, _) = state(&running);
    assert_eq!(later[0], Some(Value::Int(2)));
}

#[test]
fn the_file_is_written_when_a_kept_value_changes() {
    let site = site("change");
    let file = site.retain.clone().unwrap();
    let runtime = Arc::new(Mutex::new(Runtime::simulated(&site).unwrap()));
    let keeper = Keeper::start(&file, &runtime).unwrap();
    let first = std::fs::read_to_string(&file).unwrap();
    // Nothing has changed: the file is left alone, here even left away.
    std::fs::remove_file(&file).unwrap();
    keeper.save();
    assert!(!file.exists());
    runtime.lock().unwrap().advance(500.0);
    keeper.save();
    let second = std::fs::read_to_string(&file).unwrap();
    assert_ne!(first, second);
    // A value that is not kept changes nothing.
    let device = runtime.lock().unwrap().stations[0].device.clone();
    device.write(Area::HoldingRegister, 20, &[9]).unwrap();
    std::fs::remove_file(&file).unwrap();
    keeper.save();
    assert!(!file.exists());
}

#[test]
fn a_file_is_taken_as_far_as_the_site_still_keeps_it() {
    let site = site("stale");
    let file = site.retain.clone().unwrap();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    // speed and scans are not kept, gone and ghost are not there.
    std::fs::write(
        &file,
        r#"{ "devices": {
                "plc": { "points": { "limit": 12, "speed": 9, "gone": 1 },
                         "variables": { "Main.starts": 4, "Main.scans": 99, "Main.gone": 1 } },
                "ghost": { "points": { "x": 1 } } } }"#,
    )
    .unwrap();
    let running = start(&site).unwrap();
    let (values, words) = state(&running);
    assert_eq!(values[0], Some(Value::Int(4)));
    assert_eq!(values[5], Some(Value::Int(0)));
    assert_eq!((words[2], words[5]), (12, 0));
    drop(running);

    std::fs::write(&file, "{ \"devices\": [1, 2] }").unwrap();
    let error = format!("{:#}", start(&site).unwrap_err());
    assert!(
        error.contains("kept.json") && error.contains("cold start"),
        "{error}"
    );
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "{ \"devices\": [1, 2] }",
        "the file is left as it was found"
    );
}

#[test]
fn a_value_reads_back_as_the_kind_it_was() {
    let cases = [
        (Value::Bool(true), "true"),
        (Value::Int(5), "5"),
        (Value::Int(-9_007_199_254_740_993), "-9007199254740993"),
        (Value::Real(5.0), "5.0"),
        (Value::Real(0.1), "0.1"),
        (Value::Time(1500), r#"{"ms":1500}"#),
        (Value::Str("T#5s".into()), r#""T#5s""#),
        (
            Value::Dt(1_797_431_400_250),
            r#"{"at":"DT#2026-12-16-14:30:00.250"}"#,
        ),
        (Value::Tod(52_200_000), r#"{"at":"TOD#14:30:00"}"#),
        (Value::Date(-86_400_000), r#"{"at":"D#1969-12-31"}"#),
    ];
    for (value, text) in cases {
        let stored = Stored::of(&value).unwrap();
        assert_eq!(serde_json::to_string(&stored).unwrap(), text);
        let back: Stored = serde_json::from_str(text).unwrap();
        assert_eq!(back.value(), Some(value));
    }
    assert_eq!(Stored::of(&Value::Real(f64::NAN)), None);
}
