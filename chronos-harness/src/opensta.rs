//! Black-box OpenSTA adapter.
//!
//! [`OpenSta::report`] writes a small Tcl command file, runs the `sta`
//! executable on it as a separate process, and parses the text report it
//! prints into a [`TimingReport`]. [`OpenSta::run_raw`] runs the same command
//! file and lets what the program prints pass through unchanged. A run may
//! also read an SDF file, whose delays then replace the ones the program
//! computes ([`StaRun::sdf`]), or end by writing one
//! ([`StaRun::write_sdf`]) instead of reporting paths. The adapter
//! depends only on the program's documented command line and report text:
//! nothing of the tool is linked, embedded or vendored, and its licence
//! splash is switched off so that no tool text reaches the output. A run
//! may also read SPEF parasitics, choose the program's delay calculator,
//! and have the program search the `clear` and `preset` arcs of the library
//! ([`StaRun::preset_clear_arcs`]), which it leaves out by default where
//! `chronos::sta` times them. Tested with OpenSTA 3.1.0.
//!
//! [`TimingReport`]: crate::report::TimingReport

use crate::fixtures::{self, Fixture};
use crate::report::{
    Adjustment, Analysis, BorrowReport, CheckKind, Clock, PathPoint, PathReference, PathReport,
    TimingReport, Transition, DEFAULT_TIME_DIGITS,
};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output};
use std::time::{SystemTime, UNIX_EPOCH};

/// Something wrong in the text of a timing report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// The text holds no `report_checks` path at all.
    NoPaths,
    /// A path is missing a required field or its endpoint pin row.
    Incomplete {
        /// What is missing.
        what: &'static str,
    },
    /// A guidance query did not report a required measurement.
    IncompleteGuidance {
        /// The requested pin and analysis, or net.
        query: String,
        /// What the query did not report.
        missing: &'static str,
    },
    /// A line of the report could not be read.
    Malformed {
        /// 1-based number of the offending line.
        line: usize,
        /// The offending line.
        text: String,
    },
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoPaths => f.write_str("no timing path in the report"),
            Self::Incomplete { what } => write!(f, "a path without its {what}"),
            Self::IncompleteGuidance { query, missing } => {
                write!(f, "{query} did not report {missing}")
            }
            Self::Malformed { line, text } => write!(f, "line {line}: cannot read {text:?}"),
        }
    }
}

impl std::error::Error for ParseError {}

/// What the adapter should time.
#[derive(Debug, Clone)]
pub struct StaRun {
    top: String,
    lef: Vec<PathBuf>,
    liberty: Vec<PathBuf>,
    verilog: Vec<PathBuf>,
    sdc: Option<PathBuf>,
    spef: Option<PathBuf>,
    delay_calculator: Option<String>,
    preset_clear_arcs: bool,
    sdf: Option<PathBuf>,
    write_sdf: Option<PathBuf>,
    clock_limits: bool,
    no_crpr: bool,
    digits: u32,
}

impl StaRun {
    /// A run that links the module `top`.
    pub fn new(top: impl Into<String>) -> Self {
        Self {
            top: top.into(),
            lef: Vec::new(),
            liberty: Vec::new(),
            verilog: Vec::new(),
            sdc: None,
            spef: None,
            delay_calculator: None,
            preset_clear_arcs: false,
            sdf: None,
            write_sdf: None,
            clock_limits: false,
            no_crpr: false,
            digits: DEFAULT_TIME_DIGITS,
        }
    }

    /// The run of a fixture: the shared cell library, its netlist, its
    /// constraints and, if it has parasitics, its SPEF file. The program
    /// searches the `clear` and `preset` arcs when the fixture says it has
    /// some ([`Fixture::preset_clear_arcs`]), as `chronos::sta` does.
    /// [`StaRun::sdc`] and [`StaRun::spef`] replace a file chosen here.
    pub fn of(fixture: &Fixture) -> Self {
        let run = Self::new(fixture.top())
            .liberty(fixtures::cells())
            .verilog(fixture.verilog())
            .sdc(fixture.sdc())
            .preset_clear_arcs(fixture.preset_clear_arcs);
        match fixture.spef() {
            Some(spef) => run.spef(spef),
            None => run,
        }
    }

    /// Name of the top-level module.
    pub fn top(&self) -> &str {
        &self.top
    }

    /// Adds a LEF file to read before the Liberty libraries, as OpenROAD
    /// needs a technology and its cells to link a design. The `sta`
    /// program reads no LEF file, so a run with one is for OpenROAD alone.
    pub fn lef(mut self, path: impl Into<PathBuf>) -> Self {
        self.lef.push(path.into());
        self
    }

    /// Adds a Liberty library to read before linking.
    pub fn liberty(mut self, path: impl Into<PathBuf>) -> Self {
        self.liberty.push(path.into());
        self
    }

    /// Adds a Verilog netlist to read before linking.
    pub fn verilog(mut self, path: impl Into<PathBuf>) -> Self {
        self.verilog.push(path.into());
        self
    }

    /// Sets the SDC constraints to read after linking.
    pub fn sdc(mut self, path: impl Into<PathBuf>) -> Self {
        self.sdc = Some(path.into());
        self
    }

    /// Sets the SPEF parasitics to read after the constraints. The file is
    /// read with the program's defaults: its capacitances are taken as wire
    /// capacitance, to which the program adds the pin capacitances of the
    /// library, and a coupling capacitor is grounded at its full value.
    pub fn spef(mut self, path: impl Into<PathBuf>) -> Self {
        self.spef = Some(path.into());
        self
    }

    /// Chooses the delay calculator of the program by name, such as
    /// `lumped_cap` or `dmp_ceff_elmore`, in place of its default. The run
    /// prints the name on a [`DELAY_CALCULATOR_LINE`] of its own, so that
    /// captured text records the setting it was produced with.
    pub fn delay_calculator(mut self, name: impl Into<String>) -> Self {
        self.delay_calculator = Some(name.into());
        self
    }

    /// Has the program search the `clear` and `preset` arcs of the library,
    /// with its `sta_preset_clear_arcs_enabled`, which it leaves out of
    /// every path by default. `chronos::sta` times them unless
    /// `AnalysisOptions::clear_preset_arcs` is off, so a run compared with
    /// that analysis of a design with such arcs sets this. The run prints
    /// the setting on a [`PRESET_CLEAR_ARCS_LINE`] of its own, so that
    /// captured text records the setting it was produced with.
    pub fn preset_clear_arcs(mut self, search: bool) -> Self {
        self.preset_clear_arcs = search;
        self
    }

    /// Sets the SDF file to read after the constraints and the parasitics,
    /// with the program's `read_sdf`: its delays and check values annotate
    /// the arcs of the cells they name, in place of the ones the program
    /// computes. Only what a file states is annotated; the rest keeps its
    /// computed value.
    pub fn sdf(mut self, path: impl Into<PathBuf>) -> Self {
        self.sdf = Some(path.into());
        self
    }

    /// Has the run end by writing the SDF file of the delays and the checks
    /// the program computes, with [`StaRun::digits`] decimals, to `path`,
    /// instead of reporting paths.
    pub fn write_sdf(mut self, path: impl Into<PathBuf>) -> Self {
        self.write_sdf = Some(path.into());
        self
    }

    /// Has the run report the minimum pulse width and minimum period checks
    /// that fail, instead of reporting paths, for [`parse_clock_limits`] to
    /// read. The program lists violations alone, so a limit it lists no row
    /// for passes or is one it does not check.
    pub fn clock_limits(mut self) -> Self {
        self.clock_limits = true;
        self
    }

    /// Has the program give back no clock reconvergence pessimism, which it
    /// does by default and `chronos::sta` does not model. The run prints the
    /// setting on a [`CRPR_LINE`] of its own.
    pub fn without_crpr(mut self) -> Self {
        self.no_crpr = true;
        self
    }

    /// Number of decimals the report and the SDF file print; at least 1.
    pub fn digits(mut self, digits: u32) -> Self {
        self.digits = digits.max(1);
        self
    }

    /// The Tcl commands the run consists of: read the LEF files, read,
    /// link, constrain, read the parasitics, choose the delay calculator,
    /// search the `clear` and `preset` arcs and read an SDF file if the
    /// run has them, then report every endpoint's worst early and late
    /// path in ps and fF, or write the run's SDF file.
    pub fn command_file(&self) -> String {
        self.command_file_from(Path::new(""))
    }

