//! The command line of `plc-emu`: run a site of emulated controllers, check one, probe a real
//! controller, convert PLCopen XML or Structured Text, run scenario tests. [`main`] is the
//! binary's; [`main_as`] runs the same under the name and version of another binary.

use std::{
    net::{SocketAddr, ToSocketAddrs},
    path::PathBuf,
    process::ExitCode,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, anyhow, bail};
use clap::{CommandFactory as _, FromArgMatches as _, Parser, Subcommand, ValueEnum};
use plc_emu_core::{Vendor, duration::parse_duration};
use plc_emu_st::{Machine, NoHost};

use crate::{
    launch::{Bind, Realtime, Running},
    link::Link,
    runtime::Runtime,
    scenario,
    site::{self, Site},
    sources::Sources,
};

#[derive(Debug, Parser)]
#[command(
    name = "plc-emu",
    version,
    about = "A PLC emulator: IEC 61131-3 programs, vendor specifications, Modbus TCP and RTU"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run a site: its devices on the network, their programs, the world, the REST API.
    Run {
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
    },
    /// Read a site, or program files (.st, PLCopen .xml), and say what is wrong. Runs nothing.
    Check {
        /// A site file, or program files.
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Ask a real controller how it behaves on the wire, with reads only (functions 1, 2, 3, 4,
    /// 17 and 43): what it knows, how much a request may ask, what is past its memory, how long
    /// an answer takes and whether it waits for the end of the scan.
    Probe {
        /// Its address, such as 192.168.1.10 or 192.168.1.10:502.
        address: String,
        /// The unit id to ask.
        #[arg(long, default_value_t = 1)]
        unit: u8,
        /// A holding register that exists: the timed reads ask for it.
        #[arg(long, default_value_t = 0)]
        register: u16,
        /// How many requests each timed series has.
        #[arg(long, default_value_t = 200)]
        samples: u32,
        /// How long to wait for an answer.
        #[arg(long, default_value = "2s")]
        timeout: String,
        /// A holding register whose value changes, to see how often it does.
        #[arg(long)]
        watch: Option<u16>,
        /// How long to watch it.
        #[arg(long, default_value = "10s")]
        watch_for: String,
        /// How many connections to open at once, to find the limit; 0 leaves the test out. On a
        /// controller in service, this may lock another master out for a moment.
        #[arg(long, default_value_t = 0)]
        connections: u32,
        /// Write the draft of a vendor that behaves as the probe saw to this file.
        #[arg(long)]
        draft: Option<PathBuf>,
    },
    /// List the built-in vendors, or print one.
    #[command(alias = "personalities")]
    Vendors {
        /// The one to print.
        name: Option<String>,
    },
    /// List the libraries of function blocks built into the emulator, or print one. A site
    /// runs one as `lib:NAME`.
    Libraries {
        /// The one to print.
        name: Option<String>,
    },
    /// Print what a program file converts to: a PLCopen XML file (ladder, FBD, SFC, IL, ST) to
    /// Structured Text, a file of Structured Text to Instruction List.
    Convert {
        /// The PLCopen XML file, or the file of Structured Text.
        file: PathBuf,
        /// What to convert to: `st`, what PLCopen XML converts to unless this says otherwise, or
        /// `il`, what Structured Text does; `il` takes PLCopen XML to IL through Structured Text.
        #[arg(long, value_enum)]
        to: Option<Language>,
        /// Write it here instead.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Run scenario tests: each starts its site on free ports and checks it through Modbus.
    Test {
        /// The scenario files.
        #[arg(required = true)]
        scenarios: Vec<PathBuf>,
        /// The time every scenario runs in, whatever it says itself: the host's, or one the
        /// steps move, which takes as long as the scans take to compute.
        #[arg(long, value_enum)]
        time: Option<scenario::Time>,
        /// Write how it went to this file as well, as JSON: every scenario and every step, with
        /// what did not hold and how long it took.
        #[arg(long, value_name = "FILE")]
        report: Option<PathBuf>,
    },
}

/// What `plc-emu convert` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Language {
    /// Structured Text.
    St,
    /// Instruction List.
    Il,
}

/// Runs the command line of `plc-emu`.
pub fn main() -> ExitCode {
    run_cli(Cli::command())
}

/// Runs the command line of `plc-emu` under the name and version of another binary: that of a
/// project which ships the emulator with sites of its own. `--version` names the engine's version
/// too.
///
/// ```no_run
/// fn main() -> std::process::ExitCode {
///     plc_emu::cli::main_as(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"))
/// }
/// ```
pub fn main_as(name: &'static str, version: &str) -> ExitCode {
    // clap holds the strings of a command for as long as the program runs.
    let version: &'static str =
        Box::leak(format!("{version} (plc-emu {})", env!("CARGO_PKG_VERSION")).into_boxed_str());
    run_cli(Cli::command().name(name).bin_name(name).version(version))
}

fn run_cli(command: clap::Command) -> ExitCode {
    let cli = match Cli::from_arg_matches(&command.get_matches()) {
        Ok(cli) => cli,
        Err(error) => error.exit(),
    };
    let quiet = matches!(
        cli.command,
        Command::Test { .. } | Command::Check { .. } | Command::Convert { .. }
    );
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        tracing_subscriber::EnvFilter::new(if quiet { "warn" } else { "info" })
    });
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run(cli.command)) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(command: Command) -> Result<ExitCode> {
    match command {
        Command::Run {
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
        } => {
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
        Command::Check { files } => check(&files),
        Command::Probe {
            address,
            unit,
            register,
            samples,
            timeout,
            watch,
            watch_for,
            connections,
            draft,
        } => {
            let target = target(&address)?;
            let options = plc_emu_modbus_tcp::Options {
                unit,
                address: register,
                samples: samples.max(1),
                timeout: Duration::from_secs_f64(parse_duration(&timeout).map_err(|e| anyhow!(e))?),
                watch,
                watch_for: Duration::from_secs_f64(
                    parse_duration(&watch_for).map_err(|e| anyhow!(e))?,
                ),
                connections,
            };
            eprintln!("probing {target}, unit {unit}, with reads only ...");
            let report = plc_emu_modbus_tcp::probe(target, &options).await;
            println!("{report}");
            if let Some(path) = draft {
                std::fs::write(&path, report.vendor())
                    .with_context(|| format!("writing {}", path.display()))?;
                println!(
                    "A draft vendor is in {}: check it before you use it.",
                    path.display()
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Vendors { name } => {
            match name {
                Some(name) => {
                    let vendor = Vendor::builtin(&name)
                        .ok_or_else(|| anyhow!("{name} is not a built-in vendor"))?;
                    println!("{}", toml::to_string(&vendor)?);
                }
                None => {
                    for name in Vendor::builtins() {
                        let vendor = Vendor::builtin(name).expect("built in");
                        let aliases = Vendor::aliases(name);
                        let also = if aliases.is_empty() {
                            String::new()
                        } else {
                            format!(" (also {})", aliases.join(", "))
                        };
                        println!("{name}{also}\n    {}\n", vendor.description);
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Libraries { name } => {
            match name {
                Some(name) => {
                    let text = crate::sources::library(&name).ok_or_else(|| {
                        anyhow!(
                            "{name} is not a built-in library: there is {}",
                            crate::sources::libraries().join(", ")
                        )
                    })?;
                    print!("{text}");
                }
                None => {
                    for name in crate::sources::libraries() {
                        let text = crate::sources::library(name).expect("built in");
                        let blocks: Vec<&str> = text
                            .lines()
                            .filter_map(|line| {
                                line.strip_prefix("FUNCTION_BLOCK ")
                                    .or_else(|| line.strip_prefix("FUNCTION "))
                            })
                            .map(|rest| rest.split([' ', ':']).next().unwrap_or(rest))
                            .collect();
                        println!("lib:{name}\n    {}\n", blocks.join(", "));
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Convert { file, to, output } => {
            let mut text = std::fs::read_to_string(&file)
                .with_context(|| format!("reading {}", file.display()))?;
            let mut name = file.display().to_string();
            let mut warnings = Vec::new();
            // No Structured Text begins with a `<`.
            let is_xml = { text.trim_start_matches('\u{feff}').trim_start() }.starts_with('<');
            let to = to.unwrap_or(if is_xml { Language::St } else { Language::Il });
            if is_xml {
                let st = plc_emu_plcopen::to_st(&text, &name).map_err(|e| anyhow!(e))?;
                (text, warnings) = (st.st, st.warnings);
                name.push_str(" (converted)");
            } else if to == Language::St {
                bail!("{name} is Structured Text already");
            }
            if to == Language::Il {
                let il = plc_emu_st::to_il::convert(&text, &name).map_err(|e| anyhow!(e))?;
                text = il.il;
                warnings.extend(il.warnings);
            }
            for warning in &warnings {
                eprintln!("warning: {warning}");
            }
            match output {
                Some(path) => std::fs::write(&path, &text)
                    .with_context(|| format!("writing {}", path.display()))?,
                None => print!("{text}"),
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Test {
            scenarios,
            time,
            report,
        } => {
            let mut passed = 0;
            let mut failed = Vec::new();
            let mut runs = Vec::new();
            for path in scenarios {
                let started = Instant::now();
                let outcome = scenario::run_in(&path, time)
                    .await
                    .map_err(|error| format!("{}: {error:#}", path.display()));
                match &outcome {
                    Ok(outcome) => {
                        passed += outcome.passed;
                        failed.extend(outcome.failed.iter().cloned());
                    }
                    Err(error) => failed.push(error.clone()),
                }
                runs.push(scenario::Ran {
                    path,
                    outcome,
                    took: started.elapsed(),
                });
            }
            println!("\n{passed} steps passed, {} failed", failed.len());
            for failure in &failed {
                println!("  {failure}");
            }
            if let Some(file) = report {
                let text = serde_json::to_string_pretty(&scenario::report(&runs))?;
                std::fs::write(&file, text + "\n")
                    .with_context(|| format!("writing {}", file.display()))?;
            }
            Ok(if failed.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
    }
}

/// An address with the Modbus port if it gives none.
fn target(text: &str) -> Result<SocketAddr> {
    let with_port = if text.contains(':') {
        text.to_owned()
    } else {
        format!("{text}:502")
    };
    with_port
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| anyhow!("{text} names no address"))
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

fn check(files: &[PathBuf]) -> Result<ExitCode> {
    let sites: Vec<&PathBuf> = files
        .iter()
        .filter(|f| f.extension().is_some_and(|e| e == "toml"))
        .collect();
    let programs: Vec<&PathBuf> = files
        .iter()
        .filter(|f| f.extension().is_none_or(|e| e != "toml"))
        .collect();
    for path in sites {
        let site = Site::load(path)?;
        let runtime = Runtime::build(&site)?;
        let devices = runtime.stations.len();
        let plural = if devices == 1 { "" } else { "s" };
        println!(
            "{}: {devices} device{plural}, every map and program builds",
            path.display()
        );
        for station in &runtime.stations {
            let programs: Vec<String> = station
                .programs()
                .iter()
                .map(|p| match (p.interval_ms, p.event) {
                    (Some(ms), false) => format!("{} every {ms} ms", p.name),
                    (Some(ms), true) => format!("{} every {ms} ms and on its event", p.name),
                    (None, true) => format!("{} on its event", p.name),
                    (None, false) => p.name.clone(),
                })
                .collect();
            println!(
                "  {:<16} {:<18} {} values, scan {} ms, programs: {}",
                station.config.name,
                station.device.vendor().name,
                station.device.tags().len(),
                station.period_ms(),
                if programs.is_empty() {
                    "none".into()
                } else {
                    programs.join(", ")
                }
            );
            for note in station.device.notes() {
                println!("    note: {note}");
            }
        }
        for note in &site.notes {
            println!("  note: {note}");
        }
        for warning in &runtime.warnings {
            println!("  warning: {warning}");
        }
    }
    if !programs.is_empty() {
        let mut sources = Sources::default();
        let mut units = Vec::new();
        for path in &programs {
            units.push(sources.load(path)?);
        }
        let refs: Vec<&plc_emu_st::Unit> = units.iter().map(|u| u.as_ref()).collect();
        let machine = Machine::build(&refs, &[], &mut NoHost::default()).map_err(|e| {
            anyhow!("{e}\n(a name from a register map, or a direct address, needs the device: check the site file instead)")
        })?;
        let names: Vec<String> = machine.programs().iter().map(|p| p.name.clone()).collect();
        println!(
            "{} files build: programs {}",
            programs.len(),
            names.join(", ")
        );
        for warning in &sources.warnings {
            println!("  warning: {warning}");
        }
    }
    if files.is_empty() {
        bail!("nothing to check");
    }
    Ok(ExitCode::SUCCESS)
}
