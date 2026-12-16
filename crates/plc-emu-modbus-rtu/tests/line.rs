//! A line as its master hears it at the other end of a pseudo-terminal: through a real Modbus RTU
//! client, and byte by byte. The CRCs of those bytes were worked out apart from the emulator.

#![cfg(unix)]

use std::{
    collections::BTreeMap,
    fs::File,
    os::unix::fs::symlink,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use plc_emu_core::{Comm, Device, EventLog, Personality, RegisterMap, SiteTime};
use plc_emu_modbus::Endpoint;
use plc_emu_modbus_rtu::{Line, Parity, Serial};
use plc_emu_serial::Port;
use tokio::{
    io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _},
    time::{sleep, timeout},
};
use tokio_modbus::{
    ExceptionCode, Request, Response, Slave,
    client::{Context, rtu},
    prelude::*,
};

const MAP: &str = r#"
    [points]
    fill = { address = 40130, type = "uint16", scale = 0.1, unit = "%" }
    mode = { address = 40150, type = "uint16", access = "read-write" }
    level = { address = 30010, type = "int16" }
    door = { address = 10003, type = "bool" }
"#;

/// Reads `fill` of unit 1, where it is 10 %, and of unit 2, where it is 20 %.
const READ_1: &str = "01 03 00 82 00 01 24 22";
const FILL_1: &str = "01 03 02 00 64 b9 af";
const READ_2: &str = "02 03 00 82 00 01 24 11";
const FILL_2: &str = "02 03 02 00 c8 fd d2";

/// A device with plain memory around its map, whose `fill` is `fill`.
fn device(fill: f64) -> Device {
    let mut personality = Personality::default();
    personality.functions.extend([7, 8]);
    personality.addressing.words = 1000;
    personality.addressing.bits = 3000;
    personality.identity.vendor_name = "Maker".into();
    personality.identity.product_code = "Model 1".into();
    personality.identity.server_id = 42;
    let map = RegisterMap::parse(MAP, "test", "test").unwrap();
    let events = Arc::new(EventLog::new(64));
    let device = Device::new("dev", personality, &[map], &BTreeMap::new(), events).unwrap();
    set(&device, "fill", fill);
    device
}

fn set(device: &Device, name: &str, value: f64) {
    device.image().set(device.tag(name).unwrap(), value);
}

fn get(device: &Device, name: &str) -> f64 {
    device.image().get(device.tag(name).unwrap())
}

/// A line on a pseudo-terminal of its own.
fn line(baud: u32) -> Serial {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let name = format!(
        "plc-emu-line-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    Serial {
        port: format!("pty:{}", std::env::temp_dir().join(name).display()),
        baud,
        parity: Parity::Even,
        stop_bits: None,
    }
}

fn link(serial: &Serial) -> PathBuf {
    serial.port.strip_prefix("pty:").unwrap().into()
}

/// Serves two devices on a line, at the unit ids 1 and 2.
fn two(serial: &Serial) -> [Arc<Device>; 2] {
    let devices = [Arc::new(device(10.0)), Arc::new(device(20.0))];
    let endpoints = vec![
        Endpoint::new(1, devices[0].clone()),
        Endpoint::new(2, devices[1].clone()),
    ];
    tokio::spawn(Line::open(serial).unwrap().serve(endpoints));
    devices
}

fn bytes(hex: &str) -> Vec<u8> {
    let byte = |text| u8::from_str_radix(text, 16).unwrap();
    hex.split_whitespace().map(byte).collect()
}

/// What comes until nothing does for a while.
async fn heard(port: &mut (impl AsyncRead + Unpin)) -> String {
    let mut all: Vec<u8> = Vec::new();
    let mut piece = [0; 256];
    while let Ok(count) = timeout(Duration::from_millis(200), port.read(&mut piece)).await {
        all.extend(&piece[..count.unwrap()]);
    }
    let hex: Vec<String> = all.iter().map(|byte| format!("{byte:02x}")).collect();
    hex.join(" ")
}

