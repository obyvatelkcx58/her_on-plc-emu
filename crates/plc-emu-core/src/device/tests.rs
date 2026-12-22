use std::{collections::BTreeMap, sync::Arc};

use super::*;
use crate::{
    codec::{self, ByteOrder, DataType, Scalar},
    events::EventLog,
    map::{Access, Area, RegisterMap},
    time::SiteTime,
    vendor::{
        Addressing, PartialValue, RangeWrite, ReadOnlyWrite, UnmappedRead, UnmappedWrite, Vendor,
    },
};

const MAP: &str = r#"
        [map]
        name = "Test"

        [points]
        flow = { address = 40120, type = "float32", unit = "m3/h" }
        fill = { address = 40130, type = "uint16", scale = 0.1, unit = "%" }
        alarms = { address = 40131, type = "uint16" }
        flowSet = { address = 40140, type = "float32", unit = "m3/h", access = "read-write" }
        reset = { address = 40150, type = "uint16", access = "write" }
        level = { address = 30010, type = "int16" }
        run = { address = 17, type = "bool", access = "read-write" }

        [bits]
        fanFault = { source = "alarms", bits = 0 }
        fillBand = { source = "alarms", bits = "6-7" }
    "#;

fn device(vendor: Vendor) -> Device {
    let map = RegisterMap::parse(MAP, "test", "test").unwrap();
    Device::new(
        "dev",
        vendor,
        &[map],
        &BTreeMap::new(),
        Arc::new(EventLog::new(16)),
    )
    .unwrap()
}

#[test]
fn a_program_sees_engineering_values() {
    let device = device(Vendor::default());
    let (p, fill, alarms) = (
        device.tag("flow").unwrap(),
        device.tag("fill").unwrap(),
        device.tag("alarms").unwrap(),
    );
    let (fan, band) = (
        device.tag("fanFault").unwrap(),
        device.tag("fillBand").unwrap(),
    );
    let mut image = device.image();
    image.set(p, -2500.5);
    image.set(fill, 55.5);
    image.set(band, 2.0);
    image.set(fan, 1.0);
    assert_eq!(image.get(p), -2500.5);
    assert_eq!(image.get(fill), 55.5);
    assert_eq!(image.get(alarms), f64::from(0b1000_0001_u16));
    assert_eq!(image.get(band), 2.0);
    drop(image);
    // On the wire: float32 big-endian at 120, the scaled integer at 130.
    assert_eq!(
        device.read(Area::HoldingRegister, 120, 2),
        Ok(vec![0xC51C, 0x4800])
    );
    assert_eq!(
        device.read(Area::HoldingRegister, 130, 2),
        Ok(vec![555, 0x81])
    );
    assert_eq!(device.tag_folded("FLOW"), Some(p));
    assert!(device.tags()[fan].is_bool() && !device.tags()[band].is_bool());
}

#[test]
fn the_generic_personality_is_strict() {
    let device = device(Vendor::default());
    let holding = Area::HoldingRegister;
    // A gap, a read-only value, a write-only value.
    assert_eq!(device.read(holding, 122, 1), Err(Refusal::IllegalAddress));
    assert_eq!(device.read(holding, 120, 3), Err(Refusal::IllegalAddress));
    assert_eq!(
        device.write(holding, 120, &[1, 2]),
        Err(Refusal::IllegalAddress)
    );
    assert_eq!(device.write(holding, 140, &[0x447A, 0]), Ok(()));
    assert_eq!(device.read(holding, 140, 2), Ok(vec![0x447A, 0]));
    assert_eq!(device.write(holding, 150, &[1]), Ok(()));
    assert_eq!(
        device.read(holding, 150, 1),
        Ok(vec![0]),
        "a command does not read back"
    );
    assert_eq!(
        device.write(Area::InputRegister, 10, &[1]),
        Err(Refusal::IllegalFunction)
    );
    assert_eq!(device.write(Area::Coil, 17, &[1]), Ok(()));
    assert_eq!(device.read(Area::Coil, 17, 1), Ok(vec![1]));
    assert_eq!(device.read(holding, 65535, 2), Err(Refusal::IllegalAddress));
    let event = &device.events().since(0, 10)[0];
    assert_eq!(
        (event.kind.as_str(), event.text.as_str()),
        ("write", "flowSet = 1000 m3/h")
    );
}

