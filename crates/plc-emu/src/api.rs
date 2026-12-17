//! The REST API: what the devices hold and do, and the levers of a test. `GET /api/openapi.json`
//! describes it, generated from the handlers' `#[utoipa::path]` with the routes themselves;
//! `/api/docs` shows the description with ReDoc.
//!
//! | Method and path | What it does |
//! | --- | --- |
//! | `GET /api/health` | The site's name, uptime and devices, and how late the world's scans start |
//! | `GET /api/devices` | Every device: address, serial line, personality, scan, state, counters, how late its scans start (`late_us`, `max_late_us`, `mean_late_us`, and `overruns`: the scans so late that a cycle was left out); `here`: false when only its values are known |
//! | `GET /api/devices/{name}` | One device, with its programs and the notes on its maps |
//! | `GET /api/devices/{name}/points` | The values of its maps, in engineering units; a string's, its text; an array's, each element as `name[3]` |
//! | `PUT /api/devices/{name}/points/{point}` | `{"value": 12.5}` (`{"value": "text"}` for a string) sets a value as its program would; `{"force": 12.5}` forces it, `{"force": null}` releases it |
//! | `GET /api/devices/{name}/variables?filter=x` | Its programs' variables |
//! | `PUT /api/devices/{name}/variables` | `{"path": "Main.mode", "value": 2}` |
//! | `POST /api/devices/{name}/comm` | `{"mode": "silent" \| "exception" \| "slow" \| "normal", "code": 6, "delay": 0.5, "seconds": 10}`; `delay` and `seconds` in seconds, or as `"500ms"` |
//! | `POST /api/devices/{name}/stop`, `/run`, `/restart`, `/reset`, `/reload` | Stop its programs; run them; a warm restart, in which the `RETAIN` variables and the device's memory keep their values; a cold restart, from the initial values; read their files again, keeping what is still `RETAIN` |
//! | `GET /api/world/variables?filter=x`, `PUT /api/world/variables` | The world's variables |
//! | `GET /api/events?since=0&limit=100` | What happened: writes, faults, program logs, connections |
//!
//! Of a [site in parts](crate::link), the main part answers for the whole: what is asked of a
//! device that runs in another part, it asks the REST API of that one. A part that has none, or
//! does not answer, leaves what is known here: the values, and with `here` false the rest as if
//! the device stood still. What only the part that runs the device can do or say is then a 409.

use std::{
    net::SocketAddr,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use anyhow::Context as _;
use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{Path, Query, RawPathParams, Request, State},
    http::{HeaderValue, Method, StatusCode, header::CONTENT_TYPE},
    middleware::{Next, from_fn_with_state},
    response::{Html, IntoResponse as _, Response},
    routing::get,
};
use plc_emu_core::{DataType, Scalar};
use plc_emu_st::Value;
use serde::Deserialize;
use serde_json::{Value as Json_, json};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::TcpStream,
    time::timeout,
};
use utoipa::{IntoParams, OpenApi, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    launch::{CommChange, Reachable},
    link::Shared,
    runtime::Runtime,
    site,
};

/// What the handlers share.
#[derive(Debug)]
pub struct Api {
    /// The machines.
    pub runtime: Arc<Mutex<Runtime>>,
    /// The devices, as the network sees them.
    pub devices: Vec<Reachable>,
    /// The site's name.
    pub site: String,
    /// The other parts of the site, if it runs in parts.
    pub(crate) link: Option<Arc<Shared>>,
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

    /// Refuses what only the part of the site that runs a device can do, or the world when `at`
    /// is `None`.
    fn must_run_here(&self, at: Option<usize>) -> Result<(), (StatusCode, String)> {
        if self.runtime().runs_here(at) {
            return Ok(());
        }
        let name = at.map_or("the world", |at| &self.devices[at].name);
        Err((
            StatusCode::CONFLICT,
            format!("{name} runs in another part of the site, which this one cannot ask"),
        ))
    }

