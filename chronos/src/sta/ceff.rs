//! The effective capacitance a driver sees behind a resistive net: the load
//! the delay and the transition tables of the driver are read at under
//! [`WireModel::EffectiveCapacitance`](super::WireModel::EffectiveCapacitance),
//! [`WireModel::EffectiveCapacitanceRamp`](super::WireModel::EffectiveCapacitanceRamp)
//! and
//! [`WireModel::EffectiveCapacitanceRampWire`](super::WireModel::EffectiveCapacitanceRampWire).
//! The last two share the fit: the ramp it gives the source, and the loads it
//! reads the tables at, are the same under both, and only the wire behind the
//! driver differs.
//!
//! # Model
//!
//! A wire with resistance hides part of its capacitance from its driver: the
//! capacitance beyond the resistance charges through it, so the output of the
//! driver crosses a threshold sooner than it would into the whole net as one
//! lump. The driver is modelled as a voltage source behind a linear
//! resistance `Rd`, a Thévenin equivalent, and its net as the pi model of
//! [`PiModel`], which matches the first three moments of the admittance at
//! the root of the RC tree. This is the approach of J. Qian, S. Pullela and
//! L. Pillage, “Modeling the ‘effective capacitance’ for the RC interconnect
//! of CMOS gates”, IEEE Trans. Computer-Aided Design 13(12), 1526–1535, 1994,
//! doi:10.1109/43.331409, and of F. Dartu, N. Menezes, J. Qian and L. T.
//! Pillage, “A gate-delay model for high-speed CMOS circuits”, Proc. 31st
//! Design Automation Conference, 1994, pp. 576–580, doi:10.1145/196244.196562;
//! the idea goes back to J. K. Ousterhout, “A switch-level timing verifier for
//! digital MOS VLSI”, IEEE Trans. Computer-Aided Design 4(3), 336–349, 1985,
//! doi:10.1109/TCAD.1985.1270130. OpenSTA is used as an external reference
//! only ([`crate::sta`](super)).
//!
//! The resistance `Rd` is the same under both models. Into one capacitance
//! `C`, the 50 % delay of a step is `Rd C ln 2`. Dividing the delay table’s
//! local load slope in ps/fF by `ln 2` gives the Thévenin resistance `Rd` in
//! kΩ that reproduces it (J. Bhasker and R. Chadha, *Static Timing Analysis
//! for Nanometer Designs: A Practical Approach*, ch. 5 “Delay Calculation”,
//! Springer, 2009, doi:10.1007/978-0-387-93820-2_5). The delay table gives
//! **the load for the delay**, `Cd`: the lumped capacitance whose response
//! behind the driver crosses 50 % when the root of `Rd` and the pi does. The
//! transition table gives **the load for the transition**, `Cs`: the one
//! that takes what the root takes between the thresholds `lower` and
//! `upper` of the completed swing, as the library states them for the edge.
//! Dartu et al. give the transition its own effective capacitance: the
//! capacitance beyond the resistance stretches the tail of the response,
//! which the 50 % crossing does not see, so `Cs` can exceed the total
//! capacitance while `Cd` lies below it. A net without resistance is one
//! capacitance, and both are its total.
//!
//! ## The step source
//!
//! Under [`WireModel::EffectiveCapacitance`](super::WireModel::EffectiveCapacitance) the source is a step. Let
//! `v(t)` be the response at the root of `Rd` and the pi to a unit step.
//! Into a pi of `C1` at the root, `R` and `C2` at its far end it is
//!
//! ```text
//! v(t) = 1 + A e^(−t / τ1) + B e^(−t / τ2)
//! τ1,2 = (b ± √(b² − 4 a)) / 2,   a = Rd R C1 C2,   b = Rd (C1 + C2) + R C2
//! A = (τ1 − R C2) / (τ2 − τ1),    B = (τ2 − R C2) / (τ1 − τ2)
//! ```
//!
//! and `1 − e^(−t / (Rd C))` into one capacitance `C`. So `Cd = t50 / (Rd ln 2)`
//! and `Cs = (t_upper − t_lower) / (Rd ln((1 − lower) / (1 − upper)))`. The
//! step is the simpler of the published models: the transition the driver
//! would have into a small load is left out, and with it the fact that a
//! slowly switching driver sees more of its net than this estimates. The
//! slews of the driver enter through the tables alone.
//!
//! ## The fitted ramp
//!
//! Under [`WireModel::EffectiveCapacitanceRamp`](super::WireModel::EffectiveCapacitanceRamp) the source is a **ramp**, as
//! Dartu et al. model the driver: it starts at `t0`, rises linearly for `Tr`
//! and then holds its full swing, all behind the same `Rd`. Its two times
//! are fitted to the tables of the arc, read at the effective loads for the
//! input transition of the edge timed:
//!
//! * `Tr` is the duration whose response into `Rd` and the lumped `Cs` takes
//!   `transition(Cs) · derate` between `lower` and `upper`. A table value is
//!   the transition the library states, which a `slew_derate_from_library`
//!   other than 1 has normalized ([`SlewScale`](super::slew::SlewScale)), so
//!   the time the edge takes is the value times the derate. A step into the
//!   same lump already takes `Rd Cs ln((1 − lower) / (1 − upper))`; where the
//!   table gives no more than that, no ramp fits it and the source is a step
//!   that starts at `t0`.
//! * `t0` puts the 50 % crossing into `Rd` and the lumped `Cd` at the
//!   tabulated delay `delay(Cd)`: `t0 = delay(Cd) − t50(Rd Cd; a ramp from
//!   zero)`, since a later start moves the whole response by as much.
//!
//! So the fitted source, into its own equivalent lumped loads, crosses 50 %
//! at the tabulated delay and takes the tabulated transition. An arc with no
//! transition table, which an ideal clock may traverse, gives a step, and
//! then the loads are those of the step model.
//!
//! ## The edge at the root of the wire
//!
//! `Tr` is the ramp of the source *behind* `Rd`, not the waveform at the
//! pin of the driver: the driver's resistance and the near capacitance of the
//! pi smooth it, and the 20–80 % transition at the root is longer than
//! `0.6 Tr`. Under [`WireModel::EffectiveCapacitanceRampWire`](super::WireModel::EffectiveCapacitanceRampWire) the wire is
//! driven by the slew the model states at the driver, the transition table at
//! `Cs`, which `through` turns into a linear edge of the full swing as under
//! [`WireModel::TwoMomentRamp`](super::WireModel::TwoMomentRamp). That is
//! the transition ngspice measures at the root of the real tree within 0.6 %
//! (`ngspice_measures_the_fitted_sources_at_the_roots_of_their_trees` in
//! `chronos-harness/tests/spef_sta.rs`), it is the slew the report states at
//! the driver and the next cell reads, and a wire without resistance then
//! hands it on unchanged, as a lump does. Driven by `Tr` instead, a receiver
//! at the end of such a wire would switch faster than its own driver pin.
//! Where the fit gives a step the wire is driven the same way, by the
//! transition the table states at the loads of the step; an arc without a
//! transition table gives no slew, and only an ideal clock, which ignores
//! its wires, traverses one.
//!
//! ## A driver that is not a resistance
//!
//! Both sources share the resistance, and a resistance that reproduces the
//! load slope of the delay table need not reproduce that of the transition
//! table. Between 20 % and 80 %, a step behind a resistance takes
//! `ln 4 / ln 2 = 2` ps more transition for each ps more delay; a constant
//! current, which charges a lump along a straight line, takes
//! `0.6 / 0.5 = 1.2`. A table between the two belongs to a driver that
//! saturates for much of its swing. Far out on the load axis its transition
//! is then shorter than the step response of `Rd` already is, so the fitted
//! ramp is a step and the three models give the same loads. They also
//! understate the shielding of the delay: for a small `R C2` beside `Rd C`,
//! the root of the pi leads the lump at 50 % by about
//! `(1 − ln 2) R C2² / (C1 + C2)` behind a resistance and, once the pi has
//! settled, by the whole `R C2² / (C1 + C2)` behind a constant current. The
//! reset net of the routed SKY130 probe is such a case
//! (`chronos-harness/probes/sky130/ROUTED.md`).
//!
//! # Iteration
//!
//! `Rd` is read at the load the driver is taken to see, which is what is
//! being computed, so the effective capacitance is a fixed point. Under the
//! step source the iteration reads `Rd` at the total capacitance first. Each
//! round computes a candidate load from the step response and reads `Rd` at
//! that candidate. For a fixed input slew, the load slope of an interpolated
//! table is piecewise constant. If the candidate gives the same `Rd`, the
//! same step response gives the candidate again, so both the delay and
//! transition loads come from a fixed point. Any change in `Rd` can move the
//! load across an axis point, so the next round uses the new resistance. A
//! table linear in load settles after one step response and two slope reads.
//!
//! Under the fitted ramp the source depends on both loads, so both are the
//! fixed point. Each round reads the tables at the loads, fits the source,
//! finds the response of the pi to it and, behind the same source, the
//! lumped capacitance whose 50 % crossing is that of the response and the
//! one whose transition is. The inversion compares the load-dependent
//! excess over the unloaded ramp's transition, evaluated from the step
//! response integrals ([`Response::transition_excess`]). Once both loads
//! repeat within [`LOAD_TOLERANCE_FF`], the next round fits a source at the
//! candidate and checks that its response reproduces both loads to the same
//! tolerance. This confirmation is included in the nine rounds on the clock
//! net of `rc_pipeline`. A change of table segment can invalidate a
//! candidate or keep the loads oscillating until [`SolveError::NoConvergence`].
//!
//! The solver tries at most [`MAX_ROUNDS`] rounds, with the delay load held
//! between zero and the total capacitance.
//!
//! # Failure policy
//!
//! When the model gives no effective load, STA uses the **total capacitance**
//! it computed from the wire and pin loads. That load gives the driver
//! slew, which passes unchanged through the Elmore wire under
//! [`WireModel::EffectiveCapacitance`](super::WireModel::EffectiveCapacitance) and
//! [`WireModel::EffectiveCapacitanceRamp`](super::WireModel::EffectiveCapacitanceRamp), and drives the two-moment ramp
//! wire under [`WireModel::EffectiveCapacitanceRampWire`](super::WireModel::EffectiveCapacitanceRampWire). STA uses the
//! total load for a lumped net, for every [`SolveError`] of the fitted
//! solve, and for the step source when `Rd` is not a positive finite number,
//! a delay table that does not rise with its load or has no load axis; when
//! a crossing or slope is not finite, or the load-dependent change is too
//! small to resolve; when [`MAX_ROUNDS`] pass without
//! convergence; and when the physical output slew at the effective
//! transition load is negative or non-finite. If the slew at total load is
//! also unusable, the analysis returns
//! [`StaError::InvalidTransition`](super::StaError::InvalidTransition) for
//! the arc. An ideal clock's cell delay annotation reads the transition
//! table when the arc states one, to fit the ramp, and needs only the delay
//! table otherwise. A completed analysis states the total capacitance of
//! every net ([`TimingResult::loads`](super::TimingResult::loads)) and does
//! not tell a fallback apart from a converged load;
//! [`driver_loads`](super::driver_loads()) does, for one arc.