    fn command_file_from(&self, base: &Path) -> String {
        let mut tcl = self.setup_tcl(base);
        if self.clock_limits {
            for flag in ["-min_pulse_width", "-min_period"] {
                tcl.push_str(&format!(
                    "report_check_types {flag} -violators -digits {}\n",
                    self.digits
                ));
            }
        } else if self.write_sdf.is_none() {
            tcl.push_str(&self.clock_report_tcl());
            tcl.push_str(&format!(
                "report_checks -path_delay min_max -format full_clock_expanded \
                 -fields {{capacitance slew input_pin net fanout}} -digits {} -no_line_splits \
                 -group_path_count {}\n",
                self.digits, 1_000_000
            ));
        }
        tcl
    }

    /// The commands a run starts with: read the LEF files, read, link,
    /// constrain, read the parasitics, choose the delay calculator, search
    /// the `clear` and `preset` arcs and read an SDF file if the run has
    /// them, then write its SDF file if it has one.
    fn setup_tcl(&self, base: &Path) -> String {
        let mut tcl = format!(
            "set top {}\nputs \"CHRONOS_DESIGN\\t$top\"\n",
            tcl_word(&self.top)
        );
        for lef in &self.lef {
            tcl.push_str(&format!(
                "read_lef {}\n",
                tcl_word(&base.join(lef).to_string_lossy())
            ));
        }
        for lib in &self.liberty {
            tcl.push_str(&format!(
                "read_liberty {}\n",
                tcl_word(&base.join(lib).to_string_lossy())
            ));
        }
        for netlist in &self.verilog {
            tcl.push_str(&format!(
                "read_verilog {}\n",
                tcl_word(&base.join(netlist).to_string_lossy())
            ));
        }
        tcl.push_str("link_design $top\n");
        if let Some(sdc) = &self.sdc {
            tcl.push_str(&format!(
                "read_sdc {}\n",
                tcl_word(&base.join(sdc).to_string_lossy())
            ));
        }
        if let Some(sdf) = &self.spef {
            tcl.push_str(&format!(
                "read_spef {}\n",
                tcl_word(&base.join(sdf).to_string_lossy())
            ));
        }
        if self.no_crpr {
            tcl.push_str(&format!(
                "set sta_crpr_enabled 0\nputs \"{CRPR_LINE}\\t$sta_crpr_enabled\"\n"
            ));
        }
        if self.preset_clear_arcs {
            tcl.push_str(&format!(
                "set sta_preset_clear_arcs_enabled 1\nputs \"{PRESET_CLEAR_ARCS_LINE}\\t$sta_preset_clear_arcs_enabled\"\n"
            ));
        }
        if let Some(sdf) = &self.sdf {
            tcl.push_str(&format!(
                "read_sdf {}\n",
                tcl_word(&base.join(sdf).to_string_lossy())
            ));
        }
        if let Some(name) = &self.delay_calculator {
            tcl.push_str(&format!(
                "set delay_calculator {}\nset_delay_calculator $delay_calculator\n\
                 puts \"{DELAY_CALCULATOR_LINE}\\t$delay_calculator\"\n",
                tcl_word(name)
            ));
        }
        if let Some(path) = &self.write_sdf {
            tcl.push_str(&format!(
                "write_sdf -digits {} {}\n",
                self.digits,
                tcl_word(&base.join(path).to_string_lossy())
            ));
            return tcl;
        }
        tcl
    }

    /// The clock table of a report run, in the units and with the digits of
    /// the report.
    fn clock_report_tcl(&self) -> String {
        let mut tcl = format!("set sta_report_default_digits {}\n", self.digits);
        tcl.push_str(
            "set_cmd_units -time ps -capacitance fF -voltage V -current mA\n\
             foreach clk [all_clocks] {\n\
             \x20 puts \"CHRONOS_CLOCK\\t[get_name $clk]\\t[get_property $clk period]\"\n\
             \x20 foreach src [get_property $clk sources] {\n\
             \x20   puts \"CHRONOS_SOURCE\\t[get_name $clk]\\t[get_full_name $src]\"\n\
             \x20 }\n\
             }\n\
             report_clock_properties\n",
        );
        tcl
    }

    /// The Tcl commands of a guidance run, which [`OpenSta::guidance`]
    /// parses: the commands of [`Self::command_file`] up to the report, in
    /// the units and the digits of a report run, then
    /// `report_check_types -violators` for the drive limits broken, for
    /// each pin the worst path through it under each analysis in the
    /// `slack_only` format, and `report_net` for each net. A
    /// `CHRONOS_CHECK_TYPES`, `CHRONOS_PIN` or `CHRONOS_NET` line precedes
    /// what each command prints, so that the text can be split again.
    pub fn guidance_command_file(&self, base: &Path, pins: &[&str], nets: &[&str]) -> String {
        let mut tcl = self.setup_tcl(base);
        tcl.push_str(&self.clock_report_tcl());
        tcl.push_str("puts \"CHRONOS_CHECK_TYPES\"\n");
        tcl.push_str("report_check_types -max_slew -max_capacitance -max_fanout -violators\n");
        for pin in pins {
            let word = tcl_word(pin);
            tcl.push_str(&format!(
                "set pin {word}\nset obj [get_ports -quiet $pin]\n\
                 if {{[llength $obj] == 0}} {{ set obj [get_pins -quiet $pin] }}\n\
                 if {{[llength $obj] == 0}} {{ error \"no port or pin named $pin\" }}\n"
            ));
            for analysis in ["min", "max"] {
                tcl.push_str(&format!("puts \"CHRONOS_PIN\\t$pin\\t{analysis}\"\n"));
                tcl.push_str(&format!(
                    "report_checks -through $obj -path_delay {analysis} -format slack_only -digits {}\n",
                    self.digits
                ));
            }
        }
        for net in nets {
            tcl.push_str(&format!(
                "set net {}\nputs \"CHRONOS_NET\\t$net\"\nreport_net -digits {} $net\n",
                tcl_word(net),
                self.digits
            ));
        }
        tcl
    }
}

/// Encodes one literal argument in a double-quoted Tcl word.
fn tcl_word(value: &str) -> String {
    let mut word = String::from("\"");
    for ch in value.chars() {
        if matches!(ch, '\\' | '"' | '$' | '[') {
            word.push('\\');
        }
        word.push(ch);
    }
    word.push('"');
    word
}

/// What one oracle run produced.
#[derive(Debug)]
pub struct OracleOutput {
    /// The parsed timing report.
    pub report: TimingReport,
    /// Diagnostic records the tool printed that begin with the word `Error`;
    /// a report from a run with errors is not to be trusted.
    pub errors: Vec<String>,
    /// Diagnostic records the tool printed that begin with the word `Warning`.
    pub warnings: Vec<String>,
}

/// Why an oracle run did not produce a report.
#[derive(Debug)]
pub enum OracleError {
    /// `OPENSTA_BIN` names a file that does not exist.
    NotFound(PathBuf),
    /// The command file could not be written or the program not started.
    Io(io::Error),
    /// The program exited with a failure status.
    Failed { status: ExitStatus, stderr: String },
    /// The report text could not be parsed.
    Parse(ParseError),
    /// A guidance report was incomplete or malformed and had diagnostics.
    GuidanceParse {
        error: ParseError,
        diagnostics: Vec<String>,
    },
}

