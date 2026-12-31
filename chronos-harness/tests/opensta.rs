//! The OpenSTA adapter: the parser over captured and hand-written report text,
//! the Tcl command file, and the live run (skipped when `sta` is absent).

use chronos_harness::compare::{compare, Tolerance};
use chronos_harness::fixtures;
use chronos_harness::opensta::{parse_report, OpenSta, OracleError, ParseError, StaRun};
use chronos_harness::report::{
    Adjustment, Analysis, PathPoint, PathReport, TimingReport, Transition,
};
use std::path::{Path, PathBuf};

fn captured(name: &str) -> String {
    std::fs::read_to_string(data_dir().join(format!("{name}.txt")))
        .unwrap_or_else(|e| panic!("read {name}.txt: {e}"))
}

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/opensta")
}

fn path<'a>(r: &'a TimingReport, endpoint: &str, analysis: Analysis) -> &'a PathReport {
    r.paths
        .iter()
        .find(|p| p.endpoint == endpoint && p.analysis == analysis)
        .unwrap_or_else(|| panic!("no {analysis} path to {endpoint}"))
}

fn point<'a>(p: &'a PathReport, pin: &str) -> &'a PathPoint {
    p.points
        .iter()
        .find(|q| q.pin == pin)
        .unwrap_or_else(|| panic!("no point {pin}"))
}

fn near(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() <= 5e-5
}

fn pins(points: &[PathPoint]) -> Vec<&str> {
    points.iter().map(|p| p.pin.as_str()).collect()
}

/// Where the columns of a path row end, in bytes from the start of the row.
const COLUMN_ENDS: [usize; 5] = [6, 16, 26, 36, 46];

/// A path row as the oracle prints it: every field has a fixed width and no
/// separator separates it from the next, so a value that fills its field
/// touches the next one. The fanout is an integer, the rest print `digits`
/// decimals, and `numbers` fill the last columns.
fn path_row(numbers: &[f64], digits: usize, description: &str) -> String {
    let absent = COLUMN_ENDS.len() - numbers.len();
    let mut row = " ".repeat(absent.checked_sub(1).map_or(0, |i| COLUMN_ENDS[i]));
    for (index, value) in numbers.iter().enumerate() {
        let column = absent + index;
        let width = COLUMN_ENDS[column] - column.checked_sub(1).map_or(0, |i| COLUMN_ENDS[i]);
        let text = if column == 0 {
            format!("{value:.0}")
        } else {
            format!("{value:.prec$}", prec = digits)
        };
        row.push_str(&format!("{text:>width$}"));
    }
    row.push_str(description);
    row
}

/// A row of the clock table as the oracle prints it: the period, then the
/// edges, each in a field of a fixed width.
fn clock_row(name: &str, period: f64, edges: &[f64], digits: usize) -> String {
    let mut row = format!(
        "{name:<20}{:>10}  ",
        format!("{period:.prec$}", prec = digits)
    );
    for edge in edges {
        row.push_str(&format!("{:>10}", format!("{edge:.prec$}", prec = digits)));
    }
    row
}

/// The numbers a path row of `line` prints, with the text that follows
/// them. None when the numbers do not end in the Time column.
fn path_numbers(line: &str) -> Option<(Vec<f64>, &str)> {
    let mut rest = line;
    let mut numbers = Vec::new();
    while let Some(word) = rest.split_whitespace().next() {
        let Ok(value) = word.parse::<f64>() else {
            break;
        };
        numbers.push(value);
        rest = &rest.trim_start()[word.len()..];
    }
    (!numbers.is_empty() && line.len() - rest.len() == COLUMN_ENDS[4]).then_some((numbers, rest))
}

/// The report with every number of its path rows printed with `digits`
/// decimals.
fn with_digits(text: &str, digits: usize) -> String {
    let mut out = String::new();
    for line in text.lines() {
        match path_numbers(line) {
            Some((numbers, rest)) => out.push_str(&path_row(&numbers, digits, rest)),
            None => out.push_str(line),
        }
        out.push('\n');
    }
    out
}

/// The captured report as a 20 ns clock has the oracle print it: the
/// capture edge moves to 20000 ps and takes the required time with it.
fn twenty_ns(text: &str) -> String {
    text.replacen(
        "CHRONOS_CLOCK\tvclk\t100.000000",
        "CHRONOS_CLOCK\tvclk\t20000.000000",
        1,
    )
    .replacen(
        &clock_row("vclk", 100.0, &[0.0, 50.0], 4),
        &clock_row("vclk", 20000.0, &[0.0, 10000.0], 4),
        1,
    )
    .replacen(
        &path_row(&[0.0, 100.0, 100.0], 4, "   clock vclk (rise edge)"),
        &path_row(&[0.0, 20000.0, 20000.0], 4, "   clock vclk (rise edge)"),
        1,
    )
    .replacen(
        &path_row(&[0.0, 100.0], 4, "   clock network delay (ideal)"),
        &path_row(&[0.0, 20000.0], 4, "   clock network delay (ideal)"),
        1,
    )
    .replacen(
        &path_row(&[0.0, 100.0], 4, "   clock reconvergence pessimism"),
        &path_row(&[0.0, 20000.0], 4, "   clock reconvergence pessimism"),
        1,
    )
    .replacen(
        &path_row(&[-50.0, 50.0], 4, "   output external delay"),
        &path_row(&[-50.0, 20050.0], 4, "   output external delay"),
        1,
    )
    .replace(
        &path_row(&[50.0], 4, "   data required time"),
        &path_row(&[20050.0], 4, "   data required time"),
    )
    .replacen(
        &path_row(&[-117.432], 4, "   slack (VIOLATED)"),
        &path_row(&[19882.568], 4, "   slack (MET)"),
        1,
    )
}

#[test]
fn parses_the_captured_inv_chain_report() {
    let report = parse_report(&captured("inv_chain")).unwrap();
    assert_eq!(report.design, "inv_chain");
    assert_eq!(report.clocks.len(), 1);
    assert_eq!(report.clocks[0].name, "vclk");
    assert!(near(report.clocks[0].period_ps, 100.0));
    assert!(report.clocks[0].sources.is_empty());
    assert_eq!(report.worst_negative_slack_ps, -117.432);
    assert_eq!(report.total_negative_slack_ps, -117.432);

    let max = path(&report, "out1", Analysis::Max);
    assert_eq!(max.startpoint, "in1");
    assert_eq!(max.clock, "vclk");
    assert_eq!(max.slack_ps, -117.432);
    assert_eq!(max.arrival_ps, 167.432);
    assert_eq!(max.required_ps, 50.0);
    assert_eq!(
        pins(&max.points),
        ["in1", "u1/A", "u1/ZN", "u2/A", "u2/ZN", "u3/A", "u3/ZN", "u4/A", "u4/ZN", "out1"]
    );
    let u1 = point(max, "u1/ZN");
    assert_eq!(
        (
            u1.transition,
            u1.arrival_ps,
            u1.delay_ps,
            u1.slew_ps,
            u1.cap_ff,
            u1.fanout
        ),
        (Transition::Fall, 74.6, 24.6, Some(17.0), Some(6.0), Some(1))
    );
    let u4 = point(max, "u4/ZN");
    assert_eq!(
        (u4.arrival_ps, u4.delay_ps, u4.slew_ps, u4.cap_ff, u4.fanout),
        (167.432, 37.712, Some(20.256), Some(14.0), Some(1))
    );
    assert_eq!(point(max, "u2/A").cap_ff, None);
    assert!(max.capture_points.is_empty());
    assert_eq!(max.adjustments.len(), 1);
    assert_eq!(max.adjustments[0].label, "output external delay");
    assert_eq!(max.adjustments[0].delay_ps, -50.0);

    let min = path(&report, "out1", Analysis::Min);
    assert_eq!(
        (min.slack_ps, min.arrival_ps, min.required_ps),
        (196.144, 166.144, -30.0)
    );
    assert_eq!(point(min, "u1/ZN").delay_ps, 32.8);
    report.validate().unwrap();
}

#[test]
fn counts_the_worst_path_across_clock_groups_once_per_endpoint_and_analysis() {
    let original = parse_report(&captured("inv_chain")).unwrap();
    let mut clocks = original.clocks.clone();
    let mut second_clock = clocks[0].clone();
    second_clock.name = "second".into();
    clocks.push(second_clock);
    let mut paths = original.paths.clone();
    let mut worse = path(&original, "out1", Analysis::Max).clone();
    worse.clock = "second".into();
    worse.required_ps = 40.0;
    worse.slack_ps = -127.432;
    paths.push(worse.clone());

    for ordered in [paths.clone(), paths.into_iter().rev().collect()] {
        let report = TimingReport::from_paths("inv_chain", clocks.clone(), ordered);
        assert_eq!(report.endpoints.len(), 2);
        assert_eq!(report.total_negative_slack_ps, -127.432);
        assert_eq!(report.worst_negative_slack_ps, -127.432);
        assert_eq!(path(&report, "out1", Analysis::Max), &worse);
        assert_eq!(path(&report, "out1", Analysis::Min), &original.paths[0]);
        report.validate().unwrap();
    }
}

