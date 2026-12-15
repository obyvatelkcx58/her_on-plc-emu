//! The REST API: what the devices hold and do, and the levers of a test.
//!
//! | Method and path | What it does |
//! | --- | --- |
//! | `GET /api/health` | The site's name, uptime and devices |
//! | `GET /api/devices` | Every device: address, personality, scan, state, counters |
//! | `GET /api/devices/{name}` | One device, with its programs and the notes on its maps |
//! | `GET /api/devices/{name}/points` | The values of its maps, in engineering units; a string's, its text; an array's, each element as `name[3]` |
//! | `PUT /api/devices/{name}/points/{point}` | `{"value": 12.5}` (`{"value": "text"}` for a string) sets a value as its program would; `{"force": 12.5}` forces it, `{"force": null}` releases it |
//! | `GET /api/devices/{name}/variables?filter=x` | Its programs' variables |
//! | `PUT /api/devices/{name}/variables` | `{"path": "Main.mode", "value": 2}` |
//! | `POST /api/devices/{name}/comm` | `{"mode": "silent" \| "exception" \| "slow" \| "normal", "code": 6, "delay": 0.5, "seconds": 10}` |
//! | `POST /api/devices/{name}/stop`, `/run`, `/reset`, `/reload` | Stop its programs, run them, run them from their initial values, read their files again |
//! | `GET /api/world/variables?filter=x`, `PUT /api/world/variables` | The world's variables |
//! | `GET /api/events?since=0&limit=100` | What happened: writes, faults, program logs, connections |

use std::sync::{Arc, Mutex, MutexGuard};

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{get, post, put},
};
use plc_emu_core::{Comm, DataType, Scalar};
use plc_emu_st::Value;
use serde::Deserialize;
use serde_json::{Value as Json_, json};

use crate::{launch::Reachable, runtime::Runtime, site};

/// What the handlers share.
#[derive(Debug)]
pub struct Api {
    /// The machines.
    pub runtime: Arc<Mutex<Runtime>>,
    /// The devices, as the network sees them.
    pub devices: Vec<Reachable>,
    /// The site's name.
    pub site: String,
}

type Reply = Result<Json<Json_>, (StatusCode, String)>;

fn not_found(what: impl std::fmt::Display) -> (StatusCode, String) {
    (StatusCode::NOT_FOUND, format!("there is no {what}"))
}

fn bad(why: impl std::fmt::Display) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, why.to_string())
}

impl Api {
    fn runtime(&self) -> MutexGuard<'_, Runtime> {
        self.runtime.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn find(&self, name: &str) -> Result<usize, (StatusCode, String)> {
        let folded = site::fold(name);
        self.devices
            .iter()
            .position(|d| site::fold(&d.name) == folded)
            .ok_or_else(|| not_found(format!("device {name}")))
    }
}

/// The routes, over `state`.
pub fn router(state: Arc<Api>) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/devices", get(devices))
        .route("/api/devices/{name}", get(device))
        .route("/api/devices/{name}/points", get(points))
        .route("/api/devices/{name}/points/{point}", put(set_point))
        .route("/api/devices/{name}/variables", get(variables).put(poke))
        .route("/api/devices/{name}/comm", post(comm))
        .route("/api/devices/{name}/{action}", post(action))
        .route("/api/world/variables", get(world_variables).put(world_poke))
        .route("/api/events", get(events))
        .with_state(state)
}

/// A program's value as JSON: a duration as `T#..ms`.
pub fn to_json(value: &Value) -> Json_ {
    match value {
        Value::Bool(b) => json!(b),
        Value::Int(n) => json!(n),
        Value::Real(x) if x.is_finite() => json!(x),
        Value::Real(_) => Json_::Null,
        Value::Time(ms) => json!(format!("T#{ms}ms")),
        Value::Str(s) => json!(s),
        Value::Array(items) | Value::Record(items) => {
            Json_::Array(items.iter().map(to_json).collect())
        }
    }
}

/// JSON as a program's value: `"T#5s"` is a duration.
pub fn from_json(value: &Json_) -> Result<Value, String> {
    Ok(match value {
        Json_::Bool(b) => Value::Bool(*b),
        Json_::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => Value::Real(n.as_f64().unwrap_or(0.0)),
        },
        Json_::String(text) => match site::duration(text) {
            Some(ms) => Value::Time(ms),
            None => Value::Str(text.clone()),
        },
        Json_::Array(items) => Value::Array(items.iter().map(from_json).collect::<Result<_, _>>()?),
        other => return Err(format!("{other} is not a value a program holds")),
    })
}

