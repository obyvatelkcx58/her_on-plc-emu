use std::{
    collections::{HashMap, HashSet},
    net::{SocketAddr, ToSocketAddrs},
    path::Path,
};

use anyhow::{Context as _, Result, anyhow, bail};
use plc_emu_core::{RegisterMap, Vendor};
use plc_emu_modbus_rtu::Serial;

use crate::{
    site::{
        DeviceConfig, RawSite, ReplicateBy, Site, WorldConfig, initial, params, tuned, vendor_file,
        vendor_name,
    },
    sources::program_path,
};

impl Site {
    /// Reads and checks the site in `path`, with its maps and vendors.
    pub fn load(path: &Path) -> Result<Site> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let base = path.parent().unwrap_or(Path::new("."));
        Site::parse(&text, path, base)
    }

    /// Reads and checks a site; `path` names it in messages, and `base` is where its relative
    /// paths start.
    pub fn parse(text: &str, path: &Path, base: &Path) -> Result<Site> {
        let raw: RawSite = toml::from_str(text).map_err(|e| anyhow!("{}: {e}", path.display()))?;
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let file = |name: &str| base.join(name);
        let mut notes = Vec::new();

        let time_scale = raw.site.time_scale.unwrap_or(1.0);
        if !(time_scale.is_finite() && time_scale > 0.0) {
            bail!("[site] time_scale must be a number above 0");
        }
        let http = raw
            .site
            .http
            .as_deref()
            .map(address)
            .transpose()
            .context("[site] http")?;

        let world = match raw.world {
            None => None,
            Some(world) => Some(WorldConfig {
                programs: world
                    .programs
                    .iter()
                    .map(|p| program_path(base, p))
                    .collect(),
                scan: world.scan.map_or(0.1, |s| s.0).max(0.001),
                params: params(&world.params).context("[world] params")?,
                here: true,
            }),
        };

        let raw_map_keys = raw.site.map_keys.clone();
        let mut devices = Vec::new();
        for raw in raw.devices {
            let place = format!("device {}", raw.name);
            let named = vendor_name(&raw, &place, &mut notes);
            let found = vendor_file(named, base);
            if Path::new(&found) != Path::new(named) {
                notes.push(format!("{place}: vendor {named} is read from {found}"));
            }
            let vendor = Vendor::named(&found, base).map_err(|e| anyhow!("{place}: {e}"))?;
            let vendor =
                tuned(vendor, &raw.overrides).with_context(|| format!("{place}: overrides"))?;
            let mut maps = Vec::new();
            for map in &raw.maps {
                let mut map = RegisterMap::load(&file(map)).map_err(|e| anyhow!("{place}: {e}"))?;
                map.allow(&raw_map_keys);
                notes.extend(map.notes.iter().map(|n| format!("{place}: {n}")));
                maps.push(map);
            }
            let listen = raw
                .listen
                .as_deref()
                .map(address)
                .transpose()
                .with_context(|| format!("{place}: listen"))?;
            let serial = raw
                .serial
                .map(|serial| line(serial, base))
                .transpose()
                .with_context(|| format!("{place}: serial"))?;
            let unit_id = raw.unit_id.unwrap_or(1);
            let count = raw.replicate.unwrap_or(1);
            if count == 0 {
                bail!("{place}: replicate is at least 1");
            }
            let params = params(&raw.params).with_context(|| format!("{place}: params"))?;
            let initial = initial(&raw.initial).with_context(|| format!("{place}: initial"))?;
            for index in 1..=count {
                let step = index - 1;
                let (name, unit_id, listen) = if count == 1 {
                    (raw.name.clone(), unit_id, listen)
                } else {
                    let name = format!("{}-{index}", raw.name);
                    match raw.replicate_by {
                        ReplicateBy::Unit => {
                            let unit = u8::try_from(u32::from(unit_id) + step).map_err(|_| {
                                anyhow!("{place}: {count} copies from unit id {unit_id} pass 255")
                            })?;
                            (name, unit, listen)
                        }
                        ReplicateBy::Port => {
                            let listen = listen
                                .map(|mut at| {
                                    let port = u16::try_from(u32::from(at.port()) + step).map_err(
                                        |_| anyhow!("{place}: {count} copies pass port 65535"),
                                    )?;
                                    at.set_port(port);
                                    Ok::<_, anyhow::Error>(at)
                                })
                                .transpose()?;
                            (name, unit_id, listen)
                        }
                    }
                };
                devices.push(DeviceConfig {
                    name,
                    group: raw.name.clone(),
                    description: raw.description.clone(),
                    index,
                    listen,
                    serial: serial.clone(),
                    unit_id,
                    vendor: vendor.clone(),
                    maps: maps.clone(),
                    programs: raw.programs.iter().map(|p| program_path(base, p)).collect(),
                    scan: raw.scan.map(|s| s.0),
                    params: params.clone(),
                    initial: initial.clone(),
                    access: raw.access.clone(),
                    on_fault: raw.on_fault,
                    here: true,
                });
            }
        }

        let mut names = HashSet::new();
        let mut places = HashSet::new();
        let mut lines = HashMap::new();
        let mut units = HashSet::new();
        for device in &devices {
            if !names.insert(fold(&device.name)) {
                bail!(
                    "two devices are named {} (names are told apart without case and punctuation)",
                    device.name
                );
            }
            if let Some(listen) = device.listen
                && !places.insert((listen, device.unit_id))
            {
                bail!(
                    "two devices listen at {listen} with unit id {}",
                    device.unit_id
                );
            }
            if let Some(serial) = &device.serial {
                let line = lines.entry(&serial.port).or_insert(serial).to_string();
                if line != serial.to_string() {
                    bail!("one serial port has two settings, {line} and {serial}");
                }
                if device.unit_id == 0 {
                    bail!(
                        "device {}: on a serial line unit id 0 is all the devices",
                        device.name
                    );
                }
                if !units.insert((&serial.port, device.unit_id)) {
                    bail!(
                        "two devices are on the line {line} with unit id {}",
                        device.unit_id
                    );
                }
            }
        }
        Ok(Site {
            path: path.to_owned(),
            name: raw.site.name.unwrap_or(stem),
            description: raw.site.description,
            http,
            seed: raw.site.seed,
            time_scale,
            events: raw.site.events.unwrap_or(1000).max(1),
            retain: raw.site.retain.as_deref().map(file),
            link: None,
            world,
            devices,
            notes,
        })
    }
}

/// A name as a program writes it: upper case, and anything but a letter or a digit an `_`.
pub fn fold(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect()
}

/// A serial line as the site gives it, with the path of a pseudo-terminal made whole.
fn line(serial: Serial, base: &Path) -> Result<Serial> {
    serial.check().map_err(|e| anyhow!(e))?;
    let link = serial.pseudo_terminal().map(|link| base.join(link));
    Ok(match link {
        None => serial,
        Some(link) => serial.on_pseudo_terminal(&link),
    })
}

pub(crate) fn address(text: &str) -> Result<SocketAddr> {
    text.to_socket_addrs()
        .with_context(|| format!("{text} is not an address such as 0.0.0.0:502"))?
        .next()
        .ok_or_else(|| anyhow!("{text} names no address"))
}