#[test]
fn grades_subpicosecond_waveform_changes_by_declared_clock_name() {
    for name in ["123", "123 slow", "vclk", "Startpoint:"] {
        let text = captured("inv_chain").replace("vclk", name);
        let row = text.lines().find(|line| line.starts_with(name)).unwrap();
        let prefix = row.strip_suffix("50.0000").unwrap();
        let original = parse_report(&text).unwrap();
        let modified = parse_report(&text.replace(row, &format!("{prefix}50.0040"))).unwrap();
        assert_eq!(original.clocks[0].waveform_ps, [0.0, 50.0]);
        assert_eq!(modified.clocks[0].waveform_ps, [0.0, 50.004]);
        let differences = compare(
            &original,
            &modified,
            Tolerance {
                ps: 0.001,
                ff: 0.001,
            },
        );
        assert_eq!(differences.iter().count(), 1);
        assert!(matches!(
            parse_report(&text.replace(row, prefix)),
            Err(ParseError::Malformed { .. })
        ));
    }
}

#[test]
fn validates_slack_at_the_precision_of_the_printed_times() {
    for (arrival, rounded_slack, inconsistent_slack) in [
        ("162.4818", "192.4819", "192.4820"),
        ("162.48", "192.49", "192.50"),
        ("162.48180", "192.48182", "192.48190"),
    ] {
        let text = captured("inv_chain").replace("166.1440", arrival);
        for (slack, valid) in [(rounded_slack, true), (inconsistent_slack, false)] {
            let report = parse_report(&text.replace("196.1440", slack)).unwrap();
            let back = TimingReport::from_json(&report.to_json().unwrap()).unwrap();
            assert_eq!(
                back.validate().is_ok(),
                valid,
                "arrival {arrival}, slack {slack}"
            );
        }
    }
}

#[test]
fn a_net_or_clock_named_v_is_not_a_transition_marker() {
    let original = captured("inv_chain");
    let expected = parse_report(&original).unwrap();
    assert_eq!(
        parse_report(&original.replace("n1 (net)", "v (net)")).unwrap(),
        expected,
    );
    let mut expected = expected;
    expected.clocks[0].name = "v".into();
    for path in &mut expected.paths {
        path.clock = "v".into();
    }
    assert_eq!(
        parse_report(&original.replace("vclk", "v")).unwrap(),
        expected,
    );
}

#[test]
fn a_net_named_like_a_non_finite_number_is_a_net() {
    let original = captured("inv_chain");
    let expected = parse_report(&original).unwrap();
    for name in ["nan", "NaN", "INF", "infinity", "-inf"] {
        assert_eq!(
            parse_report(&original.replace("n1 (net)", &format!("{name} (net)"))).unwrap(),
            expected,
            "net named {name}",
        );
    }
}

#[test]
fn a_non_finite_path_column_is_reported_as_malformed() {
    let text = captured("inv_chain").replace(
        "20.0000    0.0000   50.0000 v u1/A",
        "    NaN    0.0000   50.0000 v u1/A",
    );
    assert!(matches!(
        parse_report(&text),
        Err(ParseError::Malformed { line: 18, .. }),
    ));
}

#[test]
fn parses_the_captured_reg_to_reg_report() {
    let report = parse_report(&captured("reg_to_reg")).unwrap();
    assert_eq!(report.clocks.len(), 1);
    assert_eq!(report.clocks[0].sources, ["clk"]);
    assert_eq!(report.worst_negative_slack_ps, 0.0);
    assert_eq!(report.total_negative_slack_ps, 0.0);
    let slacks: Vec<(&str, Analysis, f64)> = report
        .endpoints
        .iter()
        .map(|e| (e.pin.as_str(), e.analysis, e.slack_ps))
        .collect();
    assert_eq!(
        slacks,
        [
            ("dout", Analysis::Min, 81.275),
            ("dout", Analysis::Max, 25.725),
            ("ff1/D", Analysis::Min, 22.3),
            ("ff1/D", Analysis::Max, 59.7),
            ("ff2/D", Analysis::Min, 68.614),
            ("ff2/D", Analysis::Max, 11.6325)
        ]
    );

    let setup = path(&report, "ff2/D", Analysis::Max);
    assert_eq!(setup.startpoint, "ff1");
    assert_eq!((setup.arrival_ps, setup.required_ps), (102.79, 114.4225));
    assert_eq!(
        pins(&setup.points),
        [
            "clk", "ckbuf1/A", "ckbuf1/Z", "ff1/CK", "ff1/Q", "u1/A", "u1/ZN", "ubuf/A", "ubuf/Z",
            "ff2/D"
        ]
    );
    assert_eq!(point(setup, "ckbuf1/Z").delay_ps, 22.7);
    assert_eq!(point(setup, "ff1/Q").delay_ps, 29.275);
    assert_eq!(point(setup, "ff2/D").slew_ps, Some(15.51));
    assert_eq!(
        pins(&setup.capture_points),
        ["clk", "ckbuf2/A", "ckbuf2/Z", "ff2/CK"]
    );
    let capture = setup
        .capture_points
        .iter()
        .find(|q| q.pin == "ckbuf2/Z")
        .unwrap();
    assert_eq!(
        (
            capture.arrival_ps,
            capture.delay_ps,
            capture.slew_ps,
            capture.cap_ff
        ),
        (126.3, 26.3, Some(19.25), Some(10.5))
    );
    assert_eq!(setup.adjustments.len(), 1);
    assert_eq!(setup.adjustments[0].label, "library setup time");
    assert_eq!(setup.adjustments[0].delay_ps, -11.8775);

    let hold = path(&report, "ff2/D", Analysis::Min);
    assert_eq!((hold.arrival_ps, hold.required_ps), (98.465, 29.851));
    assert_eq!(hold.adjustments[0].label, "library hold time");
    assert_eq!(hold.adjustments[0].delay_ps, 3.551);
    assert_eq!(hold.capture_points.len(), 4);
    report.validate().unwrap();
}

#[test]
fn parses_the_captured_comb_mux_adder_report() {
    let report = parse_report(&captured("comb_mux_adder")).unwrap();
    assert_eq!(report.worst_negative_slack_ps, -106.2);
    assert_eq!(report.total_negative_slack_ps, -196.25);
    let sum = path(&report, "sum", Analysis::Max);
    assert_eq!(sum.startpoint, "sel");
    assert_eq!((sum.arrival_ps, sum.required_ps), (146.2, 40.0));
    assert_eq!(
        pins(&sum.points),
        [
            "sel", "umux/S", "umux/Z", "ubuf/A", "ubuf/Z", "un1/A", "un1/ZN", "uq/B", "uq/ZN",
            "usum/B", "usum/ZN", "sum"
        ]
    );
    assert_eq!(point(sum, "umux/Z").delay_ps, 28.2);
    assert_eq!(point(sum, "un1/ZN").slew_ps, Some(18.0));
    let cout = path(&report, "cout", Analysis::Min);
    assert_eq!(
        (cout.startpoint.as_str(), cout.arrival_ps, cout.required_ps),
        ("ci", 48.7, -20.0)
    );
    report.validate().unwrap();
}