use crate::spef::PiModel;

const LN_2: f64 = std::f64::consts::LN_2;

/// The most rounds of the iteration behind the effective capacitance.
pub(super) const MAX_ROUNDS: usize = 32;

/// How far in fF the two loads of a round of the fitted solve may lie from
/// those its source was fitted at for the solve to have settled.
pub(super) const LOAD_TOLERANCE_FF: f64 = 1e-9;

/// The loads in fF the delay table and the transition table of a driver are
/// read at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Loads {
    /// The load of the delay table: the effective capacitance for the delay.
    pub delay_ff: f64,
    /// The load of the transition table: the effective capacitance for the
    /// transition.
    pub slew_ff: f64,
}

impl Loads {
    /// Both tables at the total capacitance `total_ff`.
    pub(super) fn lumped(total_ff: f64) -> Self {
        Self {
            delay_ff: total_ff,
            slew_ff: total_ff,
        }
    }
}

/// The source behind the driver resistance `rd_kohm` in kΩ: a ramp from zero
/// to the full swing that starts at `start_ps` and completes it `ramp_ps`
/// later. A ramp of no duration is a step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Source {
    /// When the ramp starts, in ps.
    pub start_ps: f64,
    /// How long the ramp takes, in ps; zero for a step.
    pub ramp_ps: f64,
    /// The driver resistance in kΩ.
    pub rd_kohm: f64,
}

/// A fitted source and the loads its tables are read at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Fit {
    /// The source, fitted at `loads`.
    pub source: Source,
    /// The loads.
    pub loads: Loads,
}

/// Why the source gives no load. The STA caller times the net at its
/// total capacitance, as the failure policy of the module states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SolveError {
    /// The driver resistance is not a positive finite number.
    Resistance,
    /// The response to the source has a crossing or a transition that is not
    /// a finite time, or a tabulated delay or transition is unusable.
    Response,
    /// The load-dependent part of a ramp response is too small to resolve.
    UnresolvedLoad,
    /// [`MAX_ROUNDS`] passed without the loads settling.
    NoConvergence,
}

/// The delay and transition tables of an arc and the driver resistance its
/// delay table gives, each at the input transition of the edge timed, as a
/// function of the load in fF: the delay in ps, the transition in ps as the
/// library states it, and the resistance in kΩ. `transition` is `None` for
/// an arc that states no transition table: its source is then a step.
pub(super) struct Tables<'a> {
    /// The delay table.
    pub delay: &'a dyn Fn(f64) -> f64,
    /// The transition table, if the arc states one.
    pub transition: Option<&'a dyn Fn(f64) -> f64>,
    pub resistance: &'a dyn Fn(f64) -> f64,
}

/// The step source behind a driver with the net `pi`, between the thresholds
/// `levels` of the library as fractions of the completed swing, and the
/// loads the driver is read at: the effective capacitances, with
/// `resistance` the calibrated driver resistance in kΩ at a load in fF. The
/// loads do not depend on when the step is, so it is stated to start at
/// zero. A lumped net needs no solve. A failed solve returns its error.
pub(super) fn try_stepped(
    pi: &PiModel,
    levels: (f64, f64),
    resistance: impl Fn(f64) -> f64,
) -> Result<Option<Fit>, SolveError> {
    if pi.far_ff == 0.0 || pi.ohms == 0.0 {
        return Ok(None);
    }
    let total = pi.total_ff();
    let mut rd = resistance(total);
    for _ in 0..MAX_ROUNDS {
        if !(rd.is_finite() && rd > 0.0) {
            return Err(SolveError::Resistance);
        }
        let step = Response::step(Circuit::of(rd, pi).ok_or(SolveError::Response)?);
        let crossing = step.crossing(0.5).ok_or(SolveError::Response)?;
        let delay_ff = (crossing / (rd * LN_2)).clamp(0.0, total);
        let next_rd = resistance(delay_ff);
        // The same resistance reproduces this load and the same response.
        if next_rd != rd {
            rd = next_rd;
            continue;
        }
        let transition = step.transition(levels).ok_or(SolveError::Response)?;
        let slew_ff = transition / (rd * ((1.0 - levels.0) / (1.0 - levels.1)).ln());
        if !(slew_ff.is_finite() && slew_ff >= 0.0) {
            return Err(SolveError::Response);
        }
        return Ok(Some(Fit {
            source: Source {
                start_ps: 0.0,
                ramp_ps: 0.0,
                rd_kohm: rd,
            },
            loads: Loads { delay_ff, slew_ff },
        }));
    }
    Err(SolveError::NoConvergence)
}

