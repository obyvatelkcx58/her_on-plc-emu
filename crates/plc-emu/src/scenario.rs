//! Scenario tests: a site started on free ports, and steps that write, wait and check through
//! Modbus, as a master would, so that the maps, the personality and the programs are tested
//! together.
//!
//! ```toml
//! [scenario]
//! name = "speed limit"
//! site = "../site.toml"          # relative to this file
//! device = "plc"                 # the device of the steps that do not name one
//! time = "simulated"             # or "real", the default: see below
//! timeout = "1s"                 # how long an answer may take; 5 s when left out
//!
//! [[step]]
//! name = "a limit is taken and held"
//! write = { speedLimit = 80.0 }  # through Modbus, encoded as the map says
//! within = "10s"                 # the expectations may take this long to hold
//! expect = ["speed <= 80 ± 1", "status == 3", "40120 > 0"]
//!
//! [[step]]
//! name = "a limit out of range is refused"
//! write = { speedLimit = -5.0 }
//! refused = "illegal-value"      # the write must get this exception
//!
//! [[step]]
//! world = { "Tank.inflow" = 12.5 }  # a variable of the world's programs
//! poke = { "Main.mode" = 2 }     # a variable of the device's programs
//! set = { level = 10.0 }         # a value of the device, as its program would set it
//! wait = "2s"
//! expect = ["var:Main.state == 4", "world:Tank.inflow == 12.5"]
//!
//! [[step]]
//! name = "off the network for a minute"
//! comm = { mode = "silent", seconds = "1m" }  # as POST /api/devices/{name}/comm takes it
//! write = { speedLimit = 50.0 }
//! refused = "no-answer"          # the write gets no answer
//! expect = ["speed == no-answer", "var:Main.limit == 80"]
//! ```
//!
//! An expectation is `NAME OP VALUE`, with `OP` one of `==`, `!=`, `<`, `<=`, `>`, `>=`, and
//! `± TOLERANCE` (or `+- TOLERANCE`) after the value where `==` should allow some. `NAME` is a
//! value of the device's maps, read through Modbus, an element of an array with its indices
//! (`arr[3]`; as a key of `write` or `set` it goes in quotes: `"arr[3]" = 3.3`); a
//! Modicon address such as `40120` (the raw word); `var:PATH`, a variable of the device's
//! programs; or `world:PATH`, one of the world's.
//! Text, of a string or a `STRING`, compares with `==` or `!=` to text in quotes:
//! `serial == 'PS-0001'`; `write` and `set` give a string text as well.
//! Within a step, the values of `write` go out in the order of their names: to write in another
//! order, use a step each.
//!
//! **Refusals.** `refused` says how the device must turn the writes of its step down:
//! `illegal-function`, `illegal-address`, `illegal-value`, `device-failure`, `busy`,
//! `gateway-path-unavailable`, `gateway-target-failed`, the number of another exception, or
//! `no-answer`, when no answer may come within the `timeout` of the scenario. An expectation
//! takes the same names after `==` where a read must be turned down: `40120 == illegal-address`,
//! `speed == no-answer`.
//!
//! **Communication faults.** `comm` disturbs the device's communication before the rest of its
//! step, as `POST /api/devices/{name}/comm` does: `mode = "silent"` and the device answers
//! nothing and takes nothing that is written; `"exception"` and every request gets the exception
//! `code`, 4 when left out; `"slow"` and every answer takes `delay` longer, a second when left
//! out; `"normal"` ends it. With `seconds` it lasts so long, of the site's time. In simulated
//! time `slow` changes nothing, as a device answers at once there, and each request to a silent
//! device still takes the `timeout` of the host's time: a short one keeps the scenario quick.
//!
//! **ASSERT.** A step in which an `ASSERT` of the site's programs fails fails too, with where
//! the `ASSERT` is and what it found; one that fails before the first step fails that.
//!
//! **Time.** In real time (`time = "real"`, the default) the site runs as `plc-emu run` runs it:
//! `wait = "2s"` takes two seconds, and a step can fail on a host too busy to scan on time. In
//! simulated time (`time = "simulated"`) nothing scans by itself: `wait` and `within` move the
//! site's time on, every scan runs at its own moment of it, and the scenario takes as long as the
//! host needs to compute it, the same way every run. The expectations of `within` are checked
//! every 50 ms, of the host in real time and of the site in simulated time. Simulated time leaves
//! out what belongs to the host's: a device answers at once, whatever the `delay`, `jitter` and
//! `answer` of its personality, `time_scale` says nothing, and a site without a `seed` takes 1.
//! `plc-emu test --time real` or `--time simulated` runs every scenario so, whatever it says.
//!
//! **Report.** `plc-emu test --report FILE` writes how it went to a file as well, as JSON, for
//! what reads the tests of a build ([`report`]). `passed` and `failed` count the steps, and a
//! scenario that did not start, which has an `error` and no steps, counts as one that failed;
//! `seconds` are of the host's time; `notes` say what else there is to know, such as a program
//! that faulted.
//!
//! ```json
//! {
//!   "failed": 1,
//!   "passed": 1,
//!   "scenarios": [
//!     {
//!       "file": "tests/limit.toml",
//!       "name": "speed limit",
//!       "notes": [],
//!       "seconds": 0.215,
//!       "steps": [
//!         { "failures": [], "name": "a limit is taken and held", "passed": true, "seconds": 0.211 },
//!         {
//!           "failures": ["write speedLimit = -5: taken, but it should be refused with illegal-value"],
//!           "name": "a limit out of range is refused",
//!           "passed": false,
//!           "seconds": 0.004
//!         }
//!       ]
//!     }
//!   ],
//!   "seconds": 0.215
//! }
//! ```

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, anyhow, bail};
use plc_emu_core::{Area, DataType, Scalar, Seconds, Tag, codec, map::parse_address};
use plc_emu_st::Value;
use serde::Deserialize;
use serde_json::json;
use tokio_modbus::{
    Slave,
    client::{Context, Reader as _, Writer as _, rtu, tcp},
};