    /// What the parts of the site that joined this one answer to `GET path`: those that do.
    async fn others(&self, path: &str) -> Vec<Json_> {
        let mut answers = Vec::new();
        let parts = self.link.as_ref().map(|link| link.rests());
        for part in parts.unwrap_or_default() {
            let asked = ask(part, &Method::GET, path, None, &[]).await;
            match asked.and_then(|answer| Ok(serde_json::from_slice(&answer.body)?)) {
                Ok(answer) => answers.push(answer),
                Err(error) => tracing::warn!("the part of the site at {part}: {error:#}"),
            }
        }
        answers
    }
}

/// What another REST API answered.
struct Answer {
    status: StatusCode,
    content_type: String,
    body: Vec<u8>,
}

/// How long the REST API of another part of the site may take to answer.
const PATIENCE: Duration = Duration::from_secs(5);

/// Asks the REST API at `address`, in HTTP/1.0: the end of the answer is that of the connection.
async fn ask(
    address: SocketAddr,
    method: &Method,
    path: &str,
    content_type: Option<&HeaderValue>,
    body: &[u8],
) -> anyhow::Result<Answer> {
    let length = body.len();
    let mut request = format!("{method} {path} HTTP/1.0\r\ncontent-length: {length}\r\n");
    if let Some(kind) = content_type.and_then(|kind| kind.to_str().ok()) {
        request += &format!("content-type: {kind}\r\n");
    }
    request += "\r\n";
    let talk = async {
        let mut stream = TcpStream::connect(address).await?;
        stream.write_all(request.as_bytes()).await?;
        stream.write_all(body).await?;
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).await?;
        Ok::<_, std::io::Error>(answer)
    };
    let mut answer = timeout(PATIENCE, talk).await.context("no answer")??;
    let end = (answer.windows(4).position(|four| four == b"\r\n\r\n")).context("half an answer")?;
    let body = answer.split_off(end + 4);
    let head = String::from_utf8_lossy(&answer);
    let mut lines = head.lines();
    let status = (lines.next())
        .and_then(|line| line.split(' ').nth(1)?.parse().ok())
        .context("not an answer of a REST API")?;
    let content_type = lines
        .filter_map(|line| line.split_once(": "))
        .find(|(name, _)| name.eq_ignore_ascii_case(CONTENT_TYPE.as_str()))
        .map(|(_, kind)| kind.to_owned());
    Ok(Answer {
        status,
        content_type: content_type.unwrap_or_default(),
        body,
    })
}

/// The longest body of a request that is passed on: as much as a handler takes.
const LONGEST: usize = 2 << 20;

/// Has the part of the site that runs a device answer what is asked of it. Where it cannot be
/// asked, the handler here does what it can.
async fn pass_on(
    State(api): State<Arc<Api>>,
    params: RawPathParams,
    request: Request,
    next: Next,
) -> Response {
    let device =
        (params.iter().find(|(key, _)| *key == "name")).and_then(|(_, name)| api.find(name).ok());
    let part = device.and_then(|at| api.link.as_ref()?.rest_of(at));
    let Some(part) = part else {
        return next.run(request).await;
    };
    let (head, body) = request.into_parts();
    let body = match to_bytes(body, LONGEST).await {
        Ok(body) => body,
        Err(error) => return bad(error).into_response(),
    };
    let path = head.uri.path_and_query().map_or("/", |path| path.as_str());
    let kind = head.headers.get(CONTENT_TYPE);
    match ask(part, &head.method, path, kind, &body).await {
        Ok(answer) => {
            let kind = [(CONTENT_TYPE, answer.content_type)];
            (answer.status, kind, answer.body).into_response()
        }
        Err(error) => {
            tracing::warn!("the part of the site at {part}: {error:#}");
            next.run(Request::from_parts(head, Body::from(body))).await
        }
    }
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "plc-emu REST API",
        description = "What the devices of a running site hold and do, and the levers of a test. \
            Values are in engineering units; a device is named in any case."
    ),
    tags(
        (name = "site", description = "The site as a whole"),
        (name = "devices", description = "The devices, their values, programs and communication"),
        (name = "world", description = "The programs that simulate the process"),
    )
)]
struct Doc;