/// The fitted source and the loads behind it, between the thresholds
/// `levels` of the library as fractions of the completed swing and with its
/// `derate`. A lumped net needs no fit. A failed solve returns its error.
pub(super) fn try_fitted(
    pi: &PiModel,
    levels: (f64, f64),
    derate: f64,
    tables: &Tables<'_>,
) -> Result<Option<Fit>, SolveError> {
    try_fitted_in(pi, levels, derate, tables, &mut 0)
}

/// [`try_fitted`] counting its rounds in `rounds`.
fn try_fitted_in(
    pi: &PiModel,
    levels: (f64, f64),
    derate: f64,
    tables: &Tables<'_>,
    rounds: &mut usize,
) -> Result<Option<Fit>, SolveError> {
    if pi.far_ff == 0.0 || pi.ohms == 0.0 {
        return Ok(None);
    }
    let mut loads = Loads::lumped(pi.total_ff());
    let mut confirming = false;
    for round in 1..=MAX_ROUNDS {
        *rounds = round;
        let source = fit_source(loads, levels, derate, tables)?;
        let next = response_loads(pi, source, levels)?;
        let settled = (next.delay_ff - loads.delay_ff).abs() <= LOAD_TOLERANCE_FF
            && (next.slew_ff - loads.slew_ff).abs() <= LOAD_TOLERANCE_FF;
        // Refit at the candidate before accepting it. Even a sub-tolerance
        // change can cross a table breakpoint and change the resistance.
        if confirming && settled {
            return Ok(Some(Fit { source, loads }));
        }
        confirming = settled;
        loads = next;
    }
    Err(SolveError::NoConvergence)
}

/// The source behind the tabulated driver resistance at `loads`: its
/// duration is the shortest one whose response into the lumped transition
/// load takes the tabulated transition there, and its start puts the 50 %
/// crossing into the lumped delay load at the tabulated delay. A tabulated
/// transition no longer than the step response gives a step.
fn fit_source(
    loads: Loads,
    levels: (f64, f64),
    derate: f64,
    tables: &Tables<'_>,
) -> Result<Source, SolveError> {
    let rd_kohm = (tables.resistance)(loads.delay_ff);
    if !(rd_kohm.is_finite() && rd_kohm > 0.0) {
        return Err(SolveError::Resistance);
    }
    let lump = |load: f64| Circuit::lump(rd_kohm, load);
    let ramp = match tables.transition {
        None => 0.0,
        Some(transition) => {
            let stated = transition(loads.slew_ff);
            let target = stated * derate;
            if stated < 0.0 || !target.is_finite() {
                return Err(SolveError::Response);
            }
            let step = Response::step(lump(loads.slew_ff))
                .transition(levels)
                .ok_or(SolveError::Response)?;
            if step >= target {
                0.0
            } else {
                let circuit = lump(loads.slew_ff);
                let transition = |ramp: f64| {
                    Response::ramp(circuit, ramp)
                        .transition(levels)
                        .is_some_and(|taken| taken >= target)
                };
                // No ramp takes less than (upper − lower) of its duration
                // between the two thresholds, so start beyond that.
                let (mut low, mut high) = (0.0, target / (levels.1 - levels.0));
                while !transition(high) {
                    low = high;
                    high *= 2.0;
                    if !high.is_finite() {
                        return Err(SolveError::Response);
                    }
                }
                bisect(low, high, transition)
            }
        }
    };
    let crossing = Response::ramp(lump(loads.delay_ff), ramp)
        .crossing(0.5)
        .ok_or(SolveError::Response)?;
    let start_ps = (tables.delay)(loads.delay_ff) - crossing;
    (start_ps.is_finite())
        .then_some(Source {
            start_ps,
            ramp_ps: ramp,
            rd_kohm,
        })
        .ok_or(SolveError::Response)
}

/// The loads behind `source`: the lumped capacitances which, behind the
/// same source and resistance, cross 50 % where the root of the pi does and
/// take the time the root takes between `levels`.
fn response_loads(pi: &PiModel, source: Source, levels: (f64, f64)) -> Result<Loads, SolveError> {
    let circuit = Circuit::of(source.rd_kohm, pi).ok_or(SolveError::Response)?;
    // A common start time cancels from both inversions.
    let root = Response::ramp(circuit, source.ramp_ps);
    let crossing = root.crossing(0.5).ok_or(SolveError::Response)?;
    let excess = root.transition_excess(levels).ok_or(SolveError::Response)?;
    if source.ramp_ps > 0.0 && (excess < f64::MIN_POSITIVE || crossing <= 0.5 * source.ramp_ps) {
        // A passive load with nonzero capacitance and a finite resistance
        // delays and broadens a ramp. An unresolved difference cannot
        // distinguish a nonzero load from an unloaded ramp.
        return Err(SolveError::UnresolvedLoad);
    }
    let lump = |load| Response::ramp(Circuit::lump(source.rd_kohm, load), source.ramp_ps);
    Ok(Loads {
        delay_ff: invert_load(|load| lump(load).crossing(0.5), crossing)?.clamp(0.0, pi.total_ff()),
        slew_ff: invert_load(|load| lump(load).transition_excess(levels), excess)?,
    })
}

/// The smallest non-negative load at which `of` reaches `target`, where
/// `of` is non-decreasing and gives no time where its response has no
/// crossing.
fn invert_load(mut of: impl FnMut(f64) -> Option<f64>, target: f64) -> Result<f64, SolveError> {
    let mut reached = |load: f64| of(load).is_some_and(|time| time >= target);
    if reached(0.0) {
        return Ok(0.0);
    }
    let (mut low, mut high) = (0.0, 1.0);
    while !reached(high) {
        if !high.is_finite() {
            return Err(SolveError::Response);
        }
        low = high;
        high *= 2.0;
    }
    Ok(bisect(low, high, &mut reached))
}

/// The smallest point of `[low, high]` at which `reached` holds, to the last
/// bit: `reached` holds at `high` and not at `low`.
fn bisect(mut low: f64, mut high: f64, mut reached: impl FnMut(f64) -> bool) -> f64 {
    for _ in 0..200 {
        let mid = 0.5 * (low + high);
        if mid == low || mid == high {
            break;
        }
        if reached(mid) {
            high = mid;
        } else {
            low = mid;
        }
    }
    0.5 * (low + high)
}

