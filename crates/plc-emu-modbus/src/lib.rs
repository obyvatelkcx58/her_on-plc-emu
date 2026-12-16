//! Modbus: what an emulated device answers, whatever the request came over. The TCP server
//! (`plc-emu-modbus-tcp`) and a serial line (`plc-emu-modbus-rtu`) ask the same [`Unit`].
//!
//! What is in its registers is the device's own business ([`Device::read`], [`Device::write`]);
//! what this crate adds is what its personality says about the wire: which functions it knows,
//! how much one request may ask for, how long an answer takes and whether it waits for the end
//! of the scan.
//!
//! A device in simulated time ([`plc_emu_core::SiteTime`]) answers at once: how long an answer
//! takes is the host's time, which a test that moves the time itself does not wait for.

use std::{
    sync::{Arc, Mutex, atomic::Ordering},
    time::Duration,
};

use plc_emu_core::{
    Answer, Area, Comm, Device, Refusal, Rng,
    personality::{Identity, Limits},
};
use tokio::sync::watch;
use tokio_modbus::{
    ExceptionCode, Request, Response,
    bytes::Bytes,
    prelude::{ConformityLevel, DeviceIdObject, ReadCode, ReadDeviceIdentificationResponse},
};

/// The most bytes a Modbus PDU holds.
const MAX_PDU: usize = 253;

/// A device to serve, at an address or on a serial line.
#[derive(Debug, Clone)]
pub struct Endpoint {
    /// The unit id it answers to.
    pub unit_id: u8,
    /// The device.
    pub device: Arc<Device>,
    /// Counts the device's scans, for the personalities that answer between two of them.
    /// `None` when nothing scans the device: it then answers at once.
    pub scans: Option<watch::Receiver<u64>>,
}

impl Endpoint {
    /// A device nothing scans, at `unit_id`.
    pub fn new(unit_id: u8, device: Arc<Device>) -> Endpoint {
        Endpoint {
            unit_id,
            device,
            scans: None,
        }
    }
}

/// A device that is served, and who waits for its scan to end.
#[derive(Debug)]
pub struct Unit {
    /// The unit id it answers to.
    pub unit_id: u8,
    /// The device.
    pub device: Arc<Device>,
    scans: Option<watch::Receiver<u64>>,
    /// Requests are served in the order they came: this lock is fair.
    turn: tokio::sync::Mutex<()>,
    /// The scan whose end is being served, and how many requests it has served.
    served: Mutex<(u64, u32)>,
    rng: Mutex<Rng>,
}

impl From<Endpoint> for Unit {
    fn from(endpoint: Endpoint) -> Unit {
        Unit {
            unit_id: endpoint.unit_id,
            device: endpoint.device,
            scans: endpoint.scans,
            turn: tokio::sync::Mutex::new(()),
            served: Mutex::new((0, 0)),
            rng: Mutex::new(Rng::new()),
        }
    }
}

impl Unit {
    /// Does what `request` asks, and gives the answer when it is time for it; `None` is silence.
    pub async fn answer(
        &self,
        request: Request<'static>,
    ) -> Result<Option<Response>, ExceptionCode> {
        let device = &self.device;
        device.stats().request();
        let exception = |code: ExceptionCode| {
            device.stats().exceptions.fetch_add(1, Ordering::Relaxed);
            code
        };
        let slow = match device.comm() {
            Comm::Normal => 0.0,
            Comm::Silent => return Ok(None),
            Comm::Exception(code) => return Err(exception(ExceptionCode::new(code))),
            Comm::Slow(seconds) => seconds,
        };
        let personality = device.personality();
        let timing = &personality.timing;
        if timing.answer == Answer::EndOfScan {
            self.end_of_scan().await;
        }
        let function = request.function_code().value();
        let result = if !personality.supports(function) {
            Err(ExceptionCode::IllegalFunction)
        } else {
            check_limits(&request, &personality.limits).and_then(|()| execute(device, request))
        };
        let jitter = timing.jitter.0 * self.rng.lock().unwrap_or_else(|e| e.into_inner()).unit();
        let wait = timing.delay.0 + jitter + slow;
        // In simulated time the test that asks is the one that moves the time: it would wait
        // for itself.
        if wait > 0.0 && !device.time().is_simulated() {
            tokio::time::sleep(Duration::from_secs_f64(wait)).await;
        }
        result.map(Some).map_err(exception)
    }