impl fmt::Display for OracleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(path) => write!(f, "OpenSTA executable not found at {}", path.display()),
            Self::Io(error) => write!(f, "cannot run OpenSTA: {error}"),
            Self::Failed { status, stderr } => {
                write!(f, "OpenSTA failed ({status}): {}", stderr.trim())
            }
            Self::Parse(error) => write!(f, "cannot read the OpenSTA report: {error}"),
            Self::GuidanceParse { error, diagnostics } => {
                write!(f, "cannot read the OpenSTA guidance: {error}")?;
                for diagnostic in diagnostics {
                    write!(f, "\n{diagnostic}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for OracleError {}

impl From<io::Error> for OracleError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<ParseError> for OracleError {
    fn from(error: ParseError) -> Self {
        Self::Parse(error)
    }
}

/// The `sta` executable, run as a black box.
#[derive(Debug)]
pub struct OpenSta {
    bin: PathBuf,
}

impl OpenSta {
    /// Uses the executable at `bin`.
    pub fn from_path(bin: impl Into<PathBuf>) -> Self {
        Self { bin: bin.into() }
    }

    /// The executable as given.
    pub fn path(&self) -> &Path {
        &self.bin
    }

    /// Finds the executable: a nonempty `OPENSTA_BIN`, otherwise a file named
    /// `sta` on the search path. Returns `None` when neither is there.
    pub fn discover() -> Result<Option<Self>, OracleError> {
        Self::from_env(
            std::env::var_os("OPENSTA_BIN").as_deref(),
            std::env::var_os("PATH").as_deref(),
        )
    }

    /// [`Self::discover`] with the two environment variables passed in.
    pub fn from_env(
        bin: Option<&OsStr>,
        search_path: Option<&OsStr>,
    ) -> Result<Option<Self>, OracleError> {
        if let Some(bin) = bin.filter(|bin| !bin.is_empty()) {
            let bin = PathBuf::from(bin);
            if bin.is_file() {
                return Ok(Some(Self::from_path(bin)));
            }
            return Err(OracleError::NotFound(bin));
        }
        let on_path = std::env::split_paths(search_path.unwrap_or_default())
            .map(|dir| dir.join("sta"))
            .find(|candidate| candidate.is_file());
        Ok(on_path.map(Self::from_path))
    }

    /// Times the run and parses the report. Relative input and executable
    /// paths are resolved from the caller's working directory.
    pub fn report(&self, run: &StaRun) -> Result<OracleOutput, OracleError> {
        let output = self.with_command_file(run, Command::output)?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        if !output.status.success() {
            // OpenSTA reports many failures, such as an unreadable file, on
            // stdout and leaves stderr empty.
            let diagnostic = if stderr.trim().is_empty() {
                stdout.as_ref()
            } else {
                stderr.as_ref()
            };
            return Err(OracleError::Failed {
                status: output.status,
                stderr: tail(diagnostic, 2000),
            });
        }
        let (errors, warnings) = diagnostics(&stdout, &stderr);
        let report = parse_report(&stdout)?;
        Ok(OracleOutput {
            report,
            errors,
            warnings,
        })
    }

    /// Runs the guidance queries of [`StaRun::guidance_command_file`] on
    /// `run` and parses what the program prints: the worst path through
    /// each of `pins` under each analysis, the load of each of `nets`, and
    /// the drive limits broken. Relative paths resolve as for
    /// [`Self::report`].
    pub fn guidance(
        &self,
        run: &StaRun,
        pins: &[&str],
        nets: &[&str],
    ) -> Result<GuidanceOutput, OracleError> {
        let output = self.guidance_output(run, pins, nets)?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let (errors, warnings) = diagnostics(&stdout, &stderr);
        let guidance = match parse_guidance_queries(&stdout, pins, nets) {
            Ok(guidance) => guidance,
            Err(error) if errors.is_empty() && warnings.is_empty() => return Err(error.into()),
            Err(error) => {
                return Err(OracleError::GuidanceParse {
                    error,
                    diagnostics: errors.into_iter().chain(warnings).collect(),
                });
            }
        };
        Ok(GuidanceOutput {
            guidance,
            errors,
            warnings,
        })
    }

    /// [`Self::guidance`] returning the program's unparsed stdout, followed
    /// by any stderr diagnostics.
    pub fn guidance_raw(
        &self,
        run: &StaRun,
        pins: &[&str],
        nets: &[&str],
    ) -> Result<String, OracleError> {
        let output = self.guidance_output(run, pins, nets)?;
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        if !output.stderr.is_empty() {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&String::from_utf8_lossy(&output.stderr));
        }
        Ok(text)
    }

    fn guidance_output(
        &self,
        run: &StaRun,
        pins: &[&str],
        nets: &[&str],
    ) -> Result<Output, OracleError> {
        let caller_dir = std::env::current_dir()?;
        let tcl = run.guidance_command_file(&caller_dir, pins, nets);
        let output = self.with_tcl(&tcl, Command::output)?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            let diagnostic = if stderr.trim().is_empty() {
                stdout.as_ref()
            } else {
                stderr.as_ref()
            };
            return Err(OracleError::Failed {
                status: output.status,
                stderr: tail(diagnostic, 2000),
            });
        }
        Ok(output)
    }

    /// Runs a [`StaRun::clock_limits`] run and returns the program's stdout,
    /// for [`parse_clock_limits`] to read. Paths resolve as for
    /// [`Self::report`].
    pub fn clock_limits_raw(&self, run: &StaRun) -> Result<String, OracleError> {
        self.report_raw(run)
    }

    /// Runs the same command file as [`Self::report`] and returns the
    /// program's stdout as it came, for a capture. Paths resolve as for
    /// [`Self::report`].
    pub fn report_raw(&self, run: &StaRun) -> Result<String, OracleError> {
        let output = self.with_command_file(run, Command::output)?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        if !output.status.success() {
            return Err(OracleError::Failed {
                status: output.status,
                stderr: tail(&stdout, 2000),
            });
        }
        Ok(stdout.into_owned())
    }

    /// Runs the same command file as [`Self::report`] and returns the exit
    /// status of the program, which alone says whether the run succeeded.
    /// What the program prints is not captured: its stdout and stderr are
    /// this process's own, so that its text can be taken down as it came,
    /// as the captured reports were. Paths resolve as for [`Self::report`].
    pub fn run_raw(&self, run: &StaRun) -> Result<ExitStatus, OracleError> {
        self.with_command_file(run, Command::status)
    }

    /// Writes the command file of `run` into a scratch directory of this
    /// invocation, has `start` run `sta` on it from the caller's working
    /// directory, and removes the directory again once the program has
    /// exited, however it fared. Two runs of one fixture that overlap in
    /// time thereby read two command files, and neither takes the other's
    /// away.
    fn with_command_file<T>(
        &self,
        run: &StaRun,
        start: impl FnOnce(&mut Command) -> io::Result<T>,
    ) -> Result<T, OracleError> {
        let caller_dir = std::env::current_dir()?;
        self.with_tcl(&run.command_file_from(&caller_dir), start)
    }

    /// [`Self::with_command_file`] for a command file already written out,
    /// whose paths are absolute.
    fn with_tcl<T>(
        &self,
        tcl: &str,
        start: impl FnOnce(&mut Command) -> io::Result<T>,
    ) -> Result<T, OracleError> {
        let caller_dir = std::env::current_dir()?;
        let scratch = caller_dir.join(std::env::temp_dir()).join(format!(
            "chronos-harness-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        fs::create_dir_all(&scratch)?;
        let command_file = scratch.join("report.tcl");
        let done = fs::write(&command_file, tcl).and_then(|()| {
            start(
                Command::new(caller_dir.join(&self.bin))
                    .args(["-no_init", "-no_splash", "-exit"])
                    .arg(&command_file)
                    .current_dir(&caller_dir),
            )
        });
        let _ = fs::remove_dir_all(&scratch);
        Ok(done?)
    }
}

/// What one guidance run produced.
#[derive(Debug)]
pub struct GuidanceOutput {
    /// The parsed guidance.
    pub guidance: OracleGuidance,
    /// Diagnostic records the tool printed that begin with the word `Error`.
    pub errors: Vec<String>,
    /// Diagnostic records the tool printed that begin with the word `Warning`.
    pub warnings: Vec<String>,
}

/// What the oracle states about the pins and the nets it was asked about.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OracleGuidance {
    /// For each pin asked about, the worst slack of the paths through it
    /// under `Min` and under `Max` in ps; `None` where no path passes it.
    pub pins: BTreeMap<String, [Option<f64>; 2]>,
    /// For each net asked about, what `report_net` states of it.
    pub nets: BTreeMap<String, NetReport>,
    /// Each pin that breaks a drive limit.
    pub violations: Vec<Violator>,
}

/// What `report_net` states of one net.
#[derive(Debug, Clone, PartialEq)]
pub struct NetReport {
    /// The `Total capacitance` of the net in fF, pin and wire.
    pub total_capacitance_ff: f64,
    /// Its `Number of loads`.
    pub loads: u32,
}

/// A drive limit the oracle checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LimitKind {
    /// `max_transition`.
    MaxSlew,
    /// `max_capacitance`.
    MaxCapacitance,
    /// `max_fanout`.
    MaxFanout,
}

/// A pin the oracle reports as breaking a drive limit.
#[derive(Debug, Clone, PartialEq)]
pub struct Violator {
    /// The pin, as the oracle names it.
    pub pin: String,
    /// The limit.
    pub kind: LimitKind,
    /// The limit, in fF, ps or fanout loads.
    pub limit: f64,
    /// The slew, the capacitance or the fanout of the pin.
    pub value: f64,
    /// The limit less the value; negative.
    pub slack: f64,
}

const CHECK_TYPES_LINE: &str = "CHRONOS_CHECK_TYPES";
const PIN_LINE: &str = "CHRONOS_PIN\t";
const NET_LINE: &str = "CHRONOS_NET\t";

/// Parses the text of a guidance run, as [`StaRun::guidance_command_file`]
/// asks for it: a `report_check_types -violators` table, then for each
/// `CHRONOS_PIN` line the `slack_only` tables that follow until the next
/// such line, and for each `CHRONOS_NET` line what `report_net` states.
pub fn parse_guidance(text: &str) -> Result<OracleGuidance, ParseError> {
    parse_guidance_queries(text, &[], &[])
}

fn parse_guidance_queries(
    text: &str,
    pins: &[&str],
    nets: &[&str],
) -> Result<OracleGuidance, ParseError> {
    let mut guidance = OracleGuidance::default();
    let mut pin_queries = BTreeSet::new();
    let mut lines = text
        .lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line.trim_start()))
        .peekable();
    while let Some((line_number, marker)) = lines.next() {
        let section = std::iter::from_fn(|| {
            lines.next_if(|(_, line)| {
                line.trim_end() != CHECK_TYPES_LINE
                    && !line.starts_with(PIN_LINE)
                    && !line.starts_with(NET_LINE)
            })
        })
        .map(|(number, line)| (number, line.trim_end()));
        if marker.trim_end() == CHECK_TYPES_LINE {
            let mut limit = None;
            for (_, line) in section {
                match line {
                    "max slew" => limit = Some(LimitKind::MaxSlew),
                    "max capacitance" => limit = Some(LimitKind::MaxCapacitance),
                    "max fanout" => limit = Some(LimitKind::MaxFanout),
                    _ => {
                        if let Some(violator) = limit.and_then(|limit| violator(line, limit)) {
                            guidance.violations.push(violator);
                        }
                    }
                }
            }
        } else if let Some(rest) = marker.strip_prefix(PIN_LINE) {
            let Some((name, analysis)) = rest.split_once('\t').filter(|(name, _)| !name.is_empty())
            else {
                return Err(malformed(line_number, marker));
            };
            let analysis = match analysis.trim() {
                "min" => 0,
                "max" => 1,
                _ => return Err(malformed(line_number, marker)),
            };
            if let Some(slack) = pin_query(name, analysis, section)? {
                let at = guidance.pins.entry(name.to_owned()).or_insert([None; 2]);
                at[analysis] = Some(at[analysis].map_or(slack, |kept| kept.min(slack)));
            }
            pin_queries.insert((name, analysis));
        } else if let Some(name) = marker.strip_prefix(NET_LINE) {
            let name = name.trim();
            if name.is_empty() {
                return Err(malformed(line_number, marker));
            }
            guidance
                .nets
                .insert(name.to_owned(), net_query(name, section)?);
        }
    }
    for &pin in pins {
        for analysis in 0..2 {
            if !pin_queries.contains(&(pin, analysis)) {
                return Err(incomplete_pin(pin, analysis));
            }
        }
    }
    for &net in nets {
        if !guidance.nets.contains_key(net) {
            return Err(incomplete_net(net, "total capacitance and number of loads"));
        }
    }
    Ok(guidance)
}

