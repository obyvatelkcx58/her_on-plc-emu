//! The probe, pointed at emulated controllers whose behaviour is known.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use plc_emu_core::{Answer, Device, EventLog, Personality, RegisterMap, Seconds};
use plc_emu_modbus::Endpoint;
use plc_emu_modbus_tcp::{Options, probe, probe::Outcome, serve};
use tokio::{net::TcpListener, sync::watch};

const MAP: &str = r#"
    [points]
    counter = { address = 40000, type = "uint16" }
    level = { address = 40001, type = "uint16" }
"#;

fn device(personality: Personality) -> Arc<Device> {
    let map = RegisterMap::parse(MAP, "test", "test").unwrap();
    let events = Arc::new(EventLog::new(64));
    Arc::new(Device::new("dev", personality, &[map], &BTreeMap::new(), events).unwrap())
}

#[tokio::test]
async fn it_sees_a_controller_that_answers_between_scans() {
    let mut personality = Personality::builtin("schneider-modicon").unwrap();
    personality.scan = Seconds(0.04);
    personality.timing.per_scan = 0;
    personality.timing.scan_jitter = Seconds(0.0);
    personality.connections.max = 3;
    assert_eq!(personality.timing.answer, Answer::EndOfScan);
    let device = device(personality);

    // A scan every 40 ms, which counts up a register.
    let (ticks, scans) = watch::channel(0_u64);
    let scanned = device.clone();
    tokio::spawn(async move {
        let counter = scanned.tag("counter").unwrap();
        let mut every = tokio::time::interval(Duration::from_millis(40));
        loop {
            every.tick().await;
            let mut image = scanned.image();
            let next = (image.get(counter) + 1.0) % 60000.0;
            image.set(counter, next);
            drop(image);
            ticks.send_modify(|count| *count += 1);
        }
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = listener.local_addr().unwrap();
    tokio::spawn(serve(
        listener,
        vec![Endpoint {
            unit_id: 1,
            device,
            scans: Some(scans),
        }],
    ));

    let options = Options {
        address: 1,
        samples: 40,
        watch: Some(0),
        watch_for: Duration::from_secs(1),
        connections: 5,
        ..Options::default()
    };
    let report = probe(target, &options).await;
    println!("{report}\n{}", report.personality());

    let scan = report.scan.expect("served once a scan");
    assert!((0.03..0.06).contains(&scan), "{scan}");
    let outcome = |function: u8| {
        &report
            .functions
            .iter()
            .find(|(f, _)| *f == function)
            .unwrap()
            .1
    };
    assert_eq!(*outcome(3), Outcome::Answer);
    assert_eq!(
        *outcome(17),
        Outcome::Exception(1),
        "a Modicon has no function 17"
    );
    assert_eq!(*outcome(43), Outcome::Answer);
    assert_eq!(report.identity[0], (0, "Schneider Electric".to_owned()));
    assert_eq!(report.largest_read, Some(125));
    assert_eq!(report.over_limit, Some(Outcome::Exception(3)));
    assert_eq!(report.same_words, Some(true));
    assert_eq!(report.other_unit, Some(Outcome::Answer));
    assert_eq!(
        report.far[0].1,
        Outcome::Answer,
        "9998 is inside the %MW memory"
    );
    assert_eq!(report.far[2].1, Outcome::Exception(2));
    let (shortest, middle, count) = report.changes.unwrap();
    assert!(
        count >= 10 && (30.0..60.0).contains(&middle) && shortest >= 25.0,
        "{:?}",
        report.changes
    );
    assert_eq!(report.connections, Some((3, 5, true)));

    let draft = report.personality();
    assert!(draft.contains("answer = \"end-of-scan\""), "{draft}");
    assert!(
        draft.contains("max = 3") && draft.contains("overflow = \"refuse\""),
        "{draft}"
    );
    assert!(
        draft.contains("vendor_name = \"Schneider Electric\""),
        "{draft}"
    );
    let parsed = Personality::parse(&draft).expect("the draft is a personality");
    assert_eq!(parsed.timing.answer, Answer::EndOfScan);
}

#[tokio::test]
async fn it_sees_a_strict_device_that_answers_at_once() {
    let mut personality = Personality::default();
    personality.timing.delay = Seconds(0.004);
    personality.timing.jitter = Seconds(0.002);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = listener.local_addr().unwrap();
    tokio::spawn(serve(listener, vec![Endpoint::new(1, device(personality))]));

    let options = Options {
        samples: 30,
        timeout: Duration::from_millis(500),
        ..Options::default()
    };
    let report = probe(target, &options).await;
    println!("{report}");
    assert_eq!(report.scan, None);
    assert!(
        (3.5..15.0).contains(&report.back_to_back.min),
        "{}",
        report.back_to_back
    );
    assert_eq!(report.largest_read, Some(2), "the map names two registers");
    assert_eq!(report.over_limit, None);
    assert!(
        report
            .far
            .iter()
            .all(|(_, outcome)| *outcome == Outcome::Exception(2))
    );
    assert_eq!(
        report.same_words, None,
        "function 4 has nothing at that address"
    );
    let draft = report.personality();
    assert!(
        draft.contains("unmapped_read = \"illegal-address\""),
        "{draft}"
    );
    assert!(Personality::parse(&draft).is_ok(), "{draft}");
}

#[tokio::test]
async fn it_says_when_nobody_is_there() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = listener.local_addr().unwrap();
    drop(listener);
    let report = probe(
        target,
        &Options {
            timeout: Duration::from_millis(300),
            ..Options::default()
        },
    )
    .await;
    assert!(
        matches!(report.functions[0].1, Outcome::Failed(_)),
        "{:?}",
        report.functions
    );
    assert_eq!(report.functions.len(), 1);
}