/// The routes, over `state`, with their description as OpenAPI at `/api/openapi.json` and as a
/// page at `/api/docs`.
pub fn router(state: Arc<Api>) -> Router {
    let (router, doc) = described();
    let doc = serde_json::to_value(&doc).unwrap_or_default();
    router
        .route_layer(from_fn_with_state(state.clone(), pass_on))
        .route("/api/openapi.json", get(move || async move { Json(doc) }))
        .route("/api/docs", get(|| async { Html(DOCS) }))
        .with_state(state)
}

/// The routes and their description, from the same list: one cannot leave the other behind.
fn described() -> (Router<Arc<Api>>, utoipa::openapi::OpenApi) {
    OpenApiRouter::with_openapi(Doc::openapi())
        .routes(routes!(health))
        .routes(routes!(devices))
        .routes(routes!(device))
        .routes(routes!(points))
        .routes(routes!(set_point))
        .routes(routes!(variables, poke))
        .routes(routes!(comm))
        .routes(routes!(action))
        .routes(routes!(world_variables, world_poke))
        .routes(routes!(events))
        .split_for_parts()
}

/// The page of `/api/docs`: the description, as ReDoc shows it. The browser takes ReDoc from
/// its CDN; without the internet, `/api/openapi.json` is still there.
const DOCS: &str = r#"<!DOCTYPE html>
<html>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>plc-emu REST API</title>
</head>
<body>
<redoc spec-url="openapi.json"></redoc>
<script src="https://cdn.jsdelivr.net/npm/redoc@2/bundles/redoc.standalone.js"></script>
</body>
</html>
"#;

/// A program's value as JSON: a duration as `T#..ms`, a date or a time of day as its literal.
pub fn to_json(value: &Value) -> Json_ {
    match value {
        Value::Bool(b) => json!(b),
        Value::Int(n) => json!(n),
        Value::Big(n) => json!(n),
        Value::Real(x) if x.is_finite() => json!(x),
        Value::Real(_) => Json_::Null,
        Value::Time(_)
        | Value::Date(_)
        | Value::Tod(_)
        | Value::Dt(_)
        | Value::LTime(_)
        | Value::LTod(_)
        | Value::LDt(_) => json!(value.to_string()),
        Value::Str(s) => json!(s),
        Value::Array(items) | Value::Record(items) => {
            Json_::Array(items.iter().map(to_json).collect())
        }
        Value::Ref(_) => json!(value.to_string()),
    }
}