fn pin_query<'a>(
    pin: &str,
    analysis: usize,
    lines: impl Iterator<Item = (usize, &'a str)>,
) -> Result<Option<f64>, ParseError> {
    let mut worst: Option<f64> = None;
    let mut no_path = false;
    let mut in_table = false;
    for (number, line) in lines {
        if line == "No paths found." {
            no_path = true;
        } else if line.split_whitespace().eq(["Group", "Slack"]) {
            in_table = true;
        } else if in_table
            && !line.is_empty()
            && !is_separator(line)
            && !is_diagnostic(line, "Error")
            && !is_diagnostic(line, "Warning")
        {
            let slack = line
                .rsplit_once(char::is_whitespace)
                .and_then(|(_, value)| value.parse::<f64>().ok())
                .filter(|slack| slack.is_finite())
                .ok_or_else(|| malformed(number, line))?;
            worst = Some(worst.map_or(slack, |kept| kept.min(slack)));
        }
    }
    if worst.is_none() && !no_path {
        return Err(incomplete_pin(pin, analysis));
    }
    Ok(worst)
}

fn incomplete_pin(pin: &str, analysis: usize) -> ParseError {
    ParseError::IncompleteGuidance {
        query: format!("pin {pin:?} ({})", ["min", "max"][analysis]),
        missing: "a slack or an explicit no-path result",
    }
}

fn net_query<'a>(
    name: &str,
    lines: impl Iterator<Item = (usize, &'a str)>,
) -> Result<NetReport, ParseError> {
    let mut capacitance = None;
    let mut loads = None;
    for (number, line) in lines {
        if let Some(value) = line.strip_prefix("Total capacitance:") {
            capacitance = Some(
                value
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|value| value.is_finite())
                    .ok_or_else(|| malformed(number, line))?,
            );
        } else if let Some(value) = line.strip_prefix("Number of loads:") {
            loads = Some(
                value
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| malformed(number, line))?,
            );
        }
    }
    Ok(NetReport {
        total_capacitance_ff: capacitance
            .ok_or_else(|| incomplete_net(name, "total capacitance"))?,
        loads: loads.ok_or_else(|| incomplete_net(name, "number of loads"))?,
    })
}

fn incomplete_net(name: &str, missing: &'static str) -> ParseError {
    ParseError::IncompleteGuidance {
        query: format!("net {name:?}"),
        missing,
    }
}

/// A row of a `report_check_types -violators` table: the pin, the limit,
/// the value and the slack, in that order, for the limit `kind`.
fn violator(line: &str, kind: LimitKind) -> Option<Violator> {
    let mut fields = line.split_whitespace();
    let pin = fields.next()?.to_owned();
    if pin == "Pin" {
        return None;
    }
    let mut numbers = Vec::new();
    for field in fields.by_ref() {
        match field.parse::<f64>() {
            Ok(number) => numbers.push(number),
            Err(_) => break,
        }
    }
    let (limit, value, slack) = match numbers.as_slice() {
        [limit, value, slack] => (*limit, *value, *slack),
        // OpenSTA 3.1.0 can leave the slack column blank in a violated
        // fanout row. Its limit and measured load are still present.
        [limit, value] if kind == LimitKind::MaxFanout => (*limit, *value, limit - value),
        _ => return None,
    };
    // The status decides membership: a small violation prints as `-0.0000`.
    line.contains("(VIOLATED)").then_some(Violator {
        pin,
        kind,
        limit,
        value,
        slack,
    })
}

/// A row of the program's pulse width or period violation tables.
#[derive(Debug, Clone, PartialEq)]
pub struct OracleLimit {
    /// The pin, as `instance/pin`.
    pub pin: String,
    /// `high_pulse`, `low_pulse` or `period`, as [`crate::report::LimitRow`]
    /// names them.
    pub kind: &'static str,
    /// The least width or period, in ps.
    pub required_ps: f64,
    /// The width or period found, in ps.
    pub actual_ps: f64,
    /// The slack the program prints.
    pub slack_ps: f64,
}

/// Reads the violation tables of a [`StaRun::clock_limits`] run: rows of a
/// pin, `(high)` or `(low)`, the required and the actual width and the slack,
/// and rows of a pin, the period, the minimum period and the slack. Other
/// lines are passed over.
pub fn parse_clock_limits(text: &str) -> Vec<OracleLimit> {
    text.lines()
        .filter(|line| line.trim_end().ends_with("(VIOLATED)"))
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let pin = fields.next()?.to_owned();
            let second = fields.next()?;
            let (kind, first) = match second {
                "(high)" => ("high_pulse", None),
                "(low)" => ("low_pulse", None),
                number => ("period", Some(number.parse::<f64>().ok()?)),
            };
            let mut numbers = first
                .into_iter()
                .chain(fields.filter_map(|field| field.parse::<f64>().ok()));
            let (a, b, slack_ps) = (numbers.next()?, numbers.next()?, numbers.next()?);
            let (required_ps, actual_ps) = if kind == "period" { (b, a) } else { (a, b) };
            Some(OracleLimit {
                pin,
                kind,
                required_ps,
                actual_ps,
                slack_ps,
            })
        })
        .collect()
}

/// The last `limit` characters of a text.
fn tail(text: &str, limit: usize) -> String {
    let start = text
        .char_indices()
        .nth_back(limit.saturating_sub(1))
        .map_or(0, |(i, _)| i);
    text[start..].to_string()
}

