use std::{path::PathBuf, process::ExitCode};

use anyhow::{Context as _, Result, anyhow, bail};
use clap::Args;

use crate::cli::Language;

/// What `plc-emu convert` takes.
#[derive(Debug, Args)]
pub(super) struct Convert {
    /// The PLCopen XML file, or the file of Structured Text.
    file: PathBuf,
    /// What to convert to: `st`, what PLCopen XML converts to unless this says otherwise, or
    /// `il`, what Structured Text does; `il` takes PLCopen XML to IL through Structured Text.
    #[arg(long, value_enum)]
    to: Option<Language>,
    /// Write it here instead.
    #[arg(short, long)]
    output: Option<PathBuf>,
}

impl Convert {
    /// Converts the file, and prints what it becomes or writes it.
    pub(super) fn run(self) -> Result<ExitCode> {
        let Self { file, to, output } = self;
        let mut text = std::fs::read_to_string(&file)
            .with_context(|| format!("reading {}", file.display()))?;
        let mut name = file.display().to_string();
        let mut warnings = Vec::new();
        // No Structured Text begins with a `<`.
        let is_xml = { text.trim_start_matches('\u{feff}').trim_start() }.starts_with('<');
        let to = to.unwrap_or(if is_xml { Language::ST } else { Language::IL });
        if is_xml {
            let st = plc_emu_plcopen::to_st(&text, &name).map_err(|e| anyhow!(e))?;
            (text, warnings) = (st.st, st.warnings);
            name.push_str(" (converted)");
        } else if to == Language::ST {
            bail!("{name} is Structured Text already");
        }
        if to == Language::IL {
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
}