async fn ask(port: &mut (impl AsyncRead + AsyncWrite + Unpin), hex: &str) -> String {
    port.write_all(&bytes(hex)).await.unwrap();
    heard(port).await
}

#[tokio::test]
async fn every_function() {
    let serial = line(115_200);
    let [device, _] = two(&serial);
    set(&device, "level", -3.0);
    set(&device, "door", 1.0);
    let mut client: Context = rtu::attach_slave(serial.connect().unwrap(), Slave(1));

    let pattern = [
        true, false, true, true, false, false, false, true, true, false,
    ];
    assert_eq!(
        client.write_multiple_coils(20, &pattern).await.unwrap(),
        Ok(())
    );
    assert_eq!(
        client.read_coils(20, 10).await.unwrap(),
        Ok(pattern.to_vec())
    );
    assert_eq!(client.write_single_coil(21, true).await.unwrap(), Ok(()));
    assert_eq!(client.write_single_coil(20, false).await.unwrap(), Ok(()));
    assert_eq!(
        client.read_coils(20, 3).await.unwrap(),
        Ok(vec![false, true, true])
    );
    assert_eq!(
        client.read_discrete_inputs(3, 1).await.unwrap(),
        Ok(vec![true])
    );
    assert_eq!(
        client.read_input_registers(10, 1).await.unwrap(),
        Ok(vec![0xFFFD])
    );

    let words: Vec<u16> = (0..123).map(|n| n * 500).collect();
    assert_eq!(
        client.write_multiple_registers(200, &words).await.unwrap(),
        Ok(())
    );
    assert_eq!(
        client.read_holding_registers(200, 123).await.unwrap(),
        Ok(words)
    );
    assert_eq!(
        client.write_single_register(150, 0x12).await.unwrap(),
        Ok(())
    );
    let masked = client.masked_write_register(150, 0xF2, 0x25).await.unwrap();
    assert_eq!((masked, get(&device, "mode")), (Ok(()), f64::from(0x17)));
    let both = client.read_write_multiple_registers(150, 2, 151, &[9]);
    assert_eq!(both.await.unwrap(), Ok(vec![0x17, 9]));

    // The longest answers there are.
    assert_eq!(
        client
            .read_holding_registers(0, 125)
            .await
            .unwrap()
            .unwrap()
            .len(),
        125
    );
    assert_eq!(
        client.read_coils(0, 2000).await.unwrap().unwrap().len(),
        2000
    );

    let status = client
        .call(Request::Custom(7, vec![].into()))
        .await
        .unwrap();
    assert_eq!(status, Ok(Response::Custom(7, vec![0].into())));
    let running = client.call(Request::ReportServerId).await.unwrap();
    let name = b"Model 1".to_vec();
    assert_eq!(running, Ok(Response::ReportServerId(42, true, name)));
    let who = client
        .read_device_identification(ReadCode::Basic, 0)
        .await
        .unwrap()
        .unwrap();
    let texts: Vec<_> = who
        .device_id_objects
        .iter()
        .filter_map(|o| o.value_as_str())
        .collect();
    assert_eq!(texts[..2], ["Maker", "Model 1"]);

    assert_eq!(
        client.read_holding_registers(5000, 1).await.unwrap(),
        Err(ExceptionCode::IllegalDataAddress)
    );
    assert_eq!(
        client.read_holding_registers(0, 126).await.unwrap(),
        Err(ExceptionCode::IllegalDataValue)
    );
    device.set_comm(Comm::Exception(6), None);
    assert_eq!(
        client.read_holding_registers(0, 1).await.unwrap(),
        Err(ExceptionCode::ServerDeviceBusy)
    );
}