fn diagnostics(stdout: &str, stderr: &str) -> (Vec<String>, Vec<String>) {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    for (kind, _, line) in diagnostic_records(stdout).chain(diagnostic_records(stderr)) {
        match kind {
            "error" => errors.push(line.to_string()),
            _ => warnings.push(line.to_string()),
        }
    }
    (errors, warnings)
}

/// The error and warning records of one output stream of the program, each
/// as its kind and code of [`diagnostic_record`] and the trimmed line. The
/// rows of a report that start with a name of the design are not records,
/// whatever the name: those of the clock table, where a clock may be named
/// `Error` or `Error.bus`, and the `(net)` rows of a path.
pub fn diagnostic_records(text: &str) -> impl Iterator<Item = (&'static str, &str, &str)> {
    let mut clocks: Vec<Clock> = Vec::new();
    let mut in_clock_table = false;
    text.lines().filter_map(move |raw| {
        let line = raw.trim();
        if in_clock_table {
            if is_separator(line) || matches!(parse_clock_row(line, &mut clocks), Ok(true)) {
                return None;
            }
            in_clock_table = false;
        }
        if is_clock_table_header(line) {
            in_clock_table = true;
        }
        if line.ends_with(" (net)") {
            return None;
        }
        diagnostic_record(line).map(|(kind, code)| (kind, code, line))
    })
}

/// True when `line` is the header of the table `report_clock_properties`
/// prints.
fn is_clock_table_header(line: &str) -> bool {
    line.starts_with("Clock") && line.contains("Period") && line.contains("Waveform")
}

/// True when `line` begins with `kind` as a whole word, as a diagnostic
/// record of that kind does.
fn is_diagnostic(line: &str, kind: &str) -> bool {
    line.strip_prefix(kind)
        .is_some_and(|rest| rest.starts_with(|c: char| !c.is_alphanumeric() && c != '_'))
}

/// Recognizes an error or warning record in a line the program printed, and
/// returns its kind, `"error"` or `"warning"`, with its code. The code of a
/// bracketed record is the whole bracket, such as `[WARNING ODB-0176]`; a
/// record without one is its own code. The kind is a word of its own, so
/// `ErrorClk` is not a record. This reads one line by itself; use
/// [`diagnostic_records`] on the output of a run, which leaves out the
/// report rows that a name alone would make look like records.
pub fn diagnostic_record(line: &str) -> Option<(&'static str, &str)> {
    let line = line.trim();
    let (word, bracketed) = match line.strip_prefix('[') {
        Some(rest) => (rest, true),
        None => (line, false),
    };
    let kind = if is_diagnostic(word, if bracketed { "ERROR" } else { "Error" }) {
        "error"
    } else if is_diagnostic(word, if bracketed { "WARNING" } else { "Warning" }) {
        "warning"
    } else {
        return None;
    };
    let code = match line.find(']') {
        Some(end) if bracketed => &line[..=end],
        _ => line,
    };
    Some((kind, code))
}

/// Starts the line a [`StaRun::without_crpr`] run prints its
/// `sta_crpr_enabled` setting on.
pub const CRPR_LINE: &str = "CHRONOS_CRPR";

/// The marker a run prints before the name of the delay calculator it was
/// told to use.
pub const DELAY_CALCULATOR_LINE: &str = "CHRONOS_DELAY_CALCULATOR";
/// The marker a run prints before the value it set the program's
/// `sta_preset_clear_arcs_enabled` to.
pub const PRESET_CLEAR_ARCS_LINE: &str = "CHRONOS_PRESET_CLEAR_ARCS";
const DESIGN_LINE: &str = "CHRONOS_DESIGN\t";
const CLOCK_LINE: &str = "CHRONOS_CLOCK\t";
const SOURCE_LINE: &str = "CHRONOS_SOURCE\t";

/// Column names the `report_checks` header may carry before `Description`.
const COLUMNS: [&str; 5] = ["Fanout", "Cap", "Slew", "Delay", "Time"];

/// Parses the text a run printed into a timing report.
pub fn parse_report(text: &str) -> Result<TimingReport, ParseError> {
    let run = read_run(text)?;
    let mut report = TimingReport::from_paths(run.design, run.clocks, run.paths);
    if let Some(digits) = run.time_digits {
        report.time_digits = digits;
    }
    Ok(report)
}

/// Parses the clock table and every reported path before [`parse_report`]
/// reduces the path groups to one winner per endpoint and analysis. This
/// preserves each clock's arrival and required time when worst slacks tie.
pub fn parse_path_groups(text: &str) -> Result<(Vec<Clock>, Vec<PathReport>), ParseError> {
    let run = read_run(text)?;
    Ok((run.clocks, run.paths))
}

/// What a run printed, every path complete and none reduced away.
struct Run {
    design: String,
    clocks: Vec<Clock>,
    paths: Vec<PathReport>,
    time_digits: Option<u32>,
}

fn read_run(text: &str) -> Result<Run, ParseError> {
    let mut design = String::new();
    let mut clocks: Vec<Clock> = Vec::new();
    let mut in_clock_table = false;
    let mut paths: Vec<PathReport> = Vec::new();
    let mut current: Option<PathBuilder> = None;
    let mut saw_path = false;
    let mut time_digits = None;

    for (index, raw) in text.lines().enumerate() {
        let line_number = index + 1;
        let line = raw.trim();
        if in_clock_table {
            if is_separator(line)
                || parse_clock_row(line, &mut clocks).map_err(|_| malformed(line_number, line))?
            {
                continue;
            }
            in_clock_table = false;
        }
        if is_clock_table_header(line) {
            in_clock_table = true;
        } else if let Some(name) = line.strip_prefix(DESIGN_LINE) {
            design = name.trim().to_string();
        } else if let Some(rest) = line.strip_prefix(CLOCK_LINE) {
            let mut fields = rest.split('\t');
            let name = fields.next().unwrap_or_default().trim().to_string();
            match (
                name.is_empty(),
                fields.next().and_then(|f| f.trim().parse::<f64>().ok()),
            ) {
                (false, Some(period_ps)) => clocks.push(Clock {
                    name,
                    period_ps,
                    waveform_ps: Vec::new(),
                    sources: Vec::new(),
                }),
                _ => return Err(malformed(line_number, line)),
            }
        } else if let Some(rest) = line.strip_prefix(SOURCE_LINE) {
            let mut fields = rest.split('\t');
            let clock = fields.next().unwrap_or_default().trim();
            let source = fields.next().unwrap_or_default().trim().to_string();
            match clocks.iter_mut().find(|c| c.name == clock) {
                Some(clock) if !source.is_empty() => clock.sources.push(source),
                _ => return Err(malformed(line_number, line)),
            }
        } else if let Some(name) = line.strip_prefix("Startpoint:") {
            if let Some(done) = current.take() {
                paths.push(done.build(&clocks, time_digits.unwrap_or(DEFAULT_TIME_DIGITS))?);
            }
            current = Some(PathBuilder::new(before_parenthesis(name)));
            saw_path = true;
        } else if let Some(endpoint) = line.strip_prefix("Endpoint:") {
            if let Some(builder) = current.as_mut() {
                let endpoint = endpoint.trim();
                let (name, description) = endpoint.split_once(" (").unwrap_or((endpoint, ""));
                builder.endpoint = name.trim_end().to_owned();
                builder.clock = description
                    .strip_suffix(')')
                    .and_then(|text| text.split_once(" clocked by "))
                    .map_or("", |(_, clock)| clock)
                    .to_owned();
            }
        } else if let Some(group) = line.strip_prefix("Path Group:") {
            if let Some(builder) = current.as_mut() {
                builder.group = group.trim().to_owned();
            }
        } else if let Some(kind) = line.strip_prefix("Path Type:") {
            if let Some(builder) = current.as_mut() {
                builder.analysis = match kind.trim() {
                    kind if kind.starts_with("min") => Some(Analysis::Min),
                    kind if kind.starts_with("max") => Some(Analysis::Max),
                    _ => None,
                };
            }
        } else if let Some(builder) = current.as_mut() {
            if builder.absorb_borrow(line) {
                continue;
            } else if is_separator(line) {
                builder.close_block();
            } else if is_column_header(line) {
                builder.set_columns(raw);
            } else if let Some(step) =
                step(raw, &builder.layout).map_err(|_| malformed(line_number, line))?
            {
                // report_checks uses one fixed-point format for all paths.
                // Keep the trailing-zero precision before losing it in f64.
                if time_digits.is_none() && step.description == "data arrival time" {
                    time_digits = line.split_whitespace().next().map(|time| {
                        time.split_once('.')
                            .map_or(0, |(_, fraction)| fraction.len() as u32)
                    });
                }
                builder
                    .absorb(step)
                    .map_err(|_| malformed(line_number, line))?;
            }
        }
    }
    if let Some(done) = current.take() {
        paths.push(done.build(&clocks, time_digits.unwrap_or(DEFAULT_TIME_DIGITS))?);
    }
    if !saw_path || paths.is_empty() {
        return Err(ParseError::NoPaths);
    }
    Ok(Run {
        design,
        clocks,
        paths,
        time_digits,
    })
}

