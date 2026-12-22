use super::*;
use crate::{
    codec::{ByteOrder, DataType, Scalar},
    map::Access,
};

#[test]
fn addresses() {
    assert_eq!(parse_address(40120, 0), Ok((Area::HoldingRegister, 120)));
    assert_eq!(parse_address(40120, 1), Ok((Area::HoldingRegister, 119)));
    assert_eq!(parse_address(410000, 0), Ok((Area::HoldingRegister, 10000)));
    assert_eq!(parse_address(30001, 1), Ok((Area::InputRegister, 0)));
    assert_eq!(parse_address(10007, 0), Ok((Area::DiscreteInput, 7)));
    assert_eq!(parse_address(17, 0), Ok((Area::Coil, 17)));
    assert_eq!(parse_address(1, 1), Ok((Area::Coil, 0)));
    assert!(parse_address(40000, 1).is_err());
    assert!(parse_address(50000, 0).is_err());
    assert!(parse_address(4_000_000, 0).is_err());
    assert_eq!(Area::HoldingRegister.address(120), 40120);
    assert_eq!(Area::HoldingRegister.address(10000), 410000);
}

const MAP: &str = r#"
        [map]
        name = "Test"
        byte_order = "CDAB"

        [points]
        flow = { address = 40120, type = "float32", unit = "m3/h", tag = "FT-101", deadband = 0.5 }
        level = { address = 41059, type = "uint16", scale = 0.1, unit = "%", refresh = "10s", tag = "LT-101" }
        alarms = { address = 41060, type = "uint16", alarm = "LEVEL_HIGH" }
        speedLimit = { address = 41100, type = "float32", access = "read-write", min = 0, max = 100, colour = "red" }
        runCmd = { address = 17, type = "bool", access = "read-write" }
        doorOpen = { area = "discrete-input", register = 3, type = "bool" }

        [bits]
        pumpFault = { source = "alarms", bits = 0, alarm = true }
        levelBand = { source = "alarms", bits = "6-7", labels = ["Normal", "Low", "Very low", "Empty"] }
    "#;

#[test]
fn parses() {
    let map = RegisterMap::parse(MAP, "test.toml", "test").unwrap();
    assert_eq!(map.name, "Test");
    assert_eq!(map.byte_order, Some(ByteOrder::CDAB));
    assert_eq!(map.points.len(), 6);
    let p = map.point("flow").unwrap();
    assert_eq!((p.area, p.register), (Area::HoldingRegister, 120));
    let limit = map.point("speedLimit").unwrap();
    assert_eq!(
        (limit.access, limit.min, limit.max),
        (Access::ReadWrite, Some(0.0), Some(100.0))
    );
    assert_eq!(map.point("runCmd").unwrap().area, Area::Coil);
    assert_eq!(map.point("doorOpen").unwrap().register, 3);
    assert!(map.point("alarms").unwrap().alarm);
    assert_eq!(map.bits.len(), 2);
    let band = map.bits.iter().find(|b| b.name == "levelBand").unwrap();
    assert_eq!((band.first_bit, band.last_bit), (6, 7));
    // The keys only a client has a use for pass in silence; a stranger is noted, once.
    assert_eq!(map.notes.len(), 2, "{:?}", map.notes);
    assert!(map.notes[0].contains("speedLimit") && map.notes[0].contains("\"colour\""));
    assert!(map.notes[1].contains("and 1 more") && map.notes[1].contains("\"tag\""));
    // A key another program reads in the same file, taken in silence.
    let mut map = map;
    map.allow(&["tag".to_owned()]);
    assert_eq!(map.notes.len(), 1, "{:?}", map.notes);
    assert!(map.notes[0].contains("\"colour\""));
}

#[test]
fn refuses() {
    let bad = |points: &str| {
        RegisterMap::parse(&format!("[points]\n{points}"), "t", "t")
            .unwrap_err()
            .to_string()
    };
    assert!(bad("a = { address = 17, type = \"uint16\" }").contains("must be bool"));
    assert!(
        bad("a = { address = 30001, type = \"uint16\", access = \"write\" }")
            .contains("cannot be written")
    );
    assert!(bad("a = { type = \"uint16\" }").contains("give either address"));
    assert!(bad("a = { address = 40001, type = \"uint16\", scale = 0 }").contains("scale"));
    assert!(bad("a = { address = 465535, type = \"float32\" }").contains("65536"));
    let bits = RegisterMap::parse(
        "[points]\na = { address = 40001, type = \"float32\" }\n[bits]\nb = { source = \"a\", bits = 1 }",
        "t",
        "t",
    );
    assert!(bits.unwrap_err().to_string().contains("not an integer"));
    assert!(RegisterMap::parse("[map]\nname = \"x\"", "t", "t").is_err());
}