use crate::{
    launch::{Bind, CommChange, Running},
    site::{self, Site},
};

/// How the time of a scenario passes.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Deserialize,
    clap::ValueEnum
)]
#[serde(rename_all = "kebab-case")]
pub enum Time {
    /// As the host's: a step that waits two seconds takes two seconds.
    #[default]
    Real,
    /// As the steps move it: a step that waits takes as long as its scans take to compute, and
    /// the scenario goes the same way every run.
    Simulated,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    name: Option<String>,
    site: String,
    device: Option<String>,
    #[serde(default)]
    time: Time,
    timeout: Option<Seconds>,
}

/// One step of a scenario.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    name: Option<String>,
    device: Option<String>,
    comm: Option<CommChange>,
    #[serde(default)]
    set: toml::Table,
    #[serde(default)]
    world: toml::Table,
    #[serde(default)]
    poke: toml::Table,
    #[serde(default)]
    write: toml::Table,
    refused: Option<String>,
    wait: Option<Seconds>,
    within: Option<Seconds>,
    #[serde(default)]
    expect: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    scenario: Header,
    #[serde(default, rename = "step")]
    steps: Vec<Step>,
}

/// How a scenario went.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// The steps that held.
    pub passed: usize,
    /// The ones that did not, with why.
    pub failed: Vec<String>,
    /// The scenario's name.
    pub name: String,
    /// Every step, in order.
    pub steps: Vec<StepOutcome>,
    /// What else there is to know, such as a program that faulted.
    pub notes: Vec<String>,
}

/// How a step went.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepOutcome {
    /// Its name, or its number.
    pub name: String,
    /// What did not hold; nothing when the step passed.
    pub failures: Vec<String>,
    /// How long it took, of the host's time.
    pub took: Duration,
}

/// A scenario file that was run.
#[derive(Debug, Clone)]
pub struct Ran {
    /// The scenario's file.
    pub path: PathBuf,
    /// How it went, or why it did not start.
    pub outcome: std::result::Result<Outcome, String>,
    /// How long it took, of the host's time.
    pub took: Duration,
}

/// How `runs` went, as `plc-emu test --report FILE` writes it.
pub fn report(runs: &[Ran]) -> serde_json::Value {
    let seconds = |took: Duration| (took.as_secs_f64() * 1000.0).round() / 1000.0;
    let (mut passed, mut failed) = (0, 0);
    let scenarios: Vec<serde_json::Value> = runs
        .iter()
        .map(|ran| {
            let file = ran.path.display().to_string();
            let outcome = match &ran.outcome {
                Ok(outcome) => outcome,
                Err(error) => {
                    failed += 1;
                    return json!({ "error": error, "file": file, "seconds": seconds(ran.took) });
                }
            };
            passed += outcome.passed;
            failed += outcome.failed.len();
            let steps: Vec<serde_json::Value> = outcome
                .steps
                .iter()
                .map(|step| {
                    json!({
                        "failures": step.failures,
                        "name": step.name,
                        "passed": step.failures.is_empty(),
                        "seconds": seconds(step.took),
                    })
                })
                .collect();
            json!({
                "file": file,
                "name": outcome.name,
                "notes": outcome.notes,
                "seconds": seconds(ran.took),
                "steps": steps,
            })
        })
        .collect();
    json!({
        "failed": failed,
        "passed": passed,
        "scenarios": scenarios,
        "seconds": seconds(runs.iter().map(|ran| ran.took).sum()),
    })
}

/// How a device turns a request down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refused {
    /// With this exception.
    Exception(u8),
    /// With no answer within the scenario's timeout.
    NoAnswer,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Refused::Exception(1) => "illegal-function",
            Refused::Exception(2) => "illegal-address",
            Refused::Exception(3) => "illegal-value",
            Refused::Exception(4) => "device-failure",
            Refused::Exception(6) => "busy",
            Refused::Exception(10) => "gateway-path-unavailable",
            Refused::Exception(11) => "gateway-target-failed",
            Refused::Exception(code) => return write!(f, "exception {code:02X}"),
            Refused::NoAnswer => "no-answer",
        })
    }
}

