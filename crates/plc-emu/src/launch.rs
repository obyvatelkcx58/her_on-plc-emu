//! A site, running: the thread that scans, a Modbus TCP server for each address its devices
//! listen at, and the REST API.

use std::{
    collections::BTreeMap,
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context as _, Result};
use plc_emu_core::Device;
use plc_emu_modbus::Endpoint;
use tokio::net::TcpListener;

use crate::{api, runtime::Runtime, site::Site};

/// Where the servers listen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bind {
    /// At the addresses the site gives.
    AsConfigured,
    /// At free ports of 127.0.0.1, one for each address the site gives: for tests, which must
    /// not collide with what else runs.
    Ephemeral,
}

/// A device of a running site, as the network sees it.
#[derive(Debug, Clone)]
pub struct Reachable {
    /// Its name.
    pub name: String,
    /// Where it answers, if it is on the network.
    pub address: Option<SocketAddr>,
    /// Its unit id.
    pub unit_id: u8,
    /// The device.
    pub device: Arc<Device>,
}

/// A running site. Dropping it stops it.
#[derive(Debug)]
pub struct Running {
    /// The machines.
    pub runtime: Arc<Mutex<Runtime>>,
    /// The devices, as the network sees them.
    pub devices: Vec<Reachable>,
    /// Where the REST API listens.
    pub http: Option<SocketAddr>,
    /// How much faster than real time the site runs.
    pub time_scale: f64,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Running {
    /// Builds the machines of `site` and starts them, its servers and its REST API.
    pub async fn start(site: &Site, bind: Bind) -> Result<Running> {
        let runtime = Runtime::build(site)?;
        let mut groups: BTreeMap<SocketAddr, Vec<usize>> = BTreeMap::new();
        for (at, station) in runtime.stations.iter().enumerate() {
            if let Some(listen) = station.config.listen {
                groups.entry(listen).or_default().push(at);
            }
        }
        let mut devices: Vec<Reachable> = runtime
            .stations
            .iter()
            .map(|s| Reachable {
                name: s.config.name.clone(),
                address: None,
                unit_id: s.config.unit_id,
                device: s.device.clone(),
            })
            .collect();
        let mut tasks = Vec::new();
        for (listen, members) in groups {
            let at = match bind {
                Bind::AsConfigured => listen,
                Bind::Ephemeral => SocketAddr::from(([127, 0, 0, 1], 0)),
            };
            let listener = TcpListener::bind(at)
                .await
                .with_context(|| format!("listening at {listen}"))?;
            let bound = listener.local_addr()?;
            let endpoints: Vec<Endpoint> = members
                .iter()
                .map(|&member| {
                    let station = &runtime.stations[member];
                    devices[member].address = Some(bound);
                    Endpoint {
                        unit_id: station.config.unit_id,
                        device: station.device.clone(),
                        scans: Some(station.scans()),
                    }
                })
                .collect();
            tasks.push(tokio::spawn(async move {
                if let Err(error) = plc_emu_modbus::serve(listener, endpoints).await {
                    tracing::error!("the Modbus server at {bound} stopped: {error}");
                }
            }));
        }

        let runtime = Arc::new(Mutex::new(runtime));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (runtime, stop) = (runtime.clone(), stop.clone());
            std::thread::Builder::new()
                .name("plc-emu-scan".into())
                .spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        let wait = runtime.lock().unwrap_or_else(|e| e.into_inner()).step();
                        std::thread::sleep(wait.min(Duration::from_millis(20)));
                    }
                })?
        };

        let mut http = None;
        if let Some(address) = site.http {
            let at = match bind {
                Bind::AsConfigured => address,
                Bind::Ephemeral => SocketAddr::from(([127, 0, 0, 1], 0)),
            };
            let listener = TcpListener::bind(at)
                .await
                .with_context(|| format!("listening at {address}"))?;
            http = Some(listener.local_addr()?);
            let state = Arc::new(api::Api {
                runtime: runtime.clone(),
                devices: devices.clone(),
                site: site.name.clone(),
            });
            tasks.push(tokio::spawn(async move {
                if let Err(error) = axum::serve(listener, api::router(state)).await {
                    tracing::error!("the REST API stopped: {error}");
                }
            }));
        }
        Ok(Running {
            runtime,
            devices,
            http,
            time_scale: site.time_scale,
            stop,
            thread: Some(thread),
            tasks,
        })
    }

    /// The device named `name`.
    pub fn device(&self, name: &str) -> Option<&Reachable> {
        let folded = crate::site::fold(name);
        self.devices
            .iter()
            .find(|d| crate::site::fold(&d.name) == folded)
    }

    /// Stops the scans and the servers.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for task in &self.tasks {
            task.abort();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop();
    }
}
