//! Frames: a unit id, a request or an answer, and a CRC.

/// The most bytes a frame has.
pub(crate) const MAX_FRAME: usize = 256;

/// The least: a unit id, a function and the CRC.
const MIN_FRAME: usize = 4;

/// The CRC of a frame, which goes out low byte first. Over a frame and its CRC it is 0.
fn crc(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0xFFFF, |crc, byte| {
        (0..8).fold(crc ^ u16::from(*byte), |crc, _| match crc & 1 {
            0 => crc >> 1,
            _ => (crc >> 1) ^ 0xA001,
        })
    })
}

/// A request or an answer as it goes over the line to or from `unit`.
pub(crate) fn frame(unit: u8, pdu: &[u8]) -> Vec<u8> {
    let mut frame = vec![unit];
    frame.extend(pdu);
    frame.extend(crc(&frame).to_le_bytes());
    frame
}

/// How long a request is as a frame, by its function; `None` while that is not known.
fn request_length(frame: &[u8]) -> Option<usize> {
    Some(match frame.get(1)? {
        1..=6 | 8 => 8,
        7 | 17 => 4,
        15 | 16 => 9 + usize::from(*frame.get(6)?),
        22 => 10,
        23 => 13 + usize::from(*frame.get(10)?),
        43 => 7,
        _ => return None,
    })
}

/// Takes the next frame, a unit id and what was sent to it, out of what the line has carried up
/// to a silence.
///
/// That is one frame as a rule. Where it is not, because an adapter has run a few together, or
/// noise came with one, the requests to the units that are `ours` are found by their length and
/// CRC, and what is before them is dropped.
pub(crate) fn take(heard: &mut Vec<u8>, ours: impl Fn(u8) -> bool) -> Option<(u8, Vec<u8>)> {
    let sound = |frame: &[u8]| {
        let length = MIN_FRAME..=MAX_FRAME;
        length.contains(&frame.len()) && crc(frame) == 0
    };
    let place = if sound(heard) {
        0..heard.len()
    } else {
        let mut starts = (0..heard.len()).filter(|&start| ours(heard[start]));
        starts.find_map(|start| {
            let place = start..start + request_length(&heard[start..])?;
            sound(heard.get(place.clone())?).then_some(place)
        })?
    };
    let frame = heard[place.clone()].to_vec();
    heard.drain(..place.end);
    Some((frame[0], frame[1..frame.len() - 2].to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const READ: [u8; 5] = [3, 0, 0, 0, 10];

    /// What is taken out of `heard` at the line of the units 1 and 2, and what is left.
    fn taken(heard: &[u8]) -> (Vec<(u8, Vec<u8>)>, usize) {
        let mut heard = heard.to_vec();
        let frames = std::iter::from_fn(|| take(&mut heard, |unit| unit <= 2)).collect();
        (frames, heard.len())
    }

    #[test]
    fn a_frame_ends_with_its_crc() {
        assert_eq!(frame(1, &READ), [1, 3, 0, 0, 0, 10, 0xC5, 0xCD]);
        assert_eq!(frame(0x11, &[3, 0, 0x6B, 0, 3])[6..], [0x76, 0x87]);
        assert_eq!(crc(&frame(1, &READ)), 0);
    }

    #[test]
    fn a_frame_is_what_comes_between_two_silences() {
        let read = frame(1, &READ);
        assert_eq!(taken(&read), (vec![(1, READ.to_vec())], 0));
        // Of any function, and to any unit.
        let other = frame(9, &[0x41, 1, 2, 3]);
        assert_eq!(taken(&other), (vec![(9, vec![0x41, 1, 2, 3])], 0));
        // Not yet whole, or with a byte wrong: it waits for what may follow.
        assert_eq!(taken(&read[..6]), (vec![], 6));
        let mut wrong = read.clone();
        wrong[3] ^= 1;
        assert_eq!(taken(&wrong), (vec![], 8));
        assert_eq!(taken(&[]), (vec![], 0));
    }

    #[test]
    fn requests_are_found_among_what_else_the_line_carried() {
        let write = [16, 0, 5, 0, 2, 4, 1, 2, 3, 4];
        let exchange = [1, 3, 23, 8, 17]
            .into_iter()
            .map(|function| match function {
                3 => READ.to_vec(),
                17 => vec![17],
                23 => vec![23, 0, 0, 0, 1, 0, 5, 0, 1, 2, 7, 7],
                function => vec![function, 0, 0, 0, 1],
            })
            .chain([write.to_vec()]);
        let requests: Vec<(u8, Vec<u8>)> = exchange.map(|pdu| (2, pdu)).collect();
        let together: Vec<u8> = requests
            .iter()
            .flat_map(|(unit, pdu)| frame(*unit, pdu))
            .collect();
        assert_eq!(taken(&together), (requests, 0));

        // Another device is asked and answers, then comes a request to ours.
        let mut line = frame(7, &READ);
        line.extend(frame(7, &[&[3, 20][..], &[0; 20]].concat()));
        line.extend(frame(1, &READ));
        assert_eq!(taken(&line), (vec![(1, READ.to_vec())], 0));

        // A driver that switches puts noise on the line.
        let noisy = [&[0, 0xFF][..], &frame(1, &READ), &[0]].concat();
        assert_eq!(taken(&noisy), (vec![(1, READ.to_vec())], 1));
    }
}