/// How a request is turned down, by the name a scenario gives it.
fn refusal(name: &str) -> Option<Refused> {
    Some(
        match name.trim().to_lowercase().replace(['_', ' '], "-").as_str() {
            "illegal-function" => Refused::Exception(1),
            "illegal-address" | "illegal-data-address" => Refused::Exception(2),
            "illegal-value" | "illegal-data-value" => Refused::Exception(3),
            "device-failure" | "server-device-failure" => Refused::Exception(4),
            "busy" | "server-device-busy" => Refused::Exception(6),
            "gateway-path-unavailable" => Refused::Exception(10),
            "gateway-target-failed" => Refused::Exception(11),
            "no-answer" => Refused::NoAnswer,
            _ => return None,
        },
    )
}

/// What `refused` asks for: a name, or the number of an exception.
fn wanted_refusal(text: &str) -> Result<Refused> {
    let code = || text.trim().parse().ok().filter(|code| *code > 0);
    refusal(text)
        .or_else(|| code().map(Refused::Exception))
        .ok_or_else(|| {
            anyhow!(
                "refused = {text:?}: give illegal-function, illegal-address, illegal-value, device-failure, busy, no-answer or the number of an exception"
            )
        })
}

/// What an expectation compares with.
#[derive(Debug, Clone, PartialEq)]
enum Wanted {
    Value(Scalar),
    /// The read must be turned down so.
    Refused(Refused),
}

/// What reading a target gets: its value, or how the device turned the read down, with what a
/// step that did not expect it says.
#[derive(Debug, Clone, PartialEq)]
enum Got {
    Value(Scalar),
    Refused(Refused, String),
}

/// Cells read through Modbus, or how the device turned the read down.
type Cells = std::result::Result<Vec<u16>, (Refused, String)>;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq)]
enum Target {
    Point(String),
    Register(Area, u16),
    Variable(String),
    World(String),
}

#[derive(Debug, Clone, PartialEq)]
struct Expect {
    text: String,
    target: Target,
    op: Op,
    value: Wanted,
    tolerance: f64,
}

fn number(text: &str) -> Option<f64> {
    match text.trim().to_uppercase().as_str() {
        "TRUE" => Some(1.0),
        "FALSE" => Some(0.0),
        other => other.replace('_', "").parse().ok(),
    }
}

fn expectation(text: &str) -> Result<Expect> {
    const OPS: [(&str, Op); 7] = [
        ("==", Op::Eq),
        ("!=", Op::Ne),
        ("<=", Op::Le),
        (">=", Op::Ge),
        ("<", Op::Lt),
        (">", Op::Gt),
        ("=", Op::Eq),
    ];
    let (at, symbol, op) = OPS
        .iter()
        .filter_map(|(symbol, op)| text.find(symbol).map(|at| (at, *symbol, *op)))
        .min_by_key(|(at, symbol, _)| (*at, usize::MAX - symbol.len()))
        .ok_or_else(|| anyhow!("{text:?} is not NAME OP VALUE, OP one of == != < <= > >="))?;
    let name = text[..at].trim();
    let rest = &text[at + symbol.len()..];
    let (value, tolerance) = if let Some(quoted) = quoted(rest) {
        if !matches!(op, Op::Eq | Op::Ne) {
            bail!("{text:?}: text compares with == or != only");
        }
        (Wanted::Value(Scalar::Text(quoted.to_owned())), 0.0)
    } else if let Some(refused) = refusal(rest) {
        if op != Op::Eq {
            bail!("{text:?}: how a read is turned down compares with == only");
        }
        (Wanted::Refused(refused), 0.0)
    } else {
        let (value, tolerance) = match rest.split_once('±').or_else(|| rest.split_once("+-")) {
            Some((value, tolerance)) => (
                value,
                number(tolerance)
                    .ok_or_else(|| anyhow!("{text:?}: the tolerance is not a number"))?,
            ),
            None => (rest, 0.0),
        };
        let value = number(value).ok_or_else(|| {
            anyhow!(
                "{text:?}: {} is not a number, TRUE, FALSE, text in quotes, or how a read is turned down (illegal-address, busy, no-answer, ...)",
                value.trim()
            )
        })?;
        (Wanted::Value(Scalar::Number(value)), tolerance)
    };
    let target = if let Some(path) = name.strip_prefix("var:") {
        Target::Variable(path.trim().to_owned())
    } else if let Some(path) = name.strip_prefix("world:") {
        Target::World(path.trim().to_owned())
    } else if let Ok(address) = name.parse::<u32>() {
        let (area, register) = parse_address(address, 0).map_err(|e| anyhow!("{text:?}: {e}"))?;
        Target::Register(area, register)
    } else if name.is_empty() {
        bail!("{text:?} names nothing");
    } else {
        Target::Point(name.to_owned())
    };
    if matches!(value, Wanted::Refused(_))
        && matches!(target, Target::Variable(_) | Target::World(_))
    {
        bail!("{text:?}: a variable is not read through Modbus, and nothing turns that down");
    }
    Ok(Expect {
        text: text.trim().to_owned(),
        target,
        op,
        value,
        tolerance: tolerance.abs(),
    })
}