#[test]
fn parses_the_captured_async_reset_report() {
    let report = parse_report(&captured("async_reset")).unwrap();
    assert_eq!(report.design, "async_reset");
    assert_eq!(report.clocks.len(), 1);
    assert_eq!(report.clocks[0].sources, ["clk"]);
    // The recovery and the removal check of the reset pin fail, and so
    // does the setup check at the second flop, on the path the assertion of
    // the reset launches through the clear arc of the first.
    assert_eq!(
        (
            report.worst_negative_slack_ps,
            report.total_negative_slack_ps
        ),
        (-21.95, -26.375)
    );
    let slacks: Vec<(&str, Analysis, f64)> = report
        .endpoints
        .iter()
        .map(|e| (e.pin.as_str(), e.analysis, e.slack_ps))
        .collect();
    assert_eq!(
        slacks,
        [
            ("dout", Analysis::Min, 76.775),
            ("dout", Analysis::Max, 30.225),
            ("ff1/D", Analysis::Min, 22.3),
            ("ff1/D", Analysis::Max, 59.7),
            ("ff1/RN", Analysis::Min, -1.7125),
            ("ff1/RN", Analysis::Max, -2.7125),
            ("ff2/D", Analysis::Min, 24.38),
            ("ff2/D", Analysis::Max, -21.95)
        ]
    );

    // The recovery check: the rising edge of rn, against the clock edge a
    // period later less the library recovery time.
    let recovery = path(&report, "ff1/RN", Analysis::Max);
    assert_eq!(recovery.startpoint, "rn");
    assert_eq!(recovery.clock, "clk");
    assert_eq!(
        (recovery.arrival_ps, recovery.required_ps),
        (112.4, 109.6875)
    );
    assert_eq!(
        pins(&recovery.points),
        ["rn", "rnbuf/A", "rnbuf/Z", "ff1/RN"]
    );
    let buffer = point(recovery, "rnbuf/Z");
    assert_eq!(
        (
            buffer.transition,
            buffer.arrival_ps,
            buffer.delay_ps,
            buffer.slew_ps,
            buffer.cap_ff,
            buffer.fanout
        ),
        (
            Transition::Rise,
            112.4,
            22.4,
            Some(16.0),
            Some(4.0),
            Some(1)
        )
    );
    assert_eq!(
        pins(&recovery.capture_points),
        ["clk", "ckbuf/A", "ckbuf/Z", "ff1/CK"]
    );
    let capture = &recovery.capture_points[2];
    assert_eq!(
        (
            capture.arrival_ps,
            capture.delay_ps,
            capture.slew_ps,
            capture.cap_ff
        ),
        (122.7, 22.7, Some(16.25), Some(4.5))
    );
    assert_eq!(
        recovery.adjustments,
        [Adjustment {
            label: "library recovery time".to_string(),
            delay_ps: -13.0125,
            derate: None,
        }]
    );

    // The removal check: the falling edge of rn, against the clock edge
    // itself plus the library removal time.
    let removal = path(&report, "ff1/RN", Analysis::Min);
    assert_eq!(removal.startpoint, "rn");
    assert_eq!(removal.clock, "clk");
    assert_eq!((removal.arrival_ps, removal.required_ps), (27.4, 29.1125));
    assert_eq!(point(removal, "ff1/RN").transition, Transition::Fall);
    assert_eq!(removal.capture_points[2].arrival_ps, 22.7);
    assert_eq!(
        removal.adjustments,
        [Adjustment {
            label: "library removal time".to_string(),
            delay_ps: 6.4125,
            derate: None,
        }]
    );

    // The setup check at the second flop: the falling edge of rn clears Q
    // of the first through its clear arc, the only arc the oracle searched
    // because the run set `sta_preset_clear_arcs_enabled`, and the edge
    // reaches ff2/D 23.2 ps later as the latest arrival there, from the
    // port and against the clock edge at ff2.
    let setup = path(&report, "ff2/D", Analysis::Max);
    assert_eq!(
        (setup.startpoint.as_str(), setup.clock.as_str()),
        ("rn", "clk")
    );
    assert_eq!((setup.arrival_ps, setup.required_ps), (135.6, 113.65));
    assert_eq!(
        pins(&setup.points),
        ["rn", "rnbuf/A", "rnbuf/Z", "ff1/RN", "ff1/Q", "ff2/D"]
    );
    assert!(setup
        .points
        .iter()
        .all(|point| point.transition == Transition::Fall));
    let cleared = point(setup, "ff1/Q");
    assert_eq!(
        (
            cleared.arrival_ps,
            cleared.delay_ps,
            cleared.slew_ps,
            cleared.cap_ff
        ),
        (135.6, 23.2, Some(15.25), Some(4.0))
    );
    assert_eq!(
        pins(&setup.capture_points),
        ["clk", "ckbuf2/A", "ckbuf2/Z", "ff2/CK"]
    );
    assert_eq!(
        setup.adjustments,
        [Adjustment {
            label: "library setup time".to_string(),
            delay_ps: -9.05,
            derate: None,
        }]
    );
    report.validate().unwrap();
}

const SIMPLE_PATHS: &str = "\
Startpoint: in1 (input port clocked by vclk)
Endpoint: out1 (output port clocked by capture_clk)
Path Group: io
Path Type: max

  Delay    Time   Description
---------------------------------------------------------
   0.00    0.00   clock vclk (rise edge)
   0.00    0.00   clock network delay (ideal)
   1.00    1.00 ^ input external delay
   0.00    1.00 ^ in1 (in)
  -0.25    0.75 ^ u1/Z (BUF)
                                 wire (net)
   6.25    7.00 v u2/ZN (INV)
   0.00    7.00 v out1 (out)
          7.00   data arrival time

  10.00   10.00   clock capture_clk (rise edge)
   0.00   10.00   clock network delay (ideal)
   0.00   10.00   clock reconvergence pessimism
  -2.00    8.00   clock uncertainty
  -1.00    7.00   output external delay
           7.00   data required time
---------------------------------------------------------
           7.00   data required time
          -7.00   data arrival time
---------------------------------------------------------
           0.00   slack (MET)


Startpoint: in1 (input port clocked by vclk)
Endpoint: out1 (output port clocked by capture_clk)
Path Group: io
Path Type: min

  Delay    Time   Description
---------------------------------------------------------
   0.00    0.00   clock vclk (rise edge)
   0.00    0.00   clock network delay (ideal)
   1.00    1.00 v input external delay
   0.00    1.00 v in1 (in)
  -0.25    0.75 v u1/Z (BUF)
   6.25    7.00 ^ u2/ZN (INV)
   0.00    7.00 ^ out1 (out)
          7.00   data arrival time

   0.00    0.00   clock capture_clk (rise edge)
   0.00    0.00   clock network delay (ideal)
   2.00    2.00   clock uncertainty
  -3.00   -1.00   output external delay
          -1.00   data required time
---------------------------------------------------------
          -1.00   data required time
          -7.00   data arrival time
---------------------------------------------------------
           8.00   slack (MET)
";

#[test]
fn parses_a_hand_written_path_without_fanout_cap_and_slew_columns() {
    let report = parse_report(SIMPLE_PATHS).unwrap();
    assert!(report.clocks.is_empty());
    let max = path(&report, "out1", Analysis::Max);
    assert_eq!(pins(&max.points), ["in1", "u1/Z", "u2/ZN", "out1"]);
    let u2 = point(max, "u2/ZN");
    assert_eq!(
        (u2.arrival_ps, u2.delay_ps, u2.slew_ps, u2.cap_ff, u2.fanout),
        (7.0, 6.25, None, None, None)
    );
    assert_eq!(
        (max.slack_ps, max.arrival_ps, max.required_ps),
        (0.0, 7.0, 7.0)
    );
    let min = path(&report, "out1", Analysis::Min);
    assert_eq!((min.slack_ps, min.required_ps), (8.0, -1.0));
    assert_eq!(point(min, "u2/ZN").transition, Transition::Rise);
    report.validate().unwrap();
}

#[test]
fn changing_only_the_capture_clock_in_a_custom_group_changes_the_grade() {
    let original = parse_report(SIMPLE_PATHS).unwrap();
    let changed = parse_report(&SIMPLE_PATHS.replace("capture_clk", "vclk")).unwrap();
    let unannotated = SIMPLE_PATHS.replace("output port clocked by capture_clk", "output port");
    assert_eq!(parse_report(&unannotated).unwrap(), original);

    original.validate().unwrap();
    changed.validate().unwrap();

    let diffs = compare(
        &original,
        &changed,
        Tolerance {
            ps: 0.001,
            ff: 0.001,
        },
    );
    assert_eq!(diffs.iter().count(), 2);
    for analysis in [Analysis::Min, Analysis::Max] {
        assert_eq!(path(&original, "out1", analysis).clock, "capture_clk");
        assert_eq!(path(&changed, "out1", analysis).clock, "vclk");
    }
}

#[test]
fn a_literal_apostrophe_in_the_capture_clock_changes_the_grade() {
    let original = parse_report(SIMPLE_PATHS).unwrap();
    let primed = parse_report(&SIMPLE_PATHS.replace("capture_clk", "capture_clk'")).unwrap();
    assert!(primed.clocks.is_empty());
    for analysis in [Analysis::Min, Analysis::Max] {
        assert_eq!(path(&primed, "out1", analysis).clock, "capture_clk'");
    }
    let differences = compare(
        &original,
        &primed,
        Tolerance {
            ps: 0.001,
            ff: 0.001,
        },
    );
    assert_eq!(differences.iter().count(), 2);
}

#[test]
fn a_capture_path_through_an_inverter_identifies_the_clock_despite_a_name_collision() {
    let raw = captured("edge_uncertainty/reg.base").replacen(
        "Clock                   Period",
        "CHRONOS_CLOCK\tA'\t100.000000\nClock                   Period",
        1,
    );
    let regrouped = raw.replace("Path Group: A\n", "Path Group: custom\n");
    for text in [&raw, &regrouped] {
        let report = parse_report(text).unwrap();
        assert!(report.clocks.iter().any(|clock| clock.name == "A'"));
        for analysis in [Analysis::Min, Analysis::Max] {
            assert_eq!(path(&report, "ra/D", analysis).clock, "A");
        }
    }
}

