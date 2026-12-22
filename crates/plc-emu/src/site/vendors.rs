use std::{
    ffi::OsStr,
    path::{Component, Path, PathBuf},
};

use anyhow::{Result, anyhow};
use plc_emu_core::Vendor;

use crate::site::RawDevice;

/// The vendor a device names: its `vendor`, else its deprecated `personality`, else `generic`.
#[allow(deprecated)]
pub(super) fn vendor_name<'a>(raw: &'a RawDevice, place: &str, notes: &mut Vec<String>) -> &'a str {
    match (&raw.vendor, &raw.personality) {
        (None, Some(_)) => notes.push(format!(
            "{place}: personality, the name of vendor before 0.11.1, is deprecated and read as \
             vendor: give vendor instead"
        )),
        (Some(_), Some(_)) => notes.push(format!(
            "{place}: personality, the name of vendor before 0.11.1, is deprecated and left out \
             for vendor"
        )),
        _ => {}
    }
    raw.vendor
        .as_deref()
        .or(raw.personality.as_deref())
        .unwrap_or("generic")
}

/// The vendor file a device names, as [`Vendor::named`] takes it. A path through a folder
/// `vendors` or `personalities`, the folder's name before 0.11.1, is looked for under `vendors`
/// first, then under `personalities`, so that sites of either time find their files. A built-in
/// vendor, another path and a file found under neither are left as they are.
pub(super) fn vendor_file(name: &str, base: &Path) -> String {
    const FOLDERS: [&str; 2] = ["vendors", "personalities"];
    let through = |part: &Component| FOLDERS.iter().any(|folder| part.as_os_str() == *folder);
    let path = Path::new(name);
    if Vendor::builtin(name).is_some() || !path.components().any(|part| through(&part)) {
        return name.to_owned();
    }
    FOLDERS
        .map(|folder| {
            path.components()
                .map(|part| {
                    if through(&part) {
                        Component::Normal(OsStr::new(folder))
                    } else {
                        part
                    }
                })
                .collect::<PathBuf>()
        })
        .into_iter()
        .find(|path| base.join(path).is_file())
        .map_or_else(
            || name.to_owned(),
            |path| path.to_string_lossy().into_owned(),
        )
}

/// The vendor with the site's overrides: its TOML, with theirs laid over it.
pub(super) fn tuned(vendor: Vendor, overrides: &toml::Table) -> Result<Vendor> {
    if overrides.is_empty() {
        return Ok(vendor);
    }
    fn merge(base: &mut toml::Value, over: &toml::Value) {
        match (base, over) {
            (toml::Value::Table(base), toml::Value::Table(over)) => {
                for (key, value) in over {
                    match base.get_mut(key) {
                        Some(old) => merge(old, value),
                        None => {
                            base.insert(key.clone(), value.clone());
                        }
                    }
                }
            }
            (base, over) => *base = over.clone(),
        }
    }
    let mut value = toml::Value::try_from(&vendor)?;
    merge(&mut value, &toml::Value::Table(overrides.clone()));
    Vendor::parse(&toml::to_string(&value)?).map_err(|e| anyhow!(e))
}
