use plc_emu_core::{
    Area, Device, Refusal,
    vendor::{Identity, Limits},
};
use tokio_modbus::{
    ExceptionCode, Request, Response,
    bytes::Bytes,
    prelude::{ConformityLevel, DeviceIdObject, ReadCode, ReadDeviceIdentificationResponse},
};

use crate::MAX_PDU;

/// Over a limit of the vendor: exception 03.
pub(crate) fn check_limits(request: &Request<'_>, limits: &Limits) -> Result<(), ExceptionCode> {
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
pub(crate) fn execute(
    device: &Device,
    request: Request<'static>,
) -> Result<Response, ExceptionCode> {
    let holding = Area::HoldingRegister;
    let identity = &device.vendor().identity;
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
