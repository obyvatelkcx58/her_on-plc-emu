use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Path, Query, State},
};
use plc_emu_core::{DataType, Scalar};
use plc_emu_st::Value;
use serde_json::{Value as Json_, json};
use utoipa::OpenApi;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    api::{Api, Filter, Poke, Reply, Since, bad, from_json, not_found, to_json},
    launch::CommChange,
    runtime::Runtime,
};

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

/// The routes and their description, from the same list: one cannot leave the other behind.
pub(super) fn described() -> (Router<Arc<Api>>, utoipa::openapi::OpenApi) {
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
        "vendor": device.vendor().name,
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
/// Its address, serial line, vendor, scan, state and counters, the time of its last scan on the emulator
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
    answer["timing"] = json!(station.device.vendor().timing);
    answer["clock"] = json!(station.device.vendor().clock);
    answer["hardware"] = json!(station.device.vendor().hardware);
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
pub(super) async fn set_point(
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
pub(super) async fn world_poke(State(api): State<Arc<Api>>, Json(body): Json<Poke>) -> Reply {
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
pub(super) async fn action(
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
