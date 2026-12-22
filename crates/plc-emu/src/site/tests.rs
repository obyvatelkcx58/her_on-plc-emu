use anyhow::Result;
use plc_emu_core::{Scalar, Seconds};
use plc_emu_st::Value;

use super::*;
use crate::link::Link;

const MAP: &str = r#"
        [points]
        level = { address = 40001, type = "uint16", scale = 0.1 }
    "#;

fn site(text: &str) -> Result<Site> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("plc-emu-site-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("map.toml"), MAP).unwrap();
    Site::parse(text, &dir.join("site.toml"), &dir)
}

#[test]
fn copies_and_overrides() {
    let site = site(
        r#"
            [site]
            name = "test"
            [[devices]]
            name = "pump"
            listen = "127.0.0.1:1502"
            unit_id = 10
            vendor = "modicon"
            maps = ["map.toml"]
            replicate = 3
            params = { LIMIT = 5.5, NAME = "x", PERIOD = "T#1m30s", FLAGS = [true, false] }
            initial = { level = 55.5 }
            overrides = { timing = { delay = "7ms" }, connections = { max = 2 } }
            [[devices]]
            name = "valve"
            listen = "127.0.0.1:1600"
            replicate = 2
            replicate_by = "port"
            "#,
    )
    .unwrap();
    let names: Vec<&str> = site.devices.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["pump-1", "pump-2", "pump-3", "valve-1", "valve-2"]);
    assert_eq!(site.devices[2].unit_id, 12);
    assert_eq!(site.devices[2].index, 3);
    assert_eq!(site.devices[4].listen.unwrap().port(), 1601);
    let pump = &site.devices[0];
    assert_eq!(pump.vendor.name, "schneider-modicon");
    assert_eq!(pump.vendor.timing.delay, Seconds(0.007));
    assert_eq!(pump.vendor.connections.max, 2);
    assert_eq!(
        pump.vendor.byte_order,
        plc_emu_core::ByteOrder::CDAB,
        "the rest stays"
    );
    assert!(
        pump.params
            .contains(&("PERIOD".into(), Value::Time(90_000)))
    );
    assert!(
        pump.params
            .contains(&("NAME".into(), Value::Str("x".into())))
    );
    assert_eq!(pump.initial, [("level".to_owned(), Scalar::Number(55.5))]);
}

#[test]
fn sites_of_before_vendors() {
    let dir = std::env::temp_dir().join(format!("plc-emu-site-old-{}", std::process::id()));
    for folder in ["vendors", "personalities"] {
        std::fs::create_dir_all(dir.join(folder)).unwrap();
    }
    let files = [
        ("vendors/moved.toml", "moved"),
        ("personalities/kept.toml", "kept"),
        ("vendors/both.toml", "new"),
        ("personalities/both.toml", "old"),
    ];
    for (file, name) in files {
        std::fs::write(dir.join(file), format!("name = \"{name}\"")).unwrap();
    }
    let site = Site::parse(
        r#"
            [[devices]]
            name = "a"
            personality = "modicon"
            [[devices]]
            name = "b"
            personality = "personalities/moved.toml"
            [[devices]]
            name = "c"
            vendor = "vendors/kept.toml"
            [[devices]]
            name = "d"
            vendor = "personalities/both.toml"
            [[devices]]
            name = "e"
            vendor = "ge-fanuc"
            personality = "modicon"
            [[devices]]
            name = "f"
            vendor = "vendors/both.toml"
            "#,
        &dir.join("site.toml"),
        &dir,
    )
    .unwrap();
    let vendors: Vec<&str> = site
        .devices
        .iter()
        .map(|d| d.vendor.name.as_str())
        .collect();
    assert_eq!(
        vendors,
        [
            "schneider-modicon",
            "moved",
            "kept",
            "new",
            "ge-fanuc",
            "new"
        ],
        "vendors first, then personalities"
    );
    let noted = |device: &str| {
        site.notes
            .iter()
            .any(|n| n.starts_with(&format!("device {device}:")))
    };
    assert!(
        ["a", "b", "c", "d", "e"].into_iter().all(noted) && !noted("f"),
        "{:#?}",
        site.notes
    );
    assert!(
        Site::parse(
            "[[devices]]\nname = \"g\"\nvendor = \"personalities/none.toml\"",
            &dir.join("site.toml"),
            &dir,
        )
        .unwrap_err()
        .to_string()
        .contains("personalities/none.toml"),
        "a file found nowhere is the one the site names"
    );
}