/// One check as a `report_checks` text states it: the least slack of the
/// paths to an endpoint under one kind of check and one analysis.
#[derive(Debug, Clone, PartialEq)]
pub struct OracleCheck {
    /// The port, or the `instance/pin` the path ends at.
    pub endpoint: String,
    /// The kind of the check, read from its term in the required time.
    pub check: CheckKind,
    /// The `Path Type` of the path.
    pub analysis: Analysis,
    /// The slack of the path in ps.
    pub slack_ps: f64,
}

/// Parses the checks of the text of a `report_checks` run: for every path,
/// the endpoint pin, the kind of its check and its analysis, and the least
/// slack over the paths of each. The kind is that of the `library ... time`
/// term of the path, or `output` for an `output external delay`. The program
/// reports the setup and the recovery check of one pin in two path groups,
/// where [`parse_report`] keeps the worse of the two alone; this keeps them
/// apart. The checks come sorted by endpoint, then by check, then by
/// analysis, as a merged report lists its rows.
///
/// # Errors
///
/// Returns the errors of [`parse_report`], an incomplete path among them,
/// and a [`ParseError::Incomplete`] for a path with no check term.
///
/// A latch path whose setup term appears only in the time borrowing
/// section has no check term in the required-time adjustments. Use
/// [`parse_report`] to read such paths.
pub fn parse_checks(text: &str) -> Result<Vec<OracleCheck>, ParseError> {
    let mut checks = BTreeMap::new();
    for path in read_run(text)?.paths {
        let check = path
            .adjustments
            .iter()
            .find_map(|adjustment| match adjustment.label.as_str() {
                "library setup time" | "library non-sequential setup time" => {
                    Some(CheckKind::Setup)
                }
                "library hold time" | "library non-sequential hold time" => Some(CheckKind::Hold),
                "library recovery time" => Some(CheckKind::Recovery),
                "library removal time" => Some(CheckKind::Removal),
                "output external delay" => Some(CheckKind::Output),
                "clock gating setup time" => Some(CheckKind::GatingSetup),
                "clock gating hold time" => Some(CheckKind::GatingHold),
                _ => None,
            })
            .ok_or(ParseError::Incomplete { what: "check term" })?;
        let slack = checks
            .entry((path.endpoint, check, path.analysis))
            .or_insert(path.slack_ps);
        *slack = slack.min(path.slack_ps);
    }
    Ok(checks
        .into_iter()
        .map(|((endpoint, check, analysis), slack_ps)| OracleCheck {
            endpoint,
            check,
            analysis,
            slack_ps,
        })
        .collect())
}

/// The `clock reconvergence pessimism` row of the capture block: what the
/// program gives back to a check between registers for the part of the
/// clock network its launch and capture paths share, with the sign of its
/// analysis.
const RECONVERGENCE: &str = "clock reconvergence pessimism";

/// The row the program prints in place of `clock uncertainty` for a margin
/// stated between the launch and the capture clock. A chronos report states
/// one term for either, so the parser reads it as `clock uncertainty`.
const INTER_CLOCK: &str = "inter-clock uncertainty";

/// The terms between the capture clock edge and the required time: the
/// `library setup time`, `library hold time`, `library recovery time` or
/// `library removal time` of a check, the external delay of an output, the
/// clock uncertainty and the clock reconvergence pessimism. A path delay
/// bound precedes the clock rows.
fn is_adjustment(description: &str) -> bool {
    (description.starts_with("library ") && description.ends_with(" time"))
        || matches!(
            description,
            "output external delay"
                | "clock gating setup time"
                | "clock gating hold time"
                | "clock uncertainty"
                | INTER_CLOCK
                | "max_delay"
                | "min_delay"
                | RECONVERGENCE
        )
}

fn malformed(line: usize, text: &str) -> ParseError {
    ParseError::Malformed {
        line,
        text: text.to_string(),
    }
}

fn before_parenthesis(text: &str) -> String {
    text.trim()
        .split_once(" (")
        .map_or(text.trim(), |(name, _)| name.trim())
        .to_string()
}

/// Reads a row of the clock table: a name followed by its period and waveform
/// edges. The row carries the resolved period, which the marker of a
/// generated clock lacks. False when the line is not such a row.
fn parse_clock_row(line: &str, clocks: &mut Vec<Clock>) -> Result<bool, ()> {
    // Use the declared name in full, including numeric names and whitespace.
    let known = clocks
        .iter_mut()
        .filter(|c| {
            line.strip_prefix(&c.name)
                .is_some_and(|rest| rest.starts_with(char::is_whitespace))
        })
        .max_by_key(|c| c.name.len());
    let Some((name, values)) = known
        .as_ref()
        .map(|c| line.split_at(c.name.len()))
        .or_else(|| line.split_once(char::is_whitespace))
    else {
        return Ok(false);
    };
    let mut numbers = Vec::new();
    for field in values.split_whitespace() {
        match field.parse::<f64>() {
            Ok(number) => numbers.push(number),
            // The fields have a fixed width, so an edge that fills its field
            // touches the next one.
            Err(_) => match touching_numbers(field) {
                Some(touching) => numbers.extend(touching),
                None => break,
            },
        }
    }
    let Some((period_ps, waveform_ps)) = numbers.split_first() else {
        // The first Startpoint line may follow the last row without a blank.
        return Ok(false);
    };
    if !period_ps.is_finite()
        || waveform_ps.len() < 2
        || waveform_ps.iter().any(|edge| !edge.is_finite())
    {
        return if known.is_some() { Err(()) } else { Ok(false) };
    }
    match known {
        Some(clock) => {
            clock.period_ps = *period_ps;
            clock.waveform_ps = waveform_ps.to_vec();
        }
        // Standalone reports may have a table without CHRONOS_CLOCK markers.
        None => clocks.push(Clock {
            name: name.to_owned(),
            period_ps: *period_ps,
            waveform_ps: waveform_ps.to_vec(),
            sources: Vec::new(),
        }),
    }
    Ok(true)
}

/// Whether a printed path reference lies on one of the waveform's edges of
/// the given polarity. The reference, period and phase are all rounded in
/// the report, and the period's rounding can accumulate across cycles.
fn on_waveform_edge(clock: &Clock, time: f64, edge: Transition, digits: u32) -> bool {
    let first = usize::from(edge == Transition::Fall);
    let rounding = 0.5 * 10.0_f64.powf(-f64::from(digits));
    clock.period_ps > 0.0
        && clock
            .waveform_ps
            .iter()
            .skip(first)
            .step_by(2)
            .any(|phase| {
                let elapsed = time - phase;
                let cycles = (elapsed / clock.period_ps).round();
                (-cycles).mul_add(clock.period_ps, elapsed).abs() <= (cycles.abs() + 2.0) * rounding
            })
}

/// The numbers in one whitespace-delimited word of the clock table. Its
/// fields have a fixed width, so an edge that fills its field touches the
/// next one. They all print the same number of decimals, which is where
/// each one ends. None when the word is not entirely numbers.
fn touching_numbers(word: &str) -> Option<Vec<f64>> {
    let decimals = trailing_decimals(word);
    let mut rest = word;
    let mut numbers = Vec::new();
    while let Some((value, len)) = take_fixed_point(rest, decimals) {
        numbers.push(value);
        rest = &rest[len..];
    }
    (rest.is_empty() && numbers.len() > 1).then_some(numbers)
}

/// The number of decimal places the last number of `text` prints with. The
/// numbers of a row all print the same number, and only the last one ends
/// cleanly when they touch.
fn trailing_decimals(text: &str) -> usize {
    text.rsplit_once('.').map_or(0, |(_, fraction)| {
        fraction.bytes().take_while(|b| b.is_ascii_digit()).count()
    })
}

