use tokio_modbus::{ExceptionCode, Request, Response, bytes::Bytes};

/// The most bytes a Modbus PDU holds.
pub(crate) const MAX_PDU: usize = 253;

/// A request as it came over the wire, which has a function at least. One that is not as its
/// function says stays raw.
pub(crate) fn decode(pdu: Vec<u8>) -> Request<'static> {
    let pdu = Bytes::from(pdu);
    Request::try_from(pdu.clone())
        .unwrap_or_else(|_| Request::Custom(pdu[0], pdu[1..].to_vec().into()))
}

/// An answer as it goes over the wire.
pub(crate) fn encode(function: u8, answer: Result<Response, ExceptionCode>) -> Vec<u8> {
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
