//! Request-driven multi-corner characterization with the external ngspice backend.

use chronos_char::{CellStatus, Corner, SetupHold, Skeleton, Sweep};
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeSet;
use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const HELP: &str = "\
Usage: chronos-char REQUEST.json --out-dir DIR [--jobs N] [--strict]

Characterize the cells in a Liberty skeleton at each requested corner.
Supply only trusted SPICE files, including models and nested includes.
DIR receives <corner>.lib and summary.json. Use a new or empty directory.
--jobs N   Characterize up to N cells concurrently (default 1).
--strict   Write all results, then exit 2 if any cell was refused.";

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    skeleton: PathBuf,
    spice_files: Vec<PathBuf>,
    slews_ps: Vec<f64>,
    loads_ff: Vec<f64>,
    setup_hold: SetupHold,
    corners: Vec<NamedCorner>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NamedCorner {
    name: String,
    voltage: f64,
    temperature: f64,
    #[serde(default)]
    model_files: Vec<PathBuf>,
}

impl Request {
    fn sweep(&self, corner: &NamedCorner) -> Sweep<'_> {
        Sweep {
            corner: Corner {
                voltage: corner.voltage,
                temperature: corner.temperature,
            },
            slews_ps: &self.slews_ps,
            loads_ff: &self.loads_ff,
            setup_hold: self.setup_hold,
        }
    }

    /// Resolve and check every corner before starting a simulator.
    fn sources(&self, base: &Path) -> Result<Vec<String>> {
        if self.spice_files.is_empty() {
            return Err("spice_files must name at least one SPICE file".into());
        }
        if self.corners.is_empty() {
            return Err("corners must contain at least one corner".into());
        }
        let common = includes(base, "spice_files", &self.spice_files)?;
        let mut names = BTreeSet::new();
        let mut sources = Vec::new();
        for (i, c) in self.corners.iter().enumerate() {
            if c.name.is_empty()
                || c.name.starts_with('.')
                || !c
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            {
                return Err(format!(
                    "corners[{i}].name needs a filename made of ASCII letters, digits, '_', '-' or non-leading '.'"
                )
                .into());
            }
            if !names.insert(c.name.to_ascii_lowercase()) {
                return Err(format!("duplicate corners[{i}].name {:?}", c.name).into());
            }
            self.sweep(c)
                .validate()
                .map_err(|e| format!("corner {:?}: {e}", c.name))?;
            let mut source = includes(base, &format!("corners[{i}].model_files"), &c.model_files)?;
            source.push_str(&common);
            sources.push(source);
        }
        Ok(sources)
    }
}

fn includes(base: &Path, key: &str, paths: &[PathBuf]) -> Result<String> {
    let mut source = String::new();
    for (i, path) in paths.iter().enumerate() {
        let path = base.join(path);
        // Keep symlinks as spelled: ngspice looks up a nested include
        // beside the path it was given, not beside the link's target.
        let absolute = std::path::absolute(&path)
            .map_err(|e| format!("{key}[{i}] {}: {e}", path.display()))?;
        let metadata =
            fs::metadata(&absolute).map_err(|e| format!("{key}[{i}] {}: {e}", path.display()))?;
        if !metadata.is_file() {
            return Err(format!("{key}[{i}] {} must name a file", path.display()).into());
        }
        fs::File::open(&absolute).map_err(|e| format!("{key}[{i}] {}: {e}", path.display()))?;
        let name = absolute
            .to_str()
            .filter(|s| !s.contains(['"', '\n', '\r']))
            .ok_or_else(|| {
                format!(
                    "{key}[{i}] cannot quote {} in a SPICE include",
                    path.display()
                )
            })?;
        writeln!(source, ".include \"{name}\"")?;
    }
    Ok(source)
}

struct Options {
    request: PathBuf,
    directory: PathBuf,
    jobs: NonZeroUsize,
    strict: bool,
}

impl Options {
    fn parse() -> Result<Option<Self>> {
        let mut args = std::env::args_os().skip(1);
        let mut request = None;
        let mut directory = None;
        let mut jobs = NonZeroUsize::MIN;
        let mut strict = false;
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("-h" | "--help") => return Ok(None),
                Some("--strict") => strict = true,
                Some("--jobs") => {
                    jobs = args
                        .next()
                        .and_then(|n| n.to_str()?.parse().ok())
                        .ok_or("--jobs needs a positive integer")?
                }
                Some("--out-dir") => {
                    directory = Some(PathBuf::from(
                        args.next()
                            .filter(|value| {
                                !value.is_empty() && !value.to_string_lossy().starts_with('-')
                            })
                            .ok_or("--out-dir needs a directory")?,
                    ))
                }
                Some(flag) if flag.starts_with('-') => {
                    return Err(format!("unknown option {flag}").into())
                }
                _ if request.is_none() => request = Some(PathBuf::from(arg)),
                _ => return Err(format!("unexpected argument {arg:?}").into()),
            }
        }
        Ok(Some(Self {
            request: request.ok_or("missing REQUEST.json (see --help)")?,
            directory: directory.ok_or("missing --out-dir (see --help)")?,
            jobs,
            strict,
        }))
    }
}

