//! The rc_pipeline benchmark, shared by the solver regression and the
//! ngspice decks. Source parameters are rounded to four decimal places.

use super::Transition;

/// The source fitted to a driver of `rc_pipeline` under
/// the fitted effective-capacitance model, as its `README.md` derives
/// it: the ramp's start and duration in ps and the resistance in kΩ it sits
/// behind.
#[derive(Debug, Clone, Copy)]
pub struct Fitted {
    pub start: f64,
    pub ramp: f64,
    pub rd_kohm: f64,
}

/// The cell delay and the slew at the output of each driver of an annotated
/// net of `rc_pipeline` under the effective-capacitance model with the
/// fitted ramp, in ps, as its `README.md` derives them: the tables read at
/// the delay load and at the transition load in fF, and the fitted source.
pub const FITTED: [(&str, Transition, f64, f64, f64, f64, Fitted); 5] = [
    (
        "ckbuf/Z",
        Transition::Rise,
        23.4304,
        18.9617,
        5.7174,
        9.9234,
        Fitted {
            start: 4.9104,
            ramp: 27.3765,
            rd_kohm: 0.8656,
        },
    ),
    (
        "ff1/Q",
        Transition::Rise,
        34.6485,
        20.1955,
        6.5999,
        12.8063,
        Fitted {
            start: 16.5559,
            ramp: 25.2406,
            rd_kohm: 0.8656,
        },
    ),
    (
        "ff1/Q",
        Transition::Fall,
        31.6485,
        20.1955,
        6.5999,
        12.8063,
        Fitted {
            start: 13.5559,
            ramp: 25.2406,
            rd_kohm: 0.8656,
        },
    ),
    (
        "u1/ZN",
        Transition::Rise,
        31.1692,
        17.4396,
        3.8638,
        6.8010,
        Fitted {
            start: 14.1792,
            ramp: 25.2589,
            rd_kohm: 1.1542,
        },
    ),
    (
        "u1/ZN",
        Transition::Fall,
        23.4874,
        18.2967,
        4.0480,
        8.5152,
        Fitted {
            start: 6.1673,
            ramp: 27.6823,
            rd_kohm: 0.8656,
        },
    ),
];