#[tokio::test]
async fn a_device_answers_to_its_own_unit_id() {
    let serial = line(19_200);
    let devices = two(&serial);
    let mut port = serial.connect().unwrap();
    assert_eq!(ask(&mut port, READ_1).await, FILL_1);
    assert_eq!(ask(&mut port, READ_2).await, FILL_2);
    assert_eq!(
        ask(&mut port, "09 03 00 82 00 01 25 6a").await,
        "",
        "there is no unit 9"
    );

    // A write to unit id 0 is for both.
    assert_eq!(ask(&mut port, "00 06 00 96 00 07 29 f5").await, "");
    assert_eq!(
        devices.each_ref().map(|device| get(device, "mode")),
        [7.0, 7.0]
    );

    devices[0].set_comm(Comm::Silent, None);
    assert_eq!(ask(&mut port, READ_1).await, "");
}

#[tokio::test]
async fn what_is_no_request_of_a_known_function() {
    let serial = line(19_200);
    two(&serial);
    let mut port = serial.connect().unwrap();
    assert_eq!(
        ask(&mut port, "01 08 00 00 a5 37 da 8d").await,
        "01 08 00 00 a5 37 da 8d"
    );
    for (what, request, answer) in [
        (
            "another diagnostic",
            "01 08 00 01 00 00 b1 cb",
            "01 88 01 87 c0",
        ),
        ("an unknown function", "01 41 aa bb 6f 1f", "01 c1 01 b0 50"),
        ("another MEI type", "01 2b 0d 00 00 81 e7", "01 ab 01 9e f0"),
        (
            "no such read code",
            "01 2b 0e 09 00 77 b7",
            "01 ab 03 1f 31",
        ),
        (
            "a coil neither on nor off",
            "01 05 00 11 12 34 90 b8",
            "01 85 03 02 91",
        ),
        ("a read of no count", "01 03 00 82 71 b9", "01 83 03 01 31"),
        (
            "three bytes for two registers",
            "01 10 00 8c 00 02 03 01 02 03 c8 ef",
            "01 90 03 0c 01",
        ),
        ("a wrong CRC", "01 03 00 82 00 01 24 23", ""),
        ("the exception of another device", "01 83 02 c0 f1", ""),
    ] {
        assert_eq!(ask(&mut port, request).await, answer, "{what}");
    }
}

#[tokio::test]
async fn frames_come_in_pieces_or_together() {
    let serial = line(19_200);
    two(&serial);
    let mut port = serial.connect().unwrap();

    let request = bytes(READ_1);
    port.write_all(&request[..3]).await.unwrap();
    sleep(Duration::from_millis(20)).await;
    port.write_all(&request[3..]).await.unwrap();
    assert_eq!(heard(&mut port).await, FILL_1);

    // Another device, its answer, and noise before the request.
    let line = format!("09 03 00 82 00 01 25 6a 09 03 02 00 64 58 6e ff {READ_2}");
    assert_eq!(ask(&mut port, &line).await, FILL_2);

    // What was cut off does not spoil what comes later.
    assert_eq!(ask(&mut port, "01 03 00 82 00").await, "");
    let unknown = ask(&mut port, "01 41 aa bb 6f 1f").await;
    assert_eq!(unknown, "01 c1 01 b0 50");
    let garbage = "55 ".repeat(1000);
    assert_eq!(ask(&mut port, &garbage).await, "");
    assert_eq!(ask(&mut port, READ_1).await, FILL_1);
}

#[tokio::test]
async fn a_slow_device_does_not_hold_up_another() {
    let serial = line(19_200);
    let [slow, _] = two(&serial);
    slow.set_comm(Comm::Slow(0.15), None);
    let mut port = serial.connect().unwrap();
    port.write_all(&bytes(READ_1)).await.unwrap();
    sleep(Duration::from_millis(30)).await;
    assert_eq!(ask(&mut port, READ_2).await, format!("{FILL_2} {FILL_1}"));
}