/// The text between the quotes of `text`, `'...'` or `"..."`.
fn quoted(text: &str) -> Option<&str> {
    let text = text.trim();
    ['\'', '"']
        .into_iter()
        .find_map(|quote| text.strip_prefix(quote)?.strip_suffix(quote))
}

impl Expect {
    fn holds(&self, got: &Got) -> bool {
        let (value, actual) = match (&self.value, got) {
            (Wanted::Refused(wanted), Got::Refused(refused, _)) => return wanted == refused,
            (Wanted::Value(Scalar::Number(value)), Got::Value(Scalar::Number(actual))) => {
                (*value, *actual)
            }
            (Wanted::Value(Scalar::Text(value)), Got::Value(Scalar::Text(actual))) => {
                return (value == actual) == (self.op == Op::Eq);
            }
            _ => return false,
        };
        let near = (actual - value).abs() <= self.tolerance;
        match self.op {
            Op::Eq => near,
            Op::Ne => !near,
            Op::Lt => actual < value,
            Op::Le => actual <= value + self.tolerance,
            Op::Gt => actual > value,
            Op::Ge => actual >= value - self.tolerance,
        }
    }
}

/// A program's variable as an expectation takes it: a number, the text of a `STRING`, or the
/// literal of a date or of a time of day.
fn variable(path: &str, value: Value) -> Result<Scalar> {
    match value {
        Value::Str(text) => Ok(Scalar::Text(text)),
        Value::Date(_) | Value::Tod(_) | Value::Dt(_) => Ok(Scalar::Text(value.to_string())),
        other => other
            .as_f64()
            .map(Scalar::Number)
            .ok_or_else(|| anyhow!("{path} is {}, not a number or text", other.kind())),
    }
}

fn unsigned(data_type: DataType) -> DataType {
    match data_type {
        DataType::Int8 => DataType::Uint8,
        DataType::Int16 => DataType::Uint16,
        DataType::Int32 => DataType::Uint32,
        DataType::Int64 => DataType::Uint64,
        other => other,
    }
}

fn mask(first: u8, last: u8) -> u64 {
    let width = u32::from(last - first) + 1;
    if width >= 64 {
        u64::MAX
    } else {
        (1 << width) - 1
    }
}

/// The engineering value of `tag` in the words read for it.
fn decode(tag: &Tag, words: &[u16]) -> f64 {
    match tag.bits {
        Some((first, last)) => {
            let raw = codec::decode(unsigned(tag.data_type), tag.byte_order, words) as u64;
            ((raw >> first) & mask(first, last)) as f64
        }
        None => codec::decode(tag.data_type, tag.byte_order, words) * tag.scale + tag.offset,
    }
}

/// The words of `tag` that hold `value`, where they held `old`.
fn encode(tag: &Tag, value: f64, old: &[u16]) -> Vec<u16> {
    match tag.bits {
        Some((first, last)) => {
            let kind = unsigned(tag.data_type);
            let raw = codec::decode(kind, tag.byte_order, old) as u64;
            let field = (value.round().max(0.0) as u64) & mask(first, last);
            let raw = (raw & !(mask(first, last) << first)) | (field << first);
            codec::encode(kind, tag.byte_order, raw as f64)
        }
        None => codec::encode(
            tag.data_type,
            tag.byte_order,
            (value - tag.offset) / tag.scale,
        ),
    }
}

/// How often the expectations of `within` are checked.
const POLL: Duration = Duration::from_millis(50);

/// How long a scenario waits for an answer when it does not say.
const TIMEOUT: Duration = Duration::from_secs(5);

/// A scenario, with its site running.
struct Run<'a> {
    running: &'a Running,
    clients: HashMap<String, Context>,
    /// How long it waits for an answer.
    timeout: Duration,
}

