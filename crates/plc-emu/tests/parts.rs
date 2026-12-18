//! Sites in parts: the example with its pumps beside the rest of it, joined to it by the link
//! alone, and a small one that keeps values, its parts in processes of their own too.

use std::{
    net::SocketAddr,
    path::Path,
    time::{Duration, Instant},
};

use plc_emu::{
    launch::{Bind, Running},
    link::Link,
    site::Site,
};
use plc_emu_st::Value;
use serde_json::{Value as Json, json};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::TcpStream,
};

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

/// Two devices with one program, which keeps how often it started, how often the world's bell
/// rang, and a value of the map.
const SITE: &str = r#"
    [site]
    http = "127.0.0.1:0"
    retain = "kept.json"

    [world]
    programs = ["world.st"]

    [[devices]]
    name = "near"
    listen = "127.0.0.1:0"
    maps = ["map.toml"]
    programs = ["count.st"]

    [[devices]]
    name = "far"
    listen = "127.0.0.1:0"
    unit_id = 2
    maps = ["map.toml"]
    programs = ["count.st"]
"#;

const MAP: &str = r#"
    [points]
    divisor = { address = 40001, type = "uint16", access = "read-write" }
    total = { address = 40002, type = "uint32", retain = true }
"#;

const COUNT: &str = "PROGRAM Main
    VAR RETAIN starts : DINT; END_VAR
    VAR started : BOOL; END_VAR
    IF NOT started THEN
        started := TRUE;
        starts := starts + 1;
        EMU_LOG('start', starts);
    END_IF;
    total := total + 1 / divisor;
    END_PROGRAM
    PROGRAM Edge
    VAR RETAIN rung : DINT; END_VAR
    rung := rung + 1;
    END_PROGRAM
    CONFIGURATION counting
        TASK Often(INTERVAL := T#10ms);
        TASK OnBell(SINGLE := BELL);
        PROGRAM main WITH Often : Main;
        PROGRAM edge WITH OnBell : Edge;
    END_CONFIGURATION";

const WORLD: &str = "VAR_GLOBAL BELL : BOOL; END_VAR
    PROGRAM World
    END_PROGRAM";

/// The file of that site, in a folder of its own for the test `name`.
fn counting(name: &str) -> std::path::PathBuf {
    let site = SITE.replace("maps =", "initial = { divisor = 1 }\n    maps =");
    let files = [
        ("count.st", COUNT),
        ("map.toml", MAP),
        ("site.toml", &site),
        ("world.st", WORLD),
    ];
    written(name, &files)
}

/// The site of these files, in a folder of its own for the test `name`.
fn written(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
    let folder = std::env::temp_dir().join(format!("plc-emu-parts-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).expect("a folder");
    for (file, text) in files {
        std::fs::write(folder.join(file), text).expect("a file");
    }
    folder.join("site.toml")
}

fn kept(site: &Path) -> Json {
    let text = std::fs::read_to_string(site.with_file_name("kept.json")).expect("what is kept");
    serde_json::from_str(&text).expect("JSON")
}

/// What the REST API at `http` answers: its status, and JSON or a text.
async fn ask(http: SocketAddr, method: &str, path: &str, body: Json) -> (u16, Json) {
    let body = match body {
        Json::Null => String::new(),
        body => body.to_string(),
    };
    let request = format!(
        "{method} {path} HTTP/1.0\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    let mut stream = TcpStream::connect(http).await.expect("the REST API");
    let sent = stream.write_all(request.as_bytes()).await;
    sent.expect("a request");
    let mut answer = String::new();
    let read = stream.read_to_string(&mut answer).await;
    read.expect("an answer");
    let (head, body) = answer.split_once("\r\n\r\n").expect("an answer");
    let status = head.split(' ').nth(1).and_then(|code| code.parse().ok());
    let body = serde_json::from_str(body).unwrap_or_else(|_| Json::String(body.to_owned()));
    (status.expect("a status"), body)
}

/// The two parts of the site at `path`, which run `near` and `far`.
async fn near_and_far(path: &Path) -> (Running, Running) {
    let part = |only: &str, link| {
        let mut site = Site::load(path).expect("the site");
        site.part(&[only.to_owned()], link).expect("a part");
        site
    };
    let listen = Link::Listen("127.0.0.1:0".parse().expect("an address"));
    let near = start(&part("near", listen), Bind::Ephemeral).await;
    let address = near.link.expect("where the others join").to_string();
    let far = start(&part("far", Link::Join(address)), Bind::Ephemeral).await;
    (near, far)
}

fn whole(running: &Running, device: usize, variable: &str) -> i64 {
    let runtime = running.runtime.lock().expect("the runtime");
    match runtime.watch(Some(device), variable) {
        Some(Value::Int(n)) => n,
        other => panic!("{variable}: {other:?}"),
    }
}

/// Two devices hand each other a number, which `near` raises once `far` has it: it goes there and
/// back as often as they scan, or every other time if both scan at almost the same moment.
#[tokio::test(flavor = "multi_thread")]
async fn a_part_hears_what_a_scan_changed_at_once() {
    let site = r#"
        [[devices]]
        name = "near"
        listen = "127.0.0.1:0"
        maps = ["map.toml"]
        programs = ["throw.st"]
        scan = "10ms"

        [[devices]]
        name = "far"
        listen = "127.0.0.1:0"
        unit_id = 2
        maps = ["map.toml"]
        programs = ["back.st"]
        scan = "10ms"
    "#;
    let files = [
        (
            "throw.st",
            "PROGRAM Throw IF FAR.ball = ball THEN ball := ball + 1; END_IF; END_PROGRAM",
        ),
        ("back.st", "PROGRAM Back ball := NEAR.ball; END_PROGRAM"),
        (
            "map.toml",
            "[points]\nball = { address = 40001, type = 'uint32' }\n",
        ),
        ("site.toml", site),
    ];
    let (near, _far) = near_and_far(&written("ball", &files)).await;
    let scans = || near.runtime.lock().expect("the runtime").stations[0].scans as f64;
    let rounds = || get(&near, "near", "ball");
    let begun = Instant::now();
    loop {
        let before = (scans(), rounds());
        tokio::time::sleep(Duration::from_millis(200)).await;
        let (scans, rounds) = (scans() - before.0, rounds() - before.1);
        if rounds * 3.0 > scans {
            break;
        }
        let late = begun.elapsed() >= PATIENCE;
        assert!(!late, "{rounds} rounds in {scans} scans");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_main_part_keeps_the_values_of_all() {
    let path = counting("keeps");
    let (near, far) = near_and_far(&path).await;

    // The bell of the world rings in the other part too: once each time it goes on.
    for rung in 1..=3 {
        poke(&near, "BELL", Value::Bool(true));
        until("the bell is heard", || whole(&far, 1, "edge.rung") == rung).await;
        let scans = || far.runtime.lock().expect("the runtime").stations[1].scans;
        let heard = scans();
        until("more scans", || scans() > heard + 5).await;
        assert_eq!(whole(&far, 1, "edge.rung"), rung);
        poke(&near, "BELL", Value::Bool(false));
        until("the bell is still", || {
            let runtime = far.runtime.lock().expect("the runtime");
            runtime.watch(None, "BELL") == Some(Value::Bool(false))
        })
        .await;
        let still = scans();
        until("more scans", || scans() > still + 1).await;
    }

    // The part stops, then the main one: the file holds what each had at its end.
    let device = far.devices[1].device.clone();
    far.finish().await;
    let total = device.image().get(device.tag("total").expect("a value"));
    near.finish().await;
    let file = kept(&path);
    let there = &file["devices"]["far"];
    assert_eq!(there["points"]["total"], json!(total));
    assert_eq!(there["variables"]["edge.rung"], 3);
    assert_eq!(there["variables"]["main.starts"], 1);
    assert_eq!(file["devices"]["near"]["variables"]["edge.rung"], 3);

    // The main part alone keeps what the other one left.
    let mut alone = Site::load(&path).expect("the site");
    let listen = Link::Listen("127.0.0.1:0".parse().expect("an address"));
    alone.part(&["near".to_owned()], listen).expect("a part");
    let alone = start(&alone, Bind::Ephemeral).await;
    until("it runs", || whole(&alone, 0, "main.starts") == 2).await;
    alone.finish().await;
    assert_eq!(kept(&path)["devices"]["far"], *there);

    // Both start from it, the other part by way of the main one.
    let (near, far) = near_and_far(&path).await;
    until("both run", || {
        whole(&near, 0, "main.starts") == 3 && whole(&far, 1, "main.starts") == 2
    })
    .await;
    assert!(get(&far, "far", "total") > total);
    assert_eq!(whole(&far, 1, "edge.rung"), 3);

    // A part that ends all at once has told what it kept a second ago or less.
    let begun = Instant::now();
    drop(far);
    near.finish().await;
    let file = kept(&path);
    assert_eq!(
        file["devices"]["far"]["variables"]["edge.rung"], 3,
        "{file:#}"
    );
    assert!(begun.elapsed() < PATIENCE);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_main_part_answers_for_the_whole_site() {
    let (near, far) = near_and_far(&counting("answers")).await;
    let (main, other) = (near.http.expect("an API"), far.http.expect("an API"));
    let null = || Json::Null;
    let devices = async |http| {
        let (status, devices) = ask(http, "GET", "/api/devices", Json::Null).await;
        assert_eq!(status, 200);
        let told = |at: usize, key: &str| devices[at][key].clone();
        [0, 1].map(|at| (told(at, "here"), told(at, "address"), told(at, "unit_id")))
    };
    let address = |running: &Running, name: &str| {
        let reach = running.device(name).expect("a device");
        json!(reach.address.expect("an address").to_string())
    };
    let at_near = (json!(true), address(&near, "near"), json!(1));
    let at_far = (json!(true), address(&far, "far"), json!(2));
    assert_eq!(devices(main).await, [at_near.clone(), at_far.clone()]);
    let unknown = |unit| (json!(false), Json::Null, json!(unit));
    assert_eq!(devices(other).await, [unknown(1), at_far]);

    // What only the part that runs a device can tell or do, the main one asks of it.
    let variables = "/api/devices/Far/variables";
    until("the device runs", || whole(&far, 1, "main.starts") == 1).await;
    let (status, told) = ask(main, "GET", &format!("{variables}?filter=starts"), null()).await;
    assert_eq!((status, told), (200, json!({"main.starts": 1})));
    let starts = json!({"path": "main.starts", "value": 41});
    let (status, told) = ask(main, "PUT", variables, starts.clone()).await;
    assert_eq!((status, told), (200, starts));
    assert_eq!(whole(&far, 1, "main.starts"), 41);
    let wrong = json!({"path": "main.stops", "value": 41});
    assert_eq!(ask(main, "PUT", variables, wrong).await.0, 400);
    let total = "/api/devices/far/points/total";
    let (status, _) = ask(main, "PUT", total, json!({"force": 7})).await;
    assert_eq!((status, get(&far, "far", "total")), (200, 7.0));
    // It stays forced, whatever the other part makes of it.
    set(&near, "far", "total", 9.0);
    until("the force holds", || get(&near, "far", "total") == 7.0).await;
    assert_eq!(get(&far, "far", "total"), 7.0);
    // Another part does not know the way.
    let near_there = "/api/devices/near/variables";
    assert_eq!(ask(other, "GET", near_there, null()).await.0, 409);

    // Its faults and its events are those of the site.
    let divisor = "/api/devices/far/points/divisor";
    let (status, _) = ask(main, "PUT", divisor, json!({"value": 0})).await;
    assert_eq!(status, 200);
    until("the program fails", || !far.devices[1].device.running()).await;
    let (_, health) = ask(main, "GET", "/api/health", null()).await;
    assert_eq!(health["faults"], json!(["far"]));
    let events = near.runtime.lock().expect("the runtime").events.clone();
    until("the main part hears of it", || {
        let events = events.since(0, usize::MAX);
        let texts = events.iter().filter(|event| event.source == "far");
        let texts: Vec<&str> = texts.map(|event| event.text.as_str()).collect();
        texts.contains(&"start 1") && texts.iter().any(|text| text.contains("division by zero"))
    })
    .await;

    // A part that is gone leaves its last values, and can be asked nothing else.
    drop(far);
    until("the main part misses it", || said(&near, "far gone")).await;
    assert_eq!(devices(main).await, [at_near, unknown(2)]);
    let (status, points) = ask(main, "GET", "/api/devices/far/points", null()).await;
    assert_eq!((status, &points[1]["value"]), (200, &json!(7.0)));
    assert_eq!(
        ask(main, "POST", "/api/devices/far/run", null()).await.0,
        409
    );
}

/// The whole site run by the program itself, which starts the other part.
#[cfg(unix)]
mod split {
    use std::{
        io::{BufRead as _, BufReader},
        process::{Child, Command, Stdio},
    };

    use super::*;

    /// A site that runs in a process of its own, killed if a test leaves it.
    struct Site {
        main: Child,
        http: SocketAddr,
    }

    impl Site {
        fn run(path: &Path, options: &[&str]) -> Site {
            let mut main = Command::new(env!("CARGO_BIN_EXE_plc-emu"))
                .arg("run")
                .arg(path)
                .args(options)
                .stdout(Stdio::piped())
                .spawn()
                .expect("the program");
            let told = BufReader::new(main.stdout.take().expect("what it prints"));
            let (found, address) = std::sync::mpsc::channel();
            // Reads on to the end: a program whose output nobody takes would stop at it.
            std::thread::spawn(move || {
                for line in told.lines().map_while(Result::ok) {
                    println!("{line}");
                    if let Some(at) = line.strip_prefix("REST API at http://") {
                        let _ = found.send(at.trim_end_matches("/api/devices").to_owned());
                    }
                }
            });
            let http = address.recv_timeout(PATIENCE).expect("a site that runs");
            Site {
                main,
                http: http.parse().expect("an address"),
            }
        }

        /// How often the programs of each device started, as far as the site can tell.
        async fn starts(&self) -> [Json; 2] {
            let mut starts = [Json::Null, Json::Null];
            for (name, starts) in ["near", "far"].iter().zip(&mut starts) {
                let path = format!("/api/devices/{name}/variables");
                let (_, told) = ask(self.http, "GET", &path, Json::Null).await;
                *starts = told["main.starts"].clone();
            }
            starts
        }

        /// The process of the other part, as the events name it.
        async fn part(&self) -> String {
            let (_, events) = ask(self.http, "GET", "/api/events", Json::Null).await;
            let texts = events.as_array().expect("events").iter();
            let texts = texts.filter_map(|event| event["text"].as_str());
            let mut processes =
                texts.filter_map(|text| text.strip_prefix("the part with far is process "));
            processes.next_back().expect("a process").to_owned()
        }

        fn stop(mut self) {
            signal("TERM", &self.main.id().to_string());
            let begun = Instant::now();
            let status = loop {
                if let Some(status) = self.main.try_wait().expect("a process") {
                    break status;
                }
                assert!(begun.elapsed() < PATIENCE, "it does not stop");
                std::thread::sleep(Duration::from_millis(5));
            };
            assert!(status.success(), "{status}");
        }
    }

    impl Drop for Site {
        fn drop(&mut self) {
            let _ = self.main.kill();
            let _ = self.main.wait();
        }
    }

    fn signal(name: &str, process: &str) -> bool {
        let sent = Command::new("kill")
            .args(["-s", name, process])
            .stderr(Stdio::null())
            .status();
        sent.expect("kill").success()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn one_program_runs_the_parts_of_a_site() {
        let path = counting("split");
        // A serial line too, which the other part opens.
        let text = std::fs::read_to_string(&path).expect("the site");
        let text = text.replace(
            "unit_id = 2",
            "unit_id = 2\n    serial = { port = \"pty:far\" }",
        );
        std::fs::write(&path, text).expect("the site");
        let line = path.with_file_name("far");
        let site = Site::run(&path, &["--split", "far"]);
        let (_, devices) = ask(site.http, "GET", "/api/devices", Json::Null).await;
        for device in devices.as_array().expect("devices") {
            assert_eq!(device["here"], true, "{device:#}");
            assert!(device["address"].is_string(), "{device:#}");
            let serial = device["serial"].is_string();
            assert_eq!(serial, device["name"] == "far", "{device:#}");
        }
        assert!(line.is_symlink(), "the line");
        let runs = async |site: &Site, starts: [i64; 2]| {
            let begun = Instant::now();
            while site.starts().await != starts.map(|n| json!(n)) {
                assert!(begun.elapsed() < PATIENCE, "never: {starts:?}");
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        runs(&site, [1, 1]).await;

        // What the part kept a second ago is with the main one, which starts it again from that.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let first = site.part().await;
        assert!(signal("KILL", &first));
        runs(&site, [1, 2]).await;
        let second = site.part().await;
        assert_ne!(first, second);
        assert!(line.is_symlink(), "the line of the new part");

        site.stop();
        assert!(!signal("0", &second), "the other part is still there");
        assert!(!line.is_symlink(), "the line is left");
        let starts = |name: &str| kept(&path)["devices"][name]["variables"]["main.starts"].take();
        assert_eq!((starts("near"), starts("far")), (json!(1), json!(2)));

        // The same file serves the site in one process.
        let site = Site::run(&path, &[]);
        runs(&site, [2, 3]).await;
        site.stop();

        // A main part that is killed takes the other one with it.
        let site = Site::run(&path, &["--split", "far"]);
        let part = site.part().await;
        drop(site);
        let begun = Instant::now();
        while signal("0", &part) {
            assert!(begun.elapsed() < PATIENCE, "the other part stays");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