/// The step response at the root of a driver `rd` in kΩ and of a load with
/// the resistances in ps per fF and the capacitances in fF, and its
/// integral, from which the response to a ramp follows. The step response is
/// monotone.
#[derive(Debug, Clone, Copy)]
enum Circuit {
    /// Into a capacitance at the far end of a resistance alone, with no
    /// capacitance at the root: the root jumps to `1 − rest` at the step.
    /// One capacitance `C` behind `Rd` is the case `rest = 1`.
    Section { tau: f64, rest: f64 },
    /// Into a pi, as two exponentials.
    Poles {
        slow: f64,
        fast: f64,
        a: f64,
        b: f64,
    },
}

impl Circuit {
    /// One capacitance `far_ff` behind `rd`.
    fn lump(rd: f64, far_ff: f64) -> Self {
        Self::Section {
            tau: rd * far_ff,
            rest: 1.0,
        }
    }

    /// The root of `rd` and `pi`, or `None` where its constants are not
    /// finite.
    fn of(rd: f64, pi: &PiModel) -> Option<Self> {
        let r = pi.ohms / 1e3;
        if pi.near_ff == 0.0 {
            let driver = rd + r;
            return Some(Self::Section {
                tau: driver * pi.far_ff,
                rest: rd / driver,
            });
        }
        let (c1, c2) = (pi.near_ff, pi.far_ff);
        let a = rd * r * c1 * c2;
        let b = rd * (c1 + c2) + r * c2;
        let slow = 0.5 * (b + (b * b - 4.0 * a).max(0.0).sqrt());
        let fast = a / slow;
        let (near, far) = (slow - r * c2, fast - r * c2);
        let step = Self::Poles {
            slow,
            fast,
            a: near / (fast - slow),
            b: far / (slow - fast),
        };
        [slow, fast, near, far]
            .iter()
            .all(|value| value.is_finite())
            .then_some(step)
    }

    /// The slowest time constant of the response, in ps.
    fn scale(&self) -> f64 {
        match *self {
            Self::Section { tau, .. } => tau,
            Self::Poles { slow, .. } => slow,
        }
    }

    /// The response to a step at time zero: zero up to the step.
    fn step(&self, t: f64) -> f64 {
        if t <= 0.0 {
            return 0.0;
        }
        match *self {
            Self::Section { tau, rest } => 1.0 - rest * (-t / tau).exp(),
            Self::Poles { slow, fast, a, b } => 1.0 + a * (-t / slow).exp() + b * (-t / fast).exp(),
        }
    }

    /// Integral of the uncompleted part of the step between two crossings.
    fn tail_area(self, lower: f64, upper: f64) -> f64 {
        let area = |tau: f64| {
            if tau == 0.0 {
                0.0
            } else {
                tau * (-lower / tau).exp() * -((lower - upper) / tau).exp_m1()
            }
        };
        match self {
            Self::Section { tau, rest } => rest * area(tau),
            Self::Poles { slow, fast, a, b } => -a * area(slow) - b * area(fast),
        }
    }

    /// The integral of the step response from zero to `t`.
    fn integral(&self, t: f64) -> f64 {
        if t <= 0.0 {
            return 0.0;
        }
        // 1 − e^(−x) = −exp_m1(−x), exact for a small x.
        match self {
            Self::Section { tau, rest } => t + rest * tau * (-t / tau).exp_m1(),
            Self::Poles { slow, fast, a, b } => {
                t - a * slow * (-t / slow).exp_m1() - b * fast * (-t / fast).exp_m1()
            }
        }
    }
}

/// `e^(−u / tau) − e^(−(u − ramp) / tau)`, the change in the stored charge
/// of a time constant `tau` between the ends of a ramp of `ramp`, exactly
/// for a short ramp and without overflow for a long one.
fn decay(u: f64, ramp: f64, tau: f64) -> f64 {
    if tau == 0.0 {
        return 0.0;
    }
    let x = ramp / tau;
    if x <= 1.0 {
        -(-u / tau).exp() * x.exp_m1()
    } else {
        (-u / tau).exp() - (-(u - ramp) / tau).exp()
    }
}

/// The response at the root of a `circuit` to a [`Source`]: a ramp that
/// starts at zero and takes `ramp`, a ramp of no duration being a step.
/// The response is monotone.
#[derive(Debug, Clone, Copy)]
struct Response {
    circuit: Circuit,
    ramp: f64,
}

impl Response {
    /// The response to a step at time zero.
    fn step(circuit: Circuit) -> Self {
        Self { circuit, ramp: 0.0 }
    }

    /// The response to a source that takes `ramp`, relative to its start.
    fn ramp(circuit: Circuit, ramp: f64) -> Self {
        Self { circuit, ramp }
    }

    fn at(&self, since: f64) -> f64 {
        if self.ramp <= 0.0 {
            return self.circuit.step(since);
        }
        // The ramp is the step response integrated and divided by its duration, over the part of it that has passed.
        if since <= 0.0 {
            0.0
        } else if since < self.ramp {
            self.circuit.integral(since) / self.ramp
        } else {
            match self.circuit {
                Circuit::Section { tau, rest } => {
                    1.0 + rest * tau * decay(since, self.ramp, tau) / self.ramp
                }
                Circuit::Poles { slow, fast, a, b } => {
                    1.0 - (a * slow * decay(since, self.ramp, slow)
                        + b * fast * decay(since, self.ramp, fast))
                        / self.ramp
                }
            }
        }
    }

    /// The first time the response reaches `level` of the swing, or `None`
    /// when that is not a finite time.
    fn crossing(&self, level: f64) -> Option<f64> {
        if let Circuit::Section { tau, rest } = self.circuit {
            if tau == 0.0 {
                return Some(level * self.ramp);
            }
            // A step into a bare section can jump past the level.
            if self.ramp == 0.0 && rest <= 1.0 - level {
                return Some(0.0);
            }
        }
        // The response is monotone and tends to one: bracket the crossing
        // from the slow time constant and the ramp, then bisect it to the
        // last bit.
        let (mut low, mut high) = (0.0, self.ramp.max(self.circuit.scale()));
        for _ in 0..1100 {
            if !high.is_finite() {
                return None;
            }
            if self.at(high) >= level {
                return Some(bisect(low, high, |t| self.at(t) >= level));
            }
            low = high;
            high *= 2.0;
        }
        None
    }

    /// The time the response takes between `levels`, or `None` where either
    /// crossing is not a finite time.
    fn transition(&self, levels: (f64, f64)) -> Option<f64> {
        Some(self.crossing(levels.1)? - self.crossing(levels.0)?)
    }

