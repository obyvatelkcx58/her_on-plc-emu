use std::sync::{Arc, Mutex};

use axum::{
    Json,
    extract::{Path, State},
};
use serde_json::{Value as Json_, json};

use super::*;
use crate::{launch::Reachable, link::Link, runtime::Runtime, site::Site};

#[tokio::test]
async fn a_part_refuses_what_another_one_has_to_do() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/pumping/site.toml"
    );
    let mut site = Site::load(path.as_ref()).unwrap();
    site.part(&["pump".into()], Link::Join("main:7084".into()))
        .unwrap();
    let runtime = Runtime::build(&site).unwrap();
    let devices = runtime.stations.iter().map(|station| Reachable {
        name: station.config.name.clone(),
        address: station.config.listen,
        serial: None,
        unit_id: station.config.unit_id,
        device: station.device.clone(),
    });
    let api = Arc::new(Api {
        devices: devices.collect(),
        runtime: Arc::new(Mutex::new(runtime)),
        site: site.name,
        link: None,
    });

    let act = async |name: &str, what: &str| {
        let path = Path((name.to_owned(), what.to_owned()));
        action(State(api.clone()), path).await.map_err(|e| e.0)
    };
    assert!(act("pump-1", "reset").await.is_ok());
    // It would put the initial values in the place of those the station has over there.
    assert_eq!(act("station", "reset").await.unwrap_err(), 409);

    let put = async |name: &str, point: &str, body: Json_| {
        let path = Path((name.to_owned(), point.to_owned()));
        set_point(State(api.clone()), path, Json(body))
            .await
            .map_err(|e| e.0)
    };
    assert!(
        put("station", "flowSet", json!({"value": 100}))
            .await
            .is_ok()
    );
    assert_eq!(
        put("station", "flowSet", json!({"force": 100}))
            .await
            .unwrap_err(),
        409
    );
    assert!(
        put("pump-1", "speedSet", json!({"force": 100}))
            .await
            .is_ok()
    );

    let poke = Poke {
        path: "DRIVE_FAULT".into(),
        value: json!(1),
    };
    let (status, why) = world_poke(State(api.clone()), Json(poke))
        .await
        .unwrap_err();
    assert_eq!(status, 409);
    assert_eq!(
        why,
        "the world runs in another part of the site, which this one cannot ask"
    );
    // Nor does it show the variables it does not share, which stand still here.
    let held = api.runtime().variables(None);
    assert!(held.iter().any(|(name, _)| name == "DRIVE_FAULT"));
    assert!(!held.iter().any(|(name, _)| name.contains('.')), "{held:?}");
}

#[test]
fn every_route_is_described() {
    let (_, doc) = described();
    let doc = serde_json::to_value(&doc).unwrap();
    let mut paths: Vec<String> = doc["paths"]
        .as_object()
        .unwrap()
        .iter()
        .flat_map(|(path, item)| {
            item.as_object()
                .unwrap()
                .keys()
                .map(move |method| format!("{} {path}", method.to_uppercase()))
        })
        .collect();
    paths.sort();
    assert_eq!(
        paths,
        [
            "GET /api/devices",
            "GET /api/devices/{name}",
            "GET /api/devices/{name}/points",
            "GET /api/devices/{name}/variables",
            "GET /api/events",
            "GET /api/health",
            "GET /api/world/variables",
            "POST /api/devices/{name}/comm",
            "POST /api/devices/{name}/{action}",
            "PUT /api/devices/{name}/points/{point}",
            "PUT /api/devices/{name}/variables",
            "PUT /api/world/variables",
        ]
    );
    assert_eq!(doc["info"]["version"], env!("CARGO_PKG_VERSION"));
    let comm = &doc["components"]["schemas"]["CommChange"];
    assert_eq!(comm["required"], json!(["mode"]), "{comm:#}");
    assert!(
        comm["properties"]["seconds"]["oneOf"].is_array(),
        "{comm:#}"
    );
    assert_eq!(
        doc["paths"]["/api/events"]["get"]["summary"],
        "What happened."
    );
    // Every answer says what it is, as OpenAPI requires.
    for (path, item) in doc["paths"].as_object().unwrap() {
        for (method, operation) in item.as_object().unwrap() {
            for (status, answer) in operation["responses"].as_object().unwrap() {
                assert!(
                    answer["description"].is_string(),
                    "{method} {path} {status}"
                );
            }
        }
    }
}