#[test]
fn a_controller_personality_is_plain_memory() {
    let device = device(Vendor {
        addressing: Addressing {
            words: 1000,
            unmapped_read: UnmappedRead::IllegalAddress,
            unmapped_write: UnmappedWrite::IllegalAddress,
            read_only_write: ReadOnlyWrite::Accept,
            shared_registers: true,
            ..Addressing::default()
        },
        ..Vendor::default()
    });
    let holding = Area::HoldingRegister;
    // Inside the memory a gap reads zero and takes a write; past it, nothing exists.
    assert_eq!(device.read(holding, 500, 2), Ok(vec![0, 0]));
    assert_eq!(device.write(holding, 500, &[7]), Ok(()));
    assert_eq!(device.read(holding, 500, 1), Ok(vec![7]));
    assert_eq!(device.read(holding, 1000, 1), Err(Refusal::IllegalAddress));
    // A status register takes a write until the program sets it again.
    assert_eq!(device.write(holding, 130, &[999]), Ok(()));
    assert_eq!(device.read(holding, 130, 1), Ok(vec![999]));
    let fill = device.tag("fill").unwrap();
    device.image().set(fill, 50.0);
    assert_eq!(device.read(holding, 130, 1), Ok(vec![500]));
    // Functions 3 and 4 read the same words.
    let level = device.tag("level").unwrap();
    device.image().set(level, -3.0);
    assert_eq!(device.read(holding, 10, 1), Ok(vec![0xFFFD]));
    assert_eq!(device.read(Area::InputRegister, 130, 1), Ok(vec![500]));
}

#[test]
fn a_mask_write_changes_the_bits_it_names() {
    let device = device(Vendor::default());
    let holding = Area::HoldingRegister;
    device.write(holding, 140, &[0x0012, 0]).unwrap();
    // The example of the Modbus specification: 0x12 AND 0xF2 OR (0x25 AND NOT 0xF2).
    assert_eq!(device.mask_write(140, 0x00F2, 0x0025), Ok(()));
    assert_eq!(device.read(holding, 140, 1), Ok(vec![0x0017]));
    assert_eq!(
        device.mask_write(120, 0, 1),
        Err(Refusal::IllegalAddress),
        "read-only"
    );
    assert!(device.running());
    device.set_running(false);
    assert!(!device.running());
}

#[test]
fn a_value_of_eight_bits_takes_a_register() {
    const BYTES: &str = r#"
            [points]
            count = { address = 40001, type = "uint8", access = "read-write", initial = 200 }
            trim = { address = 40002, type = "int8", access = "read-write", initial = -2 }
            gain = { address = 40003, type = "uint8", scale = 0.1, access = "read-write", max = 2 }
            flags = { address = 40004, type = "uint8", count = 2 }

            [bits]
            ready = { source = "flags", bits = 7 }
        "#;
    let map = RegisterMap::parse(BYTES, "test", "test").unwrap();
    let vendor = Vendor {
        addressing: Addressing {
            range_write: RangeWrite::IllegalValue,
            ..Addressing::default()
        },
        ..Vendor::default()
    };
    let events = Arc::new(EventLog::new(4));
    let device = Device::new("dev", vendor, &[map], &BTreeMap::new(), events).unwrap();
    let holding = Area::HoldingRegister;
    assert_eq!(device.read(holding, 1, 2), Ok(vec![0x00C8, 0xFFFE]));
    let (count, trim, gain) = (
        device.tag("count").unwrap(),
        device.tag("trim").unwrap(),
        device.tag("gain").unwrap(),
    );
    let ready = device.tag("ready[2]").unwrap();
    // A master that fills the high byte with the sign, and one that leaves it 0.
    device.write(holding, 2, &[0xFF85]).unwrap();
    assert_eq!(device.image().get(trim), -123.0);
    device.write(holding, 2, &[0x0085]).unwrap();
    assert_eq!(device.image().get(trim), -123.0);
    // min and max are of the value, as for any type; what does not fit the byte saturates.
    device.write(holding, 3, &[15]).unwrap();
    assert_eq!(device.image().get(gain), 1.5);
    assert_eq!(device.write(holding, 3, &[21]), Err(Refusal::IllegalValue));
    let mut image = device.image();
    image.set(count, 300.0);
    image.set(trim, -5.0);
    image.set(ready, 1.0);
    assert_eq!((image.get(count), image.get(ready)), (255.0, 1.0));
    drop(image);
    assert_eq!(
        device.read(holding, 1, 5),
        Ok(vec![0x00FF, 0xFFFB, 15, 0, 0x0080])
    );
    let bad = RegisterMap::parse(
        "[points]\nflags = { address = 40001, type = \"uint8\" }\n[bits]\nhigh = { source = \"flags\", bits = 8 }",
        "test",
        "test",
    );
    assert!(bad.unwrap_err().to_string().contains("within 8"));
}