    /// The same for a request and an answer as they go over the wire: the function, then its
    /// data. A request that is not as its function says gets exception 03.
    pub async fn answer_pdu(&self, pdu: Vec<u8>) -> Option<Vec<u8>> {
        let function = *pdu.first().filter(|function| **function < 0x80)?;
        let answer = self.answer(decode(pdu)).await.transpose()?;
        // A personality may allow a read that no answer holds.
        Some(encode(function, answer)).filter(|pdu| pdu.len() <= MAX_PDU)
    }

    /// Waits for the scan that is running to end, and for a turn among the requests that
    /// scan's end serves.
    async fn end_of_scan(&self) {
        let Some(scans) = &self.scans else { return };
        let mut scans = scans.clone();
        let personality = self.device.personality();
        let per_scan = personality.timing.per_scan;
        // A device whose scans stand still answers all the same, late.
        let patience = Duration::from_secs_f64((personality.scan.0 * 4.0).max(1.0));
        let arrived = *scans.borrow_and_update();
        let _turn = match per_scan {
            0 => None,
            _ => Some(self.turn.lock().await),
        };
        loop {
            let now = *scans.borrow_and_update();
            if now != arrived {
                if per_scan == 0 {
                    return;
                }
                let mut served = self.served.lock().unwrap_or_else(|e| e.into_inner());
                if served.0 != now {
                    *served = (now, 0);
                }
                if served.1 < per_scan {
                    served.1 += 1;
                    return;
                }
            }
            match tokio::time::timeout(patience, scans.changed()).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) | Err(_) => return,
            }
        }
    }
}

/// Over a limit of the personality: exception 03.
fn check_limits(request: &Request<'_>, limits: &Limits) -> Result<(), ExceptionCode> {
    let within = |count: usize, limit: u16| count >= 1 && count <= usize::from(limit);
    let ok = match request {
        Request::ReadCoils(_, count) | Request::ReadDiscreteInputs(_, count) => {
            within(usize::from(*count), limits.read_bits)
        }
        Request::ReadHoldingRegisters(_, count) | Request::ReadInputRegisters(_, count) => {
            within(usize::from(*count), limits.read_registers)
        }
        Request::WriteMultipleCoils(_, coils) => within(coils.len(), limits.write_bits),
        Request::WriteMultipleRegisters(_, words) => within(words.len(), limits.write_registers),
        Request::ReadWriteMultipleRegisters(_, count, _, words) => {
            within(usize::from(*count), limits.rw_read_registers)
                && within(words.len(), limits.rw_write_registers)
        }
        _ => true,
    };
    if ok {
        Ok(())
    } else {
        Err(ExceptionCode::IllegalDataValue)
    }
}

fn refusal(refusal: Refusal) -> ExceptionCode {
    match refusal {
        Refusal::IllegalFunction => ExceptionCode::IllegalFunction,
        Refusal::IllegalAddress => ExceptionCode::IllegalDataAddress,
        Refusal::IllegalValue => ExceptionCode::IllegalDataValue,
    }
}

fn bits(cells: Vec<u16>) -> Vec<bool> {
    cells.into_iter().map(|cell| cell != 0).collect()
}