impl Run<'_> {
    async fn client(&mut self, device: &str) -> Result<&mut Context> {
        let reach = self
            .running
            .device(device)
            .ok_or_else(|| anyhow!("there is no device {device}"))?;
        if !self.clients.contains_key(device) {
            let slave = Slave(reach.unit_id);
            let context = match (reach.address, &reach.serial) {
                (Some(address), _) => tcp::connect_slave(address, slave).await,
                (None, Some(serial)) => {
                    let port = serial.connect();
                    port.map(|port| rtu::attach_slave(port, slave))
                }
                (None, None) => {
                    bail!("{device} is not on the network: it has no listen and no serial")
                }
            };
            let context = context.with_context(|| format!("connecting to {device}"))?;
            self.clients.insert(device.to_owned(), context);
        }
        Ok(self.clients.get_mut(device).expect("just put in"))
    }

    fn tag(&self, device: &str, name: &str) -> Result<Tag> {
        let reach = self
            .running
            .device(device)
            .ok_or_else(|| anyhow!("there is no device {device}"))?;
        let device_ = &reach.device;
        let id = device_
            .tag(name)
            .or_else(|| device_.tag_folded(&name.to_uppercase()))
            .ok_or_else(|| anyhow!("{device} has no value {name}"))?;
        Ok(device_.tags()[id].clone())
    }

    /// Reads `count` cells of `area` through Modbus.
    async fn read(&mut self, device: &str, area: Area, register: u16, count: u16) -> Result<Cells> {
        let wait = self.timeout;
        let client = self.client(device).await?;
        let answer = match area {
            Area::Coil => tokio::time::timeout(wait, client.read_coils(register, count))
                .await
                .map(|r| r.map(|r| r.map(bits))),
            Area::DiscreteInput => {
                tokio::time::timeout(wait, client.read_discrete_inputs(register, count))
                    .await
                    .map(|r| r.map(|r| r.map(bits)))
            }
            Area::InputRegister => {
                tokio::time::timeout(wait, client.read_input_registers(register, count)).await
            }
            Area::HoldingRegister => {
                tokio::time::timeout(wait, client.read_holding_registers(register, count)).await
            }
        };
        let address = area.address(register);
        match answer {
            // The answer may still come: on this connection it would be taken for the next one's.
            Err(_) => {
                self.clients.remove(device);
                Ok(Err((
                    Refused::NoAnswer,
                    format!(
                        "{device} did not answer a read of {address} in {} s",
                        wait.as_secs_f64()
                    ),
                )))
            }
            Ok(Err(error)) => {
                self.clients.remove(device);
                bail!("reading {address} of {device}: {error}")
            }
            Ok(Ok(Err(code))) => {
                let refused = Refused::Exception(u8::from(code));
                Ok(Err((
                    refused,
                    format!("reading {address} of {device}: {refused}"),
                )))
            }
            Ok(Ok(Ok(words))) => Ok(Ok(words)),
        }
    }

    /// Writes cells through Modbus; how the device turns the write down, if it does.
    async fn write(
        &mut self,
        device: &str,
        area: Area,
        register: u16,
        cells: &[u16],
    ) -> Result<Option<Refused>> {
        let single = self
            .running
            .device(device)
            .is_some_and(|d| d.device.personality().supports(6))
            && !self
                .running
                .device(device)
                .is_some_and(|d| d.device.personality().supports(16));
        let wait = self.timeout;
        let client = self.client(device).await?;
        let answer = match area {
            Area::Coil if cells.len() == 1 => {
                tokio::time::timeout(wait, client.write_single_coil(register, cells[0] != 0)).await
            }
            Area::Coil => {
                let coils: Vec<bool> = cells.iter().map(|c| *c != 0).collect();
                tokio::time::timeout(wait, client.write_multiple_coils(register, &coils)).await
            }
            Area::HoldingRegister if cells.len() == 1 && single => {
                tokio::time::timeout(wait, client.write_single_register(register, cells[0])).await
            }
            Area::HoldingRegister => {
                tokio::time::timeout(wait, client.write_multiple_registers(register, cells)).await
            }
            other => bail!("a master cannot write a {other}"),
        };
        match answer {
            Err(_) => {
                self.clients.remove(device);
                Ok(Some(Refused::NoAnswer))
            }
            Ok(Err(error)) => {
                self.clients.remove(device);
                bail!("writing {} of {device}: {error}", area.address(register))
            }
            Ok(Ok(Err(code))) => Ok(Some(Refused::Exception(u8::from(code)))),
            Ok(Ok(Ok(()))) => Ok(None),
        }
    }

    async fn read_point(&mut self, device: &str, name: &str) -> Result<Got> {
        let tag = self.tag(device, name)?;
        let count = if tag.area.is_bits() {
            1
        } else {
            tag.registers()
        };
        let words = match self.read(device, tag.area, tag.register, count).await? {
            Ok(words) => words,
            Err((refused, said)) => return Ok(Got::Refused(refused, said)),
        };
        Ok(Got::Value(match tag.data_type {
            _ if tag.area.is_bits() => Scalar::Number(f64::from(words[0])),
            DataType::String(_) => Scalar::Text(codec::decode_text(tag.byte_order, &words)),
            _ => Scalar::Number(decode(&tag, &words)),
        }))
    }

    /// Writes a value of the map, or a raw word at a Modicon address.
    async fn write_point(
        &mut self,
        device: &str,
        name: &str,
        value: &Scalar,
    ) -> Result<Option<Refused>> {
        if let Ok(address) = name.parse::<u32>() {
            let Scalar::Number(value) = value else {
                bail!("{name} is a register: it takes a number");
            };
            let (area, register) = parse_address(address, 0).map_err(|e| anyhow!(e))?;
            return self.write(device, area, register, &[*value as u16]).await;
        }
        let tag = self.tag(device, name)?;
        let value = match (tag.data_type, value) {
            (DataType::String(registers), Scalar::Text(text)) => {
                let words = codec::encode_text(tag.byte_order, text, registers);
                return self.write(device, tag.area, tag.register, &words).await;
            }
            (DataType::String(_), Scalar::Number(_)) => bail!("{name} is a string: it takes text"),
            (_, Scalar::Text(_)) => bail!("{name} is a number: it takes a number"),
            (_, Scalar::Number(value)) => *value,
        };
        if tag.area.is_bits() {
            return self
                .write(device, tag.area, tag.register, &[u16::from(value != 0.0)])
                .await;
        }
        // A field of bits is written with the rest of its word, which is read first: a device
        // that turns that read down has turned the write down.
        let old = if tag.bits.is_some() {
            match self
                .read(device, tag.area, tag.register, tag.registers())
                .await?
            {
                Ok(words) => words,
                Err((refused, _)) => return Ok(Some(refused)),
            }
        } else {
            vec![0; usize::from(tag.registers())]
        };
        let words = encode(&tag, value, &old);
        self.write(device, tag.area, tag.register, &words).await
    }

    async fn actual(&mut self, device: &str, target: &Target) -> Result<Got> {
        let at = |runtime: &crate::runtime::Runtime| runtime.station(device);
        match target {
            Target::Point(name) => self.read_point(device, name).await,
            Target::Register(area, register) => {
                Ok(match self.read(device, *area, *register, 1).await? {
                    Ok(words) => Got::Value(Scalar::Number(f64::from(words[0]))),
                    Err((refused, said)) => Got::Refused(refused, said),
                })
            }
            Target::Variable(path) => {
                let runtime = self
                    .running
                    .runtime
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let value = runtime
                    .watch(at(&runtime), path)
                    .ok_or_else(|| anyhow!("{device} has no variable {path}"))?;
                variable(path, value).map(Got::Value)
            }
            Target::World(path) => {
                let runtime = self
                    .running
                    .runtime
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let value = runtime
                    .watch(None, path)
                    .ok_or_else(|| anyhow!("the world has no variable {path}"))?;
                variable(path, value).map(Got::Value)
            }
        }
    }

    /// Runs a step: what fails, if anything.
    async fn step(&mut self, step: &Step, device: &str) -> Result<Vec<String>> {
        let mut failures = Vec::new();
        if let Some(change) = &step.comm {
            self.running
                .device(device)
                .ok_or_else(|| anyhow!("there is no device {device}"))?
                .disturb(change)
                .map_err(|e| anyhow!("comm: {e}"))?;
        }
        for (name, value) in &step.set {
            let value = site::scalar(value).with_context(|| format!("set {name}"))?;
            let tag = self.tag(device, name)?;
            let reach = self.running.device(device).expect("tag found it");
            let id = reach.device.tag(&tag.name).expect("the same device");
            reach
                .device
                .image()
                .set_scalar(id, &value)
                .map_err(|e| anyhow!("set {name}: {e}"))?;
        }
        for (table, at) in [(&step.world, None), (&step.poke, Some(device))] {
            for (path, value) in table {
                let value = site::value(value)?;
                let mut runtime = self
                    .running
                    .runtime
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let station = at
                    .map(|name| {
                        runtime
                            .station(name)
                            .ok_or_else(|| anyhow!("there is no device {name}"))
                    })
                    .transpose()?;
                runtime
                    .poke(station, path, value)
                    .map_err(|e| anyhow!("{path}: {e}"))?;
            }
        }
        let wanted = step.refused.as_deref().map(wanted_refusal).transpose()?;
        for (name, value) in &step.write {
            let value = site::scalar(value).with_context(|| format!("write {name}"))?;
            let refused = self.write_point(device, name, &value).await?;
            match (refused, wanted) {
                (None, None) => {}
                (Some(refused), Some(want)) if refused == want => {}
                (Some(Refused::NoAnswer), _) => failures.push(format!(
                    "write {name} = {value}: {device} did not answer in {} s",
                    self.timeout.as_secs_f64()
                )),
                (Some(refused), _) => {
                    failures.push(format!("write {name} = {value}: refused with {refused}"));
                }
                (None, Some(Refused::NoAnswer)) => failures.push(format!(
                    "write {name} = {value}: taken, but it should get no answer"
                )),
                (None, Some(want)) => failures.push(format!(
                    "write {name} = {value}: taken, but it should be refused with {want}"
                )),
            }
        }
        let (simulated, scale) = (self.running.is_simulated(), self.running.time_scale);
        if let Some(wait) = step.wait {
            if simulated {
                self.running.advance(wait.0);
            } else {
                tokio::time::sleep(Duration::from_secs_f64(wait.0 / scale)).await;
            }
        }
        let expectations: Vec<Expect> = step
            .expect
            .iter()
            .map(|e| expectation(e))
            .collect::<Result<_>>()?;
        // How long the expectations may still take: of the site's time when it is simulated,
        // up to a moment of the host's when it is not.
        let mut left = step.within.map_or(0.0, |w| w.0);
        let deadline = Instant::now() + Duration::from_secs_f64(left / scale);
        loop {
            let mut misses = Vec::new();
            for expect in &expectations {
                match self.actual(device, &expect.target).await {
                    Ok(got) if expect.holds(&got) => {}
                    Ok(Got::Value(actual)) => {
                        misses.push(format!("{}: it is {actual}", expect.text));
                    }
                    Ok(Got::Refused(_, said)) => misses.push(format!("{}: {said}", expect.text)),
                    Err(error) => misses.push(format!("{}: {error:#}", expect.text)),
                }
            }
            if misses.is_empty() {
                break;
            }
            let over = if simulated {
                left <= 0.0
            } else {
                Instant::now() >= deadline
            };
            if over {
                let within = step
                    .within
                    .map(|w| format!(" (waited {} s)", w.0))
                    .unwrap_or_default();
                failures.extend(misses.into_iter().map(|m| format!("{m}{within}")));
                break;
            }
            if simulated {
                let pause = left.min(POLL.as_secs_f64());
                self.running.advance(pause);
                left -= pause;
            } else {
                tokio::time::sleep(POLL).await;
            }
        }
        Ok(failures)
    }
}

