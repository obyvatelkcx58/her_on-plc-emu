//! The REST API: what the devices hold and do, and the levers of a test. `GET /api/openapi.json`
//! describes it, generated from the handlers' `#[utoipa::path]` with the routes themselves; `/doc`
//! shows the description with Swagger UI, where a request can be tried, and `/redoc` with ReDoc.
//!
//! | Method and path | What it does |
//! | --- | --- |
//! | `GET /api/health` | The site's name, uptime and devices, and how late the world's scans start |
//! | `GET /api/devices` | Every device: address, serial line, vendor, scan, state, counters, how late its scans start (`late_us`, `max_late_us`, `mean_late_us`, and `overruns`: the scans so late that a cycle was left out); `here`: false when only its values are known |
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

mod aliases;
mod api_internal;
mod handlers;
mod json;
mod models;
mod parts;
#[cfg(test)]
mod tests;

use aliases::*;
pub use api_internal::*;
use handlers::*;
pub use json::*;
pub use models::*;
use parts::*;