    /// Transition time in excess of the unloaded ramp's. This can be much
    /// smaller than either crossing time. With `I` the integral of the step
    /// response, `Tr * v(t) = I(t) - I(t - Tr)`. Between crossings `l` and
    /// `u`, the excess is the integral of `1 - step(t)` on `[l, u]` plus
    /// the integral of `step(t)` on `[l - Tr, u - Tr]`. These areas add.
    fn transition_excess(&self, levels: (f64, f64)) -> Option<f64> {
        if self.ramp == 0.0 {
            return self.transition(levels);
        }
        let lower = self.crossing(levels.0)?;
        let upper = self.crossing(levels.1)?;
        let after_ramp =
            self.circuit.integral(upper - self.ramp) - self.circuit.integral(lower - self.ramp);
        let excess = self.circuit.tail_area(lower, upper) + after_ramp;
        excess.is_finite().then_some(excess)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The thresholds of the fixture library, between 20 % and 80 % of the
    /// completed swing.
    const LEVELS: (f64, f64) = (0.2, 0.8);

    #[track_caller]
    fn near(actual: f64, expected: f64, tolerance: f64, what: &str) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{what}: {actual} is not {expected}"
        );
    }

    /// The loads of [`try_stepped`], or `None` where the driver reads the
    /// total capacitance.
    fn stepped(pi: &PiModel, levels: (f64, f64), resistance: impl Fn(f64) -> f64) -> Option<Loads> {
        try_stepped(pi, levels, resistance)
            .ok()
            .flatten()
            .map(|fit| fit.loads)
    }

    /// The loads of the pi `c1`, `ohms`, `c2` behind a constant `rd` in kΩ.
    fn behind(rd: f64, c1: f64, ohms: f64, c2: f64) -> Loads {
        stepped(
            &PiModel {
                near_ff: c1,
                ohms,
                far_ff: c2,
            },
            LEVELS,
            |_| rd,
        )
        .unwrap()
    }

    /// The step response of the same circuit from the state-space form of
    /// the two node equations, solved as a second-order equation in `v0`
    /// with its initial slope: a route independent of the partial fractions
    /// of [`Circuit`]. Returns the time the response first reaches `level`.
    fn reference(rd: f64, c1: f64, ohms: f64, c2: f64, level: f64) -> f64 {
        let r = ohms / 1e3;
        // C1 v0' = (1 − v0) / Rd + (v1 − v0) / R and C2 v1' = (v0 − v1) / R.
        let a = rd * r * c1 * c2;
        let b = rd * (c1 + c2) + r * c2;
        let root = (b * b - 4.0 * a).sqrt();
        let (p1, p2) = ((-b + root) / (2.0 * a), (-b - root) / (2.0 * a));
        // v0(0) = 0 and v0'(0) = 1 / (Rd C1).
        let slope = 1.0 / (rd * c1);
        let k1 = (slope - p2 * (0.0 - 1.0)) / (p1 - p2);
        let k2 = 0.0 - 1.0 - k1;
        let v = |t: f64| 1.0 + k1 * (p1 * t).exp() + k2 * (p2 * t).exp();
        let (mut lo, mut hi) = (0.0, 1.0);
        while v(hi) < level {
            hi *= 2.0;
        }
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            if v(mid) < level {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    }

    #[test]
    fn a_linear_driver_into_one_pi_load_matches_the_closed_form() {
        // Rd = 0.8 kΩ into 1 fF, 1 kΩ and 4 fF: the root crosses 20 % at
        // 0.197949 ps, 50 % at 0.917079 ps and 80 % at 6.943386 ps, so the
        // effective capacitance is 1.65383151 fF for the delay and
        // 6.08225518 fF for the transition, within 1e-9 fF.
        let loads = behind(0.8, 1.0, 1000.0, 4.0);
        near(loads.delay_ff, 1.653_831_510_5, 1e-9, "the delay");
        near(loads.slew_ff, 6.082_255_176_2, 1e-9, "the transition");
        let t = |level| reference(0.8, 1.0, 1000.0, 4.0, level);
        near(
            loads.delay_ff,
            t(0.5) / (0.8 * LN_2),
            1e-9,
            "the state-space form",
        );
        near(
            loads.slew_ff,
            (t(0.8) - t(0.2)) / (0.8 * 4.0_f64.ln()),
            1e-9,
            "the state-space form",
        );

        // Rd = 0.5 kΩ into 2 fF, 1 kΩ and 6 fF: 2.60714261 fF and
        // 8.51322853 fF, the latter above the 8 fF of the net.
        let loads = behind(0.5, 2.0, 1000.0, 6.0);
        near(loads.delay_ff, 2.607_142_613_8, 1e-9, "the delay");
        near(loads.slew_ff, 8.513_228_532_5, 1e-9, "the transition");

        // Rd = 1 kΩ into 3 fF, 1 kΩ and 3 fF: 4.58618484 fF and
        // 6.74098820 fF.
        let loads = behind(1.0, 3.0, 1000.0, 3.0);
        near(loads.delay_ff, 4.586_184_843_6, 1e-9, "the delay");
        near(loads.slew_ff, 6.740_988_200_7, 1e-9, "the transition");
        let t = |level| reference(1.0, 3.0, 1000.0, 3.0, level);
        near(loads.delay_ff, t(0.5) / LN_2, 1e-9, "the state-space form");
    }

    #[test]
    fn the_transition_is_taken_between_the_thresholds_asked_for() {
        // The same circuit between 10 % and 90 %: a longer transition, so a
        // larger effective capacitance for it, while the delay keeps its own.
        let pi = PiModel {
            near_ff: 1.0,
            ohms: 1000.0,
            far_ff: 4.0,
        };
        let loads = stepped(&pi, (0.1, 0.9), |_| 0.8).unwrap();
        let t = |level| reference(0.8, 1.0, 1000.0, 4.0, level);
        near(loads.delay_ff, 1.653_831_510_5, 1e-9, "the delay");
        near(
            loads.slew_ff,
            (t(0.9) - t(0.1)) / (0.8 * 9.0_f64.ln()),
            1e-9,
            "the transition",
        );
        assert!(loads.slew_ff > 6.082_255_176_2);
    }

    #[test]
    fn a_section_without_a_root_capacitance_crosses_as_its_divider_does() {
        // Rd = 0.8 kΩ, no capacitance at the root, 0.5 kΩ and 5 fF at the far
        // end. The root jumps to 0.5 / 1.3 = 38 % of the swing at the step,
        // then rises with the time constant 1.3 kΩ · 5 fF = 6.5 ps: it
        // crosses 20 % at once, 50 % after 6.5 · ln(0.6154 / 0.5) =
        // 1.349656 ps and 80 % after 6.5 · ln(0.6154 / 0.2) = 7.305546 ps.
        // So 2.43392729 fF for the delay and 6.58729653 fF for the
        // transition, within 1e-9 fF.
        let loads = behind(0.8, 0.0, 500.0, 5.0);
        near(loads.delay_ff, 2.433_927_290_1, 1e-9, "the delay");
        near(loads.slew_ff, 6.587_296_530_5, 1e-9, "the transition");
        // With a driver resistance no greater than the wire resistance, the jump clears 50 %.
        let loads = behind(0.5, 0.0, 500.0, 5.0);
        assert_eq!(loads.delay_ff, 0.0);
    }

    #[test]
    fn a_net_without_resistance_or_far_capacitance_needs_no_solve() {
        use std::cell::Cell;
        for pi in [
            PiModel {
                near_ff: 7.5,
                ohms: 0.0,
                far_ff: 0.0,
            },
            PiModel {
                near_ff: 3.0,
                ohms: 0.0,
                far_ff: 4.5,
            },
            PiModel {
                near_ff: 7.5,
                ohms: 1000.0,
                far_ff: 0.0,
            },
        ] {
            // The tables are not read: there is nothing to iterate.
            let reads = Cell::new(0);
            let loads = stepped(&pi, LEVELS, |_| {
                reads.set(reads.get() + 1);
                0.6
            });
            assert_eq!(loads, None, "{pi:?}");
            assert_eq!(reads.get(), 0, "{pi:?}");

            // So it is under the fitted source, with both tables unread.
            let reads = Cell::new(0);
            let table = |_: f64| {
                reads.set(reads.get() + 1);
                1.0
            };
            let fit = try_fitted(
                &pi,
                LEVELS,
                1.0,
                &Tables {
                    delay: &table,
                    transition: Some(&table),
                    resistance: &table,
                },
            )
            .unwrap();
            assert_eq!(fit, None, "{pi:?}");
            assert_eq!(reads.get(), 0, "{pi:?}");
        }
    }

    #[test]
    fn a_table_linear_in_its_load_needs_two_slope_reads() {
        use std::cell::Cell;
        let pi = PiModel {
            near_ff: 1.0,
            ohms: 1000.0,
            far_ff: 4.0,
        };
        let reads = Cell::new(0);
        let loads = stepped(&pi, LEVELS, |_| {
            reads.set(reads.get() + 1);
            0.8
        })
        .unwrap();
        assert_eq!(reads.get(), 2);
        // Read at the total, 5 fF, then at the effective capacitance of the
        // response to that read, 1.6538 fF, where the same slope gives the
        // same answer.
        let expected = behind(0.8, 1.0, 1000.0, 4.0);
        near(loads.delay_ff, expected.delay_ff, 1e-9, "the delay");
        near(loads.slew_ff, expected.slew_ff, 1e-9, "the transition");
    }

    #[test]
    fn a_table_whose_slope_jumps_with_the_load_is_followed_to_its_fixed_point() {
        // Above 3 fF the driver resistance is 0.2 kΩ and the step sees
        // less than 3 fF. Below 3 fF the resistance is 2 kΩ and the step
        // sees more than 3 fF, so successive reads alternate forever.
        let pi = PiModel {
            near_ff: 1.0,
            ohms: 1000.0,
            far_ff: 4.0,
        };
        let low_rd_load = behind(0.2, 1.0, 1000.0, 4.0).delay_ff;
        let high_rd_load = behind(2.0, 1.0, 1000.0, 4.0).delay_ff;
        assert!(
            low_rd_load < 3.0 && high_rd_load > 3.0,
            "{low_rd_load} and {high_rd_load}"
        );
        assert_eq!(
            stepped(&pi, LEVELS, |at| if at > 3.0 { 0.2 } else { 2.0 }),
            None,
            "the iteration does not converge and the net is timed at its total"
        );
        // A kink that does hold a fixed point is followed: below 3 fF the
        // driver resistance is 0.8 kΩ, which sees 1.6538 fF, below 3 fF.
        let loads = stepped(&pi, LEVELS, |at| if at > 3.0 { 0.2 } else { 0.8 }).unwrap();
        assert_eq!(loads, behind(0.8, 1.0, 1000.0, 4.0));
    }

    #[test]
    fn a_driver_without_a_sensible_resistance_has_no_effective_loads() {
        let pi = PiModel {
            near_ff: 1.0,
            ohms: 1000.0,
            far_ff: 4.0,
        };
        for rd in [0.0, -0.6, f64::NAN, f64::INFINITY, 1e200] {
            assert_eq!(stepped(&pi, LEVELS, |_| rd), None, "Rd = {rd}");
        }
    }

    /// The pi model of the clock net `ck` of `rc_pipeline` from the table
    /// of its `README.md`: 0.8252 fF, 1.1756 kΩ and 6.6748 fF.
    fn clock_net() -> PiModel {
        PiModel {
            near_ff: 0.8252,
            ohms: 1175.6,
            far_ff: 6.6748,
        }
    }

    /// The tables of the fixture library at an input transition of 20 ps,
    /// those of the clock buffer of `rc_pipeline`: the delay
    /// `14 + 0.30 s + 0.6 c` ps and the transition `10 + 0.20 s + 0.5 c` ps,
    /// and the resistance `0.6 / ln 2` kΩ their load slope gives.
    fn clock_tables() -> (
        impl Fn(f64) -> f64,
        impl Fn(f64) -> f64,
        impl Fn(f64) -> f64,
    ) {
        (
            |c: f64| 20.0 + 0.6 * c,
            |c: f64| 14.0 + 0.5 * c,
            |_: f64| 0.6 / LN_2,
        )
    }

    /// The response into the lumped `load` behind the source `source`.
    fn into_lump(source: Source, load: f64) -> Response {
        Response::ramp(Circuit::lump(source.rd_kohm, load), source.ramp_ps)
    }

    #[test]
    fn the_fitted_source_reproduces_its_tables_on_its_loads() {
        // The clock buffer of `rc_pipeline` behind its net. Its resistance is
        // 0.6 / ln 2 = 0.8656 kΩ, and the fitted source is a ramp of
        // 27.3765 ps from 4.9104 ps: the driver sees 5.7173 fF for its delay
        // and 9.9234 fF, more than the 7.5 fF of the net, for its transition.
        let pi = clock_net();
        let (delay, transition, slope) = clock_tables();
        let tables = Tables {
            delay: &delay,
            transition: Some(&transition),
            resistance: &slope,
        };
        let mut rounds = 0;
        let fit = try_fitted_in(&pi, LEVELS, 1.0, &tables, &mut rounds)
            .unwrap()
            .unwrap();
        // Well within the budget of MAX_ROUNDS.
        assert_eq!(rounds, 9, "the rounds of the solve");
        near(fit.source.rd_kohm, 0.6 / LN_2, 1e-12, "the resistance");
        near(fit.source.ramp_ps, 27.3765, 1e-4, "the ramp");
        near(fit.source.start_ps, 4.9104, 1e-4, "the start");
        near(fit.loads.delay_ff, 5.7173, 1e-4, "the delay load");
        near(fit.loads.slew_ff, 9.9234, 1e-4, "the transition load");

        // Into its own lumped loads the source crosses 50 % at the tabulated
        // delay and takes the tabulated transition, within 1e-9 ps and fF.
        let into_delay = into_lump(fit.source, fit.loads.delay_ff);
        near(
            fit.source.start_ps + into_delay.crossing(0.5).unwrap(),
            delay(fit.loads.delay_ff),
            1e-9,
            "the delay",
        );
        let into_slew = into_lump(fit.source, fit.loads.slew_ff);
        near(
            into_slew.transition(LEVELS).unwrap(),
            transition(fit.loads.slew_ff),
            1e-9,
            "the transition",
        );
        // The ramp is nonzero: the start precedes the 50 % crossing of the
        // ramp itself, and the source completes its swing after it.
        assert!(fit.source.ramp_ps > 20.0 && fit.source.ramp_ps < 30.0);
        assert!(fit.source.start_ps > 0.0 && fit.source.start_ps < delay(fit.loads.delay_ff));

        // The coupled solve has settled: the response of the net to the
        // source gives the same loads again, within LOAD_TOLERANCE_FF.
        let again = response_loads(&pi, fit.source, LEVELS).unwrap();
        near(
            again.delay_ff,
            fit.loads.delay_ff,
            LOAD_TOLERANCE_FF,
            "the delay load",
        );
        near(
            again.slew_ff,
            fit.loads.slew_ff,
            LOAD_TOLERANCE_FF,
            "the transition load",
        );
        // And it is a fixed point of a fresh solve.
        let fresh = try_fitted(&pi, LEVELS, 1.0, &tables).unwrap().unwrap();
        assert_eq!(fresh, fit, "the solve is deterministic");

        // Not what a step sees: the step source loads the delay with 1.3341
        // fF and the transition with 9.2709 fF.
        let step = stepped(&pi, LEVELS, |_: f64| 0.6 / LN_2).unwrap();
        near(step.delay_ff, 1.3341, 1e-4, "the step's delay load");
        assert!(fit.loads.delay_ff > 4.0 * step.delay_ff);
        assert_ne!(fit.loads.slew_ff, step.slew_ff);
    }

    #[test]
    fn the_fit_follows_the_thresholds_of_the_edge_and_the_derate() {
        // A falling edge whose voltage thresholds are 30 % and 90 %, so that
        // it has completed 10 % and 70 % of its swing at them, from a library
        // that states a derate of 0.8 and a transition of `40 + 0.5 c` ps:
        // the source takes the tabulated transition times the derate between
        // those two levels, a shorter ramp than the 20–80 % edge without a
        // derate gets from the same table.
        let pi = clock_net();
        let (delay, _, resistance) = clock_tables();
        let transition = |c: f64| 40.0 + 0.5 * c;
        let tables = Tables {
            delay: &delay,
            transition: Some(&transition),
            resistance: &resistance,
        };
        let levels = (0.1, 0.7);
        let fit = try_fitted(&pi, levels, 0.8, &tables).unwrap().unwrap();
        let into_slew = into_lump(fit.source, fit.loads.slew_ff);
        near(
            into_slew.transition(levels).unwrap(),
            0.8 * transition(fit.loads.slew_ff),
            1e-9,
            "the transition",
        );
        let plain = try_fitted(&pi, LEVELS, 1.0, &tables).unwrap().unwrap();
        assert!(fit.source.ramp_ps < plain.source.ramp_ps, "a shorter ramp");
        assert_ne!(fit.loads, plain.loads);
    }

    #[test]
    fn a_tabulated_transition_a_step_already_takes_leaves_a_step() {
        // Into 4 fF the step response of 0.8656 kΩ takes 4.1877 ps between
        // 20 % and 80 %. A transition table that gives less, whatever the
        // load, can be matched by no ramp: the source is a step that starts
        // at the tabulated delay less the step's own crossing, and the
        // loads are those of the step model.
        let pi = clock_net();
        let delay = |c: f64| 20.0 + 0.6 * c;
        let transition = |_: f64| 3.0;
        let resistance = |_: f64| 0.6 / LN_2;
        let tables = Tables {
            delay: &delay,
            transition: Some(&transition),
            resistance: &resistance,
        };
        let fit = try_fitted(&pi, LEVELS, 1.0, &tables).unwrap().unwrap();
        assert_eq!(fit.source.ramp_ps, 0.0);
        let step = stepped(&pi, LEVELS, |_: f64| 0.6 / LN_2).unwrap();
        near(
            fit.loads.delay_ff,
            step.delay_ff,
            LOAD_TOLERANCE_FF,
            "the delay load",
        );
        near(
            fit.loads.slew_ff,
            step.slew_ff,
            LOAD_TOLERANCE_FF,
            "the transition load",
        );
        near(
            fit.source.start_ps,
            delay(step.delay_ff) - 0.6 / LN_2 * step.delay_ff * LN_2,
            1e-9,
            "the start",
        );
        // With no transition table at all, as for an ideal clock's arc.
        let tables = Tables {
            delay: &delay,
            transition: None,
            resistance: &resistance,
        };
        let fit = try_fitted(&pi, LEVELS, 1.0, &tables).unwrap().unwrap();
        assert_eq!(fit.source.ramp_ps, 0.0);
        near(
            fit.loads.delay_ff,
            step.delay_ff,
            LOAD_TOLERANCE_FF,
            "the delay load",
        );
        near(
            fit.loads.slew_ff,
            step.slew_ff,
            LOAD_TOLERANCE_FF,
            "the transition load",
        );
    }

    #[test]
    fn a_driver_near_a_constant_current_gets_a_step_and_less_shielding() {
        // The falling arc `_1876_/RESET_B` to `_1876_/Q` of the routed SKY130
        // probe: the pi of its reset net, and its two tables as the straight
        // lines their last load segment extrapolates to at an input
        // transition of 150 ps.
        let pi = PiModel {
            near_ff: 216.766419,
            ohms: 182.250126,
            far_ff: 675.820946,
        };
        let (delay_slope, slew_slope) = (3.434152337, 4.587771329);
        let delay = |c: f64| 262.784691 + delay_slope * c;
        let transition = |c: f64| 9.117248 + slew_slope * c;
        let resistance = |_: f64| delay_slope / LN_2;
        let total = pi.total_ff();
        // The table grows by 1.34 ps of transition per ps of delay, nearer
        // the 1.2 of a constant current than the 2 of a resistance, so `Rd`
        // alone already takes longer than the table states.
        let lump = Circuit::lump(resistance(total), total);
        near(transition(total), 4104.104, 1e-3, "the tabulated slew");
        near(
            Response::step(lump).transition(LEVELS).unwrap(),
            6130.562,
            1e-3,
            "the step",
        );

        // So the fit converges to a step, at the loads of the step model.
        let tables = Tables {
            delay: &delay,
            transition: Some(&transition),
            resistance: &resistance,
        };
        let fit = try_fitted(&pi, LEVELS, 1.0, &tables).unwrap().unwrap();
        assert_eq!(fit.source.ramp_ps, 0.0);
        let step = stepped(&pi, LEVELS, resistance).unwrap();
        for loads in [fit.loads, step] {
            near(loads.delay_ff, 883.7286, 1e-3, "the delay load");
            near(loads.slew_ff, 911.5358, 1e-3, "the transition load");
        }
        let cut = delay(total) - delay(fit.loads.delay_ff);
        near(cut, 30.422, 1e-2, "the delay the shielding takes off");

        // A constant current into the same pi, which charges its lump to
        // 50 % in `delay_slope` ps/fF: `v(t) ∝ t + k (1 − e^(−t / τ))`, with
        // `k = R C2² / C` and `τ = R C1 C2 / C`. It takes off three times as
        // much.
        let r = pi.ohms / 1e3;
        let k = r * pi.far_ff * pi.far_ff / total;
        let tau = r * pi.near_ff * pi.far_ff / total;
        let lumped = delay_slope * total;
        let crossing = bisect(0.0, lumped, |t| t + k * (1.0 - (-t / tau).exp()) >= lumped);
        near(lumped - crossing, 93.257, 1e-2, "the constant current");
    }

    #[test]
    fn a_strong_driver_resolves_the_small_broadening_of_its_ramp() {
        let tables = Tables {
            delay: &|c| 20.0 + 0.01 * LN_2 * c,
            transition: Some(&|c| 14.0 + 0.5 * c),
            resistance: &|_| 0.01,
        };
        // Independently solve the crossings l and u on the ramp from
        // I(l) = 0.2 Tr and I(u) = 0.8 Tr. Match u - l on the lump and
        // the pi to the table. At both 85 and 110 decimal digits this
        // gives the following loads for a 10 Ω driver on the two wires.
        for (ohms, load, slew) in [
            (10.0, 13.727548, 20.863774),
            (1175.6, 629.782774, 328.891387),
        ] {
            let pi = PiModel {
                ohms,
                ..clock_net()
            };
            let fit = try_fitted(&pi, LEVELS, 1.0, &tables).unwrap().unwrap();
            near(fit.loads.slew_ff, load, 1e-6, "the transition load");
            near(14.0 + 0.5 * fit.loads.slew_ff, slew, 1e-6, "the slew");
        }
    }

    #[test]
    fn an_unresolvable_transition_returns_a_typed_error() {
        // At 0.1 Ω even the exponential tail at the lower crossing
        // underflows. Inverting it as zero would discard the entire load.
        let pi = PiModel {
            ohms: 0.1,
            ..clock_net()
        };
        let tables = Tables {
            delay: &|c| 20.0 + 0.0001 * LN_2 * c,
            transition: Some(&|c| 14.0 + 0.5 * c),
            resistance: &|_| 0.0001,
        };
        assert_eq!(
            try_fitted(&pi, LEVELS, 1.0, &tables),
            Err(SolveError::UnresolvedLoad)
        );
    }

    #[test]
    fn the_transition_excess_agrees_with_resolvable_crossing_differences() {
        let circuit = Circuit::lump(1.0, 4.0);
        // Both thresholds after the ramp, straddling its end, and both on it.
        for ramp in [1.0, 4.0, 32.0] {
            let response = Response::ramp(circuit, ramp);
            let unloaded = (LEVELS.1 - LEVELS.0) * ramp;
            near(
                response.transition_excess(LEVELS).unwrap(),
                response.transition(LEVELS).unwrap() - unloaded,
                1e-12,
                "the transition excess",
            );
        }
    }

    #[test]
    fn a_final_refit_on_a_flat_delay_segment_returns_a_resistance_error() {
        let knee = 4.3655547206;
        let pi = clock_net();
        let tables = Tables {
            delay: &|c| 20.0 + 0.6 * c.max(knee),
            transition: Some(&|_| 14.0),
            resistance: &|c| if c > knee { 0.6 / LN_2 } else { 0.0 },
        };
        assert_eq!(
            try_fitted(&pi, LEVELS, 1.0, &tables),
            Err(SolveError::Resistance)
        );
    }

    #[test]
    fn a_long_rc_net_gets_a_finite_fit() {
        // A net of 50 kΩ and 50 fF: the capacitance beyond the resistance
        // charges through 2500 ps, a tail far beyond any ramp of these
        // tables. The solve still ends in finite loads.
        let pi = PiModel {
            near_ff: 0.1,
            ohms: 50_000.0,
            far_ff: 50.0,
        };
        let (delay, transition, slope) = clock_tables();
        let tables = Tables {
            delay: &delay,
            transition: Some(&transition),
            resistance: &slope,
        };
        let fit = try_fitted(&pi, LEVELS, 1.0, &tables).unwrap().unwrap();
        assert!(fit.loads.delay_ff.is_finite() && (0.0..=50.1).contains(&fit.loads.delay_ff));
        assert!(fit.loads.slew_ff.is_finite() && fit.loads.slew_ff >= 0.0);
        assert!(fit.source.ramp_ps.is_finite());
        let into_slew = into_lump(fit.source, fit.loads.slew_ff);
        near(
            into_slew.transition(LEVELS).unwrap(),
            transition(fit.loads.slew_ff),
            1e-9,
            "the transition",
        );
    }

    #[test]
    fn a_load_beyond_the_table_axis_is_extrapolated_or_refused() {
        // The tables of the fixture library reach 20 fF. A 50 fF net, 20 fF
        // of them at its root, loads the driver beyond that axis, where the
        // table extrapolates its last segment: the fit converges at finite
        // loads.
        let pi = PiModel {
            near_ff: 20.0,
            ohms: 1000.0,
            far_ff: 30.0,
        };
        let (delay, transition, slope) = clock_tables();
        let tables = Tables {
            delay: &delay,
            transition: Some(&transition),
            resistance: &slope,
        };
        let fit = try_fitted(&pi, LEVELS, 1.0, &tables).unwrap().unwrap();
        assert!(fit.loads.delay_ff > 20.0, "{}", fit.loads.delay_ff);
        assert!(fit.source.ramp_ps.is_finite() && fit.source.start_ps.is_finite());

        // A delay table that falls with its load beyond the axis has a
        // negative slope there and the solver reports a resistance error.
        let falling = |c: f64| {
            if c <= 20.0 {
                20.0 + 0.6 * c
            } else {
                32.0 - 0.1 * (c - 20.0)
            }
        };
        let resistance = |c: f64| if c <= 20.0 { 0.6 / LN_2 } else { -0.1 / LN_2 };
        let tables = Tables {
            delay: &falling,
            transition: Some(&transition),
            resistance: &resistance,
        };
        assert_eq!(
            try_fitted(&pi, LEVELS, 1.0, &tables),
            Err(SolveError::Resistance)
        );
    }

    #[test]
    fn a_solve_that_does_not_settle_returns_a_typed_error() {
        // The delay slope below 3 fF drives the load above that breakpoint;
        // the slope above it drives it back below. A bounded solve must stop.
        let pi = PiModel {
            near_ff: 1.0,
            ohms: 1000.0,
            far_ff: 4.0,
        };
        let tables = Tables {
            delay: &|c| 20.0 + LN_2 * (2.0 * c.min(3.0) + 0.2 * (c - 3.0).max(0.0)),
            transition: Some(&|_| 0.1),
            resistance: &|c| if c <= 3.0 { 2.0 } else { 0.2 },
        };
        let mut rounds = 0;
        assert_eq!(
            try_fitted_in(&pi, LEVELS, 1.0, &tables, &mut rounds),
            Err(SolveError::NoConvergence)
        );
        assert_eq!(rounds, MAX_ROUNDS);
    }

    #[test]
    fn a_driver_without_a_sensible_resistance_is_refused_by_the_fitted_solve() {
        let pi = clock_net();
        let (delay, transition, _) = clock_tables();
        for rd in [0.0, -0.6, f64::NAN, f64::INFINITY] {
            let resistance = move |_: f64| rd;
            let tables = Tables {
                delay: &delay,
                transition: Some(&transition),
                resistance: &resistance,
            };
            assert_eq!(
                try_fitted(&pi, LEVELS, 1.0, &tables),
                Err(SolveError::Resistance),
                "Rd = {rd}"
            );
        }
        // A finite resistance too large for its circuit to be computed gives
        // no finite response: the other typed error, and the same fallback.
        let resistance = |_: f64| 1e200;
        let tables = Tables {
            delay: &delay,
            transition: Some(&transition),
            resistance: &resistance,
        };
        assert_eq!(
            try_fitted(&pi, LEVELS, 1.0, &tables),
            Err(SolveError::Response)
        );
    }

    #[test]
    fn the_response_to_a_ramp_tends_to_the_step_and_the_ramp_itself() {
        // Into one capacitance behind 0.8 kΩ, a very short ramp acts as the
        // step and a very long one is the ramp itself, delayed by Rd C.
        let circuit = Circuit::lump(0.8, 5.0);
        let step = Response::step(circuit);
        let short = Response::ramp(circuit, 1e-9);
        for t in [0.1, 1.0, 4.0, 20.0] {
            near(short.at(t), step.at(t), 1e-9, "the short ramp");
        }
        near(
            step.crossing(0.5).unwrap(),
            4.0 * LN_2,
            1e-9,
            "the step's crossing",
        );
        let long = Response::ramp(circuit, 400.0);
        near(
            long.crossing(0.5).unwrap(),
            200.0 + 4.0,
            0.01,
            "the long ramp's crossing",
        );
        near(
            long.transition(LEVELS).unwrap(),
            240.0,
            0.05,
            "the long ramp's transition",
        );
        // A step into no capacitance crosses at once, and a ramp into no
        // capacitance is the ramp itself.
        let bare = Circuit::lump(0.8, 0.0);
        near(
            Response::step(bare).crossing(0.5).unwrap(),
            0.0,
            1e-60,
            "no capacitance",
        );
        near(
            Response::ramp(bare, 10.0).crossing(0.5).unwrap(),
            5.0,
            1e-9,
            "no capacitance",
        );
    }
}