/// Does what a request asks of a device.
fn execute(device: &Device, request: Request<'static>) -> Result<Response, ExceptionCode> {
    let holding = Area::HoldingRegister;
    let identity = &device.personality().identity;
    match request {
        Request::ReadCoils(address, count) => device
            .read(Area::Coil, address, count)
            .map(|cells| Response::ReadCoils(bits(cells)))
            .map_err(refusal),
        Request::ReadDiscreteInputs(address, count) => device
            .read(Area::DiscreteInput, address, count)
            .map(|cells| Response::ReadDiscreteInputs(bits(cells)))
            .map_err(refusal),
        Request::ReadHoldingRegisters(address, count) => device
            .read(holding, address, count)
            .map(Response::ReadHoldingRegisters)
            .map_err(refusal),
        Request::ReadInputRegisters(address, count) => device
            .read(Area::InputRegister, address, count)
            .map(Response::ReadInputRegisters)
            .map_err(refusal),
        Request::WriteSingleCoil(address, coil) => device
            .write(Area::Coil, address, &[u16::from(coil)])
            .map(|()| Response::WriteSingleCoil(address, coil))
            .map_err(refusal),
        Request::WriteMultipleCoils(address, coils) => {
            let cells: Vec<u16> = coils.iter().map(|coil| u16::from(*coil)).collect();
            device
                .write(Area::Coil, address, &cells)
                .map(|()| Response::WriteMultipleCoils(address, cells.len() as u16))
                .map_err(refusal)
        }
        Request::WriteSingleRegister(address, word) => device
            .write(holding, address, &[word])
            .map(|()| Response::WriteSingleRegister(address, word))
            .map_err(refusal),
        Request::WriteMultipleRegisters(address, words) => device
            .write(holding, address, &words)
            .map(|()| Response::WriteMultipleRegisters(address, words.len() as u16))
            .map_err(refusal),
        Request::MaskWriteRegister(address, and, or) => device
            .mask_write(address, and, or)
            .map(|()| Response::MaskWriteRegister(address, and, or))
            .map_err(refusal),
        // The write comes first, so that the read may show it.
        Request::ReadWriteMultipleRegisters(read_address, count, write_address, words) => device
            .write(holding, write_address, &words)
            .and_then(|()| device.read(holding, read_address, count))
            .map(Response::ReadWriteMultipleRegisters)
            .map_err(refusal),
        // Put into bytes here: the library's own encoding of this answer is a byte short.
        Request::ReportServerId => {
            let name = identity.product_code.as_bytes();
            let name = &name[..name.len().min(200)];
            let run = if device.running() { 0xFF } else { 0x00 };
            let mut data = vec![2 + name.len() as u8, identity.server_id, run];
            data.extend_from_slice(name);
            Ok(Response::Custom(0x11, Bytes::from(data)))
        }
        Request::ReadDeviceIdentification(code, object) => identification(identity, code, object),
        // Read exception status: eight outputs of the device's own choosing; none here.
        Request::Custom(7, _) => Ok(Response::Custom(7, Bytes::from_static(&[0]))),
        // Diagnostics: the echo only.
        Request::Custom(8, data) if data.starts_with(&[0, 0]) => {
            Ok(Response::Custom(8, Bytes::copy_from_slice(&data)))
        }
        // A function from above, with a request that is not as it says: see `decode`.
        Request::Custom(1..=6 | 15..=17 | 22 | 23, _) => Err(ExceptionCode::IllegalDataValue),
        Request::Custom(43, data) if data.starts_with(&[14]) => {
            Err(ExceptionCode::IllegalDataValue)
        }
        _ => Err(ExceptionCode::IllegalFunction),
    }
}