/// A temporary directory on the destination's filesystem. It is inside an
/// existing destination, so that the destination's access restrictions cover
/// the staged files, and beside a new one.
fn staging(dest: &Path) -> std::io::Result<tempfile::TempDir> {
    if dest.try_exists()? {
        return tempfile::tempdir_in(dest);
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    tempfile::tempdir_in(parent)
}

/// Write every file, then move them into place. A new destination appears in
/// one rename. An existing one is never replaced, as that would reset its
/// permissions and fails for the current directory. Its files move one at a
/// time in the given order, and are removed again if one cannot be moved.
fn publish(dest: &Path, files: &[(String, String)]) -> Result<()> {
    let existing = dest.try_exists()?;
    let stage = staging(dest)?;
    for (name, text) in files {
        fs::write(stage.path().join(name), text)?;
    }
    if !existing {
        fs::rename(stage.path(), dest)?;
        return Ok(());
    }
    // Only the staging directory may be here: do not overwrite files that
    // appeared during the simulations.
    if fs::read_dir(dest)?.nth(1).is_some() {
        return Err("no longer empty".into());
    }
    for (i, (name, _)) in files.iter().enumerate() {
        if let Err(e) = fs::rename(stage.path().join(name), dest.join(name)) {
            for (moved, _) in &files[..i] {
                // Best effort: the rename error is the one to report.
                let _ = fs::remove_file(dest.join(moved));
            }
            return Err(e.into());
        }
    }
    Ok(())
}

fn run(opts: Options) -> Result<ExitCode> {
    let input = fs::read(&opts.request).map_err(|e| format!("{}: {e}", opts.request.display()))?;
    let mut de = serde_json::Deserializer::from_slice(&input);
    let request: Request = serde_path_to_error::deserialize(&mut de)?;
    de.end()?;
    let base = opts.request.parent().unwrap_or(Path::new("."));
    let sources = request.sources(base)?;
    let path = base.join(&request.skeleton);
    let text =
        fs::read_to_string(&path).map_err(|e| format!("skeleton {}: {e}", path.display()))?;
    let skeleton =
        Skeleton::parse(&text).map_err(|e| format!("skeleton {}: {e}", path.display()))?;

    let dest = opts.directory;
    if dest.try_exists()? && fs::read_dir(&dest)?.next().is_some() {
        return Err(format!("--out-dir {} must be new or empty", dest.display()).into());
    }
    // Fail on an unwritable destination before simulating.
    drop(staging(&dest)?);
    let mut files = Vec::new();
    let mut corners = Vec::new();
    let mut refusals = 0;
    for (c, source) in request.corners.iter().zip(sources) {
        let (liberty, reports) =
            skeleton.characterize_corner(&request.sweep(c), &source, opts.jobs)?;
        let file = format!("{}.lib", c.name);
        files.push((file.clone(), liberty));
        let total: usize = reports.iter().map(|r| r.simulator_invocations).sum();
        refusals += reports
            .iter()
            .filter(|r| matches!(r.status, CellStatus::Refused { .. }))
            .count();
        corners.push(json!({
            "name": c.name, "voltage": c.voltage, "temperature": c.temperature,
            "library": file, "simulator_invocations": total, "cells": reports
        }));
    }
    let summary = serde_json::to_string_pretty(&json!({"corners": corners}))?;
    files.push(("summary.json".into(), format!("{summary}\n")));
    publish(&dest, &files).map_err(|e| format!("--out-dir {}: {e}", dest.display()))?;
    if opts.strict && refusals > 0 {
        eprintln!(
            "{refusals} cell refusals (see {})",
            dest.join("summary.json").display()
        );
        return Ok(ExitCode::from(2));
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match Options::parse().and_then(|opts| match opts {
        Some(opts) => run(opts),
        None => {
            println!("{HELP}");
            Ok(ExitCode::SUCCESS)
        }
    }) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("chronos-char: {e}");
            ExitCode::FAILURE
        }
    }
}