#[test]
fn a_value_out_of_its_range_is_refused_clamped_or_taken() {
    const RANGED: &str = r#"
            [points]
            speedLimit = { address = 40100, type = "float32", access = "read-write", min = 0, max = 5000 }
            mode = { address = 40102, type = "uint16", access = "read-write", min = 1, max = 3 }
        "#;
    let map = RegisterMap::parse(RANGED, "test", "test").unwrap();
    let make = |range_write| {
        let vendor = Vendor {
            addressing: Addressing {
                range_write,
                ..Addressing::default()
            },
            ..Vendor::default()
        };
        let events = Arc::new(EventLog::new(4));
        Device::new(
            "dev",
            vendor,
            std::slice::from_ref(&map),
            &BTreeMap::new(),
            events,
        )
        .unwrap()
    };
    let holding = Area::HoldingRegister;
    let minus_one = codec::encode(DataType::Float32, ByteOrder::ABCD, -1.0);
    let strict = make(RangeWrite::IllegalValue);
    strict.write(holding, 102, &[2]).unwrap();
    assert_eq!(
        strict.write(holding, 100, &minus_one),
        Err(Refusal::IllegalValue)
    );
    assert_eq!(
        strict.write(holding, 100, &[minus_one[0], minus_one[1], 9]),
        Err(Refusal::IllegalValue)
    );
    assert_eq!(
        strict.read(holding, 100, 3),
        Ok(vec![0, 0, 2]),
        "nothing was stored"
    );
    let clamping = make(RangeWrite::Clamp);
    clamping.write(holding, 102, &[9]).unwrap();
    assert_eq!(clamping.read(holding, 102, 1), Ok(vec![3]));
    let plain = make(RangeWrite::Accept);
    plain.write(holding, 102, &[9]).unwrap();
    assert_eq!(plain.read(holding, 102, 1), Ok(vec![9]));
}

#[test]
fn half_a_value_can_be_refused() {
    let device = device(Vendor {
        addressing: Addressing {
            partial_value: PartialValue::IllegalAddress,
            ..Addressing::default()
        },
        ..Vendor::default()
    });
    assert_eq!(
        device.read(Area::HoldingRegister, 121, 1),
        Err(Refusal::IllegalAddress)
    );
    assert_eq!(
        device.read(Area::HoldingRegister, 120, 1),
        Err(Refusal::IllegalAddress)
    );
    assert!(device.read(Area::HoldingRegister, 120, 2).is_ok());
    assert_eq!(
        device.write(Area::HoldingRegister, 141, &[1]),
        Err(Refusal::IllegalAddress)
    );
}

#[test]
fn a_forced_value_stays() {
    let device = device(Vendor::default());
    let set = device.tag("flowSet").unwrap();
    device.force(set, Some(42.0));
    device.image().set(set, 7.0);
    assert_eq!(device.image().get(set), 42.0);
    device
        .write(Area::HoldingRegister, 140, &[0x447A, 0])
        .unwrap();
    assert_eq!(device.image().get(set), 42.0);
    (device.image()).set_words(Area::HoldingRegister, 140, &[0x447A, 0]);
    assert_eq!(device.image().get(set), 42.0);
    assert!(
        device
            .snapshot()
            .iter()
            .find(|t| t.name == "flowSet")
            .unwrap()
            .forced
    );
    device.force(set, None);
    device.image().set(set, 7.0);
    assert_eq!(device.image().get(set), 7.0);
}

