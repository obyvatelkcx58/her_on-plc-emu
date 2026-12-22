use std::{
    sync::{Arc, Mutex, atomic::Ordering},
    time::Duration,
};

use plc_emu_core::{Answer, Comm, Device, Rng};
use tokio::sync::watch;
use tokio_modbus::{ExceptionCode, Request, Response};

use crate::{Endpoint, MAX_PDU, check_limits, decode, encode, execute};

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
        let vendor = device.vendor();
        let timing = &vendor.timing;
        if timing.answer == Answer::EndOfScan {
            self.end_of_scan().await;
        }
        let function = request.function_code().value();
        let result = if !vendor.supports(function) {
            Err(ExceptionCode::IllegalFunction)
        } else {
            check_limits(&request, &vendor.limits).and_then(|()| execute(device, request))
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
        // A vendor may allow a read that no answer holds.
        Some(encode(function, answer)).filter(|pdu| pdu.len() <= MAX_PDU)
    }

    /// Waits for the scan that is running to end, and for a turn among the requests that
    /// scan's end serves.
    async fn end_of_scan(&self) {
        let Some(scans) = &self.scans else { return };
        let mut scans = scans.clone();
        let vendor = self.device.vendor();
        let per_scan = vendor.timing.per_scan;
        // A device whose scans stand still answers all the same, late.
        let patience = Duration::from_secs_f64((vendor.scan.0 * 4.0).max(1.0));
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
