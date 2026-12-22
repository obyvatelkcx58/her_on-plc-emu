use std::collections::BTreeMap;

use anyhow::{Result, bail};

use crate::{
    link::Link,
    site::{DeviceConfig, Site, fold},
};

impl Site {
    /// Which devices `names` stand for: the name of a replicated one stands for all its copies.
    fn named(&self, names: &[String]) -> Result<Vec<bool>> {
        let goes_by = |device: &DeviceConfig, name: &String| {
            [&device.name, &device.group]
                .iter()
                .any(|own| fold(own) == fold(name))
        };
        if let Some(unknown) =
            (names.iter()).find(|name| !self.devices.iter().any(|device| goes_by(device, name)))
        {
            bail!("the site has no device {unknown}");
        }
        Ok((self.devices.iter())
            .map(|device| names.iter().any(|name| goes_by(device, name)))
            .collect())
    }

    /// Makes this the part of the site that runs the devices `only` names and no other, linked
    /// to the rest as `link` says: see [`crate::link`].
    pub fn part(&mut self, only: &[String], link: Link) -> Result<()> {
        let here = self.named(only)?;
        for (device, here) in self.devices.iter_mut().zip(here) {
            device.here = here;
        }
        if matches!(link, Link::Join(_)) {
            // The main part runs the world, and keeps the values of the whole site.
            if let Some(world) = &mut self.world {
                world.here = false;
            }
            self.retain = None;
        }
        self.link = Some(link);
        Ok(())
    }

    /// Makes this the main part of the site, which starts a process for the devices that each of
    /// `parts` names and runs the rest: see [`crate::split`].
    pub fn split(&mut self, parts: Vec<Vec<String>>) -> Result<()> {
        // The part each device runs in: this one is 0.
        let mut runs_in = vec![0; self.devices.len()];
        for (part, names) in (1..).zip(&parts) {
            for (at, named) in self.named(names)?.into_iter().enumerate() {
                if !named {
                    continue;
                }
                if runs_in[at] > 0 {
                    bail!("{} is named twice", self.devices[at].name);
                }
                runs_in[at] = part;
            }
        }
        let mut owners = BTreeMap::new();
        let mut lines = BTreeMap::new();
        for (device, &part) in self.devices.iter_mut().zip(&runs_in) {
            device.here = part == 0;
            if let Some(listen) = device.listen.filter(|at| at.port() != 0) {
                let (owner, name) = owners
                    .entry(listen)
                    .or_insert_with(|| (part, device.name.clone()));
                if *owner != part {
                    bail!(
                        "{name} and {} both listen at {listen}: one process has to run them",
                        device.name
                    );
                }
            }
            if let Some(serial) = &device.serial {
                let (owner, name) = lines
                    .entry(serial.port.clone())
                    .or_insert_with(|| (part, device.name.clone()));
                if *owner != part {
                    bail!(
                        "{name} and {} are both on the serial port {}: one process has to run them",
                        device.name,
                        serial.port
                    );
                }
            }
        }
        self.link = Some(Link::Split(parts));
        Ok(())
    }
}