#[test]
fn access_can_be_overridden_and_comm_disturbed() {
    let map = RegisterMap::parse(MAP, "test", "test").unwrap();
    let access = BTreeMap::from([("flow".to_owned(), Access::ReadWrite)]);
    let events = Arc::new(EventLog::new(4));
    let device = Device::new(
        "dev",
        Vendor::default(),
        std::slice::from_ref(&map),
        &access,
        events.clone(),
    )
    .unwrap();
    assert_eq!(device.write(Area::HoldingRegister, 120, &[0, 0]), Ok(()));
    let bad = BTreeMap::from([("nope".to_owned(), Access::ReadWrite)]);
    assert!(
        Device::new(
            "dev",
            Vendor::default(),
            std::slice::from_ref(&map),
            &bad,
            events.clone()
        )
        .is_err()
    );
    let input = BTreeMap::from([("level".to_owned(), Access::ReadWrite)]);
    assert!(Device::new("dev", Vendor::default(), &[map], &input, events).is_err());
    assert_eq!(device.comm(), Comm::Normal);
    device.set_comm(Comm::Exception(4), None);
    assert_eq!(device.comm(), Comm::Exception(4));
    device.set_comm(Comm::Silent, Some(0.001));
    std::thread::sleep(std::time::Duration::from_millis(5));
    assert_eq!(device.comm(), Comm::Normal);
}

#[test]
fn a_device_in_simulated_time_waits_for_the_time_to_be_moved() {
    let time = SiteTime::simulated();
    let device = device(Vendor::default()).with_time(time.clone());
    assert_eq!(device.stats().idle(), None);
    device.stats().request();
    device.set_comm(Comm::Silent, Some(10.0));
    std::thread::sleep(std::time::Duration::from_millis(5));
    assert_eq!(device.stats().idle(), Some(0.0));
    assert_eq!(device.comm(), Comm::Silent);
    time.move_to(9_999.0);
    assert_eq!(device.stats().idle(), Some(9.999));
    assert_eq!(device.comm(), Comm::Silent);
    time.move_to(10_000.0);
    assert_eq!(device.comm(), Comm::Normal);
}

#[test]
fn an_array_is_a_value_an_element() {
    let map = RegisterMap::parse(
        r#"
            [points]
            cells = { address = 40101, type = "uint16", scale = 0.001, count = 3, initial = 3.2, access = "read-write", max = 4.5 }
            temps = { address = 40201, type = "int16", count = [2, 2], first = 0 }
            status = { address = 40301, type = "uint16", count = 2 }
            other = { address = 40302, type = "uint16", count = 20 }

            [bits]
            fault = { source = "status", bits = 3, alarm = true }
            "#,
        "test",
        "test",
    )
    .unwrap();
    let vendor = Vendor {
        addressing: Addressing {
            range_write: RangeWrite::IllegalValue,
            ..Addressing::default()
        },
        ..Vendor::default()
    };
    let events = Arc::new(EventLog::new(4));
    let device = Device::new("dev", vendor, &[map], &BTreeMap::new(), events).unwrap();
    let names: Vec<&str> = device.tags().iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names[..3], ["cells[1]", "cells[2]", "cells[3]"]);
    assert_eq!(
        names[3..7],
        ["temps[0,0]", "temps[0,1]", "temps[1,0]", "temps[1,1]"]
    );
    assert_eq!(names[29..], ["fault[1]", "fault[2]"]);
    let cells = device.array("cells").unwrap();
    assert_eq!((cells.tags(), cells.low, cells.len()), (0..3, 1, 3));
    assert_eq!(device.array("temps").unwrap().dims, [2, 2]);
    assert_eq!(device.tags_named("fault"), Some(29..31));
    assert_eq!(device.tags_named("cells[2]"), Some(1..2));
    assert_eq!(device.tag("cells"), None);
    // Every element starts at the initial value, and keeps the point's range and access.
    let holding = Area::HoldingRegister;
    assert_eq!(device.read(holding, 101, 3), Ok(vec![3200, 3200, 3200]));
    assert_eq!(device.write(holding, 103, &[4100]), Ok(()));
    assert_eq!(
        device.write(holding, 102, &[4600]),
        Err(Refusal::IllegalValue)
    );
    assert_eq!(device.events().since(0, 10)[0].text, "cells[3] = 4.1");
    let fault = device.tag("fault[2]").unwrap();
    device.image().set(fault, 1.0);
    assert_eq!(device.read(holding, 301, 2), Ok(vec![0, 8]));
    // status[2] and other[1] share a register; the 19 after it lie alone.
    assert_eq!(device.notes().len(), 1, "{:?}", device.notes());
    assert!(device.notes()[0].contains("status[2] and other[1] overlap at 40302"));
}