fn bits(cells: Vec<bool>) -> Vec<u16> {
    cells.into_iter().map(u16::from).collect()
}

/// Runs the scenario in `path`, printing each step, and says how it went.
pub async fn run(path: &Path) -> Result<Outcome> {
    run_in(path, None).await
}

/// Runs the scenario in `path` in the time `time`, or in the one it names itself.
pub async fn run_in(path: &Path, time: Option<Time>) -> Result<Outcome> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let file: File = toml::from_str(&text).map_err(|e| anyhow!("{}: {e}", path.display()))?;
    let base = path.parent().unwrap_or(Path::new("."));
    let site_path: PathBuf = base.join(&file.scenario.site);
    let mut site = Site::load(&site_path)?;
    // A test starts from the same values every run, and leaves no file.
    site.retain = None;
    let default_device = file
        .scenario
        .device
        .clone()
        .or_else(|| site.devices.first().map(|d| d.name.clone()))
        .ok_or_else(|| anyhow!("{} has no device", site_path.display()))?;
    let name = file
        .scenario
        .name
        .clone()
        .unwrap_or_else(|| path.display().to_string());
    let timeout = match file.scenario.timeout {
        None => TIMEOUT,
        Some(timeout) => Duration::try_from_secs_f64(timeout.0)
            .ok()
            .filter(|timeout| !timeout.is_zero())
            .ok_or_else(|| anyhow!("{}: a timeout of {} s", path.display(), timeout.0))?,
    };
    let running = match time.unwrap_or(file.scenario.time) {
        Time::Real => {
            println!("{name} ({})", path.display());
            Running::start(&site, Bind::Ephemeral).await?
        }
        Time::Simulated => {
            println!("{name} ({}, simulated time)", path.display());
            Running::start_simulated(&site, Bind::Ephemeral).await?
        }
    };
    let mut run = Run {
        running: &running,
        clients: HashMap::new(),
        timeout,
    };
    let mut outcome = Outcome {
        name: name.clone(),
        ..Outcome::default()
    };
    // The ASSERTs of the programs that failed before a step ends fail it.
    let asserted = || {
        let runtime = running.runtime.lock().unwrap_or_else(|e| e.into_inner());
        (runtime.asserts.count, runtime.asserts.last.clone())
    };
    let mut asserts = 0;
    for (number, step) in file.steps.iter().enumerate() {
        let started = Instant::now();
        let device = step
            .device
            .clone()
            .unwrap_or_else(|| default_device.clone());
        let label = step
            .name
            .clone()
            .unwrap_or_else(|| format!("step {}", number + 1));
        let mut failures = match run.step(step, &device).await {
            Ok(failures) => failures,
            Err(error) => vec![format!("{error:#}")],
        };
        let (count, last) = asserted();
        if let Some(last) = last.filter(|_| count > asserts) {
            failures.push(match count - asserts {
                1 => last,
                more => format!("{more} times an ASSERT failed, the last: {last}"),
            });
        }
        asserts = count;
        if failures.is_empty() {
            println!("  ok      {label}");
            outcome.passed += 1;
        } else {
            println!("  FAILED  {label}");
            for failure in &failures {
                println!("          {failure}");
            }
            outcome
                .failed
                .push(format!("{name}: {label}: {}", failures.join("; ")));
        }
        outcome.steps.push(StepOutcome {
            name: label,
            failures,
            took: started.elapsed(),
        });
    }
    drop(run);
    let runtime = running.runtime.lock().unwrap_or_else(|e| e.into_inner());
    for station in &runtime.stations {
        if let Some(fault) = &station.fault {
            let note = format!("{} has a program fault: {fault}", station.config.name);
            println!("  note: {note}");
            outcome.notes.push(note);
        }
    }
    drop(runtime);
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expectations() {
        let n = |value: f64| Got::Value(Scalar::Number(value));
        let wanted = |value: f64| Wanted::Value(Scalar::Number(value));
        let e = expectation("speed <= 2500 ± 1").unwrap();
        assert_eq!(
            (e.target.clone(), e.op, e.value.clone(), e.tolerance),
            (Target::Point("speed".into()), Op::Le, wanted(2500.0), 1.0)
        );
        assert!(e.holds(&n(2501.0)) && !e.holds(&n(2501.5)));
        let e = expectation("var:Main.state == 4").unwrap();
        assert_eq!(e.target, Target::Variable("Main.state".into()));
        let e = expectation("40120 != 0").unwrap();
        assert_eq!(e.target, Target::Register(Area::HoldingRegister, 120));
        assert!(e.holds(&n(3.0)) && !e.holds(&n(0.0)));
        let e = expectation("running = TRUE").unwrap();
        assert_eq!((e.op, e.value), (Op::Eq, wanted(1.0)));
        let e = expectation("world:Tank.inflow == 50 +- 0.01").unwrap();
        assert!(e.holds(&n(49.995)) && !e.holds(&n(49.98)));
        let text = |t: &str| Got::Value(Scalar::Text(t.into()));
        let e = expectation("serial == 'PS-0001'").unwrap();
        assert_eq!(e.value, Wanted::Value(Scalar::Text("PS-0001".into())));
        assert!(e.holds(&text("PS-0001")) && !e.holds(&text("PS-0002")) && !e.holds(&n(0.0)));
        let e = expectation(r#"var:Main.msg != "a +- b""#).unwrap();
        assert!(e.holds(&text("ab")) && !e.holds(&text("a +- b")));
        assert!(expectation("serial < 'B'").is_err());
        assert!(expectation("speed is big").is_err());
        assert!(expectation("== 3").is_err());
    }

    #[test]
    fn refusals() {
        let refused = |refused| Got::Refused(refused, String::new());
        let e = expectation("40120 == illegal-address").unwrap();
        assert_eq!(e.value, Wanted::Refused(Refused::Exception(2)));
        assert!(e.holds(&refused(Refused::Exception(2))));
        assert!(!e.holds(&refused(Refused::Exception(4))));
        assert!(!e.holds(&refused(Refused::NoAnswer)));
        assert!(!e.holds(&Got::Value(Scalar::Number(2.0))));
        let e = expectation("level == no-answer").unwrap();
        assert!(e.holds(&refused(Refused::NoAnswer)));
        let e = expectation("level == 2").unwrap();
        assert!(!e.holds(&refused(Refused::Exception(2))));
        assert!(expectation("level != busy").is_err());
        assert!(expectation("var:Main.state == busy").is_err());
        assert!(expectation("world:Tank.level == no-answer").is_err());

        assert_eq!(
            wanted_refusal("Illegal value").unwrap(),
            Refused::Exception(3)
        );
        assert_eq!(wanted_refusal("06").unwrap(), Refused::Exception(6));
        assert_eq!(wanted_refusal("no-answer").unwrap(), Refused::NoAnswer);
        assert!(wanted_refusal("0").is_err() && wanted_refusal("sometimes").is_err());
        for code in 1..=u8::MAX {
            let refused = Refused::Exception(code);
            assert_eq!(wanted_refusal(&code.to_string()).unwrap(), refused);
            let named = refused.to_string();
            assert!(named.starts_with("exception ") || refusal(&named) == Some(refused));
        }
    }

    #[test]
    fn a_report_says_every_step() {
        let step = |name: &str, failures: &[&str]| StepOutcome {
            name: name.to_owned(),
            failures: failures.iter().map(|f| (*f).to_owned()).collect(),
            took: Duration::from_micros(250_400),
        };
        let runs = [
            Ran {
                path: "tests/limit.toml".into(),
                outcome: Ok(Outcome {
                    passed: 1,
                    failed: vec!["speed limit: refused: speed <= 80: it is 91".to_owned()],
                    name: "speed limit".to_owned(),
                    steps: vec![
                        step("held", &[]),
                        step("refused", &["speed <= 80: it is 91"]),
                    ],
                    notes: vec!["plc has a program fault: 1 / 0".to_owned()],
                }),
                took: Duration::from_millis(500),
            },
            Ran {
                path: "tests/broken.toml".into(),
                outcome: Err("tests/broken.toml: missing field `site`".to_owned()),
                took: Duration::from_millis(1),
            },
        ];
        assert_eq!(
            report(&runs),
            json!({
                "failed": 2,
                "passed": 1,
                "seconds": 0.501,
                "scenarios": [
                    {
                        "file": "tests/limit.toml",
                        "name": "speed limit",
                        "notes": ["plc has a program fault: 1 / 0"],
                        "seconds": 0.5,
                        "steps": [
                            { "failures": [], "name": "held", "passed": true, "seconds": 0.25 },
                            {
                                "failures": ["speed <= 80: it is 91"],
                                "name": "refused",
                                "passed": false,
                                "seconds": 0.25,
                            },
                        ],
                    },
                    {
                        "error": "tests/broken.toml: missing field `site`",
                        "file": "tests/broken.toml",
                        "seconds": 0.001,
                    },
                ],
            })
        );
    }
}