fn comm_text(comm: Comm) -> String {
    match comm {
        Comm::Normal => "normal".into(),
        Comm::Silent => "silent".into(),
        Comm::Exception(code) => format!("exception {code:02X}"),
        Comm::Slow(seconds) => format!("slow, {seconds} s more"),
    }
}

fn summary(api: &Api, at: usize, runtime: &Runtime) -> Json_ {
    let station = &runtime.stations[at];
    let reach = &api.devices[at];
    let device = &reach.device;
    let stats = device.stats();
    let load =
        |counter: &std::sync::atomic::AtomicU64| counter.load(std::sync::atomic::Ordering::Relaxed);
    json!({
        "name": reach.name,
        "description": station.config.description,
        "personality": device.personality().name,
        "address": reach.address.map(|a| a.to_string()),
        "unit_id": reach.unit_id,
        "running": device.running(),
        "fault": station.fault,
        "scan_ms": station.period_ms(),
        "scans": station.scans,
        "last_scan_us": station.last_scan_us,
        "max_scan_us": station.max_scan_us,
        "hardware_scan_us": station.hardware_scan_us,
        "comm": comm_text(device.comm()),
        "stats": {
            "requests": load(&stats.requests),
            "exceptions": load(&stats.exceptions),
            "writes": load(&stats.writes),
            "connections": load(&stats.connections),
            "refused": load(&stats.refused),
            "idle_s": stats.idle(),
        },
    })
}

async fn health(State(api): State<Arc<Api>>) -> Reply {
    let runtime = api.runtime();
    let faults: Vec<&str> = runtime
        .stations
        .iter()
        .filter(|s| s.fault.is_some())
        .map(|s| s.config.name.as_str())
        .collect();
    Ok(Json(json!({
        "site": api.site,
        "uptime_s": runtime.uptime(),
        "devices": api.devices.len(),
        "faults": faults,
        "world": runtime.world.as_ref().map(|w| json!({ "running": w.running, "fault": w.fault, "scans": w.scans })),
    })))
}

async fn devices(State(api): State<Arc<Api>>) -> Reply {
    let runtime = api.runtime();
    Ok(Json(Json_::Array(
        (0..api.devices.len())
            .map(|at| summary(&api, at, &runtime))
            .collect(),
    )))
}

async fn device(State(api): State<Arc<Api>>, Path(name): Path<String>) -> Reply {
    let at = api.find(&name)?;
    let runtime = api.runtime();
    let mut answer = summary(&api, at, &runtime);
    let station = &runtime.stations[at];
    let programs: Vec<Json_> = station
        .programs()
        .iter()
        .map(|p| json!({ "name": p.name, "program": p.program, "interval_ms": p.interval_ms }))
        .collect();
    answer["programs"] = json!(programs);
    answer["program_files"] = json!(
        station
            .config
            .programs
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
    );
    answer["notes"] = json!(station.device.notes());
    answer["timing"] = json!(station.device.personality().timing);
    answer["clock"] = json!(station.device.personality().clock);
    answer["hardware"] = json!(station.device.personality().hardware);
    let count = station.instructions;
    answer["instructions"] = json!({ "bit": count.bit, "word": count.word, "float": count.float });
    Ok(Json(answer))
}

async fn points(State(api): State<Arc<Api>>, Path(name): Path<String>) -> Reply {
    let at = api.find(&name)?;
    Ok(Json(json!(api.devices[at].device.snapshot())))
}

async fn set_point(
    State(api): State<Arc<Api>>,
    Path((name, point)): Path<(String, String)>,
    Json(body): Json<Json_>,
) -> Reply {
    let at = api.find(&name)?;
    let device = &api.devices[at].device;
    let tag = device
        .tag(&point)
        .or_else(|| device.tag_folded(&point.to_uppercase()))
        .ok_or_else(|| not_found(format!("value {point}")))?;
    let number = |v: &Json_| {
        v.as_f64()
            .or_else(|| v.as_bool().map(|b| f64::from(u8::from(b))))
    };
    if let Some(force) = body.get("force") {
        if let DataType::String(_) = device.tags()[tag].data_type {
            return Err(bad("a string cannot be forced"));
        }
        match force {
            Json_::Null => device.force(tag, None),
            other => device.force(
                tag,
                Some(number(other).ok_or_else(|| bad("force is a number, true, false or null"))?),
            ),
        }
    } else if let Some(value) = body.get("value") {
        let value = match value {
            Json_::String(text) => Scalar::Text(text.clone()),
            other => Scalar::Number(
                number(other).ok_or_else(|| bad("value is a number, true, false or text"))?,
            ),
        };
        device.image().set_scalar(tag, &value).map_err(bad)?;
    } else {
        return Err(bad("give {\"value\": ...} or {\"force\": ...}"));
    }
    let value = device.image().scalar(tag);
    Ok(Json(
        json!({ "name": device.tags()[tag].name, "value": value }),
    ))
}

