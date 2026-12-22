use std::sync::Arc;

use plc_emu_core::Device;
use tokio::sync::watch;

/// A device to serve, at an address or on a serial line.
#[derive(Debug, Clone)]
pub struct Endpoint {
    /// The unit id it answers to.
    pub unit_id: u8,
    /// The device.
    pub device: Arc<Device>,
    /// Counts the device's scans, for the vendors that answer between two of them.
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