/// JSON as a program's value: `"T#5s"` is a duration, `"DT#2026-12-16-14:30:00"` a date and
/// time.
pub fn from_json(value: &Json_) -> Result<Value, String> {
    Ok(match value {
        Json_::Bool(b) => Value::Bool(*b),
        Json_::Number(n) => match (n.as_i64(), n.as_u64()) {
            (Some(i), _) => Value::Int(i),
            (None, Some(u)) => Value::Big(u),
            (None, None) => Value::Real(n.as_f64().unwrap_or(0.0)),
        },
        Json_::String(text) => site::literal(text).unwrap_or_else(|| Value::Str(text.clone())),
        Json_::Array(items) => Value::Array(items.iter().map(from_json).collect::<Result<_, _>>()?),
        other => return Err(format!("{other} is not a value a program holds")),
    })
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
        "serial": reach.serial.as_ref().map(|s| s.to_string()),
        "here": station.config.here,
        "unit_id": reach.unit_id,
        "running": device.running(),
        "fault": station.fault,
        "scan_ms": station.period_ms(),
        "scans": station.scans,
        "late_us": station.late.last_us,
        "max_late_us": station.late.max_us,
        "mean_late_us": station.late.mean_us(),
        "overruns": station.late.overruns,
        "last_scan_us": station.last_scan_us,
        "max_scan_us": station.max_scan_us,
        "hardware_scan_us": station.hardware_scan_us,
        "comm": device.comm().to_string(),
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

/// The site's state.
///
/// Its name, uptime and devices; the devices whose programs have faulted; and the world: whether
/// it runs, its scans and how late they start.
#[utoipa::path(get, path = "/api/health", tag = "site", responses(
    (status = 200, description = "The site", body = Object, example = json!({
        "site": "pumping", "uptime_s": 12.5, "devices": 5, "faults": [],
        "world": {"running": true, "fault": null, "scans": 125, "late_us": 40,
                  "max_late_us": 900, "mean_late_us": 55, "overruns": 0}
    }))
))]
async fn health(State(api): State<Arc<Api>>) -> Reply {
    let others = api.others("/api/health").await;
    let runtime = api.runtime();
    let faults: Vec<&str> = runtime
        .stations
        .iter()
        .filter(|s| s.fault.is_some())
        .map(|s| s.config.name.as_str())
        .chain(
            (others.iter().filter_map(|other| other["faults"].as_array()))
                .flatten()
                .filter_map(Json_::as_str),
        )
        .collect();
    Ok(Json(json!({
        "site": api.site,
        "uptime_s": runtime.uptime(),
        "devices": api.devices.len(),
        "faults": faults,
        "world": runtime.world.as_ref().map(|w| json!({
            "running": w.running,
            "fault": w.fault,
            "scans": w.scans,
            "late_us": w.late.last_us,
            "max_late_us": w.late.max_us,
            "mean_late_us": w.late.mean_us(),
            "overruns": w.late.overruns,
        })),
    })))
}

/// Every device.
///
/// Its address, serial line, personality, scan, state and counters, the time of its last scan on the emulator
/// and on the hardware, and how late its scans start (`late_us`, `max_late_us`, `mean_late_us`,
/// and `overruns`: the scans so late that a cycle was left out). `here` is false for one that
/// runs in another part of the site which cannot be asked: only its values are known then.
#[utoipa::path(get, path = "/api/devices", tag = "devices", responses(
    (status = 200, description = "The devices, in the order of the site", body = [Object])
))]
async fn devices(State(api): State<Arc<Api>>) -> Reply {
    let others = api.others("/api/devices").await;
    let runtime = api.runtime();
    let device = |at| {
        let mut theirs = others.iter().filter_map(|other| other.get(at));
        (theirs.find(|device| device["here"] == true))
            .map_or_else(|| summary(&api, at, &runtime), Clone::clone)
    };
    Ok(Json((0..api.devices.len()).map(device).collect()))
}

/// One device.
///
/// As `/api/devices` gives it, with its programs, the notes on its maps, its timing, clock and
/// hardware, and the instructions of its last scan.
#[utoipa::path(get, path = "/api/devices/{name}", tag = "devices", params(("name" = String, Path, description = "The device's name, in any case")), responses(
    (status = 200, description = "The device", body = Object),
    (status = 404, description = "There is no such device"),
))]
async fn device(State(api): State<Arc<Api>>, Path(name): Path<String>) -> Reply {
    let at = api.find(&name)?;
    let runtime = api.runtime();
    let mut answer = summary(&api, at, &runtime);
    let station = &runtime.stations[at];
    let programs: Vec<Json_> = station
        .programs()
        .iter()
        .map(|p| {
            json!({
                "event": p.event,
                "name": p.name,
                "program": p.program,
                "interval_ms": p.interval_ms,
                "priority": p.priority,
            })
        })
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

/// The values of a device.
///
/// The values of its maps, in engineering units; a string's, its text; an array's, each element
/// as `name[3]`.
#[utoipa::path(get, path = "/api/devices/{name}/points", tag = "devices", params(("name" = String, Path, description = "The device's name, in any case")), responses(
    (status = 200, description = "Its values", body = [Object]),
    (status = 404, description = "There is no such device"),
))]
async fn points(State(api): State<Arc<Api>>, Path(name): Path<String>) -> Reply {
    let at = api.find(&name)?;
    Ok(Json(json!(api.devices[at].device.snapshot())))
}