/// The number at the start of `text` that prints with `decimals` places,
/// with its length in bytes.
fn take_fixed_point(text: &str, decimals: usize) -> Option<(f64, usize)> {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let integral = unsigned.bytes().take_while(|b| b.is_ascii_digit()).count();
    let point = if decimals == 0 {
        0
    } else {
        let digits = unsigned[integral..]
            .strip_prefix('.')?
            .bytes()
            .take(decimals)
            .filter(|b| b.is_ascii_digit())
            .count();
        (digits == decimals).then_some(1 + decimals)?
    };
    if integral == 0 {
        return None;
    }
    let len = text.len() - unsigned.len() + integral + point;
    Some((text[..len].parse().ok()?, len))
}

fn is_separator(line: &str) -> bool {
    line.len() >= 10 && line.chars().all(|c| c == '-')
}

fn is_column_header(line: &str) -> bool {
    let words: Vec<&str> = line.split_whitespace().collect();
    words.last() == Some(&"Description")
        && words
            .iter()
            .all(|w| COLUMNS.contains(w) || *w == "Description")
}

/// One report line with numbers in front of a description.
#[derive(Debug, PartialEq)]
struct Step {
    /// The numbers, in the order printed.
    numbers: Vec<f64>,
    /// The edge marker, when the line carries one.
    transition: Option<Transition>,
    /// The text after the numbers.
    description: String,
}

impl Step {
    /// The value printed in the named column. Short lines leave the leading
    /// columns out, so the numbers line up with the end of the header.
    fn column(&self, columns: &[&str], name: &str) -> Option<f64> {
        let position = columns.iter().position(|c| *c == name)?;
        let offset = columns.len().checked_sub(self.numbers.len())?;
        self.numbers.get(position.checked_sub(offset)?).copied()
    }
}

/// The edge OpenSTA marks before the pin name in a path row.
fn edge_marker(word: &str) -> Option<Transition> {
    match word {
        "^" => Some(Transition::Rise),
        "v" => Some(Transition::Fall),
        _ => None,
    }
}

fn step(line: &str, layout: &Layout) -> Result<Option<Step>, ()> {
    let mut fields = line.split_whitespace().peekable();
    let mut numbers = Vec::new();
    let mut consumed = 0;
    // A value that fills its fixed-width field touches the next one, so the
    // numbers of the row are then read by column instead.
    let mut touching = false;
    while let Some(word) = fields.peek().copied() {
        match word.parse::<f64>() {
            Ok(value) if value.is_finite() => numbers.push(value),
            Ok(_) => {
                // A net named `nan` or `inf` prints as `nan (net)`; any other
                // non-finite value is a malformed timing column.
                let mut after = fields.clone().skip(1);
                if after.next() == Some("(net)") && after.next().is_none() {
                    break;
                }
                return Err(());
            }
            Err(_) => {
                touching = is_number_run(word);
                break;
            }
        }
        fields.next();
        consumed += 1;
    }
    // The fanout is an integer, so one that touches the capacitance still
    // reads as a single number, one that spans the two columns.
    if layout.columns.first() == Some(&"Fanout") && !numbers.is_empty() {
        touching |= line.split_whitespace().next().is_some_and(|word| {
            let start = line.len() - line.trim_start().len();
            start < layout.ends[0] && start + word.len() > layout.ends[0]
        });
    }
    if touching {
        let block = number_block(line);
        if let Some(by_column) = column_numbers(block, layout) {
            numbers = by_column;
            consumed = block.split_whitespace().count();
        }
    }
    let mut fields = line.split_whitespace().skip(consumed).peekable();
    let marker = fields.peek().copied().and_then(edge_marker);
    let transition = match marker {
        Some(transition) if !numbers.is_empty() => {
            fields.next();
            Some(transition)
        }
        // A transition in the table's marker column after an invalid numeric
        // field still identifies a malformed timing row.
        _ if matches!(
            layout
                .transition_slot
                .and_then(|start| line.get(start..start + 3)),
            Some(" ^ " | " v ")
        ) =>
        {
            return Err(())
        }
        _ => None,
    };
    let description = fields.collect::<Vec<_>>().join(" ");
    Ok(
        (!numbers.is_empty() && !description.is_empty()).then_some(Step {
            numbers,
            transition,
            description,
        }),
    )
}

/// The numbers of a path row, each read from the column it starts in. A
/// column ends where its name in the header does, and a number longer than
/// its column pushes the following ones to the right. None when the text is
/// not such a row.
fn column_numbers(block: &str, layout: &Layout) -> Option<Vec<f64>> {
    let decimals = trailing_decimals(block);
    let mut numbers = Vec::new();
    let mut at = 0;
    let mut shift = 0;
    for (column, &end) in layout.ends.iter().enumerate() {
        let rest = &block[at..];
        let start = at + rest.len() - rest.trim_start().len();
        let end = end + shift;
        if start == block.len() {
            break;
        }
        if start < end {
            let (value, len) = if layout.columns[column] == "Fanout" {
                // The fanout is an integer, right-aligned in its column.
                let end = end.min(block.len());
                (block[start..end].parse().ok()?, end - start)
            } else {
                take_fixed_point(&block[start..], decimals)?
            };
            numbers.push(value);
            shift += (start + len).saturating_sub(end);
            at = start + len;
        }
    }
    (block[at..].trim().is_empty() && !numbers.is_empty()).then_some(numbers)
}

/// The start of `line` up to the last character that can belong to a number,
/// a digit, a decimal point or a minus sign, with the spaces in between.
fn number_block(line: &str) -> &str {
    let end = line
        .bytes()
        .take_while(|b| matches!(*b, b' ' | b'.' | b'-' | b'0'..=b'9'))
        .count();
    &line[..end]
}

/// True when every character of `word` can belong to a number.
fn is_number_run(word: &str) -> bool {
    word.bytes().all(|b| matches!(b, b'.' | b'-' | b'0'..=b'9'))
}

/// The whitespace-separated words of `text`, each with where it ends, in
/// bytes from the start of the text.
fn word_ends(text: &str) -> impl Iterator<Item = (&str, usize)> + '_ {
    let mut end = 0;
    text.split_whitespace().map(move |word| {
        let start = end + text[end..].find(word).expect("a word is part of its text");
        end = start + word.len();
        (word, end)
    })
}

#[derive(Debug, PartialEq)]
enum Block {
    Launch,
    Capture,
    Summary,
}

/// Where the columns of a path report sit. The oracle prints every number
/// right-aligned in a field of a fixed width and puts nothing between two
/// fields, so a value that fills its field touches the next one.
#[derive(Debug, PartialEq)]
struct Layout {
    /// The numeric columns, in the order the header names them.
    columns: Vec<&'static str>,
    /// For each column, where its field ends, in bytes from the start of a row.
    ends: Vec<usize>,
    /// Where the transition marker of a full row sits, in bytes from the
    /// start of a row.
    transition_slot: Option<usize>,
}

#[derive(Debug)]
struct PathBuilder {
    startpoint: String,
    endpoint: String,
    clock: String,
    group: String,
    capture_edge: Option<Transition>,
    analysis: Option<Analysis>,
    block: Block,
    layout: Layout,
    points: Vec<PathPoint>,
    capture_points: Vec<PathPoint>,
    launch_reference: Option<PathReference>,
    capture_reference: Option<PathReference>,
    adjustments: Vec<Adjustment>,
    arrival: Option<f64>,
    required: Option<f64>,
    slack: Option<f64>,
    /// At the data pin of a latch, the `max time borrow` and the `actual
    /// time borrow` of the Time Borrowing Information block.
    borrow: Option<(f64, f64)>,
}

impl PathBuilder {
    fn new(startpoint: String) -> Self {
        Self {
            startpoint,
            endpoint: String::new(),
            clock: String::new(),
            group: String::new(),
            capture_edge: None,
            analysis: None,
            block: Block::Launch,
            layout: Layout {
                columns: vec!["Slew", "Delay", "Time"],
                ends: Vec::new(),
                transition_slot: None,
            },
            points: Vec::new(),
            capture_points: Vec::new(),
            launch_reference: None,
            capture_reference: None,
            adjustments: Vec::new(),
            arrival: None,
            required: None,
            slack: None,
            borrow: None,
        }
    }

    /// A rule of dashes ends a section. The first one only underlines the
    /// column header, and the section after the arrival time starts without
    /// a rule, so only the rule that ends the required-time section counts.
    fn close_block(&mut self) {
        if self.block == Block::Capture {
            self.block = Block::Summary;
        }
    }

