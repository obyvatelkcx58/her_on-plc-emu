use std::{net::SocketAddr, sync::Arc, time::Duration};

use anyhow::Result;
use plc_emu_core::{Comm, Device, Seconds, duration::parse_duration};
use plc_emu_modbus_rtu::Serial;
use serde::{Deserialize, Deserializer, de::Error as _};

/// A device of a running site, as the network sees it.
#[derive(Debug, Clone)]
pub struct Reachable {
    /// Its name.
    pub name: String,
    /// Where it answers Modbus TCP, if it does.
    pub address: Option<SocketAddr>,
    /// The serial line on which it answers Modbus RTU, if it does.
    pub serial: Option<Serial>,
    /// Its unit id.
    pub unit_id: u8,
    /// The device.
    pub device: Arc<Device>,
}

/// How a test disturbs a device's communication: the body of `POST /api/devices/{name}/comm`,
/// and the `comm` of a scenario's step.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
#[schema(example = json!({"mode": "exception", "code": 6, "seconds": "10s"}))]
pub struct CommChange {
    /// `silent`: no answer; `exception`: every request gets an exception; `slow`: every answer
    /// takes longer; `normal`: as the vendor says.
    #[schema(pattern = "^(normal|silent|exception|slow)$")]
    pub mode: String,
    /// The exception code of `exception`; 4 when left out.
    pub code: Option<u8>,
    /// How much longer an answer of `slow` takes; a second when left out.
    #[serde(default, deserialize_with = "duration")]
    #[schema(schema_with = duration_schema)]
    pub delay: Option<Seconds>,
    /// How long it lasts; left out, until it is changed.
    #[serde(default, deserialize_with = "duration")]
    #[schema(schema_with = duration_schema)]
    pub seconds: Option<Seconds>,
}

/// A duration as [`CommChange`] takes it, for the API's description.
fn duration_schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
    use utoipa::openapi::schema::{ObjectBuilder, OneOfBuilder, Type};
    OneOfBuilder::new()
        .item(
            ObjectBuilder::new()
                .schema_type(Type::Number)
                .description(Some("seconds")),
        )
        .item(
            ObjectBuilder::new()
                .schema_type(Type::String)
                .description(Some("a duration such as 500ms, 2s or 1m")),
        )
        .into()
}

/// A duration of [`CommChange`]: a number of seconds, or text such as `"500ms"`. A number below
/// nothing is taken as nothing, as it was when a body could give plain numbers only.
fn duration<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Seconds>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        Number(f64),
        Text(String),
    }
    Option::<Raw>::deserialize(deserializer)?
        .map(|raw| match raw {
            Raw::Number(seconds) if seconds.is_finite() => Ok(Seconds(seconds.max(0.0))),
            Raw::Number(seconds) => Err(D::Error::custom(format!("{seconds} is not a duration"))),
            Raw::Text(text) => parse_duration(&text).map(Seconds).map_err(D::Error::custom),
        })
        .transpose()
}

impl Reachable {
    /// Disturbs the device's communication as `change` says, and notes it among the events.
    pub fn disturb(&self, change: &CommChange) -> Result<Comm, String> {
        let comm = match change.mode.as_str() {
            "normal" => Comm::Normal,
            "silent" => Comm::Silent,
            "exception" => Comm::Exception(change.code.unwrap_or(4)),
            "slow" => Comm::Slow(change.delay.map_or(1.0, |delay| delay.0)),
            other => {
                return Err(format!(
                    "mode {other} is not normal, silent, exception or slow"
                ));
            }
        };
        let seconds = change.seconds.map(|seconds| seconds.0);
        self.device.set_comm(comm, seconds);
        let until = seconds.map(|s| format!(" for {s} s")).unwrap_or_default();
        self.device.events().push(
            self.device.name(),
            "fault",
            format!("communication: {comm}{until}"),
        );
        Ok(comm)
    }
}

/// How the thread that scans waits for its moments, for `plc-emu run --cpu --priority --spin
/// --lock-memory`. The default is an ordinary thread that sleeps to each.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Realtime {
    /// The CPU it runs on alone.
    pub cpu: Option<usize>,
    /// Its priority under the real-time policy `SCHED_FIFO`, 1 to 99.
    pub priority: Option<u8>,
    /// How long before a scan it stops sleeping and spins on its CPU, to start the scan on time
    /// whatever the kernel takes to wake a thread.
    pub spin: Duration,
    /// Whether the process's memory is kept in RAM.
    pub lock_memory: bool,
}

impl Realtime {
    /// Makes the settings for the calling thread.
    pub(super) fn apply(&self) -> Result<(), String> {
        if let Some(cpu) = self.cpu {
            plc_emu_rt::pin(cpu).map_err(|e| format!("--cpu {cpu}: {e}"))?;
        }
        if let Some(priority) = self.priority {
            plc_emu_rt::fifo(priority).map_err(|e| format!("--priority {priority}: {e}"))?;
        }
        if self.lock_memory {
            plc_emu_rt::lock_memory().map_err(|e| format!("--lock-memory: {e}"))?;
        }
        Ok(())
    }
}
