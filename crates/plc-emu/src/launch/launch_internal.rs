use std::{
    collections::BTreeMap,
    net::SocketAddr,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result};
use plc_emu_modbus::Endpoint;
use plc_emu_modbus_rtu::{Line, Serial};
use tokio::net::TcpListener;

use crate::{
    api,
    launch::{Bind, Reachable, Realtime},
    link::{self, Link},
    retain::Keeper,
    runtime::Runtime,
    site::Site,
    split::Parts,
};

/// The longest the thread that scans sleeps at once: it looks for its stop at least so often.
const NAP: Duration = Duration::from_millis(20);

/// Waits `wait`, spinning on the CPU for the last `spin` of it.
fn pause(wait: Duration, spin: Duration) {
    if spin.is_zero() || wait > NAP {
        std::thread::sleep(wait.min(NAP));
        return;
    }
    let due = Instant::now() + wait;
    if let Some(sleep) = wait.checked_sub(spin) {
        std::thread::sleep(sleep);
    }
    while Instant::now() < due {
        std::hint::spin_loop();
    }
}

/// A path for a pseudo-terminal that nothing else has.
fn free_path() -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("plc-emu-{}-{next}", std::process::id()))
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
    /// Where the other parts of the site join, if this is its main part.
    pub link: Option<SocketAddr>,
    /// How much faster than real time the site runs.
    pub time_scale: f64,
    simulated: bool,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    keeper: Option<(Arc<Keeper>, std::thread::JoinHandle<()>)>,
    /// The other parts of the site, if this one started them.
    parts: Option<Parts>,
    /// The link to the main part, if this one joined it.
    end: Option<link::Joined>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Running {
    /// Builds the machines of `site` and starts them, its servers and its REST API.
    pub async fn start(site: &Site, bind: Bind) -> Result<Running> {
        Running::start_with(site, bind, &Realtime::default()).await
    }

    /// The same, with the thread that scans set as `realtime` says: an error if a setting cannot
    /// be made.
    pub async fn start_with(site: &Site, bind: Bind, realtime: &Realtime) -> Result<Running> {
        Running::launch(Runtime::build(site)?, site, bind, realtime).await
    }

    /// The same in simulated time: the servers and the REST API start, and nothing scans until
    /// [`Running::advance`] moves the time.
    pub async fn start_simulated(site: &Site, bind: Bind) -> Result<Running> {
        Running::launch(Runtime::simulated(site)?, site, bind, &Realtime::default()).await
    }

    async fn launch(
        runtime: Runtime,
        site: &Site,
        bind: Bind,
        realtime: &Realtime,
    ) -> Result<Running> {
        let simulated = runtime.is_simulated();
        let mut groups: BTreeMap<SocketAddr, Vec<usize>> = BTreeMap::new();
        let mut lines: BTreeMap<&str, (&Serial, Vec<usize>)> = BTreeMap::new();
        for (at, station) in runtime.stations.iter().enumerate() {
            if !station.config.here {
                continue;
            }
            if let Some(listen) = station.config.listen {
                groups.entry(listen).or_default().push(at);
            }
            if let Some(serial) = &station.config.serial {
                let line = lines.entry(&serial.port);
                line.or_insert((serial, Vec::new())).1.push(at);
            }
        }
        let mut devices: Vec<Reachable> = runtime
            .stations
            .iter()
            .map(|s| Reachable {
                name: s.config.name.clone(),
                address: None,
                serial: None,
                unit_id: s.config.unit_id,
                device: s.device.clone(),
            })
            .collect();
        let listen = async |address: SocketAddr| {
            let at = match bind {
                Bind::AsConfigured => address,
                Bind::Ephemeral => SocketAddr::from(([127, 0, 0, 1], 0)),
            };
            let listener = TcpListener::bind(at)
                .await
                .with_context(|| format!("listening at {address}"))?;
            let bound = listener.local_addr()?;
            Ok::<_, anyhow::Error>((listener, bound))
        };
        let endpoint = |member: usize| {
            let station = &runtime.stations[member];
            Endpoint {
                unit_id: station.config.unit_id,
                device: station.device.clone(),
                scans: (!simulated).then(|| station.scans()),
            }
        };
        let mut servers = Vec::new();
        for (address, members) in groups {
            let (listener, bound) = listen(address).await?;
            for &member in &members {
                devices[member].address = Some(bound);
            }
            let endpoints: Vec<Endpoint> = members.into_iter().map(endpoint).collect();
            servers.push((listener, bound, endpoints));
        }
        let lines: Vec<(Serial, Vec<usize>, Vec<Endpoint>)> = (lines.into_values())
            .map(|(serial, members)| {
                let endpoints = members.iter().copied().map(endpoint).collect();
                (serial.clone(), members, endpoints)
            })
            .collect();
        let rest = match site.http {
            None => None,
            Some(address) => Some(listen(address).await?),
        };

        let events = runtime.events.clone();
        let runtime = Arc::new(Mutex::new(runtime));
        // From here on, an error drops it, which stops what has started.
        let mut running = Running {
            runtime: runtime.clone(),
            devices,
            http: rest.as_ref().map(|(_, bound)| *bound),
            link: None,
            time_scale: site.time_scale,
            simulated,
            stop: Arc::default(),
            thread: None,
            keeper: None,
            parts: None,
            end: None,
            tasks: Vec::new(),
        };
        // It scans once the site is ready: a part that others wait for has then made its settings.
        let (ready, scan) = std::sync::mpsc::channel();
        if !simulated {
            let (runtime, stop) = (runtime.clone(), running.stop.clone());
            let realtime = realtime.clone();
            let (set, made) = std::sync::mpsc::channel();
            let thread = std::thread::Builder::new()
                .name("plc-emu-scan".into())
                .spawn(move || {
                    let applied = realtime.apply();
                    let failed = applied.is_err();
                    let _ = set.send(applied);
                    if failed || scan.recv().is_err() {
                        return;
                    }
                    while !stop.load(Ordering::Relaxed) {
                        let wait = runtime.lock().unwrap_or_else(|e| e.into_inner()).step();
                        pause(wait, realtime.spin);
                    }
                })?;
            if let Ok(Err(error)) | Err(error) = made.recv().map_err(|e| e.to_string()) {
                anyhow::bail!("{error}");
            }
            running.thread = Some(thread);
        }
        // Before the first scan: the programs start from what was kept.
        let keeper = (site.retain.as_ref())
            .map(|path| Keeper::start(path, &runtime))
            .transpose()?;
        let mut shared = None;
        if let Some(way) = &site.link {
            let shared = shared.insert(Arc::new(link::Shared::new(
                &runtime,
                keeper.clone(),
                running.http,
            )));
            match way {
                Link::Listen(address) => {
                    let (listener, bound) = listen(*address).await?;
                    running.link = Some(bound);
                    let host = link::host(listener, shared.clone());
                    running.tasks.push(tokio::spawn(host));
                }
                Link::Split(parts) => {
                    let (listener, bound) = listen(([127, 0, 0, 1], 0).into()).await?;
                    let host = link::host(listener, shared.clone());
                    running.tasks.push(tokio::spawn(host));
                    let parts = Parts::start(parts, bound, shared, site, realtime, &events);
                    running.parts = Some(parts.await?);
                }
                // Before the first scan and the first answer: they start from the site's values.
                Link::Join(address) => {
                    let end = link::join(address, shared, true).await;
                    let end = link::Joined::new(end.into());
                    running.end = Some(end.clone());
                    let follow = link::follow(address.clone(), shared.clone(), end);
                    running.tasks.push(tokio::spawn(follow));
                }
            }
        }
        // Once the other parts run, which would else have the descriptors of a pseudo-terminal too.
        for (configured, members, endpoints) in lines {
            let serial = match bind {
                Bind::AsConfigured => configured.clone(),
                Bind::Ephemeral => configured.clone().on_pseudo_terminal(&free_path()),
            };
            let line = Line::open(&serial).with_context(|| format!("opening {configured}"))?;
            for member in members {
                running.devices[member].serial = Some(serial.clone());
            }
            running.tasks.push(tokio::spawn(async move {
                if let Err(error) = line.serve(endpoints).await {
                    tracing::error!("the serial line {serial} stopped: {error}");
                }
            }));
        }
        for (listener, bound, endpoints) in servers {
            running.tasks.push(tokio::spawn(async move {
                if let Err(error) = plc_emu_modbus_tcp::serve(listener, endpoints).await {
                    tracing::error!("the Modbus server at {bound} stopped: {error}");
                }
            }));
        }
        let _ = ready.send(());
        if let Some((listener, _)) = rest {
            let state = Arc::new(api::Api {
                runtime,
                devices: running.devices.clone(),
                site: site.name.clone(),
                link: shared,
            });
            running.tasks.push(tokio::spawn(async move {
                if let Err(error) = axum::serve(listener, api::router(state)).await {
                    tracing::error!("the REST API stopped: {error}");
                }
            }));
        }
        if let Some(keeper) = keeper {
            let thread = std::thread::Builder::new()
                .name("plc-emu-retain".into())
                .spawn({
                    let keeper = keeper.clone();
                    move || keeper.run()
                })?;
            running.keeper = Some((keeper, thread));
        }
        Ok(running)
    }

    /// Whether the site's time passes only when [`Running::advance`] moves it.
    pub fn is_simulated(&self) -> bool {
        self.simulated
    }

    /// Moves the time of a site in simulated time `seconds` on, with every scan that falls due
    /// on the way.
    pub fn advance(&self, seconds: f64) {
        self.runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .advance(seconds * 1000.0);
    }

    /// The device named `name`.
    pub fn device(&self, name: &str) -> Option<&Reachable> {
        let folded = crate::site::fold(name);
        self.devices
            .iter()
            .find(|d| crate::site::fold(&d.name) == folded)
    }

    /// Stops the site in order. The parts that this one started go first, and tell it what they
    /// held. One that joined a main part tells that what it holds after its last scan.
    pub async fn finish(mut self) {
        if let Some(parts) = self.parts.take() {
            parts.stop().await;
        }
        self.stop_scans();
        if let Some(end) = self.end.take() {
            link::leave(&end).await;
        }
    }

    fn stop_scans(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    /// Stops the scans and the servers.
    pub fn stop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
        self.stop_scans();
        // After the last scan: what the file holds is what the site stopped with.
        if let Some((keeper, thread)) = self.keeper.take() {
            keeper.stop();
            thread.thread().unpark();
            let _ = thread.join();
            keeper.save();
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use plc_emu_core::Seconds;

    use super::*;
    use crate::launch::CommChange;

    #[test]
    fn a_pause_spins_only_at_its_end() {
        let begun = Instant::now();
        pause(Duration::from_millis(5), Duration::from_millis(1));
        let took = begun.elapsed();
        assert!(took >= Duration::from_millis(5), "{took:?}");
        // A wait longer than a nap is cut short, and nothing spins.
        let begun = Instant::now();
        pause(Duration::from_secs(1), Duration::from_millis(500));
        assert!(begun.elapsed() < Duration::from_millis(400));
    }

    #[test]
    fn a_change_of_communication_takes_durations() {
        let json = |text: &str| serde_json::from_str::<CommChange>(text);
        let change = json(r#"{"mode": "slow", "delay": 0.5, "seconds": "2m"}"#).unwrap();
        assert_eq!(
            (change.delay, change.seconds),
            (Some(Seconds(0.5)), Some(Seconds(120.0)))
        );
        let change = json(r#"{"mode": "silent", "seconds": -1}"#).unwrap();
        assert_eq!((change.delay, change.seconds), (None, Some(Seconds(0.0))));
        assert!(json(r#"{"mode": "silent", "seconds": "soon"}"#).is_err());
        assert!(json(r#"{"mode": "silent", "for": 3}"#).is_err());

        let change: CommChange =
            toml::from_str("mode = \"exception\"\ncode = 6\nseconds = 10").unwrap();
        assert_eq!(
            (change.code, change.seconds),
            (Some(6), Some(Seconds(10.0)))
        );
        assert!(toml::from_str::<CommChange>("mode = \"slow\"\ndelay = inf").is_err());
    }
}
