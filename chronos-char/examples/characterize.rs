//! Write a one-corner library on stdout and the runs behind its constraint
//! table points on stderr. The SPICE files are
//! trusted inputs.

use chronos_char::{characterize_with_report, Corner, Ngspice, SetupHold, Sweep};
use std::{env, fs};

fn axis(list: &str) -> Result<Vec<f64>, std::num::ParseFloatError> {
    list.split(',').map(str::parse).collect()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [skeleton, volts, degrees, slews, loads, sources @ ..] = &args[..] else {
        return Err("expected SKELETON.lib VOLTS TEMP_C SLEWS_PS LOADS_FF FILE.sp ...".into());
    };
    if sources.is_empty() {
        return Err("supply SPICE model and subcircuit definitions".into());
    }
    let sweep = Sweep {
        corner: Corner {
            voltage: volts.parse()?,
            temperature: degrees.parse()?,
        },
        slews_ps: &axis(slews)?,
        loads_ff: &axis(loads)?,
        setup_hold: SetupHold::DEFAULT,
    };
    let mut source = String::new();
    for path in sources {
        if path.contains(['"', '\n', '\r']) {
            return Err(format!("invalid SPICE include path {path:?}").into());
        }
        source.push_str(&format!(".include \"{path}\"\n"));
    }
    let (text, report) = characterize_with_report(
        &fs::read_to_string(skeleton)?,
        &sweep,
        &Ngspice::new(&source),
    )?;
    print!("{text}");
    for search in &report.searches {
        eprintln!(
            "{}/{}/{} {}: {:.4} ps in {} runs",
            search.cell, search.pin, search.check, search.edge, search.margin_ps, search.runs
        );
    }
    for pulse in &report.pulse_widths {
        eprintln!(
            "{}/{} {} pulse at {} ps slew: {:.4} ps in {} runs",
            pulse.cell, pulse.pin, pulse.edge, pulse.clock_slew_ps, pulse.width_ps, pulse.runs
        );
    }
    Ok(())
}