#[derive(Debug, Deserialize)]
struct Filter {
    filter: Option<String>,
}

fn listed(variables: Vec<(String, Value)>, filter: Option<&str>) -> Json_ {
    let filter = filter.map(str::to_lowercase);
    let map: serde_json::Map<String, Json_> = variables
        .into_iter()
        .filter(|(name, _)| {
            filter
                .as_ref()
                .is_none_or(|f| name.to_lowercase().contains(f))
        })
        .map(|(name, value)| (name, to_json(&value)))
        .collect();
    Json_::Object(map)
}

async fn variables(
    State(api): State<Arc<Api>>,
    Path(name): Path<String>,
    Query(filter): Query<Filter>,
) -> Reply {
    let at = api.find(&name)?;
    Ok(Json(listed(
        api.runtime().variables(Some(at)),
        filter.filter.as_deref(),
    )))
}

async fn world_variables(State(api): State<Arc<Api>>, Query(filter): Query<Filter>) -> Reply {
    Ok(Json(listed(
        api.runtime().variables(None),
        filter.filter.as_deref(),
    )))
}

#[derive(Debug, Deserialize)]
struct Poke {
    path: String,
    value: Json_,
}

fn do_poke(api: &Api, at: Option<usize>, poke: &Poke) -> Reply {
    let value = from_json(&poke.value).map_err(bad)?;
    let mut runtime = api.runtime();
    runtime.poke(at, &poke.path, value).map_err(bad)?;
    let now = runtime.watch(at, &poke.path).map(|v| to_json(&v));
    Ok(Json(json!({ "path": poke.path, "value": now })))
}

async fn poke(
    State(api): State<Arc<Api>>,
    Path(name): Path<String>,
    Json(body): Json<Poke>,
) -> Reply {
    let at = api.find(&name)?;
    do_poke(&api, Some(at), &body)
}

async fn world_poke(State(api): State<Arc<Api>>, Json(body): Json<Poke>) -> Reply {
    do_poke(&api, None, &body)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CommChange {
    mode: String,
    code: Option<u8>,
    delay: Option<f64>,
    seconds: Option<f64>,
}

async fn comm(
    State(api): State<Arc<Api>>,
    Path(name): Path<String>,
    Json(body): Json<CommChange>,
) -> Reply {
    let at = api.find(&name)?;
    let comm = match body.mode.as_str() {
        "normal" => Comm::Normal,
        "silent" => Comm::Silent,
        "exception" => Comm::Exception(body.code.unwrap_or(4)),
        "slow" => Comm::Slow(body.delay.unwrap_or(1.0).max(0.0)),
        other => {
            return Err(bad(format!(
                "mode {other} is not normal, silent, exception or slow"
            )));
        }
    };
    let device = &api.devices[at].device;
    device.set_comm(comm, body.seconds);
    let until = body
        .seconds
        .map(|s| format!(" for {s} s"))
        .unwrap_or_default();
    device.events().push(
        device.name(),
        "fault",
        format!("communication: {}{until}", comm_text(comm)),
    );
    Ok(Json(json!({ "comm": comm_text(device.comm()) })))
}

async fn action(
    State(api): State<Arc<Api>>,
    Path((name, action)): Path<(String, String)>,
) -> Reply {
    let at = api.find(&name)?;
    let mut runtime = api.runtime();
    let mut warnings = Vec::new();
    match action.as_str() {
        "stop" => runtime.stop(at),
        "run" => runtime.restart(at, false),
        "reset" => runtime.restart(at, true),
        "reload" => warnings = runtime.reload(at).map_err(|e| bad(format!("{e:#}")))?,
        other => {
            return Err(not_found(format!(
                "action {other}: stop, run, reset or reload"
            )));
        }
    }
    let answer = summary(&api, at, &runtime);
    Ok(Json(json!({ "device": answer, "warnings": warnings })))
}

#[derive(Debug, Deserialize)]
struct Since {
    since: Option<u64>,
    limit: Option<usize>,
}

async fn events(State(api): State<Arc<Api>>, Query(since): Query<Since>) -> Reply {
    let runtime = api.runtime();
    let events = runtime.events.since(
        since.since.unwrap_or(0),
        since.limit.unwrap_or(100).min(10_000),
    );
    Ok(Json(json!(events)))
}
