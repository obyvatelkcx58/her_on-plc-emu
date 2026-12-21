//! Program files: Structured Text and Instruction List, or PLCopen XML (ladder, function block
//! diagram, sequential function chart, IL, ST) converted to it, and the libraries built into the
//! emulator, which a site names as `lib:control`.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context as _, Result, anyhow};
use plc_emu_st::{Unit, parse};

/// How a site names a built-in library: `lib:control`.
pub const LIBRARY_PREFIX: &str = "lib:";

/// The libraries of function blocks built into the emulator, by name, with their text.
const LIBRARIES: &[(&str, &str)] = &[(
    "control",
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../resources/st/control.st"
    )),
)];

/// The names of the built-in libraries.
pub fn libraries() -> Vec<&'static str> {
    LIBRARIES.iter().map(|(name, _)| *name).collect()
}

/// The text of the built-in library `name`, written `control` or `control.st`.
pub fn library(name: &str) -> Option<&'static str> {
    let name = name.strip_suffix(".st").unwrap_or(name);
    LIBRARIES
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(name))
        .map(|(_, text)| *text)
}

/// Where a program a site names is: a built-in library stays as it is written, a file is
/// relative to `base`.
pub fn program_path(base: &Path, name: &str) -> PathBuf {
    if name.starts_with(LIBRARY_PREFIX) {
        PathBuf::from(name)
    } else {
        base.join(name)
    }
}

/// Program files read so far: a file that many devices run is read once.
#[derive(Debug, Default)]
pub struct Sources {
    units: HashMap<PathBuf, Arc<Unit>>,
    /// What the conversion of PLCopen files left out, for people.
    pub warnings: Vec<String>,
}

impl Sources {
    /// The program in `path`.
    pub fn load(&mut self, path: &Path) -> Result<Arc<Unit>> {
        if let Some(unit) = self.units.get(path) {
            return Ok(unit.clone());
        }
        let text = match path.to_str().and_then(|p| p.strip_prefix(LIBRARY_PREFIX)) {
            Some(name) => library(name)
                .ok_or_else(|| {
                    anyhow!(
                        "there is no built-in library {name}: there is {}",
                        libraries().join(", ")
                    )
                })?
                .to_owned(),
            None => std::fs::read_to_string(path)
                .with_context(|| format!("reading {}", path.display()))?,
        };
        let unit = Arc::new(self.parse(&text, path)?);
        self.units.insert(path.to_owned(), unit.clone());
        Ok(unit)
    }

    /// The program in `text`, read from `path`.
    pub fn parse(&mut self, text: &str, path: &Path) -> Result<Unit> {
        let file = path.display().to_string();
        let is_xml = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("xml"));
        if is_xml {
            let converted = plc_emu_plcopen::to_st(text, &file).map_err(|e| anyhow!(e))?;
            self.warnings.extend(
                converted
                    .warnings
                    .into_iter()
                    .map(|w| format!("{file}: {w}")),
            );
            parse(&converted.st, &format!("{file} (converted)")).map_err(|e| {
                anyhow!("{e}\n(the Structured Text `plc-emu convert {file}` prints is where the line is)")
            })
        } else {
            parse(text, &file).map_err(|e| anyhow!(e))
        }
    }

    /// The programs in `paths`.
    pub fn load_all(&mut self, paths: &[PathBuf]) -> Result<Vec<Arc<Unit>>> {
        paths.iter().map(|path| self.load(path)).collect()
    }
}