    fn set_columns(&mut self, header: &str) {
        self.layout.transition_slot = header.find("Description").and_then(|i| i.checked_sub(3));
        self.layout.columns.clear();
        self.layout.ends.clear();
        // A column ends where its name in the header does.
        for (word, end) in word_ends(header) {
            if let Some(column) = COLUMNS.iter().copied().find(|c| *c == word) {
                self.layout.columns.push(column);
                self.layout.ends.push(end);
            }
        }
    }

    /// A row of the Time Borrowing Information block after the summary of a
    /// path to a latch: `max time borrow` and `actual time borrow` each end
    /// in one number, unlike a row of the path. Whether the line was one.
    fn absorb_borrow(&mut self, line: &str) -> bool {
        let max = line.strip_prefix("max time borrow");
        let actual = line.strip_prefix("actual time borrow");
        let Some(value) = max.or(actual) else {
            return false;
        };
        let value = value.trim().parse().unwrap_or(0.0);
        let borrow = self.borrow.get_or_insert((0.0, 0.0));
        if max.is_some() {
            borrow.0 = value;
        } else {
            borrow.1 = value;
        }
        true
    }

    fn absorb(&mut self, step: Step) -> Result<(), ()> {
        let time = step.column(&self.layout.columns, "Time");
        let delay = step.column(&self.layout.columns, "Delay");
        let description = step.description.as_str();
        let reference = match self.block {
            Block::Launch => Some(&mut self.launch_reference),
            Block::Capture => Some(&mut self.capture_reference),
            Block::Summary => None,
        };
        let clock_edge = description
            .strip_prefix("clock ")
            .and_then(|text| text.rsplit_once(" ("))
            .and_then(|(clock, edge)| match edge {
                "rise edge)" => Some((clock, Transition::Rise)),
                "fall edge)" => Some((clock, Transition::Fall)),
                _ => None,
            });
        if let Some((clock, edge)) = clock_edge {
            if self.block == Block::Capture {
                if self.clock.is_empty() {
                    self.clock = clock.to_owned();
                }
                self.capture_edge = (self.clock == clock).then_some(edge);
            }
            if let Some(reference) = reference {
                *reference = time.map(|edge_ps| PathReference {
                    edge_ps,
                    ..Default::default()
                });
            }
        } else if description == "clock source latency"
            || description.starts_with("clock network delay")
        {
            if let (Some(Some(reference)), Some(delay)) = (reference, delay) {
                reference.latency_ps += delay;
            }
        } else if description == "input external delay" {
            if let (Some(Some(reference)), Some(delay)) = (reference, delay) {
                reference.input_delay_ps = delay;
            }
        } else if description == "data arrival time" {
            if self.block == Block::Launch {
                self.arrival = time;
                self.block = Block::Capture;
            }
        } else if description == "data required time" {
            if self.required.is_none() {
                self.required = time;
            }
        } else if description.starts_with("slack ") {
            self.slack = time;
        } else if is_adjustment(description) && self.block != Block::Summary {
            let delay = delay.ok_or(())?;
            // The program prints a clock reconvergence pessimism row on
            // every check, zero where it gives nothing back. A chronos
            // report states no term for a zero credit, as none for a zero
            // uncertainty, so a zero row is not kept.
            if !matches!(description, RECONVERGENCE | INTER_CLOCK) || delay != 0.0 {
                let label = match description {
                    INTER_CLOCK => "clock uncertainty",
                    other => other,
                };
                self.adjustments.push(Adjustment {
                    label: label.to_string(),
                    delay_ps: delay,
                    derate: None,
                });
            }
        } else if let Some(transition) = step.transition {
            let point = PathPoint {
                pin: before_parenthesis(description),
                transition,
                arrival_ps: time.ok_or(())?,
                delay_ps: delay.unwrap_or(0.0),
                // The oracle labels clock latency on a reference row.
                // Its pin rows give only the total increment, and never the
                // derate a `set_timing_derate` applied to it.
                clock_latency_ps: None,
                derate: None,
                slew_ps: step.column(&self.layout.columns, "Slew"),
                cap_ff: step.column(&self.layout.columns, "Cap"),
                fanout: step
                    .column(&self.layout.columns, "Fanout")
                    .map(|f| f.round() as u32),
            };
            match self.block {
                Block::Launch => self.points.push(point),
                Block::Capture => self.capture_points.push(point),
                Block::Summary => {}
            }
        }
        Ok(())
    }

    /// OpenSTA appends an apostrophe to an inverted clock and labels the
    /// reference row with the edge at the capture pin. Recover the clock name
    /// when the capture path shows that edge came from the opposite source edge.
    fn capture_clock(&self, clocks: &[Clock], digits: u32) -> &str {
        let (Some(base), Some(edge), Some(pin)) = (
            self.clock
                .strip_suffix('\'')
                .filter(|name| !name.is_empty()),
            self.capture_edge,
            self.capture_points.last(),
        ) else {
            return &self.clock;
        };
        if pin.transition != edge {
            return &self.clock;
        }

        // An expanded generated clock path can include its master's pins.
        // Look up each candidate's own source when the report declares it.
        let source_edge = |clock: &Clock| {
            self.capture_points
                .iter()
                .rev()
                .find(|point| clock.sources.contains(&point.pin))
                .map(|point| point.transition)
        };
        let base_clock = clocks.iter().find(|clock| clock.name == base);
        let literal = clocks.iter().find(|clock| clock.name == self.clock);
        if literal.and_then(source_edge) == Some(edge) {
            return &self.clock;
        }
        let at_reference = |clock: &Clock, polarity| {
            self.capture_reference.is_some_and(|reference| {
                on_waveform_edge(clock, reference.edge_ps, polarity, digits)
            })
        };
        let inverted = if let Some(origin) = base_clock.and_then(source_edge) {
            origin != edge
        } else if self.group != base
            || literal
                .is_some_and(|clock| clock.waveform_ps.is_empty() || at_reference(clock, edge))
        {
            false
        } else if self.capture_points.len() > 1
            && base_clock.is_none_or(|clock| clock.sources.is_empty())
        {
            // A standalone report can identify the source clock by its group.
            self.capture_points[0].transition != edge
        } else {
            // Ideal paths can omit the source pin. The reference time in
            // the base clock's group can still identify its opposite edge.
            let opposite = match edge {
                Transition::Rise => Transition::Fall,
                Transition::Fall => Transition::Rise,
            };
            base_clock
                .is_some_and(|clock| at_reference(clock, opposite) && !at_reference(clock, edge))
        };
        if inverted {
            base
        } else {
            &self.clock
        }
    }

    fn build(self, clocks: &[Clock], digits: u32) -> Result<PathReport, ParseError> {
        let clock = self.capture_clock(clocks, digits).to_owned();
        let analysis = self
            .analysis
            .ok_or(ParseError::Incomplete { what: "path type" })?;
        let arrival_ps = self.arrival.ok_or(ParseError::Incomplete {
            what: "data arrival time",
        })?;
        let required_ps = self.required.ok_or(ParseError::Incomplete {
            what: "data required time",
        })?;
        let slack_ps = self.slack.ok_or(ParseError::Incomplete { what: "slack" })?;
        // OpenSTA names a port or an instance in the header and prints the
        // actual endpoint pin at the end of the launch (data arrival) block.
        let endpoint = self
            .points
            .last()
            .map(|p| p.pin.as_str())
            .filter(|pin| {
                !pin.is_empty()
                    && (self.endpoint.is_empty()
                        || *pin == self.endpoint
                        || pin
                            .rsplit_once('/')
                            .is_some_and(|(cell, _)| cell == self.endpoint))
            })
            .ok_or(ParseError::Incomplete {
                what: "endpoint pin",
            })?
            .to_owned();
        let borrows = self
            .borrow
            .filter(|_| analysis == Analysis::Max)
            .map(|(limit_ps, borrowed_ps)| {
                vec![BorrowReport {
                    pin: endpoint.clone(),
                    borrowed_ps,
                    limit_ps,
                }]
            })
            .unwrap_or_default();
        let check =
            self.adjustments
                .iter()
                .find_map(|adjustment| match adjustment.label.as_str() {
                    "clock gating setup time" => Some(CheckKind::GatingSetup),
                    "clock gating hold time" => Some(CheckKind::GatingHold),
                    _ => None,
                });
        Ok(PathReport {
            check,
            analysis,
            startpoint: self.startpoint,
            endpoint,
            clock,
            slack_ps,
            arrival_ps,
            required_ps,
            points: self.points,
            capture_points: self.capture_points,
            launch_reference: self.launch_reference,
            capture_reference: self.capture_reference,
            adjustments: self.adjustments,
            borrows,
        })
    }
}