#[test]
fn an_ideal_capture_uses_the_waveform_when_the_source_pin_is_missing() {
    let ideal_path = "\
Startpoint: d (input port clocked by A)
Endpoint: ra (rising edge-triggered flip-flop clocked by A')
Path Group: A
Path Type: max

    Delay      Time   Description
-------------------------------------------------------------
 108.0000  108.0000   clock A (rise edge)
  10.0000  118.0000 ^ input external delay
   0.0000  118.0000 ^ d (in)
   0.0000  118.0000 ^ ra/D (DFF)
           118.0000   data arrival time

 141.0000  141.0000   clock A' (rise edge)
   0.0000  141.0000   clock network delay (ideal)
           141.0000 ^ ra/CK (DFF)
 -13.0000  128.0000   library setup time
           128.0000   data required time
-------------------------------------------------------------
           128.0000   data required time
          -118.0000   data arrival time
-------------------------------------------------------------
            10.0000   slack (MET)
";
    for (literal_rise, name) in [(Some(20.0), "A"), (Some(41.0), "A'"), (None, "A'")] {
        let literal_row = literal_rise.map_or_else(String::new, |rise| {
            format!("{}\n", clock_row("A'", 100.0, &[rise, 70.0], 4))
        });
        let raw = format!(
            "CHRONOS_CLOCK\tA'\t100.000000\nClock                   Period          Waveform\n{}\n{literal_row}{ideal_path}",
            clock_row("A", 100.0, &[8.0, 41.0], 4),
        );
        let report = parse_report(&raw).unwrap();
        let capture = path(&report, "ra/D", Analysis::Max);
        assert_eq!(capture.clock, name);
        assert_eq!(capture.capture_reference.unwrap().edge_ps, 141.0);
    }
}

#[test]
fn validates_a_signed_arc_delay_that_decreases_arrival() {
    let report = parse_report(SIMPLE_PATHS).unwrap();
    let p = path(&report, "out1", Analysis::Max);
    let z = point(p, "u1/Z");
    assert_eq!(point(p, "in1").arrival_ps, 1.0);
    assert_eq!((z.delay_ps, z.arrival_ps), (-0.25, 0.75));
    report.validate().unwrap();
}

#[test]
fn retains_signed_clock_uncertainty_in_the_required_time_breakdown() {
    let report = parse_report(SIMPLE_PATHS).unwrap();
    for (analysis, uncertainty, external_delay) in
        [(Analysis::Min, 2.0, -3.0), (Analysis::Max, -2.0, -1.0)]
    {
        let terms = &path(&report, "out1", analysis).adjustments;
        assert_eq!(terms.len(), 2);
        assert_eq!(
            (terms[0].label.as_str(), terms[0].delay_ps),
            ("clock uncertainty", uncertainty)
        );
        assert_eq!(
            (terms[1].label.as_str(), terms[1].delay_ps),
            ("output external delay", external_delay)
        );
    }
}

/// A `clock reconvergence pessimism` row is an adjustment with the sign of
/// its analysis, after the uncertainty and before the check. The program
/// prints the row on every check, zero where it gives nothing back, and a
/// zero row adds no term, as a chronos report states none.
#[test]
fn reads_the_clock_reconvergence_pessimism_row_when_it_is_not_zero() {
    let report = parse_report(SIMPLE_PATHS).unwrap();
    for analysis in [Analysis::Min, Analysis::Max] {
        assert!(
            path(&report, "out1", analysis)
                .adjustments
                .iter()
                .all(|term| term.label != "clock reconvergence pessimism"),
            "{analysis}: a zero row adds no term"
        );
    }
    // The late path of the hand-written report, given 4 ps back: the terms
    // after the row and the required time move with it.
    let credited = SIMPLE_PATHS
        .replacen(
            "   0.00   10.00   clock reconvergence pessimism\n  -2.00    8.00   clock uncertainty\n  -1.00    7.00   output external delay\n           7.00   data required time\n---------------------------------------------------------\n           7.00   data required time\n          -7.00   data arrival time\n---------------------------------------------------------\n           0.00   slack (MET)",
            "   4.00   14.00   clock reconvergence pessimism\n  -2.00   12.00   clock uncertainty\n  -1.00   11.00   output external delay\n          11.00   data required time\n---------------------------------------------------------\n          11.00   data required time\n          -7.00   data arrival time\n---------------------------------------------------------\n           4.00   slack (MET)",
            1,
        )
        .replacen(
            "   0.00    0.00   clock network delay (ideal)\n   2.00    2.00   clock uncertainty\n  -3.00   -1.00   output external delay\n          -1.00   data required time\n---------------------------------------------------------\n          -1.00   data required time",
            "   0.00    0.00   clock network delay (ideal)\n  -4.00   -4.00   clock reconvergence pessimism\n   2.00   -2.00   clock uncertainty\n  -3.00   -5.00   output external delay\n          -5.00   data required time\n---------------------------------------------------------\n          -5.00   data required time",
            1,
        )
        .replacen("           8.00   slack (MET)", "          12.00   slack (MET)", 1);
    assert_ne!(credited, SIMPLE_PATHS);
    assert!(credited.matches("clock reconvergence pessimism").count() == 2);
    let report = parse_report(&credited).unwrap();
    report.validate().unwrap();
    for (analysis, credit, uncertainty, external_delay, required, slack) in [
        (Analysis::Max, 4.0, -2.0, -1.0, 11.0, 4.0),
        (Analysis::Min, -4.0, 2.0, -3.0, -5.0, 12.0),
    ] {
        let path = path(&report, "out1", analysis);
        assert_eq!(
            path.adjustments
                .iter()
                .map(|term| (term.label.as_str(), term.delay_ps))
                .collect::<Vec<_>>(),
            [
                ("clock reconvergence pessimism", credit),
                ("clock uncertainty", uncertainty),
                ("output external delay", external_delay)
            ],
            "{analysis}"
        );
        assert_eq!(path.required_ps, required, "{analysis}");
        assert_eq!(path.slack_ps, slack, "{analysis}");
    }
    // A capture reference counts the clock rows before the credit alone.
    let max = path(&report, "out1", Analysis::Max);
    assert_eq!(max.capture_reference.unwrap().latency_ps, 0.0);
}

#[test]
fn rejects_a_report_truncated_before_its_last_slack() {
    let text = captured("inv_chain");
    let (truncated, _) = text.rsplit_once("-117.4320   slack (VIOLATED)").unwrap();
    assert_eq!(
        parse_report(truncated),
        Err(ParseError::Incomplete { what: "slack" })
    );
}

#[test]
fn rejects_a_path_without_its_endpoint_pin_row() {
    // Drop only the endpoint, then all launch pin rows. Neither path can be graded.
    let missing_endpoint = SIMPLE_PATHS
        .lines()
        .filter(|line| !line.ends_with("(out)"))
        .collect::<Vec<_>>()
        .join("\n");
    let missing_points = SIMPLE_PATHS
        .lines()
        .filter(|line| !line.contains(" ^ ") && !line.contains(" v "))
        .collect::<Vec<_>>()
        .join("\n");
    for text in [missing_endpoint, missing_points] {
        assert_eq!(
            parse_report(&text),
            Err(ParseError::Incomplete {
                what: "endpoint pin"
            })
        );
    }
}

#[test]
fn output_without_any_path_is_an_error() {
    let err = parse_report("Warning 123: something harmless\n\n").unwrap_err();
    assert!(matches!(err, ParseError::NoPaths));
    let err = parse_report("").unwrap_err();
    assert!(matches!(err, ParseError::NoPaths));
}

#[test]
fn a_line_that_does_not_parse_is_reported_with_its_number() {
    let text = captured("inv_chain").replacen("     1    2.0000", "   abc    2.0000", 1);
    let err = parse_report(&text).unwrap_err();
    assert!(
        matches!(err, ParseError::Malformed { line: 16, .. }),
        "{err}"
    );
}

#[test]
fn a_generated_clock_takes_its_period_from_the_clock_table() {
    // The period a generated clock reports to `get_property` is zero; the
    // clock table prints the resolved one.
    let text = captured("reg_to_reg")
        .replacen(
            "CHRONOS_SOURCE\tclk\tclk\n",
            "CHRONOS_SOURCE\tclk\tclk\nCHRONOS_CLOCK\tdiv2\t0.000000\n",
            1,
        )
        .replacen(
            &clock_row("clk", 100.0, &[0.0, 50.0], 4),
            &format!(
                "{}\n{}",
                clock_row("clk", 100.0, &[0.0, 50.0], 4),
                clock_row("div2", 200.0, &[0.0, 100.0], 4)
            ),
            1,
        );
    let report = parse_report(&text).unwrap();
    let clocks: Vec<(&str, f64, &[f64])> = report
        .clocks
        .iter()
        .map(|c| (c.name.as_str(), c.period_ps, c.waveform_ps.as_slice()))
        .collect();
    assert_eq!(
        clocks,
        [
            ("clk", 100.0, [0.0, 50.0].as_slice()),
            ("div2", 200.0, [0.0, 100.0].as_slice())
        ]
    );
    report.validate().unwrap();
}

#[test]
fn a_clock_table_row_whose_fixed_width_fields_touch_is_read() {
    // The waveform fields are ten wide with nothing between them: a 10000 ps
    // edge fills its field at four decimals, a 50 ps edge at seven.
    let row = clock_row("vclk", 100.0, &[0.0, 50.0], 4);
    assert!(clock_row("vclk", 20000.0, &[0.0, 10000.0], 4).contains("0.000010000.0000"));
    assert!(clock_row("vclk", 100.0, &[0.0, 50.0], 7).contains("0.000000050.0000000"));
    for (marker, table, period, edges) in [
        (
            "CHRONOS_CLOCK\tvclk\t20000.000000",
            clock_row("vclk", 20000.0, &[0.0, 10000.0], 4),
            20000.0,
            [0.0, 10000.0].as_slice(),
        ),
        (
            "CHRONOS_CLOCK\tvclk\t100.000000",
            clock_row("vclk", 100.0, &[0.0, 50.0], 7),
            100.0,
            [0.0, 50.0].as_slice(),
        ),
    ] {
        let text = captured("inv_chain")
            .replacen("CHRONOS_CLOCK\tvclk\t100.000000", marker, 1)
            .replacen(&row, &table, 1);
        let report = parse_report(&text).unwrap();
        assert_eq!(
            (
                report.clocks[0].period_ps,
                report.clocks[0].waveform_ps.as_slice()
            ),
            (period, edges),
            "{table}"
        );
    }
}

#[test]
fn path_rows_whose_fixed_width_fields_touch_are_read() {
    // At 20 ns the capture edge fills the Delay and Time fields, and takes
    // the required time into the next field with it.
    let text = twenty_ns(&captured("inv_chain"));
    assert!(text.contains("0.000020000.000020000.0000"));
    assert!(text.contains("-50.000020050.0000"));
    let original = parse_report(&captured("inv_chain")).unwrap();
    let report = parse_report(&text).unwrap();
    let max = path(&report, "out1", Analysis::Max);
    assert_eq!(
        (max.arrival_ps, max.required_ps, max.slack_ps),
        (167.432, 20050.0, 19882.568)
    );
    assert_eq!(max.points, path(&original, "out1", Analysis::Max).points);
    assert_eq!(
        max.adjustments,
        [Adjustment {
            label: "output external delay".to_string(),
            delay_ps: -50.0,
            derate: None,
        }]
    );
    assert_eq!(
        path(&report, "out1", Analysis::Min),
        path(&original, "out1", Analysis::Min)
    );
    report.validate().unwrap();
}

#[test]
fn a_fanout_that_touches_the_capacitance_is_still_two_numbers() {
    // The fanout is an integer, so a capacitance that fills its field does
    // not make the word invalid: `110.0000000` is a fanout of 1 and 10 fF.
    // Every other field of the row stays clear of its neighbour.
    let row = path_row(&[1.0, 10.0, 9.0, 1.5, 5.0], 7, " ^ u4/ZN (INV)");
    assert!(row.starts_with("     110.0000000 9.0000000 1.5000000 5.0000000 ^"));
    let text = captured("inv_chain").replacen(
        &path_row(&[1.0, 14.0, 20.256, 37.712, 167.432], 4, " ^ u4/ZN (INV)"),
        &row,
        1,
    );
    let report = parse_report(&text).unwrap();
    let u4 = point(path(&report, "out1", Analysis::Max), "u4/ZN");
    assert_eq!(
        (u4.fanout, u4.cap_ff, u4.slew_ps, u4.delay_ps, u4.arrival_ps),
        (Some(1), Some(10.0), Some(9.0), 1.5, 5.0)
    );
}

#[test]
fn a_report_printed_with_more_decimals_parses_the_same() {
    // At seven decimals every field of a full path row fills, so the fanout
    // touches the capacitance and each of them the next column.
    let text = captured("inv_chain");
    assert_eq!(with_digits(&text, 4), text);
    let seven = with_digits(&text, 7).replacen(
        &clock_row("vclk", 100.0, &[0.0, 50.0], 4),
        &clock_row("vclk", 100.0, &[0.0, 50.0], 7),
        1,
    );
    assert!(seven.contains("114.000000020.256000037.7120000167.4320000"));
    let original = parse_report(&text).unwrap();
    let report = parse_report(&seven).unwrap();
    assert_eq!(report.time_digits, 7);
    assert_eq!(report.clocks, original.clocks);
    assert_eq!(report.paths, original.paths);
    report.validate().unwrap();
}

#[test]
fn the_command_file_loads_the_design_and_asks_for_a_parseable_report() {
    let run = StaRun::new("inv_chain")
        .liberty("cell models.lib")
        .verilog("netlist$1.v")
        .sdc("constraints[1].sdc");
    let tcl = run.command_file();
    assert!(tcl.contains(r#"read_liberty "cell models.lib""#));
    assert!(tcl.contains(r#"read_verilog "netlist\$1.v""#));
    assert!(tcl.contains("link_design $top"));
    assert!(tcl.contains(r#"read_sdc "constraints\[1].sdc""#));
    assert!(tcl.contains("set_cmd_units -time ps -capacitance fF"));
    assert!(tcl.contains("report_checks -path_delay min_max -format full_clock_expanded"));
    assert!(tcl.contains("-no_line_splits"));
}

#[test]
fn the_command_file_preserves_the_literal_module_name_and_clock_precision() {
    let tcl = StaRun::new("chip$impl").digits(5).command_file();
    assert!(tcl.lines().any(|line| line == r#"set top "chip\$impl""#));
    assert!(tcl
        .lines()
        .any(|line| line == r#"puts "CHRONOS_DESIGN\t$top""#));
    assert!(tcl.lines().any(|line| line == "link_design $top"));
    let (before_clock_table, path_report) = tcl.split_once("report_clock_properties").unwrap();
    assert!(before_clock_table
        .lines()
        .any(|line| line == "set sta_report_default_digits 5"));
    assert!(path_report.contains("-digits 5"));
}

#[test]
fn the_run_of_a_fixture_takes_every_file_the_fixture_has() {
    for fixture in fixtures::ALL {
        let mut by_hand = StaRun::new(fixture.top())
            .liberty(fixtures::cells())
            .verilog(fixture.verilog())
            .sdc(fixture.sdc())
            .preset_clear_arcs(fixture.preset_clear_arcs);
        if let Some(spef) = fixture.spef() {
            by_hand = by_hand.spef(spef);
        }
        assert_eq!(
            StaRun::of(fixture).command_file(),
            by_hand.command_file(),
            "{}",
            fixture.name
        );
        // The fixture with a clear arc has the oracle search it, and the
        // captured text records the setting; the others leave it alone.
        let tcl = StaRun::of(fixture).command_file();
        assert_eq!(
            tcl.contains("set sta_preset_clear_arcs_enabled 1\n"),
            fixture.preset_clear_arcs,
            "{}",
            fixture.name
        );
        assert_eq!(
            tcl.contains("CHRONOS_PRESET_CLEAR_ARCS\\t"),
            fixture.preset_clear_arcs,
            "{}",
            fixture.name
        );
    }

    // Other constraints replace the fixture's own and keep its parasitics.
    let tcl = StaRun::of(&fixtures::RC_PIPELINE)
        .sdc("other.sdc")
        .command_file();
    assert!(tcl.lines().any(|line| line == r#"read_sdc "other.sdc""#));
    assert_eq!(tcl.matches("read_sdc").count(), 1);
    assert!(tcl.contains("read_spef"));
}

#[test]
fn the_command_file_reads_parasitics_and_names_the_delay_calculator() {
    let plain = StaRun::new("inv_chain").sdc("constraints.sdc");
    let tcl = plain.command_file();
    assert!(!tcl.contains("read_spef"));
    assert!(!tcl.contains("set_delay_calculator"));
    assert!(!tcl.contains("CHRONOS_DELAY_CALCULATOR"));

    let tcl = plain
        .spef("wires[1].spef")
        .delay_calculator("lumped_cap")
        .command_file();
    let lines: Vec<&str> = tcl.lines().collect();
    let at = |line: &str| {
        lines
            .iter()
            .position(|l| *l == line)
            .unwrap_or_else(|| panic!("no line {line:?} in\n{tcl}"))
    };
    // The parasitics are read with the program's defaults, once the design
    // is linked and constrained, and before anything is reported.
    let spef = at(r#"read_spef "wires\[1].spef""#);
    assert!(at(r#"read_sdc "constraints.sdc""#) < spef);
    let calculator = at("set_delay_calculator $delay_calculator");
    assert_eq!(at(r#"set delay_calculator "lumped_cap""#) + 1, calculator);
    // The run says which calculator it used, in a record of its own.
    assert_eq!(
        at(r#"puts "CHRONOS_DELAY_CALCULATOR\t$delay_calculator""#),
        calculator + 1
    );
    let report = lines
        .iter()
        .position(|l| l.starts_with("report_checks "))
        .unwrap();
    assert!(spef < report && calculator < report);
}

#[test]
fn the_command_file_has_the_oracle_search_the_clear_and_preset_arcs() {
    let plain = StaRun::new("top").sdc("constraints.sdc");
    let tcl = plain.command_file();
    assert!(!tcl.contains("sta_preset_clear_arcs_enabled"));
    assert!(!tcl.contains("CHRONOS_PRESET_CLEAR_ARCS"));

    // Set once the design is linked and constrained, before an SDF file is
    // read and anything is reported, with the setting on a record of its own.
    let tcl = plain
        .clone()
        .preset_clear_arcs(true)
        .preset_clear_arcs(true)
        .sdf("delays.sdf")
        .command_file();
    let lines: Vec<&str> = tcl.lines().collect();
    let at = |line: &str| {
        lines
            .iter()
            .position(|l| *l == line)
            .unwrap_or_else(|| panic!("no line {line:?} in\n{tcl}"))
    };
    let set = at("set sta_preset_clear_arcs_enabled 1");
    assert!(at(r#"read_sdc "constraints.sdc""#) < set);
    assert_eq!(
        at(r#"puts "CHRONOS_PRESET_CLEAR_ARCS\t$sta_preset_clear_arcs_enabled""#),
        set + 1
    );
    assert!(set < at(r#"read_sdf "delays.sdf""#));
    assert!(
        at(r#"read_sdf "delays.sdf""#)
            < lines
                .iter()
                .position(|l| l.starts_with("report_checks "))
                .unwrap()
    );
    // Said once, it stays said; a run that writes an SDF file sets it too.
    let write = plain
        .preset_clear_arcs(true)
        .write_sdf("out.sdf")
        .command_file();
    assert_eq!(
        write.matches("set sta_preset_clear_arcs_enabled 1").count(),
        1
    );
    assert!(write.contains("write_sdf"));
}

#[test]
fn the_binary_is_looked_up_from_the_environment() {
    let missing = Path::new("/nonexistent/sta-for-the-test");
    assert!(matches!(
        OpenSta::from_env(Some(missing.as_os_str()), None),
        Err(OracleError::NotFound(_))
    ));
    let here = std::env::current_exe().unwrap();
    assert!(matches!(
        OpenSta::from_env(Some(here.as_os_str()), None),
        Ok(Some(_))
    ));
    let dir = std::env::temp_dir();
    for bin in [None, Some(std::ffi::OsStr::new(""))] {
        assert!(OpenSta::from_env(bin, Some(dir.as_os_str()))
            .unwrap()
            .is_none());
    }
}

/// Writes `script` to `stand_in` and makes it executable, for the tests
/// that stand in for the oracle with a shell script. Run the result
/// through [`run_stand_in`].
#[cfg(unix)]
fn install_stand_in(stand_in: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(stand_in, script).unwrap();
    std::fs::set_permissions(stand_in, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Checks the paths in the generated Tcl command file. Decode the escapes
/// used in its double-quoted arguments before checking them on disk.
#[cfg(unix)]
const CHECK_TCL_INPUTS: &str = r#"for command in read_liberty read_verilog read_sdc; do
    input=$(sed -n "s/^$command \"\(.*\)\"$/\1/p" "$4" | sed 's/\\\([[$"\\]\)/\1/g')
    test -r "$input"
done"#;

/// Whether the executable could not be run because some process still
/// holds it open for writing: `execve` then fails with `ETXTBSY`.
#[cfg(unix)]
fn executable_is_busy(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::ExecutableFileBusy
}

/// The pause before [`run_stand_in`] first retries a busy executable;
/// it doubles with every further attempt.
#[cfg(unix)]
const STAND_IN_FIRST_PAUSE: std::time::Duration = std::time::Duration::from_millis(5);

/// The last pause [`run_stand_in`] makes. An executable still busy
/// after it is reported, so a run is tried six times, with 155 ms of
/// pauses in all.
#[cfg(unix)]
const STAND_IN_LAST_PAUSE: std::time::Duration = std::time::Duration::from_millis(80);

/// Runs a raw capture or parsed report with a shell stand-in.
///
/// The tests of this binary run on several threads of one process, and a
/// fork on another thread while the stand-in was open for writing
/// duplicates that descriptor in its child. The duplicate lives until the
/// child reaches its own `exec`, and until then `execve` of the stand-in
/// fails with `ETXTBSY`. The window shuts by itself, so that one error is
/// retried after a doubling pause and reported once the last pause is
/// spent; any other outcome is returned at once.
#[cfg(unix)]
fn run_stand_in<T>(mut run: impl FnMut() -> Result<T, OracleError>) -> Result<T, OracleError> {
    let mut pause = STAND_IN_FIRST_PAUSE;
    loop {
        match run() {
            Err(OracleError::Io(error))
                if executable_is_busy(&error) && pause <= STAND_IN_LAST_PAUSE =>
            {
                std::thread::sleep(pause);
                pause *= 2;
            }
            result => return result,
        }
    }
}

/// Opens `path` for writing on another thread for `duration`, and says so
/// on the returned channel once it is open: the state of a stand-in while
/// a child forked on another thread still holds the duplicate of the
/// descriptor that wrote it.
#[cfg(unix)]
fn held_open_for_writing(
    path: &Path,
    duration: std::time::Duration,
) -> std::sync::mpsc::Receiver<()> {
    let path = path.to_path_buf();
    let (opened, is_open) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let held = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        let _ = opened.send(());
        std::thread::sleep(duration);
        drop(held);
    });
    is_open
}

#[cfg(unix)]
#[test]
fn a_stand_in_report_retries_while_another_thread_holds_the_executable_open_for_writing() {
    let dir = Path::new("target").join(format!("chronos-harness-held-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let stand_in = dir.join("sta");
    let report = dir.join("report.txt");
    std::fs::write(&report, captured("inv_chain")).unwrap();
    install_stand_in(
        &stand_in,
        &format!("#!/bin/sh\nexec cat '{}'\n", report.display()),
    );
    let is_open = held_open_for_writing(&stand_in, std::time::Duration::from_millis(50));
    is_open.recv().unwrap();
    let sta = OpenSta::from_path(&stand_in);
    let run = StaRun::new("inv_chain");
    let out = run_stand_in(|| sta.report(&run));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        out.unwrap().report,
        parse_report(&captured("inv_chain")).unwrap()
    );
}

#[cfg(unix)]
#[test]
fn a_stand_in_uses_caller_relative_paths_and_reports_diagnostics_from_both_streams() {
    let dir = Path::new("target").join(format!("chronos-harness-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let stand_in = dir.join("sta");
    let report = dir.join("report.txt");
    std::fs::write(&report, captured("inv_chain")).unwrap();
    let script = format!(
        r#"#!/bin/sh
set -eu
{CHECK_TCL_INPUTS}
printf '%s\n' 'Warning stdout diagnostic' 'Error stdout diagnostic'
printf '%s\n' 'Warning stderr diagnostic' 'Error stderr diagnostic' >&2
exec cat '{}'
"#,
        report.display(),
    );
    install_stand_in(&stand_in, &script);

    let on_path = OpenSta::from_env(Some(std::ffi::OsStr::new("")), Some(dir.as_os_str()))
        .unwrap()
        .unwrap();
    let sta = OpenSta::from_env(Some(stand_in.as_os_str()), None)
        .unwrap()
        .unwrap();
    let run = StaRun::new("inv_chain")
        .liberty("../fixtures/chronos_test_stdcells.lib")
        .verilog("../fixtures/inv_chain/inv_chain.v")
        .sdc("../fixtures/inv_chain/inv_chain.sdc");
    let out = run_stand_in(|| sta.report(&run));

    // The clock table row of a clock named `ErrorClk` starts with `Error`, as
    // a diagnostic record does, and must not be taken for one.
    let error_clk = captured("inv_chain").replace("vclk", "ErrorClk");
    std::fs::write(&report, &error_clk).unwrap();
    let named = run_stand_in(|| sta.report(&run));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(on_path.path(), stand_in);
    let out = out.unwrap();
    assert_eq!(out.report, parse_report(&captured("inv_chain")).unwrap());
    assert_eq!(
        out.errors,
        ["Error stdout diagnostic", "Error stderr diagnostic"]
    );
    assert_eq!(
        out.warnings,
        ["Warning stdout diagnostic", "Warning stderr diagnostic"]
    );
    let named = named.unwrap();
    assert_eq!(named.report, parse_report(&error_clk).unwrap());
    assert_eq!(
        named.errors,
        ["Error stdout diagnostic", "Error stderr diagnostic"]
    );
    assert_eq!(
        named.warnings,
        ["Warning stdout diagnostic", "Warning stderr diagnostic"]
    );
}

#[cfg(unix)]
#[test]
fn guidance_checks_for_missing_measurements_and_retains_stand_in_diagnostics() {
    let dir = Path::new("target").join(format!("guidance-stand-in-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let stand_in = dir.join("sta");
    install_stand_in(
        &stand_in,
        r#"#!/bin/sh
printf '%s\n' 'Warning: stdout diagnostic'
printf '%s\n' 'Error: stderr diagnostic' >&2
printf 'CHRONOS_PIN\tin1\tmin\nNo paths found.\n'
printf 'CHRONOS_NET\tn1\nTotal capacitance: 4.0\nNumber of loads: 2\n'
if grep -Fq 'set net "n2"' "$4"; then
    printf 'CHRONOS_NET\tn2\n'
fi
"#,
    );
    let sta = OpenSta::from_path(stand_in);
    let run = StaRun::new("inv_chain");
    let incomplete_net = run_stand_in(|| sta.guidance(&run, &[], &["n1", "n2"]));
    let raw = run_stand_in(|| sta.guidance_raw(&run, &["in1"], &["n1", "n2"]));

    let missing_pin_query = run_stand_in(|| sta.guidance(&run, &["in1"], &["n1"]));
    let complete = run_stand_in(|| sta.guidance(&run, &[], &["n1"]));
    let _ = std::fs::remove_dir_all(&dir);

    let message = incomplete_net.unwrap_err().to_string();
    assert!(
        message.contains("net \"n2\" did not report total capacitance"),
        "{message}"
    );
    assert!(message.contains("Error: stderr diagnostic"), "{message}");
    assert!(message.contains("Warning: stdout diagnostic"), "{message}");
    assert!(raw.unwrap().contains("Error: stderr diagnostic"));
    let message = missing_pin_query.unwrap_err().to_string();
    assert!(
        message.contains("pin \"in1\" (max) did not report"),
        "{message}"
    );
    let complete = complete.unwrap();
    assert_eq!(complete.guidance.nets["n1"].total_capacitance_ff, 4.0);
    assert_eq!(complete.errors, ["Error: stderr diagnostic"]);
    assert_eq!(complete.warnings, ["Warning: stdout diagnostic"]);
}

#[cfg(unix)]
#[test]
fn a_stand_in_runs_in_the_caller_directory_and_failures_carry_stdout() {
    let dir = Path::new("target").join(format!("chronos-harness-cwd-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let stand_in = dir.join("sta");
    // `source delays.sdc` inside an SDC resolves against the working
    // directory, so the child must start where the caller is. This crate's
    // manifest is in that directory under `cargo test`.
    let script = "#!/bin/sh\nif test -r Cargo.toml; then\n  echo 'couldn'\\''t read file \"delays.sdc\": no such file or directory'\n  exit 3\nfi\necho 'wrong working directory'\nexit 4\n";
    install_stand_in(&stand_in, script);
    let sta = OpenSta::from_path(&stand_in);
    let run = StaRun::new("inv_chain")
        .liberty("../fixtures/chronos_test_stdcells.lib")
        .verilog("../fixtures/inv_chain/inv_chain.v")
        .sdc("../fixtures/inv_chain/inv_chain.sdc");
    let err = run_stand_in(|| sta.report(&run));
    let _ = std::fs::remove_dir_all(&dir);
    let message = err.expect_err("the stand-in exits nonzero").to_string();
    assert!(
        message.contains("delays.sdc"),
        "ran outside the caller directory or lost stdout: {message}"
    );
}

#[cfg(unix)]
#[test]
fn a_stand_in_report_retries_only_a_busy_executable() {
    let dir = Path::new("target").join(format!("chronos-harness-busy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let stand_in = dir.join("sta");
    let runs = dir.join("runs");
    install_stand_in(
        &stand_in,
        &format!("#!/bin/sh\necho run >> '{}'\nexit 3\n", runs.display()),
    );
    let sta = OpenSta::from_path(&stand_in);
    let run = StaRun::new("inv_chain");

    let failed = run_stand_in(|| sta.report(&run));
    let runs = std::fs::read_to_string(&runs).unwrap_or_default();

    let is_open = held_open_for_writing(&stand_in, std::time::Duration::from_secs(2));
    is_open.recv().unwrap();
    let busy = run_stand_in(|| sta.report(&run));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        matches!(failed, Err(OracleError::Failed { .. })),
        "{failed:?}"
    );
    assert_eq!(
        runs.lines().count(),
        1,
        "a failing stand-in must be run once"
    );
    assert!(
        matches!(&busy, Err(OracleError::Io(error)) if executable_is_busy(error)),
        "{busy:?}"
    );
}

/// Environment variable that makes the test below run as one capture, in a
/// copy of this test binary that the test spawned.
#[cfg(unix)]
const RAW_CAPTURE: &str = "CHRONOS_HARNESS_RAW_CAPTURE";

/// Environment variable that marks the capture whose program holds its
/// command file unread until the other capture is over.
#[cfg(unix)]
const RAW_CAPTURE_WAITS: &str = "CHRONOS_HARNESS_RAW_CAPTURE_WAITS";

/// A stand-in for a raw capture. When [`RAW_CAPTURE_WAITS`] is set, it says
/// that it has started and reads the command file it was given (`$4`) only
/// after the caller creates `../go`. It checks that the named inputs can be
/// read, prints the file's text on stdout and its path on both streams.
#[cfg(unix)]
fn raw_stand_in() -> String {
    format!(
        r#"#!/bin/sh
set -eu
if [ -n "${{CHRONOS_HARNESS_RAW_CAPTURE_WAITS:-}}" ]; then
    test -r "$4"
    : > ../started
    waited=0
    while [ ! -e ../go ]; do
        if [ "$waited" -eq 3000 ]; then
            echo 'the other capture never ended' >&2
            exit 5
        fi
        sleep 0.01
        waited=$((waited + 1))
    done
fi
{CHECK_TCL_INPUTS}
# Start the marker on its own line even when libtest has printed progress.
printf '\nCHRONOS_RAW_STDOUT\t%s\n' "$4"
cat "$4"
printf 'CHRONOS_RAW_STDERR\t%s\n' "$4" >&2
"#
    )
}

#[cfg(unix)]
#[test]
fn two_overlapping_raw_captures_stream_their_own_output_and_leave_no_command_file() {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    if std::env::var_os(RAW_CAPTURE).is_some() {
        // One capture, in a copy of this binary the test spawned with pipes
        // of its own, so that what the program streams can be read back.
        // The executable and the inputs are named as a caller may, relative
        // to the working directory.
        let sta = OpenSta::from_path("../sta");
        let run = StaRun::new("inv_chain")
            .liberty("../fixtures/chronos_test_stdcells.lib")
            .verilog("../fixtures/inv_chain/inv_chain.v")
            .sdc("../fixtures/inv_chain/inv_chain.sdc");
        let status = run_stand_in(|| sta.run_raw(&run)).unwrap();
        assert!(status.success(), "the stand-in exited with {status}");
        return;
    }

    let dir = Path::new("target").join(format!("chronos-harness-raw-{}", std::process::id()));
    std::fs::create_dir_all("target").unwrap();
    std::fs::create_dir(&dir).unwrap();
    let caller = dir.join("caller [review]");
    std::fs::create_dir(&caller).unwrap();
    std::os::unix::fs::symlink(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures"),
        dir.join("fixtures"),
    )
    .unwrap();
    install_stand_in(&dir.join("sta"), &raw_stand_in());
    let spawn = |waits: &str| {
        Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "two_overlapping_raw_captures_stream_their_own_output_and_leave_no_command_file",
            ])
            .current_dir(&caller)
            .env(RAW_CAPTURE, "1")
            .env(RAW_CAPTURE_WAITS, waits)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    // The waiting capture holds its command file unread throughout the
    // faster capture's entire run, including cleanup.
    let mut waiting = spawn("1");
    let give_up = Instant::now() + Duration::from_secs(30);
    while !dir.join("started").exists() {
        if waiting.try_wait().unwrap().is_some() || Instant::now() >= give_up {
            let _ = waiting.kill();
            let output = waiting.wait_with_output().unwrap();
            let _ = std::fs::remove_dir_all(&dir);
            panic!(
                "the waiting capture did not signal readiness ({}):\n{}{}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let fast = spawn("").wait_with_output().unwrap();
    std::fs::write(dir.join("go"), "").unwrap();
    let waiting = waiting.wait_with_output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    let mut command_files = Vec::new();
    for output in [fast, waiting] {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "a capture failed:\n{stdout}{stderr}"
        );
        let streamed = stdout
            .lines()
            .filter_map(|line| line.strip_prefix("CHRONOS_RAW_STDOUT\t"))
            .collect::<Vec<_>>();
        let announced = stderr
            .lines()
            .filter_map(|line| line.strip_prefix("CHRONOS_RAW_STDERR\t"))
            .collect::<Vec<_>>();
        assert_eq!(streamed.len(), 1, "stdout:\n{stdout}");
        assert_eq!(announced, streamed, "stderr:\n{stderr}");
        assert!(stdout.contains("set top \"inv_chain\"\n"));
        assert!(stdout.contains("link_design $top\n"));
        assert!(
            stdout.lines().any(|line| line.starts_with("read_sdc \"")
                && line.ends_with(r#"/caller \[review]/../fixtures/inv_chain/inv_chain.sdc""#)),
            "missing the quoted caller-relative SDC path:\n{stdout}"
        );
        command_files.push(PathBuf::from(streamed[0]));
    }
    assert_ne!(command_files[0], command_files[1]);
    for command_file in &command_files {
        let scratch = command_file.parent().unwrap();
        assert!(!scratch.exists(), "{} is left behind", scratch.display());
    }
}

#[cfg(unix)]
#[test]
fn a_raw_capture_fails_with_the_program_and_still_removes_its_command_file() {
    let dir =
        Path::new("target").join(format!("chronos-harness-raw-failed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let stand_in = dir.join("sta");
    let given = dir.join("given");
    install_stand_in(
        &stand_in,
        &format!(
            "#!/bin/sh\necho \"$4\" >> '{}'\necho 'Error: the design has no clocks'\nexit 3\n",
            given.display()
        ),
    );
    let sta = OpenSta::from_path(&stand_in);
    // Model a second test thread's fork retaining the write descriptor.
    let is_open = held_open_for_writing(&stand_in, std::time::Duration::from_millis(50));
    is_open.recv().unwrap();
    let run = StaRun::new("inv_chain");
    let status = run_stand_in(|| sta.run_raw(&run));
    let invocations = std::fs::read_to_string(&given);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(status.unwrap().code(), Some(3));
    let invocations = invocations.unwrap();
    let mut command_files = invocations.lines();
    let command_file = Path::new(command_files.next().expect("the stand-in must run"));
    assert!(
        command_files.next().is_none(),
        "a failing stand-in must run once"
    );
    assert!(
        !command_file.parent().unwrap().exists(),
        "{} is left behind",
        command_file.display()
    );
}

#[test]
fn the_live_oracle_report_matches_the_golden_reports() {
    let Some(sta) = OpenSta::discover().unwrap() else {
        eprintln!(
            "skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to run the oracle"
        );
        return;
    };
    eprintln!("running oracle {}", sta.path().display());
    for fixture in fixtures::lumped() {
        let run = StaRun::of(fixture);
        let out = sta
            .report(&run)
            .unwrap_or_else(|e| panic!("{}: {e}", fixture.name));
        assert!(out.errors.is_empty(), "{}: {:?}", fixture.name, out.errors);
        out.report
            .validate()
            .unwrap_or_else(|e| panic!("{}: {e}", fixture.name));
        let golden =
            TimingReport::from_json(&std::fs::read_to_string(fixture.golden()).unwrap()).unwrap();
        let diffs = compare(
            &out.report,
            &golden,
            Tolerance {
                ps: 0.001,
                ff: 0.001,
            },
        );
        assert!(diffs.is_empty(), "{}: {diffs}", fixture.name);
    }
}

/// A directory under `target` that goes away with the test that filled it.
struct Scratch(PathBuf);

impl Scratch {
    /// The directory with `text` written as `<name>.sdc`, and that path.
    fn sdc(name: &str, text: String) -> (Self, PathBuf) {
        let dir =
            Path::new("target").join(format!("chronos-harness-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{name}.sdc"));
        std::fs::write(&path, text).unwrap();
        (Self(dir), path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_live_oracle_reads_generated_wide_and_error_named_clocks() {
    let Some(sta) = OpenSta::discover().unwrap() else {
        eprintln!(
            "skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to run the oracle"
        );
        return;
    };
    eprintln!("running oracle {}", sta.path().display());

    // Seven decimals fill every field of a path row, so neighbours touch.
    for case in fixtures::lumped() {
        let out = sta
            .report(&StaRun::of(case).digits(7))
            .unwrap_or_else(|e| panic!("{} at seven decimals: {e}", case.name));
        assert!(out.errors.is_empty(), "{}: {:?}", case.name, out.errors);
        assert_eq!(out.report.time_digits, 7);
        out.report
            .validate()
            .unwrap_or_else(|e| panic!("{}: {e}", case.name));
    }

    // A generated clock reports a zero period to `get_property`.
    let reg_to_reg = fixtures::by_name("reg_to_reg").unwrap();
    let (_scratch, sdc) = Scratch::sdc(
        "div2",
        std::fs::read_to_string(reg_to_reg.sdc())
            .unwrap()
            .replacen(
                "create_clock -name clk -period 100 -waveform {0 50} [get_ports clk]\n",
                "create_clock -name clk -period 100 -waveform {0 50} [get_ports clk]\n\
                 create_generated_clock -name div2 -divide_by 2 -source [get_ports clk] [get_pins ckbuf2/Z]\n",
                1,
            ),
    );
    let out = sta.report(&StaRun::of(reg_to_reg).sdc(sdc)).unwrap();
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    let div2 = out
        .report
        .clocks
        .iter()
        .find(|c| c.name == "div2")
        .unwrap_or_else(|| panic!("no div2 clock in {:?}", out.report.clocks));
    assert_eq!(
        (div2.period_ps, div2.waveform_ps.as_slice()),
        (200.0, [0.0, 100.0].as_slice())
    );
    out.report.validate().unwrap();

    // A 20 ns clock: the waveform fields of its table row touch.
    let inv_chain = fixtures::by_name("inv_chain").unwrap();
    let (_scratch, sdc) = Scratch::sdc(
        "wide",
        std::fs::read_to_string(inv_chain.sdc()).unwrap().replace(
            "-period 100 -waveform {0 50}",
            "-period 20000 -waveform {0 10000}",
        ),
    );
    let out = sta.report(&StaRun::of(inv_chain).sdc(sdc)).unwrap();
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    assert_eq!(
        (
            out.report.clocks[0].period_ps,
            out.report.clocks[0].waveform_ps.as_slice()
        ),
        (20000.0, [0.0, 10000.0].as_slice())
    );
    let endpoints: Vec<(&str, Analysis)> = out
        .report
        .endpoints
        .iter()
        .map(|e| (e.pin.as_str(), e.analysis))
        .collect();
    assert_eq!(
        endpoints,
        [("out1", Analysis::Min), ("out1", Analysis::Max)]
    );
    out.report.validate().unwrap();

    // A clock named `ErrorClk`: its table row is not a diagnostic record.
    let (_scratch, sdc) = Scratch::sdc(
        "error-clk",
        std::fs::read_to_string(inv_chain.sdc())
            .unwrap()
            .replace("vclk", "ErrorClk"),
    );
    let out = sta.report(&StaRun::of(inv_chain).sdc(sdc)).unwrap();
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    assert_eq!(
        out.report,
        parse_report(&captured("inv_chain").replace("vclk", "ErrorClk")).unwrap()
    );
}

#[test]
fn the_command_file_reads_the_lef_files_before_the_libraries() {
    let tcl = StaRun::new("block")
        .lef("tech.lef")
        .lef("cells lef[1].lef")
        .liberty("cells.lib")
        .verilog("block.v")
        .sdc("block.sdc")
        .command_file();
    let lines: Vec<&str> = tcl.lines().collect();
    let at = |line: &str| {
        lines
            .iter()
            .position(|l| *l == line)
            .unwrap_or_else(|| panic!("no line {line:?} in\n{tcl}"))
    };
    let tech = at(r#"read_lef "tech.lef""#);
    let cells = at(r#"read_lef "cells lef\[1].lef""#);
    let liberty = at(r#"read_liberty "cells.lib""#);
    let verilog = at(r#"read_verilog "block.v""#);
    assert!(tech < cells && cells < liberty && liberty < verilog);
    // A run without a LEF file reads none, as the `sta` program cannot.
    assert!(!StaRun::new("block")
        .liberty("cells.lib")
        .command_file()
        .contains("read_lef"));
}

#[test]
fn a_diagnostic_record_is_a_whole_word_and_keeps_its_bracketed_code() {
    use chronos_harness::opensta::diagnostic_record;

    assert_eq!(diagnostic_record("ErrorClk 100.000000 0.000000"), None);
    assert_eq!(diagnostic_record("WarningNet 1.0"), None);
    assert_eq!(
        diagnostic_record("[WARNING ODB-0176] message"),
        Some(("warning", "[WARNING ODB-0176]"))
    );
    assert_eq!(
        diagnostic_record("  [ERROR STA-0001] message"),
        Some(("error", "[ERROR STA-0001]"))
    );
    assert_eq!(
        diagnostic_record("Error: no such file"),
        Some(("error", "Error: no such file"))
    );
}

#[test]
fn report_rows_that_start_with_a_name_are_not_records() {
    let text = "\
Clock                   Period          Waveform
----------------------------------------------------
Error                 100.0000      0.0000   50.0000
Error.bus             100.0000      0.0000   50.0000
                                                 Error.n (net)
Error: after the table
";
    let records: Vec<_> = chronos_harness::opensta::diagnostic_records(text)
        .map(|(kind, _, line)| (kind, line))
        .collect();
    assert_eq!(records, [("error", "Error: after the table")]);
}
