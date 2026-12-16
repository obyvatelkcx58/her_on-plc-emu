//! The server, asked by a real Modbus TCP client over a local socket.

use std::{
    collections::BTreeMap,
    net::SocketAddr,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

use plc_emu_core::{
    Answer, Comm, Device, EventLog, Personality, RegisterMap, Seconds,
    personality::{Overflow, UnitIdPolicy, UnknownUnit},
};
use plc_emu_modbus::Endpoint;
use plc_emu_modbus_tcp::serve;
use tokio::{net::TcpListener, sync::watch, time::timeout};
use tokio_modbus::{
    ExceptionCode, Request, Response, Slave,
    client::{Context, tcp},
    prelude::*,
};

const MAP: &str = r#"
    [map]
    name = "Test"

    [points]
    flow = { address = 40120, type = "float32", unit = "m3/h" }
    fill = { address = 40130, type = "uint16", scale = 0.1, unit = "%" }
    flowSet = { address = 40140, type = "float32", unit = "m3/h", access = "read-write" }
    mode = { address = 40150, type = "uint16", access = "read-write" }
    level = { address = 30010, type = "int16" }
    run = { address = 17, type = "bool", access = "read-write" }
    door = { address = 10003, type = "bool" }
"#;

fn device(name: &str, personality: Personality) -> Arc<Device> {
    let map = RegisterMap::parse(MAP, "test", "test").unwrap();
    let events = Arc::new(EventLog::new(64));
    Arc::new(Device::new(name, personality, &[map], &BTreeMap::new(), events).unwrap())
}

/// Serves `endpoints` on a free local port.
async fn listen(endpoints: Vec<Endpoint>) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(serve(listener, endpoints));
    address
}

async fn connect(address: SocketAddr, unit: u8) -> Context {
    tcp::connect_slave(address, Slave(unit)).await.unwrap()
}