#[test]
fn arrays_that_overlap_are_not_noted_element_by_element() {
    let map = RegisterMap::parse(
        r#"
            [points]
            a = { address = 40001, type = "uint16", count = 50 }
            b = { address = 40001, type = "uint16", count = 50 }
            "#,
        "test",
        "test",
    )
    .unwrap();
    let events = Arc::new(EventLog::new(4));
    let device = Device::new("dev", Vendor::default(), &[map], &BTreeMap::new(), events).unwrap();
    assert_eq!(device.notes().len(), OVERLAP_NOTES + 1);
    assert_eq!(device.notes()[OVERLAP_NOTES], "and 40 more values overlap");
}

#[test]
fn names_are_used_once() {
    let build = |text: &str| {
        let map = RegisterMap::parse(text, "test", "test").unwrap();
        let events = Arc::new(EventLog::new(4));
        Device::new("dev", Vendor::default(), &[map], &BTreeMap::new(), events).map(|_| ())
    };
    let element = build(
        "[points]\na = { address = 40001, type = \"uint16\", count = 2 }\n\"a[2]\" = { address = 40010, type = \"uint16\" }",
    );
    assert!(element.unwrap_err().contains("a[2] is used in two maps"));
    let field = build(
        "[points]\na = { address = 40001, type = \"uint16\", count = 2 }\n\"b[1]\" = { address = 40010, type = \"uint16\" }\n[bits]\nb = { source = \"a\", bits = 0 }",
    );
    assert!(field.unwrap_err().contains("b[1] is used in two maps"));
}

#[test]
fn strings_and_initial_values() {
    let map = RegisterMap::parse(
        r#"
            [points]
            serial = { address = 40200, type = "string", length = 12, initial = "PS-0001" }
            label = { address = 40210, type = "string", length = 8, access = "read-write" }
            version = { address = 40220, type = "uint16", initial = 3 }
            "#,
        "test",
        "test",
    )
    .unwrap();
    let events = Arc::new(EventLog::new(4));
    let device = Device::new("dev", Vendor::default(), &[map], &BTreeMap::new(), events).unwrap();
    let holding = Area::HoldingRegister;
    let (serial, label) = (device.tag("serial").unwrap(), device.tag("label").unwrap());
    assert_eq!(
        device.read(holding, 200, 6),
        Ok(vec![0x5053, 0x2D30, 0x3030, 0x3100, 0, 0])
    );
    assert_eq!(
        device.image().scalar(serial),
        Scalar::Text("PS-0001".into())
    );
    let version = device.tag("version").unwrap();
    assert_eq!(device.image().scalar(version), Scalar::Number(3.0));
    // The sixth register of a read-only string is as read-only as its first.
    assert_eq!(
        device.write(holding, 205, &[0x4141]),
        Err(Refusal::IllegalAddress)
    );
    assert_eq!(device.write(holding, 210, &[0x4142, 0x4300, 0, 0]), Ok(()));
    assert_eq!(device.image().scalar(label), Scalar::Text("ABC".into()));
    assert_eq!(device.events().since(0, 10)[0].text, "label = \"ABC\"");
    let mut image = device.image();
    image
        .set_scalar(label, &Scalar::Text("longer than 8".into()))
        .unwrap();
    assert_eq!(image.scalar(label), Scalar::Text("longer t".into()));
    image.set(label, 5.0);
    assert_eq!(
        image.scalar(label),
        Scalar::Text("longer t".into()),
        "a number leaves it"
    );
    assert!(image.set_scalar(label, &Scalar::Number(1.0)).is_err());
    assert!(
        image
            .set_scalar(version, &Scalar::Text("4".into()))
            .is_err()
    );
}