#[tokio::test]
async fn bytes_take_their_time_but_for_simulated_time() {
    let serial = line(9600);
    let simulated = device(10.0).with_time(SiteTime::simulated());
    let endpoints = vec![
        Endpoint::new(1, Arc::new(device(10.0))),
        Endpoint::new(2, Arc::new(simulated)),
    ];
    tokio::spawn(Line::open(&serial).unwrap().serve(endpoints));
    let mut client = rtu::attach_slave(serial.connect().unwrap(), Slave(1));
    // A request of 8 bytes, 3.5 characters of silence and an answer of 205 bytes.
    let wire = Duration::from_secs_f64((8.0 + 3.5 + 205.0) * 11.0 / 9600.0);

    let begun = Instant::now();
    assert!(client.read_holding_registers(0, 100).await.unwrap().is_ok());
    let took = begun.elapsed();
    assert!(took >= wire && took < wire * 2, "{took:?} for {wire:?}");

    client.set_slave(Slave(2));
    let begun = Instant::now();
    assert!(client.read_holding_registers(0, 100).await.unwrap().is_ok());
    assert!(begun.elapsed() < wire / 2, "{:?}", begun.elapsed());
}

#[tokio::test]
async fn the_link_is_there_as_long_as_the_line_is() {
    let serial = line(19_200);
    let link = link(&serial);
    // One that was killed has left its own.
    symlink("/dev/pts/gone", &link).unwrap();
    let first = Line::open(&serial).unwrap();
    assert!(link.exists());
    // The link leads to another line now, whose it is.
    let second = Line::open(&serial).unwrap();
    drop(first);
    assert!(link.exists());
    drop(second);
    assert!(!link.is_symlink());

    std::fs::write(&link, "not a link").unwrap();
    assert!(Line::open(&serial).is_err());
    assert_eq!(std::fs::read_to_string(&link).unwrap(), "not a link");
    std::fs::remove_file(&link).unwrap();
}

#[tokio::test]
async fn masters_come_and_go() {
    let serial = line(19_200);
    two(&serial);
    let link = link(&serial);
    for _ in 0..3 {
        let mut port = serial.connect().unwrap();
        assert_eq!(ask(&mut port, READ_1).await, FILL_1);
    }

    // One that has the port for itself alone, and was killed: the kernel keeps the others out.
    let alone = Serial {
        port: link.display().to_string(),
        parity: Parity::None,
        ..serial.clone()
    };
    let alone = Line::open(&alone).unwrap();
    let opens = || File::options().read(true).write(true).open(&link).is_ok();
    assert!(!opens());
    sleep(Duration::from_millis(1200)).await;
    assert!(opens());
    drop(alone);

    // One that did not wait for its answer: the next one does not get it.
    let mut port = serial.connect().unwrap();
    port.write_all(&bytes(READ_2)).await.unwrap();
    sleep(Duration::from_millis(200)).await;
    let mut port = serial.connect().unwrap();
    assert_eq!(ask(&mut port, READ_1).await, FILL_1);
}

#[tokio::test]
async fn a_port_of_the_host() {
    // The other end of a pseudo-terminal stands for an adapter.
    let path = link(&line(19_200));
    let mut adapter = Port::pseudo(&path).unwrap();
    let serial = Serial {
        port: path.display().to_string(),
        parity: Parity::None,
        ..line(19_200)
    };
    // One that cannot be set as the line needs it says so: this one has no parity bit.
    let even = Serial {
        parity: Parity::Even,
        ..serial.clone()
    };
    assert!(Line::open(&even).is_err());

    let line = Line::open(&serial).unwrap();
    let served = tokio::spawn(line.serve(vec![Endpoint::new(1, Arc::new(device(10.0)))]));
    adapter.write(&bytes(READ_1)).await.unwrap();
    let mut answer: Vec<u8> = Vec::new();
    let mut piece = [0; 256];
    while answer.len() < 7 {
        let count = timeout(Duration::from_secs(1), adapter.read(&mut piece)).await;
        answer.extend(&piece[..count.unwrap().unwrap()]);
    }
    assert_eq!(answer, bytes(FILL_1));
    assert!(Line::open(&serial).is_err(), "it is in use");

    // An adapter that is pulled out.
    drop(adapter);
    let ended = timeout(Duration::from_secs(5), served).await;
    assert!(ended.unwrap().unwrap().is_err());
    assert!(Line::open(&serial).is_err(), "it is gone");
}