#[test]
fn arrays() {
    let map = RegisterMap::parse(
        r#"
            [points]
            cells = { address = 42001, type = "uint16", count = 4 }
            power = { address = 43001, type = "float32", count = 3 }
            temps = { address = 44001, type = "int16", count = [2, 3], stride = [100, 2], first = 0 }
            grid = { address = 45001, type = "uint16", count = [2, 3] }
            flags = { address = 100, type = "bool", count = 65436 }
            "#,
        "t",
        "t",
    )
    .unwrap();
    let starts = |name: &str| map.point(name).unwrap().starts();
    assert_eq!(starts("cells"), [2001, 2002, 2003, 2004]);
    assert_eq!(
        starts("power"),
        [3001, 3003, 3005],
        "packed: two registers each"
    );
    assert_eq!(starts("temps"), [4001, 4003, 4005, 4101, 4103, 4105]);
    assert_eq!(starts("grid"), [5001, 5002, 5003, 5004, 5005, 5006]);
    assert_eq!(starts("flags").last(), Some(&65535));
    assert_eq!(
        (
            map.point("cells").unwrap().first,
            map.point("temps").unwrap().first
        ),
        (1, 0)
    );
    assert!(map.point("cells").unwrap().registers() == 1 && map.notes.is_empty());

    let bad = |point: &str| {
        RegisterMap::parse(&format!("[points]\na = {{ {point} }}"), "t", "t")
            .unwrap_err()
            .to_string()
    };
    assert!(bad(r#"address = 40001, type = "uint16", count = 0"#).contains("1 or more"));
    assert!(bad(r#"address = 40001, type = "uint16", stride = 2"#).contains("give its count"));
    assert!(bad(r#"address = 40001, type = "uint16", first = 0"#).contains("give its count"));
    assert!(bad(r#"address = 40001, type = "float32", count = 4, stride = 1"#).contains("overlap"));
    assert!(
        bad(r#"address = 40001, type = "uint16", count = [2, 3], stride = [2, 1]"#)
            .contains("overlap")
    );
    assert!(
        bad(r#"address = 40001, type = "uint16", count = [2, 3], stride = 4"#)
            .contains("2 number(s)")
    );
    assert!(bad(r#"address = 465000, type = "uint16", count = 600"#).contains("65536"));
    assert!(bad(r#"address = 40001, type = "float32", count = 40000"#).contains("do not fit"));
}

#[test]
fn strings_and_initial_values() {
    let map = RegisterMap::parse(
        r#"
            [points]
            serial = { address = 40010, type = "string", length = 7, initial = "PS-0001" }
            version = { address = 40020, type = "uint16", initial = 3 }
            limit = { address = 40021, type = "int16", scale = 0.1, initial = -12.5 }
            enabled = { address = 5, type = "bool", initial = true }
            spare = { address = 40022, type = "string", length = 4 }
            "#,
        "t",
        "t",
    )
    .unwrap();
    let serial = map.point("serial").unwrap();
    assert_eq!(serial.data_type, DataType::String(4));
    assert_eq!(serial.registers(), 4);
    assert_eq!(serial.initial, Some(Scalar::Text("PS-0001".into())));
    assert_eq!(
        map.point("version").unwrap().initial,
        Some(Scalar::Number(3.0))
    );
    assert_eq!(
        map.point("limit").unwrap().initial,
        Some(Scalar::Number(-12.5))
    );
    assert_eq!(
        map.point("enabled").unwrap().initial,
        Some(Scalar::Number(1.0))
    );
    assert_eq!(map.point("spare").unwrap().initial, None);
    assert!(map.notes.is_empty(), "{:?}", map.notes);

    let bad = |point: &str| {
        RegisterMap::parse(&format!("[points]\na = {{ {point} }}"), "t", "t")
            .unwrap_err()
            .to_string()
    };
    assert!(bad(r#"address = 40001, type = "string""#).contains("needs its length"));
    assert!(bad(r#"address = 40001, type = "uint16", length = 2"#).contains("not string"));
    assert!(bad(r#"address = 40001, type = "string", length = 2, scale = 2"#).contains("scaled"));
    assert!(bad(r#"address = 40001, type = "string", length = 2, max = 2"#).contains("no min"));
    assert!(
        bad(r#"address = 40001, type = "string", length = 2, initial = "ABC""#).contains("longer")
    );
    assert!(bad(r#"address = 40001, type = "string", length = 2, initial = 1"#).contains("text"));
    assert!(bad(r#"address = 40001, type = "uint16", initial = "1""#).contains("holds a number"));
    assert!(bad(r#"address = 40001, type = "uint16", initial = 70000"#).contains("does not fit"));
    assert!(bad(r#"address = 40001, type = "uint16", initial = -1"#).contains("does not fit"));
    assert!(bad(r#"address = 40001, type = "uint8", initial = 256"#).contains("does not fit"));
    assert!(bad(r#"address = 40001, type = "int8", initial = -129"#).contains("does not fit"));
    assert!(bad(r#"address = 17, type = "uint8""#).contains("must be bool"));
    assert!(
        bad(r#"address = 40001, type = "uint16", max = 10, initial = 11"#).contains("above max")
    );
    assert!(bad(r#"address = 465530, type = "string", length = 14"#).contains("65536"));
}
