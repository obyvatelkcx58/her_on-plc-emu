//! Integration tests: the site of the tests, started in the process of the test as a library
//! starts it, and asked the three ways it can be: by Modbus TCP, by Modbus RTU on its serial
//! line, and by its REST API. What comes in one way is there on the others.

#![cfg(unix)]

use std::time::{Duration, Instant};

use plc_emu::{
    launch::{Bind, Running},
    site::Site,
};
use plc_emu_tests::{PATIENCE, TestSite, ask};
use serde_json::{Value as Json, json};
use tokio_modbus::{
    ExceptionCode, Slave,
    client::{Context, rtu, tcp},
    prelude::*,
};

/// The site of the tests, running at free ports and on a pseudo-terminal, for the test `name`.
async fn running(name: &str) -> (Running, TestSite) {
    let files = TestSite::copy(name);
    let site = Site::load(&files.file("site.toml")).expect("the site of the tests");
    let start = Running::start(&site, Bind::Ephemeral);
    let started = tokio::time::timeout(PATIENCE, start).await;
    let running = started.expect("a site that starts in time");
    (running.expect("a site that starts"), files)
}

/// Two masters of `device`: one at its address, one at the other end of its serial line.
async fn masters(running: &Running, device: &str) -> (Context, Context) {
    let reach = running.device(device).expect("a device");
    let unit = Slave(reach.unit_id);
    let address = reach.address.expect("an address");
    let network = tcp::connect_slave(address, unit).await;
    let serial = reach.serial.as_ref().expect("a serial line");
    let line = rtu::attach_slave(serial.connect().expect("the line"), unit);
    (network.expect("Modbus TCP"), line)
}

/// What the REST API of the site answers. It is asked off the threads that serve it.
async fn rest(running: &Running, method: &'static str, path: &str, body: Json) -> (u16, Json) {
    let http = running.http.expect("a REST API");
    let path = path.to_owned();
    let asked = tokio::task::spawn_blocking(move || ask(http, method, &path, &body));
    asked.await.expect("an answer")
}

/// The value of `point`, as the REST API gives it.
async fn value(running: &Running, device: &str, point: &str) -> f64 {
    let path = format!("/api/devices/{device}/points");
    let (status, points) = rest(running, "GET", &path, Json::Null).await;
    assert_eq!(status, 200, "{points}");
    let points = points.as_array().expect("points");
    let found = points.iter().find(|found| found["name"] == point);
    found.expect("a point")["value"].as_f64().expect("a number")
}

/// Sets `point` as the program of the device would.
async fn set(running: &Running, device: &str, point: &str, to: Json) {
    let path = format!("/api/devices/{device}/points/{point}");
    let (status, told) = rest(running, "PUT", &path, json!({"value": to})).await;
    assert_eq!(status, 200, "{told}");
}

/// The two words of `value`, the high one first.
fn words(value: f32) -> [u16; 2] {
    let bits = value.to_bits();
    [(bits >> 16) as u16, bits as u16]
}

async fn until(what: &str, mut holds: impl AsyncFnMut() -> bool) {
    let begun = Instant::now();
    while !holds().await {
        assert!(begun.elapsed() < PATIENCE, "never: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_comes_in_one_way_is_there_on_the_others() {
    let (running, _files) = running("ways").await;
    let (mut network, mut line) = masters(&running, "instrument").await;

    // The setpoint, 40003 and 40004, written by Modbus TCP.
    let warm = words(22.5);
    let written = network.write_multiple_registers(2, &warm).await;
    assert_eq!(written.expect("an answer"), Ok(()));
    let read = line.read_holding_registers(2, 2).await;
    assert_eq!(read.expect("an answer"), Ok(warm.to_vec()));
    assert_eq!(value(&running, "instrument", "setpoint").await, 22.5);

    // And on the serial line.
    let cool = words(18.0);
    let written = line.write_multiple_registers(2, &cool).await;
    assert_eq!(written.expect("an answer"), Ok(()));
    let read = network.read_holding_registers(2, 2).await;
    assert_eq!(read.expect("an answer"), Ok(cool.to_vec()));
    assert_eq!(value(&running, "instrument", "setpoint").await, 18.0);

    // The temperature, 40001 and 40002, is no master's to write: the REST API sets it.
    let refused = network.write_multiple_registers(0, &words(30.0)).await;
    assert_eq!(
        refused.expect("an answer"),
        Err(ExceptionCode::IllegalDataAddress)
    );
    set(&running, "instrument", "temperature", json!(18.25)).await;
    let room = Ok(words(18.25).to_vec());
    let read = network.read_holding_registers(0, 2).await;
    assert_eq!(read.expect("an answer"), room);
    let read = line.read_holding_registers(0, 2).await;
    assert_eq!(read.expect("an answer"), room);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_program_works_on_what_each_way_sets() {
    let (running, _files) = running("program").await;
    let (mut network, mut line) = masters(&running, "controller").await;

    // Enabled on the serial line, coil 1: the room is colder than the setpoint, so the heating,
    // coil 2, starts. It has started once: 40007.
    let enabled = line.write_single_coil(0, true).await;
    assert_eq!(enabled.expect("an answer"), Ok(()));
    until("the heating starts", async || {
        network.read_coils(1, 1).await.expect("an answer") == Ok(vec![true])
    })
    .await;
    let starts = network.read_holding_registers(6, 1).await;
    assert_eq!(starts.expect("an answer"), Ok(vec![1]));

    // The window is a discrete input, which no master writes: opened by the REST API, it stops
    // the heating, and shut again it starts it once more.
    set(&running, "controller", "windowOpen", json!(true)).await;
    until("the heating stops", async || {
        line.read_coils(1, 1).await.expect("an answer") == Ok(vec![false])
    })
    .await;
    set(&running, "controller", "windowOpen", json!(false)).await;
    until("the heating starts again", async || {
        line.read_coils(1, 1).await.expect("an answer") == Ok(vec![true])
    })
    .await;
    assert_eq!(value(&running, "controller", "starts").await, 2.0);

    // A setpoint below the room's temperature, written by Modbus TCP, the low word first as the
    // controller has it, stops it too.
    let [high, low] = words(15.0);
    let written = network.write_multiple_registers(2, &[low, high]).await;
    assert_eq!(written.expect("an answer"), Ok(()));
    until("the heating stops for good", async || {
        line.read_coils(1, 1).await.expect("an answer") == Ok(vec![false])
    })
    .await;
    assert_eq!(value(&running, "controller", "setpoint").await, 15.0);
    assert_eq!(value(&running, "controller", "starts").await, 2.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_rest_api_shows_its_description() {
    let (running, _files) = running("pages").await;
    let (status, described) = rest(&running, "GET", "/api/openapi.json", Json::Null).await;
    assert_eq!(status, 200);
    assert!(
        described["paths"]["/api/devices"].is_object(),
        "{described}"
    );

    // Swagger UI and ReDoc read it from where their pages are.
    for (path, shows) in [("/doc", "swagger-ui"), ("/redoc", "<redoc")] {
        let (status, page) = rest(&running, "GET", path, Json::Null).await;
        assert_eq!(status, 200, "{path}");
        let page = page.as_str().expect("a page");
        assert!(
            page.contains(shows) && page.contains("\"api/openapi.json\""),
            "{path}: {page}"
        );
    }

    // Where ReDoc was before leads to where it is.
    let (status, _) = rest(&running, "GET", "/api/docs", Json::Null).await;
    assert_eq!(status, 308);
}