/// Sets or forces a value.
///
/// `{"value": 12.5}` (`{"value": "text"}` for a string) sets it as the device's program would;
/// `{"force": 12.5}` forces it, until `{"force": null}` releases it.
#[utoipa::path(put, path = "/api/devices/{name}/points/{point}", tag = "devices",
    params(("name" = String, Path, description = "The device's name, in any case"), ("point" = String, Path, description = "A value of its maps: `flow`, `cellVolts[3]`")),
    request_body(content = Object, example = json!({"value": 12.5})),
    responses(
        (status = 200, description = "The value now", body = Object, example = json!({"name": "flowSet", "value": 12.5})),
        (status = 400, description = "Not a value this point takes"),
        (status = 404, description = "There is no such device or value"),
        (status = 409, description = "To force it: the device runs in another part of the site, which cannot be asked"),
    )
)]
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
        api.must_run_here(Some(at))?;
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

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Filter {
    /// Only the variables whose path contains this, in any case.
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

/// The variables of a device's programs.
///
/// Each element and field by its path.
#[utoipa::path(get, path = "/api/devices/{name}/variables", tag = "devices", params(("name" = String, Path, description = "The device's name, in any case"), Filter),
    responses(
        (status = 200, description = "Its variables", body = Object, example = json!({"Main.mode": 2, "Main.delay.ET": "T#1500ms"})),
        (status = 404, description = "There is no such device"),
        (status = 409, description = "The device runs in another part of the site, which cannot be asked"),
    )
)]
async fn variables(
    State(api): State<Arc<Api>>,
    Path(name): Path<String>,
    Query(filter): Query<Filter>,
) -> Reply {
    let at = api.find(&name)?;
    api.must_run_here(Some(at))?;
    Ok(Json(listed(
        api.runtime().variables(Some(at)),
        filter.filter.as_deref(),
    )))
}

/// The world's variables.
///
/// Each element and field by its path.
#[utoipa::path(get, path = "/api/world/variables", tag = "world", params(Filter), responses(
    (status = 200, description = "Its variables", body = Object, example = json!({"Tank.level": 42.5}))
))]
async fn world_variables(State(api): State<Arc<Api>>, Query(filter): Query<Filter>) -> Reply {
    Ok(Json(listed(
        api.runtime().variables(None),
        filter.filter.as_deref(),
    )))
}

/// A variable to set.
#[derive(Debug, Deserialize, ToSchema)]
#[schema(example = json!({"path": "Main.mode", "value": 2}))]
struct Poke {
    /// Its path, as the list of variables gives it.
    path: String,
    /// Its value: a number, `true`, `false`, text, a duration such as `"T#5s"`, or an array.
    #[schema(value_type = serde_json::Value)]
    value: Json_,
}

fn do_poke(api: &Api, at: Option<usize>, poke: &Poke) -> Reply {
    api.must_run_here(at)?;
    let value = from_json(&poke.value).map_err(bad)?;
    let mut runtime = api.runtime();
    runtime.poke(at, &poke.path, value).map_err(bad)?;
    let now = runtime.watch(at, &poke.path).map(|v| to_json(&v));
    Ok(Json(json!({ "path": poke.path, "value": now })))
}

/// Sets a variable of a device's programs.
#[utoipa::path(put, path = "/api/devices/{name}/variables", tag = "devices", params(("name" = String, Path, description = "The device's name, in any case")),
    request_body = Poke,
    responses(
        (status = 200, description = "The variable now", body = Object, example = json!({"path": "Main.mode", "value": 2})),
        (status = 400, description = "There is no such variable, or it does not take the value"),
        (status = 404, description = "There is no such device"),
        (status = 409, description = "The device runs in another part of the site, which cannot be asked"),
    )
)]
async fn poke(
    State(api): State<Arc<Api>>,
    Path(name): Path<String>,
    Json(body): Json<Poke>,
) -> Reply {
    let at = api.find(&name)?;
    do_poke(&api, Some(at), &body)
}