/// Function 43/14, read device identification.
fn identification(
    identity: &Identity,
    code: ReadCode,
    object: u8,
) -> Result<Response, ExceptionCode> {
    if identity.vendor_name.is_empty() {
        return Err(ExceptionCode::IllegalFunction);
    }
    let all: [(u8, &str); 7] = [
        (0, &identity.vendor_name),
        (1, &identity.product_code),
        (2, &identity.revision),
        (3, &identity.vendor_url),
        (4, &identity.product_name),
        (5, &identity.model_name),
        (6, &identity.application_name),
    ];
    // The first three are mandatory; the others are there when they say something.
    let known: Vec<(u8, &str)> = all
        .into_iter()
        .filter(|(id, text)| *id <= 2 || !text.is_empty())
        .collect();
    let conformity_level = match known.len() {
        3 => ConformityLevel::BasicIdentification,
        _ => ConformityLevel::RegularIdentification,
    };
    let wanted: Vec<(u8, &str)> = match code {
        ReadCode::Specific => {
            let one = known.iter().find(|(id, _)| *id == object);
            vec![*one.ok_or(ExceptionCode::IllegalDataAddress)?]
        }
        // A stream starts at the object asked for, or at the first when there is no such one.
        ReadCode::Basic | ReadCode::Regular | ReadCode::Extended => {
            let last = if code == ReadCode::Basic { 2 } else { 6 };
            let stream = || known.iter().filter(move |(id, _)| *id <= last);
            let from = if stream().any(|(id, _)| *id == object) {
                object
            } else {
                0
            };
            stream().filter(|(id, _)| *id >= from).copied().collect()
        }
    };
    let mut size = 7;
    let mut device_id_objects = Vec::new();
    let (mut more_follows, mut next_object_id) = (false, 0);
    for (id, text) in wanted {
        let value = &text.as_bytes()[..text.len().min(200)];
        if size + 2 + value.len() > MAX_PDU {
            (more_follows, next_object_id) = (true, id);
            break;
        }
        size += 2 + value.len();
        device_id_objects.push(DeviceIdObject {
            id,
            value: Bytes::copy_from_slice(value),
        });
    }
    Ok(Response::ReadDeviceIdentification(
        ReadDeviceIdentificationResponse {
            read_code: code,
            conformity_level,
            more_follows,
            next_object_id,
            device_id_objects,
        },
    ))
}

/// A request as it came over the wire, which has a function at least. One that is not as its
/// function says stays raw.
fn decode(pdu: Vec<u8>) -> Request<'static> {
    let pdu = Bytes::from(pdu);
    Request::try_from(pdu.clone())
        .unwrap_or_else(|_| Request::Custom(pdu[0], pdu[1..].to_vec().into()))
}

/// An answer as it goes over the wire.
fn encode(function: u8, answer: Result<Response, ExceptionCode>) -> Vec<u8> {
    let bytes = |words: &[u16]| -> Vec<u8> { words.iter().flat_map(|w| w.to_be_bytes()).collect() };
    let counted = |data: Vec<u8>| [vec![data.len() as u8], data].concat();
    let flag = |on: bool| if on { 0xFF } else { 0 };
    let data = match answer {
        Err(code) => return vec![function | 0x80, code.into()],
        // Eight to a byte, the first in the lowest bit.
        Ok(Response::ReadCoils(bits) | Response::ReadDiscreteInputs(bits)) => {
            let byte = |bits: &[bool]| bits.iter().rev().fold(0, |b, bit| b << 1 | u8::from(*bit));
            counted(bits.chunks(8).map(byte).collect())
        }
        Ok(
            Response::ReadHoldingRegisters(words)
            | Response::ReadInputRegisters(words)
            | Response::ReadWriteMultipleRegisters(words),
        ) => counted(bytes(&words)),
        Ok(Response::WriteSingleCoil(address, on)) => bytes(&[address, u16::from(flag(on)) << 8]),
        Ok(
            Response::WriteSingleRegister(address, word)
            | Response::WriteMultipleCoils(address, word)
            | Response::WriteMultipleRegisters(address, word),
        ) => bytes(&[address, word]),
        Ok(Response::MaskWriteRegister(address, and, or)) => bytes(&[address, and, or]),
        Ok(Response::ReportServerId(id, running, data)) => {
            counted([vec![id, flag(running)], data].concat())
        }
        Ok(Response::ReadDeviceIdentification(found)) => {
            let objects = found.device_id_objects;
            let mut data = vec![14, found.read_code.value(), found.conformity_level.value()];
            data.extend([flag(found.more_follows), found.next_object_id]);
            data.push(objects.len() as u8);
            for object in objects {
                data.push(object.id);
                data.extend(counted(object.value.to_vec()));
            }
            data
        }
        Ok(Response::Custom(_, data)) => data.to_vec(),
    };
    [vec![function], data].concat()
}
