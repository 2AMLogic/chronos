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

/// The cell delay and the slew at the output of each driver of an annotated
/// net of `rc_pipeline` under the fitted effective-capacitance model whose
/// wire is timed by the ramp model, in ps: the tables read at the delay load
/// and at the transition load in fF, and the fitted source. The fit is the
/// one of `FITTED` at the input transition the analysis gives each driver,
/// which the ramp-driven wires change from `ff1` on; the clock buffer reads
/// the port, and its falling edge fits the same source as its rising one,
/// the tables of the buffer being the same for both.
pub const WIRED: [(&str, Transition, f64, f64, f64, f64, Fitted); 5] = [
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
        35.0069,
        20.3966,
        6.6579,
        12.7769,
        Fitted {
            start: 16.5645,
            ramp: 25.8284,
            rd_kohm: 0.8656,
        },
    ),
    (
        "ff1/Q",
        Transition::Fall,
        32.0069,
        20.3966,
        6.6579,
        12.7769,
        Fitted {
            start: 13.5645,
            ramp: 25.8284,
            rd_kohm: 0.8656,
        },
    ),
    (
        "u1/ZN",
        Transition::Rise,
        31.8926,
        17.8353,
        3.8980,
        6.8965,
        Fitted {
            start: 14.5199,
            ramp: 25.9368,
            rd_kohm: 1.1542,
        },
    ),
    (
        "u1/ZN",
        Transition::Fall,
        24.0285,
        18.6965,
        4.0799,
        8.6189,
        Fitted {
            start: 6.3353,
            ramp: 28.3704,
            rd_kohm: 0.8656,
        },
    ),
];

/// The delay and the slew at each receiver of an annotated net of
/// `rc_pipeline` under the model of `WIRED`, in ps: the driver and its edge,
/// the receiver, the slew at the driver and the two-moment response of the
/// wire to the linear edge of that slew, the delay and the slew at the
/// receiver. A falling edge is the mirror image of a rising one behind the
/// same source, so the rows of one driver with one slew repeat.
pub const WIRED_WIRES: [(&str, Transition, &str, f64, f64, f64); 10] = [
    (
        "ckbuf/Z",
        Transition::Rise,
        "ff1/CK",
        18.9617,
        6.0097,
        20.0408,
    ),
    (
        "ckbuf/Z",
        Transition::Rise,
        "ff2/CK",
        18.9617,
        9.2213,
        21.0124,
    ),
    (
        "ckbuf/Z",
        Transition::Fall,
        "ff1/CK",
        18.9617,
        6.0097,
        20.0408,
    ),
    (
        "ckbuf/Z",
        Transition::Fall,
        "ff2/CK",
        18.9617,
        9.2213,
        21.0124,
    ),
    ("ff1/Q", Transition::Rise, "u1/A", 20.3966, 7.3702, 21.9354),
    ("ff1/Q", Transition::Rise, "tap", 20.3966, 10.9938, 23.2469),
    ("ff1/Q", Transition::Fall, "u1/A", 20.3966, 7.3702, 21.9354),
    ("ff1/Q", Transition::Fall, "tap", 20.3966, 10.9938, 23.2469),
    ("u1/ZN", Transition::Rise, "ff2/D", 17.8353, 7.2379, 18.9821),
    ("u1/ZN", Transition::Fall, "ff2/D", 18.6965, 7.2659, 19.7723),
];
