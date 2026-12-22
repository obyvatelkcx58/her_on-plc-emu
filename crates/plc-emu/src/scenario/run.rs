use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, anyhow, bail};
use plc_emu_core::{Area, DataType, Scalar, Tag, codec, map::parse_address};
use plc_emu_st::Value;
use tokio_modbus::{
    Slave,
    client::{Context, Reader as _, Writer as _, rtu, tcp},
};

use crate::{
    launch::Running,
    scenario::{Cells, Expect, Got, Refused, Step, Target, expectation, wanted_refusal},
    site::{self},
};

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
pub(super) const TIMEOUT: Duration = Duration::from_secs(5);

/// A scenario, with its site running.
pub(super) struct Run<'a> {
    pub(super) running: &'a Running,
    pub(super) clients: HashMap<String, Context>,
    /// How long it waits for an answer.
    pub(super) timeout: Duration,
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
            .is_some_and(|d| d.device.vendor().supports(6))
            && !self
                .running
                .device(device)
                .is_some_and(|d| d.device.vendor().supports(16));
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
    pub(super) async fn step(&mut self, step: &Step, device: &str) -> Result<Vec<String>> {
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
