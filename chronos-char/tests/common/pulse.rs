//! Stand-in pulse measurements and independent ngspice decks for the MOS fixtures.
//! The ideal sources here have their own timeline and 50% crossings.

use chronos::liberty::{Cell, Library, Table, TimingType, Variable};
use chronos::sta::Transition::{Fall, Rise};
use chronos_char::{PulseTrial, Report, Sweep};

/// Stand-in pulse response. Read the PWL itself: time beyond the more
/// extreme input threshold must exceed 7 ps for an active pulse, 3 ps
/// for an inactive pulse, and one ps longer to capture a high bit.
pub fn model(cell: &Cell, volts: f64, p: &PulseTrial, thresholds: (f64, f64)) -> [f64; 2] {
    let (state, enable) = if let Some(ff) = &cell.ff {
        (&ff.variable1, &ff.clocked_on)
    } else {
        let latch = &cell.latches[0];
        (&latch.variable1, latch.enable.as_ref().unwrap())
    };
    let high = p.clock_pwl.last().unwrap().1 == 0.0;
    let threshold = if high {
        thresholds.0.max(thresholds.1)
    } else {
        thresholds.0.min(thresholds.1)
    };
    let wave = &p.clock_pwl;
    assert!(wave.windows(2).all(|w| w[0].0 < w[1].0));
    let last = wave.len() - 1;
    let start = wave[..last]
        .iter()
        .rposition(|v| v.1 == wave[last].1)
        .unwrap();
    let crossing = |(t, v): (f64, f64), (u, w): (f64, f64)| t + (u - t) * (threshold - v) / (w - v);
    let duration = crossing(wave[last - 1], wave[last]) - crossing(wave[start], wave[start + 1]);
    let active = enable.eval(&|_| Some(high));
    let bit = p.data_pwl[2].1 == volts;
    let need = if active { 7.0 } else { 3.0 } + f64::from(bit);
    let high_output = cell
        .pin(p.output)
        .unwrap()
        .function
        .as_ref()
        .unwrap()
        .eval(&|name| Some(if name == state { bit } else { !bit }));
    let new = if high_output { volts } else { 0.0 };
    let old = volts - new;
    if duration >= need {
        [old, new]
    } else if !active && cell.ff.is_none() {
        [new, new]
    } else {
        [old, old]
    }
}

const LEADING_PS: f64 = 1100.0;

fn level(high: bool) -> f64 {
    if high {
        1.2
    } else {
        0.0
    }
}

struct Circuit {
    pin: &'static str,
    positive: bool,
    file: &'static str,
    instance: &'static str,
}

impl Circuit {
    fn clock(&self, high: bool, slew: f64, width: f64) -> String {
        let ramp = slew / 0.8;
        let active = high == self.positive;
        // Initialize with the old bit. For an active
        // pulse, return to idle before presenting the new D.
        let mut clock = format!(
            "0 {} 100p {} {}p {}",
            level(!self.positive),
            level(!self.positive),
            100.0 + ramp,
            level(self.positive)
        );
        if active {
            clock.push_str(&format!(
                " 380p {} {}p {}",
                level(self.positive),
                380.0 + ramp,
                level(!self.positive)
            ));
        }
        // Equal rising and falling slopes. Below a rail-to-rail
        // pulse, the apex is halfway between the two crossings.
        let leading = LEADING_PS;
        let base = level(!high);
        let rail = level(high);
        clock.push_str(&format!(" {}p {base}", leading - ramp / 2.0));
        if width < ramp {
            let peak = base + (rail - base) * (0.5 + width / (2.0 * ramp));
            clock.push_str(&format!(" {}p {peak}", leading + width / 2.0));
        } else {
            clock.push_str(&format!(" {}p {rail}", leading + ramp / 2.0));
            if width > ramp {
                clock.push_str(&format!(" {}p {rail}", leading + width - ramp / 2.0));
            }
        }
        clock.push_str(&format!(" {}p {base}", leading + width + ramp / 2.0));

        clock
    }

    fn data_and_probe(
        &self,
        cell: &Cell,
        high: bool,
        new_high: bool,
        slew: f64,
        sweep: &Sweep,
    ) -> (f64, f64) {
        let data_slew = sweep.slews_ps[0];
        let data_ramp = data_slew / 0.8;
        if cell.ff.is_none() && high != self.positive {
            let hold_type = if self.positive {
                TimingType::HoldFalling
            } else {
                TimingType::HoldRising
            };
            let hold = cell
                .pin("D")
                .unwrap()
                .timing
                .iter()
                .find(|a| a.timing_type == Some(hold_type))
                .unwrap();
            let held = if new_high {
                &hold.rise_constraint
            } else {
                &hold.fall_constraint
            };
            let data = LEADING_PS
                + ((slew / 0.8 + data_ramp) / 2.0).max(
                    super::constraint(held, slew, data_slew)
                        + sweep.setup_hold.limits.resolution_ps,
                );
            let arc = &cell.pin("Q").unwrap().timing[0];
            let (delay, transition) = if new_high {
                (&arc.cell_rise, &arc.rise_transition)
            } else {
                (&arc.cell_fall, &arc.fall_transition)
            };
            let load = sweep.loads_ff[0];
            let probe = data
                + (super::stage(delay, data_slew, load)
                    + super::stage(transition, data_slew, load))
                .max(data_ramp / 2.0);
            (data, probe)
        } else {
            (720.0, 1000.0)
        }
    }

