//! The example site in parts: its pumps run beside the rest of it, joined to it by the link alone.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use plc_emu::{
    launch::{Bind, Running},
    link::Link,
    site::Site,
};
use plc_emu_st::Value;

/// The part of the example that runs `only`, ten times as fast as the host's time.
fn part(only: &[&str], link: Link) -> Site {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/pumping/site.toml");
    let mut site = Site::load(&path).expect("the example site");
    let only: Vec<String> = only.iter().map(|name| (*name).to_owned()).collect();
    site.part(&only, link).expect("devices of the example");
    site.time_scale = 10.0;
    site
}

fn get(running: &Running, device: &str, value: &str) -> f64 {
    let device = &running.device(device).expect("a device").device;
    let tag = device.tag(value).expect("a value of it");
    device.image().get(tag)
}

fn set(running: &Running, device: &str, value: &str, to: f64) {
    let device = &running.device(device).expect("a device").device;
    let tag = device.tag(value).expect("a value of it");
    device.image().set(tag, to);
}

fn poke(running: &Running, variable: &str, to: Value) {
    let mut runtime = running.runtime.lock().expect("the runtime");
    runtime.poke(None, variable, to).expect("the world's");
}

fn said(running: &Running, what: &str) -> bool {
    let events = running.runtime.lock().expect("the runtime").events.clone();
    let said = events.since(0, usize::MAX);
    said.iter()
        .any(|e| e.source == "link" && e.text.contains(what))
}

/// Long enough for a host that has much else to do.
const PATIENCE: Duration = Duration::from_secs(60);

async fn start(site: &Site, bind: Bind) -> Running {
    tokio::time::timeout(PATIENCE, Running::start(site, bind))
        .await
        .expect("a part that starts in time")
        .expect("a part that starts")
}

async fn until(what: &str, holds: impl Fn() -> bool) {
    let begun = Instant::now();
    while !holds() {
        assert!(begun.elapsed() < PATIENCE, "never: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_site_in_two_parts_runs_as_one() {
    let listen = Link::Listen("127.0.0.1:0".parse().expect("an address"));
    let rest = part(&["station", "flowmeter", "vent"], listen);
    let main = start(&rest, Bind::Ephemeral).await;
    let address = main.link.expect("where the others join").to_string();
    let pumps = part(&["pump"], Link::Join(address));
    let drives = start(&pumps, Bind::Ephemeral).await;

    // Each device answers masters at the part that runs it, and nowhere else.
    for (running, device, answers) in [
        (&main, "station", true),
        (&main, "pump-1", false),
        (&drives, "station", false),
        (&drives, "pump-1", true),
        (&drives, "pump-2", true),
    ] {
        let reach = running.device(device).expect("a device");
        assert_eq!(reach.address.is_some(), answers, "{device}");
    }
    assert!(said(&main, "pump-1, pump-2 joined"));

    // The station starts a pump of the other part; its flow comes back through the world.
    set(&main, "station", "flowSet", 150.0);
    set(&main, "station", "runCmd", 1.0);
    until("the pump gives the flow", || {
        get(&main, "station", "flow") > 149.0 && get(&main, "station", "pumpsRunning") == 1.0
    })
    .await;
    assert!(get(&drives, "pump-1", "speed") > 1000.0);
    // What a device off this part holds is all here, its text too.
    assert_eq!(get(&main, "pump-1", "ratedSpeed"), 1480.0);

    // The world's variable stops the pump over there, and the station turns to the other one.
    poke(&main, "DRIVE_FAULT", Value::Int(1));
    until("the second pump takes over", || {
        get(&main, "station", "pumpFault") == 1.0
            && get(&drives, "pump-1", "speed") == 0.0
            && get(&drives, "pump-2", "speed") > 1000.0
            && get(&main, "station", "flow") > 149.0
    })
    .await;

    // The same devices cannot run twice: one that asks to waits until they are gone.
    let twice = Running::start(&pumps, Bind::Ephemeral);
    let twice = tokio::time::timeout(Duration::from_millis(500), twice);
    assert!(twice.await.is_err());

    // The part goes: its devices keep their last values. It comes back, and runs on.
    drop(drives);
    until("the main part hears of it", || said(&main, "pump-2 gone")).await;
    assert!(get(&main, "pump-2", "speed") > 1000.0);
    poke(&main, "DRIVE_FAULT", Value::Int(0));
    let drives = start(&pumps, Bind::Ephemeral).await;
    until("the flow is back", || {
        get(&main, "station", "flow") > 149.0
            && get(&drives, "pump-1", "speed") + get(&drives, "pump-2", "speed") > 1000.0
            && get(&main, "station", "pumpFault") == 0.0
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_part_joins_again_when_the_main_one_comes_back() {
    let site = |link| part(&["station", "flowmeter", "vent"], link);
    let free = Link::Listen("127.0.0.1:0".parse().expect("an address"));
    let main = start(&site(free), Bind::Ephemeral).await;
    let address = main.link.expect("where the others join");
    let pumps = part(&["pump"], Link::Join(address.to_string()));
    let drives = start(&pumps, Bind::Ephemeral).await;
    drop(main);
    until("the pumps hear of it", || said(&drives, "is gone")).await;

    let mut again = site(Link::Listen(address));
    again.http = None;
    for device in &mut again.devices {
        device.listen = None;
    }
    let main = start(&again, Bind::AsConfigured).await;
    until("the pumps join again", || said(&main, "joined")).await;
    poke(&main, "AMBIENT_C", Value::Real(33.5));
    until("the world's values arrive", || {
        let runtime = drives.runtime.lock().expect("the runtime");
        runtime.watch(None, "AMBIENT_C") == Some(Value::Real(33.5))
    })
    .await;
}