#[tokio::test]
async fn reads_and_writes_as_the_map_allows() {
    let device = device("dev", Personality::default());
    let p = device.tag("flow").unwrap();
    device.image().set(p, -2500.5);
    device.image().set(device.tag("level").unwrap(), -3.0);
    device.image().set(device.tag("door").unwrap(), 1.0);
    let mut client = connect(listen(vec![Endpoint::new(1, device.clone())]).await, 1).await;

    assert_eq!(
        client.read_holding_registers(120, 2).await.unwrap(),
        Ok(vec![0xC51C, 0x4800])
    );
    assert_eq!(
        client.read_input_registers(10, 1).await.unwrap(),
        Ok(vec![0xFFFD])
    );
    assert_eq!(
        client.read_discrete_inputs(3, 1).await.unwrap(),
        Ok(vec![true])
    );
    // What the map does not name does not exist; a read-only value takes no write.
    let illegal_address = Err(ExceptionCode::IllegalDataAddress);
    assert_eq!(
        client.read_holding_registers(122, 1).await.unwrap(),
        illegal_address
    );
    assert_eq!(
        client.write_single_register(120, 1).await.unwrap(),
        Err(ExceptionCode::IllegalDataAddress)
    );
    // Over the limit of one request: exception 03.
    assert_eq!(
        client.read_holding_registers(0, 126).await.unwrap(),
        Err(ExceptionCode::IllegalDataValue)
    );
    assert_eq!(
        client.read_coils(0, 2001).await.unwrap(),
        Err(ExceptionCode::IllegalDataValue)
    );

    assert_eq!(
        client
            .write_multiple_registers(140, &[0x447A, 0])
            .await
            .unwrap(),
        Ok(())
    );
    assert_eq!(device.image().get(device.tag("flowSet").unwrap()), 1000.0);
    assert_eq!(client.write_single_coil(17, true).await.unwrap(), Ok(()));
    assert_eq!(client.read_coils(17, 1).await.unwrap(), Ok(vec![true]));
    assert_eq!(
        client.write_multiple_coils(17, &[false]).await.unwrap(),
        Ok(())
    );
    assert_eq!(client.read_coils(17, 1).await.unwrap(), Ok(vec![false]));

    // Mask write, and write-then-read in one request.
    assert_eq!(
        client.write_single_register(150, 0x0012).await.unwrap(),
        Ok(())
    );
    assert_eq!(
        client
            .masked_write_register(150, 0x00F2, 0x0025)
            .await
            .unwrap(),
        Ok(())
    );
    assert_eq!(
        client.read_holding_registers(150, 1).await.unwrap(),
        Ok(vec![0x0017])
    );
    let both = client
        .read_write_multiple_registers(150, 1, 150, &[9])
        .await
        .unwrap();
    assert_eq!(both, Ok(vec![9]));

    let stats = device.stats();
    assert_eq!(stats.connections.load(Ordering::Relaxed), 1);
    assert_eq!(stats.exceptions.load(Ordering::Relaxed), 4);
    assert!(stats.requests.load(Ordering::Relaxed) >= 15);
    assert!(stats.idle().unwrap() < 1.0);
    drop(client);
    for _ in 0..50 {
        if stats.connections.load(Ordering::Relaxed) == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(stats.connections.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn a_personality_says_which_functions_and_who_it_is() {
    let mut personality = Personality::builtin("schneider-modicon").unwrap();
    personality.timing = Default::default();
    let device = device("m340", personality);
    let mut client = connect(listen(vec![Endpoint::new(1, device.clone())]).await, 1).await;

    // Modicon: functions 3 and 4 read the same words, plain memory reads zero and takes writes.
    assert_eq!(client.write_single_register(500, 7).await.unwrap(), Ok(()));
    assert_eq!(
        client.read_input_registers(500, 1).await.unwrap(),
        Ok(vec![7])
    );
    assert_eq!(
        client.read_holding_registers(40000, 1).await.unwrap(),
        Err(ExceptionCode::IllegalDataAddress)
    );
    // It has no function 22, and no function 17.
    assert_eq!(
        client.masked_write_register(500, 0, 1).await.unwrap(),
        Err(ExceptionCode::IllegalFunction)
    );
    let server_id = client.call(Request::ReportServerId).await.unwrap();
    assert_eq!(server_id, Err(ExceptionCode::IllegalFunction));

    let basic = client
        .read_device_identification(ReadCode::Basic, 0)
        .await
        .unwrap()
        .unwrap();
    let texts: Vec<&str> = basic
        .device_id_objects
        .iter()
        .filter_map(|o| o.value_as_str())
        .collect();
    assert_eq!(texts, ["Schneider Electric", "BMX P34 2020", "v2.70"]);
    assert!(!basic.more_follows);
    let one = client
        .read_device_identification(ReadCode::Specific, 1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        one.device_id_objects[0].value_as_str(),
        Some("BMX P34 2020")
    );
    let none = client
        .read_device_identification(ReadCode::Specific, 5)
        .await
        .unwrap();
    assert_eq!(none, Err(ExceptionCode::IllegalDataAddress));

    // The generic one says nothing of itself, and reports its server id and that it runs.
    let mut generic = Personality::default();
    generic.identity.server_id = 42;
    let plain = self::device("plain", generic);
    let mut client = connect(listen(vec![Endpoint::new(1, plain.clone())]).await, 1).await;
    let nobody = client
        .read_device_identification(ReadCode::Basic, 0)
        .await
        .unwrap();
    assert_eq!(nobody, Err(ExceptionCode::IllegalFunction));
    let running = client.call(Request::ReportServerId).await.unwrap().unwrap();
    assert_eq!(running, Response::ReportServerId(42, true, Vec::new()));
    plain.set_running(false);
    let stopped = client.call(Request::ReportServerId).await.unwrap().unwrap();
    assert_eq!(stopped, Response::ReportServerId(42, false, Vec::new()));

    // GE: read exception status and the diagnostics echo.
    let mut ge = Personality::builtin("ge-fanuc").unwrap();
    ge.timing = Default::default();
    let mut client = connect(
        listen(vec![Endpoint::new(1, self::device("ge", ge))]).await,
        1,
    )
    .await;
    let status = client
        .call(Request::Custom(7, vec![].into()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status, Response::Custom(7, vec![0].into()));
    let echo = client
        .call(Request::Custom(8, vec![0, 0, 0xA5, 0x37].into()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(echo, Response::Custom(8, vec![0, 0, 0xA5, 0x37].into()));
    // Any other diagnostic is refused. The client library trips over the function code of
    // that exception, so the test reads what it says of it.
    let restart = client
        .call(Request::Custom(8, vec![0, 1, 0, 0].into()))
        .await;
    assert!(
        format!("{restart:?}").contains("IllegalFunction"),
        "{restart:?}"
    );
}

#[tokio::test]
async fn unit_ids_tell_devices_apart() {
    let (a, b) = (
        device("a", Personality::default()),
        device("b", Personality::default()),
    );
    a.image().set(a.tag("fill").unwrap(), 10.0);
    b.image().set(b.tag("fill").unwrap(), 20.0);
    let address = listen(vec![Endpoint::new(1, a), Endpoint::new(2, b)]).await;
    let mut client = connect(address, 1).await;
    assert_eq!(
        client.read_holding_registers(130, 1).await.unwrap(),
        Ok(vec![100])
    );
    client.set_slave(Slave(2));
    assert_eq!(
        client.read_holding_registers(130, 1).await.unwrap(),
        Ok(vec![200])
    );
    // Nobody is unit 9: no answer.
    client.set_slave(Slave(9));
    let silent = timeout(
        Duration::from_millis(200),
        client.read_holding_registers(130, 1),
    )
    .await;
    assert!(silent.is_err(), "{silent:?}");

    // A gateway that says so, and a single device that answers to any unit id or to its own.
    let gateway = Personality {
        unknown_unit: UnknownUnit::GatewayTargetFailed,
        ..Personality::default()
    };
    let address = listen(vec![
        Endpoint::new(1, device("g1", gateway)),
        Endpoint::new(2, device("g2", Personality::default())),
    ])
    .await;
    let mut client = connect(address, 9).await;
    assert_eq!(
        client.read_holding_registers(130, 1).await.unwrap(),
        Err(ExceptionCode::GatewayTargetDevice)
    );

    let address = listen(vec![Endpoint::new(
        1,
        device("any", Personality::default()),
    )])
    .await;
    let mut client = connect(address, 77).await;
    assert_eq!(
        client.read_holding_registers(130, 1).await.unwrap(),
        Ok(vec![0])
    );
    let strict = Personality {
        unit_id: UnitIdPolicy::Strict,
        ..Personality::default()
    };
    let address = listen(vec![Endpoint::new(5, device("strict", strict))]).await;
    let mut client = connect(address, 5).await;
    assert_eq!(
        client.read_holding_registers(130, 1).await.unwrap(),
        Ok(vec![0])
    );
    client.set_slave(Slave(6));
    assert!(
        timeout(
            Duration::from_millis(200),
            client.read_holding_registers(130, 1)
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn the_connection_limit_refuses_or_drops_the_oldest() {
    let mut personality = Personality::default();
    personality.connections.max = 2;
    let device = device("two", personality.clone());
    let address = listen(vec![Endpoint::new(1, device.clone())]).await;
    let mut first = connect(address, 1).await;
    let mut second = connect(address, 1).await;
    assert!(first.read_holding_registers(130, 1).await.unwrap().is_ok());
    assert!(second.read_holding_registers(130, 1).await.unwrap().is_ok());
    // The third is closed at once; the first two go on.
    let mut third = connect(address, 1).await;
    assert!(third.read_holding_registers(130, 1).await.is_err());
    assert!(first.read_holding_registers(130, 1).await.unwrap().is_ok());
    assert_eq!(device.stats().refused.load(Ordering::Relaxed), 1);
    assert_eq!(device.stats().connections.load(Ordering::Relaxed), 2);
    assert!(
        device
            .events()
            .since(0, 10)
            .iter()
            .any(|e| e.kind == "connection")
    );

    personality.connections.overflow = Overflow::DropOldest;
    let device = self::device("drop", personality);
    let address = listen(vec![Endpoint::new(1, device.clone())]).await;
    let mut first = connect(address, 1).await;
    let mut second = connect(address, 1).await;
    assert!(first.read_holding_registers(130, 1).await.unwrap().is_ok());
    assert!(second.read_holding_registers(130, 1).await.unwrap().is_ok());
    let mut third = connect(address, 1).await;
    assert!(third.read_holding_registers(130, 1).await.unwrap().is_ok());
    assert!(
        first.read_holding_registers(130, 1).await.is_err(),
        "the oldest was closed"
    );
    assert!(second.read_holding_registers(130, 1).await.unwrap().is_ok());
}

#[tokio::test]
async fn a_silent_connection_is_closed_after_the_idle_timeout() {
    let mut personality = Personality::default();
    personality.connections.idle_timeout = Seconds(0.15);
    let address = listen(vec![Endpoint::new(1, device("idle", personality))]).await;
    let mut client = connect(address, 1).await;
    for _ in 0..4 {
        assert!(client.read_holding_registers(130, 1).await.unwrap().is_ok());
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(client.read_holding_registers(130, 1).await.is_err());
}

#[tokio::test]
async fn communication_can_be_disturbed() {
    let device = device("dev", Personality::default());
    let mut client = connect(listen(vec![Endpoint::new(1, device.clone())]).await, 1).await;
    device.set_comm(Comm::Exception(6), None);
    assert_eq!(
        client.read_holding_registers(130, 1).await.unwrap(),
        Err(ExceptionCode::ServerDeviceBusy)
    );
    device.set_comm(Comm::Slow(0.2), None);
    let begun = Instant::now();
    assert!(client.read_holding_registers(130, 1).await.unwrap().is_ok());
    assert!(begun.elapsed() >= Duration::from_millis(200));
    device.set_comm(Comm::Silent, Some(0.3));
    assert!(
        timeout(
            Duration::from_millis(150),
            client.read_holding_registers(130, 1)
        )
        .await
        .is_err()
    );
    // A fresh connection, once the fault is over: the old one has a request without answer.
    tokio::time::sleep(Duration::from_millis(250)).await;
    let mut client = connect(listen(vec![Endpoint::new(1, device.clone())]).await, 1).await;
    assert!(client.read_holding_registers(130, 1).await.unwrap().is_ok());
}

#[tokio::test]
async fn an_answer_takes_the_time_the_personality_says() {
    let mut personality = Personality::default();
    personality.timing.delay = Seconds(0.05);
    personality.timing.jitter = Seconds(0.02);
    let mut client = connect(
        listen(vec![Endpoint::new(1, device("slow", personality))]).await,
        1,
    )
    .await;
    for _ in 0..5 {
        let begun = Instant::now();
        assert!(client.read_holding_registers(130, 1).await.unwrap().is_ok());
        let took = begun.elapsed();
        assert!(
            took >= Duration::from_millis(50) && took < Duration::from_millis(200),
            "{took:?}"
        );
    }
}

/// A scan counter that ticks every `period`.
fn ticking(period: Duration) -> watch::Receiver<u64> {
    let (ticks, scans) = watch::channel(0_u64);
    tokio::spawn(async move {
        let mut every = tokio::time::interval(period);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            ticks.send_modify(|count| *count += 1);
        }
    });
    scans
}

#[tokio::test]
async fn requests_wait_for_the_end_of_the_scan() {
    let period = Duration::from_millis(100);
    let mut personality = Personality {
        scan: Seconds(0.1),
        ..Personality::default()
    };
    personality.timing.answer = Answer::EndOfScan;
    let device = device("scan", personality);
    let endpoint = Endpoint {
        unit_id: 1,
        device,
        scans: Some(ticking(period)),
    };
    let mut client = connect(listen(vec![endpoint]).await, 1).await;

    // Asked one after the other, each answer comes a scan after the one before.
    assert!(client.read_holding_registers(130, 1).await.unwrap().is_ok());
    let begun = Instant::now();
    for _ in 0..5 {
        assert!(client.read_holding_registers(130, 1).await.unwrap().is_ok());
    }
    let took = begun.elapsed();
    assert!(
        took >= Duration::from_millis(440) && took < Duration::from_millis(700),
        "{took:?}"
    );
}

#[tokio::test]
async fn a_scan_serves_only_so_many_requests() {
    let mut personality = Personality {
        scan: Seconds(0.1),
        ..Personality::default()
    };
    personality.timing.answer = Answer::EndOfScan;
    personality.timing.per_scan = 2;
    let device = device("few", personality);
    let scans = ticking(Duration::from_millis(100));
    let address = listen(vec![Endpoint {
        unit_id: 1,
        device,
        scans: Some(scans),
    }])
    .await;

    // Six masters ask at the same moment: two are served a scan, so the last wait three scans.
    let mut clients = Vec::new();
    for _ in 0..6 {
        clients.push(connect(address, 1).await);
    }
    let begun = Instant::now();
    let mut asked = Vec::new();
    for mut client in clients {
        asked.push(tokio::spawn(async move {
            client
                .read_holding_registers(130, 1)
                .await
                .unwrap()
                .unwrap();
            begun.elapsed()
        }));
    }
    let mut took = Vec::new();
    for answer in asked {
        took.push(answer.await.unwrap());
    }
    took.sort();
    assert!(took[1] < Duration::from_millis(150), "{took:?}");
    assert!(
        took[2] >= Duration::from_millis(90) && took[3] < Duration::from_millis(250),
        "{took:?}"
    );
    assert!(
        took[5] >= Duration::from_millis(190) && took[5] < Duration::from_millis(400),
        "{took:?}"
    );
}