    fn passes(&self, cell: &Cell, high: bool, slew: f64, width: f64, sweep: &Sweep) -> bool {
        let Self {
            pin,
            file,
            instance,
            ..
        } = self;
        let clock = self.clock(high, slew, width);
        let data_ramp = sweep.slews_ps[0] / 0.8;
        let mut passing = true;
        for new_high in [true, false] {
            let (old, new) = (level(!new_high), level(new_high));
            let (data, probe) = self.data_and_probe(cell, high, new_high, slew, sweep);
            let closed = cell.ff.is_none() && high != self.positive;
            let measurement = if closed {
                let extremum = if new_high { "MAX" } else { "MIN" };
                format!(
                    "{extremum} v(q) FROM={}p TO={probe}p",
                    data - data_ramp / 2.0
                )
            } else {
                format!("FIND v(q) AT={probe}p")
            };
            let deck = format!(
                "Independent {pin} pulse
.include models.sp
.include {file}
.temp 25
.options reltol=1e-5
Vdd v 0 1.2
Vclock ck 0 PWL({clock})
Vdata d 0 PWL(0 {old} {}p {old} {}p {new})
{instance}
Cq q 0 2f
.tran 0.1p 2300p
.meas tran probe {measurement}
.meas tran settled FIND v(q) AT=2200p
.end
",
                data - data_ramp / 2.0,
                data + data_ramp / 2.0
            );
            let log = super::ngspice::run(&deck);
            let read = |key| -> f64 {
                log.lines()
                    .filter_map(|line| line.split_once('='))
                    .find(|(name, _)| name.trim() == key)
                    .unwrap()
                    .1
                    .split_whitespace()
                    .next()
                    .unwrap()
                    .parse()
                    .unwrap()
            };
            let excursion = read("probe") - old;
            let held = if closed && new_high {
                excursion <= 0.06
            } else if closed {
                -excursion <= 0.06
            } else {
                excursion.abs() <= 0.06
            };
            passing &= held && (read("settled") - new).abs() <= 0.06;
        }
        passing
    }
}

pub fn compare(lib: &Library, report: &Report, sweep: &Sweep) {
    for cell in &lib.cells {
        let (pin, positive, file, instance) = match cell.name.as_str() {
            "DFF" => ("CK", true, "flops.sp", "X1 ck d q v 0 DFF"),
            "DFFN" => ("CK", false, "flops.sp", "X1 d ck q qn v 0 DFFN"),
            "LATH" => ("E", true, "latch.sp", "X1 ck d q v 0 LATH"),
            "LATL" => ("E", false, "latch.sp", "X1 d ck q qn v 0 LATL"),
            name => panic!("no pulse deck for {name}"),
        };
        let circuit = Circuit {
            pin,
            positive,
            file,
            instance,
        };
        let limits = &cell.pin(pin).unwrap().timing;
        assert_eq!(limits.len(), 1);
        assert_eq!(limits[0].timing_type, Some(TimingType::MinPulseWidth));
        assert_eq!(limits[0].related_pin.as_deref(), Some(pin));
        for (high, table) in [
            (true, &limits[0].rise_constraint),
            (false, &limits[0].fall_constraint),
        ] {
            let Some(Table::One {
                variable_1: Variable::RelatedPinTransition,
                table,
            }) = table
            else {
                panic!("missing 1-D pulse table")
            };
            assert_eq!(table.axis(), sweep.slews_ps);
            for (&slew, &width) in table.axis().iter().zip(table.values()) {
                let point = report
                    .pulse_widths
                    .iter()
                    .find(|p| {
                        p.cell == cell.name
                            && p.pin == pin
                            && p.clock_slew_ps == slew
                            && p.edge == if high { Rise } else { Fall }
                    })
                    .unwrap();
                assert_eq!(point.width_ps, width);
                if cell.name == "LATH" && !high && slew == 8.0 {
                    // At 40 ps capacitive feedthrough drives Q beyond the old rail.
                    // Its excursion toward the opposite rail stays within 5%.
                    assert!(circuit.passes(cell, high, slew, 40.0, sweep));
                    assert!(width <= 40.0);
                }
                let resolution = sweep.setup_hold.limits.resolution_ps;
                let passing = [width - resolution, width + resolution]
                    .map(|w| circuit.passes(cell, high, slew, w, sweep));
                eprintln!("{}/{pin} {} pulse, {slew} ps slew: {width:.4} ps, narrower/wider pass = {passing:?}", cell.name, if high { "high" } else { "low" });
                assert_eq!(passing, [false, true]);
            }
        }
    }
}