/// Sets a variable of the world's programs.
#[utoipa::path(put, path = "/api/world/variables", tag = "world", request_body = Poke, responses(
    (status = 200, description = "The variable now", body = Object, example = json!({"path": "Tank.inflow", "value": 12.5})),
    (status = 400, description = "There is no such variable, or it does not take the value"),
    (status = 409, description = "The world runs in the main part of the site"),
))]
async fn world_poke(State(api): State<Arc<Api>>, Json(body): Json<Poke>) -> Reply {
    do_poke(&api, None, &body)
}

/// Disturbs a device's communication.
///
/// No answer, an exception to every request, slow answers, or normal again; for a while, or until
/// it is changed.
#[utoipa::path(post, path = "/api/devices/{name}/comm", tag = "devices", params(("name" = String, Path, description = "The device's name, in any case")),
    request_body = CommChange,
    responses(
        (status = 200, description = "How it communicates now", body = Object, example = json!({"comm": "exception 06"})),
        (status = 400, description = "Not a mode"),
        (status = 404, description = "There is no such device"),
        (status = 409, description = "The device runs in another part of the site, which cannot be asked"),
    )
)]
async fn comm(
    State(api): State<Arc<Api>>,
    Path(name): Path<String>,
    Json(body): Json<CommChange>,
) -> Reply {
    let at = api.find(&name)?;
    api.must_run_here(Some(at))?;
    let comm = api.devices[at].disturb(&body).map_err(bad)?;
    Ok(Json(json!({ "comm": comm.to_string() })))
}

/// Stops, runs, restarts or reloads a device's programs.
///
/// `stop` its programs; `run` them; `restart` them warm, the `RETAIN` variables and the device's
/// memory keeping their values; `reset` them, a cold restart from the initial values; `reload`
/// their files, keeping what is still `RETAIN`. Gives the device as `/api/devices` does, and
/// the warnings of a reload.
#[utoipa::path(post, path = "/api/devices/{name}/{action}", tag = "devices",
    params(("name" = String, Path, description = "The device's name, in any case"), ("action" = String, Path, pattern = "^(stop|run|restart|reset|reload)$")),
    responses(
        (status = 200, description = "The device, and the warnings of a reload", body = Object),
        (status = 400, description = "The files do not load"),
        (status = 404, description = "There is no such device or action"),
        (status = 409, description = "The device runs in another part of the site, which cannot be asked"),
    )
)]
async fn action(
    State(api): State<Arc<Api>>,
    Path((name, action)): Path<(String, String)>,
) -> Reply {
    let at = api.find(&name)?;
    api.must_run_here(Some(at))?;
    let mut runtime = api.runtime();
    let mut warnings = Vec::new();
    match action.as_str() {
        "stop" => runtime.stop(at),
        "run" => runtime.restart(at, false),
        "reset" => runtime.restart(at, true),
        "restart" => runtime.warm_restart(at),
        "reload" => warnings = runtime.reload(at).map_err(|e| bad(format!("{e:#}")))?,
        other => {
            return Err(not_found(format!(
                "action {other}: stop, run, restart, reset or reload"
            )));
        }
    }
    let answer = summary(&api, at, &runtime);
    Ok(Json(json!({ "device": answer, "warnings": warnings })))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct Since {
    /// The events after this one, by its `seq`; 0 when left out.
    since: Option<u64>,
    /// How many at most; 100 when left out, 10 000 at most.
    limit: Option<usize>,
}

/// What happened.
///
/// Writes, faults, program logs and connections, oldest first.
#[utoipa::path(get, path = "/api/events", tag = "site", params(Since), responses(
    (status = 200, description = "The events", body = [Object])
))]
async fn events(State(api): State<Arc<Api>>, Query(since): Query<Since>) -> Reply {
    let runtime = api.runtime();
    let events = runtime.events.since(
        since.since.unwrap_or(0),
        since.limit.unwrap_or(100).min(10_000),
    );
    Ok(Json(json!(events)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{link::Link, site::Site};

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
}
