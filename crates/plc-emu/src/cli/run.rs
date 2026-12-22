use std::{path::PathBuf, process::ExitCode, time::Duration};

use anyhow::{Context as _, Result, anyhow, bail};
use clap::Args;
use plc_emu_core::duration::parse_duration;

use crate::{
    cli::target,
    launch::{Bind, Realtime, Running},
    link::Link,
    site::{self, Site},
};

/// What `plc-emu run` takes.
#[derive(Debug, Args)]
pub(super) struct Run {
    /// The site file.
    site: PathBuf,
    /// Where the REST API listens, instead of what the site says.
    #[arg(long)]
    http: Option<String>,
    /// Run only these devices, and the rest of the site in other processes, on this host or on
    /// others: a replicated device's name stands for all its copies. One part of the site,
    /// the main one, has --link, and every other --join.
    #[arg(
        long,
        value_name = "DEVICE,...",
        value_delimiter = ',',
        requires = "part"
    )]
    only: Vec<String>,
    /// Be the main part of the site, which runs the world, and let the others join here, such
    /// as 0.0.0.0:7084. It has no password: keep it on a network you trust.
    #[arg(long, value_name = "ADDRESS", group = "part", requires = "only")]
    link: Option<String>,
    /// Join the main part of the site, which has --link, at this address, such as
    /// 10.0.0.1:7084. This part starts once the main one is there.
    #[arg(long, value_name = "ADDRESS", group = "part", requires = "only")]
    join: Option<String>,
    /// Run these devices in a process of their own, which this one starts and stops: for a
    /// site whose scans take one thread longer than its shortest cycle. Once more for each
    /// further process; the world and the devices that none names run in this one.
    #[arg(long, value_name = "DEVICE,...", conflicts_with_all = ["only", "part"])]
    split: Vec<String>,
    /// What --split starts: it stops when its standard input closes.
    #[arg(long, hide = true, requires = "join")]
    child: bool,
    /// Run the thread that scans on this CPU alone (Linux).
    #[arg(long, value_name = "N")]
    cpu: Option<usize>,
    /// Give the thread that scans the real-time policy SCHED_FIFO at this priority, 1 to 99
    /// (Linux): it runs before every ordinary thread of the host. It needs CAP_SYS_NICE or a
    /// limit of real-time priority as high: ulimit -r 99, docker run --ulimit rtprio=99.
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u8).range(1..=99))]
    priority: Option<u8>,
    /// Stop sleeping this long before each scan, such as 200us, and spin on the CPU until its
    /// moment: a scan starts within microseconds of it, and a CPU is busy so long a scan.
    #[arg(long, value_name = "DURATION")]
    spin: Option<String>,
    /// Keep the process's memory in RAM (Linux). It needs no limit of locked memory, ulimit
    /// -l unlimited or docker run --ulimit memlock=-1, or CAP_IPC_LOCK.
    #[arg(long)]
    lock_memory: bool,
}

impl Run {
    /// Runs the site until the order to stop.
    pub(super) async fn run(self) -> Result<ExitCode> {
        let Self {
            site,
            http,
            only,
            link,
            join,
            split,
            child,
            cpu,
            priority,
            spin,
            lock_memory,
        } = self;
        let spin = spin
            .map(|spin| parse_duration(&spin).map_err(|e| anyhow!("--spin: {e}")))
            .transpose()?
            .unwrap_or(0.0);
        let realtime = Realtime {
            cpu,
            priority,
            spin: Duration::from_secs_f64(spin),
            lock_memory,
        };
        let mut site = Site::load(&site)?;
        if let Some(http) = http {
            site.http = Some(target(&http)?);
        }
        if let Some(at) = link {
            let link = Link::Listen(site::address(&at).context("--link")?);
            site.part(&only, link).context("--only")?;
        } else if let Some(at) = join {
            let port = at.rsplit_once(':').map(|(_, port)| port.parse::<u16>());
            if !matches!(port, Some(Ok(_))) {
                bail!("--join: {at} is not an address such as 10.0.0.1:7084");
            }
            site.part(&only, Link::Join(at)).context("--only")?;
        } else if !split.is_empty() {
            let names = |part: &String| part.split(',').map(str::to_owned).collect();
            let parts = split.iter().map(names).collect();
            site.split(parts).context("--split")?;
        }
        serve(&site, &realtime, child).await
    }
}

/// Runs `site` until the order to stop. The `child` of the main part of a site leaves it to that
/// one to show the site, and stops with it.
async fn serve(site: &Site, realtime: &Realtime, child: bool) -> Result<ExitCode> {
    if !child {
        for note in &site.notes {
            tracing::warn!("{note}");
        }
    }
    let mut stop = std::pin::pin!(async {
        tokio::select! {
            stopped = stopped() => stopped,
            () = let_go(), if child => Ok(()),
        }
    });
    // A site in parts starts once the others are there: the order to stop may come before.
    let running = tokio::select! {
        running = Running::start_with(site, Bind::AsConfigured, realtime) => running?,
        stopped = &mut stop => {
            stopped?;
            return Ok(ExitCode::SUCCESS);
        }
    };
    for warning in &running
        .runtime
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .warnings
    {
        tracing::warn!("{warning}");
    }
    if !child {
        show(site, &running);
    }
    stop.await?;
    if !child {
        println!("stopping");
    }
    running.finish().await;
    Ok(ExitCode::SUCCESS)
}

/// Prints where the devices of a running site are.
fn show(site: &Site, running: &Running) {
    let runtime = running.runtime.lock().unwrap_or_else(|e| e.into_inner());
    println!(
        "{} ({} devices{})",
        site.name,
        running.devices.len(),
        if site.world.is_some() {
            ", a world"
        } else {
            ""
        }
    );
    for (reach, station) in running.devices.iter().zip(&runtime.stations) {
        let here = station.config.here;
        let address = (reach.address)
            .or(station.config.listen.filter(|_| !here))
            .map(|address| address.to_string());
        let serial = (reach.serial.as_ref())
            .or(station.config.serial.as_ref().filter(|_| !here))
            .map(|serial| serial.to_string());
        let places: Vec<String> = address.into_iter().chain(serial).collect();
        let place = match places.is_empty() {
            true => "not on the network".to_owned(),
            false => format!("{} unit {}", places.join(", "), reach.unit_id),
        };
        let runs = if here {
            let programs = station.programs().len();
            format!("scan {} ms, {programs} programs", station.period_ms())
        } else {
            "in another part of the site".to_owned()
        };
        println!(
            "  {:<16} {:<28} {:<18} {runs}",
            reach.name,
            place,
            reach.device.vendor().name,
        );
    }
    if let Some(http) = running.http {
        println!("REST API at http://{http}/api/devices");
    }
    if let Some(link) = running.link {
        println!("the other parts of the site join at {link}");
    }
}

/// Waits until the standard input closes: the process that started this one holds it open for as
/// long as this one is to run.
async fn let_go() {
    let (closed, heard) = tokio::sync::oneshot::channel();
    // Not a thread of tokio's, which waits for those before the process ends.
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        let _ = closed.send(());
    });
    let _ = heard.await;
}

/// Waits for the order to stop: Ctrl-C, or the SIGTERM of `docker stop` and of a service
/// manager.
async fn stopped() -> Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate())?;
        tokio::select! {
            interrupted = tokio::signal::ctrl_c() => interrupted?,
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await?;
    Ok(())
}