#[test]
fn devices_on_serial_lines() {
    let site = site(
        r#"
            [[devices]]
            name = "drive"
            serial = { port = "pty:run/bus", baud = 9600 }
            unit_id = 11
            replicate = 2
            [[devices]]
            name = "meter"
            listen = "127.0.0.1:1502"
            serial = { port = "/dev/ttyUSB0", parity = "none" }
            "#,
    )
    .unwrap();
    let line = |at: usize| site.devices[at].serial.as_ref().unwrap();
    assert_eq!(line(0), line(1));
    assert_eq!(site.devices[1].unit_id, 12);
    // Its path starts where the site's file is.
    let link = site.path.parent().unwrap().join("run/bus");
    assert_eq!(line(0).pseudo_terminal(), Some(link.as_path()));
    assert_eq!(line(2).to_string(), "/dev/ttyUSB0 19200 8N2");

    let refused = |first: &str, second: &str| {
        let text =
            format!("[[devices]]\nname = \"a\"\n{first}\n[[devices]]\nname = \"b\"\n{second}");
        format!("{:#}", self::site(&text).unwrap_err())
    };
    let line = "serial = { port = \"COM3\" }";
    let twice = refused(line, line);
    assert_eq!(
        twice,
        "two devices are on the line COM3 19200 8E1 with unit id 1"
    );
    let other = refused(
        line,
        "serial = { port = \"COM3\", baud = 9600 }\nunit_id = 2",
    );
    assert!(other.contains("two settings"), "{other}");
    let all = refused("", "serial = { port = \"COM3\" }\nunit_id = 0");
    assert!(all.contains("device b"), "{all}");
    let bits = refused("serial = { port = \"COM3\", stop_bits = 3 }", "");
    assert!(bits.contains("device a: serial: stop_bits"), "{bits}");
}

#[test]
fn a_part_runs_the_devices_it_names() {
    let text = r#"
            [world]
            programs = ["world.st"]
            [[devices]]
            name = "pump"
            listen = "127.0.0.1:1502"
            programs = ["pump.st"]
            replicate = 2
            [[devices]]
            name = "main valve"
            listen = "127.0.0.1:1600"
            [[devices]]
            name = "valve-1"
            listen = "127.0.0.1:1601"
        "#;
    let main = || Link::Listen(([127, 0, 0, 1], 7084).into());
    let other = || Link::Join("10.0.0.1:7084".into());
    let part = |only: &[&str], link| {
        let mut site = site(text)?;
        let only: Vec<String> = only.iter().map(|name| (*name).to_owned()).collect();
        site.part(&only, link)?;
        let runs = site.devices.iter().filter(|device| device.here);
        let runs: Vec<String> = runs.map(|device| device.name.clone()).collect();
        Ok::<_, anyhow::Error>((site, runs))
    };

    let (site, runs) = part(&["pump"], other()).unwrap();
    assert_eq!(runs, ["pump-1", "pump-2"]);
    assert!(!site.world.unwrap().here);
    assert_eq!(site.devices.len(), 4, "the rest of the site is there");
    let (site, runs) = part(&["Main_Valve", "pump-2"], main()).unwrap();
    assert_eq!(runs, ["pump-2", "main valve"]);
    assert!(site.world.unwrap().here);

    // A name that ends in a number is no copy of one without it.
    let unknown = part(&["pump", "valve"], main()).unwrap_err();
    assert_eq!(unknown.to_string(), "the site has no device valve");

    // The main part keeps the values of all of them.
    for (link, keeps) in [(main(), true), (other(), false)] {
        let mut site = self::site("[site]\nretain = \"kept.json\"").unwrap();
        site.part(&[], link).unwrap();
        assert_eq!(site.retain.is_some(), keeps);
    }

    // One that starts the others runs what it names for none of them.
    let split = |parts: &[&str]| {
        let mut site = self::site(text)?;
        let names = |part: &&str| part.split(',').map(str::to_owned).collect();
        site.split(parts.iter().map(names).collect())?;
        let runs = site.devices.iter().filter(|device| device.here);
        let runs: Vec<String> = runs.map(|device| device.name.clone()).collect();
        assert!(site.world.unwrap().here);
        Ok::<_, anyhow::Error>(runs)
    };
    assert_eq!(split(&["pump"]).unwrap(), ["main valve", "valve-1"]);
    assert_eq!(split(&["valve-1", "pump,main valve"]).unwrap(), [""; 0]);
    for (parts, why) in [
        (&["pump,fan"][..], "the site has no device fan"),
        (&["pump", "pump-2"], "pump-2 is named twice"),
        (
            &["pump-2"],
            "pump-1 and pump-2 both listen at 127.0.0.1:1502: one process has to run them",
        ),
    ] {
        assert_eq!(split(parts).unwrap_err().to_string(), why);
    }
    let mut site = self::site(
        "[[devices]]\nname = \"a\"\nserial = { port = \"COM3\" }\n\
             [[devices]]\nname = \"b\"\nserial = { port = \"COM3\" }\nunit_id = 2",
    )
    .unwrap();
    let refused = site.split(vec![vec!["b".to_owned()]]).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "a and b are both on the serial port COM3: one process has to run them"
    );
}

#[test]
fn mistakes_are_named() {
    let unknown =
        site("[[devices]]\nname = \"a\"\nlisten = \"127.0.0.1:1\"\nsacn = \"1s\"").unwrap_err();
    assert!(format!("{unknown:#}").contains("sacn"), "{unknown:#}");
    let twice = site(
        "[[devices]]\nname = \"a\"\nlisten = \"127.0.0.1:1\"\n[[devices]]\nname = \"b\"\nlisten = \"127.0.0.1:1\"",
    )
    .unwrap_err();
    assert!(format!("{twice:#}").contains("unit id 1"), "{twice:#}");
    let typo = site("[[devices]]\nname = \"a\"\noverrides = { timing = { dleay = \"1ms\" } }")
        .unwrap_err();
    assert!(format!("{typo:#}").contains("dleay"), "{typo:#}");
    let same = site("[[devices]]\nname = \"pump-1\"\n[[devices]]\nname = \"PUMP_1\"").unwrap_err();
    assert!(format!("{same:#}").contains("two devices"), "{same:#}");
}
